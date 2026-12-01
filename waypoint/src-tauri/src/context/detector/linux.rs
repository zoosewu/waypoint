use super::FocusedWindowInfo;
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

struct Reader {
    conn: RustConnection,
    root: Window,
    active: Atom,
    pid: Atom,
    name: Atom,
    utf8: Atom,
}

impl Reader {
    fn connect() -> Option<Self> {
        let (conn, screen) = RustConnection::connect(None).ok()?;
        let root = conn.setup().roots[screen].root;
        let atom = |name| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
        Some(Self {
            root, active: atom(b"_NET_ACTIVE_WINDOW")?, pid: atom(b"_NET_WM_PID")?,
            name: atom(b"_NET_WM_NAME")?, utf8: atom(b"UTF8_STRING")?, conn,
        })
    }

    fn sample(&self) -> Result<Option<FocusedWindowInfo>, ReplyError> {
        let active = self.conn.get_property(false, self.root, self.active, AtomEnum::WINDOW, 0, 1)?.reply()?;
        let Some(window) = active.value32().and_then(|mut values| values.next()).filter(|id| *id != 0) else {
            return Ok(None);
        };
        // Send independent requests before waiting for any replies.
        let pid = self.conn.get_property(false, window, self.pid, AtomEnum::CARDINAL, 0, 1)?;
        let title = self.conn.get_property(false, window, self.name, self.utf8, 0, 256)?;
        let class = self.conn.get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 256)?;
        let pid = pid.reply().ok().and_then(|r| r.value32()?.next());
        let window_title = title.reply().ok().map(|r| String::from_utf8_lossy(&r.value).into_owned()).unwrap_or_default();
        // WM_CLASS also works in Flatpak, where /proc may not expose the host PID.
        let process_name = class.reply().ok().and_then(|r| {
            let mut parts = r.value.split(|&b| b == 0).filter(|s| !s.is_empty());
            let instance = parts.next()?;
            std::str::from_utf8(parts.next().unwrap_or(instance)).ok().map(str::to_owned)
        }).or_else(|| {
            let comm = std::fs::read_to_string(format!("/proc/{}/comm", pid?)).ok()?;
            Some(comm.trim().to_owned())
        }).unwrap_or_default();
        Ok(Some(FocusedWindowInfo { process_name, window_title, pid }))
    }
}

pub fn focused_window_reader() -> impl FnMut() -> Option<FocusedWindowInfo> {
    let mut reader = None;
    move || {
        if reader.is_none() { reader = Reader::connect(); }
        match reader.as_ref()?.sample() {
            Ok(info) => info,
            Err(_) => { reader = None; None }
        }
    }
}
