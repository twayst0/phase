//! Windows of a Wayland session. The protocol tells programs nothing about other programs'
//! windows, so phase asks the desktop itself: Hyprland, Sway and KDE say where every window is;
//! GNOME says nothing, and the accessibility bus is asked who is there.

use crate::a11y::{A11y, Frame};
use crate::{apps, windows, x};
use anyhow::Result;
use parking_lot::Mutex;
use phase_types::{Rect, WinOp, WinSel, WindowInfo};
use serde_json::Value;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    /// Not Wayland: everything goes through the X server.
    X11,
    Hyprland,
    Sway,
    Kde,
    /// GNOME and everybody else who keeps it to themselves.
    Closed,
}

pub fn desktop() -> Desktop {
    static D: OnceLock<Desktop> = OnceLock::new();
    *D.get_or_init(|| {
        let has = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        if !x::wayland() {
            Desktop::X11
        } else if has("HYPRLAND_INSTANCE_SIGNATURE") {
            Desktop::Hyprland
        } else if has("SWAYSOCK") {
            Desktop::Sway
        } else if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_uppercase().contains("KDE")) {
            Desktop::Kde
        } else {
            Desktop::Closed
        }
    })
}

fn ask(program: &str, args: &[&str]) -> Option<Value> {
    let o = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    serde_json::from_slice(&o.stdout).ok()
}

fn tell(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// A command for Sway over its socket: fast enough to follow the mouse with a window.
fn sway(command: &str) -> bool {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    static LINE: Mutex<Option<UnixStream>> = Mutex::new(None);
    let mut g = LINE.lock();
    for _ in 0..2 {
        if g.is_none() {
            let s = std::env::var_os("SWAYSOCK").and_then(|p| UnixStream::connect(p).ok());
            let Some(s) = s else { return false };
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            *g = Some(s);
        }
        let Some(s) = g.as_mut() else { return false };
        let mut talk = || -> std::io::Result<Vec<u8>> {
            s.write_all(&message(command))?;
            let mut head = [0u8; 14];
            s.read_exact(&mut head)?;
            let n = u32::from_ne_bytes([head[6], head[7], head[8], head[9]]) as usize;
            let mut body = vec![0u8; n.min(1 << 20)];
            s.read_exact(&mut body)?;
            Ok(body)
        };
        match talk() {
            Ok(b) => {
                let ok = serde_json::from_slice::<Value>(&b).ok().and_then(|v| Some(v.as_array()?.iter().all(|r| r["success"] == Value::Bool(true)))).unwrap_or(false);
                if !ok {
                    log::debug!("sway: {command}: {}", String::from_utf8_lossy(&b));
                }
                return ok;
            }
            // Sway was started anew
            Err(_) => *g = None,
        }
    }
    false
}

/// i3's protocol: a magic word, the length, the kind (0 = run a command), the text.
fn message(command: &str) -> Vec<u8> {
    let mut m = b"i3-ipc".to_vec();
    m.extend((command.len() as u32).to_ne_bytes());
    m.extend(0u32.to_ne_bytes());
    m.extend(command.as_bytes());
    m
}

/// Sway puts an X11 window into the middle whatever the program asks for; it has to be told. False:
/// not Sway, the X server does it.
pub(crate) fn place_bar(px: i32, py: i32) -> bool {
    desktop() == Desktop::Sway && sway(&format!("[pid={}] move absolute position {px} {py}", std::process::id()))
}

fn scaled(r: Rect, k: f64) -> Rect {
    let f = |v: i32| (v as f64 * k).round() as i32;
    Rect::new(f(r.x), f(r.y), f(r.w), f(r.h))
}

/// phase's own browser windows for listening and speaking (the titles of their pages).
fn is_helper(title: &str) -> bool {
    ["phase-stt", "phase-tts"].iter().any(|t| title.starts_with(t))
}

/// Processes whose windows are phase's own helpers.
static HELPERS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Sway and Hyprland decide themselves what is seen of a window; they are asked to put those of
/// this process out of sight: transparent, without a frame, in the last corner. `coming`: also the
/// ones that are not there yet.
pub(crate) fn put_away(pid: u32, coming: bool) {
    {
        let mut h = HELPERS.lock();
        if !h.contains(&pid) {
            h.push(pid);
        }
    }
    let (w, h) = (x::screen_size().0 as i32 - 1, x::screen_size().1 as i32 - 1);
    match desktop() {
        Desktop::Sway => {
            // one command for each: after a comma Sway would mean the window in front, not this one
            let who = format!("{}[pid={pid}]", if coming { "for_window " } else { "" });
            let all = ["floating enable".to_string(), "border none".into(), "opacity 0".into(), format!("move absolute position {w} {h}")];
            sway(&all.iter().map(|c| format!("{who} {c}")).collect::<Vec<_>>().join("; "));
        }
        Desktop::Hyprland if !coming => {
            for (d, a) in [("setfloating", format!("pid:{pid}")), ("movewindowpixel", format!("exact {w} {h},pid:{pid}")), ("setprop", format!("pid:{pid} alpha 0"))] {
                tell("hyprctl", &["dispatch", d, &a]);
            }
        }
        _ => {}
    }
}

fn is_phase(pid: u32) -> bool {
    pid == std::process::id()
}

// ── Sway ─────────────────────────────────────────────────────────────────────────────────────

/// How far the program's own area is inside its window: left, right, top, bottom.
type Inset = (i32, i32, i32, i32);

/// The leaves of `swaymsg -t get_tree`.
pub fn sway_windows(tree: &Value) -> Vec<(WindowInfo, Inset)> {
    fn walk(v: &Value, visible: bool, out: &mut Vec<(WindowInfo, Inset)>) {
        let pid = v["pid"].as_u64().unwrap_or(0) as u32;
        let leaf = pid != 0 && v["nodes"].as_array().is_none_or(|n| n.is_empty());
        if leaf {
            let (r, inner) = (&v["rect"], &v["window_rect"]);
            let n = |v: &Value, k: &str| v[k].as_i64().unwrap_or(0) as i32;
            // Sway draws borders and a title around it; the title is not in `rect`
            let bar = n(&v["deco_rect"], "height").max(0);
            let rect = Rect::new(n(r, "x"), n(r, "y") - bar, n(r, "width"), n(r, "height") + bar);
            let (il, it, iw, ih) = (n(inner, "x"), n(inner, "y") + bar, n(inner, "width"), n(inner, "height"));
            let inset = if iw > 0 && ih > 0 { (il, (rect.w - il - iw).max(0), it, (rect.h - it - ih).max(0)) } else { (0, 0, 0, 0) };
            let w = WindowInfo {
                hwnd: v["id"].as_i64().unwrap_or(0) as isize,
                title: v["name"].as_str().unwrap_or("").into(),
                process: windows::process_name(pid),
                pid,
                rect,
                minimized: !visible || v["visible"] == Value::Bool(false),
                foreground: v["focused"] == Value::Bool(true),
            };
            out.push((w, inset));
        }
        let hidden = v["name"] == "__i3_scratch";
        for k in ["nodes", "floating_nodes"] {
            for c in v[k].as_array().into_iter().flatten() {
                walk(c, visible && !hidden, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(tree, true, &mut out);
    out.sort_by_key(|(w, _)| (!w.foreground, w.minimized));
    out
}

// ── Hyprland ─────────────────────────────────────────────────────────────────────────────────

/// `hyprctl -j clients`; the most recently used one has the lowest focus history number.
pub fn hypr_windows(list: &Value) -> Vec<WindowInfo> {
    let mut v: Vec<(i64, WindowInfo)> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["mapped"] != Value::Bool(false))
        .map(|c| {
            let n = |k: &str, i: usize| c[k][i].as_i64().unwrap_or(0) as i32;
            let pid = c["pid"].as_i64().unwrap_or(0).max(0) as u32;
            let order = c["focusHistoryID"].as_i64().unwrap_or(99);
            let id = c["address"].as_str().and_then(|a| i64::from_str_radix(a.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
            let w = WindowInfo {
                hwnd: id as isize,
                title: c["title"].as_str().unwrap_or("").into(),
                process: Some(windows::process_name(pid)).filter(|p| !p.is_empty()).unwrap_or_else(|| c["class"].as_str().unwrap_or("").to_lowercase()),
                pid,
                rect: Rect::new(n("at", 0), n("at", 1), n("size", 0), n("size", 1)),
                minimized: c["hidden"] == Value::Bool(true) || c["workspace"]["id"].as_i64().unwrap_or(0) < 0,
                foreground: order == 0,
            };
            (order, w)
        })
        .collect();
    v.sort_by_key(|(o, _)| *o);
    v.into_iter().map(|(_, w)| w).collect()
}

// ── KDE ──────────────────────────────────────────────────────────────────────────────────────

/// KWin runs small scripts for whoever may talk to it; one that lists the windows calls phase back.
mod kwin {
    use super::*;
    use std::sync::mpsc::{channel, Sender};
    use zbus::connection::Builder;

    struct Ear(Mutex<Option<Sender<String>>>);

    #[zbus::interface(name = "io.github.twayst0.phase.KWin")]
    impl Ear {
        fn say(&self, text: String) {
            if let Some(tx) = self.0.lock().take() {
                let _ = tx.send(text);
            }
        }
    }

    /// Run `body` in KWin; `out(text)` in it is the answer.
    pub fn run(body: &str) -> Option<String> {
        static ONE: Mutex<()> = Mutex::new(());
        let _g = ONE.lock();
        let body = body.to_string();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
            rt.block_on(async {
                let (tx, rx) = channel();
                let c = Builder::session().serve_at("/phase", Ear(Mutex::new(Some(tx)))).method_timeout(Duration::from_millis(1500)).build().await.ok()?;
                let me = c.unique_name()?.to_string();
                let js = format!("function out(t){{callDBus('{me}','/phase','io.github.twayst0.phase.KWin','Say',String(t))}}\n{body}\n");
                let name = format!("phase-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos());
                let file = std::env::temp_dir().join(format!("{name}.js"));
                std::fs::write(&file, js).ok()?;
                let path = file.to_string_lossy().to_string();
                let m = c.call_method(Some("org.kde.KWin"), "/Scripting", Some("org.kde.kwin.Scripting"), "loadScript", &(path.as_str(), name.as_str())).await;
                let id: i32 = m.ok().and_then(|m| m.body().deserialize().ok())?;
                // Plasma 6, then Plasma 5
                for p in [format!("/Scripting/Script{id}"), format!("/{id}")] {
                    if c.call_method(Some("org.kde.KWin"), p.as_str(), Some("org.kde.kwin.Script"), "run", &()).await.is_ok() {
                        break;
                    }
                }
                let t0 = Instant::now();
                let mut answer = None;
                while answer.is_none() && t0.elapsed() < Duration::from_millis(1200) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    answer = rx.try_recv().ok();
                }
                let _ = c.call_method(Some("org.kde.KWin"), "/Scripting", Some("org.kde.kwin.Scripting"), "unloadScript", &name.as_str()).await;
                let _ = std::fs::remove_file(&file);
                answer
            })
        })
        .join()
        .ok()
        .flatten()
    }

    /// Plasma 6 calls them windows, Plasma 5 clients.
    const LIST: &str = "var ws=workspace.stackingOrder||workspace.clientList();var act=workspace.activeWindow||workspace.activeClient;\
        var r=[];for(var i=ws.length-1;i>=0;i--){var w=ws[i];if(!w.normalWindow&&!w.dialog)continue;var g=w.clientGeometry||w.frameGeometry||w.geometry;\
        r.push({id:String(w.internalId||w.windowId),title:w.caption,pid:w.pid,cls:String(w.resourceClass),x:g.x,y:g.y,w:g.width,h:g.height,min:w.minimized,on:w===act})}out(JSON.stringify(r));";

    pub fn list() -> Value {
        run(LIST).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
    }

    /// `what`: a statement about the window `w`.
    pub fn with(id: &str, what: &str) -> bool {
        let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || "{}-".contains(*c)).collect();
        run(&format!(
            "var ws=workspace.stackingOrder||workspace.clientList();var n=0;for(var i=0;i<ws.length;i++){{var w=ws[i];if(String(w.internalId||w.windowId)==='{safe}'){{{what};n=1}}}}out(n);"
        ))
        .is_some_and(|a| a.trim() == "1")
    }
}

/// KWin's window ids are texts; phase counts them.
fn number_of(id: &str) -> isize {
    static IDS: Mutex<Option<HashMap<String, isize>>> = Mutex::new(None);
    let mut g = IDS.lock();
    let m = g.get_or_insert_with(HashMap::new);
    let next = m.len() as isize + 1;
    *m.entry(id.to_string()).or_insert(next)
}

pub fn kde_windows(list: &Value, number: impl Fn(&str) -> isize) -> Vec<(String, WindowInfo)> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let n = |k: &str| c[k].as_f64().unwrap_or(0.0).round() as i32;
            let id = c["id"].as_str().unwrap_or("").to_string();
            let pid = c["pid"].as_i64().unwrap_or(0).max(0) as u32;
            let w = WindowInfo {
                hwnd: number(&id),
                title: c["title"].as_str().unwrap_or("").into(),
                process: Some(windows::process_name(pid)).filter(|p| !p.is_empty()).unwrap_or_else(|| c["cls"].as_str().unwrap_or("").to_lowercase()),
                pid,
                rect: Rect::new(n("x"), n("y"), n("w"), n("h")),
                minimized: c["min"] == Value::Bool(true),
                foreground: c["on"] == Value::Bool(true),
            };
            (id, w)
        })
        .collect()
}

// ── the desktop that keeps it to itself ──────────────────────────────────────────────────────

fn of_frames(frames: Vec<Frame>, k: f64) -> Vec<WindowInfo> {
    frames
        .into_iter()
        .map(|f| WindowInfo {
            hwnd: number_of(&format!("{}/{}", f.pid, f.title)),
            title: f.title,
            process: f.app,
            pid: f.pid,
            rect: scaled(Rect::new(0, 0, f.size.0, f.size.1), k),
            minimized: false,
            foreground: f.active,
        })
        .collect()
}

static INSETS: Mutex<Vec<(isize, Inset)>> = Mutex::new(Vec::new());

/// Shared by everything that asks for the list within a moment.
static CACHE: Mutex<Option<(Instant, Vec<WindowInfo>)>> = Mutex::new(None);

pub fn list(a: &A11y, limit: usize) -> Vec<WindowInfo> {
    if desktop() == Desktop::X11 {
        return windows::list(limit);
    }
    if let Some((t, v)) = &*CACHE.lock() {
        if t.elapsed() < Duration::from_millis(120) {
            return v.iter().take(limit).cloned().collect();
        }
    }
    let k = x::scale();
    let mut v: Vec<WindowInfo> = match desktop() {
        Desktop::Sway => {
            let v = ask("swaymsg", &["-t", "get_tree", "-r"]).map(|t| sway_windows(&t)).unwrap_or_default();
            *INSETS.lock() = v.iter().map(|(w, i)| (w.hwnd, *i)).collect();
            v.into_iter().map(|(mut w, _)| { w.rect = scaled(w.rect, k); w }).collect()
        }
        Desktop::Hyprland => ask("hyprctl", &["-j", "clients"]).map(|t| hypr_windows(&t)).unwrap_or_default().into_iter().map(|mut w| { w.rect = scaled(w.rect, k); w }).collect(),
        Desktop::Kde => kde_windows(&kwin::list(), number_of).into_iter().map(|(_, mut w)| { w.rect = scaled(w.rect, k); w }).collect(),
        _ => of_frames(a.frames(), k),
    };
    let helpers = HELPERS.lock().clone();
    v.retain(|w| !is_phase(w.pid) && !w.title.is_empty() && !is_helper(&w.title) && !helpers.contains(&w.pid));
    *CACHE.lock() = Some((Instant::now(), v.clone()));
    v.truncate(limit);
    v
}

pub fn foreground(a: &A11y) -> Option<WindowInfo> {
    if desktop() == Desktop::X11 {
        return windows::foreground();
    }
    let v = list(a, 80);
    v.iter().find(|w| w.foreground).or_else(|| v.iter().find(|w| !w.minimized)).cloned()
}

/// Where a window really is, with the shadow it draws around itself; None: nobody knows.
pub fn real_place(w: &WindowInfo) -> Option<(Rect, (i32, i32, i32, i32))> {
    match desktop() {
        Desktop::X11 => windows::inner(w.hwnd).map(|r| (r, windows::shadow(w.hwnd))),
        Desktop::Closed => None,
        Desktop::Sway => {
            let k = x::scale();
            let (l, r, t, b) = INSETS.lock().iter().find(|(h, _)| *h == w.hwnd).map(|i| i.1).unwrap_or_default();
            let i = scaled(Rect::new(l, t, l + r, t + b), k);
            Some((Rect::new(w.rect.x + i.x, w.rect.y + i.y, w.rect.w - i.w, w.rect.h - i.h), (0, 0, 0, 0)))
        }
        _ => Some((w.rect, (0, 0, 0, 0))),
    }
}

pub fn focus(a: &A11y, w: &WindowInfo) -> bool {
    CACHE.lock().take();
    match desktop() {
        Desktop::X11 => windows::bring_to_front(w.hwnd),
        Desktop::Sway => tell("swaymsg", &[&format!("[con_id={}] focus", w.hwnd)]),
        Desktop::Hyprland => tell("hyprctl", &["dispatch", "focuswindow", &format!("address:0x{:x}", w.hwnd)]),
        Desktop::Kde => kde(w.hwnd, "w.minimized=false;if(workspace.activeWindow!==undefined)workspace.activeWindow=w;else workspace.activeClient=w"),
        Desktop::Closed => {
            if w.foreground {
                return true;
            }
            by_overview(a, w)
        }
    }
}

/// GNOME lets no program bring another one's window to the front. A person can: the overview, the
/// program's name, Enter.
fn by_overview(a: &A11y, w: &WindowInfo) -> bool {
    use crate::keysym;
    let name = apps::list().into_iter().map(|(n, _)| n).find(|n| {
        let n = n.to_lowercase();
        !w.process.is_empty() && (w.process.to_lowercase().contains(&n) || n.contains(&w.process.to_lowercase()) || w.title.to_lowercase().ends_with(&n))
    });
    let Some(name) = name else { return false };
    let go = || -> Result<()> {
        crate::backend::tap(&[], keysym::SUPER)?;
        std::thread::sleep(Duration::from_millis(450));
        crate::backend::type_syms(&name)?;
        std::thread::sleep(Duration::from_millis(550));
        crate::backend::tap(&[], keysym::RETURN)?;
        std::thread::sleep(Duration::from_millis(400));
        Ok(())
    };
    if let Err(e) = go() {
        log::warn!("overview: {e:#}");
        return false;
    }
    CACHE.lock().take();
    foreground(a).is_some_and(|f| f.pid == w.pid)
}

fn kde(id: isize, what: &str) -> bool {
    let Some(text) = kde_windows(&kwin::list(), number_of).into_iter().find(|(_, w)| w.hwnd == id).map(|(t, _)| t) else { return false };
    kwin::with(&text, what)
}

pub fn window_op(a: &A11y, sel: &WinSel, op: WinOp) -> Result<Option<WindowInfo>> {
    if desktop() == Desktop::X11 {
        return Ok(windows::window_op(sel, op));
    }
    let Some(w) = windows::select_in(list(a, 80), sel, || foreground(a)) else { return Ok(None) };
    if op == WinOp::Focus {
        focus(a, &w);
        return Ok(Some(w));
    }
    let k = x::scale();
    let to = |r: Rect| {
        let r = if r.w > 0 && r.h > 0 { r } else { Rect::new(r.x, r.y, w.rect.w, w.rect.h) };
        let r = if r.x == i32::MIN { Rect::new(w.rect.x, w.rect.y, r.w, r.h) } else { r };
        scaled(r, 1.0 / k)
    };
    let done = match desktop() {
        Desktop::Sway => {
            let c = match op {
                WinOp::Close => "kill".to_string(),
                WinOp::Minimize => "move scratchpad".into(),
                WinOp::Maximize => "fullscreen enable".into(),
                WinOp::Restore => "fullscreen disable, focus".into(),
                WinOp::Place(r) => {
                    let r = to(r);
                    format!("floating enable, resize set {} {}, move absolute position {} {}", r.w, r.h, r.x, r.y)
                }
                WinOp::Focus => "focus".into(),
            };
            tell("swaymsg", &[&format!("[con_id={}] {c}", w.hwnd)])
        }
        Desktop::Hyprland => {
            let at = format!("address:0x{:x}", w.hwnd);
            let go = |d: &str, arg: &str| tell("hyprctl", &["dispatch", d, arg]);
            match op {
                WinOp::Close => go("closewindow", &at),
                WinOp::Minimize => go("movetoworkspacesilent", &format!("special:phase,{at}")),
                WinOp::Maximize => go("focuswindow", &at) && go("fullscreen", "1"),
                WinOp::Restore => go("movetoworkspace", &format!("e+0,{at}")) && go("focuswindow", &at),
                WinOp::Place(r) => {
                    let r = to(r);
                    go("setfloating", &at) && go("resizewindowpixel", &format!("exact {} {},{at}", r.w, r.h)) && go("movewindowpixel", &format!("exact {} {},{at}", r.x, r.y))
                }
                WinOp::Focus => go("focuswindow", &at),
            }
        }
        Desktop::Kde => {
            let c = match op {
                WinOp::Close => "w.closeWindow()".to_string(),
                WinOp::Minimize => "w.minimized=true".into(),
                WinOp::Maximize => "w.setMaximize(true,true)".into(),
                WinOp::Restore => "w.minimized=false;w.setMaximize(false,false)".into(),
                WinOp::Place(r) => {
                    let r = to(r);
                    format!("w.setMaximize(false,false);w.frameGeometry={{x:{},y:{},width:{},height:{}}}", r.x, r.y, r.w, r.h)
                }
                WinOp::Focus => String::new(),
            };
            kde(w.hwnd, &c)
        }
        // what GNOME's own shortcuts do, on the window in front
        _ => {
            use crate::keysym::{ALT, SUPER};
            if !w.foreground && !focus(a, &w) {
                anyhow::bail!("this desktop does not let phase reach the window “{}”", w.title);
            }
            let (mods, key): (&[u32], u32) = match op {
                WinOp::Close => (&[ALT], 0xFFC1),
                WinOp::Minimize => (&[SUPER], 'h' as u32),
                WinOp::Maximize => (&[SUPER], 0xFF52),
                WinOp::Restore => (&[SUPER], 0xFF54),
                _ => anyhow::bail!("this desktop does not let phase place windows"),
            };
            crate::backend::tap(mods, key)?;
            true
        }
    };
    CACHE.lock().take();
    anyhow::ensure!(done, "the desktop did not do it");
    Ok(Some(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_sway_is_sent() {
        let m = message("[pid=7] opacity 0");
        assert_eq!((&m[..6], &m[6..10], &m[10..14], &m[14..]), (&b"i3-ipc"[..], &17u32.to_ne_bytes()[..], &[0u8; 4][..], &b"[pid=7] opacity 0"[..]));
    }

    #[test]
    fn window_lists_of_the_desktops() {
        let leaf = |id: i64, name: &str, focused: bool| {
            json!({"id": id, "name": name, "pid": 999_999, "focused": focused, "visible": true, "nodes": [],
                "rect": {"x": 100, "y": 75, "width": 804, "height": 605}, "window_rect": {"x": 2, "y": 3, "width": 800, "height": 600}, "deco_rect": {"x": 0, "y": 0, "width": 804, "height": 25}})
        };
        let t = json!({"name": "root", "nodes": [
            {"name": "eDP-1", "nodes": [{"name": "1", "nodes": [leaf(5, "one", false), leaf(6, "two", true)], "floating_nodes": []}]},
            {"name": "__i3", "nodes": [{"name": "__i3_scratch", "nodes": [], "floating_nodes": [leaf(7, "put away", false)]}]}]});
        let v = sway_windows(&t);
        assert_eq!(v.iter().map(|(w, _)| (w.hwnd, w.foreground, w.minimized)).collect::<Vec<_>>(), [(6, true, false), (5, false, false), (7, false, true)]);
        assert_eq!((v[0].0.rect, v[0].1), (Rect::new(100, 50, 804, 630), (2, 2, 28, 2)));

        let h = json!([{"address": "0x55d0", "at": [10, 20], "size": [300, 200], "title": "b", "class": "Kitty", "pid": -1, "focusHistoryID": 1, "workspace": {"id": 1}},
            {"address": "0x55d1", "at": [0, 0], "size": [1, 1], "title": "a", "class": "x", "pid": -1, "focusHistoryID": 0, "workspace": {"id": -98}}]);
        let v = hypr_windows(&h);
        assert_eq!((v[0].hwnd, v[0].foreground, v[0].minimized, v[1].process.as_str(), v[1].rect), (0x55d1, true, true, "kitty", Rect::new(10, 20, 300, 200)));

        let k = json!([{"id": "{ab-1}", "title": "Dolphin", "pid": 0, "cls": "dolphin", "x": 1.4, "y": 2.0, "w": 300.0, "h": 200.0, "min": false, "on": true}]);
        let v = kde_windows(&k, |_| 7);
        assert_eq!((v[0].0.as_str(), v[0].1.hwnd, v[0].1.process.as_str(), v[0].1.rect.w), ("{ab-1}", 7, "dolphin", 300));
        assert_eq!(scaled(Rect::new(10, 20, 30, 40), 1.5), Rect::new(15, 30, 45, 60));
    }
}
