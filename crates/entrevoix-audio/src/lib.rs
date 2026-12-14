//! entrevoix-audio: WAV encoding of captures and energy-based silence trimming.

pub mod trimmer;
pub mod wav;

pub use trimmer::{EnergyAudioCaptureTrimmer, EnergyAudioCaptureTrimmingResourceManager};
