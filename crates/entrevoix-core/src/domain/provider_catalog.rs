use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use url::Url;
use uuid::Uuid;

use super::json::{upper_uuid, whole_f64};
use super::{
    AudioUploadFormat, AuthenticationMode, CleanupApiFormat, CodexProviderProfile,
    ProviderConfiguration, UserFacingErrorMessage,
};

/// A stable reference to a provider stored in the user's catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "ProviderIdentifierWire", into = "ProviderIdentifierWire")]
pub enum ProviderIdentifier {
    Apple,
    Codex,
    Remote(Uuid),
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum ProviderIdentifierWire {
    Apple {},
    Codex {},
    Remote {
        #[serde(rename = "_0", serialize_with = "upper_uuid")]
        id: Uuid,
    },
}

impl From<ProviderIdentifierWire> for ProviderIdentifier {
    fn from(wire: ProviderIdentifierWire) -> Self {
        match wire {
            ProviderIdentifierWire::Apple {} => Self::Apple,
            ProviderIdentifierWire::Codex {} => Self::Codex,
            ProviderIdentifierWire::Remote { id } => Self::Remote(id),
        }
    }
}

impl From<ProviderIdentifier> for ProviderIdentifierWire {
    fn from(identifier: ProviderIdentifier) -> Self {
        match identifier {
            ProviderIdentifier::Apple => Self::Apple {},
            ProviderIdentifier::Codex => Self::Codex {},
            ProviderIdentifier::Remote(id) => Self::Remote { id },
        }
    }
}

impl ProviderIdentifier {
    /// `"apple"`, `"codex"` or the uppercase remote UUID.
    pub fn id(&self) -> String {
        match self {
            Self::Apple => "apple".to_owned(),
            Self::Codex => "codex".to_owned(),
            Self::Remote(id) => id.hyphenated().to_string().to_uppercase(),
        }
    }

    pub fn remote_id(&self) -> Option<Uuid> {
        match self {
            Self::Remote(id) => Some(*id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RemoteProviderKind {
    #[serde(rename = "openAI")]
    OpenAI,
    #[serde(rename = "openAICompatible")]
    OpenAICompatible,
    #[serde(rename = "anthropic")]
    Anthropic,
}

impl RemoteProviderKind {
    pub const ALL: [Self; 3] = [Self::OpenAI, Self::OpenAICompatible, Self::Anthropic];
}

/// Missing keys decode to the defaults below.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttCapability {
    #[serde(default = "default_stt_path")]
    pub path: String,
    #[serde(default = "default_stt_model")]
    pub model: String,
    #[serde(default)]
    pub upload_format: AudioUploadFormat,
}

fn default_stt_path() -> String {
    "audio/transcriptions".to_owned()
}

fn default_stt_model() -> String {
    "gpt-transcribe".to_owned()
}

impl Default for SttCapability {
    fn default() -> Self {
        Self {
            path: default_stt_path(),
            model: default_stt_model(),
            upload_format: AudioUploadFormat::Wav,
        }
    }
}

impl SttCapability {
    pub fn new(path: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            model: model.into(),
            upload_format: AudioUploadFormat::Wav,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TttCapability {
    pub path: String,
    pub model: String,
    pub format: CleanupApiFormat,
}

impl Default for TttCapability {
    fn default() -> Self {
        Self::new("responses", "gpt-5-mini", CleanupApiFormat::Responses)
    }
}

impl TttCapability {
    pub fn new(
        path: impl Into<String>,
        model: impl Into<String>,
        format: CleanupApiFormat,
    ) -> Self {
        Self {
            path: path.into(),
            model: model.into(),
            format,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderCapability {
    Stt,
    Ttt,
}

impl ProviderCapability {
    pub const ALL: [Self; 2] = [Self::Stt, Self::Ttt];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Stt => "stt",
            Self::Ttt => "ttt",
        }
    }
}

/// Decoding requires every key except `stt`/`ttt` and does not normalize;
/// `AppPreferences` normalizes after decoding.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProviderProfile {
    #[serde(serialize_with = "upper_uuid")]
    pub id: Uuid,
    pub kind: RemoteProviderKind,
    pub name: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub authentication: AuthenticationMode,
    pub custom_header_name: String,
    pub models_path: String,
    #[serde(serialize_with = "whole_f64")]
    pub timeout: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stt: Option<SttCapability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttt: Option<TttCapability>,
}

impl RemoteProviderProfile {
    /// A normalized profile with bearer authentication, `models` and a 60 s timeout.
    pub fn new(
        id: Uuid,
        kind: RemoteProviderKind,
        name: impl Into<String>,
        base_url: impl Into<String>,
        stt: Option<SttCapability>,
        ttt: Option<TttCapability>,
    ) -> Self {
        let mut profile = Self {
            id,
            kind,
            name: name.into(),
            base_url: base_url.into(),
            authentication: AuthenticationMode::Bearer,
            custom_header_name: "Authorization".to_owned(),
            models_path: "models".to_owned(),
            timeout: 60.0,
            stt,
            ttt,
        };
        profile.normalize_fixed_provider_fields();
        profile
    }

    /// An OpenAI profile with a fresh id named "OpenAI".
    pub fn openai() -> Self {
        Self::new(
            Uuid::new_v4(),
            RemoteProviderKind::OpenAI,
            "OpenAI",
            "https://api.openai.com/v1",
            Some(SttCapability::default()),
            Some(TttCapability::default()),
        )
    }

    /// An OpenAI-compatible speech profile with a fresh id named "OpenAI-compatible".
    pub fn compatible() -> Self {
        Self::new(
            Uuid::new_v4(),
            RemoteProviderKind::OpenAICompatible,
            "OpenAI-compatible",
            "",
            Some(SttCapability::default()),
            None,
        )
    }

    /// An Anthropic profile with a fresh id named "Anthropic".
    pub fn anthropic() -> Self {
        Self::new(
            Uuid::new_v4(),
            RemoteProviderKind::Anthropic,
            "Anthropic",
            "https://api.anthropic.com/v1",
            None,
            None,
        )
    }

    /// Locks the transport fields of the OpenAI and Anthropic presets.
    pub fn normalize_fixed_provider_fields(&mut self) {
        match self.kind {
            RemoteProviderKind::OpenAI => {
                "https://api.openai.com/v1".clone_into(&mut self.base_url);
                self.authentication = AuthenticationMode::Bearer;
                "Authorization".clone_into(&mut self.custom_header_name);
                "models".clone_into(&mut self.models_path);
                if let Some(stt) = &mut self.stt {
                    "audio/transcriptions".clone_into(&mut stt.path);
                }
                if let Some(ttt) = &mut self.ttt {
                    let path = if ttt.format == CleanupApiFormat::ChatCompletions {
                        "chat/completions"
                    } else {
                        "responses"
                    };
                    path.clone_into(&mut ttt.path);
                }
            }
            RemoteProviderKind::Anthropic => {
                "https://api.anthropic.com/v1".clone_into(&mut self.base_url);
                self.authentication = AuthenticationMode::ApiKey;
                "x-api-key".clone_into(&mut self.custom_header_name);
                self.models_path.clear();
                self.stt = None;
                let model = self
                    .ttt
                    .take()
                    .map_or_else(|| "claude-sonnet-5".to_owned(), |ttt| ttt.model);
                self.ttt = Some(TttCapability::new(
                    "messages",
                    model,
                    CleanupApiFormat::AnthropicMessages,
                ));
            }
            RemoteProviderKind::OpenAICompatible => {}
        }
    }

    pub fn configuration(&self, capability: ProviderCapability) -> Option<ProviderConfiguration> {
        let (path, model, audio_upload_format) = match capability {
            ProviderCapability::Stt => self
                .stt
                .as_ref()
                .map(|stt| (&stt.path, &stt.model, stt.upload_format))?,
            ProviderCapability::Ttt => self
                .ttt
                .as_ref()
                .map(|ttt| (&ttt.path, &ttt.model, AudioUploadFormat::Wav))?,
        };
        Some(ProviderConfiguration {
            id: self.id,
            name: self.name.clone(),
            base_url: self.base_url.clone(),
            path: path.clone(),
            model: model.clone(),
            authentication: self.authentication,
            custom_header_name: self.custom_header_name.clone(),
            timeout: self.timeout,
            audio_upload_format,
        })
    }

    pub fn validation_issues(
        &self,
        api_key: &str,
        existing_names: &[String],
    ) -> Vec<ProviderValidationIssue> {
        let mut issues = Vec::new();
        let normalized_name = self.name.trim();
        if normalized_name.is_empty() {
            issues.push(ProviderValidationIssue::MissingName);
        }
        // Swift `caseInsensitiveCompare`: full case folding over canonically equivalent strings.
        let folded_name: String = normalized_name.nfd().collect();
        if existing_names
            .iter()
            .any(|name| unicase::eq(name.nfd().collect::<String>().as_str(), &folded_name))
        {
            issues.push(ProviderValidationIssue::DuplicateName);
        }
        if !is_url_reference(self.base_url.trim()) {
            issues.push(ProviderValidationIssue::InvalidEndpoint);
        }
        if self.stt.is_none() && self.ttt.is_none() {
            issues.push(ProviderValidationIssue::MissingCapability);
        }
        let routes = self.stt.iter().map(|stt| (&stt.path, &stt.model));
        for (path, model) in routes.chain(self.ttt.iter().map(|ttt| (&ttt.path, &ttt.model))) {
            if path.trim().is_empty() {
                issues.push(ProviderValidationIssue::MissingRoute);
            }
            if model.trim().is_empty() {
                issues.push(ProviderValidationIssue::MissingModel);
            }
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

/// Mirrors `URLComponents(string:)?.url != nil`, which percent-encodes stray characters and
/// accepts relative references, so only structurally broken absolute URLs fail.
fn is_url_reference(value: &str) -> bool {
    !matches!(Url::parse(value), Err(error) if error != url::ParseError::RelativeUrlWithoutBase)
}

// Catalogues hold a handful of entries; boxing the profile would only complicate matching.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "CatalogEntryWire", into = "CatalogEntryWire")]
pub enum ProviderCatalogEntry {
    Apple,
    Codex(CodexProviderProfile),
    Remote(RemoteProviderProfile),
}

#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum CatalogEntryWire {
    Apple {},
    Codex {
        #[serde(rename = "_0")]
        profile: CodexProviderProfile,
    },
    Remote {
        #[serde(rename = "_0")]
        profile: RemoteProviderProfile,
    },
}

impl From<CatalogEntryWire> for ProviderCatalogEntry {
    fn from(wire: CatalogEntryWire) -> Self {
        match wire {
            CatalogEntryWire::Apple {} => Self::Apple,
            CatalogEntryWire::Codex { profile } => Self::Codex(profile),
            CatalogEntryWire::Remote { profile } => Self::Remote(profile),
        }
    }
}

impl From<ProviderCatalogEntry> for CatalogEntryWire {
    fn from(entry: ProviderCatalogEntry) -> Self {
        match entry {
            ProviderCatalogEntry::Apple => Self::Apple {},
            ProviderCatalogEntry::Codex(profile) => Self::Codex { profile },
            ProviderCatalogEntry::Remote(profile) => Self::Remote { profile },
        }
    }
}

impl ProviderCatalogEntry {
    pub fn id(&self) -> ProviderIdentifier {
        match self {
            Self::Apple => ProviderIdentifier::Apple,
            Self::Codex(_) => ProviderIdentifier::Codex,
            Self::Remote(profile) => ProviderIdentifier::Remote(profile.id),
        }
    }

    pub fn remote_profile(&self) -> Option<&RemoteProviderProfile> {
        match self {
            Self::Remote(profile) => Some(profile),
            _ => None,
        }
    }

    pub fn codex_profile(&self) -> Option<&CodexProviderProfile> {
        match self {
            Self::Codex(profile) => Some(profile),
            _ => None,
        }
    }

    pub fn supports_stt(&self) -> bool {
        match self {
            Self::Apple => true,
            Self::Codex(_) => false,
            Self::Remote(profile) => profile.stt.is_some(),
        }
    }

    pub fn supports_ttt(&self) -> bool {
        match self {
            Self::Apple | Self::Codex(_) => true,
            Self::Remote(profile) => profile.ttt.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderUnavailabilityReason {
    MissingConfiguration,
    MissingApiKey,
    InvalidEndpoint,
    UnsupportedDevice,
    AppleIntelligenceDisabled,
    ModelNotReady,
    UnsupportedLocale,
    SpeechAssetsRequired,
    SpeechAssetsUnavailable,
    PreparationFailed,
}

impl ProviderUnavailabilityReason {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::MissingConfiguration => "missingConfiguration",
            Self::MissingApiKey => "missingAPIKey",
            Self::InvalidEndpoint => "invalidEndpoint",
            Self::UnsupportedDevice => "unsupportedDevice",
            Self::AppleIntelligenceDisabled => "appleIntelligenceDisabled",
            Self::ModelNotReady => "modelNotReady",
            Self::UnsupportedLocale => "unsupportedLocale",
            Self::SpeechAssetsRequired => "speechAssetsRequired",
            Self::SpeechAssetsUnavailable => "speechAssetsUnavailable",
            Self::PreparationFailed => "preparationFailed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderAvailability {
    Available,
    Unavailable(ProviderUnavailabilityReason),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProviderPreparationState {
    Checking,
    Unsupported,
    DownloadRequired,
    Downloading { progress: Option<f64> },
    Ready,
    Failed,
}

/// `Display` is the log-safe message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Apple {} unavailable ({}).", capability.raw_value(), reason.raw_value())]
pub struct ProviderUnavailableError {
    pub capability: ProviderCapability,
    pub reason: ProviderUnavailabilityReason,
}

impl ProviderUnavailableError {
    pub fn user_facing_message(&self) -> UserFacingErrorMessage {
        "The selected Apple model is unavailable.".into()
    }

    pub fn log_message(&self) -> String {
        self.to_string()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderValidationIssue {
    MissingName,
    DuplicateName,
    InvalidEndpoint,
    MissingCapability,
    MissingRoute,
    MissingModel,
    MissingHeaderName,
    MissingApiKey,
}
