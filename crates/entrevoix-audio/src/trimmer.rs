//! Energy-based replacement for `AppleSpeechAudioCaptureTrimmer`. Speech ranges come from
//! windowed RMS energy instead of Apple Speech word timings; the rewrite plan and file
//! handling mirror the Swift adapter.

// Plans hold frame ranges, not lists of frames.
#![allow(clippy::single_range_in_vec_init)]

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use entrevoix_core::domain::PortError;
use entrevoix_core::ports::{
    AudioCaptureTrimResult, AudioCaptureTrimming, AudioCaptureTrimmingResourceManaging,
    AudioCaptureTrimmingResourceState,
};
use uuid::Uuid;

use crate::wav::{decode_wav, encode_wav};

// Same values as the Swift adapter.
const RETAINED_PADDING: f64 = 0.2;
const LONG_PAUSE_THRESHOLD: f64 = 1.0;
const REDUCED_PAUSE_DURATION: f64 = 0.5;

// Detector thresholds. A false "no speech" ends the dictation with an error, while a false
// "speech" only trims less, so every value leans towards keeping audio.
/// RMS analysis window.
const ANALYSIS_WINDOW: f64 = 0.02;
/// The noise floor is this quantile of window levels (quiet moments between words).
const NOISE_FLOOR_QUANTILE: f64 = 0.1;
/// A window is voiced when it is this far above the noise floor...
const NOISE_MARGIN_DB: f64 = 12.0;
/// ...clamped so near-digital silence never lowers the threshold below this...
const MINIMUM_THRESHOLD_DBFS: f64 = -50.0;
/// ...and a recording that is speech throughout never raises it above this.
const MAXIMUM_THRESHOLD_DBFS: f64 = -35.0;
/// Voiced runs closer than this belong to the same utterance.
const MERGE_GAP: f64 = 0.3;
/// Shorter utterances (clicks, bumps) are not speech.
const MINIMUM_SPEECH_DURATION: f64 = 0.1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioCaptureRewritePlan {
    pub source_ranges: Vec<Range<u64>>,
    pub inserted_silent_frames: u64,
}

impl AudioCaptureRewritePlan {
    pub fn is_identity(&self, source_length: u64) -> bool {
        self.source_ranges == [0..source_length] && self.inserted_silent_frames == 0
    }
}

/// Ports `AppleSpeechAudioCaptureTrimmer.rewritePlan`. `speech_ranges` are in seconds.
pub fn rewrite_plan(
    speech_ranges: &[Range<f64>],
    length: u64,
    sample_rate: f64,
    remove_edge_silence: bool,
    reduce_internal_pauses: bool,
) -> Option<AudioCaptureRewritePlan> {
    if length == 0 || sample_rate <= 0.0 {
        return None;
    }
    let mut ranges: Vec<&Range<f64>> = speech_ranges
        .iter()
        .filter(|r| r.start.is_finite() && r.end.is_finite() && r.start < r.end)
        .collect();
    ranges.sort_by(|a, b| a.start.total_cmp(&b.start));
    let (first, last) = (*ranges.first()?, *ranges.last()?);
    let frame = |seconds: f64| seconds.max(0.0) as u64;

    let initial_frame = if remove_edge_silence {
        frame(((first.start - RETAINED_PADDING) * sample_rate).floor())
    } else {
        0
    };
    let final_frame = if remove_edge_silence {
        length.min(frame(((last.end + RETAINED_PADDING) * sample_rate).ceil()))
    } else {
        length
    };

    if !reduce_internal_pauses {
        return Some(AudioCaptureRewritePlan {
            source_ranges: vec![initial_frame..final_frame],
            inserted_silent_frames: 0,
        });
    }

    let mut source_ranges = Vec::new();
    let mut segment_start = initial_frame;
    let mut previous_end = first.end;
    for range in &ranges[1..] {
        if range.start - previous_end > LONG_PAUSE_THRESHOLD {
            let segment_end = length.min(frame((previous_end * sample_rate).ceil()));
            if segment_end > segment_start {
                source_ranges.push(segment_start..segment_end);
            }
            segment_start = frame((range.start * sample_rate).floor());
        }
        previous_end = previous_end.max(range.end);
    }
    if final_frame > segment_start {
        source_ranges.push(segment_start..final_frame);
    }
    if source_ranges.is_empty() {
        return None;
    }
    let inserted_silent_frames = if source_ranges.len() > 1 {
        (REDUCED_PAUSE_DURATION * sample_rate).round() as u64
    } else {
        0
    };
    Some(AudioCaptureRewritePlan {
        source_ranges,
        inserted_silent_frames,
    })
}

/// Returns the spoken ranges, in seconds, found by windowed RMS energy.
pub fn detect_speech_ranges(samples: &[i16], sample_rate: u32) -> Vec<Range<f64>> {
    let window = ((ANALYSIS_WINDOW * f64::from(sample_rate)) as usize).max(1);
    let levels: Vec<f64> = samples
        .chunks(window)
        .map(|chunk| {
            let energy: f64 = chunk.iter().map(|&s| f64::from(s).powi(2)).sum();
            10.0 * (energy / chunk.len() as f64 / 32_768f64.powi(2)).log10()
        })
        .collect();
    if levels.is_empty() {
        return Vec::new();
    }
    let mut sorted = levels.clone();
    sorted.sort_by(f64::total_cmp);
    let noise_floor = sorted[(sorted.len() as f64 * NOISE_FLOOR_QUANTILE) as usize];
    let threshold =
        (noise_floor + NOISE_MARGIN_DB).clamp(MINIMUM_THRESHOLD_DBFS, MAXIMUM_THRESHOLD_DBFS);

    let merge_gap = (MERGE_GAP / ANALYSIS_WINDOW).round() as usize;
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (index, _) in levels.iter().enumerate().filter(|(_, l)| **l >= threshold) {
        match runs.last_mut() {
            Some(run) if index - run.end <= merge_gap => run.end = index + 1,
            _ => runs.push(index..index + 1),
        }
    }

    let rate = f64::from(sample_rate);
    runs.into_iter()
        .map(|run| {
            (run.start * window) as f64 / rate..(run.end * window).min(samples.len()) as f64 / rate
        })
        .filter(|range| range.end - range.start >= MINIMUM_SPEECH_DURATION)
        .collect()
}

/// Trims 16-bit mono WAV captures with the energy detector. `language` is ignored: the
/// detector needs no locale resource.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnergyAudioCaptureTrimmer;

#[async_trait]
impl AudioCaptureTrimming for EnergyAudioCaptureTrimmer {
    async fn process_capture(
        &self,
        audio_path: &Path,
        _language: Option<&str>,
        remove_edge_silence: bool,
        reduce_internal_pauses: bool,
    ) -> AudioCaptureTrimResult {
        // File I/O and the energy scan block for long captures: keep them off the async workers.
        let path = audio_path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            process(&path, remove_edge_silence, reduce_internal_pauses)
        })
        .await
        .unwrap_or_else(|_| AudioCaptureTrimResult::Unchanged(audio_path.to_path_buf()))
    }
}

fn process(
    audio_path: &Path,
    remove_edge_silence: bool,
    reduce_internal_pauses: bool,
) -> AudioCaptureTrimResult {
    let unchanged = || AudioCaptureTrimResult::Unchanged(audio_path.to_path_buf());
    let Ok(wav) = fs::read(audio_path)
        .map_err(drop)
        .and_then(|b| decode_wav(&b).map_err(drop))
    else {
        return unchanged();
    };
    let length = wav.samples.len() as u64;
    let speech = detect_speech_ranges(&wav.samples, wav.sample_rate);
    let Some(plan) = rewrite_plan(
        &speech,
        length,
        f64::from(wav.sample_rate),
        remove_edge_silence,
        reduce_internal_pauses,
    ) else {
        return AudioCaptureTrimResult::NoSpeechDetected;
    };
    if plan.is_identity(length) {
        return unchanged();
    }
    match write_processed_file(&wav.samples, wav.sample_rate, audio_path, &plan) {
        Some(path) => AudioCaptureTrimResult::Trimmed(path),
        None => unchanged(),
    }
}

fn write_processed_file(
    samples: &[i16],
    sample_rate: u32,
    source_path: &Path,
    plan: &AudioCaptureRewritePlan,
) -> Option<PathBuf> {
    let silence = vec![0; plan.inserted_silent_frames as usize];
    let mut output = Vec::new();
    for (index, range) in plan.source_ranges.iter().enumerate() {
        if index > 0 {
            output.extend_from_slice(&silence);
        }
        output.extend_from_slice(&samples[range.start as usize..range.end as usize]);
    }
    let trimmed_path = source_path.with_extension(format!("trimmed-{}.wav", Uuid::new_v4()));
    let written = fs::write(&trimmed_path, encode_wav(&output, sample_rate))
        .and_then(|()| fs::remove_file(source_path));
    if written.is_err() {
        let _ = fs::remove_file(&trimmed_path);
        return None;
    }
    Some(trimmed_path)
}

/// The energy detector has no downloadable resource, so it is always ready.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnergyAudioCaptureTrimmingResourceManager;

#[async_trait]
impl AudioCaptureTrimmingResourceManaging for EnergyAudioCaptureTrimmingResourceManager {
    async fn preparation_state(&self, _locale: &str) -> AudioCaptureTrimmingResourceState {
        AudioCaptureTrimmingResourceState::Ready
    }

    async fn download(&self, _locale: &str) -> Result<(), PortError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::SAMPLE_RATE;

    const RATE: usize = SAMPLE_RATE as usize;

    // Swift: AppleSpeechAudioCaptureTrimmerTests.swift::speechTrimmingKeepsTwoHundredMillisecondsOfPadding
    #[test]
    fn speech_trimming_keeps_two_hundred_milliseconds_of_padding() {
        let plan = rewrite_plan(&[1.0..2.0, 4.0..5.0], 96_000, 16_000.0, true, true).unwrap();
        assert_eq!(plan.source_ranges, vec![12_800..32_000, 64_000..83_200]);
        assert_eq!(plan.inserted_silent_frames, 8_000);
    }

    #[test]
    fn rewrite_plan_keeps_edges_and_pauses_when_disabled() {
        let ranges = [1.0..2.0, 4.0..5.0];
        let edges_only = rewrite_plan(&ranges, 96_000, 16_000.0, true, false).unwrap();
        assert_eq!(edges_only.source_ranges, vec![12_800..83_200]);
        let pauses_only = rewrite_plan(&ranges, 96_000, 16_000.0, false, true).unwrap();
        assert_eq!(pauses_only.source_ranges, vec![0..32_000, 64_000..96_000]);
        let short_pause = rewrite_plan(&[1.0..2.0, 3.0..4.0], 96_000, 16_000.0, true, true);
        assert_eq!(short_pause.unwrap().source_ranges, vec![12_800..67_200]);
        assert_eq!(rewrite_plan(&[], 96_000, 16_000.0, true, true), None);
        assert_eq!(rewrite_plan(&[1.0..2.0], 0, 16_000.0, true, true), None);
    }

    fn tone(seconds: f64, amplitude: f64) -> Vec<i16> {
        (0..(seconds * RATE as f64) as usize)
            .map(|i| (amplitude * (i as f64 * 0.1).sin()) as i16)
            .collect()
    }

    fn silence(seconds: f64) -> Vec<i16> {
        vec![0; (seconds * RATE as f64) as usize]
    }

    fn capture(samples: &[i16]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("entrevoix-audio-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capture.wav");
        fs::write(&path, encode_wav(samples, SAMPLE_RATE)).unwrap();
        path
    }

    async fn trim(samples: &[i16], edges: bool, pauses: bool) -> (PathBuf, AudioCaptureTrimResult) {
        let path = capture(samples);
        let result = EnergyAudioCaptureTrimmer
            .process_capture(&path, Some("fr"), edges, pauses)
            .await;
        (path, result)
    }

    fn trimmed_samples(result: &AudioCaptureTrimResult) -> Vec<i16> {
        let AudioCaptureTrimResult::Trimmed(path) = result else {
            panic!("expected a trimmed capture, got {result:?}");
        };
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("capture.trimmed-")
        );
        decode_wav(&fs::read(path).unwrap()).unwrap().samples
    }

    #[tokio::test]
    async fn silence_is_no_speech() {
        let (path, result) = trim(&silence(2.0), true, true).await;
        assert_eq!(result, AudioCaptureTrimResult::NoSpeechDetected);
        assert!(path.exists());
    }

    #[tokio::test]
    async fn low_noise_is_no_speech() {
        let noise: Vec<i16> = (0..RATE * 2).map(|i| [8, -8, 3, -5][i % 4]).collect();
        let (_, result) = trim(&noise, true, false).await;
        assert_eq!(result, AudioCaptureTrimResult::NoSpeechDetected);
    }

    #[tokio::test]
    async fn empty_capture_is_no_speech() {
        let (_, result) = trim(&[], true, true).await;
        assert_eq!(result, AudioCaptureTrimResult::NoSpeechDetected);
    }

    #[tokio::test]
    async fn unreadable_capture_is_unchanged() {
        let dir = std::env::temp_dir().join(format!("entrevoix-audio-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("capture.wav");
        fs::write(&path, b"not a wav").unwrap();
        let result = EnergyAudioCaptureTrimmer
            .process_capture(&path, None, true, true)
            .await;
        assert_eq!(result, AudioCaptureTrimResult::Unchanged(path.clone()));
        assert_eq!(fs::read(&path).unwrap(), b"not a wav");
    }

    #[tokio::test]
    async fn processing_runs_off_the_async_worker() {
        let path = capture(&[silence(1.0), tone(1.0, 8_000.0), silence(1.0)].concat());
        let trimmer = EnergyAudioCaptureTrimmer;
        let mut future = std::pin::pin!(trimmer.process_capture(&path, None, true, true));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        // Run inline, the whole trim finished on the first poll.
        assert!(future.as_mut().poll(&mut context).is_pending());
        trimmed_samples(&future.await);
    }

    #[tokio::test]
    async fn tone_burst_keeps_padding_and_replaces_source() {
        let samples = [silence(1.0), tone(1.0, 8_000.0), silence(1.0)].concat();
        let (path, result) = trim(&samples, true, true).await;
        let trimmed = trimmed_samples(&result);
        assert_eq!(trimmed.len(), (1.4 * RATE as f64) as usize);
        assert_eq!(
            trimmed,
            samples[(0.8 * RATE as f64) as usize..(2.2 * RATE as f64) as usize]
        );
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn long_internal_pause_is_reduced_to_half_a_second() {
        let samples = [
            silence(1.0),
            tone(1.0, 8_000.0),
            silence(3.0),
            tone(1.0, 8_000.0),
            silence(1.0),
        ]
        .concat();
        let (_, result) = trim(&samples, true, true).await;
        let trimmed = trimmed_samples(&result);
        // 0.2 s + 1 s speech, 0.5 s silence, 1 s speech + 0.2 s.
        assert_eq!(trimmed.len(), (2.9 * RATE as f64) as usize);
        let gap = &trimmed[(1.2 * RATE as f64) as usize..(1.7 * RATE as f64) as usize];
        assert!(gap.iter().all(|&s| s == 0));

        let (_, kept) = trim(&samples, true, false).await;
        assert_eq!(trimmed_samples(&kept).len(), (5.4 * RATE as f64) as usize);
    }

    #[tokio::test]
    async fn pauses_are_reduced_without_removing_edges() {
        let samples = [
            silence(1.0),
            tone(1.0, 8_000.0),
            silence(3.0),
            tone(1.0, 8_000.0),
            silence(1.0),
        ]
        .concat();
        let (_, result) = trim(&samples, false, true).await;
        assert_eq!(trimmed_samples(&result).len(), (4.5 * RATE as f64) as usize);
    }

    #[tokio::test]
    async fn clipped_burst_is_speech() {
        let clipped: Vec<i16> = (0..RATE / 2)
            .map(|i| if i % 40 < 20 { i16::MAX } else { i16::MIN })
            .collect();
        let samples = [silence(1.0), clipped, silence(1.0)].concat();
        let (_, result) = trim(&samples, true, false).await;
        assert_eq!(trimmed_samples(&result).len(), (0.9 * RATE as f64) as usize);
    }

    #[tokio::test]
    async fn short_click_is_not_speech() {
        let samples = [silence(1.0), tone(0.04, 20_000.0), silence(1.0)].concat();
        let (_, result) = trim(&samples, true, true).await;
        assert_eq!(result, AudioCaptureTrimResult::NoSpeechDetected);
    }

    #[tokio::test]
    async fn speech_throughout_is_unchanged() {
        let (path, result) = trim(&tone(2.0, 8_000.0), true, true).await;
        assert_eq!(result, AudioCaptureTrimResult::Unchanged(path.clone()));
        assert!(path.exists());
    }

    #[tokio::test]
    async fn resource_is_always_ready() {
        let manager = EnergyAudioCaptureTrimmingResourceManager;
        assert_eq!(
            manager.preparation_state("fr-FR").await,
            AudioCaptureTrimmingResourceState::Ready
        );
        assert!(manager.download("fr-FR").await.is_ok());
    }
}
