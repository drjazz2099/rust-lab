//! Hardware-free 16kHz mono voice preprocessing inspired by local Whisper pipelines.
//!
//! Keeps the DSP and WAV framing pure `std` so tests run cleanly in headless CI without
//! a microphone, CoreAudio, or ML runtime dependencies.

/// Standard sample rate expected by Whisper-family speech models.
pub const WHISPER_SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Debug, PartialEq)]
pub struct AudioBuffer {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}

impl AudioBuffer {
    pub fn duration_seconds(&self) -> f32 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.samples.len() as f32 / self.sample_rate as f32
    }

    pub fn downmix_to_mono(interleaved: &[f32], channels: usize, sample_rate: u32) -> Self {
        if channels <= 1 {
            return Self {
                samples: interleaved.to_vec(),
                sample_rate,
            };
        }
        let samples = interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32)
            .collect();
        Self { samples, sample_rate }
    }

    pub fn resample_linear(&self, target_rate: u32) -> Self {
        if self.sample_rate == target_rate || self.samples.is_empty() || target_rate == 0 {
            return self.clone();
        }
        let ratio = self.sample_rate as f64 / target_rate as f64;
        let out_len = ((self.samples.len() as f64) / ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let src_pos = i as f64 * ratio;
            let idx = src_pos.floor() as usize;
            let frac = (src_pos - idx as f64) as f32;
            let a = self.samples[idx.min(self.samples.len() - 1)];
            let b = self.samples[(idx + 1).min(self.samples.len() - 1)];
            out.push(a + (b - a) * frac);
        }
        Self {
            samples: out,
            sample_rate: target_rate,
        }
    }

    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let energy: f32 = self.samples.iter().map(|s| s * s).sum();
        (energy / self.samples.len() as f32).sqrt()
    }

    /// Trims leading and trailing windows whose RMS falls below `threshold`.
    pub fn trim_silence(&self, window_len: usize, threshold: f32) -> Self {
        let win = window_len.max(1);
        if self.samples.is_empty() {
            return self.clone();
        }
        let active_window = |chunk: &[f32]| -> bool {
            let e: f32 = chunk.iter().map(|s| s * s).sum();
            (e / chunk.len() as f32).sqrt() >= threshold
        };

        let mut start = 0;
        while start < self.samples.len() {
            let end = (start + win).min(self.samples.len());
            if active_window(&self.samples[start..end]) {
                break;
            }
            start = end;
        }
        if start >= self.samples.len() {
            return Self {
                samples: Vec::new(),
                sample_rate: self.sample_rate,
            };
        }

        let mut end = self.samples.len();
        while end > start {
            let ws = end.saturating_sub(win).max(start);
            if active_window(&self.samples[ws..end]) {
                break;
            }
            end = ws;
        }

        Self {
            samples: self.samples[start..end].to_vec(),
            sample_rate: self.sample_rate,
        }
    }

    /// Encodes mono 16-bit PCM WAV bytes with a standard 44-byte RIFF header.
    pub fn encode_wav_i16(&self) -> Vec<u8> {
        let data_bytes = (self.samples.len() * 2) as u32;
        let riff_size = 36 + data_bytes;
        let byte_rate = self.sample_rate * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);

        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&self.sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes()); // block align
        out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());

        for &s in &self.samples {
            let clamped = s.clamp(-1.0, 1.0);
            let pcm = (clamped * i16::MAX as f32).round() as i16;
            out.extend_from_slice(&pcm.to_le_bytes());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_and_resamples_to_whisper_rate() {
        let stereo = vec![1.0, 0.0, 0.5, 0.5, 0.0, 1.0, -0.5, -0.5];
        let mono = AudioBuffer::downmix_to_mono(&stereo, 2, 48_000);
        assert_eq!(mono.samples, vec![0.5, 0.5, 0.5, -0.5]);

        let tone: Vec<f32> = (0..480).map(|i| (i as f32 * 0.05).sin()).collect();
        let src = AudioBuffer {
            samples: tone,
            sample_rate: 48_000,
        };
        let resampled = src.resample_linear(WHISPER_SAMPLE_RATE);
        assert_eq!(resampled.sample_rate, 16_000);
        assert_eq!(resampled.samples.len(), 160);
    }

    #[test]
    fn trims_leading_and_trailing_silence() {
        let mut samples = vec![0.0; 10];
        samples.extend(vec![0.6; 10]);
        samples.extend(vec![0.0; 10]);
        let buf = AudioBuffer {
            samples,
            sample_rate: 100,
        };
        let trimmed = buf.trim_silence(5, 0.1);
        assert_eq!(trimmed.samples.len(), 10);
        assert!(trimmed.rms() > 0.5);
    }

    #[test]
    fn writes_valid_riff_wav_header() {
        let buf = AudioBuffer {
            samples: vec![0.0, 0.5, -0.5, 1.0],
            sample_rate: WHISPER_SAMPLE_RATE,
        };
        let wav = buf.encode_wav_i16();
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + 8);
    }
}
