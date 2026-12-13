//! Git status of an app folder: current branch and how it compares to its
//! upstream. Shells out to the `git` CLI; every call has a time limit and
//! never prompts, so a slow remote or a credential prompt cannot hang anything.

use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GitState {
    /// The folder is inside a git work tree.
    Ok,
    /// The folder is not under git.
    NotRepo,
    /// No `git` executable on PATH.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitInfo {
    pub state: GitState,
    /// Branch name, or the short commit hash when HEAD is detached.
    pub branch: Option<String>,
    pub detached: bool,
    /// e.g. `origin/main`; `None` when the branch tracks nothing.
    pub upstream: Option<String>,
    /// Commits here that the upstream lacks.
    pub ahead: u32,
    /// Commits upstream that are not here yet.
    pub behind: u32,
    /// Uncommitted changes in the work tree.
    pub dirty: bool,
    /// A fetch was requested but failed or timed out (offline, auth...); counts may be stale.
    pub fetch_failed: bool,
}

impl GitInfo {
    fn empty(state: GitState) -> Self {
        GitInfo { state, branch: None, detached: false, upstream: None, ahead: 0, behind: 0, dirty: false, fetch_failed: false }
    }
}

enum Out {
    Done { ok: bool, stdout: String },
    NotFound,
    TimedOut,
}

fn git(dir: &Path, args: &[&str], limit: Duration) -> Out {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args);
    c.env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = match c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Out::NotFound,
        Err(_) => return Out::Done { ok: false, stdout: String::new() },
    };
    // Drain stdout on a thread so a large output cannot block the child.
    let mut pipe = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(p) = pipe.as_mut() {
            let _ = std::io::Read::read_to_string(p, &mut s);
        }
        s
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Out::Done { ok: st.success(), stdout: reader.join().unwrap_or_default() },
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Out::TimedOut;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => return Out::Done { ok: false, stdout: String::new() },
        }
    }
}

fn ok_text(dir: &Path, args: &[&str]) -> Option<String> {
    match git(dir, args, Duration::from_secs(5)) {
        Out::Done { ok: true, stdout } => Some(stdout.trim().to_string()),
        _ => None,
    }
}

/// Parses `git rev-list --left-right --count HEAD...@{u}` output into (ahead, behind).
fn parse_counts(s: &str) -> (u32, u32) {
    let mut it = s.split_whitespace().filter_map(|n| n.parse().ok());
    (it.next().unwrap_or(0), it.next().unwrap_or(0))
}

/// Status of the repository containing `dir`. With `fetch`, contacts the
/// remote first (at most `fetch_limit`) so the counts are current.
pub fn status(dir: &Path, fetch: bool, fetch_limit: Duration) -> GitInfo {
    match git(dir, &["rev-parse", "--is-inside-work-tree"], Duration::from_secs(5)) {
        Out::NotFound => return GitInfo::empty(GitState::Missing),
        Out::Done { ok: true, ref stdout } if stdout.trim() == "true" => {}
        _ => return GitInfo::empty(GitState::NotRepo),
    }
    let mut info = GitInfo::empty(GitState::Ok);
    match ok_text(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty()) {
        Some(b) => info.branch = Some(b),
        None => {
            // Detached HEAD, or a fresh repo with no commits yet.
            info.detached = true;
            info.branch = ok_text(dir, &["rev-parse", "--short", "HEAD"]).filter(|h| !h.is_empty());
        }
    }
    info.dirty = ok_text(dir, &["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.is_empty()).unwrap_or(false);

    if fetch {
        info.fetch_failed = !matches!(git(dir, &["fetch", "--quiet"], fetch_limit), Out::Done { ok: true, .. });
    }
    if !info.detached {
        info.upstream = ok_text(dir, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).filter(|u| !u.is_empty());
        if info.upstream.is_some() {
            if let Some(c) = ok_text(dir, &["rev-list", "--left-right", "--count", "HEAD...@{u}"]) {
                (info.ahead, info.behind) = parse_counts(&c);
            }
        }
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success();
        assert!(ok, "git {args:?} failed");
    }

    fn commit(dir: &Path, name: &str) {
        std::fs::write(dir.join(name), name).unwrap();
        run(dir, &["add", "."]);
        run(dir, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", name]);
    }

    #[test]
    fn counts_parse() {
        assert_eq!(parse_counts("2\t5\n"), (2, 5));
        assert_eq!(parse_counts(""), (0, 0));
    }

    #[test]
    fn not_a_repo() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(status(d.path(), false, Duration::from_secs(5)).state, GitState::NotRepo);
    }

    #[test]
    fn tracks_upstream_ahead_behind_and_detached() {
        let t = tempfile::tempdir().unwrap();
        let origin = t.path().join("origin.git");
        let a = t.path().join("a");
        let b = t.path().join("b");
        std::fs::create_dir_all(&a).unwrap();
        run(t.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        run(&a, &["init", "-q", "-b", "main"]);
        commit(&a, "one");
        run(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run(&a, &["push", "-q", "-u", "origin", "main"]);
        run(t.path(), &["clone", "-q", origin.to_str().unwrap(), b.to_str().unwrap()]);

        let lim = Duration::from_secs(20);
        let i = status(&b, true, lim);
        assert_eq!((i.branch.as_deref(), i.upstream.as_deref(), i.ahead, i.behind), (Some("main"), Some("origin/main"), 0, 0));

        commit(&a, "two");
        run(&a, &["push", "-q"]);
        assert_eq!(status(&b, false, lim).behind, 0, "no fetch, no news");
        let i = status(&b, true, lim);
        assert_eq!((i.ahead, i.behind, i.fetch_failed), (0, 1, false));

        commit(&b, "local");
        let i = status(&b, false, lim);
        assert_eq!((i.ahead, i.behind), (1, 1));

        run(&b, &["checkout", "-q", "--detach"]);
        let i = status(&b, false, lim);
        assert!(i.detached && i.upstream.is_none());

        run(&b, &["checkout", "-q", "-b", "local-only"]);
        let i = status(&b, false, lim);
        assert!(i.upstream.is_none() && !i.detached);
    }
}
