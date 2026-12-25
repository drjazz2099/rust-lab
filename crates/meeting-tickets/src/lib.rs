//! Local-first meeting-to-GitHub-tickets pipeline.
//!
//! 1. Captures or loads meeting audio (`voice-capture` + optional `cpal` `live-mic`) or raw transcripts.
//! 2. Redacts sensitive PII locally (`pii-redactor`: Swiss AHV/AVS, IBANs, emails, phones) BEFORE extraction.
//! 3. Deterministically extracts structured, deduplicated GitHub ticket drafts in English and German.
//! 4. Requires explicit human review before generating or executing `gh issue create`.

pub mod apple_speech;
pub mod audio;
pub mod github;
pub mod ipc;
pub mod stt;

#[cfg(feature = "live-mic")]
pub mod mic;

#[cfg(feature = "desktop")]
pub mod desktop;

use pii_redactor::redact;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Built-in bilingual Zurich engineering standup demonstrating PII redaction + ticket extraction.
pub const DEMO_TRANSCRIPT: &str = r#"[09:02] Lena: Morning everyone, hope you all had a good weekend.
[09:03] Marco: Quick bug from production overnight: the webhook retry worker crashes with a 500 timeout when a payload has empty metadata. @jazz can you fix the retry worker timeout and add a regression test? This is urgent.
[09:05] Jazz: Sure, I'll take that right after standup. Also, we need to add an export button for JSONL audit logs so compliance can pull weekly snapshots.
[09:07] Lena: Good catch. For testing the billing webhook, please do not paste real accounts like CH93 0076 2011 6238 5295 7 or AHV 756.9217.0769.85 or email billing-ops@example.ch into staging fixtures. Action item: rotate the staging fixture dataset and scrub customer identifiers.
[09:09] Marco: Agreed. Decision: keep the GitHub issue creator in dry-run mode by default until a human approves every draft ticket.
[09:11] Lena: Wir müssen noch die GitHub Actions Cache-Konfiguration für Linux und macOS aktualisieren, damit Builds schneller laufen.
[09:12] Jazz: Sounds good, thanks everyone!
"#;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TranscriptSegment {
    pub speaker: Option<String>,
    pub timestamp: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RedactionSummary {
    pub total: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TicketKind {
    Bug,
    Feature,
    Chore,
    Decision,
    Question,
}

impl TicketKind {
    pub fn as_label(self) -> &'static str {
        match self {
            TicketKind::Bug => "bug",
            TicketKind::Feature => "enhancement",
            TicketKind::Chore => "chore",
            TicketKind::Decision => "decision",
            TicketKind::Question => "question",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    Medium,
    Low,
}

impl Priority {
    pub fn as_label(self) -> &'static str {
        match self {
            Priority::High => "priority:high",
            Priority::Medium => "priority:medium",
            Priority::Low => "priority:low",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DraftTicket {
    pub id: String,
    pub title: String,
    pub kind: TicketKind,
    pub priority: Priority,
    pub owner: Option<String>,
    pub labels: Vec<String>,
    pub source_quote: String,
    pub speaker: Option<String>,
    pub timestamp: Option<String>,
    pub acceptance_criteria: Vec<String>,
    pub body_markdown: String,
    pub approved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NlEntity {
    pub text: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NlAnalysis {
    pub language: String,
    pub language_confidence: f64,
    pub sentiment: f64,
    pub entities: Vec<NlEntity>,
    pub backend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExtractionReport {
    pub redacted_transcript: String,
    pub redaction: RedactionSummary,
    pub nl_analysis: Option<NlAnalysis>,
    pub segment_count: usize,
    pub tickets: Vec<DraftTicket>,
}

/// Runs deterministic PII redaction followed by optional on-device Apple NaturalLanguage
/// enrichment (on macOS) and meeting-to-ticket extraction.
pub fn extract_tickets(raw_transcript: &str) -> ExtractionReport {
    let redaction_res = redact(raw_transcript);
    let mut counts_by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for finding in &redaction_res.findings {
        *counts_by_kind.entry(finding.kind.to_string()).or_insert(0) += 1;
    }
    let redaction = RedactionSummary {
        total: redaction_res.findings.len(),
        counts_by_kind,
    };

    // Run Apple NaturalLanguage.framework on the already PII-redacted text (macOS only; None on Linux).
    let nl_analysis = run_apple_nl(&redaction_res.text);
    let nl_people: Vec<String> = nl_analysis
        .as_ref()
        .map(|nl| {
            nl.entities
                .iter()
                .filter(|e| e.kind == "person")
                .map(|e| e.text.clone())
                .collect()
        })
        .unwrap_or_default();

    let segments = parse_transcript(&redaction_res.text);
    let mut tickets = Vec::new();
    let mut seen_fingerprints: HashSet<String> = HashSet::new();

    for segment in &segments {
        let clauses = split_candidate_clauses(&segment.text);
        let segment_context_lower = segment.text.to_ascii_lowercase();

        for clause in clauses {
            if !looks_actionable(&clause) {
                continue;
            }
            let title = synthesise_title(&clause);
            if title.len() < 8 {
                continue;
            }

            let fp = fingerprint(&title);
            if !seen_fingerprints.insert(fp) {
                continue;
            }

            let kind = classify_kind(&clause, &segment_context_lower);
            let priority = classify_priority(&clause, &segment_context_lower);
            let owner = extract_owner(&clause, segment.speaker.as_deref(), &nl_people);

            let mut labels = vec![kind.as_label().to_string()];
            if priority == Priority::High {
                labels.push(priority.as_label().to_string());
            }
            labels.push("from-meeting".to_string());

            let acceptance_criteria = build_acceptance_criteria(kind, &title);
            let id = format!("T-{:02}", tickets.len() + 1);
            let body_markdown = format_ticket_body(
                &clause,
                segment.speaker.as_deref(),
                segment.timestamp.as_deref(),
                owner.as_deref(),
                priority,
                &acceptance_criteria,
                redaction.total,
            );

            tickets.push(DraftTicket {
                id,
                title,
                kind,
                priority,
                owner,
                labels,
                source_quote: clause,
                speaker: segment.speaker.clone(),
                timestamp: segment.timestamp.clone(),
                acceptance_criteria,
                body_markdown,
                approved: true,
            });
        }
    }

    ExtractionReport {
        redacted_transcript: redaction_res.text,
        redaction,
        nl_analysis,
        segment_count: segments.len(),
        tickets,
    }
}

fn run_apple_nl(redacted_text: &str) -> Option<NlAnalysis> {
    if redacted_text.trim().is_empty() {
        return None;
    }
    let raw_json = macos_local_ai::analyze_text_json(redacted_text).ok()?;
    serde_json::from_str::<NlAnalysis>(&raw_json).ok()
}

/// Parses meeting transcripts supporting `[HH:MM] Speaker: text`, `Speaker: text`,
/// and plain unlabelled lines.
pub fn parse_transcript(input: &str) -> Vec<TranscriptSegment> {
    let mut segments = Vec::new();

    for raw_line in input.lines() {
        let trimmed = raw_line.trim().trim_start_matches(['-', '*', '•']).trim();
        if trimmed.is_empty() {
            continue;
        }

        let (timestamp, rest) = extract_leading_timestamp(trimmed);
        let (speaker, text) = extract_leading_speaker(rest);
        let clean_text = text.trim();
        if clean_text.is_empty() {
            continue;
        }

        segments.push(TranscriptSegment {
            speaker,
            timestamp,
            text: clean_text.to_string(),
        });
    }

    segments
}

fn extract_leading_timestamp(line: &str) -> (Option<String>, &str) {
    if let Some(rest) = line.strip_prefix('[') {
        if let Some(close) = rest.find(']') {
            let candidate = rest[..close].trim();
            if !candidate.is_empty()
                && candidate.len() <= 12
                && candidate
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == ':' || c == '.')
            {
                return (Some(candidate.to_string()), rest[close + 1..].trim());
            }
        }
    }
    (None, line)
}

fn extract_leading_speaker(line: &str) -> (Option<String>, &str) {
    let Some(colon_idx) = line.find(':') else {
        return (None, line);
    };
    let prefix = line[..colon_idx].trim();
    let lower = prefix.to_ascii_lowercase();

    // Do not mistake explicit ticket prefixes for speaker names.
    const NON_SPEAKER_PREFIXES: &[&str] = &[
        "action item",
        "action",
        "todo",
        "to do",
        "bug",
        "issue",
        "ticket",
        "decision",
        "feature",
        "question",
        "aufgabe",
        "entscheidung",
        "fehler",
        "http",
        "https",
    ];
    if NON_SPEAKER_PREFIXES.contains(&lower.as_str()) {
        return (None, line);
    }

    let word_count = prefix.split_whitespace().count();
    let looks_like_name = !prefix.is_empty()
        && prefix.len() <= 32
        && word_count <= 3
        && prefix
            .chars()
            .all(|c| c.is_alphabetic() || c.is_whitespace() || c == '-' || c == '.' || c == '@');

    if looks_like_name {
        let remainder = line[colon_idx + 1..].trim();
        if !remainder.is_empty() {
            return (Some(prefix.to_string()), remainder);
        }
    }

    (None, line)
}

fn split_candidate_clauses(text: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        current.push(c);

        let is_boundary = matches!(c, '.' | '!' | '?' | ';')
            && (i + 1 == chars.len() || chars[i + 1].is_whitespace());
        if is_boundary {
            let trimmed = current.trim().to_string();
            if !trimmed.is_empty() {
                clauses.push(trimmed);
            }
            current.clear();
        }
        i += 1;
    }

    let tail = current.trim().to_string();
    if !tail.is_empty() {
        clauses.push(tail);
    }
    clauses
}

fn looks_actionable(clause: &str) -> bool {
    let lower = clause.to_ascii_lowercase();
    if lower.split_whitespace().count() < 4 {
        return false;
    }

    const IGNORE_PREFIXES: &[&str] = &[
        "morning everyone",
        "good morning",
        "hi everyone",
        "hello everyone",
        "sounds good",
        "thanks everyone",
        "thank you",
        "alles klar",
        "grüezi",
        "hoi zäme",
        "sure, i'll take that",
    ];
    if IGNORE_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return false;
    }

    const TRIGGERS: &[&str] = &[
        "action item",
        "open a ticket",
        "create a ticket",
        "file an issue",
        "log a bug",
        "todo:",
        "to do:",
        "bug:",
        "ticket:",
        "decision:",
        "aufgabe:",
        "entscheidung:",
        "can you ",
        "can someone ",
        "could someone ",
        "could you ",
        "we need to ",
        "we should ",
        "we must ",
        "need to ",
        "needs to ",
        "let's ",
        "lets ",
        "please fix",
        "please add",
        "please update",
        "please rotate",
        "please investigate",
        "follow up on",
        "wir müssen",
        "wir sollten",
        "kann jemand",
        "bitte ",
        "muss noch",
        "ticket erstellen",
    ];

    TRIGGERS.iter().any(|trigger| lower.contains(trigger))
}

fn classify_kind(clause: &str, segment_context_lower: &str) -> TicketKind {
    let lower = clause.to_ascii_lowercase();

    if lower.contains("decision:")
        || lower.contains("entscheidung:")
        || lower.contains("decided to")
        || lower.contains("agreed to")
    {
        return TicketKind::Decision;
    }

    const BUG_WORDS: &[&str] = &[
        "bug",
        "crash",
        "crashes",
        "broken",
        "timeout",
        "500",
        "panic",
        "leak",
        "regression",
        "fix ",
        "fehler",
        "stürzt ab",
    ];
    if BUG_WORDS.iter().any(|w| lower.contains(w))
        || (lower.contains("fix") && segment_context_lower.contains("crash"))
    {
        return TicketKind::Bug;
    }

    const FEATURE_WORDS: &[&str] = &[
        "add ",
        "build ",
        "implement ",
        "support ",
        "export ",
        "create ",
        "introduce ",
        "feature",
        "hinzufügen",
        "bauen",
    ];
    if FEATURE_WORDS.iter().any(|w| lower.contains(w)) {
        return TicketKind::Feature;
    }

    if clause.trim_end().ends_with('?')
        && (lower.contains("should we") || lower.contains("whether") || lower.contains("clarify"))
    {
        return TicketKind::Question;
    }

    TicketKind::Chore
}

fn classify_priority(clause: &str, segment_context_lower: &str) -> Priority {
    let combined = format!("{} {}", clause.to_ascii_lowercase(), segment_context_lower);
    const HIGH_WORDS: &[&str] = &[
        "urgent",
        "p0",
        "p1",
        "blocker",
        "outage",
        "production",
        "prod ",
        "security",
        "data loss",
        "dringend",
        "sofort",
        "critical",
    ];
    if HIGH_WORDS.iter().any(|w| combined.contains(w)) {
        return Priority::High;
    }

    const LOW_WORDS: &[&str] = &[
        "nice to have",
        "eventually",
        "later",
        "backlog",
        "low priority",
        "irgendwann",
    ];
    if LOW_WORDS.iter().any(|w| combined.contains(w)) {
        return Priority::Low;
    }

    Priority::Medium
}

fn extract_owner(clause: &str, speaker: Option<&str>, nl_people: &[String]) -> Option<String> {
    // 1. Explicit @handle mention.
    for token in clause.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '@' && c != '-' && c != '_');
        if cleaned.starts_with('@') && cleaned.len() > 1 {
            return Some(cleaned.to_string());
        }
    }

    // 2. First-person commitment ("I'll", "I will") assigns to the current speaker.
    let lower = clause.to_ascii_lowercase();
    if (lower.contains("i'll ") || lower.contains("i will ") || lower.contains("ich werde "))
        && speaker.is_some()
    {
        return speaker.map(ToString::to_string);
    }

    // 3. On macOS, match an Apple NaturalLanguage person entity directly addressed in the clause.
    for person in nl_people {
        let p_lower = person.to_ascii_lowercase();
        if p_lower.len() >= 2
            && (lower.starts_with(&format!("{p_lower},"))
                || lower.starts_with(&format!("{p_lower} can "))
                || lower.starts_with(&format!("{p_lower} could "))
                || lower.starts_with(&format!("{p_lower} should "))
                || lower.starts_with(&format!("{p_lower} will "))
                || lower.contains(&format!("assign to {p_lower}")))
        {
            return Some(person.clone());
        }
    }

    None
}

fn synthesise_title(clause: &str) -> String {
    let mut s = clause.trim().to_string();

    // Strip leading @handle or conversational wrappers repeatedly.
    let prefixes = [
        "action item:",
        "action:",
        "todo:",
        "to do:",
        "bug:",
        "issue:",
        "ticket:",
        "decision:",
        "aufgabe:",
        "entscheidung:",
        "also,",
        "also ",
        "yes,",
        "yeah,",
        "right,",
        "agreed,",
        "ja,",
        "sure,",
        "okay,",
        "ok,",
        "can you ",
        "could you ",
        "can someone ",
        "could someone ",
        "we need to ",
        "we should ",
        "we must ",
        "let's ",
        "lets ",
        "please ",
        "wir müssen noch ",
        "wir müssen ",
        "wir sollten ",
        "kann jemand ",
        "bitte ",
    ];

    loop {
        let trimmed = s.trim_start();
        let lower = trimmed.to_ascii_lowercase();

        // Strip leading @handle.
        if trimmed.starts_with('@') {
            if let Some(space_idx) = trimmed.find(char::is_whitespace) {
                s = trimmed[space_idx..].trim_start().to_string();
                continue;
            }
        }

        let mut matched = false;
        for prefix in prefixes {
            if lower.starts_with(prefix) {
                s = trimmed[prefix.len()..].trim_start().to_string();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }

    let cleaned = s
        .trim_end_matches(['.', '!', '?', ';', ','])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    let mut chars = cleaned.chars();
    let capitalised = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };

    truncate_title(&capitalised, 84)
}

fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_string();
    }
    let mut out = String::new();
    for word in title.split_whitespace() {
        let next_len = out.chars().count() + word.chars().count() + usize::from(!out.is_empty());
        if next_len + 3 > max_chars {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if out.is_empty() {
        title
            .chars()
            .take(max_chars.saturating_sub(3))
            .collect::<String>()
            + "..."
    } else {
        format!("{out}...")
    }
}

fn fingerprint(title: &str) -> String {
    const STOP_WORDS: &[&str] = &[
        "the", "and", "for", "with", "into", "from", "that", "this", "yes", "need", "should",
        "must", "please", "also", "still", "und", "für", "die", "der", "das", "noch",
    ];
    let mut tokens: Vec<String> = title
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 3 && !STOP_WORDS.contains(t))
        .map(ToString::to_string)
        .collect();
    tokens.sort();
    tokens.dedup();
    tokens.into_iter().take(6).collect::<Vec<_>>().join("-")
}

fn build_acceptance_criteria(kind: TicketKind, title: &str) -> Vec<String> {
    match kind {
        TicketKind::Bug => vec![
            format!("Reproduce the failure described in: {title}"),
            "Implement fix and add an automated regression test".to_string(),
            "Verify behaviour in CI and staging before closing".to_string(),
        ],
        TicketKind::Feature => vec![
            format!("Deliver: {title}"),
            "Add unit/integration tests covering happy path and edge cases".to_string(),
            "Update relevant docs or operator runbook".to_string(),
        ],
        TicketKind::Decision => vec![
            "Confirm stakeholders agree with the recorded decision".to_string(),
            "Document the decision in the repository README or ADR log".to_string(),
        ],
        TicketKind::Question => vec![
            "Investigate options and post recommendation in issue comments".to_string(),
            "Convert outcome into follow-up implementation issue if needed".to_string(),
        ],
        TicketKind::Chore => vec![
            format!("Complete task: {title}"),
            "Confirm CI passes with zero regressions".to_string(),
        ],
    }
}

fn format_ticket_body(
    source_quote: &str,
    speaker: Option<&str>,
    timestamp: Option<&str>,
    owner: Option<&str>,
    priority: Priority,
    acceptance_criteria: &[String],
    redaction_count: usize,
) -> String {
    let attribution = match (timestamp, speaker) {
        (Some(ts), Some(sp)) => format!("`[{ts}]` **{sp}**"),
        (None, Some(sp)) => format!("**{sp}**"),
        (Some(ts), None) => format!("`[{ts}]`"),
        (None, None) => "Meeting transcript".to_string(),
    };

    let owner_line = owner
        .map(|o| format!("- **Suggested owner:** {o}\n"))
        .unwrap_or_default();

    let criteria_lines = acceptance_criteria
        .iter()
        .map(|item| format!("- [ ] {item}"))
        .collect::<Vec<_>>()
        .join("\n");

    let redaction_note = if redaction_count > 0 {
        format!("Locally scrubbed via `pii-redactor` ({redaction_count} sensitive finding(s) redacted prior to ticket drafting).")
    } else {
        "Locally scanned via `pii-redactor` (0 PII findings).".to_string()
    };

    format!(
        "## Context\n\nCaptured from {attribution}:\n\n> {source_quote}\n\n## Details\n\n{owner_line}- **Priority:** `{:?}`\n\n## Acceptance Criteria\n\n{criteria_lines}\n\n---\n_Drafted by `meeting-tickets` (human-reviewed before creation). {redaction_note}_\n",
        priority
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_pii_before_extracting_tickets() {
        let report = extract_tickets(DEMO_TRANSCRIPT);

        // Demo contains 1 valid Swiss IBAN, 1 valid Swiss AHV, and 1 email.
        assert_eq!(report.redaction.total, 3);
        assert_eq!(report.redaction.counts_by_kind.get("iban"), Some(&1));
        assert_eq!(report.redaction.counts_by_kind.get("swiss_ahv"), Some(&1));
        assert_eq!(report.redaction.counts_by_kind.get("email"), Some(&1));

        // Verify zero raw PII leaked into redacted transcript or any generated ticket.
        assert!(!report.redacted_transcript.contains("CH93 0076"));
        assert!(!report.redacted_transcript.contains("756.9217.0769.85"));
        assert!(!report
            .redacted_transcript
            .contains("billing-ops@example.ch"));

        assert!(
            report.tickets.len() >= 4,
            "expected at least 4 tickets from demo standup, got {}: {:?}",
            report.tickets.len(),
            report.tickets
        );

        for ticket in &report.tickets {
            assert!(!ticket.title.contains("CH93"));
            assert!(!ticket.body_markdown.contains("756.9217.0769.85"));
            assert!(!ticket.body_markdown.contains("billing-ops@example.ch"));
        }
    }

    #[test]
    fn extracts_bug_owner_priority_and_german_tasks() {
        let report = extract_tickets(DEMO_TRANSCRIPT);

        let bug = report
            .tickets
            .iter()
            .find(|t| t.kind == TicketKind::Bug)
            .expect("expected a bug ticket");
        assert_eq!(bug.priority, Priority::High);
        assert_eq!(bug.owner.as_deref(), Some("@jazz"));
        assert!(bug.labels.contains(&"bug".to_string()));
        assert!(bug.labels.contains(&"priority:high".to_string()));

        assert!(
            report
                .tickets
                .iter()
                .any(|t| t.kind == TicketKind::Decision),
            "expected a decision ticket"
        );
        assert!(
            report
                .tickets
                .iter()
                .any(|t| t.title.to_ascii_lowercase().contains("github actions")),
            "expected German GitHub Actions cache task to be extracted"
        );
    }

    #[test]
    fn ignores_small_talk_and_deduplicates_repeated_requests() {
        let transcript = r#"
[10:00] Anna: Morning everyone, hope you had a nice weekend!
[10:01] Ben: Action item: add Prometheus metrics to the ingestion worker.
[10:02] Anna: Yes, we need to add Prometheus metrics to the ingestion worker.
[10:03] Ben: Sounds good, thanks everyone!
"#;
        let report = extract_tickets(transcript);
        assert_eq!(report.tickets.len(), 1);
        assert_eq!(report.tickets[0].kind, TicketKind::Feature);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn enriches_extraction_with_apple_natural_language() {
        let transcript = "Marco, can you fix the database timeout before release?";
        let report = extract_tickets(transcript);
        let nl = report
            .nl_analysis
            .as_ref()
            .expect("expected Apple NaturalLanguage analysis on macOS");
        assert_eq!(nl.language, "en");
        assert_eq!(report.tickets.len(), 1);
        assert_eq!(report.tickets[0].owner.as_deref(), Some("Marco"));
    }
}
