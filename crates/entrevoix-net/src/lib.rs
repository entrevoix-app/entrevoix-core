//! entrevoix-net: HTTP adapters implementing the core's provider ports.

mod anthropic_text_cleanup_service;
mod codex;
mod openai_text_cleanup_service;
mod openai_transcription_service;
mod remote_model_catalog_client;
mod safe_network_session;

pub use anthropic_text_cleanup_service::AnthropicTextCleanupService;
pub use codex::*;
pub use openai_text_cleanup_service::OpenAITextCleanupService;
pub use openai_transcription_service::{
    MAX_TRANSCRIPTION_UPLOAD_BYTES, OpenAITranscriptionService,
};
pub use remote_model_catalog_client::RemoteModelCatalogClient;
