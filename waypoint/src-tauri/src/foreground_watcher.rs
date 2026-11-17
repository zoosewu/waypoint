//! 偵測 OS 前景視窗變化，自動切換 active context。
//!
//! 設計：跨平台用 200ms 輪詢 `detector::get_focused_window()`。事件式
//! hook（X11 _NET_ACTIVE_WINDOW、Win SetWinEventHook、macOS NSWorkspace）
//! 各平台 API 差異大，輪詢實作最簡且 detector 已抽象掉跨平台差異。
//!
//! 自家視窗識別：detector 取得的 process_name 比對「本程式 process name」。
//! 比對 PID 較精確但 detector 內部已以 PID 推導 process_name，這裡用 name
//! 是雙重保險（不過於 Linux _NET_WM_PID 可能找不到 PID，detector 會回傳空
//! process_name，此情況視為非自家，不過濾）。
//!
//! 變化偵測：active_context_id 與 derive 出的新 ctx 不同才 emit，避免每次
//! 輪詢都 flood 事件。

use crate::context::derive_context_id;
use crate::context::detector::{get_focused_window, FocusedWindowInfo};
use crate::storage::app_config::AppConfig;
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// 判斷 watcher 從 detector 拿到的一個 info，是否應該觸發 active-context-changed
/// emit。回傳新 ctx_id（要 emit 就 Some；自家視窗 / 空 process_name / ctx 沒變 = None）。
/// 抽成 pure function 才能不啟 Tauri runtime 做 unit test。
pub(crate) fn decide_event(
    info: &FocusedWindowInfo,
    self_pid: u32,
    self_proc: &str,
    current_ctx: Option<&str>,
    config: &AppConfig,
) -> Option<String> {
    if info.process_name.is_empty() { return None; }
    if info.pid == Some(self_pid) || is_self(self_proc, &info.process_name) {
        return None;
    }
    let ctx_id = derive_context_id(info, config);
    if ctx_id.is_empty() { return None; }
    if current_ctx == Some(ctx_id.as_str()) { return None; }
    Some(ctx_id)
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
    fn stem(s: &str) -> String {
        s.trim_end_matches(".exe").to_lowercase()
    }
    stem(self_name) == stem(other)
}

fn run(app: AppHandle, self_proc: String, self_pid: u32) {
    crate::write_log_line(&format!(
        "foreground_watcher run loop started; self_proc={self_proc}"
    ));
    let mut last_logged_proc: Option<String> = None;
    let mut none_count: u32 = 0;
    let mut iter_count: u32 = 0;
    // 心跳：每 25 次（200ms × 25 = 5s）log 一次當下偵測到的 proc，
    // 即使沒變化也讓使用者能看到 watcher 還活著、它看到什麼。沒這個的話
    // 「context 沒切換」很難分辨是 watcher 死了 / detector 拿到同一個值 / listener 失效。
    const HEARTBEAT_EVERY: u32 = 25;
    let mut config_cache = crate::storage::config_cache::ConfigCache::default();
    loop {
        thread::sleep(Duration::from_millis(200));
        iter_count = iter_count.saturating_add(1);
        let info = match get_focused_window() {
            Some(i) => i,
            None => {
                none_count = none_count.saturating_add(1);
                if none_count == 1 || none_count == 50 || none_count % 250 == 0 {
                    crate::write_log_line(&format!(
                        "foreground_watcher: get_focused_window returned None (count={none_count})"
                    ));
                }
                continue;
            }
        };
        none_count = 0;
        // process_name 為空 = detector 抓不到 PID 對應 process 名（Linux _NET_WM_PID 缺、
        // /proc/<pid>/comm 讀不到等）。略過避免把 active_context 設成 ""。
        if info.process_name.is_empty() {
            crate::write_log_line(&format!(
                "foreground_watcher: empty process_name (title={:?}); skip",
                info.window_title
            ));
            continue;
        }
        // 自家視窗識別優先用 PID 精確比對；fallback 用 process_name（涵蓋
        // detector 抓不到 PID 的場景，例如 Linux _NET_WM_PID 缺失）。
        // AppImage / Flatpak 環境下 process_name 不見得是 "waypoint"，PID 比對
        // 才是權威。
        if info.pid == Some(self_pid) || is_self(&self_proc, &info.process_name) {
            continue;
        }
        // 觀察用：每次 process_name 變化都 log（限同一 proc 不重複 log）
        let proc_changed = last_logged_proc.as_deref() != Some(&info.process_name);
        let heartbeat = iter_count % HEARTBEAT_EVERY == 0;
        if proc_changed || heartbeat {
            crate::write_log_line(&format!(
                "foreground_watcher: {} proc={} pid={:?} title={:?}",
                if proc_changed { "CHANGE" } else { "heartbeat" },
                info.process_name,
                info.pid,
                info.window_title,
            ));
            last_logged_proc = Some(info.process_name.clone());
        }
        let access = crate::storage::context_access::read();
        let config = config_cache.get(&crate::storage::paths::app_config_path());
        let ctx_id = derive_context_id(&info, config);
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
            *state.active_window_info.lock().unwrap() = Some(info.clone());
            if active.as_deref() == Some(&ctx_id) {
                false
            } else {
                *active = Some(ctx_id.clone());
                true
            }
        };
        drop(access);
        if changed && mode_active {
            crate::write_log_line(&format!(
                "active-context-changed: emit ctx_id={ctx_id}"
            ));
            let _ = app.emit("waypoint://active-context-changed", &ctx_id);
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
    fn decide_event_emits_for_external_app() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("firefox", Some(1234)), 999, "waypoint", None, &cfg);
        assert_eq!(r.as_deref(), Some("firefox"));
    }

    #[test]
    fn decide_event_filters_self_by_pid() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("Waypoint.AppImage", Some(999)), 999, "waypoint", None, &cfg);
        assert!(r.is_none(), "PID 等於 self_pid 必須過濾，process_name 不一致也無妨（修 AppImage/Flatpak 場景）");
    }

    #[test]
    fn decide_event_filters_self_by_name_when_pid_missing() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("waypoint", None), 999, "waypoint", None, &cfg);
        assert!(r.is_none());
    }

    #[test]
    fn decide_event_skip_empty_process_name() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("", Some(1234)), 999, "waypoint", None, &cfg);
        assert!(r.is_none(), "process_name 空字串時不應 emit 空 ctx");
    }

    #[test]
    fn decide_event_skip_when_ctx_unchanged() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("firefox", Some(1234)), 999, "waypoint", Some("firefox"), &cfg);
        assert!(r.is_none(), "active ctx 已是 firefox 時不該重複 emit");
    }

    #[test]
    fn decide_event_emits_when_ctx_changes() {
        let cfg = AppConfig::default();
        let r = decide_event(&info("chrome", Some(1234)), 999, "waypoint", Some("firefox"), &cfg);
        assert_eq!(r.as_deref(), Some("chrome"));
    }
}
