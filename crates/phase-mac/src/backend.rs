//! `phase_types::Backend` for macOS.

use crate::capture::{self, Capturer};
use crate::tree::{Target, Tree};
use crate::{apps, ax, clipboard, input, shell, sys, system, windows as win};
use anyhow::{anyhow, Result};
use phase_draw::geom::{assign_ids, select_elements};
use phase_types::{Backend, Element, Frame, Monitor, MouseButton, OcrWord, Rect, Snapshot, TypeMode, WinOp, WinSel, WindowInfo};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const ALLOW_CONTROL: &str = "allow phase in System Settings → Privacy & Security → Accessibility, then start it again.";
pub const ALLOW_SCREEN: &str = "allow phase in System Settings → Privacy & Security → Screen & System Audio Recording, then start it again.";

/// Wait after the move before pressing, so hover states register (menus, web buttons).
const HOVER_MS: u64 = 16;
/// Delay after ⌘V before the previous clipboard text is restored.
const PASTE_SETTLE_MS: u64 = 280;

pub struct MacBackend {
    capturer: Capturer,
    tree: Tree,
    note: parking_lot::Mutex<String>,
}

impl MacBackend {
    pub fn new() -> Result<Arc<MacBackend>> {
        let b = Arc::new(MacBackend { capturer: Capturer::default(), tree: Tree::default(), note: Default::default() });
        b.ask_once();
        input::learn_layout();
        // the Dock and the list of apps are read now, not on the agent's first look
        b.tree.warm();
        apps::warm();
        Ok(b)
    }

    /// Let macOS show its two dialogs, once per process: phase then stands in both lists of the
    /// settings, where the user only has to switch it on.
    fn ask_once(&self) {
        static ASKED: std::sync::Once = std::sync::Once::new();
        if !sys::may_ask() {
            return;
        }
        ASKED.call_once(|| {
            if !ax::trusted(false) {
                ax::trusted(true);
            }
            if !capture::permitted() {
                capture::ask();
            }
        });
    }

    /// The last problem of the Accessibility API ("" = the last snapshot was read fine). For `doctor`.
    pub fn note(&self) -> String {
        self.note.lock().clone()
    }
}

impl MacBackend {
    /// `several`: only what is on the display `screen` counts, else the foreground window does.
    fn read(&self, max_elements: usize, screen: Rect, several: bool) -> Result<Snapshot> {
        let t0 = Instant::now();
        let front = win::foreground();
        // several displays: the window in front on the one that is looked at
        let shown = match &front {
            Some(w) if several && w.rect.intersect(&screen).is_empty() => {
                let area = |r: Rect| r.w as i64 * r.h as i64;
                win::list(40).into_iter().find(|w| !w.minimized && !w.rect.is_empty() && area(w.rect.intersect(&screen)) * 2 > area(w.rect)).or_else(|| front.clone())
            }
            _ => front.clone(),
        };
        let target = shown.as_ref().map(|w| Target { pid: w.pid as i32, window: w.hwnd as u32 }).unwrap_or_default();
        // the tree is read on its worker while this thread lists the windows
        let pending = self.tree.start(Some(target));
        let windows = win::list(40);
        let raw = self.tree.finish(pending);

        let max = max_elements.max(1);
        // menus reach out of their window: the display is the limit, not the window
        let bars_budget = if raw.bars.is_empty() { 0 } else { (max / 5).clamp(4, 24).min(max / 2) };
        let mut bars = select_elements(raw.bars, screen, bars_budget);
        let mut own: Vec<Element> = select_elements(raw.window, screen, max.saturating_sub(bars.len()));
        if own.len() + bars.len() > max {
            bars.truncate(max.saturating_sub(own.len()));
        }
        if let Some(f) = raw.focused.as_ref() {
            if !own.iter().any(|e| e.focused) {
                let (cx, cy) = f.rect.center();
                if let Some(m) = own.iter_mut().find(|e| e.role == f.role && e.rect.contains(cx, cy)) {
                    m.focused = true;
                }
            }
        }
        assign_ids(&mut own, 1);
        let next = own.len() as u32 + 1;
        assign_ids(&mut bars, next);
        let focused = own.iter().chain(bars.iter()).find(|e| e.focused).map(|e| e.id);
        let mut elements = own;
        elements.extend(bars);
        if !raw.error.is_empty() {
            log::debug!("snapshot: {}", raw.error);
        }
        *self.note.lock() = raw.error;
        Ok(Snapshot {
            active_window: front.as_ref().map(|w| w.title.clone()).unwrap_or_default(),
            active_process: front.as_ref().map(|w| w.process.clone()).unwrap_or_default(),
            active_hwnd: front.as_ref().map(|w| w.hwnd).unwrap_or(0),
            focused,
            elements,
            windows,
            screen: (screen.w.max(1) as u32, screen.h.max(1) as u32),
            uia_ms: t0.elapsed().as_millis() as u32,
        })
    }
}

impl Backend for MacBackend {
    fn name(&self) -> &'static str {
        "macos"
    }

    fn capture_kind(&self) -> &'static str {
        "screencapturekit"
    }

    fn screen_size(&self) -> (u32, u32) {
        let r = sys::screen();
        (r.w.max(1) as u32, r.h.max(1) as u32)
    }

    fn scale_factor(&self) -> f64 {
        sys::scale()
    }

    fn capture(&self) -> Result<Frame> {
        self.capturer.capture(None)
    }

    fn monitors(&self) -> Vec<Monitor> {
        let mut v: Vec<Monitor> = win::displays().into_iter().map(|(rect, _)| Monitor { rect, scale: sys::scale() }).collect();
        v.sort_by_key(|m| ((m.rect.x, m.rect.y) != (0, 0), m.rect.x, m.rect.y));
        if v.first().is_none_or(|m| (m.rect.x, m.rect.y) != (0, 0)) {
            v.insert(0, Monitor { rect: sys::screen(), scale: sys::scale() });
        }
        v
    }

    fn capture_monitor(&self, monitor: Rect) -> Result<Frame> {
        self.capturer.capture(Some(monitor).filter(|r| (r.x, r.y) != (0, 0)))
    }

    fn snapshot(&self, max_elements: usize) -> Result<Snapshot> {
        self.read(max_elements, sys::screen(), false)
    }

    fn snapshot_on(&self, max_elements: usize, monitor: Rect) -> Result<Snapshot> {
        self.read(max_elements, monitor, true)
    }

    // ── input ──

    fn cursor_pos(&self) -> (i32, i32) {
        input::cursor_pos()
    }

    fn mouse_move(&self, x: i32, y: i32) -> Result<()> {
        input::mouse_move(x, y)
    }

    fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
        input::click(x, y, button, count, HOVER_MS)
    }

    fn mouse_down(&self, button: MouseButton) -> Result<()> {
        input::mouse_button(button, true)
    }

    fn mouse_up(&self, button: MouseButton) -> Result<()> {
        input::mouse_button(button, false)
    }

    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
        input::wheel(x, y, dx * 120, dy * 120)
    }

    fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
        input::wheel(x, y, dx, dy)
    }

    fn key_combo(&self, keys: &str) -> Result<()> {
        win::leave_own();
        input::key_combo(keys)
    }

    fn key_down(&self, key: &str) -> Result<()> {
        win::leave_own();
        input::key_event(key, false)
    }

    fn key_up(&self, key: &str) -> Result<()> {
        input::key_event(key, true)
    }

    fn type_text(&self, text: &str, mode: TypeMode) -> Result<()> {
        win::leave_own();
        match mode {
            TypeMode::Keys => input::type_keys(text),
            TypeMode::Paste => {
                let previous = clipboard::get_text();
                if !clipboard::set_text(text) {
                    return input::type_keys(text);
                }
                input::paste()?;
                std::thread::sleep(Duration::from_millis(PASTE_SETTLE_MS));
                if let Some(p) = previous {
                    clipboard::set_text(&p);
                }
                Ok(())
            }
        }
    }

    fn release_modifiers(&self) {
        input::release_modifiers();
    }

    fn set_ghost(&self, on: bool) {
        input::set_ghost(on);
        crate::tap::set_ghost(on);
    }

    fn give_back_cursor(&self) {
        input::give_back();
    }

    // ── windows ──

    fn focus_window(&self, query: &str) -> Result<Option<WindowInfo>> {
        let Some(mut w) = win::find(query) else { return Ok(None) };
        win::bring_to_front(&w);
        std::thread::sleep(Duration::from_millis(60));
        w.foreground = true;
        w.minimized = false;
        Ok(Some(w))
    }

    fn window_op(&self, sel: &WinSel, op: WinOp) -> Result<Option<WindowInfo>> {
        Ok(win::window_op(sel, op))
    }

    fn front(&self) -> Option<WindowInfo> {
        win::foreground()
    }

    fn set_excluded_hwnds(&self, _: &[isize]) {
        // pictures and lists leave out the whole process; its windows need not be named
        capture::window_opened();
    }

    fn window_rect(&self, hwnd: isize) -> Option<Rect> {
        win::rect_of(hwnd)
    }

    fn visible_rect(&self, hwnd: isize) -> Option<Rect> {
        shell::visible_rect(hwnd).or_else(|| win::rect_of(hwnd))
    }

    fn move_window(&self, hwnd: isize, x: i32, y: i32) -> Result<()> {
        win::move_to(hwnd, x, y).then_some(()).ok_or_else(|| anyhow!("window {hwnd:#x} could not be moved"))
    }

    fn work_area(&self, x: i32, y: i32) -> Rect {
        win::work_area(x, y)
    }

    fn focused_element(&self) -> Option<Element> {
        let pending = self.tree.start(None);
        self.tree.finish(pending).focused
    }

    fn caret_rect(&self) -> Option<Rect> {
        self.tree.caret()
    }

    // ── programs and the system ──

    fn shell_open(&self, target: &str) -> Result<()> {
        apps::open(target)
    }

    fn apps(&self) -> Vec<(String, String)> {
        apps::apps()
    }

    fn launch(&self, id: &str) -> Result<()> {
        apps::launch(id)
    }

    fn has_url_handler(&self, scheme: &str) -> bool {
        apps::has_url_handler(scheme)
    }

    fn pictures_dir(&self) -> Option<std::path::PathBuf> {
        apps::pictures_dir()
    }

    fn ocr(&self, region: Rect, lang: &str) -> Result<Vec<OcrWord>> {
        let on = phase_types::monitor_at(&self.monitors(), region.center()).map(|m| m.rect).unwrap_or_default();
        let f = self.capture_monitor(on)?;
        let (at, local) = (f.at, f.local(region));
        Ok(phase_types::words_at(at, crate::ocr::ocr(f, local, lang)?))
    }

    fn volume(&self) -> Option<u8> {
        system::volume()
    }

    fn set_volume(&self, pct: u8) -> Result<()> {
        system::set_volume(pct)
    }

    fn battery(&self) -> Option<(u8, bool)> {
        system::battery()
    }

    fn local_time(&self) -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
        system::local_time()
    }

    fn idle_ms(&self) -> Option<u64> {
        system::idle_ms()
    }

    fn lock_screen(&self) -> Result<()> {
        system::lock_screen()
    }

    fn set_priority(&self, pid: u32, normal: bool) {
        system::set_priority(pid, normal);
    }

    fn kill_tree(&self, pid: u32) -> bool {
        system::kill_tree(pid)
    }

    fn clipboard_get(&self) -> Result<String> {
        clipboard::get_text().ok_or_else(|| anyhow!("the clipboard has no text"))
    }

    fn clipboard_set(&self, text: &str) -> Result<()> {
        clipboard::set_text(text).then_some(()).ok_or_else(|| anyhow!("the clipboard did not take the text"))
    }

    fn clipboard_set_image(&self, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
        clipboard::set_image(w, h, bgra).then_some(()).ok_or_else(|| anyhow!("the clipboard did not take the picture"))
    }

    fn confirm_box(&self, title: &str, text: &str, timeout_s: u32) -> bool {
        shell::confirm_box(title, text, timeout_s)
    }

    fn missing(&self) -> Vec<String> {
        let mut v = Vec::new();
        if !ax::trusted(false) {
            v.push(format!("phase cannot click, type or read windows: {ALLOW_CONTROL}"));
        }
        if !capture::permitted() {
            v.push(format!("phase cannot see the screen: {ALLOW_SCREEN}"));
        }
        v
    }
}
