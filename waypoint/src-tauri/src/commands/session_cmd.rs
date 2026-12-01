use crate::error::WaypointError;
use crate::storage::session::{self, Session};

#[tauri::command]
pub async fn load_session(app: tauri::AppHandle, context_id: String, include_globals: Option<bool>) -> Result<Session, WaypointError> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let _access = crate::storage::context_access::read();
        if context_id != "_global_only_" { crate::storage::contexts::validate_id(&context_id)?; }
        let context_id = app.state::<crate::state::AppState>().session_key(&context_id);
        session::load_session(&context_id, include_globals.unwrap_or(true))
    }).await.map_err(|error| WaypointError::Io(error.to_string()))?
}

#[tauri::command]
pub async fn save_session(app: tauri::AppHandle, context_id: String, sess: Session) -> Result<(), WaypointError> {
    let _ = sess; // Accept the existing IPC shape, but never trust stale frontend membership.
    tauri::async_runtime::spawn_blocking(move || crate::session_capture::save_visible(&app, Some(&context_id)))
        .await.map_err(|error| WaypointError::Io(error.to_string()))?
}
