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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    pub id: String,
    pub name: String,
    pub path: String,
    pub profile_id: String,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
    /// Per-app override of a field's delivery target.
    #[serde(default)]
    pub targets: BTreeMap<String, Target>,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    pub app_ids: Vec<String>,
    /// Wait for each app to report ready before starting the next.
    #[serde(default = "default_true")]
    pub wait_for_ready: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub apps: Vec<App>,
    #[serde(default)]
    pub groups: Vec<Group>,
}
