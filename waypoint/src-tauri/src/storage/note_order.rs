//! 筆記顯示順序。
//!
//! 儲存位置：
//!   global：$HOME/waypoint/global/_order.json
//!   context：$HOME/waypoint/contexts/{ctx}/_order.json
//!
//! 格式：`["noteId1","noteId2",...]`
//! list_notes 會根據此順序排序；新 note 會附加在尾端。
use crate::error::WaypointError;
use crate::storage::paths::{context_dir, global_dir};
use std::path::PathBuf;

fn order_path(context_id: Option<&str>) -> PathBuf {
    match context_id {
        Some(ctx) => context_dir(ctx).join("_order.json"),
        None => global_dir().join("_order.json"),
    }
}

pub fn load(context_id: Option<&str>) -> Vec<String> {
    let _access = super::context_access::read();
    let p = order_path(context_id);
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default()
}

pub fn save(context_id: Option<&str>, order: &[String]) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let p = order_path(context_id);
    let lock = super::atomic_file::lock_for(&p);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    super::atomic_file::write(&p, &serde_json::to_vec(order)?)?;
    Ok(())
}

fn update(context_id: Option<&str>, change: impl FnOnce(&mut Vec<String>) -> bool) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let path = order_path(context_id);
    let lock = super::atomic_file::lock_for(&path);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let mut order: Vec<String> = match std::fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    if change(&mut order) { super::atomic_file::write(&path, &serde_json::to_vec(&order)?)?; }
    Ok(())
}

pub fn append(context_id: Option<&str>, id: &str) -> Result<(), WaypointError> {
    update(context_id, |order| {
        if order.iter().any(|entry| entry == id) { return false; }
        order.push(id.to_owned());
        true
    })
}

pub fn remove(context_id: Option<&str>, id: &str) -> Result<(), WaypointError> {
    update(context_id, |order| {
        let previous_len = order.len();
        order.retain(|entry| entry != id);
        order.len() != previous_len
    })
}

/// 將 order 應用到 note 列表：依 order 排序；order 外的 note 附加在尾端（穩定）。
pub fn apply_order<T, F>(order: &[String], mut notes: Vec<T>, id_of: F) -> Vec<T>
where
    F: Fn(&T) -> &str,
{
    if order.is_empty() {
        // A stable sort after reversing keeps the last note for duplicate IDs,
        // matching the replacement behavior of the custom-order map below.
        notes.reverse();
        notes.sort_by(|a, b| id_of(a).cmp(id_of(b)));
        notes.dedup_by(|a, b| id_of(a) == id_of(b));
        return notes;
    }
    let mut by_id: std::collections::HashMap<String, T> =
        notes.into_iter().map(|n| (id_of(&n).to_string(), n)).collect();
    let mut out: Vec<T> = Vec::with_capacity(by_id.len());
    for id in order {
        if let Some(n) = by_id.remove(id) {
            out.push(n);
        }
    }
    // 將剩下未在 order 的 note 加回（依 id 穩定排序，避免檔案系統順序不定）
    let mut rest: Vec<(String, T)> = by_id.into_iter().collect();
    rest.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, n) in rest {
        out.push(n);
    }
    out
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
    fn load_empty_when_no_file() {
        let (_d, _g) = setup();
        assert!(load(None).is_empty());
        assert!(load(Some("steam")).is_empty());
    }

    #[test]
    fn save_and_load_roundtrip() {
        let (_d, _g) = setup();
        save(Some("steam"), &["b".into(), "a".into(), "c".into()]).unwrap();
        assert_eq!(load(Some("steam")), vec!["b", "a", "c"]);
    }

    #[test]
    fn apply_order_sorts_and_appends_unknown() {
        let notes = vec!["a", "b", "c", "d"];
        let out = apply_order(&["c".into(), "a".into()], notes, |s| s);
        assert_eq!(out, vec!["c", "a", "b", "d"]);
    }

    #[test]
    fn default_order_sorts_ids_and_keeps_the_last_value_for_duplicates() {
        let notes = vec![("z", 1), ("a", 2), ("z", 3), ("b", 4)];
        assert_eq!(apply_order(&[], notes, |note| note.0), vec![("a", 2), ("b", 4), ("z", 3)]);
    }

    #[test]
    fn apply_order_ignores_unknown_ids() {
        let notes = vec!["a", "b"];
        let out = apply_order(&["x".into(), "a".into(), "y".into()], notes, |s| s);
        assert_eq!(out, vec!["a", "b"]);
    }

    #[test]
    fn unchanged_membership_preserves_bytes_and_remove_cleans_legacy_duplicates() {
        let (_dir, _guard) = setup();
        let path = order_path(None);
        let original = br#"[ "a", "b", "a" ]"#;
        super::super::atomic_file::write(&path, original).unwrap();
        append(None, "a").unwrap();
        remove(None, "missing").unwrap();
        assert_eq!(std::fs::read(path).unwrap(), original);
        remove(None, "a").unwrap();
        assert_eq!(load(None), vec!["b"]);
    }

    #[test]
    fn concurrent_appends_do_not_lose_ids_and_remove_preserves_other_entries() {
        let (_dir, _guard) = setup();
        std::thread::scope(|scope| {
            for writer in 0..3 {
                scope.spawn(move || {
                    for i in 0..10 { append(None, &format!("{writer}-{i}")).unwrap(); }
                });
            }
        });
        assert_eq!(load(None).len(), 30);
        append(None, "0-0").unwrap();
        assert_eq!(load(None).len(), 30);
        remove(None, "0-0").unwrap();
        assert_eq!(load(None).len(), 29);
    }
}
