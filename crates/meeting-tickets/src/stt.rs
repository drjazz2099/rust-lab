//! Pluggable speech-to-text (STT) backends for 16 kHz mono WAV audio.
//!
//! Priority order:
//! 1. Custom CLI command via `MEETING_STT_CMD` (receives WAV path as the final argument and prints text to stdout).
//! 2. Local `whisper.cpp` CLI (`MEETING_WHISPER_BIN` or `whisper-cli` / `whisper-cpp` on `PATH`) + `WHISPER_MODEL`.
//! 3. On macOS: Apple's native `Speech.framework` (`SFSpeechRecognizer`, on-device by default with zero API keys).
//! 4. OpenAI-compatible Whisper HTTP endpoint (`OPENAI_API_KEY` + optional `WHISPER_API_URL`) via `curl`.

use crate::apple_speech;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SttStatus {
    pub configured: bool,
    pub backend: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TranscriptionResult {
    pub backend: String,
    pub text: String,
}

/// Resolves the effective STT locale from explicit argument, `MEETING_STT_LANG`, or default `en-GB`.
pub fn resolve_locale(explicit: Option<&str>) -> String {
    if let Some(loc) = explicit {
        let trimmed = loc.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
            return trimmed.to_string();
        }
    }
    if let Ok(env_loc) = std::env::var("MEETING_STT_LANG") {
        let trimmed = env_loc.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
            return trimmed.to_string();
        }
    }
    "en-GB".to_string()
}

/// Inspects the local environment to report which STT backend will be used.
pub fn detect_stt_status() -> SttStatus {
    detect_stt_status_for_locale(None)
}

/// Inspects the local environment for a specific preferred locale.
pub fn detect_stt_status_for_locale(locale: Option<&str>) -> SttStatus {
    if let Ok(cmd) = std::env::var("MEETING_STT_CMD") {
        let trimmed = cmd.trim();
        if !trimmed.is_empty() {
            return SttStatus {
                configured: true,
                backend: "custom-cmd".to_string(),
                detail: format!("Custom STT command configured via MEETING_STT_CMD ({trimmed})"),
            };
        }
    }

    if let Some((bin, model)) = find_local_whisper() {
        return SttStatus {
            configured: true,
            backend: "whisper-local".to_string(),
            detail: format!("Local {} using model {}", bin.display(), model.display()),
        };
    }

    let resolved_locale = resolve_locale(locale);
    if let Some(apple) = apple_speech::probe_status(&resolved_locale) {
        if apple.available {
            return SttStatus {
                configured: true,
                backend: if apple.on_device {
                    format!("Apple Speech ({}, on-device)", apple.locale)
                } else {
                    format!("Apple Speech ({})", apple.locale)
                },
                detail: format!(
                    "{} ready for locale '{}' (auth: {}, on-device: {})",
                    apple.backend, apple.locale, apple.auth, apple.on_device
                ),
            };
        }
    }

    if std::env::var("OPENAI_API_KEY")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
    {
        let endpoint = std::env::var("WHISPER_API_URL")
            .unwrap_or_else(|_| "https://api.openai.com/v1/audio/transcriptions".to_string());
        return SttStatus {
            configured: true,
            backend: "whisper-api".to_string(),
            detail: format!("Remote Whisper endpoint ({endpoint})"),
        };
    }

    SttStatus {
        configured: false,
        backend: "none".to_string(),
        detail: "No STT backend configured. On macOS Apple Speech.framework works out of the box; elsewhere set WHISPER_MODEL (with whisper-cli), MEETING_STT_CMD, or OPENAI_API_KEY.".to_string(),
    }
}

/// Transcribes a conditioned 16 kHz mono WAV file using the first available backend.
pub fn transcribe_wav_file(wav_path: &Path) -> Result<TranscriptionResult, String> {
    transcribe_wav_file_with_locale(wav_path, None)
}

/// Transcribes a conditioned 16 kHz mono WAV file with an optional preferred locale (e.g. `en-GB`, `en-US`, `de-CH`).
pub fn transcribe_wav_file_with_locale(
    wav_path: &Path,
    locale: Option<&str>,
) -> Result<TranscriptionResult, String> {
    if !wav_path.exists() {
        return Err(format!("WAV file does not exist: {}", wav_path.display()));
    }

    if let Ok(cmd) = std::env::var("MEETING_STT_CMD") {
        let trimmed = cmd.trim();
        if !trimmed.is_empty() {
            return run_custom_stt_command(trimmed, wav_path);
        }
    }

    if let Some((bin, model)) = find_local_whisper() {
        return run_local_whisper(&bin, &model, wav_path, locale);
    }

    #[cfg(target_os = "macos")]
    {
        let resolved_locale = resolve_locale(locale);
        let on_device_only = std::env::var("MEETING_STT_ON_DEVICE_ONLY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let res = apple_speech::transcribe_wav(wav_path, &resolved_locale, on_device_only)?;
        Ok(TranscriptionResult {
            backend: res.backend,
            text: res.text,
        })
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = locale;
        if let Ok(api_key) = std::env::var("OPENAI_API_KEY") {
            let key = api_key.trim();
            if !key.is_empty() {
                return run_whisper_http_api(key, wav_path);
            }
        }

        Err(
            "no STT backend configured. Install whisper.cpp and export WHISPER_MODEL=/path/to/ggml-base.bin, or export MEETING_STT_CMD / OPENAI_API_KEY."
                .to_string(),
        )
    }
}

fn find_local_whisper() -> Option<(PathBuf, PathBuf)> {
    let model = std::env::var("WHISPER_MODEL").ok()?;
    let model_path = PathBuf::from(model.trim());
    if !model_path.exists() {
        return None;
    }

    let candidates: Vec<String> = match std::env::var("MEETING_WHISPER_BIN") {
        Ok(bin) if !bin.trim().is_empty() => vec![bin.trim().to_string()],
        _ => vec!["whisper-cli".to_string(), "whisper-cpp".to_string()],
    };

    for candidate in candidates {
        if let Some(found) = which_in_path(&candidate) {
            return Some((found, model_path));
        }
    }
    None
}

fn which_in_path(binary: &str) -> Option<PathBuf> {
    let direct = PathBuf::from(binary);
    if direct.components().count() > 1 && direct.exists() {
        return Some(direct);
    }
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let full = dir.join(binary);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

fn run_custom_stt_command(cmd: &str, wav_path: &Path) -> Result<TranscriptionResult, String> {
    let parts: Vec<&str> = cmd.split_whitespace().collect();
    let (program, args) = parts
        .split_first()
        .ok_or_else(|| "MEETING_STT_CMD is empty".to_string())?;

    let output = Command::new(program)
        .args(args)
        .arg(wav_path)
        .output()
        .map_err(|err| format!("failed to invoke MEETING_STT_CMD '{program}': {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("MEETING_STT_CMD failed: {}", stderr.trim()));
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err("MEETING_STT_CMD succeeded but returned an empty transcript".to_string());
    }

    Ok(TranscriptionResult {
        backend: "custom-cmd".to_string(),
        text,
    })
}

fn run_local_whisper(
    bin: &Path,
    model: &Path,
    wav_path: &Path,
    locale: Option<&str>,
) -> Result<TranscriptionResult, String> {
    let language = locale
        .map(|l| l.split(['-', '_']).next().unwrap_or("auto").to_string())
        .or_else(|| std::env::var("MEETING_STT_LANG").ok())
        .unwrap_or_else(|| "auto".to_string());
    let output = Command::new(bin)
        .arg("-m")
        .arg(model)
        .arg("-f")
        .arg(wav_path)
        .arg("-l")
        .arg(language)
        .arg("--no-timestamps")
        .output()
        .map_err(|err| format!("failed to run {}: {err}", bin.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("whisper-cli failed: {}", stderr.trim()));
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err("whisper-cli returned an empty transcript".to_string());
    }

    Ok(TranscriptionResult {
        backend: "whisper-local".to_string(),
        text,
    })
}

#[cfg(not(target_os = "macos"))]
fn run_whisper_http_api(api_key: &str, wav_path: &Path) -> Result<TranscriptionResult, String> {
    let endpoint = std::env::var("WHISPER_API_URL")
        .unwrap_or_else(|_| "https://api.openai.com/v1/audio/transcriptions".to_string());
    let model = std::env::var("WHISPER_API_MODEL").unwrap_or_else(|_| "whisper-1".to_string());
    let file_arg = format!("file=@{}", wav_path.display());
    let auth_header = format!("Authorization: Bearer {api_key}");

    let output = Command::new("curl")
        .arg("-sS")
        .arg("--fail-with-body")
        .arg("-X")
        .arg("POST")
        .arg(&endpoint)
        .arg("-H")
        .arg(auth_header)
        .arg("-F")
        .arg(file_arg)
        .arg("-F")
        .arg(format!("model={model}"))
        .output()
        .map_err(|err| format!("failed to execute curl for Whisper API: {err}"))?;

    if !output.status.success() {
        let body = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Whisper API request failed: {} {}",
            stderr.trim(),
            body.trim()
        ));
    }

    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("invalid JSON from Whisper API: {err}"))?;
    let text = parsed
        .get("text")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    if text.is_empty() {
        return Err("Whisper API response did not contain non-empty 'text'".to_string());
    }

    Ok(TranscriptionResult {
        backend: "whisper-api".to_string(),
        text,
    })
}
