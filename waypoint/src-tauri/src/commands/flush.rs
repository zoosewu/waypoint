use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct FlushRequests(Mutex<HashMap<String, Request>>);

struct Request {
    remaining: HashSet<String>,
    done: mpsc::Sender<Result<(), String>>,
}

impl FlushRequests {
    fn begin(&self, id: String, labels: HashSet<String>) -> mpsc::Receiver<Result<(), String>> {
        let (done, receiver) = mpsc::channel();
        if labels.is_empty() { let _ = done.send(Ok(())); }
        else { self.0.lock().unwrap().insert(id, Request { remaining: labels, done }); }
        receiver
    }

    fn acknowledge(&self, id: &str, label: &str, error: Option<String>) {
        let mut requests = self.0.lock().unwrap();
        let Some(request) = requests.get_mut(id) else { return };
        if !request.remaining.remove(label) { return; }
        if error.is_some() || request.remaining.is_empty() {
            let request = requests.remove(id).unwrap();
            let _ = request.done.send(error.map_or(Ok(()), Err));
        }
    }

    fn remove(&self, id: &str) { self.0.lock().unwrap().remove(id); }
}

pub async fn flush_notes(app: &AppHandle) -> Result<(), String> {
    let labels: HashSet<_> = app.webview_windows().into_keys().filter(|label| label.starts_with("note-")).collect();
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
    let id = uuid::Uuid::new_v4().to_string();
    let requests = app.state::<FlushRequests>();
    let receiver = requests.begin(id.clone(), labels.clone());
    for label in labels {
        let payload = serde_json::json!({ "requestId": id, "closing": closing, "title": title });
        if let Err(error) = app.emit_to(&label, "waypoint://flush-and-save-now", payload) {
            requests.remove(&id);
            return Err(error.to_string());
        }
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        receiver.recv_timeout(Duration::from_secs(5))
            .map_err(|_| "等待筆記儲存逾時，請保留視窗並重試。".to_string())?
    }).await.map_err(|error| error.to_string());
    requests.remove(&id);
    result?
}

#[tauri::command]
pub fn cmd_ack_note_flush(app: AppHandle, window: tauri::WebviewWindow, request_id: String, error: Option<String>) {
    app.state::<FlushRequests>().acknowledge(&request_id, window.label(), error);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_every_target_and_ignores_duplicate_or_foreign_replies() {
        let tracker = FlushRequests::default();
        let receiver = tracker.begin("x".into(), HashSet::from(["a".into(), "b".into()]));
        tracker.acknowledge("x", "foreign", None);
        tracker.acknowledge("wrong", "b", None);
        tracker.acknowledge("x", "a", None);
        tracker.acknowledge("x", "a", None);
        assert!(receiver.try_recv().is_err());
        tracker.acknowledge("x", "b", None);
        assert_eq!(receiver.try_recv().unwrap(), Ok(()));
        assert!(tracker.0.lock().unwrap().is_empty());
    }

    #[test]
    fn errors_abort_and_expired_requests_do_not_accept_late_replies() {
        let tracker = FlushRequests::default();
        let receiver = tracker.begin("x".into(), HashSet::from(["a".into()]));
        tracker.acknowledge("x", "a", Some("disk full".into()));
        assert_eq!(receiver.recv().unwrap(), Err("disk full".into()));
        let expired = tracker.begin("y".into(), HashSet::from(["a".into()]));
        tracker.remove("y");
        tracker.acknowledge("y", "a", None);
        assert!(expired.recv().is_err());
        assert_eq!(tracker.begin("empty".into(), HashSet::new()).recv().unwrap(), Ok(()));
    }
}
