use crate::model::Config;
use anyhow::Result;
use std::path::{Path, PathBuf};

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("apps.json")
}

/// Missing file yields an empty config; a corrupt file is moved aside, not lost.
pub fn load(dir: &Path) -> Config {
    let path = config_path(dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = std::fs::rename(&path, dir.join("apps.json.corrupt"));
            Config::default()
        }),
        Err(_) => Config::default(),
    }
}

/// Writes atomically (temp file + rename) so a crash cannot truncate the config.
pub fn save(dir: &Path, config: &Config) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("apps.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(config)?)?;
    std::fs::rename(&tmp, config_path(dir))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn round_trip_and_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), Config::default());
        let cfg = Config {
            apps: vec![App {
                id: "a".into(),
                name: "A".into(),
                path: "/x".into(),
                profile_id: "spring-boot".into(),
                values: Default::default(),
                targets: Default::default(),
                extra_env: Default::default(),
            }],
            groups: vec![],
        };
        save(dir.path(), &cfg).unwrap();
        assert_eq!(load(dir.path()), cfg);
        std::fs::write(config_path(dir.path()), "{ not json").unwrap();
        assert_eq!(load(dir.path()), Config::default());
        assert!(dir.path().join("apps.json.corrupt").exists());
    }
}
