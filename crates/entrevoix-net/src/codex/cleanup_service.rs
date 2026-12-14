use std::sync::Arc;

use async_trait::async_trait;
use entrevoix_core::application::{CleanupRequest, CleanupTarget};
use entrevoix_core::domain::{
    CleanupApiFormat, CleanupTransformationPolicy, PortError, ProviderConfiguration,
};
use entrevoix_core::ports::{CodexAccessTokenProviding, TextCleaning};
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{CodexCleanupError, CodexProtocol};
use crate::safe_network_session::{data, decoding_error, is_success, safe_client, secret_header};

/// Cleanup through the ChatGPT Codex Responses backend with the user's ChatGPT credentials.
pub struct CodexCleanupService {
    credentials_provider: Option<Arc<dyn CodexAccessTokenProviding>>,
    endpoint: Url,
}

impl CodexCleanupService {
    pub fn new(credentials_provider: Option<Arc<dyn CodexAccessTokenProviding>>) -> Self {
        Self {
            credentials_provider,
            endpoint: Url::parse(CodexProtocol::RESPONSES_ENDPOINT).expect("valid endpoint"),
        }
    }

    /// Points the service at another Responses endpoint; used by tests.
    pub fn with_endpoint(mut self, endpoint: Url) -> Self {
        self.endpoint = endpoint;
        self
    }
}

#[derive(Deserialize)]
struct ResponsesResponse {
    output_text: Option<String>,
    output: Option<Vec<OutputItem>>,
}

#[derive(Deserialize)]
struct OutputItem {
    content: Option<Vec<ContentPart>>,
}

#[derive(Deserialize)]
struct ContentPart {
    text: Option<String>,
}

#[derive(Deserialize)]
struct ErrorEnvelope {
    error: ErrorBody,
}

#[derive(Deserialize)]
struct ErrorBody {
    message: String,
}

#[async_trait]
impl TextCleaning for CodexCleanupService {
    async fn clean(
        &self,
        _text: &str,
        _configuration: &ProviderConfiguration,
        _api_key: &str,
        _format: CleanupApiFormat,
        _prompt: &str,
    ) -> Result<String, PortError> {
        Err(CodexCleanupError::InvalidRequest.into())
    }

    async fn clean_request(
        &self,
        text: &str,
        request: &CleanupRequest,
    ) -> Result<String, PortError> {
        if request.target != CleanupTarget::Codex {
            return Err(CodexCleanupError::InvalidRequest.into());
        }
        let credentials_provider = self
            .credentials_provider
            .as_ref()
            .ok_or(CodexCleanupError::NotConnected)?;
        if text.trim().is_empty() {
            return Err(CodexCleanupError::EmptyInput.into());
        }
        let policy = request.prompt.trim();
        if policy.is_empty() {
            return Err(CodexCleanupError::EmptyPrompt.into());
        }
        let language = request.language.as_deref();
        let instructions = CleanupTransformationPolicy::system_instructions(language);
        let input = CleanupTransformationPolicy::input(policy, text);

        let credentials = credentials_provider.valid_credentials().await?;
        // A token that is not a valid header value is corrupt; reconnecting replaces it.
        let (name, value) = secret_header(
            "Authorization",
            &format!("Bearer {}", credentials.access_token),
        )
        .ok_or(CodexCleanupError::NotConnected)?;
        let mut http_request = safe_client(request.configuration.timeout)?
            .post(self.endpoint.clone())
            .header("Content-Type", "application/json")
            .header(name, value)
            .header("originator", "opencode")
            .header("User-Agent", "Entrevoix");
        // Optional routing headers are dropped rather than failing cleanup when unsendable.
        let non_empty = |value: &Option<String>| value.clone().filter(|value| !value.is_empty());
        let optional_headers = [
            ("X-Text-Language", request.language.clone()),
            ("ChatGPT-Account-Id", non_empty(&credentials.account_id)),
            (
                "x-openai-internal-codex-residency",
                non_empty(&credentials.compute_residency),
            ),
        ];
        for (name, value) in optional_headers {
            if let Some((name, value)) = value.and_then(|value| secret_header(name, &value)) {
                http_request = http_request.header(name, value);
            }
        }
        let body = json!({
            "model": request.configuration.model,
            "instructions": instructions,
            "input": input,
            "store": false,
        });

        let (status, data) = data(http_request.body(body.to_string())).await?;
        if !is_success(status) {
            return Err(CodexCleanupError::Http {
                status_code: status,
                message: serde_json::from_slice::<ErrorEnvelope>(&data)
                    .ok()
                    .map(|envelope| envelope.error.message),
            }
            .into());
        }
        let result = decode_text(&data)?;
        let result = result.trim();
        if result.is_empty() {
            return Err(CodexCleanupError::EmptyResult.into());
        }
        if CleanupTransformationPolicy::should_use_raw_transcript(
            result,
            text,
            policy,
            Some(instructions),
            Some(&input),
        ) {
            return Ok(text.trim().to_owned());
        }
        Ok(result.to_owned())
    }
}

fn decode_text(data: &[u8]) -> Result<String, PortError> {
    let response: ResponsesResponse = serde_json::from_slice(data).map_err(|_| decoding_error())?;
    if let Some(output_text) = response.output_text.filter(|text| !text.is_empty()) {
        return Ok(output_text);
    }
    let result: String = response
        .output
        .unwrap_or_default()
        .into_iter()
        .flat_map(|item| item.content.unwrap_or_default())
        .filter_map(|part| part.text)
        .collect();
    if result.is_empty() {
        return Err(CodexCleanupError::EmptyResult.into());
    }
    Ok(result)
}
