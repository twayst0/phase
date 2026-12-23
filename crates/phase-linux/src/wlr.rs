//! Looking and acting over Wayland itself, for compositors that offer it to every program:
//! `wlr-screencopy` (the picture), `wlr-virtual-pointer` and `virtual-keyboard`.
//!
//! A virtual keyboard brings its own layout. phase writes one with exactly the keys it is about to
//! press, so any character of any script can be typed whatever layout the user has.

use crate::keysym;
use crate::way::{end_of, Op, Seat};
use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use phase_types::Frame;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1};
use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1};

type Pointer = zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;
type Keyboard = zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;

/// What the compositor says about the picture that is being taken.
#[derive(Default)]
struct Shot {
    /// format, width, height, stride
    buffer: Option<(wl_shm::Format, u32, u32, u32)>,
    ready: Option<bool>,
    upside_down: bool,
}

#[derive(Default)]
struct Told {
    shot: Shot,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Told {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for Told {
    fn event(me: &mut Self, _: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, e: zwlr_screencopy_frame_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        use zwlr_screencopy_frame_v1::{Event, Flags};
        match e {
            Event::Buffer { format: WEnum::Value(f), width, height, stride } if me.shot.buffer.is_none() => me.shot.buffer = Some((f, width, height, stride)),
            Event::Flags { flags: WEnum::Value(f) } => me.shot.upside_down = f.contains(Flags::YInvert),
            Event::Ready { .. } => me.shot.ready = Some(true),
            Event::Failed => me.shot.ready = Some(false),
            _ => {}
        }
    }
}

delegate_noop!(Told: ignore wl_output::WlOutput);
delegate_noop!(Told: ignore wl_seat::WlSeat);
delegate_noop!(Told: ignore wl_shm::WlShm);
delegate_noop!(Told: ignore wl_buffer::WlBuffer);
delegate_noop!(Told: wl_shm_pool::WlShmPool);
delegate_noop!(Told: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);
delegate_noop!(Told: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
delegate_noop!(Told: Pointer);
delegate_noop!(Told: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(Told: Keyboard);

struct Line {
    q: EventQueue<Told>,
    told: Told,
    shm: wl_shm::WlShm,
    output: wl_output::WlOutput,
    copy: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    pointer: Pointer,
    keyboard: Keyboard,
    /// the keysyms of the layout the keyboard has now; the first four are the modifiers
    layout: Vec<u32>,
    /// modifiers that are down (a mask of the core modifiers)
    mods: u32,
    t0: Instant,
}

pub struct Wlr {
    line: Mutex<Line>,
    size: Mutex<Option<(u32, u32)>>,
    at: Mutex<(i32, i32)>,
}

/// Keys of everyday use are always in the layout: a new layout takes programs a moment to learn.
fn usual() -> Vec<u32> {
    let mut v: Vec<u32> = MODS.iter().map(|m| m.0).collect();
    v.extend(0x20..=0x7E);
    v.extend("çğıöşüÇĞİÖŞÜ€äßéèñ".chars().map(keysym::of_char));
    v.extend([keysym::ESCAPE, keysym::RETURN, keysym::TAB, 0xFF08, 0xFFFF, 0xFF61, 0xFF63, 0xFF67]);
    v.extend(0xFF50..=0xFF57);
    v.extend(0xFFBE..=0xFFC9);
    v.extend(0x1008_FF11..=0x1008_FF17);
    v
}

/// XKB has room for 247 keys.
const ROOM: usize = 246;

/// Shift, Control, Alt, Super with their core modifier bits.
const MODS: [(u32, u32, &str); 4] = [(keysym::SHIFT, 1, "Shift"), (keysym::CONTROL, 4, "Control"), (keysym::ALT, 8, "Mod1"), (keysym::SUPER, 64, "Mod4")];

/// A layout with one key for every keysym. Keycodes are counted from 8 in XKB.
pub fn keymap(syms: &[u32]) -> String {
    let codes: String = (0..syms.len()).map(|i| format!("<K{i}> = {};", i + 9)).collect();
    let keys: String = syms
        .iter()
        .enumerate()
        .map(|(i, s)| match s {
            // Shift with a letter is its capital, as on a real keyboard
            0x61..=0x7A => format!("key <K{i}> {{[ 0x{s:x}, 0x{:x} ]}};", s - 0x20),
            _ => format!("key <K{i}> {{[ 0x{s:x} ]}};"),
        })
        .collect();
    let mods: String = MODS.iter().filter_map(|(s, _, n)| syms.iter().position(|x| x == s).map(|i| format!("modifier_map {n} {{ <K{i}> }};"))).collect();
    format!(
        "xkb_keymap {{\nxkb_keycodes \"phase\" {{ minimum = 8; maximum = {}; {codes} }};\nxkb_types \"phase\" {{ include \"complete\" }};\n\
         xkb_compatibility \"phase\" {{ include \"complete\" }};\nxkb_symbols \"phase\" {{ {keys} {mods} }};\n}};\n",
        syms.len() + 9
    )
}

/// A file in memory that can be handed to the compositor.
fn memory(size: u64) -> Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    let fd = unsafe { libc::memfd_create(c"phase".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        bail!("no shared memory: {}", std::io::Error::last_os_error());
    }
    let f = unsafe { std::fs::File::from_raw_fd(fd) };
    f.set_len(size)?;
    Ok(f)
}

/// The compositor's bytes → top-down BGRA without gaps.
pub fn to_bgra(d: &[u8], w: usize, h: usize, stride: usize, swap: bool, upside_down: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let y = if upside_down { h - 1 - y } else { y };
        out.extend_from_slice(&d[y * stride..y * stride + w * 4]);
    }
    if swap {
        out.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    }
    out
}

impl Wlr {
    pub fn connect() -> Result<Wlr> {
        let conn = Connection::connect_to_env().context("no Wayland display")?;
        let (globals, q) = registry_queue_init::<Told>(&conn)?;
        let qh = q.handle();
        let copy = globals.bind(&qh, 1..=3, ()).context("no wlr-screencopy")?;
        let vp: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).context("no virtual pointer")?;
        let vk: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 = globals.bind(&qh, 1..=1, ()).context("no virtual keyboard")?;
        let shm = globals.bind(&qh, 1..=1, ())?;
        let output: wl_output::WlOutput = globals.bind(&qh, 1..=4, ()).context("no monitor")?;
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
        // tied to the monitor that is in the picture: without that a place counts over all of them
        let pointer = match wayland_client::Proxy::version(&vp) {
            2.. => vp.create_virtual_pointer_with_output(Some(&seat), Some(&output), &qh, ()),
            _ => vp.create_virtual_pointer(Some(&seat), &qh, ()),
        };
        let keyboard = vk.create_virtual_keyboard(&seat, &qh, ());
        let mut line = Line { q, told: Told::default(), shm, output, copy, pointer, keyboard, layout: vec![], mods: 0, t0: Instant::now() };
        line.set_layout(&[])?;
        line.q.roundtrip(&mut line.told)?;
        Ok(Wlr { line: Mutex::new(line), size: Mutex::new(None), at: Mutex::new((0, 0)) })
    }
}

impl Line {
    fn now(&self) -> u32 {
        self.t0.elapsed().as_millis() as u32
    }

    /// Make sure these keysyms are on the keyboard.
    fn set_layout(&mut self, syms: &[u32]) -> Result<()> {
        if !self.layout.is_empty() && syms.iter().all(|s| self.layout.contains(s)) {
            return Ok(());
        }
        let first = self.layout.is_empty();
        let mut v = usual();
        for s in syms {
            if !v.contains(s) {
                v.push(*s);
            }
        }
        if v.len() > ROOM {
            // a long text in another script: only what it needs
            v = MODS.iter().map(|m| m.0).collect();
            for s in syms {
                if !v.contains(s) && v.len() < ROOM {
                    v.push(*s);
                }
            }
        }
        let mut text = keymap(&v).into_bytes();
        text.push(0);
        let mut f = memory(text.len() as u64)?;
        f.write_all(&text)?;
        self.keyboard.keymap(wl_keyboard::KeymapFormat::XkbV1.into(), f.as_fd(), text.len() as u32);
        self.layout = v;
        // the compositor passes the new layout on with the next key: a Shift that means nothing,
        // and time for the program in front to read it
        let t = self.now();
        self.keyboard.key(t, 1, 1);
        self.keyboard.modifiers(1, 0, 0, 0);
        self.keyboard.key(t, 1, 0);
        self.keyboard.modifiers(0, 0, 0, 0);
        self.q.roundtrip(&mut self.told)?;
        std::thread::sleep(Duration::from_millis(if first { 60 } else { 140 }));
        Ok(())
    }

    fn picture(&mut self) -> Result<Frame> {
        let t = Instant::now();
        let qh = self.q.handle();
        self.told.shot = Shot::default();
        let frame = self.copy.capture_output(0, &self.output, &qh, ());
        let until = Instant::now() + Duration::from_secs(3);
        while self.told.shot.buffer.is_none() && self.told.shot.ready.is_none() && Instant::now() < until {
            self.q.blocking_dispatch(&mut self.told)?;
        }
        // since version 3 the kinds of buffer end with an event of their own; the first is the plain one
        let (format, w, h, stride) = self.told.shot.buffer.context("the compositor offered no picture")?;
        let swap = match format {
            wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888 => false,
            wl_shm::Format::Abgr8888 | wl_shm::Format::Xbgr8888 => true,
            f => bail!("a picture format phase does not know ({f:?})"),
        };
        let size = stride as usize * h as usize;
        let mut mem = memory(size as u64)?;
        let pool = self.shm.create_pool(mem.as_fd(), size as i32, &qh, ());
        let buf = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, &qh, ());
        frame.copy(&buf);
        while self.told.shot.ready.is_none() && Instant::now() < until {
            self.q.blocking_dispatch(&mut self.told)?;
        }
        let ok = self.told.shot.ready == Some(true);
        frame.destroy();
        buf.destroy();
        pool.destroy();
        if !ok {
            bail!("the compositor could not take the picture");
        }
        let mut data = vec![0u8; size];
        mem.seek(SeekFrom::Start(0))?;
        mem.read_exact(&mut data)?;
        let px = to_bgra(&data, w as usize, h as usize, stride as usize, swap, self.told.shot.upside_down);
        Ok(Frame { at: (0, 0), width: w, height: h, bgra: Arc::new(px), capture_ms: t.elapsed().as_millis() as u32 })
    }

    fn act(&mut self, op: Op, size: (u32, u32)) -> Result<()> {
        let t = self.now();
        let down = |d: bool| if d { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released };
        match op {
            Op::Motion(x, y) => {
                self.pointer.motion_absolute(t, x.max(0.0) as u32, y.max(0.0) as u32, size.0, size.1);
                self.pointer.frame();
            }
            Op::Button(b, d) => {
                self.pointer.button(t, b as u32, down(d));
                self.pointer.frame();
            }
            Op::Wheel(dx, dy) => {
                for (n, axis) in [(dy, wl_pointer::Axis::VerticalScroll), (dx, wl_pointer::Axis::HorizontalScroll)] {
                    if n != 0 {
                        self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
                        self.pointer.axis_discrete(t, axis, n as f64 * 15.0, n);
                        self.pointer.frame();
                    }
                }
            }
            Op::Key(sym, d) => {
                let Some(i) = self.layout.iter().position(|s| *s == sym) else { bail!("a key that is not in the layout: 0x{sym:x}") };
                // evdev codes: XKB's minus 8
                self.keyboard.key(t, i as u32 + 1, u32::from(d));
                if let Some((_, bit, _)) = MODS.iter().find(|m| m.0 == sym) {
                    self.mods = if d { self.mods | bit } else { self.mods & !bit };
                    self.keyboard.modifiers(self.mods, 0, 0, 0);
                }
            }
        }
        self.q.flush()?;
        Ok(())
    }
}

impl Seat for Wlr {
    fn kind(&self) -> &'static str {
        "wlroots"
    }

    fn frame(&self) -> Result<Frame> {
        let f = self.line.lock().picture()?;
        *self.size.lock() = Some((f.width, f.height));
        Ok(f)
    }

    fn size(&self) -> Option<(u32, u32)> {
        let known = *self.size.lock();
        known.or_else(|| self.frame().ok().map(|f| (f.width, f.height)))
    }

    fn send(&self, ops: Vec<(Op, u64)>) -> Result<()> {
        let size = self.size().context("the size of the screen is not known")?;
        if let Some(p) = end_of(&ops) {
            *self.at.lock() = p;
        }
        let mut l = self.line.lock();
        let syms: Vec<u32> = ops.iter().filter_map(|(o, _)| if let Op::Key(s, _) = o { Some(*s) } else { None }).collect();
        if !syms.is_empty() {
            l.set_layout(&syms)?;
        }
        for (op, pause) in ops {
            l.act(op, size)?;
            if pause > 0 {
                std::thread::sleep(Duration::from_millis(pause));
            }
        }
        let l = &mut *l;
        l.q.roundtrip(&mut l.told)?;
        Ok(())
    }

    fn at(&self) -> (i32, i32) {
        *self.at.lock()
    }

    fn problem(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_and_a_picture() {
        let k = keymap(&[keysym::SHIFT, keysym::CONTROL, 0x61, 0x0101_F600]);
        assert!(k.contains("<K2> = 11;") && k.contains("key <K3> {[ 0x101f600 ]};") && k.contains("modifier_map Control { <K1> };"));
        assert!(k.contains("[ 0x61, 0x41 ]") && !k.contains("Mod4"));
        let u = usual();
        assert!(u.len() < ROOM && u.iter().enumerate().all(|(i, s)| !u[..i].contains(s)), "{}", u.len());
        // 2×2 with 4 bytes of padding
        let d = [1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, 7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9];
        assert_eq!(to_bgra(&d, 2, 2, 12, false, false), [1, 2, 3, 0, 4, 5, 6, 0, 7, 8, 9, 0, 10, 11, 12, 0]);
        assert_eq!(to_bgra(&d, 2, 2, 12, true, true), [9, 8, 7, 0, 12, 11, 10, 0, 3, 2, 1, 0, 6, 5, 4, 0]);
    }
}
