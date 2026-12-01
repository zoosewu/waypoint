use crate::error::WaypointError;
use crate::state::AppState;
use std::collections::{BTreeMap, HashMap};
use tauri::{AppHandle, Manager};

fn partition_visible<'a>(
    notes: &HashMap<String, Option<String>>, visible: impl Iterator<Item = &'a str>, requested: Option<&str>,
) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    let mut contexts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut globals = Vec::new();
    for id in visible {
        let Some(context) = notes.get(id) else { continue };
        match context {
            Some(context) if requested.is_none_or(|key| key == context) => {
                contexts.entry(context.clone()).or_default().push(id.to_owned());
            }
            Some(_) => {}
            None => globals.push(id.to_owned()),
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
    let context = requested_context.map(str::to_owned).unwrap_or_else(|| {
        state.active_context_id.lock().unwrap().clone().unwrap_or_else(|| "_global_only_".into())
    });
    // Query the OS without holding the registry mutex: window callbacks also use it.
    let visible: Vec<String> = app.webview_windows().into_iter()
        .filter_map(|(label, window)| (label.starts_with("note-") && window.is_visible().unwrap_or(false)).then_some(label))
        .collect();
    // Quitting an untouched background launch must not erase the previous session.
    // Permanent closes already prune persisted intent in Destroyed.
    if visible.is_empty() { return Ok(()); }
    let _access = crate::storage::context_access::read();
    let key = state.session_key(&context);
    let notes = state.open_notes_context.lock().unwrap();
    if !state.active_mode.load(std::sync::atomic::Ordering::SeqCst) { return Ok(()); }
    // Destruction prunes sessions under this same mutex, so a stale visibility query
    // cannot reinsert an already closed note after its persisted intent was removed.
    let visible_ids = visible.iter().filter_map(|label| label.strip_prefix("note-"));
    let (mut contexts, globals) = partition_visible(&notes, visible_ids, requested_context.map(|_| key.as_str()));
    contexts.entry(key).or_default();
    for (key, ids) in contexts {
        let context_notes = if key == "_global_only_" { Some(Vec::new()) } else { (!ids.is_empty()).then_some(ids) };
        crate::storage::session::update(&key, context_notes, &globals)?;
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
        let visible = ["a", "global", "already-closed"];
        let (contexts, globals) = partition_visible(&notes, visible.into_iter(), None);
        assert_eq!(contexts, BTreeMap::from([("editor".into(), vec!["a".into()])]));
        assert_eq!(globals, vec!["global"]);
        let (contexts, globals) = partition_visible(&notes, visible.into_iter(), Some("browser"));
        assert!(contexts.is_empty());
        assert_eq!(globals, vec!["global"]);
    }
}
