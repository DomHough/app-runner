//! Download and verify the selected GitHub release using Tauri's native updater.

use runner_core::model::ReleaseChannel;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_updater::{Update, UpdaterExt};

pub const BUILD_SHA: &str = env!("APP_RUNNER_BUILD_SHA");
const RELEASES: &str = "https://api.github.com/repos/DomHough/app-runner/releases";
const DOWNLOADS: &str = "https://github.com/DomHough/app-runner/releases/download";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}

fn release_version(release: &Release, channel: ReleaseChannel) -> Option<Version> {
    if release.draft || !release.assets.iter().any(|asset| asset.name == "latest.json") {
        return None;
    }
    let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
    let production = version.pre.is_empty() && !release.prerelease;
    let development = version.pre.as_str() == "dev" && release.prerelease;
    (production || (channel == ReleaseChannel::Dev && development)).then_some(version)
}

fn is_update(current: &Version, latest: &Version, channel: ReleaseChannel) -> bool {
    latest > current || (channel == ReleaseChannel::Prod && !current.pre.is_empty() && latest.pre.is_empty())
}

async fn latest_release(channel: ReleaseChannel) -> Result<Option<Version>, String> {
    // Use the same TLS provider as the updater plugin.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .user_agent("AppRunner/updates")
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    // A production release may be buried beneath many development releases. Continue to the next
    // page when a page contains no eligible versions. Pick the highest version within the page.
    for page in 1.. {
        let releases: Vec<Release> = client.get(format!("{RELEASES}?per_page=100&page={page}"))
            .send().await.map_err(|e| e.to_string())?
            .error_for_status().map_err(|e| e.to_string())?
            .json().await.map_err(|e| e.to_string())?;
        if let Some(version) = releases.iter().filter_map(|release| release_version(release, channel)).max() {
            return Ok(Some(version));
        }
        if releases.len() < 100 {
            return Ok(None);
        }
    }
    unreachable!()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current: String,
    pub latest: Option<String>,
    pub available: bool,
    pub error: Option<String>,
    pub channel: ReleaseChannel,
}

pub async fn check(app: &AppHandle, channel: ReleaseChannel) -> UpdateInfo {
    let current = &app.package_info().version;
    match latest_release(channel).await {
        Ok(latest) => UpdateInfo {
            current: current.to_string(),
            available: latest.as_ref().is_some_and(|version| is_update(current, version, channel)),
            latest: latest.map(|version| version.to_string()),
            error: None,
            channel,
        },
        Err(error) => UpdateInfo { current: current.to_string(), latest: None, available: false, error: Some(error), channel },
    }
}

#[derive(Clone, Serialize)]
pub struct Progress {
    pub phase: &'static str,
    pub log: String,
    pub version: Option<String>,
}

struct Prepared {
    update: Update,
    bytes: Vec<u8>,
}

struct UpdateState {
    progress: Progress,
    prepared: Option<Prepared>,
}

pub struct Service(Mutex<UpdateState>);

impl Default for Service {
    fn default() -> Self {
        Self(Mutex::new(UpdateState { progress: Progress { phase: "idle", log: String::new(), version: None }, prepared: None }))
    }
}

impl Service {
    pub fn progress(&self) -> Progress {
        self.0.lock().unwrap().progress.clone()
    }

    pub fn clear(&self) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        if matches!(state.progress.phase, "downloading" | "installing") {
            return Err("An update is in progress".into());
        }
        state.prepared = None;
        state.progress = Progress { phase: "idle", log: String::new(), version: None };
        Ok(())
    }

    pub fn begin(&self, version: &str) -> Result<(), String> {
        let mut state = self.0.lock().unwrap();
        if matches!(state.progress.phase, "downloading" | "installing") {
            return Err("An update is already in progress".into());
        }
        state.prepared = None;
        state.progress = Progress { phase: "downloading", log: "Finding the release…".into(), version: Some(version.into()) };
        Ok(())
    }

    pub async fn download(&self, app: &AppHandle, channel: ReleaseChannel, expected: &str) -> Result<(), String> {
        let result = self.prepare(app, channel, expected).await;
        let mut state = self.0.lock().unwrap();
        match result {
            Ok(prepared) => {
                state.progress = Progress { phase: "ready", log: format!("Version {} downloaded and verified.", prepared.update.version), version: Some(prepared.update.version.clone()) };
                state.prepared = Some(prepared);
                Ok(())
            }
            Err(error) => {
                state.progress = Progress { phase: "failed", log: error.clone(), version: None };
                Err(error)
            }
        }
    }

    async fn prepare(&self, app: &AppHandle, channel: ReleaseChannel, expected: &str) -> Result<Prepared, String> {
        let version = latest_release(channel).await?.ok_or("No release is available for this channel")?;
        if version.to_string() != expected || !is_update(&app.package_info().version, &version, channel) {
            return Err("The available release changed. Close this dialog and check again.".into());
        }
        let endpoint = format!("{DOWNLOADS}/v{version}/latest.json").parse().map_err(|_| "Invalid release URL".to_string())?;
        let expected_version = version.clone();
        let updater = app.updater_builder()
            .endpoints(vec![endpoint]).map_err(|e| e.to_string())?
            .version_comparator(move |current, remote| remote.version == expected_version && is_update(&current, &remote.version, channel))
            .build().map_err(|e| e.to_string())?;
        let update = updater.check().await.map_err(|e| e.to_string())?.ok_or("Release manifest does not match the selected update")?;
        let mut downloaded = 0u64;
        let bytes = update.download(|chunk, total| {
            downloaded += chunk as u64;
            let log = match total {
                Some(total) => format!("Downloaded {:.1} of {:.1} MB", downloaded as f64 / 1_000_000.0, total as f64 / 1_000_000.0),
                None => format!("Downloaded {:.1} MB", downloaded as f64 / 1_000_000.0),
            };
            self.0.lock().unwrap().progress.log = log;
        }, || {
            self.0.lock().unwrap().progress.log = "Verifying the release signature…".into();
        }).await.map_err(|e| e.to_string())?;
        Ok(Prepared { update, bytes })
    }

    pub fn install(&self, expected: &str, stop_apps: impl FnOnce()) -> Result<(), String> {
        let prepared = {
            let mut state = self.0.lock().unwrap();
            if state.prepared.as_ref().map(|p| p.update.version.as_str()) != Some(expected) {
                return Err("Download and verify the selected update before installing".into());
            }
            let prepared = state.prepared.take().unwrap();
            state.progress = Progress { phase: "installing", log: "Installing the verified release…".into(), version: Some(expected.into()) };
            prepared
        };
        stop_apps();
        if let Err(error) = prepared.update.install(&prepared.bytes) {
            let error = error.to_string();
            self.0.lock().unwrap().progress = Progress { phase: "failed", log: error.clone(), version: None };
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag_name: &str, prerelease: bool) -> Release {
        Release { tag_name: tag_name.into(), draft: false, prerelease, assets: vec![Asset { name: "latest.json".into() }] }
    }

    #[test]
    fn production_excludes_development_and_incomplete_releases() {
        let stable = release("v0.1.2", false);
        let dev = release("v0.1.3-dev", true);
        assert!(release_version(&stable, ReleaseChannel::Prod).is_some());
        assert!(release_version(&dev, ReleaseChannel::Prod).is_none());
        assert!(release_version(&dev, ReleaseChannel::Dev).is_some());
        assert!(release_version(&stable, ReleaseChannel::Dev).is_some());
        assert!(release_version(&release("v0.1.4-dev", false), ReleaseChannel::Dev).is_none());
        let mut incomplete = release("v0.1.4", false);
        incomplete.assets.clear();
        assert!(release_version(&incomplete, ReleaseChannel::Dev).is_none());
    }

    #[test]
    fn switching_back_to_production_offers_stable_but_never_downgrades_stable() {
        let stable = Version::parse("0.1.2").unwrap();
        let dev = Version::parse("0.1.3-dev").unwrap();
        assert!(is_update(&dev, &stable, ReleaseChannel::Prod));
        assert!(!is_update(&dev, &stable, ReleaseChannel::Dev));
        assert!(!is_update(&stable, &stable, ReleaseChannel::Prod));
        assert!(is_update(&stable, &dev, ReleaseChannel::Dev));
    }
}
