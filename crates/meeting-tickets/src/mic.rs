//! Live microphone capture powered by `cpal`, conditioned via `voice-capture`.
//!
//! Runs the `cpal::Stream` on a dedicated capture thread so `MicRecorder` remains `Send`
//! across macOS CoreAudio and other platforms where `cpal::Stream` is `!Send`.

use crate::audio::{condition_pcm_for_whisper, ConditionedAudio};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Handle to an active microphone recording session.
pub struct MicRecorder {
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: usize,
    stop_tx: mpsc::Sender<()>,
    samples_rx: mpsc::Receiver<Vec<f32>>,
    worker: Option<JoinHandle<()>>,
}

impl MicRecorder {
    /// Starts capturing audio from the system default input device.
    pub fn start() -> Result<Self, String> {
        let (init_tx, init_rx) = mpsc::channel::<Result<(String, u32, usize), String>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (samples_tx, samples_rx) = mpsc::channel::<Vec<f32>>();

        let worker = std::thread::spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_input_device() else {
                let _ = init_tx.send(Err("no default input microphone device found".to_string()));
                return;
            };

            let device_name = device
                .name()
                .unwrap_or_else(|_| "Default Microphone".to_string());
            let config = match device.default_input_config() {
                Ok(cfg) => cfg,
                Err(err) => {
                    let _ = init_tx.send(Err(format!("failed to read input audio config: {err}")));
                    return;
                }
            };

            let sample_rate = config.sample_rate().0;
            let channels = config.channels() as usize;
            let sample_format = config.sample_format();
            let buffer = Arc::new(Mutex::new(Vec::<f32>::new()));

            let err_fn = |err| {
                eprintln!("microphone stream error: {err}");
            };

            let stream_res = match sample_format {
                SampleFormat::F32 => {
                    let buf = Arc::clone(&buffer);
                    device.build_input_stream(
                        &config.into(),
                        move |data: &[f32], _| {
                            if let Ok(mut guard) = buf.lock() {
                                guard.extend_from_slice(data);
                            }
                        },
                        err_fn,
                        None,
                    )
                }
                SampleFormat::I16 => {
                    let buf = Arc::clone(&buffer);
                    device.build_input_stream(
                        &config.into(),
                        move |data: &[i16], _| {
                            if let Ok(mut guard) = buf.lock() {
                                guard.extend(data.iter().map(|&s| s as f32 / i16::MAX as f32));
                            }
                        },
                        err_fn,
                        None,
                    )
                }
                SampleFormat::U16 => {
                    let buf = Arc::clone(&buffer);
                    device.build_input_stream(
                        &config.into(),
                        move |data: &[u16], _| {
                            if let Ok(mut guard) = buf.lock() {
                                guard.extend(
                                    data.iter()
                                        .map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0),
                                );
                            }
                        },
                        err_fn,
                        None,
                    )
                }
                other => {
                    let _ = init_tx.send(Err(format!("unsupported mic sample format: {other:?}")));
                    return;
                }
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(err) => {
                    let _ = init_tx.send(Err(format!("failed to open microphone stream: {err}")));
                    return;
                }
            };

            if let Err(err) = stream.play() {
                let _ = init_tx.send(Err(format!("failed to start microphone capture: {err}")));
                return;
            }

            let _ = init_tx.send(Ok((device_name, sample_rate, channels)));

            // Block until the caller signals stop (or drops the sender).
            let _ = stop_rx.recv();
            drop(stream);

            let captured = buffer.lock().map(|g| g.clone()).unwrap_or_default();
            let _ = samples_tx.send(captured);
        });

        match init_rx.recv() {
            Ok(Ok((device_name, sample_rate, channels))) => Ok(Self {
                device_name,
                sample_rate,
                channels,
                stop_tx,
                samples_rx,
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err("microphone capture thread exited unexpectedly".to_string())
            }
        }
    }

    /// Stops recording and conditions captured audio into 16 kHz mono WAV via `voice-capture`.
    pub fn stop_and_condition(mut self) -> ConditionedAudio {
        let _ = self.stop_tx.send(());
        let samples = self.samples_rx.recv().unwrap_or_default();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        condition_pcm_for_whisper(&samples, self.channels, self.sample_rate)
    }
}

/// Convenience helper for CLI `--listen <seconds>` capture.
pub fn record_for_duration(duration: Duration) -> Result<ConditionedAudio, String> {
    let recorder = MicRecorder::start()?;
    eprintln!(
        "Listening on '{}' ({} Hz, {} ch) for {:.1}s...",
        recorder.device_name,
        recorder.sample_rate,
        recorder.channels,
        duration.as_secs_f32()
    );
    std::thread::sleep(duration);
    Ok(recorder.stop_and_condition())
}
