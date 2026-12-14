use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use super::json::{upper_uuid, whole_f64};
use super::{AudioUploadFormat, CodexModel, ProviderValidationIssue};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthenticationMode {
    #[default]
    Bearer,
    ApiKey,
    None,
}

impl AuthenticationMode {
    pub const ALL: [Self; 3] = [Self::Bearer, Self::ApiKey, Self::None];
}

/// A flattened request configuration for one capability. Persisted only by schema 8;
/// every missing key decodes to its default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConfiguration {
    #[serde(default = "Uuid::new_v4", serialize_with = "upper_uuid")]
    pub id: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default, rename = "baseURL")]
    pub base_url: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub authentication: AuthenticationMode,
    #[serde(default = "default_header_name")]
    pub custom_header_name: String,
    #[serde(default = "default_timeout", serialize_with = "whole_f64")]
    pub timeout: f64,
    /// Relevant only to speech-to-text requests. Text requests ignore it.
    #[serde(default)]
    pub audio_upload_format: AudioUploadFormat,
}

fn default_header_name() -> String {
    "Authorization".to_owned()
}

fn default_timeout() -> f64 {
    60.0
}

static OPENAI_TRANSCRIPTION: LazyLock<ProviderConfiguration> = LazyLock::new(|| {
    ProviderConfiguration::new(
        "OpenAI STT",
        "https://api.openai.com/v1",
        "audio/transcriptions",
        "gpt-transcribe",
    )
});
static OPENAI_RESPONSES: LazyLock<ProviderConfiguration> = LazyLock::new(|| {
    ProviderConfiguration::new(
        "OpenAI TTT",
        "https://api.openai.com/v1",
        "responses",
        "gpt-5-mini",
    )
});

impl ProviderConfiguration {
    /// A configuration with a fresh id, bearer authentication, a 60 s timeout and WAV uploads.
    pub fn new(
        name: impl Into<String>,
        base_url: impl Into<String>,
        path: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            base_url: base_url.into(),
            path: path.into(),
            model: model.into(),
            authentication: AuthenticationMode::Bearer,
            custom_header_name: default_header_name(),
            timeout: default_timeout(),
            audio_upload_format: AudioUploadFormat::Wav,
        }
    }

    /// The default OpenAI transcription configuration. Its id is fixed for the process.
    pub fn openai_transcription() -> Self {
        OPENAI_TRANSCRIPTION.clone()
    }

    /// The default OpenAI cleanup configuration. Its id is fixed for the process.
    pub fn openai_responses() -> Self {
        OPENAI_RESPONSES.clone()
    }

    pub fn codex_responses(model: CodexModel) -> Self {
        Self {
            authentication: AuthenticationMode::None,
            ..Self::new(
                "OpenAI (Codex)",
                "https://chatgpt.com/backend-api/codex",
                "responses",
                model.raw_value(),
            )
        }
    }

    /// Joins the base URL and path, inserting `v1` before known OpenAI routes when absent.
    pub fn endpoint_url(&self) -> Option<Url> {
        let suffix = self.path.trim_matches('/');
        let mut url = Url::parse(self.base_url.trim()).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let mut base_path = url.path().trim_matches('/').to_owned();
        let known_openai_route = ["audio/transcriptions", "responses", "chat/completions"]
            .contains(&suffix.to_lowercase().as_str());
        if known_openai_route
            && !base_path.split('/').any(|part| part == "v1")
            && !base_path.ends_with(suffix)
        {
            base_path = if base_path.is_empty() {
                "v1".to_owned()
            } else {
                format!("{base_path}/v1")
            };
        }
        if !base_path.ends_with(suffix) {
            base_path = if base_path.is_empty() {
                suffix.to_owned()
            } else {
                format!("{base_path}/{suffix}")
            };
        }
        url.set_path(&format!("/{base_path}"));
        Some(url)
    }

    /// Compatibility validation for schema-8 request paths. New catalogue drafts use
    /// [`super::RemoteProviderProfile::validation_issues`].
    pub fn validation_issues(&self, api_key: &str) -> Vec<ProviderValidationIssue> {
        let mut issues = Vec::new();
        if self.endpoint_url().is_none() {
            issues.push(ProviderValidationIssue::InvalidEndpoint);
        }
        if self.model.trim().is_empty() {
            issues.push(ProviderValidationIssue::MissingModel);
        }
        if self.authentication == AuthenticationMode::ApiKey
            && self.custom_header_name.trim().is_empty()
        {
            issues.push(ProviderValidationIssue::MissingHeaderName);
        }
        if self.authentication != AuthenticationMode::None && api_key.trim().is_empty() {
            issues.push(ProviderValidationIssue::MissingApiKey);
        }
        issues
    }
}
