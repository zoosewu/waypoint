use tauri::{AppHandle, Manager};

#[cfg(target_os = "windows")]
pub fn refresh_after_restore(app: &AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    // Passive restores arrive one IPC at a time. The taskbar can catch up after
    // the notes appear, without reapplying every window's tab between editors.
    static PENDING: AtomicBool = AtomicBool::new(false);
    if PENDING.swap(true, Ordering::AcqRel) { return; }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(32)).await;
        let revision = crate::storage::app_config::revision();
        let Ok(setting) = tauri::async_runtime::spawn_blocking(taskbar_setting).await else {
            PENDING.store(false, Ordering::Release);
            return;
        };
        let main = app.clone();
        if app.run_on_main_thread(move || {
            PENDING.store(false, Ordering::Release);
            if revision == crate::storage::app_config::revision() {
                apply_taskbar_visibility(&main, setting);
            } else {
                refresh_after_restore(&main);
            }
        }).is_err() {
            PENDING.store(false, Ordering::Release);
        }
    });
}

#[cfg(not(target_os = "windows"))]
pub use refresh_taskbar_visibility as refresh_after_restore;

fn should_show_taskbar(setting_on: bool, mut visibility: impl Iterator<Item = bool>) -> bool {
    setting_on && visibility.any(|visible| visible)
}

pub fn refresh_taskbar_visibility(app: &AppHandle) {
    apply_taskbar_visibility(app, taskbar_setting());
}

fn taskbar_setting() -> bool {
    crate::storage::app_config::load().unwrap_or_default().show_in_taskbar
}

fn apply_taskbar_visibility(app: &AppHandle, setting: bool) {
    let windows = app.webview_windows();
    let show = should_show_taskbar(setting, windows.values().map(|w| w.is_visible().unwrap_or(false)));
    for (_, win) in windows.iter() {
        let _ = win.set_skip_taskbar(!show);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visible_and_setting_on() {
        let visibility = [false, true].into_iter().chain(std::iter::from_fn(|| panic!("unnecessary window query")));
        assert!(should_show_taskbar(true, visibility));
    }
    #[test]
    fn no_window() {
        assert!(!should_show_taskbar(true, std::iter::empty()));
        assert!(!should_show_taskbar(true, [false, false].into_iter()));
    }
    #[test]
    fn setting_off() {
        assert!(!should_show_taskbar(false, std::iter::from_fn(|| panic!("unnecessary window query"))));
    }
}
