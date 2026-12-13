use crate::model::*;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SPRING_BOOT: &str = "spring-boot";
pub const TANSTACK_START: &str = "tanstack-start";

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
    ]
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
    let mut found: Vec<String> = std::fs::read_dir(res)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let rest = name.strip_prefix("application-")?;
            let stem = rest
                .strip_suffix(".yml")
                .or_else(|| rest.strip_suffix(".yaml"))
                .or_else(|| rest.strip_suffix(".properties"))?;
            Some(stem.to_string())
        })
        .collect();
    found.sort();
    found.dedup();
    found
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
}
