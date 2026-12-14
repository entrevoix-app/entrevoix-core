//! ChatGPT Codex cleanup and OAuth (PKCE). Only opening the browser and running the loopback
//! listener stay native, behind [`CodexAuthorizationBrowsing`].

mod authenticator;
mod callback;
mod cleanup_service;
mod credential_vault;
mod errors;
mod pkce;
mod token_client;

use url::Url;

pub use authenticator::{CodexAuthorizationBrowsing, CodexBrowserAuthenticator};
pub use callback::{
    CodexCallbackDecision, CodexCallbackHeaderResult, CodexCallbackHeaders, CodexCallbackParser,
};
pub use cleanup_service::CodexCleanupService;
pub use credential_vault::{CODEX_CREDENTIALS_SECRET_ID, CodexCredentialVault};
pub use errors::{CodexAuthenticationError, CodexCleanupError};
pub use token_client::CodexOAuthTokenClient;

/// Constants for the undocumented ChatGPT Codex protocol, kept together so changes to the
/// external protocol stay contained and reviewable.
pub struct CodexProtocol;

impl CodexProtocol {
    pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
    pub const ISSUER: &str = "https://auth.openai.com";
    pub const CALLBACK_PORT: u16 = 1455;
    pub const CALLBACK_PATH: &str = "/auth/callback";
    pub const RESPONSES_ENDPOINT: &str = "https://chatgpt.com/backend-api/codex/responses";

    /// `http://localhost:1455/auth/callback`, the only redirect URI registered for the client.
    pub fn redirect_uri() -> Url {
        Url::parse(&format!(
            "http://localhost:{}{}",
            Self::CALLBACK_PORT,
            Self::CALLBACK_PATH
        ))
        .expect("valid redirect URI")
    }
}
