use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};

pub(super) struct CachedProcess {
    pid: u32,
    handle: OwnedHandle,
    name: String,
}

impl CachedProcess {
    fn matches(&self, pid: u32) -> bool {
        self.pid == pid && unsafe { WaitForSingleObject(HANDLE(self.handle.as_raw_handle()), 0) == WAIT_TIMEOUT }
    }
}

fn executable_name(handle: HANDLE, buffer: &mut [u16]) -> windows::core::Result<String> {
    let query = |buffer: &mut [u16]| -> windows::core::Result<String> {
        let mut len = buffer.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, windows::core::PWSTR(buffer.as_mut_ptr()), &mut len)?;
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        Ok(std::path::Path::new(&path).file_name().and_then(|s| s.to_str()).unwrap_or(&path).to_owned())
    };
    match query(buffer) {
        Err(error) if error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => query(&mut vec![0; 32768]),
        result => result,
    }
}

pub(super) fn resolve(cache: &mut Option<CachedProcess>, pid: u32) -> Option<String> {
    if let Some(process) = cache.as_ref().filter(|process| process.matches(pid)) {
        return Some(process.name.clone());
    }
    *cache = None;
    unsafe {
        // Some processes allow image queries but deny synchronization. Those
        // still participate in detection through the original uncached path.
        let (handle, can_wait) = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) {
            Ok(handle) => (handle, true),
            Err(_) => (OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?, false),
        };
        let process = OwnedHandle::from_raw_handle(handle.0);
        let name = executable_name(handle, &mut [0u16; 512]).ok()?;
        if can_wait { *cache = Some(CachedProcess { pid, handle: process, name: name.clone() }); }
        Some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    #[test]
    fn short_image_buffer_retries_with_the_same_process_handle() {
        let handle = unsafe { windows::Win32::System::Threading::GetCurrentProcess() };
        let exe = std::env::current_exe().unwrap();
        assert_eq!(executable_name(handle, &mut [0; 2]).unwrap(), exe.file_name().unwrap().to_string_lossy());
    }

    #[test]
    fn cached_identity_expires_when_the_process_exits() {
        let mut child = Command::new("cmd.exe").args(["/D", "/Q"])
            .creation_flags(0x08000000).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let mut cache = None;
        let pid = child.id();
        assert!(resolve(&mut cache, pid).unwrap().eq_ignore_ascii_case("cmd.exe"));
        let process = cache.as_ref().unwrap();
        assert!(process.matches(pid));
        assert!(!process.matches(std::process::id()));
        let handle = process.handle.as_raw_handle();
        assert!(resolve(&mut cache, pid).unwrap().eq_ignore_ascii_case("cmd.exe"));
        assert_eq!(cache.as_ref().unwrap().handle.as_raw_handle(), handle);
        child.stdin.take().unwrap().write_all(b"exit\r\n").unwrap();
        child.wait().unwrap();
        assert!(!cache.as_ref().unwrap().matches(pid));
    }
}
