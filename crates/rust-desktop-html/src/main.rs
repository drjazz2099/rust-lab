mod ipc;

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const INDEX_HTML: &str = include_str!("../ui/index.html");

#[derive(Debug)]
enum UserEvent {
    IpcReply(String),
}

fn main() -> wry::Result<()> {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("rust-lab · Native Rust Desktop + HTML")
        .with_inner_size(tao::dpi::LogicalSize::new(980.0, 720.0))
        .build(&event_loop)
        .expect("failed to create desktop window");

    let webview = WebViewBuilder::new()
        .with_html(INDEX_HTML)
        .with_ipc_handler(move |request| {
            let payload = request.body().to_string();
            let proxy = proxy.clone();
            std::thread::spawn(move || {
                let response = ipc::handle_ipc_message(&payload);
                let json = serde_json::to_string(&response)
                    .unwrap_or_else(|_| r#"{"ok":false,"error":"serialise failed"}"#.to_string());
                let _ = proxy.send_event(UserEvent::IpcReply(json));
            });
        })
        .build(&window)?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(UserEvent::IpcReply(json)) => {
                // Pass JSON as a safely escaped JavaScript string literal.
                if let Ok(quoted) = serde_json::to_string(&json) {
                    let script = format!("window.__rustLabReceive(JSON.parse({quoted}));");
                    let _ = webview.evaluate_script(&script);
                }
            }
            _ => {}
        }
    });
}
