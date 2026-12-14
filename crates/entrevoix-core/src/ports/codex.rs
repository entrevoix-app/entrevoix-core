use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::domain::PortError;

/// Seconds between 1970-01-01 and Foundation's reference date, 2001-01-01 UTC.
pub const REFERENCE_DATE_UNIX_SECONDS: f64 = 978_307_200.0;

/// Refreshable ChatGPT credentials used only by the Codex cleanup adapter. Persisted in the
/// platform keychain, never in preferences or logs; `Debug` redacts the tokens.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexCredentials {
    pub access_token: String,
    pub refresh_token: String,
    /// Seconds since 2001-01-01 UTC (Foundation `Date` encoding).
    #[serde(serialize_with = "crate::domain::json::whole_f64")]
    pub expires_at: f64,
    #[serde(rename = "accountID", default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_residency: Option<String>,
}

impl CodexCredentials {
    pub fn is_expired(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64());
        self.expires_at + REFERENCE_DATE_UNIX_SECONDS <= now
    }
}

impl fmt::Debug for CodexCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexCredentials")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .field(
                "account_id",
                &self.account_id.as_ref().map(|_| "<redacted>"),
            )
            .field("compute_residency", &self.compute_residency)
            .finish()
    }
}

#[async_trait]
pub trait CodexAuthenticating: Send + Sync {
    async fn connect(&self) -> Result<CodexCredentials, PortError>;
}

#[async_trait]
pub trait CodexCredentialsStoring: Send + Sync {
    async fn read_codex_credentials(&self) -> Result<Option<CodexCredentials>, PortError>;
    /// `None` deletes the stored credentials.
    async fn save_codex_credentials(
        &self,
        credentials: Option<&CodexCredentials>,
    ) -> Result<(), PortError>;
}

#[async_trait]
pub trait CodexAccessTokenProviding: Send + Sync {
    async fn valid_credentials(&self) -> Result<CodexCredentials, PortError>;
}
