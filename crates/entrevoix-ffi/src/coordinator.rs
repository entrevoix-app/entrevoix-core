//! The dictation and connection-test coordinators, driven like the app's `DictationStore`
//! and `ConnectionTestStore`.

use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use entrevoix_audio::EnergyAudioCaptureTrimmer;
use entrevoix_core::application::{
    self as app, ConnectionTestDependencies, ConnectionTestEvent, DictationDependencies,
    SessionArbiter,
};
use entrevoix_core::domain::{AppPreferences, DictationTiming, ProviderIdentifier, TriggerMode};
use entrevoix_core::ports::{
    AudioCaptureTrimming, CodexAccessTokenProviding, LogWriting, SecretStoring, SessionArbitrating,
};

use crate::codex::CodexAccount;
use crate::ports::{
    AudioCaptureTrimmer, AudioRecorder, AudioUploadEncoder, CleanupRouter, Clock, Delivery,
    LocalCleanupProvider, LocalSpeechProvider, Log, Logger, MicrophonePermission, Permission,
    PreferencesSource, Recorder, SecretStore, Secrets, Sleeper, SpeechRouter, TextDelivery,
    Trimmer, UiExecutor, coordinator_runtime,
};
use crate::request::{make_dictation_request, make_transcription_request};
use crate::types::{ConnectionTestState, DictationEvent, DictationSnapshot, DictationState};

/// Presents dictation progress (listening indicator, sounds, alerts). Called on the UI thread
/// when the shell calls the coordinator there, as `PlatformServices::ui_executor` requires.
#[uniffi::export(with_foreign)]
pub trait DictationPresenter: Send + Sync {
    fn on_snapshot(&self, snapshot: DictationSnapshot);
    fn on_event(&self, event: DictationEvent);
    /// Swift `canStart` plus `automaticInsertionIsAvailable`: false when a connection test
    /// is running, or when paste mode lacks the accessibility permission (the shell then
    /// requests it and plays the error sound).
    fn can_start(&self) -> bool;
}

/// Native services shared by both coordinators. Call the coordinators from the thread that
/// `ui_executor` runs jobs on: every port and presenter is then called on that thread only.
#[derive(Clone, uniffi::Record)]
pub struct PlatformServices {
    pub ui_executor: Arc<dyn UiExecutor>,
    pub recorder: Arc<dyn AudioRecorder>,
    pub microphone_permission: Arc<dyn MicrophonePermission>,
    pub logger: Arc<dyn Logger>,
    pub preferences: Arc<dyn PreferencesSource>,
    /// Provider API keys, keyed by remote profile id.
    pub secrets: Arc<dyn SecretStore>,
    /// Needed only for the m4a/AAC upload format.
    pub upload_encoder: Option<Arc<dyn AudioUploadEncoder>>,
    /// Apple Speech; without it the Apple STT provider reports itself unavailable.
    #[uniffi(default = None)]
    pub local_speech: Option<Arc<dyn LocalSpeechProvider>>,
    /// Foundation Models; without it the Apple cleanup provider reports itself unavailable.
    #[uniffi(default = None)]
    pub local_cleanup: Option<Arc<dyn LocalCleanupProvider>>,
    /// Replaces the energy trimmer.
    #[uniffi(default = None)]
    pub audio_capture_trimmer: Option<Arc<dyn AudioCaptureTrimmer>>,
    /// Replaces the system clock.
    #[uniffi(default = None)]
    pub clock: Option<Arc<dyn Clock>>,
    /// Replaces the tokio timer.
    #[uniffi(default = None)]
    pub sleeper: Option<Arc<dyn Sleeper>>,
}

struct Context {
    services: PlatformServices,
    logger: Arc<Log>,
}

impl Context {
    fn new(services: PlatformServices) -> Self {
        Self {
            logger: Arc::new(Log(services.logger.clone())),
            services,
        }
    }

    /// Invalid stored JSON falls back to defaults, like a store recovery.
    fn preferences(&self) -> AppPreferences {
        serde_json::from_str(&self.services.preferences.preferences_json()).unwrap_or_else(|_| {
            // Never log the serde error: it can quote the payload.
            self.logger
                .log("Error: the preferences JSON did not decode; using defaults.");
            AppPreferences::default()
        })
    }

    /// Swift `apiKey(for:)`: a missing or unreadable secret is an empty key.
    fn api_key(&self, id: ProviderIdentifier) -> String {
        let Some(uuid) = id.remote_id() else {
            return String::new();
        };
        Secrets(self.services.secrets.clone())
            .read(&[uuid])
            .ok()
            .and_then(|mut secrets| secrets.remove(&uuid))
            .unwrap_or_default()
    }

    fn trimmer(&self) -> Arc<dyn AudioCaptureTrimming> {
        match &self.services.audio_capture_trimmer {
            Some(trimmer) => Arc::new(Trimmer(trimmer.clone())),
            None => Arc::new(EnergyAudioCaptureTrimmer),
        }
    }

    fn runtime(&self) -> app::CoordinatorRuntime {
        let services = &self.services;
        coordinator_runtime(
            services.ui_executor.clone(),
            services.clock.clone(),
            services.sleeper.clone(),
        )
    }
}

struct Shortcut {
    is_down: bool,
    last_event_at: Option<Instant>,
}

#[derive(uniffi::Object)]
pub struct DictationCoordinator {
    inner: app::DictationCoordinator,
    context: Context,
    /// Shared with the connection test: one session at a time.
    arbiter: Arc<SessionArbiter>,
    /// `None` once closed.
    presenter: Mutex<Option<Arc<dyn DictationPresenter>>>,
    shortcut: Mutex<Shortcut>,
    /// The runtime clock, for the shortcut debounce.
    clock: Arc<dyn app::Clock>,
}

#[uniffi::export]
impl DictationCoordinator {
    /// `codex` enables Codex cleanup; without it Codex reports "not connected".
    #[uniffi::constructor]
    pub fn new(
        services: PlatformServices,
        text_delivery: Arc<dyn TextDelivery>,
        presenter: Arc<dyn DictationPresenter>,
        codex: Option<Arc<CodexAccount>>,
    ) -> Arc<Self> {
        let context = Context::new(services);
        let codex =
            codex.map(|account| account.vault.clone() as Arc<dyn CodexAccessTokenProviding>);
        let arbiter = Arc::new(SessionArbiter::new());
        let dependencies = DictationDependencies {
            audio_recorder: Arc::new(Recorder(context.services.recorder.clone())),
            audio_capture_trimmer: context.trimmer(),
            microphone_permission: Arc::new(Permission(
                context.services.microphone_permission.clone(),
            )),
            text_delivery: Arc::new(Delivery(text_delivery)),
            transcriber: Arc::new(SpeechRouter::new(
                context.services.upload_encoder.clone(),
                context.services.local_speech.clone(),
            )),
            cleaner: Arc::new(CleanupRouter::new(
                codex,
                context.services.local_cleanup.clone(),
            )),
            logger: context.logger.clone(),
            session_arbiter: Some(arbiter.clone() as Arc<dyn SessionArbitrating>),
        };
        let runtime = context.runtime();
        let coordinator = Arc::new(Self {
            clock: runtime.clock.clone(),
            inner: app::DictationCoordinator::new(dependencies, runtime),
            context,
            arbiter,
            presenter: Mutex::new(Some(presenter.clone())),
            shortcut: Mutex::new(Shortcut {
                is_down: false,
                last_event_at: None,
            }),
        });
        // Weak: the coordinator owns these handlers.
        let weak = Arc::downgrade(&coordinator);
        coordinator.inner.set_on_event(Some(Arc::new(move |event| {
            if let Some(this) = Weak::upgrade(&weak) {
                this.handle(event);
            }
        })));
        let weak = Arc::downgrade(&coordinator);
        coordinator
            .inner
            .set_on_processing_finished(Some(Arc::new(move || {
                if let Some(presenter) = Weak::upgrade(&weak).and_then(|this| this.presenter()) {
                    presenter.on_event(DictationEvent::ProcessingFinished);
                }
            })));
        coordinator
            .inner
            .set_on_snapshot(Some(Arc::new(move |snapshot| {
                presenter.on_snapshot(snapshot.into());
            })));
        coordinator
    }

    /// Cancels any session and releases the presenter, which may own this coordinator.
    pub fn close(&self) {
        self.inner.cancel_recording();
        self.inner.set_on_event(None);
        self.inner.set_on_processing_finished(None);
        self.inner.set_on_snapshot(None);
        self.presenter
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
    }

    pub fn snapshot(&self) -> DictationSnapshot {
        self.inner.snapshot().into()
    }

    /// The global shortcut was pressed (Swift `handleKeyDown`).
    pub fn key_down(&self) {
        let now = self.clock.now();
        {
            let mut shortcut = self.shortcut.lock().unwrap_or_else(|p| p.into_inner());
            if shortcut.is_down {
                return;
            }
            if shortcut
                .last_event_at
                .is_some_and(|last| now.duration_since(last) < DictationTiming::SHORTCUT_DEBOUNCE)
            {
                return;
            }
            shortcut.last_event_at = Some(now);
            shortcut.is_down = true;
        }
        match self.context.preferences().trigger_mode {
            TriggerMode::PushToTalk => self.start_recording(),
            TriggerMode::Toggle => match self.state() {
                DictationState::Recording => self.stop_recording(),
                DictationState::Idle | DictationState::Error { .. } => self.start_recording(),
                _ => {}
            },
        }
    }

    /// The global shortcut was released (Swift `handleKeyUp`).
    pub fn key_up(&self) {
        self.shortcut
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_down = false;
        if self.context.preferences().trigger_mode != TriggerMode::PushToTalk {
            return;
        }
        match self.state() {
            DictationState::Recording => self.stop_recording(),
            DictationState::RequestingPermission => self.cancel_recording(),
            _ => {}
        }
    }

    /// Escape while `snapshot.captures_escape` (Swift `handleEscape`).
    pub fn escape(&self) {
        if self.state().is_active() {
            self.cancel_recording();
        }
    }

    pub fn start_recording(&self) {
        if !self
            .presenter()
            .is_some_and(|presenter| presenter.can_start())
        {
            return;
        }
        if matches!(self.state(), DictationState::Error { .. }) {
            self.inner.dismiss_error();
        }
        let preferences = self.context.preferences();
        let Some(request) = make_dictation_request(&preferences, &|id| self.context.api_key(id))
        else {
            self.context
                .logger
                .log("Error: no usable STT provider is selected.");
            return;
        };
        self.inner.start_recording(
            Some(request),
            preferences.audio_input_selection,
            preferences.trim_leading_and_trailing_silence,
            preferences.reduce_long_internal_pauses,
        );
    }

    pub fn stop_recording(&self) {
        if self.state() == DictationState::Recording {
            self.inner.stop_recording(None);
        }
    }

    pub fn cancel_recording(&self) {
        // No task runs between these two calls: tasks only run as UI jobs on this thread.
        let was_active = self.state().is_active();
        self.inner.cancel_recording();
        if was_active && let Some(presenter) = self.presenter() {
            presenter.on_event(DictationEvent::RecordingCancelled);
        }
    }

    pub fn dismiss_error(&self) {
        self.inner.dismiss_error();
    }

    pub fn delete_last_capture(&self) {
        self.inner.delete_last_capture();
    }
}

impl DictationCoordinator {
    fn state(&self) -> DictationState {
        self.inner.state().into()
    }

    fn presenter(&self) -> Option<Arc<dyn DictationPresenter>> {
        self.presenter
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn handle(&self, event: app::DictationEvent) {
        if event == app::DictationEvent::RecordingTimedOut {
            self.stop_recording();
        }
        if let app::DictationEvent::ProviderUnavailable { capability, reason } = event {
            self.context.logger.log(&format!(
                "Apple {} unavailable ({}).",
                capability.raw_value(),
                reason.raw_value()
            ));
        }
        if let Some(presenter) = self.presenter() {
            presenter.on_event(event.into());
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait ConnectionTestPresenter: Send + Sync {
    fn on_state(&self, state: ConnectionTestState);
    fn on_event(&self, event: ConnectionTestEvent);
}

/// Records a short sample and transcribes it with the selected STT provider.
#[derive(uniffi::Object)]
pub struct ConnectionTestCoordinator {
    inner: app::ConnectionTestCoordinator,
    context: Context,
    dictation: Arc<DictationCoordinator>,
}

#[uniffi::export]
impl ConnectionTestCoordinator {
    #[uniffi::constructor]
    /// Shares `dictation`'s session arbiter and runs only while it is idle.
    pub fn new(
        services: PlatformServices,
        presenter: Arc<dyn ConnectionTestPresenter>,
        dictation: Arc<DictationCoordinator>,
    ) -> Self {
        let context = Context::new(services);
        let dependencies = ConnectionTestDependencies {
            audio_recorder: Arc::new(Recorder(context.services.recorder.clone())),
            audio_capture_trimmer: context.trimmer(),
            microphone_permission: Arc::new(Permission(
                context.services.microphone_permission.clone(),
            )),
            transcriber: Arc::new(SpeechRouter::new(
                context.services.upload_encoder.clone(),
                context.services.local_speech.clone(),
            )),
            logger: context.logger.clone(),
            session_arbiter: Some(dictation.arbiter.clone() as Arc<dyn SessionArbitrating>),
        };
        let inner = app::ConnectionTestCoordinator::new(dependencies, context.runtime());
        let on_event = presenter.clone();
        inner.set_on_event(Some(Arc::new(move |event| on_event.on_event(event))));
        inner.set_on_snapshot(Some(Arc::new(move |snapshot| {
            presenter.on_state(snapshot.state.into());
        })));
        Self {
            inner,
            context,
            dictation,
        }
    }

    pub fn state(&self) -> ConnectionTestState {
        self.inner.state().into()
    }

    /// Swift `ConnectionTestStore.start`.
    pub fn start(&self) {
        if self.dictation.state() != DictationState::Idle || !self.inner.state().is_inactive() {
            return;
        }
        let preferences = self.context.preferences();
        let Some(request) =
            make_transcription_request(&preferences, &|id| self.context.api_key(id))
        else {
            return;
        };
        self.inner.start(
            Some(request),
            preferences.audio_input_selection,
            preferences.trim_leading_and_trailing_silence,
            preferences.reduce_long_internal_pauses,
        );
    }

    pub fn finish(&self) {
        self.inner.finish(None);
    }

    pub fn cancel(&self) {
        self.inner.cancel();
    }

    /// Cancels any test and releases the presenter, which may own this coordinator.
    pub fn close(&self) {
        self.inner.cancel();
        self.inner.set_on_event(None);
        self.inner.set_on_snapshot(None);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use entrevoix_core::domain::{
        AudioInputStartResult, AudioUploadFormat, CleanupTransformationSelection, OutputMode,
        ProviderCapability, ProviderCatalogEntry, ProviderUnavailabilityReason,
        RemoteProviderProfile, TextDeliveryResult,
    };

    use super::*;
    use crate::codex::{CodexAuthorizationBrowser, CodexAuthorizationFailure};
    use crate::ports::UiJob;
    use crate::types::{AudioCaptureTrimResult, AudioInput, DictationFailure, EntrevoixError};

    #[derive(Default)]
    struct Fake {
        preferences: Mutex<String>,
        events: Mutex<Vec<DictationEvent>>,
        snapshots: Mutex<Vec<DictationSnapshot>>,
        logs: Mutex<Vec<String>>,
        permission_granted: bool,
        stop_count: Mutex<usize>,
        jobs: Mutex<std::collections::VecDeque<Arc<UiJob>>>,
        /// Threads that called the recorder and the presenter.
        callers: Mutex<Vec<std::thread::ThreadId>>,
        /// What `stop` returns.
        capture_path: Option<String>,
        trimmed: Mutex<Vec<String>>,
        clock_millis: AtomicU64,
        sleeps: Mutex<Vec<u64>>,
        /// Lets one pending sleep finish, advancing the clock by its duration.
        wake_sleeper: tokio::sync::Notify,
    }

    impl Fake {
        fn called(&self) {
            self.callers
                .lock()
                .unwrap()
                .push(std::thread::current().id());
        }

        /// Runs queued jobs on this thread, standing in for the UI run loop.
        fn pump(&self) {
            loop {
                let job = self.jobs.lock().unwrap().pop_front();
                let Some(job) = job else { return };
                job.run();
            }
        }
    }

    impl UiExecutor for Fake {
        fn dispatch(&self, job: Arc<UiJob>) {
            self.jobs.lock().unwrap().push_back(job);
        }
    }

    impl AudioRecorder for Fake {
        fn start(&self, _: AudioInput) -> Result<AudioInputStartResult, EntrevoixError> {
            self.called();
            Ok(AudioInputStartResult::RequestedInput)
        }
        fn stop(&self) -> Option<String> {
            self.called();
            *self.stop_count.lock().unwrap() += 1;
            self.capture_path.clone()
        }
        fn cancel(&self) {}
        fn delete_last_capture(&self) {}
        fn capture_size(&self, _: String) -> u64 {
            0
        }
        fn delete_capture(&self, _: String) {}
    }

    #[async_trait::async_trait]
    impl MicrophonePermission for Fake {
        async fn request_microphone_permission(&self) -> bool {
            self.permission_granted
        }
    }

    impl TextDelivery for Fake {
        fn copy(&self, _: String) {}
        fn copy_and_paste(&self, _: String) {}
        fn deliver(&self, _: String, _: OutputMode) -> TextDeliveryResult {
            TextDeliveryResult::Copied
        }
    }

    impl Logger for Fake {
        fn log(&self, message: String) {
            self.logs.lock().unwrap().push(message);
        }
    }

    impl PreferencesSource for Fake {
        fn preferences_json(&self) -> String {
            self.preferences.lock().unwrap().clone()
        }
    }

    impl SecretStore for Fake {
        fn read(&self, _: Vec<String>) -> Result<HashMap<String, String>, EntrevoixError> {
            Ok(HashMap::new())
        }
        fn save(&self, _: HashMap<String, String>) -> Result<(), EntrevoixError> {
            Ok(())
        }
    }

    #[async_trait::async_trait]
    impl AudioUploadEncoder for Fake {
        async fn encode(&self, _: String, _: AudioUploadFormat) -> Result<Vec<u8>, EntrevoixError> {
            Ok(Vec::new())
        }
    }

    #[async_trait::async_trait]
    impl CodexAuthorizationBrowser for Fake {
        async fn authorize(
            &self,
            _: String,
            _: String,
        ) -> Result<String, CodexAuthorizationFailure> {
            Err(CodexAuthorizationFailure::Cancelled)
        }
    }

    impl DictationPresenter for Fake {
        fn on_snapshot(&self, snapshot: DictationSnapshot) {
            self.called();
            self.snapshots.lock().unwrap().push(snapshot);
        }
        fn on_event(&self, event: DictationEvent) {
            self.called();
            self.events.lock().unwrap().push(event);
        }
        fn can_start(&self) -> bool {
            true
        }
    }

    #[async_trait::async_trait]
    impl AudioCaptureTrimmer for Fake {
        async fn process_capture(
            &self,
            path: String,
            _: Option<String>,
            _: bool,
            _: bool,
        ) -> AudioCaptureTrimResult {
            self.trimmed.lock().unwrap().push(path.clone());
            AudioCaptureTrimResult::Unchanged { path }
        }
    }

    #[async_trait::async_trait]
    impl LocalSpeechProvider for Fake {
        async fn preflight(&self, _: Option<String>) -> Result<(), EntrevoixError> {
            Ok(())
        }
        async fn transcribe(
            &self,
            _: String,
            _: Option<String>,
            _: Vec<String>,
        ) -> Result<String, EntrevoixError> {
            // Two graphemes, four chars.
            Ok("e\u{301}\u{1F44D}\u{1F3FD}".into())
        }
    }

    impl Clock for Fake {
        fn now_millis(&self) -> u64 {
            self.clock_millis.load(Ordering::SeqCst)
        }
    }

    #[async_trait::async_trait]
    impl Sleeper for Fake {
        async fn sleep(&self, millis: u64) {
            self.sleeps.lock().unwrap().push(millis);
            self.wake_sleeper.notified().await;
            self.clock_millis.fetch_add(millis, Ordering::SeqCst);
        }
    }

    impl ConnectionTestPresenter for Fake {
        fn on_state(&self, _: ConnectionTestState) {}
        fn on_event(&self, _: ConnectionTestEvent) {}
    }

    fn services(fake: &Arc<Fake>) -> PlatformServices {
        PlatformServices {
            ui_executor: fake.clone(),
            recorder: fake.clone(),
            microphone_permission: fake.clone(),
            logger: fake.clone(),
            preferences: fake.clone(),
            secrets: fake.clone(),
            upload_encoder: Some(fake.clone()),
            local_speech: None,
            local_cleanup: None,
            audio_capture_trimmer: None,
            clock: None,
            sleeper: None,
        }
    }

    /// Every optional port faked, except the local cleanup provider.
    fn local_services(fake: &Arc<Fake>) -> PlatformServices {
        PlatformServices {
            local_speech: Some(fake.clone()),
            audio_capture_trimmer: Some(fake.clone()),
            clock: Some(fake.clone()),
            sleeper: Some(fake.clone()),
            ..services(fake)
        }
    }

    fn apple_preferences(trigger_mode: TriggerMode) -> String {
        let mut preferences = AppPreferences {
            selected_stt_provider_id: Some(ProviderCatalogEntry::Apple.id()),
            selected_ttt_provider_id: Some(ProviderCatalogEntry::Apple.id()),
            provider_catalog: vec![ProviderCatalogEntry::Apple],
            cleanup_enabled: true,
            trigger_mode,
            ..AppPreferences::default()
        };
        preferences.active_cleanup_selection = Some(CleanupTransformationSelection::Prompt(
            AppPreferences::DEFAULT_CLEANUP_PROMPT_ID,
        ));
        serde_json::to_string(&preferences).unwrap()
    }

    #[test]
    fn local_ports_transcribe_and_report_missing_local_cleanup() {
        let fake = Arc::new(Fake {
            permission_granted: true,
            capture_path: Some("/tmp/capture.wav".into()),
            ..Fake::default()
        });
        *fake.preferences.lock().unwrap() = apple_preferences(TriggerMode::Toggle);
        let coordinator =
            DictationCoordinator::new(local_services(&fake), fake.clone(), fake.clone(), None);
        coordinator.start_recording();
        wait_for(&fake, || {
            coordinator.snapshot().state == DictationState::Recording
        });
        fake.clock_millis.fetch_add(250, Ordering::SeqCst);
        coordinator.stop_recording();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());

        assert_eq!(*fake.trimmed.lock().unwrap(), ["/tmp/capture.wav"]);
        let logs = fake.logs.lock().unwrap();
        assert!(logs.contains(&"Received 2 chars transcription".to_owned()));
        assert!(
            !logs
                .iter()
                .any(|log| log.contains("enhanced transcription"))
        );
        assert!(
            fake.events
                .lock()
                .unwrap()
                .contains(&DictationEvent::ProviderUnavailable {
                    capability: ProviderCapability::Ttt,
                    reason: ProviderUnavailabilityReason::UnsupportedDevice,
                })
        );
        assert_eq!(coordinator.snapshot().state, DictationState::Idle);
        assert!(fake.events.lock().unwrap().ends_with(&[
            DictationEvent::SessionEnded,
            DictationEvent::ProcessingFinished
        ]));
    }

    #[test]
    fn injected_clock_and_sleeper_drive_the_minimum_duration_and_the_watchdog() {
        let fake = Arc::new(Fake {
            permission_granted: true,
            ..Fake::default()
        });
        *fake.preferences.lock().unwrap() = apple_preferences(TriggerMode::Toggle);
        let coordinator =
            DictationCoordinator::new(local_services(&fake), fake.clone(), fake.clone(), None);
        let record = || {
            coordinator.start_recording();
            wait_for(&fake, || {
                coordinator.snapshot().state == DictationState::Recording
            });
        };

        record();
        assert_eq!(*fake.sleeps.lock().unwrap(), [600_000]);
        fake.clock_millis.fetch_add(249, Ordering::SeqCst);
        coordinator.stop_recording();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());
        assert_eq!(*fake.stop_count.lock().unwrap(), 0);
        assert!(
            fake.logs
                .lock()
                .unwrap()
                .contains(&"Recording discarded: less than 250 ms".to_owned())
        );
        assert!(
            !fake
                .events
                .lock()
                .unwrap()
                .contains(&DictationEvent::ProcessingFinished)
        );

        fake.events.lock().unwrap().clear();
        record();
        fake.wake_sleeper.notify_one();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());
        assert_eq!(*fake.stop_count.lock().unwrap(), 1);
        // `handle` stops before forwarding the timeout.
        let events = fake.events.lock().unwrap();
        assert_eq!(
            events[..2],
            [
                DictationEvent::RecordingStarted,
                DictationEvent::RecordingStopped
            ]
        );
        assert!(events.contains(&DictationEvent::RecordingTimedOut));
    }

    #[test]
    fn injected_clock_drives_the_shortcut_debounce() {
        let fake = Arc::new(Fake {
            permission_granted: true,
            ..Fake::default()
        });
        *fake.preferences.lock().unwrap() = apple_preferences(TriggerMode::Toggle);
        let coordinator =
            DictationCoordinator::new(local_services(&fake), fake.clone(), fake.clone(), None);
        coordinator.key_down();
        wait_for(&fake, || {
            coordinator.snapshot().state == DictationState::Recording
        });
        coordinator.key_up();
        fake.clock_millis.fetch_add(149, Ordering::SeqCst);
        coordinator.key_down();
        coordinator.key_up();
        assert_eq!(coordinator.snapshot().state, DictationState::Recording);
        fake.clock_millis.fetch_add(150, Ordering::SeqCst);
        coordinator.key_down();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());
        assert_eq!(*fake.stop_count.lock().unwrap(), 1);
    }

    fn wait_for(fake: &Fake, condition: impl Fn() -> bool) {
        for _ in 0..200 {
            fake.pump();
            if condition() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("condition not met");
    }

    // Swift: AdapterPublicAPITests.swift::sharedAdaptersExposeConsumerConstructors
    #[test]
    fn shared_adapters_expose_consumer_constructors() {
        let fake = Arc::new(Fake::default());
        let codex = Arc::new(CodexAccount::new(fake.clone(), fake.clone()));
        let dictation =
            DictationCoordinator::new(services(&fake), fake.clone(), fake.clone(), Some(codex));
        let connection_test =
            ConnectionTestCoordinator::new(services(&fake), fake.clone(), dictation.clone());
        assert_eq!(dictation.snapshot().state, DictationState::Idle);
        assert_eq!(connection_test.state(), ConnectionTestState::Idle);
    }

    #[test]
    fn dictation_drives_the_core_coordinator_from_shell_preferences() {
        let fake = Arc::new(Fake::default());
        let coordinator =
            DictationCoordinator::new(services(&fake), fake.clone(), fake.clone(), None);
        assert_eq!(fake.snapshots.lock().unwrap().len(), 1, "initial snapshot");

        *fake.preferences.lock().unwrap() = preferences_default();
        coordinator.key_down();
        assert_eq!(
            fake.logs.lock().unwrap().as_slice(),
            ["Error: no usable STT provider is selected."]
        );
        assert_eq!(coordinator.snapshot().state, DictationState::Idle);
        coordinator.key_up();

        *fake.preferences.lock().unwrap() = openai_preferences(TriggerMode::PushToTalk);
        coordinator.start_recording();
        wait_for(&fake, || {
            matches!(coordinator.snapshot().state, DictationState::Error { .. })
        });
        assert_eq!(
            coordinator.snapshot().state,
            DictationState::Error {
                failure: DictationFailure::MicrophonePermissionDenied
            }
        );
        assert!(!coordinator.snapshot().captures_escape);
        let connection_test =
            ConnectionTestCoordinator::new(services(&fake), fake.clone(), coordinator.clone());
        connection_test.start();
        assert_eq!(
            connection_test.state(),
            ConnectionTestState::Idle,
            "Swift canStart: dictation must be idle"
        );
        coordinator.dismiss_error();
        assert_eq!(coordinator.snapshot().state, DictationState::Idle);
    }

    #[test]
    fn undecodable_preferences_are_logged_without_their_contents() {
        let fake = Arc::new(Fake::default());
        *fake.preferences.lock().unwrap() = "{\"secret\":".into();
        let context = Context::new(services(&fake));
        assert_eq!(context.preferences(), AppPreferences::default());
        let logs = fake.logs.lock().unwrap();
        assert_eq!(
            logs.as_slice(),
            ["Error: the preferences JSON did not decode; using defaults."]
        );
        assert!(!logs[0].contains("secret"));
    }

    fn openai_preferences(trigger_mode: TriggerMode) -> String {
        let openai = ProviderCatalogEntry::Remote(RemoteProviderProfile::openai());
        serde_json::to_string(&AppPreferences {
            selected_stt_provider_id: Some(openai.id()),
            provider_catalog: vec![openai],
            trigger_mode,
            ..AppPreferences::default()
        })
        .unwrap()
    }

    // Swift: FrozenStopTests.swift::testToggleStopsAfterProviderRemoval
    #[test]
    fn toggle_stops_after_provider_removal() {
        let fake = Arc::new(Fake {
            permission_granted: true,
            ..Fake::default()
        });
        *fake.preferences.lock().unwrap() = openai_preferences(TriggerMode::Toggle);
        let coordinator =
            DictationCoordinator::new(services(&fake), fake.clone(), fake.clone(), None);
        coordinator.key_down();
        wait_for(&fake, || {
            coordinator.snapshot().state == DictationState::Recording
        });
        assert!(coordinator.snapshot().captures_escape);
        coordinator.key_up();
        assert_eq!(coordinator.snapshot().state, DictationState::Recording);

        let mut removed: AppPreferences =
            serde_json::from_str(&fake.preferences.lock().unwrap()).unwrap();
        removed.provider_catalog.clear();
        removed.selected_stt_provider_id = None;
        *fake.preferences.lock().unwrap() = serde_json::to_string(&removed).unwrap();
        coordinator.key_down();
        assert_eq!(
            coordinator.snapshot().state,
            DictationState::Recording,
            "a repeat within the debounce is ignored"
        );
        coordinator.key_up();
        // Past the debounce and the minimum recording duration (Swift advances its clock).
        std::thread::sleep(DictationTiming::MINIMUM_RECORDING_DURATION);
        coordinator.key_down();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());
        assert_eq!(
            *fake.stop_count.lock().unwrap(),
            1,
            "stops with the frozen request"
        );
        let events = fake.events.lock().unwrap().clone();
        assert_eq!(
            events[..2],
            [
                DictationEvent::RecordingStarted,
                DictationEvent::RecordingStopped
            ]
        );
    }

    fn preferences_default() -> String {
        crate::preferences::preferences_default()
    }

    #[test]
    fn coordinator_tasks_call_ports_and_presenter_on_the_ui_thread() {
        let fake = Arc::new(Fake {
            permission_granted: true,
            ..Fake::default()
        });
        *fake.preferences.lock().unwrap() = openai_preferences(TriggerMode::Toggle);
        let coordinator =
            DictationCoordinator::new(services(&fake), fake.clone(), fake.clone(), None);
        coordinator.start_recording();
        assert!(
            fake.jobs.lock().unwrap().len() == 1,
            "the permission task waits for the UI executor"
        );
        wait_for(&fake, || {
            coordinator.snapshot().state == DictationState::Recording
        });
        std::thread::sleep(DictationTiming::MINIMUM_RECORDING_DURATION);
        coordinator.stop_recording();
        wait_for(&fake, || !coordinator.snapshot().state.is_active());

        let ui_thread = std::thread::current().id();
        let callers = fake.callers.lock().unwrap();
        assert!(callers.len() > 3);
        assert!(callers.iter().all(|caller| *caller == ui_thread));
    }

    struct OwningPresenter {
        coordinator: Mutex<Option<Arc<DictationCoordinator>>>,
    }

    impl DictationPresenter for OwningPresenter {
        fn on_snapshot(&self, _: DictationSnapshot) {}
        fn on_event(&self, _: DictationEvent) {}
        fn can_start(&self) -> bool {
            true
        }
    }

    #[test]
    fn close_releases_a_presenter_that_owns_the_coordinator() {
        let fake = Arc::new(Fake::default());
        let presenter = Arc::new(OwningPresenter {
            coordinator: Mutex::new(None),
        });
        let coordinator =
            DictationCoordinator::new(services(&fake), fake.clone(), presenter.clone(), None);
        let test_presenter: Arc<dyn ConnectionTestPresenter> = Arc::new(Fake::default());
        let weak_test_presenter = Arc::downgrade(&test_presenter);
        let connection_test =
            ConnectionTestCoordinator::new(services(&fake), test_presenter, coordinator.clone());
        *presenter.coordinator.lock().unwrap() = Some(coordinator.clone());
        let weak_presenter = Arc::downgrade(&presenter);
        let weak_coordinator = Arc::downgrade(&coordinator);
        drop(presenter);

        connection_test.close();
        assert!(weak_test_presenter.upgrade().is_none());
        drop(connection_test);
        coordinator.close();
        assert!(!coordinator.presenter().is_some(), "closed");
        drop(coordinator);
        fake.pump();
        assert!(weak_presenter.upgrade().is_none());
        assert!(weak_coordinator.upgrade().is_none());
    }
}
