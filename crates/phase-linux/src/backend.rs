//! `phase_types::Backend` for Linux. In an X11 session everything goes through the X server; in a
//! Wayland session the picture and the input go through the desktop's portal.

use crate::a11y::A11y;
use crate::way::{seat, Op};
use crate::{apps, capture, clipboard, input, keysym, misc, ocr, wayland, windows, x};
use anyhow::Result;
use phase_draw::geom::{assign_ids, select_elements};
use phase_types::{Backend, Element, Frame, Monitor, MouseButton, OcrWord, Rect, Snapshot, TypeMode, WinOp, WinSel, WindowInfo};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOVER_MS: u64 = 12;
const PASTE_SETTLE_MS: u64 = 250;

pub struct LinuxBackend {
    a11y: A11y,
}

impl LinuxBackend {
    pub fn new() -> Result<Arc<LinuxBackend>> {
        if x::wayland() {
            // a desktop that asks the user does it now, not in the middle of the first task
            seat();
        } else {
            x::need()?;
        }
        Ok(Arc::new(LinuxBackend { a11y: A11y::new() }))
    }

    fn leave_own(&self) {
        if !x::wayland() {
            windows::leave_own();
        } else if windows::own_in_front() {
            if let Some(w) = wayland::list(&self.a11y, 1).into_iter().next() {
                wayland::focus(&self.a11y, &w);
            }
        }
    }
}

/// The topmost window that is mostly on this monitor.
fn topmost_on(windows: &[WindowInfo], monitor: Rect) -> Option<WindowInfo> {
    let area = |r: Rect| r.w as i64 * r.h as i64;
    windows.iter().find(|w| !w.minimized && !w.rect.is_empty() && area(w.rect.intersect(&monitor)) * 2 > area(w.rect)).cloned()
}

impl LinuxBackend {
    /// `several`: only what is on the monitor `screen` counts, else the foreground window does.
    fn read(&self, max_elements: usize, screen: Rect, several: bool) -> Result<Snapshot> {
        let t0 = Instant::now();
        let (sw, sh) = (screen.w as u32, screen.h as u32);
        let windows = wayland::list(&self.a11y, 40);
        let front = wayland::foreground(&self.a11y);
        // several monitors: the window in front on the one that is looked at
        let shown = match &front {
            Some(w) if several && w.rect.intersect(&screen).is_empty() => topmost_on(&windows, screen).or_else(|| front.clone()),
            _ => front.clone(),
        };
        let raw = self.a11y.finish_read(self.a11y.start_read(shown.clone(), true));
        let max = max_elements.max(1);
        let known = wayland::desktop() != wayland::Desktop::Closed;
        let clip = shown.as_ref().filter(|_| known).map(|w| w.rect.intersect(&screen)).filter(|r| !r.is_empty()).unwrap_or(screen);
        let budget = if raw.panel.is_empty() { 0 } else { (max / 5).clamp(4, 24).min(max / 2) };
        let mut panel = select_elements(raw.panel, screen, budget);
        let mut elements: Vec<Element> = select_elements(raw.window, clip, max.saturating_sub(panel.len()));
        assign_ids(&mut elements, 1);
        assign_ids(&mut panel, elements.len() as u32 + 1);
        elements.extend(panel);
        if !raw.error.is_empty() {
            log::debug!("snapshot: {}", raw.error);
        }
        let of = |f: fn(&WindowInfo) -> String| front.as_ref().map(f).unwrap_or_default();
        Ok(Snapshot {
            active_window: of(|w| w.title.clone()),
            active_process: of(|w| w.process.clone()),
            active_hwnd: front.as_ref().map(|w| w.hwnd).unwrap_or(0),
            focused: elements.iter().find(|e| e.focused).map(|e| e.id),
            elements,
            windows,
            screen: (sw, sh),
            uia_ms: t0.elapsed().as_millis() as u32,
        })
    }
}

/// Hold `mods`, press `key`.
pub(crate) fn tap(mods: &[u32], key: u32) -> Result<()> {
    let mut ops: Vec<(Op, u64)> = mods.iter().map(|m| (Op::Key(*m, true), 4)).collect();
    ops.push((Op::Key(key, true), 12));
    ops.push((Op::Key(key, false), 4));
    ops.extend(mods.iter().rev().map(|m| (Op::Key(*m, false), 2)));
    seat().send(ops)
}

pub(crate) fn type_syms(text: &str) -> Result<()> {
    let ops: Vec<(Op, u64)> = text.replace("\r\n", "\n").chars().map(keysym::of_char).flat_map(|s| [(Op::Key(s, true), 3), (Op::Key(s, false), 5)]).collect();
    for part in ops.chunks(400) {
        seat().send(part.to_vec())?;
    }
    Ok(())
}

/// Every layout has these; other characters go through the clipboard (a desktop presses the key a
/// character is on, and there may be none).
fn plain(text: &str) -> bool {
    text.chars().all(|c| matches!(c, ' '..='~' | '\n' | '\t' | '\r'))
}

fn button(b: MouseButton) -> i32 {
    match b {
        MouseButton::Left => 0x110,
        MouseButton::Right => 0x111,
        MouseButton::Middle => 0x112,
    }
}

fn terminal(process: &str) -> bool {
    let p = process.to_lowercase();
    ["terminal", "konsole", "xterm", "kitty", "alacritty", "foot", "wezterm", "ghostty", "tilix", "ptyxis", "kgx", "terminator", "urxvt", "st"].iter().any(|t| if t.len() <= 2 { p == *t } else { p.contains(t) })
}

impl Backend for LinuxBackend {
    fn name(&self) -> &'static str {
        "linux"
    }

    fn capture_kind(&self) -> &'static str {
        if x::wayland() {
            seat().kind()
        } else {
            "x11"
        }
    }

    fn screen_size(&self) -> (u32, u32) {
        if x::wayland() {
            if let Some(s) = seat().size() {
                return s;
            }
        }
        x::screen_size()
    }

    fn scale_factor(&self) -> f64 {
        x::scale()
    }

    fn capture(&self) -> Result<Frame> {
        if !x::wayland() {
            return capture::capture(None);
        }
        let t0 = Instant::now();
        let mut f = seat().frame()?;
        if !capture::qa_mode() {
            // the bar is in the picture and cannot be left out; what lies below it is not known
            if let Some(r) = bar_place().filter(|_| !crate::bar::shown_in_pictures()) {
                let px = Arc::make_mut(&mut f.bgra);
                let c = capture::around(px, f.width as i32, f.height as i32, r);
                capture::fill(px, f.width as i32, f.height as i32, r, c);
            }
        }
        f.capture_ms = t0.elapsed().as_millis() as u32;
        Ok(f)
    }

    /// In a Wayland session phase sees one monitor.
    fn monitors(&self) -> Vec<Monitor> {
        let (w, h) = self.screen_size();
        if x::wayland() {
            return vec![Monitor { rect: Rect::new(0, 0, w as i32, h as i32), scale: self.scale_factor() }];
        }
        let mut v: Vec<Monitor> = x::monitors().into_iter().map(|(r, _)| Monitor { rect: x::from_x(r), scale: x::scale() }).collect();
        v.sort_by_key(|m| ((m.rect.x, m.rect.y) != (0, 0), m.rect.x, m.rect.y));
        v
    }

    fn capture_monitor(&self, monitor: Rect) -> Result<Frame> {
        if (monitor.x, monitor.y) == (0, 0) || x::wayland() {
            return self.capture();
        }
        capture::capture(Some(monitor))
    }

    fn snapshot(&self, max_elements: usize) -> Result<Snapshot> {
        let (w, h) = self.screen_size();
        self.read(max_elements, Rect::new(0, 0, w as i32, h as i32), false)
    }

    fn snapshot_on(&self, max_elements: usize, monitor: Rect) -> Result<Snapshot> {
        self.read(max_elements, monitor, true)
    }

    fn cursor_pos(&self) -> (i32, i32) {
        if x::wayland() {
            seat().at()
        } else {
            input::cursor_pos()
        }
    }

    fn mouse_move(&self, px: i32, py: i32) -> Result<()> {
        if x::wayland() {
            return seat().send(vec![(Op::Motion(px as f64, py as f64), 0)]);
        }
        input::mouse_move(px, py)
    }

    fn click(&self, px: i32, py: i32, b: MouseButton, count: u32) -> Result<()> {
        if x::wayland() {
            let mut ops = vec![(Op::Motion(px as f64, py as f64), HOVER_MS + 8)];
            for _ in 0..count.clamp(1, 3) {
                ops.push((Op::Button(button(b), true), 14));
                ops.push((Op::Button(button(b), false), 30));
            }
            return seat().send(ops);
        }
        input::click(px, py, b, count, HOVER_MS)
    }

    fn mouse_down(&self, b: MouseButton) -> Result<()> {
        if x::wayland() {
            return seat().send(vec![(Op::Button(button(b), true), 0)]);
        }
        input::mouse_button(b, true)
    }

    fn mouse_up(&self, b: MouseButton) -> Result<()> {
        if x::wayland() {
            return seat().send(vec![(Op::Button(button(b), false), 0)]);
        }
        input::mouse_button(b, false)
    }

    fn scroll(&self, px: i32, py: i32, dx: i32, dy: i32) -> Result<()> {
        if x::wayland() {
            return seat().send(vec![(Op::Motion(px as f64, py as f64), 10), (Op::Wheel(dx, -dy), 0)]);
        }
        input::scroll(px, py, dx, dy)
    }

    fn key_combo(&self, keys: &str) -> Result<()> {
        self.leave_own();
        if x::wayland() {
            let (mods, key) = keysym::combo(keys)?;
            return tap(&mods, key);
        }
        input::key_combo(keys)
    }

    fn type_text(&self, text: &str, mode: TypeMode) -> Result<()> {
        self.leave_own();
        if mode == TypeMode::Keys && (!x::wayland() || plain(text) || seat().kind() == "wlroots") {
            return if x::wayland() { type_syms(text) } else { input::type_keys(text) };
        }
        let before = clipboard::get_text().ok();
        if let Err(e) = clipboard::set_text(text) {
            log::warn!("typing instead of pasting: {e:#}");
            return if x::wayland() { type_syms(text) } else { input::type_keys(text) };
        }
        std::thread::sleep(Duration::from_millis(30));
        let front = wayland::foreground(&self.a11y).map(|w| w.process).unwrap_or_default();
        self.key_combo(if terminal(&front) { "ctrl+shift+v" } else { "ctrl+v" })?;
        std::thread::sleep(Duration::from_millis(PASTE_SETTLE_MS));
        if let Some(b) = before {
            let _ = clipboard::set_text(&b);
        }
        Ok(())
    }

    fn release_modifiers(&self) {
        if x::wayland() {
            if seat().problem().is_none() {
                let _ = seat().send([keysym::SHIFT, keysym::CONTROL, keysym::ALT, keysym::SUPER].map(|k| (Op::Key(k, false), 0)).to_vec());
            }
        } else {
            input::release_modifiers();
        }
    }

    fn focus_window(&self, query: &str) -> Result<Option<WindowInfo>> {
        let Some(mut w) = windows::find_in(&wayland::list(&self.a11y, 80), query) else { return Ok(None) };
        w.foreground = wayland::focus(&self.a11y, &w);
        w.minimized = false;
        Ok(Some(w))
    }

    fn shell_open(&self, target: &str) -> Result<()> {
        apps::open(target)
    }

    fn set_excluded_hwnds(&self, hwnds: &[isize]) {
        let mut set = windows::excluded().lock();
        set.clear();
        set.extend(hwnds.iter().filter(|h| **h != 0));
    }

    fn window_rect(&self, hwnd: isize) -> Option<Rect> {
        if !x::wayland() || windows::excluded().lock().contains(&hwnd) {
            return windows::inner(hwnd);
        }
        wayland::list(&self.a11y, 80).into_iter().find(|w| w.hwnd == hwnd).map(|w| w.rect)
    }

    fn ocr(&self, region: Rect, lang: &str) -> Result<Vec<OcrWord>> {
        let on = phase_types::monitor_at(&self.monitors(), region.center()).map(|m| m.rect).unwrap_or_default();
        let f = self.capture_monitor(on)?;
        let (at, local) = (f.at, f.local(region));
        Ok(phase_types::words_at(at, ocr::ocr(f, local, lang)?))
    }

    fn set_priority(&self, pid: u32, normal: bool) {
        misc::set_priority(pid, normal);
    }

    fn local_time(&self) -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
        misc::local_time()
    }

    fn battery(&self) -> Option<(u8, bool)> {
        misc::battery()
    }

    fn volume(&self) -> Option<u8> {
        misc::volume()
    }

    fn set_volume(&self, pct: u8) -> Result<()> {
        misc::set_volume(pct)
    }

    fn idle_ms(&self) -> Option<u64> {
        misc::idle_ms()
    }

    fn lock_screen(&self) -> Result<()> {
        misc::lock_screen()
    }

    fn set_ghost(&self, on: bool) {
        input::set_ghost(on);
    }

    fn give_back_cursor(&self) {
        if !x::wayland() {
            input::give_back();
        }
    }

    fn has_url_handler(&self, scheme: &str) -> bool {
        apps::has_url_handler(scheme)
    }

    fn visible_rect(&self, hwnd: isize) -> Option<Rect> {
        windows::visible_rect(hwnd).or_else(|| self.window_rect(hwnd))
    }

    fn move_window(&self, hwnd: isize, px: i32, py: i32) -> Result<()> {
        anyhow::ensure!(windows::move_to(hwnd, px, py), "the window {hwnd:#x} could not be moved");
        Ok(())
    }

    fn work_area(&self, px: i32, py: i32) -> Rect {
        windows::work_area(px, py)
    }

    fn confirm_box(&self, title: &str, text: &str, timeout_s: u32) -> bool {
        misc::confirm_box(title, text, timeout_s)
    }

    fn key_down(&self, key: &str) -> Result<()> {
        self.leave_own();
        if x::wayland() {
            return seat().send(vec![(Op::Key(keysym::one(key)?, true), 0)]);
        }
        input::key_event(key, false)
    }

    fn key_up(&self, key: &str) -> Result<()> {
        if x::wayland() {
            return seat().send(vec![(Op::Key(keysym::one(key)?, false), 0)]);
        }
        input::key_event(key, true)
    }

    fn clipboard_get(&self) -> Result<String> {
        clipboard::get_text()
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        clipboard::set_text(text)
    }

    fn clipboard_set_image(&self, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
        clipboard::set_image(w, h, bgra)
    }

    fn window_op(&self, sel: &WinSel, op: WinOp) -> Result<Option<WindowInfo>> {
        wayland::window_op(&self.a11y, sel, op)
    }

    fn kill_tree(&self, pid: u32) -> bool {
        misc::kill_tree(pid)
    }

    fn focused_element(&self) -> Option<Element> {
        self.a11y.finish_read(self.a11y.start_read(wayland::foreground(&self.a11y), false)).focused
    }

    fn front(&self) -> Option<WindowInfo> {
        wayland::foreground(&self.a11y)
    }

    fn apps(&self) -> Vec<(String, String)> {
        apps::list()
    }

    fn launch(&self, id: &str) -> Result<()> {
        apps::launch(id)
    }

    fn missing(&self) -> Vec<String> {
        let mut v = Vec::new();
        if x::wayland() {
            v.extend(seat().problem());
            if x::get().is_none() {
                v.push("XWayland is not running: the bar and the agent cursor cannot be shown".into());
            }
            if !crate::watch::can_read_devices() {
                v.push("In this Wayland session Esc stops the agent only while the bar is in front; the shortcut “Stop phase” works everywhere".into());
            }
        }
        if !ocr::available() {
            v.push("Tesseract is not installed (package tesseract-ocr): text in programs that do not describe themselves cannot be read".into());
        }
        v
    }

    fn pictures_dir(&self) -> Option<PathBuf> {
        misc::pictures_dir()
    }
}

/// The largest of phase's own windows that can be seen: the bar.
fn bar_place() -> Option<Rect> {
    let own: Vec<isize> = windows::excluded().lock().iter().copied().collect();
    let stage = crate::overlay_ids();
    own.into_iter().filter(|h| !stage.contains(h)).filter(|h| windows::is_viewable(*h)).filter_map(windows::visible_rect).filter(|r| !r.is_empty()).max_by_key(|r| r.w as i64 * r.h as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_typed_and_where_pasting_differs() {
        assert!(plain("Hello, world!\n\tx") && !plain("Günaydın") && !plain("日本"));
        assert!(terminal("gnome-terminal-server") && terminal("konsole") && terminal("st") && !terminal("steam") && !terminal("firefox"));
    }
}
