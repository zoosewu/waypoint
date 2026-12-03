use crate::state::AppState;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder, WebviewUrl};
use tauri::utils::config::Color;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

// Count the running cycle as well as the presses queued behind it.
static HOTKEY_CYCLES: Mutex<u8> = Mutex::new(0);
const HOTKEY_PENDING_CAP: u8 = 8;

fn queue_hotkey(cycles: &Mutex<u8>, mut run: impl FnMut()) {
    {
        let mut count = cycles.lock().unwrap();
        if *count > 0 {
            *count = (*count + 1).min(1 + HOTKEY_PENDING_CAP);
            return;
        }
        *count = 1;
    }
    loop {
        run();
        let mut count = cycles.lock().unwrap();
        *count -= 1;
        if *count == 0 { return; }
    }
}

// An explicit release permits the next press immediately. If the release was
// lost, allow another press after a gap in the stream of repeat events.
fn starts_press(last: &mut Option<Instant>, event: ShortcutState, now: Instant) -> bool {
    match event {
        ShortcutState::Released => { *last = None; false }
        ShortcutState::Pressed => last.replace(now).is_none_or(|previous| now.saturating_duration_since(previous) >= Duration::from_millis(500)),
    }
}

#[derive(Debug, PartialEq)]
pub enum HotkeyAction {
    OpenAll,
    CollapseAll,
}

fn determine_action(list_open: bool, any_note_open: impl FnOnce() -> bool) -> HotkeyAction {
    // 純 toggle：任何 waypoint 視窗（list 或 note）可見就 collapse，全收起才 open。
    // 舊邏輯「list 已關但 note 開 → 只開 list」造成「note 開著按 hotkey 不收起反而多開列表」
    // （v0.2.7 user 回報），改為純 toggle 比較直覺。
    if list_open || any_note_open() {
        HotkeyAction::CollapseAll
    } else {
        HotkeyAction::OpenAll
    }
}

pub fn register_hotkey(app: &AppHandle, hotkey: &str) -> Result<(), Box<dyn std::error::Error>> {
    let last_press = Mutex::new(None);
    app.global_shortcut().on_shortcut(hotkey, move |app, _shortcut, event| {
        if !starts_press(&mut last_press.lock().unwrap(), event.state, Instant::now()) {
            return;
        }
        queue_hotkey(&HOTKEY_CYCLES, || run_hotkey_cycle(app));
    })?;
    Ok(())
}

fn run_hotkey_cycle(app: &AppHandle) {
        let state = app.state::<AppState>();
        let list_open = *state.list_window_open.lock().unwrap();
        // 注意：collapse 只 .hide() 不 close，hidden window 仍會留在 webview_windows 裡。
        // 必須以 is_visible() 判定，否則第二次按 hotkey 會持續判定 any_note=true → 一直 collapse，無法復原。
        let any_note_open = || app.webview_windows()
            .iter()
            .any(|(label, win)| label.starts_with("note-") && win.is_visible().unwrap_or(false));
        let action = determine_action(list_open, any_note_open);
        crate::write_log_line(&format!("hotkey fired: action={action:?} list_open={list_open}"));
        // 注意：active_context_id 由 foreground_watcher 持續維護，hotkey path 不再
        // 自行覆寫（v0.2.x 的舊邏輯會在「按 hotkey 時 waypoint 自家視窗剛好前景」
        // 場景下污染 state 變成 ctx="waypoint"，閃一下才被 watcher 修回）。
        match action {
            HotkeyAction::OpenAll => {
                // 使用者明確呼叫：開啟 list + 還原上次 session 中的 note。
                // 全部在 Rust 端同步完成，避免 frontend 的 loadContextAndSession async
                // 跟 handleCollapseAll async 在快速連按 hotkey 時 race，造成 list/note 不同步。
                state.active_mode.store(true, Ordering::SeqCst);
                let _ = open_list_window(app);
                restore_notes_from_session(app);
            }
            HotkeyAction::CollapseAll => {
                // 收起前先存 session，再 hide 所有視窗。同樣 Rust sync，不依賴 frontend。
                if let Err(error) = crate::session_capture::save_visible(app, None) {
                    crate::write_log_line(&format!("collapse cancelled: {error}"));
                    let _ = app.emit("waypoint://session-save-failed", error.to_string());
                    return;
                }
                collapse_all_waypoint_windows(app);
                // active_mode 由 collapse_all_waypoint_windows 內設 false
            }
        }
}

/// 讀取目前 context 的 session.json，依序還原區域與全域筆記。
/// 同樣放 Rust 端避免 frontend race（按下 hotkey 的瞬間，frontend 還沒處理完上次的請求就被
/// 下個請求蓋掉，會造成 list/note 不同步開關）。
fn restore_notes_from_session(app: &AppHandle) {
    let state = app.state::<AppState>();
    let active_ctx = state.active_context_id.lock().unwrap().clone();
    let session_key = state.session_key(active_ctx.as_deref().unwrap_or("_global_only_"));
    if let Ok(sess) = crate::storage::session::load_session(&session_key, true) {
        crate::write_log_line(&format!(
            "restore_notes_from_session: key={} ctx_n={} global_n={}",
            session_key, sess.open_context_notes.len(), sess.open_global_notes.len()
        ));
        let regional = active_ctx.as_deref().into_iter().flat_map(|ctx| {
            sess.open_context_notes.iter().map(move |id| (id.as_str(), Some(ctx)))
        });
        let globals = sess.open_global_notes.iter().map(|id| (id.as_str(), None));
        restore_note_windows(app, regional.chain(globals));
    }
}

pub fn register_passthrough_hotkey(app: &AppHandle, hotkey: &str) -> Result<(), Box<dyn std::error::Error>> {
    app.global_shortcut().on_shortcut(hotkey, move |app, _shortcut, event| {
        if event.state != ShortcutState::Pressed {
            return;
        }
        let _ = crate::commands::passthrough_cmd::cmd_toggle_passthrough_global(app.clone());
    })?;
    Ok(())
}

pub fn reregister_passthrough_hotkey(app: &AppHandle, old_hotkey: &str, new_hotkey: &str) -> Result<(), Box<dyn std::error::Error>> {
    if old_hotkey == new_hotkey { return Ok(()); }
    register_passthrough_hotkey(app, new_hotkey)?;
    let _ = app.global_shortcut().unregister(old_hotkey);
    Ok(())
}

/// A deliberate focus request. Avoid clearing topmost or scheduling later focus
/// on Windows/macOS: the user may already have returned to another application.
pub(crate) fn raise_once(win: &tauri::WebviewWindow) {
    let _ = win.unminimize();
    // Retain the Linux/KDE workaround, where changing the topmost state helps
    // focus-stealing prevention recognize the user's request.
    #[cfg(target_os = "linux")]
    let _ = win.set_always_on_top(false);
    let _ = win.set_always_on_top(true);
    let _ = win.set_focus();
}

fn force_raise(win: &tauri::WebviewWindow) {
    raise_once(win);
    #[cfg(target_os = "linux")]
    {
        let win_clone = win.clone();
        std::thread::spawn(move || {
            // Preserve the KDE focus-stealing grace-period workaround.
            for delay_ms in [120u64, 350u64, 700u64, 1500u64] {
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                if !win_clone.is_visible().unwrap_or(false) { break; }
                raise_once(&win_clone);
            }
        });
    }
}

pub fn open_list_window(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    // tray click、cmd_open_list、初始啟動都會走這裡 → 啟動 active_mode。
    state.active_mode.store(true, Ordering::SeqCst);
    if let Some(win) = app.get_webview_window("list") {
        win.unminimize().ok();
        win.show()?;
        force_raise(&win);
        *state.list_window_open.lock().unwrap() = true;
        // re-show 路徑也要 refresh_taskbar_visibility：collapse 時被設 skip_taskbar(true)，
        // re-show 沒重設 → Windows 工作列不顯示 waypoint icon（v0.2.20 user 回報）。
        crate::taskbar::refresh_taskbar_visibility(app);
        // 通知前端重新載入 context / session（再叫出時也會套用新 context）
        let _ = app.emit("waypoint://list-shown", ());
        return Ok(());
    }
    crate::write_log_line("open_list_window: building new list webview");
    let build_res = WebviewWindowBuilder::new(app, "list", WebviewUrl::App("/#view=list".into()))
        .title("Waypoint")
        .inner_size(220.0, 500.0)
        .min_inner_size(180.0, 300.0)
        .resizable(true)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .build();
    match &build_res {
        Ok(_) => crate::write_log_line("open_list_window: build OK"),
        Err(e) => crate::write_log_line(&format!("open_list_window: build FAILED: {e}")),
    }
    let _win = build_res?;
    *state.list_window_open.lock().unwrap() = true;
    crate::taskbar::refresh_taskbar_visibility(app);
    Ok(())
}

pub fn collapse_all_waypoint_windows(app: &AppHandle) {
    let state = app.state::<AppState>();
    // Invalidate passive restores before collecting/hiding windows.
    state.active_mode.store(false, Ordering::SeqCst);
    let mut windows = app.webview_windows();
    // hide 前先把 note 視窗目前的位置/尺寸寫進 settings.json。
    // 舊行為：CollapseAll 只 hide，不存 geometry → 第一次建立筆記後用 hotkey
    // 收起/呼出，restore 的位置變回 builder 預設（v0.2.33 Steam Deck 使用者
    // 回報「要按 X 才會記位置」）。close-requested 路徑已做這件事；hotkey
    // 收起路徑同步保持一致。
    windows.retain(|label, window| {
        if let Some(note_id) = label.strip_prefix("note-") {
            match window.is_visible() {
                Ok(false) => return false,
                Ok(true) => save_geometry_to_settings(window, note_id),
                // If visibility is unknown, still attempt to hide the window.
                Err(_) => {}
            }
            true
        } else {
            label == "list"
        }
    });
    for window in windows.values() {
        let _ = window.hide();
    }
    *state.list_window_open.lock().unwrap() = false;
    crate::taskbar::refresh_taskbar_visibility(app);
    let _ = app.emit("waypoint://collapsed", ());
}

pub fn restore_note_windows<'a>(app: &AppHandle, notes: impl Iterator<Item = (&'a str, Option<&'a str>)>) {
    let opened = restore_distinct_notes(notes, |id, context| {
        matches!(build_note_window(app, id, context, NotePresentation::Focused), Ok(true))
    });
    // Refresh all taskbar entries once, including when only part of the session survived.
    if opened { crate::taskbar::refresh_taskbar_visibility(app); }
}

fn restore_distinct_notes<'a>(
    notes: impl Iterator<Item = (&'a str, Option<&'a str>)>,
    mut open: impl FnMut(&'a str, Option<&'a str>) -> bool,
) -> bool {
    let mut opened = HashSet::new();
    for (id, context) in notes {
        // The native window label is based on the ID. A stale context must
        // not prevent a later entry for the same ID from opening successfully.
        if !opened.contains(id) && open(id, context) {
            opened.insert(id);
        }
    }
    !opened.is_empty()
}

// A passive restore can be skipped when its context or note is already gone.
#[derive(Clone, Copy, PartialEq)]
enum NotePresentation { Focused, Passive, Staged }

fn build_note_window(app: &AppHandle, note_id: &str, context_id: Option<&str>, presentation: NotePresentation) -> tauri::Result<bool> {
    let focus = presentation == NotePresentation::Focused;
    let label = format!("note-{}", note_id);
    // 記錄 noteId→contextId，給 on_window_event 在 close-requested 時用
    let context = {
        let _access = crate::storage::context_access::read();
        let state = app.state::<AppState>();
        let context = crate::commands::notes::resolve_context(app, context_id)
            .map_err(|error| tauri::Error::Io(std::io::Error::other(error.to_string())))?;
        if !focus && !can_restore_note(state.active_mode.load(Ordering::SeqCst), state.active_context_id.lock().unwrap().as_deref(), context.as_deref()) {
            return Ok(false);
        }
        if !crate::storage::notes::note_exists(context.as_deref(), note_id) {
            if !focus { return Ok(false); }
            return Err(tauri::Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "筆記已不存在，請重新整理列表。")));
        }
        if app.state::<crate::note_close::CloseRequests>().pending(note_id) {
            return Err(tauri::Error::Io(std::io::Error::other("筆記正在關閉或搬移，請稍後重試。")));
        }
        state.ensure_context_not_deleting(context.as_deref())
            .map_err(|error| tauri::Error::Io(std::io::Error::other(error.to_string())))?;
        state.open_notes_context.lock().unwrap().insert(note_id.to_string(), context.clone());
        context
    };
    let context_id = context.as_deref();
    if let Some(win) = app.get_webview_window(&label) {
        let state = app.state::<AppState>();
        if presentation == NotePresentation::Staged { return Ok(true); }
        if state.window_cache.lock().unwrap().is_hidden(note_id) {
            let target = state.global_passthrough.load(Ordering::SeqCst);
            let old = *state.passthrough_state.lock().unwrap().get(&label).unwrap_or(&false);
            if old != target {
                crate::commands::passthrough_cmd::cmd_set_passthrough(app.clone(), label.clone(), target)
                    .map_err(|error| tauri::Error::Io(std::io::Error::other(error)))?;
            }
        }
        win.show()?;
        app.state::<AppState>().window_cache.lock().unwrap().forget(note_id);
        if focus { force_raise(&win); }
        return Ok(true);
    }
    let Some(instance) = app.state::<crate::commands::flush::FlushRequests>().prepare(&label, focus) else { return Ok(true) };
    let mut route = tauri::Url::parse("https://waypoint.invalid/").unwrap();
    route.query_pairs_mut().append_pair("view", "note").append_pair("noteId", note_id);
    route.query_pairs_mut().append_pair("instance", &instance);
    if let Some(context) = context_id { route.query_pairs_mut().append_pair("contextId", context); }
    let url = format!("/#{}", route.query().unwrap());
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .title("Waypoint Note")
        .inner_size(420.0, 600.0)
        .min_inner_size(300.0, 200.0)
        .resizable(true)
        .decorations(false)
        .always_on_top(true)
        .focused(focus)
        .visible(presentation != NotePresentation::Staged)
        .skip_taskbar(true)
        .transparent(true)
        // background_color(透明) → webview 自身底色 (HTML 載入前) 也是 alpha=0；
        // 不設預設是 OS 視窗背景色 (Windows 上常見白/灰)，導致 HTML+CSS ready 前
        // 露一格深淺色，user 視為「開筆記閃一下」。Linux/WebKitGTK 上也一樣有效。
        .background_color(Color(0, 0, 0, 0));

    // 套用 settings.window_bounds（item 7：每次 move/resize 即時記憶）
    let settings = {
        let _access = crate::storage::context_access::read();
        let context = app.state::<AppState>().resolve_context(context_id);
        crate::storage::notes::read_settings(context.as_deref(), note_id)
    };
    if let Ok(settings) = settings {
        if let Some(b) = settings.window_bounds {
            builder = builder
                .position(b.x as f64, b.y as f64)
                .inner_size(b.width as f64, b.height as f64);
        }
    }

    crate::write_log_line(&format!("open_note_window: building new note webview label={label}"));
    let build_res = builder.build();
    #[cfg(target_os = "windows")]
    if let Ok(win) = &build_res {
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
        if let Ok(hwnd) = win.hwnd() {
            // Cached note windows swap when the foreground app changes. A DWM
            // transition can expose the desktop between two overlapping notes.
            let disabled = 1i32;
            // DWM reads a BOOL from this live value during the call.
            unsafe {
                let _ = DwmSetWindowAttribute(
                    windows::Win32::Foundation::HWND(hwnd.0),
                    DWMWA_TRANSITIONS_FORCEDISABLED,
                    (&disabled as *const i32).cast(),
                    std::mem::size_of_val(&disabled) as u32,
                );
            }
        }
    }
    match &build_res {
        Ok(_) => crate::write_log_line(&format!("open_note_window: build OK label={label}")),
        Err(e) => crate::write_log_line(&format!("open_note_window: build FAILED label={label}: {e}")),
    }
    if let Err(error) = build_res {
        app.state::<crate::commands::flush::FlushRequests>().forget(&label);
        if app.get_webview_window(&label).is_none() {
            let _access = crate::storage::context_access::read();
            app.state::<AppState>().open_notes_context.lock().unwrap().remove(note_id);
            app.state::<AppState>().deleted_notes.lock().unwrap().remove(note_id);
        }
        return Err(error);
    }
    let still_exists = {
        let _access = crate::storage::context_access::read();
        let context = app.state::<AppState>().resolve_context(context_id);
        crate::storage::notes::note_exists(context.as_deref(), note_id)
    };
    if !still_exists {
        let _ = crate::note_close::destroy_deleted_note(app, note_id);
        return Err(tauri::Error::Io(std::io::Error::new(std::io::ErrorKind::NotFound, "筆記在開啟期間已刪除。")));
    }
    if !focus && app.state::<crate::commands::flush::FlushRequests>().focus_requested(&label) {
        if let Some(win) = app.get_webview_window(&label) { force_raise(&win); }
    }
    Ok(true)
}

// async：見 tray::cmd_open_help 的註解。WebView2 上 sync command + 同步建
// webview 會 deadlock 原 webview 的 IPC，造成兩邊白屏。
#[tauri::command]
pub async fn cmd_open_note_window(app: AppHandle, note_id: String, context_id: Option<String>) -> Result<(), String> {
    build_note_window(&app, &note_id, context_id.as_deref(), NotePresentation::Focused).map_err(|e| e.to_string())?;
    crate::taskbar::refresh_taskbar_visibility(&app);
    Ok(())
}

#[tauri::command]
pub async fn cmd_restore_note_window(app: AppHandle, note_id: String, context_id: Option<String>) -> Result<bool, String> {
    let state = app.state::<AppState>();
    let allowed = || {
        let _access = crate::storage::context_access::read();
        let context = state.resolve_context(context_id.as_deref());
        can_restore_note(state.active_mode.load(Ordering::SeqCst), state.active_context_id.lock().unwrap().as_deref(), context.as_deref())
            && crate::storage::notes::note_exists(context.as_deref(), &note_id)
    };
    if !build_note_window(&app, &note_id, context_id.as_deref(), NotePresentation::Passive).map_err(|error| error.to_string())? {
        return Ok(false);
    }
    crate::taskbar::schedule_taskbar_refresh(&app);
    // The detector or a collapse can change state while native creation is in progress.
    if !allowed() {
        if let Some(context) = context_id.as_ref() {
            let target = BTreeMap::from([(note_id.clone(), context.clone())]);
            let evictions = state.window_cache.lock().unwrap().planned_evictions(&target);
            let saved = evictions.into_iter().chain([note_id.clone()]).collect();
            crate::commands::flush::flush_note_ids(&app, &saved).await?;
            if allowed() { return Ok(true); }
            suspend_saved_note(&app, note_id, context.clone(), &saved)?;
        } else if let Some(win) = app.get_webview_window(&format!("note-{note_id}")) {
            win.hide().map_err(|error| error.to_string())?;
        }
        crate::taskbar::refresh_taskbar_visibility(&app);
        return Ok(false);
    }
    Ok(true)
}

fn can_restore_note(active: bool, current: Option<&str>, requested: Option<&str>) -> bool {
    active && (requested.is_none() || requested == current)
}

#[tauri::command]
pub fn cmd_collapse_all(app: AppHandle) -> Result<(), String> {
    crate::session_capture::save_visible(&app, None).map_err(|error| error.to_string())?;
    collapse_all_waypoint_windows(&app);
    Ok(())
}

#[tauri::command]
pub async fn cmd_close_note_window(app: AppHandle, note_id: String, instance: Option<String>) -> Result<(), String> {
    if instance.is_some_and(|token| !app.state::<crate::commands::flush::FlushRequests>().matches_instance(&format!("note-{note_id}"), &token)) { return Ok(()); }
    crate::note_close::close_note(app, note_id).await
}

// An abandoned, never-shown editor is an eviction, so its persisted session survives.
struct StagedNote { app: AppHandle, id: String, newly_created: bool }
impl Drop for StagedNote {
    fn drop(&mut self) {
        if !self.newly_created { return; }
        let Some(win) = self.app.get_webview_window(&format!("note-{}", self.id)) else { return };
        let state = self.app.state::<AppState>();
        if win.is_visible().unwrap_or(true) { return; }
        {
            let mut cache = state.window_cache.lock().unwrap();
            if cache.is_hidden(&self.id) { return; }
            cache.mark_eviction(&self.id);
        }
        if win.destroy().is_err() {
            state.window_cache.lock().unwrap().closed(&self.id);
        }
    }
}

// Preserve the boolean response for callers that only suspend windows.
#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum SuspendResult {
    Applied(bool),
    Shown(String),
}

#[tauri::command]
pub async fn cmd_suspend_note_windows(app: AppHandle, note_ids: Vec<String>, source_context: Option<String>, preserve_session: Option<bool>, expected_target: Option<String>, incoming_note: Option<String>) -> Result<SuspendResult, String> {
    let state = app.state::<AppState>();
    let still_current = || -> Result<bool, String> {
        if !state.active_mode.load(Ordering::SeqCst) { return Err("Waypoint 已收起，取消切換。".into()); }
        Ok(expected_target.as_deref().is_none_or(|target| {
            state.active_context_id.lock().unwrap().as_deref().unwrap_or("_global_only_") == target
        }))
    };
    // Older callers use an empty, context-free request as a full save barrier.
    if expected_target.is_none() && source_context.is_none() && note_ids.is_empty() {
        crate::commands::flush::flush_notes(&app).await?;
        return still_current().map(SuspendResult::Applied);
    }
    let explicit: HashSet<_> = note_ids.into_iter().collect();
    let mut saved = HashSet::new();
    let mut staged = None;
    let mut prepared = false;
    let targets = loop {
        if !still_current()? { return Ok(SuspendResult::Applied(false)); }
        let candidates: BTreeMap<_, _> = {
            let _access = crate::storage::context_access::read();
            let source = state.resolve_context(source_context.as_deref());
            state.open_notes_context.lock().unwrap().iter().filter_map(|(id, ctx)| {
                let ctx = ctx.as_ref()?;
                let matches = match &source {
                    Some(source) => ctx == source,
                    None => explicit.contains(id),
                };
                matches.then(|| (id.clone(), ctx.clone()))
            }).collect()
        };
        let targets: BTreeMap<_, _> = candidates.into_iter().filter(|(id, _)| {
            app.get_webview_window(&format!("note-{id}")).is_some_and(|win| win.is_visible().unwrap_or(false))
        }).collect();
        if !prepared && !targets.is_empty() {
            prepared = true;
            if let (Some(id), Some(context)) = (incoming_note.as_deref(), expected_target.as_deref()) {
                let label = format!("note-{id}");
                let existed = app.get_webview_window(&label).is_some();
                if build_note_window(&app, id, Some(context), NotePresentation::Staged).map_err(|e| e.to_string())? {
                    staged = Some(StagedNote { app: app.clone(), id: id.to_owned(), newly_created: !existed });
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !app.state::<crate::commands::flush::FlushRequests>().is_ready(&label) {
                        if !still_current()? { return Ok(SuspendResult::Applied(false)); }
                        if app.get_webview_window(&label).is_none() { staged = None; break; }
                        if Instant::now() >= deadline { return Err("新筆記尚未就緒，請重試切換。".into()); }
                        tokio::time::sleep(Duration::from_millis(16)).await;
                    }
                    // Recollect visible source windows and flush edits made during loading.
                    continue;
                }
            }
        }
        let evictions = state.window_cache.lock().unwrap().planned_evictions(&targets);
        let pending: HashSet<_> = targets.keys().cloned().chain(evictions).filter(|id| !saved.contains(id)).collect();
        if pending.is_empty() { break targets; }
        let result = crate::commands::flush::flush_note_ids(&app, &pending).await;
        if !still_current()? { return Ok(SuspendResult::Applied(false)); }
        result?;
        saved.extend(pending);
    };
    if preserve_session != Some(true) && (source_context.is_some() || expected_target.is_some()) {
        crate::session_capture::save_visible(&app, Some(source_context.as_deref().unwrap_or("_global_only_"))).map_err(|error| error.to_string())?;
    }
    if !still_current()? { return Ok(SuspendResult::Applied(false)); }
    let mut result = SuspendResult::Applied(true);
    if let (Some(next), Some(context)) = (staged.as_mut(), expected_target.as_deref()) {
        if cmd_restore_note_window(app.clone(), next.id.clone(), Some(context.to_owned())).await? {
            next.newly_created = false;
            result = SuspendResult::Shown(next.id.clone());
        } else if !still_current()? {
            return Ok(SuspendResult::Applied(false));
        }
    }
    if !targets.is_empty() {
        for (id, context) in targets {
            suspend_saved_note(&app, id, context, &saved)?;
        }
        crate::taskbar::schedule_taskbar_refresh(&app);
    }
    Ok(result)
}

fn suspend_saved_note(app: &AppHandle, id: String, context: String, saved: &HashSet<String>) -> Result<(), String> {
    let state = app.state::<AppState>();
    let Some(win) = app.get_webview_window(&format!("note-{id}")) else { return Ok(()) };
    save_geometry_to_settings(&win, &id);
    win.hide().map_err(|error| error.to_string())?;
    let evictions = {
        let _access = crate::storage::context_access::read();
        let context = state.resolve_context(Some(&context)).unwrap();
        state.window_cache.lock().unwrap().suspend(id, context)
    };
    let mut close_error = None;
    for evicted in evictions {
        if let Some(old) = app.get_webview_window(&format!("note-{evicted}")) {
            let confirmed = saved.contains(&evicted);
            let result = if confirmed { old.destroy() } else { Ok(()) };
            if !confirmed || result.is_err() {
                let context = state.open_notes_context.lock().unwrap().get(&evicted).cloned().flatten();
                if let Some(context) = context {
                    state.window_cache.lock().unwrap().cancel_eviction(&evicted, context);
                }
                if let Err(error) = result { close_error = Some(error.to_string()); }
            }
        } else {
            state.window_cache.lock().unwrap().closed(&evicted);
        }
    }
    if let Some(error) = close_error { return Err(error); }
    Ok(())
}

fn logical_window_bounds(win: &tauri::WebviewWindow) -> Option<crate::storage::notes::WindowBounds> {
    let pos = win.outer_position().ok()?;
    let size = win.inner_size().ok()?;
    let scale = win.scale_factor().ok()?;
    if !scale.is_finite() || scale <= 0.0 || win.is_minimized().ok()? { return None; }
    let pos = pos.to_logical::<f64>(scale);
    let size = size.to_logical::<f64>(scale);
    let bounds = crate::storage::notes::WindowBounds {
        x: pos.x.round() as i32,
        y: pos.y.round() as i32,
        width: size.width.round() as u32,
        height: size.height.round() as u32,
    };
    (bounds.width > 0 && bounds.height > 0).then_some(bounds)
}

#[tauri::command]
pub fn cmd_current_window_bounds(window: tauri::WebviewWindow) -> Option<crate::storage::notes::WindowBounds> {
    logical_window_bounds(&window)
}

fn save_geometry_to_settings(win: &tauri::WebviewWindow, note_id: &str) {
    let Some(bounds) = logical_window_bounds(win) else { return };
    let _access = crate::storage::context_access::read();
    let Some(ctx) = win.app_handle().state::<AppState>().open_notes_context.lock().unwrap().get(note_id).cloned() else { return };
    if let Err(error) = crate::storage::notes::update_settings(ctx.as_deref(), note_id,
        crate::storage::notes::NoteSettingsPatch { window_bounds: Some(bounds), ..Default::default() }) {
        crate::write_log_line(&format!("save window bounds for {note_id}: {error}"));
    }
}

/// 公開給 lib.rs 的 on_window_event 在 CloseRequested 時呼叫，覆蓋 Alt+F4 / WM close 路徑。
pub fn save_geometry_for_label(app: &AppHandle, label: &str) {
    let Some(note_id) = label.strip_prefix("note-") else { return };
    let Some(win) = app.get_webview_window(label) else { return };
    save_geometry_to_settings(&win, note_id);
}

/// 用 label 關閉視窗（close）——前端不依賴 getCurrentWindow()
#[tauri::command]
pub async fn cmd_close_window(app: AppHandle, label: String) -> Result<(), String> {
    if let Some(id) = label.strip_prefix("note-") {
        return crate::note_close::close_note(app.clone(), id.to_string()).await;
    }
    if let Some(win) = app.get_webview_window(&label) {
        win.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 用 label 隱藏視窗（hide）——前端不依賴 getCurrentWindow()
#[tauri::command]
pub fn cmd_hide_window(app: AppHandle, label: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&label) {
        win.hide().map_err(|e| e.to_string())?;
        if label == "list" {
            let state = app.state::<crate::state::AppState>();
            *state.list_window_open.lock().unwrap() = false;
            // 列表 ✕ 鈕（minimize/hide）也算使用者收起 → 關閉 active_mode。
            state.active_mode.store(false, Ordering::SeqCst);
        }
    }
    Ok(())
}

/// 最小化視窗
#[tauri::command]
pub fn cmd_minimize_window(app: AppHandle, label: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&label) {
        win.minimize().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 取得視窗外部位置（physical pixels, 螢幕座標）。
/// 用途：E2E 測試驗證拖曳前後位置是否改變。
#[tauri::command]
pub fn cmd_get_window_position(app: AppHandle, label: String) -> Result<(i32, i32), String> {
    let win = app.get_webview_window(&label).ok_or_else(|| format!("window not found: {label}"))?;
    let pos = win.outer_position().map_err(|e| e.to_string())?;
    Ok((pos.x, pos.y))
}

/// 設定視窗外部位置（physical pixels）。
/// 用途：E2E 測試為視窗指定已知起點。
#[tauri::command]
pub fn cmd_set_window_position(app: AppHandle, label: String, x: i32, y: i32) -> Result<(), String> {
    let win = app.get_webview_window(&label).ok_or_else(|| format!("window not found: {label}"))?;
    win.set_position(tauri::PhysicalPosition::new(x, y)).map_err(|e| e.to_string())?;
    Ok(())
}

/// 啟動拖曳（讓 webview 以外的地方也能觸發原生 drag）。
/// 用途：前端 JS 在 titlebar mousedown 上呼叫，作為 data-tauri-drag-region 的 fallback；
/// 以及 E2E 測試直接觸發 drag + 配合 set_window_position 驗證。
#[tauri::command]
pub fn cmd_start_dragging(app: AppHandle, label: String) -> Result<(), String> {
    let win = app.get_webview_window(&label).ok_or_else(|| format!("window not found: {label}"))?;
    win.start_dragging().map_err(|e| e.to_string())?;
    Ok(())
}

/// 切換最大化狀態
#[tauri::command]
pub fn cmd_toggle_maximize(app: AppHandle, label: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&label) {
        if win.is_maximized().unwrap_or(false) {
            win.unmaximize().map_err(|e| e.to_string())?;
        } else {
            win.maximize().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// 完全結束 Waypoint
#[tauri::command]
pub fn cmd_exit_app(app: AppHandle) {
    app.exit(0);
}

/// Exit only after every live editor acknowledges its save; failure keeps the app running.
#[tauri::command]
pub async fn cmd_exit_app_with_flush(app: AppHandle) -> Result<(), String> {
    crate::commands::flush::flush_notes(&app).await?;
    crate::session_capture::save_visible(&app, None).map_err(|error| error.to_string())?;
    app.exit(0);
    Ok(())
}

fn visible_window_labels(app: &AppHandle) -> Vec<String> {
    app.webview_windows().into_iter().filter(|(_, win)| win.is_visible().unwrap_or(false)).map(|(label, _)| label).collect()
}

fn snapshot_labels(app: &AppHandle, labels: &[String]) -> crate::storage::app_session::AppSession {
    use crate::storage::app_session::{AppSession, OpenNoteRef};
    let notes = app.state::<AppState>();
    let registry = notes.open_notes_context.lock().unwrap();
    let open_notes = labels.iter().filter_map(|label| {
        let note_id = label.strip_prefix("note-")?;
        let context_id = registry.get(note_id)?.clone();
        Some(OpenNoteRef { note_id: note_id.into(), context_id })
    }).collect();
    AppSession { open_notes, list_open: labels.iter().any(|label| label == "list") }
}
pub(crate) async fn prepare_restart(app: &AppHandle) -> Result<(), String> {
    crate::commands::flush::flush_notes(app).await?;
    crate::session_capture::save_visible(app, None).map_err(|error| error.to_string())?;
    let visible = visible_window_labels(app);
    {
        let _access = crate::storage::context_access::read();
        crate::storage::app_session::save(&snapshot_labels(app, &visible)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// 重新啟動 Waypoint：
/// 1. 把當下開啟的筆記視窗寫入 app_session.json
/// 2. 以目前 binary 執行新 process
/// 3. exit(0)
///
/// 啟動時 lib.rs 會讀 app_session.json 並還原這些視窗。
#[tauri::command]
pub async fn cmd_restart_app(app: AppHandle) -> Result<(), String> {
    prepare_restart(&app).await?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // 以獨立 process 啟動，避免成為 child（父死 child 受影響）。
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = std::process::Command::new(&exe).process_group(0).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x00000008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        let _ = std::process::Command::new(&exe)
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_hotkey_drains_queued_presses_and_accepts_a_new_owner_afterwards() {
        let cycles = Mutex::new(0);
        let (started, wait_started) = std::sync::mpsc::channel();
        let (resume, wait_resume) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let cycles = &cycles;
            let worker = scope.spawn(move || {
                let mut runs = 0;
                queue_hotkey(cycles, || {
                    runs += 1;
                    if runs == 1 {
                        started.send(()).unwrap();
                        wait_resume.recv().unwrap();
                    }
                    if runs == 1 + HOTKEY_PENDING_CAP {
                        queue_hotkey(cycles, || panic!("last queued cycle is still running"));
                    }
                });
                runs
            });
            wait_started.recv().unwrap();
            for _ in 0..HOTKEY_PENDING_CAP + 3 {
                queue_hotkey(cycles, || panic!("another cycle is already running"));
            }
            resume.send(()).unwrap();
            assert_eq!(worker.join().unwrap(), 2 + HOTKEY_PENDING_CAP);
        });
        let mut runs = 0;
        queue_hotkey(&cycles, || runs += 1);
        assert_eq!(runs, 1);
    }

    #[test]
    fn batch_restore_retries_failed_entries_and_skips_already_opened_windows() {
        let entries = [("a", Some("stale")), ("b", None), ("a", Some("current")), ("b", None), ("a", None)];
        let mut attempts = Vec::new();
        assert!(restore_distinct_notes(entries.into_iter(), |id, ctx| {
            attempts.push((id, ctx));
            ctx != Some("stale")
        }));
        assert_eq!(attempts, entries[..3]);
        assert!(!restore_distinct_notes(entries.into_iter(), |_, _| false));
    }

    #[test]
    fn passive_restore_requires_active_mode_and_matching_regional_context() {
        assert!(can_restore_note(true, Some("editor"), None));
        assert!(can_restore_note(true, Some("editor"), Some("editor")));
        assert!(can_restore_note(true, None, None));
        assert!(!can_restore_note(true, Some("editor"), Some("browser")));
        assert!(!can_restore_note(true, None, Some("editor")));
        assert!(!can_restore_note(false, Some("editor"), Some("editor")));
        assert!(!can_restore_note(false, None, None));
    }

    #[test]
    fn no_windows_open_triggers_open_all() {
        assert_eq!(determine_action(false, || false), HotkeyAction::OpenAll);
    }

    #[test]
    fn notes_open_triggers_collapse_all() {
        // 純 toggle：note 開著按 hotkey 應該 collapse，不是開列表
        assert_eq!(determine_action(false, || true), HotkeyAction::CollapseAll);
    }

    #[test]
    fn list_open_triggers_collapse_all() {
        assert_eq!(determine_action(true, || panic!("unnecessary visibility query")), HotkeyAction::CollapseAll);
    }

    #[test]
    fn held_key_repeats_extend_the_timeout_and_release_allows_an_immediate_press() {
        let start = Instant::now();
        let mut last = None;
        let mut event = |state, millis| starts_press(&mut last, state, start + Duration::from_millis(millis));
        assert!(event(ShortcutState::Pressed, 0));
        for millis in (100..=1500).step_by(100) {
            assert!(!event(ShortcutState::Pressed, millis));
        }
        assert!(!event(ShortcutState::Released, 1501));
        assert!(event(ShortcutState::Pressed, 1502));
        assert!(!event(ShortcutState::Pressed, 2001));
        assert!(event(ShortcutState::Pressed, 2501));
    }

    /// R8: list autohide-on-blur 已移除（避免拖曳時被吃掉焦點而瞬間消失）。
    /// 編譯成功本身就是主要保證；此測試用源碼指紋雙保險。
    #[test]
    fn note_window_builder_sets_always_on_top() {
        let src = include_str!("mod.rs").replace("\r\n", "\n");
        // 找到 open_note_window 區段，要求 .always_on_top(true)
        let start = src.find("fn build_note_window").expect("note builder must exist");
        let end = src[start..].find("\n}\n").expect("function must close") + start;
        let body = &src[start..end];
        assert!(
            body.contains(".always_on_top(true)"),
            "open_note_window must call .always_on_top(true) on its WebviewWindowBuilder (R3)"
        );
    }

    #[test]
    fn open_note_window_sets_transparent() {
        let src = include_str!("./mod.rs").replace("\r\n", "\n");
        let start = src.find("fn build_note_window").expect("note builder must exist");
        let end = src[start..].find("\n}\n").map(|i| start + i).unwrap_or(src.len());
        let body = &src[start..end];
        assert!(
            body.contains(concat!(".trans", "parent(true)")),
            "open_note_window must call .transparent(true) for R5"
        );
    }

    /// Regression：any_note_open 必須以 is_visible() 過濾，
    /// 否則 collapse 後 hidden 的 note window 仍算數，
    /// 第二次按 hotkey 永遠走 CollapseAll，無法復原（v0.2.7 user 回報）。
    #[test]
    fn any_note_open_must_check_visibility() {
        let src = include_str!("mod.rs");
        let start = src.find("fn run_hotkey_cycle").expect("run_hotkey_cycle must exist");
        let end = src[start..].find("\n}\n").map(|i| start + i).unwrap_or(src.len());
        let body = &src[start..end];
        assert!(
            body.contains("any_note_open") && body.contains("is_visible"),
            "run_hotkey_cycle 必須以 is_visible() 過濾 any_note_open，不可只看 webview_windows().keys()"
        );
    }

    #[test]
    fn no_list_autohide_function() {
        let src = include_str!("mod.rs");
        // production 程式中的函式定義字串（拆開以免測試本身誤判）。
        let needle = concat!("fn ", "attach", "_list_autohide");
        assert!(
            !src.contains(needle),
            "list autohide 函式應已移除（R8）"
        );
    }

    /// Regression：hotkey 收起（CollapseAll）路徑必須在 hide 前存 note geometry，
    /// 否則第一次建立筆記後用 hotkey 收起/呼出，位置回到 builder 預設，
    /// 必須按 titlebar X 才會記住（v0.2.33 Steam Deck user 回報）。
    #[test]
    fn collapse_all_saves_geometry_before_hide() {
        let src = include_str!("mod.rs");
        let start = src.find("pub fn collapse_all_waypoint_windows").expect("fn must exist");
        let end = src[start..].find("\n}\n").map(|i| start + i).unwrap_or(src.len());
        let body = &src[start..end];
        let save_pos = body.find("save_geometry_to_settings");
        let hide_pos = body.find(".hide()");
        assert!(save_pos.is_some(), "collapse_all 必須呼叫 save_geometry_to_settings");
        assert!(hide_pos.is_some(), "collapse_all 必須 hide 視窗");
        assert!(
            save_pos.unwrap() < hide_pos.unwrap(),
            "save_geometry_to_settings 必須在 .hide() 之前（hide 後 outer_position 可能取不到）"
        );
    }
}
