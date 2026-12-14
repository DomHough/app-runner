use crate::model::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SPRING_BOOT: &str = "spring-boot";
pub const TANSTACK_START: &str = "tanstack-start";
pub const CUSTOM: &str = "custom";

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

fn rule(file: &str, contains: &str) -> DetectRule {
    DetectRule { file: file.into(), contains: contains.into() }
}

/// Profiles that ship with the app. User-defined profiles can be added later
/// with the same shape (see `Profile`).
pub fn builtin() -> Vec<Profile> {
    vec![
        Profile {
            id: SPRING_BOOT.into(),
            name: "Spring Boot".into(),
            detect: vec![
                rule("pom.xml", "spring-boot"),
                rule("build.gradle", "org.springframework.boot"),
                rule("build.gradle.kts", "org.springframework.boot"),
            ],
            launcher: Launcher::Maven {
                goals: vec!["spring-boot:run".into(), "-Dstyle.color=always".into()],
            },
            ready_pattern: Some(r"Started \S+ in [\d.]+ seconds".into()),
            url_pattern: Some(r"(?:Tomcat|Jetty|Netty|Undertow) started on ports?(?:\(s\))?:?\s+(\d+)".into()),
            url_template: Some("http://localhost:{1}".into()),
            env: env(&[("SPRING_OUTPUT_ANSI_ENABLED", "always"), ("TERM", "xterm-256color")]),
            fields: vec![
                Field {
                    key: "port".into(),
                    label: "Server port".into(),
                    kind: FieldKind::Port,
                    target: Some(Target::Env("SERVER_PORT".into())),
                    default: Some(json!(8080)),
                    options: None,
                    target_editable: true,
                },
                Field {
                    key: "profiles".into(),
                    label: "Spring profiles".into(),
                    kind: FieldKind::Multiselect,
                    target: Some(Target::Env("SPRING_PROFILES_ACTIVE".into())),
                    default: None,
                    options: Some(OptionsSource::SpringProfiles),
                    target_editable: false,
                },
                Field {
                    key: "jdk".into(),
                    label: "JDK".into(),
                    kind: FieldKind::Select,
                    target: Some(Target::Env("JAVA_HOME".into())),
                    default: None,
                    options: Some(OptionsSource::Jdks),
                    target_editable: false,
                },
                Field {
                    key: "jvmArgs".into(),
                    label: "JVM args".into(),
                    kind: FieldKind::Text,
                    target: Some(Target::Arg("-Dspring-boot.run.jvmArguments={value}".into())),
                    default: None,
                    options: None,
                    target_editable: false,
                },
            ],
        },
        Profile {
            id: TANSTACK_START.into(),
            name: "TanStack Start".into(),
            detect: vec![
                rule("package.json", "@tanstack/react-start"),
                rule("package.json", "@tanstack/solid-start"),
                rule("package.json", "@tanstack/start"),
            ],
            launcher: Launcher::Node { script: "dev".into() },
            ready_pattern: Some(r"Local:\s+https?://".into()),
            url_pattern: Some(r"Local:\s+(https?://\S+)".into()),
            url_template: Some("{1}".into()),
            env: env(&[("FORCE_COLOR", "1"), ("TERM", "xterm-256color")]),
            fields: vec![
                Field {
                    key: "port".into(),
                    label: "Port".into(),
                    kind: FieldKind::Port,
                    target: Some(Target::Arg("--port {value}".into())),
                    default: Some(json!(3000)),
                    options: None,
                    target_editable: true,
                },
                Field {
                    key: "pm".into(),
                    label: "Package manager".into(),
                    kind: FieldKind::Select,
                    target: None,
                    default: None,
                    options: Some(OptionsSource::PackageManagers),
                    target_editable: false,
                },
            ],
        },
        Profile {
            id: CUSTOM.into(),
            name: "Custom command".into(),
            detect: vec![],
            launcher: Launcher::CustomCommand,
            ready_pattern: None,
            url_pattern: Some(r#"(https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1?\])(?::\d+)?[^\s'"<>)]*)"#.into()),
            url_template: Some("{1}".into()),
            env: env(&[("FORCE_COLOR", "1"), ("PYTHONUNBUFFERED", "1"), ("PYTHONIOENCODING", "utf-8"), ("TERM", "xterm-256color")]),
            fields: vec![
                Field {
                    key: "python".into(),
                    label: "Python environment (venv)".into(),
                    kind: FieldKind::Select,
                    target: None,
                    default: None,
                    options: Some(OptionsSource::PythonEnvs),
                    target_editable: false,
                },
                Field {
                    key: "ready".into(),
                    label: "Ready when output matches (regex, optional)".into(),
                    kind: FieldKind::Text,
                    target: None,
                    default: None,
                    options: None,
                    target_editable: false,
                },
            ],
        },
    ]
}

/// Virtual environments (folders with a `pyvenv.cfg`) in `dir` and up to three parents,
/// nearest first. Absolute paths.
pub fn python_envs(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for base in dir.ancestors().take(4) {
        for name in [".venv", "venv", "env", ".virtualenv"] {
            let candidate = base.join(name);
            if candidate.join("pyvenv.cfg").is_file() {
                found.push(candidate.to_string_lossy().to_string());
            }
        }
    }
    found
}

/// Which profile (if any) fits the folder. First match in `profiles` order wins.
pub fn detect<'a>(dir: &Path, profiles: &'a [Profile]) -> Option<&'a Profile> {
    profiles.iter().find(|p| {
        p.detect.iter().any(|r| {
            std::fs::read_to_string(dir.join(&r.file))
                .map(|t| t.contains(&r.contains))
                .unwrap_or(false)
        })
    })
}

/// A launchable project found inside an app folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// Relative to the app folder; empty for the folder itself.
    pub folder: String,
    pub profile_id: String,
}

/// Looks for launchable projects in `root` itself and up to two levels of
/// sub-folders (e.g. `backend/`, `frontend/`, `apps/web/` of a monorepo).
/// A folder that is itself a project is not searched further.
pub fn discover(root: &Path, profiles: &[Profile]) -> Vec<Found> {
    let mut found = Vec::new();
    walk(root, "", 0, profiles, &mut found);
    found
}

fn walk(dir: &Path, rel: &str, depth: u32, profiles: &[Profile], out: &mut Vec<Found>) {
    if let Some(p) = detect(dir, profiles) {
        out.push(Found { folder: rel.to_string(), profile_id: p.id.clone() });
        return;
    }
    if depth >= 2 {
        return;
    }
    let mut subs: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with('.') && !matches!(n.as_str(), "node_modules" | "target" | "build" | "dist" | "out"))
        .collect();
    subs.sort();
    for sub in subs {
        let child = if rel.is_empty() { sub.clone() } else { format!("{rel}/{sub}") };
        walk(&dir.join(&sub), &child, depth + 1, profiles, out);
    }
}

/// Lockfile-based package manager guess.
pub fn detect_package_manager(dir: &Path) -> &'static str {
    if dir.join("bun.lock").exists() || dir.join("bun.lockb").exists() {
        "bun"
    } else if dir.join("pnpm-lock.yaml").exists() {
        "pnpm"
    } else if dir.join("yarn.lock").exists() {
        "yarn"
    } else {
        "npm"
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
}

fn spring_profiles(dir: &Path) -> Vec<String> {
    let res = dir.join("src/main/resources");
    let mut found = Vec::new();
    for d in [res.clone(), res.join("config"), dir.join("config")] {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("application") || !(name.ends_with(".yml") || name.ends_with(".yaml") || name.ends_with(".properties")) {
                continue;
            }
            if let Some(stem) = name.strip_prefix("application-").and_then(|r| {
                r.strip_suffix(".yml").or_else(|| r.strip_suffix(".yaml")).or_else(|| r.strip_suffix(".properties"))
            }) {
                found.push(stem.to_string());
            }
            if let Ok(text) = std::fs::read_to_string(e.path()) {
                found.extend(profile_groups(&text, name.ends_with(".properties")));
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Names declared as `spring.profiles.group.<name>` (properties) or under a
/// `group:` key in yaml. A plain-text scan, so exotic yaml may be missed.
fn profile_groups(text: &str, properties: bool) -> Vec<String> {
    let mut out = Vec::new();
    if properties {
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("spring.profiles.group.") {
                if let Some((name, _)) = rest.split_once(['=', ':']) {
                    out.push(name.trim().to_string());
                }
            }
        }
        return out;
    }
    let mut group_indent: Option<usize> = None;
    let mut child_indent: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let ind = line.len() - line.trim_start().len();
        match group_indent {
            None => {
                if let Some(rest) = t.strip_prefix("spring.profiles.group.") {
                    if let Some((n, _)) = rest.split_once(':') {
                        out.push(n.trim().to_string());
                    }
                } else if t == "group:" {
                    group_indent = Some(ind);
                }
            }
            Some(g) => {
                if ind <= g {
                    group_indent = None;
                    child_indent = None;
                    if t == "group:" {
                        group_indent = Some(ind);
                    }
                    continue;
                }
                let c = *child_indent.get_or_insert(ind);
                if ind == c && !t.starts_with('-') {
                    if let Some((n, _)) = t.split_once(':') {
                        out.push(n.trim().trim_matches(['"', '\'']).to_string());
                    }
                }
            }
        }
    }
    out
}

fn jdks() -> Vec<String> {
    let Some(h) = home() else { return vec![] };
    let mut found: Vec<String> = std::fs::read_dir(h.join(".jdks"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.path().to_string_lossy().to_string())
        .collect();
    found.sort();
    found
}

/// Resolve each select/multiselect field's choices for a given app folder.
pub fn resolve_options(profile: &Profile, dir: &Path) -> BTreeMap<String, Vec<String>> {
    profile
        .fields
        .iter()
        .filter_map(|f| {
            let list = match f.options.as_ref()? {
                OptionsSource::Fixed(v) => v.clone(),
                OptionsSource::SpringProfiles => spring_profiles(dir),
                OptionsSource::Jdks => jdks(),
                OptionsSource::PythonEnvs => python_envs(dir),
                OptionsSource::PackageManagers => {
                    ["bun", "pnpm", "yarn", "npm"].iter().map(|s| s.to_string()).collect()
                }
            };
            Some((f.key.clone(), list))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_profiles_come_from_the_configurations_own_subfolder() {
        let root = tempfile::tempdir().unwrap();
        let res = root.path().join("services/api/src/main/resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(res.join("application-dev.properties"), "").unwrap();
        std::fs::write(root.path().join("application-ignored.yml"), "").unwrap();
        let opts = resolve_options(&builtin()[0], &root.path().join("services/api"));
        assert_eq!(opts["profiles"], vec!["dev"]);
    }

    #[test]
    fn spring_profile_groups_are_listed() {
        let root = tempfile::tempdir().unwrap();
        let res = root.path().join("src/main/resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(
            res.join("application.yml"),
            "spring:\n  profiles:\n    group:\n      prodlike:\n        - prod\n        - metrics\n      qa: [a, b]\nserver:\n  port: 1\n",
        )
        .unwrap();
        std::fs::write(res.join("application-local.properties"), "spring.profiles.group.mine=local,dev\n").unwrap();
        let opts = resolve_options(&builtin()[0], root.path());
        assert_eq!(opts["profiles"], vec!["local", "mine", "prodlike", "qa"]);
    }

    #[test]
    fn detects_profiles_and_spring_options() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = builtin();
        assert!(detect(dir.path(), &profiles).is_none());

        std::fs::write(dir.path().join("pom.xml"), "<artifactId>spring-boot-starter</artifactId>").unwrap();
        assert_eq!(detect(dir.path(), &profiles).unwrap().id, SPRING_BOOT);
        let res = dir.path().join("src/main/resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(res.join("application-local.yml"), "").unwrap();
        std::fs::write(res.join("application-prod.properties"), "").unwrap();
        std::fs::write(res.join("application.yml"), "").unwrap();
        let opts = resolve_options(&profiles[0], dir.path());
        assert_eq!(opts["profiles"], vec!["local", "prod"]);

        let ts = tempfile::tempdir().unwrap();
        std::fs::write(ts.path().join("package.json"), r#"{"dependencies":{"@tanstack/react-start":"1"}}"#).unwrap();
        std::fs::write(ts.path().join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(detect(ts.path(), &profiles).unwrap().id, TANSTACK_START);
        assert_eq!(detect_package_manager(ts.path()), "pnpm");
    }

    #[test]
    fn discovers_backend_and_frontend_subfolders() {
        let root = tempfile::tempdir().unwrap();
        let profiles = builtin();
        assert!(discover(root.path(), &profiles).is_empty());
        let be = root.path().join("backend");
        let fe = root.path().join("frontend");
        std::fs::create_dir_all(&be).unwrap();
        std::fs::create_dir_all(fe.join("node_modules/x")).unwrap();
        std::fs::write(be.join("pom.xml"), "spring-boot").unwrap();
        std::fs::write(fe.join("package.json"), r#"{"dependencies":{"@tanstack/react-start":"1"}}"#).unwrap();
        let found = discover(root.path(), &profiles);
        let got: Vec<_> = found.iter().map(|f| (f.folder.as_str(), f.profile_id.as_str())).collect();
        assert_eq!(got, vec![("backend", SPRING_BOOT), ("frontend", TANSTACK_START)]);

        let mono = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(mono.path().join("apps/api")).unwrap();
        std::fs::write(mono.path().join("apps/api/pom.xml"), "spring-boot").unwrap();
        let got = discover(mono.path(), &profiles);
        assert_eq!(got, vec![Found { folder: "apps/api".into(), profile_id: SPRING_BOOT.into() }]);
    }
}
