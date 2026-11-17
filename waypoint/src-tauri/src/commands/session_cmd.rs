use crate::error::WaypointError;
use crate::storage::session::{self, Session};

#[tauri::command]
pub fn load_session(context_id: String) -> Result<Session, WaypointError> {
    session::load_session(&context_id)
}

#[tauri::command]
pub fn save_session(app: tauri::AppHandle, context_id: String, sess: Session) -> Result<(), WaypointError> {
    let _ = sess; // Accept the existing IPC shape, but never trust stale frontend membership.
    crate::session_capture::save_visible(&app, Some(&context_id))
}
