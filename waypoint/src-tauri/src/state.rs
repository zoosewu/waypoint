use crate::context::detector::FocusedWindowInfo;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub struct ContextDeleteGuard { pending: Arc<Mutex<HashSet<String>>>, context: String }
impl Drop for ContextDeleteGuard {
    fn drop(&mut self) { self.pending.lock().unwrap().remove(&self.context); }
}

#[derive(Debug)]
pub struct AppState {
    pub active_context_id: Mutex<Option<String>>,
    pub active_window_info: Mutex<Option<FocusedWindowInfo>>,
    pub list_window_open: Mutex<bool>,
    pub passthrough_state: Mutex<HashMap<String, bool>>,
    pub passthrough_hotkey_registered: AtomicBool,
    /// 進入穿透模式前 list 是否開著，用以離開穿透時還原。
    pub pre_passthrough_list_open: AtomicBool,
    /// 開啟中的筆記視窗：noteId -> contextId（None=global）。close-requested 時用以 emit 正確 isGlobal。
    pub open_notes_context: Mutex<HashMap<String, Option<String>>>,
    /// 每個 context 最後編輯的筆記 id：context_id（None=global → "_global_only_"）→ note_id。
    /// 用途：穿透模式關閉時，自動把焦點 + 游標移到該 note 最後，方便 user 接著打字。
    pub last_edited_per_context: Mutex<HashMap<String, String>>,
    /// active_mode：使用者呼叫 Waypoint 後為 true，foreground_watcher 才會發
    /// active-context-changed event 給前端切換筆記區域。手動收起（hotkey
    /// CollapseAll / list ✕）後為 false，使用者切換 app 不再觸發筆記跳動。
    /// 啟動時預設 true（vc 用戶體感「剛開就應該開始追蹤」）。
    pub active_mode: AtomicBool,
    pub window_cache: Mutex<crate::window_cache::WindowCache>,
    pub global_passthrough: AtomicBool,
    /// Old renderer requests can arrive after a context directory has moved.
    pub renamed_contexts: Mutex<HashMap<String, String>>,
    pub context_revision: AtomicU64,
    /// Prevent late session/order IPC from recreating a deleted context.
    pub deleted_contexts: Mutex<HashSet<String>>,
    /// Keep close-event identity after removing intentionally deleted editors
    /// from the live registry. Native close retries can bypass saving these.
    pub deleted_notes: Mutex<HashMap<String, String>>,
    context_deletes: Arc<Mutex<HashSet<String>>>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            active_context_id: Mutex::new(None),
            active_window_info: Mutex::new(None),
            list_window_open: Mutex::new(false),
            passthrough_state: Mutex::new(HashMap::new()),
            passthrough_hotkey_registered: AtomicBool::new(true),
            pre_passthrough_list_open: AtomicBool::new(false),
            open_notes_context: Mutex::new(HashMap::new()),
            last_edited_per_context: Mutex::new(HashMap::new()),
            active_mode: AtomicBool::new(true),
            window_cache: Mutex::new(crate::window_cache::WindowCache::default()),
            global_passthrough: AtomicBool::new(false),
            renamed_contexts: Mutex::new(HashMap::new()),
            context_revision: AtomicU64::new(0),
            deleted_contexts: Mutex::new(HashSet::new()),
            deleted_notes: Mutex::new(HashMap::new()),
            context_deletes: Arc::default(),
        }
    }
}

impl AppState {
    pub fn begin_context_delete(&self, context: &str) -> Option<ContextDeleteGuard> {
        if !self.context_deletes.lock().unwrap().insert(context.into()) { return None; }
        Some(ContextDeleteGuard { pending: self.context_deletes.clone(), context: context.into() })
    }

    pub fn ensure_context_not_deleting(&self, context: Option<&str>) -> Result<(), crate::error::WaypointError> {
        if context.is_some_and(|context| self.context_deletes.lock().unwrap().contains(context)) {
            return Err(crate::error::WaypointError::InvalidSettings("Context 正在刪除，請稍後重試。".into()));
        }
        Ok(())
    }
    pub fn session_key(&self, context: &str) -> String {
        let context = self.resolve_context(Some(context)).unwrap();
        if self.deleted_contexts.lock().unwrap().contains(&context) { "_global_only_".into() } else { context }
    }

    pub fn context_created(&self, context: Option<&str>) {
        if let Some(context) = context { self.deleted_contexts.lock().unwrap().remove(context); }
    }

    /// Called under context_access::write, before any late session snapshots.
    pub fn context_deleted(&self, context: &str) -> Vec<String> {
        let mut redirects = self.renamed_contexts.lock().unwrap();
        let mut names: HashSet<String> = redirects.iter().filter(|(_, target)| target.as_str() == context).map(|(source, _)| source.clone()).collect();
        names.insert(context.into());
        redirects.retain(|source, target| !names.contains(source) && !names.contains(target));
        drop(redirects);
        self.deleted_contexts.lock().unwrap().extend(names.iter().cloned());
        self.last_edited_per_context.lock().unwrap().retain(|key, _| !names.contains(key));
        let mut notes = self.open_notes_context.lock().unwrap();
        let ids: Vec<_> = notes.iter().filter(|(_, ctx)| ctx.as_deref() == Some(context)).map(|(id, _)| id.clone()).collect();
        let mut deleted = self.deleted_notes.lock().unwrap();
        for id in &ids {
            notes.remove(id); deleted.insert(id.clone(), context.into());
            self.window_cache.lock().unwrap().closed(id);
        }
        self.context_revision.fetch_add(1, Ordering::SeqCst);
        ids
    }

    pub fn resolve_context(&self, context: Option<&str>) -> Option<String> {
        context.map(|id| self.renamed_contexts.lock().unwrap().get(id).cloned().unwrap_or_else(|| id.into()))
    }

    /// Called under context_access::write; no window/OS calls are made here.
    pub fn context_renamed(&self, old: &str, new: &str) {
        let mut deleted = self.deleted_contexts.lock().unwrap();
        deleted.remove(old); deleted.remove(new); drop(deleted);
        let mut redirects = self.renamed_contexts.lock().unwrap();
        for target in redirects.values_mut() { if target == old { *target = new.into(); } }
        redirects.remove(new);
        redirects.insert(old.into(), new.into());
        drop(redirects);
        for context in self.open_notes_context.lock().unwrap().values_mut() {
            if context.as_deref() == Some(old) { *context = Some(new.into()); }
        }
        self.window_cache.lock().unwrap().rename_context(old, new);
        let mut edited = self.last_edited_per_context.lock().unwrap();
        if let Some(id) = edited.remove(old) { edited.insert(new.into(), id); }
        let mut active = self.active_context_id.lock().unwrap();
        if active.as_deref() == Some(old) { *active = Some(new.into()); }
        self.context_revision.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_delete_admission_rejects_duplicates_and_releases_after_failure() {
        let state = AppState::default();
        let guard = state.begin_context_delete("a").unwrap();
        assert!(state.begin_context_delete("a").is_none());
        assert!(state.ensure_context_not_deleting(Some("a")).is_err());
        assert!(state.ensure_context_not_deleting(Some("b")).is_ok());
        assert!(state.ensure_context_not_deleting(None).is_ok());
        drop(guard);
        assert!(state.begin_context_delete("a").is_some());
        assert!(state.ensure_context_not_deleting(Some("a")).is_ok());
    }
    #[test]
    fn context_delete_retires_only_its_editors_and_routes_late_sessions_to_globals() {
        let state = AppState::default();
        state.open_notes_context.lock().unwrap().extend([("a".into(), Some("gone".into())), ("hidden".into(), Some("gone".into())), ("b".into(), Some("keep".into())), ("g".into(), None)]);
        state.window_cache.lock().unwrap().suspend("hidden".into(), "gone".into());
        state.renamed_contexts.lock().unwrap().insert("old".into(), "gone".into());
        state.last_edited_per_context.lock().unwrap().extend([("gone".into(), "a".into()), ("keep".into(), "b".into())]);
        let ids: HashSet<_> = state.context_deleted("gone").into_iter().collect();
        assert_eq!(ids, HashSet::from(["a".into(), "hidden".into()]));
        assert_eq!(state.open_notes_context.lock().unwrap().len(), 2);
        assert!(!state.window_cache.lock().unwrap().is_hidden("hidden"));
        assert_eq!(state.deleted_notes.lock().unwrap()["a"], "gone");
        assert!(!state.last_edited_per_context.lock().unwrap().contains_key("gone"));
        assert_eq!(state.session_key("old"), "_global_only_");
        assert_eq!(state.session_key("gone"), "_global_only_");
        assert_eq!(state.session_key("keep"), "keep");
        state.context_created(Some("gone"));
        assert_eq!(state.session_key("gone"), "gone");
        assert_eq!(state.session_key("old"), "_global_only_");
    }
    #[test]
    fn rename_remaps_live_and_hidden_metadata_without_removing_notes() {
        let state = AppState::default();
        state.open_notes_context.lock().unwrap().extend([("visible".into(), Some("a".into())), ("cached".into(), Some("a".into())), ("global".into(), None)]);
        state.window_cache.lock().unwrap().suspend("cached".into(), "a".into());
        state.last_edited_per_context.lock().unwrap().insert("a".into(), "visible".into());
        *state.active_context_id.lock().unwrap() = Some("a".into());
        state.context_renamed("a", "b"); state.context_renamed("b", "c");
        assert_eq!(state.resolve_context(Some("a")).as_deref(), Some("c"));
        assert_eq!(state.resolve_context(Some("b")).as_deref(), Some("c"));
        assert_eq!(state.open_notes_context.lock().unwrap()["visible"].as_deref(), Some("c"));
        assert!(state.open_notes_context.lock().unwrap()["global"].is_none());
        assert!(state.window_cache.lock().unwrap().is_hidden("cached"));
        assert_eq!(state.active_context_id.lock().unwrap().as_deref(), Some("c"));
        assert_eq!(state.last_edited_per_context.lock().unwrap()["c"], "visible");
    }
}
