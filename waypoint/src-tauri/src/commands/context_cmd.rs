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
        let (_access, _) = contexts::rename_checked(&old, &new, || {
            let state = handle.state::<AppState>();
            state.ensure_context_not_deleting(Some(&old))?;
            state.ensure_context_not_deleting(Some(&new))
        })?;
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
    let handle = app.clone(); let requested = context_id.clone();
    let _delete = tauri::async_runtime::spawn_blocking(move || {
        let _access = context_access::write();
        let state = handle.state::<AppState>();
        if state.resolve_context(Some(&requested)).as_deref() != Some(requested.as_str()) {
            return Err(WaypointError::InvalidSettings("Context 已重新命名，請重新整理後再刪除。".into()));
        }
        state.begin_context_delete(&requested).ok_or_else(|| WaypointError::InvalidSettings("Context 正在刪除，請稍後重試。".into()))
    }).await.map_err(|error| WaypointError::Io(error.to_string()))??;
    crate::commands::flush::flush_context(&app, &context_id).await.map_err(WaypointError::Io)?;
    let handle = app.clone(); let context = context_id.clone();
    let (ids, staged, changed) = tauri::async_runtime::spawn_blocking(move || {
        let (_access, config, staged) = contexts::delete(&context)?;
        let ids = handle.state::<AppState>().context_deleted(&context);
        let changed = update_active(&handle, &config);
        Ok::<_, WaypointError>((ids, staged, changed))
    }).await.map_err(|error| WaypointError::Io(error.to_string()))??;
    for id in &ids {
        if let Err(error) = crate::note_close::destroy_deleted_note(&app, id) {
            crate::write_log_line(&format!("context deleted but editor close failed ({id}): {error}"));
        }
    }
    let payload = {
        let _access = context_access::read();
        let state = app.state::<AppState>();
        let redirects = state.renamed_contexts.lock().unwrap().clone();
        let revision = state.context_revision.load(std::sync::atomic::Ordering::SeqCst);
        serde_json::json!({ "contextId": context_id, "noteIds": ids, "redirects": redirects, "revision": revision })
    };
    let _ = app.emit("waypoint://context-deleted", payload);
    notify_config(&app, changed);
    if let Some(path) = staged {
        if let Err(error) = tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = contexts::purge_deleted(&path) {
                crate::write_log_line(&format!("deleted context cleanup incomplete at {}: {error}", path.display()));
            }
        }).await { crate::write_log_line(&format!("deleted context cleanup worker failed: {error}")); }
    }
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
