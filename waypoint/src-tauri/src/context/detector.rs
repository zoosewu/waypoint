/// Information about the currently focused window, captured
/// BEFORE the hotkey triggers a Waypoint window to open.
#[derive(Debug, Clone)]
pub struct FocusedWindowInfo {
    pub process_name: String,
    pub window_title: String,
    /// 對方視窗的 process id（取得失敗 = None）。foreground_watcher
    /// 用此比對 std::process::id() 以「精確」識別自家視窗，避免 AppImage /
    /// Flatpak 環境下 process_name 不是 "waypoint" 而導致誤判。
    pub pid: Option<u32>,
}

/// 應排除於 context 切換的 Windows 系統 shell 視窗 class。
/// - Shell_TrayWnd / Shell_SecondaryTrayWnd：工作列（主/副螢幕）
/// - Progman / WorkerW：桌面背景視窗
/// - Windows.UI.Core.CoreWindow：開始選單、搜尋、通知中心等 UWP shell
/// 這些 hwnd 的 process 都是 explorer.exe / ShellExperienceHost.exe，
/// 不過濾的話使用者點工作列就會把 active context 切到 explorer，造成筆記亂跳。
#[cfg(target_os = "windows")]
fn is_shell_class(class: &[u16]) -> bool {
    // All excluded names are ASCII. Compare their UTF-16 code units directly.
    ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Progman", "WorkerW", "Windows.UI.Core.CoreWindow"]
        .iter().any(|name| name.len() == class.len() && class.iter().copied().eq(name.bytes().map(u16::from)))
}

#[cfg(target_os = "windows")]
mod process_name;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::HWND;

#[cfg(target_os = "windows")]
pub fn focused_window_reader() -> impl FnMut() -> Option<FocusedWindowInfo> {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let mut process = None;
    move || sample_foreground(|| unsafe { GetForegroundWindow() }, |hwnd| read_window(hwnd, &mut process))
}

#[cfg(target_os = "windows")]
fn sample_foreground(
    mut foreground: impl FnMut() -> HWND,
    mut read: impl FnMut(HWND) -> Option<FocusedWindowInfo>,
) -> Option<FocusedWindowInfo> {
    let mut hwnd = foreground();
    // A process lookup can outlast a focus change. Retry the new foreground
    // once, then yield to the watcher if the user is still switching.
    for _ in 0..2 {
        if hwnd.0.is_null() { return None; }
        let info = read(hwnd);
        let current = foreground();
        if current == hwnd { return info; }
        hwnd = current;
    }
    None
}

#[cfg(target_os = "windows")]
fn read_window(hwnd: HWND, process: &mut Option<process_name::CachedProcess>) -> Option<FocusedWindowInfo> {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW, GetWindowThreadProcessId};
    unsafe {
        // 先讀 class name 過濾 shell 視窗（工作列 / 桌面 / 開始選單）。
        // 比 process_name 過濾更精確：explorer.exe 同時是檔案總管與工作列宿主，
        // 只能靠 class name 區分。
        let mut class_buf = [0u16; 256];
        let class_len = GetClassNameW(hwnd, &mut class_buf);
        if class_len > 0 && is_shell_class(&class_buf[..class_len as usize]) {
            return None;
        }

        let mut title_buf = [0u16; 512];
        let len = GetWindowTextW(hwnd, &mut title_buf);
        let window_title = String::from_utf16_lossy(&title_buf[..len as usize]);

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process_name = process_name::resolve(process, pid)?;

        Some(FocusedWindowInfo { process_name, window_title, pid: Some(pid) })
    }
}

#[cfg(target_os = "macos")]
pub fn get_focused_window() -> Option<FocusedWindowInfo> {
    use objc2_app_kit::NSWorkspace;

    let workspace = unsafe { NSWorkspace::sharedWorkspace() };
    let app = unsafe { workspace.frontmostApplication() }?;

    let process_name = unsafe { app.localizedName() }
        .map(|s| s.to_string())
        .unwrap_or_default();

    // pid 不取：objc2-app-kit 0.2 的 NSRunningApplication.processIdentifier 在沒有 libc
    // feature 時不暴露（v0.2.1 起連續失敗 5 個 mac release 都栽在這）。
    // foreground_watcher::is_self 會用 process_name 比對自家視窗 fallback，效果一樣。
    Some(FocusedWindowInfo {
        process_name: process_name.clone(),
        window_title: process_name,
        pid: None,
    })
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::focused_window_reader;

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
pub fn get_focused_window() -> Option<FocusedWindowInfo> {
    None
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    #[test]
    fn foreground_sample_only_returns_a_window_that_remained_current_during_its_read() {
        let sample = |handles: &[usize]| {
            let mut handles = handles.iter().copied();
            let mut reads = Vec::new();
            let info = super::sample_foreground(
                || super::HWND(handles.next().unwrap() as *mut _),
                |hwnd| {
                    let id = hwnd.0 as usize;
                    reads.push(id);
                    Some(super::FocusedWindowInfo {
                        process_name: id.to_string(), window_title: String::new(), pid: None,
                    })
                },
            );
            (reads, info.map(|info| info.process_name))
        };
        assert_eq!(sample(&[1, 1]), (vec![1], Some("1".into())));
        assert_eq!(sample(&[1, 2, 2]), (vec![1, 2], Some("2".into())));
        assert_eq!(sample(&[1, 2, 3]), (vec![1, 2], None));
        assert_eq!(sample(&[1, 0]), (vec![1], None));
        assert_eq!(sample(&[0]), (vec![], None));
    }

    fn is_shell_class(name: &str) -> bool {
        super::is_shell_class(&name.encode_utf16().collect::<Vec<_>>())
    }

    #[test]
    fn taskbar_classes_excluded() {
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(is_shell_class("Shell_SecondaryTrayWnd"));
    }

    #[test]
    fn desktop_classes_excluded() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("WorkerW"));
    }

    #[test]
    fn start_menu_excluded() {
        assert!(is_shell_class("Windows.UI.Core.CoreWindow"));
    }

    #[test]
    fn explorer_window_not_excluded() {
        // 檔案總管的 hwnd class 是 CabinetWClass，不是 shell class，必須能正常觸發 context 切換
        assert!(!is_shell_class("CabinetWClass"));
        assert!(!is_shell_class("Chrome_WidgetWin_1"));
        assert!(!is_shell_class("Shell_TrayWn界"));
        assert!(!is_shell_class("shell_TrayWnd"));
        assert!(!super::is_shell_class(&[0xd800; 7]));
    }
}
