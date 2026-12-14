use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use entrevoix_core::domain::{
    AudioUploadFormat, AuthenticationMode, PortError, ProviderConfiguration, UserFacingErrorMessage,
};
use entrevoix_core::ports::{AudioUploadEncoding, SpeechTranscribing};
use serde::Deserialize;
use uuid::Uuid;

use crate::safe_network_session::{data, is_success, safe_client, secret_header};

/// OpenAI's transcription upload limit.
pub const MAX_TRANSCRIPTION_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// Uploads a capture to an OpenAI-compatible `audio/transcriptions` endpoint.
#[derive(Clone)]
pub struct OpenAITranscriptionService {
    upload_encoder: Option<Arc<dyn AudioUploadEncoding>>,
    make_boundary: fn() -> String,
}

impl OpenAITranscriptionService {
    /// WAV captures are sent as-is; m4a/AAC uploads need `upload_encoder`.
    pub fn new(upload_encoder: Option<Arc<dyn AudioUploadEncoding>>) -> Self {
        Self {
            upload_encoder,
            make_boundary: || {
                format!(
                    "Boundary-{}",
                    Uuid::new_v4().hyphenated().to_string().to_uppercase()
                )
            },
        }
    }

    /// Replaces the multipart boundary generator, for byte-exact tests.
    pub fn with_boundary(mut self, make_boundary: fn() -> String) -> Self {
        self.make_boundary = make_boundary;
        self
    }

    async fn upload_bytes(
        &self,
        audio_path: &Path,
        format: AudioUploadFormat,
    ) -> Result<Vec<u8>, PortError> {
        match format {
            AudioUploadFormat::Wav => std::fs::read(audio_path)
                .map_err(|_| PortError::unloggable("The audio file couldn't be opened.")),
            AudioUploadFormat::M4aAac => match &self.upload_encoder {
                Some(encoder) => encoder.encode(audio_path, format).await,
                None => Err(TranscriptionError::AudioEncodingFailed.into()),
            },
        }
    }
}

#[async_trait]
impl SpeechTranscribing for OpenAITranscriptionService {
    async fn transcribe(
        &self,
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, PortError> {
        let endpoint = configuration
            .endpoint_url()
            .ok_or(TranscriptionError::InvalidEndpoint)?;
        let audio = self
            .upload_bytes(audio_path, configuration.audio_upload_format)
            .await?;
        if audio.len() > MAX_TRANSCRIPTION_UPLOAD_BYTES {
            return Err(TranscriptionError::FileTooLarge.into());
        }
        let upload = entrevoix_protocol::AudioUploadFormat::from(configuration.audio_upload_format);

        let boundary = (self.make_boundary)();
        let mut body = Vec::with_capacity(audio.len() + 1024);
        let mut append_field = |name: &str, value: &str| {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                    .as_bytes(),
            );
        };
        append_field("model", &configuration.model);
        if let Some(prompt) = prompt.filter(|prompt| !prompt.trim().is_empty()) {
            append_field("prompt", prompt);
        }
        if let Some(language) = language.filter(|language| !language.trim().is_empty()) {
            let name = if configuration.model == "gpt-transcribe" {
                "languages[]"
            } else {
                "language"
            };
            append_field(name, language);
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                upload.filename(),
                upload.mime_type()
            )
            .as_bytes(),
        );
        body.extend_from_slice(&audio);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let mut request = safe_client(configuration.timeout)?.post(endpoint).header(
            "Content-Type",
            format!("multipart/form-data; boundary={boundary}"),
        );
        match configuration.authentication {
            AuthenticationMode::Bearer => {
                if api_key.is_empty() {
                    return Err(TranscriptionError::MissingApiKey.into());
                }
                let (name, value) = secret_header("Authorization", &format!("Bearer {api_key}"))
                    .ok_or(TranscriptionError::InvalidHeader)?;
                request = request.header(name, value);
            }
            AuthenticationMode::ApiKey => {
                if api_key.is_empty() {
                    return Err(TranscriptionError::MissingApiKey.into());
                }
                let header = configuration.custom_header_name.trim();
                if header.is_empty() {
                    return Err(TranscriptionError::InvalidHeader.into());
                }
                let (name, value) =
                    secret_header(header, api_key).ok_or(TranscriptionError::InvalidHeader)?;
                request = request.header(name, value);
            }
            AuthenticationMode::None => {}
        }

        let (status, data) = data(request.body(body)).await?;
        if !is_success(status) {
            return Err(TranscriptionError::Http {
                status_code: status,
                message: serde_json::from_slice::<ApiErrorEnvelope>(&data)
                    .ok()
                    .map(|envelope| envelope.error.message),
            }
            .into());
        }
        let text = match serde_json::from_slice::<TranscriptionResponse>(&data) {
            Ok(result) => result.text.trim().to_owned(),
            Err(_) => std::str::from_utf8(&data).unwrap_or("").trim().to_owned(),
        };
        if text.is_empty() {
            return Err(TranscriptionError::EmptyResult.into());
        }
        Ok(text)
    }
}

#[derive(Deserialize)]
struct TranscriptionResponse {
    text: String,
}

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

enum TranscriptionError {
    InvalidEndpoint,
    InvalidHeader,
    MissingApiKey,
    FileTooLarge,
    AudioEncodingFailed,
    EmptyResult,
    Http {
        status_code: u16,
        message: Option<String>,
    },
}

impl From<TranscriptionError> for PortError {
    fn from(error: TranscriptionError) -> Self {
        use UserFacingErrorMessage as M;
        let message = match error {
            TranscriptionError::InvalidEndpoint => M::SttInvalidEndpoint,
            TranscriptionError::InvalidHeader => M::SttInvalidHeader,
            TranscriptionError::MissingApiKey => M::SttMissingApiKey,
            TranscriptionError::FileTooLarge => M::SttFileTooLarge,
            TranscriptionError::AudioEncodingFailed => M::SttAudioEncodingFailed,
            TranscriptionError::EmptyResult => M::SttEmptyResult,
            TranscriptionError::Http {
                status_code,
                message,
            } => {
                return PortError::failed(
                    M::SttHttp {
                        status_code,
                        provider_message: message,
                    },
                    format!("STT request failed (HTTP {status_code})."),
                );
            }
        };
        PortError::failed(message, "STT transcription failed.")
    }
}
