use serde_json::{json, Value};
use tokio_backpressure::{run_pipeline, PipelineConfig};

/// Handles a single JSON IPC message from the embedded HTML frontend.
/// Expects `{ "id": <any>, "cmd": "system_info" | "analyze_text" | "run_backpressure", ... }`.
pub fn handle_ipc_message(raw: &str) -> Value {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(err) => {
            return json!({
                "id": null,
                "ok": false,
                "error": format!("Invalid JSON IPC payload: {err}")
            });
        }
    };

    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let cmd = parsed.get("cmd").and_then(Value::as_str).unwrap_or("");

    match cmd {
        "system_info" => json!({
            "id": id,
            "ok": true,
            "data": {
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "engine": "wry + tao (native OS WebView, no Electron/Node)",
                "app": "rust-lab / rust-desktop-html v0.1.0"
            }
        }),
        "analyze_text" => {
            let text = parsed.get("text").and_then(Value::as_str).unwrap_or("");
            match macos_local_ai::analyze_text_json(text) {
                Ok(raw_json) => {
                    let data: Value = serde_json::from_str(&raw_json)
                        .unwrap_or_else(|_| json!({ "raw": raw_json }));
                    json!({ "id": id, "ok": true, "data": data })
                }
                Err(err) => json!({ "id": id, "ok": false, "error": err }),
            }
        }
        "run_backpressure" => {
            let capacity = parsed
                .get("channel_capacity")
                .and_then(Value::as_u64)
                .unwrap_or(2)
                .clamp(1, 128) as usize;
            let total_jobs = parsed
                .get("total_jobs")
                .and_then(Value::as_u64)
                .unwrap_or(16)
                .clamp(1, 100) as usize;

            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
            {
                Ok(rt) => rt,
                Err(err) => {
                    return json!({ "id": id, "ok": false, "error": format!("Tokio init failed: {err}") });
                }
            };

            let report = rt.block_on(run_pipeline(PipelineConfig {
                total_jobs,
                channel_capacity: capacity,
                workers: 2,
                job_timeout_ms: 80,
                produce_interval_ms: 0,
                normal_work_ms: 15,
                slow_job_every: Some(6),
                slow_work_ms: 200,
                cancel_after_jobs: None,
            }));

            json!({
                "id": id,
                "ok": true,
                "data": {
                    "channel_capacity": capacity,
                    "enqueued": report.enqueued,
                    "completed": report.completed,
                    "timed_out": report.timed_out,
                    "max_send_wait_ms": report.max_send_wait_ms,
                    "total_send_wait_ms": report.total_send_wait_ms,
                    "elapsed_ms": report.elapsed_ms
                }
            })
        }
        other => json!({
            "id": id,
            "ok": false,
            "error": format!("Unknown IPC command: \"{other}\"")
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_system_info_over_ipc() {
        let res = handle_ipc_message(r#"{"id":1,"cmd":"system_info"}"#);
        assert_eq!(res["id"], 1);
        assert_eq!(res["ok"], true);
        assert_eq!(res["data"]["os"], std::env::consts::OS);
    }

    #[test]
    fn runs_tokio_backpressure_command() {
        let res = handle_ipc_message(
            r#"{"id":2,"cmd":"run_backpressure","channel_capacity":2,"total_jobs":10}"#,
        );
        assert_eq!(res["ok"], true);
        assert_eq!(res["data"]["enqueued"], 10);
        assert_eq!(res["data"]["completed"], 9);
        assert_eq!(res["data"]["timed_out"], 1);
    }

    #[test]
    fn rejects_malformed_and_unknown_commands() {
        let bad_json = handle_ipc_message("{not json");
        assert_eq!(bad_json["ok"], false);

        let unknown = handle_ipc_message(r#"{"id":3,"cmd":"nope"}"#);
        assert_eq!(unknown["ok"], false);
    }
}
