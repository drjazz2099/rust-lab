//! Native macOS/desktop WebView window (`wry` + `tao`) for reviewing meeting tickets.

use crate::ipc::{handle_ipc_message, IpcState};
use std::sync::{Arc, Mutex};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const INDEX_HTML: &str = include_str!("../ui/index.html");

#[derive(Debug)]
enum UserEvent {
    IpcReply(String),
}

/// Opens the native desktop shell and runs the OS event loop until closed.
pub fn run_desktop_app() -> Result<(), String> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let state = Arc::new(Mutex::new(IpcState::default()));

    let window = WindowBuilder::new()
        .with_title("meeting-tickets · Local Meeting Listener to GitHub Issues")
        .with_inner_size(tao::dpi::LogicalSize::new(1180.0, 780.0))
        .build(&event_loop)
        .map_err(|err| format!("failed to create desktop window: {err}"))?;

    let webview = WebViewBuilder::new()
        .with_html(INDEX_HTML)
        .with_ipc_handler(move |request| {
            let payload = request.body().to_string();
            let proxy = proxy.clone();
            let state = Arc::clone(&state);
            std::thread::spawn(move || {
                let response = match state.lock() {
                    Ok(mut guard) => handle_ipc_message(&payload, &mut guard),
                    Err(_) => serde_json::json!({
                        "ok": false,
                        "cmd": "error",
                        "error": "IPC state lock poisoned",
                    }),
                };
                let json = serde_json::to_string(&response)
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialise failed"}"#.to_string());
                let _ = proxy.send_event(UserEvent::IpcReply(json));
            });
        })
        .build(&window)
        .map_err(|err| format!("failed to build native webview: {err}"))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::IpcReply(json)) => {
                if let Ok(quoted) = serde_json::to_string(&json) {
                    let script = format!("window.__meetingTicketsReceive(JSON.parse({quoted}));");
                    let _ = webview.evaluate_script(&script);
                }
            }
            _ => {}
        }
    });
}
