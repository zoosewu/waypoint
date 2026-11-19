use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

pub fn lock_for(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Weak<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(path).and_then(Weak::upgrade) { return lock; }
    let lock = Arc::new(Mutex::new(()));
    locks.insert(path.to_path_buf(), Arc::downgrade(&lock));
    lock
}

/// Replace a complete file using a unique sibling, never truncating the old target.
/// Callers hold lock_for for read/modify/write transactions, not just the rename.
pub fn write(path: &Path, content: &[u8]) -> io::Result<()> {
    #[cfg(debug_assertions)]
    let started = {
        static PROFILE: OnceLock<bool> = OnceLock::new();
        let enabled = *PROFILE.get_or_init(|| std::env::var_os("WAYPOINT_PROFILE_CONTENT_WRITES").as_deref() == Some(std::ffi::OsStr::new("1")));
        (enabled && path.file_name() == Some(std::ffi::OsStr::new("content.md"))).then(std::time::Instant::now)
    };
    let parent = path.parent().ok_or_else(|| io::Error::other("File must have a parent directory"))?;
    let permissions = match std::fs::metadata(path) {
        Ok(metadata) if metadata.permissions().readonly() => return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Target file is read-only")),
        Ok(metadata) => Some(metadata.permissions()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".waypoint-{}.tmp", uuid::Uuid::new_v4()));
    // If create_new fails, this path is not ours and must never be cleaned up.
    let mut file = OpenOptions::new().create_new(true).write(true).open(&temp)?;
    let result = (|| {
        file.write_all(content)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions)?;
        }
        #[cfg(debug_assertions)]
        let sync_started = started.map(|_| std::time::Instant::now());
        file.sync_all()?;
        #[cfg(debug_assertions)]
        let synced = started.map(|_| std::time::Instant::now());
        drop(file);
        std::fs::rename(&temp, path)?;
        #[cfg(debug_assertions)]
        if let (Some(start), Some(sync), Some(end)) = (started, sync_started, synced) {
            let _ = writeln!(io::stderr().lock(), "[waypoint] content-write bytes={} prepare_us={} sync_us={} publish_us={}",
                content.len(), (sync - start).as_micros(), (end - sync).as_micros(), end.elapsed().as_micros());
        }
        Ok(())
    })();
    if result.is_err() { let _ = std::fs::remove_file(&temp); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_replacements_never_expose_partial_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        write(&path, br#"{"value":"initial"}"#).unwrap();
        std::thread::scope(|scope| {
            for writer in 0..3 {
                let path = &path;
                scope.spawn(move || {
                    for revision in 0..20 {
                        let json = serde_json::json!({"writer":writer,"revision":revision,"body":"x".repeat(10000)});
                        write(path, &serde_json::to_vec(&json).unwrap()).unwrap();
                    }
                });
            }
            for _ in 0..100 {
                let content = std::fs::read(&path).unwrap();
                serde_json::from_slice::<serde_json::Value>(&content).unwrap();
            }
        });
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn failed_replacement_keeps_target_and_cleans_its_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep"), "original").unwrap();
        assert!(write(&target, b"replacement").is_err());
        assert_eq!(std::fs::read_to_string(target.join("keep")).unwrap(), "original");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
