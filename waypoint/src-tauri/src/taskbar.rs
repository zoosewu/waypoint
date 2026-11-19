use tauri::{AppHandle, Manager};

fn should_show_taskbar(setting_on: bool, mut visibility: impl Iterator<Item = bool>) -> bool {
    setting_on && visibility.any(|visible| visible)
}

pub fn refresh_taskbar_visibility(app: &AppHandle) {
    let cfg = crate::storage::app_config::load().unwrap_or_default();
    let setting = cfg.show_in_taskbar;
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
