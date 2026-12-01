use crate::error::WaypointError;
use crate::storage::paths::{context_dir, global_dir, note_dir};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex, OnceLock, Weak};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct NoteSettings {
    #[serde(default = "default_font_size")]
    pub font_size: u32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    /// R4 已移除筆記專屬快捷鍵；保留欄位僅為向後相容（讀取舊 settings.json 不報錯）。
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default)]
    pub window_bounds: Option<WindowBounds>,
    #[serde(default)]
    pub passthrough: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSettingsPatch {
    pub font_size: Option<u32>,
    pub opacity: Option<f32>,
    pub window_bounds: Option<WindowBounds>,
    pub passthrough: Option<bool>,
}

fn note_lock(dir: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap();
    // Keep only live transactions/waiters; closed notes do not accumulate locks.
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(dir).and_then(Weak::upgrade) { return lock; }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(dir.to_path_buf(), Arc::downgrade(&lock));
    lock
}

fn read_settings_file(dir: &Path, note_id: &str) -> Result<NoteSettings, WaypointError> {
    match std::fs::read_to_string(dir.join("settings.json")) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(_) if !dir.is_dir() => Err(WaypointError::NoteNotFound(note_id.into())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(NoteSettings::default()),
        Err(error) => Err(error.into()),
    }
}

/// Serialize the read/merge/write transaction, without loading the note body.
pub fn update_settings(context_id: Option<&str>, note_id: &str, patch: NoteSettingsPatch) -> Result<NoteSettings, WaypointError> {
    let _access = super::context_access::read();
    if patch.font_size == Some(0)
        || patch.opacity.is_some_and(|value| !value.is_finite() || !(0.0..=1.0).contains(&value))
        || patch.window_bounds.as_ref().is_some_and(|bounds| bounds.width == 0 || bounds.height == 0) {
        return Err(WaypointError::InvalidSettings("Invalid font size, opacity or window dimensions".into()));
    }
    let dir = note_dir(context_id, note_id);
    let lock = note_lock(&dir);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let mut settings = read_settings_file(&dir, note_id)?;
    let changed = patch.font_size.is_some_and(|v| v != settings.font_size)
        || patch.opacity.is_some_and(|v| v != settings.opacity)
        || patch.window_bounds.as_ref().is_some_and(|v| Some(v) != settings.window_bounds.as_ref())
        || patch.passthrough.is_some_and(|v| v != settings.passthrough);
    if let Some(value) = patch.font_size { settings.font_size = value; }
    if let Some(value) = patch.opacity { settings.opacity = value; }
    if let Some(value) = patch.window_bounds { settings.window_bounds = Some(value); }
    if let Some(value) = patch.passthrough { settings.passthrough = value; }
    if changed { write_settings_file(&dir, &settings)?; }
    Ok(settings)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

fn default_font_size() -> u32 { 14 }
fn default_opacity() -> f32 { 1.0 }

impl Default for NoteSettings {
    fn default() -> Self {
        NoteSettings {
            font_size: default_font_size(),
            opacity: default_opacity(),
            hotkey: None,
            window_bounds: None,
            passthrough: false,
            extra: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub context_id: Option<String>,
    pub title: String,
    pub content: String,
    pub settings: NoteSettings,
}

/// Lists do not need editor bodies or display settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    pub context_id: Option<String>,
    pub title: String,
}

fn read_title(mut reader: impl BufRead) -> std::io::Result<String> {
    let mut line = String::new();
    loop {
        // Older notes can have many lines before their title. Skip complete
        // lines together, leaving a possible heading or partial line for read_line.
        let buffer = reader.fill_buf()?;
        let before_hash = memchr::memchr(b'#', buffer).unwrap_or(buffer.len());
        if let Some(end) = memchr::memrchr(b'\n', &buffer[..before_hash]) {
            std::str::from_utf8(&buffer[..=end])
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
            reader.consume(end + 1);
            continue;
        }
        line.clear();
        if reader.read_line(&mut line)? == 0 { return Ok("Untitled".into()); }
        // Match str::lines used by full note reads, including CRLF and final lines.
        let text = line.strip_suffix('\n').map(|s| s.strip_suffix('\r').unwrap_or(s)).unwrap_or(&line);
        if text.starts_with("# ") { return Ok(text.trim_start_matches("# ").to_string()); }
    }
}

fn listed_note_id(entry: &std::fs::DirEntry) -> Option<String> {
    let id = entry.file_name().into_string().ok()?;
    if id.starts_with(".waypoint-") { return None; }
    // The directory listing normally supplies the type. Follow links as before.
    let is_dir = match entry.file_type() {
        Ok(kind) if !kind.is_symlink() => kind.is_dir(),
        _ => entry.path().is_dir(),
    };
    is_dir.then_some(id)
}

pub fn list_note_summaries(context_id: Option<&str>) -> Result<Vec<NoteSummary>, WaypointError> {
    let _access = super::context_access::read();
    let dir = match context_id { Some(ctx) => context_dir(ctx), None => global_dir() };
    if !dir.exists() { return Ok(vec![]); }
    let mut summaries = vec![];
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(id) = listed_note_id(&entry) else { continue };
        let title = std::fs::File::open(entry.path().join("content.md")).and_then(|file| read_title(BufReader::new(file)));
        if let Ok(title) = title {
            summaries.push(NoteSummary { id, context_id: context_id.map(str::to_owned), title });
        }
    }
    let order = crate::storage::note_order::load(context_id);
    Ok(crate::storage::note_order::apply_order(&order, summaries, |note| note.id.as_str()))
}

pub fn note_exists(context_id: Option<&str>, note_id: &str) -> bool {
    let _access = super::context_access::read();
    note_dir(context_id, note_id).is_dir()
}

pub fn create_note(context_id: Option<&str>, title: &str) -> Result<Note, WaypointError> {
    let _access = super::context_access::read();
    let id = Uuid::new_v4().to_string();
    let note = Note {
        id: id.clone(),
        context_id: context_id.map(|s| s.to_string()),
        title: title.to_string(),
        content: if title.trim().is_empty() { String::new() } else { format!("# {}\n", title.trim()) },
        settings: NoteSettings::default(),
    };
    let dir = note_dir(context_id, &id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("content.md"), &note.content)?;
    let settings_json = serde_json::to_string_pretty(&note.settings)?;
    std::fs::write(dir.join("settings.json"), settings_json)?;
    Ok(note)
}

pub fn read_note(context_id: Option<&str>, note_id: &str) -> Result<Note, WaypointError> {
    let _access = super::context_access::read();
    let dir = note_dir(context_id, note_id);
    if !dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    read_note_from_dir(&dir, context_id, note_id)
}

fn read_note_from_dir(dir: &Path, context_id: Option<&str>, note_id: &str) -> Result<Note, WaypointError> {
    let content = std::fs::read_to_string(dir.join("content.md"))?;
    let settings = read_settings_file(dir, note_id)?;
    let title = title_from_content(&content);
    Ok(Note {
        id: note_id.to_string(),
        context_id: context_id.map(|s| s.to_string()),
        title,
        content,
        settings,
    })
}

/// Native window creation needs bounds, without a second read of the Markdown body.
pub fn read_settings(context_id: Option<&str>, note_id: &str) -> Result<NoteSettings, WaypointError> {
    let _access = super::context_access::read();
    let dir = note_dir(context_id, note_id);
    read_settings_file(&dir, note_id)
}

pub fn save_content(context_id: Option<&str>, note_id: &str, content: &str) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let dir = note_dir(context_id, note_id);
    let lock = note_lock(&dir);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if !dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    crate::storage::atomic_file::write(&dir.join("content.md"), content.as_bytes())?;
    Ok(())
}

fn title_from_content(content: &str) -> String {
    content.lines().find(|line| line.starts_with("# "))
        .map(|line| line.trim_start_matches("# ").to_string()).unwrap_or_else(|| "Untitled".into())
}

pub fn validate_title(title: &str) -> Result<(), WaypointError> {
    if title.contains('\n') || title.contains('\r') {
        return Err(WaypointError::InvalidSettings("Title must be a single line".into()));
    }
    Ok(())
}

#[cfg(test)]
fn save_settings(context_id: Option<&str>, note_id: &str, settings: &NoteSettings) -> Result<(), WaypointError> {
    let dir = note_dir(context_id, note_id);
    let lock = note_lock(&dir);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if !dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    write_settings_file(&dir, settings)
}

fn write_settings_file(dir: &Path, settings: &NoteSettings) -> Result<(), WaypointError> {
    let json = serde_json::to_string_pretty(settings)?;
    let final_path = dir.join("settings.json");
    let tmp_path = dir.join("settings.json.tmp");
    std::fs::write(&tmp_path, json)?;
    std::fs::rename(&tmp_path, &final_path)?;
    Ok(())
}

pub fn delete_note(context_id: Option<&str>, note_id: &str) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    let dir = note_dir(context_id, note_id);
    let lock = note_lock(&dir);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if !dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

pub fn list_notes(context_id: Option<&str>) -> Result<Vec<Note>, WaypointError> {
    let _access = super::context_access::read();
    let dir = match context_id {
        Some(ctx) => context_dir(ctx),
        None => global_dir(),
    };
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut notes = vec![];
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let Some(note_id) = listed_note_id(&entry) else { continue };
        if let Ok(note) = read_note_from_dir(&entry.path(), context_id, &note_id) {
            notes.push(note);
        }
    }
    // 套用使用者自訂順序（拖曳排序）；新 note 附加尾端。
    let order = crate::storage::note_order::load(context_id);
    let ordered = crate::storage::note_order::apply_order(&order, notes, |n| n.id.as_str());
    Ok(ordered)
}

/// 重新命名：將 content 首行的 "# title" 換成新的標題（無則插入）。
pub fn rename_note(context_id: Option<&str>, note_id: &str, new_title: &str) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    validate_title(new_title)?;
    let dir = note_dir(context_id, note_id);
    let lock = note_lock(&dir);
    let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if !dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    let content = std::fs::read_to_string(dir.join("content.md"))?;
    let rest = if let Some(nl) = content.find('\n') {
        let first = &content[..nl];
        if first.starts_with("# ") {
            content[nl + 1..].to_string()
        } else {
            content.clone()
        }
    } else if content.starts_with("# ") {
        String::new()
    } else {
        content.clone()
    };
    let merged = if new_title.trim().is_empty() {
        rest
    } else {
        format!("# {}\n{}", new_title.trim(), rest)
    };
    if merged != content { crate::storage::atomic_file::write(&dir.join("content.md"), merged.as_bytes())?; }
    Ok(())
}

/// 複製筆記到指定 context（含 global）。產生新 UUID；content / settings 一起複製。
/// 會把新 id 附加到目標 context 的 order 尾端。
pub fn duplicate_note(src_context_id: Option<&str>, src_note_id: &str, dst_context_id: Option<&str>) -> Result<Note, WaypointError> {
    let _access = super::context_access::read();
    let src_dir = note_dir(src_context_id, src_note_id);
    let mut source = {
        let lock = note_lock(&src_dir);
        let _guard = lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
        read_note(src_context_id, src_note_id)?
    };
    let new_id = Uuid::new_v4().to_string();
    let dst_dir = note_dir(dst_context_id, &new_id);
    source.settings.hotkey = None;
    let settings = serde_json::to_vec_pretty(&source.settings)?;
    let parent = dst_dir.parent().unwrap();
    std::fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".waypoint-duplicate-{new_id}.tmp"));
    std::fs::create_dir(&staging)?;
    let result = (|| -> Result<(), WaypointError> {
        crate::storage::atomic_file::write(&staging.join("content.md"), source.content.as_bytes())?;
        crate::storage::atomic_file::write(&staging.join("settings.json"), &settings)?;
        std::fs::rename(&staging, &dst_dir)?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_dir_all(&staging); // Exclusive create above establishes ownership.
        return Err(error);
    }
    // 附加到目標 order 尾端
    let _ = crate::storage::note_order::append(dst_context_id, &new_id);
    source.id = new_id;
    source.context_id = dst_context_id.map(str::to_owned);
    Ok(source)
}

/// 把筆記搬到另一個 context（保留 UUID）。會同步更新 order：從來源移除，加到目標尾端。
pub fn move_note(src_context_id: Option<&str>, note_id: &str, dst_context_id: Option<&str>) -> Result<(), WaypointError> {
    let _access = super::context_access::read();
    if src_context_id == dst_context_id {
        return Ok(()); // noop
    }
    let src_dir = note_dir(src_context_id, note_id);
    let dst_dir = note_dir(dst_context_id, note_id);
    if src_dir == dst_dir { return Ok(()); }
    let (first, second) = if src_dir < dst_dir { (&src_dir, &dst_dir) } else { (&dst_dir, &src_dir) };
    let first_lock = note_lock(first);
    let second_lock = note_lock(second);
    let _first_guard = first_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    let _second_guard = second_lock.lock().map_err(|error| WaypointError::Io(error.to_string()))?;
    if !src_dir.exists() {
        return Err(WaypointError::NoteNotFound(note_id.to_string()));
    }
    if dst_dir.exists() { return Err(WaypointError::Io("Destination note already exists".into())); }
    if let Some(parent) = dst_dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // 先嘗試 rename（同 fs 情況下最快）。跨 fs 失敗時退回 copy + remove。
    if let Err(error) = std::fs::rename(&src_dir, &dst_dir) {
        if error.kind() != std::io::ErrorKind::CrossesDevices { return Err(error.into()); }
        copy_publish_move(&src_dir, &dst_dir)?;
    }
    // 更新 order
    let _ = crate::storage::note_order::remove(src_context_id, note_id);
    let _ = crate::storage::note_order::append(dst_context_id, note_id);
    Ok(())
}

fn copy_publish_move(src: &Path, dst: &Path) -> std::io::Result<()> {
    let staging = dst.parent().unwrap().join(format!(".waypoint-move-{}.tmp", Uuid::new_v4()));
    std::fs::create_dir(&staging)?;
    let retired = src.with_file_name(format!(".waypoint-move-{}.tmp", Uuid::new_v4()));
    let result = (|| {
        copy_dir_recursive(src, &staging)?;
        std::fs::rename(src, &retired)?;
        if let Err(error) = std::fs::rename(&staging, dst) {
            std::fs::rename(&retired, src).map_err(|rollback| std::io::Error::other(
                format!("Move failed ({error}); source retained at {} ({rollback})", retired.display())
            ))?;
            return Err(error);
        }
        Ok(())
    })();
    if let Err(error) = result { let _ = std::fs::remove_dir_all(&staging); return Err(error); }
    if let Err(error) = std::fs::remove_dir_all(&retired) {
        crate::write_log_line(&format!("Moved note cleanup failed at {}: {error}", retired.display()));
    }
    Ok(())
}

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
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
    fn create_and_read_global_note() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Test Note").unwrap();
        assert!(!note.id.is_empty());
        assert_eq!(note.context_id, None);
        let loaded = read_note(None, &note.id).unwrap();
        assert_eq!(loaded.id, note.id);
        assert_eq!(loaded.title, "Test Note");
        assert_eq!(loaded.content, "# Test Note\n");
    }

    #[test]
    fn create_and_read_context_note() {
        let (_dir, _guard) = setup();
        let note = create_note(Some("steam"), "Steam Note").unwrap();
        assert_eq!(note.context_id, Some("steam".to_string()));
        let loaded = read_note(Some("steam"), &note.id).unwrap();
        assert_eq!(loaded.context_id, Some("steam".to_string()));
    }

    #[test]
    fn save_and_read_content() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Note").unwrap();
        save_content(None, &note.id, "# Hello\nworld").unwrap();
        let loaded = read_note(None, &note.id).unwrap();
        assert_eq!(loaded.content, "# Hello\nworld");
        assert_eq!(loaded.title, "Hello");
    }

    #[test]
    fn delete_note_removes_dir() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "To Delete").unwrap();
        delete_note(None, &note.id).unwrap();
        assert!(read_note(None, &note.id).is_err());
    }

    #[test]
    fn list_notes_returns_all_in_context() {
        let (_dir, _guard) = setup();
        create_note(Some("steam"), "Note 1").unwrap();
        create_note(Some("steam"), "Note 2").unwrap();
        let notes = list_notes(Some("steam")).unwrap();
        assert_eq!(notes.len(), 2);
    }

    #[test]
    fn streamed_titles_match_full_reads_for_legacy_and_current_markdown() {
        for content in ["", "plain body", "# Title\nbody", "before\r\n# 標題\r\nbody", "## nested\n# First\n# Second", "# # Repeated", "# Title\r", "# \n", "# Last"] {
            assert_eq!(read_title(std::io::Cursor::new(content.as_bytes())).unwrap(), title_from_content(content), "{content:?}");
        }
    }

    #[test]
    fn summary_title_reader_stops_before_large_body() {
        let content = format!("# Small title\n{}", "body\n".repeat(200_000));
        let mut reader = BufReader::new(std::io::Cursor::new(content.as_bytes()));
        assert_eq!(read_title(&mut reader).unwrap(), "Small title");
        assert!(reader.get_ref().position() <= 8192, "should only read the initial buffer");
    }

    #[test]
    fn buffered_title_search_handles_split_headings_and_invalid_utf8() {
        for capacity in 1..24 {
            let read = |bytes: &[u8]| read_title(BufReader::with_capacity(capacity, bytes));
            assert_eq!(read("第一行\r\nbody # inline\n## nested\n# 標題\r\n".as_bytes()).unwrap(), "標題");
            assert_eq!(read(b"body\n\xff\n# title").unwrap_err().kind(), std::io::ErrorKind::InvalidData);
            assert_eq!(read(b"body\n# title\n\xff").unwrap(), "title");
        }
    }

    #[test]
    fn absent_settings_use_defaults_only_in_an_existing_note_directory() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Legacy").unwrap();
        let path = note_dir(None, &note.id).join("settings.json");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read_settings(None, &note.id).unwrap(), NoteSettings::default());
        update_settings(None, &note.id, NoteSettingsPatch::default()).unwrap();
        assert!(!path.exists());
        update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(24), ..Default::default() }).unwrap();
        assert_eq!(read_settings(None, &note.id).unwrap().font_size, 24);
        std::fs::write(note_dir(None, "ordinary-file"), "").unwrap();
        for id in ["absent", "ordinary-file"] {
            assert!(matches!(read_settings(None, id), Err(WaypointError::NoteNotFound(missing)) if missing == id));
            assert!(matches!(update_settings(None, id, NoteSettingsPatch::default()), Err(WaypointError::NoteNotFound(missing)) if missing == id));
        }
    }

    #[test]
    fn native_settings_read_does_not_load_or_validate_the_body() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Bounds").unwrap();
        let expected = update_settings(None, &note.id, NoteSettingsPatch {
            window_bounds: Some(WindowBounds { x: 100, y: -40, width: 420, height: 600 }),
            ..Default::default()
        }).unwrap();
        std::fs::remove_file(note_dir(None, &note.id).join("content.md")).unwrap();
        assert_eq!(read_settings(None, &note.id).unwrap(), expected);
        assert!(read_note(None, &note.id).is_err());
        assert!(read_settings(None, "missing").is_err());
    }

    #[test]
    fn summaries_preserve_order_scope_and_title_without_loading_settings() {
        let (_dir, _guard) = setup();
        let first = create_note(Some("editor"), "First").unwrap();
        let second = create_note(Some("editor"), "第二篇").unwrap();
        create_note(None, "Global").unwrap();
        crate::storage::note_order::save(Some("editor"), &[second.id.clone(), first.id.clone()]).unwrap();
        std::fs::write(note_dir(Some("editor"), &first.id).join("settings.json"), "broken JSON").unwrap();
        let staging = context_dir("editor").join(".waypoint-duplicate-incomplete.tmp");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("content.md"), "# Incomplete").unwrap();
        let summaries = list_note_summaries(Some("editor")).unwrap();
        assert_eq!(summaries, vec![
            NoteSummary { id: second.id, context_id: Some("editor".into()), title: "第二篇".into() },
            NoteSummary { id: first.id.clone(), context_id: Some("editor".into()), title: "First".into() },
        ]);
        let json = serde_json::to_value(&summaries).unwrap();
        assert_eq!(json[0].as_object().unwrap().len(), 3);
        assert!(json[0].get("content").is_none());
        assert!(json[0].get("settings").is_none());
        assert!(read_note(Some("editor"), &first.id).is_err(), "editor read must still validate settings");
        assert!(list_note_summaries(Some("missing")).unwrap().is_empty());
    }

    #[test]
    fn summaries_skip_missing_or_unreadable_titles_without_hiding_valid_notes() {
        let (_dir, _guard) = setup();
        let valid = create_note(None, "Valid").unwrap();
        let invalid = create_note(None, "Invalid").unwrap();
        std::fs::write(note_dir(None, &invalid.id).join("content.md"), [0xff, 0xfe]).unwrap();
        let missing = create_note(None, "Missing").unwrap();
        std::fs::remove_file(note_dir(None, &missing.id).join("content.md")).unwrap();
        let summaries = list_note_summaries(None).unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].id, valid.id);
    }

    /// Reproduce with cargo test benchmark_note_lists -- --ignored --nocapture.
    /// Includes disk reads and JSON serialization; excludes fixture setup, uses warm medians.
    #[test]
    #[ignore = "Manual list performance benchmark with isolated temporary notes"]
    fn benchmark_note_lists() {
        let (_dir, _guard) = setup();
        let notes: Vec<_> = (0..160).map(|i| create_note(None, &format!("Benchmark {i}")).unwrap()).collect();
        for (name, size, heading_first) in [("small", 1024, true), ("large", 256 * 1024, true), ("legacy_late_heading", 256 * 1024, false)] {
            let body = "line of markdown body\n".repeat(size / 22);
            for note in &notes {
                let content = if heading_first { format!("# {}\n{body}", note.title) } else { format!("{body}\n# {}\n", note.title) };
                std::fs::write(note_dir(None, &note.id).join("content.md"), content).unwrap();
            }
            let mut full_times = vec![];
            let mut summary_times = vec![];
            let mut full_bytes = 0;
            let mut summary_bytes = 0;
            for sample in 0..6 {
                let start = std::time::Instant::now();
                full_bytes = serde_json::to_vec(&list_notes(None).unwrap()).unwrap().len();
                if sample > 0 { full_times.push(start.elapsed()); }
                let start = std::time::Instant::now();
                summary_bytes = serde_json::to_vec(&list_note_summaries(None).unwrap()).unwrap().len();
                if sample > 0 { summary_times.push(start.elapsed()); }
            }
            full_times.sort(); summary_times.sort();
            println!("{name}: notes={} full_ms={:.3} summary_ms={:.3} full_bytes={full_bytes} summary_bytes={summary_bytes}", notes.len(), full_times[2].as_secs_f64() * 1000.0, summary_times[2].as_secs_f64() * 1000.0);
        }
    }

    #[test]
    fn rename_note_replaces_title_heading() {
        let (_d, _g) = setup();
        let n = create_note(None, "X").unwrap();
        save_content(None, &n.id, "# Old\nbody").unwrap();
        rename_note(None, &n.id, "New Title").unwrap();
        let reloaded = read_note(None, &n.id).unwrap();
        assert_eq!(reloaded.title, "New Title");
        assert!(reloaded.content.contains("body"));
    }

    #[test]
    fn rename_note_inserts_heading_when_missing() {
        let (_d, _g) = setup();
        let n = create_note(None, "X").unwrap();
        save_content(None, &n.id, "plain body").unwrap();
        rename_note(None, &n.id, "T").unwrap();
        let reloaded = read_note(None, &n.id).unwrap();
        assert_eq!(reloaded.title, "T");
        assert!(reloaded.content.contains("plain body"));
    }

    #[test]
    fn duplicate_note_creates_new_uuid() {
        let (_d, _g) = setup();
        let n = create_note(None, "orig").unwrap();
        save_content(None, &n.id, "# A\nb").unwrap();
        let dup = duplicate_note(None, &n.id, None).unwrap();
        assert_ne!(dup.id, n.id);
        assert!(dup.content.contains("# A"));
        // dup 應該附加到 order 尾端
        let order = crate::storage::note_order::load(None);
        assert!(order.contains(&dup.id));
    }

    #[test]
    fn duplicate_note_to_different_context() {
        let (_d, _g) = setup();
        let n = create_note(None, "g").unwrap();
        let dup = duplicate_note(None, &n.id, Some("steam")).unwrap();
        assert_eq!(dup.context_id.as_deref(), Some("steam"));
        // 原 note 仍在 global
        assert!(read_note(None, &n.id).is_ok());
    }

    #[test]
    fn move_note_changes_context() {
        let (_d, _g) = setup();
        let n = create_note(None, "g").unwrap();
        move_note(None, &n.id, Some("steam")).unwrap();
        assert!(read_note(None, &n.id).is_err());
        assert!(read_note(Some("steam"), &n.id).is_ok());
    }

    #[test]
    fn save_settings_persists() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Note").unwrap();
        let mut settings = NoteSettings::default();
        settings.font_size = 18;
        settings.opacity = 0.8;
        save_settings(None, &note.id, &settings).unwrap();
        let loaded = read_note(None, &note.id).unwrap();
        assert_eq!(loaded.settings.font_size, 18);
        assert!((loaded.settings.opacity - 0.8).abs() < 0.001);
    }

    #[test]
    fn save_content_uses_atomic_write_no_partial_file() {
        let (_dir, _guard) = setup();
        let n = create_note(None, "atomic").unwrap();
        save_content(None, &n.id, "stage1").unwrap();
        save_content(None, &n.id, "stage2-much-longer-content-replacing-prior").unwrap();
        let final_content = std::fs::read_to_string(note_dir(None, &n.id).join("content.md")).unwrap();
        assert_eq!(final_content, "stage2-much-longer-content-replacing-prior");
        assert!(!note_dir(None, &n.id).join("content.md.tmp").exists());
    }

    #[test]
    fn note_settings_deserializes_without_passthrough_field() {
        let json = r#"{"fontSize":14,"opacity":1.0,"hotkey":null,"windowBounds":null}"#;
        let s: NoteSettings = serde_json::from_str(json).unwrap();
        assert_eq!(s.passthrough, false);
    }

    #[test]
    fn concurrent_field_updates_preserve_all_changes() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Concurrent").unwrap();
        let barrier = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for field in 0..4 {
                let barrier = &barrier;
                let id = &note.id;
                scope.spawn(move || {
                    barrier.wait();
                    for i in 0..30 {
                        let patch = match field {
                            0 => NoteSettingsPatch { font_size: Some(14 + i), ..Default::default() },
                            1 => NoteSettingsPatch { opacity: Some(i as f32 / 100.0), ..Default::default() },
                            2 => NoteSettingsPatch { passthrough: Some(i % 2 == 1), ..Default::default() },
                            _ => NoteSettingsPatch { window_bounds: Some(WindowBounds { x: i as i32, y: 10, width: 300, height: 200 }), ..Default::default() },
                        };
                        update_settings(None, id, patch).unwrap();
                    }
                });
            }
        });
        let settings = read_note(None, &note.id).unwrap().settings;
        assert_eq!(settings.font_size, 43);
        assert_eq!(settings.opacity, 0.29);
        assert!(settings.passthrough);
        assert_eq!(settings.window_bounds.unwrap().x, 29);
    }

    #[test]
    fn updates_preserve_legacy_and_unknown_settings_without_reading_body() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Note").unwrap();
        let dir = note_dir(None, &note.id);
        std::fs::write(dir.join("settings.json"), r#"{"fontSize":14,"hotkey":"Alt+N","future":{"enabled":true}}"#).unwrap();
        std::fs::remove_file(dir.join("content.md")).unwrap();
        let settings = update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(24), ..Default::default() }).unwrap();
        assert_eq!(settings.font_size, 24);
        assert_eq!(settings.hotkey.as_deref(), Some("Alt+N"));
        assert_eq!(settings.extra["future"]["enabled"], true);
        let loaded = read_settings_file(&dir, &note.id).unwrap();
        assert_eq!(loaded, settings);
    }

    #[test]
    fn invalid_settings_and_bad_files_are_not_overwritten() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Note").unwrap();
        let path = note_dir(None, &note.id).join("settings.json");
        let before = std::fs::read(&path).unwrap();
        for opacity in [f32::NAN, -0.1, 1.1] {
            assert!(update_settings(None, &note.id, NoteSettingsPatch { opacity: Some(opacity), ..Default::default() }).is_err());
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::write(&path, "{ invalid").unwrap();
        assert!(update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(22), ..Default::default() }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ invalid");
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(read_settings_file(path.parent().unwrap(), &note.id).is_err());
    }

    #[test]
    fn unchanged_updates_skip_writes_and_failed_writes_can_retry() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Note").unwrap();
        let dir = note_dir(None, &note.id);
        let blocked = dir.join("settings.json.tmp");
        std::fs::create_dir(&blocked).unwrap();
        assert!(update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(14), ..Default::default() }).is_ok());
        assert!(update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(20), ..Default::default() }).is_err());
        assert_eq!(read_note(None, &note.id).unwrap().settings.font_size, 14);
        std::fs::remove_dir(&blocked).unwrap();
        update_settings(None, &note.id, NoteSettingsPatch { font_size: Some(20), ..Default::default() }).unwrap();
        assert_eq!(read_note(None, &note.id).unwrap().settings.font_size, 20);
    }

    #[test]
    fn unreadable_body_never_becomes_empty_content_during_rename_or_copy() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        let path = note_dir(None, &note.id).join("content.md");
        let invalid = [0xff, 0xfe, 0x01];
        std::fs::write(&path, invalid).unwrap();
        assert!(rename_note(None, &note.id, "New").is_err());
        assert!(duplicate_note(None, &note.id, Some("copy-target")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), invalid);
        assert!(!context_dir("copy-target").exists());
    }

    #[test]
    fn copy_rejects_bad_settings_before_creating_destination() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        let path = note_dir(None, &note.id).join("settings.json");
        std::fs::write(&path, "{bad json").unwrap();
        assert!(duplicate_note(None, &note.id, Some("copy-target")).is_err());
        assert!(!context_dir("copy-target").exists());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{bad json");
    }

    #[test]
    fn readonly_body_is_preserved_on_save_and_rename_failure() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        let path = note_dir(None, &note.id).join("content.md");
        let before = std::fs::read(&path).unwrap();
        let original = std::fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone(); readonly.set_readonly(true);
        std::fs::set_permissions(&path, readonly).unwrap();
        assert!(save_content(None, &note.id, "replacement").is_err());
        assert!(rename_note(None, &note.id, "New").is_err());
        let copy = duplicate_note(None, &note.id, Some("copy-target")).unwrap();
        std::fs::set_permissions(&path, original).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert_eq!(copy.content.as_bytes(), before);
    }

    #[test]
    fn concurrent_rename_cannot_restore_an_older_body() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        std::thread::scope(|scope| {
            let id = &note.id;
            scope.spawn(move || {
                for revision in 0..20 {
                    save_content(None, id, &format!("# Editor title\n{}payload-{revision}", "body\n".repeat(200))).unwrap();
                }
            });
            scope.spawn(move || {
                for _ in 0..20 { rename_note(None, id, "Renamed").unwrap(); }
            });
        });
        assert!(read_note(None, &note.id).unwrap().content.ends_with("payload-19"));
        assert!(std::fs::read_dir(note_dir(None, &note.id)).unwrap().all(|entry|
            !entry.unwrap().file_name().to_string_lossy().starts_with(".waypoint-")));
    }

    #[test]
    fn staged_note_directories_are_not_published_in_lists() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        let staging = global_dir().join(".waypoint-duplicate-unpublished.tmp");
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(staging.join("content.md"), "# Not published").unwrap();
        std::fs::write(staging.join("settings.json"), "{}").unwrap();
        assert_eq!(list_notes(None).unwrap().iter().map(|note| note.id.as_str()).collect::<Vec<_>>(), vec![note.id.as_str()]);
    }

    #[test]
    fn moving_to_an_existing_note_never_overwrites_it() {
        let (_dir, _guard) = setup();
        let note = create_note(None, "Original").unwrap();
        let target = note_dir(Some("target"), &note.id);
        std::fs::create_dir_all(&target).unwrap();
        std::fs::write(target.join("content.md"), "# Destination").unwrap();
        assert!(move_note(None, &note.id, Some("target")).is_err());
        assert_eq!(read_note(None, &note.id).unwrap().title, "Original");
        assert_eq!(std::fs::read_to_string(target.join("content.md")).unwrap(), "# Destination");
    }

    #[test]
    fn copy_move_publishes_complete_directory_before_removing_source() {
        let dir = TempDir::new().unwrap();
        let source = dir.path().join("source");
        let destination = dir.path().join("destination");
        std::fs::create_dir_all(source.join("attachments")).unwrap();
        std::fs::write(source.join("content.md"), "# Body").unwrap();
        std::fs::write(source.join("attachments/file"), "attachment").unwrap();
        copy_publish_move(&source, &destination).unwrap();
        assert!(!source.exists());
        assert_eq!(std::fs::read_to_string(destination.join("content.md")).unwrap(), "# Body");
        assert_eq!(std::fs::read_to_string(destination.join("attachments/file")).unwrap(), "attachment");
    }

    #[test]
    fn copy_move_failure_keeps_source_and_does_not_publish_partial_destination() {
        let dir = TempDir::new().unwrap();
        let source = dir.path().join("not-a-directory");
        let destination = dir.path().join("destination");
        std::fs::write(&source, "keep").unwrap();
        assert!(copy_publish_move(&source, &destination).is_err());
        assert_eq!(std::fs::read_to_string(source).unwrap(), "keep");
        assert!(!destination.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_copy_publication_restores_the_intact_source() {
        let dir = TempDir::new().unwrap();
        let source = dir.path().join("source");
        let destination = dir.path().join("occupied");
        for (folder, body) in [(&source, "original"), (&destination, "existing")] {
            std::fs::create_dir(folder).unwrap();
            std::fs::write(folder.join("content.md"), body).unwrap();
        }
        assert!(copy_publish_move(&source, &destination).is_err());
        assert_eq!(std::fs::read_to_string(source.join("content.md")).unwrap(), "original");
        assert_eq!(std::fs::read_to_string(destination.join("content.md")).unwrap(), "existing");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
