//! What is in the window in front, through the Accessibility API, on a worker thread of its own.
//! A hung worker is abandoned and replaced (an app that is busy answers nothing).

use crate::ax::{self, El};
use crate::{roles, sys, windows};
use objc2_application_services::{AXCopyMultipleAttributeOptions, AXError, AXUIElement};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CGRect};
use parking_lot::Mutex;
use phase_types::{Element, Rect};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Cap on elements looked at in one window (long lists, big pages) …
const MAX_NODES: usize = 3000;
const MAX_DEPTH: usize = 60;
/// … and on the time that may take; what was read by then is used.
const MAX_TIME: Duration = Duration::from_millis(1600);
/// How long a caller waits for the worker before giving up on this snapshot.
const JOB_TIMEOUT: Duration = Duration::from_millis(4000);
/// The Dock rarely changes: reuse it for this long.
const DOCK_TTL: Duration = Duration::from_millis(2500);
/// A Chromium app is not asked for its pages more often than this.
const WAKE_AGAIN: Duration = Duration::from_secs(40);

pub struct RawRead {
    pub window: Vec<Element>,
    /// the Dock and the menu bar
    pub bars: Vec<Element>,
    pub focused: Option<Element>,
    pub error: String,
}

/// What to read: the app in front and (0 = none of its own) the number of its window.
#[derive(Clone, Copy, Default)]
pub struct Target {
    pub pid: i32,
    pub window: u32,
}

enum Job {
    /// None = only the focused element
    Read(Option<Target>, Sender<RawRead>),
    /// where the text cursor is
    Caret(Sender<Option<Rect>>),
    Warm,
}

#[derive(Default)]
pub struct Tree {
    worker: Mutex<Option<Sender<Job>>>,
}

impl Tree {
    fn send(&self, job: Job) -> bool {
        let mut w = self.worker.lock();
        if w.is_none() {
            let (tx, rx) = channel::<Job>();
            if std::thread::Builder::new().name("phase-ax".into()).spawn(move || worker(rx)).is_err() {
                return false;
            }
            *w = Some(tx);
        }
        let ok = w.as_ref().is_some_and(|tx| tx.send(job).is_ok());
        if !ok {
            *w = None;
        }
        ok
    }

    /// Start the worker and read the Dock now, so the first real snapshot is already warm.
    pub fn warm(&self) {
        self.send(Job::Warm);
    }

    /// Queue a read and return at once (the caller can do other work meanwhile).
    pub fn start(&self, t: Option<Target>) -> Option<Receiver<RawRead>> {
        let (tx, rx) = channel();
        self.send(Job::Read(t, tx)).then_some(rx)
    }

    /// Never fails: what went wrong is in `RawRead::error`.
    pub fn finish(&self, rx: Option<Receiver<RawRead>>) -> RawRead {
        let none = |e: &str| RawRead { window: vec![], bars: vec![], focused: None, error: e.to_string() };
        let Some(rx) = rx else { return none("the accessibility worker could not start") };
        rx.recv_timeout(JOB_TIMEOUT).unwrap_or_else(|_| {
            log::warn!("the Accessibility API did not answer in {JOB_TIMEOUT:?}; abandoning the worker");
            *self.worker.lock() = None; // the stuck thread ends when its channel closes
            none("the app did not answer the Accessibility API (it may be busy)")
        })
    }

    pub fn caret(&self) -> Option<Rect> {
        let (tx, rx) = channel();
        if !self.send(Job::Caret(tx)) {
            return None;
        }
        rx.recv_timeout(Duration::from_millis(300)).ok().flatten()
    }
}

// ───────────────────────────── the text cursor, for the overlay ─────────────────────────────

/// Where the text cursor was a moment ago. Asked for 30 times a second by the overlay, which must
/// not wait for another program: a thread of its own keeps the answer fresh while it is wanted.
pub fn caret_now() -> Option<Rect> {
    struct Seen {
        at: Mutex<(u64, Option<Rect>)>,
        ask: Mutex<Sender<()>>,
    }
    static S: OnceLock<Seen> = OnceLock::new();
    let s = S.get_or_init(|| {
        let (tx, rx) = channel::<()>();
        let _ = std::thread::Builder::new().name("phase-caret".into()).spawn(move || {
            let tree = Tree::default();
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let r = tree.caret();
                if let Some(s) = S.get() {
                    *s.at.lock() = (sys::ms(), r);
                }
            }
        });
        Seen { at: Mutex::new((0, None)), ask: Mutex::new(tx) }
    });
    let _ = s.ask.lock().send(());
    let (at, r) = *s.at.lock();
    // older than this it says nothing about now
    r.filter(|_| sys::ms().saturating_sub(at) < 600)
}

// ───────────────────────────── the worker ─────────────────────────────

/// What is asked about every element, in one question.
const ASK: [&str; 11] = ["AXRole", "AXSubrole", "AXTitle", "AXDescription", "AXPosition", "AXSize", "AXEnabled", "AXFocused", "AXIdentifier", "AXPlaceholderValue", "AXChildren"];

struct Node {
    role: String,
    subrole: String,
    title: String,
    about: String,
    frame: Option<CGRect>,
    enabled: bool,
    focused: bool,
    id: String,
    hint: String,
    children: Vec<El>,
}

struct Reader {
    names: CFRetained<CFArray<CFString>>,
    system: El,
}

impl Reader {
    fn new() -> Reader {
        let names: Vec<CFRetained<CFString>> = ASK.iter().map(|n| CFString::from_static_str(n)).collect();
        Reader { names: CFArray::from_retained_objects(&names), system: ax::system() }
    }

    fn node(&self, el: &AXUIElement) -> Option<Node> {
        let mut v: *const CFArray = std::ptr::null();
        let e = unsafe { el.copy_multiple_attribute_values(self.names.as_opaque(), AXCopyMultipleAttributeOptions::empty(), NonNull::from(&mut v)) };
        let v = unsafe { CFRetained::from_raw(NonNull::new(v as *mut CFArray)?) };
        if e != AXError::Success {
            return None;
        }
        // one value per question; what an element does not have comes back as an error value
        let v: &CFArray<CFType> = unsafe { v.cast_unchecked() };
        let at = |i: usize| v.get(i);
        let text = |i: usize| at(i).and_then(|x| x.downcast_ref::<CFString>().map(|s| s.to_string())).unwrap_or_default();
        let flag = |i: usize| at(i).and_then(|x| x.downcast_ref::<CFBoolean>().map(|b| b.as_bool()));
        let frame = at(4).and_then(|p| ax::as_point(&p)).zip(at(5).and_then(|s| ax::as_size(&s))).map(|(p, s)| CGRect::new(p, s));
        Some(Node {
            role: text(0),
            subrole: text(1),
            title: text(2),
            about: text(3),
            frame,
            enabled: flag(6).unwrap_or(true),
            focused: flag(7).unwrap_or(false),
            id: text(8),
            hint: text(9),
            children: at(10).map(|c| ax::as_elements(&c)).unwrap_or_default(),
        })
    }

    /// The text of an element that has one. Terminals and editors hold whole books: only the
    /// beginning of a short one is read.
    fn says(el: &AXUIElement, role: &str) -> String {
        if role == "AXTextArea" && ax::number(el, "AXNumberOfCharacters").is_some_and(|n| n > 20_000) {
            return String::new();
        }
        ax::text(el, "AXValue").map(|s| s.chars().take(200).collect()).unwrap_or_default()
    }

    fn element(&self, el: &AXUIElement, n: &Node, outline: bool, window: &str) -> Element {
        let secret = n.subrole == "AXSecureTextField";
        let role = roles::role(&n.role, &n.subrole, outline);
        let mut value = if roles::has_value(&n.role) && !secret { Self::says(el, &n.role) } else { String::new() };
        let mut name = [n.title.as_str(), n.about.as_str()].into_iter().find(|s| !s.trim().is_empty()).unwrap_or("").to_string();
        if n.role == "AXStaticText" || n.role == "AXHeading" {
            if name.trim().is_empty() || !value.is_empty() {
                name = std::mem::take(&mut value);
            }
            value.clear();
        }
        if name.is_empty() {
            name = roles::window_button(&n.subrole).map(str::to_string).unwrap_or_else(|| n.hint.clone());
        }
        Element {
            id: 0,
            role: role.to_string(),
            name,
            value,
            rect: n.frame.map(sys::to_rect).unwrap_or_default(),
            enabled: n.enabled,
            focused: n.focused,
            is_password: secret,
            automation_id: n.id.clone(),
            window: window.to_string(),
        }
    }

    fn focused(&self) -> Option<Element> {
        // the bar's own page would have to be asked through the main thread; it is no news
        if windows::own_in_front() {
            return None;
        }
        let el = ax::element(&self.system, "AXFocusedUIElement")?;
        let n = self.node(&el)?;
        Some(self.element(&el, &n, false, ""))
    }
}

/// One walk through a window.
struct Walk<'a> {
    r: &'a Reader,
    out: Vec<Element>,
    seen: usize,
    until: Instant,
    /// outside of this nothing can be seen (points)
    clip: CGRect,
    window: &'a str,
}

fn apart(a: &CGRect, b: &CGRect) -> bool {
    a.origin.x >= b.origin.x + b.size.width || b.origin.x >= a.origin.x + a.size.width || a.origin.y >= b.origin.y + b.size.height || b.origin.y >= a.origin.y + a.size.height
}

impl Walk<'_> {
    /// Adds the element and what is in it; returns the text found, for a parent without a name.
    fn go(&mut self, el: &AXUIElement, depth: usize, outline: bool) -> String {
        if self.seen >= MAX_NODES || depth > MAX_DEPTH || Instant::now() > self.until {
            return String::new();
        }
        self.seen += 1;
        let Some(n) = self.r.node(el) else { return String::new() };
        // scrolled out of sight, with everything in it
        if n.frame.is_some_and(|f| f.size.width > 0.0 && f.size.height > 0.0 && apart(&f, &self.clip)) {
            return String::new();
        }
        let mut e = self.r.element(el, &n, outline, self.window);
        let outline = outline || n.role == "AXOutline";
        // a list of ten thousand rows knows which of them can be seen
        let kids = match n.role.as_str() {
            "AXTable" | "AXOutline" => ax::elements(el, "AXVisibleRows"),
            "AXList" => ax::elements(el, "AXVisibleChildren"),
            _ => Vec::new(),
        };
        let kids = if kids.is_empty() { n.children } else { kids };
        let at = self.out.len();
        self.out.push(Element::default());
        let mut inside = String::new();
        for k in &kids {
            let t = self.go(k, depth + 1, outline);
            if !t.is_empty() && inside.chars().count() < 120 {
                if !inside.is_empty() {
                    inside.push(' ');
                }
                inside.push_str(&t);
            }
        }
        if e.name.trim().is_empty() && roles::named_by_content(&n.role) {
            e.name = inside.chars().take(120).collect();
        }
        let text = if e.name.trim().is_empty() { inside } else { e.name.clone() };
        self.out[at] = e;
        text
    }
}

fn walk(r: &Reader, roots: &[El], clip: CGRect, window: &str) -> Vec<Element> {
    let mut w = Walk { r, out: Vec::new(), seen: 0, until: Instant::now() + MAX_TIME, clip, window };
    for el in roots {
        w.go(el, 0, false);
    }
    if w.seen >= MAX_NODES || Instant::now() > w.until {
        log::debug!("ax: “{window}” is larger than what is read of it ({} elements)", w.seen);
    }
    w.out
}

/// The window's own elements, with menus that are open over it.
fn read_window(r: &Reader, t: Target) -> Vec<Element> {
    let app = ax::app(t.pid);
    let win = windows::ax_window(&app, t.window).or_else(|| ax::element(&app, "AXFocusedWindow")).or_else(|| ax::element(&app, "AXMainWindow"));
    let title = win.as_ref().and_then(|w| ax::text(w, "AXTitle")).filter(|t| !t.is_empty()).unwrap_or_else(|| windows::app_name(t.pid));
    let screen = sys::main_bounds();
    let mut roots: Vec<El> = Vec::new();
    // a context menu is a child of the app; an open menu of the bar is inside its title
    for k in ax::elements(&app, "AXChildren") {
        match ax::text(&k, "AXRole").as_deref() {
            Some("AXMenu") => roots.push(k),
            // no window: what the app shows without one (Finder's desktop)
            Some("AXScrollArea" | "AXGroup") if win.is_none() => roots.push(k),
            Some("AXMenuBar") => {
                for item in ax::elements(&k, "AXChildren").into_iter().filter(|i| ax::flag(i, "AXSelected") == Some(true)) {
                    roots.extend(ax::elements(&item, "AXChildren"));
                }
            }
            _ => {}
        }
    }
    let mut out = walk(r, &roots, screen, &title);
    if let Some(w) = win {
        out.extend(walk(r, &[w], screen, &title));
    }
    out
}

/// The titles of the menu bar (not what is in them).
fn read_menu_bar(r: &Reader, pid: i32) -> Vec<Element> {
    let app = ax::app(pid);
    let Some(bar) = ax::element(&app, "AXMenuBar") else { return Vec::new() };
    ax::elements(&bar, "AXChildren").iter().filter_map(|i| Some(r.element(i, &r.node(i)?, false, "Taskbar"))).collect()
}

fn read_dock(r: &Reader) -> Vec<Element> {
    let Some(pid) = windows::pid_of_bundle("com.apple.dock") else { return Vec::new() };
    let dock = ax::app(pid);
    let mut out = Vec::new();
    for list in ax::elements(&dock, "AXChildren") {
        out.extend(ax::elements(&list, "AXChildren").iter().filter_map(|i| Some(r.element(i, &r.node(i)?, false, "Taskbar"))).filter(|e| e.role == "button"));
    }
    out
}

/// Chrome, Electron and their kin build their accessibility tree only once somebody wants it.
fn wake(pid: i32, n: usize) {
    static ASKED: OnceLock<Mutex<HashMap<i32, Instant>>> = OnceLock::new();
    let mut a = ASKED.get_or_init(Default::default).lock();
    if a.get(&pid).is_some_and(|t| t.elapsed() < WAKE_AGAIN) {
        return;
    }
    a.retain(|_, t| t.elapsed() < WAKE_AGAIN * 4);
    a.insert(pid, Instant::now());
    drop(a);
    let app = ax::app(pid);
    // Electron's own switch; every other app refuses it, harmlessly
    let mut done = ax::set_flag(&app, "AXManualAccessibility", true);
    if roles::chromium(&windows::bundle_id(pid)) {
        done |= ax::set_flag(&app, "AXEnhancedUserInterface", true);
    }
    if done {
        log::info!("ax: {} showed {n} elements; asked it for more", windows::app_name(pid));
    }
}

fn worker(rx: Receiver<Job>) {
    let r = Reader::new();
    let mut dock: Option<(Instant, Vec<Element>)> = None;
    while let Ok(job) = rx.recv() {
        objc2::rc::autoreleasepool(|_| match job {
            Job::Warm => dock = Some((Instant::now(), read_dock(&r))),
            Job::Caret(tx) => {
                let _ = tx.send(ax::element(&r.system, "AXFocusedUIElement").and_then(|e| ax::caret(&e)).map(sys::to_rect));
            }
            Job::Read(None, tx) => {
                let _ = tx.send(RawRead { window: vec![], bars: vec![], focused: r.focused(), error: String::new() });
            }
            Job::Read(Some(t), tx) => {
                if !ax::trusted(false) {
                    let _ = tx.send(RawRead { window: vec![], bars: vec![], focused: None, error: "phase has no Accessibility permission".into() });
                    return;
                }
                let window = if t.pid != 0 { read_window(&r, t) } else { Vec::new() };
                if window.len() < 12 && t.pid != 0 {
                    wake(t.pid, window.len());
                }
                let mut bars = if t.pid != 0 { read_menu_bar(&r, t.pid) } else { Vec::new() };
                match &dock {
                    Some((at, v)) if at.elapsed() < DOCK_TTL * 4 => bars.extend(v.iter().cloned()),
                    _ => {
                        let v = read_dock(&r);
                        bars.extend(v.iter().cloned());
                        dock = Some((Instant::now(), v));
                    }
                }
                let _ = tx.send(RawRead { window, bars, focused: r.focused(), error: String::new() });
                // idle now: refresh an old Dock off the critical path
                if dock.as_ref().is_some_and(|(at, _)| at.elapsed() >= DOCK_TTL) {
                    dock = Some((Instant::now(), read_dock(&r)));
                }
            }
        });
    }
}
