use crate::error::WaypointError;
use crate::storage::notes::{self, Note, NoteSettings, NoteSettingsPatch};
use tauri::{AppHandle, Emitter, Manager};

#[tauri::command]
pub fn list_notes(context_id: Option<String>) -> Result<Vec<Note>, WaypointError> {
    notes::list_notes(context_id.as_deref())
}

#[tauri::command]
pub async fn list_note_summaries(context_id: Option<String>) -> Result<Vec<notes::NoteSummary>, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || notes::list_note_summaries(context_id.as_deref()))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub fn create_note(context_id: Option<String>, title: String) -> Result<Note, WaypointError> {
    notes::create_note(context_id.as_deref(), &title)
}

#[tauri::command]
pub async fn read_note(context_id: Option<String>, note_id: String) -> Result<Note, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || notes::read_note(context_id.as_deref(), &note_id))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn save_content(context_id: Option<String>, note_id: String, content: String) -> Result<(), WaypointError> {
    tauri::async_runtime::spawn_blocking(move || notes::save_content(context_id.as_deref(), &note_id, &content))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn save_note_settings(
    context_id: Option<String>,
    note_id: String,
    settings: NoteSettingsPatch,
) -> Result<NoteSettings, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || notes::update_settings(context_id.as_deref(), &note_id, settings))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn delete_note(
    app: AppHandle,
    context_id: Option<String>,
    note_id: String,
) -> Result<(), WaypointError> {
    notes::delete_note(context_id.as_deref(), &note_id)?;
    // Rust 權威關窗：避免依賴 JS listener registration 時序
    let label = format!("note-{}", note_id);
    if let Some(win) = app.get_webview_window(&label) {
        win.destroy().map_err(|error| WaypointError::Io(error.to_string()))?;
    }
    let _ = app.emit("waypoint://note-deleted", serde_json::json!({
        "noteId": note_id,
        "contextId": context_id,
    }));
    Ok(())
}

#[tauri::command]
pub async fn rename_note(app: AppHandle, context_id: Option<String>, note_id: String, new_title: String) -> Result<(), WaypointError> {
    notes::validate_title(&new_title)?;
    let label = format!("note-{note_id}");
    if app.get_webview_window(&label).is_some() {
        let actual_context = app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().get(&note_id).cloned();
        if actual_context != Some(context_id) { return Err(WaypointError::NoteNotFound(note_id)); }
        crate::commands::flush::rename_open_note(&app, label, new_title.trim().to_string()).await.map_err(WaypointError::Io)
    } else {
        tauri::async_runtime::spawn_blocking(move || notes::rename_note(context_id.as_deref(), &note_id, &new_title))
            .await.map_err(|error| WaypointError::Io(error.to_string()))?
    }
}

#[tauri::command]
pub async fn duplicate_note(app: AppHandle, src_context_id: Option<String>, src_note_id: String, dst_context_id: Option<String>) -> Result<Note, WaypointError> {
    let label = format!("note-{src_note_id}");
    if app.get_webview_window(&label).is_some() {
        let actual_context = app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().get(&src_note_id).cloned();
        if actual_context != Some(src_context_id.clone()) { return Err(WaypointError::NoteNotFound(src_note_id)); }
        crate::commands::flush::flush_note(&app, label).await.map_err(WaypointError::Io)?;
    }
    tauri::async_runtime::spawn_blocking(move || notes::duplicate_note(src_context_id.as_deref(), &src_note_id, dst_context_id.as_deref()))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn move_note(app: AppHandle, src_context_id: Option<String>, note_id: String, dst_context_id: Option<String>) -> Result<(), WaypointError> {
    if src_context_id == dst_context_id { return Ok(()); }
    crate::commands::flush::flush_notes(&app).await.map_err(WaypointError::Io)?;
    crate::note_close::destroy_saved_note(&app, &note_id).map_err(WaypointError::Io)?;
    notes::move_note(src_context_id.as_deref(), &note_id, dst_context_id.as_deref())
}

#[tauri::command]
pub fn get_note_order(context_id: Option<String>) -> Vec<String> {
    crate::storage::note_order::load(context_id.as_deref())
}

#[tauri::command]
pub fn set_note_order(context_id: Option<String>, order: Vec<String>) -> Result<(), WaypointError> {
    crate::storage::note_order::save(context_id.as_deref(), &order)
}
