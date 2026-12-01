use crate::context::detector::FocusedWindowInfo;
use std::time::{Duration, Instant};

pub struct Diagnostics {
    verbose: bool,
    last_process: Option<(String, Option<u32>)>,
    last_report: Option<Instant>,
    failure: Option<&'static str>,
}

impl Diagnostics {
    pub fn new(verbose: bool) -> Self { Self { verbose, last_process: None, last_report: None, failure: None } }

    pub fn observe(&mut self, info: Option<&FocusedWindowInfo>, clock: impl FnOnce() -> Instant) -> Option<String> {
        let failure = match info {
            None => Some("no eligible foreground window"),
            Some(info) if info.process_name.is_empty() => Some("foreground process unavailable"),
            _ => None,
        };
        if let Some(failure) = failure {
            let now = clock();
            let due = self.failure != Some(failure) || self.last_report.is_none_or(|last| now.duration_since(last) >= Duration::from_secs(60));
            self.failure = Some(failure);
            if !due { return None; }
            self.last_report = Some(now);
            return Some(format!("foreground_watcher: {failure}"));
        }
        let recovered = self.failure.take().is_some();
        if !self.verbose { return None; }
        let now = clock();
        let info = info.unwrap();
        let changed = self.last_process.as_ref().is_none_or(|(process, pid)| process != &info.process_name || *pid != info.pid);
        if !recovered && !changed && self.last_report.is_some_and(|last| now.duration_since(last) < Duration::from_secs(30)) { return None; }
        self.last_process = Some((info.process_name.clone(), info.pid));
        self.last_report = Some(now);
        Some(format!("foreground_watcher: {} proc={} pid={:?} title={:?}", if changed { "CHANGE" } else { "heartbeat" }, info.process_name, info.pid, info.window_title))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn info() -> FocusedWindowInfo { FocusedWindowInfo { process_name: "editor.exe".into(), window_title: "private document".into(), pid: Some(7) } }

    #[test]
    fn normal_sampling_does_not_write_heartbeats_or_titles() {
        let mut diagnostics = Diagnostics::new(false);
        let now = Instant::now();
        for _ in 0..3600 { assert!(diagnostics.observe(Some(&info()), || panic!("quiet healthy poll queried the clock")).is_none()); }
        let empty = FocusedWindowInfo { process_name: String::new(), ..info() };
        assert!(!diagnostics.observe(Some(&empty), || now + Duration::from_secs(3600)).unwrap().contains("private document"));
    }

    #[test]
    fn repeated_failures_are_limited_and_recovery_allows_a_new_report() {
        let mut diagnostics = Diagnostics::new(false);
        let now = Instant::now();
        assert!(diagnostics.observe(None, || now).is_some());
        for ms in 1..1000 { assert!(diagnostics.observe(None, || now + Duration::from_millis(ms)).is_none()); }
        assert!(diagnostics.observe(None, || now + Duration::from_secs(60)).is_some());
        assert!(diagnostics.observe(Some(&info()), || now + Duration::from_secs(61)).is_none());
        assert!(diagnostics.observe(None, || now + Duration::from_secs(62)).is_some());
    }

    #[test]
    fn explicit_diagnostics_log_changes_and_thirty_second_heartbeats() {
        let mut diagnostics = Diagnostics::new(true);
        let now = Instant::now();
        assert!(diagnostics.observe(Some(&info()), || now).unwrap().contains("private document"));
        assert!(diagnostics.observe(Some(&info()), || now + Duration::from_secs(29)).is_none());
        assert!(diagnostics.observe(Some(&info()), || now + Duration::from_secs(30)).unwrap().contains("heartbeat"));
        let other = FocusedWindowInfo { pid: Some(8), ..info() };
        assert!(diagnostics.observe(Some(&other), || now + Duration::from_secs(31)).unwrap().contains("CHANGE"));
    }
}
