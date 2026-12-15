//! Native dependencies implemented by the shells, and their adapters to the core ports.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::task::{Context, Wake, Waker};
use std::time::Duration;

use async_trait::async_trait;
use entrevoix_core::application::{
    BoxTask, CleanupRequest, CleanupTarget, CoordinatorRuntime, Sleeping, SystemClock,
    TaskSpawning, TranscriptionRequest, TranscriptionTarget,
};
use entrevoix_core::domain::{
    AudioInputSelection, AudioInputStartResult, AudioUploadFormat, CleanupApiFormat, OutputMode,
    PortError, ProviderCapability, ProviderConfiguration, ProviderUnavailabilityReason,
    ProviderUnavailableError, TextDeliveryResult,
};
use entrevoix_core::ports as core;
use entrevoix_net::{
    AnthropicTextCleanupService, CodexCleanupService, OpenAITextCleanupService,
    OpenAITranscriptionService,
};
use uuid::Uuid;

use crate::types::{AudioInput, EntrevoixError};

/// Records 16-bit mono WAV captures (`AudioRecording`).
#[uniffi::export(with_foreign)]
pub trait AudioRecorder: Send + Sync {
    fn start(&self, input: AudioInput) -> Result<AudioInputStartResult, EntrevoixError>;
    /// Stops recording and returns the WAV capture path, if any.
    fn stop(&self) -> Option<String>;
    fn cancel(&self);
    fn delete_last_capture(&self);
    fn capture_size(&self, path: String) -> u64;
    fn delete_capture(&self, path: String);
}

#[uniffi::export(with_foreign)]
#[async_trait]
pub trait MicrophonePermission: Send + Sync {
    async fn request_microphone_permission(&self) -> bool;
}

#[uniffi::export(with_foreign)]
pub trait TextDelivery: Send + Sync {
    fn copy(&self, text: String);
    fn copy_and_paste(&self, text: String);
    fn deliver(&self, text: String, mode: OutputMode) -> TextDeliveryResult;
}

/// The live diagnostic log. Messages are log-safe.
#[uniffi::export(with_foreign)]
pub trait Logger: Send + Sync {
    fn log(&self, message: String);
}

/// Encodes a WAV capture into the upload container natively (m4a/AAC).
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait AudioUploadEncoder: Send + Sync {
    /// Failures should carry `UserFacingErrorMessage::SttAudioEncodingFailed`.
    async fn encode(
        &self,
        wav_path: String,
        format: AudioUploadFormat,
    ) -> Result<Vec<u8>, EntrevoixError>;
}

/// Secrets keyed by uppercase UUID strings (`SecretStoring`). `save` replaces every secret.
#[uniffi::export(with_foreign)]
pub trait SecretStore: Send + Sync {
    fn read(&self, ids: Vec<String>) -> Result<HashMap<String, String>, EntrevoixError>;
    fn save(&self, secrets: HashMap<String, String>) -> Result<(), EntrevoixError>;
}

/// The shell's current preferences, read when a session starts.
#[uniffi::export(with_foreign)]
pub trait PreferencesSource: Send + Sync {
    fn preferences_json(&self) -> String;
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

pub(crate) struct Recorder(pub Arc<dyn AudioRecorder>);

impl core::AudioRecording for Recorder {
    fn start(&self, input: &AudioInputSelection) -> Result<AudioInputStartResult, PortError> {
        Ok(self.0.start(input.clone().into())?)
    }
    fn stop(&self) -> Option<PathBuf> {
        self.0.stop().map(PathBuf::from)
    }
    fn cancel(&self) {
        self.0.cancel();
    }
    fn delete_last_capture(&self) {
        self.0.delete_last_capture();
    }
    fn capture_size(&self, path: &Path) -> u64 {
        self.0.capture_size(path_string(path))
    }
    fn delete_capture(&self, path: &Path) {
        self.0.delete_capture(path_string(path));
    }
}

pub(crate) struct Permission(pub Arc<dyn MicrophonePermission>);

#[async_trait]
impl core::MicrophonePermissionRequesting for Permission {
    async fn request_microphone_permission(&self) -> bool {
        self.0.request_microphone_permission().await
    }
}

pub(crate) struct Delivery(pub Arc<dyn TextDelivery>);

impl core::TextDelivering for Delivery {
    fn copy(&self, text: &str) {
        self.0.copy(text.to_owned());
    }
    fn copy_and_paste(&self, text: &str) {
        self.0.copy_and_paste(text.to_owned());
    }
    fn deliver(&self, text: &str, mode: OutputMode) -> TextDeliveryResult {
        self.0.deliver(text.to_owned(), mode)
    }
}

pub(crate) struct Log(pub Arc<dyn Logger>);

impl core::LogWriting for Log {
    fn log(&self, message: &str) {
        self.0.log(message.to_owned());
    }
}

struct Encoder(Arc<dyn AudioUploadEncoder>);

#[async_trait]
impl core::AudioUploadEncoding for Encoder {
    async fn encode(
        &self,
        wav_path: &Path,
        format: AudioUploadFormat,
    ) -> Result<Vec<u8>, PortError> {
        Ok(self.0.encode(path_string(wav_path), format).await?)
    }
}

pub(crate) struct Secrets(pub Arc<dyn SecretStore>);

fn upper(id: &Uuid) -> String {
    id.to_string().to_uppercase()
}

impl core::SecretStoring for Secrets {
    fn read(&self, profile_ids: &[Uuid]) -> Result<HashMap<Uuid, String>, PortError> {
        let secrets = self.0.read(profile_ids.iter().map(upper).collect())?;
        // Ids that do not parse are not ours; dropping them is what a typed store would do.
        Ok(secrets
            .into_iter()
            .filter_map(|(id, secret)| Some((Uuid::parse_str(&id).ok()?, secret)))
            .collect())
    }
    fn save(&self, secrets: &HashMap<Uuid, String>) -> Result<(), PortError> {
        Ok(self.0.save(
            secrets
                .iter()
                .map(|(id, secret)| (upper(id), secret.clone()))
                .collect(),
        )?)
    }
}

/// One process-wide runtime: the reqwest adapters need a tokio reactor.
pub(crate) static RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("entrevoix")
        .build()
        .expect("the Entrevoix runtime starts")
});

/// A task on `RUNTIME` that is aborted when dropped, so dropping the caller's future cancels
/// the work (a bare `JoinHandle` detaches it).
struct AbortOnDrop<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Runs `task` on `RUNTIME`, off the caller's thread. A panic surfaces as an unexpected
/// failure, not as a cancellation.
pub(crate) async fn on_runtime<T, E>(
    task: impl Future<Output = Result<T, E>> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<EntrevoixError> + Send + 'static,
{
    on_runtime_abortable(task, |_| {}).await
}

/// `on_runtime`, handing the task's `AbortHandle` to `started` before waiting for it.
pub(crate) async fn on_runtime_abortable<T, E>(
    task: impl Future<Output = Result<T, E>> + Send + 'static,
    started: impl FnOnce(tokio::task::AbortHandle),
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<EntrevoixError> + Send + 'static,
{
    let mut handle = AbortOnDrop(RUNTIME.spawn(task));
    started(handle.0.abort_handle());
    match (&mut handle.0).await {
        Ok(result) => result,
        Err(error) if error.is_panic() => {
            Err(EntrevoixError::unexpected("A task panicked.").into())
        }
        Err(_) => Err(EntrevoixError::Cancelled.into()),
    }
}

/// Runs coordinator tasks on the UI thread, as Swift's `@MainActor` does: the recorder,
/// text delivery, logger and presenters are then only called there.
#[uniffi::export(with_foreign)]
pub trait UiExecutor: Send + Sync {
    /// Queues `job.run()` on the UI thread (`DispatchQueue.main.async`). Never runs it inline.
    fn dispatch(&self, job: Arc<UiJob>);
}

/// One coordinator task. Each `run` polls it once; it dispatches itself again when woken.
#[derive(uniffi::Object)]
pub struct UiJob {
    task: Mutex<Option<BoxTask>>,
    scheduled: AtomicBool,
    executor: Arc<dyn UiExecutor>,
}

#[uniffi::export]
impl UiJob {
    pub fn run(self: Arc<Self>) {
        self.scheduled.store(false, Ordering::SeqCst);
        // Timers, `spawn_blocking` and reqwest need the runtime context on this thread.
        let _runtime = RUNTIME.enter();
        let waker = Waker::from(self.clone());
        let mut task = self.task.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(future) = task.as_mut()
            && future
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_ready()
        {
            *task = None;
        }
    }
}

impl Wake for UiJob {
    fn wake(self: Arc<Self>) {
        if !self.scheduled.swap(true, Ordering::SeqCst) {
            self.executor.clone().dispatch(self);
        }
    }
}

struct UiSpawner(Arc<dyn UiExecutor>);

impl TaskSpawning for UiSpawner {
    fn spawn(&self, task: BoxTask) {
        Arc::new(UiJob {
            task: Mutex::new(Some(task)),
            scheduled: AtomicBool::new(false),
            executor: self.0.clone(),
        })
        .wake();
    }
}

struct TokioSleeper;

#[async_trait]
impl Sleeping for TokioSleeper {
    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

pub(crate) fn coordinator_runtime(executor: Arc<dyn UiExecutor>) -> CoordinatorRuntime {
    CoordinatorRuntime {
        spawner: Arc::new(UiSpawner(executor)),
        clock: Arc::new(SystemClock),
        sleeper: Arc::new(TokioSleeper),
    }
}

/// Apple targets have no portable adapter: they report the provider as unavailable.
fn apple_unavailable(capability: ProviderCapability) -> PortError {
    PortError::ProviderUnavailable(ProviderUnavailableError {
        capability,
        reason: ProviderUnavailabilityReason::UnsupportedDevice,
    })
}

/// Swift `ProviderSpeechRouter`. Provider calls run on `RUNTIME`, off the UI thread.
pub(crate) struct SpeechRouter {
    remote: Arc<dyn core::SpeechTranscribing>,
}

impl SpeechRouter {
    pub(crate) fn new(encoder: Option<Arc<dyn AudioUploadEncoder>>) -> Self {
        let encoder = encoder.map(|e| Arc::new(Encoder(e)) as Arc<dyn core::AudioUploadEncoding>);
        Self {
            remote: Arc::new(OpenAITranscriptionService::new(encoder)),
        }
    }
}

#[async_trait]
impl core::SpeechTranscribing for SpeechRouter {
    async fn transcribe(
        &self,
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, PortError> {
        let request = TranscriptionRequest::new(
            configuration.clone(),
            api_key,
            prompt.map(str::to_owned),
            language.map(str::to_owned),
        );
        let (remote, audio_path) = (self.remote.clone(), audio_path.to_path_buf());
        on_runtime(async move {
            remote
                .transcribe(
                    &audio_path,
                    &request.configuration,
                    &request.api_key,
                    request.prompt.as_deref(),
                    request.language.as_deref(),
                )
                .await
        })
        .await
    }

    async fn preflight(&self, request: &TranscriptionRequest) -> Result<(), PortError> {
        match request.target {
            TranscriptionTarget::Remote => Ok(()),
            TranscriptionTarget::Apple { .. } => Err(apple_unavailable(ProviderCapability::Stt)),
        }
    }

    async fn transcribe_request(
        &self,
        audio_path: &Path,
        request: &TranscriptionRequest,
    ) -> Result<String, PortError> {
        match request.target {
            TranscriptionTarget::Remote => {
                let (remote, audio_path) = (self.remote.clone(), audio_path.to_path_buf());
                let request = request.clone();
                on_runtime(async move { remote.transcribe_request(&audio_path, &request).await })
                    .await
            }
            TranscriptionTarget::Apple { .. } => Err(apple_unavailable(ProviderCapability::Stt)),
        }
    }
}

/// Swift `ProviderCleanupRouter`. Provider calls run on `RUNTIME`, off the UI thread.
pub(crate) struct CleanupRouter {
    remote: Arc<dyn core::TextCleaning>,
    anthropic: Arc<dyn core::TextCleaning>,
    codex: Arc<dyn core::TextCleaning>,
}

impl CleanupRouter {
    pub(crate) fn new(codex: Option<Arc<dyn core::CodexAccessTokenProviding>>) -> Self {
        Self {
            remote: Arc::new(OpenAITextCleanupService::new()),
            anthropic: Arc::new(AnthropicTextCleanupService::new()),
            codex: Arc::new(CodexCleanupService::new(codex)),
        }
    }
}

#[async_trait]
impl core::TextCleaning for CleanupRouter {
    async fn clean(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Result<String, PortError> {
        let (remote, text, configuration) =
            (self.remote.clone(), text.to_owned(), configuration.clone());
        let (api_key, prompt) = (api_key.to_owned(), prompt.to_owned());
        on_runtime(async move {
            remote
                .clean(&text, &configuration, &api_key, format, &prompt)
                .await
        })
        .await
    }

    async fn preflight(&self, request: &CleanupRequest) -> Result<(), PortError> {
        match request.target {
            CleanupTarget::Apple { .. } => Err(apple_unavailable(ProviderCapability::Ttt)),
            _ => Ok(()),
        }
    }

    async fn clean_request(
        &self,
        text: &str,
        request: &CleanupRequest,
    ) -> Result<String, PortError> {
        let cleaner = match request.target {
            CleanupTarget::Remote => self.remote.clone(),
            CleanupTarget::Anthropic => self.anthropic.clone(),
            CleanupTarget::Codex => self.codex.clone(),
            CleanupTarget::Apple { .. } => return Err(apple_unavailable(ProviderCapability::Ttt)),
        };
        let (text, request) = (text.to_owned(), request.clone());
        on_runtime(async move { cleaner.clean_request(&text, &request).await }).await
    }
}

#[cfg(test)]
mod tests {
    use entrevoix_core::domain::{CleanupFailurePolicy, CodexModel, RemoteProviderProfile};

    use super::*;
    use entrevoix_core::ports::{SpeechTranscribing, TextCleaning};

    struct SpeechStub;

    #[async_trait]
    impl core::SpeechTranscribing for SpeechStub {
        async fn transcribe(
            &self,
            _: &Path,
            _: &ProviderConfiguration,
            _: &str,
            prompt: Option<&str>,
            language: Option<&str>,
        ) -> Result<String, PortError> {
            Ok(format!(
                "remote:{}:{}",
                prompt.unwrap_or_default(),
                language.unwrap_or_default()
            ))
        }
    }

    struct CleanerStub(&'static str);

    #[async_trait]
    impl core::TextCleaning for CleanerStub {
        async fn clean(
            &self,
            text: &str,
            _: &ProviderConfiguration,
            _: &str,
            _: CleanupApiFormat,
            prompt: &str,
        ) -> Result<String, PortError> {
            Ok(format!("{}:{text}:{prompt}", self.0))
        }
    }

    // Swift: ProviderRoutingAndCatalogTests.swift::routesRemoteTranscription
    #[tokio::test]
    async fn routes_remote_transcription() {
        let router = SpeechRouter {
            remote: Arc::new(SpeechStub),
        };
        let mut request = TranscriptionRequest::new(
            ProviderConfiguration::openai_transcription(),
            "key",
            Some("dictionary".into()),
            Some("fr".into()),
        );
        let audio_path = Path::new("/tmp/provider-routing.wav");

        router.preflight(&request).await.unwrap();
        assert_eq!(
            router.transcribe_request(audio_path, &request).await,
            Ok("remote:dictionary:fr".into())
        );
        assert_eq!(
            router
                .transcribe(
                    audio_path,
                    &ProviderConfiguration::openai_transcription(),
                    "key",
                    Some("legacy"),
                    Some("en"),
                )
                .await,
            Ok("remote:legacy:en".into())
        );

        request.target = TranscriptionTarget::Apple {
            locale_identifier: None,
            dictionary_terms: vec![],
        };
        let unavailable = Err(apple_unavailable(ProviderCapability::Stt));
        assert_eq!(router.preflight(&request).await, unavailable);
        assert_eq!(
            router.transcribe_request(audio_path, &request).await,
            unavailable.map(|()| String::new())
        );
    }

    // Swift: ProviderRoutingAndCatalogTests.swift::routesCleanup
    #[tokio::test]
    async fn routes_cleanup() {
        let router = CleanupRouter {
            remote: Arc::new(CleanerStub("remote")),
            anthropic: Arc::new(CleanerStub("anthropic")),
            codex: Arc::new(CleanerStub("codex")),
        };
        let request = |configuration, format, prompt: &str, target| CleanupRequest {
            target,
            ..CleanupRequest::new(
                configuration,
                "key",
                format,
                prompt,
                CleanupFailurePolicy::Stop,
            )
        };
        let remote = request(
            ProviderConfiguration::openai_responses(),
            CleanupApiFormat::Responses,
            "remote policy",
            CleanupTarget::Remote,
        );
        let codex = request(
            ProviderConfiguration::codex_responses(CodexModel::ALL[0]),
            CleanupApiFormat::Responses,
            "codex policy",
            CleanupTarget::Codex,
        );
        let anthropic = request(
            RemoteProviderProfile::anthropic()
                .configuration(ProviderCapability::Ttt)
                .unwrap(),
            CleanupApiFormat::AnthropicMessages,
            "anthropic policy",
            CleanupTarget::Anthropic,
        );

        for request in [&remote, &codex, &anthropic] {
            router.preflight(request).await.unwrap();
        }
        assert_eq!(
            router.clean_request("raw", &remote).await,
            Ok("remote:raw:remote policy".into())
        );
        assert_eq!(
            router.clean_request("raw", &codex).await,
            Ok("codex:raw:codex policy".into())
        );
        assert_eq!(
            router.clean_request("raw", &anthropic).await,
            Ok("anthropic:raw:anthropic policy".into())
        );
        assert_eq!(
            router
                .clean(
                    "raw",
                    &ProviderConfiguration::openai_responses(),
                    "key",
                    CleanupApiFormat::Responses,
                    "legacy policy",
                )
                .await,
            Ok("remote:raw:legacy policy".into())
        );

        let apple = request(
            ProviderConfiguration::openai_responses(),
            CleanupApiFormat::Responses,
            "apple policy",
            CleanupTarget::Apple {
                locale_identifier: None,
            },
        );
        let unavailable = Err(apple_unavailable(ProviderCapability::Ttt));
        assert_eq!(router.preflight(&apple).await, unavailable);
        assert_eq!(
            router.clean_request("raw", &apple).await,
            unavailable.map(|()| String::new())
        );
    }
}
