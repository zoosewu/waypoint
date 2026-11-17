use crate::context::detector::FocusedWindowInfo;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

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
        }
    }
}

impl AppState {
    pub fn resolve_context(&self, context: Option<&str>) -> Option<String> {
        context.map(|id| self.renamed_contexts.lock().unwrap().get(id).cloned().unwrap_or_else(|| id.into()))
    }

    /// Called under context_access::write; no window/OS calls are made here.
    pub fn context_renamed(&self, old: &str, new: &str) {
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
