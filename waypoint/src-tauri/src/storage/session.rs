use crate::error::WaypointError;
use crate::storage::paths::{context_dir, global_dir, session_path};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(default)]
    pub open_context_notes: Vec<String>,
    #[serde(default)]
    pub open_global_notes: Vec<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub fn load_session(context_id: &str, include_globals: bool) -> Result<Session, WaypointError> {
    let _access = super::context_access::read();
    let regional_dir = context_dir(context_id);
    let mut sess = read_raw(&regional_dir.join("session.json"))?;
    if !include_globals { sess.open_global_notes.clear(); }
    let raw_ctx_n = sess.open_context_notes.len();
    let raw_global_n = sess.open_global_notes.len();
    // 過濾不存在的 note；log 被砍掉的 id 用來抓 session 資料跟 filesystem 不一致 bug
    // （v0.2.22 user 回報 save ctx_n=1 但 restore ctx_n=0，filter 把它吃掉了）
    sess.open_context_notes.retain(|id| {
        let exists = regional_dir.join(id).is_dir();
        if !exists {
            crate::write_log_line(&format!(
                "load_session: filter dropped ctx_note id={} ctx={} (no dir on disk)",
                id, context_id
            ));
        }
        exists
    });
    if !sess.open_global_notes.is_empty() {
        let global_dir = global_dir();
        sess.open_global_notes.retain(|id| {
            let exists = global_dir.join(id).is_dir();
            if !exists {
                crate::write_log_line(&format!(
                    "load_session: filter dropped global_note id={} (no dir on disk)",
                    id
                ));
            }
            exists
        });
    }
    if raw_ctx_n != sess.open_context_notes.len() || raw_global_n != sess.open_global_notes.len() {
        crate::write_log_line(&format!(
            "load_session: ctx={} raw=(ctx_n={},global_n={}) filtered=(ctx_n={},global_n={})",
            context_id, raw_ctx_n, raw_global_n,
            sess.open_context_notes.len(), sess.open_global_notes.len()
        ));
    }
    Ok(sess)
}

#[cfg(test)]
fn save_session(context_id: &str, session: &Session) -> Result<(), WaypointError> {
    update(context_id, Some(session.open_context_notes.clone()), &session.open_global_notes)
}

fn read_raw(path: &std::path::Path) -> Result<Session, WaypointError> {
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(serde_json::from_str(&content)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Session::default()),
        Err(error) => Err(error.into()),
    }
}

/// A missing regional snapshot preserves cached/previous context intent.
pub fn update(context_id: &str, context_notes: Option<Vec<String>>, global_notes: &[String]) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let path = session_path(context_id);
    let lock = super::atomic_file::lock_for(&path);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let mut session = read_raw(&path)?;
    let globals_changed = session.open_global_notes != global_notes;
    if !globals_changed && context_notes.as_ref().is_none_or(|notes| notes == &session.open_context_notes) { return Ok(()); }
    if let Some(notes) = context_notes { session.open_context_notes = notes; }
    if globals_changed { session.open_global_notes = global_notes.to_vec(); }
    super::atomic_file::write(&path, &serde_json::to_vec_pretty(&session)?)?;
    Ok(())
}

/// Permanent closes prune persisted intent even when the list is hidden/absent.
/// Cache eviction must not call this function.
pub fn forget_note(context_id: Option<&str>, note_id: &str) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let paths = if let Some(context) = context_id { vec![session_path(context)] } else {
        let root = crate::storage::paths::data_dir().join("contexts");
        if !root.exists() { return Ok(()); }
        std::fs::read_dir(root)?.map(|entry| entry.map(|entry| entry.path().join("session.json")))
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut failure = None;
    for path in paths {
        let result = (|| -> Result<(), WaypointError> {
            let lock = super::atomic_file::lock_for(&path);
            let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
            if !path.exists() { return Ok(()); }
            let mut session = read_raw(&path)?;
            let ids = if context_id.is_some() { &mut session.open_context_notes } else { &mut session.open_global_notes };
            let before = ids.len();
            ids.retain(|id| id != note_id);
            if before != ids.len() { super::atomic_file::write(&path, &serde_json::to_vec_pretty(&session)?)?; }
            Ok(())
        })();
        if let Err(error) = result { failure.get_or_insert(error); }
    }
    failure.map_or(Ok(()), Err)
}

pub fn clear_session(context_id: &str) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let path = session_path(context_id);
    let lock = super::atomic_file::lock_for(&path);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::test_utils::HOME_LOCK;
    use tempfile::TempDir;

    fn setup() -> (TempDir, std::sync::MutexGuard<'static, ()>) {
        let guard = HOME_LOCK.lock().unwrap();
        let dir = TempDir::new().unwrap();
        std::env::set_var("HOME", dir.path());
        (dir, guard)
    }

    #[test]
    fn load_returns_empty_when_no_file() {
        let (_dir, _guard) = setup();
        let s = load_session("steam", true).unwrap();
        assert!(s.open_context_notes.is_empty());
        assert!(s.open_global_notes.is_empty());
    }

    #[test]
    fn save_and_reload_session() {
        let (_dir, _guard) = setup();
        use crate::storage::notes;
        let n1 = notes::create_note(Some("steam"), "note-1").unwrap();
        let n2 = notes::create_note(Some("steam"), "note-2").unwrap();
        let g1 = notes::create_note(None, "global-1").unwrap();
        let session = Session {
            open_context_notes: vec![n1.id.clone(), n2.id.clone()],
            open_global_notes: vec![g1.id.clone()],
            ..Default::default()
        };
        save_session("steam", &session).unwrap();
        let regional = load_session("steam", false).unwrap();
        assert_eq!(regional.open_context_notes, session.open_context_notes);
        assert!(regional.open_global_notes.is_empty());
        let loaded = load_session("steam", true).unwrap();
        assert_eq!(loaded.open_context_notes, vec![n1.id, n2.id]);
        assert_eq!(loaded.open_global_notes, vec![g1.id]);
    }

    #[test]
    fn load_session_filters_missing_notes_and_regular_files() {
        let (_dir, _guard) = setup();
        use crate::storage::notes;
        let note = notes::create_note(Some("ctx"), "alive").unwrap();
        let global = notes::create_note(None, "global").unwrap();
        std::fs::write(context_dir("ctx").join("ordinary-file"), "").unwrap();
        std::fs::write(global_dir().join("ordinary-file"), "").unwrap();
        assert!(!notes::note_exists(Some("ctx"), "ordinary-file"));
        assert!(!notes::note_exists(None, "ordinary-file"));
        let alive_id = note.id.clone();
        let s = Session {
            open_context_notes: vec!["ordinary-file".into(), alive_id.clone(), "ghost".into()],
            open_global_notes: vec!["ghost-global".into(), global.id.clone(), "ordinary-file".into()],
            ..Default::default()
        };
        save_session("ctx", &s).unwrap();

        let loaded = load_session("ctx", true).unwrap();
        assert_eq!(loaded.open_context_notes, vec![alive_id]);
        assert_eq!(loaded.open_global_notes, vec![global.id]);
    }

    #[test]
    fn clear_session_removes_file() {
        let (_dir, _guard) = setup();
        let session = Session {
            open_context_notes: vec!["note-1".to_string()],
            open_global_notes: vec![],
            ..Default::default()
        };
        save_session("steam", &session).unwrap();
        clear_session("steam").unwrap();
        let loaded = load_session("steam", true).unwrap();
        assert!(loaded.open_context_notes.is_empty());
    }

    #[test]
    fn updating_globals_preserves_cached_context_and_unknown_fields() {
        let (_dir, _guard) = setup();
        let path = session_path("editor");
        super::super::atomic_file::write(&path, br#"{"openContextNotes":["cached"],"openGlobalNotes":["old"],"future":true}"#).unwrap();
        update("editor", None, &["new".into()]).unwrap();
        let session = read_raw(&path).unwrap();
        assert_eq!(session.open_context_notes, vec!["cached"]);
        assert_eq!(session.open_global_notes, vec!["new"]);
        assert_eq!(session.extra["future"], true);
    }

    #[test]
    fn unchanged_snapshot_preserves_bytes_and_explicit_empty_clears_regional_notes() {
        let (_dir, _guard) = setup();
        let path = session_path("editor");
        let original = br#"{"future":{"version":3},"openContextNotes":["a"],"openGlobalNotes":["g"]}"#;
        super::super::atomic_file::write(&path, original).unwrap();
        let globals = ["g".to_owned()];
        update("editor", None, &globals).unwrap();
        update("editor", Some(vec!["a".into()]), &globals).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        update("editor", Some(vec![]), &globals).unwrap();
        let session = read_raw(&path).unwrap();
        assert!(session.open_context_notes.is_empty());
        assert_eq!(session.open_global_notes, globals);
        assert_eq!(session.extra["future"]["version"], 3);
    }

    #[test]
    fn permanent_close_removes_global_intent_in_every_context_but_keeps_other_notes() {
        let (_dir, _guard) = setup();
        for context in ["editor", "browser", "_global_only_"] {
            update(context, Some(vec!["local".into()]), &["closed".into(), "keep".into()]).unwrap();
        }
        forget_note(None, "closed").unwrap();
        forget_note(Some("editor"), "local").unwrap();
        for context in ["editor", "browser", "_global_only_"] {
            let session = read_raw(&session_path(context)).unwrap();
            assert_eq!(session.open_global_notes, vec!["keep"]);
            assert_eq!(session.open_context_notes.is_empty(), context == "editor");
        }
    }

    #[test]
    fn malformed_session_is_never_replaced_by_a_default_snapshot() {
        let (_dir, _guard) = setup();
        let path = session_path("editor");
        super::super::atomic_file::write(&path, b"{invalid").unwrap();
        assert!(update("editor", Some(vec![]), &[]).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{invalid");
    }
}
