//! Portable JSON IPC router shared by the desktop WebView shell and unit tests.

use crate::github::{self, CreatedIssue};
use crate::stt;
use crate::{extract_tickets, DraftTicket, DEMO_TRANSCRIPT};
use serde::Deserialize;
use serde_json::{json, Value};

#[cfg(feature = "live-mic")]
use crate::mic::MicRecorder;

#[derive(Default)]
pub struct IpcState {
    #[cfg(feature = "live-mic")]
    recorder: Option<MicRecorder>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum IpcCommand {
    Capabilities {
        #[serde(default)]
        locale: Option<String>,
    },
    LoadDemo,
    Extract {
        transcript: String,
    },
    RenderCommands {
        repo: String,
        tickets: Vec<DraftTicket>,
    },
    CreateIssues {
        repo: String,
        tickets: Vec<DraftTicket>,
    },
    MicStart,
    MicStop {
        #[serde(default)]
        locale: Option<String>,
    },
}

/// Processes a single JSON command string from the UI and returns a JSON response.
/// Preserves an optional top-level `id` field for async request/response correlation.
pub fn handle_ipc_message(raw: &str, state: &mut IpcState) -> Value {
    let raw_val: Value = match serde_json::from_str(raw) {
        Ok(val) => val,
        Err(err) => {
            return json!({
                "ok": false,
                "cmd": "error",
                "error": format!("invalid JSON payload: {err}")
            });
        }
    };
    let req_id = raw_val.get("id").cloned();

    let cmd: IpcCommand = match serde_json::from_value(raw_val) {
        Ok(parsed) => parsed,
        Err(err) => {
            let mut resp = json!({
                "ok": false,
                "cmd": "error",
                "error": format!("invalid IPC command: {err}")
            });
            attach_id(&mut resp, req_id);
            return resp;
        }
    };

    let mut resp = dispatch_command(cmd, state);
    attach_id(&mut resp, req_id);
    resp
}

fn attach_id(resp: &mut Value, req_id: Option<Value>) {
    if let (Some(id), Some(obj)) = (req_id, resp.as_object_mut()) {
        obj.insert("id".to_string(), id);
    }
}

fn dispatch_command(cmd: IpcCommand, state: &mut IpcState) -> Value {
    match cmd {
        IpcCommand::Capabilities { locale } => {
            let stt_status = stt::detect_stt_status_for_locale(locale.as_deref());
            let gh_available = github::check_gh_available();
            json!({
                "ok": true,
                "cmd": "capabilities",
                "live_mic_compiled": cfg!(feature = "live-mic"),
                "macos_nl_available": cfg!(target_os = "macos"),
                "stt": stt_status,
                "gh_available": gh_available,
            })
        }
        IpcCommand::LoadDemo => {
            let report = extract_tickets(DEMO_TRANSCRIPT);
            json!({
                "ok": true,
                "cmd": "load_demo",
                "raw_transcript": DEMO_TRANSCRIPT,
                "report": report,
            })
        }
        IpcCommand::Extract { transcript } => {
            let report = extract_tickets(&transcript);
            json!({
                "ok": true,
                "cmd": "extract",
                "report": report,
            })
        }
        IpcCommand::RenderCommands { repo, tickets } => {
            let commands: Vec<String> = tickets
                .iter()
                .filter(|t| t.approved)
                .map(|t| github::render_gh_command(&repo, t))
                .collect();
            json!({
                "ok": true,
                "cmd": "render_commands",
                "count": commands.len(),
                "commands": commands,
            })
        }
        IpcCommand::CreateIssues { repo, tickets } => {
            let valid_repo = match github::validate_repo_slug(&repo) {
                Ok(slug) => slug,
                Err(err) => {
                    return json!({
                        "ok": false,
                        "cmd": "create_issues",
                        "error": err,
                    });
                }
            };

            let approved: Vec<&DraftTicket> = tickets.iter().filter(|t| t.approved).collect();
            if approved.is_empty() {
                return json!({
                    "ok": false,
                    "cmd": "create_issues",
                    "error": "no approved tickets selected",
                });
            }

            let mut created: Vec<CreatedIssue> = Vec::new();
            let mut errors: Vec<String> = Vec::new();
            for ticket in approved {
                match github::create_github_issue(&valid_repo, ticket) {
                    Ok(issue) => created.push(issue),
                    Err(err) => errors.push(err),
                }
            }

            json!({
                "ok": errors.is_empty(),
                "cmd": "create_issues",
                "repo": valid_repo,
                "created": created,
                "errors": errors,
            })
        }
        IpcCommand::MicStart => handle_mic_start(state),
        IpcCommand::MicStop { locale } => handle_mic_stop(state, locale.as_deref()),
    }
}

#[cfg(feature = "live-mic")]
fn handle_mic_start(state: &mut IpcState) -> Value {
    if state.recorder.is_some() {
        return json!({
            "ok": true,
            "cmd": "mic_start",
            "recording": true,
            "message": "Microphone is already recording.",
        });
    }

    match MicRecorder::start() {
        Ok(rec) => {
            let info = format!(
                "Listening on '{}' ({} Hz, {} ch)...",
                rec.device_name, rec.sample_rate, rec.channels
            );
            state.recorder = Some(rec);
            json!({
                "ok": true,
                "cmd": "mic_start",
                "recording": true,
                "message": info,
            })
        }
        Err(err) => json!({
            "ok": false,
            "cmd": "mic_start",
            "recording": false,
            "error": err,
        }),
    }
}

#[cfg(not(feature = "live-mic"))]
fn handle_mic_start(_state: &mut IpcState) -> Value {
    json!({
        "ok": false,
        "cmd": "mic_start",
        "recording": false,
        "error": "Live microphone capture requires building with `--features full` (or `--features desktop,live-mic`).",
    })
}

#[cfg(feature = "live-mic")]
fn handle_mic_stop(state: &mut IpcState, locale: Option<&str>) -> Value {
    let Some(recorder) = state.recorder.take() else {
        return json!({
            "ok": false,
            "cmd": "mic_stop",
            "recording": false,
            "error": "Microphone is not currently recording.",
        });
    };

    let conditioned = recorder.stop_and_condition();
    let wav_path = std::env::temp_dir().join("meeting-tickets-capture.wav");
    if let Err(err) = std::fs::write(&wav_path, &conditioned.wav_bytes) {
        return json!({
            "ok": false,
            "cmd": "mic_stop",
            "recording": false,
            "error": format!("failed to write conditioned WAV: {err}"),
        });
    }

    match stt::transcribe_wav_file_with_locale(&wav_path, locale) {
        Ok(stt_res) => {
            let report = extract_tickets(&stt_res.text);
            json!({
                "ok": true,
                "cmd": "mic_stop",
                "recording": false,
                "backend": stt_res.backend,
                "wav_path": wav_path.display().to_string(),
                "duration_secs": conditioned.conditioned_duration_secs,
                "transcript": stt_res.text,
                "report": report,
            })
        }
        Err(err) => json!({
            "ok": false,
            "cmd": "mic_stop",
            "recording": false,
            "wav_path": wav_path.display().to_string(),
            "duration_secs": conditioned.conditioned_duration_secs,
            "error": format!("Captured {:.1}s of 16 kHz mono WAV to '{}', but STT failed: {err}", conditioned.conditioned_duration_secs, wav_path.display()),
        }),
    }
}

#[cfg(not(feature = "live-mic"))]
fn handle_mic_stop(_state: &mut IpcState, _locale: Option<&str>) -> Value {
    json!({
        "ok": false,
        "cmd": "mic_stop",
        "recording": false,
        "error": "Live microphone capture is not compiled in.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_loads_demo_and_renders_dry_run_commands() {
        let mut state = IpcState::default();
        let demo = handle_ipc_message(r#"{"cmd":"load_demo"}"#, &mut state);
        assert_eq!(demo["ok"], true);
        let tickets = demo["report"]["tickets"].clone();
        assert!(tickets.as_array().unwrap().len() >= 4);

        let render_req = json!({
            "cmd": "render_commands",
            "repo": "drjazz2099/rust-lab",
            "tickets": tickets,
        });
        let rendered = handle_ipc_message(&render_req.to_string(), &mut state);
        assert_eq!(rendered["ok"], true);
        assert!(rendered["count"].as_u64().unwrap() >= 4);
    }

    #[test]
    fn ipc_rejects_placeholder_repo_on_create() {
        let mut state = IpcState::default();
        let req = json!({
            "cmd": "create_issues",
            "repo": "owner/repo",
            "tickets": [],
        });
        let res = handle_ipc_message(&req.to_string(), &mut state);
        assert_eq!(res["ok"], false);
        assert!(res["error"].as_str().unwrap().contains("owner/repo"));
    }
}
