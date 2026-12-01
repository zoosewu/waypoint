use crate::error::WaypointError;
use crate::storage::paths::app_config_path;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

static REVISION: AtomicU64 = AtomicU64::new(0);
pub fn revision() -> u64 { REVISION.load(Ordering::SeqCst) }
pub fn invalidate_cache() { REVISION.fetch_add(1, Ordering::SeqCst); }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextConfig {
    pub match_by: MatchBy,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum MatchBy {
    Process,
    Title,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default)]
    pub context_aliases: HashMap<String, String>,
    #[serde(default)]
    pub contexts: HashMap<String, ContextConfig>,
    #[serde(default = "default_passthrough_hotkey")]
    pub passthrough_hotkey: String,
    #[serde(default = "default_show_in_taskbar")]
    pub show_in_taskbar: bool,
    #[serde(default = "default_transparent_includes_text")]
    pub transparent_includes_text: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn default_hotkey() -> String {
    "Ctrl+Shift+Space".to_string()
}

fn default_passthrough_hotkey() -> String {
    "Ctrl+Shift+Q".to_string()
}

fn default_show_in_taskbar() -> bool {
    true
}

fn default_transparent_includes_text() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            hotkey: default_hotkey(),
            context_aliases: HashMap::new(),
            contexts: HashMap::new(),
            passthrough_hotkey: default_passthrough_hotkey(),
            show_in_taskbar: default_show_in_taskbar(),
            transparent_includes_text: default_transparent_includes_text(),
            extra: Default::default(),
        }
    }
}

pub fn load() -> Result<AppConfig, WaypointError> {
    let path = app_config_path();
    match std::fs::read_to_string(&path) {
        Ok(content) => Ok(serde_json::from_str(&content)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(AppConfig::default()),
        Err(error) => Err(error.into()),
    }
}

pub fn update<R>(change: impl FnOnce(&mut AppConfig) -> Result<R, WaypointError>) -> Result<R, WaypointError> {
    update_with_rollback(|config| Ok((change(config)?, || {})))
}

/// Keep side-effect rollback under the same lock as config updates.
pub fn update_with_rollback<R, F: FnOnce()>(change: impl FnOnce(&mut AppConfig) -> Result<(R, F), WaypointError>) -> Result<R, WaypointError> {
    let path = app_config_path();
    let lock = super::atomic_file::lock_for(&path);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let mut config = load()?;
    let previous = config.clone();
    let (result, rollback) = change(&mut config)?;
    if config != previous {
        let commit = serde_json::to_vec_pretty(&config).map_err(WaypointError::from)
            .and_then(|content| super::atomic_file::write(&path, &content).map_err(WaypointError::from));
        if let Err(error) = commit { rollback(); return Err(error); }
        invalidate_cache();
    }
    Ok(result)
}

#[cfg(test)]
fn save(config: &AppConfig) -> Result<(), WaypointError> {
    let path = app_config_path();
    let lock = super::atomic_file::lock_for(&path);
    let _guard = lock.lock().unwrap();
    super::atomic_file::write(&path, &serde_json::to_vec_pretty(config)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_utils::HOME_LOCK;
    use tempfile::TempDir;

    fn setup() -> (TempDir, std::sync::MutexGuard<'static, ()>) {
        let guard = HOME_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        std::env::set_var("HOME", dir.path());
        (dir, guard)
    }

    #[test]
    fn load_returns_default_when_no_file() {
        let (_dir, _guard) = setup();
        let cfg = load().unwrap();
        assert_eq!(cfg.hotkey, "Ctrl+Shift+Space");
        assert!(cfg.context_aliases.is_empty());
    }

    #[test]
    fn default_passthrough_hotkey_is_ctrl_shift_q() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.passthrough_hotkey, "Ctrl+Shift+Q");
    }

    #[test]
    fn passthrough_hotkey_deserializes_without_field() {
        let json = r#"{"hotkey":"Ctrl+Shift+Space"}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.passthrough_hotkey, "Ctrl+Shift+Q");
    }

    #[test]
    fn show_in_taskbar_default_is_true() {
        let cfg = AppConfig::default();
        assert!(cfg.show_in_taskbar);
    }

    #[test]
    fn show_in_taskbar_deserializes_without_field() {
        let json = r#"{"hotkey":"Ctrl+Shift+Space"}"#;
        let cfg: AppConfig = serde_json::from_str(json).unwrap();
        assert!(cfg.show_in_taskbar);
    }

    #[test]
    fn transparent_includes_text_defaults_true() {
        let c = AppConfig::default();
        assert!(c.transparent_includes_text);
    }

    #[test]
    fn transparent_includes_text_round_trip() {
        let mut c = AppConfig::default();
        c.transparent_includes_text = false;
        let s = serde_json::to_string(&c).unwrap();
        let back: AppConfig = serde_json::from_str(&s).unwrap();
        assert!(!back.transparent_includes_text);
    }

    #[test]
    fn transparent_includes_text_missing_in_json_defaults_true() {
        let json = r#"{"hotkey":"Ctrl+Shift+Space","contextAliases":{},"contexts":{},"passthroughHotkey":"Ctrl+Shift+Q","showInTaskbar":true}"#;
        let c: AppConfig = serde_json::from_str(json).unwrap();
        assert!(c.transparent_includes_text);
    }

    #[test]
    fn save_and_reload_roundtrip() {
        let (_dir, _guard) = setup();
        let mut cfg = AppConfig::default();
        cfg.hotkey = "Ctrl+Alt+N".to_string();
        cfg.context_aliases.insert("steam_win".to_string(), "steam".to_string());
        save(&cfg).unwrap();
        let loaded = load().unwrap();
        assert_eq!(loaded.hotkey, "Ctrl+Alt+N");
        assert_eq!(loaded.context_aliases.get("steam_win").unwrap(), "steam");
    }

    #[test]
    fn parallel_updates_preserve_distinct_fields_and_map_entries() {
        let (_dir, _guard) = setup();
        std::thread::scope(|scope| {
            for writer in 0..4 {
                scope.spawn(move || {
                    for revision in 0..15 {
                        update(|config| {
                            match writer {
                                0 => config.hotkey = format!("hotkey-{revision}"),
                                1 => config.show_in_taskbar = revision % 2 == 1,
                                2 => { config.context_aliases.insert(format!("alias-{revision}"), "target".into()); },
                                _ => config.transparent_includes_text = revision % 2 == 1,
                            }
                            Ok(())
                        }).unwrap();
                    }
                });
            }
        });
        let config = load().unwrap();
        assert_eq!(config.hotkey, "hotkey-14");
        assert!(!config.show_in_taskbar);
        assert!(!config.transparent_includes_text);
        assert_eq!(config.context_aliases.len(), 15);
    }

    #[test]
    fn updates_preserve_unknown_fields_and_reject_bad_or_readonly_files() {
        let (_dir, _guard) = setup();
        let path = app_config_path();
        super::super::atomic_file::write(&path, br#"{"future":true,"contexts":{"editor":{"matchBy":"process","futureContext":42}}}"#).unwrap();
        update(|config| { config.hotkey = "Alt+N".into(); Ok(()) }).unwrap();
        let config = load().unwrap();
        assert_eq!(config.extra["future"], true);
        assert_eq!(config.contexts["editor"].extra["futureContext"], 42);
        let content = std::fs::read(&path).unwrap();
        let original_permissions = std::fs::metadata(&path).unwrap().permissions();
        let mut readonly = original_permissions.clone();
        readonly.set_readonly(true);
        std::fs::set_permissions(&path, readonly).unwrap();
        assert!(update(|config| { config.hotkey = "do not save".into(); Ok(()) }).is_err());
        std::fs::set_permissions(&path, original_permissions).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), content);
        std::fs::write(&path, "{invalid").unwrap();
        assert!(update(|config| { config.hotkey = "do not save".into(); Ok(()) }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{invalid");
    }

    #[test]
    fn failed_commit_runs_side_effect_rollback_before_releasing_the_transaction() {
        let (_dir, _guard) = setup();
        save(&AppConfig::default()).unwrap();
        let path = app_config_path();
        let original = std::fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone(); readonly.set_readonly(true);
        std::fs::set_permissions(&path, readonly).unwrap();
        let rolled_back = std::cell::Cell::new(false);
        let result = update_with_rollback(|config| {
            config.hotkey = "new".into();
            Ok(((), || { rolled_back.set(true); }))
        });
        std::fs::set_permissions(&path, original).unwrap();
        assert!(result.is_err());
        assert!(rolled_back.get());
        assert_eq!(load().unwrap().hotkey, AppConfig::default().hotkey);
    }
}
