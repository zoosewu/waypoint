use crate::error::WaypointError;
use crate::state::AppState;
use crate::storage::{app_config::{self, ContextConfig, MatchBy}, context_access, contexts};
use tauri::{AppHandle, Emitter, Manager};

#[tauri::command]
pub async fn get_active_context(app: AppHandle) -> Result<Option<String>, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || {
        let _access = context_access::read();
        app.state::<AppState>().active_context_id.lock().unwrap().clone()
    }).await.map_err(|error| WaypointError::Io(error.to_string()))
}

fn update_active(app: &AppHandle, config: &app_config::AppConfig) -> bool {
    let state = app.state::<AppState>();
    let info = state.active_window_info.lock().unwrap().clone();
    let mut active = state.active_context_id.lock().unwrap();
    let next = info.as_ref().map(|info| crate::context::derive_context_id(info, config))
        .or_else(|| active.as_ref().map(|id| crate::context::normalizer::resolve_alias(id, &config.context_aliases).to_string()));
    if next == *active { return false; }
    *active = next;
    true
}

fn notify_config(app: &AppHandle, changed: bool) {
    let _ = app.emit("waypoint://context-config-changed", ());
    if changed && app.state::<AppState>().active_mode.load(std::sync::atomic::Ordering::SeqCst) {
        let active = app.state::<AppState>().active_context_id.lock().unwrap().clone();
        if let Some(active) = active { let _ = app.emit("waypoint://active-context-changed", active); }
    }
}

#[tauri::command]
pub async fn set_context_match_by(app: AppHandle, context_id: String, match_by: String) -> Result<(), WaypointError> {
    contexts::validate_id(&context_id)?;
    let mode = match match_by.as_str() {
        "title" => MatchBy::Title, "process" => MatchBy::Process,
        _ => return Err(WaypointError::InvalidSettings("識別方式無效。".into())),
    };
    let handle = app.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<AppState>();
        let (_access, config) = app_config::update(|config| {
            let access = context_access::write();
            let context_id = state.resolve_context(Some(&context_id)).unwrap();
            let info = state.active_window_info.lock().unwrap().clone();
            let process = info.as_ref().filter(|info| crate::context::derive_context_id(info, config) == context_id)
                .map(|info| crate::context::normalizer::normalize_process_name(&info.process_name)).unwrap_or_else(|| context_id.clone());
            let fallback = config.contexts.get(&context_id).cloned().unwrap_or(ContextConfig { match_by: MatchBy::Process, extra: Default::default() });
            config.contexts.entry(process).or_insert(fallback).match_by = mode;
            Ok((access, config.clone()))
        })?;
        Ok::<_, WaypointError>(update_active(&handle, &config))
    }).await.map_err(|error| WaypointError::Io(error.to_string()))??;
    notify_config(&app, changed);
    Ok(())
}

#[tauri::command]
pub async fn set_context_alias(app: AppHandle, from_context: String, to_context: String) -> Result<(), WaypointError> {
    let handle = app.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        let (_access, config) = contexts::set_alias(&from_context, &to_context)?;
        Ok::<_, WaypointError>(update_active(&handle, &config))
    }).await.map_err(|error| WaypointError::Io(error.to_string()))??;
    notify_config(&app, changed);
    Ok(())
}

#[tauri::command]
pub async fn rename_context(app: AppHandle, old_id: String, new_id: String) -> Result<(), WaypointError> {
    contexts::validate_id(&old_id)?; contexts::validate_id(&new_id)?;
    if old_id == new_id { return Ok(()); }
    let handle = app.clone();
    let old = old_id.clone(); let new = new_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_access, _) = contexts::rename(&old, &new)?;
        handle.state::<AppState>().context_renamed(&old, &new);
        Ok::<_, WaypointError>(())
    }).await.map_err(|error| WaypointError::Io(error.to_string()))??;
    let payload = {
        let _access = context_access::read();
        let state = app.state::<AppState>();
        let redirects = state.renamed_contexts.lock().unwrap().clone();
        serde_json::json!({ "oldId": old_id, "newId": new_id, "redirects": redirects, "revision": state.context_revision.load(std::sync::atomic::Ordering::SeqCst) })
    };
    let _ = app.emit("waypoint://context-renamed", payload);
    Ok(())
}

#[tauri::command]
pub async fn delete_context(app: AppHandle, context_id: String) -> Result<(), WaypointError> {
    contexts::validate_id(&context_id)?;
    close_context_windows(&app, &context_id)?;
    let _access = context_access::write();
    let path = crate::storage::paths::context_dir(&context_id);
    if path.exists() { std::fs::remove_dir_all(path)?; }
    Ok(())
}

fn close_context_windows(app: &AppHandle, context: &str) -> Result<(), WaypointError> {
    let ids: Vec<_> = app.state::<AppState>().open_notes_context.lock().unwrap().iter()
        .filter(|(_, ctx)| ctx.as_deref() == Some(context)).map(|(id, _)| id.clone()).collect();
    for id in ids { crate::note_close::destroy_saved_note(app, &id).map_err(WaypointError::Io)?; }
    Ok(())
}

#[tauri::command]
pub async fn list_contexts() -> Result<Vec<String>, WaypointError> {
    tauri::async_runtime::spawn_blocking(|| {
        let _access = context_access::read();
        let root = crate::storage::paths::data_dir().join("contexts");
        if !root.exists() { return Ok(vec![]); }
        let mut contexts = vec![];
        for entry in std::fs::read_dir(root)? {
            let entry = entry?;
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    if contexts::validate_id(name).is_ok() { contexts.push(name.to_string()); }
                }
            }
        }
        contexts.sort();
        Ok::<_, WaypointError>(contexts)
    }).await.map_err(|error| WaypointError::Io(error.to_string()))?
}
