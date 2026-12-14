#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod update;

use runner_core::config;
use runner_core::docker::{self, DockerStatus};
use runner_core::git::{self, GitInfo};
use runner_core::launch::{self, LaunchSpec};
use runner_core::model::{App, Config, Group, LaunchConfig, Profile};
use runner_core::ports;
use runner_core::process::{Manager, Sink, StateEvent};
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
    manager: Manager,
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

/// Compares the commit this launcher was built from with master on origin.
#[tauri::command]
async fn update_check() -> Res<update::UpdateInfo> {
    blocking(update::check).await
}

#[tauri::command]
fn update_start(ctx: State<Ctx>) -> Res<()> {
    update::start(&ctx.dir)
}

#[tauri::command]
fn update_progress(ctx: State<Ctx>) -> update::Progress {
    update::progress(&ctx.dir)
}

/// Stops everything and exits so the (already built) update can install itself.
#[tauri::command]
fn update_restart(app: AppHandle, ctx: State<Ctx>) -> Res<()> {
    update::approve(&ctx.dir)?;
    std::thread::spawn(move || {
        app.state::<Ctx>().shells.close_all();
        app.state::<Ctx>().manager.stop_all();
        app.exit(0);
    });
    Ok(())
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
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let ctx = Ctx {
                manager: Manager::new(Arc::new(TauriSink(app.handle().clone()))),
                shells: ShellManager::new(Arc::new(TauriShellSink(app.handle().clone()))),
                config: Mutex::new(config::load(&dir)),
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
                    handle.state::<Ctx>().shells.close_all();
                    handle.state::<Ctx>().manager.stop_all();
                    handle.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state, add_app, add_config, save_app, remove_app, remove_config, save_group, remove_group,
            config_options, preview_command, port_is_free, free_port, start_config, stop_config, restart_config, start_app,
            stop_app, start_group, stop_group,
            get_buffer, docker_status, start_docker, compose_info, compose_up, compose_stop,
            git_status, git_branches, git_checkout, git_pull,
            update_check, update_start, update_progress, update_restart,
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
                manager: Manager::new(Arc::new(Ignore)),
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
