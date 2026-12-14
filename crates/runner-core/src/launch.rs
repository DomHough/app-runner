use crate::model::*;
use crate::profiles::{detect_package_manager, python_envs};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};


/// Everything the process manager needs to start an app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchSpec {
    pub id: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub env: BTreeMap<String, String>,
    pub ready_pattern: Option<String>,
    pub url_pattern: Option<String>,
    pub url_template: Option<String>,
    /// Human-readable command line, shown at the top of the console.
    pub display: String,
}

/// Stringify a selector value; `None` means "leave unset".
fn value_string(v: &Value) -> Option<String> {
    match v {
        Value::Null | Value::Bool(false) => None,
        Value::Bool(true) => Some("true".into()),
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if s.trim().is_empty() => None,
        Value::String(s) => Some(s.trim().to_string()),
        Value::Array(a) => {
            let parts: Vec<String> = a.iter().filter_map(value_string).collect();
            if parts.is_empty() { None } else { Some(parts.join(",")) }
        }
        Value::Object(_) => None,
    }
}

pub fn build(app: &App, cfg: &LaunchConfig, profile: &Profile, windows: bool) -> Result<LaunchSpec> {
    let dir = cfg.dir(&app.path);
    if !dir.is_dir() {
        bail!("Folder not found: {}", dir.display());
    }
    let dir = dir.as_path();
    let mut env = profile.env.clone();
    let mut field_args: Vec<String> = Vec::new();

    for f in &profile.fields {
        let raw = cfg.values.get(&f.key).or(f.default.as_ref());
        let Some(value) = raw.and_then(value_string) else { continue };
        let target = cfg.targets.get(&f.key).or(f.target.as_ref());
        match target {
            Some(Target::Env(name)) => {
                env.insert(name.clone(), value);
            }
            Some(Target::Arg(template)) => {
                field_args.extend(template.split_whitespace().map(|p| p.replace("{value}", &value)));
            }
            None => {}
        }
    }
    env.extend(cfg.extra_env.clone());

    let (mut program, mut args) = match &profile.launcher {
        Launcher::Maven { goals } => {
            let wrapper = dir.join(if windows { "mvnw.cmd" } else { "mvnw" });
            let program = if wrapper.exists() {
                if windows {
                    // Relative to the working directory: a quoted absolute path breaks
                    // `cmd /C` as soon as another argument needs quoting.
                    ".\\mvnw.cmd".into()
                } else {
                    wrapper.to_string_lossy().to_string()
                }
            } else if windows {
                "mvn.cmd".into()
            } else {
                "mvn".into()
            };
            let mut args = goals.clone();
            args.extend(field_args);
            (program, args)
        }
        Launcher::Node { script } => {
            let pm = cfg
                .values
                .get("pm")
                .and_then(value_string)
                .unwrap_or_else(|| detect_package_manager(dir).to_string());
            let mut args = vec!["run".to_string(), script.clone()];
            if pm == "npm" && !field_args.is_empty() {
                args.push("--".into());
            }
            args.extend(field_args);
            (if windows { format!("{pm}.cmd") } else { pm.clone() }, args)
        }
        Launcher::CustomCommand => custom_command(cfg, dir, windows, &mut env)?,
        Launcher::Custom { program, args } => {
            let mut all = args.clone();
            all.extend(field_args);
            (program.clone(), all)
        }
    };

    let display = std::iter::once(program.as_str()).chain(args.iter().map(String::as_str)).map(quote).collect::<Vec<_>>().join(" ");
    if windows && !is_absolute(&program) {
        // .cmd shims (mvn, npm, pnpm, yarn) need cmd.exe to run.
        args.insert(0, program);
        args.insert(0, "/C".into());
        program = "cmd".into();
    }
    let ready_pattern = match cfg.values.get("ready").and_then(value_string) {
        Some(r) if matches!(profile.launcher, Launcher::CustomCommand) => {
            regex::Regex::new(&r).map_err(|e| anyhow::anyhow!("Invalid ready pattern: {e}"))?;
            Some(r)
        }
        _ => profile.ready_pattern.clone(),
    };
    Ok(LaunchSpec {
        id: cfg.id.clone(),
        program,
        args,
        cwd: dir.to_string_lossy().to_string(),
        env,
        ready_pattern,
        url_pattern: profile.url_pattern.clone(),
        url_template: profile.url_template.clone(),
        display,
    })
}

fn quote(s: &str) -> String {
    if s.is_empty() || s.contains(char::is_whitespace) { format!("\"{s}\"") } else { s.to_string() }
}

/// Windows or Unix absolute path (checked by shape, so it works for either on any host).
fn is_absolute(p: &str) -> bool {
    p.starts_with('/') || p.starts_with("\\\\") || p.as_bytes().get(1) == Some(&b':')
}

/// Splits a command line into words. Single or double quotes group words; there is
/// no escape processing, so Windows paths keep their backslashes.
pub fn split_command(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started || !cur.is_empty() {
                    words.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            (None, c) => cur.push(c),
        }
    }
    if started || !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// The `bin` (Unix) / `Scripts` (Windows) folder and interpreter of a virtual environment.
fn venv_paths(root: &Path, windows: bool) -> (PathBuf, String) {
    let bin = root.join(if windows { "Scripts" } else { "bin" });
    let exe = bin.join(if windows { "python.exe" } else { "python" });
    (bin, exe.to_string_lossy().to_string())
}

/// Program and arguments of a "Custom command" configuration, by its `kind` value:
/// `command` (a command line), `python-module`, `python-script` or `package-script`.
/// A chosen (or, for Python kinds, detected) virtual environment is activated the way
/// `activate` does it: `VIRTUAL_ENV` set and its scripts folder first on `PATH`.
fn custom_command(cfg: &LaunchConfig, dir: &Path, windows: bool, env: &mut BTreeMap<String, String>) -> Result<(String, Vec<String>)> {
    let text = |k: &str| cfg.values.get(k).and_then(value_string).unwrap_or_default();
    let kind = match text("kind").as_str() {
        "" => "command".to_string(),
        k => k.to_string(),
    };
    let main = text("command");
    if main.is_empty() {
        bail!("Enter a command to run");
    }
    let extra = split_command(&text("args"));
    let python_kind = kind == "python-module" || kind == "python-script";

    let chosen = text("python");
    let venv: Option<PathBuf> = if !chosen.is_empty() {
        let p = PathBuf::from(&chosen);
        if !p.is_dir() {
            bail!("Python environment not found: {chosen}");
        }
        Some(p)
    } else if python_kind {
        python_envs(dir).into_iter().next().map(PathBuf::from)
    } else {
        None
    };
    let mut interpreter = if windows { "python".to_string() } else { "python3".to_string() };
    if let Some(root) = &venv {
        let (bin, exe) = venv_paths(root, windows);
        let sep = if windows { ';' } else { ':' };
        let path = std::env::var("PATH").unwrap_or_default();
        env.insert("VIRTUAL_ENV".into(), root.to_string_lossy().to_string());
        env.insert("PATH".into(), format!("{}{sep}{path}", bin.to_string_lossy()));
        interpreter = exe;
    }

    Ok(match kind.as_str() {
        "python-module" => {
            let mut args = vec!["-u".to_string(), "-m".into(), main];
            args.extend(extra);
            (interpreter, args)
        }
        "python-script" => {
            let mut args = vec!["-u".to_string(), main];
            args.extend(extra);
            (interpreter, args)
        }
        "package-script" => {
            let pm = Some(text("pm")).filter(|p| !p.is_empty()).unwrap_or_else(|| detect_package_manager(dir).to_string());
            let mut args = vec!["run".to_string(), main];
            if pm == "npm" && !extra.is_empty() {
                args.push("--".into());
            }
            args.extend(extra);
            (if windows { format!("{pm}.cmd") } else { pm }, args)
        }
        _ => {
            let mut words = split_command(&main);
            let program = words.remove(0);
            words.extend(extra);
            (program, words)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{builtin, SPRING_BOOT, TANSTACK_START};
    use serde_json::json;

    /// An app with a single configuration; returns both for convenience.
    fn app(dir: &Path, profile: &str) -> (App, LaunchConfig) {
        let cfg = LaunchConfig {
            id: "x".into(),
            name: "x".into(),
            folder: String::new(),
            profile_id: profile.into(),
            values: Default::default(),
            targets: Default::default(),
            extra_env: Default::default(),
        };
        let app = App {
            id: "app".into(),
            name: "x".into(),
            path: dir.to_string_lossy().to_string(),
            configs: vec![cfg.clone()],
            wait_for_ready: true,
        };
        (app, cfg)
    }

    fn profile(id: &str) -> Profile {
        builtin().into_iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn spring_uses_maven_and_env_selectors() {
        let dir = tempfile::tempdir().unwrap();
        let (app, mut a) = app(dir.path(), SPRING_BOOT);
        a.values.insert("port".into(), json!(8081));
        a.values.insert("profiles".into(), json!(["local", "dev"]));
        a.values.insert("jvmArgs".into(), json!("-Xmx512m -Dfoo=bar"));
        let s = build(&app, &a, &profile(SPRING_BOOT), false).unwrap();
        assert_eq!(s.program, "mvn");
        assert_eq!(s.env["SERVER_PORT"], "8081");
        assert_eq!(s.env["SPRING_PROFILES_ACTIVE"], "local,dev");
        assert_eq!(s.env["SPRING_OUTPUT_ANSI_ENABLED"], "always");
        assert_eq!(s.args[0], "spring-boot:run");
        assert_eq!(s.args.last().unwrap(), "-Dspring-boot.run.jvmArguments=-Xmx512m -Dfoo=bar");
    }

    #[test]
    fn maven_wrapper_preferred_and_windows_wrapped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mvnw.cmd"), "").unwrap();
        let (app, a) = app(dir.path(), SPRING_BOOT);
        let s = build(&app, &a, &profile(SPRING_BOOT), true).unwrap();
        assert_eq!(s.program, "cmd");
        assert_eq!(s.args[0], "/C");
        assert!(s.args[1].ends_with("mvnw.cmd"));
    }

    #[test]
    fn tanstack_port_arg_and_npm_separator() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bun.lock"), "").unwrap();
        let (app, mut a) = app(dir.path(), TANSTACK_START);
        let s = build(&app, &a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!((s.program.as_str(), s.args.join(" ")), ("bun", "run dev --port 3000".to_string()));

        a.values.insert("pm".into(), json!("npm"));
        let s = build(&app, &a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!(s.args.join(" "), "run dev -- --port 3000");

        // switch the port to an env var instead
        a.targets.insert("port".into(), Target::Env("PORT".into()));
        let s = build(&app, &a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!(s.args.join(" "), "run dev");
        assert_eq!(s.env["PORT"], "3000");
    }

    #[test]
    fn missing_folder_is_an_error() {
        let (app, a) = app(Path::new("/definitely/not/here"), SPRING_BOOT);
        assert!(build(&app, &a, &profile(SPRING_BOOT), false).is_err());
    }

    #[test]
    fn config_subfolder_is_the_working_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/bun.lock"), "").unwrap();
        let (app, mut a) = app(dir.path(), TANSTACK_START);
        a.folder = "web".into();
        let s = build(&app, &a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!(s.id, "x");
        assert_eq!(s.program, "bun");
        assert!(s.cwd.ends_with("web"));
        a.folder = "missing".into();
        assert!(build(&app, &a, &profile(TANSTACK_START), false).is_err());
    }

    fn custom(dir: &Path, values: &[(&str, serde_json::Value)]) -> (App, LaunchConfig) {
        let (app, mut c) = app(dir, crate::profiles::CUSTOM);
        for (k, v) in values {
            c.values.insert(k.to_string(), v.clone());
        }
        (app, c)
    }

    #[test]
    fn splits_command_lines_with_quotes() {
        assert_eq!(split_command(r#"python -m "my mod" 'a b' c\d"#), vec!["python", "-m", "my mod", "a b", r"c\d"]);
        assert_eq!(split_command("  x   y "), vec!["x", "y"]);
        assert_eq!(split_command(r#"x """#), vec!["x", ""]);
    }

    #[test]
    fn custom_generic_command_runs_through_cmd_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let (app, c) = custom(dir.path(), &[("command", json!("uvicorn app:main --reload")), ("args", json!("--port 9000"))]);
        let p = profile(crate::profiles::CUSTOM);
        let s = build(&app, &c, &p, false).unwrap();
        assert_eq!((s.program.as_str(), s.args.join(" ")), ("uvicorn", "app:main --reload --port 9000".to_string()));
        assert_eq!(s.env["PYTHONUNBUFFERED"], "1");
        let w = build(&app, &c, &p, true).unwrap();
        assert_eq!((w.program.as_str(), w.args[0].as_str(), w.args[1].as_str()), ("cmd", "/C", "uvicorn"));
    }

    #[test]
    fn custom_command_is_required() {
        let dir = tempfile::tempdir().unwrap();
        let (app, c) = custom(dir.path(), &[]);
        assert!(build(&app, &c, &profile(crate::profiles::CUSTOM), false).is_err());
    }

    #[test]
    fn python_module_uses_detected_venv_on_windows_and_unix() {
        let root = tempfile::tempdir().unwrap();
        let venv = root.path().join(".venv");
        std::fs::create_dir_all(&venv).unwrap();
        std::fs::write(venv.join("pyvenv.cfg"), "").unwrap();
        let sub = root.path().join("worker");
        std::fs::create_dir(&sub).unwrap();
        let (mut app, mut c) = custom(root.path(), &[("kind", json!("python-module")), ("command", json!("quantengine.worker"))]);
        c.folder = "worker".into();
        app.configs = vec![c.clone()];
        let p = profile(crate::profiles::CUSTOM);

        let u = build(&app, &c, &p, false).unwrap();
        assert!(u.program.replace('\\', "/").ends_with(".venv/bin/python"), "{}", u.program);
        assert_eq!(u.args, vec!["-u", "-m", "quantengine.worker"]);
        assert!(u.env["PATH"].starts_with(&format!("{}", venv.join("bin").display())));
        assert_eq!(u.env["VIRTUAL_ENV"], venv.to_string_lossy());

        // an absolute interpreter path is started directly, not through cmd (spaces in paths)
        let w = build(&app, &c, &p, true).unwrap();
        assert!(w.program.ends_with("python.exe") && w.program != "cmd", "{}", w.program);
        assert!(w.env["PATH"].contains("Scripts;"));
    }

    #[test]
    fn python_without_venv_and_package_script() {
        let dir = tempfile::tempdir().unwrap();
        let p = profile(crate::profiles::CUSTOM);
        let (app, c) = custom(dir.path(), &[("kind", json!("python-script")), ("command", json!("main.py")), ("args", json!("--x 1"))]);
        let s = build(&app, &c, &p, true).unwrap();
        assert_eq!((s.program.as_str(), s.args.join(" ")), ("cmd", "/C python -u main.py --x 1".to_string()));

        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        let (app, c) = custom(dir.path(), &[("kind", json!("package-script")), ("command", json!("worker")), ("args", json!("--a"))]);
        let s = build(&app, &c, &p, false).unwrap();
        assert_eq!((s.program.as_str(), s.args.join(" ")), ("pnpm", "run worker --a".to_string()));
        let (app, c) = custom(dir.path(), &[("kind", json!("package-script")), ("command", json!("w")), ("pm", json!("npm")), ("args", json!("--a"))]);
        assert_eq!(build(&app, &c, &p, false).unwrap().args.join(" "), "run w -- --a");
    }

    #[test]
    fn invalid_ready_pattern_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (app, c) = custom(dir.path(), &[("command", json!("x")), ("ready", json!("("))]);
        assert!(build(&app, &c, &profile(crate::profiles::CUSTOM), false).is_err());
        let (app, c) = custom(dir.path(), &[("command", json!("x")), ("ready", json!("listening"))]);
        assert_eq!(build(&app, &c, &profile(crate::profiles::CUSTOM), false).unwrap().ready_pattern.as_deref(), Some("listening"));
    }
}
