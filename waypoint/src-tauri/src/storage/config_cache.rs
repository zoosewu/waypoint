//! Watcher-local cache: inspect metadata on each poll, parse only changed config files.
use super::app_config::AppConfig;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Default)]
pub struct ConfigCache {
    fingerprint: Option<(PathBuf, SystemTime, u64)>,
    config: AppConfig,
}

impl ConfigCache {
    pub fn get(&mut self, path: &Path) -> &AppConfig {
        match std::fs::metadata(path) {
            Ok(meta) => {
                let fingerprint = meta.modified().ok().map(|time| (path.to_owned(), time, meta.len()));
                if fingerprint.is_none() || fingerprint != self.fingerprint {
                    // A partially written/invalid file must not replace a working configuration.
                    if let Ok(config) = std::fs::read_to_string(path)
                        .and_then(|text| serde_json::from_str(&text).map_err(std::io::Error::other))
                    {
                        self.config = config;
                        self.fingerprint = fingerprint;
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.fingerprint = None;
                self.config = AppConfig::default();
            }
            Err(_) => {} // Retry transient filesystem failures on the next poll.
        }
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reloads_changes_preserves_last_valid_config_and_handles_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.json");
        let mut cache = ConfigCache::default();
        assert_eq!(cache.get(&path).hotkey, "Ctrl+Shift+Space");
        std::fs::write(&path, r#"{"hotkey":"Alt+N"}"#).unwrap();
        assert_eq!(cache.get(&path).hotkey, "Alt+N");
        let fingerprint = cache.fingerprint.clone();
        assert_eq!(cache.get(&path).hotkey, "Alt+N");
        assert_eq!(cache.fingerprint, fingerprint);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(cache.get(&path).hotkey, "Alt+N");
        std::fs::write(&path, r#"{"hotkey":"Ctrl+Alt+Z"}"#).unwrap();
        assert_eq!(cache.get(&path).hotkey, "Ctrl+Alt+Z");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(cache.get(&path).hotkey, "Ctrl+Shift+Space");
    }
}
