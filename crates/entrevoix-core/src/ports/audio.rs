use std::path::{Path, PathBuf};

use async_trait::async_trait;

use super::Handler;
use crate::domain::{
    AudioInputDeviceSnapshot, AudioInputSelection, AudioInputStartResult, AudioUploadFormat,
    PortError,
};

pub trait AudioRecording: Send + Sync {
    fn start(&self, input: &AudioInputSelection) -> Result<AudioInputStartResult, PortError>;
    /// Stops recording and returns the WAV capture, if any.
    fn stop(&self) -> Option<PathBuf>;
    fn cancel(&self);
    fn delete_last_capture(&self);
    fn capture_size(&self, path: &Path) -> u64;
    fn delete_capture(&self, path: &Path);
}

/// The result of preparing a completed capture for transcription.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioCaptureTrimResult {
    Unchanged(PathBuf),
    Trimmed(PathBuf),
    NoSpeechDetected,
}

/// Detects speech at the edges of a completed recording and optionally removes silence.
/// Implementations leave the source capture intact when returning `Unchanged`.
#[async_trait]
pub trait AudioCaptureTrimming: Send + Sync {
    async fn process_capture(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        remove_edge_silence: bool,
        reduce_internal_pauses: bool,
    ) -> AudioCaptureTrimResult;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCaptureTrimmingResourceState {
    Checking,
    Unsupported,
    DownloadRequired,
    Downloading,
    Ready,
    Failed,
}

/// Manages the local speech resource used to find timed speech ranges.
/// `locale` is a locale identifier such as `fr-FR`.
#[async_trait]
pub trait AudioCaptureTrimmingResourceManaging: Send + Sync {
    async fn preparation_state(&self, locale: &str) -> AudioCaptureTrimmingResourceState;
    async fn download(&self, locale: &str) -> Result<(), PortError>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UnavailableAudioCaptureTrimmingResourceManager;

#[async_trait]
impl AudioCaptureTrimmingResourceManaging for UnavailableAudioCaptureTrimmingResourceManager {
    async fn preparation_state(&self, _locale: &str) -> AudioCaptureTrimmingResourceState {
        AudioCaptureTrimmingResourceState::Unsupported
    }

    async fn download(&self, _locale: &str) -> Result<(), PortError> {
        Err(PortError::unloggable("The speech resource is unavailable."))
    }
}

/// Used when no platform audio processor is assembled.
#[derive(Clone, Copy, Debug, Default)]
pub struct PassthroughAudioCaptureTrimmer;

#[async_trait]
impl AudioCaptureTrimming for PassthroughAudioCaptureTrimmer {
    async fn process_capture(
        &self,
        audio_path: &Path,
        _: Option<&str>,
        _: bool,
        _: bool,
    ) -> AudioCaptureTrimResult {
        AudioCaptureTrimResult::Unchanged(audio_path.to_path_buf())
    }
}

/// Enumerates the locally available audio inputs.
pub trait AudioInputDeviceDiscovering: Send + Sync {
    fn set_on_input_devices_changed(&self, handler: Option<Handler>);
    fn snapshot(&self) -> AudioInputDeviceSnapshot;
}

/// Encodes a recorded WAV capture into the upload container. Used natively for m4a/AAC,
/// which the Rust audio crate does not encode.
#[async_trait]
pub trait AudioUploadEncoding: Send + Sync {
    /// Returns the bytes to upload; nothing is persisted. Failures should carry
    /// `UserFacingErrorMessage::SttAudioEncodingFailed`.
    async fn encode(
        &self,
        wav_path: &Path,
        format: AudioUploadFormat,
    ) -> Result<Vec<u8>, PortError>;
}
