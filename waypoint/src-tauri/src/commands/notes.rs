use crate::error::WaypointError;
use crate::storage::notes::{self, Note, NoteSettings, NoteSettingsPatch};
use tauri::{AppHandle, Emitter, Manager};

pub(crate) fn resolve_context(app: &AppHandle, context: Option<&str>) -> Result<Option<String>, WaypointError> {
    if let Some(id) = context { crate::storage::contexts::validate_id(id)?; }
    Ok(app.state::<crate::state::AppState>().resolve_context(context))
}

fn with_context<R>(app: &AppHandle, context: Option<&str>, work: impl FnOnce(Option<&str>) -> Result<R, WaypointError>) -> Result<R, WaypointError> {
    let _access = crate::storage::context_access::read();
    let context = resolve_context(app, context)?;
    work(context.as_deref())
}

#[tauri::command]
pub async fn list_notes(app: AppHandle, context_id: Option<String>) -> Result<Vec<Note>, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), notes::list_notes))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn list_note_summaries(app: AppHandle, context_id: Option<String>) -> Result<Vec<notes::NoteSummary>, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), notes::list_note_summaries))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn create_note(app: AppHandle, context_id: Option<String>, title: String) -> Result<Note, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| {
        app.state::<crate::state::AppState>().ensure_context_not_deleting(context)?;
        let note = notes::create_note(context, &title)?;
        app.state::<crate::state::AppState>().context_created(context);
        Ok(note)
    }))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn read_note(app: AppHandle, context_id: Option<String>, note_id: String) -> Result<Note, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| notes::read_note(context, &note_id)))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn save_content(app: AppHandle, context_id: Option<String>, note_id: String, content: String) -> Result<(), WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| notes::save_content(context, &note_id, &content)))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn save_note_settings(
    app: AppHandle,
    context_id: Option<String>,
    note_id: String,
    settings: NoteSettingsPatch,
) -> Result<NoteSettings, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| notes::update_settings(context, &note_id, settings)))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn delete_note(
    app: AppHandle,
    context_id: Option<String>,
    note_id: String,
) -> Result<(), WaypointError> {
    let context_id = with_context(&app, context_id.as_deref(), |context| {
        notes::delete_note(context, &note_id)?; Ok(context.map(str::to_owned))
    })?;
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
    let context_id = with_context(&app, context_id.as_deref(), |context| Ok(context.map(str::to_owned)))?;
    let label = format!("note-{note_id}");
    if app.get_webview_window(&label).is_some() {
        let actual_context = app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().get(&note_id).cloned();
        if actual_context != Some(context_id) { return Err(WaypointError::NoteNotFound(note_id)); }
        crate::commands::flush::rename_open_note(&app, label, new_title.trim().to_string()).await.map_err(WaypointError::Io)
    } else {
        tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| notes::rename_note(context, &note_id, &new_title)))
            .await.map_err(|error| WaypointError::Io(error.to_string()))?
    }
}

#[tauri::command]
pub async fn duplicate_note(app: AppHandle, src_context_id: Option<String>, src_note_id: String, dst_context_id: Option<String>) -> Result<Note, WaypointError> {
    let src_context_id = with_context(&app, src_context_id.as_deref(), |context| Ok(context.map(str::to_owned)))?;
    let label = format!("note-{src_note_id}");
    if app.get_webview_window(&label).is_some() {
        let actual_context = app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().get(&src_note_id).cloned();
        if actual_context != Some(src_context_id.clone()) { return Err(WaypointError::NoteNotFound(src_note_id)); }
        crate::commands::flush::flush_note(&app, label).await.map_err(WaypointError::Io)?;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _access = crate::storage::context_access::read();
        let source = resolve_context(&app, src_context_id.as_deref())?;
        let target = resolve_context(&app, dst_context_id.as_deref())?;
        app.state::<crate::state::AppState>().ensure_context_not_deleting(target.as_deref())?;
        let note = notes::duplicate_note(source.as_deref(), &src_note_id, target.as_deref())?;
        app.state::<crate::state::AppState>().context_created(target.as_deref());
        Ok(note)
    })
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn move_note(app: AppHandle, src_context_id: Option<String>, note_id: String, dst_context_id: Option<String>) -> Result<(), WaypointError> {
    if src_context_id == dst_context_id { return Ok(()); }
    let requests = app.state::<crate::note_close::CloseRequests>();
    let (_guard, open) = {
        let _access = crate::storage::context_access::write();
        let state = app.state::<crate::state::AppState>();
        let source = resolve_context(&app, src_context_id.as_deref())?;
        let target = resolve_context(&app, dst_context_id.as_deref())?;
        if source == target { return Ok(()); }
        state.ensure_context_not_deleting(source.as_deref())?;
        state.ensure_context_not_deleting(target.as_deref())?;
        let guard = requests.begin(&note_id).ok_or_else(|| WaypointError::Io("筆記正在關閉或搬移，請稍後重試。".into()))?;
        let editor = state.open_notes_context.lock().unwrap().get(&note_id).cloned();
        if editor.as_ref().is_some_and(|actual| actual != &source) {
            return Err(WaypointError::NoteNotFound(note_id.clone()));
        }
        (guard, editor.is_some())
    };
    let label = format!("note-{note_id}");
    let result: Result<(), WaypointError> = async {
        if open {
            crate::commands::flush::flush_note_for_close(&app, label.clone()).await.map_err(WaypointError::Io)?;
            crate::hotkey::save_geometry_for_label(&app, &label);
        }
        let worker = app.clone();
        let id = note_id.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _access = crate::storage::context_access::read();
            let state = worker.state::<crate::state::AppState>();
            let source = resolve_context(&worker, src_context_id.as_deref())?;
            let target = resolve_context(&worker, dst_context_id.as_deref())?;
            state.ensure_context_not_deleting(source.as_deref())?;
            state.ensure_context_not_deleting(target.as_deref())?;
            notes::move_note(source.as_deref(), &id, target.as_deref())?;
            state.context_created(target.as_deref());
            Ok(())
        }).await.map_err(|error| WaypointError::Io(error.to_string()))?
    }.await;
    if open {
        if let Err(error) = &result {
            let _ = app.emit_to(&label, "waypoint://note-close-failed", error.to_string());
        } else if let Some(window) = app.get_webview_window(&label) {
            window.destroy().map_err(|error| WaypointError::Io(format!("筆記已搬移，但來源視窗無法關閉：{error}")))?;
        }
    }
    result
}

#[tauri::command]
pub async fn get_note_order(app: AppHandle, context_id: Option<String>) -> Result<Vec<String>, WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| {
        if context.is_some_and(|id| app.state::<crate::state::AppState>().deleted_contexts.lock().unwrap().contains(id)) { return Ok(vec![]); }
        Ok(crate::storage::note_order::load(context))
    }))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn set_note_order(app: AppHandle, context_id: Option<String>, order: Vec<String>) -> Result<(), WaypointError> {
    tauri::async_runtime::spawn_blocking(move || with_context(&app, context_id.as_deref(), |context| {
        if context.is_some_and(|id| app.state::<crate::state::AppState>().deleted_contexts.lock().unwrap().contains(id)) { return Ok(()); }
        crate::storage::note_order::save(context, &order)
    }))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}
