//! Installing `beaver serve` as an OS-managed background service: a launchd
//! agent on macOS, a systemd user unit on Linux. Both start `beaver` at
//! login/boot and restart it on crash, with its output at
//! `<beaver home>/serve.log`.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};

use crate::{git, update, versions};

const LABEL: &str = "com.beaver.beaver";
const PLIST_TEMPLATE: &str = include_str!("../../../packaging/beaver.plist.template");
const SYSTEMD_TEMPLATE: &str = include_str!("../../../packaging/beaver.service.template");

/// The user's home directory (`$HOME`), for where OS service files live.
/// Distinct from [`crate::projects::home`] (`~/.beaver`, beaver's own data).
pub fn user_home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is not set"))
}

pub fn log_path(beaver_home: &Path) -> PathBuf {
    beaver_home.join("serve.log")
}

pub fn plist_path(user_home: &Path) -> PathBuf {
    user_home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

pub fn systemd_unit_path(user_home: &Path) -> PathBuf {
    user_home.join(".config/systemd/user/beaver.service")
}

/// `PATH` plus the common install locations for `claude`, since launchd and
/// systemd user services start with a much shorter `PATH` than a login shell.
fn wide_path() -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    wide_path_from(&current, &home)
}

fn wide_path_from(current: &OsStr, home: &Path) -> OsString {
    let extra = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        home.join(".cargo/bin"),
        home.join(".local/bin"),
    ];
    let mut seen = HashSet::new();
    let dirs: Vec<PathBuf> = std::env::split_paths(current)
        .chain(extra)
        .filter(|d| seen.insert(d.clone()))
        .collect();
    std::env::join_paths(dirs).unwrap_or_else(|_| current.to_os_string())
}

fn render(template: &str, bin: &Path, home: &Path, log: &Path, path_env: &str) -> String {
    template
        .replace("__BEAVER_BIN__", &bin.to_string_lossy())
        .replace("__BEAVER_HOME__", &home.to_string_lossy())
        .replace("__BEAVER_LOG__", &log.to_string_lossy())
        .replace("__BEAVER_PATH__", path_env)
}

pub fn render_plist(bin: &Path, home: &Path, log: &Path, path_env: &str) -> String {
    render(PLIST_TEMPLATE, bin, home, log, path_env)
}

pub fn render_systemd_unit(bin: &Path, home: &Path, log: &Path, path_env: &str) -> String {
    render(SYSTEMD_TEMPLATE, bin, home, log, path_env)
}

fn create_parent(path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// The service runs the installed `current` binary, never the checkout's
/// build. With nothing installed yet, installs the running binary (and the
/// web app of its checkout, if any) as the first version.
fn ensure_installed(beaver_home: &Path) -> Result<()> {
    let src = update::Source::of_this_binary();
    if let Some(src) = &src {
        versions::record_source(beaver_home, &src.repo)?;
    }
    if versions::current_binary(beaver_home).is_file() {
        return Ok(());
    }
    let exe = std::env::current_exe().context("current_exe")?;
    let version = match &src {
        Some(s) => git::head(&s.repo).unwrap_or_else(|_| "initial".into()),
        None => "initial".into(),
    };
    let web_dist = src
        .as_ref()
        .map(|s| s.repo.join("web/dist"))
        .filter(|d| d.is_dir());
    versions::install_current(
        beaver_home,
        &version,
        &versions::Artifact {
            binary: exe,
            web_dist,
        },
    )
}

/// Restarts the installed service so it runs whatever `current` is now.
/// Returns false when no service is installed.
pub fn restart(user_home: &Path) -> Result<bool> {
    if cfg!(target_os = "macos") {
        let path = plist_path(user_home);
        if !path.exists() {
            return Ok(false);
        }
        let _ = run(Command::new("launchctl").args(["unload", &path.to_string_lossy()]));
        run(Command::new("launchctl").args(["load", "-w", &path.to_string_lossy()]))?;
        Ok(true)
    } else if cfg!(target_os = "linux") {
        if !systemd_unit_path(user_home).exists() {
            return Ok(false);
        }
        run(Command::new("systemctl").args(["--user", "restart", "beaver.service"]))?;
        Ok(true)
    } else {
        bail!("beaver service is supported on macOS and Linux only")
    }
}

/// Writes the service file and registers it with launchd (macOS) or systemd
/// (Linux), so `beaver serve` starts now and on every login/boot.
pub fn install(user_home: &Path, beaver_home: &Path) -> Result<()> {
    ensure_installed(beaver_home)?;
    let bin = versions::current_binary(beaver_home);
    let log = log_path(beaver_home);
    create_parent(&log)?;
    let path_env = wide_path().to_string_lossy().into_owned();

    if cfg!(target_os = "macos") {
        let path = plist_path(user_home);
        create_parent(&path)?;
        std::fs::write(&path, render_plist(&bin, beaver_home, &log, &path_env))?;
        // Ignore failure: nothing is loaded yet on a first install.
        let _ = run(Command::new("launchctl").args(["unload", &path.to_string_lossy()]));
        run(Command::new("launchctl").args(["load", "-w", &path.to_string_lossy()]))
    } else if cfg!(target_os = "linux") {
        let path = systemd_unit_path(user_home);
        create_parent(&path)?;
        std::fs::write(
            &path,
            render_systemd_unit(&bin, beaver_home, &log, &path_env),
        )?;
        run(Command::new("systemctl").args(["--user", "daemon-reload"]))?;
        run(Command::new("systemctl").args(["--user", "enable", "--now", "beaver.service"]))
    } else {
        bail!("beaver service is supported on macOS and Linux only")
    }
}

/// Stops the service and removes its file. Leaves no running process.
pub fn uninstall(user_home: &Path) -> Result<()> {
    if cfg!(target_os = "macos") {
        let path = plist_path(user_home);
        let _ = run(Command::new("launchctl").args(["unload", &path.to_string_lossy()]));
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    } else if cfg!(target_os = "linux") {
        let _ =
            run(Command::new("systemctl").args(["--user", "disable", "--now", "beaver.service"]));
        let _ = run(Command::new("systemctl").args(["--user", "daemon-reload"]));
        let path = systemd_unit_path(user_home);
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    } else {
        bail!("beaver service is supported on macOS and Linux only")
    }
}

fn run(c: &mut Command) -> Result<()> {
    let what = format!("{:?}", c.get_program());
    let out = c.output().with_context(|| format!("cannot start {what}"))?;
    if !out.status.success() {
        bail!(
            "{} {}\n{}{}",
            what.trim_matches('"'),
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_fill_in_every_placeholder() {
        let bin = Path::new("/usr/local/bin/beaver");
        let home = Path::new("/Users/me/.beaver");
        let log = log_path(home);
        let plist = render_plist(bin, home, &log, "/usr/bin:/bin");
        assert!(plist.contains("/usr/local/bin/beaver"));
        assert!(plist.contains("/Users/me/.beaver"));
        assert!(plist.contains("/Users/me/.beaver/serve.log"));
        assert!(plist.contains("/usr/bin:/bin"));
        assert!(!plist.contains("__BEAVER_"));

        let unit = render_systemd_unit(bin, home, &log, "/usr/bin:/bin");
        assert!(unit.contains("/usr/local/bin/beaver serve"));
        assert!(unit.contains("Restart=on-failure"));
        assert!(!unit.contains("__BEAVER_"));
    }

    #[test]
    fn the_service_runs_the_installed_current_binary() {
        let home = Path::new("/Users/me/.beaver");
        let bin = versions::current_binary(home);
        assert_eq!(bin, home.join("bin/current/beaver"));
        let log = log_path(home);
        let plist = render_plist(&bin, home, &log, "/usr/bin");
        assert!(plist.contains("<string>/Users/me/.beaver/bin/current/beaver</string>"));
        assert!(!plist.contains("target/"));
        let unit = render_systemd_unit(&bin, home, &log, "/usr/bin");
        assert!(unit.contains("ExecStart=/Users/me/.beaver/bin/current/beaver serve"));
    }

    #[test]
    fn service_paths_sit_under_the_users_home() {
        let home = Path::new("/Users/me");
        assert_eq!(
            plist_path(home),
            home.join("Library/LaunchAgents/com.beaver.beaver.plist")
        );
        assert_eq!(
            systemd_unit_path(home),
            home.join(".config/systemd/user/beaver.service")
        );
        assert_eq!(log_path(home), home.join("serve.log"));
    }

    #[test]
    fn wide_path_adds_common_dirs_without_duplicates() {
        let current = std::env::join_paths(["/usr/bin", "/opt/homebrew/bin"]).unwrap();
        let p = wide_path_from(&current, Path::new("/Users/me"));
        let dirs: Vec<PathBuf> = std::env::split_paths(&p).collect();
        assert_eq!(
            dirs.iter()
                .filter(|d| *d == Path::new("/opt/homebrew/bin"))
                .count(),
            1
        );
        assert!(dirs.contains(&PathBuf::from("/usr/local/bin")));
        assert!(dirs.contains(&PathBuf::from("/Users/me/.cargo/bin")));
    }
}
