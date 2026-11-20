use crate::error::WaypointError;
use crate::state::AppState;
use std::collections::{BTreeSet, HashMap, HashSet};
use tauri::{AppHandle, Manager};

pub fn partition_visible(
    notes: &HashMap<String, Option<String>>, visible: &HashSet<String>,
) -> (HashMap<String, Vec<String>>, Vec<String>) {
    let mut contexts: HashMap<String, Vec<String>> = HashMap::new();
    let mut globals = Vec::new();
    for (id, context) in notes {
        if !visible.contains(id) { continue; }
        match context {
            Some(context) => contexts.entry(context.clone()).or_default().push(id.clone()),
            None => globals.push(id.clone()),
        }
    }
    for notes in contexts.values_mut() { notes.sort(); }
    globals.sort();
    (contexts, globals)
}

/// Frontend arrays may already be stale: save only native, currently visible notes.
pub fn save_visible(app: &AppHandle, requested_context: Option<&str>) -> Result<(), WaypointError> {
    let state = app.state::<AppState>();
    if !state.active_mode.load(std::sync::atomic::Ordering::SeqCst) { return Ok(()); }
    let active = state.active_context_id.lock().unwrap().clone().unwrap_or_else(|| "_global_only_".into());
    // Query the OS without holding the registry mutex: window callbacks also use it.
    let visible: HashSet<String> = app.webview_windows().into_iter()
        .filter_map(|(label, window)| {
            let id = label.strip_prefix("note-")?;
            window.is_visible().unwrap_or(false).then(|| id.to_owned())
        }).collect();
    // Quitting an untouched background launch must not erase the previous session.
    // Permanent closes already prune persisted intent in Destroyed.
    if visible.is_empty() { return Ok(()); }
    let _access = crate::storage::context_access::read();
    let requested_context = requested_context.map(|context| state.session_key(context));
    let active = state.session_key(&active);
    let notes = state.open_notes_context.lock().unwrap();
    if !state.active_mode.load(std::sync::atomic::Ordering::SeqCst) { return Ok(()); }
    // Destruction prunes sessions under this same mutex, so a stale visibility query
    // cannot reinsert an already closed note after its persisted intent was removed.
    let (contexts, globals) = partition_visible(&notes, &visible);
    let keys: BTreeSet<String> = if let Some(context) = requested_context {
        [context].into_iter().collect()
    } else { contexts.keys().cloned().chain([active]).collect() };
    for key in keys {
        let context_notes = if key == "_global_only_" { Some(Vec::new()) } else { contexts.get(&key).cloned() };
        crate::storage::session::update(&key, context_notes, globals.clone())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_registry_excludes_cached_and_already_closed_windows() {
        let notes = HashMap::from([
            ("a".into(), Some("editor".into())), ("cached".into(), Some("browser".into())),
            ("global".into(), None),
        ]);
        let visible = HashSet::from(["a".into(), "global".into(), "already-closed".into()]);
        let (contexts, globals) = partition_visible(&notes, &visible);
        assert_eq!(contexts, HashMap::from([("editor".into(), vec!["a".into()])]));
        assert_eq!(globals, vec!["global"]);
    }
}
