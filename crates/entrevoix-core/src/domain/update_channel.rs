use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UpdateChannel {
    #[default]
    #[serde(rename = "stable")]
    Stable,
    #[serde(rename = "rc")]
    ReleaseCandidate,
    #[serde(rename = "dev")]
    Development,
}

impl UpdateChannel {
    pub const ALL: [Self; 3] = [Self::Stable, Self::ReleaseCandidate, Self::Development];

    /// The channel name used in Sparkle appcast items; stable has none.
    pub fn sparkle_channel_name(self) -> Option<&'static str> {
        match self {
            Self::Stable => None,
            Self::ReleaseCandidate => Some("rc"),
            Self::Development => Some("dev"),
        }
    }

    /// Higher values represent less conservative update choices.
    pub fn risk_level(self) -> u8 {
        match self {
            Self::Stable => 0,
            Self::ReleaseCandidate => 1,
            Self::Development => 2,
        }
    }

    pub fn requires_confirmation(self, before_changing_from: Self) -> bool {
        self.risk_level() > before_changing_from.risk_level()
    }
}
