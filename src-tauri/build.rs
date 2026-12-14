use std::process::Command;

fn main() {
    // Commit this build was made from; the launcher compares it with master to offer updates.
    println!("cargo:rerun-if-env-changed=APP_RUNNER_SHA");
    // Watching a path that never exists makes cargo rerun this script on every build, so the SHA
    // always matches HEAD (.git/HEAD alone doesn't change when the branch ref moves on a pull).
    // The crate only recompiles when the resulting value differs.
    println!("cargo:rerun-if-changed=.always-rerun-for-git-sha");
    let sha = std::env::var("APP_RUNNER_SHA").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
        let out = Command::new("git").args(["rev-parse", "HEAD"]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    });
    println!("cargo:rustc-env=APP_RUNNER_BUILD_SHA={}", sha.unwrap_or_default());
    tauri_build::build()
}
