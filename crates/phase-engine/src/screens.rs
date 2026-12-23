//! Several monitors: which one phase looks at.
//!
//! Every coordinate in the engine is a pixel of the desktop, counted from the top-left of the main
//! monitor; what stands left of it or above it has negative ones. A picture always shows one
//! monitor and knows where that one begins ([`phase_types::Frame::at`]), and so do the
//! coordinates the agent writes ([`crate::elements::CoordSpace`]): a point stays the same point
//! when phase turns to another monitor.
//!
//! phase looks at the monitor the front window is on. The agent can ask for another one
//! (`observe` with `monitor`): it stays there until another window comes to the front.

use crate::elements::CoordSpace;
use crate::{os, tune, Engine};
use parking_lot::Mutex;
use phase_types::{Backend, Frame, Monitor, Rect, Snapshot, WinOp, WinSel, WindowInfo};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The list of monitors is asked for again after this long (a cable is pulled now and then).
const KNOWN_FOR: Duration = Duration::from_millis(700);

/// `asked`: the window in front is not known yet.
const ANY: isize = isize::MIN;

#[derive(Default)]
struct State {
    all: Vec<Monitor>,
    here: usize,
    /// this one was asked for, or something was done on it, while that window was in front, on
    /// that monitor: as long as both stay so ([`ANY`]: whichever window comes next)
    asked: Option<(isize, Option<usize>)>,
    /// a new task: the main monitor, unless a window says otherwise
    fresh: bool,
    at: Option<Instant>,
}

/// The monitors, and the one phase looks at. Cheap to clone; every capture goes through it.
#[derive(Clone)]
pub(crate) struct Eye {
    backend: Arc<dyn Backend>,
    st: Arc<Mutex<State>>,
}

/// The monitor most of `r` is on.
pub(crate) fn most_on(all: &[Monitor], r: Rect) -> Option<usize> {
    let area = |m: &Monitor| {
        let i = m.rect.intersect(&r);
        i.w as i64 * i.h as i64
    };
    let best = all.iter().enumerate().max_by_key(|(i, m)| (area(m), std::cmp::Reverse(*i)))?;
    (area(best.1) > 0).then_some(best.0)
}

/// Where monitor `m` stands as seen from the main one.
fn side(main: Rect, m: Rect) -> &'static str {
    let ((ax, ay), (bx, by)) = (main.center(), m.center());
    // the side it is further out on, measured in screens
    let (dx, dy) = ((bx - ax) as f64 / main.w.max(1) as f64, (by - ay) as f64 / main.h.max(1) as f64);
    match (dx.abs() >= dy.abs(), dx < 0.0, dy < 0.0) {
        (true, true, _) => "left of the main one",
        (true, false, _) => "right of the main one",
        (false, _, true) => "above the main one",
        (false, _, false) => "below the main one",
    }
}

impl Eye {
    pub fn new(backend: Arc<dyn Backend>) -> Eye {
        Eye { backend, st: Default::default() }
    }

    fn only(&self) -> Monitor {
        let (w, h) = self.backend.screen_size();
        Monitor { rect: Rect::new(0, 0, w as i32, h as i32), scale: self.backend.scale_factor() }
    }

    /// Ask for the monitors again when the list has grown old.
    fn refresh(&self, s: &mut State) {
        if s.at.is_some_and(|t| t.elapsed() < KNOWN_FOR) {
            return;
        }
        let all = self.backend.monitors();
        if all != s.all {
            // the one phase looked at keeps its place, whatever its number is now
            let old = s.all.get(s.here).map(|m| m.rect);
            s.here = all.iter().position(|m| Some(m.rect) == old).unwrap_or(0);
            if s.here == 0 {
                s.asked = None;
            }
            if all.len() > 1 || s.all.len() > 1 {
                log::info!("monitors: {}", all.iter().map(|m| format!("{}x{} at {},{} ({:.0} %)", m.rect.w, m.rect.h, m.rect.x, m.rect.y, m.scale * 100.0)).collect::<Vec<_>>().join(" · "));
            }
            s.all = all;
        }
        s.at = Some(Instant::now());
    }

    /// The main monitor first. Never empty.
    pub fn all(&self) -> Vec<Monitor> {
        let mut s = self.st.lock();
        self.refresh(&mut s);
        if s.all.len() > 1 { s.all.clone() } else { vec![self.only()] }
    }

    /// The monitor phase looks at.
    pub fn here(&self) -> Monitor {
        let mut s = self.st.lock();
        self.refresh(&mut s);
        match s.all.get(s.here) {
            Some(m) if s.all.len() > 1 => *m,
            _ => self.only(),
        }
    }

    /// … as (its index, all of them).
    pub fn index(&self) -> (usize, Vec<Monitor>) {
        let all = self.all();
        let here = self.st.lock().here;
        (here.min(all.len() - 1), all)
    }

    /// This window is in front: look where it is. The desktop and a minimised window say nothing.
    pub fn front(&self, w: Option<&WindowInfo>) {
        let mut s = self.st.lock();
        self.refresh(&mut s);
        if s.all.len() < 2 {
            return;
        }
        let fresh = std::mem::take(&mut s.fresh);
        let says = |w: &&WindowInfo| !w.minimized && !w.rect.is_empty() && !os::is_desktop(&w.process, &w.title);
        let Some(w) = w.filter(|w| says(w) || s.asked.is_some()) else {
            if fresh {
                s.here = 0;
            }
            return;
        };
        let on = most_on(&s.all, w.rect);
        match s.asked {
            Some((ANY, _)) => {
                s.asked = Some((w.hwnd, on));
                return;
            }
            Some((h, o)) if h == w.hwnd && o == on => return,
            _ => s.asked = None,
        }
        if !says(&w) {
            return;
        }
        if let Some(i) = on.filter(|i| *i != s.here) {
            log::info!("monitors: “{}” is on monitor {}, looking there", w.process, i + 1);
            s.here = i;
        }
    }

    /// The agent wants to see this one (0-based), whatever is in front.
    pub fn ask(&self, i: usize, front: Option<&WindowInfo>) -> Result<(), String> {
        let mut s = self.st.lock();
        s.at = None;
        self.refresh(&mut s);
        let n = s.all.len().max(1);
        if i >= n {
            return Err(match n {
                1 => "there is only one monitor".into(),
                n => format!("there is no monitor {}; there are {n}", i + 1),
            });
        }
        if n > 1 {
            s.here = i;
            s.asked = Some(front.map(|w| (w.hwnd, most_on(&s.all, w.rect))).unwrap_or((ANY, None)));
            s.fresh = false;
        }
        Ok(())
    }

    /// Something is about to happen at this point: its monitor is the one to watch, until another
    /// window comes to the front.
    pub fn work_at(&self, (x, y): (i32, i32)) {
        let mut s = self.st.lock();
        if s.all.len() < 2 {
            return;
        }
        if let Some(i) = s.all.iter().position(|m| m.rect.contains(x, y)).filter(|i| *i != s.here) {
            s.here = i;
            s.asked = Some((ANY, None));
            s.fresh = false;
        }
    }

    /// A new task: back to the main monitor; the window in front moves it on.
    pub fn home(&self) {
        let mut s = self.st.lock();
        s.asked = None;
        s.fresh = true;
    }

    pub fn capture(&self) -> anyhow::Result<Frame> {
        let m = self.here();
        self.capture_of(m.rect)
    }

    pub fn capture_of(&self, r: Rect) -> anyhow::Result<Frame> {
        if (r.x, r.y) == (0, 0) { self.backend.capture() } else { self.backend.capture_monitor(r) }
    }

    /// The elements of what is in front on the monitor phase looks at.
    pub fn snapshot(&self, max: usize) -> anyhow::Result<Snapshot> {
        let (i, all) = self.index();
        if all.len() < 2 { self.backend.snapshot(max) } else { self.backend.snapshot_on(max, all[i].rect) }
    }

    /// The window in front (asked now), and the look goes where it is.
    pub fn follow(&self) {
        let many = {
            let mut s = self.st.lock();
            self.refresh(&mut s);
            s.all.len() > 1
        };
        if many {
            let w = self.backend.front().or_else(|| self.backend.snapshot(0).ok()?.windows.into_iter().find(|w| w.foreground));
            self.front(w.as_ref());
        }
    }

    /// " (monitor 2)" for a window that is not in this view ("" with one monitor).
    pub fn elsewhere(&self, r: Rect) -> String {
        let (here, all) = self.index();
        match most_on(&all, r) {
            Some(i) if all.len() > 1 && i != here => format!(" (monitor {})", i + 1),
            _ => String::new(),
        }
    }

    /// What the view says about the monitors and the windows on the others ("" with one).
    pub fn describe(&self, wins: &[WindowInfo]) -> String {
        let (here, all) = self.index();
        if all.len() < 2 {
            return String::new();
        }
        let list: Vec<String> = all
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let place = if i == 0 { "main".to_string() } else { side(all[0].rect, m.rect).to_string() };
                format!("{} ({place}){}", i + 1, if i == here { " = this view" } else { "" })
            })
            .collect();
        let mut out = format!(
            "Monitors: {}. x,y are pixels of this view's monitor. See another one: observe {{\"monitor\":N}}. In an action \"monitor\":N with x,y means that one; a drag across takes \"to_monitor\":N; a window goes there with {{\"type\":\"window\",\"op\":\"move\",\"monitor\":N}}.",
            list.join(" | ")
        );
        let shown = |w: &&WindowInfo| !w.minimized && !w.title.trim().is_empty() && !os::is_shell(&w.process) && !os::is_desktop(&w.process, &w.title);
        for (i, _) in all.iter().enumerate().filter(|(i, _)| *i != here) {
            let there: Vec<String> = wins.iter().filter(shown).filter(|w| most_on(&all, w.rect) == Some(i)).take(5).map(|w| format!("“{}”", crate::util::clean(&w.title, 50))).collect();
            if !there.is_empty() {
                out += &format!("\nOn monitor {}: {}", i + 1, there.join(" | "));
            }
        }
        if let Some(i) = wins.iter().find(|w| w.foreground).and_then(|w| most_on(&all, w.rect)).filter(|i| *i != here) {
            let of = in_front(wins, all[here].rect).filter(|w| !w.foreground).map(|w| format!("; the elements below are of “{}”, click it before you type", crate::util::clean(&w.title, 50))).unwrap_or_default();
            out += &format!("\nThe active window is on monitor {}{of}.", i + 1);
        }
        out
    }
}

/// A window that fills its monitor's work area: maximised (its frame may stick out a little).
fn fills(r: Rect, work: Rect) -> bool {
    r.x <= work.x + 2 && r.y <= work.y + 2 && r.x + r.w >= work.x + work.w - 2 && r.y + r.h >= work.y + work.h - 2
}

/// Where a window goes on another monitor: the same place in its work area, as large as before
/// when that fits (w/h 0: the size stays, and the system may scale it).
fn placed(r: Rect, from: Rect, to: Rect) -> Rect {
    let part = |at: i32, size: i32, a0: i32, a: i32| {
        let free = a - size;
        if free <= 0 { 0.0 } else { ((at - a0) as f64 / free as f64).clamp(0.0, 1.0) }
    };
    let (w, h) = (r.w.min(to.w), r.h.min(to.h));
    let x = to.x + (part(r.x, r.w, from.x, from.w) * (to.w - w) as f64).round() as i32;
    let y = to.y + (part(r.y, r.h, from.y, from.h) * (to.h - h) as f64).round() as i32;
    if (w, h) == (r.w, r.h) { Rect::new(x, y, 0, 0) } else { Rect::new(x, y, w, h) }
}

/// The window in front on the monitor `here`: the active one when most of it is there or nothing
/// else is, else the topmost one there.
pub(crate) fn in_front(wins: &[WindowInfo], here: Rect) -> Option<&WindowInfo> {
    let area = |r: Rect| r.w.max(0) as i64 * r.h.max(0) as i64;
    let there = |w: &&WindowInfo| !w.minimized && area(w.rect.intersect(&here)) * 2 > area(w.rect);
    let active = wins.iter().find(|w| w.foreground)?;
    // (a window nobody knows the place of counts as here)
    if there(&active) || active.rect.is_empty() || !active.rect.intersect(&here).is_empty() {
        return Some(active);
    }
    wins.iter().find(|w| there(w) && !w.title.trim().is_empty() && !os::is_shell(&w.process) && !os::is_desktop(&w.process, &w.title)).or(Some(active))
}

impl Engine {
    /// The monitor phase looks at, as a rectangle of the desktop.
    pub(crate) fn here(&self) -> Rect {
        self.eye.here().rect
    }

    /// A window goes to monitor `n` (1-based), to the same place there; a maximised one stays so.
    pub(crate) async fn to_monitor(&self, sel: WinSel, n: i64) -> Result<WindowInfo, String> {
        self.space_of(n)?;
        let all = self.eye.all();
        let to = all[n as usize - 1].rect;
        let who = if sel.query.is_empty() { "the window in front".to_string() } else { crate::util::py_repr(&sel.query) };
        let b = self.backend.clone();
        let r = self
            .uia
            .run(move || -> anyhow::Result<Option<WindowInfo>> {
                let Some(mut w) = b.window_op(&sel, WinOp::Focus)? else { return Ok(None) };
                let sel = WinSel { hwnd: w.hwnd, query: w.title.clone(), ..Default::default() };
                let mut r = b.window_rect(w.hwnd).unwrap_or(w.rect);
                let from = all[most_on(&all, r).unwrap_or(0)].rect;
                if from != to {
                    let work = |m: Rect| { let (x, y) = m.center(); b.work_area(x, y) };
                    let (wf, wt) = (work(from), work(to));
                    let big = fills(r, wf);
                    if big {
                        b.window_op(&sel, WinOp::Restore)?;
                        std::thread::sleep(Duration::from_millis(80));
                        r = b.window_rect(w.hwnd).unwrap_or(r);
                    }
                    b.window_op(&sel, WinOp::Place(placed(r, wf, wt)))?;
                    if big {
                        std::thread::sleep(Duration::from_millis(80));
                        b.window_op(&sel, WinOp::Maximize)?;
                    }
                    std::thread::sleep(Duration::from_millis(60));
                    let was = r;
                    r = b.window_rect(w.hwnd).unwrap_or(r);
                    log::info!("monitors: “{}” goes to monitor {n}: {was:?} → {r:?}{}", w.process, if big { " (maximised)" } else { "" });
                }
                w.rect = r;
                Ok(Some(w))
            })
            .await;
        self.follow_front().await;
        match r {
            Ok(Ok(Some(w))) => Ok(w),
            Ok(Ok(None)) => Err(format!("no open window matches {who}")),
            Ok(Err(e)) | Err(e) => Err(format!("{e:#}")),
        }
    }

    /// "Pencereyi diğer ekrana taşı": the monitor after the one the front window is on; None with one.
    pub(crate) async fn next_monitor(&self) -> Option<i64> {
        self.follow_front().await;
        let (i, all) = self.eye.index();
        (all.len() > 1).then(|| ((i + 1) % all.len()) as i64 + 1)
    }

    pub(crate) fn monitors_line(&self, wins: &[WindowInfo]) -> String {
        self.eye.describe(wins)
    }

    /// The coordinates of a view of monitor `n` (1-based, as the agent counts).
    pub(crate) fn space_of(&self, n: i64) -> Result<CoordSpace, String> {
        let all = self.eye.all();
        let m = usize::try_from(n - 1).ok().and_then(|i| all.get(i));
        m.map(|m| CoordSpace::for_monitor(m.rect, tune::MAX_IMAGE_WIDTH)).ok_or_else(|| format!("there is no monitor {n}; there {} {}", if all.len() == 1 { "is" } else { "are" }, all.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mons() -> Vec<Monitor> {
        [Rect::new(0, 0, 1920, 1080), Rect::new(1920, -200, 2560, 1440), Rect::new(-1080, 0, 1080, 1920)].map(|rect| Monitor { rect, scale: 1.0 }).to_vec()
    }

    #[test]
    fn a_window_belongs_to_one_monitor() {
        let m = mons();
        assert_eq!(most_on(&m, Rect::new(100, 100, 800, 600)), Some(0));
        assert_eq!(most_on(&m, Rect::new(1700, 100, 800, 600)), Some(1), "most of it is on the right one");
        assert_eq!(most_on(&m, Rect::new(-900, 100, 800, 600)), Some(2));
        assert_eq!(most_on(&m, Rect::new(9000, 9000, 10, 10)), None);
        assert_eq!(side(m[0].rect, m[1].rect), "right of the main one");
        assert_eq!(side(m[0].rect, m[2].rect), "left of the main one");
        assert_eq!(side(m[0].rect, Rect::new(0, -1080, 1920, 1080)), "above the main one");
        assert_eq!(side(m[0].rect, Rect::new(200, 1080, 1920, 1080)), "below the main one");
    }

    #[test]
    fn a_window_keeps_its_place_on_the_other_monitor() {
        let (a, b) = (Rect::new(0, 0, 1920, 1040), Rect::new(1920, -200, 1280, 680));
        // in the lower right corner here, in the lower right corner there; the size stays
        assert_eq!(placed(Rect::new(1120, 440, 800, 600), a, b), Rect::new(1920 + 480, -200 + 80, 0, 0));
        assert_eq!(placed(Rect::new(0, 0, 800, 600), a, b), Rect::new(1920, -200, 0, 0));
        // too large: made to fit
        assert_eq!(placed(Rect::new(100, 20, 1700, 900), a, b), Rect::new(1920, -200, 1280, 680));
        // a little over the edge
        assert_eq!(placed(Rect::new(-300, 0, 800, 600), a, b), Rect::new(1920, -200, 0, 0));
        assert!(fills(Rect::new(-8, -8, 1936, 1056), a) && !fills(Rect::new(0, 0, 1900, 1040), a));
    }

    fn win(hwnd: isize, title: &str, rect: Rect, foreground: bool) -> WindowInfo {
        WindowInfo { hwnd, title: title.into(), process: "app.exe".into(), rect, foreground, ..Default::default() }
    }

    #[test]
    fn where_phase_looks() {
        let d = crate::fake::desktop();
        *d.second.lock() = Some(crate::fake::Second { rect: Rect::new(1600, 0, 1280, 720), title: "B".into(), process: "b.exe".into(), window: Rect::new(1700, 0, 900, 600), elements: vec![], active: false, clicked: vec![] });
        let e = Eye::new(d);
        let at = |e: &Eye| e.index().0;
        let (a, b) = (win(1, "A", Rect::new(0, 0, 800, 600), true), win(2, "B", Rect::new(1700, 0, 900, 600), true));
        let desk = WindowInfo { process: "explorer.exe".into(), ..win(3, "Program Manager", Rect::new(0, 0, 2880, 900), true) };
        assert_eq!(at(&e), 0);
        e.front(Some(&b));
        assert_eq!(at(&e), 1);
        // its window was closed, the desktop is in front: still there; a new task starts on the main one
        e.front(Some(&desk));
        assert_eq!(at(&e), 1);
        e.home();
        e.front(Some(&desk));
        assert_eq!(at(&e), 0);
        // asked for: until another window comes up
        e.ask(1, Some(&a)).unwrap();
        e.front(Some(&a));
        assert_eq!(at(&e), 1);
        e.front(Some(&win(9, "C", Rect::new(10, 10, 800, 600), true)));
        assert_eq!(at(&e), 0);
        // … or the one in front goes to another monitor itself
        e.front(Some(&b));
        e.ask(1, Some(&b)).unwrap();
        e.front(Some(&WindowInfo { rect: a.rect, ..b.clone() }));
        assert_eq!(at(&e), 0);
        // a click over there, with a window here still in front for a moment
        e.work_at((1700, 50));
        e.front(Some(&a));
        assert_eq!(at(&e), 1);
        e.front(Some(&b));
        assert_eq!(at(&e), 1);
        e.front(Some(&a));
        assert_eq!(at(&e), 0);
        assert!(e.ask(2, None).unwrap_err().contains("there are 2"));
    }

    #[test]
    fn what_is_in_front_on_a_monitor() {
        let m = mons();
        let wins = [win(1, "A", Rect::new(100, 100, 800, 600), true), win(2, "B", Rect::new(2000, 0, 900, 700), false), win(3, "C", Rect::new(2100, 0, 900, 700), false)];
        assert_eq!(in_front(&wins, m[0].rect).unwrap().title, "A");
        assert_eq!(in_front(&wins, m[1].rect).unwrap().title, "B", "the topmost there");
        assert_eq!(in_front(&wins, m[2].rect).unwrap().title, "A", "nothing there: the active one");
    }
}
