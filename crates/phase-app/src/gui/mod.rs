//! The phase bar: tao window + wry (WebView2, WebKitGTK or WKWebView) + tray + global hotkey, with
//! the engine and its local server running in-process (tokio runtime).
//!
//! What a window can do differs: `win` is this system's half (`win.rs`, `linux.rs` or `mac.rs`, all
//! with the same functions), `instance` the part about being the only phase.

#[cfg(unix)]
mod instance;
mod mover;
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub mod win;
#[cfg(target_os = "macos")]
#[path = "mac.rs"]
pub mod win;
#[cfg(windows)]
pub mod win;
#[cfg(windows)]
use win as instance;

use crate::eng::{Engine, EngineOptions};
use crate::shell_core::{
    self as core, choose_backdrop, engine_url, ipc_allowed, navigation_decision, parse_command, region_rects,
    restore_anchor, Anchor, Command, Mode, NavDecision, Rect, Shape, ShellPrefs, BOTTOM_MARGIN,
};
use crate::state::EngineInfo;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalSize};
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
#[cfg(windows)]
use tao::platform::windows::{EventLoopBuilderExtWindows, WindowBuilderExtWindows};
use tao::window::{Icon as WinIcon, Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::http::{header::CONTENT_TYPE, Response, StatusCode};
#[cfg(windows)]
use wry::WebViewBuilderExtWindows;
use wry::{BackgroundThrottlingPolicy, NewWindowResponse, PermissionKind, PermissionResponse, WebContext, WebView, WebViewBuilder};

/// Makes the page behave like an app, not a browser tab: no browser context menu (Print, Save as,
/// Inspect…) except the edit menu in text fields, no page zoom, no drag-out of images/links,
/// no browser shortcuts (Ctrl+P/F/R/U, F5, F12), no text selection outside fields.
const APP_GUARDS: &str = "(function(){var ed=function(t){return t&&t.closest&&t.closest('input,textarea,[contenteditable=true]')};\
document.addEventListener('contextmenu',function(e){if(!ed(e.target))e.preventDefault()},true);\
document.addEventListener('dragstart',function(e){if(!ed(e.target))e.preventDefault()},true);\
document.addEventListener('wheel',function(e){if(e.ctrlKey)e.preventDefault()},{capture:true,passive:false});\
document.addEventListener('keydown',function(e){var k=(e.key||'').toLowerCase();\
if(k==='f5'||k==='f12'||k==='f3'||k==='f7'||((e.ctrlKey||e.metaKey)&&['p','f','r','u','s','o','j','h','g','+','-','=','0'].indexOf(k)>=0&&!e.altKey)||(e.ctrlKey&&e.shiftKey&&['i','j','c'].indexOf(k)>=0)){\
if(!(e.ctrlKey&&ed(e.target)&&['a','c','v','x','z','y'].indexOf(k)>=0)){e.preventDefault();}}},true);\
var st=document.createElement('style');st.textContent='html,body{-webkit-user-select:none;user-select:none}input,textarea{-webkit-user-select:text;user-select:text}img,a{-webkit-user-drag:none}';\
(document.head||document.documentElement).appendChild(st);})();";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What draws the page.
#[cfg(windows)]
const WEB_ENGINE: &str = "WebView2";
#[cfg(target_os = "linux")]
const WEB_ENGINE: &str = "WebKitGTK";
#[cfg(target_os = "macos")]
const WEB_ENGINE: &str = "WebKit";
const ICON_32: &[u8] = include_bytes!("../../../../brand/icon-32.png");
#[cfg(windows)]
const ICON_64: &[u8] = include_bytes!("../../../../brand/icon-64.png");
/// Logical size of the error page.
const ERROR_SIZE: (f64, f64) = (440.0, 300.0);
/// Show the window even if the page never says `ready` (slow first WebView2 start).
const READY_FALLBACK: Duration = Duration::from_millis(2500);

/// PHASE_QA=1: the bar and the agent cursor stay visible to screen capture (QA screenshots).
fn phase_win_qa() -> bool {
    std::env::var("PHASE_QA").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false)
}

pub enum UserEvent {
    Command(Command),
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Hotkey(GlobalHotKeyEvent),
    /// A shortcut the desktop keeps for phase (Wayland): its id, down or up.
    #[cfg(target_os = "linux")]
    Shortcut(String, bool),
    ShowFallback,
    /// The page did not answer `__phaseExit('hide')` in time.
    HideFallback,
    /// The engine started a run (ours, a connector's or an outside MCP client's).
    RunStarted,
    /// The engine needs the user (confirmation / question) — show the bar even if hidden.
    NeedsUser,
    /// Second instance / `phase.exe` launched again.
    Summon,
    /// Run state / capture setting changed (run_start, run_end, hello).
    CaptureState { running: Option<bool>, policy: Option<String> },
    /// Some seconds after the work: the bar may be on screenshots again (unless it began anew).
    CaptureShow(u32),
    /// The user let go of the bar (`true`: it was moved).
    Dropped(bool),
    /// A run ended a while ago: a bar the engine had slid aside goes back to its place.
    Home,
}

fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    (rgba.len() == (w * h * 4) as usize).then_some((rgba, w, h))
}

fn win_icon(bytes: &[u8]) -> Option<WinIcon> {
    let (rgba, w, h) = decode_png(bytes)?;
    WinIcon::from_rgba(rgba, w, h).ok()
}

fn send_after(proxy: &EventLoopProxy<UserEvent>, delay: Duration, ev: UserEvent) {
    let p = proxy.clone();
    let _ = std::thread::Builder::new().name("phase-timer".into()).spawn(move || {
        std::thread::sleep(delay);
        let _ = p.send_event(ev);
    });
}

fn hotkey_of(spec: &str) -> Option<HotKey> {
    let mut mods = Modifiers::empty();
    let mut code = None;
    for part in spec.split('+') {
        match part.trim() {
            "ctrl" => mods |= Modifiers::CONTROL,
            "alt" => mods |= Modifiers::ALT,
            "shift" => mods |= Modifiers::SHIFT,
            "space" => code = Some(Code::Space),
            "m" => code = Some(Code::KeyM),
            "p" => code = Some(Code::KeyP),
            "f9" => code = Some(Code::F9),
            _ => return None,
        }
    }
    Some(HotKey::new(Some(mods), code?))
}

/// Register the first free hotkey of `chain`.
fn register_hotkey(m: &GlobalHotKeyManager, chain: &[&'static str]) -> Option<(HotKey, &'static str)> {
    for &spec in chain {
        let Some(hk) = hotkey_of(spec) else { continue };
        match m.register(hk) {
            Ok(()) => return Some((hk, spec)),
            Err(e) => log::warn!("hotkey {spec} unavailable: {e}"),
        }
    }
    None
}

/// For `phase.exe doctor`: which hotkeys are free right now.
pub fn hotkey_report() -> String {
    #[cfg(target_os = "linux")]
    if win::wayland() {
        return "kept by the desktop (Wayland): see its keyboard settings".into();
    }
    let Ok(m) = GlobalHotKeyManager::new() else { return "hotkey manager unavailable".into() };
    let mut parts = Vec::new();
    for spec in core::HOTKEY_CHAIN.iter().chain(core::PTT_CHAIN.iter()) {
        let Some(hk) = hotkey_of(spec) else { continue };
        if m.register(hk).is_ok() {
            let _ = m.unregister(hk);
            parts.push(format!("{spec} free"));
        } else {
            parts.push(format!("{spec} in use"));
        }
    }
    let running = crate::state::read_alive().is_some();
    format!("{}{}", parts.join(", "), if running { " (the running phase app holds one of them)" } else { "" })
}

fn error_page(title: &str, detail: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>
html,body{{margin:0;height:100%;background:transparent;color:#2B2522;font:13px/1.45 "Segoe UI Variable Text","Segoe UI",system-ui,sans-serif;overflow:hidden}}
.w{{position:absolute;inset:0;padding:22px 24px;display:flex;flex-direction:column;box-sizing:border-box;background:#F1EBE5;border:1px solid rgba(74,54,40,.09);border-radius:14px}}
h1{{font-size:15px;font-weight:500;margin:0 0 8px;display:flex;gap:10px;align-items:center}}
h1 i{{width:9px;height:9px;border-radius:50%;background:#C8553D}}
pre{{flex:1;margin:6px 0 14px;padding:10px 12px;background:#F5F0EB;border:1px solid rgba(74,54,40,.09);border-radius:10px;white-space:pre-wrap;color:#6E625A;font:12px/1.4 Consolas,monospace;overflow:auto}}
p{{margin:0;color:#6E625A}}.b{{display:flex;gap:8px;justify-content:flex-end}}
button{{font:inherit;color:#2B2522;background:#F5F0EB;border:1px solid rgba(74,54,40,.12);border-radius:999px;padding:7px 16px;cursor:pointer}}
button:hover{{background:#EEE7E0}}</style></head><body><div class="w">
<h1><i></i>{t}</h1><p>phase başlatılamadı · phase could not start</p><pre>{d}</pre>
<div class="b"><button onclick="ipc('open_logs')">Günlükler · Logs</button><button onclick="ipc('quit')">Kapat · Quit</button></div></div>
<script>function ipc(c){{try{{window.ipc.postMessage(JSON.stringify({{cmd:c}}))}}catch(e){{}}}}
document.querySelector('.w').addEventListener('mousedown',e=>{{if(e.button===0&&e.target.tagName!=='BUTTON')ipc('start_drag')}});
setTimeout(()=>ipc('ready'),30)</script></body></html>"#,
        t = esc(title),
        d = esc(detail)
    )
}

struct MenuIds {
    toggle: MenuId,
    shot: MenuId,
    reset: MenuId,
    connect: MenuId,
    logs: MenuId,
    quit: MenuId,
}

struct App {
    window: Rc<Window>,
    webview: WebView,
    hwnd: isize,
    proxy: EventLoopProxy<UserEvent>,
    engine: Option<Arc<Engine>>,
    rt: Arc<tokio::runtime::Runtime>,
    page_url: String,
    /// What the page currently paints (window size + rounded rects).
    shape: Shape,
    /// Where the bar rests: centre-x and the bottom of its band (moves only when the user drags
    /// or docks it; a card or the unfolded bar may shift the window for a while).
    anchor: Anchor,
    mover: Arc<mover::Mover>,
    /// The engine slid the bar aside (it was about to click under it): by this much.
    aside: Option<(i32, i32)>,
    /// Work areas when the bar was last placed (a changed screen layout places it again).
    works: Vec<Rect>,
    prefs_path: PathBuf,
    save_at: Option<Instant>,
    backdrop: &'static str,
    os_build: u32,
    error: bool,
    visible: bool,
    ready: bool,
    hide_pending: bool,
    background: bool,
    /// Windows started phase (v1.8): the bar comes without taking the keyboard away
    startup: bool,
    /// `ui.hide_from_capture` + whether a run / external MCP session is active.
    cap_policy: String,
    cap_running: bool,
    /// counts the changes of `cap_running`
    cap_turn: u32,
    cap_applied: Option<bool>,
    menu: MenuIds,
    _tray: Option<TrayIcon>,
    _hotkeys: Option<GlobalHotKeyManager>,
    hotkey_id: Option<u32>,
    ptt_id: Option<u32>,
    ptt_down: bool,
}

impl App {
    // ───────────── geometry ─────────────

    fn client_rect(&self) -> Option<(core::Insets, Rect)> {
        win::window_insets(self.hwnd)
    }

    /// Clip the window to the page's shapes (everything else is click-through).
    fn update_region(&self) {
        let Some((ins, _)) = self.client_rect() else { return };
        let rects = region_rects(&self.shape, win::scale_of(&self.window), ins);
        if !win::set_shape_region(self.hwnd, &rects) {
            log::debug!("SetWindowRgn failed for {} rect(s)", rects.len());
        }
    }

    fn work(&self) -> Rect {
        let half = self.band() / 2;
        let probe = Rect::new(self.anchor.0 - half, self.anchor.1 - 2 * half, 2 * half, 2 * half);
        core::pick_work_area(&probe, &win::all_work_areas())
            .or_else(|| win::work_area_for_window(self.hwnd))
            .unwrap_or(Rect::new(0, 0, 1280, 720))
    }

    /// Where the window belongs for the current shape and anchor (client rect).
    fn target(&self) -> Rect {
        let mut r = core::place(self.anchor, &self.shape, win::scale_of(&self.window), self.work());
        if let Some((dx, dy)) = self.aside {
            r.x += dx;
            r.y += dy;
        }
        r
    }

    /// The page paints something else: clip the window to it and bring it to where that is all
    /// on the screen. The bar itself never jumps: a new window size or a flipped layout keeps it
    /// where it is, the rest is a glide.
    fn apply_shape(&mut self, shape: Shape) {
        let scale = win::scale_of(&self.window);
        let size = shape.physical_size(scale);
        let old = std::mem::replace(&mut self.shape, shape);
        let Some((ins, client)) = self.client_rect() else {
            self.window.set_inner_size(LogicalSize::new(self.shape.w, self.shape.h));
            self.update_region();
            return;
        };
        if self.mover.dragging() {
            // the user holds it: only the clipping changes (sizes wait for the drop)
            self.update_region();
            return;
        }
        let (cx, base) = core::anchor_at(client, &old, scale);
        let y = if self.shape.flip { base - self.band() } else { base - size.1 };
        let here = Rect::new(cx - size.0 / 2, y, size.0, size.1);
        let to = self.target();
        // hidden or never placed: straight to its place
        let start = if self.visible { here } else { to };
        if start != client && !self.mover.set(ins.outer_from_client(start)) {
            self.window.set_inner_size(PhysicalSize::new(size.0.max(1) as u32, size.1.max(1) as u32));
        }
        self.update_region();
        if start != to {
            self.glide_to(to, ins);
        }
    }

    fn glide_to(&self, to: Rect, ins: core::Insets) {
        let o = ins.outer_from_client(to);
        let d = win::outer_pos(self.hwnd).map(|(x, y)| (((o.x - x) as f64).powi(2) + ((o.y - y) as f64).powi(2)).sqrt()).unwrap_or(0.0);
        self.mover.glide((o.x, o.y), core::glide_ms(d));
    }

    /// Height of the bar band (physical px): the part of the window that must stay on screen.
    fn band(&self) -> i32 {
        (core::COMPACT_SIZE.1 * win::scale_of(&self.window)).round() as i32
    }

    fn place_initially(&mut self, prefs: &ShellPrefs) {
        let works = win::all_work_areas();
        let primary = win::primary_work_area().or_else(|| works.first().copied()).unwrap_or(Rect::new(0, 0, 1280, 720));
        self.anchor = restore_anchor(prefs.position(), win::scale_of(&self.window), &works, primary);
        self.works = works;
        let shape = self.shape.clone();
        self.apply_shape(shape);
    }

    /// Tell the page how much room there is around the bar's resting place (CSS px) and on which
    /// side its cards belong; the page answers with a new shape when its layout changes.
    fn send_dock(&self) {
        let (scale, work) = (win::scale_of(&self.window).max(0.1), self.work());
        let css = |v: i32| (v as f64 / scale).round();
        let flip = core::wants_flip(self.anchor, scale, work);
        self.dispatch(
            "phase:dock",
            json!({
                "flip": flip,
                "left": css(self.anchor.0 - work.x),
                "right": css(work.right() - self.anchor.0),
                "height": css(if flip { work.bottom() - self.anchor.1 } else { self.anchor.1 - self.band() - work.y }),
            }),
        );
    }

    /// The bar rests at a new place: go there, tell the page, remember it.
    fn rest_at(&mut self, anchor: Anchor) {
        self.anchor = anchor;
        self.aside = None;
        if let Some(e) = &self.engine {
            e.bar_moved();
        }
        if let Some((ins, client)) = self.client_rect() {
            let to = self.target();
            if to != client {
                self.glide_to(to, ins);
            }
        }
        self.send_dock();
        self.schedule_save();
    }

    fn start_drag(&mut self) {
        self.aside = None;
        let p = self.proxy.clone();
        self.mover.drag(move |moved| {
            let _ = p.send_event(UserEvent::Dropped(moved));
        });
    }

    fn on_dropped(&mut self, moved: bool) {
        self.dispatch("phase:dropped", json!({"moved": moved}));
        let Some((_, client)) = self.client_rect() else { return };
        let scale = win::scale_of(&self.window);
        let works = win::all_work_areas();
        // the monitor under the bar, not under the middle of the (tall, mostly empty) window
        let e = self.shape.extent(false);
        let px = |v: f64| (v * scale).round() as i32;
        let bar = Rect::new(client.x + px(e.0), client.y + px(e.1), px(e.2 - e.0).max(1), px(e.3 - e.1).max(1));
        if !moved {
            let to = self.target();
            if let (Some((ins, _)), true) = (self.client_rect(), to != client) {
                self.glide_to(to, ins);
            }
            return;
        }
        let Some(work) = core::pick_work_area(&bar, &works).or_else(win::primary_work_area) else { return };
        let a = core::drop_anchor(client, &self.shape, scale, work);
        log::info!("bar dropped at {},{} → rests at {},{}", bar.x, bar.y, a.0, a.1);
        self.works = works;
        // the scale may have changed on the way: the size too
        let shape = self.shape.clone();
        self.rest_at(a);
        self.apply_shape(shape);
    }

    /// The engine brings the bar back itself after a dodge, unless a card moved it meanwhile.
    fn go_home(&mut self) {
        if self.cap_running || self.aside.is_none() || self.mover.dragging() {
            return;
        }
        self.aside = None;
        if let Some((ins, client)) = self.client_rect() {
            let to = self.target();
            if to != client {
                self.glide_to(to, ins);
            }
        }
    }

    /// "Sağ üste geç": a named place on the monitor the bar is on.
    fn dock(&mut self, place: &str) {
        let Some(a) = core::dock_anchor(place, win::scale_of(&self.window), self.work()) else {
            log::warn!("dock: unknown place {place:?}");
            return;
        };
        log::info!("bar docked: {place}");
        if !self.visible {
            self.reveal(false);
        }
        self.rest_at(a);
    }

    // ───────────── capture exclusion ─────────────

    /// WDA_EXCLUDEFROMCAPTURE only while the agent works (default), so the user can screenshot
    /// phase when idle; "always" / "never" via `ui.hide_from_capture`.
    fn apply_capture(&mut self) {
        let want = core::capture_excluded(&self.cap_policy, self.cap_running) && !phase_win_qa();
        if self.cap_applied == Some(want) {
            return;
        }
        let ok = if want { win::exclude_from_capture(self.hwnd) } else { win::include_in_capture(self.hwnd) };
        if ok {
            log::info!(
                "bar {} screen capture (policy {}, running {})",
                if want { "hidden from" } else { "visible to" },
                self.cap_policy,
                self.cap_running
            );
        } else {
            log::warn!("SetWindowDisplayAffinity failed (Windows < 10 2004?)");
        }
        self.cap_applied = Some(want);
    }

    // ───────────── persistence ─────────────

    fn schedule_save(&mut self) {
        self.save_at = Some(Instant::now() + Duration::from_millis(600));
    }

    fn save_now(&mut self) {
        self.save_at = None;
        if self.error {
            return;
        }
        let Some((_, client)) = self.client_rect() else { return };
        if self.window.is_minimized() || client.w <= 0 || !self.visible {
            return;
        }
        let prefs = ShellPrefs {
            x: Some(self.anchor.0),
            y: Some(self.anchor.1),
            scale: Some(win::scale_of(&self.window)),
            version: core::PREFS_VERSION,
        };
        if let Err(e) = core::save_prefs(&self.prefs_path, &prefs) {
            log::warn!("could not save {}: {e}", self.prefs_path.display());
        }
    }

    /// Tray → "Reset position": back to the bottom-centre of the primary work area.
    fn reset_position(&mut self) {
        let works = win::all_work_areas();
        let primary = win::primary_work_area().or_else(|| works.first().copied()).unwrap_or(Rect::new(0, 0, 1280, 720));
        let margin = (BOTTOM_MARGIN * win::scale_of(&self.window)).round() as i32;
        self.works = works;
        self.reveal(true);
        self.rest_at(core::default_anchor(primary, margin));
    }

    /// The window moved and it was not this shell: the engine slid the bar aside for a click, or
    /// Windows rearranged the windows after a monitor change.
    fn on_moved(&mut self) {
        let Some((_, client)) = self.client_rect() else { return };
        if win::outer_pos(self.hwnd).is_some_and(|p| self.mover.is_own(p)) {
            return;
        }
        // (some systems tell of a move whenever anything about the window changes)
        let placed = self.target();
        if (client.x, client.y) != (placed.x, placed.y) {
            match win::outer_pos(self.hwnd).map(|p| win::who_moved(self.hwnd, p)) {
                // it has just come up and the window manager put it where it likes: it goes back
                Some(win::Mover::WindowManager) => return,
                // pulled with the window manager's own means (Alt and the mouse)
                Some(win::Mover::User) => return self.on_dropped(true),
                _ => {}
            }
        }
        let works = win::all_work_areas();
        if works != self.works {
            log::info!("screen layout changed: placing the bar again");
            self.works = works;
            self.aside = None;
            let shape = self.shape.clone();
            self.apply_shape(shape);
            self.send_dock();
            return;
        }
        self.aside = None;
        let home = self.target();
        let d = (client.x - home.x, client.y - home.y);
        self.aside = (d != (0, 0)).then_some(d);
    }

    // ───────────── visibility ─────────────

    fn dispatch(&self, event: &str, detail: Value) {
        let _ = self.webview.evaluate_script(&format!(
            "try{{window.dispatchEvent(new CustomEvent('{event}',{{detail:{detail}}}))}}catch(e){{}}"
        ));
    }

    /// Show the window. `activate` = take focus (user asked for it); `false` when the agent starts
    /// working in another app — stealing focus there would break its actions.
    fn reveal(&mut self, activate: bool) {
        let was = self.visible;
        win::show_window(&self.window, activate);
        self.visible = true;
        if activate {
            self.window.set_focus();
            let _ = self.webview.focus();
        }
        if !was {
            self.dispatch("phase:shown", json!({"activated": activate}));
        }
    }

    fn hide(&mut self) {
        self.hide_pending = false;
        self.save_now();
        win::hide_window(&self.window);
        self.visible = false;
    }

    /// Hotkey / tray hide: let the page play its exit animation (`__phaseExit('hide')`, which
    /// answers with the `hide` IPC); hide anyway after 400 ms.
    fn request_hide(&mut self) {
        if !self.ready || self.error {
            self.hide();
            return;
        }
        if self.hide_pending {
            return;
        }
        self.hide_pending = true;
        let _ = self.webview.evaluate_script(
            "try{if(window.__phaseExit){window.__phaseExit('hide')}else{window.ipc.postMessage('hide')}}catch(e){window.ipc.postMessage('hide')}",
        );
        send_after(&self.proxy, Duration::from_millis(400), UserEvent::HideFallback);
    }

    fn summon(&mut self) {
        self.hide_pending = false;
        self.reveal(true);
        self.dispatch("phase:summon", json!({}));
    }

    fn toggle(&mut self) {
        let shown = self.visible && win::is_visible(self.hwnd) && !self.window.is_minimized();
        if shown && win::is_foreground(self.hwnd) {
            self.request_hide();
        } else {
            self.summon();
        }
    }

    /// Hold to talk: the bar shows without taking the focus (the agent then works on the app the
    /// user was in); the page records while held.
    fn talk(&mut self, down: bool) {
        if down == self.ptt_down {
            return;
        }
        self.ptt_down = down;
        if down {
            self.hide_pending = false;
            if !self.visible {
                self.reveal(false);
            }
        }
        self.dispatch("phase:ptt", json!({"down": down}));
    }

    // ───────────── commands ─────────────

    fn engine_ui(&self, msg: Value) {
        if let Some(e) = self.engine.clone() {
            self.rt.spawn(async move {
                let _ = e.handle_ui(msg).await;
            });
        }
    }

    fn on_command(&mut self, cmd: Command, control_flow: &mut ControlFlow) {
        match cmd {
            Command::SetMode(m) => self.apply_shape(m.shape()),
            Command::SetShape(sh) => self.apply_shape(sh),
            Command::SetSize { w, h } => self.apply_shape(Shape::full(w, h, 14.0)),
            Command::StartDrag => self.start_drag(),
            Command::Dock(place) => self.dock(&place),
            // the bar is not minimizable (a minimized popup has no taskbar button to come back from)
            Command::Minimize => self.request_hide(),
            Command::Hide => self.hide(),
            Command::Show => {
                self.hide_pending = false;
                self.reveal(false);
            }
            Command::Quit => self.quit(control_flow),
            Command::RestartEngine => {
                let _ = self.webview.load_url(&self.page_url);
            }
            Command::OpenExternal(url) => {
                if !win::shell_open(&url) {
                    log::warn!("could not open {url}");
                }
            }
            Command::OpenLogs => {
                let dir = crate::paths::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                win::shell_open_path(&dir);
            }
            Command::Ready => {
                let first = !self.ready;
                self.ready = true;
                if first {
                    log::info!("page ready");
                }
                self.send_dock();
                if !self.background && !self.visible {
                    self.reveal(!self.startup);
                }
            }
            Command::Hello => {
                let js = format!(
                    "window.__phaseShell&&window.__phaseShell({})",
                    json!({"version": VERSION, "host": "wry", "backdrop": self.backdrop, "mode": self.shape.mode_name(),
                           "shape": {"w": self.shape.w, "h": self.shape.h}, "setShape": true,
                           "osBuild": self.os_build, "visible": self.visible, "background": self.background,
                           "captureHidden": self.cap_applied.unwrap_or(false)})
                );
                let _ = self.webview.evaluate_script(&js);
            }
        }
    }

    fn quit(&mut self, control_flow: &mut ControlFlow) {
        log::info!("quit");
        self.save_now();
        if let Some(e) = &self.engine {
            e.shutdown();
        }
        crate::stt::get().close();
        crate::tts::get().close();
        crate::voice::get().stop_server();
        crate::state::remove_if_ours(std::process::id());
        *control_flow = ControlFlow::Exit;
    }

    fn on_menu(&mut self, ev: MenuEvent, control_flow: &mut ControlFlow) {
        let id = ev.id();
        if id == &self.menu.toggle {
            self.toggle();
        } else if id == &self.menu.shot {
            self.engine_ui(json!({"type": "shot", "of": "screen"}));
        } else if id == &self.menu.reset {
            self.reset_position();
        } else if id == &self.menu.connect {
            self.summon();
            self.engine_ui(json!({"type": "connect_client", "client": "antigravity"}));
        } else if id == &self.menu.logs {
            self.on_command(Command::OpenLogs, control_flow);
        } else if id == &self.menu.quit {
            self.quit(control_flow);
        }
    }
}

/// `app.startup` → the Run key: now, and whenever the switch in the settings moves (v1.8).
fn keep_startup(engine: &Arc<Engine>, rt: &Arc<tokio::runtime::Runtime>) {
    let of = |e: &Engine| e.setting("app.startup").as_bool().unwrap_or(false);
    let mut rx = engine.subscribe();
    let e = engine.clone();
    rt.spawn(async move {
        let mut last = of(&e);
        let mut asked = false;
        loop {
            let (want, a) = (last, asked);
            if tokio::task::spawn_blocking(move || crate::autostart::apply(want, a)).await.ok().flatten() == Some(false) {
                last = false;
                e.handle_ui(json!({"type": "settings", "values": {"app.startup": false}})).await;
            }
            loop {
                match rx.recv().await {
                    Ok(ev) if ev["type"] == "hello" && of(&e) != last => break,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return,
                }
            }
            last = of(&e);
            asked = true;
        }
    });
}

/// Engine + server inside the runtime. Returns the engine and the page URL parts.
fn start_engine(rt: &tokio::runtime::Runtime, fake: bool, startup: bool) -> anyhow::Result<(Arc<Engine>, crate::server::Server)> {
    rt.block_on(async {
        let t0 = Instant::now();
        let p = crate::platform::make(fake, true, !fake)?;
        let exe = crate::paths::exe_path();
        let engine = Engine::new(EngineOptions {
            backend: p.backend,
            overlay: p.overlay,
            watch: p.watch,
            exe_path: exe,
            data_dir: crate::paths::data_dir(),
            ui_attached: true,
        })?;
        if startup {
            // signed in a moment ago: the network may not be there yet
            engine.wait_for_network();
        }
        let srv = crate::server::start(engine.clone(), 0, None).await?;
        crate::state::write(
            &EngineInfo {
                port: srv.port,
                mcp_port: srv.mcp_port,
                pid: std::process::id(),
                version: VERSION.into(),
                headless: false,
                qa: phase_win_qa(),
            },
            &srv.mcp_token,
        )?;
        log::info!("engine + server ready in {} ms", t0.elapsed().as_millis());
        Ok((engine, srv))
    })
}

pub fn main(fake: bool, background: bool, startup: bool) -> i32 {
    crate::logging::init("phase", false);
    crate::logging::install_panic_hook(true);
    let os_build = win::os_build();
    log::info!(
        "phase {VERSION} starting (pid {}, system build {os_build}, background {background}, startup {startup}, fake {fake})",
        std::process::id()
    );
    crate::platform::init_process();

    let _instance = match instance::acquire_single_instance() {
        Some(m) => m,
        None => {
            if !background {
                log::info!("another instance is running; summoning it");
                instance::summon_existing_instance();
            }
            return 0;
        }
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("phase-rt")
        .build()
    {
        Ok(r) => Arc::new(r),
        Err(e) => {
            win::message_box("phase", &format!("phase could not start its runtime:\n{e}"));
            return 1;
        }
    };
    let started = start_engine(&rt, fake, startup);
    if let (Ok((e, _)), false) = (&started, fake) {
        keep_startup(e, &rt);
    }
    let result = run_gui(rt.clone(), started, os_build, background, startup);
    match result {
        Ok(()) => 0,
        Err(e) => {
            log::error!("window: {e}");
            if background {
                // MCP auto-started us: keep serving without a window (e.g. no WebView2).
                if crate::state::read().is_some_and(|(i, _)| i.pid == std::process::id()) {
                    log::warn!("running without a window; MCP keeps working");
                    rt.block_on(std::future::pending::<()>());
                }
                return 1;
            }
            win::message_box(
                "phase",
                &format!(
                    "phase penceresi açılamadı · phase could not open its window\n\n{e}\n\n{}\n\nGünlük / Log: {}",
                    win::WINDOW_HELP,
                    crate::logging::log_path("phase").display()
                ),
            );
            crate::state::remove_if_ours(std::process::id());
            1
        }
    }
}

fn run_gui(
    rt: Arc<tokio::runtime::Runtime>,
    started: anyhow::Result<(Arc<Engine>, crate::server::Server)>,
    os_build: u32,
    background: bool,
    startup: bool,
) -> Result<(), String> {
    // ── event loop (with the "summon" message from a second instance) ──
    #[cfg(windows)]
    let summon_msg = win::summon_message();
    let proxy_slot: Rc<RefCell<Option<EventLoopProxy<UserEvent>>>> = Rc::new(RefCell::new(None));
    let mut builder = EventLoopBuilder::<UserEvent>::with_user_event();
    #[cfg(windows)]
    {
        let hook_slot = proxy_slot.clone();
        builder.with_msg_hook(move |msg| {
            let m = unsafe { &*(msg as *const windows_sys::Win32::UI::WindowsAndMessaging::MSG) };
            if summon_msg != 0 && m.message == summon_msg {
                if let Some(p) = hook_slot.borrow().as_ref() {
                    let _ = p.send_event(UserEvent::Summon);
                }
                return true;
            }
            false
        });
    }
    #[allow(unused_mut)]
    let mut event_loop = builder.build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        // a bar and a menu bar icon, no Dock icon
        event_loop.set_activation_policy(ActivationPolicy::Accessory);
    }
    let proxy = event_loop.create_proxy();
    *proxy_slot.borrow_mut() = Some(proxy.clone());
    #[cfg(unix)]
    {
        let p = proxy.clone();
        instance::on_summon(move || {
            let _ = p.send_event(UserEvent::Summon);
        });
    }

    let (engine, srv, error) = match started {
        Ok((e, s)) => (Some(e), Some(s), None),
        Err(e) => {
            log::error!("engine start failed: {e:#}");
            (None, None, Some(format!("{e:#}")))
        }
    };
    // ── window ──
    let initial_shape = if error.is_some() { Shape::full(ERROR_SIZE.0, ERROR_SIZE.1, 14.0) } else { Mode::Compact.shape() };
    let initial = (initial_shape.w, initial_shape.h);
    let builder = WindowBuilder::new()
        .with_title("phase")
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top(true)
        .with_resizable(false)
        .with_maximizable(false)
        .with_minimizable(false)
        .with_visible(false)
        .with_inner_size(LogicalSize::new(initial.0, initial.1))
        .with_window_icon(win_icon(ICON_32));
    #[cfg(windows)]
    let builder = builder
        .with_window_classname(win::MAIN_CLASS)
        // no shadow frame on Windows: with a window region it turns into a classic title bar.
        // Wine needs it to create the window at all.
        .with_undecorated_shadow(win::is_wine())
        .with_skip_taskbar(true)
        // true per-pixel transparency without the blur-behind trick (which painted a "glass"
        // band into the region margins on Windows 10); WebView2 composes its own surface
        .with_no_redirection_bitmap(!win::is_wine())
        .with_taskbar_icon(win_icon(ICON_64));
    #[cfg(target_os = "linux")]
    let builder = {
        use tao::platform::unix::WindowBuilderExtUnix;
        // GTK never changes the size of a window that is not resizable, not even for its program
        builder.with_skip_taskbar(true).with_rgba_visual(true).with_app_paintable(true).with_resizable(true)
    };
    #[cfg(target_os = "macos")]
    let builder = {
        use tao::platform::macos::WindowBuilderExtMacOS;
        builder.with_has_shadow(false)
    };
    let window = builder.build(&event_loop).map_err(|e| format!("window: {e}"))?;
    let window = Rc::new(window);
    let hwnd = win::handle_of(&window);
    if hwnd == 0 {
        return Err("the window has no handle (phase needs X11, or XWayland in a Wayland session)".into());
    }
    if !win::is_wine() {
        win::make_floating_popup(hwnd);
    }
    win::style_window(hwnd);
    // v0.5: no OS backdrop — the window is transparent and the page paints everything
    let backdrop = choose_backdrop(os_build, None);

    // ── webview ──
    let port: Rc<Cell<Option<u16>>> = Rc::new(Cell::new(srv.as_ref().map(|s| s.port)));
    let data_dir = crate::paths::webview_dir();
    let _ = std::fs::create_dir_all(&data_dir);
    let mut web_context = WebContext::new(Some(data_dir));
    let devtools = cfg!(debug_assertions) || std::env::var_os("PHASE_DEVTOOLS").is_some();
    let page_url = match &srv {
        Some(s) => engine_url(s.port, &s.ui_token, backdrop, os_build),
        None => format!("phase://localhost/?backdrop={backdrop}"),
    };
    let error_html = error_page("Motor başlatılamadı · The engine did not start", error.as_deref().unwrap_or(""));
    let (ipc_port, ipc_proxy, nav_port) = (port.clone(), proxy.clone(), port.clone());
    let init_script = format!(
        "Object.defineProperty(window,'__PHASE_SHELL__',{{value:Object.freeze({{version:'{VERSION}',host:'wry',backdrop:'{backdrop}',osBuild:{os_build},background:{background},shape:true}})}});{APP_GUARDS}"
    );
    let web = WebViewBuilder::new_with_web_context(&mut web_context)
        .with_transparent(true)
        .with_initialization_script(init_script)
        .with_url(&page_url)
        .with_custom_protocol("phase".into(), move |_id, req| {
            let (status, body): (StatusCode, Cow<'static, [u8]>) = match req.uri().path() {
                "/" | "/index.html" => (StatusCode::OK, Cow::Owned(error_html.as_bytes().to_vec())),
                _ => (StatusCode::NOT_FOUND, Cow::Borrowed(b"not found")),
            };
            Response::builder()
                .status(status)
                .header(CONTENT_TYPE, "text/html; charset=utf-8")
                .header("Cache-Control", "no-store")
                .body(body)
                .unwrap_or_else(|_| Response::new(Cow::Borrowed(&b""[..])))
        })
        .with_ipc_handler(move |req| {
            let url = req.uri().to_string();
            if !ipc_allowed(&url, ipc_port.get()) {
                log::warn!("ipc from disallowed origin ignored: {url}");
                return;
            }
            match parse_command(req.body()) {
                Ok(cmd) => {
                    let _ = ipc_proxy.send_event(UserEvent::Command(cmd));
                }
                Err(e) => log::debug!("bad ipc message: {e}"),
            }
        })
        .with_navigation_handler(move |url| match navigation_decision(&url, nav_port.get()) {
            NavDecision::Allow => true,
            NavDecision::External => {
                win::shell_open(&url);
                false
            }
            NavDecision::Deny => {
                log::warn!("navigation blocked: {url}");
                false
            }
        })
        .with_new_window_req_handler(|url, _features| {
            if core::validate_external_url(&url).is_ok() {
                win::shell_open(&url);
            }
            NewWindowResponse::Deny
        })
        .with_permission_handler(|kind| match kind {
            PermissionKind::Microphone | PermissionKind::ClipboardRead | PermissionKind::Autoplay => PermissionResponse::Allow,
            _ => PermissionResponse::Deny,
        })
        .with_download_started_handler(|_, _| false)
        .with_hotkeys_zoom(false)
        .with_devtools(devtools)
        .with_background_throttling(BackgroundThrottlingPolicy::Disabled)
        .with_focused(true)
        .with_clipboard(true);
    #[cfg(windows)]
    let web = web.with_theme(wry::Theme::Light).with_browser_accelerator_keys(devtools).with_https_scheme(false);
    #[cfg(not(target_os = "linux"))]
    let webview = web.build(&*window).map_err(|e| format!("{WEB_ENGINE}: {e}"))?;
    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let place = window.default_vbox().ok_or("window: nowhere to put the page")?;
        web.build_gtk(place).map_err(|e| format!("{WEB_ENGINE}: {e}"))?
    };

    // ── tray + hotkey ──
    let toggle_item = MenuItem::new("Göster / Gizle  ·  Show / Hide", true, None);
    let shot_item = MenuItem::new("Ekran görüntüsü al  ·  Take a screenshot", true, None);
    let reset_item = MenuItem::new("Konumu sıfırla  ·  Reset position", true, None);
    let connect_item = MenuItem::new("Antigravity'ye bağla  ·  Connect Antigravity", true, None);
    let logs_item = MenuItem::new("Günlük klasörü  ·  Open logs", true, None);
    let quit_item = MenuItem::new("Çıkış  ·  Quit", true, None);
    let menu = Menu::new();
    let _ = menu.append(&toggle_item);
    let _ = menu.append(&shot_item);
    let _ = menu.append(&reset_item);
    let _ = menu.append(&connect_item);
    let _ = menu.append(&logs_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit_item);
    let menu_ids = MenuIds {
        toggle: toggle_item.id().clone(),
        shot: shot_item.id().clone(),
        reset: reset_item.id().clone(),
        connect: connect_item.id().clone(),
        logs: logs_item.id().clone(),
        quit: quit_item.id().clone(),
    };
    let tray = decode_png(ICON_32)
        .and_then(|(rgba, w, h)| tray_icon::Icon::from_rgba(rgba, w, h).ok())
        .and_then(|icon| {
            TrayIconBuilder::new()
                .with_icon(icon)
                .with_tooltip("phase")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()
                .map_err(|e| log::warn!("tray icon failed: {e}"))
                .ok()
        });
    {
        let p = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        }));
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let _ = p.send_event(UserEvent::Menu(e));
        })));
        let p = proxy.clone();
        GlobalHotKeyEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(UserEvent::Hotkey(e));
        }));
    }
    #[cfg(target_os = "linux")]
    let by_desktop = win::wayland();
    #[cfg(not(target_os = "linux"))]
    let by_desktop = false;
    #[cfg(target_os = "linux")]
    if by_desktop {
        // a Wayland desktop hands no keys to programs; it is asked for shortcuts instead
        use phase_linux::portal::{shortcuts, trigger, Shortcut};
        let want = vec![
            Shortcut { id: "show", text: "Show or hide phase", keys: trigger(core::HOTKEY_CHAIN[0]) },
            Shortcut { id: "talk", text: "Hold to talk to phase", keys: trigger(core::PTT_CHAIN[0]) },
            Shortcut { id: "stop", text: "Stop phase", keys: trigger("ctrl+alt+esc") },
        ];
        let p = proxy.clone();
        if let Err(e) = shortcuts(want, move |id, down| {
            let _ = p.send_event(UserEvent::Shortcut(id.to_string(), down));
        }) {
            log::warn!("shortcuts: {e:#}");
        }
    }
    let (hotkeys, hotkey_id, hotkey_spec, ptt_id, ptt_spec) = match GlobalHotKeyManager::new() {
        // (the names are for the page; which keys they really are is in the desktop's settings)
        _ if by_desktop => (None, None, core::HOTKEY_CHAIN[0], None, core::PTT_CHAIN[0]),
        Ok(m) => {
            let (id, spec) = match register_hotkey(&m, &core::HOTKEY_CHAIN) {
                Some((hk, spec)) => (Some(hk.id()), spec),
                None => (None, ""),
            };
            let (pid, pspec) = match register_hotkey(&m, &core::PTT_CHAIN) {
                Some((hk, spec)) => (Some(hk.id()), spec),
                None => (None, ""),
            };
            (Some(m), id, spec, pid, pspec)
        }
        Err(e) => {
            log::warn!("global hotkey manager failed: {e}");
            (None, None, "", None, "")
        }
    };
    log::info!(
        "hotkeys: show/hide {} · push-to-talk {}",
        if hotkey_spec.is_empty() { "none available" } else { hotkey_spec },
        if ptt_spec.is_empty() { "none available" } else { ptt_spec }
    );

    // ── engine ↔ window ──
    let mut cap_policy = String::from("working");
    let mut cap_running = false;
    if let Some(e) = &engine {
        let exe = crate::paths::exe_path();
        e.set_ui_window(hwnd);
        e.set_app_info(json!({
            "shell": true, "hidden_from_model": true, "hotkey": hotkey_spec, "ptt_hotkey": ptt_spec, "os_build": os_build,
            "backdrop": backdrop, "exe": exe, "mcp_command": format!("\"{}\" mcp", exe.display()),
            "background": background, "os": std::env::consts::OS,
        }));
        let h = e.hello();
        if let Some(p) = h.pointer("/settings/ui.hide_from_capture").and_then(Value::as_str) {
            cap_policy = p.to_string();
        }
        cap_running = h.get("running").and_then(Value::as_bool).unwrap_or(false);
        let mut rx = e.subscribe();
        let p = proxy.clone();
        rt.spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => {
                        let mut out: Vec<UserEvent> = Vec::new();
                        match ev.get("type").and_then(Value::as_str) {
                            Some("run_start") => {
                                out.push(UserEvent::CaptureState { running: Some(true), policy: None });
                                out.push(UserEvent::RunStarted);
                            }
                            Some("run_end") => out.push(UserEvent::CaptureState { running: Some(false), policy: None }),
                            // a screenshot for the user is taken without the bar (v1.5)
                            Some("shot_begin") => out.push(UserEvent::CaptureState { running: Some(true), policy: None }),
                            Some("shot_end") => out.push(UserEvent::CaptureState { running: ev.get("running").and_then(Value::as_bool), policy: None }),
                            Some("hello") => out.push(UserEvent::CaptureState {
                                running: ev.get("running").and_then(Value::as_bool),
                                policy: ev.pointer("/settings/ui.hide_from_capture").and_then(Value::as_str).map(str::to_string),
                            }),
                            Some("confirm_request") | Some("ask") => out.push(UserEvent::NeedsUser),
                            _ => {}
                        }
                        if out.into_iter().any(|ue| p.send_event(ue).is_err()) {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                }
            }
        });
    }

    let prefs_path = crate::paths::shell_prefs();
    let prefs = core::load_prefs(&prefs_path);
    let mut app = App {
        window: window.clone(),
        webview,
        hwnd,
        proxy: proxy.clone(),
        engine,
        rt: rt.clone(),
        page_url,
        shape: initial_shape,
        anchor: (0, 0),
        mover: mover::Mover::new(hwnd),
        aside: None,
        works: Vec::new(),
        prefs_path,
        save_at: None,
        backdrop,
        os_build,
        error: error.is_some(),
        visible: false,
        ready: false,
        hide_pending: false,
        background: background && error.is_none(),
        startup,
        cap_policy,
        cap_running,
        cap_turn: 0,
        cap_applied: None,
        menu: menu_ids,
        _tray: tray,
        _hotkeys: hotkeys,
        hotkey_id,
        ptt_id,
        ptt_down: false,
    };
    app.place_initially(&prefs);
    // set_ui_window excluded the bar from capture; now apply the policy (idle → visible to screenshots)
    app.apply_capture();
    if !app.background {
        send_after(&proxy, READY_FALLBACK, UserEvent::ShowFallback);
    }
    let _web_context = web_context;
    let _rt_keep = rt;

    event_loop.run(move |event, _target, control_flow| {
        let _keep = (&_web_context, &_rt_keep);
        match event {
            Event::NewEvents(StartCause::Init) => *control_flow = ControlFlow::Wait,
            Event::UserEvent(ev) => match ev {
                UserEvent::Command(cmd) => app.on_command(cmd, control_flow),
                UserEvent::ShowFallback => {
                    if !app.visible && !app.background {
                        log::warn!("page did not report ready in time; showing the window anyway");
                        app.reveal(!app.startup);
                    }
                }
                UserEvent::HideFallback => {
                    if app.hide_pending && app.visible {
                        app.hide();
                    }
                }
                UserEvent::RunStarted => {
                    if !app.visible {
                        app.reveal(false);
                    }
                }
                UserEvent::NeedsUser => {
                    // the engine waits for an answer: make sure the bar is on screen (the page
                    // expands itself and calls set_mode('expanded'))
                    app.hide_pending = false;
                    if !app.visible {
                        app.reveal(false);
                    }
                    if app.window.is_minimized() {
                        win::show_window(&app.window, false);
                    }
                }
                UserEvent::Summon => {
                    app.background = false;
                    app.summon();
                }
                UserEvent::Dropped(moved) => app.on_dropped(moved),
                UserEvent::Home => app.go_home(),
                UserEvent::CaptureState { running, policy } => {
                    let policy_changed = policy.as_ref().is_some_and(|p| *p != app.cap_policy);
                    if let Some(r) = running {
                        if r != app.cap_running {
                            app.cap_turn = app.cap_turn.wrapping_add(1);
                        }
                        app.cap_running = r;
                        if !r {
                            send_after(&app.proxy, Duration::from_millis(3500), UserEvent::Home);
                        }
                    }
                    if let Some(p) = policy {
                        app.cap_policy = p;
                    }
                    // v1.6: the compositor redraws the bar at every change of this; between two
                    // instructions a few seconds apart it stays as it is
                    if !app.cap_running && app.cap_applied == Some(true) && !policy_changed {
                        send_after(&app.proxy, Duration::from_secs(6), UserEvent::CaptureShow(app.cap_turn));
                    } else {
                        app.apply_capture();
                    }
                }
                UserEvent::CaptureShow(turn) => {
                    if turn == app.cap_turn {
                        app.apply_capture();
                    }
                }
                UserEvent::Tray(ev) => match ev {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => app.toggle(),
                    TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => app.summon(),
                    _ => {}
                },
                UserEvent::Menu(ev) => app.on_menu(ev, control_flow),
                UserEvent::Hotkey(ev) => {
                    if Some(ev.id) == app.hotkey_id && ev.state == HotKeyState::Pressed {
                        app.toggle();
                    } else if Some(ev.id) == app.ptt_id {
                        app.talk(ev.state == HotKeyState::Pressed);
                    }
                }
                #[cfg(target_os = "linux")]
                UserEvent::Shortcut(id, down) => match (id.as_str(), down) {
                    ("show", true) => app.toggle(),
                    ("talk", d) => app.talk(d),
                    ("stop", true) => {
                        if let Some(e) = &app.engine {
                            e.stop("shortcut");
                        }
                    }
                    _ => {}
                },
            },
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => app.quit(control_flow),
                WindowEvent::Moved(_) => app.on_moved(),
                WindowEvent::Resized(_) => app.update_region(),
                WindowEvent::Focused(false) => {
                    if app.save_at.is_some() {
                        app.save_now();
                    }
                }
                WindowEvent::ScaleFactorChanged { scale_factor, new_inner_size } => {
                    // keep the shape's logical size on the new monitor; Resized re-applies the region
                    let (w, h) = app.shape.physical_size(scale_factor);
                    *new_inner_size = PhysicalSize::new(w.max(1) as u32, h.max(1) as u32);
                }
                _ => {}
            },
            Event::MainEventsCleared => {
                if let Some(at) = app.save_at {
                    if Instant::now() >= at {
                        app.save_now();
                    } else if *control_flow != ControlFlow::Exit {
                        *control_flow = ControlFlow::WaitUntil(at);
                    }
                }
                if app.save_at.is_none() && matches!(*control_flow, ControlFlow::WaitUntil(_)) {
                    *control_flow = ControlFlow::Wait;
                }
            }
            Event::LoopDestroyed => {
                if let Some(e) = &app.engine {
                    e.shutdown();
                }
                crate::state::remove_if_ours(std::process::id());
            }
            _ => {}
        }
    })
}
