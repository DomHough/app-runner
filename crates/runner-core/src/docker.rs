//! Docker helpers: compose-file detection, daemon status, Docker Desktop
//! start-up and `docker compose` up/stop. Everything shells out to the `docker`
//! CLI, so it works the same with Docker Desktop or any other engine.

use anyhow::{anyhow, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// File names `docker compose` itself looks for, in its order of preference.
pub const COMPOSE_FILES: [&str; 4] = ["compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"];

/// First compose file in `dir` (not searching parents or children).
pub fn compose_in(dir: &Path) -> Option<PathBuf> {
    COMPOSE_FILES.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// The compose file an app needs: the launch configuration's working folder
/// first, then the app root (monorepos usually keep one compose file at the top).
pub fn find_compose(app_root: &Path, work_dir: &Path) -> Option<PathBuf> {
    compose_in(work_dir).or_else(|| compose_in(app_root))
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DockerStatus {
    /// The daemon answers.
    Running,
    /// The CLI exists but the daemon does not answer (Docker Desktop closed).
    Stopped,
    /// No `docker` executable on PATH.
    Missing,
}

fn docker_cmd() -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new("docker");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Runs a command, giving up (and killing it) after `limit`.
fn run_limited(mut cmd: Command, limit: Duration) -> std::io::Result<bool> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

pub fn status() -> DockerStatus {
    let mut c = docker_cmd();
    c.args(["info", "--format", "{{.ServerVersion}}"]);
    match run_limited(c, Duration::from_secs(6)) {
        Ok(true) => DockerStatus::Running,
        Ok(false) => DockerStatus::Stopped,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DockerStatus::Missing,
        Err(_) => DockerStatus::Stopped,
    }
}

/// Where Docker Desktop lives on Windows (all-users install, then per-user).
fn desktop_exe() -> Option<PathBuf> {
    let rel = "Docker/Docker/Docker Desktop.exe";
    let machine = ["ProgramW6432", "ProgramFiles"].iter().filter_map(|v| std::env::var_os(v)).map(|b| PathBuf::from(b).join(rel));
    let user = std::env::var_os("LOCALAPPDATA").map(|b| PathBuf::from(b).join("Programs").join(rel));
    machine.chain(user).find(|p| p.is_file())
}

/// Launches Docker Desktop and returns immediately; poll [`status`] for readiness.
pub fn start_desktop() -> Result<()> {
    if cfg!(not(windows)) {
        return Err(anyhow!("Starting Docker is only supported on Windows (Docker Desktop)"));
    }
    let exe = desktop_exe().ok_or_else(|| anyhow!("Docker Desktop was not found. Install it from docker.com"))?;
    Command::new(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    Ok(())
}

fn compose(file: &Path, args: &[&str]) -> Result<std::process::Output> {
    let dir = file.parent().ok_or_else(|| anyhow!("bad compose path"))?;
    let name = file.file_name().ok_or_else(|| anyhow!("bad compose path"))?;
    let mut c = docker_cmd();
    c.current_dir(dir).arg("compose").arg("-f").arg(name).args(args);
    c.stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            anyhow!("docker was not found on PATH")
        } else {
            e.into()
        }
    })
}

fn text(out: &std::process::Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)).trim().to_string()
}

fn checked(out: std::process::Output) -> Result<String> {
    if out.status.success() {
        Ok(text(&out))
    } else {
        Err(anyhow!("{}", text(&out)))
    }
}

/// `docker compose up -d`; blocks until the services are started (may pull images).
pub fn up(file: &Path) -> Result<String> {
    checked(compose(file, &["up", "-d"])?)
}

/// `docker compose stop`: stops the containers but keeps them and their data.
pub fn stop(file: &Path) -> Result<String> {
    checked(compose(file, &["stop"])?)
}

/// Names of the services currently running for this compose file.
pub fn running_services(file: &Path) -> Vec<String> {
    compose(file, &["ps", "--services", "--status", "running"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_compose_in_work_dir_then_app_root() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("apps/api");
        std::fs::create_dir_all(&sub).unwrap();
        assert!(find_compose(root.path(), &sub).is_none());

        std::fs::write(root.path().join("docker-compose.yml"), "").unwrap();
        assert_eq!(find_compose(root.path(), &sub).unwrap(), root.path().join("docker-compose.yml"));

        std::fs::write(sub.join("compose.yaml"), "").unwrap();
        assert_eq!(find_compose(root.path(), &sub).unwrap(), sub.join("compose.yaml"));
    }
}
