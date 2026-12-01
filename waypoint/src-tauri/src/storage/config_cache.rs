//! Watcher-local cache: inspect metadata on each poll, parse only changed config files.
use super::app_config::AppConfig;
use crate::context::{derive_context_id, detector::FocusedWindowInfo};
use std::path::PathBuf;
use std::time::SystemTime;

pub struct ConfigCache {
    path: PathBuf,
    fingerprint: Option<(Option<SystemTime>, u64)>,
    config: AppConfig,
    revision: u64,
    derived: Option<WindowContext>,
}

struct WindowContext {
    process: String,
    title: String,
    id: String,
}

impl ConfigCache {
    pub fn new(path: PathBuf) -> Self {
        Self { path, fingerprint: None, config: AppConfig::default(), revision: 0, derived: None }
    }

    pub fn context_id(&mut self, info: &FocusedWindowInfo) -> &str {
        self.get();
        self.derived.take_if(|previous| previous.process != info.process_name || previous.title != info.window_title);
        &self.derived.get_or_insert_with(|| WindowContext {
            process: info.process_name.clone(),
            title: info.window_title.clone(),
            id: derive_context_id(info, &self.config),
        }).id
    }

    fn get(&mut self) -> &AppConfig {
        let revision = super::app_config::revision();
        match std::fs::metadata(&self.path) {
            Ok(meta) => {
                let modified = meta.modified().ok();
                let fingerprint = Some((modified, meta.len()));
                if modified.is_none() || fingerprint != self.fingerprint || revision != self.revision {
                    // A partially written/invalid file must not replace a working configuration.
                    if let Ok(config) = std::fs::read_to_string(&self.path)
                        .and_then(|text| serde_json::from_str(&text).map_err(std::io::Error::other))
                    {
                        self.config = config;
                        self.derived = None;
                        self.fingerprint = fingerprint;
                        self.revision = revision;
                    }
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if self.fingerprint.take().is_some() {
                    self.config = AppConfig::default();
                    self.derived = None;
                }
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
    fn repeated_windows_reuse_the_id_until_the_title_process_or_rules_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.json");
        let mut cache = ConfigCache::new(path.clone());
        let mut info = FocusedWindowInfo { process_name: "Editor.EXE".into(), window_title: "Draft".into(), pid: Some(1) };
        assert_eq!(cache.context_id(&info), "editor");
        std::fs::write(&path, r#"{"contexts":{"editor":{"matchBy":"title"}}}"#).unwrap();
        assert_eq!(cache.context_id(&info), "draft");
        let ptr = cache.context_id(&info).as_ptr();
        info.pid = Some(2);
        assert_eq!(cache.context_id(&info).as_ptr(), ptr);
        info.window_title = "Review".into();
        assert_eq!(cache.context_id(&info), "review");
        std::fs::write(&path, "{").unwrap();
        assert_eq!(cache.context_id(&info), "review");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(cache.context_id(&info), "editor");
        info.process_name = "Browser.EXE".into();
        assert_eq!(cache.context_id(&info), "browser");
    }

    #[test]
    fn reloads_changes_preserves_last_valid_config_and_handles_removal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.json");
        let mut cache = ConfigCache::new(path.clone());
        assert_eq!(cache.get().hotkey, "Ctrl+Shift+Space");
        std::fs::write(&path, r#"{"hotkey":"Alt+N"}"#).unwrap();
        assert_eq!(cache.get().hotkey, "Alt+N");
        let fingerprint = cache.fingerprint.clone();
        assert_eq!(cache.get().hotkey, "Alt+N");
        assert_eq!(cache.fingerprint, fingerprint);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(cache.get().hotkey, "Alt+N");
        std::fs::write(&path, r#"{"hotkey":"Ctrl+Alt+Z"}"#).unwrap();
        assert_eq!(cache.get().hotkey, "Ctrl+Alt+Z");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(cache.get().hotkey, "Ctrl+Shift+Space");
    }

    #[test]
    fn in_process_config_updates_reload_even_when_metadata_is_unchanged() {
        let _lock = crate::storage::test_utils::HOME_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", dir.path());
        super::super::app_config::update(|config| { config.hotkey = "Ctrl+Shift+Space".into(); config.extra.insert("keep".into(), true.into()); Ok(()) }).unwrap();
        let path = super::super::paths::app_config_path();
        let mut cache = ConfigCache::new(path.clone());
        assert_eq!(cache.get().hotkey, "Ctrl+Shift+Space");
        let meta = std::fs::metadata(&path).unwrap();
        super::super::app_config::update(|config| { config.hotkey = "Ctrl+Shift+Pause".into(); Ok(()) }).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_times(std::fs::FileTimes::new().set_modified(meta.modified().unwrap())).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), meta.len());
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), meta.modified().unwrap());
        assert_eq!(cache.get().hotkey, "Ctrl+Shift+Pause");
    }
}
