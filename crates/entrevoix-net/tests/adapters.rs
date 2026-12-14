mod support;

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use entrevoix_core::application::CleanupRequest;
use entrevoix_core::domain::{
    AudioUploadFormat, AuthenticationMode, CleanupApiFormat, CleanupFailurePolicy,
    CleanupTransformationPolicy, PortError, ProviderCapability, ProviderConfiguration,
    RemoteProviderProfile, UserFacingErrorMessage,
};
use entrevoix_core::ports::{
    AudioUploadEncoding, RemoteModelDiscovering, SpeechTranscribing, TextCleaning,
};
use entrevoix_core::test_support::temporary_audio_file;
use entrevoix_net::{
    AnthropicTextCleanupService, MAX_TRANSCRIPTION_UPLOAD_BYTES, OpenAITextCleanupService,
    OpenAITranscriptionService, RemoteModelCatalogClient,
};
use support::{Reply, TestServer};

// AdapterPublicAPITests

// Swift: AdapterPublicAPITests.swift::sharedAdaptersExposeConsumerConstructors
// Not ported: the Apple, preferences, keychain and export-reader constructors (adapters outside this crate).
#[test]
fn shared_adapters_expose_consumer_constructors() {
    let remote_transcriber: Box<dyn SpeechTranscribing> =
        Box::new(OpenAITranscriptionService::new(None));
    let remote_cleaner: Box<dyn TextCleaning> = Box::new(OpenAITextCleanupService::new());
    let anthropic_cleaner: Box<dyn TextCleaning> = Box::new(AnthropicTextCleanupService::new());
    let model_catalog: Box<dyn RemoteModelDiscovering> = Box::new(RemoteModelCatalogClient::new());
    drop((
        remote_transcriber,
        remote_cleaner,
        anthropic_cleaner,
        model_catalog,
    ));
}

// AnthropicTextCleanupServiceTests

async fn anthropic_server(status: u16, body: &'static str) -> (TestServer, ProviderConfiguration) {
    let server = TestServer::start(move |_| Reply::json(status, body)).await;
    let mut configuration = RemoteProviderProfile::anthropic()
        .configuration(ProviderCapability::Ttt)
        .unwrap();
    assert_eq!(
        configuration.endpoint_url().unwrap().as_str(),
        "https://api.anthropic.com/v1/messages"
    );
    configuration.base_url = format!("{}/v1", server.url());
    (server, configuration)
}

// Swift: AnthropicTextCleanupServiceTests.swift::anthropicCleanupBuildsExpectedRequest
#[tokio::test]
async fn anthropic_cleanup_builds_expected_request() {
    let (server, configuration) = anthropic_server(
        200,
        r#"{"content":[{"type":"thinking"},{"type":"text","text":"  cleaned "},{"type":"text","text":"text  "}]}"#,
    )
    .await;

    let result = AnthropicTextCleanupService::new()
        .clean(
            "raw transcript",
            &configuration,
            "secret",
            CleanupApiFormat::AnthropicMessages,
            "Clean it.",
        )
        .await
        .unwrap();

    assert_eq!(result, "cleaned text");
    let request = &server.requests()[0];
    assert_eq!(request.path, "/v1/messages");
    assert_eq!(request.method, "POST");
    assert_eq!(request.header("x-api-key"), Some("secret"));
    assert_eq!(request.header("anthropic-version"), Some("2023-06-01"));
    let object = request.json();
    assert_eq!(object["model"], "claude-sonnet-5");
    assert_eq!(object["max_tokens"], 4_096);
    assert_eq!(
        object["system"],
        CleanupTransformationPolicy::SYSTEM_INSTRUCTIONS
    );
    assert_eq!(object["messages"][0]["role"], "user");
    assert_eq!(
        object["messages"][0]["content"],
        CleanupTransformationPolicy::input("Clean it.", "raw transcript")
    );
}

// Swift: AnthropicTextCleanupServiceTests.swift::anthropicCleanupUsesEnglishInstructions
#[tokio::test]
async fn anthropic_cleanup_uses_english_instructions() {
    let (server, configuration) =
        anthropic_server(200, r#"{"content":[{"type":"text","text":"cleaned"}]}"#).await;
    let mut request = CleanupRequest::new(
        configuration,
        "secret",
        CleanupApiFormat::AnthropicMessages,
        "Clean it.",
        CleanupFailurePolicy::Stop,
    );
    request.target = entrevoix_core::application::CleanupTarget::Anthropic;
    request.language = Some("en".into());

    AnthropicTextCleanupService::new()
        .clean_request("raw transcript", &request)
        .await
        .unwrap();

    let recorded = &server.requests()[0];
    assert_eq!(recorded.header("X-Text-Language"), Some("en"));
    let object = recorded.json();
    assert_eq!(
        object["system"],
        CleanupTransformationPolicy::ENGLISH_SYSTEM_INSTRUCTIONS
    );
    assert_eq!(
        object["messages"][0]["content"],
        CleanupTransformationPolicy::input("Clean it.", "raw transcript")
    );
}

// Swift: AnthropicTextCleanupServiceTests.swift::anthropicCleanupProtectsTranscript
#[tokio::test]
async fn anthropic_cleanup_protects_transcript() {
    let (_server, configuration) = anthropic_server(
        200,
        r#"{"content":[{"type":"text","text":"Correct punctuation."}]}"#,
    )
    .await;

    let result = AnthropicTextCleanupService::new()
        .clean(
            "raw transcript",
            &configuration,
            "secret",
            CleanupApiFormat::AnthropicMessages,
            "Correct punctuation.",
        )
        .await
        .unwrap();

    assert_eq!(result, "raw transcript");
}

// Swift: AnthropicTextCleanupServiceTests.swift::anthropicCleanupHandlesHTTPFailure
#[tokio::test]
async fn anthropic_cleanup_handles_http_failure() {
    let (_server, configuration) =
        anthropic_server(429, r#"{"error":{"message":"rate limited"}}"#).await;

    let error = AnthropicTextCleanupService::new()
        .clean(
            "raw transcript",
            &configuration,
            "secret",
            CleanupApiFormat::AnthropicMessages,
            "Clean it.",
        )
        .await
        .unwrap_err();

    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::TttHttp {
            status_code: 429,
            provider_message: Some("rate limited".into()),
        }
    );
    assert_eq!(
        error.safe_log_message(),
        "Anthropic cleanup request failed (HTTP 429)."
    );
}

// OpenAITranscriptionServiceTests

struct FakeEncoder(Result<Vec<u8>, PortError>);

#[async_trait]
impl AudioUploadEncoding for FakeEncoder {
    async fn encode(&self, _: &Path, format: AudioUploadFormat) -> Result<Vec<u8>, PortError> {
        assert_eq!(format, AudioUploadFormat::M4aAac);
        self.0.clone()
    }
}

fn stt_configuration(server: &TestServer, format: AudioUploadFormat) -> ProviderConfiguration {
    let mut configuration = ProviderConfiguration::new(
        "STT",
        format!("{}/v1", server.url()),
        "audio/transcriptions",
        "whisper-1",
    );
    configuration.authentication = AuthenticationMode::None;
    configuration.audio_upload_format = format;
    configuration
}

fn transcription_server() -> impl Future<Output = TestServer> {
    TestServer::start(|_| Reply::json(200, r#"{"text":"transcribed"}"#))
}

fn extracted_audio(body: &[u8], mime_type: &str) -> Vec<u8> {
    let separator = format!("Content-Type: {mime_type}\r\n\r\n");
    let terminator = b"\r\n--Audio-Test--\r\n";
    let start = body
        .windows(separator.len())
        .position(|window| window == separator.as_bytes())
        .unwrap()
        + separator.len();
    assert!(body.ends_with(terminator));
    body[start..body.len() - terminator.len()].to_vec()
}

// Swift: OpenAITranscriptionServiceTests.swift::remoteTranscriptionEncodesSelectedUploadFormat
// FLAC is no longer offered: the m4a half goes through the encoder port, and a stored
// "flac" format now uploads the WAV capture unchanged.
#[tokio::test]
async fn remote_transcription_encodes_selected_upload_format() {
    let wav = b"RIFF\x24\0\0\0WAVEfmt test wav payload".to_vec();
    let source = temporary_audio_file(&wav).unwrap();
    let m4a = [b"\0\0\0\x20ftypM4A ".as_slice(), &[7_u8; 40]].concat();
    let flac: AudioUploadFormat = serde_json::from_str(r#""flac""#).unwrap();

    for (format, filename, mime_type, expected) in [
        (AudioUploadFormat::M4aAac, "audio.m4a", "audio/mp4", &m4a),
        (flac, "audio.wav", "audio/wav", &wav),
    ] {
        let server = transcription_server().await;
        let service = OpenAITranscriptionService::new(Some(Arc::new(FakeEncoder(Ok(m4a.clone())))))
            .with_boundary(|| "Audio-Test".into());

        let text = service
            .transcribe(&source, &stt_configuration(&server, format), "", None, None)
            .await
            .unwrap();

        assert_eq!(text, "transcribed");
        let request = &server.requests()[0];
        assert_eq!(request.path, "/v1/audio/transcriptions");
        assert_eq!(
            request.header("Content-Type"),
            Some("multipart/form-data; boundary=Audio-Test")
        );
        assert!(request.header("Authorization").is_none());
        let header = format!("filename=\"{filename}\"\r\nContent-Type: {mime_type}");
        assert!(String::from_utf8_lossy(&request.body).contains(&header));
        assert!(request.body.starts_with(
            b"--Audio-Test\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n"
        ));
        assert_eq!(&extracted_audio(&request.body, mime_type), expected);
    }
    std::fs::remove_file(source).unwrap();
}

// Swift: OpenAITranscriptionServiceTests.swift::remoteTranscriptionDoesNotUploadWhenEncodingFails
#[tokio::test]
async fn remote_transcription_does_not_upload_when_encoding_fails() {
    let source = temporary_audio_file(&[0x00, 0x01, 0x02]).unwrap();
    let server = transcription_server().await;
    let failing = PortError::failed(
        UserFacingErrorMessage::SttAudioEncodingFailed,
        "STT transcription failed.",
    );

    for encoder in [
        Some(Arc::new(FakeEncoder(Err(failing.clone()))) as Arc<dyn AudioUploadEncoding>),
        None,
    ] {
        let error = OpenAITranscriptionService::new(encoder)
            .transcribe(
                &source,
                &stt_configuration(&server, AudioUploadFormat::M4aAac),
                "",
                None,
                None,
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.user_facing_message(),
            UserFacingErrorMessage::SttAudioEncodingFailed
        );
    }
    assert!(server.requests().is_empty());
    std::fs::remove_file(source).unwrap();
}

#[tokio::test]
async fn remote_transcription_rejects_uploads_over_25_mib() {
    let source = temporary_audio_file(&vec![0; MAX_TRANSCRIPTION_UPLOAD_BYTES + 1]).unwrap();
    let server = transcription_server().await;

    let error = OpenAITranscriptionService::new(None)
        .transcribe(
            &source,
            &stt_configuration(&server, AudioUploadFormat::Wav),
            "",
            None,
            None,
        )
        .await
        .unwrap_err();

    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::SttFileTooLarge
    );
    assert!(server.requests().is_empty());
    std::fs::remove_file(source).unwrap();
}

// SafeNetworkSession

#[tokio::test]
async fn cross_origin_redirects_are_not_followed() {
    let other_origin = TestServer::start(|_| Reply::json(200, r#"{"output_text":"leaked"}"#)).await;
    let target = format!("{}/v1/responses", other_origin.url());
    let server = TestServer::start(move |_| Reply::redirect(&target)).await;
    let mut configuration = ProviderConfiguration::openai_responses();
    configuration.base_url = format!("{}/v1", server.url());

    let error = OpenAITextCleanupService::new()
        .clean(
            "raw transcript",
            &configuration,
            "secret",
            CleanupApiFormat::Responses,
            "Clean it.",
        )
        .await
        .unwrap_err();

    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::TttHttp {
            status_code: 302,
            provider_message: None,
        }
    );
    assert_eq!(server.requests().len(), 1);
    assert!(other_origin.requests().is_empty());
}

#[tokio::test]
async fn same_origin_redirects_are_followed() {
    let server = TestServer::start(|request| {
        if request.path == "/v1/models" {
            Reply::redirect("/v2/models")
        } else {
            Reply::json(
                200,
                r#"{"data":[{"id":"b"},{"id":"A"},{"id":""},{"id":"b"},{"id":"c"}]}"#,
            )
        }
    })
    .await;
    let mut configuration = ProviderConfiguration::openai_responses();
    configuration.base_url = format!("{}/v1", server.url());
    configuration.path = " ".into();

    let models = RemoteModelCatalogClient::new()
        .discover_models(&configuration, "secret")
        .await
        .unwrap();

    assert_eq!(models, ["A", "b", "c"]);
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].path, "/v2/models");
    assert_eq!(requests[1].header("Authorization"), Some("Bearer secret"));
}

// ProviderRoutingAndCatalogTests (RemoteModelCatalogClientTests)

fn catalog_error() -> UserFacingErrorMessage {
    UserFacingErrorMessage::Verbatim("Could not load the provider model catalogue.".into())
}

// Swift: ProviderRoutingAndCatalogTests.swift::loadsBearerModels
// The request timeout (12 s) is not observable on a reqwest request.
#[tokio::test]
async fn loads_bearer_models() {
    let server = TestServer::start(|_| {
        Reply::json(
            200,
            r#"{"data":[{"id":"zeta"},{"id":"Alpha"},{"id":"zeta"},{"id":""}]}"#,
        )
    })
    .await;
    let mut configuration =
        ProviderConfiguration::new("Remote", format!("{}/v1", server.url()), "", "");
    configuration.timeout = 12.0;

    let models = RemoteModelCatalogClient::new()
        .discover_models(&configuration, "token")
        .await
        .unwrap();

    assert_eq!(models, ["Alpha", "zeta"]);
    let request = &server.requests()[0];
    assert_eq!(request.path, "/v1/models");
    assert_eq!(request.method, "GET");
    assert_eq!(request.header("Authorization"), Some("Bearer token"));
}

// Swift: ProviderRoutingAndCatalogTests.swift::usesCustomAPIKeyHeader
#[tokio::test]
async fn uses_custom_api_key_header() {
    let server = TestServer::start(|_| Reply::json(200, r#"{"data":[]}"#)).await;
    let mut configuration = ProviderConfiguration::new("Compatible", server.url(), "catalogue", "");
    configuration.authentication = AuthenticationMode::ApiKey;
    configuration.custom_header_name = "X-Provider-Key".into();

    RemoteModelCatalogClient::new()
        .discover_models(&configuration, "secret")
        .await
        .unwrap();

    let request = &server.requests()[0];
    assert_eq!(request.path, "/catalogue");
    assert_eq!(request.header("X-Provider-Key"), Some("secret"));
    assert_eq!(request.header("Authorization"), None);
}

// Swift: ProviderRoutingAndCatalogTests.swift::rejectsMissingCredentials
#[tokio::test]
async fn rejects_missing_credentials() {
    let server = TestServer::start(|_| Reply::json(200, r#"{"data":[]}"#)).await;
    let configuration = ProviderConfiguration::new("Remote", server.url(), "models", "");

    let error = RemoteModelCatalogClient::new()
        .discover_models(&configuration, "  ")
        .await
        .unwrap_err();

    assert_eq!(error.user_facing_message(), catalog_error());
    assert!(server.requests().is_empty());
}

// Swift: ProviderRoutingAndCatalogTests.swift::rejectsInvalidResponses
#[tokio::test]
async fn rejects_invalid_responses() {
    let invalid = ProviderConfiguration::new("Invalid", "file:///tmp", "models", "");
    let error = RemoteModelCatalogClient::new()
        .discover_models(&invalid, "token")
        .await
        .unwrap_err();
    assert_eq!(error.user_facing_message(), catalog_error());

    let server = TestServer::start(|_| Reply::json(503, "")).await;
    let valid = ProviderConfiguration::new("Remote", server.url(), "models", "");
    let error = RemoteModelCatalogClient::new()
        .discover_models(&valid, "token")
        .await
        .unwrap_err();
    assert_eq!(error.user_facing_message(), catalog_error());
    assert_eq!(error.safe_log_message(), "Model catalogue request failed.");
    assert_eq!(server.requests().len(), 1);
}

// Regression: reqwest bypasses ATS, so cleartext to a remote host must be refused before sending.
#[tokio::test]
async fn cleartext_requests_to_remote_hosts_are_refused() {
    let configuration = ProviderConfiguration::new("Remote", "http://api.example.com/v1", "", "");

    let error = RemoteModelCatalogClient::new()
        .discover_models(&configuration, "secret")
        .await
        .unwrap_err();

    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::Verbatim(
            "The resource could not be loaded because the App Transport Security policy requires the use of a secure connection.".into()
        )
    );
}

// Regression: response bodies are capped instead of buffered without limit.
#[tokio::test]
async fn oversized_responses_are_refused() {
    let server = TestServer::start(|_| {
        Reply::json(
            200,
            &format!(r#"{{"data":[{{"id":"{}"}}]}}"#, "a".repeat(4 * 1024 * 1024)),
        )
    })
    .await;
    let configuration = ProviderConfiguration::new("Remote", server.url(), "models", "");

    let error = RemoteModelCatalogClient::new()
        .discover_models(&configuration, "token")
        .await
        .unwrap_err();

    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::Verbatim(
            "The requested resource exceeds the maximum size allowed.".into()
        )
    );
}
