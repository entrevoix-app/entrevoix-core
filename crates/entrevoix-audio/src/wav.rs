//! The capture format of the macOS recorder: RIFF/WAVE, 16-bit signed PCM, mono, 16 kHz.

/// Sample rate of every capture written by the recorder.
pub const SAMPLE_RATE: u32 = 16_000;

const PCM_FORMAT_TAG: u16 = 1;
const EXTENSIBLE_FORMAT_TAG: u16 = 0xFFFE;
const BITS_PER_SAMPLE: u16 = 16;
const HEADER_LEN: usize = 44;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WavError {
    #[error("The data is not a RIFF/WAVE file.")]
    NotWave,
    #[error("The WAV file has no fmt or data chunk.")]
    MissingChunk,
    #[error("Only 16-bit mono PCM WAV files are supported.")]
    UnsupportedFormat,
}

/// Decoded mono 16-bit PCM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wav {
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

/// Encodes mono 16-bit PCM with a canonical 44-byte header.
pub fn encode_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).expect("WAV data exceeds 4 GiB");
    let mut out = Vec::with_capacity(HEADER_LEN + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&PCM_FORMAT_TAG.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// Converts Float32 samples to Int16 (scale by 32768, saturate). Resampling and downmixing
/// to 16 kHz mono stay with the native capture layer.
pub fn pcm16_from_f32(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16)
        .collect()
}

/// Decodes a 16-bit mono PCM WAV file. Unknown chunks (Core Audio's `FLLR`, `LIST`) are skipped.
pub fn decode_wav(bytes: &[u8]) -> Result<Wav, WavError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotWave);
    }
    let mut sample_rate = None;
    let mut position = 12;
    while position + 8 <= bytes.len() {
        let id = &bytes[position..position + 4];
        let size =
            u32::from_le_bytes(bytes[position + 4..position + 8].try_into().unwrap()) as usize;
        let body_start = position + 8;
        let body = &bytes[body_start..body_start.saturating_add(size).min(bytes.len())];
        match id {
            b"fmt " => {
                if body.len() < 16 {
                    return Err(WavError::UnsupportedFormat);
                }
                let tag = u16::from_le_bytes([body[0], body[1]]);
                let channels = u16::from_le_bytes([body[2], body[3]]);
                let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
                let bits = u16::from_le_bytes([body[14], body[15]]);
                if !matches!(tag, PCM_FORMAT_TAG | EXTENSIBLE_FORMAT_TAG)
                    || channels != 1
                    || bits != BITS_PER_SAMPLE
                    || rate == 0
                {
                    return Err(WavError::UnsupportedFormat);
                }
                sample_rate = Some(rate);
            }
            b"data" => {
                let sample_rate = sample_rate.ok_or(WavError::MissingChunk)?;
                let samples = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| i16::from_le_bytes(*pair))
                    .collect();
                return Ok(Wav {
                    sample_rate,
                    samples,
                });
            }
            _ => {}
        }
        // RIFF chunks are word-aligned: odd sizes carry one padding byte.
        position = body_start.saturating_add(size).saturating_add(size & 1);
    }
    Err(WavError::MissingChunk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_matches_recorder_format() {
        let bytes = encode_wav(&[1, -2], SAMPLE_RATE);
        let mut expected = Vec::new();
        expected.extend_from_slice(b"RIFF");
        expected.extend_from_slice(&40u32.to_le_bytes());
        expected.extend_from_slice(b"WAVEfmt ");
        expected.extend_from_slice(&[16, 0, 0, 0, 1, 0, 1, 0]);
        expected.extend_from_slice(&16_000u32.to_le_bytes());
        expected.extend_from_slice(&32_000u32.to_le_bytes());
        expected.extend_from_slice(&[2, 0, 16, 0]);
        expected.extend_from_slice(b"data");
        expected.extend_from_slice(&4u32.to_le_bytes());
        expected.extend_from_slice(&[1, 0, 0xFE, 0xFF]);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn round_trip_preserves_samples() {
        let samples: Vec<i16> = vec![0, 1, -1, i16::MAX, i16::MIN, 1234];
        let wav = decode_wav(&encode_wav(&samples, SAMPLE_RATE)).unwrap();
        assert_eq!(wav.sample_rate, SAMPLE_RATE);
        assert_eq!(wav.samples, samples);
        assert_eq!(
            decode_wav(&encode_wav(&[], SAMPLE_RATE)).unwrap().samples,
            Vec::<i16>::new()
        );
    }

    #[test]
    fn decoding_skips_core_audio_filler_and_odd_chunks() {
        let encoded = encode_wav(&[7, -7], SAMPLE_RATE);
        let mut bytes = encoded[..36].to_vec();
        bytes.extend_from_slice(b"LIST");
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&[1, 2, 3, 0]);
        bytes.extend_from_slice(b"FLLR");
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&encoded[36..]);
        assert_eq!(decode_wav(&bytes).unwrap().samples, vec![7, -7]);
    }

    #[test]
    fn decoding_rejects_other_formats() {
        assert_eq!(decode_wav(b"not a wav file"), Err(WavError::NotWave));
        let mut stereo = encode_wav(&[0, 0], SAMPLE_RATE);
        stereo[22] = 2;
        assert_eq!(decode_wav(&stereo), Err(WavError::UnsupportedFormat));
        assert_eq!(
            decode_wav(&encode_wav(&[0], SAMPLE_RATE)[..36]),
            Err(WavError::MissingChunk)
        );
    }

    #[test]
    fn float_conversion_clips_out_of_range_samples() {
        assert_eq!(
            pcm16_from_f32(&[0.0, 0.5, 1.0, -1.0, 2.0, -3.0]),
            vec![0, 16_384, 32_767, -32_768, 32_767, -32_768]
        );
    }
}
