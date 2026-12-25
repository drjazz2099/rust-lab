//! Safe Rust wrapper around the macOS `Speech.framework` (`SFSpeechRecognizer`) C-ABI bridge.
//!
//! Compiles to a clean no-op stub on non-macOS targets so portable Linux CI stays zero-dep.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppleSpeechStatus {
    pub available: bool,
    pub on_device: bool,
    pub locale: String,
    pub auth: String,
    pub backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppleSpeechTranscript {
    pub text: String,
    pub locale: String,
    pub on_device: bool,
    pub backend: String,
}

#[cfg(target_os = "macos")]
mod ffi {
    use std::ffi::{CStr, CString};
    use std::os::raw::{c_char, c_int};

    extern "C" {
        fn apple_speech_status(locale_utf8: *const c_char) -> *mut c_char;
        fn apple_speech_transcribe_wav(
            wav_path_utf8: *const c_char,
            locale_utf8: *const c_char,
            on_device_only: c_int,
        ) -> *mut c_char;
        fn apple_speech_free_string(ptr: *mut c_char);
    }

    pub fn probe_status_json(locale: &str) -> Result<String, String> {
        let c_loc = CString::new(locale).map_err(|_| "locale contains NUL byte".to_string())?;
        let ptr = unsafe { apple_speech_status(c_loc.as_ptr()) };
        if ptr.is_null() {
            return Err("apple_speech_status returned NULL".to_string());
        }
        let out = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { apple_speech_free_string(ptr) };
        Ok(out)
    }

    pub fn transcribe_wav_json(
        wav_path: &str,
        locale: &str,
        on_device_only: bool,
    ) -> Result<String, String> {
        let c_path =
            CString::new(wav_path).map_err(|_| "WAV path contains NUL byte".to_string())?;
        let c_loc = CString::new(locale).map_err(|_| "locale contains NUL byte".to_string())?;
        let ptr = unsafe {
            apple_speech_transcribe_wav(
                c_path.as_ptr(),
                c_loc.as_ptr(),
                c_int::from(on_device_only),
            )
        };
        if ptr.is_null() {
            return Err("apple_speech_transcribe_wav returned NULL".to_string());
        }
        let out = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { apple_speech_free_string(ptr) };
        Ok(out)
    }
}

/// Checks Apple `Speech.framework` availability and on-device support for `locale`.
pub fn probe_status(locale: &str) -> Option<AppleSpeechStatus> {
    #[cfg(target_os = "macos")]
    {
        let raw = ffi::probe_status_json(locale).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return None;
        }
        Some(AppleSpeechStatus {
            available: val
                .get("available")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            on_device: val
                .get("on_device")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            locale: val
                .get("locale")
                .and_then(|v| v.as_str())
                .unwrap_or(locale)
                .to_string(),
            auth: val
                .get("auth")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string(),
            backend: val
                .get("backend")
                .and_then(|v| v.as_str())
                .unwrap_or("Apple Speech.framework")
                .to_string(),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = locale;
        None
    }
}

/// Transcribes a local WAV file via Apple's `Speech.framework` (`SFSpeechRecognizer`).
pub fn transcribe_wav(
    wav_path: &Path,
    locale: &str,
    on_device_only: bool,
) -> Result<AppleSpeechTranscript, String> {
    #[cfg(target_os = "macos")]
    {
        let path_str = wav_path
            .to_str()
            .ok_or_else(|| "WAV path is not valid UTF-8".to_string())?;
        let raw = ffi::transcribe_wav_json(path_str, locale, on_device_only)?;
        let val: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|err| format!("invalid JSON from Apple Speech bridge: {err}"))?;
        if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Apple Speech transcription failed");
            return Err(err.to_string());
        }
        Ok(AppleSpeechTranscript {
            text: val
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            locale: val
                .get("locale")
                .and_then(|v| v.as_str())
                .unwrap_or(locale)
                .to_string(),
            on_device: val
                .get("on_device")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            backend: val
                .get("backend")
                .and_then(|v| v.as_str())
                .unwrap_or("Apple Speech.framework")
                .to_string(),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (wav_path, locale, on_device_only);
        Err("Apple Speech.framework is only available on macOS.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "macos")]
    fn probes_apple_speech_without_panicking() {
        let status = probe_status("en-GB").expect("expected status on macOS");
        assert!(!status.backend.is_empty());
        assert!(!status.locale.is_empty());
    }
}
