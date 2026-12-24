# rust-lab

A small, curated notebook of hands-on Rust experiments with short notes on why each one was built, what surprised me, and where it matters in production.

## Experiments

| Crate | What It Tests | Key Takeaway |
| --- | --- | --- |
| [`crates/tokio-backpressure`](crates/tokio-backpressure) | Bounded `mpsc::channel`, per-job `timeout`, and cooperative drain on shutdown | Small bounded buffers push latency back to the producer instead of hiding it in memory |
| [`crates/macos-local-ai`](crates/macos-local-ai) | Zero-crate Obj-C C-ABI bridge from Rust into Apple's on-device `NaturalLanguage.framework` (plus `FoundationModels` availability notes) | Language detection, sentiment, and named entities run offline in milliseconds with zero downloads |
| [`crates/rust-desktop-html`](crates/rust-desktop-html) | Native desktop window (`wry` + `tao`) hosting an embedded HTML UI with bidirectional JSON IPC into both crates above | Native OS WebView + Rust IPC gives a tiny desktop shell with zero Electron or Node runtime |

## Quick Start

```bash
cargo test --workspace
cargo run -p tokio-backpressure
cargo run -p macos-local-ai -- "Ada Lovelace built brilliant systems in London."
cargo run -p rust-desktop-html
```

## Licence

MIT, Jazz Kang.
