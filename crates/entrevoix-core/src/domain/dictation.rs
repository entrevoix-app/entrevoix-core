use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::UserFacingErrorMessage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMode {
    #[default]
    PushToTalk,
    Toggle,
}

impl TriggerMode {
    pub const ALL: [Self; 2] = [Self::PushToTalk, Self::Toggle];
}

pub struct DictationTiming;

impl DictationTiming {
    pub const MINIMUM_RECORDING_DURATION: Duration = Duration::from_millis(250);
    pub const MAXIMUM_RECORDING_DURATION: Duration = Duration::from_secs(10 * 60);
    pub const SHORTCUT_DEBOUNCE: Duration = Duration::from_millis(150);
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
        step: usize,
        prompt_name: String,
        message: UserFacingErrorMessage,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictationState {
    Idle,
    RequestingPermission,
    Recording,
    Transcribing,
    Error(DictationFailure),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputMode {
    Clipboard,
    Paste,
}

impl OutputMode {
    pub const ALL: [Self; 2] = [Self::Clipboard, Self::Paste];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextDeliveryResult {
    Copied,
    Inserted,
    FallbackCopied { reason: String },
    SecureFieldCopied,
}
