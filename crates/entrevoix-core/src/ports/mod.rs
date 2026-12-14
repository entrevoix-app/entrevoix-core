//! Boundaries implemented by adapters (Rust crates or native shells through UniFFI).
//!
//! Fallible ports return [`crate::domain::PortError`]. Ports that Swift isolates to the
//! main actor stay synchronous and take `&self`; implementations use interior mutability.

mod audio;
mod codex;
mod preferences;
mod providers;
mod session;
mod system;

pub use audio::*;
pub use codex::*;
pub use preferences::*;
pub use providers::*;
pub use session::*;
pub use system::*;

/// A callback registered on a port, such as a hotkey or device-change handler.
pub type Handler = std::sync::Arc<dyn Fn() + Send + Sync>;
