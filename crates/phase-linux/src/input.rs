//! Mouse and keyboard on X11 through the XTEST extension. The X server marks these events as coming
//! from its own "XTEST" devices, which is how `watch.rs` tells them from the user's.

use crate::keysym;
use crate::x::{self, X};
use anyhow::Result;
use parking_lot::Mutex;
use phase_types::MouseButton;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xkb::ConnectionExt as _;
use x11rb::protocol::xproto::{
    ConnectionExt as _, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::CURRENT_TIME;

// ── the pointer ──────────────────────────────────────────────────────────────────────────────
// Like on Windows there is one pointer. In ghost mode phase borrows it only for the instant of a
// click or a turn of the wheel and puts it back where the user had it; hovering and dragging keep
// it until the batch ends (`give_back`).

static GHOST: AtomicBool = AtomicBool::new(false);
/// Where the user's pointer was before a hover / drag borrowed it, and where phase left it.
static BORROW: Mutex<Option<((i32, i32), (i32, i32))>> = Mutex::new(None);

pub fn set_ghost(on: bool) {
    GHOST.store(on, Ordering::SeqCst);
}

pub fn ghost() -> bool {
    GHOST.load(Ordering::SeqCst)
}

/// In X coordinates.
fn at(x: &X) -> (i32, i32) {
    x.conn.query_pointer(x.root).ok().and_then(|c| c.reply().ok()).map(|p| (p.root_x as i32, p.root_y as i32)).unwrap_or((0, 0))
}

pub fn cursor_pos() -> (i32, i32) {
    let Some(x) = x::get() else { return (0, 0) };
    let (p, o) = (at(x), x::origin());
    (p.0 - o.0, p.1 - o.1)
}

fn fake(x: &X, ty: u8, detail: u8, px: i32, py: i32) -> Result<()> {
    x.conn.xtest_fake_input(ty, detail, CURRENT_TIME, x.root, px as i16, py as i16, 0)?;
    Ok(())
}

fn motion(x: &X, p: (i32, i32)) -> Result<()> {
    fake(x, MOTION_NOTIFY_EVENT, 0, p.0, p.1)?;
    x.conn.flush()?;
    Ok(())
}

fn press(x: &X, button: u8, down: bool) -> Result<()> {
    fake(x, if down { BUTTON_PRESS_EVENT } else { BUTTON_RELEASE_EVENT }, button, 0, 0)
}

fn number(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Middle => 2,
        MouseButton::Right => 3,
    }
}

fn borrow_to(x: &X, p: (i32, i32)) {
    let mut b = BORROW.lock();
    let home = b.map(|(h, _)| h).unwrap_or_else(|| at(x));
    *b = Some((home, p));
}

/// End of a batch: the pointer goes back to the user, unless they have moved it meanwhile.
pub fn give_back() {
    let Some((home, left)) = BORROW.lock().take() else { return };
    let Some(x) = x::get() else { return };
    let c = at(x);
    if (c.0 - left.0).abs() <= 2 && (c.1 - left.1).abs() <= 2 {
        let _ = motion(x, home);
    }
}

/// Go there, do it, and in ghost mode come back.
fn visit(x: &X, p: (i32, i32), hover_ms: u64, act: impl FnOnce() -> Result<()>) -> Result<()> {
    let back = ghost().then(|| BORROW.lock().take().map(|(h, _)| h).unwrap_or_else(|| at(x)));
    motion(x, p)?;
    std::thread::sleep(Duration::from_millis(hover_ms));
    let r = act().and_then(|_| x.conn.flush().map_err(Into::into));
    if let Some(b) = back {
        // the program gets its events before the pointer leaves
        std::thread::sleep(Duration::from_millis(18));
        let _ = motion(x, b);
    }
    r
}

pub fn mouse_move(px: i32, py: i32) -> Result<()> {
    let x = x::need()?;
    let p = x::to_x(px, py);
    if ghost() {
        borrow_to(x, p);
    }
    motion(x, p)
}

pub fn click(px: i32, py: i32, button: MouseButton, count: u32, hover_ms: u64) -> Result<()> {
    let x = x::need()?;
    let b = number(button);
    visit(x, x::to_x(px, py), hover_ms, || {
        for i in 0..count.clamp(1, 3) {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(30));
            }
            press(x, b, true)?;
            x.conn.flush()?;
            std::thread::sleep(Duration::from_millis(12));
            press(x, b, false)?;
            x.conn.flush()?;
        }
        Ok(())
    })
}

pub fn mouse_button(button: MouseButton, down: bool) -> Result<()> {
    let x = x::need()?;
    if ghost() && down {
        // the user may have moved the mouse since phase put it here: press where phase aimed
        let p = BORROW.lock().map(|(_, l)| l).unwrap_or_else(|| at(x));
        borrow_to(x, p);
        motion(x, p)?;
    }
    press(x, number(button), down)?;
    x.conn.flush()?;
    Ok(())
}

/// Buttons 4–7 are the wheel; `dy` > 0 up, `dx` > 0 right, in notches.
pub fn scroll(px: i32, py: i32, dx: i32, dy: i32) -> Result<()> {
    let x = x::need()?;
    visit(x, x::to_x(px, py), 8, || {
        for (n, b) in [(dy, if dy > 0 { 4 } else { 5 }), (dx, if dx > 0 { 7 } else { 6 })] {
            for _ in 0..n.unsigned_abs().min(60) {
                press(x, b, true)?;
                press(x, b, false)?;
            }
        }
        Ok(())
    })
}

// ── the keyboard ─────────────────────────────────────────────────────────────────────────────

struct Map {
    first: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Map {
    fn read(x: &X) -> Result<Map> {
        let s = x.conn.setup();
        let (lo, hi) = (s.min_keycode, s.max_keycode);
        let r = x.conn.get_keyboard_mapping(lo, hi - lo + 1)?.reply()?;
        Ok(Map { first: lo, per: r.keysyms_per_keycode.max(1) as usize, syms: r.keysyms })
    }

    /// (key, Shift?, AltGr?) that gives `sym` in the layout group that is on.
    fn find(&self, sym: u32, group: usize) -> Option<(u8, bool, bool)> {
        // the core map holds: group 1 (plain, shift), group 2 (plain, shift), then the AltGr levels
        let g = if group == 1 && self.per >= 4 { 2 } else { 0 };
        let levels = [(g, false, false), (g + 1, true, false), (4, false, true), (5, true, true)];
        for (i, shift, alt) in levels {
            if i >= self.per || (i >= 4 && g != 0) {
                continue;
            }
            if let Some(k) = self.syms.chunks(self.per).position(|c| c.get(i) == Some(&sym)) {
                return Some((self.first + k as u8, shift, alt));
            }
        }
        None
    }

    fn spare(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self.syms.chunks(self.per).enumerate().filter(|(_, c)| c.iter().all(|s| *s == 0)).map(|(i, _)| self.first + i as u8).collect();
        // the high ones are the least likely to mean something to somebody
        v.reverse();
        v
    }
}

fn group(x: &X) -> usize {
    let _ = x.conn.xkb_use_extension(1, 0).map(|c| c.reply());
    // 0x100 = the core keyboard
    x.conn.xkb_get_state(0x100).ok().and_then(|c| c.reply().ok()).map(|s| u8::from(s.group) as usize).unwrap_or(0)
}

fn key(x: &X, code: u8, down: bool) -> Result<()> {
    fake(x, if down { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT }, code, 0, 0)
}

/// Characters the layout does not have, on keys that have no meaning, for as long as this lives.
struct Lent<'a> {
    x: &'a X,
    per: u8,
    codes: Vec<u8>,
}

impl<'a> Lent<'a> {
    fn new(x: &'a X, m: &Map, syms: &[u32]) -> Result<(Lent<'a>, HashMap<u32, u8>)> {
        let mut lent = Lent { x, per: m.per as u8, codes: vec![] };
        let mut map = HashMap::new();
        for (sym, code) in syms.iter().zip(m.spare()) {
            // the same on every level, so that no modifier changes it
            x.conn.change_keyboard_mapping(1, code, lent.per, &vec![*sym; m.per])?;
            lent.codes.push(code);
            map.insert(*sym, code);
        }
        if !lent.codes.is_empty() {
            x.conn.get_input_focus()?.reply()?; // the server has done it …
            std::thread::sleep(Duration::from_millis(60)); // … and the programs have heard of it
        }
        Ok((lent, map))
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        if self.codes.is_empty() {
            return;
        }
        // a program looks a key up when it gets round to it, not when it was pressed
        let _ = self.x.conn.flush();
        std::thread::sleep(Duration::from_millis(120));
        for c in &self.codes {
            let _ = self.x.conn.change_keyboard_mapping(1, *c, self.per, &vec![0; self.per as usize]);
        }
        let _ = self.x.conn.flush();
    }
}

fn code_of(m: &Map, sym: u32) -> Option<u8> {
    m.find(sym, 0).map(|f| f.0)
}

/// Every keysym with its own Shift / AltGr, held modifiers around all of it.
fn send(x: &X, held: &[u32], syms: &[u32], gap: Duration) -> Result<()> {
    let m = Map::read(x)?;
    let g = group(x);
    let mut missing: Vec<u32> = Vec::new();
    for s in syms {
        if m.find(*s, g).is_none() && !missing.contains(s) {
            missing.push(*s);
        }
    }
    let spare = m.spare().len().max(1);
    if missing.len() > spare {
        // more foreign characters than free keys: in pieces
        let cut = syms.len().div_ceil(2);
        send(x, held, &syms[..cut], gap)?;
        return send(x, held, &syms[cut..], gap);
    }
    let (_lent, extra) = Lent::new(x, &m, &missing)?;
    let (shift, level3) = (code_of(&m, keysym::SHIFT), code_of(&m, keysym::LEVEL3));
    let held: Vec<u8> = held.iter().filter_map(|s| code_of(&m, *s)).collect();
    for c in &held {
        key(x, *c, true)?;
    }
    for s in syms {
        let (code, sh, l3) = match extra.get(s) {
            Some(c) => (*c, false, false),
            None => match m.find(*s, g) {
                Some(f) => f,
                None => continue,
            },
        };
        let with: Vec<u8> = [(sh, shift), (l3, level3)].into_iter().filter(|(on, _)| *on).filter_map(|(_, c)| c).filter(|c| !held.contains(c)).collect();
        for c in &with {
            key(x, *c, true)?;
        }
        key(x, code, true)?;
        key(x, code, false)?;
        for c in with.iter().rev() {
            key(x, *c, false)?;
        }
        x.conn.flush()?;
        std::thread::sleep(gap);
    }
    for c in held.iter().rev() {
        key(x, *c, false)?;
    }
    x.conn.flush()?;
    Ok(())
}

pub fn key_combo(s: &str) -> Result<()> {
    let x = x::need()?;
    let (mods, k) = keysym::combo(s)?;
    send(x, &mods, &[k], Duration::from_millis(8))
}

pub fn type_keys(text: &str) -> Result<()> {
    let x = x::need()?;
    let text = text.replace("\r\n", "\n");
    let m = Map::read(x)?;
    let g = group(x);
    // a layout may know a letter by its national or by its Unicode name
    let syms: Vec<u32> = text
        .chars()
        .map(|c| {
            let s = keysym::of_char(c);
            if m.find(s, g).is_none() && m.find(keysym::unicode(c), g).is_some() {
                keysym::unicode(c)
            } else {
                s
            }
        })
        .collect();
    send(x, &[], &syms, Duration::from_millis(3))
}

/// Press (keep down) or release one key.
pub fn key_event(name: &str, up: bool) -> Result<()> {
    let x = x::need()?;
    let sym = keysym::one(name)?;
    let m = Map::read(x)?;
    let code = m.find(sym, group(x)).map(|f| f.0).ok_or_else(|| anyhow::anyhow!("the keyboard has no key {name:?}"))?;
    key(x, code, !up)?;
    x.conn.flush()?;
    Ok(())
}

/// Let go of modifiers that are still down.
pub fn release_modifiers() {
    let Some(x) = x::get() else { return };
    let Ok(m) = Map::read(x) else { return };
    let Some(down) = x.conn.query_keymap().ok().and_then(|c| c.reply().ok()) else { return };
    for sym in [keysym::SHIFT, 0xFFE2, keysym::CONTROL, 0xFFE4, keysym::ALT, 0xFFEA, keysym::SUPER, 0xFFEC, keysym::LEVEL3] {
        if let Some(c) = code_of(&m, sym) {
            if down.keys[c as usize / 8] & (1 << (c % 8)) != 0 {
                let _ = key(x, c, false);
            }
        }
    }
    let _ = x.conn.flush();
}

pub fn left_button_down() -> bool {
    use x11rb::protocol::xproto::KeyButMask;
    x::get().and_then(|x| x.conn.query_pointer(x.root).ok()?.reply().ok()).is_some_and(|p| p.mask.contains(KeyButMask::BUTTON1))
}

pub fn escape_down() -> bool {
    let Some(x) = x::get() else { return false };
    let Ok(m) = Map::read(x) else { return false };
    let Some(c) = code_of(&m, keysym::ESCAPE) else { return false };
    x.conn.query_keymap().ok().and_then(|k| k.reply().ok()).is_some_and(|k| k.keys[c as usize / 8] & (1 << (c % 8)) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_is_found_with_what_it_needs() {
        // keys 10, 11, 12, 13: a/A with æ on AltGr, 1/!, nothing, Russian ф on the second group
        let m = Map { first: 10, per: 6, syms: vec![0x61, 0x41, 0x6C6, 0x6E6, 0xE6, 0xC6, 0x31, 0x21, 0x31, 0x21, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] };
        assert_eq!(m.find(0x61, 0), Some((10, false, false)));
        assert_eq!(m.find(0x41, 0), Some((10, true, false)));
        assert_eq!(m.find(0xE6, 0), Some((10, false, true)));
        assert_eq!(m.find(0x21, 0), Some((11, true, false)));
        assert_eq!(m.find(0x6C6, 0), None, "not in the layout that is on");
        assert_eq!(m.find(0x6C6, 1), Some((10, false, false)));
        assert_eq!(m.find(0x61, 1), None);
        assert_eq!(m.spare(), [13, 12]);
    }
}
