#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod update;

use runner_core::config;
use runner_core::docker::{self, DockerStatus};
use runner_core::git::{self, GitInfo};
use runner_core::launch::{self, LaunchSpec};
use runner_core::model::{App, Config, Group, LaunchConfig, Profile, ReleaseChannel};
use runner_core::portmap::{self, Input as PortInput, Kind as PortKind, Row as PortRow};
use runner_core::ports;
use runner_core::host::{self, ConnectError, HostOptions, RemoteManager};
use runner_core::process::{Manager, Runner, Sink, StateEvent};
use runner_core::profiles;
use runner_core::shell::{ShellManager, ShellSink};
use serde::Serialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager as _, State, WindowEvent};

struct TauriSink(AppHandle);

impl Sink for TauriSink {
    fn output(&self, id: &str, data: &str) {
        let _ = self.0.emit("app-output", json!({ "id": id, "data": data }));
    }
    fn state(&self, ev: &StateEvent) {
        let _ = self.0.emit("app-state", ev);
    }
}

struct TauriShellSink(AppHandle);

impl ShellSink for TauriShellSink {
    fn output(&self, id: &str, data: &str) {
        let _ = self.0.emit("shell-output", json!({ "id": id, "data": data }));
    }
    fn exit(&self, id: &str) {
        let _ = self.0.emit("shell-exit", json!({ "id": id }));
    }
}

struct Ctx {
    manager: Arc<dyn Runner>,
    /// Set when apps run in the background host (they then outlive the launcher).
    remote: Option<RemoteManager>,
    /// Why the background host could not be used this session, if it was wanted.
    host_notice: Option<String>,
    stale_host: bool,
    shells: ShellManager,
    config: Mutex<Config>,
    dir: PathBuf,
    profiles: Vec<Profile>,
}

type Res<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

impl Ctx {
    fn persist(&self, cfg: &Config) -> Res<()> {
        config::save(&self.dir, cfg).map_err(err)
    }

    /// Launch spec for a configuration id (looked up across all apps).
    fn spec_for(&self, id: &str) -> Res<LaunchSpec> {
        let cfg = self.config.lock().unwrap();
        let (app, lc) = find_config(&cfg, id).ok_or("unknown launch configuration")?;
        let profile = self.profiles.iter().find(|p| p.id == lc.profile_id).ok_or("unknown profile")?;
        launch::build(app, lc, profile, cfg!(windows)).map_err(err)
    }
}

fn find_config<'a>(cfg: &'a Config, id: &str) -> Option<(&'a App, &'a LaunchConfig)> {
    cfg.apps.iter().find_map(|a| a.configs.iter().find(|c| c.id == id).map(|c| (a, c)))
}

fn new_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{nanos:x}{:x}", N.fetch_add(1, Ordering::Relaxed))
}

fn folder_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "app".into())
}

fn new_config(name: String, folder: String, profile_id: String) -> LaunchConfig {
    LaunchConfig {
        id: new_id("cfg"),
        name,
        folder,
        profile_id,
        values: BTreeMap::new(),
        targets: BTreeMap::new(),
        extra_env: BTreeMap::new(),
    }
}

#[derive(Serialize)]
struct Snapshot {
    config: Config,
    profiles: Vec<Profile>,
    states: Vec<StateEvent>,
    /// Launch configuration id -> compose file (path relative to the app folder).
    compose: BTreeMap<String, String>,
}

#[tauri::command]
fn get_state(ctx: State<Ctx>) -> Snapshot {
    snapshot(&ctx)
}

fn snapshot(ctx: &Ctx) -> Snapshot {
    // Lock once: a second `lock()` in the same expression deadlocks the UI thread.
    let config = ctx.config.lock().unwrap();
    Snapshot {
        compose: compose_overview(&config),
        config: config.clone(),
        profiles: ctx.profiles.clone(),
        states: ctx.manager.all_states(),
    }
}

fn compose_overview(cfg: &Config) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for app in &cfg.apps {
        let root = PathBuf::from(&app.path);
        for lc in &app.configs {
            if let Some(f) = docker::find_compose(&root, &lc.dir(&app.path)) {
                let rel = f.strip_prefix(&root).unwrap_or(&f).to_string_lossy().replace('\\', "/");
                out.insert(lc.id.clone(), rel);
            }
        }
    }
    out
}

fn compose_file(ctx: &Ctx, id: &str) -> Res<PathBuf> {
    let cfg = ctx.config.lock().unwrap();
    let (app, lc) = find_config(&cfg, id).ok_or("unknown launch configuration")?;
    docker::find_compose(&PathBuf::from(&app.path), &lc.dir(&app.path)).ok_or_else(|| "no compose file found".to_string())
}

#[derive(Serialize)]
struct ComposeInfo {
    status: DockerStatus,
    running: Vec<String>,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)
}

#[tauri::command]
async fn docker_status() -> Res<DockerStatus> {
    blocking(docker::status).await
}

/// Launches Docker Desktop; the UI polls `docker_status` until it answers.
#[tauri::command]
async fn start_docker() -> Res<()> {
    blocking(docker::start_desktop).await?.map_err(err)
}

/// Check the published releases for this user's selected channel.
#[tauri::command]
async fn update_check(app: AppHandle, ctx: State<'_, Ctx>) -> Res<update::UpdateInfo> {
    let channel = ctx.config.lock().unwrap().release_channel;
    Ok(update::check(&app, channel).await)
}

#[tauri::command]
fn set_release_channel(ctx: State<Ctx>, service: State<update::Service>, channel: ReleaseChannel) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    if cfg.release_channel == channel { return Ok(()); }
    service.clear()?;
    let mut changed = cfg.clone();
    changed.release_channel = channel;
    ctx.persist(&changed)?;
    *cfg = changed;
    Ok(())
}

#[tauri::command]
async fn update_start(app: AppHandle, ctx: State<'_, Ctx>, service: State<'_, update::Service>, version: String) -> Res<()> {
    let channel = {
        let cfg = ctx.config.lock().unwrap();
        service.begin(&version)?;
        cfg.release_channel
    };
    service.download(&app, channel, &version).await
}

#[tauri::command]
fn update_progress(service: State<update::Service>) -> update::Progress {
    service.progress()
}

/// Install the verified update and restart the launcher. The background host can survive the restart.
#[tauri::command]
async fn update_restart(app: AppHandle, keep_apps: bool, version: String) -> Res<()> {
    blocking(move || {
        let ctx = app.state::<Ctx>();
        if keep_apps && ctx.remote.is_none() {
            return Err("Apps can only keep running when the background host is enabled".into());
        }
        app.state::<update::Service>().install(&version, || {
            ctx.shells.close_all();
            match (&ctx.remote, keep_apps) {
                (Some(_), true) => {}
                (Some(r), false) => r.shutdown(),
                (None, _) => ctx.manager.stop_all(),
            }
        })?;
        app.restart();
    }).await?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostInfo {
    /// The saved setting (takes effect on the next launch).
    enabled: bool,
    /// This session's apps run in the background host.
    active: bool,
    notice: Option<String>,
    stale: bool,
}

#[tauri::command]
fn host_info(ctx: State<Ctx>) -> HostInfo {
    HostInfo {
        enabled: ctx.config.lock().unwrap().background_host,
        active: ctx.remote.is_some(),
        notice: ctx.host_notice.clone(),
        stale: ctx.stale_host,
    }
}

#[tauri::command]
fn set_background_host(ctx: State<Ctx>, enabled: bool) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    cfg.background_host = enabled;
    ctx.persist(&cfg)
}

/// Kills a background host of another version, and with it the apps it runs.
#[tauri::command]
fn host_kill_stale(ctx: State<Ctx>) -> Res<()> {
    if !ctx.stale_host {
        return Err("no incompatible host".into());
    }
    host::kill_stale(&ctx.dir);
    Ok(())
}

/// The host runs a copy of this executable, so installing an update over the launcher never hits a
/// locked file. Copies are named by build, which also keeps stale ones apart.
fn attach_host(dir: &std::path::Path, sink: Arc<dyn Sink>) -> Result<RemoteManager, ConnectError> {
    let other = |e: std::io::Error| ConnectError::Other(e.to_string());
    let sha: String = update::BUILD_SHA.chars().take(12).collect();
    let tag = if sha.is_empty() { "dev".to_string() } else { sha.clone() };
    let hosts = dir.join("host");
    std::fs::create_dir_all(&hosts).map_err(other)?;
    let copy = hosts.join(format!("app-runner-host-{tag}{}", std::env::consts::EXE_SUFFIX));
    let me = std::env::current_exe().map_err(other)?;
    let same = std::fs::metadata(&copy).ok().zip(std::fs::metadata(&me).ok()).is_some_and(|(a, b)| a.len() == b.len());
    // A copy in use by a running host of this build cannot be replaced, and need not be.
    if !same && std::fs::copy(&me, &copy).is_err() && !copy.exists() {
        return Err(ConnectError::Other("could not copy the host executable".into()));
    }
    let attached = RemoteManager::attach(dir.to_path_buf(), copy.clone(), tag, sink);
    // Hosts of other builds that have since exited leave their copies behind.
    if let Ok(entries) = std::fs::read_dir(&hosts) {
        for e in entries.flatten().filter(|e| e.path() != copy) {
            let _ = std::fs::remove_file(e.path()); // fails while that host still runs
        }
    }
    attached
}

fn host_main(args: &[String]) {
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let Some(dir) = arg("--dir") else { return };
    let opts = HostOptions { dir: dir.into(), sha: arg("--sha").unwrap_or_default(), idle_exit: std::time::Duration::from_secs(20) };
    let _ = host::run_host(opts);
}

/// Branch and upstream comparison for an app folder. Runs off the UI thread;
/// with `fetch` it contacts the remote first, but never for longer than 20 s.
#[tauri::command]
async fn git_status(ctx: State<'_, Ctx>, id: String, fetch: bool) -> Res<GitInfo> {
    let path = {
        let cfg = ctx.config.lock().unwrap();
        cfg.apps.iter().find(|a| a.id == id).map(|a| PathBuf::from(&a.path)).ok_or_else(|| "unknown app".to_string())?
    };
    blocking(move || git::status(&path, fetch, std::time::Duration::from_secs(20))).await
}

fn app_path(ctx: &Ctx, id: &str, require_stopped: bool) -> Res<PathBuf> {
    let cfg = ctx.config.lock().unwrap();
    let app = cfg.apps.iter().find(|a| a.id == id).ok_or_else(|| "unknown app".to_string())?;
    if require_stopped && app.configs.iter().any(|c| ctx.manager.is_active(&c.id)) {
        return Err("Stop this app's running configurations first; changing the code under a running app can break it.".into());
    }
    Ok(PathBuf::from(&app.path))
}

#[tauri::command]
async fn git_branches(ctx: State<'_, Ctx>, id: String) -> Res<git::Branches> {
    let path = app_path(&ctx, &id, false)?;
    blocking(move || git::branches(&path)).await
}

#[tauri::command]
async fn git_checkout(ctx: State<'_, Ctx>, id: String, branch: String) -> Res<()> {
    let path = app_path(&ctx, &id, true)?;
    blocking(move || git::checkout(&path, &branch)).await?
}

/// Fast-forward-only pull. Allowed while configs run: hot-reloading apps pick the changes up.
#[tauri::command]
async fn git_pull(ctx: State<'_, Ctx>, id: String) -> Res<String> {
    let path = app_path(&ctx, &id, false)?;
    let generated = ctx.config.lock().unwrap().generated_file_patterns.clone();
    blocking(move || git::pull_ff(&path, &generated)).await?
}

/// Ports matrix: declared and actual ports of every launch configuration and compose service.
#[tauri::command]
async fn ports_overview(ctx: State<'_, Ctx>) -> Res<Vec<PortRow>> {
    let cfg = ctx.config.lock().unwrap().clone();
    let profiles = ctx.profiles.clone();
    let manager = ctx.manager.clone();
    blocking(move || {
        let mut inputs = Vec::new();
        let mut seen_compose = std::collections::HashSet::new();
        for app in &cfg.apps {
            let root = PathBuf::from(&app.path);
            for lc in &app.configs {
                let dir = lc.dir(&app.path);
                let spec = profiles
                    .iter()
                    .find(|p| p.id == lc.profile_id)
                    .and_then(|p| launch::build(app, lc, p, cfg!(windows)).ok());
                let found = spec.as_ref().and_then(|s| portmap::declared(&s.env, &s.args, &dir));
                inputs.push(PortInput {
                    id: lc.id.clone(),
                    app: app.name.clone(),
                    name: lc.name.clone(),
                    kind: PortKind::App,
                    port: found.as_ref().map(|f| f.0),
                    source: found.map(|f| f.1),
                    running: manager.is_active(&lc.id),
                    pid: manager.pid(&lc.id),
                });
                if let Some(file) = portmap::compose_for(&root, &dir) {
                    if seen_compose.insert(file.clone()) {
                        for (service, port) in portmap::compose_ports(&file) {
                            inputs.push(PortInput {
                                id: format!("docker:{}:{service}:{port}", file.display()),
                                app: app.name.clone(),
                                name: service,
                                kind: PortKind::Docker,
                                port: Some(port),
                                source: file.file_name().map(|n| n.to_string_lossy().to_string()),
                                running: false,
                                pid: None,
                            });
                        }
                    }
                }
            }
        }
        portmap::analyze(inputs, &portmap::listeners(), &portmap::processes())
    })
    .await
}

#[tauri::command]
async fn compose_info(ctx: State<'_, Ctx>, id: String) -> Res<ComposeInfo> {
    let file = compose_file(&ctx, &id)?;
    blocking(move || {
        let status = docker::status();
        let running = if status == DockerStatus::Running { docker::running_services(&file) } else { vec![] };
        ComposeInfo { status, running }
    })
    .await
}

#[tauri::command]
async fn compose_up(ctx: State<'_, Ctx>, id: String) -> Res<String> {
    let file = compose_file(&ctx, &id)?;
    blocking(move || docker::up(&file)).await?.map_err(err)
}

#[tauri::command]
async fn compose_stop(ctx: State<'_, Ctx>, id: String) -> Res<String> {
    let file = compose_file(&ctx, &id)?;
    blocking(move || docker::stop(&file)).await?.map_err(err)
}

/// Registers a project folder as one app, with a launch configuration for
/// every Spring Boot / TanStack Start project found in it (or its sub-folders),
/// or a single custom command when none is found.
#[tauri::command]
fn add_app(ctx: State<Ctx>, path: String) -> Res<App> {
    let dir = PathBuf::from(&path);
    let found = profiles::discover(&dir, &ctx.profiles);
    let name_of = |pid: &str| ctx.profiles.iter().find(|p| p.id == pid).map(|p| p.name.clone()).unwrap_or_default();
    let configs: Vec<LaunchConfig> = found
        .iter()
        .map(|f| {
            let shared = found.iter().filter(|o| o.profile_id == f.profile_id).count() > 1;
            let name = if shared && !f.folder.is_empty() { f.folder.clone() } else { name_of(&f.profile_id) };
            new_config(name, f.folder.clone(), f.profile_id.clone())
        })
        .collect();
    // Nothing recognised: start with an empty custom command (Python module when it looks like a Python project).
    let configs = if configs.is_empty() {
        let mut lc = new_config("Custom command".into(), String::new(), profiles::CUSTOM.into());
        let python = ["pyproject.toml", "requirements.txt", "setup.py"].iter().any(|f| dir.join(f).exists());
        lc.values.insert("kind".into(), serde_json::json!(if python { "python-module" } else { "command" }));
        vec![lc]
    } else {
        configs
    };
    let app = App { id: new_id("app"), name: folder_name(&dir), path, configs, wait_for_ready: true };
    let mut cfg = ctx.config.lock().unwrap();
    cfg.apps.push(app.clone());
    ctx.persist(&cfg)?;
    Ok(app)
}

/// Adds a launch configuration to an app. `folder` is relative to the app
/// folder (or absolute); the profile is detected unless given.
#[tauri::command]
fn add_config(ctx: State<Ctx>, app_id: String, folder: String, profile_id: Option<String>) -> Res<LaunchConfig> {
    let mut cfg = ctx.config.lock().unwrap();
    let app = cfg.apps.iter_mut().find(|a| a.id == app_id).ok_or("unknown app")?;
    let dir = LaunchConfig { folder: folder.clone(), ..new_config(String::new(), String::new(), String::new()) }.dir(&app.path);
    let profile = match profile_id {
        Some(id) => ctx.profiles.iter().find(|p| p.id == id),
        None => profiles::detect(&dir, &ctx.profiles),
    }
    .ok_or("Couldn't recognise that folder. Choose a type (e.g. Custom command) instead of auto-detect.")?;
    let label = if folder.trim().is_empty() { profile.name.clone() } else { folder_name(std::path::Path::new(folder.trim())) };
    let name = if app.configs.iter().any(|c| c.name == label) { format!("{label} {}", app.configs.len() + 1) } else { label };
    let lc = new_config(name, folder, profile.id.clone());
    app.configs.push(lc.clone());
    ctx.persist(&cfg)?;
    Ok(lc)
}

#[tauri::command]
fn save_app(ctx: State<Ctx>, app: App) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    let slot = cfg.apps.iter_mut().find(|a| a.id == app.id).ok_or("unknown app")?;
    // Edits only: configs are added/removed through their own commands, so a
    // late auto-save of a stale draft can't resurrect or drop one.
    slot.name = app.name;
    slot.wait_for_ready = app.wait_for_ready;
    for c in &mut slot.configs {
        if let Some(edited) = app.configs.iter().find(|e| e.id == c.id) {
            *c = edited.clone();
        }
    }
    ctx.persist(&cfg)
}

fn prune_groups(cfg: &mut Config, removed: &[String]) {
    for g in &mut cfg.groups {
        g.config_ids.retain(|c| !removed.contains(c));
    }
}

#[tauri::command]
fn remove_config(ctx: State<Ctx>, app_id: String, config_id: String) -> Res<()> {
    ctx.manager.stop(&config_id);
    let mut cfg = ctx.config.lock().unwrap();
    if let Some(app) = cfg.apps.iter_mut().find(|a| a.id == app_id) {
        app.configs.retain(|c| c.id != config_id);
    }
    prune_groups(&mut cfg, &[config_id]);
    ctx.persist(&cfg)
}

#[tauri::command]
fn remove_app(ctx: State<Ctx>, id: String) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    let ids: Vec<String> = cfg
        .apps
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.configs.iter().map(|c| c.id.clone()).collect())
        .unwrap_or_default();
    for c in &ids {
        ctx.manager.stop(c);
    }
    cfg.apps.retain(|a| a.id != id);
    prune_groups(&mut cfg, &ids);
    ctx.persist(&cfg)
}

#[tauri::command]
fn save_group(ctx: State<Ctx>, group: Group) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    match cfg.groups.iter_mut().find(|g| g.id == group.id) {
        Some(slot) => *slot = group,
        None => cfg.groups.push(group),
    }
    ctx.persist(&cfg)
}

#[tauri::command]
fn remove_group(ctx: State<Ctx>, id: String) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    cfg.groups.retain(|g| g.id != id);
    ctx.persist(&cfg)
}

#[tauri::command]
fn config_options(ctx: State<Ctx>, id: String) -> Res<BTreeMap<String, Vec<String>>> {
    let cfg = ctx.config.lock().unwrap();
    let (app, lc) = find_config(&cfg, &id).ok_or("unknown launch configuration")?;
    let profile = ctx.profiles.iter().find(|p| p.id == lc.profile_id).ok_or("unknown profile")?;
    Ok(profiles::resolve_options(profile, &lc.dir(&app.path)))
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CommandPreview {
    command: String,
    cwd: String,
    env: BTreeMap<String, String>,
}

/// The command a configuration would launch with, for the (possibly unsaved) edited values.
#[tauri::command]
fn preview_command(ctx: State<Ctx>, app_path: String, config: LaunchConfig) -> Res<CommandPreview> {
    let profile = ctx.profiles.iter().find(|p| p.id == config.profile_id).ok_or("unknown profile")?;
    let app = App { id: String::new(), name: String::new(), path: app_path, configs: vec![], wait_for_ready: true };
    let spec = launch::build(&app, &config, profile, cfg!(windows)).map_err(err)?;
    Ok(CommandPreview { command: spec.display, cwd: spec.cwd, env: spec.env })
}

#[tauri::command]
fn port_is_free(port: u16) -> bool {
    ports::is_free(port)
}

#[tauri::command]
fn free_port(start: u16) -> Option<u16> {
    ports::find_free(start)
}

#[tauri::command]
fn start_config(ctx: State<Ctx>, id: String) -> Res<()> {
    let spec = ctx.spec_for(&id)?;
    ctx.manager.start(&spec).map_err(err)
}

#[tauri::command]
fn stop_config(ctx: State<Ctx>, id: String) {
    ctx.manager.stop(&id);
}

#[tauri::command]
async fn restart_config(ctx: State<'_, Ctx>, id: String) -> Res<()> {
    let spec = ctx.spec_for(&id)?;
    let manager = ctx.manager.clone();
    // restart blocks while the old process exits, so keep it off the UI thread
    tauri::async_runtime::spawn_blocking(move || manager.restart(&spec))
        .await
        .map_err(err)?
        .map_err(err)
}

#[tauri::command]
fn start_app(ctx: State<Ctx>, id: String) -> Res<()> {
    let app = ctx.config.lock().unwrap().apps.iter().find(|a| a.id == id).cloned().ok_or("unknown app")?;
    start_ids(&ctx, app.configs.iter().map(|c| c.id.clone()).collect(), app.wait_for_ready)
}

#[tauri::command]
fn stop_app(ctx: State<Ctx>, id: String) -> Res<()> {
    let app = ctx.config.lock().unwrap().apps.iter().find(|a| a.id == id).cloned().ok_or("unknown app")?;
    for c in app.configs.iter().rev() {
        ctx.manager.stop(&c.id);
    }
    Ok(())
}

fn start_ids(ctx: &Ctx, ids: Vec<String>, wait_for_ready: bool) -> Res<()> {
    let specs = ids
        .iter()
        .filter(|c| !ctx.manager.is_active(c))
        .map(|c| ctx.spec_for(c))
        .collect::<Res<Vec<_>>>()?;
    ctx.manager.start_many(specs, wait_for_ready);
    Ok(())
}

#[tauri::command]
fn start_group(ctx: State<Ctx>, id: String) -> Res<()> {
    let group = ctx.config.lock().unwrap().groups.iter().find(|g| g.id == id).cloned().ok_or("unknown group")?;
    start_ids(&ctx, group.config_ids, group.wait_for_ready)
}

#[tauri::command]
fn stop_group(ctx: State<Ctx>, id: String) -> Res<()> {
    let group = ctx.config.lock().unwrap().groups.iter().find(|g| g.id == id).cloned().ok_or("unknown group")?;
    for a in group.config_ids.iter().rev() {
        ctx.manager.stop(a);
    }
    Ok(())
}

#[tauri::command]
fn get_buffer(ctx: State<Ctx>, id: String) -> String {
    ctx.manager.buffer(&id)
}

/// Opens a one-off terminal in an app's folder (or in a launch configuration's
/// working subfolder). Nothing about it is saved.
#[tauri::command]
fn open_shell(ctx: State<Ctx>, app_id: String, config_id: Option<String>, rows: u16, cols: u16) -> Res<String> {
    let dir = {
        let cfg = ctx.config.lock().unwrap();
        let app = cfg.apps.iter().find(|a| a.id == app_id).ok_or("unknown app")?;
        match config_id.and_then(|id| app.configs.iter().find(|c| c.id == id)) {
            Some(lc) => lc.dir(&app.path),
            None => PathBuf::from(&app.path),
        }
    };
    let id = new_id("sh");
    ctx.shells.open(&id, &dir, rows.max(2), cols.max(2)).map_err(err)?;
    Ok(id)
}

#[tauri::command]
fn write_shell(ctx: State<Ctx>, id: String, data: String) -> Res<()> {
    ctx.shells.write(&id, &data).map_err(err)
}

#[tauri::command]
fn resize_shell(ctx: State<Ctx>, id: String, rows: u16, cols: u16) {
    ctx.shells.resize(&id, rows.max(2), cols.max(2));
}

#[tauri::command]
fn close_shell(ctx: State<Ctx>, id: String) {
    ctx.shells.close(&id);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--host") {
        return host_main(&args);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::Service::default())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let config = config::load(&dir);
            let sink = Arc::new(TauriSink(app.handle().clone()));
            let (mut remote, mut host_notice, mut stale_host) = (None, None, false);
            if config.background_host {
                match attach_host(&dir, sink.clone()) {
                    Ok(r) => remote = Some(r),
                    Err(ConnectError::Incompatible { sha, reason, .. }) => {
                        stale_host = true;
                        host_notice = Some(format!(
                            "A background host from another version ({}) is still running apps and cannot be reattached: {reason}. Terminate it to continue; its apps will be stopped.",
                            sha.chars().take(7).collect::<String>()
                        ));
                    }
                    Err(e) => host_notice = Some(format!("Could not use the background host: {e}. Apps will stop when the launcher closes.")),
                }
            }
            let manager: Arc<dyn Runner> = match &remote {
                Some(r) => Arc::new(r.clone()),
                None => Arc::new(Manager::new(sink)),
            };
            let ctx = Ctx {
                manager,
                remote,
                host_notice,
                stale_host,
                shells: ShellManager::new(Arc::new(TauriShellSink(app.handle().clone()))),
                config: Mutex::new(config),
                dir,
                profiles: profiles::builtin(),
            };
            app.manage(ctx);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Stop every launched app before the launcher exits.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let handle = window.app_handle().clone();
                std::thread::spawn(move || {
                    let ctx = handle.state::<Ctx>();
                    ctx.shells.close_all();
                    // With the background host the apps keep running and are reattached next time.
                    if ctx.remote.is_none() {
                        ctx.manager.stop_all();
                    }
                    handle.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state, add_app, add_config, save_app, remove_app, remove_config, save_group, remove_group,
            config_options, preview_command, port_is_free, free_port, start_config, stop_config, restart_config, start_app,
            stop_app, start_group, stop_group,
            get_buffer, ports_overview, docker_status, start_docker, compose_info, compose_up, compose_stop,
            git_status, git_branches, git_checkout, git_pull,
            update_check, set_release_channel, update_start, update_progress, update_restart, host_info, set_background_host, host_kill_stale,
            open_shell, write_shell, resize_shell, close_shell
        ])
        .run(tauri::generate_context!())
        .expect("error while running App Runner");
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ignore;
    impl Sink for Ignore {
        fn output(&self, _id: &str, _data: &str) {}
        fn state(&self, _ev: &StateEvent) {}
    }

    struct IgnoreShell;
    impl ShellSink for IgnoreShell {
        fn output(&self, _id: &str, _data: &str) {}
        fn exit(&self, _id: &str) {}
    }

    /// The window stays blank and unresponsive if this never returns.
    #[test]
    fn snapshot_returns() {
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let ctx = Ctx {
                manager: Arc::new(Manager::new(Arc::new(Ignore))),
                remote: None,
                host_notice: None,
                stale_host: false,
                shells: ShellManager::new(Arc::new(IgnoreShell)),
                config: Mutex::new(Config::default()),
                dir: PathBuf::new(),
                profiles: profiles::builtin(),
            };
            snapshot(&ctx);
            done.send(()).unwrap();
        });
        assert!(result.recv_timeout(std::time::Duration::from_secs(5)).is_ok(), "snapshot deadlocked");
    }
}
