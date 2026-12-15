//! UniFFI exports for the native shells: preferences and cleanup-library JSON, the provider
//! catalog, the dictation and connection-test coordinators, Codex OAuth, audio helpers and the cloud sync journal.

uniffi::setup_scaffolding!();

mod audio;
mod codex;
mod coordinator;
mod ports;
mod preferences;
mod request;
mod sync;
mod types;

pub use audio::*;
pub use codex::*;
pub use coordinator::*;
pub use ports::{
    AudioCaptureTrimmer, AudioRecorder, AudioUploadEncoder, Clock, LocalCleanupProvider,
    LocalSpeechProvider, Logger, MicrophonePermission, PreferencesSource, SecretStore, Sleeper,
    TextDelivery, UiExecutor, UiJob,
};
pub use preferences::*;
pub use sync::*;
pub use types::*;

/// The entrevoix-ffi crate version, for checking that bindings and binary match.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
