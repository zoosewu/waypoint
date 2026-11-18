use std::collections::HashSet;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Coalesce repeated Alt+F4/button requests while a note is saving.
#[derive(Default)]
pub struct CloseRequests(Mutex<HashSet<String>>);

impl CloseRequests {
    pub fn begin<'a>(&'a self, id: &'a str) -> Option<CloseGuard<'a>> {
        self.0.lock().unwrap().insert(id.to_string()).then(|| CloseGuard { requests: self, id })
    }

    pub fn pending(&self, id: &str) -> bool { self.0.lock().unwrap().contains(id) }
}

pub struct CloseGuard<'a> { requests: &'a CloseRequests, id: &'a str }

impl Drop for CloseGuard<'_> {
    fn drop(&mut self) { self.requests.0.lock().unwrap().remove(self.id); }
}

/// Only callers that already saved, or intentionally deleted a note, may bypass flushing.
pub fn destroy_saved_note(app: &AppHandle, id: &str) -> Result<(), String> {
    let label = format!("note-{id}");
    if let Some(win) = app.get_webview_window(&label) {
        crate::hotkey::save_geometry_for_label(app, &label);
        // destroy bypasses CloseRequested; final bookkeeping happens on Destroyed.
        win.destroy().map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub fn destroy_deleted_note(app: &AppHandle, id: &str) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&format!("note-{id}")) { win.destroy().map_err(|error| error.to_string())?; }
    Ok(())
}

pub async fn close_note(app: AppHandle, id: String) -> Result<(), String> {
    let deleted = app.state::<crate::state::AppState>().deleted_notes.lock().unwrap().contains_key(&id);
    if deleted { return destroy_deleted_note(&app, &id); }
    let label = format!("note-{id}");
    if app.get_webview_window(&label).is_none() { return Ok(()); }
    let requests = app.state::<CloseRequests>();
    let Some(_guard) = requests.begin(&id) else { return Ok(()) };
    let result = match crate::commands::flush::flush_note_for_close(&app, label.clone()).await {
        Ok(()) => destroy_saved_note(&app, &id),
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        crate::write_log_line(&format!("close cancelled for {label}: {error}"));
        let _ = app.emit_to(&label, "waypoint://note-close-failed", error);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_requests_are_coalesced_and_failure_can_be_retried() {
        let requests = CloseRequests::default();
        let a = requests.begin("a").unwrap();
        assert!(requests.begin("a").is_none());
        let _b = requests.begin("b").unwrap();
        drop(a);
        assert!(!requests.pending("a"));
        assert!(requests.begin("a").is_some());
        assert!(requests.begin("b").is_none());
    }
}
