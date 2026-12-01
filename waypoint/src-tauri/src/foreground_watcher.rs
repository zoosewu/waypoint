//! 偵測 OS 前景視窗變化，自動切換 active context。
//!
//! Windows 使用 WinEventHook 喚醒 worker，回呼不做 I/O 或視窗操作。
//! 所有平台保留 200ms 輪詢，處理標題／設定變更及 hook 不可用的情況。
//!
//! 自家視窗識別：detector 取得的 process_name 比對「本程式 process name」。
//! 比對 PID 較精確但 detector 內部已以 PID 推導 process_name，這裡用 name
//! 是雙重保險（不過於 Linux _NET_WM_PID 可能找不到 PID，detector 會回傳空
//! process_name，此情況視為非自家，不過濾）。
//!
//! 變化偵測：active_context_id 與 derive 出的新 ctx 不同才 emit，避免每次
//! 輪詢都 flood 事件。

use crate::context::detector::FocusedWindowInfo;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
mod wakeup;
mod diagnostics;

fn is_external(info: &FocusedWindowInfo, self_pid: u32, self_proc: &str) -> bool {
    !info.process_name.is_empty() && info.pid != Some(self_pid) && !is_self(self_proc, &info.process_name)
}

fn update_active_context(active: &mut Option<String>, target: &str) -> bool {
    if active.as_deref() == Some(target) { return false; }
    *active = Some(target.to_owned());
    true
}

/// 啟動前景視窗監聽 thread。lib.rs setup() 呼叫一次。
pub fn start(app: AppHandle) {
    let self_proc = current_process_name();
    let self_pid = std::process::id();
    crate::write_log_line(&format!(
        "foreground_watcher started; self_pid={self_pid} self_proc={self_proc}"
    ));
    thread::spawn(move || run(app, self_proc, self_pid));
}

fn current_process_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default()
}

/// 比對「對方視窗的 process_name」是否屬於自家。
/// 注意：current_exe.file_name() 在 Linux 通常是 "waypoint"，在 Win 是 "waypoint.exe"。
/// detector 在 Linux 用 /proc/<pid>/comm（無副檔名），在 Win 用 QueryFullProcessImageNameW.file_name。
/// 兩端 stem 比對：去掉 .exe 後比 lowercase。
fn is_self(self_name: &str, other: &str) -> bool {
    if other.is_empty() { return false; }
    fn ascii_stem(mut name: &str) -> &str {
        while let Some((stem, extension)) = name.rsplit_once('.') {
            if !extension.eq_ignore_ascii_case("exe") { break; }
            name = stem;
        }
        name
    }
    if self_name.is_ascii() && other.is_ascii() {
        return ascii_stem(self_name).eq_ignore_ascii_case(ascii_stem(other));
    }
    self_name.to_lowercase().trim_end_matches(".exe") == other.to_lowercase().trim_end_matches(".exe")
}

fn run(app: AppHandle, self_proc: String, self_pid: u32) {
    crate::write_log_line(&format!(
        "foreground_watcher run loop started; self_proc={self_proc}"
    ));
    let mut wakeup = wakeup::FocusWakeup::new();
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let mut get_focused_window = crate::context::detector::focused_window_reader();
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    use crate::context::detector::get_focused_window;
    let mut diagnostics = diagnostics::Diagnostics::new(std::env::var("WAYPOINT_FOREGROUND_DIAGNOSTICS").as_deref() == Ok("1"));
    let mut config_cache = crate::storage::config_cache::ConfigCache::new(crate::storage::paths::app_config_path());
    loop {
        let event = wakeup.wait(Duration::from_millis(200));
        let detected = get_focused_window();
        if let Some(message) = diagnostics.observe(detected.as_ref(), Instant::now) { crate::write_log_line(&message); }
        let Some(info) = detected else { continue; };
        if !is_external(&info, self_pid, &self_proc) { continue; }
        let access = crate::storage::context_access::read();
        let ctx_id = config_cache.context_id(&info);
        if ctx_id.is_empty() {
            continue;
        }

        let state = app.state::<crate::state::AppState>();
        // active_mode 為 false 時不發 active-context-changed（使用者已收起 Waypoint，
        // 不想要切視窗時筆記跟著跳）。仍維護 active_context_id 給後續呼叫時取得正確
        // context，避免使用者按 OpenAll 時叫出舊 context 的筆記。
        let mode_active = state.active_mode.load(std::sync::atomic::Ordering::SeqCst);
        let changed = {
            let mut active = state.active_context_id.lock().unwrap();
            *state.active_window_info.lock().unwrap() = Some(info);
            update_active_context(&mut active, ctx_id)
        };
        drop(access);
        if changed && mode_active {
            let _ = app.emit("waypoint://active-context-changed", ctx_id);
            crate::write_log_line(&format!(
                "active-context-changed: emit ctx_id={ctx_id} source={}", if event { "event" } else { "poll" }
            ));
        } else if changed {
            crate::write_log_line(&format!(
                "active-context-changed: SKIP (inactive) ctx_id={ctx_id}"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_self_matches_with_or_without_exe() {
        assert!(is_self("waypoint", "waypoint"));
        assert!(is_self("waypoint.exe", "waypoint"));
        assert!(is_self("waypoint", "waypoint.exe"));
        assert!(is_self("Waypoint", "waypoint"));
        assert!(is_self("Waypoint.EXE", "waypoint.exe"));
        assert!(is_self("WayPoint.ExE.EXE", "WAYPOINT"));
        assert!(is_self("Éditeur.EXE", "éditeur"));
        assert!(!is_self("app.exe.backup", "app"));
    }

    #[test]
    fn is_self_rejects_other_apps() {
        assert!(!is_self("waypoint", "firefox"));
        assert!(!is_self("waypoint.exe", "chrome.exe"));
    }

    #[test]
    fn is_self_handles_empty() {
        assert!(!is_self("waypoint", ""));
    }

    fn info(proc: &str, pid: Option<u32>) -> FocusedWindowInfo {
        FocusedWindowInfo {
            process_name: proc.to_string(),
            window_title: format!("{} window", proc),
            pid,
        }
    }

    #[test]
    fn recognizes_external_foreground_windows() {
        assert!(is_external(&info("firefox", Some(1234)), 999, "waypoint"));
        assert!(!is_external(&info("Waypoint.AppImage", Some(999)), 999, "waypoint"));
        assert!(!is_external(&info("waypoint", None), 999, "waypoint"));
        assert!(!is_external(&info("", Some(1234)), 999, "waypoint"));
    }

    #[test]
    fn assigns_only_changed_contexts() {
        let mut active = None;
        assert!(update_active_context(&mut active, "firefox"));
        assert!(!update_active_context(&mut active, "firefox"));
        assert!(update_active_context(&mut active, "chrome"));
        assert_eq!(active.as_deref(), Some("chrome"));
    }
}
