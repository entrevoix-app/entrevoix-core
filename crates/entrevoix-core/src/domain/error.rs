use super::ProviderUnavailableError;

/// A stable, localizable description for an error shown in Entrevoix's UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserFacingErrorMessage {
    RecordingCouldNotStart,
    SttInvalidEndpoint,
    SttInvalidHeader,
    SttMissingApiKey,
    SttFileTooLarge,
    SttAudioEncodingFailed,
    SttInvalidResponse,
    SttEmptyResult,
    SttHttp {
        status_code: u16,
        provider_message: Option<String>,
    },
    TttInvalidEndpoint,
    TttMissingApiKey,
    TttInvalidHeader,
    TttEmptyInput,
    TttEmptyPrompt,
    TttInvalidResponse,
    TttEmptyResult,
    TttHttp {
        status_code: u16,
        provider_message: Option<String>,
    },
    CodexNotConnected,
    CodexInvalidRequest,
    CodexConnectionFailed,
    Verbatim(String),
}

impl From<&str> for UserFacingErrorMessage {
    fn from(value: &str) -> Self {
        Self::Verbatim(value.to_owned())
    }
}

impl From<String> for UserFacingErrorMessage {
    fn from(value: String) -> Self {
        Self::Verbatim(value)
    }
}

/// Written to the diagnostic log when an error carries no log-safe details.
pub const UNEXPORTABLE_ERROR_LOG_MESSAGE: &str = "Operation failed with no exportable details.";

/// The error every fallible port returns. It replaces Swift's `any Error` together with the
/// `UserFacingErrorProviding` and `LogSafeError` protocols, which Rust cannot downcast to.
///
/// `Display` is log-safe: it never shows `message`, which may echo provider payloads.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum PortError {
    /// The operation was cancelled (Swift `CancellationError`).
    #[error("{UNEXPORTABLE_ERROR_LOG_MESSAGE}")]
    Cancelled,
    #[error(transparent)]
    ProviderUnavailable(#[from] ProviderUnavailableError),
    #[error("{}", log_message.as_deref().unwrap_or(UNEXPORTABLE_ERROR_LOG_MESSAGE))]
    Failed {
        message: UserFacingErrorMessage,
        /// `None` when the error has no details that are safe to log.
        log_message: Option<String>,
    },
}

impl PortError {
    pub fn failed(
        message: impl Into<UserFacingErrorMessage>,
        log_message: impl Into<String>,
    ) -> Self {
        Self::Failed {
            message: message.into(),
            log_message: Some(log_message.into()),
        }
    }

    /// An error with nothing safe to log; `message` is shown to the user only.
    pub fn unloggable(message: impl Into<UserFacingErrorMessage>) -> Self {
        Self::Failed {
            message: message.into(),
            log_message: None,
        }
    }

    /// Swift `userFacingMessage(for:)`.
    pub fn user_facing_message(&self) -> UserFacingErrorMessage {
        match self {
            Self::Cancelled => "The operation was cancelled.".into(),
            Self::ProviderUnavailable(error) => error.user_facing_message(),
            Self::Failed { message, .. } => message.clone(),
        }
    }

    /// Swift `safeLogMessage(for:)`.
    pub fn safe_log_message(&self) -> String {
        self.to_string()
    }
}
