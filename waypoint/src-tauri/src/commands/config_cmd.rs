use crate::error::WaypointError;
use crate::storage::app_config::{self, AppConfig, ContextConfig};
use crate::storage::autostart;
use serde::Serialize;
use std::collections::HashMap;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfigDto {
    pub hotkey: String,
    pub context_aliases: HashMap<String, String>,
    pub contexts: HashMap<String, ContextConfig>,
    pub passthrough_hotkey: String,
    pub show_in_taskbar: bool,
    pub transparent_includes_text: bool,
    #[serde(rename = "passthroughHotkeyRegistered")]
    pub passthrough_hotkey_registered: bool,
}

#[tauri::command]
pub async fn get_app_config(app: AppHandle) -> Result<AppConfigDto, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || read_app_config(&app)).await.map_err(|error| WaypointError::Io(error.to_string()))?
}

fn read_app_config(app: &AppHandle) -> Result<AppConfigDto, WaypointError> {
    let cfg: AppConfig = app_config::load()?;
    let registered = app
        .state::<crate::state::AppState>()
        .passthrough_hotkey_registered
        .load(std::sync::atomic::Ordering::SeqCst);
    Ok(AppConfigDto {
        hotkey: cfg.hotkey,
        context_aliases: cfg.context_aliases,
        contexts: cfg.contexts,
        passthrough_hotkey: cfg.passthrough_hotkey,
        show_in_taskbar: cfg.show_in_taskbar,
        transparent_includes_text: cfg.transparent_includes_text,
        passthrough_hotkey_registered: registered,
    })
}

#[tauri::command]
pub async fn set_hotkey(hotkey: String) -> Result<(), WaypointError> {
    tauri::async_runtime::spawn_blocking(move || app_config::update(|config| { config.hotkey = hotkey; Ok(()) })).await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn get_autostart() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(autostart::is_enabled).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub fn is_autostart_supported() -> bool {
    autostart::is_supported()
}

#[tauri::command]
pub async fn set_autostart(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || autostart::set_enabled(enabled)).await.map_err(|error| error.to_string())?
}

// The native side owns effects after persistence, even if the initiating webview
// has closed. Notification errors must not report a durable write as failed.
fn update_and_notify(change: impl FnOnce(&mut AppConfig) -> Result<(), WaypointError>, notify: impl FnOnce()) -> Result<(), WaypointError> {
    app_config::update(change)?;
    notify();
    Ok(())
}

fn notify(app: &AppHandle, event: &str) {
    if let Err(error) = app.emit(event, ()) { crate::write_log_line(&format!("setting saved but notification failed ({event}): {error}")); }
}

#[tauri::command]
pub async fn cmd_set_show_in_taskbar(app: AppHandle, show: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || update_and_notify(|config| { config.show_in_taskbar = show; Ok(()) }, || {
        crate::taskbar::refresh_taskbar_visibility(&app);
        notify(&app, "waypoint://show-in-taskbar-changed");
    })).await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_transparent_includes_text() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| crate::storage::app_config::load().map(|cfg| cfg.transparent_includes_text)).await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn set_transparent_includes_text(app: AppHandle, value: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || update_and_notify(|config| { config.transparent_includes_text = value; Ok(()) }, || notify(&app, "waypoint://config-changed")))
        .await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn native_effects_observe_committed_config_and_preserved_unknown_fields() {
        let _lock = crate::storage::test_utils::HOME_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", dir.path());
        app_config::update(|config| { config.extra.insert("future".into(), true.into()); Ok(()) }).unwrap();
        let notified = Cell::new(false);
        update_and_notify(|config| { config.transparent_includes_text = false; Ok(()) }, || {
            let committed = app_config::load().unwrap();
            assert!(!committed.transparent_includes_text);
            assert_eq!(committed.extra["future"], true);
            notified.set(true);
        }).unwrap();
        assert!(notified.get());
    }

    #[test]
    fn failed_config_write_does_not_emit_or_apply_native_effects() {
        let _lock = crate::storage::test_utils::HOME_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", dir.path());
        app_config::update(|config| { config.hotkey = "Alt+N".into(); Ok(()) }).unwrap();
        let path = crate::storage::paths::app_config_path();
        std::fs::write(&path, "broken JSON").unwrap();
        let notified = Cell::new(false);
        assert!(update_and_notify(|config| { config.show_in_taskbar = false; Ok(()) }, || notified.set(true)).is_err());
        assert!(!notified.get());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "broken JSON");
    }
}

#[tauri::command]
pub fn cmd_set_passthrough_hotkey(app: AppHandle, hotkey: String) -> Result<(), String> {
    app_config::update_with_rollback(|config| {
        let old = config.passthrough_hotkey.clone();
        if old != hotkey {
            crate::hotkey::reregister_passthrough_hotkey(&app, &old, &hotkey)
                .map_err(|error| WaypointError::InvalidSettings(error.to_string()))?;
        }
        config.passthrough_hotkey = hotkey.clone();
        Ok(((), move || {
            if let Err(error) = crate::hotkey::reregister_passthrough_hotkey(&app, &hotkey, &old) {
                let _ = app.global_shortcut().unregister(hotkey.as_str());
                crate::write_log_line(&format!("shortcut rollback failed: {error}"));
            }
        }))
    }).map_err(|error| error.to_string())
}
