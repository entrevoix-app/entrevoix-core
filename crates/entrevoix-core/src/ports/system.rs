use std::path::Path;

use async_trait::async_trait;

use super::Handler;
use crate::domain::{
    CleanupPromptExport, CleanupPromptImportError, OutputMode, PortError, TextDeliveryResult,
    UpdateChannel,
};

pub trait ApplicationUpdating: Send + Sync {
    fn start(&self, channel: UpdateChannel);
    fn set_channel(&self, channel: UpdateChannel);
    fn check_for_updates(&self);
}

pub trait CleanupPromptExportReading: Send + Sync {
    fn read_export(&self, path: &Path) -> Result<CleanupPromptExport, CleanupPromptImportError>;
}

/// Writes to the live diagnostic log. Callers pass only log-safe text.
pub trait LogWriting: Send + Sync {
    fn log(&self, message: &str);
}

#[async_trait]
pub trait MicrophonePermissionRequesting: Send + Sync {
    async fn request_microphone_permission(&self) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionStatus {
    Granted,
    Denied,
    NotDetermined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MicrophonePermissionResetError {
    #[error("The permission reset could not be launched.")]
    CouldNotLaunch,
    #[error("The permission reset failed.")]
    CommandFailed,
}

#[async_trait]
pub trait MicrophonePermissionResetting: Send + Sync {
    async fn reset_microphone_permission(&self) -> Result<(), MicrophonePermissionResetError>;
}

pub trait PermissionProviding:
    MicrophonePermissionRequesting + MicrophonePermissionResetting
{
    fn microphone_permission(&self) -> PermissionStatus;
    fn accessibility_permission(&self) -> PermissionStatus;
    fn request_accessibility_permission(&self);
}

pub trait HotkeyHandling: Send + Sync {
    fn set_on_key_down(&self, handler: Option<Handler>);
    fn set_on_key_up(&self, handler: Option<Handler>);
    /// Set only while Escape should be captured. `None` leaves Escape unregistered so the
    /// frontmost application receives it normally.
    fn set_on_escape(&self, handler: Option<Handler>);
}

pub trait LaunchAtLoginControlling: Send + Sync {
    fn is_enabled(&self) -> bool;
    fn set_enabled(&self, enabled: bool) -> Result<(), PortError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedbackEvent {
    RecordingStarted,
    RecordingStopped,
    RecordingCancelled,
    ConnectionTestSucceeded,
    Error,
}

pub trait FeedbackPlaying: Send + Sync {
    fn play(&self, event: FeedbackEvent);
}

pub trait TextDelivering: Send + Sync {
    fn copy(&self, text: &str);
    fn copy_and_paste(&self, text: &str);
    fn deliver(&self, text: &str, mode: OutputMode) -> TextDeliveryResult;
}
