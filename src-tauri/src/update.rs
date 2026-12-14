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

pub fn progress(dir: &Path) -> Progress {
    let phase = std::fs::read_to_string(dir.join("update.status")).map(|s| s.trim().to_string()).unwrap_or_default();
    let log = std::fs::read_to_string(dir.join("update.log")).unwrap_or_default();
    let log = if log.len() > 20_000 { log[log.len() - 20_000..].to_string() } else { log };
    // A leftover "building" with no helper is indistinguishable here, so the UI only polls after starting.
    Progress { phase: if phase.is_empty() { "idle".into() } else { phase }, log }
}

/// Tells the waiting helper to install: it only proceeds once this file exists and the launcher is gone.
pub fn approve(dir: &Path) -> Result<(), String> {
    std::fs::write(dir.join("update.go"), "go").map_err(|e| e.to_string())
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
        let script = dir.join("update.ps1");
        std::fs::write(&script, SCRIPT).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(dir.join("update.go"));
        std::fs::write(dir.join("update.status"), "building").map_err(|e| e.to_string())?;
        std::fs::write(dir.join("update.log"), "").map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
            .arg("-LauncherPid").arg(std::process::id().to_string())
            .arg("-Src").arg(&src)
            .arg("-Exe").arg(&exe)
            .arg("-Dir").arg(dir)
            .creation_flags(0x0000_0008 | 0x0000_0200 | 0x0800_0000 | 0x0100_0000)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start the update helper: {e}"))
    }
}
