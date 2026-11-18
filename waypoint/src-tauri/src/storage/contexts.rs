use super::{app_config::{self, AppConfig}, atomic_file, paths};
use crate::{context::normalizer::resolve_alias, error::WaypointError};

pub fn validate_id(id: &str) -> Result<(), WaypointError> {
    let mut components = std::path::Path::new(id).components();
    let single_component = matches!(components.next(), Some(std::path::Component::Normal(_))) && components.next().is_none();
    if id.trim().is_empty() || id == "." || id == ".." || id == "_global_only_"
        || !single_component || id.eq_ignore_ascii_case("_global_only_")
        || id.to_ascii_lowercase().starts_with(".waypoint-")
        || (cfg!(windows) && (id.ends_with('.') || id.ends_with(' ')))
        || id.chars().any(|c| c == '/' || c == '\\' || c.is_control()) {
        return Err(WaypointError::InvalidSettings("Context 名稱必須是單一資料夾名稱。".into()));
    }
    Ok(())
}

fn validate_new_id(id: &str) -> Result<(), WaypointError> {
    validate_id(id)?;
    let stem = id.split('.').next().unwrap_or("").to_ascii_uppercase();
    if id != id.trim() || id.ends_with('.') || id.encode_utf16().count() > 255
        || id.chars().any(|c| "<>:\"|?*".contains(c))
        || ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"].contains(&stem.as_str()) {
        return Err(WaypointError::InvalidSettings("Context 名稱含不支援的字元或保留名稱。".into()));
    }
    Ok(())
}

pub fn validate_aliases(config: &AppConfig) -> Result<(), WaypointError> {
    for start in config.context_aliases.keys() {
        let mut visited = std::collections::HashSet::new();
        let mut current = start.as_str();
        while let Some(next) = config.context_aliases.get(current) {
            if !visited.insert(current) { return Err(WaypointError::InvalidSettings("Context 對應不可形成循環。".into())); }
            current = next;
        }
    }
    Ok(())
}

fn renamed_config(mut config: AppConfig, old: &str, new: &str) -> Result<AppConfig, WaypointError> {
    // A historical name pointing to this context can be reused when renaming back.
    if config.context_aliases.contains_key(new) && resolve_alias(new, &config.context_aliases) != old {
        return Err(WaypointError::InvalidSettings("新名稱已用於其他 context 對應。".into()));
    }
    if resolve_alias(old, &config.context_aliases) != old {
        return Err(WaypointError::InvalidSettings("Context 已有對應，請重新整理後再改名。".into()));
    }
    if config.contexts.contains_key(new) {
        return Err(WaypointError::InvalidSettings("新名稱已有 context 設定。".into()));
    }
    if let Some(settings) = config.contexts.remove(old) { config.contexts.insert(new.into(), settings); }
    for target in config.context_aliases.values_mut() { if target == old { *target = new.into(); } }
    config.context_aliases.remove(new);
    config.context_aliases.insert(old.into(), new.into());
    validate_aliases(&config)?;
    Ok(config)
}

fn patch_restart_snapshot(bytes: &[u8], old: &str, new: &str) -> Result<Vec<u8>, WaypointError> {
    let mut snapshot: serde_json::Value = serde_json::from_slice(bytes)?;
    let mut changed = false;
    let object = snapshot.as_object_mut().ok_or_else(|| WaypointError::InvalidSettings("重啟紀錄格式無效。".into()))?;
    if let Some(notes) = object.get_mut("openNotes") {
        let notes = notes.as_array_mut().ok_or_else(|| WaypointError::InvalidSettings("重啟筆記紀錄格式無效。".into()))?;
        for note in notes {
            if note.get("contextId").and_then(|value| value.as_str()) == Some(old) { note["contextId"] = new.into(); changed = true; }
        }
    }
    if changed { Ok(serde_json::to_vec_pretty(&snapshot)?) } else { Ok(bytes.to_vec()) }
}

/// Return the write guard so callers can update runtime references before releasing it.
/// Roll back ordinary I/O failures; directory + JSON changes are not a power-loss transaction.
#[cfg(test)]
pub fn rename(old: &str, new: &str) -> Result<(super::context_access::Access, AppConfig), WaypointError> {
    rename_checked(old, new, || Ok(()))
}

pub fn rename_checked(old: &str, new: &str, check: impl FnOnce() -> Result<(), WaypointError>) -> Result<(super::context_access::Access, AppConfig), WaypointError> {
    validate_id(old)?; validate_new_id(new)?;
    // Config updates may register native shortcuts: acquire their mutex before the
    // filesystem barrier, so a queued UI read cannot deadlock a shortcut callback.
    let config_path = paths::app_config_path();
    let config_lock = atomic_file::lock_for(&config_path);
    let _config_guard = config_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let access = super::context_access::write();
    check()?;
    let old_path = paths::context_dir(old);
    let new_path = paths::context_dir(new);
    if old == new { return Ok((access, app_config::load()?)); }
    if !old_path.is_dir() { return Err(WaypointError::ContextNotFound(old.into())); }
    if new_path.exists() { return Err(WaypointError::InvalidSettings("目標 context 已存在，未合併或覆寫。".into())); }
    if std::fs::symlink_metadata(&old_path)?.file_type().is_symlink() {
        return Err(WaypointError::InvalidSettings("無法重新命名符號連結 context。".into()));
    }
    let config = renamed_config(app_config::load()?, old, new)?;
    let config_bytes = serde_json::to_vec_pretty(&config)?;
    let snapshot_path = paths::data_dir().join("app_session.json");
    let snapshot_lock = atomic_file::lock_for(&snapshot_path);
    let _snapshot_guard = snapshot_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let before = match std::fs::read(&snapshot_path) {
        Ok(bytes) => Some(bytes), Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let after = before.as_deref().map(|bytes| patch_restart_snapshot(bytes, old, new)).transpose()?;
    std::fs::rename(&old_path, &new_path)?;
    let mut snapshot_written = false;
    let result = (|| -> Result<(), WaypointError> {
        if let Some(after) = after.as_ref().filter(|after| Some(after.as_slice()) != before.as_deref()) {
            atomic_file::write(&snapshot_path, after)?;
            snapshot_written = true;
        }
        atomic_file::write(&config_path, &config_bytes)?;
        Ok(())
    })();
    if let Err(error) = result {
        let snapshot_rollback = if snapshot_written { atomic_file::write(&snapshot_path, before.as_ref().unwrap()) } else { Ok(()) };
        let directory_rollback = std::fs::rename(&new_path, &old_path);
        if let Err(rollback) = snapshot_rollback.and(directory_rollback) {
            return Err(WaypointError::Io(format!("{error}；回復未完成：{rollback}。筆記仍保留於 {} 或 {}", old_path.display(), new_path.display())));
        }
        return Err(error);
    }
    app_config::invalidate_cache();
    Ok((access, config))
}

pub fn set_alias(from: &str, to: &str) -> Result<(super::context_access::Access, AppConfig), WaypointError> {
    validate_id(from)?; validate_id(to)?;
    app_config::update(|config| {
        let access = super::context_access::write();
        if from == to { config.context_aliases.remove(from); }
        else {
            config.context_aliases.insert(from.into(), to.into());
            validate_aliases(config)?;
        }
        Ok((access, config.clone()))
    })
}

fn deleted_config(mut config: AppConfig, id: &str) -> AppConfig {
    let before = config.context_aliases.clone();
    config.contexts.remove(id);
    // Remove every route passing through the deleted name, while preserving the
    // source directories and unrelated settings (including unknown fields).
    config.context_aliases.retain(|source, _| {
        let mut current = source.as_str();
        let mut visited = std::collections::HashSet::new();
        loop {
            if current == id { return false; }
            if !visited.insert(current) { return true; }
            match before.get(current) { Some(next) => current = next, None => return true }
        }
    });
    config
}

fn remove_restart_context(bytes: &[u8], id: &str) -> Result<Vec<u8>, WaypointError> {
    let mut snapshot: serde_json::Value = serde_json::from_slice(bytes)?;
    let object = snapshot.as_object_mut().ok_or_else(|| WaypointError::InvalidSettings("重啟紀錄格式無效。".into()))?;
    let mut changed = false;
    if let Some(notes) = object.get_mut("openNotes") {
        let notes = notes.as_array_mut().ok_or_else(|| WaypointError::InvalidSettings("重啟筆記紀錄格式無效。".into()))?;
        let before = notes.len();
        notes.retain(|note| note.get("contextId").and_then(|value| value.as_str()) != Some(id));
        changed = notes.len() != before;
    }
    if changed { Ok(serde_json::to_vec_pretty(&snapshot)?) } else { Ok(bytes.to_vec()) }
}

/// Remove the context from the live namespace before purging its files. Ordinary
/// metadata failures restore both the directory and restart snapshot. The caller
/// updates runtime references under the returned guard, then closes windows and
/// purges the staged directory without holding filesystem/config locks.
pub fn delete(id: &str) -> Result<(super::context_access::Access, AppConfig, Option<std::path::PathBuf>), WaypointError> {
    validate_id(id)?;
    let config_path = paths::app_config_path();
    let config_lock = atomic_file::lock_for(&config_path);
    let _config_guard = config_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let access = super::context_access::write();
    let source = paths::context_dir(id);
    let staged = match std::fs::symlink_metadata(&source) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => return Err(WaypointError::InvalidSettings("無法刪除符號連結或非資料夾 context。".into())),
        Ok(_) => Some(source.with_file_name(format!(".waypoint-delete-{}", uuid::Uuid::new_v4()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    #[cfg(windows)]
    if staged.is_some() {
        let mut exact_name = false;
        for entry in std::fs::read_dir(source.parent().unwrap())? {
            if entry?.file_name() == std::ffi::OsStr::new(id) { exact_name = true; break; }
        }
        if !exact_name { return Err(WaypointError::InvalidSettings("Context 名稱大小寫已變更，請重新整理後再刪除。".into())); }
    }
    let before_config = app_config::load()?;
    let config = deleted_config(before_config.clone(), id);
    let config_bytes = serde_json::to_vec_pretty(&config)?;
    let snapshot_path = paths::data_dir().join("app_session.json");
    let snapshot_lock = atomic_file::lock_for(&snapshot_path);
    let _snapshot_guard = snapshot_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let before = match std::fs::read(&snapshot_path) {
        Ok(bytes) => Some(bytes), Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let after = before.as_deref().map(|bytes| remove_restart_context(bytes, id)).transpose()?;
    if let Some(staged) = &staged { std::fs::rename(&source, staged)?; }
    let mut snapshot_written = false;
    let result = (|| -> Result<(), WaypointError> {
        if let Some(after) = after.as_ref().filter(|after| Some(after.as_slice()) != before.as_deref()) {
            atomic_file::write(&snapshot_path, after)?; snapshot_written = true;
        }
        if config != before_config { atomic_file::write(&config_path, &config_bytes)?; }
        Ok(())
    })();
    if let Err(error) = result {
        let snapshot_rollback = if snapshot_written { atomic_file::write(&snapshot_path, before.as_ref().unwrap()) } else { Ok(()) };
        let directory_rollback = if let Some(staged) = &staged { std::fs::rename(staged, &source) } else { Ok(()) };
        if let Err(rollback) = snapshot_rollback.and(directory_rollback) {
            return Err(WaypointError::Io(format!("{error}；刪除回復未完成：{rollback}。請保留 {} 與暫存資料夾中的筆記。", source.display())));
        }
        return Err(error);
    }
    if config != before_config { app_config::invalidate_cache(); }
    Ok((access, config, staged))
}

pub fn purge_deleted(path: &std::path::Path) -> std::io::Result<()> {
    let root = paths::data_dir().join("contexts");
    if path.parent() != Some(root.as_path()) || !path.file_name().is_some_and(|name| name.to_string_lossy().starts_with(".waypoint-delete-")) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid staged context path"));
    }
    if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "staged context is a symbolic link"));
    }
    std::fs::remove_dir_all(path)
}

/// Storage-only callers use this helper; runtime callers keep the same guard through metadata updates.
#[cfg(test)]
fn rename_isolated(old: &str, new: &str) -> Result<AppConfig, WaypointError> {
    let (_access, config) = rename(old, new)?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{notes, test_utils::HOME_LOCK};

    fn setup() -> (tempfile::TempDir, std::sync::MutexGuard<'static, ()>) {
        let lock = HOME_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", dir.path());
        (dir, lock)
    }

    #[test]
    fn deletion_stages_only_the_named_context_and_prunes_routes_and_restart_refs() {
        let (_dir, _lock) = setup();
        let removed = notes::create_note(Some("gone"), "Latest body").unwrap();
        let kept = notes::create_note(Some("keep"), "Keep").unwrap();
        let global = notes::create_note(None, "Global").unwrap();
        app_config::update(|config| {
            config.contexts.insert("gone".into(), app_config::ContextConfig { match_by: app_config::MatchBy::Process, extra: Default::default() });
            config.context_aliases.extend([("incoming".into(), "gone".into()), ("chain".into(), "incoming".into()), ("gone".into(), "keep".into()), ("other".into(), "keep".into())]);
            config.extra.insert("future".into(), true.into()); Ok(())
        }).unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        std::fs::write(&snapshot, br#"{"openNotes":[{"noteId":"deleted","contextId":"gone"},{"noteId":"kept","contextId":"keep","futureNote":7},{"noteId":"global","contextId":null}],"futureSnapshot":42}"#).unwrap();
        let (access, config, staged) = delete("gone").unwrap();
        assert!(!paths::context_dir("gone").exists());
        assert!(!config.contexts.contains_key("gone"));
        assert_eq!(config.context_aliases, std::collections::HashMap::from([("other".into(), "keep".into())]));
        assert_eq!(config.extra["future"], true);
        assert!(notes::note_exists(Some("keep"), &kept.id));
        assert!(notes::note_exists(None, &global.id));
        let staged = staged.unwrap();
        assert_eq!(std::fs::read_to_string(staged.join(&removed.id).join("content.md")).unwrap(), removed.content);
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(snapshot).unwrap()).unwrap();
        assert_eq!(value["openNotes"].as_array().unwrap().len(), 2);
        assert_eq!(value["openNotes"][0]["futureNote"], 7);
        assert_eq!(value["futureSnapshot"], 42);
        drop(access);
        assert!(purge_deleted(&paths::context_dir("keep")).is_err());
        purge_deleted(&staged).unwrap();
        assert!(!staged.exists());
    }

    #[test]
    fn deletion_rolls_back_directory_and_restart_bytes_if_config_commit_fails() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("gone"), "Do not lose").unwrap();
        app_config::update(|config| { config.context_aliases.insert("incoming".into(), "gone".into()); Ok(()) }).unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        let before = br#"{"openNotes":[{"noteId":"n","contextId":"gone"}],"future":true}"#;
        std::fs::write(&snapshot, before).unwrap();
        let path = paths::app_config_path();
        let config_before = std::fs::read(&path).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        let original = permissions.clone(); permissions.set_readonly(true); std::fs::set_permissions(&path, permissions).unwrap();
        let result = delete("gone");
        std::fs::set_permissions(&path, original).unwrap();
        assert!(result.is_err());
        assert_eq!(notes::read_note(Some("gone"), &note.id).unwrap().content, note.content);
        assert_eq!(std::fs::read(snapshot).unwrap(), before);
        assert_eq!(std::fs::read(path).unwrap(), config_before);
        assert!(!std::fs::read_dir(paths::data_dir().join("contexts")).unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with(".waypoint-delete-")));
    }

    #[test]
    fn deletion_rejects_bad_or_readonly_restart_data_before_losing_any_notes() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("gone"), "Still here").unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        std::fs::write(&snapshot, "broken JSON").unwrap();
        assert!(delete("gone").is_err());
        assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), "broken JSON");
        std::fs::write(&snapshot, br#"{"openNotes":[{"contextId":"gone"}]}"#).unwrap();
        let mut permissions = std::fs::metadata(&snapshot).unwrap().permissions();
        let original = permissions.clone(); permissions.set_readonly(true); std::fs::set_permissions(&snapshot, permissions).unwrap();
        let result = delete("gone"); std::fs::set_permissions(&snapshot, original).unwrap();
        assert!(result.is_err());
        assert!(notes::note_exists(Some("gone"), &note.id));
        for invalid in ["../gone", "_global_only_", ".waypoint-delete-test"] { assert!(delete(invalid).is_err()); }
        #[cfg(windows)]
        { assert!(delete("GONE").is_err()); assert!(notes::note_exists(Some("gone"), &note.id)); }
        let file = paths::context_dir("file"); std::fs::write(&file, "keep file").unwrap();
        assert!(delete("file").is_err());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "keep file");
    }

    #[test]
    fn rename_preserves_body_settings_session_order_aliases_and_restart_metadata() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("editor"), "Pending").unwrap();
        let old = paths::context_dir("editor");
        std::fs::write(old.join("session.json"), r#"{"openContextNotes":["keep"],"future":42}"#).unwrap();
        std::fs::write(old.join("_order.json"), r#"["keep","other"]"#).unwrap();
        app_config::update(|config| {
            config.contexts.insert("editor".into(), app_config::ContextConfig { match_by: app_config::MatchBy::Process, extra: serde_json::from_str(r#"{"futureContext":true}"#).unwrap() });
            config.context_aliases.insert("alternative".into(), "editor".into());
            config.extra.insert("futureApp".into(), 7.into()); Ok(())
        }).unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        std::fs::write(&snapshot, format!(r#"{{"openNotes":[{{"noteId":"{}","contextId":"editor","futureNote":true}},{{"noteId":"global","contextId":null}}],"listOpen":true,"futureSnapshot":42}}"#, note.id)).unwrap();
        let config = rename_isolated("editor", "筆記 & Work").unwrap();
        assert!(!old.exists());
        let new = paths::context_dir("筆記 & Work");
        assert_eq!(notes::read_note(Some("筆記 & Work"), &note.id).unwrap().content, note.content);
        assert_eq!(std::fs::read_to_string(new.join("session.json")).unwrap(), r#"{"openContextNotes":["keep"],"future":42}"#);
        assert_eq!(std::fs::read_to_string(new.join("_order.json")).unwrap(), r#"["keep","other"]"#);
        assert_eq!(config.context_aliases["editor"], "筆記 & Work");
        assert_eq!(config.context_aliases["alternative"], "筆記 & Work");
        assert_eq!(config.contexts["筆記 & Work"].extra["futureContext"], true);
        assert!(!config.contexts.contains_key("editor"));
        assert_eq!(config.extra["futureApp"], 7);
        let value: serde_json::Value = serde_json::from_slice(&std::fs::read(snapshot).unwrap()).unwrap();
        assert_eq!(value["openNotes"][0]["contextId"], "筆記 & Work");
        assert_eq!(value["openNotes"][0]["futureNote"], true);
        assert!(value["openNotes"][1]["contextId"].is_null());
        assert_eq!(value["futureSnapshot"], 42);
        let info = crate::context::detector::FocusedWindowInfo { process_name: "Editor.EXE".into(), window_title: "Editor".into(), pid: None };
        assert_eq!(crate::context::derive_context_id(&info, &config), "筆記 & Work");
    }

    #[test]
    fn unsafe_names_existing_targets_and_settings_collisions_do_not_move_notes() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("source"), "Safe").unwrap();
        if cfg!(windows) { assert!(validate_id("C:outside").is_err()); assert!(validate_id(".. ").is_err()); }
        for target in ["", "../outside", "a/b", "a\\b", "C:\\outside", "_global_only_", ".", "..", "NUL.txt", "bad:name", "trailing.", " leading", ".waypoint-temp"] {
            assert!(rename_isolated("source", target).is_err(), "{target}");
            assert!(notes::note_exists(Some("source"), &note.id));
        }
        std::fs::create_dir(paths::context_dir("target")).unwrap();
        assert!(rename_isolated("source", "target").is_err());
        app_config::update(|config| { config.contexts.insert("reserved".into(), app_config::ContextConfig { match_by: app_config::MatchBy::Title, extra: Default::default() }); Ok(()) }).unwrap();
        assert!(rename_isolated("source", "reserved").is_err());
        assert!(notes::note_exists(Some("source"), &note.id));
    }

    #[test]
    fn readonly_config_rolls_back_directory_and_restart_snapshot_without_losing_bytes() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("source"), "Keep body").unwrap();
        app_config::update(|config| { config.extra.insert("keep".into(), true.into()); Ok(()) }).unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        let before = br#"{"openNotes":[{"noteId":"n","contextId":"source"}],"unknown":true}"#;
        std::fs::write(&snapshot, before).unwrap();
        let config_path = paths::app_config_path();
        let config_before = std::fs::read(&config_path).unwrap();
        let original = std::fs::metadata(&config_path).unwrap().permissions();
        let mut readonly = original.clone(); readonly.set_readonly(true);
        std::fs::set_permissions(&config_path, readonly).unwrap();
        let result = rename_isolated("source", "target");
        std::fs::set_permissions(config_path.clone(), original).unwrap();
        assert!(result.is_err());
        assert!(notes::note_exists(Some("source"), &note.id));
        assert!(!paths::context_dir("target").exists());
        assert_eq!(std::fs::read(snapshot).unwrap(), before);
        assert_eq!(std::fs::read(config_path).unwrap(), config_before);
    }

    #[test]
    fn corrupt_or_readonly_restart_snapshot_never_leaves_a_partial_move() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("source"), "Body").unwrap();
        let snapshot = paths::data_dir().join("app_session.json");
        std::fs::write(&snapshot, "broken").unwrap();
        assert!(rename_isolated("source", "target").is_err());
        assert_eq!(std::fs::read_to_string(&snapshot).unwrap(), "broken");
        std::fs::write(&snapshot, r#"{"openNotes":[{"contextId":"source"}]}"#).unwrap();
        let original = std::fs::metadata(&snapshot).unwrap().permissions();
        let mut readonly = original.clone(); readonly.set_readonly(true);
        std::fs::set_permissions(&snapshot, readonly).unwrap();
        let result = rename_isolated("source", "target");
        std::fs::set_permissions(&snapshot, original).unwrap();
        assert!(result.is_err());
        assert!(notes::note_exists(Some("source"), &note.id));
        assert!(!paths::context_dir("target").exists());
        assert!(!paths::app_config_path().exists());
    }

    #[test]
    fn alias_chains_resolve_and_cycles_fail_without_changing_config_or_source_data() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("source"), "Retained").unwrap();
        notes::create_note(Some("target"), "Target").unwrap();
        drop(set_alias("source", "target").unwrap()); drop(set_alias("alternate", "source").unwrap());
        let before = std::fs::read(paths::app_config_path()).unwrap();
        assert!(set_alias("target", "alternate").is_err());
        assert_eq!(std::fs::read(paths::app_config_path()).unwrap(), before);
        assert_eq!(resolve_alias("alternate", &app_config::load().unwrap().context_aliases), "target");
        assert!(notes::note_exists(Some("source"), &note.id));
        drop(set_alias("source", "source").unwrap());
        assert_eq!(resolve_alias("alternate", &app_config::load().unwrap().context_aliases), "source");
    }

    #[test]
    fn concurrent_old_renderer_saves_follow_renames_and_can_rename_back() {
        let (_dir, _lock) = setup();
        let note = notes::create_note(Some("a"), "Initial").unwrap();
        let state = std::sync::Arc::new(crate::state::AppState::default());
        std::thread::scope(|scope| {
            let writer_state = state.clone(); let id = note.id.clone();
            scope.spawn(move || {
                for revision in 0..40 {
                    let _access = super::super::context_access::read();
                    let context = writer_state.resolve_context(Some("a")).unwrap();
                    notes::save_content(Some(&context), &id, &format!("# Latest\n{revision}")).unwrap();
                }
            });
            {
                let (_access, _) = rename("a", "b").unwrap(); state.context_renamed("a", "b");
            }
        });
        assert!(!paths::context_dir("a").exists());
        assert_eq!(notes::read_note(Some("b"), &note.id).unwrap().content, "# Latest\n39");
        { let (_access, _) = rename("b", "a").unwrap(); state.context_renamed("b", "a"); }
        assert_eq!(state.resolve_context(Some("a")).as_deref(), Some("a"));
        assert_eq!(state.resolve_context(Some("b")).as_deref(), Some("a"));
        assert_eq!(resolve_alias("b", &app_config::load().unwrap().context_aliases), "a");
    }
}
