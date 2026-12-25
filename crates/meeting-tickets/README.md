# meeting-tickets

Listen to open meeting conversations, scrub sensitive identifiers locally, and turn action items into human-reviewed GitHub tickets.

## Architecture

This crate composes existing `rust-lab` building blocks into an end-to-end local-first tool:

1. **Audio capture & conditioning (`crates/voice-capture` + optional `cpal`)**:
   - Captures live microphone audio (when built with `--features live-mic`) or reads existing WAV files.
   - Downmixes stereo to mono, linearly resamples to 16 kHz, trims leading/trailing silence, and encodes standard 16-bit PCM WAV.
2. **On-device Apple Speech & pluggable STT (`src/apple_speech.rs`, `src/stt.rs`)**:
   - On macOS, uses Apple's built-in **`Speech.framework` (`SFSpeechRecognizer`)** out of the box with **zero API keys and zero model downloads**, running on-device for installed locales (`en-GB`, `en-US`, etc.) and embedding an `Info.plist` for macOS Microphone & Speech Recognition permissions.
   - Also supports a custom local CLI (`MEETING_STT_CMD`), local `whisper.cpp` (`whisper-cli` + `WHISPER_MODEL`), or an OpenAI-compatible Whisper HTTP endpoint (`OPENAI_API_KEY`).
3. **Deterministic local PII redaction (`crates/pii-redactor`)**:
   - Runs **before** NLP or ticket extraction so Swiss AHV/AVS numbers, valid IBANs, email addresses, and phone numbers never leak into ticket titles, quotes, or GitHub issue bodies.
4. **On-device Apple NaturalLanguage enrichment + bilingual extraction (`crates/macos-local-ai`, `src/lib.rs`)**:
   - On macOS, runs Apple's **`NaturalLanguage.framework`** over the redacted transcript for language detection and person entity extraction (helping infer ticket owners even without `@` handles).
   - Parses speaker/timestamp turns, filters small talk, classifies `bug`, `enhancement`, `chore`, `decision`, and `question` items, infers priority and `@owner`, deduplicates repeats, and drafts structured Markdown with acceptance criteria.
5. **Human-in-the-loop GitHub filing (`src/github.rs` + optional `wry`/`tao` desktop UI)**:
   - Defaults to **dry-run** preview showing copy-pasteable `gh issue create` commands.
   - Only creates issues when you pass `--create --repo owner/repo` on the CLI or explicitly click **Create Approved** in the desktop review UI.

## Usage

### 1. Portable CLI (runs anywhere with zero audio/GUI dependencies)

```bash
# Built-in bilingual Zurich standup demo (dry-run + PII redaction)
cargo run -p meeting-tickets -- --demo --repo drjazz2099/rust-lab

# Parse a saved transcript file or stdin
cargo run -p meeting-tickets -- --transcript standup.txt --repo owner/repo
cat standup.txt | cargo run -p meeting-tickets -- --transcript - --json

# Condition and transcribe an existing WAV recording (uses Apple Speech on macOS with zero keys)
cargo run -p meeting-tickets -- --wav meeting.wav --lang en-GB
```

### 2. Native Desktop Review App + Live Microphone (macOS / desktop)

```bash
# Launch native wry + tao window with live microphone and Apple Speech.framework
cargo run -p meeting-tickets --features full -- --ui

# Or capture 30 seconds directly from the default microphone on the CLI (zero API keys on macOS)
cargo run -p meeting-tickets --features live-mic -- --listen 30 --lang en-GB
```

### 3. Opt-in GitHub Issue Creation

Requires the [GitHub CLI](https://cli.github.com/) (`gh auth login`):

```bash
cargo run -p meeting-tickets -- --transcript standup.txt --repo owner/repo --create
```

## Feature Flags

- `default = []`: Portable core library + CLI (tested on `ubuntu-latest` with zero audio/WebKit system packages).
- `live-mic`: Enables `cpal` live microphone capture (`--listen` and desktop Start/Stop Listening).
- `desktop`: Enables the native `wry` + `tao` desktop review window (`--ui`).
- `full`: Enables both `live-mic` and `desktop`.
