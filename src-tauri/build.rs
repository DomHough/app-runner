use std::process::Command;

fn main() {
    // Commit this build was made from; the launcher compares it with master to offer updates.
    println!("cargo:rerun-if-env-changed=APP_RUNNER_SHA");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    let sha = std::env::var("APP_RUNNER_SHA").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
        let out = Command::new("git").args(["rev-parse", "HEAD"]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    });
    println!("cargo:rustc-env=APP_RUNNER_BUILD_SHA={}", sha.unwrap_or_default());
    tauri_build::build()
}
