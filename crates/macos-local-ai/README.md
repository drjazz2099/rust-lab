# 02: macOS On-Device AI From Rust (`NaturalLanguage.framework`)

## Why I Tested This
Everyone reaches for Python or a cloud API key for basic text classification, sentiment, and entity extraction. On macOS, `NaturalLanguage.framework` is already sitting on disk, runs completely offline on-device, and takes milliseconds with zero downloads.

## How It Works
Instead of pulling in heavy binding crates, `build.rs` compiles a ~75-line Objective-C ARC shim (`native/apple_nl.m`) with `clang` and links `NaturalLanguage.framework` directly into Rust via a tiny C ABI (`apple_nl_analyze` / `apple_nl_free_string`).

It returns JSON containing:
- Dominant language + confidence (`NLLanguageRecognizer`)
- Paragraph sentiment score from `-1.0` to `1.0` (`NLTagSchemeSentimentScore`)
- Named entities (`person`, `place`, `organisation` via `NLTagSchemeNameType`)

## Note on Apple `FoundationModels` (macOS 26)
macOS 26 also ships `FoundationModels.framework` for on-device LLM inference. On this machine, Swift 6.4 finds the framework and reports:

```text
SystemLanguageModel.default.availability
  -> unavailable(appleIntelligenceNotEnabled)
```

If you enable Apple Intelligence in System Settings, you can probe it directly with:

```bash
swift -e 'import FoundationModels; print(SystemLanguageModel.default.availability)'
```

## Run
```bash
cargo run -p macos-local-ai -- "Ada Lovelace built brilliant systems in London."
cargo test -p macos-local-ai
```
