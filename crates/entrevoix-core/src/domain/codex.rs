use serde::{Deserialize, Serialize};

/// The small model set exposed by the ChatGPT Codex provider. The backend has no stable
/// public catalogue, so availability is verified at request time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodexModel {
    #[default]
    #[serde(rename = "gpt-5.6-luna")]
    Gpt56Luna,
    #[serde(rename = "gpt-5.6-terra")]
    Gpt56Terra,
    #[serde(rename = "gpt-5.6-sol")]
    Gpt56Sol,
    #[serde(rename = "gpt-5.5")]
    Gpt55,
    #[serde(rename = "gpt-5.4")]
    Gpt54,
    #[serde(rename = "gpt-5.4-mini")]
    Gpt54Mini,
    #[serde(rename = "gpt-5.3-codex-spark")]
    Gpt53CodexSpark,
}

impl CodexModel {
    pub const ALL: [Self; 7] = [
        Self::Gpt56Luna,
        Self::Gpt56Terra,
        Self::Gpt56Sol,
        Self::Gpt55,
        Self::Gpt54,
        Self::Gpt54Mini,
        Self::Gpt53CodexSpark,
    ];

    /// The model identifier sent to the backend.
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Gpt56Luna => "gpt-5.6-luna",
            Self::Gpt56Terra => "gpt-5.6-terra",
            Self::Gpt56Sol => "gpt-5.6-sol",
            Self::Gpt55 => "gpt-5.5",
            Self::Gpt54 => "gpt-5.4",
            Self::Gpt54Mini => "gpt-5.4-mini",
            Self::Gpt53CodexSpark => "gpt-5.3-codex-spark",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexProviderProfile {
    pub model: CodexModel,
}
