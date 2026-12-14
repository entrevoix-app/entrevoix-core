use async_trait::async_trait;
use entrevoix_core::application::CleanupRequest;
use entrevoix_core::domain::{
    AuthenticationMode, CleanupApiFormat, CleanupTransformationPolicy, PortError,
    ProviderConfiguration, UserFacingErrorMessage,
};
use entrevoix_core::ports::TextCleaning;
use serde::Deserialize;
use serde_json::json;

use crate::safe_network_session::{data, is_success, safe_client, secret_header};

/// Text cleanup through OpenAI's Responses or Chat Completions APIs.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpenAITextCleanupService;

impl OpenAITextCleanupService {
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
        let endpoint = configuration
            .endpoint_url()
            .ok_or(CleanupError::InvalidEndpoint)?;
        if text.trim().is_empty() {
            return Err(CleanupError::EmptyInput.into());
        }
        let cleanup_policy = prompt.trim();
        if cleanup_policy.is_empty() {
            return Err(CleanupError::EmptyPrompt.into());
        }
        let instructions = CleanupTransformationPolicy::system_instructions(language);
        let input = CleanupTransformationPolicy::input(cleanup_policy, text);

        let mut request = safe_client(configuration.timeout)?
            .post(endpoint)
            .header("Content-Type", "application/json");
        // Language codes are ASCII; an unsendable value is dropped rather than failing cleanup.
        if let Some((name, value)) =
            language.and_then(|language| secret_header("X-Text-Language", language))
        {
            request = request.header(name, value);
        }
        match configuration.authentication {
            AuthenticationMode::Bearer => {
                if api_key.is_empty() {
                    return Err(CleanupError::MissingApiKey.into());
                }
                let (name, value) = secret_header("Authorization", &format!("Bearer {api_key}"))
                    .ok_or(CleanupError::InvalidHeader)?;
                request = request.header(name, value);
            }
            AuthenticationMode::ApiKey => {
                if api_key.is_empty() {
                    return Err(CleanupError::MissingApiKey.into());
                }
                let header = configuration.custom_header_name.trim();
                if header.is_empty() {
                    return Err(CleanupError::InvalidHeader.into());
                }
                let (name, value) =
                    secret_header(header, api_key).ok_or(CleanupError::InvalidHeader)?;
                request = request.header(name, value);
            }
            AuthenticationMode::None => {}
        }
        let body = match format {
            CleanupApiFormat::Responses => json!({
                "model": configuration.model,
                "instructions": instructions,
                "input": input,
                "store": false,
            }),
            CleanupApiFormat::ChatCompletions => json!({
                "model": configuration.model,
                "messages": [
                    { "role": "system", "content": instructions },
                    { "role": "user", "content": input },
                ],
                "store": false,
            }),
            CleanupApiFormat::AnthropicMessages => return Err(CleanupError::InvalidResponse.into()),
        };

        let (status, data) = data(request.body(body.to_string())).await?;
        if !is_success(status) {
            return Err(CleanupError::Http {
                status_code: status,
                message: serde_json::from_slice::<ApiErrorEnvelope>(&data)
                    .ok()
                    .map(|envelope| envelope.error.message),
            }
            .into());
        }
        let result = match format {
            CleanupApiFormat::Responses => responses_text(&data),
            CleanupApiFormat::ChatCompletions => chat_completions_text(&data),
            CleanupApiFormat::AnthropicMessages => None,
        };
        let cleaned_result = result.as_deref().map(str::trim).unwrap_or_default();
        if cleaned_result.is_empty() {
            return Err(CleanupError::EmptyResult.into());
        }
        if CleanupTransformationPolicy::should_use_raw_transcript(
            cleaned_result,
            text,
            cleanup_policy,
            Some(instructions),
            Some(&input),
        ) {
            return Ok(text.trim().to_owned());
        }
        Ok(cleaned_result.to_owned())
    }
}

#[async_trait]
impl TextCleaning for OpenAITextCleanupService {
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

fn responses_text(data: &[u8]) -> Option<String> {
    let response: ResponsesResponse = serde_json::from_slice(data).ok()?;
    if let Some(output_text) = response.output_text.filter(|text| !text.is_empty()) {
        return Some(output_text);
    }
    let text: String = response
        .output
        .unwrap_or_default()
        .into_iter()
        .flat_map(|item| item.content.unwrap_or_default())
        .filter_map(|part| part.text)
        .collect();
    (!text.is_empty()).then_some(text)
}

fn chat_completions_text(data: &[u8]) -> Option<String> {
    let response: ChatCompletionsResponse = serde_json::from_slice(data).ok()?;
    let text: String = response
        .choices
        .into_iter()
        .filter_map(|choice| choice.message.content)
        .map(|content| match content {
            FlexibleText::Text(text) => text,
            FlexibleText::Parts(parts) => parts.into_iter().filter_map(|part| part.text).collect(),
        })
        .collect();
    (!text.is_empty()).then_some(text)
}

#[derive(Deserialize)]
struct ResponsesResponse {
    output_text: Option<String>,
    output: Option<Vec<ResponsesOutputItem>>,
}

#[derive(Deserialize)]
struct ResponsesOutputItem {
    content: Option<Vec<TextPart>>,
}

#[derive(Deserialize)]
struct ChatCompletionsResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessageResponse,
}

#[derive(Deserialize)]
struct ChatMessageResponse {
    content: Option<FlexibleText>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FlexibleText {
    Text(String),
    Parts(Vec<TextPart>),
}

#[derive(Deserialize)]
struct TextPart {
    text: Option<String>,
}

#[derive(Deserialize)]
struct ApiErrorEnvelope {
    error: ApiError,
}

#[derive(Deserialize)]
struct ApiError {
    message: String,
}

enum CleanupError {
    InvalidEndpoint,
    MissingApiKey,
    InvalidHeader,
    EmptyInput,
    EmptyPrompt,
    InvalidResponse,
    EmptyResult,
    Http {
        status_code: u16,
        message: Option<String>,
    },
}

impl From<CleanupError> for PortError {
    fn from(error: CleanupError) -> Self {
        use UserFacingErrorMessage as M;
        let message = match error {
            CleanupError::InvalidEndpoint => M::TttInvalidEndpoint,
            CleanupError::MissingApiKey => M::TttMissingApiKey,
            CleanupError::InvalidHeader => M::TttInvalidHeader,
            CleanupError::EmptyInput => M::TttEmptyInput,
            CleanupError::EmptyPrompt => M::TttEmptyPrompt,
            CleanupError::InvalidResponse => M::TttInvalidResponse,
            CleanupError::EmptyResult => M::TttEmptyResult,
            CleanupError::Http {
                status_code,
                message,
            } => {
                return PortError::failed(
                    M::TttHttp {
                        status_code,
                        provider_message: message,
                    },
                    format!("TTT request failed (HTTP {status_code})."),
                );
            }
        };
        PortError::failed(message, "TTT cleanup failed.")
    }
}
