use crate::model::*;
use crate::profiles::detect_package_manager;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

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

pub fn build(app: &App, profile: &Profile, windows: bool) -> Result<LaunchSpec> {
    if !Path::new(&app.path).is_dir() {
        bail!("Folder not found: {}", app.path);
    }
    let mut env = profile.env.clone();
    let mut field_args: Vec<String> = Vec::new();

    for f in &profile.fields {
        let raw = app.values.get(&f.key).or(f.default.as_ref());
        let Some(value) = raw.and_then(value_string) else { continue };
        let target = app.targets.get(&f.key).or(f.target.as_ref());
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
    env.extend(app.extra_env.clone());

    let dir = Path::new(&app.path);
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
            let pm = app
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
        Launcher::Custom { program, args } => {
            let mut all = args.clone();
            all.extend(field_args);
            (program.clone(), all)
        }
    };

    let display = format!("{} {}", program, args.join(" "));
    if windows {
        // .cmd shims (mvn, npm, pnpm, yarn) need cmd.exe to run.
        args.insert(0, program);
        args.insert(0, "/C".into());
        program = "cmd".into();
    }
    Ok(LaunchSpec {
        id: app.id.clone(),
        program,
        args,
        cwd: app.path.clone(),
        env,
        ready_pattern: profile.ready_pattern.clone(),
        url_pattern: profile.url_pattern.clone(),
        url_template: profile.url_template.clone(),
        display,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{builtin, SPRING_BOOT, TANSTACK_START};
    use serde_json::json;

    fn app(dir: &Path, profile: &str) -> App {
        App {
            id: "x".into(),
            name: "x".into(),
            path: dir.to_string_lossy().to_string(),
            profile_id: profile.into(),
            values: Default::default(),
            targets: Default::default(),
            extra_env: Default::default(),
        }
    }

    fn profile(id: &str) -> Profile {
        builtin().into_iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn spring_uses_maven_and_env_selectors() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app(dir.path(), SPRING_BOOT);
        a.values.insert("port".into(), json!(8081));
        a.values.insert("profiles".into(), json!(["local", "dev"]));
        a.values.insert("jvmArgs".into(), json!("-Xmx512m -Dfoo=bar"));
        let s = build(&a, &profile(SPRING_BOOT), false).unwrap();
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
        let a = app(dir.path(), SPRING_BOOT);
        let s = build(&a, &profile(SPRING_BOOT), true).unwrap();
        assert_eq!(s.program, "cmd");
        assert_eq!(s.args[0], "/C");
        assert!(s.args[1].ends_with("mvnw.cmd"));
    }

    #[test]
    fn tanstack_port_arg_and_npm_separator() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("bun.lock"), "").unwrap();
        let mut a = app(dir.path(), TANSTACK_START);
        let s = build(&a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!((s.program.as_str(), s.args.join(" ")), ("bun", "run dev --port 3000".to_string()));

        a.values.insert("pm".into(), json!("npm"));
        let s = build(&a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!(s.args.join(" "), "run dev -- --port 3000");

        // switch the port to an env var instead
        a.targets.insert("port".into(), Target::Env("PORT".into()));
        let s = build(&a, &profile(TANSTACK_START), false).unwrap();
        assert_eq!(s.args.join(" "), "run dev");
        assert_eq!(s.env["PORT"], "3000");
    }

    #[test]
    fn missing_folder_is_an_error() {
        let a = app(Path::new("/definitely/not/here"), SPRING_BOOT);
        assert!(build(&a, &profile(SPRING_BOOT), false).is_err());
    }
}
