use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use async_trait::async_trait;
use entrevoix_core::domain::PortError;
use entrevoix_core::ports::{
    CodexAccessTokenProviding, CodexCredentials, CodexCredentialsStoring, SecretStoring,
};
use uuid::Uuid;

use super::{CodexCleanupError, CodexOAuthTokenClient};
use crate::safe_network_session::decoding_error;

/// The key under which the credentials JSON is saved in the vault's secret store.
pub const CODEX_CREDENTIALS_SECRET_ID: Uuid =
    Uuid::from_u128(0x636f_6465_782d_6f61_7574_6800_0000_0001);

#[derive(Default)]
struct VaultState {
    cached: Option<CodexCredentials>,
    /// Bumped by every save so a refresh that raced a reconnect or disconnect is discarded.
    generation: u64,
}

/// Caches the ChatGPT credentials and refreshes them once when expired.
pub struct CodexCredentialVault {
    store: Arc<dyn SecretStoring>,
    token_client: CodexOAuthTokenClient,
    state: Mutex<VaultState>,
    refresh_gate: tokio::sync::Mutex<()>,
}

impl CodexCredentialVault {
    /// `store` must be dedicated to Codex (its own keychain item): `SecretStoring::save`
    /// replaces every secret it holds, and saving an empty map deletes the item.
    pub fn new(store: Arc<dyn SecretStoring>, token_client: CodexOAuthTokenClient) -> Self {
        Self {
            store,
            token_client,
            state: Mutex::new(VaultState::default()),
            refresh_gate: tokio::sync::Mutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, VaultState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn read(&self) -> Result<Option<CodexCredentials>, PortError> {
        let mut state = self.state();
        if let Some(cached) = &state.cached {
            return Ok(Some(cached.clone()));
        }
        let Some(json) = self
            .store
            .read(&[CODEX_CREDENTIALS_SECRET_ID])?
            .remove(&CODEX_CREDENTIALS_SECRET_ID)
        else {
            return Ok(None);
        };
        let credentials: CodexCredentials =
            serde_json::from_str(&json).map_err(|_| decoding_error())?;
        state.cached = Some(credentials.clone());
        Ok(Some(credentials))
    }

    fn persist(&self, credentials: Option<&CodexCredentials>) -> Result<(), PortError> {
        let mut secrets = HashMap::new();
        if let Some(credentials) = credentials {
            let json = serde_json::to_string(credentials).map_err(|_| decoding_error())?;
            secrets.insert(CODEX_CREDENTIALS_SECRET_ID, json);
        }
        self.store.save(&secrets)
    }
}

#[async_trait]
impl CodexCredentialsStoring for CodexCredentialVault {
    async fn read_codex_credentials(&self) -> Result<Option<CodexCredentials>, PortError> {
        self.read()
    }

    async fn save_codex_credentials(
        &self,
        credentials: Option<&CodexCredentials>,
    ) -> Result<(), PortError> {
        let mut state = self.state();
        state.generation = state.generation.wrapping_add(1);
        state.cached = credentials.cloned();
        self.persist(credentials)
    }
}

impl CodexCredentialVault {
    /// Taken before a login so `save_if_generation` can drop it if a save happened since.
    pub fn generation(&self) -> u64 {
        self.state().generation
    }

    /// Saves `credentials` unless another save (a disconnect or newer login) happened since
    /// `generation` was read; then fails with `Cancelled` and stores nothing.
    pub fn save_if_generation(
        &self,
        credentials: &CodexCredentials,
        generation: u64,
    ) -> Result<(), PortError> {
        let mut state = self.state();
        if state.generation != generation {
            return Err(PortError::Cancelled);
        }
        state.generation = state.generation.wrapping_add(1);
        state.cached = Some(credentials.clone());
        self.persist(Some(credentials))
    }
}

#[async_trait]
impl CodexAccessTokenProviding for CodexCredentialVault {
    async fn valid_credentials(&self) -> Result<CodexCredentials, PortError> {
        let credentials = self.read()?.ok_or(CodexCleanupError::NotConnected)?;
        if !credentials.is_expired() {
            return Ok(credentials);
        }
        // One refresh at a time; waiters re-read what the previous refresh stored.
        let _gate = self.refresh_gate.lock().await;
        // Taken before the read: a save after it is either seen by the read or bumps it.
        let generation = self.state().generation;
        let credentials = self.read()?.ok_or(CodexCleanupError::NotConnected)?;
        if !credentials.is_expired() {
            return Ok(credentials);
        }
        let refreshed = self.token_client.refresh(&credentials).await?;
        let mut state = self.state();
        if state.generation != generation {
            return Err(PortError::Cancelled);
        }
        state.cached = Some(refreshed.clone());
        self.persist(Some(&refreshed))?;
        Ok(refreshed)
    }
}
