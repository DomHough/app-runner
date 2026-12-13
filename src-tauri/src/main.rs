#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use runner_core::config;
use runner_core::launch::{self, LaunchSpec};
use runner_core::model::{App, Config, Group, Profile};
use runner_core::ports;
use runner_core::process::{Manager, Sink, StateEvent};
use runner_core::profiles;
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

struct Ctx {
    manager: Manager,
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

    fn spec_for(&self, id: &str) -> Res<LaunchSpec> {
        let cfg = self.config.lock().unwrap();
        let app = cfg.apps.iter().find(|a| a.id == id).ok_or("unknown app")?;
        let profile = self
            .profiles
            .iter()
            .find(|p| p.id == app.profile_id)
            .ok_or("unknown profile")?;
        launch::build(app, profile, cfg!(windows)).map_err(err)
    }
}

#[derive(Serialize)]
struct Snapshot {
    config: Config,
    profiles: Vec<Profile>,
    states: Vec<StateEvent>,
}

#[tauri::command]
fn get_state(ctx: State<Ctx>) -> Snapshot {
    Snapshot {
        config: ctx.config.lock().unwrap().clone(),
        profiles: ctx.profiles.clone(),
        states: ctx.manager.all_states(),
    }
}

#[tauri::command]
fn add_app(ctx: State<Ctx>, path: String) -> Res<App> {
    let dir = PathBuf::from(&path);
    let profile = profiles::detect(&dir, &ctx.profiles)
        .ok_or("Couldn't recognise this folder as a Spring Boot or TanStack Start project.")?;
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "app".into());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let app = App {
        id: format!("app-{nanos:x}"),
        name,
        path,
        profile_id: profile.id.clone(),
        values: BTreeMap::new(),
        targets: BTreeMap::new(),
        extra_env: BTreeMap::new(),
    };
    let mut cfg = ctx.config.lock().unwrap();
    cfg.apps.push(app.clone());
    ctx.persist(&cfg)?;
    Ok(app)
}

#[tauri::command]
fn save_app(ctx: State<Ctx>, app: App) -> Res<()> {
    let mut cfg = ctx.config.lock().unwrap();
    let slot = cfg.apps.iter_mut().find(|a| a.id == app.id).ok_or("unknown app")?;
    *slot = app;
    ctx.persist(&cfg)
}

#[tauri::command]
fn remove_app(ctx: State<Ctx>, id: String) -> Res<()> {
    ctx.manager.stop(&id);
    let mut cfg = ctx.config.lock().unwrap();
    cfg.apps.retain(|a| a.id != id);
    for g in &mut cfg.groups {
        g.app_ids.retain(|a| a != &id);
    }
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
fn app_options(ctx: State<Ctx>, id: String) -> Res<BTreeMap<String, Vec<String>>> {
    let cfg = ctx.config.lock().unwrap();
    let app = cfg.apps.iter().find(|a| a.id == id).ok_or("unknown app")?;
    let profile = ctx.profiles.iter().find(|p| p.id == app.profile_id).ok_or("unknown profile")?;
    Ok(profiles::resolve_options(profile, std::path::Path::new(&app.path)))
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
fn start_app(ctx: State<Ctx>, id: String) -> Res<()> {
    let spec = ctx.spec_for(&id)?;
    ctx.manager.start(&spec).map_err(err)
}

#[tauri::command]
fn stop_app(ctx: State<Ctx>, id: String) {
    ctx.manager.stop(&id);
}

#[tauri::command]
async fn restart_app(ctx: State<'_, Ctx>, id: String) -> Res<()> {
    let spec = ctx.spec_for(&id)?;
    let manager = ctx.manager.clone();
    // restart blocks while the old process exits, so keep it off the UI thread
    tauri::async_runtime::spawn_blocking(move || manager.restart(&spec))
        .await
        .map_err(err)?
        .map_err(err)
}

#[tauri::command]
fn start_group(ctx: State<Ctx>, id: String) -> Res<()> {
    let group = ctx.config.lock().unwrap().groups.iter().find(|g| g.id == id).cloned().ok_or("unknown group")?;
    let specs = group
        .app_ids
        .iter()
        .filter(|a| !ctx.manager.is_active(a))
        .map(|a| ctx.spec_for(a))
        .collect::<Res<Vec<_>>>()?;
    ctx.manager.start_many(specs, group.wait_for_ready);
    Ok(())
}

#[tauri::command]
fn stop_group(ctx: State<Ctx>, id: String) -> Res<()> {
    let group = ctx.config.lock().unwrap().groups.iter().find(|g| g.id == id).cloned().ok_or("unknown group")?;
    for a in group.app_ids.iter().rev() {
        ctx.manager.stop(a);
    }
    Ok(())
}

#[tauri::command]
fn get_buffer(ctx: State<Ctx>, id: String) -> String {
    ctx.manager.buffer(&id)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            let ctx = Ctx {
                manager: Manager::new(Arc::new(TauriSink(app.handle().clone()))),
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
                    handle.state::<Ctx>().manager.stop_all();
                    handle.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state, add_app, save_app, remove_app, save_group, remove_group, app_options,
            port_is_free, free_port, start_app, stop_app, restart_app, start_group, stop_group,
            get_buffer
        ])
        .run(tauri::generate_context!())
        .expect("error while running App Runner");
}
