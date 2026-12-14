//! Domain values and rules: preferences, provider catalogue, cleanup library, dictation state.

mod app_preferences;
mod audio;
mod cleanup;
mod cleanup_transformation_policy;
mod codex;
mod dictation;
mod error;
pub(crate) mod json;
mod language;
mod preferences_migrator;
mod provider_catalog;
mod provider_configuration;
mod update_channel;

pub use app_preferences::*;
pub use audio::*;
pub use cleanup::*;
pub use cleanup_transformation_policy::*;
pub use codex::*;
pub use dictation::*;
pub use error::*;
pub use language::*;
pub use preferences_migrator::*;
pub use provider_catalog::*;
pub use provider_configuration::*;
pub use update_channel::*;
