//! Application value types exchanged between the coordinators, the ports and the shells.

mod connection_test_coordinator;
mod dictation_coordinator;
mod runtime;
mod session_arbiter;

pub use connection_test_coordinator::*;
pub use dictation_coordinator::{
    DictationCoordinator, DictationDependencies, DictationEventHandler, DictationSnapshotHandler,
};
pub use runtime::{BoxTask, Clock, CoordinatorRuntime, Sleeping, SystemClock, TaskSpawning};
pub use session_arbiter::SessionArbiter;

use std::fmt;
use std::path::PathBuf;

use uuid::Uuid;

use crate::domain::{
    CleanupApiFormat, CleanupFailurePolicy, DictationState, OutputMode, ProviderCapability,
    ProviderConfiguration, ProviderUnavailabilityReason,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DictationEvent {
    RecordingStarted,
    RecordingStopped,
    CleanupStarted,
    CleanupStepStarted {
        current: usize,
        total: usize,
    },
    RecordingTimedOut,
    ProviderUnavailable {
        capability: ProviderCapability,
        reason: ProviderUnavailabilityReason,
    },
    SessionEnded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptionTarget {
    Remote,
    Apple {
        locale_identifier: Option<String>,
        dictionary_terms: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupTarget {
    Remote,
    Anthropic,
    Codex,
    Apple { locale_identifier: Option<String> },
}

#[derive(Clone, PartialEq)]
pub struct TranscriptionRequest {
    pub configuration: ProviderConfiguration,
    pub api_key: String,
    pub prompt: Option<String>,
    pub language: Option<String>,
    pub target: TranscriptionTarget,
}

impl TranscriptionRequest {
    /// A request for the remote target.
    pub fn new(
        configuration: ProviderConfiguration,
        api_key: impl Into<String>,
        prompt: Option<String>,
        language: Option<String>,
    ) -> Self {
        Self {
            configuration,
            api_key: api_key.into(),
            prompt,
            language,
            target: TranscriptionTarget::Remote,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct CleanupRequest {
    pub configuration: ProviderConfiguration,
    pub api_key: String,
    pub format: CleanupApiFormat,
    pub prompt: String,
    pub failure_policy: CleanupFailurePolicy,
    pub target: CleanupTarget,
    pub language: Option<String>,
}

impl CleanupRequest {
    /// A request for the remote target with no language.
    pub fn new(
        configuration: ProviderConfiguration,
        api_key: impl Into<String>,
        format: CleanupApiFormat,
        prompt: impl Into<String>,
        failure_policy: CleanupFailurePolicy,
    ) -> Self {
        Self {
            configuration,
            api_key: api_key.into(),
            format,
            prompt: prompt.into(),
            failure_policy,
            target: CleanupTarget::Remote,
            language: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct CleanupStep {
    pub prompt_id: Uuid,
    pub prompt_name: String,
    pub prompt: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupPlanKind {
    Prompt,
    Workflow { id: Uuid, name: String },
}

/// A frozen cleanup configuration and its ordered prompt steps for one dictation.
#[derive(Clone, PartialEq)]
pub struct CleanupPlan {
    pub configuration: ProviderConfiguration,
    pub api_key: String,
    pub format: CleanupApiFormat,
    pub failure_policy: CleanupFailurePolicy,
    pub target: CleanupTarget,
    pub language: Option<String>,
    pub kind: CleanupPlanKind,
    pub steps: Vec<CleanupStep>,
}

impl CleanupPlan {
    /// A plan for the remote target with no language.
    pub fn new(
        configuration: ProviderConfiguration,
        api_key: impl Into<String>,
        format: CleanupApiFormat,
        failure_policy: CleanupFailurePolicy,
        kind: CleanupPlanKind,
        steps: Vec<CleanupStep>,
    ) -> Self {
        Self {
            configuration,
            api_key: api_key.into(),
            format,
            failure_policy,
            target: CleanupTarget::Remote,
            language: None,
            kind,
            steps,
        }
    }

    pub fn request(&self, step: &CleanupStep) -> CleanupRequest {
        CleanupRequest {
            configuration: self.configuration.clone(),
            api_key: self.api_key.clone(),
            format: self.format,
            prompt: step.prompt.clone(),
            failure_policy: self.failure_policy,
            target: self.target.clone(),
            language: self.language.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DictationRequest {
    pub transcription: TranscriptionRequest,
    pub cleanup: Option<CleanupPlan>,
    pub output_mode: OutputMode,
}

/// Immutable application state consumed by presentation stores.
#[derive(Clone, PartialEq, Eq)]
pub struct DictationSnapshot {
    pub state: DictationState,
    pub last_audio_path: Option<PathBuf>,
    pub last_transcript: Option<String>,
}

// Debug output redacts API keys, prompt text and transcripts so it is safe to log.
const REDACTED: &str = "<redacted>";

impl fmt::Debug for TranscriptionRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionRequest")
            .field("configuration", &self.configuration)
            .field("api_key", &REDACTED)
            .field("prompt", &self.prompt.as_ref().map(|_| REDACTED))
            .field("language", &self.language)
            .field("target", &self.target)
            .finish()
    }
}

impl fmt::Debug for CleanupRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanupRequest")
            .field("configuration", &self.configuration)
            .field("api_key", &REDACTED)
            .field("format", &self.format)
            .field("prompt", &REDACTED)
            .field("failure_policy", &self.failure_policy)
            .field("target", &self.target)
            .field("language", &self.language)
            .finish()
    }
}

impl fmt::Debug for CleanupStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanupStep")
            .field("prompt_id", &self.prompt_id)
            .field("prompt_name", &self.prompt_name)
            .field("prompt", &REDACTED)
            .finish()
    }
}

impl fmt::Debug for CleanupPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CleanupPlan")
            .field("configuration", &self.configuration)
            .field("api_key", &REDACTED)
            .field("format", &self.format)
            .field("failure_policy", &self.failure_policy)
            .field("target", &self.target)
            .field("language", &self.language)
            .field("kind", &self.kind)
            .field("steps", &self.steps)
            .finish()
    }
}

impl fmt::Debug for DictationSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DictationSnapshot")
            .field("state", &self.state)
            .field("last_audio_path", &self.last_audio_path)
            .field(
                "last_transcript",
                &self.last_transcript.as_ref().map(|_| REDACTED),
            )
            .finish()
    }
}
