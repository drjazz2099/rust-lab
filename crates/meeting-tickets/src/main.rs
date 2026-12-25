use meeting_tickets::audio::load_and_condition_wav;
use meeting_tickets::github::{create_github_issue, render_gh_command, validate_repo_slug};
use meeting_tickets::stt::{detect_stt_status_for_locale, transcribe_wav_file_with_locale};
use meeting_tickets::{extract_tickets, ExtractionReport, DEMO_TRANSCRIPT};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Default)]
struct CliArgs {
    demo: bool,
    ui: bool,
    transcript: Option<PathBuf>,
    wav: Option<PathBuf>,
    listen_secs: Option<u64>,
    lang: Option<String>,
    repo: String,
    json: bool,
    create: bool,
    help: bool,
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("error: {err}\n");
            print_usage();
            return ExitCode::from(2);
        }
    };

    if args.help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    if args.ui {
        return launch_desktop_ui();
    }

    let raw_transcript = match acquire_transcript(&args) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let report = extract_tickets(&raw_transcript);

    if args.create {
        return run_create_mode(&args.repo, &report, args.json);
    }

    if args.json {
        let preview_commands: Vec<String> = report
            .tickets
            .iter()
            .map(|t| render_gh_command(&args.repo, t))
            .collect();
        let payload = serde_json::json!({
            "mode": "dry_run",
            "repo": if args.repo.is_empty() { "owner/repo" } else { &args.repo },
            "stt": detect_stt_status_for_locale(args.lang.as_deref()),
            "report": report,
            "gh_commands": preview_commands,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_string())
        );
        return ExitCode::SUCCESS;
    }

    print_human_report(&args.repo, &report);
    ExitCode::SUCCESS
}

fn parse_args() -> Result<CliArgs, String> {
    let mut parsed = CliArgs::default();
    let mut iter = std::env::args().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--demo" => parsed.demo = true,
            "--ui" => parsed.ui = true,
            "--json" => parsed.json = true,
            "--create" => parsed.create = true,
            "-h" | "--help" => parsed.help = true,
            "--transcript" => {
                let path = iter.next().ok_or_else(|| {
                    "--transcript requires a file path (or '-' for stdin)".to_string()
                })?;
                parsed.transcript = Some(PathBuf::from(path));
            }
            "--wav" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--wav requires a path to a WAV audio file".to_string())?;
                parsed.wav = Some(PathBuf::from(path));
            }
            "--listen" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--listen requires a duration in seconds".to_string())?;
                let secs: u64 = val
                    .parse()
                    .map_err(|_| format!("invalid --listen seconds '{val}'"))?;
                if secs == 0 {
                    return Err("--listen duration must be at least 1 second".to_string());
                }
                parsed.listen_secs = Some(secs);
            }
            "--lang" => {
                let locale = iter.next().ok_or_else(|| {
                    "--lang requires a locale (e.g. en-GB, en-US, de-CH)".to_string()
                })?;
                parsed.lang = Some(locale);
            }
            "--repo" => {
                let slug = iter
                    .next()
                    .ok_or_else(|| "--repo requires owner/repo".to_string())?;
                parsed.repo = slug;
            }
            other => {
                return Err(format!("unknown argument '{other}'"));
            }
        }
    }

    // Default to --demo if the user gave no input source and did not ask for --ui.
    if !parsed.ui
        && !parsed.demo
        && parsed.transcript.is_none()
        && parsed.wav.is_none()
        && parsed.listen_secs.is_none()
        && !parsed.help
    {
        parsed.demo = true;
    }

    Ok(parsed)
}

fn acquire_transcript(args: &CliArgs) -> Result<String, String> {
    if let Some(secs) = args.listen_secs {
        return listen_and_transcribe(secs, args.lang.as_deref());
    }

    if let Some(wav_path) = &args.wav {
        let conditioned = load_and_condition_wav(wav_path)?;
        let conditioned_path = std::env::temp_dir().join("meeting-tickets-conditioned.wav");
        std::fs::write(&conditioned_path, &conditioned.wav_bytes).map_err(|err| {
            format!(
                "failed to write conditioned WAV '{}': {err}",
                conditioned_path.display()
            )
        })?;
        eprintln!(
            "Conditioned '{}' ({:.1}s -> {:.1}s at {} Hz mono). Running STT...",
            wav_path.display(),
            conditioned.raw_duration_secs,
            conditioned.conditioned_duration_secs,
            conditioned.sample_rate
        );
        let result = transcribe_wav_file_with_locale(&conditioned_path, args.lang.as_deref())?;
        eprintln!("Transcribed via backend '{}'.", result.backend);
        return Ok(result.text);
    }

    if let Some(path) = &args.transcript {
        if path.as_os_str() == "-" {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|err| format!("failed to read stdin: {err}"))?;
            return Ok(buf);
        }
        return std::fs::read_to_string(path)
            .map_err(|err| format!("failed to read transcript '{}': {err}", path.display()));
    }

    Ok(DEMO_TRANSCRIPT.to_string())
}

#[cfg(feature = "live-mic")]
fn listen_and_transcribe(secs: u64, locale: Option<&str>) -> Result<String, String> {
    let conditioned =
        meeting_tickets::mic::record_for_duration(std::time::Duration::from_secs(secs))?;
    let wav_path = std::env::temp_dir().join("meeting-tickets-live.wav");
    std::fs::write(&wav_path, &conditioned.wav_bytes).map_err(|err| {
        format!(
            "failed to write captured WAV '{}': {err}",
            wav_path.display()
        )
    })?;
    eprintln!(
        "Captured {:.1}s (trimmed to {:.1}s, 16 kHz mono WAV at '{}').",
        conditioned.raw_duration_secs,
        conditioned.conditioned_duration_secs,
        wav_path.display()
    );
    let result = transcribe_wav_file_with_locale(&wav_path, locale)?;
    eprintln!("Transcribed via backend '{}'.", result.backend);
    Ok(result.text)
}

#[cfg(not(feature = "live-mic"))]
fn listen_and_transcribe(_secs: u64, _locale: Option<&str>) -> Result<String, String> {
    Err(
        "live microphone listening requires `--features live-mic` (or `--features full`)"
            .to_string(),
    )
}

#[cfg(feature = "desktop")]
fn launch_desktop_ui() -> ExitCode {
    match meeting_tickets::desktop::run_desktop_app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("desktop UI error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "desktop"))]
fn launch_desktop_ui() -> ExitCode {
    eprintln!(
        "error: desktop UI requires building with `--features desktop` (or `--features full`)"
    );
    eprintln!("example: cargo run -p meeting-tickets --features full -- --ui");
    ExitCode::from(2)
}

fn run_create_mode(repo: &str, report: &ExtractionReport, json_out: bool) -> ExitCode {
    let valid_repo = match validate_repo_slug(repo) {
        Ok(slug) => slug,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };

    if report.tickets.is_empty() {
        eprintln!("No actionable tickets extracted; nothing created.");
        return ExitCode::SUCCESS;
    }

    let mut created = Vec::new();
    let mut errors = Vec::new();
    for ticket in &report.tickets {
        match create_github_issue(&valid_repo, ticket) {
            Ok(issue) => created.push(issue),
            Err(err) => errors.push(err),
        }
    }

    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "mode": "create",
                "repo": valid_repo,
                "created": created,
                "errors": errors,
            }))
            .unwrap_or_else(|_| "{}".to_string())
        );
    } else {
        for issue in &created {
            println!(
                "Created {}: {} -> {}",
                issue.ticket_id, issue.title, issue.url
            );
        }
        for err in &errors {
            eprintln!("error: {err}");
        }
    }

    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn print_human_report(repo: &str, report: &ExtractionReport) {
    let display_repo = if repo.trim().is_empty() {
        "owner/repo"
    } else {
        repo.trim()
    };

    println!("meeting-tickets (dry-run preview)");
    println!("==================================");
    println!(
        "Segments parsed : {}\nPII findings    : {} ({})",
        report.segment_count,
        report.redaction.total,
        if report.redaction.counts_by_kind.is_empty() {
            "none".to_string()
        } else {
            report
                .redaction
                .counts_by_kind
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    );
    if let Some(nl) = &report.nl_analysis {
        println!(
            "Apple NL        : {} (lang={}, conf={:.2}, entities={})",
            nl.backend,
            nl.language,
            nl.language_confidence,
            nl.entities.len()
        );
    }
    println!("Draft tickets   : {}\n", report.tickets.len());

    for ticket in &report.tickets {
        println!(
            "[{}] ({:?} | {:?}) {}",
            ticket.id, ticket.kind, ticket.priority, ticket.title
        );
        if let Some(owner) = &ticket.owner {
            println!("  Owner  : {owner}");
        }
        println!("  Labels : {}", ticket.labels.join(", "));
        println!("  Quote  : \"{}\"", ticket.source_quote);
        println!("  Dry-run: {}\n", render_gh_command(display_repo, ticket));
    }

    println!(
        "No GitHub issues were created (dry-run default). Re-run with `--repo <owner/repo> --create` or launch `--ui` to review and submit."
    );
}

fn print_usage() {
    println!(
        r#"meeting-tickets - Listen to open meetings, scrub PII locally, and draft GitHub tickets.

USAGE:
  meeting-tickets [OPTIONS]

OPTIONS:
  --demo                 Run the built-in bilingual Zurich standup demo (default)
  --transcript <PATH>    Read a meeting transcript file (or '-' for stdin)
  --wav <PATH>           Condition a WAV file (16 kHz mono via voice-capture) and transcribe
  --listen <SECONDS>     Capture live microphone audio (requires --features live-mic)
  --lang <LOCALE>        Speech recognition locale (default: en-GB; e.g. en-US, de-CH, de-DE)
  --ui                   Launch the native desktop review window (requires --features desktop)
  --repo <OWNER/REPO>    Target GitHub repository for preview or issue creation
  --create               Explicitly create reviewed issues via `gh issue create` (off by default)
  --json                 Emit machine-readable JSON output
  -h, --help             Show this help message"#
    );
}
