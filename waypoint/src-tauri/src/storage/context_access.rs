//! Short, process-local filesystem transactions. Never hold these guards across
//! await points or OS/window calls. Nested storage helpers share the outer guard.
use std::cell::Cell;
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

static ACCESS: RwLock<()> = RwLock::new(());
thread_local! { static DEPTH: Cell<usize> = const { Cell::new(0) }; }

pub struct Access {
    _read: Option<RwLockReadGuard<'static, ()>>,
    _write: Option<RwLockWriteGuard<'static, ()>>,
}

pub fn read() -> Access {
    let nested = DEPTH.with(|depth| depth.get() > 0);
    let guard = if nested { None } else { Some(ACCESS.read().expect("context storage lock poisoned")) };
    DEPTH.with(|depth| depth.set(depth.get() + 1));
    Access { _read: guard, _write: None }
}

pub fn write() -> Access {
    assert!(DEPTH.with(|depth| depth.get() == 0), "context transactions cannot upgrade a read lock");
    let guard = ACCESS.write().expect("context storage lock poisoned");
    DEPTH.with(|depth| depth.set(1));
    Access { _read: None, _write: Some(guard) }
}

impl Drop for Access {
    fn drop(&mut self) { DEPTH.with(|depth| depth.set(depth.get() - 1)); }
}
