use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

use super::runtime::{CoordinatorRuntime, Isolation, TaskHandle, lock};
use super::{
    CleanupPlanKind, CleanupStep, CleanupTarget, DictationEvent, DictationRequest,
    DictationSnapshot, TranscriptionTarget,
};
use crate::domain::{
    AudioInputSelection, AudioInputStartResult, CleanupFailurePolicy, DictationFailure,
    DictationState, DictationTiming, OutputMode, PortError, ProviderConfiguration,
    ProviderUnavailableError, TextDeliveryResult,
};
use crate::ports::{
    AudioCaptureTrimResult, AudioCaptureTrimming, AudioRecording, Handler, LogWriting,
    MicrophonePermissionRequesting, PassthroughAudioCaptureTrimmer, SessionArbitrating,
    SessionKind, SessionLease, SpeechTranscribing, TextCleaning, TextDelivering,
};

pub type DictationEventHandler = Arc<dyn Fn(DictationEvent) + Send + Sync>;
pub type DictationSnapshotHandler = Arc<dyn Fn(DictationSnapshot) + Send + Sync>;

#[derive(Clone)]
pub struct DictationDependencies {
    pub audio_recorder: Arc<dyn AudioRecording>,
    pub audio_capture_trimmer: Arc<dyn AudioCaptureTrimming>,
    pub microphone_permission: Arc<dyn MicrophonePermissionRequesting>,
    pub text_delivery: Arc<dyn TextDelivering>,
    pub transcriber: Arc<dyn SpeechTranscribing>,
    pub cleaner: Arc<dyn TextCleaning>,
    pub logger: Arc<dyn LogWriting>,
    pub session_arbiter: Option<Arc<dyn SessionArbitrating>>,
}

impl DictationDependencies {
    /// Uses the passthrough trimmer and no session arbiter, like Swift's defaults.
    pub fn new(
        audio_recorder: Arc<dyn AudioRecording>,
        microphone_permission: Arc<dyn MicrophonePermissionRequesting>,
        text_delivery: Arc<dyn TextDelivering>,
        transcriber: Arc<dyn SpeechTranscribing>,
        cleaner: Arc<dyn TextCleaning>,
        logger: Arc<dyn LogWriting>,
    ) -> Self {
        Self {
            audio_recorder,
            audio_capture_trimmer: Arc::new(PassthroughAudioCaptureTrimmer),
            microphone_permission,
            text_delivery,
            transcriber,
            cleaner,
            logger,
            session_arbiter: None,
        }
    }
}

#[derive(Default)]
struct Callbacks {
    on_recording_timeout: Option<Handler>,
    on_recording_started: Option<Handler>,
    on_recording_stopped: Option<Handler>,
    on_text_cleanup_started: Option<Handler>,
    on_processing_finished: Option<Handler>,
    on_event: Option<DictationEventHandler>,
    on_snapshot: Option<DictationSnapshotHandler>,
}

struct Session {
    state: DictationState,
    last_audio_path: Option<PathBuf>,
    last_transcript: Option<String>,
    active_session_id: Option<Uuid>,
    session_lease: Option<SessionLease>,
    permission_task: Option<TaskHandle>,
    transcription_task: Option<TaskHandle>,
    recording_watchdog: Option<TaskHandle>,
    recording_started_at: Option<Instant>,
    frozen_request: Option<DictationRequest>,
    frozen_trim_leading_and_trailing_silence: bool,
    frozen_reduce_long_internal_pauses: bool,
}

/// The dictation state machine: idle, requesting permission, recording, transcribing (and
/// cleaning up), then idle or error. Safe to drive from any thread; callbacks run while the
/// coordinator is isolated and may reenter it, but must not block on another thread that
/// drives this coordinator.
#[derive(Clone)]
pub struct DictationCoordinator {
    shared: Arc<Shared>,
}

struct Shared {
    dependencies: DictationDependencies,
    runtime: CoordinatorRuntime,
    isolation: Isolation,
    session: Mutex<Session>,
    callbacks: Mutex<Callbacks>,
}

/// Values a transcription task froze when recording stopped.
struct Job {
    session_id: Uuid,
    lease: Option<SessionLease>,
    request: DictationRequest,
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

impl DictationCoordinator {
    pub fn new(dependencies: DictationDependencies, runtime: CoordinatorRuntime) -> Self {
        Self {
            shared: Arc::new(Shared {
                dependencies,
                runtime,
                isolation: Isolation::default(),
                session: Mutex::new(Session {
                    state: DictationState::Idle,
                    last_audio_path: None,
                    last_transcript: None,
                    active_session_id: None,
                    session_lease: None,
                    permission_task: None,
                    transcription_task: None,
                    recording_watchdog: None,
                    recording_started_at: None,
                    frozen_request: None,
                    frozen_trim_leading_and_trailing_silence: true,
                    frozen_reduce_long_internal_pauses: false,
                }),
                callbacks: Mutex::default(),
            }),
        }
    }

    pub fn state(&self) -> DictationState {
        let _isolated = self.shared.isolation.enter();
        self.shared.session().state.clone()
    }

    pub fn last_audio_path(&self) -> Option<PathBuf> {
        let _isolated = self.shared.isolation.enter();
        self.shared.session().last_audio_path.clone()
    }

    pub fn last_transcript(&self) -> Option<String> {
        let _isolated = self.shared.isolation.enter();
        self.shared.session().last_transcript.clone()
    }

    pub fn snapshot(&self) -> DictationSnapshot {
        let _isolated = self.shared.isolation.enter();
        self.shared.snapshot()
    }

    pub fn set_on_recording_timeout(&self, handler: Option<Handler>) {
        self.set_callback(|callbacks| callbacks.on_recording_timeout = handler);
    }

    pub fn set_on_recording_started(&self, handler: Option<Handler>) {
        self.set_callback(|callbacks| callbacks.on_recording_started = handler);
    }

    pub fn set_on_recording_stopped(&self, handler: Option<Handler>) {
        self.set_callback(|callbacks| callbacks.on_recording_stopped = handler);
    }

    pub fn set_on_text_cleanup_started(&self, handler: Option<Handler>) {
        self.set_callback(|callbacks| callbacks.on_text_cleanup_started = handler);
    }

    pub fn set_on_processing_finished(&self, handler: Option<Handler>) {
        self.set_callback(|callbacks| callbacks.on_processing_finished = handler);
    }

    pub fn set_on_event(&self, handler: Option<DictationEventHandler>) {
        self.set_callback(|callbacks| callbacks.on_event = handler);
    }

    /// Publishes the current snapshot to the new handler, like Swift's `didSet`.
    pub fn set_on_snapshot(&self, handler: Option<DictationSnapshotHandler>) {
        let _isolated = self.shared.isolation.enter();
        lock(&self.shared.callbacks).on_snapshot = handler;
        self.shared.publish();
    }

    fn set_callback(&self, update: impl FnOnce(&mut Callbacks)) {
        let _isolated = self.shared.isolation.enter();
        update(&mut lock(&self.shared.callbacks));
    }

    /// Swift defaults: `request: nil`, `.systemDefault`, `true`, `false`.
    pub fn start_recording(
        &self,
        request: Option<DictationRequest>,
        audio_input: AudioInputSelection,
        trim_leading_and_trailing_silence: bool,
        reduce_long_internal_pauses: bool,
    ) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        if shared.session().state != DictationState::Idle {
            return;
        }
        if let Some(arbiter) = &shared.dependencies.session_arbiter {
            let Some(lease) = arbiter.acquire(SessionKind::Dictation) else {
                return;
            };
            shared.session().session_lease = Some(lease);
        }
        let session_id = Uuid::new_v4();
        let lease = {
            let mut session = shared.session();
            session.active_session_id = Some(session_id);
            session.frozen_request = request.clone();
            session.frozen_trim_leading_and_trailing_silence = trim_leading_and_trailing_silence;
            session.frozen_reduce_long_internal_pauses = reduce_long_internal_pauses;
            session.session_lease
        };
        shared.set_state(DictationState::RequestingPermission);
        guard_active!(shared, session_id);
        let handle = TaskHandle::default();
        shared.session().permission_task = Some(handle.clone());
        let task = shared.clone().request_permission_and_record(
            session_id,
            lease,
            request,
            audio_input,
            handle,
        );
        shared.runtime.spawner.spawn(Box::pin(task));
    }

    pub fn dismiss_error(&self) {
        let _isolated = self.shared.isolation.enter();
        if matches!(self.shared.session().state, DictationState::Error(_)) {
            self.shared.set_state(DictationState::Idle);
        }
    }

    /// Stops with the request frozen at start, else with `request` (legacy callers).
    pub fn stop_recording(&self, request: Option<DictationRequest>) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        let (session_id, lease, frozen_request) = {
            let session = shared.session();
            let Some(session_id) = session.active_session_id else {
                return;
            };
            if session.state != DictationState::Recording {
                return;
            }
            (
                session_id,
                session.session_lease,
                session.frozen_request.clone().or(request),
            )
        };
        let recorder = &shared.dependencies.audio_recorder;
        let Some(frozen_request) = frozen_request else {
            recorder.cancel();
            shared.finish_session(
                session_id,
                lease,
                Some(DictationState::Error(DictationFailure::SessionUnavailable)),
                false,
            );
            return;
        };
        let (trim, reduce, watchdog, started_at) = {
            let mut session = shared.session();
            (
                session.frozen_trim_leading_and_trailing_silence,
                session.frozen_reduce_long_internal_pauses,
                session.recording_watchdog.take(),
                session.recording_started_at.take(),
            )
        };
        if let Some(watchdog) = watchdog {
            watchdog.cancel();
        }
        let duration = started_at
            .map(|started_at| {
                shared
                    .runtime
                    .clock
                    .now()
                    .saturating_duration_since(started_at)
            })
            .unwrap_or_default();
        if duration < DictationTiming::MINIMUM_RECORDING_DURATION {
            recorder.cancel();
            shared.log("Record ended");
            shared.log("Recording discarded: less than 250 ms");
            shared.finish_session(session_id, lease, Some(DictationState::Idle), false);
            return;
        }
        let stopped_path = recorder.stop();
        shared.set_last_audio_path(stopped_path.clone());
        let delete_stopped = || {
            if let Some(path) = &stopped_path {
                recorder.delete_capture(path);
            }
        };
        if !shared.is_active(session_id) {
            return delete_stopped();
        }
        shared.log("Record ended");
        shared.notify(|callbacks| &callbacks.on_recording_stopped);
        if !shared.is_active(session_id) {
            return delete_stopped();
        }
        shared.emit(DictationEvent::RecordingStopped);
        if !shared.is_active(session_id) {
            return delete_stopped();
        }
        let Some(audio_path) = stopped_path.clone() else {
            shared.log("Error: No audio file was produced.");
            shared.finish_session(
                session_id,
                lease,
                Some(DictationState::Error(DictationFailure::AudioUnavailable)),
                false,
            );
            return;
        };
        shared.set_state(DictationState::Transcribing);
        if !shared.is_active(session_id) {
            recorder.delete_capture(&audio_path);
            return;
        }
        let handle = TaskHandle::default();
        let previous = shared.session().transcription_task.replace(handle.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        let task = shared.clone().transcribe(Job {
            session_id,
            lease,
            request: frozen_request,
            audio_path,
            trim_leading_and_trailing_silence: trim,
            reduce_long_internal_pauses: reduce,
            handle,
        });
        shared.runtime.spawner.spawn(Box::pin(task));
    }

    pub fn cancel_recording(&self) {
        let shared = &self.shared;
        let _isolated = shared.isolation.enter();
        let (session_id, lease, tasks) = {
            let mut session = shared.session();
            let Some(session_id) = session.active_session_id else {
                return;
            };
            session.recording_started_at = None;
            let tasks = [
                session.permission_task.take(),
                session.recording_watchdog.take(),
                session.transcription_task.take(),
            ];
            (session_id, session.session_lease, tasks)
        };
        for task in tasks.into_iter().flatten() {
            task.cancel();
        }
        shared.dependencies.audio_recorder.cancel();
        shared.finish_session(session_id, lease, Some(DictationState::Idle), false);
    }

    pub fn delete_last_capture(&self) {
        let _isolated = self.shared.isolation.enter();
        self.shared
            .dependencies
            .audio_recorder
            .delete_last_capture();
        self.shared.set_last_audio_path(None);
    }
}

// Every method below expects the caller to hold `isolation`. Locks on `session` and
// `callbacks` are never held while a callback or a port runs, so callbacks may reenter.
impl Shared {
    fn session(&self) -> MutexGuard<'_, Session> {
        lock(&self.session)
    }

    fn is_active(&self, session_id: Uuid) -> bool {
        self.session().active_session_id == Some(session_id)
    }

    fn snapshot(&self) -> DictationSnapshot {
        let session = self.session();
        DictationSnapshot {
            state: session.state.clone(),
            last_audio_path: session.last_audio_path.clone(),
            last_transcript: session.last_transcript.clone(),
        }
    }

    fn publish(&self) {
        let handler = lock(&self.callbacks).on_snapshot.clone();
        if let Some(handler) = handler {
            handler(self.snapshot());
        }
    }

    fn set_state(&self, state: DictationState) {
        self.session().state = state;
        self.publish();
    }

    fn set_last_audio_path(&self, path: Option<PathBuf>) {
        self.session().last_audio_path = path;
        self.publish();
    }

    fn set_last_transcript(&self, transcript: Option<String>) {
        self.session().last_transcript = transcript;
        self.publish();
    }

    fn emit(&self, event: DictationEvent) {
        let handler = lock(&self.callbacks).on_event.clone();
        if let Some(handler) = handler {
            handler(event);
        }
    }

    fn notify(&self, select: impl FnOnce(&Callbacks) -> &Option<Handler>) {
        let handler = select(&lock(&self.callbacks)).clone();
        if let Some(handler) = handler {
            handler();
        }
    }

    fn log(&self, message: &str) {
        self.dependencies.logger.log(message);
    }

    async fn request_permission_and_record(
        self: Arc<Self>,
        session_id: Uuid,
        lease: Option<SessionLease>,
        request: Option<DictationRequest>,
        audio_input: AudioInputSelection,
        handle: TaskHandle,
    ) {
        if let Some(request) = &request {
            let preflight = self
                .dependencies
                .transcriber
                .preflight(&request.transcription);
            match handle.run_port(preflight).await {
                Ok(()) => {}
                Err(PortError::Cancelled) => return,
                Err(error) => {
                    let _isolated = self.isolation.enter();
                    guard_active!(self, session_id);
                    self.log(&format!("Error: {}", error.safe_log_message()));
                    let failure = DictationFailure::TranscriptionFailed {
                        message: error.user_facing_message(),
                    };
                    self.finish_session(
                        session_id,
                        lease,
                        Some(DictationState::Error(failure)),
                        false,
                    );
                    return;
                }
            }
        }
        if !self.is_requesting_permission(session_id) {
            return;
        }
        let granted = self
            .dependencies
            .microphone_permission
            .request_microphone_permission()
            .await;
        let _isolated = self.isolation.enter();
        if !granted {
            guard_active!(self, session_id);
            self.log("Error: Microphone access was denied. Allow Entrevoix in System Settings.");
            self.finish_session(
                session_id,
                lease,
                Some(DictationState::Error(
                    DictationFailure::MicrophonePermissionDenied,
                )),
                false,
            );
            return;
        }
        if !self.is_requesting_permission(session_id) {
            return;
        }
        match self.dependencies.audio_recorder.start(&audio_input) {
            Ok(start_result) => {
                if start_result == AudioInputStartResult::FellBackToSystemDefault {
                    self.log("Selected microphone unavailable; using the macOS default input.");
                }
                self.log("Recording started");
                self.notify(|callbacks| &callbacks.on_recording_started);
                guard_active!(self, session_id);
                self.emit(DictationEvent::RecordingStarted);
                guard_active!(self, session_id);
                self.session().recording_started_at = Some(self.runtime.clock.now());
                self.set_state(DictationState::Recording);
                guard_active!(self, session_id);
                let watchdog = TaskHandle::default();
                let previous = self.session().recording_watchdog.replace(watchdog.clone());
                if let Some(previous) = previous {
                    previous.cancel();
                }
                let task = self.clone().watch_recording(session_id, watchdog);
                self.runtime.spawner.spawn(Box::pin(task));
            }
            Err(error) => {
                guard_active!(self, session_id);
                self.log(&format!("Error: {}", error.safe_log_message()));
                let failure = DictationFailure::RecordingFailed {
                    message: error.user_facing_message(),
                };
                self.finish_session(
                    session_id,
                    lease,
                    Some(DictationState::Error(failure)),
                    false,
                );
            }
        }
    }

    fn is_requesting_permission(&self, session_id: Uuid) -> bool {
        let _isolated = self.isolation.enter();
        let session = self.session();
        session.active_session_id == Some(session_id)
            && session.state == DictationState::RequestingPermission
    }

    async fn watch_recording(self: Arc<Self>, session_id: Uuid, handle: TaskHandle) {
        let sleep = self
            .runtime
            .sleeper
            .sleep(DictationTiming::MAXIMUM_RECORDING_DURATION);
        if handle.run(sleep).await.is_none() {
            return;
        }
        let _isolated = self.isolation.enter();
        {
            let session = self.session();
            if session.active_session_id != Some(session_id)
                || session.state != DictationState::Recording
            {
                return;
            }
        }
        self.notify(|callbacks| &callbacks.on_recording_timeout);
        guard_active!(self, session_id);
        self.emit(DictationEvent::RecordingTimedOut);
    }

    async fn transcribe(self: Arc<Self>, job: Job) {
        let mut capture_path = job.audio_path.clone();
        let result = self.transcribe_and_clean(&job, &mut capture_path).await;
        let _isolated = self.isolation.enter();
        match result {
            Ok(()) => {}
            Err(PortError::Cancelled) => {
                if self.is_active(job.session_id) {
                    self.finish_session(
                        job.session_id,
                        job.lease,
                        Some(DictationState::Idle),
                        true,
                    );
                }
            }
            Err(error) => {
                if self.is_active(job.session_id) {
                    self.log(&format!("Error: {}", error.safe_log_message()));
                    let failure = DictationFailure::TranscriptionFailed {
                        message: error.user_facing_message(),
                    };
                    self.finish_session(
                        job.session_id,
                        job.lease,
                        Some(DictationState::Error(failure)),
                        true,
                    );
                }
            }
        }
        // Swift `defer`: captures are deleted whichever session is now active.
        let recorder = &self.dependencies.audio_recorder;
        recorder.delete_capture(&job.audio_path);
        if capture_path != job.audio_path {
            recorder.delete_capture(&capture_path);
        }
        self.finish_session(job.session_id, job.lease, None, false);
    }

    /// `Ok` covers every early return; `Err` is what Swift's `catch` clauses handle.
    async fn transcribe_and_clean(
        &self,
        job: &Job,
        capture_path: &mut PathBuf,
    ) -> Result<(), PortError> {
        let session_id = job.session_id;
        let request = &job.request;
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
                    request.transcription.language.as_deref(),
                    job.trim_leading_and_trailing_silence,
                    job.reduce_long_internal_pauses,
                )
                .await;
            let _isolated = self.isolation.enter();
            match result {
                AudioCaptureTrimResult::Unchanged(_) => {}
                AudioCaptureTrimResult::Trimmed(trimmed_path) => {
                    *capture_path = trimmed_path.clone();
                    guard_active!(self, session_id, Ok(()));
                    self.set_last_audio_path(Some(trimmed_path));
                    guard_active!(self, session_id, Ok(()));
                }
                AudioCaptureTrimResult::NoSpeechDetected => {
                    guard_active!(self, session_id, Ok(()));
                    self.finish_session(
                        session_id,
                        job.lease,
                        Some(DictationState::Error(DictationFailure::NoSpeechDetected)),
                        false,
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
            let size_in_bytes = self.dependencies.audio_recorder.capture_size(capture_path);
            match request.transcription.target {
                TranscriptionTarget::Remote => {
                    let host = endpoint_host(&request.transcription.configuration);
                    let kilobytes = size_in_bytes as f64 / 1024.0;
                    self.log(&format!("Sending {kilobytes:.1} kB to {host}"));
                }
                TranscriptionTarget::Apple { .. } => {
                    self.log("Processing audio locally with Apple Speech");
                }
            }
        }
        let transcription = self
            .dependencies
            .transcriber
            .transcribe_request(capture_path, &request.transcription);
        let text = job.handle.run_port(transcription).await?;
        {
            let _isolated = self.isolation.enter();
            guard_active!(self, session_id, Ok(()));
            self.log(&format!(
                "Received {} chars transcription",
                text.graphemes(true).count()
            ));
        }
        let mut final_text = text.clone();
        let mut cleanup_unavailable: Option<ProviderUnavailableError> = None;
        if let Some(cleanup) = &request.cleanup {
            {
                let _isolated = self.isolation.enter();
                match &cleanup.target {
                    CleanupTarget::Remote => {
                        let host = endpoint_host(&cleanup.configuration);
                        self.log(&format!("Sending transcription to {host}"));
                    }
                    CleanupTarget::Anthropic => self.log("Sending transcription to Anthropic"),
                    CleanupTarget::Codex => self.log("Sending transcription to ChatGPT Codex"),
                    CleanupTarget::Apple { .. } => {
                        self.log("Improving text locally with Apple Intelligence");
                    }
                }
                self.notify(|callbacks| &callbacks.on_text_cleanup_started);
                guard_active!(self, session_id, Ok(()));
            }
            let apple_target = matches!(cleanup.target, CleanupTarget::Apple { .. });
            match &cleanup.kind {
                CleanupPlanKind::Prompt => {
                    let Some(step) = cleanup.steps.first() else {
                        return Ok(());
                    };
                    {
                        let _isolated = self.isolation.enter();
                        self.emit(DictationEvent::CleanupStarted);
                        guard_active!(self, session_id, Ok(()));
                    }
                    let cleanup_request = cleanup.request(step);
                    let cleaning = self
                        .dependencies
                        .cleaner
                        .clean_request(&text, &cleanup_request);
                    let result = job.handle.run_port(cleaning).await;
                    let _isolated = self.isolation.enter();
                    match result {
                        Ok(enhanced_text) => {
                            guard_active!(self, session_id, Ok(()));
                            self.log(&format!(
                                "Received {} chars enhanced transcription",
                                enhanced_text.graphemes(true).count()
                            ));
                            final_text = enhanced_text;
                        }
                        Err(PortError::Cancelled) => return Err(PortError::Cancelled),
                        Err(error) => {
                            guard_active!(self, session_id, Ok(()));
                            self.log(&format!("Error: {}", error.safe_log_message()));
                            match (&error, cleanup.failure_policy) {
                                (PortError::ProviderUnavailable(unavailable), _)
                                    if apple_target =>
                                {
                                    cleanup_unavailable = Some(*unavailable);
                                }
                                (_, CleanupFailurePolicy::UseRawTranscript) => {
                                    self.log("Using raw transcription after cleanup error");
                                }
                                (_, CleanupFailurePolicy::Stop) => {
                                    guard_active!(self, session_id, Ok(()));
                                    self.set_last_transcript(Some(text));
                                    let failure = DictationFailure::CleanupFailed {
                                        message: error.user_facing_message(),
                                    };
                                    self.finish_session(
                                        session_id,
                                        job.lease,
                                        Some(DictationState::Error(failure)),
                                        true,
                                    );
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                CleanupPlanKind::Workflow {
                    name: workflow_name,
                    ..
                } => {
                    let workflow_started_at = self.runtime.clock.now();
                    let total_steps = cleanup.steps.len();
                    for (offset, step) in cleanup.steps.iter().enumerate() {
                        let step_number = offset + 1;
                        let step_started_at = {
                            let _isolated = self.isolation.enter();
                            if job.handle.is_cancelled() {
                                return Err(PortError::Cancelled);
                            }
                            guard_active!(self, session_id, Ok(()));
                            self.emit(DictationEvent::CleanupStepStarted {
                                current: step_number,
                                total: total_steps,
                            });
                            guard_active!(self, session_id, Ok(()));
                            let step_started_at = self.runtime.clock.now();
                            self.log(&format!(
                                "Workflow {workflow_name} step {step_number}/{total_steps} started (prompt {}: {})",
                                upper_uuid(step.prompt_id),
                                step.prompt_name
                            ));
                            step_started_at
                        };
                        let cleanup_request = cleanup.request(step);
                        let cleaning = self
                            .dependencies
                            .cleaner
                            .clean_request(&final_text, &cleanup_request);
                        let result = job.handle.run_port(cleaning).await;
                        let _isolated = self.isolation.enter();
                        let step_log = WorkflowStepLog {
                            workflow_name,
                            step_number,
                            total_steps,
                            step,
                        };
                        match result {
                            Ok(cleaned) => {
                                final_text = cleaned;
                                guard_active!(self, session_id, Ok(()));
                                self.log_workflow_step(
                                    &step_log,
                                    self.since(step_started_at),
                                    None,
                                );
                            }
                            Err(PortError::Cancelled) => return Err(PortError::Cancelled),
                            Err(error) => {
                                guard_active!(self, session_id, Ok(()));
                                self.log_workflow_step(
                                    &step_log,
                                    self.since(step_started_at),
                                    Some(&error),
                                );
                                if let PortError::ProviderUnavailable(unavailable) = &error
                                    && apple_target
                                {
                                    cleanup_unavailable = Some(*unavailable);
                                }
                                self.set_last_transcript(Some(final_text.clone()));
                                guard_active!(self, session_id, Ok(()));
                                self.log_delivery(&final_text, request.output_mode);
                                guard_active!(self, session_id, Ok(()));
                                if let Some(unavailable) = cleanup_unavailable {
                                    self.emit(DictationEvent::ProviderUnavailable {
                                        capability: unavailable.capability,
                                        reason: unavailable.reason,
                                    });
                                }
                                let failure = DictationFailure::CleanupWorkflowFailed {
                                    step: step_number,
                                    prompt_name: step.prompt_name.clone(),
                                    message: error.user_facing_message(),
                                };
                                self.finish_session(
                                    session_id,
                                    job.lease,
                                    Some(DictationState::Error(failure)),
                                    true,
                                );
                                return Ok(());
                            }
                        }
                    }
                    let _isolated = self.isolation.enter();
                    self.log(&format!(
                        "Workflow {workflow_name} completed in {:.3} s",
                        self.since(workflow_started_at).as_secs_f64()
                    ));
                }
            }
        }
        let _isolated = self.isolation.enter();
        guard_active!(self, session_id, Ok(()));
        self.set_last_transcript(Some(final_text.clone()));
        guard_active!(self, session_id, Ok(()));
        self.log_delivery(&final_text, request.output_mode);
        guard_active!(self, session_id, Ok(()));
        if let Some(unavailable) = cleanup_unavailable {
            self.emit(DictationEvent::ProviderUnavailable {
                capability: unavailable.capability,
                reason: unavailable.reason,
            });
        }
        self.finish_session(session_id, job.lease, Some(DictationState::Idle), true);
        Ok(())
    }

    fn since(&self, start: Instant) -> Duration {
        self.runtime.clock.now().saturating_duration_since(start)
    }

    fn log_workflow_step(
        &self,
        step: &WorkflowStepLog<'_>,
        duration: Duration,
        error: Option<&PortError>,
    ) {
        let WorkflowStepLog {
            workflow_name,
            step_number,
            total_steps,
            step,
        } = step;
        let duration = format!("{:.3}", duration.as_secs_f64());
        let prompt_id = upper_uuid(step.prompt_id);
        let prompt_name = &step.prompt_name;
        match error {
            Some(error) => self.log(&format!(
                "Error: Workflow {workflow_name} step {step_number}/{total_steps} failed after {duration} s (prompt {prompt_id}: {prompt_name}): {}",
                error.safe_log_message()
            )),
            None => self.log(&format!(
                "Workflow {workflow_name} step {step_number}/{total_steps} completed in {duration} s (prompt {prompt_id}: {prompt_name})"
            )),
        }
    }

    fn log_delivery(&self, text: &str, mode: OutputMode) {
        match self.dependencies.text_delivery.deliver(text, mode) {
            TextDeliveryResult::Copied => self.log("Delivered transcription to clipboard"),
            TextDeliveryResult::Inserted => self.log("Inserted transcription in active field"),
            TextDeliveryResult::FallbackCopied { reason } => self.log(&format!(
                "Automatic insertion unavailable; copied to clipboard ({reason})"
            )),
            TextDeliveryResult::SecureFieldCopied => {
                self.log("Secure field detected; copied to clipboard");
            }
        }
    }

    fn finish_session(
        &self,
        session_id: Uuid,
        lease: Option<SessionLease>,
        terminal_state: Option<DictationState>,
        processing_finished: bool,
    ) {
        guard_active!(self, session_id);
        if self.session().last_audio_path.is_some() {
            self.set_last_audio_path(None);
            guard_active!(self, session_id);
        }
        if let Some(terminal_state) = terminal_state {
            self.set_state(terminal_state);
            guard_active!(self, session_id);
        }
        let watchdog = {
            let mut session = self.session();
            session.active_session_id = None;
            session.permission_task = None;
            session.transcription_task = None;
            session.recording_started_at = None;
            session.frozen_request = None;
            session.recording_watchdog.take()
        };
        if let Some(watchdog) = watchdog {
            watchdog.cancel();
        }
        if let Some(lease) = &lease
            && let Some(arbiter) = &self.dependencies.session_arbiter
        {
            arbiter.release(lease);
        }
        {
            let mut session = self.session();
            if session.session_lease == lease {
                session.session_lease = None;
            }
        }
        self.emit(DictationEvent::SessionEnded);
        if self.session().active_session_id.is_some() {
            return;
        }
        if processing_finished {
            self.notify(|callbacks| &callbacks.on_processing_finished);
        }
    }
}

struct WorkflowStepLog<'a> {
    workflow_name: &'a str,
    step_number: usize,
    total_steps: usize,
    step: &'a CleanupStep,
}

pub(crate) fn endpoint_host(configuration: &ProviderConfiguration) -> String {
    configuration
        .endpoint_url()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "configured endpoint".to_owned())
}

/// Swift's `UUID.uuidString` is uppercase.
fn upper_uuid(id: Uuid) -> String {
    id.hyphenated()
        .encode_upper(&mut Uuid::encode_buffer())
        .to_owned()
}
