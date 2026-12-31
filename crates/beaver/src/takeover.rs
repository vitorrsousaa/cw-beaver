//! Taking over a card by hand: opening its worktree in an editor or a
//! terminal on the machine running beaver. Programs are started directly with
//! the path as one argument, never through a shell. A terminal that has to run
//! something gets a script file, with every value quoted.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Editor,
    Terminal,
}

/// A program to start: arguments as given, and the directory to start in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
}

/// Headers a reverse proxy or tunnel adds: a request carrying one did not
/// start on this machine, even if its socket peer is loopback.
const FORWARD_HEADERS: [&str; 4] = [
    "x-forwarded-for",
    "forwarded",
    "cf-connecting-ip",
    "x-real-ip",
];

/// True when the request comes from this machine. A caller with no socket
/// (tests, `App::handle`) counts as local.
pub fn is_local(peer: Option<IpAddr>, headers: &HashMap<String, String>) -> bool {
    if FORWARD_HEADERS.iter().any(|h| headers.contains_key(*h)) {
        return false;
    }
    peer.is_none_or(|ip| ip.is_loopback())
}

/// Splits a configured command ("code -w") into program and arguments.
fn words(s: &str) -> Option<(String, Vec<String>)> {
    let mut it = s.split_whitespace().map(String::from);
    let program = it.next()?;
    Some((program, it.collect()))
}

/// The program and arguments that open `path` for `target`. `editor` is
/// `editor` from beaver.toml, `terminal` the optional `terminal`; `visual` and
/// `env_editor` are `$VISUAL` and `$EDITOR`; `os` is `std::env::consts::OS`.
pub fn spec(
    target: Target,
    path: &Path,
    editor: Option<&str>,
    terminal: Option<&str>,
    visual: Option<&str>,
    env_editor: Option<&str>,
    os: &str,
) -> Result<Spec> {
    let arg = path.display().to_string();
    match target {
        Target::Editor => {
            let chosen = [editor, visual, env_editor]
                .into_iter()
                .flatten()
                .find_map(words);
            let Some((program, mut args)) = chosen else {
                bail!("no editor: set `editor` in beaver.toml, or $VISUAL or $EDITOR");
            };
            args.push(arg);
            Ok(Spec {
                program,
                args,
                cwd: None,
            })
        }
        Target::Terminal => {
            if let Some((program, args)) = terminal.and_then(words) {
                return Ok(Spec {
                    program,
                    args,
                    cwd: Some(path.to_path_buf()),
                });
            }
            if os == "macos" {
                Ok(Spec {
                    program: "open".into(),
                    args: vec!["-a".into(), "Terminal".into(), arg],
                    cwd: None,
                })
            } else {
                Ok(Spec {
                    program: "x-terminal-emulator".into(),
                    args: Vec::new(),
                    cwd: Some(path.to_path_buf()),
                })
            }
        }
    }
}

/// `s` as one word of a POSIX shell, whatever it holds.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A script that starts `args` in `dir`.
pub fn script(dir: &Path, args: &[&str]) -> String {
    let words: Vec<String> = args.iter().map(|a| quoted(a)).collect();
    format!(
        "#!/bin/sh\ncd {} || exit 1\nexec {}\n",
        quoted(&dir.display().to_string()),
        words.join(" ")
    )
}

/// The program and arguments that run the script at `path` in a terminal
/// window. `terminal` and `os` are as in [`spec`].
pub fn script_spec(path: &Path, terminal: Option<&str>, os: &str) -> Spec {
    let (program, mut args) = terminal.and_then(words).unwrap_or_else(|| {
        if os == "macos" {
            ("open".into(), vec!["-a".into(), "Terminal".into()])
        } else {
            ("x-terminal-emulator".into(), vec!["-e".into()])
        }
    });
    args.push(path.display().to_string());
    Spec {
        program,
        args,
        cwd: None,
    }
}

/// Starts `spec` without waiting for it.
pub fn launch(spec: &Spec) -> Result<()> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = &spec.cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot start {}: {e}", spec.program))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_comes_from_config_then_visual_then_editor() {
        let p = Path::new("/work/my repo/it's \"x\"");
        let s = spec(
            Target::Editor,
            p,
            Some("code -w"),
            None,
            Some("v"),
            Some("e"),
            "linux",
        )
        .unwrap();
        assert_eq!(s.program, "code");
        assert_eq!(s.args, vec!["-w".to_string(), p.display().to_string()]);
        let s = spec(Target::Editor, p, None, None, Some("v"), Some("e"), "linux").unwrap();
        assert_eq!(s.program, "v");
        let s = spec(Target::Editor, p, None, None, None, Some("e"), "linux").unwrap();
        assert_eq!(s.program, "e");
        assert_eq!(s.args, vec![p.display().to_string()]);
        assert!(spec(Target::Editor, p, None, None, None, None, "linux").is_err());
    }

    #[test]
    fn the_terminal_uses_open_on_macos_and_the_emulator_elsewhere() {
        let p = Path::new("/work/my repo");
        let s = spec(Target::Terminal, p, None, None, None, None, "macos").unwrap();
        assert_eq!(s.program, "open");
        assert_eq!(s.args, vec!["-a", "Terminal", "/work/my repo"]);
        let s = spec(Target::Terminal, p, None, None, None, None, "linux").unwrap();
        assert_eq!(s.program, "x-terminal-emulator");
        assert!(s.args.is_empty());
        assert_eq!(s.cwd.as_deref(), Some(p));
        let s = spec(
            Target::Terminal,
            p,
            None,
            Some("kitty"),
            None,
            None,
            "linux",
        )
        .unwrap();
        assert_eq!(s.program, "kitty");
    }

    #[test]
    fn a_script_keeps_every_value_as_one_word() {
        let dir = tempfile::tempdir().unwrap();
        let odd = "it's $HOME `id` \"x\"; exit 3";
        let work = dir.path().join("my 'repo'");
        std::fs::create_dir(&work).unwrap();
        let text = script(&work, &["printf", "%s|", odd, "two\nlines"]);
        let out = Command::new("sh").arg("-c").arg(&text).output().unwrap();
        assert!(out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{odd}|two\nlines|")
        );

        let p = Path::new("/home/me/card.command");
        let s = script_spec(p, None, "macos");
        assert_eq!(s.program, "open");
        assert_eq!(s.args, vec!["-a", "Terminal", "/home/me/card.command"]);
        let s = script_spec(p, None, "linux");
        assert_eq!(s.program, "x-terminal-emulator");
        assert_eq!(s.args, vec!["-e", "/home/me/card.command"]);
        let s = script_spec(p, Some("open -a iTerm"), "macos");
        assert_eq!(s.args, vec!["-a", "iTerm", "/home/me/card.command"]);
    }

    #[test]
    fn only_this_machine_is_local() {
        let none = HashMap::new();
        assert!(is_local(None, &none));
        assert!(is_local(Some("127.0.0.1".parse().unwrap()), &none));
        assert!(is_local(Some("::1".parse().unwrap()), &none));
        assert!(!is_local(Some("10.0.0.5".parse().unwrap()), &none));
        let mut fwd = HashMap::new();
        fwd.insert("x-forwarded-for".to_string(), "1.2.3.4".to_string());
        assert!(!is_local(Some("127.0.0.1".parse().unwrap()), &fwd));
    }
}
