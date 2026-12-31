//! Conventional commits for a card (`[commit]`), and the pull request text
//! made from them. The agent proposes the type, subject and summary; beaver
//! writes the message, so the format never depends on the agent.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result};

use crate::board::Task;
use crate::checks::CheckResult;
use crate::config::CommitConfig;
use crate::git::git;

const COMMIT_MARKER: &str = "COMMIT:";
const SUMMARY_MARKER: &str = "SUMMARY:";
const TYPES: [&str; 11] = [
    "build", "chore", "ci", "docs", "feat", "fix", "perf", "refactor", "revert", "style", "test",
];
const MAX_HEADER: usize = 100;
const WRAP: usize = 72;

/// What the agent proposed for a commit.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    kind: String,
    subject: String,
    summary: String,
}

/// What the agent is told, for its system prompt.
pub fn describe() -> String {
    format!(
        "End your final message with these two lines, in English whatever the task's language:\n\
         {COMMIT_MARKER} <type>: <subject>\n\
         {SUMMARY_MARKER} <one or two sentences on what changes for the person using the product>\n\
         The type is one of {}: `feat` for something new, `fix` for something that was wrong, \
         a wording included. The subject says what the change does, starts with a lowercase \
         verb, is under 70 characters, and has no quotes and no final period. Describe \
         everything this branch changed, not only your last edit.\n",
        TYPES.join(", ")
    )
}

/// The proposal in the agent's final message: the last `COMMIT:` and
/// `SUMMARY:` lines.
pub fn parse(result: &str) -> Option<Proposal> {
    let last = |marker: &str| {
        result.lines().rev().find_map(|l| {
            l.trim()
                .trim_matches(['*', '`'])
                .strip_prefix(marker)
                .map(|r| r.trim().trim_matches(['*', '`']).trim().to_string())
        })
    };
    let (head, subject) = last(COMMIT_MARKER)?
        .split_once(':')
        .map(|(h, s)| (h.trim().to_string(), s.trim().to_string()))?;
    // A scope the agent wrote anyway is dropped: beaver knows the issue.
    let kind = match head.split_once('(') {
        Some((k, rest)) => format!("{k}{}", rest.split_once(')').map_or("", |(_, r)| r)),
        None => head,
    };
    Some(Proposal {
        kind,
        subject,
        summary: last(SUMMARY_MARKER).unwrap_or_default(),
    })
}

fn header(kind: &str, key: Option<&str>, subject: &str) -> String {
    match key {
        Some(k) => format!("{kind}({k}): {subject}"),
        None => format!("{kind}: {subject}"),
    }
}

/// The whole message: the header, then the summary wrapped as the body.
fn message(p: &Proposal, key: Option<&str>) -> String {
    let mut out = header(&p.kind, key, &p.subject);
    let mut line = String::new();
    let mut body: Vec<String> = Vec::new();
    // Some projects refuse a double quote anywhere in the message.
    for word in p.summary.replace('"', "'").split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > WRAP {
            body.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        body.push(line);
    }
    if !body.is_empty() {
        out.push_str("\n\n");
        out.push_str(&body.join("\n"));
    }
    out
}

fn problems(p: &Proposal, key: Option<&str>) -> Vec<String> {
    let mut found = Vec::new();
    if !TYPES.contains(&p.kind.as_str()) {
        found.push(format!(
            "the type \"{}\" is not one of {}",
            p.kind,
            TYPES.join(", ")
        ));
    }
    if p.subject.is_empty() {
        found.push("the subject is empty".into());
    }
    if p.subject.starts_with(char::is_uppercase) {
        found.push("the subject starts with a capital letter".into());
    }
    if p.subject.ends_with('.') {
        found.push("the subject ends with a period".into());
    }
    if p.subject.contains('"') {
        found.push("the subject has a double quote".into());
    }
    if !p.subject.is_ascii() {
        found.push("the subject is not in plain English: it has accents or symbols".into());
    }
    if header(&p.kind, key, &p.subject).chars().count() > MAX_HEADER {
        found.push(format!("the first line is over {MAX_HEADER} characters"));
    }
    found
}

/// The message for this change and the gate that judged it. The message is
/// only good for a commit when the gate passed.
pub fn gate(
    dir: &Path,
    cfg: &CommitConfig,
    key: Option<&str>,
    proposal: Option<&Proposal>,
) -> Result<(String, CheckResult)> {
    let start = Instant::now();
    let (text, mut found) = match proposal {
        Some(p) => (message(p, key), problems(p, key)),
        None => (
            String::new(),
            vec![format!(
                "your final message has no \"{COMMIT_MARKER} <type>: <subject>\" line"
            )],
        ),
    };
    if let (true, Some(cmd)) = (found.is_empty(), &cfg.check) {
        found.extend(run_check(dir, cmd, &text)?);
    }
    let errors = if found.is_empty() {
        String::new()
    } else {
        format!(
            "The commit message was refused:\n- {}\n{}",
            found.join("\n- "),
            describe()
        )
    };
    let result = CheckResult {
        command: "gate: commit".into(),
        ok: found.is_empty(),
        exit_code: Some(i32::from(!found.is_empty())),
        duration_ms: start.elapsed().as_millis(),
        errors,
    };
    Ok((text, result))
}

/// Runs the project's own rule on `text`; what it said when it refused.
fn run_check(dir: &Path, cmd: &str, text: &str) -> Result<Option<String>> {
    let mut child = Command::new("sh")
        .args(["-c", cmd])
        .current_dir(dir)
        .env("NO_COLOR", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run [commit] check `{cmd}`"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A check that never reads its input still gives its own verdict.
        let _ = stdin.write_all(format!("{text}\n").as_bytes());
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        return Ok(None);
    }
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(Some(format!(
        "`{cmd}` refused it: {}",
        crate::compress::compress(said.trim())
    )))
}

/// The message for changes a person made by hand on the card's branch.
pub fn by_hand(cfg: &CommitConfig, key: Option<&str>) -> String {
    if cfg.conventional {
        header("chore", key, "apply changes made by hand")
    } else {
        "beaver: changes by hand".into()
    }
}

/// Title and body of the card's pull request, from the commits on `branch`.
pub fn pull_request(root: &Path, t: &Task, base: &str, branch: &str) -> Result<(String, String)> {
    let range = format!("{base}..{branch}");
    let log = git(
        root,
        &[
            "log",
            "--reverse",
            "--no-merges",
            "--first-parent",
            "--format=%s%x1f%b%x1e",
            &range,
        ],
    )?;
    let commits: Vec<(&str, String)> = log
        .split('\u{1e}')
        .filter_map(|c| c.trim().split_once('\u{1f}'))
        .map(|(s, b)| (s, b.split_whitespace().collect::<Vec<_>>().join(" ")))
        .collect();
    let title = commits
        .first()
        .map_or_else(|| t.title.clone(), |(s, _)| s.to_string());
    // The last one describes the whole branch: see `describe`.
    let summary = commits
        .iter()
        .rev()
        .map(|(_, b)| b.as_str())
        .find(|b| !b.is_empty())
        .unwrap_or_else(|| plain(&title));
    let mut body = String::new();
    if let (Some(key), Some(url)) = (t.source.key(), &t.source.url) {
        body.push_str(&format!("## Task\n\n[{key}]({url})\n\n"));
    }
    body.push_str(&format!("## Summary\n\n{summary}\n\n## Changes\n\n"));
    for (s, _) in &commits {
        body.push_str(&format!("- {}\n", plain(s)));
    }
    let files = git(
        root,
        &["diff", "--name-only", &format!("{base}...{branch}")],
    )?;
    body.push_str("\nFiles:\n\n");
    for f in files.lines() {
        body.push_str(&format!("- `{f}`\n"));
    }
    Ok((title, body))
}

/// A header without its type and scope.
fn plain(header: &str) -> &str {
    header.split_once(": ").map_or(header, |(_, s)| s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Column, Source};

    fn said(text: &str) -> Proposal {
        parse(text).unwrap()
    }

    #[test]
    fn reads_the_last_proposal_and_drops_a_scope() {
        let p = said(
            "Pronto.\nCOMMIT: fix: old\n\n**COMMIT: feat(ABC-9): add the field**\n\
             SUMMARY: The form has a new field.",
        );
        assert_eq!(
            (p.kind.as_str(), p.subject.as_str()),
            ("feat", "add the field")
        );
        assert_eq!(p.summary, "The form has a new field.");
        assert_eq!(parse("Pronto, troquei o título."), None);
    }

    #[test]
    fn the_message_has_the_issue_as_scope_and_a_wrapped_body_without_quotes() {
        let p = said(&format!(
            "COMMIT: fix: rename the column\nSUMMARY: Says \"Statutory\" now {}",
            "word ".repeat(30)
        ));
        let m = message(&p, Some("CWS-12"));
        assert!(m.starts_with("fix(CWS-12): rename the column\n\nSays 'Statutory' now"));
        assert!(m.lines().all(|l| l.chars().count() <= WRAP), "{m}");
        assert_eq!(
            message(&said("COMMIT: fix: rename the column"), None),
            "fix: rename the column"
        );
    }

    #[test]
    fn the_gate_refuses_what_the_convention_refuses() {
        let d = tempfile::tempdir().unwrap();
        let cfg = CommitConfig::default();
        let verdict = |text: &str| {
            gate(d.path(), &cfg, Some("CWS-12"), parse(text).as_ref())
                .unwrap()
                .1
        };
        assert!(verdict("COMMIT: fix: rename the column").ok);
        for (text, why) in [
            ("nothing", "no \"COMMIT:"),
            ("COMMIT: update: rename the column", "not one of"),
            ("COMMIT: feat!: rename the column", "not one of"),
            ("COMMIT: fix: Rename the column", "capital"),
            ("COMMIT: fix: rename the column.", "period"),
            ("COMMIT: fix: rename the \"x\" column", "quote"),
            ("COMMIT: fix: troca o título", "English"),
            ("COMMIT: fix:", "empty"),
        ] {
            let r = verdict(text);
            assert!(!r.ok && r.errors.contains(why), "{text}: {}", r.errors);
        }
        let long = format!("COMMIT: fix: {}", "a".repeat(100));
        assert!(verdict(&long).errors.contains("over 100"));
    }

    #[test]
    fn the_projects_own_rule_has_the_last_word() {
        let d = tempfile::tempdir().unwrap();
        let cfg = CommitConfig {
            conventional: true,
            check: Some("grep -q CWS- || { echo wrong scope; exit 1; }".into()),
        };
        let p = said("COMMIT: fix: rename the column");
        assert!(gate(d.path(), &cfg, Some("CWS-1"), Some(&p)).unwrap().1.ok);
        let r = gate(d.path(), &cfg, Some("INV-1"), Some(&p)).unwrap().1;
        assert!(!r.ok && r.errors.contains("wrong scope"), "{}", r.errors);
    }

    #[test]
    fn the_pull_request_text_comes_from_the_commits() {
        let d = crate::git::tests::temp_repo();
        let r = d.path();
        let base = crate::git::head(r).unwrap();
        git(r, &["checkout", "-q", "-b", "CWS-12"]).unwrap();
        std::fs::write(r.join("a.txt"), "x").unwrap();
        let p = said("COMMIT: fix: rename the column\nSUMMARY: The list has the full name.");
        crate::git::commit_all(r, &message(&p, Some("CWS-12"))).unwrap();
        let mut t = Task::new("p", "Rename", "corpo", Column::Review, 1.0);
        t.source = Source {
            kind: "linear".into(),
            external_id: Some("x".into()),
            identifier: Some("CWS-12".into()),
            url: Some("https://linear.app/a/issue/CWS-12".into()),
        };
        let (title, body) = pull_request(r, &t, &base, "CWS-12").unwrap();
        assert_eq!(title, "fix(CWS-12): rename the column");
        assert_eq!(
            body,
            "## Task\n\n[CWS-12](https://linear.app/a/issue/CWS-12)\n\n\
             ## Summary\n\nThe list has the full name.\n\n\
             ## Changes\n\n- rename the column\n\nFiles:\n\n- `a.txt`\n"
        );
    }
}
