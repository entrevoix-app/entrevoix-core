//! Codex (ChatGPT) OAuth: the shell owns the browser and loopback listener, Rust the rest.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use entrevoix_core::domain::PortError;
use entrevoix_core::ports::{CodexAuthenticating, CodexCredentialsStoring};
use entrevoix_net::{
    CODEX_CREDENTIALS_SECRET_ID, CodexAuthenticationError, CodexAuthorizationBrowsing,
    CodexBrowserAuthenticator, CodexCallbackDecision, CodexCallbackHeaderResult,
    CodexCallbackHeaders, CodexCallbackParser, CodexCredentialVault, CodexOAuthTokenClient,
    CodexProtocol,
};
use url::Url;

use crate::ports::{SecretStore, Secrets, on_runtime, on_runtime_abortable};
use crate::types::EntrevoixError;

/// Why the native half of the login failed (`CodexAuthenticationError` callback cases).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CodexAuthorizationFailure {
    #[error("Codex OAuth callback listener could not start.")]
    CallbackServerUnavailable,
    #[error("Codex OAuth callback timed out.")]
    CallbackTimedOut,
    #[error("Codex OAuth callback was rejected.")]
    CallbackRejected,
    #[error("Codex OAuth browser could not open.")]
    BrowserCouldNotOpen,
    #[error("The operation was cancelled.")]
    Cancelled,
    #[error("A native callback failed unexpectedly.")]
    Unexpected,
}

impl From<uniffi::UnexpectedUniFFICallbackError> for CodexAuthorizationFailure {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unexpected
    }
}

impl From<CodexAuthorizationFailure> for PortError {
    fn from(failure: CodexAuthorizationFailure) -> Self {
        use CodexAuthorizationFailure as F;
        let error = match failure {
            F::CallbackServerUnavailable => CodexAuthenticationError::CallbackServerUnavailable,
            F::CallbackTimedOut => CodexAuthenticationError::CallbackTimedOut,
            F::CallbackRejected | F::Unexpected => CodexAuthenticationError::CallbackRejected,
            F::BrowserCouldNotOpen => CodexAuthenticationError::BrowserCouldNotOpen,
            F::Cancelled => return PortError::Cancelled,
        };
        error.into()
    }
}

/// The native half of the login (`CodexAuthorizationBrowsing`): listen on
/// `127.0.0.1:<codex_callback_port()>`, open `authorization_url` once listening, answer each
/// connection through `CodexCallbackRequest`, and return the code of the first accepted
/// callback. Give up after 300 s with `CallbackTimedOut`.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait CodexAuthorizationBrowser: Send + Sync {
    async fn authorize(
        &self,
        authorization_url: String,
        expected_state: String,
    ) -> Result<String, CodexAuthorizationFailure>;
}

struct Browser(Arc<dyn CodexAuthorizationBrowser>);

#[async_trait]
impl CodexAuthorizationBrowsing for Browser {
    async fn authorize(
        &self,
        authorization_url: &Url,
        expected_state: &str,
    ) -> Result<String, PortError> {
        Ok(self
            .0
            .authorize(authorization_url.to_string(), expected_state.to_owned())
            .await?)
    }
}

#[uniffi::export]
pub fn codex_callback_port() -> u16 {
    CodexProtocol::CALLBACK_PORT
}

/// The secret-store id holding the Codex credentials JSON, as an uppercase UUID.
#[uniffi::export]
pub fn codex_credentials_secret_id() -> String {
    CODEX_CREDENTIALS_SECRET_ID.to_string().to_uppercase()
}

/// What the listener does after reading from one callback connection.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CodexCallbackStep {
    /// Read more bytes from this connection.
    ReadMore,
    /// Send `response` and close the connection. Then return `code` when set, fail with
    /// `CallbackRejected` when `rejected`, and otherwise keep listening.
    Respond {
        response: Vec<u8>,
        code: Option<String>,
        rejected: bool,
    },
}

/// One callback connection: accumulates the request head and decides the reply.
#[derive(uniffi::Object)]
pub struct CodexCallbackRequest {
    headers: Mutex<CodexCallbackHeaders>,
    expected_state: String,
    app_return_url: Option<String>,
}

#[uniffi::export]
impl CodexCallbackRequest {
    /// `app_return_url` lets the success page return to the app (iOS).
    #[uniffi::constructor]
    pub fn new(expected_state: String, app_return_url: Option<String>) -> Self {
        Self {
            headers: Mutex::default(),
            expected_state,
            app_return_url,
        }
    }

    pub fn append(&self, chunk: Vec<u8>, eof: bool) -> CodexCallbackStep {
        let result = self
            .headers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .append(&chunk, eof);
        let decision = match result {
            CodexCallbackHeaderResult::Pending => return CodexCallbackStep::ReadMore,
            CodexCallbackHeaderResult::Rejected => CodexCallbackDecision::Reject(400),
            CodexCallbackHeaderResult::Complete(head) => {
                CodexCallbackParser::parse(&head, &self.expected_state)
            }
        };
        let outcome = decision.outcome();
        CodexCallbackStep::Respond {
            response: decision.http_response(self.app_return_url.as_deref()),
            rejected: matches!(outcome, Some(Err(_))),
            code: outcome.and_then(Result::ok),
        }
    }
}

/// The ChatGPT account used by Codex cleanup: login, logout and token refresh.
#[derive(uniffi::Object)]
pub struct CodexAccount {
    pub(crate) vault: Arc<CodexCredentialVault>,
    authenticator: Arc<dyn CodexAuthenticating>,
    connecting: Mutex<Connecting>,
}

/// The running login: `id` grows with every `connect` and `cancel_connect`, so a login
/// that is no longer the latest can neither register itself nor save.
#[derive(Default)]
struct Connecting {
    id: u64,
    handle: Option<tokio::task::AbortHandle>,
}

#[uniffi::export(async_runtime = "tokio")]
impl CodexAccount {
    /// `store` must be dedicated to Codex: saving replaces every secret it holds.
    #[uniffi::constructor]
    pub fn new(store: Arc<dyn SecretStore>, browser: Arc<dyn CodexAuthorizationBrowser>) -> Self {
        Self::with_authenticator(
            store,
            Arc::new(CodexBrowserAuthenticator::new(
                Arc::new(Browser(browser)),
                CodexOAuthTokenClient::new(),
            )),
        )
    }

    /// Runs the browser login and stores the credentials, cancelling any earlier login.
    /// Dropping the future or `cancel_connect` cancels it with `Cancelled`, which drops the
    /// pending `authorize` call. A login that a disconnect overtook saves nothing.
    pub async fn connect(self: Arc<Self>) -> Result<(), EntrevoixError> {
        // Under the lock, so an older login can no longer save once this one read the generation.
        let (id, generation) = {
            let connecting = self.cancel_locked();
            (connecting.id, self.vault.generation())
        };
        let account = self.clone();
        let task = async move {
            let credentials = account.authenticator.connect().await?;
            let connecting = account.connecting();
            if connecting.id != id {
                return Err(EntrevoixError::Cancelled);
            }
            Ok(account.vault.save_if_generation(&credentials, generation)?)
        };
        on_runtime_abortable(task, |handle| {
            let mut connecting = self.connecting();
            if connecting.id == id {
                connecting.handle = Some(handle);
            } else {
                handle.abort();
            }
        })
        .await
    }

    /// Cancels the running `connect`, if any.
    pub fn cancel_connect(&self) {
        drop(self.cancel_locked());
    }

    pub async fn is_connected(&self) -> Result<bool, EntrevoixError> {
        let vault = self.vault.clone();
        on_runtime(async move { Ok(vault.read_codex_credentials().await?.is_some()) }).await
    }

    /// Cancels a running `connect` first, then deletes the credentials.
    pub async fn disconnect(&self) -> Result<(), EntrevoixError> {
        self.cancel_connect();
        let vault = self.vault.clone();
        on_runtime(async move { Ok(vault.save_codex_credentials(None).await?) }).await
    }
}

impl CodexAccount {
    fn with_authenticator(
        store: Arc<dyn SecretStore>,
        authenticator: Arc<dyn CodexAuthenticating>,
    ) -> Self {
        Self {
            vault: Arc::new(CodexCredentialVault::new(
                Arc::new(Secrets(store)),
                CodexOAuthTokenClient::new(),
            )),
            authenticator,
            connecting: Mutex::default(),
        }
    }

    /// Aborts the running login and retires its id; returns the still-held lock.
    fn cancel_locked(&self) -> std::sync::MutexGuard<'_, Connecting> {
        let mut connecting = self.connecting();
        connecting.id = connecting.id.wrapping_add(1);
        if let Some(handle) = connecting.handle.take() {
            handle.abort();
        }
        connecting
    }

    fn connecting(&self) -> std::sync::MutexGuard<'_, Connecting> {
        self.connecting
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_secret_id_is_the_uppercase_vault_key() {
        assert_eq!(
            codex_credentials_secret_id(),
            "636F6465-782D-6F61-7574-680000000001"
        );
    }

    #[test]
    fn callback_request_reads_until_the_head_is_complete() {
        let request = CodexCallbackRequest::new("state".into(), None);
        assert!(matches!(
            request.append(
                b"GET /auth/callback?code=abc&state=state HTTP/1.1\r\n".to_vec(),
                false
            ),
            CodexCallbackStep::ReadMore
        ));
        let CodexCallbackStep::Respond {
            response,
            code,
            rejected,
        } = request.append(b"Host: 127.0.0.1:1455\r\n\r\n".to_vec(), false)
        else {
            panic!("expected a response");
        };
        assert_eq!(code.as_deref(), Some("abc"));
        assert!(!rejected);
        assert!(response.starts_with(b"HTTP/1.1 200 OK"));
    }

    #[test]
    fn callback_request_rejects_a_truncated_head_and_keeps_listening() {
        let request = CodexCallbackRequest::new("state".into(), None);
        let CodexCallbackStep::Respond {
            code,
            rejected,
            response,
        } = request.append(b"GET / HTTP/1.1\r\n".to_vec(), true)
        else {
            panic!("expected a response");
        };
        assert_eq!((code, rejected), (None, false));
        assert!(response.starts_with(b"HTTP/1.1 400"));
    }

    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use entrevoix_core::ports::CodexCredentials;

    use crate::types::EntrevoixError;

    #[derive(Default)]
    struct StoreSpy {
        saved: Mutex<Vec<HashMap<String, String>>>,
    }

    impl StoreSpy {
        fn last_saved(&self) -> Option<CodexCredentials> {
            let saved = self.saved.lock().unwrap();
            let json = saved.last().expect("saved").values().next()?;
            Some(serde_json::from_str(json).unwrap())
        }
    }

    impl SecretStore for StoreSpy {
        fn read(&self, _: Vec<String>) -> Result<HashMap<String, String>, EntrevoixError> {
            Ok(self
                .saved
                .lock()
                .unwrap()
                .last()
                .cloned()
                .unwrap_or_default())
        }
        fn save(&self, secrets: HashMap<String, String>) -> Result<(), EntrevoixError> {
            self.saved.lock().unwrap().push(secrets);
            Ok(())
        }
    }

    struct AuthenticatorSpy(CodexCredentials);

    #[async_trait]
    impl CodexAuthenticating for AuthenticatorSpy {
        async fn connect(&self) -> Result<CodexCredentials, PortError> {
            Ok(self.0.clone())
        }
    }

    // Swift: AppStoreTests.swift::testCodexConnectionLifecyclePersistsAndRemovesCredentialsBeforeProvider
    // Provider removal ordering (credentials removed before the provider) stays in the shell.
    #[tokio::test]
    async fn codex_connection_lifecycle_persists_and_removes_credentials() {
        let credentials = CodexCredentials {
            access_token: "access".into(),
            refresh_token: "refresh".into(),
            expires_at: f64::MAX,
            account_id: None,
            compute_residency: None,
        };
        let store = Arc::new(StoreSpy::default());
        let account = Arc::new(CodexAccount::with_authenticator(
            store.clone(),
            Arc::new(AuthenticatorSpy(credentials.clone())),
        ));

        account.clone().connect().await.unwrap();
        assert!(store.last_saved() == Some(credentials.clone()));
        assert!(account.is_connected().await.unwrap());

        account.disconnect().await.unwrap();
        assert!(store.last_saved().is_none());
        assert!(!account.is_connected().await.unwrap());

        account.clone().connect().await.unwrap();
        assert!(store.last_saved() == Some(credentials));
    }

    /// Never answers; records when `authorize` starts and when its future is dropped.
    #[derive(Default)]
    struct PendingBrowser {
        started: Arc<AtomicBool>,
        dropped: Arc<AtomicBool>,
    }

    struct SetOnDrop(Arc<AtomicBool>);

    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl CodexAuthorizationBrowser for PendingBrowser {
        async fn authorize(
            &self,
            _: String,
            _: String,
        ) -> Result<String, CodexAuthorizationFailure> {
            let _guard = SetOnDrop(self.dropped.clone());
            self.started.store(true, Ordering::SeqCst);
            std::future::pending().await
        }
    }

    async fn wait_until(flag: &AtomicBool) {
        for _ in 0..200 {
            if flag.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out");
    }

    #[tokio::test]
    async fn cancel_connect_drops_the_pending_authorization_and_saves_nothing() {
        let browser = Arc::new(PendingBrowser::default());
        let store = Arc::new(StoreSpy::default());
        let account = Arc::new(CodexAccount::new(store.clone(), browser.clone()));
        let connect = tokio::spawn(account.clone().connect());
        wait_until(&browser.started).await;

        account.cancel_connect();
        assert!(matches!(
            connect.await.unwrap(),
            Err(EntrevoixError::Cancelled)
        ));
        wait_until(&browser.dropped).await;
        assert!(store.saved.lock().unwrap().is_empty());
    }

    /// Resolves only once `release` is notified.
    #[derive(Default)]
    struct GatedAuthenticator {
        started: AtomicBool,
        release: tokio::sync::Notify,
    }

    #[async_trait]
    impl CodexAuthenticating for GatedAuthenticator {
        async fn connect(&self) -> Result<CodexCredentials, PortError> {
            self.started.store(true, Ordering::SeqCst);
            self.release.notified().await;
            Ok(CodexCredentials {
                access_token: "access".into(),
                refresh_token: "refresh".into(),
                expires_at: f64::MAX,
                account_id: None,
                compute_residency: None,
            })
        }
    }

    #[tokio::test]
    async fn an_authorization_resolving_after_disconnect_saves_nothing() {
        let authenticator = Arc::new(GatedAuthenticator::default());
        let store = Arc::new(StoreSpy::default());
        let account = Arc::new(CodexAccount::with_authenticator(
            store.clone(),
            authenticator.clone(),
        ));
        let connect = tokio::spawn(account.clone().connect());
        wait_until(&authenticator.started).await;

        account.disconnect().await.unwrap();
        authenticator.release.notify_one();
        assert!(matches!(
            connect.await.unwrap(),
            Err(EntrevoixError::Cancelled)
        ));
        assert!(store.last_saved().is_none());
        assert!(!account.is_connected().await.unwrap());
    }

    #[tokio::test]
    async fn a_newer_connect_cancels_the_older_one_and_saves() {
        let authenticator = Arc::new(GatedAuthenticator::default());
        let store = Arc::new(StoreSpy::default());
        let account = Arc::new(CodexAccount::with_authenticator(
            store.clone(),
            authenticator.clone(),
        ));
        let older = tokio::spawn(account.clone().connect());
        wait_until(&authenticator.started).await;
        authenticator.started.store(false, Ordering::SeqCst);
        let newer = tokio::spawn(account.clone().connect());

        assert!(matches!(
            older.await.unwrap(),
            Err(EntrevoixError::Cancelled)
        ));
        wait_until(&authenticator.started).await;
        authenticator.release.notify_one();
        newer.await.unwrap().unwrap();
        assert!(account.is_connected().await.unwrap());
    }

    #[tokio::test]
    async fn dropping_connect_cancels_the_pending_authorization() {
        let browser = Arc::new(PendingBrowser::default());
        let account = Arc::new(CodexAccount::new(
            Arc::new(StoreSpy::default()),
            browser.clone(),
        ));
        let connect = tokio::time::timeout(Duration::from_millis(50), account.connect());
        assert!(connect.await.is_err(), "still waiting for the browser");
        for _ in 0..200 {
            if browser.dropped.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the authorize future was never dropped");
    }

    struct PanickingBrowser;

    #[async_trait]
    impl CodexAuthorizationBrowser for PanickingBrowser {
        async fn authorize(
            &self,
            _: String,
            _: String,
        ) -> Result<String, CodexAuthorizationFailure> {
            panic!("browser bug")
        }
    }

    #[tokio::test]
    async fn a_panicking_login_fails_instead_of_reporting_cancellation() {
        let account = Arc::new(CodexAccount::new(
            Arc::new(StoreSpy::default()),
            Arc::new(PanickingBrowser),
        ));
        assert!(matches!(
            account.connect().await,
            Err(EntrevoixError::Failed { .. })
        ));
    }

    #[test]
    fn browser_failures_map_to_codex_errors() {
        assert_eq!(
            PortError::from(CodexAuthorizationFailure::CallbackTimedOut),
            CodexAuthenticationError::CallbackTimedOut.into()
        );
        assert_eq!(
            PortError::from(CodexAuthorizationFailure::Cancelled),
            PortError::Cancelled
        );
    }
}
