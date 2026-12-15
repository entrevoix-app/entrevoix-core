//! Port of Swift `ConnectionTestCoordinatorTests.swift`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use entrevoix_core::application::{
    ConnectionTestCoordinator, ConnectionTestDependencies, ConnectionTestEvent,
    ConnectionTestFailure, ConnectionTestSnapshot, ConnectionTestState, SessionArbiter,
    TranscriptionRequest,
};
use entrevoix_core::domain::{
    AudioInputDeviceReference, AudioInputSelection, AudioInputStartResult, PortError,
    ProviderConfiguration, ProviderValidationIssue,
};
use entrevoix_core::ports::{
    AudioCaptureTrimResult, MicrophonePermissionRequesting, SessionArbitrating, SessionKind,
};
use entrevoix_core::test_support::{
    AudioCaptureTrimmerSpy, ControlledCaptureTrimmer, ControlledTranscriber, NeverSleeper,
    PendingPermissionProvider, PermissionSpy, RecorderSpy, TestClock, TestLogStore, TranscriberSpy,
    stub_error, temporary_audio_file, test_runtime, test_stt_configuration, wait_until,
};

const SYSTEM_DEFAULT: AudioInputSelection = AudioInputSelection::SystemDefault;

type Events = Arc<Mutex<Vec<ConnectionTestEvent>>>;

fn exists(path: &Path) -> bool {
    path.exists()
}

fn audio_file() -> PathBuf {
    temporary_audio_file(b"audio").unwrap()
}

fn succeeded(character_count: usize) -> ConnectionTestState {
    ConnectionTestState::Succeeded { character_count }
}

fn recorder_events(events: &Events) -> Arc<dyn Fn(ConnectionTestEvent) + Send + Sync> {
    let events = events.clone();
    Arc::new(move |event| events.lock().unwrap().push(event))
}

fn make_coordinator(
    recorder: Arc<RecorderSpy>,
    trimmer: Option<Arc<ControlledCaptureTrimmer>>,
    permission: Arc<dyn MicrophonePermissionRequesting>,
    transcriber: Arc<dyn entrevoix_core::ports::SpeechTranscribing>,
    arbiter: Arc<SessionArbiter>,
    clock: Arc<TestClock>,
) -> ConnectionTestCoordinator {
    let mut dependencies = ConnectionTestDependencies::new(
        recorder,
        permission,
        transcriber,
        Arc::new(TestLogStore::default()),
    );
    if let Some(trimmer) = trimmer {
        dependencies.audio_capture_trimmer = trimmer;
    }
    dependencies.session_arbiter = Some(arbiter);
    ConnectionTestCoordinator::new(dependencies, test_runtime(clock, Arc::new(NeverSleeper)))
}

fn assert_lease_available(arbiter: &SessionArbiter) {
    let lease = arbiter.acquire(SessionKind::Dictation);
    assert!(lease.is_some());
    if let Some(lease) = &lease {
        arbiter.release(lease);
    }
}

struct StopFixture {
    url: PathBuf,
    recorder: Arc<RecorderSpy>,
    transcriber: Arc<TranscriberSpy>,
    arbiter: Arc<SessionArbiter>,
    clock: Arc<TestClock>,
    coordinator: ConnectionTestCoordinator,
    events: Events,
    request: TranscriptionRequest,
}

impl StopFixture {
    fn new(permission: Arc<dyn MicrophonePermissionRequesting>) -> Self {
        let url = audio_file();
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(url.clone());
        // Two graphemes, three chars: the count must follow Swift `String.count`.
        let transcriber = Arc::new(TranscriberSpy::new(Ok("e\u{301}k".to_owned())));
        let arbiter = Arc::new(SessionArbiter::new());
        let clock = Arc::new(TestClock::default());
        let coordinator = make_coordinator(
            recorder.clone(),
            None,
            permission,
            transcriber.clone(),
            arbiter.clone(),
            clock.clone(),
        );
        let events = Events::default();
        coordinator.set_on_event(Some(recorder_events(&events)));
        Self {
            url,
            recorder,
            transcriber,
            arbiter,
            clock,
            coordinator,
            events,
            request: TranscriptionRequest::new(
                test_stt_configuration(),
                "r-test-credential",
                Some("R prompt".to_owned()),
                Some("fr".to_owned()),
            ),
        }
    }

    fn exists(&self) -> bool {
        exists(&self.url)
    }

    fn events(&self) -> Vec<ConnectionTestEvent> {
        self.events.lock().unwrap().clone()
    }

    fn remove_files(&self) {
        self.coordinator.set_on_snapshot(None);
        self.coordinator.set_on_event(None);
        self.coordinator.cancel();
        let _ = std::fs::remove_file(&self.url);
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:7 testFrozenFinishCompletesAndRetainsLegacyRequestPrecedence
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:8 testFrozenFinishCompletesAndRetainsLegacyRequestPrecedence
#[tokio::test]
async fn frozen_finish_completes_and_retains_legacy_request_precedence() {
    let invalid = TranscriptionRequest::new(
        ProviderConfiguration::new("Invalid", "", "", ""),
        "",
        None,
        None,
    );
    for mode in ["frozen", "changed", "invalid", "legacy"] {
        let fixture = StopFixture::new(Arc::new(PermissionSpy::default()));
        let supplied = TranscriptionRequest::new(
            ProviderConfiguration::new("S", "https://s.example.com/v1", "transcribe", "s"),
            "s-test-credential",
            Some("S prompt".to_owned()),
            Some("en".to_owned()),
        );
        let expected = if mode == "legacy" {
            supplied.clone()
        } else {
            fixture.request.clone()
        };
        fixture.coordinator.start(
            (mode != "legacy").then(|| fixture.request.clone()),
            SYSTEM_DEFAULT,
            true,
            false,
        );
        wait_until("recording", || {
            fixture.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
        fixture.clock.advance(1.0);
        match mode {
            "frozen" => fixture.coordinator.finish(None),
            "invalid" => fixture.coordinator.finish(Some(invalid.clone())),
            _ => fixture.coordinator.finish(Some(supplied.clone())),
        }
        wait_until(&format!("capture deleted: {mode}"), || !fixture.exists()).await;
        assert_eq!(fixture.coordinator.state(), succeeded(2), "{mode}");
        assert_eq!(
            fixture.events(),
            [
                ConnectionTestEvent::RecordingStarted,
                ConnectionTestEvent::RecordingStopped,
                ConnectionTestEvent::Succeeded
            ],
            "{mode}"
        );
        let calls = fixture.transcriber.calls();
        assert_eq!(calls.len(), 1, "{mode}");
        assert_eq!(calls[0].configuration, expected.configuration, "{mode}");
        assert_eq!(calls[0].api_key, expected.api_key, "{mode}");
        assert_eq!(calls[0].prompt, expected.prompt, "{mode}");
        assert_eq!(calls[0].language, expected.language, "{mode}");
        assert_lease_available(&fixture.arbiter);
        fixture.remove_files();
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:42 testFrozenFinishWithoutRequestCancelsBeforeDurationValidationOnce
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:34 testFrozenFinishWithoutRequestCancelsBeforeDurationValidationOnce
#[tokio::test]
async fn frozen_finish_without_request_cancels_before_duration_validation_once() {
    for duration in [0.1, 1.0] {
        let fixture = StopFixture::new(Arc::new(PermissionSpy::default()));
        fixture.coordinator.start(None, SYSTEM_DEFAULT, true, false);
        wait_until("recording", || {
            fixture.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
        fixture.recorder.state().recording_url = Some(fixture.url.clone());
        fixture.clock.advance(duration);
        fixture.coordinator.finish(None);
        assert_eq!(
            fixture.coordinator.state(),
            ConnectionTestState::Failed(ConnectionTestFailure::InvalidConfiguration(vec![
                ProviderValidationIssue::MissingCapability
            ]))
        );
        assert_eq!(fixture.recorder.state().cancel_count, 1);
        assert_eq!(fixture.recorder.state().stop_count, 0);
        assert!(fixture.transcriber.calls().is_empty());
        assert!(!fixture.exists());
        assert_eq!(
            fixture.events(),
            [
                ConnectionTestEvent::RecordingStarted,
                ConnectionTestEvent::Failed
            ]
        );
        let terminal_events = fixture.events();
        fixture.coordinator.finish(None);
        assert_eq!(fixture.events(), terminal_events);
        assert_eq!(fixture.recorder.state().cancel_count, 1);
        assert_lease_available(&fixture.arbiter);
        fixture.remove_files();
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:67 testFrozenFinishIgnoresIdleAndPendingPermissionThenCompletesNewRecording
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:58 testFrozenFinishIgnoresIdleAndPendingPermissionThenCompletesNewRecording
#[tokio::test]
async fn frozen_finish_ignores_idle_and_pending_permission_then_completes_new_recording() {
    for supplied in [false, true] {
        let permission = Arc::new(PendingPermissionProvider::default());
        let fixture = StopFixture::new(permission.clone());
        let snapshots = Arc::new(Mutex::new(Vec::<ConnectionTestSnapshot>::new()));
        let sink = snapshots.clone();
        fixture
            .coordinator
            .set_on_snapshot(Some(Arc::new(move |snapshot| {
                sink.lock().unwrap().push(snapshot)
            })));
        let initial_snapshots = snapshots.lock().unwrap().clone();
        let stop = || {
            if supplied {
                fixture.coordinator.finish(Some(fixture.request.clone()));
            } else {
                fixture.coordinator.finish(None);
            }
        };
        let recorder_calls = || {
            let state = fixture.recorder.state();
            state.start_count + state.stop_count + state.cancel_count
        };
        stop();
        assert_eq!(*snapshots.lock().unwrap(), initial_snapshots);
        assert!(fixture.events().is_empty());
        assert_eq!(recorder_calls(), 0);
        fixture
            .coordinator
            .start(Some(fixture.request.clone()), SYSTEM_DEFAULT, true, false);
        wait_until("permission suspended", || permission.is_pending()).await;
        let pending_snapshots = snapshots.lock().unwrap().clone();
        stop();
        assert_eq!(
            fixture.coordinator.state(),
            ConnectionTestState::RequestingPermission
        );
        assert_eq!(*snapshots.lock().unwrap(), pending_snapshots);
        assert!(permission.is_pending());
        assert!(fixture.events().is_empty());
        assert_eq!(recorder_calls(), 0);
        fixture.coordinator.cancel();
        permission.resolve_permission(true);
        assert_eq!(fixture.coordinator.state(), ConnectionTestState::Idle);
        assert_eq!(fixture.recorder.state().start_count, 0);
        fixture
            .coordinator
            .start(Some(fixture.request.clone()), SYSTEM_DEFAULT, true, false);
        wait_until("second permission suspended", || permission.is_pending()).await;
        assert_eq!(fixture.recorder.state().start_count, 0);
        permission.resolve_permission(true);
        wait_until("new recording", || {
            fixture.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
        fixture.clock.advance(1.0);
        fixture.coordinator.finish(None);
        wait_until("new capture cleanup", || !fixture.exists()).await;
        assert_eq!(fixture.coordinator.state(), succeeded(2));
        fixture.remove_files();
        permission.resolve_permission(true);
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:109 testFrozenFinishHonorsExactMinimumDuration
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:101 testFrozenFinishHonorsExactMinimumDuration
#[tokio::test]
async fn frozen_finish_honors_exact_minimum_duration() {
    for duration in [0.249, 0.250] {
        let fixture = StopFixture::new(Arc::new(PermissionSpy::default()));
        fixture
            .coordinator
            .start(Some(fixture.request.clone()), SYSTEM_DEFAULT, true, false);
        wait_until("recording", || {
            fixture.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
        fixture.recorder.state().recording_url = Some(fixture.url.clone());
        fixture.clock.advance(duration);
        fixture.coordinator.finish(None);
        wait_until("capture cleanup", || !fixture.exists()).await;
        let too_short = duration < 0.25;
        assert_eq!(
            fixture.coordinator.state(),
            if too_short {
                ConnectionTestState::Failed(ConnectionTestFailure::InsufficientAudio)
            } else {
                succeeded(2)
            }
        );
        assert_eq!(
            fixture.recorder.state().cancel_count,
            if too_short { 1 } else { 0 }
        );
        assert_eq!(
            fixture.transcriber.calls().len(),
            if too_short { 0 } else { 1 }
        );
        fixture.remove_files();
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:127 testFrozenFinishLateTranscriptionPreservesReplacement
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:119 testFrozenFinishLateTranscriptionPreservesReplacement
#[tokio::test]
async fn frozen_finish_late_transcription_preserves_replacement() {
    for outcome in ["success", "failure"] {
        assert_late_completion(outcome, true).await;
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:132 testFrozenFinishLateTrimmingPreservesReplacement
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:124 testFrozenFinishLateTrimmingPreservesReplacement
#[tokio::test]
async fn frozen_finish_late_trimming_preserves_replacement() {
    for outcome in ["unchanged", "trimmed", "noSpeech"] {
        assert_late_completion(outcome, true).await;
    }
}

// Swift: Vendor/entrevoix-shared/Tests/EntrevoixCoreTests/Application/ConnectionTestCoordinatorTests.swift:137 testFrozenFinishReentrantTerminalCallbacksPreserveReplacement
// Swift: Tests/EntrevoixTests/Features/ConnectionTestCoordinatorTests.swift:129 testFrozenFinishReentrantTerminalCallbacksPreserveReplacement
#[tokio::test]
async fn frozen_finish_reentrant_terminal_callbacks_preserve_replacement() {
    for boundary in [
        "successSnapshot",
        "failureSnapshot",
        "noSpeechSnapshot",
        "succeeded",
        "failed",
        "noSpeechFailed",
    ] {
        assert_reentrant_callback(boundary, true).await;
    }
}

struct Fixture {
    original: PathBuf,
    replacement: PathBuf,
    trimmed: PathBuf,
    recorder: Arc<RecorderSpy>,
    transcriber: Arc<ControlledTranscriber>,
    trimmer: Arc<ControlledCaptureTrimmer>,
    arbiter: Arc<SessionArbiter>,
    clock: Arc<TestClock>,
    coordinator: ConnectionTestCoordinator,
    frozen_stop: bool,
    request_a: TranscriptionRequest,
    request_b: TranscriptionRequest,
    input_b: AudioInputSelection,
}

impl Fixture {
    fn new(frozen_stop: bool) -> Self {
        let recorder = Arc::new(RecorderSpy::default());
        let transcriber = Arc::new(ControlledTranscriber::default());
        let trimmer = Arc::new(ControlledCaptureTrimmer::default());
        let arbiter = Arc::new(SessionArbiter::new());
        let clock = Arc::new(TestClock::default());
        let coordinator = make_coordinator(
            recorder.clone(),
            Some(trimmer.clone()),
            Arc::new(PermissionSpy::default()),
            transcriber.clone(),
            arbiter.clone(),
            clock.clone(),
        );
        let original = audio_file();
        recorder.state().stop_url = Some(original.clone());
        Self {
            original,
            replacement: audio_file(),
            trimmed: audio_file(),
            recorder,
            transcriber,
            trimmer,
            arbiter,
            clock,
            coordinator,
            frozen_stop,
            request_a: TranscriptionRequest::new(
                test_stt_configuration(),
                "a-test-credential",
                Some("A prompt".to_owned()),
                Some("fr".to_owned()),
            ),
            request_b: TranscriptionRequest::new(
                ProviderConfiguration::new(
                    "B",
                    "https://b.example.com/v1",
                    "transcribe",
                    "b-model",
                ),
                "b-test-credential",
                Some("B prompt".to_owned()),
                Some("en".to_owned()),
            ),
            input_b: AudioInputSelection::Device(AudioInputDeviceReference {
                uid: "session-b".to_owned(),
                name: "B microphone".to_owned(),
            }),
        }
    }

    fn remove_files(&self) {
        self.coordinator.set_on_snapshot(None);
        self.coordinator.set_on_event(None);
        self.coordinator.cancel();
        for path in [&self.original, &self.replacement, &self.trimmed] {
            let _ = std::fs::remove_file(path);
        }
    }

    async fn start_a(&self, trimming: bool) {
        self.coordinator.start(
            Some(self.request_a.clone()),
            SYSTEM_DEFAULT,
            trimming,
            false,
        );
        wait_until("recording", || {
            self.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
    }

    fn finish_a(&self) {
        self.clock.advance(1.0);
        self.finish();
    }

    fn finish(&self) {
        self.coordinator
            .finish((!self.frozen_stop).then(|| self.request_a.clone()));
    }

    fn start_b(&self) {
        self.recorder.state().stop_url = Some(self.replacement.clone());
        self.coordinator.start(
            Some(self.request_b.clone()),
            self.input_b.clone(),
            false,
            true,
        );
    }

    async fn wait_for_a(&self, trimming: bool) {
        wait_until("A suspended", || {
            if trimming {
                self.trimmer.calls().len() == 1
            } else {
                self.transcriber.calls().len() == 1
            }
        })
        .await;
    }

    async fn wait_for_cleanup(&self, path: &Path) {
        wait_until("capture cleanup", || !exists(path)).await;
    }

    fn assert_lease_held(&self) {
        let lease = self.arbiter.acquire(SessionKind::Dictation);
        if let Some(lease) = &lease {
            self.arbiter.release(lease);
        }
        assert!(lease.is_none(), "B must retain exclusive lease");
    }

    async fn complete_b(&self, events: impl Fn() -> Vec<ConnectionTestEvent>) {
        let trim_count = self.trimmer.calls().len();
        let transcription_count = self.transcriber.calls().len();
        let count_successes = || {
            events()
                .iter()
                .filter(|event| **event == ConnectionTestEvent::Succeeded)
                .count()
        };
        let successes = count_successes();
        self.clock.advance(1.0);
        self.finish();
        wait_until("B trimming", || {
            self.trimmer.calls().len() == trim_count + 1
        })
        .await;
        let trim_call = self.trimmer.calls().last().cloned().unwrap();
        assert_eq!(trim_call.audio_path, self.replacement);
        assert_eq!(trim_call.language, self.request_b.language);
        assert!(!trim_call.remove_edge_silence);
        assert!(trim_call.reduce_internal_pauses);
        self.trimmer
            .resolve(AudioCaptureTrimResult::Unchanged(self.replacement.clone()));
        wait_until("B transcription", || {
            self.transcriber.calls().len() == transcription_count + 1
        })
        .await;
        let call = self.transcriber.calls().last().cloned().unwrap();
        assert_eq!(call.audio_path, self.replacement);
        assert_eq!(call.configuration, self.request_b.configuration);
        assert_eq!(call.api_key, self.request_b.api_key);
        assert_eq!(call.prompt, self.request_b.prompt);
        assert_eq!(call.language, self.request_b.language);
        assert_eq!(
            self.recorder.state().started_inputs.last(),
            Some(&self.input_b)
        );
        self.transcriber.succeed("B result");
        self.wait_for_cleanup(&self.replacement).await;
        assert_eq!(self.coordinator.state(), succeeded(8));
        assert_eq!(count_successes(), successes + 1);
        assert_lease_available(&self.arbiter);
    }
}

// Swift: ConnectionTestCoordinatorTests.swift::testLateCompletionIsolationTranscription
#[tokio::test]
async fn late_completion_isolation_transcription() {
    for outcome in ["success", "failure"] {
        assert_late_completion(outcome, false).await;
    }
}

// Swift: ConnectionTestCoordinatorTests.swift::testLateCompletionIsolationTrimming
#[tokio::test]
async fn late_completion_isolation_trimming() {
    for outcome in ["unchanged", "trimmed", "noSpeech"] {
        assert_late_completion(outcome, false).await;
    }
}

async fn assert_late_completion(outcome: &str, frozen_stop: bool) {
    let fixture = Fixture::new(frozen_stop);
    let trimming = !["success", "failure"].contains(&outcome);
    let events = Events::default();
    fixture
        .coordinator
        .set_on_event(Some(recorder_events(&events)));
    fixture.start_a(trimming).await;
    fixture.finish_a();
    assert_eq!(fixture.coordinator.state(), ConnectionTestState::Testing);
    fixture.wait_for_a(trimming).await;
    fixture.coordinator.cancel();
    fixture.start_b();
    wait_until("B recording", || {
        fixture.coordinator.state() == ConnectionTestState::Recording
    })
    .await;
    let snapshot_b = fixture.coordinator.snapshot();
    let events_before = events.lock().unwrap().clone();
    match outcome {
        "success" => fixture.transcriber.succeed("late"),
        "failure" => fixture.transcriber.fail(stub_error()),
        "unchanged" => fixture
            .trimmer
            .resolve(AudioCaptureTrimResult::Unchanged(fixture.original.clone())),
        "trimmed" => fixture
            .trimmer
            .resolve(AudioCaptureTrimResult::Trimmed(fixture.trimmed.clone())),
        _ => fixture
            .trimmer
            .resolve(AudioCaptureTrimResult::NoSpeechDetected),
    }
    let cleaned = if outcome == "trimmed" {
        &fixture.trimmed
    } else {
        &fixture.original
    };
    fixture.wait_for_cleanup(cleaned).await;
    assert_eq!(fixture.coordinator.snapshot(), snapshot_b, "{outcome}");
    assert_eq!(*events.lock().unwrap(), events_before, "{outcome}");
    assert!(!exists(&fixture.original), "{outcome}");
    if outcome == "trimmed" {
        assert!(!exists(&fixture.trimmed));
    }
    assert!(exists(&fixture.replacement), "{outcome}");
    fixture.assert_lease_held();
    assert_eq!(
        fixture.transcriber.calls().len(),
        if trimming { 0 } else { 1 },
        "Old trim must not start transcription"
    );
    fixture.complete_b(|| events.lock().unwrap().clone()).await;
    fixture.remove_files();
}

// Swift: ConnectionTestCoordinatorTests.swift::testReentrantCallbacksPreserveReplacement
#[tokio::test]
async fn reentrant_callbacks_preserve_replacement() {
    for boundary in [
        "requestingPermission",
        "recording",
        "testing",
        "successSnapshot",
        "failureSnapshot",
        "noSpeechSnapshot",
        "idle",
        "recordingStarted",
        "recordingStopped",
        "succeeded",
        "failed",
    ] {
        assert_reentrant_callback(boundary, false).await;
    }
}

fn snapshot_handler(
    restarted: &Arc<AtomicBool>,
    snapshots_after_restart: &Arc<Mutex<Vec<ConnectionTestState>>>,
    restart_on: impl Fn(&ConnectionTestState) -> bool + Send + Sync + 'static,
    restart: &Arc<dyn Fn() + Send + Sync>,
) -> Arc<dyn Fn(ConnectionTestSnapshot) + Send + Sync> {
    let (restarted, snapshots, restart) = (
        restarted.clone(),
        snapshots_after_restart.clone(),
        restart.clone(),
    );
    Arc::new(move |snapshot| {
        if restarted.load(Ordering::SeqCst) {
            let mut snapshots = snapshots.lock().unwrap();
            if snapshot.state == ConnectionTestState::RequestingPermission || !snapshots.is_empty()
            {
                snapshots.push(snapshot.state.clone());
            }
        }
        if !restarted.load(Ordering::SeqCst) && restart_on(&snapshot.state) {
            restart();
        }
    })
}

async fn assert_reentrant_callback(boundary: &'static str, frozen_stop: bool) {
    let fixture = Arc::new(Fixture::new(frozen_stop));
    let coordinator = fixture.coordinator.clone();
    let restarted = Arc::new(AtomicBool::new(false));
    let events_after_restart = Events::default();
    let snapshots_after_restart = Arc::new(Mutex::new(Vec::<ConnectionTestState>::new()));
    let restart: Arc<dyn Fn() + Send + Sync> = {
        let (fixture, restarted) = (fixture.clone(), restarted.clone());
        Arc::new(move || {
            if restarted.swap(true, Ordering::SeqCst) {
                return;
            }
            fixture.coordinator.cancel();
            fixture.start_b();
        })
    };
    let target_state = match boundary {
        "requestingPermission" => Some(ConnectionTestState::RequestingPermission),
        "recording" => Some(ConnectionTestState::Recording),
        "testing" => Some(ConnectionTestState::Testing),
        "successSnapshot" => Some(succeeded(8)),
        "failureSnapshot" => Some(ConnectionTestState::Failed(
            ConnectionTestFailure::TranscriptionFailed {
                message: "Visible failure".into(),
            },
        )),
        "noSpeechSnapshot" => Some(ConnectionTestState::Failed(
            ConnectionTestFailure::NoSpeechDetected,
        )),
        _ => None,
    };
    coordinator.set_on_snapshot(Some(snapshot_handler(
        &restarted,
        &snapshots_after_restart,
        move |state| boundary != "idle" && Some(state) == target_state.as_ref(),
        &restart,
    )));
    coordinator.set_on_event(Some({
        let (restarted, events, restart) = (
            restarted.clone(),
            events_after_restart.clone(),
            restart.clone(),
        );
        let target = match boundary {
            "recordingStarted" => Some(ConnectionTestEvent::RecordingStarted),
            "recordingStopped" => Some(ConnectionTestEvent::RecordingStopped),
            "succeeded" => Some(ConnectionTestEvent::Succeeded),
            "failed" | "noSpeechFailed" => Some(ConnectionTestEvent::Failed),
            _ => None,
        };
        Arc::new(move |event| {
            if restarted.load(Ordering::SeqCst) {
                events.lock().unwrap().push(event);
            }
            if Some(event) == target {
                restart();
            }
        })
    }));
    // Installing onSnapshot publishes initial idle; arm only through A's cancellation outcome.
    if boundary == "idle" {
        coordinator.set_on_snapshot(None);
    }
    let early = ["requestingPermission", "recording", "recordingStarted"].contains(&boundary);
    let finish_boundary = ["testing", "recordingStopped"].contains(&boundary);
    fixture.start_a(!early && !finish_boundary).await;
    if !early {
        if boundary == "idle" {
            coordinator.set_on_snapshot(Some(snapshot_handler(
                &restarted,
                &snapshots_after_restart,
                |state| *state == ConnectionTestState::Idle,
                &restart,
            )));
        }
        fixture.finish_a();
        if frozen_stop {
            assert_eq!(coordinator.state(), ConnectionTestState::Testing);
        }
        if finish_boundary {
            // A correctly guarded finish may return before scheduling transcription.
            wait_until("A cleaned or suspended", || {
                !exists(&fixture.original)
                    || fixture.trimmer.calls().len() == 1
                    || fixture.transcriber.calls().len() == 1
            })
            .await;
            if fixture.trimmer.calls().len() == 1 {
                fixture
                    .trimmer
                    .resolve(AudioCaptureTrimResult::Unchanged(fixture.original.clone()));
                wait_until("A cleaned or transcribing", || {
                    !exists(&fixture.original) || fixture.transcriber.calls().len() == 1
                })
                .await;
            }
            if fixture.transcriber.calls().len() == 1 {
                fixture.transcriber.succeed("late");
            }
        } else if ["noSpeechSnapshot", "noSpeechFailed"].contains(&boundary) {
            fixture.wait_for_a(true).await;
            fixture
                .trimmer
                .resolve(AudioCaptureTrimResult::NoSpeechDetected);
        } else {
            fixture.wait_for_a(true).await;
            fixture
                .trimmer
                .resolve(AudioCaptureTrimResult::Unchanged(fixture.original.clone()));
            if !restarted.load(Ordering::SeqCst) {
                fixture.wait_for_a(false).await;
                if ["failureSnapshot", "failed"].contains(&boundary) {
                    fixture.transcriber.fail(stub_error());
                } else if boundary == "idle" {
                    fixture.transcriber.fail(PortError::Cancelled);
                } else {
                    fixture.transcriber.succeed("verified");
                }
            }
        }
        fixture.wait_for_cleanup(&fixture.original).await;
    }
    wait_until(&format!("replacement recording at {boundary}"), || {
        restarted.load(Ordering::SeqCst) && coordinator.state() == ConnectionTestState::Recording
    })
    .await;
    assert!(restarted.load(Ordering::SeqCst), "{boundary}");
    assert_eq!(
        *snapshots_after_restart.lock().unwrap(),
        [
            ConnectionTestState::RequestingPermission,
            ConnectionTestState::Recording
        ],
        "{boundary}"
    );
    assert_eq!(
        *events_after_restart.lock().unwrap(),
        [ConnectionTestEvent::RecordingStarted],
        "{boundary}"
    );
    assert!(exists(&fixture.replacement), "{boundary}");
    fixture.assert_lease_held();
    coordinator.set_on_snapshot(None);
    fixture
        .complete_b(|| events_after_restart.lock().unwrap().clone())
        .await;
    fixture.remove_files();
}

// Swift: ConnectionTestCoordinatorTests.swift::testTerminalCleanup
#[tokio::test]
async fn terminal_cleanup() {
    for outcome in ["success", "failure", "cancellation", "noSpeech", "cancel"] {
        let fixture = Fixture::new(false);
        let events = Events::default();
        fixture
            .coordinator
            .set_on_event(Some(recorder_events(&events)));
        fixture.start_a(true).await;
        fixture.finish_a();
        fixture.wait_for_a(true).await;
        let (expected_state, expected_events) = if outcome == "noSpeech" {
            fixture
                .trimmer
                .resolve(AudioCaptureTrimResult::NoSpeechDetected);
            (
                ConnectionTestState::Failed(ConnectionTestFailure::NoSpeechDetected),
                vec![ConnectionTestEvent::Failed],
            )
        } else if outcome == "cancel" {
            fixture.coordinator.cancel();
            fixture
                .trimmer
                .resolve(AudioCaptureTrimResult::Trimmed(fixture.trimmed.clone()));
            (ConnectionTestState::Idle, vec![])
        } else {
            fixture
                .trimmer
                .resolve(AudioCaptureTrimResult::Trimmed(fixture.trimmed.clone()));
            fixture.wait_for_a(false).await;
            match outcome {
                "success" => {
                    fixture.transcriber.succeed("verified");
                    (succeeded(8), vec![ConnectionTestEvent::Succeeded])
                }
                "failure" => {
                    fixture.transcriber.fail(stub_error());
                    (
                        ConnectionTestState::Failed(ConnectionTestFailure::TranscriptionFailed {
                            message: "Visible failure".into(),
                        }),
                        vec![ConnectionTestEvent::Failed],
                    )
                }
                _ => {
                    fixture.transcriber.fail(PortError::Cancelled);
                    (ConnectionTestState::Idle, vec![])
                }
            }
        };
        let cleaned = if outcome == "noSpeech" {
            &fixture.original
        } else {
            &fixture.trimmed
        };
        fixture.wait_for_cleanup(cleaned).await;
        assert_eq!(fixture.coordinator.state(), expected_state, "{outcome}");
        let terminal_events: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .copied()
            .filter(|event| {
                matches!(
                    event,
                    ConnectionTestEvent::Succeeded | ConnectionTestEvent::Failed
                )
            })
            .collect();
        assert_eq!(terminal_events, expected_events, "{outcome}");
        assert!(!exists(&fixture.original), "{outcome}");
        if outcome != "noSpeech" {
            assert!(!exists(&fixture.trimmed), "{outcome}");
        }
        assert_lease_available(&fixture.arbiter);
        fixture.remove_files();
    }
}

// App `Features/ConnectionTestCoordinatorTests.swift`: no session arbiter, as in Swift.

struct AppFixture {
    recorder: Arc<RecorderSpy>,
    transcriber: Arc<TranscriberSpy>,
    log: Arc<TestLogStore>,
    clock: Arc<TestClock>,
    coordinator: ConnectionTestCoordinator,
    events: Events,
}

impl AppFixture {
    fn new(
        permission: bool,
        transcription: Result<String, PortError>,
        trimmer: Option<Arc<AudioCaptureTrimmerSpy>>,
    ) -> Self {
        let recorder = Arc::new(RecorderSpy::default());
        let transcriber = Arc::new(TranscriberSpy::new(transcription));
        let log = Arc::new(TestLogStore::default());
        let clock = Arc::new(TestClock::default());
        let permissions = PermissionSpy::default();
        *permissions.permission.lock().unwrap() = permission;
        let mut dependencies = ConnectionTestDependencies::new(
            recorder.clone(),
            Arc::new(permissions),
            transcriber.clone(),
            log.clone(),
        );
        if let Some(trimmer) = trimmer {
            dependencies.audio_capture_trimmer = trimmer;
        }
        let coordinator = ConnectionTestCoordinator::new(
            dependencies,
            test_runtime(clock.clone(), Arc::new(NeverSleeper)),
        );
        let events = Events::default();
        coordinator.set_on_event(Some(recorder_events(&events)));
        Self {
            recorder,
            transcriber,
            log,
            clock,
            coordinator,
            events,
        }
    }

    fn logged(&self, predicate: impl Fn(&str) -> bool) -> bool {
        self.log
            .entries()
            .iter()
            .any(|entry| predicate(&entry.message))
    }

    /// Records for one second, then finishes with `request`.
    async fn record_and_finish(&self, request: TranscriptionRequest) {
        let url = audio_file();
        self.recorder.state().stop_url = Some(url);
        self.coordinator.start(None, SYSTEM_DEFAULT, true, false);
        wait_until("recording", || {
            self.coordinator.state() == ConnectionTestState::Recording
        })
        .await;
        self.clock.advance(1.0);
        self.coordinator.finish(Some(request));
        wait_until("finished", || self.coordinator.state().is_inactive()).await;
    }
}

fn stt_request(
    api_key: &str,
    prompt: Option<&str>,
    language: Option<&str>,
) -> TranscriptionRequest {
    TranscriptionRequest::new(
        test_stt_configuration(),
        api_key,
        prompt.map(Into::into),
        language.map(Into::into),
    )
}

// Swift: ConnectionTestCoordinatorTests.swift:213 testInvalidConfigurationFailsBeforePermissionOrCapture
#[tokio::test]
async fn invalid_configuration_fails_before_permission_or_capture() {
    let fixture = AppFixture::new(true, Ok("ok".into()), None);
    let request = TranscriptionRequest::new(
        ProviderConfiguration::new("Invalid", "", "responses", ""),
        "",
        None,
        None,
    );

    fixture
        .coordinator
        .start(Some(request), SYSTEM_DEFAULT, true, false);

    assert_eq!(
        fixture.coordinator.state(),
        ConnectionTestState::Failed(ConnectionTestFailure::InvalidConfiguration(vec![
            ProviderValidationIssue::InvalidEndpoint,
            ProviderValidationIssue::MissingModel,
            ProviderValidationIssue::MissingApiKey,
        ]))
    );
    assert_eq!(fixture.recorder.state().start_count, 0);
    assert_eq!(fixture.recorder.state().cancel_count, 0);
}

// Swift: ConnectionTestCoordinatorTests.swift:232 testPermissionDeniedProducesTypedFailureAndEvent
#[tokio::test]
async fn permission_denied_produces_typed_failure_and_event() {
    let fixture = AppFixture::new(false, Ok("ok".into()), None);

    fixture.coordinator.start(None, SYSTEM_DEFAULT, true, false);
    wait_until("permission failure", || {
        fixture.coordinator.state().is_inactive()
    })
    .await;

    assert_eq!(
        fixture.coordinator.state(),
        ConnectionTestState::Failed(ConnectionTestFailure::MicrophonePermissionDenied)
    );
    assert_eq!(
        *fixture.events.lock().unwrap(),
        [ConnectionTestEvent::Failed]
    );
    assert!(fixture.logged(|message| message.contains("Microphone access was denied")));
}

// Swift: ConnectionTestCoordinatorTests.swift:256 testConnectionTestForwardsSelectedAudioInputAndLogsFallback
#[tokio::test]
async fn connection_test_forwards_selected_audio_input_and_logs_fallback() {
    let fixture = AppFixture::new(true, Ok("ok".into()), None);
    fixture.recorder.state().start_result = AudioInputStartResult::FellBackToSystemDefault;
    let input = AudioInputSelection::Device(AudioInputDeviceReference {
        uid: "usb-mic".into(),
        name: "USB Microphone".into(),
    });

    fixture.coordinator.start(None, input.clone(), true, false);
    wait_until("recording", || {
        fixture.coordinator.state() == ConnectionTestState::Recording
    })
    .await;

    assert_eq!(fixture.recorder.state().started_inputs, [input]);
    assert!(fixture.logged(|message| {
        message == "Selected microphone unavailable; using the macOS default input."
    }));
    fixture.coordinator.cancel();
}

// Swift: ConnectionTestCoordinatorTests.swift:278 testSuccessfulConnectionForwardsRequestAndCleansCapture
#[tokio::test]
async fn successful_connection_forwards_request_and_cleans_capture() {
    let fixture = AppFixture::new(true, Ok("verified".into()), None);

    fixture
        .record_and_finish(stt_request("secret", Some("prompt"), Some("fr")))
        .await;

    assert_eq!(fixture.coordinator.state(), succeeded(8));
    let calls = fixture.transcriber.calls();
    assert_eq!(calls[0].api_key, "secret");
    assert_eq!(calls[0].prompt.as_deref(), Some("prompt"));
    assert_eq!(calls[0].language.as_deref(), Some("fr"));
    assert_eq!(fixture.recorder.state().delete_count, 1);
    assert_eq!(
        *fixture.events.lock().unwrap(),
        [
            ConnectionTestEvent::RecordingStarted,
            ConnectionTestEvent::RecordingStopped,
            ConnectionTestEvent::Succeeded
        ]
    );
}

// Swift: ConnectionTestCoordinatorTests.swift:318 testNoSpeechCaptureDoesNotReachTheConnectionTestTranscriber
#[tokio::test]
async fn no_speech_capture_does_not_reach_the_connection_test_transcriber() {
    let trimmer = Arc::new(AudioCaptureTrimmerSpy::new(
        AudioCaptureTrimResult::NoSpeechDetected,
    ));
    let fixture = AppFixture::new(true, Ok("ok".into()), Some(trimmer.clone()));

    fixture
        .record_and_finish(stt_request("secret", None, Some("fr")))
        .await;

    assert_eq!(
        fixture.coordinator.state(),
        ConnectionTestState::Failed(ConnectionTestFailure::NoSpeechDetected)
    );
    assert_eq!(trimmer.calls().len(), 1);
    assert!(fixture.transcriber.calls().is_empty());
    assert_eq!(fixture.recorder.state().delete_count, 1);
}

// Swift: ConnectionTestCoordinatorTests.swift:347 testTranscriptionFailureIsTypedAndSafe
// The Rust stub error's visible message is "Visible failure" (Swift: "Visible app failure").
#[tokio::test]
async fn transcription_failure_is_typed_and_safe() {
    let fixture = AppFixture::new(true, Err(stub_error()), None);

    fixture.record_and_finish(stt_request("", None, None)).await;

    assert_eq!(
        fixture.coordinator.state(),
        ConnectionTestState::Failed(ConnectionTestFailure::TranscriptionFailed {
            message: "Visible failure".into(),
        })
    );
}
