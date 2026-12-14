//! Portable audio helpers for the native recorders.

use std::path::Path;

use entrevoix_audio::EnergyAudioCaptureTrimmer;
use entrevoix_audio::wav::{SAMPLE_RATE, encode_wav, pcm16_from_f32};
use entrevoix_core::ports::AudioCaptureTrimming;

use crate::types::AudioCaptureTrimResult;

/// Sample rate of every capture: recorders resample and downmix to 16 kHz mono.
#[uniffi::export]
pub fn capture_sample_rate() -> u32 {
    SAMPLE_RATE
}

/// A 16-bit mono PCM WAV file from Float32 samples.
#[uniffi::export]
pub fn wav_from_f32_samples(samples: Vec<f32>, sample_rate: u32) -> Vec<u8> {
    encode_wav(&pcm16_from_f32(&samples), sample_rate)
}

/// Trims a WAV capture with the energy detector. A trimmed file replaces the source.
#[uniffi::export(async_runtime = "tokio")]
pub async fn trim_audio_capture(
    path: String,
    remove_edge_silence: bool,
    reduce_internal_pauses: bool,
) -> AudioCaptureTrimResult {
    EnergyAudioCaptureTrimmer
        .process_capture(
            Path::new(&path),
            None,
            remove_edge_silence,
            reduce_internal_pauses,
        )
        .await
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_from_f32_samples_writes_a_pcm16_capture() {
        let wav = wav_from_f32_samples(vec![0.0, 1.0, -1.0], capture_sample_rate());
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(&wav[44..], &[0, 0, 0xFF, 0x7F, 0, 0x80]);
    }

    #[tokio::test]
    async fn silent_capture_has_no_speech() {
        let path = std::env::temp_dir().join(format!("ffi-trim-{}.wav", uuid::Uuid::new_v4()));
        std::fs::write(&path, wav_from_f32_samples(vec![0.0; 16_000], 16_000)).unwrap();
        let result = trim_audio_capture(path.to_string_lossy().into_owned(), true, false).await;
        let _ = std::fs::remove_file(&path);
        assert_eq!(result, AudioCaptureTrimResult::NoSpeechDetected);
    }
}
