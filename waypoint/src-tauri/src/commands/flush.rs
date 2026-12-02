use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct FlushRequests(Mutex<Requests>);

#[derive(Default)]
struct Requests {
    pending: HashMap<String, Request>,
    editors: HashMap<String, EditorInstance>,
}

struct EditorInstance { token: String, ready: bool, focus_requested: bool }

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FlushPayload { request_id: String, closing: bool, title: Option<String> }
type Dispatch = (String, FlushPayload);

struct Request {
    remaining: HashSet<String>,
    unsent: HashSet<String>,
    payload: FlushPayload,
    done: mpsc::Sender<Result<(), String>>,
}

impl FlushRequests {
    /// One native builder owns each label; another open can request focus without rebuilding.
    pub fn prepare(&self, label: &str, focus: bool) -> Option<String> {
        let mut state = self.0.lock().unwrap();
        if let Some(editor) = state.editors.get_mut(label) { editor.focus_requested |= focus; return None; }
        let token = uuid::Uuid::new_v4().to_string();
        state.editors.insert(label.into(), EditorInstance { token: token.clone(), ready: false, focus_requested: focus });
        Some(token)
    }

    pub fn focus_requested(&self, label: &str) -> bool {
        self.0.lock().unwrap().editors.get(label).is_some_and(|editor| editor.focus_requested)
    }

    pub fn matches_instance(&self, label: &str, token: &str) -> bool {
        self.0.lock().unwrap().editors.get(label).is_some_and(|editor| editor.token == token)
    }

    pub fn is_ready(&self, label: &str) -> bool {
        self.0.lock().unwrap().editors.get(label).is_some_and(|editor| editor.ready)
    }

    pub fn loading(&self, label: &str) {
        if let Some(editor) = self.0.lock().unwrap().editors.get_mut(label) { editor.ready = false; }
    }

    pub fn forget(&self, label: &str) {
        let mut state = self.0.lock().unwrap();
        state.editors.remove(label);
        let ids: Vec<_> = state.pending.iter().filter(|(_, request)| request.remaining.contains(label)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(request) = state.pending.remove(&id) { let _ = request.done.send(Err("筆記視窗已關閉，取消儲存要求。".into())); }
        }
    }

    fn ready(&self, label: &str, token: &str) -> Option<Vec<Dispatch>> {
        let mut state = self.0.lock().unwrap();
        let editor = state.editors.get_mut(label)?;
        if editor.token != token { return None; }
        editor.ready = true;
        let mut dispatch = vec![];
        for request in state.pending.values_mut() {
            if request.unsent.remove(label) { dispatch.push((label.into(), request.payload.clone())); }
        }
        Some(dispatch)
    }

    fn begin(&self, id: String, labels: HashSet<String>, closing: bool, title: Option<String>) -> (mpsc::Receiver<Result<(), String>>, Vec<Dispatch>) {
        let (done, receiver) = mpsc::channel();
        let mut state = self.0.lock().unwrap();
        let mut dispatch = vec![];
        if labels.is_empty() { let _ = done.send(Ok(())); }
        else if labels.iter().any(|label| !state.editors.contains_key(label)) { let _ = done.send(Err("筆記視窗已關閉，請重新開啟後重試。".into())); }
        else {
            let payload = FlushPayload { request_id: id.clone(), closing, title };
            let unsent = labels.iter().filter(|label| !state.editors[*label].ready).cloned().collect();
            for label in &labels { if state.editors[label].ready { dispatch.push((label.clone(), payload.clone())); } }
            state.pending.insert(id, Request { remaining: labels, unsent, payload, done });
        }
        (receiver, dispatch)
    }

    fn acknowledge(&self, id: &str, label: &str, error: Option<String>) {
        let mut requests = self.0.lock().unwrap();
        let Some(request) = requests.pending.get_mut(id) else { return };
        if request.unsent.contains(label) { return; }
        if !request.remaining.remove(label) { return; }
        if error.is_some() || request.remaining.is_empty() {
            let request = requests.pending.remove(id).unwrap();
            let _ = request.done.send(error.map_or(Ok(()), Err));
        }
    }

    fn remove(&self, id: &str) { self.0.lock().unwrap().pending.remove(id); }

    fn fail(&self, id: &str, error: String) {
        if let Some(request) = self.0.lock().unwrap().pending.remove(id) { let _ = request.done.send(Err(error)); }
    }
}

fn dispatch(app: &AppHandle, events: Vec<Dispatch>) {
    for (label, payload) in events {
        if let Err(error) = app.emit_to(&label, "waypoint://flush-and-save-now", &payload) {
            app.state::<FlushRequests>().fail(&payload.request_id, error.to_string());
        }
    }
}

#[tauri::command]
pub fn cmd_note_ready(app: AppHandle, window: tauri::WebviewWindow, instance: String) -> bool {
    let Some(events) = app.state::<FlushRequests>().ready(window.label(), &instance) else { return false };
    dispatch(&app, events);
    true
}

pub async fn flush_notes(app: &AppHandle) -> Result<(), String> {
    let deleted = app.state::<crate::state::AppState>().deleted_notes.lock().unwrap().clone();
    let labels: HashSet<_> = app.webview_windows().into_keys().filter(|label| label.strip_prefix("note-").is_some_and(|id| !deleted.contains_key(id))).collect();
    flush_targets(app, labels, false, None).await
}

pub async fn flush_context(app: &AppHandle, context: &str) -> Result<(), String> {
    let ids: Vec<_> = {
        let _access = crate::storage::context_access::read();
        app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().iter()
            .filter(|(_, ctx)| ctx.as_deref() == Some(context)).map(|(id, _)| id.clone()).collect()
    };
    let labels = ids.into_iter().map(|id| format!("note-{id}")).filter(|label| app.get_webview_window(label).is_some()).collect();
    flush_targets(app, labels, false, None).await
}

pub async fn flush_note_for_close(app: &AppHandle, label: String) -> Result<(), String> {
    flush_targets(app, HashSet::from([label]), true, None).await
}

pub async fn flush_note(app: &AppHandle, label: String) -> Result<(), String> {
    flush_targets(app, HashSet::from([label]), false, None).await
}

pub async fn rename_open_note(app: &AppHandle, label: String, title: String) -> Result<(), String> {
    flush_targets(app, HashSet::from([label]), false, Some(title)).await
}

async fn flush_targets(app: &AppHandle, labels: HashSet<String>, closing: bool, title: Option<String>) -> Result<(), String> {
    if labels.is_empty() { return Ok(()); }
    let id = uuid::Uuid::new_v4().to_string();
    let requests = app.state::<FlushRequests>();
    let (receiver, events) = requests.begin(id.clone(), labels, closing, title);
    dispatch(app, events);
    let result = tauri::async_runtime::spawn_blocking(move || {
        receiver.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "等待筆記儲存逾時，請保留視窗並重試。".to_string())?
    }).await.map_err(|error| error.to_string());
    requests.remove(&id);
    result?
}

pub async fn flush_note_ids(app: &AppHandle, ids: &HashSet<String>) -> Result<(), String> {
    let labels = ids.iter().map(|id| format!("note-{id}")).collect();
    flush_targets(app, labels, false, None).await
}

#[tauri::command]
pub fn cmd_ack_note_flush(app: AppHandle, window: tauri::WebviewWindow, request_id: String, error: Option<String>) {
    app.state::<FlushRequests>().acknowledge(&request_id, window.label(), error);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_request(tracker: &FlushRequests, id: &str, labels: &[&str]) -> mpsc::Receiver<Result<(), String>> {
        for label in labels {
            if let Some(token) = tracker.prepare(label, false) { tracker.ready(label, &token).unwrap(); }
        }
        let (receiver, events) = tracker.begin(id.into(), labels.iter().map(|label| label.to_string()).collect(), false, None);
        assert_eq!(events.len(), labels.len());
        receiver
    }

    #[test]
    fn waits_for_every_target_and_ignores_duplicate_or_foreign_replies() {
        let tracker = FlushRequests::default();
        let receiver = ready_request(&tracker, "x", &["a", "b"]);
        tracker.acknowledge("x", "foreign", None);
        tracker.acknowledge("wrong", "b", None);
        tracker.acknowledge("x", "a", None);
        tracker.acknowledge("x", "a", None);
        assert!(receiver.try_recv().is_err());
        tracker.acknowledge("x", "b", None);
        assert_eq!(receiver.try_recv().unwrap(), Ok(()));
        assert!(tracker.0.lock().unwrap().pending.is_empty());
    }

    #[test]
    fn errors_abort_and_expired_requests_do_not_accept_late_replies() {
        let tracker = FlushRequests::default();
        let receiver = ready_request(&tracker, "x", &["a"]);
        tracker.acknowledge("x", "a", Some("disk full".into()));
        assert_eq!(receiver.recv().unwrap(), Err("disk full".into()));
        let expired = ready_request(&tracker, "y", &["a"]);
        tracker.remove("y");
        tracker.acknowledge("y", "a", None);
        assert!(expired.recv().is_err());
        assert_eq!(ready_request(&tracker, "empty", &[]).recv().unwrap(), Ok(()));
    }

    #[test]
    fn startup_requests_wait_for_the_matching_instance_and_dispatch_once() {
        let tracker = FlushRequests::default();
        let token = tracker.prepare("a", false).unwrap();
        assert!(tracker.prepare("a", true).is_none());
        assert!(tracker.focus_requested("a"));
        let (receiver, events) = tracker.begin("startup".into(), HashSet::from(["a".into()]), true, Some("New title".into()));
        assert!(events.is_empty());
        tracker.acknowledge("startup", "a", None);
        assert!(receiver.try_recv().is_err(), "an unsent request cannot complete");
        assert!(tracker.ready("a", "wrong instance").is_none());
        let events = tracker.ready("a", &token).unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].1.closing);
        assert_eq!(events[0].1.title.as_deref(), Some("New title"));
        assert!(tracker.ready("a", &token).unwrap().is_empty());
        tracker.acknowledge("startup", "a", None);
        assert_eq!(receiver.recv().unwrap(), Ok(()));
    }

    #[test]
    fn destruction_cancels_waiters_and_recreated_windows_reject_old_ready_messages() {
        let tracker = FlushRequests::default();
        let old = tracker.prepare("a", false).unwrap();
        let (receiver, _) = tracker.begin("waiting".into(), HashSet::from(["a".into()]), false, None);
        tracker.forget("a");
        assert!(receiver.recv().unwrap().is_err());
        let fresh = tracker.prepare("a", false).unwrap();
        assert_ne!(fresh, old);
        assert!(!tracker.matches_instance("a", &old));
        assert!(tracker.matches_instance("a", &fresh));
        assert!(tracker.ready("a", &old).is_none());
        assert!(tracker.ready("a", &fresh).unwrap().is_empty());
    }

    #[test]
    fn expired_requests_do_not_reappear_after_a_slow_startup_or_reload() {
        let tracker = FlushRequests::default();
        let token = tracker.prepare("a", false).unwrap();
        let (expired, _) = tracker.begin("expired".into(), HashSet::from(["a".into()]), false, None);
        tracker.remove("expired");
        assert!(expired.recv().is_err());
        assert!(tracker.ready("a", &token).unwrap().is_empty());
        tracker.loading("a");
        let (reload, events) = tracker.begin("reload".into(), HashSet::from(["a".into()]), false, None);
        assert!(events.is_empty());
        assert_eq!(tracker.ready("a", &token).unwrap().len(), 1);
        tracker.acknowledge("reload", "a", None);
        assert_eq!(reload.recv().unwrap(), Ok(()));
    }
}
