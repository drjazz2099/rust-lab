//! GitHub issue preview rendering and opt-in creation via the `gh` CLI.

use crate::DraftTicket;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreatedIssue {
    pub ticket_id: String,
    pub title: String,
    pub url: String,
}

/// Validates that a repository slug has the form `owner/repo` and is not a placeholder.
pub fn validate_repo_slug(repo: &str) -> Result<String, String> {
    let trimmed = repo.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("owner/repo") {
        return Err("provide a real GitHub repository slug in owner/repo format".to_string());
    }
    let mut parts = trimmed.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(format!(
            "invalid repository slug '{trimmed}'; expected owner/repo"
        ));
    };
    let valid_part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    };
    if !valid_part(owner) || !valid_part(name) {
        return Err(format!(
            "repository slug '{trimmed}' contains unsupported characters"
        ));
    }
    Ok(format!("{owner}/{name}"))
}

/// Checks whether the GitHub CLI (`gh`) is installed and reachable on `PATH`.
pub fn check_gh_available() -> bool {
    Command::new("gh")
        .arg("--version")
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

/// Renders a copy-pasteable `gh issue create` command for dry-run review.
pub fn render_gh_command(repo: &str, ticket: &DraftTicket) -> String {
    let target_repo = if repo.trim().is_empty() {
        "owner/repo"
    } else {
        repo.trim()
    };

    let mut parts = vec![
        "gh".to_string(),
        "issue".to_string(),
        "create".to_string(),
        "--repo".to_string(),
        shell_quote(target_repo),
        "--title".to_string(),
        shell_quote(&ticket.title),
    ];

    for label in &ticket.labels {
        if !label.trim().is_empty() {
            parts.push("--label".to_string());
            parts.push(shell_quote(label.trim()));
        }
    }

    parts.push("--body".to_string());
    parts.push(shell_quote(&ticket.body_markdown));

    parts.join(" ")
}

/// Creates a GitHub issue via `gh issue create` (no shell interpolation).
///
/// Only call this after explicit human confirmation (`--create` in CLI or clicking
/// "Create Approved Issues" in the desktop UI).
pub fn create_github_issue(repo: &str, ticket: &DraftTicket) -> Result<CreatedIssue, String> {
    let valid_repo = validate_repo_slug(repo)?;

    let mut cmd = Command::new("gh");
    cmd.arg("issue")
        .arg("create")
        .arg("--repo")
        .arg(&valid_repo)
        .arg("--title")
        .arg(&ticket.title)
        .arg("--body")
        .arg(&ticket.body_markdown);

    for label in &ticket.labels {
        let trimmed = label.trim();
        if !trimmed.is_empty() {
            cmd.arg("--label").arg(trimmed);
        }
    }

    let output = cmd.output().map_err(|err| {
        format!("failed to invoke `gh` CLI (install GitHub CLI and run `gh auth login`): {err}")
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "gh issue create failed for '{}': {} {}",
            ticket.title,
            stderr.trim(),
            stdout.trim()
        ));
    }

    let url = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();

    Ok(CreatedIssue {
        ticket_id: ticket.id.clone(),
        title: ticket.title.clone(),
        url,
    })
}

fn shell_quote(value: &str) -> String {
    let escaped = value.replace('\'', "'\"'\"'");
    format!("'{escaped}'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Priority, TicketKind};

    #[test]
    fn validates_repo_slugs_strictly() {
        assert_eq!(
            validate_repo_slug("drjazz2099/rust-lab").unwrap(),
            "drjazz2099/rust-lab"
        );
        assert!(validate_repo_slug("").is_err());
        assert!(validate_repo_slug("owner/repo").is_err());
        assert!(validate_repo_slug("bad slug/repo").is_err());
        assert!(validate_repo_slug("a/b/c").is_err());
    }

    #[test]
    fn renders_safe_shell_quoted_gh_command() {
        let ticket = DraftTicket {
            id: "T-01".to_string(),
            title: "Fix worker's panic on empty payload".to_string(),
            kind: TicketKind::Bug,
            priority: Priority::High,
            owner: Some("@jazz".to_string()),
            labels: vec!["bug".to_string(), "priority:high".to_string()],
            source_quote: "Worker panics on empty payload".to_string(),
            speaker: Some("Alex".to_string()),
            timestamp: Some("09:14".to_string()),
            acceptance_criteria: vec!["Add regression test".to_string()],
            body_markdown: "## Context\nReproduce empty payload.".to_string(),
            approved: true,
        };

        let cmd = render_gh_command("drjazz2099/rust-lab", &ticket);
        assert!(cmd.starts_with("gh issue create --repo 'drjazz2099/rust-lab'"));
        assert!(cmd.contains("worker'\"'\"'s panic"));
        assert!(cmd.contains("--label 'bug'"));
        assert!(cmd.contains("--body '## Context"));
    }
}
