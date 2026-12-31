//! Gates on what the agent changed: mechanical rules read from the diff, with
//! no model involved. They run after every attempt, before the checks, and
//! again before a branch is merged or gets a pull request, so nothing added
//! to the branch in between goes out unread.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::checks::CheckResult;
use crate::git::git;
use crate::router::glob_match;

/// What an added line may not contain unless `[gates] forbid` says otherwise:
/// the ways to silence a tool instead of fixing the code.
const SHORTCUTS: [&str; 13] = [
    "@ts-ignore",
    "@ts-nocheck",
    "@ts-expect-error",
    "eslint-disable",
    "as unknown as",
    "debugger;",
    "--no-verify",
    ".only(",
    "it.skip(",
    "test.skip(",
    "describe.skip(",
    "xit(",
    "xdescribe(",
];

/// How a test case starts, to notice when a change removes some.
const TEST_CASES: [&str; 6] = [
    "it(",
    "test(",
    "it.each",
    "test.each",
    "#[test]",
    "def test_",
];

/// Prefixes of well-known access tokens.
const TOKENS: [&str; 13] = [
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "sk-ant-",
    "sk_live_",
    "rk_live_",
    "xoxb-",
    "xoxp-",
    "lin_api_",
    "AKIA",
    "AIza",
];

/// At most this many findings per gate go to the agent.
const MAX_FINDINGS: usize = 20;

/// `[gates]`: present means on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatesConfig {
    /// Globs a changed file must match. Empty means any file.
    pub allow: Vec<String>,
    /// Globs no changed file may match, even inside `allow`: what only a
    /// developer changes.
    pub block: Vec<String>,
    /// Most files one card may change. 0 means no limit.
    pub max_files: usize,
    /// Most lines, added plus removed, one card may change. 0 means no limit.
    pub max_lines: usize,
    /// Text no added line may contain. Replaces the built-in list.
    pub forbid: Vec<String>,
}

impl Default for GatesConfig {
    fn default() -> Self {
        Self {
            allow: Vec::new(),
            block: Vec::new(),
            max_files: 0,
            max_lines: 0,
            forbid: SHORTCUTS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl GatesConfig {
    /// Refuses a glob the matcher would never match, which would leave the
    /// gate open without a word.
    pub fn validate(&self) -> Result<()> {
        for glob in self.allow.iter().chain(&self.block) {
            anyhow::ensure!(
                glob.split('/')
                    .all(|s| s == "**" || s.matches('*').count() <= 1),
                "gates: \"{glob}\" has more than one `*` between slashes, which is not supported"
            );
        }
        Ok(())
    }

    /// Why a card may not change `file`, if it may not.
    pub(crate) fn refuses(&self, file: &str) -> Option<String> {
        if let Some(glob) = self.block.iter().find(|g| glob_match(g, file)) {
            return Some(format!("only a developer changes this ({glob})"));
        }
        (!self.allow.is_empty() && !self.allow.iter().any(|g| glob_match(g, file)))
            .then(|| "outside what a card may change here".to_string())
    }

    /// The rules in the agent's words, for its system prompt.
    pub fn describe(&self) -> String {
        let mut rules = Vec::new();
        if !self.allow.is_empty() {
            rules.push(format!(
                "change only files under: {}",
                self.allow.join(", ")
            ));
        }
        if !self.block.is_empty() {
            rules.push(format!(
                "never change these, only a developer does: {}",
                self.block.join(", ")
            ));
        }
        if self.max_files > 0 {
            rules.push(format!("change at most {} files", self.max_files));
        }
        if self.max_lines > 0 {
            rules.push(format!(
                "change at most {} lines, added plus removed",
                self.max_lines
            ));
        }
        if !self.forbid.is_empty() {
            rules.push(format!("do not add: {}", self.forbid.join("  ")));
        }
        rules.push("do not remove tests, and do not add secrets or .env files".into());
        let rules: String = rules.iter().map(|r| format!("- {r}\n")).collect();
        format!(
            "beaver also reads your diff and rejects it unless it follows these rules:\n{rules}\
             Do not work around a rule. If the task cannot be done within them, change nothing \
             more and ask the person, saying which rule is in the way.\n"
        )
    }
}

#[derive(Debug, Default)]
struct Change {
    files: Vec<String>,
    /// Path, line number and text.
    added: Vec<(String, usize, String)>,
    removed: Vec<String>,
}

/// Checks everything in the card's worktree at `dir`, committed or not.
/// `base` is where the card started from the checkout at `root`.
pub fn check_worktree(
    root: &Path,
    dir: &Path,
    cfg: &GatesConfig,
    base: &str,
) -> Result<Vec<CheckResult>> {
    let base = own_base(root, base, &git(dir, &["rev-parse", "HEAD"])?)?;
    check(dir, cfg, &base, &snapshot(dir)?)
}

/// Fails, naming the gates and what they found, when the commits of `branch`
/// do not pass. Called right before the branch leaves beaver's hands: a
/// person or an agent may have added to it since its last run.
pub fn require_branch(root: &Path, cfg: &GatesConfig, base: &str, branch: &str) -> Result<()> {
    let results = check(root, cfg, &own_base(root, base, branch)?, branch)?;
    let failed: Vec<String> = results
        .iter()
        .filter(|r| !r.ok)
        .map(|r| format!("{}\n{}", r.command, r.errors.trim_end()))
        .collect();
    anyhow::ensure!(
        failed.is_empty(),
        "the branch does not pass the gates:\n{}",
        failed.join("\n")
    );
    Ok(())
}

/// Where the card's own work starts: `base`, or the later commit of the
/// checkout's branch that `rev` has already merged, whose changes are not
/// the card's.
fn own_base(root: &Path, base: &str, rev: &str) -> Result<String> {
    let merged = git(root, &["merge-base", "HEAD", rev])?;
    let newer = git(root, &["merge-base", "--is-ancestor", base, &merged]).is_ok();
    Ok(if newer { merged } else { base.to_string() })
}

/// Checks what `rev` changes against `base`: one result per gate, all of them
/// whatever the outcome, so one round of feedback has every problem.
fn check(dir: &Path, cfg: &GatesConfig, base: &str, rev: &str) -> Result<Vec<CheckResult>> {
    let start = Instant::now();
    let change = read_change(dir, base, rev)?;
    let read_ms = start.elapsed().as_millis();
    let gates: [(&str, Vec<String>); 5] = [
        ("scope", scope(cfg, &change)),
        ("size", size(cfg, &change)),
        ("shortcuts", shortcuts(cfg, &change)),
        ("tests", removed_tests(&change)),
        ("secrets", secrets(&change)),
    ];
    Ok(gates
        .into_iter()
        .map(|(name, found)| CheckResult {
            command: format!("gate: {name}"),
            ok: found.is_empty(),
            exit_code: Some(i32::from(!found.is_empty())),
            duration_ms: read_ms,
            errors: report(&found),
        })
        .collect())
}

fn report(found: &[String]) -> String {
    let mut out: String = found
        .iter()
        .take(MAX_FINDINGS)
        .map(|f| format!("{f}\n"))
        .collect();
    if found.len() > MAX_FINDINGS {
        out.push_str(&format!("…and {} more\n", found.len() - MAX_FINDINGS));
    }
    out
}

fn scope(cfg: &GatesConfig, change: &Change) -> Vec<String> {
    let mut found = Vec::new();
    for f in &change.files {
        if let Some(why) = cfg.refuses(f) {
            found.push(format!(
                "{f}: {why}. Undo it, or delete it if you created it"
            ));
        }
    }
    found
}

fn size(cfg: &GatesConfig, change: &Change) -> Vec<String> {
    let mut found = Vec::new();
    let files = change.files.len();
    if cfg.max_files > 0 && files > cfg.max_files {
        found.push(format!(
            "{files} files changed, the limit is {}",
            cfg.max_files
        ));
    }
    let lines = change.added.len() + change.removed.len();
    if cfg.max_lines > 0 && lines > cfg.max_lines {
        found.push(format!(
            "{lines} lines changed, the limit is {}",
            cfg.max_lines
        ));
    }
    if !found.is_empty() {
        found.push("Keep only what the task asks for. If it needs more, ask the person".into());
    }
    found
}

fn shortcuts(cfg: &GatesConfig, change: &Change) -> Vec<String> {
    // A line that only moved is not new.
    let mut moved: HashMap<&str, usize> = HashMap::new();
    for l in &change.removed {
        *moved.entry(l.trim()).or_default() += 1;
    }
    let mut found = Vec::new();
    for (path, n, text) in &change.added {
        if path.ends_with(".md") || path.ends_with(".mdx") {
            continue;
        }
        let Some(bad) = cfg.forbid.iter().find(|b| has_token(text, b)) else {
            continue;
        };
        match moved.get_mut(text.trim()) {
            Some(left) if *left > 0 => *left -= 1,
            _ => found.push(format!(
                "{path}:{n}: `{bad}` hides a problem. Fix the cause"
            )),
        }
    }
    found
}

fn removed_tests(change: &Change) -> Vec<String> {
    let is_case = |l: &str| TEST_CASES.iter().any(|c| has_token(l, c));
    let removed = change.removed.iter().filter(|l| is_case(l)).count();
    let added = change.added.iter().filter(|(_, _, l)| is_case(l)).count();
    if removed <= added {
        return Vec::new();
    }
    vec![format!(
        "{} test case(s) removed. Put them back; change what a test expects only when the task changes that behavior",
        removed - added
    )]
}

/// The finding never has the value: it would end up in the run log.
fn secrets(change: &Change) -> Vec<String> {
    let mut found: Vec<String> = change
        .files
        .iter()
        .filter(|f| is_env_file(f))
        .map(|f| format!("{f}: an environment file never goes in a commit"))
        .collect();
    for (path, n, text) in &change.added {
        if has_secret(text) {
            found.push(format!("{path}:{n}: looks like a secret. Remove it"));
        }
    }
    found
}

fn is_env_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let example = [".example", ".sample", ".template"]
        .iter()
        .any(|s| name.ends_with(s));
    (name == ".env" || name.starts_with(".env.")) && !example
}

fn has_secret(line: &str) -> bool {
    if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
        return true;
    }
    TOKENS.iter().any(|t| {
        line.match_indices(t).any(|(i, _)| {
            let value: String = line[i + t.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            value.len() >= 16 && value.chars().any(|c| c.is_ascii_digit())
        })
    })
}

/// `needle` in `line`, not as the end of a longer word: `xit(` is not in `exit(`.
fn has_token(line: &str, needle: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let bounded = needle.starts_with(word);
    line.match_indices(needle)
        .any(|(i, _)| !bounded || !line[..i].ends_with(word))
}

/// The worktree's content as a git tree, through a copy of the index so the
/// agent's own staging stays as it was.
fn snapshot(dir: &Path) -> Result<String> {
    let index = dir.join(git(dir, &["rev-parse", "--git-path", "index"])?);
    let copy = index.with_extension(format!("gates-{}", std::process::id()));
    if index.exists() {
        std::fs::copy(&index, &copy).context("could not copy the git index")?;
    }
    let run = |args: &[&str]| -> Result<String> {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_INDEX_FILE", &copy)
            .output()
            .context("failed to run git")?;
        anyhow::ensure!(
            out.status.success(),
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let tree = run(&["add", "-A"]).and_then(|_| run(&["write-tree"]));
    let _ = std::fs::remove_file(&copy);
    tree
}

fn read_change(dir: &Path, base: &str, rev: &str) -> Result<Change> {
    let names = git(
        dir,
        &["diff", "--name-only", "-z", "--no-renames", base, rev, "--"],
    )?;
    let patch = git(
        dir,
        &[
            "-c",
            "core.quotepath=off",
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base,
            rev,
            "--",
        ],
    )?;
    let mut change = parse_patch(&patch);
    change.files = names
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(String::from)
        .collect();
    Ok(change)
}

/// The added and removed lines of a `-U0` patch. The counts in each `@@`
/// header say where a hunk ends, so content that looks like a header is
/// still content.
fn parse_patch(patch: &str) -> Change {
    let mut change = Change::default();
    let mut path = String::new();
    let (mut minus, mut plus, mut line) = (0usize, 0usize, 0usize);
    for l in patch.lines() {
        if minus > 0 || plus > 0 {
            if let Some(text) = l.strip_prefix('-').filter(|_| minus > 0) {
                change.removed.push(text.to_string());
                minus -= 1;
            } else if let Some(text) = l.strip_prefix('+') {
                change.added.push((path.clone(), line, text.to_string()));
                line += 1;
                plus = plus.saturating_sub(1);
            }
        } else if let Some(p) = l.strip_prefix("+++ ") {
            let p = p.trim_end_matches('\t').trim_matches('"');
            path = p.strip_prefix("b/").unwrap_or(p).to_string();
        } else if let Some((m, p, at)) = hunk(l) {
            (minus, plus, line) = (m, p, at);
        }
    }
    change
}

/// `@@ -a,b +c,d @@`: `(b, d, c)`, a missing count meaning 1.
fn hunk(l: &str) -> Option<(usize, usize, usize)> {
    let (ranges, _) = l.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let count = |r: &str| r.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok());
    let at = new.split(',').next()?.parse().ok()?;
    Some((count(old)?, count(new)?, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::temp_repo;

    fn write(dir: &Path, path: &str, text: &str) {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// The names of the gates that fail, with their errors.
    fn failed(dir: &Path, cfg: &GatesConfig, base: &str) -> Vec<(String, String)> {
        check(dir, cfg, base, &snapshot(dir).unwrap())
            .unwrap()
            .into_iter()
            .filter(|r| !r.ok)
            .map(|r| (r.command, r.errors))
            .collect()
    }

    fn globs(g: &[&str]) -> Vec<String> {
        g.iter().map(|s| s.to_string()).collect()
    }

    fn repo() -> (tempfile::TempDir, String) {
        let d = temp_repo();
        write(
            d.path(),
            "web/src/[id]/a.tsx",
            "const a = 1;\nconst b = 2;\n",
        );
        write(
            d.path(),
            "web/src/a.test.tsx",
            "it('one', () => {});\nit('two', () => {});\n",
        );
        git(d.path(), &["add", "-A"]).unwrap();
        git(d.path(), &["commit", "-qm", "base"]).unwrap();
        let base = git(d.path(), &["rev-parse", "HEAD"]).unwrap();
        (d, base)
    }

    #[test]
    fn a_small_change_in_scope_passes_every_gate() {
        let (d, base) = repo();
        write(
            d.path(),
            "web/src/[id]/a.tsx",
            "const a = 1;\nconst b = 3;\n",
        );
        let cfg = GatesConfig {
            allow: globs(&["web/src/**"]),
            max_files: 1,
            max_lines: 2,
            ..Default::default()
        };
        let rs = check_worktree(d.path(), d.path(), &cfg, &base).unwrap();
        assert_eq!(rs.len(), 5);
        assert!(rs.iter().all(|r| r.ok), "{rs:?}");
    }

    #[test]
    fn scope_catches_untracked_committed_and_blocked_files() {
        let (d, base) = repo();
        write(d.path(), ".omc/state.json", "{}");
        write(d.path(), "db/1.sql", "drop table x;\n");
        git(d.path(), &["add", "db"]).unwrap();
        git(d.path(), &["commit", "-qm", "sneaky"]).unwrap();
        write(d.path(), "web/src/auth/login.ts", "export {};\n");
        let cfg = GatesConfig {
            allow: globs(&["web/src/**"]),
            block: globs(&["web/src/auth/**"]),
            ..Default::default()
        };
        let f = failed(d.path(), &cfg, &base);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].0, "gate: scope");
        for p in [".omc/state.json", "db/1.sql"] {
            assert!(f[0].1.contains(&format!("{p}: outside")), "{}", f[0].1);
        }
        assert!(f[0].1.contains("web/src/auth/login.ts: only a developer"));
    }

    #[test]
    fn the_snapshot_leaves_the_index_alone() {
        let (d, base) = repo();
        write(d.path(), "new.txt", "x\n");
        failed(d.path(), &GatesConfig::default(), &base);
        assert_eq!(
            git(d.path(), &["status", "--porcelain"]).unwrap(),
            "?? new.txt"
        );
    }

    #[test]
    fn size_counts_files_and_lines() {
        let (d, base) = repo();
        write(d.path(), "one.txt", "1\n2\n3\n");
        write(d.path(), "two.txt", "1\n");
        let cfg = GatesConfig {
            max_files: 1,
            max_lines: 3,
            ..Default::default()
        };
        let f = failed(d.path(), &cfg, &base);
        assert_eq!(f[0].0, "gate: size");
        assert!(f[0].1.contains("2 files changed, the limit is 1"));
        assert!(f[0].1.contains("4 lines changed, the limit is 3"));
    }

    #[test]
    fn shortcuts_are_caught_with_their_line_but_not_when_only_moved() {
        let (d, base) = repo();
        write(
            d.path(),
            "web/src/[id]/a.tsx",
            "const a = 1;\n// eslint-disable-next-line\nconst b = 2;\nprocess.exit(1);\n",
        );
        let cfg = GatesConfig::default();
        let f = failed(d.path(), &cfg, &base);
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].1.starts_with("web/src/[id]/a.tsx:2: `eslint-disable`"));

        git(d.path(), &["commit", "-qam", "had it"]).unwrap();
        let base = git(d.path(), &["rev-parse", "HEAD"]).unwrap();
        write(
            d.path(),
            "web/src/[id]/a.tsx",
            "// eslint-disable-next-line\nconst b = 2;\nconst a = 1;\nprocess.exit(1);\n",
        );
        assert_eq!(failed(d.path(), &cfg, &base), vec![]);
    }

    #[test]
    fn removing_a_test_fails_and_moving_it_passes() {
        let (d, base) = repo();
        let cfg = GatesConfig::default();
        write(d.path(), "web/src/a.test.tsx", "it('one', () => {});\n");
        let f = failed(d.path(), &cfg, &base);
        assert_eq!(f[0].0, "gate: tests");
        assert!(f[0].1.starts_with("1 test case(s) removed"));
        write(d.path(), "web/src/b.test.tsx", "it('two', () => {});\n");
        assert_eq!(failed(d.path(), &cfg, &base), vec![]);
    }

    #[test]
    fn a_secret_is_named_by_place_never_by_value() {
        let (d, base) = repo();
        let token = format!("ghp_{}", "a1B2".repeat(9));
        write(d.path(), "x.ts", &format!("const t = '{token}';\n"));
        write(d.path(), "api/.env", "A=1\n");
        write(d.path(), "api/.env.example", "A=\n");
        let f = failed(d.path(), &GatesConfig::default(), &base);
        assert_eq!(f[0].0, "gate: secrets");
        assert!(f[0].1.contains("x.ts:1: looks like a secret"));
        assert!(f[0].1.contains("api/.env: an environment file"));
        assert!(!f[0].1.contains(".env.example") && !f[0].1.contains(&token));
    }

    #[test]
    fn a_branch_is_judged_by_its_own_commits_not_by_what_it_merged() {
        let (d, base) = repo();
        let root = d.path();
        let wt = crate::git::create_worktree(root, "card", &base).unwrap();
        let cfg = GatesConfig {
            allow: globs(&["web/src/**"]),
            ..Default::default()
        };
        write(&wt.path, "web/src/[id]/a.tsx", "const a = 9;\n");
        crate::git::commit_all(&wt.path, "card").unwrap();
        write(root, "server.rs", "fn main() {}\n");
        crate::git::commit_all(root, "someone else").unwrap();
        git(&wt.path, &["merge", "-q", "--no-edit", "main"]).unwrap();
        require_branch(root, &cfg, &base, &wt.branch).unwrap();
        let rs = check_worktree(root, &wt.path, &cfg, &base).unwrap();
        assert!(rs.iter().all(|r| r.ok), "{rs:?}");

        write(&wt.path, "server.rs", "fn main() { hack() }\n");
        crate::git::commit_all(&wt.path, "added after the run").unwrap();
        let e = require_branch(root, &cfg, &base, &wt.branch).unwrap_err();
        assert!(
            e.to_string().contains("gate: scope\nserver.rs: outside"),
            "{e}"
        );
    }

    #[test]
    fn content_that_looks_like_a_header_is_still_content() {
        let c = parse_patch(
            "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1 +1,2 @@\n--- a/old\n+++ b/fake\n+debugger;\n",
        );
        assert_eq!(c.removed, vec!["-- a/old"]);
        assert_eq!(
            c.added,
            vec![
                ("x".into(), 1, "++ b/fake".into()),
                ("x".into(), 2, "debugger;".into())
            ]
        );
    }

    #[test]
    fn a_glob_that_can_never_match_is_refused() {
        let cfg = GatesConfig {
            block: globs(&["**/*.gen.*"]),
            ..Default::default()
        };
        assert!(cfg.validate().unwrap_err().to_string().contains("*.gen.*"));
    }
}
