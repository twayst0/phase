//! The X server: one connection for everything that asks and answers. Under Wayland this is
//! XWayland: the bar and the agent cursor live there, and the windows of X11 programs.
//!
//! Coordinates outside this crate are pixels from the top-left of the primary monitor; the X
//! server counts from the top-left of all monitors together. [`origin`] is the difference.

use parking_lot::Mutex;
use phase_types::Rect;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        UTF8_STRING,
        WM_CHANGE_STATE,
        WM_STATE,
        _GTK_FRAME_EXTENTS,
        _NET_ACTIVE_WINDOW,
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_CLOSE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_FRAME_EXTENTS,
        _NET_MOVERESIZE_WINDOW,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_BELOW,
        _NET_WM_WINDOW_OPACITY,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WORKAREA,
        _XROOTPMAP_ID,
    }
}

pub struct X {
    pub conn: RustConnection,
    pub screen: usize,
    pub root: Window,
    pub atoms: Atoms,
}

pub fn connect() -> anyhow::Result<X> {
    let (conn, screen) = RustConnection::connect(None).map_err(|e| anyhow::anyhow!("no X display ({e})"))?;
    let root = conn.setup().roots[screen].root;
    let atoms = Atoms::new(&conn)?.reply()?;
    Ok(X { conn, screen, root, atoms })
}

/// The shared connection (None: neither X11 nor XWayland is there).
pub fn get() -> Option<&'static X> {
    static X_: OnceLock<Option<X>> = OnceLock::new();
    X_.get_or_init(|| match connect() {
        Ok(x) => Some(x),
        Err(e) => {
            log::warn!("{e:#}");
            None
        }
    })
    .as_ref()
}

pub fn need() -> anyhow::Result<&'static X> {
    get().ok_or_else(|| anyhow::anyhow!("no X display: phase needs X11, or XWayland in a Wayland session"))
}

/// Is this a Wayland session? (Then the screen and the input belong to the compositor.)
pub fn wayland() -> bool {
    static W: OnceLock<bool> = OnceLock::new();
    *W.get_or_init(|| match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("x11") => false,
        Ok("wayland") => true,
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
    })
}

/// (rectangle in X coordinates, is it the primary one), the primary monitor first.
pub fn monitors() -> Vec<(Rect, bool)> {
    static CACHE: Mutex<Option<(Instant, Vec<(Rect, bool)>)>> = Mutex::new(None);
    if let Some((t, v)) = &*CACHE.lock() {
        if t.elapsed() < Duration::from_millis(1500) {
            return v.clone();
        }
    }
    let v = ask_monitors().unwrap_or_default();
    *CACHE.lock() = Some((Instant::now(), v.clone()));
    v
}

fn ask_monitors() -> Option<Vec<(Rect, bool)>> {
    let x = get()?;
    let mut v: Vec<(Rect, bool)> = x
        .conn
        .randr_get_monitors(x.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| r.monitors.iter().map(|m| (Rect::new(m.x as i32, m.y as i32, m.width as i32, m.height as i32), m.primary)).collect())
        .unwrap_or_default();
    v.retain(|(r, _)| !r.is_empty());
    if v.is_empty() {
        let g = x.conn.get_geometry(x.root).ok()?.reply().ok()?;
        v.push((Rect::new(0, 0, g.width as i32, g.height as i32), true));
    }
    if !v.iter().any(|m| m.1) {
        // nobody says which is the primary one: the one at the origin
        let i = v.iter().position(|(r, _)| r.x == 0 && r.y == 0).unwrap_or(0);
        v[i].1 = true;
    }
    v.sort_by_key(|m| !m.1);
    Some(v)
}

/// Where the primary monitor begins in X coordinates.
pub fn origin() -> (i32, i32) {
    monitors().first().map(|(r, _)| (r.x, r.y)).unwrap_or((0, 0))
}

pub fn to_x(x: i32, y: i32) -> (i32, i32) {
    let o = origin();
    (x + o.0, y + o.1)
}

pub fn from_x(r: Rect) -> Rect {
    let o = origin();
    Rect::new(r.x - o.0, r.y - o.1, r.w, r.h)
}

pub fn screen_size() -> (u32, u32) {
    monitors().first().map(|(r, _)| (r.w.max(1) as u32, r.h.max(1) as u32)).unwrap_or((1, 1))
}

/// 1.0 = 96 dpi: what the desktop tells its programs (Xft.dpi, GDK_SCALE).
pub fn scale() -> f64 {
    static CACHE: Mutex<Option<(Instant, f64)>> = Mutex::new(None);
    if let Some((t, v)) = *CACHE.lock() {
        if t.elapsed() < Duration::from_secs(5) {
            return v;
        }
    }
    let gdk = std::env::var("GDK_SCALE").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v >= 1.0);
    let xft = get()
        .and_then(|x| x11rb::resource_manager::new_from_default(&x.conn).ok())
        .and_then(|db| db.get_value::<f64>("Xft.dpi", "").ok().flatten())
        .map(|d| d / 96.0)
        .filter(|s| (0.5..=6.0).contains(s));
    let v = gdk.or(xft).unwrap_or(1.0).max(1.0);
    *CACHE.lock() = Some((Instant::now(), v));
    v
}

impl X {
    pub fn cards(&self, w: Window, prop: u32) -> Vec<u32> {
        self.conn
            .get_property(false, w, prop, AtomEnum::ANY, 0, 4096)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    pub fn text(&self, w: Window, prop: u32) -> String {
        self.conn
            .get_property(false, w, prop, AtomEnum::ANY, 0, 2048)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string())
            .unwrap_or_default()
    }

    /// The window's place on the root window (without the window manager's frame).
    pub fn rect(&self, w: Window) -> Option<Rect> {
        let g = self.conn.get_geometry(w).ok()?.reply().ok()?;
        let t = self.conn.translate_coordinates(w, self.root, 0, 0).ok()?.reply().ok()?;
        Some(Rect::new(t.dst_x as i32, t.dst_y as i32, g.width as i32, g.height as i32))
    }

    /// The child of the root window this one lives in: itself, or the window manager's frame.
    pub fn top(&self, w: Window) -> Window {
        let mut cur = w;
        for _ in 0..16 {
            match self.conn.query_tree(cur).ok().and_then(|c| c.reply().ok()) {
                Some(t) if t.parent == 0 || t.parent == t.root => return cur,
                Some(t) => cur = t.parent,
                None => return cur,
            }
        }
        cur
    }

    /// Ask the window manager for something (EWMH messages go to the root window).
    pub fn tell_wm(&self, w: Window, ty: u32, data: [u32; 5]) -> anyhow::Result<()> {
        use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
        let ev = ClientMessageEvent::new(32, w, ty, data);
        self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ev)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Does somebody blend transparent windows (a compositor)?
    pub fn composited(&self) -> bool {
        let name = format!("_NET_WM_CM_S{}", self.screen);
        self.conn
            .intern_atom(true, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok())
            .filter(|a| a.atom != 0)
            .and_then(|a| self.conn.get_selection_owner(a.atom).ok())
            .and_then(|c| c.reply().ok())
            .is_some_and(|r| r.owner != 0)
    }
}
