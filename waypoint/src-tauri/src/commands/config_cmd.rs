use crate::error::WaypointError;
use crate::storage::app_config::{self, AppConfig, ContextConfig};
use crate::storage::autostart;
use serde::Serialize;
use std::collections::HashMap;
use tauri::{AppHandle, Manager};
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
pub fn get_app_config(app: AppHandle) -> Result<AppConfigDto, WaypointError> {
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
pub fn set_hotkey(hotkey: String) -> Result<(), WaypointError> {
    app_config::update(|config| { config.hotkey = hotkey; Ok(()) })
}

#[tauri::command]
pub fn get_autostart() -> bool {
    autostart::is_enabled()
}

#[tauri::command]
pub fn is_autostart_supported() -> bool {
    autostart::is_supported()
}

#[tauri::command]
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    autostart::set_enabled(enabled)
}

#[tauri::command]
pub fn cmd_set_show_in_taskbar(show: bool) -> Result<(), String> {
    app_config::update(|config| { config.show_in_taskbar = show; Ok(()) }).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_transparent_includes_text() -> Result<bool, String> {
    let cfg = crate::storage::app_config::load().map_err(|e| e.to_string())?;
    Ok(cfg.transparent_includes_text)
}

#[tauri::command]
pub fn set_transparent_includes_text(value: bool) -> Result<(), String> {
    app_config::update(|config| { config.transparent_includes_text = value; Ok(()) }).map_err(|e| e.to_string())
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
