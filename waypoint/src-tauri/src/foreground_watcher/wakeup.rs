//! Wake on Windows foreground events; retain polling for title/config changes and
//! platforms without a hook. The callback only marks work on this worker thread.
use std::time::Duration;

#[cfg(not(target_os = "windows"))]
pub struct FocusWakeup;

#[cfg(not(target_os = "windows"))]
impl FocusWakeup {
    pub fn new() -> Self { Self }
    pub fn wait(&mut self, timeout: Duration) -> bool { std::thread::sleep(timeout); false }
}

#[cfg(target_os = "windows")]
mod windows_wakeup {
    use super::*;
    use std::{cell::Cell, marker::PhantomData, rc::Rc, time::Instant};
    use windows::Win32::{Foundation::*, UI::{Accessibility::*, WindowsAndMessaging::*}};

    thread_local! { static CHANGED: Cell<bool> = const { Cell::new(false) }; }

    unsafe extern "system" fn changed(_: HWINEVENTHOOK, event: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
        if event == EVENT_SYSTEM_FOREGROUND { CHANGED.with(|value| value.set(true)); }
    }

    struct Hook(HWINEVENTHOOK);
    impl Drop for Hook {
        fn drop(&mut self) { unsafe { let _ = UnhookWinEvent(self.0); } }
    }

    pub struct FocusWakeup {
        hook: Option<Hook>,
        // WinEvent delivery and unhooking belong to the installing thread.
        _thread_bound: PhantomData<Rc<()>>,
    }

    impl FocusWakeup {
        pub fn new() -> Self {
            let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT) };
            let hook = if hook.is_invalid() { None } else { Some(Hook(hook)) };
            crate::write_log_line(if hook.is_some() { "foreground wakeup: WinEventHook installed" } else { "foreground wakeup: hook unavailable, using polling" });
            Self { hook, _thread_bound: PhantomData }
        }

        pub fn wait(&mut self, timeout: Duration) -> bool {
            if self.hook.is_none() { std::thread::sleep(timeout); return false; }
            let deadline = Instant::now() + timeout;
            loop {
                unsafe {
                    let mut message = MSG::default();
                    // Coalesce bursts before sampling the CURRENT foreground window.
                    // Bound each drain so event storms cannot starve the detector.
                    for _ in 0..64 {
                        if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() { break; }
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
                if CHANGED.with(|value| value.replace(false)) { return true; }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() { return false; }
                let result = unsafe { MsgWaitForMultipleObjectsEx(None, remaining.as_millis().max(1).min(u32::MAX as u128) as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
                if result == WAIT_TIMEOUT { return false; }
                if result == WAIT_FAILED {
                    self.hook = None;
                    crate::write_log_line("foreground wakeup: message wait failed, using polling");
                    std::thread::sleep(remaining);
                    return false;
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn foreground_callbacks_coalesce_and_ignore_unrelated_events() {
            CHANGED.with(|value| value.set(false));
            unsafe { changed(HWINEVENTHOOK::default(), EVENT_OBJECT_NAMECHANGE, HWND::default(), 0, 0, 0, 0); }
            assert!(!CHANGED.with(Cell::get));
            for _ in 0..100 {
                unsafe { changed(HWINEVENTHOOK::default(), EVENT_SYSTEM_FOREGROUND, HWND::default(), 0, 0, 0, 0); }
            }
            assert!(CHANGED.with(|value| value.replace(false)));
            assert!(!CHANGED.with(|value| value.replace(false)));
            let mut fallback = FocusWakeup { hook: None, _thread_bound: PhantomData };
            assert!(!fallback.wait(Duration::ZERO));
        }
    }
}

#[cfg(target_os = "windows")]
pub use windows_wakeup::FocusWakeup;
