//! What is in a window: buttons, fields, links with their names and places, from AT-SPI (the
//! accessibility bus every toolkit speaks). One worker thread with its own small runtime; when a
//! frozen program lets it hang, the thread is abandoned and a new one takes over.

use crate::x;
use parking_lot::Mutex;
use phase_types::{Element, Rect, WindowInfo};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use zbus::Connection;

/// Nodes looked at in one window, and how long that may take.
const MAX_NODES: usize = 2500;
const READ_FOR: Duration = Duration::from_millis(1400);
const JOB_TIMEOUT: Duration = Duration::from_millis(4000);
/// A list with ten thousand rows: the first ones are on the screen.
const MAX_CHILDREN: usize = 400;
const PANEL_TTL: Duration = Duration::from_millis(2500);

const ACC: &str = "org.a11y.atspi.Accessible";
const COMP: &str = "org.a11y.atspi.Component";
const PROPS: &str = "org.freedesktop.DBus.Properties";

/// An object on the accessibility bus.
type Ref = (String, String);

#[derive(Default)]
pub struct RawRead {
    pub window: Vec<Element>,
    pub panel: Vec<Element>,
    pub focused: Option<Element>,
    pub error: String,
}

/// A window as the accessibility bus knows it (all there is on a Wayland desktop that keeps its
/// window list to itself).
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub title: String,
    pub pid: u32,
    pub app: String,
    pub active: bool,
    pub size: (i32, i32),
}

enum Job {
    Read { win: Option<WindowInfo>, panel: bool, reply: Sender<RawRead> },
    Frames(Sender<Vec<Frame>>),
}

pub struct A11y {
    worker: Mutex<Option<Sender<Job>>>,
}

pub struct Pending(Result<Receiver<RawRead>, &'static str>);

impl A11y {
    pub fn new() -> A11y {
        A11y { worker: Mutex::new(None) }
    }

    fn send(&self, j: Job) -> bool {
        let mut w = self.worker.lock();
        if w.is_none() {
            let (tx, rx) = channel::<Job>();
            if std::thread::Builder::new().name("phase-atspi".into()).spawn(move || worker(rx)).is_err() {
                return false;
            }
            *w = Some(tx);
        }
        let ok = w.as_ref().is_some_and(|tx| tx.send(j).is_ok());
        if !ok {
            *w = None;
        }
        ok
    }

    pub fn start_read(&self, win: Option<WindowInfo>, panel: bool) -> Pending {
        let (reply, rx) = channel();
        Pending(if self.send(Job::Read { win, panel, reply }) { Ok(rx) } else { Err("the accessibility worker could not start") })
    }

    pub fn finish_read(&self, p: Pending) -> RawRead {
        match p.0 {
            Err(e) => RawRead { error: e.into(), ..Default::default() },
            Ok(rx) => rx.recv_timeout(JOB_TIMEOUT).unwrap_or_else(|_| {
                log::warn!("the accessibility bus did not answer in {JOB_TIMEOUT:?}; abandoning the worker");
                *self.worker.lock() = None;
                RawRead { error: "the accessibility bus timed out (the app may be busy)".into(), ..Default::default() }
            }),
        }
    }

    pub fn frames(&self) -> Vec<Frame> {
        let (tx, rx) = channel();
        if !self.send(Job::Frames(tx)) {
            return vec![];
        }
        rx.recv_timeout(Duration::from_millis(1500)).unwrap_or_default()
    }
}

fn worker(rx: Receiver<Job>) {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let mut bus: Option<Bus> = None;
    let mut panel: Option<(Instant, Vec<Element>)> = None;
    while let Ok(job) = rx.recv() {
        rt.block_on(async {
            if bus.as_ref().is_none_or(|b| b.c.is_closed()) {
                bus = match Bus::connect().await {
                    Ok(b) => Some(b),
                    Err(e) => {
                        log::warn!("no accessibility bus: {e}");
                        None
                    }
                };
            }
            match job {
                Job::Frames(tx) => {
                    let v = match &mut bus {
                        Some(b) => b.frames().await,
                        None => vec![],
                    };
                    let _ = tx.send(v);
                }
                Job::Read { win, panel: want_panel, reply } => {
                    let mut out = RawRead::default();
                    match &mut bus {
                        None => out.error = "no accessibility bus (at-spi2-core is not installed or not running)".into(),
                        Some(b) => {
                            if let Some(w) = &win {
                                match b.read(w).await {
                                    Ok(v) => out.window = v,
                                    Err(e) => out.error = e,
                                }
                                out.focused = out.window.iter().find(|e| e.focused).cloned();
                            }
                            if want_panel {
                                if panel.as_ref().is_none_or(|(t, _)| t.elapsed() > PANEL_TTL) {
                                    panel = Some((Instant::now(), b.panel().await));
                                }
                                out.panel = panel.as_ref().map(|(_, v)| v.clone()).unwrap_or_default();
                            }
                        }
                    }
                    let _ = reply.send(out);
                }
            }
        });
    }
}

struct Bus {
    c: Connection,
    pids: HashMap<String, u32>,
}

struct Node {
    r: Ref,
    role: u32,
    state: u64,
    kids: Vec<Ref>,
    name: String,
    rect: Rect,
}

const ACTIVE: u64 = 1 << 1;
const ENABLED: u64 = 1 << 8;
const FOCUSED: u64 = 1 << 12;
const SENSITIVE: u64 = 1 << 24;
const SHOWING: u64 = 1 << 25;

/// AT-SPI's role numbers → the names phase uses for them (those of UI Automation).
pub fn role_name(r: u32) -> &'static str {
    match r {
        43 | 62 | 129 => "button",
        7 | 130 => "checkbox",
        44 => "radiobutton",
        11 => "combobox",
        40 | 60 | 61 | 77 | 79 | 12 => "edit",
        88 => "hyperlink",
        8 | 35 | 45 | 59 => "menuitem",
        33 | 41 => "menu",
        34 => "menubar",
        37 => "tabitem",
        38 => "tab",
        32 | 13 => "listitem",
        31 | 98 => "list",
        91 => "treeitem",
        65 | 66 => "tree",
        56 | 90 => "dataitem",
        55 => "table",
        10 | 47 | 57 | 58 => "headeritem",
        51 | 15 => "slider",
        52 => "spinner",
        26 | 27 | 80 => "image",
        82 | 92..=96 => "document",
        29 | 73 | 81 | 83 | 116 | 101 | 102 | 105 | 122 | 123 => "text",
        42 | 103 => "progressbar",
        48 => "scrollbar",
        50 => "separator",
        54 => "statusbar",
        63 => "toolbar",
        64 => "tooltip",
        104 => "titlebar",
        16 | 23 | 69 | 2 => "window",
        99 | 85 | 87 | 110 => "group",
        _ => "pane",
    }
}

/// Roles that are only there to hold others: their name and place are not asked for.
fn only_holds(role: &str) -> bool {
    matches!(role, "pane" | "group" | "scrollbar" | "separator" | "toolbar" | "tab" | "list" | "tree" | "table" | "titlebar" | "menubar" | "statusbar" | "tooltip")
}

/// Where the elements of a window are on the screen. Programs count from the screen, from their
/// window, or (GTK 4, Wayland) do not know: the window's own frame, whose place is known, tells.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub k: f64,
    pub dx: f64,
    pub dy: f64,
}

impl Place {
    /// `said`: the frame's place as the program gives it; `real`: the window (with the shadow a
    /// GTK program draws around itself), `shadow`: how wide that is.
    pub fn of(said: Rect, real: Rect, shadow: (i32, i32, i32, i32)) -> Place {
        let inner = Rect::new(real.x + shadow.0, real.y + shadow.2, real.w - shadow.0 - shadow.1, real.h - shadow.2 - shadow.3);
        if said.is_empty() || real.is_empty() {
            return Place { k: 1.0, dx: real.x as f64, dy: real.y as f64 };
        }
        // which of the two did it measure, and in what size of pixel?
        let fits = |r: Rect| {
            let k = r.w as f64 / said.w as f64;
            let nice = [1.0, 1.25, 1.5, 1.75, 2.0, 3.0].iter().copied().min_by(|a: &f64, b: &f64| (a - k).abs().total_cmp(&(b - k).abs())).unwrap_or(1.0);
            (((k - nice).abs() + (r.h as f64 / said.h as f64 - nice).abs()), nice)
        };
        let (a, b) = (fits(inner), fits(real));
        let (r, k) = if a.0 <= b.0 { (inner, a.1) } else { (real, b.1) };
        Place { k, dx: r.x as f64 - said.x as f64 * k, dy: r.y as f64 - said.y as f64 * k }
    }

    pub fn put(&self, r: Rect) -> Rect {
        let f = |v: i32, d: f64| (v as f64 * self.k + d).round() as i32;
        Rect::new(f(r.x, self.dx), f(r.y, self.dy), (r.w as f64 * self.k).round() as i32, (r.h as f64 * self.k).round() as i32)
    }
}

impl Bus {
    async fn connect() -> Result<Bus, String> {
        let e = |e: zbus::Error| e.to_string();
        let session = Connection::session().await.map_err(e)?;
        let m = session.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some("org.a11y.Bus"), "GetAddress", &()).await.map_err(e)?;
        let addr: String = m.body().deserialize().map_err(e)?;
        // browsers and Electron programs only describe themselves when somebody wants it
        let on = session.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some(PROPS), "Get", &("org.a11y.Status", "IsEnabled")).await;
        let on = on.ok().and_then(|m| m.body().deserialize::<zbus::wire::OwnedVariant>().ok()).and_then(|v| bool::try_from(v).ok()).unwrap_or(true);
        if !on {
            log::info!("accessibility: switched on for this desktop, so that programs describe their windows");
            let _ = session.call_method(Some("org.a11y.Bus"), "/org/a11y/bus", Some(PROPS), "Set", &("org.a11y.Status", "IsEnabled", zbus::wire::Variant::from(true))).await;
        }
        let c = zbus::connection::Builder::address(addr.as_str()).method_timeout(Duration::from_millis(900)).build().await.map_err(e)?;
        Ok(Bus { c, pids: HashMap::new() })
    }

    async fn kids(&self, r: &Ref) -> Vec<Ref> {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some(ACC), "GetChildren", &()).await else { return vec![] };
        let v: Vec<(String, zbus::wire::OwnedObjectPath)> = m.body().deserialize().unwrap_or_default();
        v.into_iter().take(MAX_CHILDREN).map(|(b, p)| (if b.is_empty() { r.0.clone() } else { b }, p.as_str().to_string())).filter(|(_, p)| p != "/org/a11y/atspi/null").collect()
    }

    async fn name(&self, r: &Ref) -> String {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some(PROPS), "Get", &(ACC, "Name")).await else { return String::new() };
        m.body().deserialize::<zbus::wire::OwnedVariant>().ok().and_then(|v| String::try_from(v).ok()).unwrap_or_default()
    }

    async fn role(&self, r: &Ref) -> u32 {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some(ACC), "GetRole", &()).await else { return 0 };
        m.body().deserialize().unwrap_or(0)
    }

    async fn state(&self, r: &Ref) -> u64 {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some(ACC), "GetState", &()).await else { return 0 };
        let v: Vec<u32> = m.body().deserialize().unwrap_or_default();
        v.first().copied().unwrap_or(0) as u64 | (v.get(1).copied().unwrap_or(0) as u64) << 32
    }

    /// 0: from the corner of the screen, as far as the program knows it.
    async fn extents(&self, r: &Ref) -> Rect {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some(COMP), "GetExtents", &0u32).await else { return Rect::default() };
        let (x, y, w, h): (i32, i32, i32, i32) = m.body().deserialize().unwrap_or_default();
        // "I do not know" comes as the smallest number there is
        if x < -100_000 || y < -100_000 || w <= 0 || h <= 0 {
            return Rect::default();
        }
        Rect::new(x, y, w, h)
    }

    async fn text(&self, r: &Ref) -> String {
        let Ok(m) = self.c.call_method(Some(r.0.as_str()), r.1.as_str(), Some("org.a11y.atspi.Text"), "GetText", &(0i32, 200i32)).await else { return String::new() };
        // an object replacement character stands for a picture or a link in the text
        m.body().deserialize::<String>().unwrap_or_default().replace('\u{FFFC}', "").chars().take(200).collect()
    }

    async fn pid(&mut self, bus: &str) -> u32 {
        if let Some(p) = self.pids.get(bus) {
            return *p;
        }
        let m = self.c.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetConnectionUnixProcessID", &bus).await;
        let p: u32 = m.ok().and_then(|m| m.body().deserialize().ok()).unwrap_or(0);
        if p != 0 {
            self.pids.insert(bus.to_string(), p);
        }
        p
    }

    async fn programs(&mut self) -> Vec<(Ref, u32)> {
        let root = ("org.a11y.atspi.Registry".to_string(), "/org/a11y/atspi/accessible/root".to_string());
        let mut out = Vec::new();
        for r in self.kids(&root).await {
            let p = self.pid(&r.0).await;
            if p != std::process::id() {
                out.push((r, p));
            }
        }
        out
    }

    /// The top-level object of a window: of its process, the one that is active or has its title.
    async fn frame(&mut self, w: &WindowInfo) -> Option<Ref> {
        let mut all = self.programs().await;
        // a sandboxed program speaks through a proxy with another process id: then the title decides
        all.sort_by_key(|(_, p)| *p != w.pid);
        let mut second: Option<Ref> = None;
        for (app, pid) in all {
            let own = pid == w.pid && pid != 0;
            for f in self.kids(&app).await {
                let (state, name) = futures_util::join!(self.state(&f), self.name(&f));
                let same = !name.is_empty() && (name == w.title || w.title.starts_with(&name) || name.starts_with(&w.title));
                if same && (own || state & ACTIVE != 0) {
                    return Some(f);
                }
                if own && (state & ACTIVE != 0 || second.is_none()) && state & SHOWING != 0 {
                    second = Some(f);
                }
            }
            if own && second.is_some() {
                return second;
            }
        }
        second
    }

    async fn look(&self, r: Ref) -> Node {
        let (role, state) = futures_util::join!(self.role(&r), self.state(&r));
        let mut n = Node { r, role, state, kids: vec![], name: String::new(), rect: Rect::default() };
        if state & SHOWING == 0 && !matches!(role_name(role), "window") {
            return n;
        }
        if only_holds(role_name(role)) {
            n.kids = self.kids(&n.r).await;
        } else {
            let (k, a, b) = futures_util::join!(self.kids(&n.r), self.name(&n.r), self.extents(&n.r));
            (n.kids, n.name, n.rect) = (k, a, b);
        }
        n
    }

    /// Everything that shows below `top`, level by level, all of one level asked at once.
    async fn walk(&self, top: Ref) -> Vec<Node> {
        let t0 = Instant::now();
        let mut out: Vec<Node> = Vec::new();
        let mut level = vec![top];
        while !level.is_empty() && out.len() < MAX_NODES && t0.elapsed() < READ_FOR {
            let mut next = Vec::new();
            for part in level.chunks(160) {
                let got = futures_util::future::join_all(part.iter().map(|r| self.look(r.clone()))).await;
                for mut n in got {
                    next.append(&mut n.kids);
                    out.push(n);
                }
                if t0.elapsed() > READ_FOR {
                    break;
                }
            }
            level = next;
        }
        out
    }

    async fn elements(&self, nodes: Vec<Node>, place: Place, window: &str) -> Vec<Element> {
        let mut out = Vec::new();
        for n in nodes {
            let role = role_name(n.role);
            if n.state & SHOWING == 0 || n.rect.is_empty() {
                continue;
            }
            let secret = n.role == 40;
            let value = if role == "edit" && !secret { self.text(&n.r).await } else { String::new() };
            out.push(Element {
                id: 0,
                role: role.into(),
                name: n.name,
                value,
                rect: place.put(n.rect),
                enabled: n.state & (ENABLED | SENSITIVE) != 0,
                focused: n.state & FOCUSED != 0 && role != "window",
                is_password: secret,
                automation_id: String::new(),
                window: window.into(),
            });
        }
        out
    }

    async fn read(&mut self, w: &WindowInfo) -> Result<Vec<Element>, String> {
        let Some(f) = self.frame(w).await else {
            return Err(format!("“{}” tells the accessibility bus nothing about itself", w.title));
        };
        let said = self.extents(&f).await;
        let place = match crate::wayland::real_place(w) {
            // GTK 3 gives the frame with the title bar the window manager drew; what is in it, right
            Some(_) if (said.w, said.h) == (w.rect.w, w.rect.h) => Place { k: 1.0, dx: (w.rect.x - said.x) as f64, dy: (w.rect.y - said.y) as f64 },
            Some((r, shadow)) => Place::of(said, r, shadow),
            // nobody knows where the window is; if it fills the work area, that is where
            None => {
                let (sw, sh) = x::screen_size();
                let wa = crate::windows::work_area(sw as i32 / 2, sh as i32 / 2);
                let k = x::scale();
                let full = |r: Rect| (r.w as f64 / k - said.w as f64).abs() < 4.0 && (r.h as f64 / k - said.h as f64).abs() < 40.0;
                match [wa, Rect::new(0, 0, sw as i32, sh as i32)].into_iter().find(|r| full(*r)) {
                    Some(r) => Place::of(said, r, (0, 0, 0, 0)),
                    None => return Err("this desktop does not say where the window is; its texts are read from the picture".into()),
                }
            }
        };
        let nodes = self.walk(f).await;
        Ok(self.elements(nodes, place, &w.title).await)
    }

    /// The desktop's own bar and dock.
    async fn panel(&mut self) -> Vec<Element> {
        const SHELLS: [&str; 12] = ["gnome-shell", "plasmashell", "xfce4-panel", "mate-panel", "cinnamon", "lxqt-panel", "lxpanel", "budgie-panel", "tint2", "waybar", "cosmic-panel", "unity-panel"];
        for (app, pid) in self.programs().await {
            let p = crate::windows::process_name(pid);
            if !SHELLS.iter().any(|s| p.starts_with(s)) {
                continue;
            }
            let mut nodes = Vec::new();
            for f in self.kids(&app).await.into_iter().take(6) {
                nodes.append(&mut self.walk(f).await);
            }
            let k = if x::wayland() { x::scale() } else { 1.0 };
            let (dx, dy) = if x::wayland() { (0, 0) } else { x::origin() };
            let mut v = self.elements(nodes, Place { k, dx: -dx as f64, dy: -dy as f64 }, "Taskbar").await;
            v.retain(|e| !matches!(e.role.as_str(), "window" | "text" | "image"));
            v.iter_mut().for_each(|e| e.focused = false);
            return v;
        }
        vec![]
    }

    async fn frames(&mut self) -> Vec<Frame> {
        let mut out = Vec::new();
        for (app, pid) in self.programs().await {
            let program = crate::windows::process_name(pid);
            if program.starts_with("gnome-shell") || program.starts_with("plasmashell") {
                continue;
            }
            let label = self.name(&app).await;
            for f in self.kids(&app).await {
                let (state, title, r, role) = futures_util::join!(self.state(&f), self.name(&f), self.extents(&f), self.role(&f));
                if title.is_empty() || role_name(role) != "window" || state & SHOWING == 0 {
                    continue;
                }
                out.push(Frame { title, pid, app: if program.is_empty() || program == "xdg-dbus-proxy" { label.to_lowercase() } else { program.clone() }, active: state & ACTIVE != 0, size: (r.w, r.h) });
            }
        }
        out.sort_by_key(|f| !f.active);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_elements_really_are() {
        let win = Rect::new(300, 200, 800, 600);
        // GTK 3, Qt: from the corner of the screen
        let p = Place::of(win, win, (0, 0, 0, 0));
        assert_eq!(p.put(Rect::new(310, 260, 80, 30)), Rect::new(310, 260, 80, 30));
        // GTK 4: from the corner of the window
        let p = Place::of(Rect::new(0, 0, 800, 600), win, (0, 0, 0, 0));
        assert_eq!(p.put(Rect::new(10, 60, 80, 30)), Rect::new(310, 260, 80, 30));
        // … with a shadow of 26 px around it that it does not count
        let p = Place::of(Rect::new(0, 0, 748, 548), win, (26, 26, 23, 29));
        assert_eq!(p.put(Rect::new(10, 60, 80, 30)), Rect::new(336, 283, 80, 30));
        // a display at 200 %, counted in points
        let p = Place::of(Rect::new(0, 0, 400, 300), win, (0, 0, 0, 0));
        assert_eq!((p.k, p.put(Rect::new(10, 60, 80, 30))), (2.0, Rect::new(320, 320, 160, 60)));
        // a frame that says nothing
        assert_eq!(Place::of(Rect::default(), win, (0, 0, 0, 0)).put(Rect::new(1, 2, 3, 4)), Rect::new(301, 202, 3, 4));
    }

    #[test]
    fn roles() {
        for (n, r) in [(43, "button"), (79, "edit"), (40, "edit"), (88, "hyperlink"), (35, "menuitem"), (37, "tabitem"), (29, "text"), (95, "document"), (39, "pane"), (999, "pane")] {
            assert_eq!(role_name(n), r, "{n}");
        }
        assert!(only_holds("pane") && !only_holds("button"));
    }
}
