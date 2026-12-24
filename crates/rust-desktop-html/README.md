# 03: Native Rust Desktop App With Embedded HTML (`wry` + `tao`)

## Why `wry` + `tao` Instead of Electron (or Full Tauri)
Electron bundles a full Chromium + Node runtime for even a tiny utility. Tauri solves that with a great full framework, while `wry` + `tao` are the two tiny layers underneath it: native OS WebView (`WKWebView` on macOS, WebView2 on Windows, WebKitGTK on Linux) driven directly from Rust with zero bundler and zero Node.

## What It Ties Together
The embedded HTML UI (`ui/index.html`) talks to Rust over a small JSON IPC bridge (`src/ipc.rs`):
- `system_info`
- `analyze_text` → calls crate `02-macos-local-ai` (`NaturalLanguage.framework`, on-device)
- `run_backpressure` → runs crate `01-tokio-backpressure` on a real Tokio runtime (`cap=2` vs `cap=32`)

IPC replies run on background threads and post back via `EventLoopProxy<UserEvent>` so the UI thread stays responsive.

## Run & Test
```bash
cargo run -p rust-desktop-html
cargo test -p rust-desktop-html
```
