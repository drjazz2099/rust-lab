use voice_capture::{AudioBuffer, WHISPER_SAMPLE_RATE};

fn main() {
    // Synthesize 0.5s stereo signal with leading/trailing silence at 48kHz.
    let mut stereo = vec![0.0; 4_800];
    for i in 0..12_000 {
        let s = (i as f32 * 0.08).sin() * 0.4;
        stereo.push(s);
        stereo.push(s * 0.8);
    }
    stereo.extend(vec![0.0; 4_800]);

    let mono = AudioBuffer::downmix_to_mono(&stereo, 2, 48_000);
    let resampled = mono.resample_linear(WHISPER_SAMPLE_RATE);
    let trimmed = resampled.trim_silence(320, 0.05);
    let wav = trimmed.encode_wav_i16();

    println!(
        "Input: {:.2}s @ 48kHz stereo -> Output: {:.2}s @ 16kHz mono ({} WAV bytes)",
        mono.duration_seconds(),
        trimmed.duration_seconds(),
        wav.len()
    );
}
