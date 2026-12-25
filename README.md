# rust-lab

A small, curated notebook of hands-on Rust experiments with short notes on why each one was built, what surprised me, and where it matters in production.

## Experiments

| Crate | What It Tests | Key Takeaway |
| --- | --- | --- |
| [`crates/tokio-backpressure`](crates/tokio-backpressure) | Bounded `mpsc::channel`, per-job `timeout`, and cooperative drain on shutdown | Small bounded buffers push latency back to the producer instead of hiding it in memory |
| [`crates/tokio-retry-fanout`](crates/tokio-retry-fanout) | Semaphore-bounded concurrent fan-out, deterministic jittered backoff, circuit breaker, and `watch` cancellation | Retries without concurrency caps and circuit breakers turn partial outages into retry storms |
| [`crates/macos-local-ai`](crates/macos-local-ai) | Zero-crate Obj-C C-ABI bridge from Rust into Apple's on-device `NaturalLanguage.framework` (EN, DE, and **Swiss German**) | Runs offline in milliseconds with zero downloads, though dialect NER needs careful testing |
| [`crates/rust-desktop-html`](crates/rust-desktop-html) | Native desktop window (`wry` + `tao`) hosting an embedded HTML UI with bidirectional JSON IPC | Native OS WebView + Rust IPC gives a tiny desktop shell with zero Electron or Node runtime |
| [`crates/pii-redactor`](crates/pii-redactor) | Zero-dependency deterministic redactor with ISO 7064 IBAN `mod-97`, Swiss AHV/AVS EAN-13, email, and phone checks | Checksum validation kills false positives on order IDs and random digits in logs |
| [`crates/wasm-policy-check`](crates/wasm-policy-check) | Zero-dependency `#![cfg_attr(target_arch = "wasm32", no_std)]` agent tool-call guardrail compiling to `wasm32-unknown-unknown` | Pure policy checks with zero I/O or network isolate cleanly inside sandboxes or enclaves |
| [`crates/voice-capture`](crates/voice-capture) | Zero-dependency 16 kHz mono audio conditioning (stereo downmix, linear resampling, RMS silence trimming, PCM WAV encoding) | Keeping DSP hardware-free lets audio preprocessing run in headless CI with zero CoreAudio deps |
| [`crates/meeting-tickets`](crates/meeting-tickets) | Meeting listener + native `wry` review app + CLI composing `voice-capture`, Apple `Speech.framework` + `NaturalLanguage.framework`, `pii-redactor`, and opt-in `gh issue create` | Gating `cpal` and `wry` behind Cargo features keeps the core pipeline portable in headless CI while enabling a zero-API-key native macOS app |

### Swiss German (`Zürichdütsch`) finding on `NaturalLanguage.framework`

Running two real Zurich German samples on-device via `crates/macos-local-ai` showed something practical:

- `"Grüezi mitenand, chönd Si mir bitte helfe? Dä Zug nach Züri fahrt am achti ab."` -> detected `"de"` (`confidence: 0.99996`), extracted place **`Züri`** accurately.
- `"Hoi zäme, wie gaht's dir hüt? S Wetter isch mega schön und mir gönd später es Kafi go trinke."` -> detected `"de"` (`confidence: 0.99999`), but **misclassified `"Hoi"` and `"Kafi go"` as `person` entities**.

Takeaway: language ID holds up well on written Swiss German, while off-the-shelf NER mislabels dialect greetings and phrases. Always run dialect-specific regression tests before relying on on-device entity extraction.

## Quick Start

```bash
cargo test --workspace -- --nocapture
cargo run -p tokio-backpressure
cargo run -p tokio-retry-fanout
cargo run -p pii-redactor
cargo run -p voice-capture
cargo run -p macos-local-ai -- "Hoi zäme, s Wetter z Züri isch mega schön."
cargo run -p rust-desktop-html
cargo run -p meeting-tickets -- --demo
cargo run -p meeting-tickets --features full -- --ui
```

## Licence

MIT, Jazz Kang.
