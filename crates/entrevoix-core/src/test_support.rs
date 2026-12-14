//! Test doubles for the ports (port of Swift `TestSupport.swift`), behind the
//! `test-support` feature. The `Controlled*`/`Pending*` fakes work on any executor.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::application::{
    BoxTask, CleanupPlan, Clock, CoordinatorRuntime, DictationRequest, Sleeping, TaskSpawning,
    TranscriptionRequest,
};
use crate::domain::{
    AudioInputSelection, AudioInputStartResult, CleanupApiFormat, OutputMode, PortError,
    ProviderConfiguration, TextDeliveryResult,
};
use crate::ports::{
    AudioCaptureTrimResult, AudioCaptureTrimming, AudioRecording, LogWriting,
    MicrophonePermissionRequesting, SpeechTranscribing, TextCleaning, TextDelivering,
};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Swift `StubError.failure`: user-facing "Visible failure", logged as "Safe failure".
pub fn stub_error() -> PortError {
    PortError::failed("Visible failure", "Safe failure")
}

/// A one-shot continuation: `wait` suspends until `resolve`. Like Swift's checked
/// continuation, a wait that is replaced by a newer one never completes.
struct Continuation<T>(Mutex<Option<oneshot::Sender<T>>>);

impl<T> Default for Continuation<T> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<T> Continuation<T> {
    /// Registers before the call is recorded, so a test that observes the call can resolve it.
    fn register(&self) -> oneshot::Receiver<T> {
        let (sender, receiver) = oneshot::channel();
        *lock(&self.0) = Some(sender);
        receiver
    }

    async fn wait(receiver: oneshot::Receiver<T>) -> T {
        match receiver.await {
            Ok(value) => value,
            Err(_) => std::future::pending().await,
        }
    }

    fn resolve(&self, value: T) {
        if let Some(sender) = lock(&self.0).take() {
            let _ = sender.send(value);
        }
    }

    fn is_pending(&self) -> bool {
        lock(&self.0).is_some()
    }
}

#[derive(Debug)]
pub struct RecorderSpyState {
    pub start_error: Option<PortError>,
    pub start_result: AudioInputStartResult,
    pub stop_url: Option<PathBuf>,
    pub recording_url: Option<PathBuf>,
    pub start_count: usize,
    pub stop_count: usize,
    pub cancel_count: usize,
    pub delete_count: usize,
    pub started_inputs: Vec<AudioInputSelection>,
}

#[derive(Debug)]
pub struct RecorderSpy(Mutex<RecorderSpyState>);

impl Default for RecorderSpy {
    fn default() -> Self {
        Self(Mutex::new(RecorderSpyState {
            start_error: None,
            start_result: AudioInputStartResult::RequestedInput,
            stop_url: None,
            recording_url: None,
            start_count: 0,
            stop_count: 0,
            cancel_count: 0,
            delete_count: 0,
            started_inputs: Vec::new(),
        }))
    }
}

impl RecorderSpy {
    pub fn state(&self) -> MutexGuard<'_, RecorderSpyState> {
        lock(&self.0)
    }
}

impl AudioRecording for RecorderSpy {
    fn start(&self, input: &AudioInputSelection) -> Result<AudioInputStartResult, PortError> {
        let mut state = self.state();
        state.start_count += 1;
        state.started_inputs.push(input.clone());
        match &state.start_error {
            Some(error) => Err(error.clone()),
            None => Ok(state.start_result),
        }
    }

    fn stop(&self) -> Option<PathBuf> {
        let mut state = self.state();
        state.stop_count += 1;
        state.recording_url = None;
        state.stop_url.clone()
    }

    fn cancel(&self) {
        let mut state = self.state();
        state.cancel_count += 1;
        if let Some(url) = state.recording_url.take() {
            let _ = std::fs::remove_file(url);
        }
    }

    fn delete_last_capture(&self) {
        let mut state = self.state();
        state.delete_count += 1;
        state.stop_url = None;
    }

    fn capture_size(&self, _path: &Path) -> u64 {
        0
    }

    fn delete_capture(&self, path: &Path) {
        let mut state = self.state();
        state.delete_count += 1;
        let _ = std::fs::remove_file(path);
        if state.stop_url.as_deref() == Some(path) {
            state.stop_url = None;
        }
    }
}

#[derive(Debug, Default)]
pub struct PendingPermissionRecorderState {
    pub start_count: usize,
    pub cancel_count: usize,
}

#[derive(Debug, Default)]
pub struct PendingPermissionRecorder(Mutex<PendingPermissionRecorderState>);

impl PendingPermissionRecorder {
    pub fn state(&self) -> MutexGuard<'_, PendingPermissionRecorderState> {
        lock(&self.0)
    }
}

impl AudioRecording for PendingPermissionRecorder {
    fn start(&self, _input: &AudioInputSelection) -> Result<AudioInputStartResult, PortError> {
        self.state().start_count += 1;
        Ok(AudioInputStartResult::RequestedInput)
    }
    fn stop(&self) -> Option<PathBuf> {
        None
    }
    fn cancel(&self) {
        self.state().cancel_count += 1;
    }
    fn delete_last_capture(&self) {}
    fn capture_size(&self, _path: &Path) -> u64 {
        0
    }
    fn delete_capture(&self, _path: &Path) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrimCall {
    pub audio_path: PathBuf,
    pub language: Option<String>,
    pub remove_edge_silence: bool,
    pub reduce_internal_pauses: bool,
}

impl TrimCall {
    fn new(
        audio_path: &Path,
        language: Option<&str>,
        remove_edge_silence: bool,
        reduce_internal_pauses: bool,
    ) -> Self {
        Self {
            audio_path: audio_path.to_path_buf(),
            language: language.map(str::to_owned),
            remove_edge_silence,
            reduce_internal_pauses,
        }
    }
}

#[derive(Debug)]
pub struct AudioCaptureTrimmerSpy {
    pub result: Mutex<AudioCaptureTrimResult>,
    calls: Mutex<Vec<TrimCall>>,
}

impl AudioCaptureTrimmerSpy {
    pub fn new(result: AudioCaptureTrimResult) -> Self {
        Self {
            result: Mutex::new(result),
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<TrimCall> {
        lock(&self.calls).clone()
    }
}

#[async_trait]
impl AudioCaptureTrimming for AudioCaptureTrimmerSpy {
    async fn process_capture(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        remove_edge_silence: bool,
        reduce_internal_pauses: bool,
    ) -> AudioCaptureTrimResult {
        lock(&self.calls).push(TrimCall::new(
            audio_path,
            language,
            remove_edge_silence,
            reduce_internal_pauses,
        ));
        lock(&self.result).clone()
    }
}

#[derive(Default)]
pub struct ControlledCaptureTrimmer {
    continuation: Continuation<AudioCaptureTrimResult>,
    calls: Mutex<Vec<TrimCall>>,
}

impl ControlledCaptureTrimmer {
    pub fn calls(&self) -> Vec<TrimCall> {
        lock(&self.calls).clone()
    }

    pub fn resolve(&self, result: AudioCaptureTrimResult) {
        self.continuation.resolve(result);
    }
}

#[async_trait]
impl AudioCaptureTrimming for ControlledCaptureTrimmer {
    async fn process_capture(
        &self,
        audio_path: &Path,
        language: Option<&str>,
        remove_edge_silence: bool,
        reduce_internal_pauses: bool,
    ) -> AudioCaptureTrimResult {
        let receiver = self.continuation.register();
        lock(&self.calls).push(TrimCall::new(
            audio_path,
            language,
            remove_edge_silence,
            reduce_internal_pauses,
        ));
        Continuation::wait(receiver).await
    }
}

#[derive(Debug)]
pub struct PermissionSpy {
    pub permission: Mutex<bool>,
}

impl Default for PermissionSpy {
    fn default() -> Self {
        Self {
            permission: Mutex::new(true),
        }
    }
}

#[async_trait]
impl MicrophonePermissionRequesting for PermissionSpy {
    async fn request_microphone_permission(&self) -> bool {
        *lock(&self.permission)
    }
}

#[derive(Default)]
pub struct PendingPermissionProvider(Continuation<bool>);

impl PendingPermissionProvider {
    pub fn is_pending(&self) -> bool {
        self.0.is_pending()
    }

    pub fn resolve_permission(&self, granted: bool) {
        self.0.resolve(granted);
    }
}

#[async_trait]
impl MicrophonePermissionRequesting for PendingPermissionProvider {
    async fn request_microphone_permission(&self) -> bool {
        Continuation::wait(self.0.register()).await
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestLogEntry {
    pub message: String,
}

#[derive(Debug, Default)]
pub struct TestLogStore(Mutex<Vec<TestLogEntry>>);

impl TestLogStore {
    pub fn entries(&self) -> Vec<TestLogEntry> {
        lock(&self.0).clone()
    }
}

impl LogWriting for TestLogStore {
    fn log(&self, message: &str) {
        lock(&self.0).push(TestLogEntry {
            message: message.to_owned(),
        });
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TranscriberCall {
    pub audio_path: PathBuf,
    pub configuration: ProviderConfiguration,
    pub api_key: String,
    pub prompt: Option<String>,
    pub language: Option<String>,
}

impl TranscriberCall {
    fn new(
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Self {
        Self {
            audio_path: audio_path.to_path_buf(),
            configuration: configuration.clone(),
            api_key: api_key.to_owned(),
            prompt: prompt.map(str::to_owned),
            language: language.map(str::to_owned),
        }
    }
}

#[derive(Debug)]
pub struct TranscriberSpy {
    result: Result<String, PortError>,
    calls: Mutex<Vec<TranscriberCall>>,
}

impl Default for TranscriberSpy {
    fn default() -> Self {
        Self::new(Ok("raw transcript".to_owned()))
    }
}

impl TranscriberSpy {
    pub fn new(result: Result<String, PortError>) -> Self {
        Self {
            result,
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<TranscriberCall> {
        lock(&self.calls).clone()
    }
}

#[async_trait]
impl SpeechTranscribing for TranscriberSpy {
    async fn transcribe(
        &self,
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, PortError> {
        lock(&self.calls).push(TranscriberCall::new(
            audio_path,
            configuration,
            api_key,
            prompt,
            language,
        ));
        self.result.clone()
    }
}

#[derive(Default)]
pub struct ControlledTranscriber {
    continuation: Continuation<Result<String, PortError>>,
    calls: Mutex<Vec<TranscriberCall>>,
}

impl ControlledTranscriber {
    pub fn call_count(&self) -> usize {
        lock(&self.calls).len()
    }

    pub fn calls(&self) -> Vec<TranscriberCall> {
        lock(&self.calls).clone()
    }

    pub fn succeed(&self, text: impl Into<String>) {
        self.continuation.resolve(Ok(text.into()));
    }

    /// Fails the pending call; Swift's default error is [`stub_error`].
    pub fn fail(&self, error: PortError) {
        self.continuation.resolve(Err(error));
    }
}

#[async_trait]
impl SpeechTranscribing for ControlledTranscriber {
    async fn transcribe(
        &self,
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, PortError> {
        let receiver = self.continuation.register();
        lock(&self.calls).push(TranscriberCall::new(
            audio_path,
            configuration,
            api_key,
            prompt,
            language,
        ));
        Continuation::wait(receiver).await
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CleanerCall {
    pub text: String,
    pub configuration: ProviderConfiguration,
    pub api_key: String,
    pub format: CleanupApiFormat,
    pub prompt: String,
}

impl CleanerCall {
    fn new(
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Self {
        Self {
            text: text.to_owned(),
            configuration: configuration.clone(),
            api_key: api_key.to_owned(),
            format,
            prompt: prompt.to_owned(),
        }
    }
}

#[derive(Debug)]
pub struct CleanerSpy {
    result: Result<String, PortError>,
    calls: Mutex<Vec<CleanerCall>>,
}

impl Default for CleanerSpy {
    fn default() -> Self {
        Self::new(Ok("clean transcript".to_owned()))
    }
}

impl CleanerSpy {
    pub fn new(result: Result<String, PortError>) -> Self {
        Self {
            result,
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<CleanerCall> {
        lock(&self.calls).clone()
    }
}

#[async_trait]
impl TextCleaning for CleanerSpy {
    async fn clean(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Result<String, PortError> {
        lock(&self.calls).push(CleanerCall::new(
            text,
            configuration,
            api_key,
            format,
            prompt,
        ));
        self.result.clone()
    }
}

/// Returns `results` in order, then fails with [`stub_error`].
#[derive(Debug)]
pub struct SequencedCleanerSpy {
    results: Mutex<Vec<Result<String, PortError>>>,
    calls: Mutex<Vec<CleanerCall>>,
}

impl SequencedCleanerSpy {
    pub fn new(results: Vec<Result<String, PortError>>) -> Self {
        Self {
            results: Mutex::new(results),
            calls: Mutex::default(),
        }
    }

    pub fn calls(&self) -> Vec<CleanerCall> {
        lock(&self.calls).clone()
    }
}

#[async_trait]
impl TextCleaning for SequencedCleanerSpy {
    async fn clean(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Result<String, PortError> {
        lock(&self.calls).push(CleanerCall::new(
            text,
            configuration,
            api_key,
            format,
            prompt,
        ));
        let mut results = lock(&self.results);
        if results.is_empty() {
            Err(stub_error())
        } else {
            results.remove(0)
        }
    }
}

#[derive(Default)]
pub struct ControlledCleaner {
    continuation: Continuation<String>,
    call_count: Mutex<usize>,
}

impl ControlledCleaner {
    pub fn call_count(&self) -> usize {
        *lock(&self.call_count)
    }

    pub fn succeed(&self, text: impl Into<String>) {
        self.continuation.resolve(text.into());
    }
}

#[async_trait]
impl TextCleaning for ControlledCleaner {
    async fn clean(
        &self,
        _: &str,
        _: &ProviderConfiguration,
        _: &str,
        _: CleanupApiFormat,
        _: &str,
    ) -> Result<String, PortError> {
        let receiver = self.continuation.register();
        *lock(&self.call_count) += 1;
        Ok(Continuation::wait(receiver).await)
    }
}

#[derive(Debug)]
pub struct DeliverySpyState {
    pub result: TextDeliveryResult,
    pub copied_texts: Vec<String>,
    pub pasted_texts: Vec<String>,
    pub deliveries: Vec<(String, OutputMode)>,
}

#[derive(Debug)]
pub struct DeliverySpy(Mutex<DeliverySpyState>);

impl Default for DeliverySpy {
    fn default() -> Self {
        Self(Mutex::new(DeliverySpyState {
            result: TextDeliveryResult::Copied,
            copied_texts: Vec::new(),
            pasted_texts: Vec::new(),
            deliveries: Vec::new(),
        }))
    }
}

impl DeliverySpy {
    pub fn state(&self) -> MutexGuard<'_, DeliverySpyState> {
        lock(&self.0)
    }
}

impl TextDelivering for DeliverySpy {
    fn copy(&self, text: &str) {
        self.state().copied_texts.push(text.to_owned());
    }

    fn copy_and_paste(&self, text: &str) {
        self.state().pasted_texts.push(text.to_owned());
    }

    fn deliver(&self, text: &str, mode: OutputMode) -> TextDeliveryResult {
        let mut state = self.state();
        state.deliveries.push((text.to_owned(), mode));
        state.result.clone()
    }
}

/// Writes `contents` to a fresh `.wav` file in the temporary directory.
pub fn temporary_audio_file(contents: &[u8]) -> std::io::Result<PathBuf> {
    let path = std::env::temp_dir().join(format!(
        "entrevoix-tests-{}.wav",
        Uuid::new_v4().hyphenated()
    ));
    std::fs::write(&path, contents)?;
    Ok(path)
}

/// Swift's global `testSTTConfiguration`: one id for the whole process.
pub fn test_stt_configuration() -> ProviderConfiguration {
    static CONFIGURATION: LazyLock<ProviderConfiguration> = LazyLock::new(|| {
        ProviderConfiguration::new(
            "Test STT",
            "https://stt.example.com/v1",
            "audio/transcriptions",
            "test-model",
        )
    });
    CONFIGURATION.clone()
}

pub fn test_dictation_request(cleanup: Option<CleanupPlan>) -> DictationRequest {
    DictationRequest {
        transcription: TranscriptionRequest::new(
            test_stt_configuration(),
            "stt-secret",
            Some("prompt".to_owned()),
            Some("fr".to_owned()),
        ),
        cleanup,
        output_mode: OutputMode::Clipboard,
    }
}

/// Runs coordinator tasks on the tokio runtime current at construction, from any thread.
#[derive(Clone, Debug)]
pub struct TokioSpawner(tokio::runtime::Handle);

impl Default for TokioSpawner {
    fn default() -> Self {
        Self(tokio::runtime::Handle::current())
    }
}

impl TaskSpawning for TokioSpawner {
    fn spawn(&self, task: BoxTask) {
        self.0.spawn(task);
    }
}

/// Swift `MutableDate`: a clock that moves only when the test advances it.
#[derive(Debug)]
pub struct TestClock(Mutex<Instant>);

impl Default for TestClock {
    fn default() -> Self {
        Self(Mutex::new(Instant::now()))
    }
}

impl TestClock {
    pub fn advance(&self, seconds: f64) {
        *lock(&self.0) += Duration::from_secs_f64(seconds);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Instant {
        *lock(&self.0)
    }
}

/// A sleep that never completes, standing in for Swift's real 600 s `Task.sleep`.
#[derive(Clone, Copy, Debug, Default)]
pub struct NeverSleeper;

#[async_trait]
impl Sleeping for NeverSleeper {
    async fn sleep(&self, _duration: Duration) {
        std::future::pending::<()>().await;
    }
}

/// Swift's `{ _ in }` sleep: returns at once.
#[derive(Clone, Copy, Debug, Default)]
pub struct ImmediateSleeper;

#[async_trait]
impl Sleeping for ImmediateSleeper {
    async fn sleep(&self, _duration: Duration) {}
}

#[derive(Default)]
struct SuspendedSleeps {
    elapsed: Duration,
    next_id: u64,
    pending: HashMap<u64, (Duration, oneshot::Sender<()>)>,
}

/// Swift `SuspendedTestClock`: sleeps resume only when `advance` passes their deadline;
/// a dropped (cancelled) sleep stops counting as pending.
#[derive(Default)]
pub struct SuspendedTestClock(Mutex<SuspendedSleeps>);

impl SuspendedTestClock {
    pub fn pending_count(&self) -> usize {
        lock(&self.0).pending.len()
    }

    pub fn advance(&self, duration: Duration) {
        let mut sleeps = lock(&self.0);
        sleeps.elapsed += duration;
        let elapsed = sleeps.elapsed;
        let ready: Vec<u64> = sleeps
            .pending
            .iter()
            .filter(|(_, (deadline, _))| *deadline <= elapsed)
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            if let Some((_, sender)) = sleeps.pending.remove(&id) {
                let _ = sender.send(());
            }
        }
    }
}

struct PendingSleep<'a> {
    sleeps: &'a Mutex<SuspendedSleeps>,
    id: u64,
}

impl Drop for PendingSleep<'_> {
    fn drop(&mut self) {
        lock(self.sleeps).pending.remove(&self.id);
    }
}

#[async_trait]
impl Sleeping for SuspendedTestClock {
    async fn sleep(&self, duration: Duration) {
        let (sender, receiver) = oneshot::channel();
        let id = {
            let mut sleeps = lock(&self.0);
            let id = sleeps.next_id;
            sleeps.next_id += 1;
            let deadline = sleeps.elapsed + duration;
            sleeps.pending.insert(id, (deadline, sender));
            id
        };
        let _pending = PendingSleep {
            sleeps: &self.0,
            id,
        };
        let _ = receiver.await;
    }
}

pub fn test_runtime(clock: Arc<TestClock>, sleeper: Arc<dyn Sleeping>) -> CoordinatorRuntime {
    CoordinatorRuntime {
        spawner: Arc::new(TokioSpawner::default()),
        clock,
        sleeper,
    }
}

/// Swift `waitUntil`: yields to other tasks until `condition` holds, failing after 1 000 tries.
pub async fn wait_until(description: &str, mut condition: impl FnMut() -> bool) {
    for _ in 0..1_000 {
        if condition() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("Timed out waiting for {description}");
}
