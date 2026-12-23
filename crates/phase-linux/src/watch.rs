//! Esc stops the agent, human input while it acts = takeover: raw input events of the X server.
//! They come from real devices; phase's own come from the server's "XTEST" devices and are ignored.
//!
//! Under Wayland the X server only sees input over X11 windows. There the kernel's input devices
//! are read instead, if this user may (group `input`); see [`HookWatch::start`].

use crate::{keysym, x};
use parking_lot::Mutex;
use phase_types::{HumanSignal, InputWatch};
use std::collections::HashSet;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::Event;

const MOVE_THRESHOLD_PX: f64 = 7.0;
const ANCHOR_RESET: Duration = Duration::from_millis(400);
const TAKEOVER_DEBOUNCE: Duration = Duration::from_millis(400);

type Callback = Arc<dyn Fn(HumanSignal) + Send + Sync>;

#[derive(Default)]
struct Shared {
    active: AtomicBool,
    keys: AtomicU64,
    /// a new number ends the threads of an earlier start
    gen: AtomicU64,
}

pub struct HookWatch {
    s: Arc<Shared>,
    started: Mutex<bool>,
}

impl HookWatch {
    pub fn new() -> Arc<HookWatch> {
        Arc::new(HookWatch { s: Arc::new(Shared::default()), started: Mutex::new(false) })
    }
}

/// What one person at the machine did, from whichever source, turned into signals.
struct Person {
    s: Arc<Shared>,
    cb: Callback,
    moved: f64,
    since: Instant,
    last: Option<Instant>,
}

impl Person {
    fn new(s: Arc<Shared>, cb: Callback) -> Person {
        Person { s, cb, moved: 0.0, since: Instant::now(), last: None }
    }

    fn takeover(&mut self) {
        // ghost mode: the user's own mouse and keys are not taking over, only Esc stops the agent
        if !self.s.active.load(Ordering::Relaxed) || crate::input::ghost() {
            return;
        }
        if self.last.is_some_and(|t| t.elapsed() < TAKEOVER_DEBOUNCE) {
            return;
        }
        self.last = Some(Instant::now());
        (self.cb)(HumanSignal::Takeover);
    }

    /// `types`: the key puts something on the screen (not Shift, Ctrl, Esc …).
    fn key(&mut self, escape: bool, types: bool) {
        if types {
            self.s.keys.fetch_add(1, Ordering::Relaxed);
        }
        if escape {
            (self.cb)(HumanSignal::Escape);
        } else {
            self.takeover();
        }
    }

    fn motion(&mut self, d: f64) {
        if self.since.elapsed() > ANCHOR_RESET {
            self.moved = 0.0;
            self.since = Instant::now();
        }
        self.moved += d;
        if self.moved >= MOVE_THRESHOLD_PX {
            self.moved = 0.0;
            self.takeover();
        }
    }
}

fn fixed(v: &[x11rb::protocol::xinput::Fp3232]) -> f64 {
    v.iter().map(|f| (f.integral as f64 + f.frac as f64 / 4_294_967_296.0).abs()).sum()
}

fn types(sym: u32) -> bool {
    !matches!(sym, 0 | keysym::ESCAPE | 0xFFBE..=0xFFD5 | 0xFFE1..=0xFFEE | 0xFE01..=0xFE13 | 0x1008_0000..=0x1008_FFFF)
}

/// Raw events of the X server until `gen` moves on.
fn x_thread(x: x::X, own: HashSet<u16>, syms: Vec<u32>, first: u8, per: usize, mut p: Person, gen: u64) {
    while p.s.gen.load(Ordering::SeqCst) == gen {
        let ev = match x.conn.poll_for_event() {
            Ok(Some(e)) => e,
            Ok(None) => {
                std::thread::sleep(Duration::from_millis(6));
                continue;
            }
            Err(e) => {
                log::warn!("input watch: {e}");
                return;
            }
        };
        match ev {
            Event::XinputRawKeyPress(k) if !own.contains(&k.sourceid) => {
                // the auto-repeat of a key that is held says nothing new
                if u32::from(k.flags) & 1 << 16 != 0 {
                    continue;
                }
                let sym = (k.detail as usize).checked_sub(first as usize).and_then(|i| syms.get(i * per)).copied().unwrap_or(0);
                p.key(sym == keysym::ESCAPE, types(sym));
            }
            Event::XinputRawButtonPress(b) if !own.contains(&b.sourceid) => p.takeover(),
            Event::XinputRawMotion(m) if !own.contains(&m.sourceid) => p.motion(fixed(&m.axisvalues_raw)),
            _ => {}
        }
    }
}

fn start_x(s: &Arc<Shared>, cb: Callback, gen: u64) -> anyhow::Result<()> {
    let x = x::connect()?;
    x.conn.xinput_xi_query_version(2, 2)?.reply()?;
    let devices = x.conn.xinput_xi_query_device(Device::ALL)?.reply()?.infos;
    let own: HashSet<u16> = devices.iter().filter(|d| String::from_utf8_lossy(&d.name).contains("XTEST")).map(|d| d.deviceid).collect();
    let mask = XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_MOTION;
    x.conn.xinput_xi_select_events(x.root, &[EventMask { deviceid: Device::ALL_MASTER.into(), mask: vec![mask] }])?.check()?;
    let set = x.conn.setup();
    let (lo, hi) = (set.min_keycode, set.max_keycode);
    let m = x.conn.get_keyboard_mapping(lo, hi - lo + 1)?.reply()?;
    let person = Person::new(s.clone(), cb);
    std::thread::Builder::new()
        .name("phase-input".into())
        .spawn(move || x_thread(x, own, m.keysyms, lo, m.keysyms_per_keycode.max(1) as usize, person, gen))?;
    Ok(())
}

// ── the kernel's input devices (Wayland) ─────────────────────────────────────────────────────

/// `struct input_event` on 64-bit: two 8-byte times, type, code, value.
const EVENT: usize = 24;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const KEY_ESC: u16 = 1;
/// from here on codes are buttons, not keys
const BTN: u16 = 0x100;

pub fn parse_event(b: &[u8]) -> (u16, u16, i32) {
    (u16::from_ne_bytes([b[16], b[17]]), u16::from_ne_bytes([b[18], b[19]]), i32::from_ne_bytes([b[20], b[21], b[22], b[23]]))
}

/// Keyboards and mice this user may read. Virtual devices are somebody's program, not a person.
fn devices() -> Vec<std::path::PathBuf> {
    let Ok(rd) = std::fs::read_dir("/dev/input") else { return vec![] };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event")))
        .filter(|p| {
            let sys = std::path::Path::new("/sys/class/input").join(p.file_name().unwrap_or_default());
            !std::fs::canonicalize(sys).is_ok_and(|s| s.starts_with("/sys/devices/virtual"))
        })
        .filter(|p| std::fs::File::open(p).is_ok())
        .collect()
}

pub fn can_read_devices() -> bool {
    !devices().is_empty()
}

fn start_devices(s: &Arc<Shared>, cb: Callback, gen: u64) -> anyhow::Result<()> {
    let list = devices();
    anyhow::ensure!(!list.is_empty(), "no input device can be read");
    let (tx, rx) = std::sync::mpsc::channel::<(u16, u16, i32)>();
    for p in list {
        let (tx, s) = (tx.clone(), s.clone());
        std::thread::Builder::new().name("phase-evdev".into()).spawn(move || {
            let Ok(mut f) = std::fs::File::open(&p) else { return };
            let mut b = [0u8; EVENT];
            while f.read_exact(&mut b).is_ok() {
                if s.gen.load(Ordering::SeqCst) != gen || tx.send(parse_event(&b)).is_err() {
                    return;
                }
            }
        })?;
    }
    let mut p = Person::new(s.clone(), cb);
    std::thread::Builder::new().name("phase-input".into()).spawn(move || {
        while let Ok((ty, code, value)) = rx.recv() {
            match ty {
                EV_KEY if value == 1 && code >= BTN => p.takeover(),
                // 29, 42, 54, 56, 58, 97, 100, 125, 126: Ctrl, Shift, Alt, Caps, Super; 59–68, 87, 88: F-keys
                EV_KEY if value == 1 => p.key(code == KEY_ESC, !matches!(code, KEY_ESC | 29 | 42 | 54 | 56 | 58 | 97 | 100 | 125 | 126 | 59..=68 | 87 | 88)),
                EV_REL => p.motion(value.abs() as f64),
                _ => {}
            }
        }
    })?;
    Ok(())
}

impl InputWatch for HookWatch {
    fn start(&self, cb: Callback) -> anyhow::Result<()> {
        let mut started = self.started.lock();
        if *started {
            return Ok(());
        }
        let gen = self.s.gen.fetch_add(1, Ordering::SeqCst) + 1;
        if x::wayland() {
            match start_devices(&self.s, cb.clone(), gen) {
                Ok(()) => log::info!("input watch: the kernel's input devices"),
                Err(e) => {
                    log::warn!("input watch: {e:#}; Esc is only seen over the bar and X11 windows");
                    start_x(&self.s, cb, gen)?;
                }
            }
        } else {
            start_x(&self.s, cb, gen)?;
        }
        *started = true;
        Ok(())
    }

    fn set_agent_active(&self, active: bool) {
        self.s.active.store(active, Ordering::Relaxed);
    }

    fn keys_seen(&self) -> u64 {
        self.s.keys.load(Ordering::Relaxed)
    }

    fn stop(&self) {
        self.s.gen.fetch_add(1, Ordering::SeqCst);
        *self.started.lock() = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_takes_over() {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let s = Arc::new(Shared::default());
        let mut p = Person::new(s.clone(), Arc::new(move |h| g.lock().push(h)));
        // nothing runs: only Esc is news
        p.motion(50.0);
        p.key(false, true);
        p.key(true, false);
        assert_eq!(*got.lock(), [HumanSignal::Escape]);
        assert_eq!(s.keys.load(Ordering::Relaxed), 1);
        s.active.store(true, Ordering::Relaxed);
        p.motion(3.0);
        assert_eq!(got.lock().len(), 1, "a nudge of the table");
        p.motion(5.0);
        assert_eq!(got.lock().last(), Some(&HumanSignal::Takeover));
        p.takeover();
        assert_eq!(got.lock().len(), 2, "once, not for every pixel");
    }

    #[test]
    fn kernel_events_and_keys_that_type() {
        let mut b = [0u8; EVENT];
        b[16..18].copy_from_slice(&EV_KEY.to_ne_bytes());
        b[18..20].copy_from_slice(&KEY_ESC.to_ne_bytes());
        b[20..24].copy_from_slice(&1i32.to_ne_bytes());
        assert_eq!(parse_event(&b), (EV_KEY, KEY_ESC, 1));
        assert!(types(0x61) && types(0xFF0D) && types(0x0100_0436));
        assert!(!types(keysym::ESCAPE) && !types(keysym::SHIFT) && !types(0xFFC1) && !types(0x1008_FF13));
    }
}
