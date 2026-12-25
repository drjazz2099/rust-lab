//! Portable WAV decoding and 16 kHz mono conditioning built on `voice-capture`.

use std::path::Path;
use voice_capture::{AudioBuffer, WHISPER_SAMPLE_RATE};

/// Metadata about a conditioned audio clip ready for speech-to-text.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionedAudio {
    pub raw_duration_secs: f32,
    pub conditioned_duration_secs: f32,
    pub sample_rate: u32,
    pub rms: f32,
    pub wav_bytes: Vec<u8>,
}

/// Conditions raw interleaved float PCM into a 16 kHz mono 16-bit PCM WAV buffer.
///
/// Uses `voice-capture` for stereo downmix, linear resampling, silence trimming,
/// and standard RIFF WAV encoding.
pub fn condition_pcm_for_whisper(
    interleaved: &[f32],
    channels: usize,
    sample_rate: u32,
) -> ConditionedAudio {
    let mono = AudioBuffer::downmix_to_mono(interleaved, channels.max(1), sample_rate);
    let raw_duration_secs = mono.duration_seconds();
    let resampled = mono.resample_linear(WHISPER_SAMPLE_RATE);

    // 50 ms analysis window for leading/trailing silence trimming.
    let window = (WHISPER_SAMPLE_RATE as usize / 20).max(1);
    let trimmed = resampled.trim_silence(window, 0.012);
    let final_buf = if trimmed.samples.is_empty() {
        resampled
    } else {
        trimmed
    };

    let conditioned_duration_secs = final_buf.duration_seconds();
    let rms = final_buf.rms();
    let wav_bytes = final_buf.encode_wav_i16();

    ConditionedAudio {
        raw_duration_secs,
        conditioned_duration_secs,
        sample_rate: final_buf.sample_rate,
        rms,
        wav_bytes,
    }
}

/// Loads a WAV file from disk (16-bit PCM or 32-bit IEEE float) and conditions it
/// to 16 kHz mono 16-bit PCM WAV bytes.
pub fn load_and_condition_wav(path: &Path) -> Result<ConditionedAudio, String> {
    let bytes = std::fs::read(path)
        .map_err(|err| format!("failed to read WAV file '{}': {err}", path.display()))?;
    let (samples, channels, sample_rate) = decode_wav(&bytes)?;
    Ok(condition_pcm_for_whisper(&samples, channels, sample_rate))
}

/// Decodes a RIFF/WAVE payload containing uncompressed 16-bit PCM (`format = 1`)
/// or 32-bit IEEE float (`format = 3`) samples into interleaved `f32` samples.
pub fn decode_wav(bytes: &[u8]) -> Result<(Vec<f32>, usize, u32), String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("input is not a valid RIFF/WAVE file".to_string());
    }

    let mut offset = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes(
            bytes[offset + 4..offset + 8]
                .try_into()
                .map_err(|_| "corrupt WAV chunk size".to_string())?,
        ) as usize;
        offset += 8;

        let chunk_end = offset
            .checked_add(chunk_size)
            .ok_or_else(|| "WAV chunk size overflow".to_string())?;
        if chunk_end > bytes.len() {
            return Err("truncated WAV chunk payload".to_string());
        }

        let payload = &bytes[offset..chunk_end];
        if chunk_id == b"fmt " && payload.len() >= 16 {
            audio_format = Some(u16::from_le_bytes([payload[0], payload[1]]));
            channels = Some(u16::from_le_bytes([payload[2], payload[3]]));
            sample_rate = Some(u32::from_le_bytes([
                payload[4], payload[5], payload[6], payload[7],
            ]));
            bits_per_sample = Some(u16::from_le_bytes([payload[14], payload[15]]));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        // RIFF chunks are word-aligned (padded to even byte boundaries).
        offset = chunk_end + (chunk_size % 2);
    }

    let fmt = audio_format.ok_or_else(|| "WAV missing fmt chunk".to_string())?;
    let ch = channels.ok_or_else(|| "WAV missing channel count".to_string())? as usize;
    let sr = sample_rate.ok_or_else(|| "WAV missing sample rate".to_string())?;
    let bps = bits_per_sample.ok_or_else(|| "WAV missing bits per sample".to_string())?;
    let data = data_slice.ok_or_else(|| "WAV missing data chunk".to_string())?;

    if ch == 0 || sr == 0 {
        return Err("WAV has zero channels or zero sample rate".to_string());
    }

    let samples = match (fmt, bps) {
        (1, 16) => data
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / i16::MAX as f32)
            .collect(),
        (3, 32) => data
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
        _ => {
            return Err(format!(
                "unsupported WAV format (audio_format={fmt}, bits_per_sample={bps}); expected 16-bit PCM or 32-bit float"
            ))
        }
    };

    Ok((samples, ch, sr))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_wav_through_voice_capture_conditioning() {
        // Generate 0.4s of 48 kHz stereo tone flanked by 0.1s silence.
        let mut stereo = vec![0.0f32; 4_800 * 2];
        for i in 0..19_200 {
            let v = (i as f32 * 0.04).sin() * 0.5;
            stereo.push(v);
            stereo.push(v);
        }
        stereo.extend(vec![0.0f32; 4_800 * 2]);

        let conditioned = condition_pcm_for_whisper(&stereo, 2, 48_000);
        assert_eq!(conditioned.sample_rate, WHISPER_SAMPLE_RATE);
        assert!(conditioned.conditioned_duration_secs < conditioned.raw_duration_secs);
        assert!(conditioned.rms > 0.2);

        let (decoded, ch, sr) = decode_wav(&conditioned.wav_bytes).expect("decode generated wav");
        assert_eq!(ch, 1);
        assert_eq!(sr, WHISPER_SAMPLE_RATE);
        assert!(!decoded.is_empty());
    }
}
