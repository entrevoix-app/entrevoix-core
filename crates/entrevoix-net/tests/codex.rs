// Shared with adapters.rs; not every helper is used here.
#[allow(dead_code)]
mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, mpsc};

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use entrevoix_core::application::{CleanupRequest, CleanupTarget};
use entrevoix_core::domain::{
    CleanupApiFormat, CleanupFailurePolicy, CleanupTransformationPolicy, CodexModel, PortError,
    ProviderConfiguration, UserFacingErrorMessage,
};
use entrevoix_core::ports::{
    CodexAccessTokenProviding, CodexAuthenticating, CodexCredentials, CodexCredentialsStoring,
    SecretStoring, TextCleaning,
};
use entrevoix_net::{
    CODEX_CREDENTIALS_SECRET_ID, CodexAuthenticationError, CodexAuthorizationBrowsing,
    CodexBrowserAuthenticator, CodexCallbackDecision, CodexCallbackHeaderResult,
    CodexCallbackHeaders, CodexCallbackParser, CodexCleanupError, CodexCleanupService,
    CodexCredentialVault, CodexOAuthTokenClient, CodexProtocol,
};
use sha2::{Digest, Sha256};
use support::{RecordedRequest, Reply, TestServer};
use url::Url;

const DISTANT_FUTURE: f64 = 63_113_904_000.0;

fn credentials(expires_at: f64) -> CodexCredentials {
    CodexCredentials {
        access_token: "access-secret".into(),
        refresh_token: "refresh-secret".into(),
        expires_at,
        account_id: Some("account-1".into()),
        compute_residency: Some("eu".into()),
    }
}

struct StaticCodexCredentials(CodexCredentials);

#[async_trait]
impl CodexAccessTokenProviding for StaticCodexCredentials {
    async fn valid_credentials(&self) -> Result<CodexCredentials, PortError> {
        Ok(self.0.clone())
    }
}

fn codex_request(language: Option<&str>) -> CleanupRequest {
    CleanupRequest {
        target: CleanupTarget::Codex,
        language: language.map(str::to_owned),
        ..CleanupRequest::new(
            ProviderConfiguration::codex_responses(CodexModel::Gpt56Luna),
            "",
            CleanupApiFormat::Responses,
            "Clean it.",
            CleanupFailurePolicy::Stop,
        )
    }
}

async fn codex_service() -> (TestServer, CodexCleanupService) {
    let server = TestServer::start(|_| Reply::json(200, r#"{"output_text":"cleaned"}"#)).await;
    let service = CodexCleanupService::new(Some(Arc::new(StaticCodexCredentials(credentials(
        DISTANT_FUTURE,
    )))))
    .with_endpoint(Url::parse(&format!("{}/backend-api/codex/responses", server.url())).unwrap());
    (server, service)
}

// CodexCleanupServiceTests

// Swift: CodexCleanupServiceTests.swift::testBuildsCodexResponsesRequestWithEnglishInstructions
#[tokio::test(flavor = "multi_thread")]
async fn builds_codex_responses_request_with_english_instructions() {
    let (server, service) = codex_service().await;

    service
        .clean_request("raw text", &codex_request(Some("en")))
        .await
        .unwrap();

    let body = server.requests()[0].json();
    assert_eq!(
        body["instructions"],
        CleanupTransformationPolicy::ENGLISH_SYSTEM_INSTRUCTIONS
    );
    assert_eq!(
        body["input"],
        CleanupTransformationPolicy::input("Clean it.", "raw text")
    );
}

// Swift: CodexCleanupServiceTests.swift::testBuildsCodexResponsesRequestWithLanguageHeaderAndOmitsItForAutomaticLanguage
#[tokio::test(flavor = "multi_thread")]
async fn builds_codex_responses_request_with_language_header_and_omits_it_for_automatic_language() {
    assert_eq!(
        CodexProtocol::RESPONSES_ENDPOINT,
        "https://chatgpt.com/backend-api/codex/responses"
    );
    let (server, service) = codex_service().await;

    let result = service
        .clean_request("raw text", &codex_request(Some("fr")))
        .await
        .unwrap();

    assert_eq!(result, "cleaned");
    let request = &server.requests()[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/backend-api/codex/responses");
    assert_eq!(
        request.header("Authorization"),
        Some("Bearer access-secret")
    );
    assert_eq!(request.header("ChatGPT-Account-Id"), Some("account-1"));
    assert_eq!(
        request.header("x-openai-internal-codex-residency"),
        Some("eu")
    );
    assert_eq!(request.header("X-Text-Language"), Some("fr"));
    assert_eq!(request.header("originator"), Some("opencode"));
    let body = request.json();
    assert_eq!(body["model"], "gpt-5.6-luna");
    assert_eq!(
        body["instructions"],
        CleanupTransformationPolicy::SYSTEM_INSTRUCTIONS
    );
    assert_eq!(
        body["input"],
        CleanupTransformationPolicy::input("Clean it.", "raw text")
    );
    assert_eq!(body["store"], false);

    service
        .clean_request("raw text", &codex_request(None))
        .await
        .unwrap();
    let automatic = server.requests().pop().unwrap();
    assert_eq!(automatic.header("X-Text-Language"), None);
}

// Swift: CodexCleanupServiceTests.swift::testRejectsMissingCodexCredentialsBeforeNetworkAccess
#[tokio::test(flavor = "multi_thread")]
async fn rejects_missing_codex_credentials_before_network_access() {
    let server = TestServer::start(|_| Reply::json(200, "{}")).await;
    let service = CodexCleanupService::new(None).with_endpoint(Url::parse(&server.url()).unwrap());

    let error = service
        .clean_request("raw", &codex_request(None))
        .await
        .unwrap_err();

    assert_eq!(error, CodexCleanupError::NotConnected.into());
    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::CodexNotConnected
    );
    assert!(server.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_cleanup_maps_http_errors_and_rejects_non_codex_requests() {
    let server =
        TestServer::start(|_| Reply::json(429, r#"{"error":{"message":"Slow down"}}"#)).await;
    let service = CodexCleanupService::new(Some(Arc::new(StaticCodexCredentials(credentials(
        DISTANT_FUTURE,
    )))))
    .with_endpoint(Url::parse(&server.url()).unwrap());

    let error = service
        .clean_request("raw", &codex_request(None))
        .await
        .unwrap_err();
    assert_eq!(error.safe_log_message(), "Codex cleanup failed (HTTP 429).");
    assert_eq!(
        error.user_facing_message(),
        UserFacingErrorMessage::TttHttp {
            status_code: 429,
            provider_message: Some("Slow down".into())
        }
    );

    let remote = CleanupRequest {
        target: CleanupTarget::Remote,
        ..codex_request(None)
    };
    let invalid = PortError::from(CodexCleanupError::InvalidRequest);
    assert_eq!(
        service.clean_request("raw", &remote).await.unwrap_err(),
        invalid
    );
    let plain_clean = service
        .clean(
            "raw",
            &remote.configuration,
            "",
            CleanupApiFormat::Responses,
            "p",
        )
        .await;
    assert_eq!(plain_clean.unwrap_err(), invalid);
    assert_eq!(
        invalid.user_facing_message(),
        UserFacingErrorMessage::CodexInvalidRequest
    );
    assert_eq!(server.requests().len(), 1);
}

// CodexOAuthTests

const REDIRECT: &str = "http://localhost:1455/auth/callback";

fn token_client(server: &TestServer) -> CodexOAuthTokenClient {
    CodexOAuthTokenClient::new()
        .with_issuer(Url::parse(&server.url()).unwrap())
        .with_now(|| 1000.0)
}

fn old_token_credentials() -> CodexCredentials {
    CodexCredentials {
        access_token: "old-access".into(),
        refresh_token: "r+/=".into(),
        expires_at: 900.0,
        account_id: Some("old".into()),
        compute_residency: Some("us".into()),
    }
}

async fn request_token(
    client: &CodexOAuthTokenClient,
    refreshing: bool,
) -> Result<CodexCredentials, PortError> {
    if refreshing {
        client.refresh(&old_token_credentials()).await
    } else {
        client
            .exchange("a+b &=%", &Url::parse(REDIRECT).unwrap(), "v+/=")
            .await
    }
}

// Swift: CodexOAuthTests.swift::testTokenExchangeUsesInjectedTransportAndExactEncodedForm
#[tokio::test(flavor = "multi_thread")]
async fn token_exchange_uses_injected_transport_and_exact_encoded_form() {
    let server = TestServer::start(|_| {
        Reply::json(
            200,
            r#"{"access_token":"a","refresh_token":"r","expires_in":60}"#,
        )
    })
    .await;

    let credentials = request_token(&token_client(&server), false).await.unwrap();

    assert_eq!(credentials.access_token, "a");
    assert_eq!(credentials.refresh_token, "r");
    assert_eq!(credentials.expires_at, 1060.0);
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/oauth/token");
    assert_eq!(
        requests[0].header("Content-Type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        String::from_utf8(requests[0].body.clone()).unwrap(),
        "grant_type=authorization_code&code=a%2Bb%20%26%3D%25&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&client_id=app_EMoamEEZ73f0CkXaXp7hrann&code_verifier=v%2B%2F%3D"
    );
}

// Swift: CodexOAuthTests.swift::testTokenRefreshUsesInjectedTransportPreservesMetadataAndDefaultsExpiry
#[tokio::test(flavor = "multi_thread")]
async fn token_refresh_uses_injected_transport_preserves_metadata_and_defaults_expiry() {
    let server =
        TestServer::start(|_| Reply::json(200, r#"{"access_token":"a","refresh_token":"r"}"#))
            .await;

    let credentials = request_token(&token_client(&server), true).await.unwrap();

    assert_eq!(credentials.access_token, "a");
    assert_eq!(credentials.refresh_token, "r");
    assert_eq!(credentials.expires_at, 4600.0);
    assert_eq!(credentials.account_id.as_deref(), Some("old"));
    assert_eq!(credentials.compute_residency.as_deref(), Some("us"));
    assert_eq!(
        String::from_utf8(server.requests()[0].body.clone()).unwrap(),
        "grant_type=refresh_token&refresh_token=r%2B%2F%3D&client_id=app_EMoamEEZ73f0CkXaXp7hrann"
    );
}

// Swift: CodexOAuthTests.swift::testTokenExchangeAndRefreshExtractMetadataFromIDOrAccessJWT
#[tokio::test(flavor = "multi_thread")]
async fn token_exchange_and_refresh_extract_metadata_from_id_or_access_jwt() {
    let payload = URL_SAFE_NO_PAD
        .encode(r#"{"chatgpt_account_id":"account","chatgpt_compute_residency":"eu"}"#);
    let jwt = format!("e30.{payload}.sig");
    for refreshing in [false, true] {
        for use_id_token in [true, false] {
            let mut body =
                serde_json::json!({"access_token": "a", "refresh_token": "r", "expires_in": 60});
            body[if use_id_token {
                "id_token"
            } else {
                "access_token"
            }] = jwt.clone().into();
            let body = body.to_string();
            let server = TestServer::start(move |_| Reply::json(200, &body)).await;

            let credentials = request_token(&token_client(&server), refreshing)
                .await
                .unwrap();

            assert_eq!(credentials.account_id.as_deref(), Some("account"));
            assert_eq!(credentials.compute_residency.as_deref(), Some("eu"));
        }
    }
}

// Swift: CodexOAuthTests.swift::testTokenExchangeAndRefreshHTTPFailuresExposeOnlySafeStatus
#[tokio::test(flavor = "multi_thread")]
async fn token_exchange_and_refresh_http_failures_expose_only_safe_status() {
    for refreshing in [false, true] {
        let server = TestServer::start(|_| Reply::json(401, "PRIVATE_PROVIDER_BODY")).await;

        let error = request_token(&token_client(&server), refreshing)
            .await
            .unwrap_err();

        let expected = if refreshing {
            CodexAuthenticationError::RefreshFailed(401)
        } else {
            CodexAuthenticationError::TokenExchangeFailed(401)
        };
        assert_eq!(error, expected.into());
        assert_eq!(
            error.safe_log_message(),
            if refreshing {
                "Codex OAuth token refresh failed (HTTP 401)."
            } else {
                "Codex OAuth token exchange failed (HTTP 401)."
            }
        );
        assert_eq!(
            error.user_facing_message(),
            UserFacingErrorMessage::CodexConnectionFailed
        );
    }
}

// Swift: CodexOAuthTests.swift::testTokenExchangeAndRefreshRejectMalformedJSONAndNonHTTPResponsesSafely
// The non-HTTP `URLResponse` half cannot happen with reqwest; only malformed JSON is ported.
#[tokio::test(flavor = "multi_thread")]
async fn token_exchange_and_refresh_reject_malformed_json_and_non_http_responses_safely() {
    for refreshing in [false, true] {
        let server = TestServer::start(|_| Reply::json(200, "PRIVATE_PROVIDER_BODY")).await;

        let error = request_token(&token_client(&server), refreshing)
            .await
            .unwrap_err();

        assert_eq!(
            error,
            CodexAuthenticationError::MalformedTokenResponse.into()
        );
        assert_eq!(
            error.safe_log_message(),
            "Codex OAuth returned an invalid token response."
        );
    }
}

// Swift: CodexOAuthTests.swift::testAuthorizationURLUsesPKCELoopbackAndCSRFState
#[test]
fn authorization_url_uses_pkce_loopback_and_csrf_state() {
    let redirect_uri = CodexProtocol::redirect_uri();
    assert_eq!(redirect_uri.as_str(), REDIRECT);
    let url = CodexOAuthTokenClient::new().authorization_url(
        &redirect_uri,
        "challenge-value",
        "state-value",
    );
    let items: HashMap<String, String> = url.query_pairs().into_owned().collect();

    assert_eq!(url.host_str(), Some("auth.openai.com"));
    assert_eq!(url.path(), "/oauth/authorize");
    assert_eq!(items["redirect_uri"], REDIRECT);
    assert_eq!(items["code_challenge"], "challenge-value");
    assert_eq!(items["code_challenge_method"], "S256");
    assert_eq!(items["state"], "state-value");
    assert_eq!(items["scope"], "openid profile email offline_access");
    assert_eq!(items["client_id"], CodexProtocol::CLIENT_ID);
}

fn callback_header(target: &str, method: &str, version: &str, fields: &str) -> Vec<u8> {
    format!("{method} {target} {version}\r\n{fields}\r\n").into_bytes()
}

fn default_header() -> Vec<u8> {
    target_header("/auth/callback?state=s&code=c")
}

fn target_header(target: &str) -> Vec<u8> {
    callback_header(target, "GET", "HTTP/1.1", "Host: localhost\r\n")
}

fn fields_header(fields: &str) -> Vec<u8> {
    callback_header("/auth/callback?state=s&code=c", "GET", "HTTP/1.1", fields)
}

#[track_caller]
fn assert_decision(header: &[u8], expected: CodexCallbackDecision) {
    assert!(
        CodexCallbackParser::parse(header, "s") == expected,
        "unexpected decision for {:?}",
        String::from_utf8_lossy(header)
    );
}

// Swift: CodexOAuthTests.swift::testCallbackParserValidatesCompleteHTTPHeadersAndRawTargets
#[test]
fn callback_parser_validates_complete_http_headers_and_raw_targets() {
    let code = || CodexCallbackDecision::Code("c".into());
    for version in ["HTTP/1.0", "HTTP/1.1"] {
        let target = "/auth/callback?state=s&code=c";
        assert_decision(
            &callback_header(target, "GET", version, "Host: localhost\r\n"),
            code(),
        );
        assert_decision(&callback_header(target, "GET", version, ""), code());
    }
    assert_decision(
        &target_header("/auth/callback?state=%73&code=%63&extra=value"),
        code(),
    );
    let invalid_targets = [
        "/auth/callback?state=s&state=s&code=c",
        "/auth/callback?state=s&%73tate=s&code=c",
        "/auth/callback?state=s&code=c&code=c",
        "/auth/callback?state=s&code=c&%63ode=c",
        "/auth/callback?state=s&code=c&other=a&other=b",
        "/auth/callback?state=s&code=c&other=a&%6Fther=b",
        "/auth/callback?state=s&error=denied&error=denied",
        "/auth/callback?state=s&error=denied&%65rror=denied",
        "/auth/callback?state=s&code=%ZZ",
        "/auth/callback?state=s&code=c&%ZZ=value",
        "/auth/callback?code=c",
        "/auth/callback?state=&code=c",
        "/auth/callback?state&code=c",
        "/auth/callback?state=s",
        "/auth/callback?state=s&code=",
        "/auth/callback?state=s&code",
        "/auth/callback?state=s&error=",
        "/auth/callback?state=s&error",
        "/auth/callback?state=wrong&code=c",
        "/auth/callback?state=s&code=c&error=denied",
        "/auth/callback?state=s&code=c#fragment",
        "http://localhost:1455/auth/callback?state=s&code=c",
        "//localhost/auth/callback?state=s&code=c",
        "*",
        "/auth/callback?state=s&code=c bad",
        // Rust-only: `from_str_radix` alone would accept a sign.
        "/auth/callback?state=s&code=%+1",
    ];
    for target in invalid_targets {
        assert_decision(&target_header(target), CodexCallbackDecision::Reject(400));
    }
    for path in ["/favicon.ico", "/auth/%63allback"] {
        assert_decision(
            &target_header(&format!("{path}?state=s&code=c")),
            CodexCallbackDecision::Reject(404),
        );
    }
    let target = "/auth/callback?state=s&code=c";
    let invalid_headers = [
        callback_header(target, "POST", "HTTP/1.1", "Host: localhost\r\n"),
        callback_header(target, "GET", "HTTP/2.0", "Host: localhost\r\n"),
        callback_header(target, "GET", "HTTP/1.2", "Host: localhost\r\n"),
        b"GET  /auth/callback?state=s&code=c HTTP/1.1\r\n\r\n".to_vec(),
        b"GET\t/auth/callback?state=s&code=c HTTP/1.1\r\n\r\n".to_vec(),
        b"GET /auth/callback?state=s&code=c HTTP/1.1 extra\r\n\r\n".to_vec(),
        b"GET /auth/callback?state=s&code=c HTTP/1.1\nHost: localhost\n\n".to_vec(),
        fields_header("Missing-Colon\r\n"),
        fields_header("Bad Name: value\r\n"),
        fields_header("Host : localhost\r\n"),
        fields_header("Host: localhost\r\n folded\r\n"),
        fields_header("Host: local\u{0}host\r\n"),
        fields_header("Host: local\u{7F}host\r\n"),
        fields_header("Host: local\u{01}host\r\n"),
        fields_header("X: \u{0}\r\n"),
        fields_header("X: \u{01}\r\n"),
        fields_header("X: \u{1F}\r\n"),
        fields_header("X: \u{7F}\r\n"),
    ];
    for header in invalid_headers {
        assert_decision(&header, CodexCallbackDecision::Reject(400));
    }
    let mut invalid_utf8 = default_header();
    invalid_utf8.insert(0, 0xFF);
    assert_decision(&invalid_utf8, CodexCallbackDecision::Reject(400));
    assert_decision(
        &target_header("/auth/callback?state=s&error=denied"),
        CodexCallbackDecision::ProviderError,
    );
}

#[track_caller]
fn assert_complete(result: CodexCallbackHeaderResult, expected: &[u8]) {
    assert_eq!(
        result,
        CodexCallbackHeaderResult::Complete(expected.to_vec())
    );
}

// Swift: CodexOAuthTests.swift::testCallbackHeadersAccumulateEverySplitAndEnforceInclusiveSizeLimit
#[test]
fn callback_headers_accumulate_every_split_and_enforce_inclusive_size_limit() {
    let header = default_header();
    for split in 0..header.len() {
        let mut buffer = CodexCallbackHeaders::new();
        assert_eq!(
            buffer.append(&header[..split], false),
            CodexCallbackHeaderResult::Pending,
            "split {split}"
        );
        assert_complete(buffer.append(&header[split..], false), &header);
    }
    let mut byte_buffer = CodexCallbackHeaders::new();
    for byte in &header[..header.len() - 1] {
        assert_eq!(
            byte_buffer.append(&[*byte], false),
            CodexCallbackHeaderResult::Pending
        );
    }
    assert_complete(
        byte_buffer.append(&header[header.len() - 1..], true),
        &header,
    );
    let base = fields_header("X-Padding: \r\n");
    let maximum = fields_header(&format!(
        "X-Padding: {}\r\n",
        "a".repeat(65_536 - base.len())
    ));
    assert_eq!(maximum.len(), 65_536);
    assert_complete(
        CodexCallbackHeaders::new().append(&maximum, false),
        &maximum,
    );
    let over_limit = fields_header(&format!(
        "X-Padding: {}\r\n",
        "a".repeat(65_537 - base.len())
    ));
    assert_eq!(
        CodexCallbackHeaders::new().append(&over_limit, false),
        CodexCallbackHeaderResult::Rejected
    );
    let mut fragmented_overflow = CodexCallbackHeaders::new();
    assert_eq!(
        fragmented_overflow.append(&[65; 65_536], false),
        CodexCallbackHeaderResult::Pending
    );
    assert_eq!(
        fragmented_overflow.append(&[65], false),
        CodexCallbackHeaderResult::Rejected
    );
    assert_eq!(
        CodexCallbackHeaders::new().append(&header[..header.len() - 1], true),
        CodexCallbackHeaderResult::Rejected
    );
    assert_eq!(
        CodexCallbackHeaders::new().append(&[], true),
        CodexCallbackHeaderResult::Rejected
    );
}

#[test]
fn callback_responses_are_safe_and_carry_the_login_outcome() {
    for (target, status) in [
        ("/favicon.ico?private=unrelated-value", 404),
        ("/auth/callback?state=wrong-state&code=private-code", 400),
        (
            "/auth/callback?state=s&error=denied&error_description=private-description",
            400,
        ),
        ("/auth/callback?state=s&code=c", 200),
    ] {
        let decision = CodexCallbackParser::parse(&target_header(target), "s");
        let response = String::from_utf8(decision.http_response(None)).unwrap();
        let ios_response =
            String::from_utf8(decision.http_response(Some("entrevoix://oauth"))).unwrap();
        assert_eq!(ios_response.contains("entrevoix://oauth"), status == 200);
        assert!(response.starts_with(&format!("HTTP/1.1 {status} ")));
        assert!(response.contains("\r\n\r\n"));
        for excluded in [
            "unrelated-value",
            "wrong-state",
            "private-code",
            "denied",
            "private-description",
            "state=s",
            "code=c",
        ] {
            assert!(!response.contains(excluded));
        }
        let outcome = decision.outcome();
        match status {
            200 => assert_eq!(outcome, Some(Ok("c".into()))),
            _ if target.contains("error=") => assert_eq!(
                outcome,
                Some(Err(CodexAuthenticationError::CallbackRejected))
            ),
            _ => assert_eq!(outcome, None),
        }
    }
}

// Swift: CodexOAuthTests.swift::testCallbackRejectedTrafficKeepsLoginPendingAndProviderErrorIsSafe
// Not ported: the loopback listener lifecycle stays native; the response and outcome per request are covered by callback_responses_are_safe_and_carry_the_login_outcome.
// Keep this test in each native shell's suite, against its CodexAuthorizationBrowsing implementation (127.0.0.1:1455 bind, 300 s timeout, first outcome wins).

// Swift: CodexOAuthTests.swift::testCallbackListenerBindsLoopbackAndBrowserWaitsForReady
// Not ported: binding the listener and opening the browser stay native (CodexAuthorizationBrowsing).
// Keep this test in each native shell's suite, against its CodexAuthorizationBrowsing implementation (127.0.0.1:1455 bind, 300 s timeout, first outcome wins).

// Swift: CodexOAuthTests.swift::testCallbackTerminationCleansListenerConnectionsAndTimerIdempotently
// Not ported: listener, connection and timeout cleanup stay native.
// Keep this test in each native shell's suite, against its CodexAuthorizationBrowsing implementation (127.0.0.1:1455 bind, 300 s timeout, first outcome wins).

// Swift: CodexOAuthTests.swift::testCallbackConnectionClosesAfterSendAndAcceptedOutcomeCompletesOnce
// Not ported: connection handling stays native.
// Keep this test in each native shell's suite, against its CodexAuthorizationBrowsing implementation (127.0.0.1:1455 bind, 300 s timeout, first outcome wins).

struct BrowserFake {
    urls: Mutex<Vec<Url>>,
}

#[async_trait]
impl CodexAuthorizationBrowsing for BrowserFake {
    async fn authorize(&self, url: &Url, expected_state: &str) -> Result<String, PortError> {
        self.urls.lock().unwrap().push(url.clone());
        assert_eq!(expected_state.len(), 43);
        Ok("browser-code".into())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_sends_challenge_matching_the_exchanged_verifier() {
    let server =
        TestServer::start(|_| Reply::json(200, r#"{"access_token":"a","refresh_token":"r"}"#))
            .await;
    let browser = Arc::new(BrowserFake {
        urls: Mutex::new(Vec::new()),
    });
    let authenticator = CodexBrowserAuthenticator::new(browser.clone(), token_client(&server));

    let credentials = authenticator.connect().await.unwrap();

    assert_eq!(credentials.access_token, "a");
    let url = browser.urls.lock().unwrap()[0].clone();
    let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
    let form: HashMap<String, String> = url::form_urlencoded::parse(&server.requests()[0].body)
        .into_owned()
        .collect();
    assert_eq!(form["code"], "browser-code");
    assert_eq!(form["redirect_uri"], REDIRECT);
    assert_eq!(form["code_verifier"].len(), 64);
    assert_eq!(
        query["code_challenge"],
        URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()))
    );
    assert_eq!(query["state"].len(), 43);
}

// KeychainStoreTests

/// Mirrors Swift `KeychainStore.save`: replaces the whole item; an empty map deletes it.
#[derive(Default)]
struct MemorySecretStore {
    item: Mutex<Option<HashMap<uuid::Uuid, String>>>,
    deletes: Mutex<usize>,
}

impl SecretStoring for MemorySecretStore {
    fn read(&self, ids: &[uuid::Uuid]) -> Result<HashMap<uuid::Uuid, String>, PortError> {
        let item = self.item.lock().unwrap().clone().unwrap_or_default();
        Ok(item
            .into_iter()
            .filter(|(id, _)| ids.contains(id))
            .collect())
    }

    fn save(&self, secrets: &HashMap<uuid::Uuid, String>) -> Result<(), PortError> {
        let secrets: HashMap<_, _> = secrets
            .iter()
            .filter(|(_, secret)| !secret.is_empty())
            .map(|(id, secret)| (*id, secret.clone()))
            .collect();
        if secrets.is_empty() {
            *self.deletes.lock().unwrap() += 1;
            *self.item.lock().unwrap() = None;
        } else {
            *self.item.lock().unwrap() = Some(secrets);
        }
        Ok(())
    }
}

// Swift: KeychainStoreTests.swift::testCodexCredentialVaultUsesDedicatedKeychainItemAndDeletesIt
#[tokio::test]
async fn codex_credential_vault_uses_dedicated_keychain_item_and_deletes_it() {
    let store = Arc::new(MemorySecretStore::default());
    let vault = CodexCredentialVault::new(store.clone(), CodexOAuthTokenClient::new());
    let credentials = credentials(DISTANT_FUTURE);

    vault
        .save_codex_credentials(Some(&credentials))
        .await
        .unwrap();
    assert_eq!(
        vault.read_codex_credentials().await.unwrap(),
        Some(credentials.clone())
    );
    assert!(
        store
            .item
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .contains_key(&CODEX_CREDENTIALS_SECRET_ID)
    );
    let reopened = CodexCredentialVault::new(store.clone(), CodexOAuthTokenClient::new());
    assert_eq!(
        reopened.read_codex_credentials().await.unwrap(),
        Some(credentials)
    );

    vault.save_codex_credentials(None).await.unwrap();
    assert_eq!(vault.read_codex_credentials().await.unwrap(), None);
    assert_eq!(*store.deletes.lock().unwrap(), 1);
    assert_eq!(
        vault.valid_credentials().await.unwrap_err(),
        CodexCleanupError::NotConnected.into()
    );
}

#[tokio::test]
async fn codex_credential_vault_drops_a_login_saved_after_a_newer_save() {
    let store = Arc::new(MemorySecretStore::default());
    let vault = CodexCredentialVault::new(store.clone(), CodexOAuthTokenClient::new());
    let credentials = credentials(DISTANT_FUTURE);

    let stale = vault.generation();
    vault.save_codex_credentials(None).await.unwrap();
    assert_eq!(
        vault.save_if_generation(&credentials, stale),
        Err(PortError::Cancelled)
    );
    assert_eq!(vault.read_codex_credentials().await.unwrap(), None);
    assert!(store.item.lock().unwrap().is_none());

    vault
        .save_if_generation(&credentials, vault.generation())
        .unwrap();
    assert_eq!(
        vault.read_codex_credentials().await.unwrap(),
        Some(credentials)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_credential_vault_refreshes_expired_credentials_and_persists_them() {
    let server = TestServer::start(|_| {
        Reply::json(
            200,
            r#"{"access_token":"new","refresh_token":"r2","expires_in":60}"#,
        )
    })
    .await;
    let store = Arc::new(MemorySecretStore::default());
    // The real clock, so the refreshed credentials are not already expired for the waiter.
    let client = CodexOAuthTokenClient::new().with_issuer(Url::parse(&server.url()).unwrap());
    let vault = Arc::new(CodexCredentialVault::new(store.clone(), client));
    vault
        .save_codex_credentials(Some(&credentials(0.0)))
        .await
        .unwrap();

    let (first, second) = tokio::join!(vault.valid_credentials(), vault.valid_credentials());

    assert_eq!(first.unwrap().access_token, "new");
    assert_eq!(second.unwrap().access_token, "new");
    assert_eq!(server.requests().len(), 1);
    let reopened = CodexCredentialVault::new(store, CodexOAuthTokenClient::new());
    let stored = reopened.read_codex_credentials().await.unwrap().unwrap();
    assert_eq!(stored.access_token, "new");
    assert_eq!(stored.account_id.as_deref(), Some("account-1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_credential_vault_discards_refresh_that_raced_a_disconnect() {
    let (received_tx, received_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let received_tx = Mutex::new(received_tx);
    let release_rx = Mutex::new(release_rx);
    let server = TestServer::start(move |_: &RecordedRequest| {
        received_tx.lock().unwrap().send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
        Reply::json(200, r#"{"access_token":"new","refresh_token":"r2"}"#)
    })
    .await;
    let store = Arc::new(MemorySecretStore::default());
    let vault = Arc::new(CodexCredentialVault::new(
        store.clone(),
        token_client(&server),
    ));
    vault
        .save_codex_credentials(Some(&credentials(0.0)))
        .await
        .unwrap();

    let refreshing = tokio::spawn({
        let vault = Arc::clone(&vault);
        async move { vault.valid_credentials().await }
    });
    tokio::task::spawn_blocking(move || received_rx.recv().unwrap())
        .await
        .unwrap();
    vault.save_codex_credentials(None).await.unwrap();
    release_tx.send(()).unwrap();

    assert_eq!(refreshing.await.unwrap().unwrap_err(), PortError::Cancelled);
    assert_eq!(vault.read_codex_credentials().await.unwrap(), None);
    assert!(store.item.lock().unwrap().is_none());
}
