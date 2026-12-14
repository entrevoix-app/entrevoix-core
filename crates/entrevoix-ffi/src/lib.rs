//! UniFFI exports for the native shells: preferences and cleanup-library JSON, the provider
//! catalog, the dictation and connection-test coordinators, Codex OAuth and audio helpers.

uniffi::setup_scaffolding!();

mod audio;
mod codex;
mod coordinator;
mod ports;
mod preferences;
mod request;
mod types;

pub use audio::*;
pub use codex::*;
pub use coordinator::*;
pub use ports::{
    AudioRecorder, AudioUploadEncoder, Logger, MicrophonePermission, PreferencesSource,
    SecretStore, TextDelivery, UiExecutor, UiJob,
};
pub use preferences::*;
pub use types::*;
