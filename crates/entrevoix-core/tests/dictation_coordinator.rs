//! Port of Swift `DictationCoordinatorTests.swift`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use entrevoix_core::application::{
    CleanupPlan, CleanupPlanKind, CleanupStep, DictationCoordinator, DictationDependencies,
    DictationEvent, DictationRequest, DictationSnapshot, SessionArbiter, Sleeping,
    TranscriptionRequest,
};
use entrevoix_core::domain::{
    AudioInputDeviceReference, AudioInputSelection, AudioInputStartResult, CleanupApiFormat,
    CleanupFailurePolicy, DictationFailure, DictationState, OutputMode, PortError,
    ProviderConfiguration, TextDeliveryResult,
};
use entrevoix_core::ports::{
    AudioCaptureTrimResult, AudioCaptureTrimming, AudioRecording, MicrophonePermissionRequesting,
    PassthroughAudioCaptureTrimmer, SessionArbitrating, SessionKind, SpeechTranscribing,
    TextCleaning,
};
use entrevoix_core::test_support::{
    AudioCaptureTrimmerSpy, CleanerSpy, ControlledCaptureTrimmer, ControlledCleaner,
    ControlledTranscriber, DeliverySpy, ImmediateSleeper, NeverSleeper, PendingPermissionProvider,
    PermissionSpy, RecorderSpy, SequencedCleanerSpy, SuspendedTestClock, TestClock, TestLogStore,
    TranscriberSpy, stub_error, temporary_audio_file, test_dictation_request, test_runtime,
    test_stt_configuration, wait_until,
};
use uuid::Uuid;

const SYSTEM_DEFAULT: AudioInputSelection = AudioInputSelection::SystemDefault;

struct Deps {
    recorder: Arc<dyn AudioRecording>,
    transcriber: Arc<dyn SpeechTranscribing>,
    cleaner: Arc<dyn TextCleaning>,
    trimmer: Arc<dyn AudioCaptureTrimming>,
    delivery: Arc<DeliverySpy>,
    permission: Arc<dyn MicrophonePermissionRequesting>,
    arbiter: Option<Arc<dyn SessionArbitrating>>,
    sleeper: Arc<dyn Sleeping>,
}

impl Default for Deps {
    fn default() -> Self {
        Self {
            recorder: Arc::new(RecorderSpy::default()),
            transcriber: Arc::new(TranscriberSpy::default()),
            cleaner: Arc::new(CleanerSpy::default()),
            trimmer: Arc::new(PassthroughAudioCaptureTrimmer),
            delivery: Arc::default(),
            permission: Arc::new(PermissionSpy::default()),
            arbiter: None,
            // Swift's default is a real 600 s sleep, which never ends within a test.
            sleeper: Arc::new(NeverSleeper),
        }
    }
}

struct Context {
    coordinator: DictationCoordinator,
    clock: Arc<TestClock>,
    logs: Arc<TestLogStore>,
    delivery: Arc<DeliverySpy>,
}

impl Context {
    fn logs(&self) -> Vec<String> {
        self.logs
            .entries()
            .into_iter()
            .map(|entry| entry.message)
            .collect()
    }

    fn delivered_texts(&self) -> Vec<String> {
        self.delivery
            .state()
            .deliveries
            .iter()
            .map(|(text, _)| text.clone())
            .collect()
    }

    fn first_delivery(&self) -> Option<(String, OutputMode)> {
        self.delivery.state().deliveries.first().cloned()
    }

    fn start(&self) {
        self.coordinator
            .start_recording(None, SYSTEM_DEFAULT, true, false);
    }

    fn is_terminal(&self) -> bool {
        matches!(
            self.coordinator.state(),
            DictationState::Idle | DictationState::Error(_)
        )
    }
}

fn make_context(deps: Deps) -> Context {
    let clock = Arc::new(TestClock::default());
    let logs = Arc::new(TestLogStore::default());
    let mut dependencies = DictationDependencies::new(
        deps.recorder,
        deps.permission,
        deps.delivery.clone(),
        deps.transcriber,
        deps.cleaner,
        logs.clone(),
    );
    dependencies.audio_capture_trimmer = deps.trimmer;
    dependencies.session_arbiter = deps.arbiter;
    Context {
        coordinator: DictationCoordinator::new(
            dependencies,
            test_runtime(clock.clone(), deps.sleeper),
        ),
        clock,
        logs,
        delivery: deps.delivery,
    }
}

fn audio_file() -> PathBuf {
    temporary_audio_file(b"audio").unwrap()
}

fn exists(path: &Path) -> bool {
    path.exists()
}

fn remove(paths: &[&PathBuf]) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

fn test_request() -> DictationRequest {
    DictationRequest {
        transcription: TranscriptionRequest::new(
            test_stt_configuration(),
            "stt-secret",
            None,
            Some("fr".to_owned()),
        ),
        cleanup: None,
        output_mode: OutputMode::Clipboard,
    }
}

fn replacement_request() -> DictationRequest {
    DictationRequest {
        transcription: TranscriptionRequest::new(
            ProviderConfiguration::new("B", "https://b.example.com/v1", "transcribe", "b-model"),
            "b-test-credential",
            Some("B prompt".to_owned()),
            Some("en".to_owned()),
        ),
        cleanup: None,
        output_mode: OutputMode::Paste,
    }
}

fn device(uid: &str, name: &str) -> AudioInputSelection {
    AudioInputSelection::Device(AudioInputDeviceReference {
        uid: uid.to_owned(),
        name: name.to_owned(),
    })
}

fn clean_step(name: &str, prompt: &str) -> CleanupStep {
    CleanupStep {
        prompt_id: Uuid::new_v4(),
        prompt_name: name.to_owned(),
        prompt: prompt.to_owned(),
    }
}

fn workflow_plan(name: &str, steps: Vec<CleanupStep>) -> CleanupPlan {
    CleanupPlan::new(
        ProviderConfiguration::openai_responses(),
        "cleanup-secret",
        CleanupApiFormat::Responses,
        CleanupFailurePolicy::Stop,
        CleanupPlanKind::Workflow {
            id: Uuid::new_v4(),
            name: name.to_owned(),
        },
        steps,
    )
}

/// Swift `stopCoordinator` from `TestSupport.swift`.
fn stop_coordinator(
    coordinator: &DictationCoordinator,
    cleanup_enabled: bool,
    cleanup_failure_policy: CleanupFailurePolicy,
    output_mode: OutputMode,
) {
    let cleanup = cleanup_enabled.then(|| {
        CleanupPlan::new(
            ProviderConfiguration::openai_responses(),
            "cleanup-secret",
            CleanupApiFormat::Responses,
            cleanup_failure_policy,
            CleanupPlanKind::Prompt,
            vec![clean_step("Clean", "clean it")],
        )
    });
    let mut request = test_dictation_request(cleanup);
    request.output_mode = output_mode;
    coordinator.stop_recording(Some(request));
}

fn stop_default(coordinator: &DictationCoordinator) {
    stop_coordinator(
        coordinator,
        false,
        CleanupFailurePolicy::UseRawTranscript,
        OutputMode::Clipboard,
    );
}

async fn record_and_stop(
    context: &Context,
    cleanup_enabled: bool,
    cleanup_failure_policy: CleanupFailurePolicy,
) {
    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop_coordinator(
        &context.coordinator,
        cleanup_enabled,
        cleanup_failure_policy,
        OutputMode::Clipboard,
    );
    wait_until("terminal state", || context.is_terminal()).await;
}

async fn record_and_stop_with(context: &Context, request: DictationRequest) {
    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context.coordinator.stop_recording(Some(request));
    wait_until("terminal state", || context.is_terminal()).await;
}

fn assert_lease_held(arbiter: &SessionArbiter) {
    let competing = arbiter.acquire(SessionKind::ConnectionTest);
    if let Some(competing) = &competing {
        arbiter.release(competing);
    }
    assert!(
        competing.is_none(),
        "Replacement must retain exclusive ownership"
    );
}

fn assert_lease_available(arbiter: &SessionArbiter, context: &str) {
    let lease = arbiter.acquire(SessionKind::ConnectionTest);
    assert!(lease.is_some(), "{context}");
    if let Some(lease) = &lease {
        arbiter.release(lease);
    }
}

type Sink<T> = Arc<dyn Fn(T) + Send + Sync>;

fn collect<T: Clone + Send + 'static>() -> (Arc<Mutex<Vec<T>>>, Sink<T>) {
    let values = Arc::new(Mutex::new(Vec::new()));
    let sink = values.clone();
    (
        values,
        Arc::new(move |value| sink.lock().unwrap().push(value)),
    )
}

fn counter() -> (Arc<AtomicUsize>, Arc<dyn Fn() + Send + Sync>) {
    let count = Arc::new(AtomicUsize::new(0));
    let sink = count.clone();
    (
        count,
        Arc::new(move || {
            sink.fetch_add(1, Ordering::SeqCst);
        }),
    )
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopCompletesAndRetainsLegacyRequestPrecedence
#[tokio::test]
async fn frozen_stop_completes_and_retains_legacy_request_precedence() {
    let invalid = DictationRequest {
        transcription: TranscriptionRequest::new(
            ProviderConfiguration::new("Invalid", "", "", ""),
            "",
            None,
            None,
        ),
        cleanup: None,
        output_mode: OutputMode::Paste,
    };
    for mode in ["frozen", "changed", "invalid", "legacy"] {
        let url = audio_file();
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(url.clone());
        let transcriber = Arc::new(TranscriberSpy::new(Ok("ok".to_owned())));
        let arbiter = Arc::new(SessionArbiter::new());
        let context = make_context(Deps {
            recorder: recorder.clone(),
            transcriber: transcriber.clone(),
            arbiter: Some(arbiter.clone()),
            sleeper: Arc::new(SuspendedTestClock::default()),
            ..Deps::default()
        });
        let frozen = test_request();
        let supplied = replacement_request();
        let expected = if mode == "legacy" {
            supplied.clone()
        } else {
            frozen.clone()
        };
        context.coordinator.start_recording(
            (mode != "legacy").then(|| frozen.clone()),
            SYSTEM_DEFAULT,
            true,
            false,
        );
        wait_until("recording", || {
            context.coordinator.state() == DictationState::Recording
        })
        .await;
        context.clock.advance(1.0);
        match mode {
            "frozen" => context.coordinator.stop_recording(None),
            "invalid" => context.coordinator.stop_recording(Some(invalid.clone())),
            _ => context.coordinator.stop_recording(Some(supplied.clone())),
        }
        wait_until(&format!("capture deleted: {mode}"), || !exists(&url)).await;
        assert_eq!(context.coordinator.state(), DictationState::Idle, "{mode}");
        assert_eq!(
            context.coordinator.last_transcript().as_deref(),
            Some("ok"),
            "{mode}"
        );
        let calls = transcriber.calls();
        assert_eq!(calls.len(), 1, "{mode}");
        assert_eq!(
            calls[0].configuration, expected.transcription.configuration,
            "{mode}"
        );
        assert_eq!(calls[0].api_key, expected.transcription.api_key, "{mode}");
        assert_eq!(calls[0].prompt, expected.transcription.prompt, "{mode}");
        assert_eq!(calls[0].language, expected.transcription.language, "{mode}");
        assert_eq!(
            context.first_delivery().map(|(_, mode)| mode),
            Some(expected.output_mode),
            "{mode}"
        );
        assert_lease_available(&arbiter, mode);
        context.coordinator.cancel_recording();
        remove(&[&url]);
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopWithoutRequestCancelsBeforeDurationValidationOnce
#[tokio::test]
async fn frozen_stop_without_request_cancels_before_duration_validation_once() {
    for duration in [0.1, 1.0] {
        let url = audio_file();
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(url.clone());
        recorder.state().recording_url = Some(url.clone());
        let transcriber = Arc::new(TranscriberSpy::new(Ok("ok".to_owned())));
        let arbiter = Arc::new(SessionArbiter::new());
        let context = make_context(Deps {
            recorder: recorder.clone(),
            transcriber: transcriber.clone(),
            arbiter: Some(arbiter.clone()),
            sleeper: Arc::new(SuspendedTestClock::default()),
            ..Deps::default()
        });
        let (events, on_event) = collect::<DictationEvent>();
        context.coordinator.set_on_event(Some(on_event));
        context.start();
        wait_until("recording", || {
            context.coordinator.state() == DictationState::Recording
        })
        .await;
        context.clock.advance(duration);
        context.coordinator.stop_recording(None);
        assert_eq!(
            context.coordinator.state(),
            DictationState::Error(DictationFailure::SessionUnavailable)
        );
        assert_eq!(recorder.state().cancel_count, 1);
        assert_eq!(recorder.state().stop_count, 0);
        assert!(transcriber.calls().is_empty());
        assert!(!exists(&url));
        let terminal_events = events.lock().unwrap().clone();
        assert_eq!(
            terminal_events
                .iter()
                .filter(|event| **event == DictationEvent::SessionEnded)
                .count(),
            1
        );
        context.coordinator.stop_recording(None);
        assert_eq!(*events.lock().unwrap(), terminal_events);
        assert_eq!(recorder.state().cancel_count, 1);
        assert_lease_available(&arbiter, "lease");
        context.coordinator.cancel_recording();
        remove(&[&url]);
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopIgnoresIdleAndPendingPermissionThenCompletesNewRecording
#[tokio::test]
async fn frozen_stop_ignores_idle_and_pending_permission_then_completes_new_recording() {
    for supplied in [false, true] {
        let recorder = Arc::new(RecorderSpy::default());
        let permission = Arc::new(PendingPermissionProvider::default());
        let context = make_context(Deps {
            recorder: recorder.clone(),
            permission: permission.clone(),
            sleeper: Arc::new(SuspendedTestClock::default()),
            ..Deps::default()
        });
        let (events, on_event) = collect::<DictationEvent>();
        let (snapshots, on_snapshot) = collect::<DictationSnapshot>();
        context.coordinator.set_on_event(Some(on_event));
        context.coordinator.set_on_snapshot(Some(on_snapshot));
        let initial_snapshots = snapshots.lock().unwrap().clone();
        let stop = || {
            if supplied {
                context.coordinator.stop_recording(Some(test_request()));
            } else {
                context.coordinator.stop_recording(None);
            }
        };
        let recorder_calls = || {
            let state = recorder.state();
            state.start_count + state.stop_count + state.cancel_count
        };
        stop();
        assert_eq!(*snapshots.lock().unwrap(), initial_snapshots);
        assert!(events.lock().unwrap().is_empty());
        assert_eq!(recorder_calls(), 0);
        context
            .coordinator
            .start_recording(Some(test_request()), SYSTEM_DEFAULT, true, false);
        wait_until("permission suspended", || permission.is_pending()).await;
        let pending_snapshots = snapshots.lock().unwrap().clone();
        stop();
        assert_eq!(
            context.coordinator.state(),
            DictationState::RequestingPermission
        );
        assert_eq!(*snapshots.lock().unwrap(), pending_snapshots);
        assert!(permission.is_pending());
        assert!(events.lock().unwrap().is_empty());
        assert_eq!(recorder_calls(), 0);
        context.coordinator.cancel_recording();
        permission.resolve_permission(true);
        assert_eq!(context.coordinator.state(), DictationState::Idle);
        assert_eq!(recorder.state().start_count, 0);
        // A second permission request proves the canceled task cannot consume its grant.
        context
            .coordinator
            .start_recording(Some(test_request()), SYSTEM_DEFAULT, true, false);
        wait_until("second permission suspended", || permission.is_pending()).await;
        assert_eq!(
            context.coordinator.state(),
            DictationState::RequestingPermission
        );
        assert_eq!(recorder.state().start_count, 0);
        let url = audio_file();
        recorder.state().stop_url = Some(url.clone());
        permission.resolve_permission(true);
        wait_until("new recording", || {
            context.coordinator.state() == DictationState::Recording
        })
        .await;
        context.clock.advance(1.0);
        context.coordinator.stop_recording(None);
        wait_until("new capture cleanup", || !exists(&url)).await;
        assert_eq!(context.coordinator.state(), DictationState::Idle);
        context.coordinator.cancel_recording();
        permission.resolve_permission(true);
        remove(&[&url]);
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopHonorsExactMinimumDuration
#[tokio::test]
async fn frozen_stop_honors_exact_minimum_duration() {
    for duration in [0.249, 0.250] {
        let url = audio_file();
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(url.clone());
        recorder.state().recording_url = Some(url.clone());
        let transcriber = Arc::new(TranscriberSpy::new(Ok("ok".to_owned())));
        let context = make_context(Deps {
            recorder: recorder.clone(),
            transcriber: transcriber.clone(),
            sleeper: Arc::new(SuspendedTestClock::default()),
            ..Deps::default()
        });
        context
            .coordinator
            .start_recording(Some(test_request()), SYSTEM_DEFAULT, true, false);
        wait_until("recording", || {
            context.coordinator.state() == DictationState::Recording
        })
        .await;
        context.clock.advance(duration);
        context.coordinator.stop_recording(None);
        wait_until("capture cleanup", || !exists(&url)).await;
        let too_short = duration < 0.25;
        assert_eq!(context.coordinator.state(), DictationState::Idle);
        assert_eq!(transcriber.calls().len(), if too_short { 0 } else { 1 });
        assert_eq!(recorder.state().cancel_count, if too_short { 1 } else { 0 });
        if !too_short {
            assert_eq!(context.coordinator.last_transcript().as_deref(), Some("ok"));
        }
        context.coordinator.cancel_recording();
        remove(&[&url]);
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopWatchdogCompletesAndEarlierStopSuppressesTimeout
#[tokio::test]
async fn frozen_stop_watchdog_completes_and_earlier_stop_suppresses_timeout() {
    for explicit_stop in [false, true] {
        let url = audio_file();
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(url.clone());
        let transcriber = Arc::new(TranscriberSpy::new(Ok("ok".to_owned())));
        let watchdog = Arc::new(SuspendedTestClock::default());
        let context = make_context(Deps {
            recorder: recorder.clone(),
            transcriber: transcriber.clone(),
            sleeper: watchdog.clone(),
            ..Deps::default()
        });
        let timeouts = Arc::new(AtomicUsize::new(0));
        let coordinator = context.coordinator.clone();
        let count = timeouts.clone();
        context
            .coordinator
            .set_on_recording_timeout(Some(Arc::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
                coordinator.stop_recording(None);
            })));
        context
            .coordinator
            .start_recording(Some(test_request()), SYSTEM_DEFAULT, true, false);
        wait_until("watchdog armed", || watchdog.pending_count() == 1).await;
        if explicit_stop {
            context.clock.advance(1.0);
            context.coordinator.stop_recording(None);
            wait_until("explicit stop cleanup", || !exists(&url)).await;
        }
        context.clock.advance(599.0);
        watchdog.advance(Duration::from_secs(599));
        tokio::task::yield_now().await;
        assert_eq!(timeouts.load(Ordering::SeqCst), 0);
        context.clock.advance(1.0);
        watchdog.advance(Duration::from_secs(1));
        wait_until("watchdog cleanup", || !exists(&url)).await;
        assert_eq!(
            timeouts.load(Ordering::SeqCst),
            if explicit_stop { 0 } else { 1 }
        );
        assert_eq!(context.coordinator.state(), DictationState::Idle);
        let calls = transcriber.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            calls[0].configuration,
            test_request().transcription.configuration
        );
        context.coordinator.set_on_recording_timeout(None);
        context.coordinator.cancel_recording();
        remove(&[&url]);
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopLateTranscriptionPreservesReplacement
#[tokio::test]
async fn frozen_stop_late_transcription_preserves_replacement() {
    for outcome in ["success", "failure"] {
        assert_late_completion_isolation(outcome, true).await;
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopLateTrimmingPreservesReplacement
#[tokio::test]
async fn frozen_stop_late_trimming_preserves_replacement() {
    for outcome in ["unchanged", "trimmed", "noSpeech"] {
        assert_late_completion_isolation(outcome, true).await;
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopReentrantTerminalCallbacksPreserveReplacement
#[tokio::test]
async fn frozen_stop_reentrant_terminal_callbacks_preserve_replacement() {
    for boundary in ["processing", "sessionEnded"] {
        assert_reentrant_completion(boundary, "success", true).await;
    }
}

// Swift: DictationCoordinatorTests.swift::testFrozenStopReentrantSnapshotsPreserveReplacement
#[tokio::test]
async fn frozen_stop_reentrant_snapshots_preserve_replacement() {
    for boundary in ["lastTranscript", "lastAudioURL", "state"] {
        assert_reentrant_completion(boundary, "success", true).await;
    }
}

// Swift: DictationCoordinatorTests.swift::testPermissionDeniedAndErrorDismissal
#[tokio::test]
async fn permission_denied_and_error_dismissal() {
    let permission = Arc::new(PermissionSpy::default());
    *permission.permission.lock().unwrap() = false;
    let context = make_context(Deps {
        permission,
        ..Deps::default()
    });

    context.start();
    wait_until("permission failure", || {
        context.coordinator.state() != DictationState::RequestingPermission
    })
    .await;

    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::MicrophonePermissionDenied)
    );
    assert!(
        context
            .logs()
            .last()
            .is_some_and(|message| message.starts_with("Error: Microphone access"))
    );
    context.start();
    assert_ne!(
        context.coordinator.state(),
        DictationState::RequestingPermission
    );
    context.coordinator.dismiss_error();
    assert_eq!(context.coordinator.state(), DictationState::Idle);
    context.coordinator.dismiss_error();
    assert_eq!(context.coordinator.state(), DictationState::Idle);
}

// Swift: DictationCoordinatorTests.swift::testCancelWhilePermissionIsPendingIgnoresLateGrant
#[tokio::test]
async fn cancel_while_permission_is_pending_ignores_late_grant() {
    let recorder = Arc::new(RecorderSpy::default());
    let permission = Arc::new(PendingPermissionProvider::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        permission: permission.clone(),
        ..Deps::default()
    });

    context.start();
    assert_eq!(
        context.coordinator.state(),
        DictationState::RequestingPermission
    );
    tokio::task::yield_now().await;
    context.coordinator.cancel_recording();
    permission.resolve_permission(true);
    tokio::task::yield_now().await;

    assert_eq!(context.coordinator.state(), DictationState::Idle);
    assert_eq!(recorder.state().start_count, 0);
    assert_eq!(recorder.state().cancel_count, 1);
}

// Swift: DictationCoordinatorTests.swift::testRecorderStartFailureUsesSafeLog
#[tokio::test]
async fn recorder_start_failure_uses_safe_log() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().start_error = Some(stub_error());
    let context = make_context(Deps {
        recorder,
        ..Deps::default()
    });

    context.start();
    wait_until("start error", || {
        context.coordinator.state() != DictationState::RequestingPermission
    })
    .await;

    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::RecordingFailed {
            message: "Visible failure".into()
        })
    );
    assert_eq!(
        context.logs().last().map(String::as_str),
        Some("Error: Safe failure")
    );
}

// Swift: DictationCoordinatorTests.swift::testRecordingStartsWithoutAudioProcessingOptions
#[tokio::test]
async fn recording_starts_without_audio_processing_options() {
    let context = make_context(Deps::default());
    let request = test_dictation_request(None);

    context
        .coordinator
        .start_recording(Some(request), SYSTEM_DEFAULT, true, false);
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;

    context.coordinator.cancel_recording();
}

// Swift: DictationCoordinatorTests.swift::testNoSpeechCaptureDoesNotReachTheTranscriber
#[tokio::test]
async fn no_speech_capture_does_not_reach_the_transcriber() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let trimmer = Arc::new(AudioCaptureTrimmerSpy::new(
        AudioCaptureTrimResult::NoSpeechDetected,
    ));
    let transcriber = Arc::new(TranscriberSpy::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        transcriber: transcriber.clone(),
        trimmer: trimmer.clone(),
        ..Deps::default()
    });

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context.coordinator.stop_recording(Some(test_request()));
    wait_until("no speech", || {
        context.coordinator.state() == DictationState::Error(DictationFailure::NoSpeechDetected)
    })
    .await;

    assert_eq!(trimmer.calls().len(), 1);
    assert!(transcriber.calls().is_empty());
    assert_eq!(recorder.state().delete_count, 1);
}

// Swift: DictationCoordinatorTests.swift::testTrimmedCaptureIsSentToTheTranscriber
#[tokio::test]
async fn trimmed_capture_is_sent_to_the_transcriber() {
    let recorder = Arc::new(RecorderSpy::default());
    let original = audio_file();
    let trimmed = audio_file();
    recorder.state().stop_url = Some(original.clone());
    let trimmer = Arc::new(AudioCaptureTrimmerSpy::new(
        AudioCaptureTrimResult::Trimmed(trimmed.clone()),
    ));
    let transcriber = Arc::new(TranscriberSpy::default());
    let context = make_context(Deps {
        recorder,
        transcriber: transcriber.clone(),
        trimmer,
        ..Deps::default()
    });

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context.coordinator.stop_recording(Some(test_request()));
    wait_until("completion", || {
        context.coordinator.state() == DictationState::Idle
    })
    .await;

    assert_eq!(
        transcriber
            .calls()
            .first()
            .map(|call| call.audio_path.clone()),
        Some(trimmed.clone())
    );
    assert!(!exists(&original));
    assert!(!exists(&trimmed));
}

// Swift: DictationCoordinatorTests.swift::testDisabledSilenceTrimmingBypassesTheTrimmer
#[tokio::test]
async fn disabled_silence_trimming_bypasses_the_trimmer() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let trimmer = Arc::new(AudioCaptureTrimmerSpy::new(
        AudioCaptureTrimResult::NoSpeechDetected,
    ));
    let context = make_context(Deps {
        recorder,
        trimmer: trimmer.clone(),
        ..Deps::default()
    });
    let request = test_request();

    context
        .coordinator
        .start_recording(Some(request.clone()), SYSTEM_DEFAULT, false, false);
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context.coordinator.stop_recording(Some(request));
    wait_until("completion", || {
        context.coordinator.state() == DictationState::Idle
    })
    .await;

    assert_eq!(trimmer.calls().len(), 0);
}

// Swift: DictationCoordinatorTests.swift::testReducingInternalPausesProcessesCaptureWithoutEdgeTrimming
#[tokio::test]
async fn reducing_internal_pauses_processes_capture_without_edge_trimming() {
    let recorder = Arc::new(RecorderSpy::default());
    let url = audio_file();
    recorder.state().stop_url = Some(url.clone());
    let trimmer = Arc::new(AudioCaptureTrimmerSpy::new(
        AudioCaptureTrimResult::Unchanged(url),
    ));
    let context = make_context(Deps {
        recorder,
        trimmer: trimmer.clone(),
        ..Deps::default()
    });
    let request = test_request();

    context
        .coordinator
        .start_recording(Some(request.clone()), SYSTEM_DEFAULT, false, true);
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context.coordinator.stop_recording(Some(request));
    wait_until("completion", || {
        context.coordinator.state() == DictationState::Idle
    })
    .await;

    let calls = trimmer.calls();
    let call = calls.first().expect("trim call");
    assert!(!call.remove_edge_silence);
    assert!(call.reduce_internal_pauses);
}

// Swift: DictationCoordinatorTests.swift::testRecordingForwardsTheFrozenAudioInputToTheRecorder
#[tokio::test]
async fn recording_forwards_the_frozen_audio_input_to_the_recorder() {
    let recorder = Arc::new(RecorderSpy::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        ..Deps::default()
    });
    let input = device("usb-mic", "USB Microphone");

    context
        .coordinator
        .start_recording(None, input.clone(), true, false);
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;

    assert_eq!(recorder.state().started_inputs, vec![input]);
    context.coordinator.cancel_recording();
}

// Swift: DictationCoordinatorTests.swift::testAudioInputFallbackIsLoggedWithoutDeviceDetails
#[tokio::test]
async fn audio_input_fallback_is_logged_without_device_details() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().start_result = AudioInputStartResult::FellBackToSystemDefault;
    let context = make_context(Deps {
        recorder,
        ..Deps::default()
    });

    context
        .coordinator
        .start_recording(None, device("private-uid", "Private Mic"), true, false);
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;

    let logs = context.logs();
    assert!(logs.iter().any(
        |message| message == "Selected microphone unavailable; using the macOS default input."
    ));
    assert!(
        !logs
            .iter()
            .any(|message| message.contains("private-uid") || message.contains("Private Mic"))
    );
    context.coordinator.cancel_recording();
}

// Swift: DictationCoordinatorTests.swift::testShortRecordingIsCancelledWithoutTranscription
#[tokio::test]
async fn short_recording_is_cancelled_without_transcription() {
    let recorder = Arc::new(RecorderSpy::default());
    let transcriber = Arc::new(TranscriberSpy::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        transcriber: transcriber.clone(),
        ..Deps::default()
    });

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    stop_default(&context.coordinator);

    assert_eq!(context.coordinator.state(), DictationState::Idle);
    assert_eq!(recorder.state().cancel_count, 1);
    assert_eq!(recorder.state().stop_count, 0);
    assert!(transcriber.calls().is_empty());
    assert!(
        context
            .logs()
            .iter()
            .any(|message| message.contains("less than 250 ms"))
    );
}

// Swift: DictationCoordinatorTests.swift::testMissingAudioFileEntersError
#[tokio::test]
async fn missing_audio_file_enters_error() {
    let recorder = Arc::new(RecorderSpy::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        ..Deps::default()
    });

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop_default(&context.coordinator);

    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::AudioUnavailable)
    );
    assert_eq!(recorder.state().stop_count, 1);
}

// Swift: DictationCoordinatorTests.swift::testSuccessfulTranscriptionForwardsArgumentsDeletesAudioAndCallsHooks
#[tokio::test]
async fn successful_transcription_forwards_arguments_deletes_audio_and_calls_hooks() {
    let recorder = Arc::new(RecorderSpy::default());
    let audio_url = audio_file();
    recorder.state().stop_url = Some(audio_url.clone());
    let transcriber = Arc::new(TranscriberSpy::new(Ok("Hello Entrevoix".to_owned())));
    let cleaner = Arc::new(CleanerSpy::default());
    let context = make_context(Deps {
        recorder,
        transcriber: transcriber.clone(),
        cleaner: cleaner.clone(),
        ..Deps::default()
    });
    let (started, on_started) = counter();
    let (stopped, on_stopped) = counter();
    context
        .coordinator
        .set_on_recording_started(Some(on_started));
    context
        .coordinator
        .set_on_recording_stopped(Some(on_stopped));

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop_coordinator(
        &context.coordinator,
        false,
        CleanupFailurePolicy::UseRawTranscript,
        OutputMode::Paste,
    );
    wait_until("delivery", || {
        context.coordinator.state() == DictationState::Idle
    })
    .await;

    let calls = transcriber.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].configuration, test_stt_configuration());
    assert_eq!(calls[0].api_key, "stt-secret");
    assert_eq!(calls[0].prompt.as_deref(), Some("prompt"));
    assert_eq!(calls[0].language.as_deref(), Some("fr"));
    assert_eq!(
        context.first_delivery(),
        Some(("Hello Entrevoix".to_owned(), OutputMode::Paste))
    );
    assert_eq!(
        context.coordinator.last_transcript().as_deref(),
        Some("Hello Entrevoix")
    );
    assert!(cleaner.calls().is_empty());
    assert_eq!(started.load(Ordering::SeqCst), 1);
    assert_eq!(stopped.load(Ordering::SeqCst), 1);
    assert!(!exists(&audio_url));
    assert_eq!(context.coordinator.last_audio_path(), None);
}

// Swift: DictationCoordinatorTests.swift::testCleanupSuccessUsesEnhancedText
#[tokio::test]
async fn cleanup_success_uses_enhanced_text() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let cleaner = Arc::new(CleanerSpy::new(Ok("cleaned".to_owned())));
    let context = make_context(Deps {
        recorder,
        cleaner: cleaner.clone(),
        ..Deps::default()
    });

    record_and_stop(&context, true, CleanupFailurePolicy::UseRawTranscript).await;

    assert_eq!(
        context.coordinator.last_transcript().as_deref(),
        Some("cleaned")
    );
    assert_eq!(
        context.delivered_texts().first().map(String::as_str),
        Some("cleaned")
    );
    let calls = cleaner.calls();
    assert_eq!(calls[0].text, "raw transcript");
    assert_eq!(calls[0].api_key, "cleanup-secret");
    assert_eq!(calls[0].prompt, "clean it");
}

// Swift: DictationCoordinatorTests.swift::testCleanupFailureCanUseRawTranscriptOrStop
#[tokio::test]
async fn cleanup_failure_can_use_raw_transcript_or_stop() {
    for policy in [
        CleanupFailurePolicy::UseRawTranscript,
        CleanupFailurePolicy::Stop,
    ] {
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(audio_file());
        let cleaner = Arc::new(CleanerSpy::new(Err(stub_error())));
        let context = make_context(Deps {
            recorder,
            cleaner,
            ..Deps::default()
        });

        record_and_stop(&context, true, policy).await;

        assert_eq!(
            context.coordinator.last_transcript().as_deref(),
            Some("raw transcript")
        );
        let logs = context.logs();
        if policy == CleanupFailurePolicy::UseRawTranscript {
            assert_eq!(context.coordinator.state(), DictationState::Idle);
            assert_eq!(context.delivered_texts().len(), 1);
            assert!(
                logs.iter()
                    .any(|message| message.contains("Using raw transcription"))
            );
        } else {
            assert_eq!(
                context.coordinator.state(),
                DictationState::Error(DictationFailure::CleanupFailed {
                    message: "Visible failure".into()
                })
            );
            assert!(context.delivered_texts().is_empty());
        }
        assert!(
            !logs
                .iter()
                .any(|message| message.contains("cleanup-secret"))
        );
    }
}

// Swift: DictationCoordinatorTests.swift::testWorkflowRunsEachPromptSequentiallyWithProgressAndSafeLogs
#[tokio::test]
async fn workflow_runs_each_prompt_sequentially_with_progress_and_safe_logs() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let cleaner = Arc::new(SequencedCleanerSpy::new(vec![
        Ok("first result".to_owned()),
        Ok("second result".to_owned()),
    ]));
    let context = make_context(Deps {
        recorder,
        cleaner: cleaner.clone(),
        ..Deps::default()
    });
    let first = clean_step("Clean", "secret prompt one");
    let second = clean_step("Professional", "secret prompt two");
    let plan = workflow_plan("Publish", vec![first, second]);
    let (events, on_event) = collect::<DictationEvent>();
    context.coordinator.set_on_event(Some(on_event));

    record_and_stop_with(&context, test_dictation_request(Some(plan))).await;

    let calls = cleaner.calls();
    assert_eq!(
        calls
            .iter()
            .map(|call| call.text.as_str())
            .collect::<Vec<_>>(),
        ["raw transcript", "first result"]
    );
    assert_eq!(
        calls
            .iter()
            .map(|call| call.prompt.as_str())
            .collect::<Vec<_>>(),
        ["secret prompt one", "secret prompt two"]
    );
    let progress: Vec<String> = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            DictationEvent::CleanupStepStarted { current, total } => {
                Some(format!("{current}/{total}"))
            }
            _ => None,
        })
        .collect();
    assert_eq!(progress, ["1/2", "2/2"]);
    assert_eq!(
        context.delivered_texts().first().map(String::as_str),
        Some("second result")
    );
    assert_eq!(context.coordinator.state(), DictationState::Idle);
    let logs = context.logs();
    assert!(
        logs.iter()
            .any(|message| message.contains("Workflow Publish step 1/2 completed"))
    );
    assert!(
        logs.iter()
            .any(|message| message.contains("Workflow Publish completed"))
    );
    assert!(
        !logs.iter().any(|message| message.contains("raw transcript")
            || message.contains("secret prompt")
            || message.contains("first result"))
    );
}

// Swift: DictationCoordinatorTests.swift::testWorkflowFailureDeliversLastSuccessfulResultAndReportsFailingStep
#[tokio::test]
async fn workflow_failure_delivers_last_successful_result_and_reports_failing_step() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let cleaner = Arc::new(SequencedCleanerSpy::new(vec![
        Ok("first result".to_owned()),
        Err(stub_error()),
    ]));
    let context = make_context(Deps {
        recorder,
        cleaner: cleaner.clone(),
        ..Deps::default()
    });
    let plan = workflow_plan(
        "Publish",
        vec![
            clean_step("Clean", "secret prompt one"),
            clean_step("Professional", "secret prompt two"),
            clean_step("Never reached", "secret prompt three"),
        ],
    );

    record_and_stop_with(&context, test_dictation_request(Some(plan))).await;

    assert_eq!(cleaner.calls().len(), 2);
    assert_eq!(
        context.delivered_texts().first().map(String::as_str),
        Some("first result")
    );
    assert_eq!(
        context.coordinator.last_transcript().as_deref(),
        Some("first result")
    );
    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::CleanupWorkflowFailed {
            step: 2,
            prompt_name: "Professional".to_owned(),
            message: "Visible failure".into(),
        })
    );
    let logs = context.logs();
    assert!(
        logs.iter()
            .any(|message| message.contains("Workflow Publish step 2/3 failed"))
    );
    assert!(
        !logs
            .iter()
            .any(|message| message.contains("first result") || message.contains("secret prompt"))
    );
}

// Swift: DictationCoordinatorTests.swift::testFirstWorkflowFailureDeliversRawTranscript
#[tokio::test]
async fn first_workflow_failure_delivers_raw_transcript() {
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(audio_file());
    let cleaner = Arc::new(SequencedCleanerSpy::new(vec![Err(stub_error())]));
    let context = make_context(Deps {
        recorder,
        cleaner,
        ..Deps::default()
    });
    let plan = workflow_plan("Publish", vec![clean_step("Clean", "secret prompt")]);

    record_and_stop_with(&context, test_dictation_request(Some(plan))).await;

    assert_eq!(
        context.delivered_texts().first().map(String::as_str),
        Some("raw transcript")
    );
    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::CleanupWorkflowFailed {
            step: 1,
            prompt_name: "Clean".to_owned(),
            message: "Visible failure".into(),
        })
    );
}

// Swift: DictationCoordinatorTests.swift::testTranscriptionFailureIsSafeAndDeletesAudio
#[tokio::test]
async fn transcription_failure_is_safe_and_deletes_audio() {
    let recorder = Arc::new(RecorderSpy::default());
    let audio_url = audio_file();
    recorder.state().stop_url = Some(audio_url.clone());
    let transcriber = Arc::new(TranscriberSpy::new(Err(stub_error())));
    let context = make_context(Deps {
        recorder,
        transcriber,
        ..Deps::default()
    });

    record_and_stop(&context, false, CleanupFailurePolicy::UseRawTranscript).await;

    assert_eq!(
        context.coordinator.state(),
        DictationState::Error(DictationFailure::TranscriptionFailed {
            message: "Visible failure".into()
        })
    );
    assert_eq!(
        context.logs().last().map(String::as_str),
        Some("Error: Safe failure")
    );
    assert!(!exists(&audio_url));
}

// Swift: DictationCoordinatorTests.swift::testCancellationIgnoresLateTranscriptionAndDeletesAudio
#[tokio::test]
async fn cancellation_ignores_late_transcription_and_deletes_audio() {
    let recorder = Arc::new(RecorderSpy::default());
    let audio_url = audio_file();
    recorder.state().stop_url = Some(audio_url.clone());
    let transcriber = Arc::new(ControlledTranscriber::default());
    let context = make_context(Deps {
        recorder,
        transcriber: transcriber.clone(),
        ..Deps::default()
    });

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop_default(&context.coordinator);
    wait_until("transcriber call", || transcriber.call_count() == 1).await;
    context.coordinator.cancel_recording();
    transcriber.succeed("late secret transcript");
    wait_until("audio deletion", || !exists(&audio_url)).await;

    assert_eq!(context.coordinator.state(), DictationState::Idle);
    assert!(context.delivered_texts().is_empty());
    assert!(
        !context
            .logs()
            .iter()
            .any(|message| message.contains("late secret transcript"))
    );
}

// Swift: DictationCoordinatorTests.swift::testWorkflowCancellationStopsBeforeTheNextStepAndDeletesAudio
#[tokio::test]
async fn workflow_cancellation_stops_before_the_next_step_and_deletes_audio() {
    let recorder = Arc::new(RecorderSpy::default());
    let audio_url = audio_file();
    recorder.state().stop_url = Some(audio_url.clone());
    let cleaner = Arc::new(ControlledCleaner::default());
    let context = make_context(Deps {
        recorder,
        cleaner: cleaner.clone(),
        ..Deps::default()
    });
    let plan = workflow_plan(
        "Publish",
        vec![
            clean_step("Clean", "secret prompt one"),
            clean_step("Professional", "secret prompt two"),
        ],
    );

    context.start();
    wait_until("recording", || {
        context.coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    context
        .coordinator
        .stop_recording(Some(test_dictation_request(Some(plan))));
    wait_until("first workflow request", || cleaner.call_count() == 1).await;

    context.coordinator.cancel_recording();
    cleaner.succeed("late intermediate result");
    wait_until("audio deletion", || !exists(&audio_url)).await;

    assert_eq!(context.coordinator.state(), DictationState::Idle);
    assert!(context.delivered_texts().is_empty());
    assert!(
        !context
            .logs()
            .iter()
            .any(|message| message.contains("late intermediate result"))
    );
}

// Swift: DictationCoordinatorTests.swift::testDeliveryResultsProduceExpectedLogs
#[tokio::test]
async fn delivery_results_produce_expected_logs() {
    let cases = [
        (
            TextDeliveryResult::Copied,
            "Delivered transcription to clipboard",
        ),
        (
            TextDeliveryResult::Inserted,
            "Inserted transcription in active field",
        ),
        (
            TextDeliveryResult::FallbackCopied {
                reason: "denied".to_owned(),
            },
            "Automatic insertion unavailable; copied to clipboard (denied)",
        ),
        (
            TextDeliveryResult::SecureFieldCopied,
            "Secure field detected; copied to clipboard",
        ),
    ];

    for (result, expected_log) in cases {
        let recorder = Arc::new(RecorderSpy::default());
        recorder.state().stop_url = Some(audio_file());
        let delivery = Arc::new(DeliverySpy::default());
        delivery.state().result = result;
        let context = make_context(Deps {
            recorder,
            delivery,
            ..Deps::default()
        });
        record_and_stop(&context, false, CleanupFailurePolicy::UseRawTranscript).await;
        assert!(context.logs().iter().any(|message| message == expected_log));
    }
}

// Swift: DictationCoordinatorTests.swift::testWatchdogAndDeleteLastCapture
#[tokio::test]
async fn watchdog_and_delete_last_capture() {
    let recorder = Arc::new(RecorderSpy::default());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        sleeper: Arc::new(ImmediateSleeper),
        ..Deps::default()
    });
    let (timeouts, on_timeout) = counter();
    context
        .coordinator
        .set_on_recording_timeout(Some(on_timeout));

    context.start();
    wait_until("watchdog", || timeouts.load(Ordering::SeqCst) == 1).await;
    context.coordinator.delete_last_capture();

    assert_eq!(recorder.state().delete_count, 1);
    context.coordinator.cancel_recording();
}

// Swift: DictationCoordinatorTests.swift::testLateTranscriptionCannotEndReplacementSessionAndReplacementCompletes
#[tokio::test]
async fn late_transcription_cannot_end_replacement_session_and_replacement_completes() {
    for outcome in ["success", "failure"] {
        assert_late_completion_isolation(outcome, false).await;
    }
}

// Swift: DictationCoordinatorTests.swift::testLateTrimmingCannotMutateReplacementSessionAndReplacementCompletes
#[tokio::test]
async fn late_trimming_cannot_mutate_replacement_session_and_replacement_completes() {
    for outcome in ["unchanged", "trimmed", "noSpeech"] {
        assert_late_completion_isolation(outcome, false).await;
    }
}

async fn assert_late_completion_isolation(outcome: &str, frozen_stop: bool) {
    let original = audio_file();
    let replacement = audio_file();
    let trimmed = audio_file();
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(original.clone());
    let transcriber = Arc::new(ControlledTranscriber::default());
    let trimmer = Arc::new(ControlledCaptureTrimmer::default());
    let arbiter = Arc::new(SessionArbiter::new());
    let is_trimming = !["success", "failure"].contains(&outcome);
    let context = make_context(Deps {
        recorder: recorder.clone(),
        transcriber: transcriber.clone(),
        trimmer: trimmer.clone(),
        arbiter: Some(arbiter.clone()),
        sleeper: Arc::new(SuspendedTestClock::default()),
        ..Deps::default()
    });
    let coordinator = &context.coordinator;
    let request_a = test_request();
    let request_b = replacement_request();
    let input_b = device("session-b", "B microphone");
    let (events, on_event) = collect::<DictationEvent>();
    coordinator.set_on_event(Some(on_event));
    let (finished, on_finished) = counter();
    coordinator.set_on_processing_finished(Some(on_finished));
    let ended = || {
        events
            .lock()
            .unwrap()
            .iter()
            .filter(|event| **event == DictationEvent::SessionEnded)
            .count()
    };
    let stop = || {
        coordinator.stop_recording((!frozen_stop).then(|| request_a.clone()));
    };
    coordinator.start_recording(Some(request_a.clone()), SYSTEM_DEFAULT, is_trimming, false);
    wait_until("A recording", || {
        coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop();
    assert_eq!(
        coordinator.state(),
        DictationState::Transcribing,
        "{outcome}"
    );
    wait_until("A suspended", || {
        if is_trimming {
            trimmer.calls().len() == 1
        } else {
            transcriber.call_count() == 1
        }
    })
    .await;
    coordinator.cancel_recording();
    recorder.state().stop_url = Some(replacement.clone());
    coordinator.start_recording(Some(request_b.clone()), input_b.clone(), false, true);
    wait_until("B recording", || {
        coordinator.state() == DictationState::Recording
    })
    .await;
    let snapshot_b = coordinator.snapshot();
    let ended_before = ended();
    let finished_before = finished.load(Ordering::SeqCst);
    let events_before = events.lock().unwrap().clone();
    match outcome {
        "success" => transcriber.succeed("late"),
        "failure" => transcriber.fail(stub_error()),
        "unchanged" => trimmer.resolve(AudioCaptureTrimResult::Unchanged(original.clone())),
        "trimmed" => trimmer.resolve(AudioCaptureTrimResult::Trimmed(trimmed.clone())),
        _ => trimmer.resolve(AudioCaptureTrimResult::NoSpeechDetected),
    }
    let cleaned = if outcome == "trimmed" {
        &trimmed
    } else {
        &original
    };
    wait_until("A capture cleanup", || !exists(cleaned)).await;
    assert_eq!(coordinator.snapshot(), snapshot_b, "{outcome}");
    assert_eq!(ended(), ended_before, "{outcome}");
    assert_eq!(
        finished.load(Ordering::SeqCst),
        finished_before,
        "{outcome}"
    );
    assert_eq!(*events.lock().unwrap(), events_before, "{outcome}");
    assert!(context.delivered_texts().is_empty(), "{outcome}");
    assert!(!exists(&original), "{outcome}");
    assert!(exists(&replacement), "{outcome}");
    assert_lease_held(&arbiter);

    context.clock.advance(1.0);
    stop();
    let expected_trims = if is_trimming { 2 } else { 1 };
    wait_until("B trimming", || trimmer.calls().len() == expected_trims).await;
    let trim_call = trimmer.calls().last().cloned().unwrap();
    assert_eq!(trim_call.audio_path, replacement);
    assert_eq!(trim_call.language, request_b.transcription.language);
    assert!(!trim_call.remove_edge_silence);
    assert!(trim_call.reduce_internal_pauses);
    trimmer.resolve(AudioCaptureTrimResult::Unchanged(replacement.clone()));
    let expected_calls = if is_trimming { 1 } else { 2 };
    wait_until("B transcription", || {
        transcriber.call_count() == expected_calls
    })
    .await;
    let call = transcriber.calls().last().cloned().unwrap();
    assert_eq!(call.audio_path, replacement);
    assert_eq!(call.configuration, request_b.transcription.configuration);
    assert_eq!(call.api_key, request_b.transcription.api_key);
    assert_eq!(call.prompt, request_b.transcription.prompt);
    assert_eq!(call.language, request_b.transcription.language);
    assert_eq!(recorder.state().started_inputs.last(), Some(&input_b));
    transcriber.succeed("B result");
    wait_until("B capture cleanup", || !exists(&replacement)).await;
    assert_eq!(context.delivered_texts(), ["B result"]);
    assert_eq!(
        context.first_delivery().map(|(_, mode)| mode),
        Some(request_b.output_mode)
    );
    assert_eq!(ended(), ended_before + 1);
    assert_eq!(finished.load(Ordering::SeqCst), finished_before + 1);
    assert_lease_available(&arbiter, outcome);
    remove(&[&original, &replacement, &trimmed]);
}

// Swift: DictationCoordinatorTests.swift::testReentrantTerminalCallbacksPreserveReplacementOwnership
#[tokio::test]
async fn reentrant_terminal_callbacks_preserve_replacement_ownership() {
    for boundary in ["processing", "sessionEnded"] {
        for outcome in ["success", "failure", "cancellation", "noSpeech"] {
            // No-speech and explicit cancellation do not publish processing-finished.
            if boundary == "processing" && outcome == "noSpeech" {
                continue;
            }
            assert_reentrant_completion(boundary, outcome, false).await;
        }
    }
}

// Swift: DictationCoordinatorTests.swift::testReentrantSnapshotWritesCannotContinueWritingIntoReplacementSession
#[tokio::test]
async fn reentrant_snapshot_writes_cannot_continue_writing_into_replacement_session() {
    for boundary in ["lastTranscript", "lastAudioURL", "state"] {
        assert_reentrant_completion(boundary, "success", false).await;
    }
}

async fn assert_reentrant_completion(boundary: &'static str, outcome: &str, frozen_stop: bool) {
    let label = format!("{boundary}/{outcome}");
    let original = audio_file();
    let replacement = audio_file();
    let trimmed = audio_file();
    let recorder = Arc::new(RecorderSpy::default());
    recorder.state().stop_url = Some(original.clone());
    let transcriber = Arc::new(ControlledTranscriber::default());
    let trimmer = Arc::new(ControlledCaptureTrimmer::default());
    let arbiter = Arc::new(SessionArbiter::new());
    let context = make_context(Deps {
        recorder: recorder.clone(),
        transcriber: transcriber.clone(),
        trimmer: trimmer.clone(),
        arbiter: Some(arbiter.clone()),
        sleeper: Arc::new(SuspendedTestClock::default()),
        ..Deps::default()
    });
    let coordinator = context.coordinator.clone();
    let request = test_request();
    let ended = Arc::new(AtomicUsize::new(0));
    let restarted = Arc::new(AtomicBool::new(false));
    let armed = Arc::new(AtomicBool::new(false));
    let replacement_snapshots = Arc::new(Mutex::new(Vec::<DictationSnapshot>::new()));
    let restart: Arc<dyn Fn() + Send + Sync> = {
        let (coordinator, recorder, replacement) =
            (coordinator.clone(), recorder.clone(), replacement.clone());
        let (armed, restarted) = (armed.clone(), restarted.clone());
        Arc::new(move || {
            if !armed.load(Ordering::SeqCst) || restarted.swap(true, Ordering::SeqCst) {
                return;
            }
            coordinator.cancel_recording();
            coordinator.dismiss_error();
            recorder.state().stop_url = Some(replacement.clone());
            coordinator.start_recording(Some(replacement_request()), SYSTEM_DEFAULT, false, false);
        })
    };
    coordinator.set_on_processing_finished(Some({
        let restart = restart.clone();
        Arc::new(move || {
            if boundary == "processing" {
                restart();
            }
        })
    }));
    coordinator.set_on_event(Some({
        let (restart, ended) = (restart.clone(), ended.clone());
        Arc::new(move |event| {
            if event == DictationEvent::SessionEnded {
                ended.fetch_add(1, Ordering::SeqCst);
                if boundary == "sessionEnded" {
                    restart();
                }
            }
        })
    }));
    coordinator.set_on_snapshot(Some({
        let (restart, restarted, armed) = (restart.clone(), restarted.clone(), armed.clone());
        let (replacement_snapshots, trimmed) = (replacement_snapshots.clone(), trimmed.clone());
        Arc::new(move |snapshot: DictationSnapshot| {
            if restarted.load(Ordering::SeqCst) {
                let mut snapshots = replacement_snapshots.lock().unwrap();
                if snapshot.state == DictationState::RequestingPermission || !snapshots.is_empty() {
                    snapshots.push(snapshot.clone());
                }
            }
            if !armed.load(Ordering::SeqCst) || restarted.load(Ordering::SeqCst) {
                return;
            }
            let reached = (boundary == "lastTranscript"
                && snapshot.last_transcript.as_deref() == Some("A result"))
                || (boundary == "lastAudioURL"
                    && snapshot.last_audio_path.as_ref() == Some(&trimmed))
                || (boundary == "state" && snapshot.state == DictationState::Idle);
            if reached {
                restart();
            }
        })
    }));
    let needs_trim = outcome == "noSpeech" || boundary == "lastAudioURL";
    let stop = || {
        coordinator.stop_recording((!frozen_stop).then(|| request.clone()));
    };
    coordinator.start_recording(Some(request.clone()), SYSTEM_DEFAULT, needs_trim, false);
    wait_until("A recording", || {
        coordinator.state() == DictationState::Recording
    })
    .await;
    context.clock.advance(1.0);
    stop();
    assert_eq!(coordinator.state(), DictationState::Transcribing, "{label}");
    wait_until("A suspended", || {
        if needs_trim {
            trimmer.calls().len() == 1
        } else {
            transcriber.call_count() == 1
        }
    })
    .await;
    armed.store(true, Ordering::SeqCst);
    if needs_trim {
        trimmer.resolve(if outcome == "noSpeech" {
            AudioCaptureTrimResult::NoSpeechDetected
        } else {
            AudioCaptureTrimResult::Trimmed(trimmed.clone())
        });
    } else if outcome == "failure" {
        transcriber.fail(stub_error());
    } else if outcome == "cancellation" {
        if boundary == "sessionEnded" {
            coordinator.cancel_recording();
        }
        transcriber.fail(PortError::Cancelled);
    } else {
        transcriber.succeed("A result");
    }
    let unwound = if boundary == "lastAudioURL" {
        &trimmed
    } else {
        &original
    };
    wait_until("A unwound", || !exists(unwound)).await;
    wait_until("replacement recording", || {
        coordinator.state() == DictationState::Recording
    })
    .await;
    assert!(restarted.load(Ordering::SeqCst), "{label}");
    assert_eq!(ended.load(Ordering::SeqCst), 1, "{label}");
    assert_lease_held(&arbiter);
    assert!(!exists(&original), "{label}");
    assert!(exists(&replacement), "{label}");
    {
        let snapshots = replacement_snapshots.lock().unwrap();
        let first = snapshots.first().expect("Missing replacement snapshots");
        assert_eq!(
            snapshots
                .iter()
                .map(|snapshot| snapshot.state.clone())
                .collect::<Vec<_>>(),
            [
                DictationState::RequestingPermission,
                DictationState::Recording
            ],
            "{label}"
        );
        for snapshot in snapshots.iter() {
            assert_eq!(snapshot.last_audio_path, first.last_audio_path, "{label}");
            assert_eq!(snapshot.last_transcript, first.last_transcript, "{label}");
        }
    }
    coordinator.set_on_snapshot(None);
    context.clock.advance(1.0);
    stop();
    let expected_calls = if needs_trim { 1 } else { 2 };
    wait_until("B transcription", || {
        transcriber.call_count() == expected_calls
    })
    .await;
    transcriber.succeed("B result");
    wait_until("B cleanup", || !exists(&replacement)).await;
    assert_eq!(
        context
            .delivered_texts()
            .iter()
            .filter(|text| *text == "B result")
            .count(),
        1,
        "{label}"
    );
    assert_eq!(ended.load(Ordering::SeqCst), 2, "{label}");
    assert_lease_available(&arbiter, &label);
    remove(&[&original, &replacement, &trimmed]);
}

// Rust-only: no Swift counterpart; FFI callers drive the coordinator off the UI thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coordinator_can_be_driven_from_a_foreign_thread() {
    let recorder = Arc::new(RecorderSpy::default());
    let url = audio_file();
    recorder.state().stop_url = Some(url.clone());
    let context = make_context(Deps {
        recorder,
        ..Deps::default()
    });
    let coordinator = context.coordinator.clone();
    let clock = context.clock.clone();
    let wait_for = |coordinator: &DictationCoordinator, state: DictationState| {
        for _ in 0..1_000 {
            if coordinator.state() == state {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("Timed out waiting for {state:?}");
    };
    std::thread::spawn(move || {
        coordinator.start_recording(Some(test_request()), SYSTEM_DEFAULT, true, false);
        wait_for(&coordinator, DictationState::Recording);
        clock.advance(1.0);
        coordinator.stop_recording(None);
        wait_for(&coordinator, DictationState::Idle);
    })
    .join()
    .unwrap();
    assert_eq!(
        context.coordinator.last_transcript().as_deref(),
        Some("raw transcript")
    );
    assert!(!exists(&url));
}
