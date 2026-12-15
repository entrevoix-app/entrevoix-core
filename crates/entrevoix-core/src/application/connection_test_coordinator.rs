use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use unicode_segmentation::UnicodeSegmentation;

use uuid::Uuid;

use super::TranscriptionRequest;
use super::dictation_coordinator::endpoint_host;
use super::runtime::{CoordinatorRuntime, Isolation, TaskHandle, lock};
use crate::domain::{
    AudioInputSelection, AudioInputStartResult, DictationTiming, PortError,
    ProviderValidationIssue, UserFacingErrorMessage,
};
use crate::ports::{
    AudioCaptureTrimResult, AudioCaptureTrimming, AudioRecording, LogWriting,
    MicrophonePermissionRequesting, PassthroughAudioCaptureTrimmer, SessionArbitrating,
    SessionKind, SessionLease, SpeechTranscribing,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionTestFailure {
    InvalidConfiguration(Vec<ProviderValidationIssue>),
    MicrophonePermissionDenied,
    RecordingFailed { message: UserFacingErrorMessage },
    InsufficientAudio,
    NoSpeechDetected,
    TranscriptionFailed { message: UserFacingErrorMessage },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionTestState {
    Idle,
    RequestingPermission,
    Recording,
    Testing,
    Succeeded { character_count: usize },
    Failed(ConnectionTestFailure),
}

impl ConnectionTestState {
    pub fn is_inactive(&self) -> bool {
        matches!(self, Self::Idle | Self::Succeeded { .. } | Self::Failed(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionTestEvent {
    RecordingStarted,
    RecordingStopped,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionTestSnapshot {
    pub state: ConnectionTestState,
}

pub type ConnectionTestEventHandler = Arc<dyn Fn(ConnectionTestEvent) + Send + Sync>;
pub type ConnectionTestSnapshotHandler = Arc<dyn Fn(ConnectionTestSnapshot) + Send + Sync>;

/// Swift passes these to `ConnectionTestCoordinator.init` one by one.
#[derive(Clone)]
pub struct ConnectionTestDependencies {
    pub audio_recorder: Arc<dyn AudioRecording>,
    pub audio_capture_trimmer: Arc<dyn AudioCaptureTrimming>,
    pub microphone_permission: Arc<dyn MicrophonePermissionRequesting>,
    pub transcriber: Arc<dyn SpeechTranscribing>,
    pub logger: Arc<dyn LogWriting>,
    pub session_arbiter: Option<Arc<dyn SessionArbitrating>>,
}

impl ConnectionTestDependencies {
    /// Uses the passthrough trimmer and no session arbiter, like Swift's defaults.
    pub fn new(
        audio_recorder: Arc<dyn AudioRecording>,
        microphone_permission: Arc<dyn MicrophonePermissionRequesting>,
        transcriber: Arc<dyn SpeechTranscribing>,
        logger: Arc<dyn LogWriting>,
    ) -> Self {
        Self {
            audio_recorder,
            audio_capture_trimmer: Arc::new(PassthroughAudioCaptureTrimmer),
            microphone_permission,
            transcriber,
            logger,
            session_arbiter: None,
        }
    }
}

struct Session {
    state: ConnectionTestState,
    session_id: Option<Uuid>,
    session_lease: Option<SessionLease>,
    started_at: Option<Instant>,
    task: Option<TaskHandle>,
    trim_leading_and_trailing_silence: bool,
    reduce_long_internal_pauses: bool,
    active_request: Option<TranscriptionRequest>,
}

#[derive(Default)]
struct Callbacks {
    on_event: Option<ConnectionTestEventHandler>,
    on_snapshot: Option<ConnectionTestSnapshotHandler>,
}

/// Records a short sample and sends it to the STT provider to verify the configuration.
/// Same threading contract as [`super::DictationCoordinator`].
#[derive(Clone)]
pub struct ConnectionTestCoordinator {
    shared: Arc<Shared>,
}

struct Shared {
    dependencies: ConnectionTestDependencies,
    runtime: CoordinatorRuntime,
    isolation: Isolation,
    session: Mutex<Session>,
    callbacks: Mutex<Callbacks>,
}

struct Job {
    session_id: Uuid,
    lease: Option<SessionLease>,
    request: TranscriptionRequest,
    audio_path: PathBuf,
    trim_leading_and_trailing_silence: bool,
    reduce_long_internal_pauses: bool,
    handle: TaskHandle,
}

macro_rules! guard_active {
    ($shared:expr, $session_id:expr) => {
        guard_active!($shared, $session_id, ())
    };
    ($shared:expr, $session_id:expr, $value:expr) => {
        if !$shared.is_active($session_id) {
            return $value;
        }
    };
}

impl ConnectionTestCoordinator {
    pub fn new(dependencies: ConnectionTestDependencies, runtime: CoordinatorRuntime) -> Self {
        Self {
            shared: Arc::new(Shared {
                dependencies,
                runtime,
                isolation: Isolation::default(),
                session: Mutex::new(Session {
                    state: ConnectionTestState::Idle,
                    session_id: None,
                    session_lease: None,
                    started_at: None,
                    task: None,
                    trim_leading_and_trailing_silence: true,
                    reduce_long_internal_pauses: false,
                    active_request: None,
                }),
                callbacks: Mutex::default(),
            }),
        }
    }

    pub fn state(&self) -> ConnectionTestState {
        let _isolated = self.shared.isolation.enter();
        self.shared.session().state.clone()
    }

    pub fn snapshot(&self) -> ConnectionTestSnapshot {
        ConnectionTestSnapshot {
            state: self.state(),
        }
    }

    pub fn set_on_event(&self, handler: Option<ConnectionTestEventHandler>) {
        let _isolated = self.shared.isolation.enter();
        lock(&self.shared.callbacks).on_event = handler;
    }

    /// Publishes the current snapshot to the new handler, like Swift's `didSet`.
    pub fn set_on_snapshot(&self, handler: Option<ConnectionTestSnapshotHandler>) {
        let _isolated = self.shared.isolation.enter();
        lock(&self.shared.callbacks).on_snapshot = handler;
        self.shared.publish();
    }

    /// Swift defaults: `request: nil`, `.systemDefault`, `true`, `false`.
    pub fn start(
        &self,
        request: Option<TranscriptionRequest>,
        audio_input: AudioInputSelection,
        trim_leading_and_trailing_silence: bool,
        reduce_long_internal_pauses: bool,
    ) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        if !shared.session().state.is_inactive() {
            return;
        }
        if let Some(request) = &request {
            let issues = request.configuration.validation_issues(&request.api_key);
            if !issues.is_empty() {
                shared.set_state(ConnectionTestState::Failed(
                    ConnectionTestFailure::InvalidConfiguration(issues),
                ));
                if shared.session().session_id.is_none() {
                    shared.emit(ConnectionTestEvent::Failed);
                }
                return;
            }
        }
        if let Some(arbiter) = &shared.dependencies.session_arbiter {
            let Some(lease) = arbiter.acquire(SessionKind::ConnectionTest) else {
                return;
            };
            shared.session().session_lease = Some(lease);
        }
        let session_id = Uuid::new_v4();
        let lease = {
            let mut session = shared.session();
            session.session_id = Some(session_id);
            session.active_request = request.clone();
            session.trim_leading_and_trailing_silence = trim_leading_and_trailing_silence;
            session.reduce_long_internal_pauses = reduce_long_internal_pauses;
            session.session_lease
        };
        shared.set_state(ConnectionTestState::RequestingPermission);
        guard_active!(shared, session_id);
        let handle = TaskHandle::default();
        let previous = shared.session().task.replace(handle.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        let task = shared.clone().request_permission_and_record(
            session_id,
            lease,
            request,
            audio_input,
            handle,
        );
        shared.runtime.spawner.spawn(Box::pin(task));
    }

    /// Finishes with the request frozen at start, else with `request` (legacy callers).
    pub fn finish(&self, request: Option<TranscriptionRequest>) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        let (session_id, lease, active_request) = {
            let session = shared.session();
            let Some(session_id) = session.session_id else {
                return;
            };
            if session.state != ConnectionTestState::Recording {
                return;
            }
            (
                session_id,
                session.session_lease,
                session.active_request.clone().or(request),
            )
        };
        let recorder = &shared.dependencies.audio_recorder;
        let Some(request) = active_request else {
            recorder.cancel();
            shared.finish_session(
                session_id,
                lease,
                Some(ConnectionTestState::Failed(
                    ConnectionTestFailure::InvalidConfiguration(vec![
                        ProviderValidationIssue::MissingCapability,
                    ]),
                )),
                Some(ConnectionTestEvent::Failed),
            );
            return;
        };
        let (trim, reduce, started_at) = {
            let mut session = shared.session();
            (
                session.trim_leading_and_trailing_silence,
                session.reduce_long_internal_pauses,
                session.started_at.take(),
            )
        };
        let duration = started_at
            .map(|started_at| {
                shared
                    .runtime
                    .clock
                    .now()
                    .saturating_duration_since(started_at)
            })
            .unwrap_or_default();
        let audio_path = if duration >= DictationTiming::MINIMUM_RECORDING_DURATION {
            recorder.stop()
        } else {
            None
        };
        let Some(audio_path) = audio_path else {
            recorder.cancel();
            shared.finish_session(
                session_id,
                lease,
                Some(ConnectionTestState::Failed(
                    ConnectionTestFailure::InsufficientAudio,
                )),
                Some(ConnectionTestEvent::Failed),
            );
            return;
        };
        shared.set_state(ConnectionTestState::Testing);
        if !shared.is_active(session_id) {
            return recorder.delete_capture(&audio_path);
        }
        shared.log("Connection test recording ended");
        shared.emit(ConnectionTestEvent::RecordingStopped);
        if !shared.is_active(session_id) {
            return recorder.delete_capture(&audio_path);
        }
        let handle = TaskHandle::default();
        let previous = shared.session().task.replace(handle.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        let task = shared.clone().test(Job {
            session_id,
            lease,
            request,
            audio_path,
            trim_leading_and_trailing_silence: trim,
            reduce_long_internal_pauses: reduce,
            handle,
        });
        shared.runtime.spawner.spawn(Box::pin(task));
    }

    pub fn cancel(&self) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        let (task, lease) = {
            let mut session = shared.session();
            session.session_id = None;
            session.started_at = None;
            session.active_request = None;
            (session.task.take(), session.session_lease)
        };
        if let Some(task) = task {
            task.cancel();
        }
        shared.dependencies.audio_recorder.cancel();
        shared.release_session_lease(lease);
        shared.set_state(ConnectionTestState::Idle);
    }
}

// Every method below expects the caller to hold `isolation`; see `DictationCoordinator`.
impl Shared {
    fn session(&self) -> MutexGuard<'_, Session> {
        lock(&self.session)
    }

    fn is_active(&self, session_id: Uuid) -> bool {
        self.session().session_id == Some(session_id)
    }

    fn publish(&self) {
        let handler = lock(&self.callbacks).on_snapshot.clone();
        if let Some(handler) = handler {
            let state = self.session().state.clone();
            handler(ConnectionTestSnapshot { state });
        }
    }

    fn set_state(&self, state: ConnectionTestState) {
        self.session().state = state;
        self.publish();
    }

    fn emit(&self, event: ConnectionTestEvent) {
        let handler = lock(&self.callbacks).on_event.clone();
        if let Some(handler) = handler {
            handler(event);
        }
    }

    fn log(&self, message: &str) {
        self.dependencies.logger.log(message);
    }

    async fn request_permission_and_record(
        self: Arc<Self>,
        session_id: Uuid,
        lease: Option<SessionLease>,
        request: Option<TranscriptionRequest>,
        audio_input: AudioInputSelection,
        handle: TaskHandle,
    ) {
        {
            let _isolated = self.isolation.enter();
            guard_active!(self, session_id);
        }
        if let Some(request) = &request {
            let preflight = self.dependencies.transcriber.preflight(request);
            match handle.run_port(preflight).await {
                Ok(()) => {}
                Err(PortError::Cancelled) => return,
                Err(error) => {
                    let _isolated = self.isolation.enter();
                    guard_active!(self, session_id);
                    self.log(&format!(
                        "Error: connection test preflight: {}",
                        error.safe_log_message()
                    ));
                    self.fail_transcription(session_id, lease, &error);
                    return;
                }
            }
        }
        {
            let _isolated = self.isolation.enter();
            guard_active!(self, session_id);
        }
        let granted = self
            .dependencies
            .microphone_permission
            .request_microphone_permission()
            .await;
        let _isolated = self.isolation.enter();
        if !granted {
            guard_active!(self, session_id);
            self.log(
                "Error: connection test: Microphone access was denied. Allow Entrevoix in System Settings.",
            );
            self.finish_session(
                session_id,
                lease,
                Some(ConnectionTestState::Failed(
                    ConnectionTestFailure::MicrophonePermissionDenied,
                )),
                Some(ConnectionTestEvent::Failed),
            );
            return;
        }
        guard_active!(self, session_id);
        match self.dependencies.audio_recorder.start(&audio_input) {
            Ok(start_result) => {
                if start_result == AudioInputStartResult::FellBackToSystemDefault {
                    self.log("Selected microphone unavailable; using the macOS default input.");
                }
                self.session().started_at = Some(self.runtime.clock.now());
                self.set_state(ConnectionTestState::Recording);
                guard_active!(self, session_id);
                self.log("Connection test recording started");
                self.emit(ConnectionTestEvent::RecordingStarted);
            }
            Err(error) => {
                self.log(&format!(
                    "Error: connection test: {}",
                    error.safe_log_message()
                ));
                let failure = ConnectionTestFailure::RecordingFailed {
                    message: error.user_facing_message(),
                };
                self.finish_session(
                    session_id,
                    lease,
                    Some(ConnectionTestState::Failed(failure)),
                    Some(ConnectionTestEvent::Failed),
                );
            }
        }
    }

    async fn test(self: Arc<Self>, job: Job) {
        let mut capture_path = job.audio_path.clone();
        let result = self.trim_and_transcribe(&job, &mut capture_path).await;
        let _isolated = self.isolation.enter();
        match result {
            Ok(()) => {}
            Err(PortError::Cancelled) => {
                if self.is_active(job.session_id) {
                    self.finish_session(
                        job.session_id,
                        job.lease,
                        Some(ConnectionTestState::Idle),
                        None,
                    );
                }
            }
            Err(error) => {
                if self.is_active(job.session_id) {
                    self.log(&format!(
                        "Error: connection test: {}",
                        error.safe_log_message()
                    ));
                    self.fail_transcription(job.session_id, job.lease, &error);
                }
            }
        }
        // Swift `defer`: captures are deleted whichever session is now active.
        let recorder = &self.dependencies.audio_recorder;
        recorder.delete_capture(&capture_path);
        if capture_path != job.audio_path {
            recorder.delete_capture(&job.audio_path);
        }
        self.finish_session(job.session_id, job.lease, None, None);
    }

    async fn trim_and_transcribe(
        &self,
        job: &Job,
        capture_path: &mut PathBuf,
    ) -> Result<(), PortError> {
        let session_id = job.session_id;
        {
            let _isolated = self.isolation.enter();
            guard_active!(self, session_id, Ok(()));
        }
        if job.trim_leading_and_trailing_silence || job.reduce_long_internal_pauses {
            let result = self
                .dependencies
                .audio_capture_trimmer
                .process_capture(
                    capture_path,
                    job.request.language.as_deref(),
                    job.trim_leading_and_trailing_silence,
                    job.reduce_long_internal_pauses,
                )
                .await;
            let _isolated = self.isolation.enter();
            match result {
                AudioCaptureTrimResult::Unchanged(_) => {}
                AudioCaptureTrimResult::Trimmed(trimmed_path) => *capture_path = trimmed_path,
                AudioCaptureTrimResult::NoSpeechDetected => {
                    guard_active!(self, session_id, Ok(()));
                    self.finish_session(
                        session_id,
                        job.lease,
                        Some(ConnectionTestState::Failed(
                            ConnectionTestFailure::NoSpeechDetected,
                        )),
                        Some(ConnectionTestEvent::Failed),
                    );
                    return Ok(());
                }
            }
        }
        {
            let _isolated = self.isolation.enter();
            guard_active!(self, session_id, Ok(()));
            if job.handle.is_cancelled() {
                return Err(PortError::Cancelled);
            }
            let host = endpoint_host(&job.request.configuration);
            self.log(&format!("Testing STT connection with {host}"));
        }
        let transcription = self
            .dependencies
            .transcriber
            .transcribe_request(capture_path, &job.request);
        let text = job.handle.run_port(transcription).await?;
        let _isolated = self.isolation.enter();
        guard_active!(self, session_id, Ok(()));
        let character_count = text.graphemes(true).count();
        self.log(&format!(
            "STT connection test succeeded ({character_count} chars)"
        ));
        self.finish_session(
            session_id,
            job.lease,
            Some(ConnectionTestState::Succeeded { character_count }),
            Some(ConnectionTestEvent::Succeeded),
        );
        Ok(())
    }

    fn fail_transcription(&self, session_id: Uuid, lease: Option<SessionLease>, error: &PortError) {
        let failure = ConnectionTestFailure::TranscriptionFailed {
            message: error.user_facing_message(),
        };
        self.finish_session(
            session_id,
            lease,
            Some(ConnectionTestState::Failed(failure)),
            Some(ConnectionTestEvent::Failed),
        );
    }

    fn finish_session(
        &self,
        session_id: Uuid,
        lease: Option<SessionLease>,
        terminal_state: Option<ConnectionTestState>,
        event: Option<ConnectionTestEvent>,
    ) {
        guard_active!(self, session_id);
        if let Some(terminal_state) = terminal_state {
            self.set_state(terminal_state);
            guard_active!(self, session_id);
        }
        {
            let mut session = self.session();
            session.session_id = None;
            session.task = None;
            session.started_at = None;
            session.active_request = None;
        }
        self.release_session_lease(lease);
        if let Some(event) = event {
            self.emit(event);
        }
    }

    fn release_session_lease(&self, lease: Option<SessionLease>) {
        if let Some(lease) = &lease
            && let Some(arbiter) = &self.dependencies.session_arbiter
        {
            arbiter.release(lease);
        }
        let mut session = self.session();
        if session.session_lease == lease {
            session.session_lease = None;
        }
    }
}
