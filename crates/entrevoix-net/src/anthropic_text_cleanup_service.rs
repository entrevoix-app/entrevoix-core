use async_trait::async_trait;
use entrevoix_core::application::CleanupRequest;
use entrevoix_core::domain::{
    CleanupApiFormat, CleanupTransformationPolicy, PortError, ProviderConfiguration,
    UserFacingErrorMessage,
};
use entrevoix_core::ports::TextCleaning;
use serde::Deserialize;
use serde_json::json;

use crate::safe_network_session::{data, decoding_error, is_success, safe_client, secret_header};

/// Text cleanup through Anthropic's Messages API.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnthropicTextCleanupService;

impl AnthropicTextCleanupService {
    pub fn new() -> Self {
        Self
    }

    async fn clean_text(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
        language: Option<&str>,
    ) -> Result<String, PortError> {
        if format != CleanupApiFormat::AnthropicMessages {
            return Err(AnthropicCleanupError::InvalidFormat.into());
        }
        let endpoint = configuration
            .endpoint_url()
            .ok_or(AnthropicCleanupError::InvalidEndpoint)?;
        if text.trim().is_empty() {
            return Err(AnthropicCleanupError::EmptyInput.into());
        }
        let cleanup_policy = prompt.trim();
        if cleanup_policy.is_empty() {
            return Err(AnthropicCleanupError::EmptyPrompt.into());
        }
        let key = api_key.trim();
        if key.is_empty() {
            return Err(AnthropicCleanupError::MissingApiKey.into());
        }

        let instructions = CleanupTransformationPolicy::system_instructions(language);
        let input = CleanupTransformationPolicy::input(cleanup_policy, text);
        let (name, value) =
            secret_header("x-api-key", key).ok_or(AnthropicCleanupError::MissingApiKey)?;
        let mut request = safe_client(configuration.timeout)?
            .post(endpoint)
            .header("Content-Type", "application/json")
            .header(name, value)
            .header("anthropic-version", "2023-06-01");
        // Language codes are ASCII; an unsendable value is dropped rather than failing cleanup.
        if let Some((name, value)) =
            language.and_then(|language| secret_header("X-Text-Language", language))
        {
            request = request.header(name, value);
        }
        let body = json!({
            "model": configuration.model,
            "max_tokens": 4_096,
            "system": instructions,
            "messages": [{ "role": "user", "content": input }],
        });

        let (status, data) = data(request.body(body.to_string())).await?;
        if !is_success(status) {
            return Err(AnthropicCleanupError::Http {
                status_code: status,
                message: serde_json::from_slice::<ErrorEnvelope>(&data)
                    .ok()
                    .and_then(|envelope| envelope.error.message),
            }
            .into());
        }

        let response: MessagesResponse =
            serde_json::from_slice(&data).map_err(|_| decoding_error())?;
        let result: String = response
            .content
            .into_iter()
            .filter(|block| block.kind == "text")
            .filter_map(|block| block.text)
            .collect();
        let result = result.trim();
        if result.is_empty() {
            return Err(AnthropicCleanupError::EmptyResult.into());
        }
        if CleanupTransformationPolicy::should_use_raw_transcript(
            result,
            text,
            cleanup_policy,
            Some(instructions),
            Some(&input),
        ) {
            return Ok(text.trim().to_owned());
        }
        Ok(result.to_owned())
    }
}

#[async_trait]
impl TextCleaning for AnthropicTextCleanupService {
    async fn clean(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Result<String, PortError> {
        self.clean_text(text, configuration, api_key, format, prompt, None)
            .await
    }

    async fn clean_request(
        &self,
        text: &str,
        request: &CleanupRequest,
    ) -> Result<String, PortError> {
        self.clean_text(
            text,
            &request.configuration,
            &request.api_key,
            request.format,
            &request.prompt,
            request.language.as_deref(),
        )
        .await
    }
}

#[derive(Deserialize)]
struct MessagesResponse {
    content: Vec<ContentBlock>,
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(rename = "type")]
    kind: String,
    text: Option<String>,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    message: Option<String>,
}

enum AnthropicCleanupError {
    InvalidFormat,
    InvalidEndpoint,
    MissingApiKey,
    EmptyInput,
    EmptyPrompt,
    EmptyResult,
    Http {
        status_code: u16,
        message: Option<String>,
    },
}

impl From<AnthropicCleanupError> for PortError {
    fn from(error: AnthropicCleanupError) -> Self {
        use AnthropicCleanupError as E;
        use UserFacingErrorMessage as M;
        let message = match error {
            E::InvalidFormat | E::InvalidEndpoint => M::TttInvalidEndpoint,
            E::MissingApiKey => M::TttMissingApiKey,
            E::EmptyInput => M::TttEmptyInput,
            E::EmptyPrompt => M::TttEmptyPrompt,
            E::EmptyResult => M::TttEmptyResult,
            E::Http {
                status_code,
                message,
            } => {
                return PortError::failed(
                    M::TttHttp {
                        status_code,
                        provider_message: message,
                    },
                    format!("Anthropic cleanup request failed (HTTP {status_code})."),
                );
            }
        };
        PortError::failed(message, "Anthropic cleanup failed.")
    }
}
