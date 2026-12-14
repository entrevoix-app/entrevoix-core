use std::collections::HashMap;
use std::path::Path;

use async_trait::async_trait;
use uuid::Uuid;

use crate::application::{CleanupRequest, TranscriptionRequest};
use crate::domain::{CleanupApiFormat, PortError, ProviderConfiguration};

#[async_trait]
pub trait SpeechTranscribing: Send + Sync {
    async fn transcribe(
        &self,
        audio_path: &Path,
        configuration: &ProviderConfiguration,
        api_key: &str,
        prompt: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, PortError>;

    /// Checks the provider can serve `request` before recording starts.
    async fn preflight(&self, _request: &TranscriptionRequest) -> Result<(), PortError> {
        Ok(())
    }

    /// Swift `transcribe(audioURL:request:)`; routers override it to dispatch on `request.target`.
    async fn transcribe_request(
        &self,
        audio_path: &Path,
        request: &TranscriptionRequest,
    ) -> Result<String, PortError> {
        self.transcribe(
            audio_path,
            &request.configuration,
            &request.api_key,
            request.prompt.as_deref(),
            request.language.as_deref(),
        )
        .await
    }
}

#[async_trait]
pub trait TextCleaning: Send + Sync {
    async fn clean(
        &self,
        text: &str,
        configuration: &ProviderConfiguration,
        api_key: &str,
        format: CleanupApiFormat,
        prompt: &str,
    ) -> Result<String, PortError>;

    async fn preflight(&self, _request: &CleanupRequest) -> Result<(), PortError> {
        Ok(())
    }

    /// Swift `clean(text:request:)`; routers override it to dispatch on `request.target`.
    async fn clean_request(
        &self,
        text: &str,
        request: &CleanupRequest,
    ) -> Result<String, PortError> {
        self.clean(
            text,
            &request.configuration,
            &request.api_key,
            request.format,
            &request.prompt,
        )
        .await
    }
}

#[async_trait]
pub trait RemoteModelDiscovering: Send + Sync {
    async fn discover_models(
        &self,
        configuration: &ProviderConfiguration,
        api_key: &str,
    ) -> Result<Vec<String>, PortError>;
}

/// API keys per remote provider profile id.
pub trait SecretStoring: Send + Sync {
    fn read(&self, profile_ids: &[Uuid]) -> Result<HashMap<Uuid, String>, PortError>;
    fn save(&self, secrets: &HashMap<Uuid, String>) -> Result<(), PortError>;
}
