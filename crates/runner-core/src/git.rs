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
    Done { ok: bool, stdout: String, stderr: String },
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
    let mut child = match c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
        Ok(ch) => ch,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Out::NotFound,
        Err(_) => return Out::Done { ok: false, stdout: String::new(), stderr: String::new() },
    };
    // Drain stdout on a thread so a large output cannot block the child.
    fn drain<R: std::io::Read + Send + 'static>(mut pipe: Option<R>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(p) = pipe.as_mut() {
                let _ = std::io::Read::read_to_string(p, &mut s);
            }
            s
        })
    }
    let reader = drain(child.stdout.take());
    let err_reader = drain(child.stderr.take());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                return Out::Done { ok: st.success(), stdout: reader.join().unwrap_or_default(), stderr: err_reader.join().unwrap_or_default() }
            }
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Out::TimedOut;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => return Out::Done { ok: false, stdout: String::new(), stderr: String::new() },
        }
    }
}

fn ok_text(dir: &Path, args: &[&str]) -> Option<String> {
    match git(dir, args, Duration::from_secs(5)) {
        Out::Done { ok: true, stdout, .. } => Some(stdout.trim().to_string()),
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
        Out::Done { ok: true, ref stdout, .. } if stdout.trim() == "true" => {}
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
    info.dirty = !changed_files(dir).is_empty();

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

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Branches {
    pub current: Option<String>,
    /// Local branch names.
    pub local: Vec<String>,
    /// Remote-only branches (no local branch of that name), e.g. `origin/feature`.
    pub remote: Vec<String>,
}

fn lines(s: &str) -> Vec<String> {
    s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

pub fn branches(dir: &Path) -> Branches {
    let local = lines(&ok_text(dir, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).unwrap_or_default());
    let remote = lines(&ok_text(dir, &["for-each-ref", "--format=%(refname:short)", "refs/remotes"]).unwrap_or_default())
        .into_iter()
        .filter(|r| !r.ends_with("/HEAD") && r.contains('/'))
        .filter(|r| !local.contains(&r.split_once('/').unwrap().1.to_string()))
        .collect();
    let current = ok_text(dir, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| !b.is_empty());
    Branches { current, local, remote }
}

/// Tracked files whose content really differs from HEAD (staged or not).
/// Matches what would block a pull or checkout, so it ignores untracked files,
/// submodule state, file-mode bits and CR/LF-only differences (a Windows checkout
/// without autocrlf shows every file as modified in `git status`), and refreshes
/// the index first so stale stat data cannot report phantom changes.
fn changed_files(dir: &Path) -> Vec<String> {
    let _ = git(dir, &["update-index", "-q", "--refresh"], Duration::from_secs(20));
    let args = ["-c", "core.filemode=false", "diff", "HEAD", "--numstat", "-z", "--no-renames", "--ignore-submodules=all", "--ignore-cr-at-eol"];
    match git(dir, &args, Duration::from_secs(20)) {
        Out::Done { ok: true, stdout, .. } => parse_numstat_z(&stdout),
        _ => Vec::new(),
    }
}

/// Paths from `git diff --numstat -z --no-renames` output (`added\tdeleted\tpath\0` records).
fn parse_numstat_z(s: &str) -> Vec<String> {
    s.split('\0').filter(|r| !r.is_empty()).filter_map(|r| r.splitn(3, '\t').nth(2)).map(str::to_string).collect()
}

fn describe_changes(files: &[String]) -> String {
    const MAX: usize = 5;
    let mut shown = files.iter().take(MAX).cloned().collect::<Vec<_>>().join(", ");
    if files.len() > MAX {
        shown.push_str(&format!(" and {} more", files.len() - MAX));
    }
    shown
}

fn failure(out: Out, what: &str) -> String {
    match out {
        Out::NotFound => "git is not installed".into(),
        Out::TimedOut => format!("{what} timed out"),
        Out::Done { stderr, stdout, .. } => {
            let msg = if stderr.trim().is_empty() { stdout } else { stderr };
            let msg = msg.trim();
            if msg.is_empty() { format!("{what} failed") } else { msg.to_string() }
        }
    }
}

/// Commit sha that `branch` points to on the `origin` remote (one `ls-remote`, no local fetch).
pub fn remote_head(dir: &Path, branch: &str) -> Result<String, String> {
    let r = format!("refs/heads/{branch}");
    match git(dir, &["ls-remote", "origin", &r], Duration::from_secs(20)) {
        Out::Done { ok: true, stdout, .. } => stdout
            .split_whitespace()
            .next()
            .map(str::to_string)
            .ok_or_else(|| format!("origin has no branch {branch}")),
        o => Err(failure(o, "ls-remote")),
    }
}

/// Switches branch. A remote-only name like `origin/feature` creates a tracking branch.
/// Refuses when there are uncommitted changes to tracked files.
pub fn checkout(dir: &Path, branch: &str) -> Result<(), String> {
    if branch.starts_with('-') {
        return Err("invalid branch name".into());
    }
    let files = changed_files(dir);
    if !files.is_empty() {
        return Err(format!("You have uncommitted changes ({}). Commit or stash them before switching branches.", describe_changes(&files)));
    }
    let b = branches(dir);
    let out = if b.remote.iter().any(|r| r == branch) {
        let local = branch.split_once('/').map(|x| x.1).unwrap_or(branch);
        git(dir, &["checkout", "--track", "-b", local, branch], Duration::from_secs(60))
    } else if b.local.iter().any(|l| l == branch) {
        git(dir, &["checkout", branch], Duration::from_secs(60))
    } else {
        return Err(format!("unknown branch {branch}"));
    };
    match out {
        Out::Done { ok: true, .. } => Ok(()),
        o => Err(failure(o, "checkout")),
    }
}

fn names_z(dir: &Path, args: &[&str]) -> Vec<String> {
    match git(dir, args, Duration::from_secs(20)) {
        Out::Done { ok: true, stdout, .. } => stdout.split('\0').filter(|r| !r.is_empty()).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// Whether `path` matches one of the glob patterns (`*` and `?`). A pattern without a `/`
/// is matched against the file name, so `*.gen.ts` covers every folder.
pub fn is_generated(path: &str, patterns: &[String]) -> bool {
    let path = path.replace('\\', "/");
    let name = path.rsplit('/').next().unwrap_or(&path);
    patterns.iter().any(|p| {
        let p = p.trim();
        !p.is_empty() && glob(p.as_bytes(), if p.contains('/') { path.as_bytes() } else { name.as_bytes() })
    })
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| glob(rest, &s[i..])),
        Some((b'?', rest)) => !s.is_empty() && glob(rest, &s[1..]),
        Some((c, rest)) => s.first() == Some(c) && glob(rest, &s[1..]),
    }
}

/// Pathspec for a name git reported: those are relative to the repository root, while the app
/// folder may be a subfolder of it.
fn top(file: &str) -> String {
    format!(":(top,literal){file}")
}

/// Runs a git command over a set of repository files.
fn git_files(dir: &Path, args: &[&str], files: &[String], what: &str) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let specs: Vec<String> = files.iter().map(|f| top(f)).collect();
    let mut all = args.to_vec();
    all.push("--");
    all.extend(specs.iter().map(String::as_str));
    match git(dir, &all, Duration::from_secs(60)) {
        Out::Done { ok: true, .. } => Ok(()),
        o => Err(failure(o, what)),
    }
}

/// File names from git's "Your local changes to the following files would be overwritten" message.
fn overwritten_files(msg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut on = false;
    for l in msg.lines() {
        if l.contains("would be overwritten") {
            on = true;
        } else if on && (l.starts_with('\t') || l.starts_with("    ")) {
            out.push(l.trim().to_string());
        } else if on {
            on = false;
        }
    }
    out
}

/// Fast-forward pull of the current branch; never creates merge commits or rebases.
///
/// Local state is handled so git does not abort with "would be overwritten":
/// * generated files (e.g. routeTree.gen.ts) take the incoming version. A running dev server
///   rewrites them the moment they change, so restoring them before the merge cannot work. Instead
///   the incoming version is staged: git then has nothing to do for that path and never looks at
///   the work-tree copy, however often it is rewritten;
/// * files that differ from HEAD only in line endings are reset when the incoming commits touch
///   them (nothing of value is lost);
/// * real local edits to files the pull also changes are stashed, the pull is done and the edits
///   are re-applied. If re-applying conflicts, the edits stay safe in the stash and the message
///   names the files.
/// Real uncommitted work is never discarded.
pub fn pull_ff(dir: &Path, generated: &[String]) -> Result<String, String> {
    // Bring in the new commits first so we know which files the pull will touch.
    if let Out::Done { ok: false, .. } | Out::TimedOut = git(dir, &["fetch", "--quiet"], Duration::from_secs(60)) {
        return Err("Could not reach the remote (fetch failed).".into());
    }
    // Nothing to fast-forward to (no upstream, diverged, or already up to date): git says which.
    let can_ff = matches!(git(dir, &["merge-base", "--is-ancestor", "HEAD", "@{u}"], Duration::from_secs(20)), Out::Done { ok: true, .. });
    let incoming = names_z(dir, &["diff", "--name-only", "-z", "--no-renames", "HEAD", "@{u}"]);
    if !can_ff || incoming.is_empty() {
        return match git(dir, &["pull", "--ff-only"], Duration::from_secs(90)) {
            Out::Done { ok: true, stdout, .. } => Ok(stdout.trim().to_string()),
            o => Err(failure(o, "pull")),
        };
    }

    let (gen, rest): (Vec<String>, Vec<String>) = incoming.into_iter().partition(|f| is_generated(f, generated));
    // Unstage any local version first, so it cannot end up in the stash below.
    git_files(dir, &["reset", "-q", "HEAD"], &gen, "unstaging generated files")?;
    let real = changed_files(dir);
    let raw = names_z(dir, &["-c", "core.filemode=false", "diff", "--name-only", "-z", "--no-renames", "--ignore-submodules=all", "HEAD"]);
    // Dirty by raw diff but not by content: line-ending noise.
    for f in raw.iter().filter(|f| !real.contains(f) && rest.contains(f)) {
        let _ = git(dir, &["checkout", "-q", "HEAD", "--", &top(f)], Duration::from_secs(20));
    }
    let overlap: Vec<String> = real.into_iter().filter(|f| rest.contains(f)).collect();
    git_files(dir, &["stash", "push", "-q"], &overlap, "stashing local edits")?;

    let out = match git_files(dir, &["reset", "-q", "@{u}"], &gen, "taking the incoming generated files") {
        Ok(()) => git(dir, &["merge", "--ff-only", "@{u}"], Duration::from_secs(90)),
        Err(e) => Out::Done { ok: false, stdout: String::new(), stderr: e },
    };
    let merged = matches!(out, Out::Done { ok: true, .. });
    if merged {
        // Tidy the work-tree copies that are still stale. Best effort: a dev server may hold or
        // rewrite them, and the commit is already in.
        for f in &gen {
            let spec = top(f);
            let stale = !matches!(git(dir, &["diff", "--quiet", "--ignore-cr-at-eol", "HEAD", "--", &spec], Duration::from_secs(20)), Out::Done { ok: true, .. });
            if stale && git_files(dir, &["checkout", "-q", "HEAD"], std::slice::from_ref(f), "restoring").is_err() {
                // Deleted upstream: drop the leftover file.
                let _ = git(dir, &["clean", "-fq", "--", &spec], Duration::from_secs(20));
            }
        }
    } else {
        let _ = git_files(dir, &["reset", "-q", "HEAD"], &gen, "unstaging generated files");
    }
    let restashed = overlap.is_empty() || matches!(git(dir, &["stash", "pop", "-q"], Duration::from_secs(60)), Out::Done { ok: true, .. });
    let stash_note = format!(
        "your local edits to {} could not be re-applied cleanly. They are saved in the git stash (git stash list); resolve the conflicts in the working tree or run `git stash pop` later.",
        describe_changes(&overlap)
    );
    match out {
        Out::Done { ok: true, stdout, .. } if restashed => Ok(stdout.trim().to_string()),
        Out::Done { ok: true, .. } => Err(format!("Pulled, but {stash_note}")),
        o => {
            let mut msg = failure(o, "pull");
            if msg.contains("would be overwritten") {
                msg = format!("The pull would overwrite local files ({}). Commit, stash or move them first.\n{msg}", describe_changes(&overwritten_files(&msg)));
            }
            if !restashed {
                msg = format!("{msg}\nAlso, {stash_note}");
            }
            Err(msg)
        }
    }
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
    fn numstat_paths_parse() {
        assert_eq!(parse_numstat_z("1\t2\ta b.txt\0-\t-\tbin\0"), vec!["a b.txt", "bin"]);
        assert!(parse_numstat_z("").is_empty());
    }

    #[test]
    fn crlf_only_and_untracked_are_not_changes_but_real_edits_are() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        run(d, &["init", "-q", "-b", "main"]);
        run(d, &["config", "core.autocrlf", "false"]);
        commit(d, "one");
        std::fs::write(d.join("new.txt"), "x").unwrap(); // untracked
        std::fs::write(d.join("lines"), "a\nb\n").unwrap();
        run(d, &["add", "lines"]);
        run(d, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "lines"]);
        std::fs::write(d.join("lines"), "a\r\nb\r\n").unwrap();
        assert!(changed_files(d).is_empty(), "{:?}", changed_files(d));
        std::fs::write(d.join("lines"), "a\r\nc\r\n").unwrap();
        assert_eq!(changed_files(d), vec!["lines"]);
    }

    #[test]
    fn pull_handles_crlf_and_regenerated_files() {
        let t = tempfile::tempdir().unwrap();
        let origin = t.path().join("origin.git");
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        run(t.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        run(&a, &["init", "-q", "-b", "main"]);
        run(&a, &["config", "core.autocrlf", "false"]);
        std::fs::write(a.join("crlf.txt"), "a\nb\n").unwrap();
        std::fs::write(a.join("routeTree.gen.ts"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
        std::fs::write(a.join("other.txt"), "o\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        run(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run(&a, &["push", "-q", "-u", "origin", "main"]);
        run(t.path(), &["clone", "-q", origin.to_str().unwrap(), b.to_str().unwrap()]);
        run(&b, &["config", "core.autocrlf", "false"]);

        // Upstream changes both files.
        std::fs::write(a.join("crlf.txt"), "a\nb\nc\n").unwrap();
        std::fs::write(a.join("routeTree.gen.ts"), "1\n2\n3\n4\n5\n6\n7\nEIGHT\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "up"]);
        run(&a, &["push", "-q"]);

        // Local: CRLF-only change on one, real regenerated edit (far from upstream's hunk) on the other.
        std::fs::write(b.join("crlf.txt"), "a\r\nb\r\n").unwrap();
        std::fs::write(b.join("routeTree.gen.ts"), "ONE\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
        pull_ff(&b, &[]).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("crlf.txt")).unwrap(), "a\nb\nc\n");
        assert_eq!(std::fs::read_to_string(b.join("routeTree.gen.ts")).unwrap(), "ONE\n2\n3\n4\n5\n6\n7\nEIGHT\n");

        // Conflicting real edit: reported, nothing lost.
        std::fs::write(a.join("other.txt"), "upstream\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "up2"]);
        run(&a, &["push", "-q"]);
        std::fs::write(b.join("other.txt"), "mine\n").unwrap();
        let e = pull_ff(&b, &[]).unwrap_err();
        assert!(e.contains("other.txt") && e.contains("stash"), "{e}");
        let stash = ok_text(&b, &["stash", "list"]).unwrap();
        assert!(!stash.is_empty(), "the edit must be kept in the stash");
    }

    #[test]
    fn generated_files_are_discarded_not_blocking() {
        let t = tempfile::tempdir().unwrap();
        let origin = t.path().join("origin.git");
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("frontend/src")).unwrap();
        run(t.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        run(&a, &["init", "-q", "-b", "main"]);
        run(&a, &["config", "core.autocrlf", "false"]);
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nb\nc\n").unwrap();
        std::fs::write(a.join("src.txt"), "s\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        run(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run(&a, &["push", "-q", "-u", "origin", "main"]);
        run(t.path(), &["clone", "-q", origin.to_str().unwrap(), b.to_str().unwrap()]);
        run(&b, &["config", "core.autocrlf", "false"]);

        // Upstream rewrites the generated file in the same lines the local copy was regenerated.
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nUP\nc\n").unwrap();
        std::fs::write(a.join("src.txt"), "upstream\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "up"]);
        run(&a, &["push", "-q"]);

        let pats = vec!["*.gen.ts".to_string()];
        std::fs::write(b.join("frontend/src/routeTree.gen.ts"), "a\r\nLOCAL\r\nc\r\n").unwrap();
        // Without the pattern the pull is stopped and the message names the file.
        let e = pull_ff(&b, &[]).unwrap_err();
        assert!(e.contains("routeTree.gen.ts") && !e.contains("()"), "{e}");
        run(&b, &["reset", "-q", "--hard", "HEAD~1"]);
        run(&b, &["stash", "clear"]);
        std::fs::write(b.join("frontend/src/routeTree.gen.ts"), "a\r\nLOCAL\r\nc\r\n").unwrap();
        // Real local edit to a source file that the pull also changes is not discarded.
        pull_ff(&b, &pats).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("frontend/src/routeTree.gen.ts")).unwrap(), "a\nUP\nc\n");
        assert_eq!(std::fs::read_to_string(b.join("src.txt")).unwrap(), "upstream\n");
    }

    #[test]
    fn generated_files_discarded_when_app_is_a_repo_subfolder() {
        let t = tempfile::tempdir().unwrap();
        let origin = t.path().join("origin.git");
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("frontend/src")).unwrap();
        std::fs::create_dir_all(a.join("backend")).unwrap();
        run(t.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        run(&a, &["init", "-q", "-b", "main"]);
        run(&a, &["config", "core.autocrlf", "false"]);
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nb\nc\n").unwrap();
        std::fs::write(a.join("backend/x.txt"), "x\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        run(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run(&a, &["push", "-q", "-u", "origin", "main"]);
        run(t.path(), &["clone", "-q", origin.to_str().unwrap(), b.to_str().unwrap()]);
        run(&b, &["config", "core.autocrlf", "false"]);
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nUP\nc\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "up"]);
        run(&a, &["push", "-q"]);
        std::fs::write(b.join("frontend/src/routeTree.gen.ts"), "a\r\nUP2\r\nc\r\n").unwrap();
        let pats = vec!["routeTree.gen.ts".to_string()];
        // The app folder is the repo's frontend/ subfolder; also staged local edit.
        run(&b, &["add", "frontend/src/routeTree.gen.ts"]);
        pull_ff(&b.join("frontend"), &pats).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("frontend/src/routeTree.gen.ts")).unwrap(), "a\nUP\nc\n");
    }

    /// A running dev server rewrites its generated file the moment git restores it, so the file
    /// is never clean when the merge looks. The pull must succeed anyway.
    #[test]
    fn pull_succeeds_while_a_dev_server_keeps_rewriting_the_generated_file() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let t = tempfile::tempdir().unwrap();
        let origin = t.path().join("origin.git");
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir_all(a.join("frontend/src")).unwrap();
        run(t.path(), &["init", "-q", "--bare", "-b", "main", origin.to_str().unwrap()]);
        run(&a, &["init", "-q", "-b", "main"]);
        run(&a, &["config", "core.autocrlf", "false"]);
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nb\nc\n").unwrap();
        std::fs::write(a.join("src.txt"), "s\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        run(&a, &["remote", "add", "origin", origin.to_str().unwrap()]);
        run(&a, &["push", "-q", "-u", "origin", "main"]);
        run(t.path(), &["clone", "-q", "-c", "core.autocrlf=true", origin.to_str().unwrap(), b.to_str().unwrap()]);
        std::fs::write(a.join("frontend/src/routeTree.gen.ts"), "a\nUP\nc\n").unwrap();
        std::fs::write(a.join("src.txt"), "upstream\n").unwrap();
        run(&a, &["add", "."]);
        run(&a, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "up"]);
        run(&a, &["push", "-q"]);

        let file = b.join("frontend/src/routeTree.gen.ts");
        std::fs::write(&file, "local\n").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let watcher = {
            let (stop, file) = (stop.clone(), file.clone());
            std::thread::spawn(move || {
                let mut n = 0usize;
                while !stop.load(Ordering::Relaxed) {
                    n += 1;
                    let _ = std::fs::write(&file, format!("regenerated{}\n", "x".repeat(n % 7)));
                    std::thread::sleep(Duration::from_millis(1));
                }
            })
        };
        let result = pull_ff(&b, &["*.gen.ts".to_string()]);
        stop.store(true, Ordering::Relaxed);
        watcher.join().unwrap();

        result.unwrap();
        assert_eq!(ok_text(&b, &["rev-parse", "HEAD"]), ok_text(&a, &["rev-parse", "HEAD"]));
        assert_eq!(std::fs::read_to_string(b.join("src.txt")).unwrap().trim(), "upstream");
        assert_eq!(ok_text(&b, &["diff", "--cached", "--name-only"]).unwrap(), "");
    }

    #[test]
    fn glob_matching() {
        let p = vec!["*.gen.ts".to_string(), "docs/out/*".to_string()];
        assert!(is_generated("frontend/src/routeTree.gen.ts", &p));
        assert!(is_generated("docs/out/a.txt", &p));
        assert!(!is_generated("src/route.ts", &p));
    }

    #[test]
    fn overwritten_names_parse() {
        let m = "error: Your local changes to the following files would be overwritten by merge:\n\ta/b.ts\n\tc.ts\nPlease commit";
        assert_eq!(overwritten_files(m), vec!["a/b.ts", "c.ts"]);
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

        // Fast-forward refuses a diverged branch, then works once ahead is gone.
        assert!(pull_ff(&b, &[]).is_err());
        run(&b, &["reset", "-q", "--hard", "origin/main"]);
        assert!(pull_ff(&b, &[]).is_ok());
        assert_eq!(remote_head(&b, "main").unwrap(), ok_text(&a, &["rev-parse", "HEAD"]).unwrap());
        assert!(remote_head(&b, "nope").is_err());

        // Branch listing and switching, incl. creating a tracking branch.
        run(&a, &["checkout", "-q", "-b", "feat"]);
        commit(&a, "feat");
        run(&a, &["push", "-q", "-u", "origin", "feat"]);
        status(&b, true, lim);
        let br = branches(&b);
        assert_eq!(br.current.as_deref(), Some("main"));
        assert_eq!(br.remote, vec!["origin/feat".to_string()]);
        checkout(&b, "origin/feat").unwrap();
        assert_eq!(branches(&b).current.as_deref(), Some("feat"));
        checkout(&b, "main").unwrap();
        std::fs::write(b.join("one"), "changed").unwrap();
        assert!(checkout(&b, "feat").unwrap_err().contains("uncommitted"));
        assert!(checkout(&b, "--evil").is_err());
        run(&b, &["checkout", "-q", "--", "one"]);
        commit(&b, "local");

        run(&b, &["checkout", "-q", "--detach"]);
        let i = status(&b, false, lim);
        assert!(i.detached && i.upstream.is_none());

        run(&b, &["checkout", "-q", "-b", "local-only"]);
        let i = status(&b, false, lim);
        assert!(i.upstream.is_none() && !i.detached);
    }
}
