//! Ports matrix: which port every launch configuration (and Docker compose
//! service) uses, which ports are really listening, and where they clash.
//!
//! Declared ports come from the launch command (`--port`, `SERVER_PORT`, `PORT`),
//! then from project files (Spring `server.port`, Vite `port`). Actual ports come
//! from the system's listening sockets, matched to a configuration through its
//! process tree.

use crate::docker;
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

// ---------- declared ports ----------

/// Port a launch will use, with where it was found.
pub fn declared(env: &std::collections::BTreeMap<String, String>, args: &[String], dir: &Path) -> Option<(u16, String)> {
    let joined = args.join(" ");
    static_re(&ARG_RE, r"(?:^|\s)(?:--port|-p)(?:=|\s+)(\d{2,5})\b|server\.port=(\d{2,5})\b")
        .captures(&joined)
        .and_then(|c| c.get(1).or_else(|| c.get(2)))
        .and_then(|m| m.as_str().parse().ok())
        .map(|p| (p, "launch argument".to_string()))
        .or_else(|| {
            ["SERVER_PORT", "PORT"].iter().find_map(|k| {
                env.get(*k).and_then(|v| v.trim().parse().ok()).map(|p| (p, format!("{k} env")))
            })
        })
        .or_else(|| {
            let profiles: Vec<String> = env
                .get("SPRING_PROFILES_ACTIVE")
                .map(|p| p.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default();
            spring_port(dir, &profiles)
        })
        .or_else(|| vite_port(dir))
}

static ARG_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
fn static_re(cell: &'static std::sync::OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// `server.port` from `application-<profile>.*` (last active profile first), then `application.*`.
pub fn spring_port(dir: &Path, profiles: &[String]) -> Option<(u16, String)> {
    let res = dir.join("src/main/resources");
    let mut names: Vec<String> = profiles.iter().rev().map(|p| format!("application-{p}")).collect();
    names.push("application".into());
    for stem in names {
        for ext in ["yml", "yaml", "properties"] {
            let file = format!("{stem}.{ext}");
            let Ok(text) = std::fs::read_to_string(res.join(&file)) else { continue };
            let found = if ext == "properties" { properties_port(&text) } else { yaml_port(&text) };
            if let Some(p) = found {
                return Some((p, file));
            }
        }
    }
    None
}

/// First number in a value such as `8081`, `"8081"` or `${PORT:8081}`.
fn first_number(v: &str) -> Option<u16> {
    let v = v.split('#').next().unwrap_or("");
    let start = v.find(|c: char| c.is_ascii_digit())?;
    let digits: String = v[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|p| *p > 0)
}

fn properties_port(text: &str) -> Option<u16> {
    text.lines().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix("server.port")?;
        let rest = rest.trim_start().strip_prefix(['=', ':'])?;
        first_number(rest)
    })
}

fn yaml_port(text: &str) -> Option<u16> {
    let mut in_server = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let indent = line.len() - t.len();
        if indent == 0 {
            if t.starts_with("---") {
                in_server = false;
            } else if let Some(rest) = t.strip_prefix("server:") {
                in_server = rest.trim().is_empty() || rest.trim().starts_with('#');
            } else if let Some(rest) = t.strip_prefix("server.port:") {
                if let Some(p) = first_number(rest) {
                    return Some(p);
                }
            } else {
                in_server = false;
            }
        } else if in_server && indent <= 4 {
            if let Some(rest) = t.strip_prefix("port:") {
                if let Some(p) = first_number(rest) {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// `port: N` from a `vite.config.*` file.
pub fn vite_port(dir: &Path) -> Option<(u16, String)> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = static_re(&RE, r"\bport\s*:\s*(\d{2,5})\b");
    for ext in ["ts", "mts", "js", "mjs"] {
        let file = format!("vite.config.{ext}");
        if let Ok(text) = std::fs::read_to_string(dir.join(&file)) {
            if let Some(p) = re.captures(&text).and_then(|c| c[1].parse().ok()) {
                return Some((p, file));
            }
        }
    }
    None
}

/// Host ports published by a compose file: `(service, port)`.
pub fn compose_ports(file: &Path) -> Vec<(String, u16)> {
    let Ok(text) = std::fs::read_to_string(file) else { return vec![] };
    parse_compose(&text)
}

fn parse_compose(text: &str) -> Vec<(String, u16)> {
    static VAR: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let var = static_re(&VAR, r"\$\{[^}:]*:?-(\d+)\}");
    let mut out = Vec::new();
    let mut in_services = false;
    let mut service: Option<String> = None;
    let mut service_indent = 0;
    let mut ports_indent: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        let t = line.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let indent = line.len() - t.len();
        if indent == 0 {
            in_services = t.starts_with("services:");
            service = None;
            ports_indent = None;
            continue;
        }
        if !in_services {
            continue;
        }
        if let Some(pi) = ports_indent {
            if indent > pi || (indent == pi && t.starts_with('-')) {
                let Some(svc) = &service else { continue };
                if let Some(rest) = t.strip_prefix("- published:").or_else(|| t.strip_prefix("published:")) {
                    if let Some(p) = first_number(rest) {
                        out.push((svc.clone(), p));
                    }
                } else if let Some(item) = t.strip_prefix('-') {
                    let item = item.trim().trim_matches(|c| c == '"' || c == '\'');
                    if item.starts_with("target:") || item.contains('{') && !var.is_match(item) {
                        continue;
                    }
                    let item = var.replace_all(item, "$1").to_string();
                    let item = item.split('/').next().unwrap_or("").to_string();
                    let parts: Vec<&str> = item.split(':').collect();
                    // "host:container", "ip:host:container"; a lone port is not published on a fixed host port
                    let host = match parts.len() {
                        2 => parts[0],
                        3 => parts[1],
                        _ => continue,
                    };
                    if let Ok(p) = host.trim().parse::<u16>() {
                        out.push((svc.clone(), p));
                    }
                }
                continue;
            }
            ports_indent = None;
        }
        if service.is_none() || indent <= service_indent {
            if let Some(name) = t.strip_suffix(':') {
                service = Some(name.trim_matches(|c| c == '"' || c == '\'').to_string());
                service_indent = indent;
                continue;
            }
        }
        if t.starts_with("ports:") && indent > service_indent {
            ports_indent = Some(indent);
        }
    }
    out
}

/// Compose file of a configuration, for callers that want the services' ports.
pub fn compose_for(app_root: &Path, work_dir: &Path) -> Option<std::path::PathBuf> {
    docker::find_compose(app_root, work_dir)
}

// ---------- system state ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Listener {
    pub port: u16,
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Proc {
    pub parent: u32,
    pub name: String,
}

/// Listening TCP sockets from `netstat -ano` output.
pub fn parse_netstat(text: &str) -> Vec<Listener> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 5 || !f[0].eq_ignore_ascii_case("TCP") || !f[3].eq_ignore_ascii_case("LISTENING") {
                return None;
            }
            let port = f[1].rsplit(':').next()?.parse().ok()?;
            Some(Listener { port, pid: f[4].parse().ok()? })
        })
        .collect()
}

#[cfg(windows)]
pub fn listeners() -> Vec<Listener> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("netstat")
        .args(["-ano", "-p", "TCP"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .map(|o| parse_netstat(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

#[cfg(not(windows))]
pub fn listeners() -> Vec<Listener> {
    vec![]
}

/// All processes with their parent and executable name.
#[cfg(windows)]
pub fn processes() -> HashMap<u32, Proc> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            out.insert(
                e.th32ProcessID,
                Proc { parent: e.th32ParentProcessID, name: String::from_utf16_lossy(&e.szExeFile[..len]) },
            );
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(not(windows))]
pub fn processes() -> HashMap<u32, Proc> {
    HashMap::new()
}

/// True when `pid` is `root` or one of its descendants.
fn in_tree(procs: &HashMap<u32, Proc>, root: u32, pid: u32) -> bool {
    let mut cur = pid;
    for _ in 0..64 {
        if cur == root {
            return true;
        }
        match procs.get(&cur) {
            Some(p) if p.parent != cur && p.parent != 0 => cur = p.parent,
            _ => return false,
        }
    }
    false
}

// ---------- the matrix ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    App,
    Docker,
}

pub struct Input {
    pub id: String,
    pub app: String,
    pub name: String,
    pub kind: Kind,
    pub port: Option<u16>,
    pub source: Option<String>,
    /// The launch is starting or running.
    pub running: bool,
    /// Root of the launched process tree, when known.
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Conflict {
    /// Another entry declares the same port.
    Duplicate { with: Vec<String> },
    /// The declared port is held by a process that is not this launch.
    InUse { pid: u32, process: String },
    /// Running, but listening on other ports than the declared one.
    Different { actual: Vec<u16> },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub app: String,
    pub name: String,
    pub kind: Kind,
    pub port: Option<u16>,
    pub source: Option<String>,
    pub running: bool,
    /// Ports this launch's process tree listens on (Docker rows: the published port, when listening).
    pub actual: Vec<u16>,
    pub conflicts: Vec<Conflict>,
}

pub fn analyze(inputs: Vec<Input>, listeners: &[Listener], procs: &HashMap<u32, Proc>) -> Vec<Row> {
    let label = |i: &Input| format!("{} / {}", i.app, i.name);
    inputs
        .iter()
        .map(|i| {
            let mut conflicts = Vec::new();
            let mut actual: BTreeSet<u16> = BTreeSet::new();
            if let Some(root) = i.pid.filter(|_| i.kind == Kind::App) {
                actual.extend(listeners.iter().filter(|l| in_tree(procs, root, l.pid)).map(|l| l.port));
            }
            if let Some(port) = i.port {
                let same: Vec<String> = inputs
                    .iter()
                    .filter(|o| o.id != i.id && o.port == Some(port))
                    .map(label)
                    .collect();
                if !same.is_empty() {
                    conflicts.push(Conflict::Duplicate { with: same });
                }
                let holders = listeners.iter().filter(|l| l.port == port);
                match i.kind {
                    Kind::Docker => {
                        if holders.clone().next().is_some() {
                            actual.insert(port);
                        }
                    }
                    Kind::App => {
                        let foreign = holders.filter(|l| match i.pid {
                            Some(root) => !in_tree(procs, root, l.pid),
                            // running under the background host: ownership unknown, don't guess
                            None => !i.running,
                        });
                        if let Some(l) = foreign.clone().next() {
                            let process = procs.get(&l.pid).map(|p| p.name.clone()).unwrap_or_else(|| "unknown".into());
                            conflicts.push(Conflict::InUse { pid: l.pid, process });
                        }
                    }
                }
                if i.kind == Kind::App && i.running && !actual.is_empty() && !actual.contains(&port) {
                    conflicts.push(Conflict::Different { actual: actual.iter().copied().collect() });
                }
            }
            Row {
                id: i.id.clone(),
                app: i.app.clone(),
                name: i.name.clone(),
                kind: i.kind,
                port: i.port,
                source: i.source.clone(),
                running: i.running || (i.kind == Kind::Docker && !actual.is_empty()),
                actual: actual.into_iter().collect(),
                conflicts,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn input(id: &str, port: Option<u16>, running: bool, pid: Option<u32>) -> Input {
        Input { id: id.into(), app: "app".into(), name: id.into(), kind: Kind::App, port, source: None, running, pid }
    }

    fn procs() -> HashMap<u32, Proc> {
        let p = |parent, name: &str| Proc { parent, name: name.into() };
        HashMap::from([(10, p(1, "cmd.exe")), (11, p(10, "java.exe")), (20, p(1, "postgres.exe")), (30, p(1, "cmd.exe")), (31, p(30, "node.exe"))])
    }

    #[test]
    fn parses_netstat() {
        let text = "  Proto  Local Address          Foreign Address        State           PID\n  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       11\n  TCP    [::]:5173              [::]:0                 LISTENING       31\n  TCP    127.0.0.1:50000        127.0.0.1:8080         ESTABLISHED     99\n";
        assert_eq!(parse_netstat(text), vec![Listener { port: 8080, pid: 11 }, Listener { port: 5173, pid: 31 }]);
    }

    #[test]
    fn declared_from_args_env_and_files() {
        let dir = tempfile::tempdir().unwrap();
        let none = BTreeMap::new();
        let args = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(declared(&none, &args("run dev -- --port 3001"), dir.path()).unwrap().0, 3001);
        assert_eq!(declared(&none, &args("uvicorn x:app --port=8000"), dir.path()).unwrap().0, 8000);
        assert_eq!(declared(&none, &args("-Dspring-boot.run.jvmArguments=-Dserver.port=9001"), dir.path()).unwrap().0, 9001);
        let env = BTreeMap::from([("SERVER_PORT".to_string(), "8085".to_string())]);
        assert_eq!(declared(&env, &[], dir.path()), Some((8085, "SERVER_PORT env".into())));
        let res = dir.path().join("src/main/resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(res.join("application.yml"), "server:\n  port: 8081\n").unwrap();
        std::fs::write(res.join("application-dev.properties"), "server.port=${PORT:8090}\n").unwrap();
        assert_eq!(declared(&none, &[], dir.path()), Some((8081, "application.yml".into())));
        let dev = BTreeMap::from([("SPRING_PROFILES_ACTIVE".to_string(), "dev".to_string())]);
        assert_eq!(declared(&dev, &[], dir.path()), Some((8090, "application-dev.properties".into())));
        std::fs::write(dir.path().join("vite.config.ts"), "export default { server: { port: 4000 } }").unwrap();
        std::fs::remove_dir_all(dir.path().join("src")).unwrap();
        assert_eq!(declared(&none, &[], dir.path()), Some((4000, "vite.config.ts".into())));
    }

    #[test]
    fn compose_host_ports() {
        let text = "name: x\nservices:\n  db:\n    image: postgres\n    ports:\n      - \"5432:5432\"\n      - 127.0.0.1:5433:5432/tcp\n      - \"5434\"\n  cache:\n    image: redis\n    ports:\n      - '${REDIS_PORT:-6379}:6379'\n      - target: 80\n        published: 8088\n  other:\n    image: x\nvolumes:\n  v: {}\n";
        assert_eq!(
            parse_compose(text),
            vec![("db".into(), 5432), ("db".into(), 5433), ("cache".into(), 6379), ("cache".into(), 8088)]
        );
    }

    #[test]
    fn flags_duplicates_even_when_stopped() {
        let rows = analyze(vec![input("a", Some(8080), false, None), input("b", Some(8080), false, None), input("c", Some(9000), false, None)], &[], &procs());
        assert!(matches!(rows[0].conflicts[..], [Conflict::Duplicate { .. }]));
        assert!(matches!(rows[1].conflicts[..], [Conflict::Duplicate { .. }]));
        assert!(rows[2].conflicts.is_empty());
    }

    #[test]
    fn flags_external_holder_and_ignores_own_tree() {
        let ls = [Listener { port: 5432, pid: 20 }, Listener { port: 8080, pid: 11 }];
        let rows = analyze(vec![input("db", Some(5432), false, None), input("api", Some(8080), true, Some(10))], &ls, &procs());
        assert_eq!(rows[0].conflicts, vec![Conflict::InUse { pid: 20, process: "postgres.exe".into() }]);
        assert!(rows[1].conflicts.is_empty());
        assert_eq!(rows[1].actual, vec![8080]);
    }

    #[test]
    fn flags_running_on_another_port() {
        let ls = [Listener { port: 3002, pid: 31 }];
        let rows = analyze(vec![input("web", Some(3000), true, Some(30))], &ls, &procs());
        assert_eq!(rows[0].conflicts, vec![Conflict::Different { actual: vec![3002] }]);
    }

    #[test]
    fn host_mode_does_not_guess_ownership() {
        let ls = [Listener { port: 8080, pid: 11 }];
        let rows = analyze(vec![input("api", Some(8080), true, None)], &ls, &procs());
        assert!(rows[0].conflicts.is_empty());
    }
}
