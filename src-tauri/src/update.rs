//! In-app update: compares the commit this launcher was built from with `master` on origin, and
//! runs a detached PowerShell helper (update.ps1) that pulls, builds, installs and relaunches.

use runner_core::git;
use serde::Serialize;
use std::path::{Path, PathBuf};

pub const BUILD_SHA: &str = env!("APP_RUNNER_BUILD_SHA");
const SCRIPT: &str = include_str!("update.ps1");

/// The source checkout this launcher was built from (baked in at compile time).
pub fn source_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().map(Path::to_path_buf).unwrap_or_default()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub error: Option<String>,
}

pub fn check() -> UpdateInfo {
    let current = BUILD_SHA.to_string();
    let src = source_dir();
    if current.is_empty() || !src.join(".git").exists() {
        return UpdateInfo { current, latest: None, available: false, error: Some("Source checkout not found on this machine".into()) };
    }
    match git::remote_head(&src, "master") {
        Ok(latest) => UpdateInfo { available: latest != current, latest: Some(latest), current, error: None },
        Err(e) => UpdateInfo { current, latest: None, available: false, error: Some(e) },
    }
}

#[derive(Serialize)]
pub struct Progress {
    /// idle | building | ready | installing | failed | done | cancelled | cancelled
    pub phase: String,
    pub log: String,
}

/// Set once this launcher process has started an update. The helper cancels itself when its
/// launcher exits, so a "building"/"ready" status left on disk by an earlier process is stale.
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn progress(dir: &Path) -> Progress {
    progress_with(dir, STARTED.load(std::sync::atomic::Ordering::SeqCst))
}

fn progress_with(dir: &Path, started: bool) -> Progress {
    let phase = std::fs::read_to_string(dir.join("update.status")).map(|s| s.trim().to_string()).unwrap_or_default();
    // The build tools write in the console code page, not necessarily UTF-8: decode leniently.
    let bytes = std::fs::read(dir.join("update.log")).unwrap_or_default();
    let mut log = strip_ansi(&String::from_utf8_lossy(&bytes));
    if let Some(helper) = std::fs::read(dir.join("update-helper.log")).ok().filter(|b| !b.is_empty()) {
        log.push_str("\n[helper] ");
        log.push_str(&String::from_utf8_lossy(&helper));
    }
    if log.len() > 20_000 {
        let mut cut = log.len() - 20_000;
        while !log.is_char_boundary(cut) {
            cut += 1;
        }
        log = log[cut..].to_string();
    }
    if !started && matches!(phase.as_str(), "building" | "ready") {
        return Progress { phase: "idle".into(), log: String::new() };
    }
    // A leftover "building" with no helper is indistinguishable here, so the UI only polls after starting.
    Progress { phase: if phase.is_empty() { "idle".into() } else { phase }, log }
}

/// Tells the waiting helper to install: it only proceeds once this file exists and the launcher is gone.
pub fn approve(dir: &Path) -> Result<(), String> {
    std::fs::write(dir.join("update.go"), "go").map_err(|e| e.to_string())
}

/// Removes ANSI escape sequences (colours, cursor moves) that the build tools emit.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                for n in it.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn start(dir: &Path) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = dir;
        Err("Updating is only supported on Windows".into())
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let src = source_dir();
        if !src.join(".git").exists() {
            return Err("Source checkout not found on this machine".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        STARTED.store(true, std::sync::atomic::Ordering::SeqCst);
        let script = dir.join("update.ps1");
        std::fs::write(&script, SCRIPT).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(dir.join("update.go"));
        std::fs::write(dir.join("update.status"), "building").map_err(|e| e.to_string())?;
        std::fs::write(dir.join("update.log"), "").map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let spawn = |flags: u32| -> std::io::Result<()> {
            let out = std::fs::File::create(dir.join("update-helper.log"))?;
            let err = out.try_clone()?;
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .arg("-LauncherPid").arg(std::process::id().to_string())
                .arg("-Src").arg(&src)
                .arg("-Exe").arg(&exe)
                .arg("-Dir").arg(dir)
                .stdin(std::process::Stdio::null())
                .stdout(out)
                .stderr(err)
                .creation_flags(flags)
                .spawn()
                .map(|_| ())
        };
        // CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW, plus CREATE_BREAKAWAY_FROM_JOB so the helper
        // outlives the launcher; some job setups refuse breakaway, so retry without it.
        // Not DETACHED_PROCESS: with it powershell.exe exits at once without running the script
        // (found on Windows: update.log stayed empty at "building"). A child process survives its
        // parent exiting anyway.
        let base = 0x0000_0200 | 0x0800_0000;
        spawn(base | 0x0100_0000)
            .or_else(|_| spawn(base))
            .map_err(|e| format!("could not start the update helper: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_keeps_text() {
        assert_eq!(strip_ansi("\u{1b}[32mok\u{1b}[0m done"), "ok done");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn progress_survives_non_utf8_log() {
        let d = std::env::temp_dir().join(format!("ar-upd-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("update.status"), "building").unwrap();
        std::fs::write(d.join("update.log"), b"line one\n\xe2\x94 bad byte \xff\nline three").unwrap();
        let p = progress_with(&d, true);
        assert_eq!(p.phase, "building");
        // a "building" left by an earlier launcher process is stale
        assert_eq!(progress_with(&d, false).phase, "idle");
        assert!(p.log.contains("line one") && p.log.contains("line three"));
        std::fs::remove_dir_all(&d).ok();
    }
}
