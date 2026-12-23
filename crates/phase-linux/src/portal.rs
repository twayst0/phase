//! Seeing and acting in a Wayland session. There a program may neither look at the screen nor move
//! the pointer by itself; it asks the desktop (xdg-desktop-portal), and the desktop asks the user,
//! once: phase keeps the token it gets and shows it the next time.
//!
//! The picture comes as a PipeWire stream that GStreamer reads; only the newest frame is kept.
//! Input goes back over the same session.

use crate::way::{end_of, Op, Seat};
use anyhow::{bail, Context, Result};
use ashpd::desktop::remote_desktop::{Axis, DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::PersistMode;
use gstreamer::prelude::*;
use parking_lot::Mutex;
use phase_types::Frame;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

/// The user reads the question and answers it.
const ASK_FOR: Duration = Duration::from_secs(120);

struct Msg {
    ops: Vec<(Op, u64)>,
    done: SyncSender<Result<(), String>>,
}

#[derive(Default)]
struct Picture {
    frame: Option<Frame>,
}

enum State {
    Asking,
    On,
    Off(String),
}

pub struct Portal {
    tx: UnboundedSender<Msg>,
    pic: Arc<Mutex<Picture>>,
    state: Arc<Mutex<State>>,
    at: Mutex<(i32, i32)>,
}

fn token_file() -> PathBuf {
    let base = match std::env::var_os("PHASE_HOME") {
        Some(h) => PathBuf::from(h).join("local"),
        None => std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| crate::apps::home().join(".local/state")).join("phase"),
    };
    base.join("portal-token")
}

fn keep_token(t: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let p = token_file();
    let _ = p.parent().map(std::fs::create_dir_all);
    let f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p);
    if let Err(e) = f.and_then(|mut f| std::io::Write::write_all(&mut f, t.as_bytes())) {
        log::warn!("the permission could not be kept ({e}); the desktop will ask again");
    }
}

impl Portal {
    /// Asks the desktop for the session and returns at once.
    pub fn start() -> Portal {
        let (tx, rx) = unbounded_channel::<Msg>();
        let p = Portal { tx, pic: Default::default(), state: Arc::new(Mutex::new(State::Asking)), at: Mutex::new((0, 0)) };
        let (pic, state) = (p.pic.clone(), p.state.clone());
        let started = std::thread::Builder::new().name("phase-portal".into()).spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(e) => {
                    *state.lock() = State::Off(e.to_string());
                    return;
                }
            };
            if let Err(e) = rt.block_on(session(rx, pic, state.clone())) {
                log::warn!("wayland: {e:#}");
                *state.lock() = State::Off(format!("{e:#}"));
            }
        });
        if let Err(e) = started {
            *p.state.lock() = State::Off(e.to_string());
        }
        p
    }

    fn ready(&self, wait: Duration) -> Result<()> {
        let t0 = Instant::now();
        loop {
            match &*self.state.lock() {
                State::On => return Ok(()),
                State::Off(e) => bail!("{e}"),
                State::Asking if t0.elapsed() > wait => bail!("the desktop's question whether phase may use this screen has not been answered yet"),
                State::Asking => {}
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

async fn session(mut rx: tokio::sync::mpsc::UnboundedReceiver<Msg>, pic: Arc<Mutex<Picture>>, state: Arc<Mutex<State>>) -> Result<()> {
    let rd = RemoteDesktop::new().await.context("this desktop has no portal for remote control (xdg-desktop-portal)")?;
    let sc = Screencast::new().await.context("this desktop has no portal for the screen")?;
    let s = rd.create_session(Default::default()).await?;
    let token = std::fs::read_to_string(token_file()).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    rd.select_devices(
        &s,
        SelectDevicesOptions::default()
            .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
            .set_persist_mode(PersistMode::ExplicitlyRevoked)
            .set_restore_token(token.as_deref()),
    )
    .await?
    .response()?;
    let modes = sc.available_cursor_modes().await.unwrap_or(CursorMode::HIDDEN);
    let cursor = if modes.contains(CursorMode::HIDDEN) { CursorMode::HIDDEN } else { CursorMode::EMBEDDED };
    sc.select_sources(&s, SelectSourcesOptions::default().set_cursor_mode(cursor).set_sources(SourceType::MONITOR.into_iter().collect::<SourceType>()).set_multiple(false)).await?.response()?;
    let got = tokio::time::timeout(ASK_FOR, rd.start(&s, None, Default::default())).await.context("nobody answered the desktop's question")??;
    let got = got.response().context("the desktop did not allow phase to see the screen and use the mouse and keyboard")?;
    if let Some(t) = got.restore_token() {
        keep_token(t);
    }
    if !got.devices().contains(DeviceType::KEYBOARD | DeviceType::POINTER) {
        log::warn!("wayland: the desktop allowed only part of the input ({:?})", got.devices());
    }
    let stream = got.streams().first().context("no screen was chosen in the desktop's question")?;
    let node = stream.pipe_wire_node_id();
    let logical = stream.size();
    let fd = sc.open_pipe_wire_remote(&s, Default::default()).await?;
    let _pipe = Pipe::start(fd, node, pic.clone())?;
    *state.lock() = State::On;
    log::info!("wayland: the screen is shared with phase (node {node}, {logical:?})");

    while let Some(m) = rx.recv().await {
        // the stream counts in the desktop's points, phase in the picture's pixels
        let k = match (logical, pic.lock().frame.as_ref().map(|f| (f.width, f.height))) {
            (Some((w, h)), Some((fw, fh))) if fw > 0 && fh > 0 => (w as f64 / fw as f64, h as f64 / fh as f64),
            _ => (1.0, 1.0),
        };
        let mut r = Ok(());
        for (op, pause) in m.ops {
            let up = |d: bool| if d { KeyState::Pressed } else { KeyState::Released };
            let one = match op {
                Op::Motion(x, y) => rd.notify_pointer_motion_absolute(&s, node, x * k.0, y * k.1, Default::default()).await,
                Op::Button(b, d) => rd.notify_pointer_button(&s, b, up(d), Default::default()).await,
                Op::Wheel(dx, dy) => {
                    let mut r = Ok(());
                    if dy != 0 {
                        r = rd.notify_pointer_axis_discrete(&s, Axis::Vertical, dy, Default::default()).await;
                    }
                    if dx != 0 {
                        r = r.and(rd.notify_pointer_axis_discrete(&s, Axis::Horizontal, dx, Default::default()).await);
                    }
                    r
                }
                Op::Key(sym, d) => rd.notify_keyboard_keysym(&s, sym as i32, up(d), Default::default()).await,
            };
            if let Err(e) = one {
                r = Err(format!("the desktop refused the input: {e}"));
                break;
            }
            if pause > 0 {
                tokio::time::sleep(Duration::from_millis(pause)).await;
            }
        }
        let _ = m.done.send(r);
    }
    Ok(())
}

/// The stream, for as long as this lives.
struct Pipe {
    p: gstreamer::Pipeline,
    _fd: OwnedFd,
}

impl Pipe {
    fn start(fd: OwnedFd, node: u32, pic: Arc<Mutex<Picture>>) -> Result<Pipe> {
        gstreamer::init().context("GStreamer")?;
        if gstreamer::ElementFactory::find("pipewiresrc").is_none() {
            bail!("GStreamer cannot read PipeWire streams (package gstreamer1.0-pipewire)");
        }
        let line = format!(
            "pipewiresrc fd={} path={node} always-copy=true keepalive-time=1000 ! videoconvert ! video/x-raw,format=BGRx ! appsink name=out max-buffers=1 drop=true sync=false",
            fd.as_raw_fd()
        );
        let p = gstreamer::parse::launch(&line)?.downcast::<gstreamer::Pipeline>().map_err(|_| anyhow::anyhow!("no pipeline"))?;
        let sink = p.by_name("out").and_then(|e| e.downcast::<gstreamer_app::AppSink>().ok()).context("no sink")?;
        sink.set_callbacks(
            gstreamer_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let sample = s.pull_sample().map_err(|_| gstreamer::FlowError::Eos)?;
                    if let Some(f) = frame_of(&sample) {
                        pic.lock().frame = Some(f);
                    }
                    Ok(gstreamer::FlowSuccess::Ok)
                })
                .build(),
        );
        p.set_state(gstreamer::State::Playing).context("the screen's stream did not start")?;
        Ok(Pipe { p, _fd: fd })
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.p.set_state(gstreamer::State::Null);
    }
}

fn frame_of(s: &gstreamer::Sample) -> Option<Frame> {
    let t0 = Instant::now();
    let caps = s.caps()?;
    let c = caps.structure(0)?;
    let (w, h) = (c.get::<i32>("width").ok()?, c.get::<i32>("height").ok()?);
    let map = s.buffer()?.map_readable().ok()?;
    let px = unpad(map.as_slice(), w as usize, h as usize)?;
    Some(Frame { at: (0, 0), width: w as u32, height: h as u32, bgra: Arc::new(px), capture_ms: t0.elapsed().as_millis() as u32 })
}

/// Rows may be longer than the picture is wide.
pub fn unpad(d: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 {
        return None;
    }
    let (row, stride) = (w * 4, d.len() / h);
    if stride < row {
        return None;
    }
    if stride == row {
        return Some(d[..row * h].to_vec());
    }
    Some(d.chunks(stride).take(h).flat_map(|r| &r[..row]).copied().collect())
}

impl Seat for Portal {
    fn kind(&self) -> &'static str {
        "portal"
    }

    fn problem(&self) -> Option<String> {
        match &*self.state.lock() {
            State::On => None,
            State::Asking => Some("the desktop is asking whether phase may see the screen and use the mouse and keyboard; please allow it".into()),
            State::Off(e) => Some(e.clone()),
        }
    }

    /// The stream only sends a picture when something has changed: the last one is the newest.
    fn frame(&self) -> Result<Frame> {
        self.ready(Duration::from_secs(60))?;
        let t0 = Instant::now();
        loop {
            if let Some(f) = self.pic.lock().frame.clone() {
                return Ok(f);
            }
            if t0.elapsed() > Duration::from_secs(5) {
                bail!("the desktop shares the screen, but no picture arrives");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.pic.lock().frame.as_ref().map(|f| (f.width, f.height))
    }

    fn at(&self) -> (i32, i32) {
        *self.at.lock()
    }

    fn send(&self, ops: Vec<(Op, u64)>) -> Result<()> {
        self.ready(Duration::from_secs(60))?;
        if let Some(p) = end_of(&ops) {
            *self.at.lock() = p;
        }
        let (done, rx) = sync_channel(1);
        let _ = self.tx.send(Msg { ops, done });
        match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => bail!("{e}"),
            Err(_) => bail!("the desktop does not take input any more"),
        }
    }
}

// ── shortcuts that work everywhere ───────────────────────────────────────────────────────────

/// A shortcut the desktop is asked for: what phase calls it, what the user reads, the wish.
pub struct Shortcut {
    pub id: &'static str,
    pub text: &'static str,
    /// "CTRL+SHIFT+space"
    pub keys: String,
}

/// "ctrl+shift+space" as the portal writes it.
pub fn trigger(spec: &str) -> String {
    let mut parts: Vec<String> = spec.split('+').map(|p| p.trim().to_lowercase()).collect();
    let key = parts.pop().unwrap_or_default();
    let mods = parts.iter().map(|m| match m.as_str() {
        "win" | "super" | "cmd" => "LOGO".to_string(),
        m => m.to_uppercase(),
    });
    mods.chain([match key.as_str() {
        "esc" | "escape" => "Escape".into(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].chars().all(|c| c.is_ascii_digit()) => k.to_uppercase(),
        k => k.to_string(),
    }])
    .collect::<Vec<_>>()
    .join("+")
}

/// Ask the desktop for shortcuts; `cb(id, down)` for as long as phase runs. Which keys they really
/// are is the user's choice in the desktop's settings.
pub fn shortcuts(list: Vec<Shortcut>, cb: impl Fn(&str, bool) + Send + 'static) -> Result<()> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    use futures_util::StreamExt;
    std::thread::Builder::new().name("phase-shortcuts".into()).spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        let r: Result<()> = rt.block_on(async {
            let g = GlobalShortcuts::new().await.context("this desktop has no portal for shortcuts")?;
            let s = g.create_session(Default::default()).await?;
            let (mut on, mut off) = (g.receive_activated().await?, g.receive_deactivated().await?);
            let want: Vec<NewShortcut> = list.iter().map(|x| NewShortcut::new(x.id, x.text).preferred_trigger(Some(x.keys.as_str()))).collect();
            let bound = g.bind_shortcuts(&s, &want, None, Default::default()).await?.response()?;
            for b in bound.shortcuts() {
                log::info!("shortcut {}: {}", b.id(), b.trigger_description());
            }
            loop {
                tokio::select! {
                    Some(a) = on.next() => cb(a.shortcut_id(), true),
                    Some(d) = off.next() => cb(d.shortcut_id(), false),
                    else => return Ok(()),
                }
            }
        });
        if let Err(e) = r {
            log::warn!("shortcuts: {e:#}");
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_triggers() {
        let d: Vec<u8> = (0..2 * 24).map(|i| i as u8).collect();
        assert_eq!(unpad(&d, 6, 2).unwrap(), d);
        let cut = unpad(&d, 5, 2).unwrap();
        assert_eq!((cut.len(), cut[20]), (40, 24), "the second row begins where it begins");
        assert!(unpad(&d, 7, 2).is_none() && unpad(&d, 0, 2).is_none());
        assert_eq!(trigger("ctrl+shift+space"), "CTRL+SHIFT+space");
        assert_eq!(trigger("super+f9"), "LOGO+F9");
        assert_eq!(trigger("ctrl+alt+esc"), "CTRL+ALT+Escape");
    }
}
