//! Core values as they cross the FFI. Enums whose fields are all FFI-safe are declared as
//! remote types; the others (they hold `usize`) get mirrors with `From` impls.

use std::fmt;

use entrevoix_core::application::{self as app, ConnectionTestEvent};
use entrevoix_core::domain::{
    self as d, AudioInputStartResult, AudioUploadFormat, CleanupPromptImportError,
    CleanupPromptValidationError, CleanupWorkflowValidationError, OutputMode, PortError,
    ProviderCapability, ProviderUnavailabilityReason, ProviderUnavailableError,
    ProviderValidationIssue, RemoteProviderKind, TextDeliveryResult, UpdateChannel,
    UserFacingErrorMessage,
};
use entrevoix_core::ports::AudioCaptureTrimResult as CoreTrimResult;

#[uniffi::remote(Enum)]
pub enum ProviderCapability {
    Stt,
    Ttt,
}

#[uniffi::remote(Enum)]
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

#[uniffi::remote(Enum)]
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

#[uniffi::remote(Enum)]
pub enum RemoteProviderKind {
    OpenAI,
    OpenAICompatible,
    Anthropic,
}

#[uniffi::remote(Enum)]
pub enum UpdateChannel {
    Stable,
    ReleaseCandidate,
    Development,
}

#[uniffi::remote(Enum)]
pub enum OutputMode {
    Clipboard,
    Paste,
}

#[uniffi::remote(Enum)]
pub enum AudioUploadFormat {
    Wav,
    M4aAac,
}

#[uniffi::remote(Enum)]
pub enum AudioInputStartResult {
    RequestedInput,
    FellBackToSystemDefault,
}

#[uniffi::remote(Enum)]
pub enum TextDeliveryResult {
    Copied,
    Inserted,
    FallbackCopied { reason: String },
    SecureFieldCopied,
}

#[uniffi::remote(Enum)]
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

/// The audio input for the next recording, as `AudioInputSelection`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AudioInput {
    SystemDefault,
    Device { uid: String, name: String },
}

impl From<d::AudioInputSelection> for AudioInput {
    fn from(selection: d::AudioInputSelection) -> Self {
        match selection {
            d::AudioInputSelection::SystemDefault => Self::SystemDefault,
            d::AudioInputSelection::Device(device) => Self::Device {
                uid: device.uid,
                name: device.name,
            },
        }
    }
}

/// The error every fallible export and foreign port uses: `PortError` plus invalid JSON.
/// `Display` is log-safe.
#[derive(Clone, Debug, PartialEq, uniffi::Error)]
pub enum EntrevoixError {
    Cancelled,
    ProviderUnavailable {
        capability: ProviderCapability,
        reason: ProviderUnavailabilityReason,
    },
    Failed {
        message: UserFacingErrorMessage,
        /// `None` when nothing is safe to log.
        log_message: Option<String>,
    },
    /// A JSON argument did not decode as the expected Entrevoix value.
    InvalidJson,
}

impl std::error::Error for EntrevoixError {}

impl fmt::Display for EntrevoixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson => f.write_str("The JSON data is invalid."),
            other => PortError::from(other.clone()).fmt(f),
        }
    }
}

impl From<PortError> for EntrevoixError {
    fn from(error: PortError) -> Self {
        match error {
            PortError::Cancelled => Self::Cancelled,
            PortError::ProviderUnavailable(ProviderUnavailableError { capability, reason }) => {
                Self::ProviderUnavailable { capability, reason }
            }
            PortError::Failed {
                message,
                log_message,
            } => Self::Failed {
                message,
                log_message,
            },
        }
    }
}

impl From<EntrevoixError> for PortError {
    fn from(error: EntrevoixError) -> Self {
        match error {
            EntrevoixError::Cancelled => Self::Cancelled,
            EntrevoixError::ProviderUnavailable { capability, reason } => {
                Self::ProviderUnavailable(ProviderUnavailableError { capability, reason })
            }
            EntrevoixError::Failed {
                message,
                log_message,
            } => Self::Failed {
                message,
                log_message,
            },
            EntrevoixError::InvalidJson => Self::unloggable("The JSON data is invalid."),
        }
    }
}

impl From<serde_json::Error> for EntrevoixError {
    fn from(_: serde_json::Error) -> Self {
        // serde messages can quote the payload, which may hold prompts or keys.
        Self::InvalidJson
    }
}

/// A foreign implementation panicked or threw an undeclared error.
impl From<uniffi::UnexpectedUniFFICallbackError> for EntrevoixError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::unexpected("A native callback failed unexpectedly.")
    }
}

impl EntrevoixError {
    pub(crate) fn unexpected(log_message: &str) -> Self {
        Self::Failed {
            message: UserFacingErrorMessage::Verbatim("An unexpected error occurred.".into()),
            log_message: Some(log_message.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CleanupPromptValidationFailure {
    #[error("The prompt name is empty.")]
    EmptyName,
    #[error("Another prompt already uses this name.")]
    DuplicateName,
    #[error("The prompt instructions are empty.")]
    EmptyInstructions,
    #[error("The prompt icon is not supported.")]
    InvalidIcon,
    #[error("The JSON data is invalid.")]
    InvalidJson,
}

impl From<CleanupPromptValidationError> for CleanupPromptValidationFailure {
    fn from(error: CleanupPromptValidationError) -> Self {
        match error {
            CleanupPromptValidationError::EmptyName => Self::EmptyName,
            CleanupPromptValidationError::DuplicateName => Self::DuplicateName,
            CleanupPromptValidationError::EmptyInstructions => Self::EmptyInstructions,
            CleanupPromptValidationError::InvalidIcon => Self::InvalidIcon,
        }
    }
}

impl From<serde_json::Error> for CleanupPromptValidationFailure {
    fn from(_: serde_json::Error) -> Self {
        Self::InvalidJson
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CleanupWorkflowValidationFailure {
    #[error("The workflow name is empty.")]
    EmptyName,
    #[error("Another workflow already uses this name.")]
    DuplicateName,
    #[error("The workflow has no steps.")]
    EmptyWorkflow,
    #[error("The workflow references a missing prompt.")]
    MissingPrompt,
    #[error("The JSON data is invalid.")]
    InvalidJson,
}

impl From<CleanupWorkflowValidationError> for CleanupWorkflowValidationFailure {
    fn from(error: CleanupWorkflowValidationError) -> Self {
        match error {
            CleanupWorkflowValidationError::EmptyName => Self::EmptyName,
            CleanupWorkflowValidationError::DuplicateName => Self::DuplicateName,
            CleanupWorkflowValidationError::EmptyWorkflow => Self::EmptyWorkflow,
            CleanupWorkflowValidationError::MissingPrompt => Self::MissingPrompt,
        }
    }
}

impl From<serde_json::Error> for CleanupWorkflowValidationFailure {
    fn from(_: serde_json::Error) -> Self {
        Self::InvalidJson
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CleanupPromptImportFailure {
    #[error("The prompt file could not be read.")]
    UnreadableFile,
    #[error("The prompt file is invalid.")]
    InvalidFile,
    #[error("The prompt file format is not supported.")]
    UnsupportedFormat,
    #[error("The prompt file version is not supported.")]
    UnsupportedVersion,
}

impl From<CleanupPromptImportError> for CleanupPromptImportFailure {
    fn from(error: CleanupPromptImportError) -> Self {
        match error {
            CleanupPromptImportError::UnreadableFile => Self::UnreadableFile,
            CleanupPromptImportError::InvalidFile => Self::InvalidFile,
            CleanupPromptImportError::UnsupportedFormat => Self::UnsupportedFormat,
            CleanupPromptImportError::UnsupportedVersion => Self::UnsupportedVersion,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DictationFailure {
    MicrophonePermissionDenied,
    RecordingFailed {
        message: UserFacingErrorMessage,
    },
    AudioUnavailable,
    NoSpeechDetected,
    SessionUnavailable,
    TranscriptionFailed {
        message: UserFacingErrorMessage,
    },
    CleanupFailed {
        message: UserFacingErrorMessage,
    },
    CleanupWorkflowFailed {
        step: u64,
        prompt_name: String,
        message: UserFacingErrorMessage,
    },
}

impl From<d::DictationFailure> for DictationFailure {
    fn from(failure: d::DictationFailure) -> Self {
        use d::DictationFailure as F;
        match failure {
            F::MicrophonePermissionDenied => Self::MicrophonePermissionDenied,
            F::RecordingFailed { message } => Self::RecordingFailed { message },
            F::AudioUnavailable => Self::AudioUnavailable,
            F::NoSpeechDetected => Self::NoSpeechDetected,
            F::SessionUnavailable => Self::SessionUnavailable,
            F::TranscriptionFailed { message } => Self::TranscriptionFailed { message },
            F::CleanupFailed { message } => Self::CleanupFailed { message },
            F::CleanupWorkflowFailed {
                step,
                prompt_name,
                message,
            } => Self::CleanupWorkflowFailed {
                step: step as u64,
                prompt_name,
                message,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DictationState {
    Idle,
    RequestingPermission,
    Recording,
    Transcribing,
    Error { failure: DictationFailure },
}

impl DictationState {
    /// Swift `DictationStore.synchronizeEscapeHandler`: Escape is captured only while active.
    pub(crate) fn is_active(&self) -> bool {
        matches!(
            self,
            Self::RequestingPermission | Self::Recording | Self::Transcribing
        )
    }
}

impl From<d::DictationState> for DictationState {
    fn from(state: d::DictationState) -> Self {
        match state {
            d::DictationState::Idle => Self::Idle,
            d::DictationState::RequestingPermission => Self::RequestingPermission,
            d::DictationState::Recording => Self::Recording,
            d::DictationState::Transcribing => Self::Transcribing,
            d::DictationState::Error(failure) => Self::Error {
                failure: failure.into(),
            },
        }
    }
}

/// `DictationSnapshot`, plus whether the shell should capture Escape.
/// No `Debug`: it holds the transcript.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct DictationSnapshot {
    pub state: DictationState,
    pub last_audio_path: Option<String>,
    pub last_transcript: Option<String>,
    pub captures_escape: bool,
}

impl From<app::DictationSnapshot> for DictationSnapshot {
    fn from(snapshot: app::DictationSnapshot) -> Self {
        let state = DictationState::from(snapshot.state);
        Self {
            captures_escape: state.is_active(),
            state,
            last_audio_path: snapshot
                .last_audio_path
                .map(|path| path.to_string_lossy().into_owned()),
            last_transcript: snapshot.last_transcript,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DictationEvent {
    RecordingStarted,
    RecordingStopped,
    CleanupStarted,
    CleanupStepStarted {
        current: u64,
        total: u64,
    },
    RecordingTimedOut,
    ProviderUnavailable {
        capability: ProviderCapability,
        reason: ProviderUnavailabilityReason,
    },
    SessionEnded,
    /// FFI-only: an active session was cancelled (Swift plays `recordingCancelled`).
    RecordingCancelled,
    /// FFI-only: the core's `on_processing_finished`, sent after `SessionEnded`.
    ProcessingFinished,
}

impl From<app::DictationEvent> for DictationEvent {
    fn from(event: app::DictationEvent) -> Self {
        use app::DictationEvent as E;
        match event {
            E::RecordingStarted => Self::RecordingStarted,
            E::RecordingStopped => Self::RecordingStopped,
            E::CleanupStarted => Self::CleanupStarted,
            E::CleanupStepStarted { current, total } => Self::CleanupStepStarted {
                current: current as u64,
                total: total as u64,
            },
            E::RecordingTimedOut => Self::RecordingTimedOut,
            E::ProviderUnavailable { capability, reason } => {
                Self::ProviderUnavailable { capability, reason }
            }
            E::SessionEnded => Self::SessionEnded,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionTestFailure {
    InvalidConfiguration {
        issues: Vec<ProviderValidationIssue>,
    },
    MicrophonePermissionDenied,
    RecordingFailed {
        message: UserFacingErrorMessage,
    },
    InsufficientAudio,
    NoSpeechDetected,
    TranscriptionFailed {
        message: UserFacingErrorMessage,
    },
}

impl From<app::ConnectionTestFailure> for ConnectionTestFailure {
    fn from(failure: app::ConnectionTestFailure) -> Self {
        use app::ConnectionTestFailure as F;
        match failure {
            F::InvalidConfiguration(issues) => Self::InvalidConfiguration { issues },
            F::MicrophonePermissionDenied => Self::MicrophonePermissionDenied,
            F::RecordingFailed { message } => Self::RecordingFailed { message },
            F::InsufficientAudio => Self::InsufficientAudio,
            F::NoSpeechDetected => Self::NoSpeechDetected,
            F::TranscriptionFailed { message } => Self::TranscriptionFailed { message },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionTestState {
    Idle,
    RequestingPermission,
    Recording,
    Testing,
    Succeeded { character_count: u64 },
    Failed { failure: ConnectionTestFailure },
}

impl From<app::ConnectionTestState> for ConnectionTestState {
    fn from(state: app::ConnectionTestState) -> Self {
        use app::ConnectionTestState as S;
        match state {
            S::Idle => Self::Idle,
            S::RequestingPermission => Self::RequestingPermission,
            S::Recording => Self::Recording,
            S::Testing => Self::Testing,
            S::Succeeded { character_count } => Self::Succeeded {
                character_count: character_count as u64,
            },
            S::Failed(failure) => Self::Failed {
                failure: failure.into(),
            },
        }
    }
}

#[uniffi::remote(Enum)]
pub enum ConnectionTestEvent {
    RecordingStarted,
    RecordingStopped,
    Succeeded,
    Failed,
}

/// `AudioCaptureTrimResult` with paths as strings.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AudioCaptureTrimResult {
    Unchanged { path: String },
    Trimmed { path: String },
    NoSpeechDetected,
}

impl From<CoreTrimResult> for AudioCaptureTrimResult {
    fn from(result: CoreTrimResult) -> Self {
        match result {
            CoreTrimResult::Unchanged(path) => Self::Unchanged {
                path: path.to_string_lossy().into_owned(),
            },
            CoreTrimResult::Trimmed(path) => Self::Trimmed {
                path: path.to_string_lossy().into_owned(),
            },
            CoreTrimResult::NoSpeechDetected => Self::NoSpeechDetected,
        }
    }
}

impl From<AudioCaptureTrimResult> for CoreTrimResult {
    fn from(result: AudioCaptureTrimResult) -> Self {
        match result {
            AudioCaptureTrimResult::Unchanged { path } => Self::Unchanged(path.into()),
            AudioCaptureTrimResult::Trimmed { path } => Self::Trimmed(path.into()),
            AudioCaptureTrimResult::NoSpeechDetected => Self::NoSpeechDetected,
        }
    }
}

// Swift: LocalizationTests.swift::testCatalogContainsEnglishAndFrenchRepresentativeEntries
// Not ported: the string catalog stays native.
