//! Process management: one pseudo-terminal per running app, output streaming,
//! ready/URL detection, graceful stop with forced process-tree kill.

use crate::job::Job;
use crate::launch::LaunchSpec;
use anyhow::{anyhow, Result};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Terminal width given to launched apps. Wide on purpose: the log view wraps
/// (or scrolls) lines itself, so the pty must not break them first.
const LOG_COLS: u16 = 1000;
const BUFFER_CAP: usize = 2_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StateEvent {
    pub id: String,
    pub state: RunState,
    pub url: Option<String>,
    pub exit_code: Option<i32>,
}

/// Receives console output and state changes (implemented by the UI layer).
pub trait Sink: Send + Sync {
    fn output(&self, id: &str, data: &str);
    fn state(&self, ev: &StateEvent);
}

struct Run {
    gen: u64,
    state: RunState,
    url: Option<String>,
    pid: Option<u32>,
    writer: Box<dyn Write + Send>,
    /// Held so the pseudo-terminal stays open while the app runs.
    _master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// Windows job holding the whole process tree; dropping it kills any leftovers.
    job: Option<Job>,
}

#[derive(Default)]
struct Inner {
    runs: HashMap<String, Run>,
    buffers: HashMap<String, String>,
    last: HashMap<String, StateEvent>,
    next_gen: u64,
}

#[derive(Clone)]
pub struct Manager {
    inner: Arc<Mutex<Inner>>,
    sink: Arc<dyn Sink>,
    grace: Duration,
}

fn ansi_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07").unwrap())
}

/// Appends console text, dropping the oldest whole lines once the buffer exceeds its cap.
pub fn push_capped(buf: &mut String, text: &str) {
    buf.push_str(text);
    if buf.len() > BUFFER_CAP {
        let mut cut = buf.len() - BUFFER_CAP * 3 / 4;
        while !buf.is_char_boundary(cut) {
            cut += 1;
        }
        if let Some(nl) = buf[cut..].find('\n') {
            cut += nl + 1;
        }
        buf.drain(..cut);
    }
}

/// What the launcher needs from a process manager: the in-process [`Manager`], or a client of the
/// background host (`host` module) that keeps apps alive across launcher restarts.
pub trait Runner: Send + Sync {
    fn state(&self, id: &str) -> Option<StateEvent>;
    fn all_states(&self) -> Vec<StateEvent>;
    fn buffer(&self, id: &str) -> String;
    fn is_active(&self, id: &str) -> bool;
    fn start(&self, spec: &LaunchSpec) -> Result<()>;
    fn stop(&self, id: &str);
    fn restart(&self, spec: &LaunchSpec) -> Result<()>;
    fn stop_all(&self);
    fn start_many(&self, specs: Vec<LaunchSpec>, wait_for_ready: bool);
    /// Root process id of a running launch, when this runner knows it.
    fn pid(&self, _id: &str) -> Option<u32> {
        None
    }
}

impl Runner for Manager {
    fn state(&self, id: &str) -> Option<StateEvent> { Manager::state(self, id) }
    fn all_states(&self) -> Vec<StateEvent> { Manager::all_states(self) }
    fn buffer(&self, id: &str) -> String { Manager::buffer(self, id) }
    fn is_active(&self, id: &str) -> bool { Manager::is_active(self, id) }
    fn start(&self, spec: &LaunchSpec) -> Result<()> { Manager::start(self, spec) }
    fn stop(&self, id: &str) { Manager::stop(self, id) }
    fn restart(&self, spec: &LaunchSpec) -> Result<()> { Manager::restart(self, spec) }
    fn stop_all(&self) { Manager::stop_all(self) }
    fn start_many(&self, specs: Vec<LaunchSpec>, wait_for_ready: bool) { Manager::start_many(self, specs, wait_for_ready) }
    fn pid(&self, id: &str) -> Option<u32> { self.inner.lock().unwrap().runs.get(id).and_then(|r| r.pid) }
}

pub fn strip_ansi(s: &str) -> String {
    ansi_re().replace_all(s, "").into_owned()
}

pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .status();
    }
    #[cfg(not(windows))]
    {
        // The pty child is a session leader, so its pid is the process group id.
        let _ = std::process::Command::new("kill").args(["-KILL", "--", &format!("-{pid}")]).status();
    }
}

impl Manager {
    pub fn new(sink: Arc<dyn Sink>) -> Self {
        Self { inner: Arc::default(), sink, grace: Duration::from_secs(5) }
    }

    /// How long a graceful stop (Ctrl+C) may take before the tree is killed.
    pub fn with_grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    pub fn state(&self, id: &str) -> Option<StateEvent> {
        self.inner.lock().unwrap().last.get(id).cloned()
    }

    pub fn all_states(&self) -> Vec<StateEvent> {
        self.inner.lock().unwrap().last.values().cloned().collect()
    }

    pub fn buffer(&self, id: &str) -> String {
        self.inner.lock().unwrap().buffers.get(id).cloned().unwrap_or_default()
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.inner.lock().unwrap().runs.contains_key(id)
    }

    fn emit_state(&self, ev: StateEvent) {
        self.inner.lock().unwrap().last.insert(ev.id.clone(), ev.clone());
        self.sink.state(&ev);
    }

    fn emit_output(&self, id: &str, text: &str) {
        {
            let mut g = self.inner.lock().unwrap();
            push_capped(g.buffers.entry(id.to_string()).or_default(), text);
        }
        self.sink.output(id, text);
    }

    fn answer_cursor_query(&self, id: &str, gen: u64) {
        let mut g = self.inner.lock().unwrap();
        if let Some(run) = g.runs.get_mut(id).filter(|r| r.gen == gen) {
            let _ = run.writer.write_all(b"\x1b[1;1R");
            let _ = run.writer.flush();
        }
    }

    /// Update a live run (only if it is still the same generation) and notify.
    fn update(&self, id: &str, gen: u64, state: Option<RunState>, url: Option<String>) {
        let ev = {
            let mut g = self.inner.lock().unwrap();
            let Some(run) = g.runs.get_mut(id).filter(|r| r.gen == gen) else { return };
            let mut changed = false;
            if let Some(s) = state {
                // never move out of Stopping back to Running
                if run.state != RunState::Stopping && run.state != s {
                    run.state = s;
                    changed = true;
                }
            }
            if url.is_some() && run.url != url {
                run.url = url;
                changed = true;
            }
            if !changed {
                return;
            }
            StateEvent { id: id.to_string(), state: run.state, url: run.url.clone(), exit_code: None }
        };
        self.emit_state(ev);
    }

    pub fn start(&self, spec: &LaunchSpec) -> Result<()> {
        if self.is_active(&spec.id) {
            return Err(anyhow!("already running"));
        }
        let ready = spec.ready_pattern.as_deref().map(Regex::new).transpose()?;
        let url_re = spec.url_pattern.as_deref().map(Regex::new).transpose()?;

        let pair = native_pty_system().openpty(PtySize { rows: 50, cols: LOG_COLS, pixel_width: 0, pixel_height: 0 })?;
        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        cmd.cwd(&spec.cwd);
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| anyhow!("could not start `{}`: {e}", spec.display))?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let pid = child.process_id();
        let killer = child.clone_killer();
        #[cfg(windows)]
        let job = Job::adopt(child.as_raw_handle());
        #[cfg(not(windows))]
        let job: Option<Job> = None;

        let gen = {
            let mut g = self.inner.lock().unwrap();
            g.next_gen += 1;
            let gen = g.next_gen;
            g.buffers.insert(spec.id.clone(), String::new());
            g.runs.insert(
                spec.id.clone(),
                Run {
                    gen,
                    state: if ready.is_some() { RunState::Starting } else { RunState::Running },
                    url: None,
                    pid,
                    writer,
                    _master: pair.master,
                    killer,
                    job,
                },
            );
            gen
        };
        let initial = if ready.is_some() { RunState::Starting } else { RunState::Running };
        self.emit_state(StateEvent { id: spec.id.clone(), state: initial, url: None, exit_code: None });
        self.emit_output(&spec.id, &format!("\x1b[2m$ {}\x1b[0m\r\n", spec.display));

        // Reader: stream output, detect readiness and URL.
        let m = self.clone();
        let (id, template) = (spec.id.clone(), spec.url_template.clone());
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut carry: Vec<u8> = Vec::new();
            let mut line = String::new();
            loop {
                let n = match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                carry.extend_from_slice(&buf[..n]);
                let valid = match std::str::from_utf8(&carry) {
                    Ok(_) => carry.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(), // incomplete tail: wait for more
                    Err(_) => carry.len(),
                };
                let text = String::from_utf8_lossy(&carry[..valid]).into_owned();
                carry.drain(..valid);
                if text.is_empty() {
                    continue;
                }
                // ConPTY asks for the cursor position on startup and holds back all
                // output until it gets an answer. The console is read-only, so reply here.
                if cfg!(windows) && text.contains("\x1b[6n") {
                    m.answer_cursor_query(&id, gen);
                }
                m.emit_output(&id, &text);
                line.push_str(&text);
                while let Some(pos) = line.find('\n') {
                    let l: String = line.drain(..=pos).collect();
                    let plain = strip_ansi(&l);
                    if let Some(re) = &url_re {
                        if let Some(c) = re.captures(&plain) {
                            let cap = c.get(1).map(|x| x.as_str()).unwrap_or("");
                            let url = template.as_deref().unwrap_or("{1}").replace("{1}", cap);
                            m.update(&id, gen, None, Some(url));
                        }
                    }
                    if ready.as_ref().is_some_and(|re| re.is_match(&plain)) {
                        m.update(&id, gen, Some(RunState::Running), None);
                    }
                }
                if line.len() > 16_384 {
                    line.clear();
                }
            }
        });

        // Monitor: wait for exit, then publish the final state.
        let m = self.clone();
        let id = spec.id.clone();
        std::thread::spawn(move || {
            let code = child.wait().map(|s| s.exit_code() as i32).unwrap_or(-1);
            std::thread::sleep(Duration::from_millis(200)); // let the reader drain
            let run = {
                let mut g = m.inner.lock().unwrap();
                if g.runs.get(&id).is_some_and(|r| r.gen == gen) { g.runs.remove(&id) } else { None }
            };
            let Some(run) = run else { return };
            let stopped_by_user = run.state == RunState::Stopping;
            let state = if stopped_by_user || code == 0 { RunState::Stopped } else { RunState::Crashed };
            let colour = if state == RunState::Crashed { "31" } else { "2" };
            let note = if stopped_by_user { "stopped".to_string() } else { format!("exited with code {code}") };
            m.emit_output(&id, &format!("\r\n\x1b[{colour}m[process {note}]\x1b[0m\r\n"));
            m.emit_state(StateEvent { id: id.clone(), state, url: None, exit_code: Some(code) });
            drop(run); // closes the pseudo-terminal
        });
        Ok(())
    }

    /// Ask the app to stop (Ctrl+C); force-kill its process tree after the grace period.
    pub fn stop(&self, id: &str) {
        let (gen, pid, url) = {
            let mut g = self.inner.lock().unwrap();
            let Some(run) = g.runs.get_mut(id) else { return };
            if run.state == RunState::Stopping {
                return;
            }
            run.state = RunState::Stopping;
            let _ = run.writer.write_all(&[0x03]);
            let _ = run.writer.flush();
            (run.gen, run.pid, run.url.clone())
        };
        self.emit_state(StateEvent { id: id.to_string(), state: RunState::Stopping, url, exit_code: None });
        let m = self.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            if m.wait_gone(&id, gen, m.grace) {
                return;
            }
            if let Some(pid) = pid {
                kill_tree(pid);
            }
            let mut g = m.inner.lock().unwrap();
            if let Some(run) = g.runs.get_mut(&id).filter(|r| r.gen == gen) {
                if let Some(job) = &run.job {
                    job.terminate();
                }
                let _ = run.killer.kill();
            }
        });
    }

    fn wait_gone(&self, id: &str, gen: u64, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if !self.inner.lock().unwrap().runs.get(id).is_some_and(|r| r.gen == gen) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// Block until the app is no longer active (or the timeout passes).
    pub fn wait_stopped(&self, id: &str, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if !self.is_active(id) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    pub fn restart(&self, spec: &LaunchSpec) -> Result<()> {
        self.stop(&spec.id);
        if !self.wait_stopped(&spec.id, self.grace + Duration::from_secs(5)) {
            return Err(anyhow!("app did not stop in time"));
        }
        self.start(spec)
    }

    /// Stop every running app and wait for them to exit (used on launcher close).
    pub fn stop_all(&self) {
        let ids: Vec<String> = self.inner.lock().unwrap().runs.keys().cloned().collect();
        for id in &ids {
            self.stop(id);
        }
        for id in &ids {
            self.wait_stopped(id, self.grace + Duration::from_secs(5));
        }
    }

    /// Start apps one after another on a background thread. With `wait_for_ready`
    /// each app must report Running (or fail) before the next starts.
    pub fn start_many(&self, specs: Vec<LaunchSpec>, wait_for_ready: bool) {
        let m = self.clone();
        std::thread::spawn(move || {
            for spec in specs {
                if m.start(&spec).is_err() {
                    continue;
                }
                if wait_for_ready {
                    let end = Instant::now() + Duration::from_secs(180);
                    while Instant::now() < end {
                        match m.state(&spec.id).map(|e| e.state) {
                            Some(RunState::Starting) => std::thread::sleep(Duration::from_millis(200)),
                            _ => break,
                        }
                    }
                }
            }
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Collect {
        out: Mutex<String>,
        states: Mutex<Vec<StateEvent>>,
    }
    impl Sink for Collect {
        fn output(&self, _id: &str, data: &str) {
            self.out.lock().unwrap().push_str(data);
        }
        fn state(&self, ev: &StateEvent) {
            self.states.lock().unwrap().push(ev.clone());
        }
    }

    fn spec(script: &str, ready: Option<&str>) -> LaunchSpec {
        LaunchSpec {
            id: "t".into(),
            program: "sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: "/tmp".into(),
            env: BTreeMap::new(),
            ready_pattern: ready.map(String::from),
            url_pattern: Some(r"Local:\s+(\S+)".into()),
            url_template: Some("{1}".into()),
            display: format!("sh -c {script}"),
        }
    }

    fn wait_for(mut f: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn setup(grace_ms: u64) -> (Manager, Arc<Collect>) {
        let sink = Arc::new(Collect::default());
        (Manager::new(sink.clone()).with_grace(Duration::from_millis(grace_ms)), sink)
    }

    fn last_state(m: &Manager) -> Option<RunState> {
        m.state("t").map(|e| e.state)
    }

    #[test]
    fn captures_output_and_clean_exit() {
        let (m, sink) = setup(2000);
        m.start(&spec("printf '\\033[32mhello\\033[0m\\n'", None)).unwrap();
        assert!(wait_for(|| last_state(&m) == Some(RunState::Stopped)));
        let out = sink.out.lock().unwrap().clone();
        assert!(out.contains("\x1b[32mhello"), "ANSI preserved: {out:?}");
        assert!(m.buffer("t").contains("hello"));
    }

    #[test]
    fn ready_and_url_detection_then_graceful_stop() {
        let (m, _s) = setup(3000);
        m.start(&spec("echo 'Local:   http://localhost:3000/'; echo ready-go; sleep 30", Some("ready-go"))).unwrap();
        assert!(wait_for(|| last_state(&m) == Some(RunState::Running)));
        assert_eq!(m.state("t").unwrap().url.as_deref(), Some("http://localhost:3000/"));
        let t = Instant::now();
        m.stop("t");
        assert!(wait_for(|| last_state(&m) == Some(RunState::Stopped)));
        assert!(t.elapsed() < Duration::from_secs(3), "Ctrl+C should stop it before the grace period");
    }

    #[test]
    fn stubborn_process_is_force_killed() {
        let (m, _s) = setup(300);
        m.start(&spec("trap '' INT; echo up; sleep 30", Some("up"))).unwrap();
        assert!(wait_for(|| last_state(&m) == Some(RunState::Running)));
        m.stop("t");
        assert!(wait_for(|| last_state(&m) == Some(RunState::Stopped)));
    }

    #[test]
    fn nonzero_exit_is_a_crash() {
        let (m, _s) = setup(1000);
        m.start(&spec("exit 3", None)).unwrap();
        assert!(wait_for(|| last_state(&m) == Some(RunState::Crashed)));
        assert_eq!(m.state("t").unwrap().exit_code, Some(3));
    }

    #[test]
    fn restart_and_double_start() {
        let (m, _s) = setup(1000);
        let s = spec("echo up; sleep 30", Some("up"));
        m.start(&s).unwrap();
        assert!(m.start(&s).is_err());
        assert!(wait_for(|| last_state(&m) == Some(RunState::Running)));
        m.restart(&s).unwrap();
        assert!(wait_for(|| last_state(&m) == Some(RunState::Running)));
        m.stop_all();
        assert!(!m.is_active("t"));
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use crate::launch;
    use crate::model::{App, LaunchConfig};
    use crate::profiles::{builtin, SPRING_BOOT};

    struct Ignore;
    impl Sink for Ignore {
        fn output(&self, _id: &str, _data: &str) {}
        fn state(&self, _ev: &StateEvent) {}
    }

    /// Covers both ways a launch used to fail on Windows: ConPTY holding back
    /// output, and `cmd /C` mangling a wrapper path that contains spaces.
    #[test]
    fn runs_wrapper_in_folder_with_spaces() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("my app");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("mvnw.cmd"), "@echo wrapper-ran\r\n").unwrap();
        let cfg = LaunchConfig {
            id: "t".into(),
            name: "t".into(),
            folder: String::new(),
            profile_id: SPRING_BOOT.into(),
            values: [("jvmArgs".to_string(), "-Da=1 -Db=2".into())].into(),
            targets: Default::default(),
            extra_env: Default::default(),
        };
        let app = App {
            id: "t".into(),
            name: "t".into(),
            path: dir.to_string_lossy().to_string(),
            configs: vec![cfg.clone()],
            wait_for_ready: true,
        };
        let profile = builtin().into_iter().find(|p| p.id == SPRING_BOOT).unwrap();
        let m = Manager::new(Arc::new(Ignore));
        m.start(&launch::build(&app, &cfg, &profile, true).unwrap()).unwrap();
        let done = m.wait_stopped("t", Duration::from_secs(20));
        let out = m.buffer("t");
        m.stop_all();
        assert!(done && out.matches("wrapper-ran").count() >= 1, "{out:?}");
    }
}
