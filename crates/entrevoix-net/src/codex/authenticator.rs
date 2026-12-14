use std::sync::Arc;

use async_trait::async_trait;
use entrevoix_core::domain::PortError;
use entrevoix_core::ports::{CodexAuthenticating, CodexCredentials};
use url::Url;

use super::{CodexOAuthTokenClient, CodexProtocol, pkce};

/// The native half of the login: browser and loopback listener.
#[async_trait]
pub trait CodexAuthorizationBrowsing: Send + Sync {
    /// Listens on `127.0.0.1:1455` (`CodexProtocol::CALLBACK_PORT`), opens `authorization_url`
    /// once the listener is ready, answers each connection with
    /// `CodexCallbackParser::parse(head, expected_state).http_response(..)` and returns the code
    /// of the first accepted callback. Fails with a callback [`CodexAuthenticationError`]
    /// (timed out after 300 s, listener unavailable, browser could not open, provider error)
    /// or `PortError::Cancelled`.
    ///
    /// [`CodexAuthenticationError`]: super::CodexAuthenticationError
    async fn authorize(
        &self,
        authorization_url: &Url,
        expected_state: &str,
    ) -> Result<String, PortError>;
}

pub struct CodexBrowserAuthenticator {
    token_client: CodexOAuthTokenClient,
    browser: Arc<dyn CodexAuthorizationBrowsing>,
}

impl CodexBrowserAuthenticator {
    pub fn new(
        browser: Arc<dyn CodexAuthorizationBrowsing>,
        token_client: CodexOAuthTokenClient,
    ) -> Self {
        Self {
            token_client,
            browser,
        }
    }
}

#[async_trait]
impl CodexAuthenticating for CodexBrowserAuthenticator {
    async fn connect(&self) -> Result<CodexCredentials, PortError> {
        let verifier = pkce::verifier();
        let state = pkce::random_value(43);
        let redirect_uri = CodexProtocol::redirect_uri();
        let url =
            self.token_client
                .authorization_url(&redirect_uri, &pkce::challenge(&verifier), &state);
        let code = self.browser.authorize(&url, &state).await?;
        self.token_client
            .exchange(&code, &redirect_uri, &verifier)
            .await
    }
}
