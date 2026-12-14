use entrevoix_core::domain::{PortError, UserFacingErrorMessage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexAuthenticationError {
    CallbackServerUnavailable,
    CallbackTimedOut,
    CallbackRejected,
    BrowserCouldNotOpen,
    TokenExchangeFailed(u16),
    RefreshFailed(u16),
    MalformedTokenResponse,
}

impl CodexAuthenticationError {
    pub fn log_message(self) -> String {
        match self {
            Self::CallbackServerUnavailable => {
                "Codex OAuth callback listener could not start.".into()
            }
            Self::CallbackTimedOut => "Codex OAuth callback timed out.".into(),
            Self::CallbackRejected => "Codex OAuth callback was rejected.".into(),
            Self::BrowserCouldNotOpen => "Codex OAuth browser could not open.".into(),
            Self::TokenExchangeFailed(status) => {
                format!("Codex OAuth token exchange failed (HTTP {status}).")
            }
            Self::RefreshFailed(status) => {
                format!("Codex OAuth token refresh failed (HTTP {status}).")
            }
            Self::MalformedTokenResponse => {
                "Codex OAuth returned an invalid token response.".into()
            }
        }
    }
}

impl From<CodexAuthenticationError> for PortError {
    fn from(error: CodexAuthenticationError) -> Self {
        PortError::failed(
            UserFacingErrorMessage::CodexConnectionFailed,
            error.log_message(),
        )
    }
}

/// Swift's `invalidResponse` (a non-HTTP response) cannot happen with reqwest, so it is absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodexCleanupError {
    NotConnected,
    InvalidRequest,
    EmptyInput,
    EmptyPrompt,
    EmptyResult,
    Http {
        status_code: u16,
        message: Option<String>,
    },
}

impl From<CodexCleanupError> for PortError {
    fn from(error: CodexCleanupError) -> Self {
        let log_message = match &error {
            CodexCleanupError::NotConnected => {
                "Codex cleanup requested without ChatGPT credentials.".to_owned()
            }
            CodexCleanupError::Http { status_code, .. } => {
                format!("Codex cleanup failed (HTTP {status_code}).")
            }
            _ => "Codex cleanup failed.".to_owned(),
        };
        let message = match error {
            CodexCleanupError::NotConnected => UserFacingErrorMessage::CodexNotConnected,
            CodexCleanupError::InvalidRequest => UserFacingErrorMessage::CodexInvalidRequest,
            CodexCleanupError::EmptyInput => UserFacingErrorMessage::TttEmptyInput,
            CodexCleanupError::EmptyPrompt => UserFacingErrorMessage::TttEmptyPrompt,
            CodexCleanupError::EmptyResult => UserFacingErrorMessage::TttEmptyResult,
            CodexCleanupError::Http {
                status_code,
                message,
            } => UserFacingErrorMessage::TttHttp {
                status_code,
                provider_message: message,
            },
        };
        PortError::failed(message, log_message)
    }
}
