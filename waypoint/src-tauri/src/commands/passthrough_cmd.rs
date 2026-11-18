use tauri::{AppHandle, Manager, Emitter};

pub fn target_state(states: &[bool]) -> bool {
    // empty → target on; all-on → target off; otherwise → target on
    states.is_empty() || !states.iter().all(|&s| s)
}

fn collect_note_labels(app: &AppHandle) -> Vec<String> {
    app.webview_windows()
        .into_iter()
        .filter(|(label, _)| label.strip_prefix("note-").is_some_and(|id|
            !app.state::<crate::state::AppState>().window_cache.lock().unwrap().is_hidden(id)))
        .map(|(label, _)| label)
        .collect()
}

#[tauri::command]
pub fn cmd_set_passthrough(app: AppHandle, note_label: String, on: bool) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&note_label) {
        win.set_ignore_cursor_events(on).map_err(|e| e.to_string())?;
        // 持久化：解析 note_id 與 contextId，寫回 settings.json
        if let Some(note_id) = note_label.strip_prefix("note-") {
            let saved = {
                let _access = crate::storage::context_access::read();
                let context = app.state::<crate::state::AppState>().open_notes_context.lock().unwrap().get(note_id).cloned();
                context.ok_or_else(|| crate::error::WaypointError::NoteNotFound(note_id.into())).and_then(|context|
                    crate::storage::notes::update_settings(context.as_deref(), note_id,
                        crate::storage::notes::NoteSettingsPatch { passthrough: Some(on), ..Default::default() }))
            };
            if let Err(error) = saved {
                let old = *app.state::<crate::state::AppState>().passthrough_state.lock().unwrap().get(&note_label).unwrap_or(&false);
                let _ = win.set_ignore_cursor_events(old);
                return Err(error.to_string());
            }
        }
    }
    {
        let state = app.state::<crate::state::AppState>();
        state.passthrough_state.lock().unwrap().insert(note_label.clone(), on);
    }
    let _ = app.emit("waypoint://passthrough-changed", (note_label, on));
    Ok(())
}

#[tauri::command]
pub fn cmd_toggle_passthrough_global(app: AppHandle) -> Result<(), String> {
    // Waypoint 已收起（list + 所有 note 都隱藏）時，穿透 hotkey 不該叫出視窗。
    // 舊行為：collapse 不清 passthrough_state，hidden notes 的 states 還是上次的 true，
    // target_state 算成 false → 走 going-off path → spawn thread show 最後編輯的 note，
    // 結果 user 連按穿透 hotkey 就「莫名其妙叫出 waypoint」。
    {
        let state = app.state::<crate::state::AppState>();
        if !state.active_mode.load(std::sync::atomic::Ordering::SeqCst) {
            crate::write_log_line("passthrough hotkey ignored: waypoint collapsed (active_mode=false)");
            return Ok(());
        }
    }
    let labels = collect_note_labels(&app);
    let states: Vec<bool> = {
        let state = app.state::<crate::state::AppState>();
        let map = state.passthrough_state.lock().unwrap();
        labels.iter().map(|l| *map.get(l).unwrap_or(&false)).collect()
    };
    let target = target_state(&states);
    let state = app.state::<crate::state::AppState>();
    state.global_passthrough.store(target, std::sync::atomic::Ordering::SeqCst);
    if target {
        // going on：snapshot 當下 list_open，Rust 端直接 hide list（不走
        // cmd_hide_window，避免 active_mode 被設 false 導致 foreground_watcher
        // 不再 emit context-changed，穿透中切視窗無法切 context）。
        let list_open = *state.list_window_open.lock().unwrap();
        state.pre_passthrough_list_open.store(list_open, std::sync::atomic::Ordering::SeqCst);
        if let Some(win) = app.get_webview_window("list") {
            let _ = win.hide();
        }
        *state.list_window_open.lock().unwrap() = false;
        crate::taskbar::refresh_taskbar_visibility(&app);
        let _ = app.emit("waypoint://passthrough-globally-on", ());
    } else {
        // going off：依 snapshot 還原 list（直接 Rust 端開回，不依賴前端）
        let should_show = state.pre_passthrough_list_open.load(std::sync::atomic::Ordering::SeqCst);
        if should_show {
            let _ = crate::hotkey::open_list_window(&app);
        }
        let _ = app.emit("waypoint://passthrough-globally-off", should_show);
    }
    for l in labels {
        cmd_set_passthrough(app.clone(), l, target)?;
    }
    // Restore cursor only after all native passthrough changes have completed.
    // Linux retains its KDE settling retries; other platforms focus once now.
    if !target {
        let active_ctx = state.active_context_id.lock().unwrap().clone();
        let key = active_ctx.unwrap_or_else(|| "_global_only_".to_string());
        let last_note = state.last_edited_per_context.lock().unwrap().get(&key).cloned();
        if let Some(note_id) = last_note {
            #[cfg(not(target_os = "linux"))]
            restore_note_focus(&app, &note_id);
            #[cfg(target_os = "linux")]
            {
                let app_clone = app.clone();
                std::thread::spawn(move || {
                    // Let the KDE list focus settle before returning to the note.
                    for delay_ms in [350u64, 700u64] {
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                        if !restore_note_focus(&app_clone, &note_id) { break; }
                    }
                });
            }
        }
    }
    Ok(())
}

fn should_restore_focus(active: bool, passthrough: bool, hidden: bool, visible: bool, note_context: Option<&str>, active_context: Option<&str>) -> bool {
    active && !passthrough && !hidden && visible && (note_context.is_none() || note_context == active_context)
}

fn restore_note_focus(app: &AppHandle, note_id: &str) -> bool {
    let label = format!("note-{note_id}");
    let Some(win) = app.get_webview_window(&label) else { return false; };
    let visible = win.is_visible().unwrap_or(false);
    let allowed = {
        let _access = crate::storage::context_access::read();
        let state = app.state::<crate::state::AppState>();
        let context = state.open_notes_context.lock().unwrap().get(note_id).cloned();
        let Some(context) = context else { return false; };
        let active_context = state.active_context_id.lock().unwrap().clone();
        let passthrough = state.global_passthrough.load(std::sync::atomic::Ordering::SeqCst)
            || state.passthrough_state.lock().unwrap().get(&label).copied().unwrap_or(false);
        let hidden = state.window_cache.lock().unwrap().is_hidden(note_id);
        should_restore_focus(state.active_mode.load(std::sync::atomic::Ordering::SeqCst), passthrough, hidden, visible, context.as_deref(), active_context.as_deref())
    };
    if !allowed { return false; }
    // Do not show hidden windows or send cursor requests for missing notes.
    crate::hotkey::raise_once(&win);
    if win.is_focused().unwrap_or(false) { let _ = app.emit("waypoint://focus-and-cursor-end", note_id); }
    true
}

#[tauri::command]
pub fn cmd_mark_note_edited(app: AppHandle, note_id: String) -> Result<(), String> {
    let _access = crate::storage::context_access::read();
    let state = app.state::<crate::state::AppState>();
    let context = state.open_notes_context.lock().unwrap().get(&note_id).cloned().ok_or("Note is not open")?;
    let key = context.unwrap_or_else(|| "_global_only_".to_string());
    state.last_edited_per_context.lock().unwrap().insert(key, note_id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{target_state, should_restore_focus};
    #[test] fn mixed_targets_on() { assert_eq!(target_state(&[true, false, true]), true); }
    #[test] fn all_on_targets_off() { assert_eq!(target_state(&[true, true, true]), false); }
    #[test] fn all_off_targets_on() { assert_eq!(target_state(&[false, false]), true); }
    #[test] fn empty_targets_on() { assert_eq!(target_state(&[]), true); }

    #[test]
    fn focus_restore_requires_a_visible_editable_note_in_the_current_context() {
        assert!(should_restore_focus(true, false, false, true, Some("a"), Some("a")));
        assert!(should_restore_focus(true, false, false, true, None, Some("a")));
        assert!(!should_restore_focus(true, false, false, true, Some("a"), Some("b")));
        assert!(!should_restore_focus(true, false, false, true, Some("a"), None));
        assert!(!should_restore_focus(false, false, false, true, None, None));
        assert!(!should_restore_focus(true, true, false, true, None, None));
        assert!(!should_restore_focus(true, false, true, true, None, None));
        assert!(!should_restore_focus(true, false, false, false, None, None));
    }

}
