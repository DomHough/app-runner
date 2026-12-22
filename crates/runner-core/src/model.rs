use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Where a selector's value is delivered to the launched app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    /// Set an environment variable with this name.
    Env(String),
    /// Add command-line argument(s); `{value}` is replaced, the result split on spaces.
    Arg(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Port,
    Select,
    Multiselect,
    Text,
    Toggle,
}

/// Where the choices of a select/multiselect come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OptionsSource {
    Fixed(Vec<String>),
    /// `application-*.yml|yaml|properties` under src/main/resources.
    SpringProfiles,
    /// Directories under `~/.jdks`.
    Jdks,
    /// bun / pnpm / yarn / npm.
    PackageManagers,
    /// Python virtual environments (`.venv`, `venv`, ...) in the folder or a parent.
    PythonEnvs,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<OptionsSource>,
    /// Whether the user may switch between env var and argument delivery.
    #[serde(default)]
    pub target_editable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Launcher {
    /// `mvnw` (or `mvnw.cmd`) in the project if present, otherwise `mvn`.
    Maven { goals: Vec<String> },
    /// Runs `<package manager> run <script>`; manager comes from the `pm` field or lockfile.
    Node { script: String },
    Custom { program: String, args: Vec<String> },
    /// User-entered command, see `launch::custom_command`: a command line, a Python
    /// module/script or a package script, chosen by the configuration's `kind` value.
    CustomCommand,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectRule {
    pub file: String,
    pub contains: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub detect: Vec<DetectRule>,
    pub launcher: Launcher,
    #[serde(default)]
    pub ready_pattern: Option<String>,
    /// Regex whose first capture group feeds `url_template` (`{1}`).
    #[serde(default)]
    pub url_pattern: Option<String>,
    #[serde(default)]
    pub url_template: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub fields: Vec<Field>,
}

/// One way of launching part of an app (e.g. the Spring Boot backend, or the
/// TanStack frontend), with its own profile, selector values and console.
/// `id` is globally unique and doubles as the process/console id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchConfig {
    pub id: String,
    pub name: String,
    /// Working folder: absolute, or relative to the app folder. Empty = the app folder.
    #[serde(default)]
    pub folder: String,
    pub profile_id: String,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// Per-config override of a field's delivery target.
    #[serde(default)]
    pub targets: BTreeMap<String, Target>,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
}

impl LaunchConfig {
    /// The folder this configuration runs in.
    pub fn dir(&self, app_path: &str) -> std::path::PathBuf {
        let base = std::path::Path::new(app_path);
        if self.folder.trim().is_empty() {
            base.to_path_buf()
        } else {
            base.join(self.folder.trim()) // an absolute `folder` replaces the base
        }
    }
}

/// A project folder holding one or more launch configurations.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "RawApp")]
pub struct App {
    pub id: String,
    pub name: String,
    pub path: String,
    pub configs: Vec<LaunchConfig>,
    /// "Run all": wait for each configuration to report ready before starting the next.
    #[serde(default = "default_true")]
    pub wait_for_ready: bool,
}

/// Accepts both the current format and the pre-configurations one, where an
/// app was a single launch configuration (it becomes the app's first config
/// and keeps its id, so groups referring to it keep working).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawApp {
    id: String,
    name: String,
    path: String,
    #[serde(default)]
    configs: Vec<LaunchConfig>,
    #[serde(default = "default_true")]
    wait_for_ready: bool,
    profile_id: Option<String>,
    #[serde(default)]
    values: BTreeMap<String, Value>,
    #[serde(default)]
    targets: BTreeMap<String, Target>,
    #[serde(default)]
    extra_env: BTreeMap<String, String>,
}

impl From<RawApp> for App {
    fn from(r: RawApp) -> Self {
        let mut configs = r.configs;
        if configs.is_empty() {
            if let Some(profile_id) = r.profile_id {
                configs.push(LaunchConfig {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    folder: String::new(),
                    profile_id,
                    values: r.values,
                    targets: r.targets,
                    extra_env: r.extra_env,
                });
            }
        }
        App { id: r.id, name: r.name, path: r.path, configs, wait_for_ready: r.wait_for_ready }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Launch configuration ids (formerly app ids; migrated apps keep theirs).
    #[serde(alias = "appIds")]
    pub config_ids: Vec<String>,
    /// Wait for each configuration to report ready before starting the next.
    #[serde(default = "default_true")]
    pub wait_for_ready: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    #[default]
    Prod,
    Dev,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub apps: Vec<App>,
    #[serde(default)]
    pub groups: Vec<Group>,
    /// Glob patterns of generated files (committed but rewritten by dev servers). A pull discards
    /// their local version instead of being blocked by it. Patterns without `/` match the file name.
    #[serde(default = "default_generated")]
    pub generated_file_patterns: Vec<String>,
    /// Run apps in a background host process so they keep running when the launcher closes or
    /// updates, and are reattached on the next start. Off: apps stop when the launcher closes.
    #[serde(default)]
    pub background_host: bool,
    /// Development releases are opt-in.
    #[serde(default)]
    pub release_channel: ReleaseChannel,
}

pub fn default_generated() -> Vec<String> {
    vec!["routeTree.gen.ts".into(), "*.gen.ts".into()]
}

impl Default for Config {
    fn default() -> Self {
        Config { apps: vec![], groups: vec![], generated_file_patterns: default_generated(), background_host: false, release_channel: ReleaseChannel::Prod }
    }
}
