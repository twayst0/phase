//! CGEvent: mouse, keys, typing. Every event carries INJECT_TAG in its user data.

use crate::keymap::{self, code, flag, Piece};
use crate::{ax, sys, tap};
use anyhow::{anyhow, bail, Result};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton, CGScrollEventUnit};
use parking_lot::Mutex;
use phase_draw::keys::{self, KeyToken, Modifier};
use phase_types::{MouseButton, INJECT_TAG};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::Duration;

/// Points one notch of a wheel (120 units) scrolls, as browsers do it.
const NOTCH: f64 = 96.0;
/// Down and up of one click: AppKit's controls want to see the button held.
const PRESS_MS: u64 = 10;

// ── ghost mode: the agent's own cursor ───────────────────────────────────────────────────────
// macOS has one pointer, too. phase borrows it for the instant of a click or a wheel turn and puts
// it back where the user had it; hover moves and drags keep it until the batch ends (`give_back`).
// Meanwhile the event tap holds back what the user's own mouse does.

static GHOST: AtomicBool = AtomicBool::new(false);
/// Where the user's pointer was before a hover / drag borrowed it, and where phase left it.
static BORROW: Mutex<Option<((i32, i32), (i32, i32))>> = Mutex::new(None);
/// The button phase holds down: 0 none, 1 left, 2 right, 3 middle.
static PRESSED: AtomicU8 = AtomicU8::new(0);
/// Modifiers held down by `key_down`: every event has to say so itself.
static HELD: AtomicU64 = AtomicU64::new(0);
/// The last move and when it was sent: it takes a moment until the pointer is there.
static SENT: Mutex<((i32, i32), u64)> = Mutex::new(((0, 0), 0));

pub fn set_ghost(on: bool) {
    GHOST.store(on, Ordering::SeqCst);
}

fn ghost() -> bool {
    GHOST.load(Ordering::SeqCst)
}

/// Holds back the user's mouse while phase uses the pointer (always released, even on errors).
struct Hold;
impl Hold {
    fn new() -> Hold {
        tap::hold_user_mouse(true);
        Hold
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        tap::hold_user_mouse(false);
    }
}

fn home() -> (i32, i32) {
    BORROW.lock().take().map(|(h, _)| h).unwrap_or_else(cursor_pos)
}

fn borrow_to(x: i32, y: i32) {
    let mut b = BORROW.lock();
    let h = b.map(|(h, _)| h).unwrap_or_else(cursor_pos);
    *b = Some((h, (x, y)));
}

/// End of a batch: the pointer goes back to the user, unless they have moved it meanwhile.
pub fn give_back() {
    let Some((home, left)) = BORROW.lock().take() else { return };
    let (cx, cy) = cursor_pos();
    let near = (3.0 * sys::scale()) as i32;
    if (cx - left.0).abs() <= near && (cy - left.1).abs() <= near {
        let _ = move_event(home.0, home.1);
    }
}

fn flash(x: i32, y: i32, then: impl FnOnce() -> Result<()>) -> Result<()> {
    let back = home();
    let _hold = Hold::new();
    move_event(x, y)?;
    pause(12);
    let r = then();
    // the target gets its down/up before the pointer leaves
    pause(24);
    let _ = move_event(back.0, back.1);
    r
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

// ───────────────────────────── events ─────────────────────────────

/// Events posted without the permission vanish without a word.
fn allowed() -> Result<()> {
    static OK: AtomicBool = AtomicBool::new(false);
    if !OK.load(Ordering::Relaxed) {
        if !ax::trusted(false) {
            bail!("phase may not use the mouse and keyboard yet: {}", crate::backend::ALLOW_CONTROL);
        }
        OK.store(true, Ordering::Relaxed);
    }
    Ok(())
}

fn source() -> Option<CFRetained<CGEventSource>> {
    let s = CGEventSource::new(CGEventSourceStateID::HIDSystemState)?;
    // the user's own mouse is not frozen for a quarter of a second after each event of phase's
    CGEventSource::set_local_events_suppression_interval(Some(&s), 0.0);
    CGEventSource::set_user_data(Some(&s), INJECT_TAG as i64);
    Some(s)
}

fn post(e: Option<CFRetained<CGEvent>>) -> Result<()> {
    let e = e.ok_or_else(|| anyhow!("macOS made no input event"))?;
    CGEvent::set_integer_value_field(Some(&e), CGEventField::EventSourceUserData, INJECT_TAG as i64);
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
    Ok(())
}

pub fn cursor_pos() -> (i32, i32) {
    let p = CGEvent::location(CGEvent::new(None).as_deref());
    let s = sys::scale();
    ((p.x * s).floor() as i32, (p.y * s).floor() as i32)
}

fn button_of(b: MouseButton) -> (CGMouseButton, CGEventType, CGEventType, u8) {
    match b {
        MouseButton::Left => (CGMouseButton::Left, CGEventType::LeftMouseDown, CGEventType::LeftMouseUp, 1),
        MouseButton::Right => (CGMouseButton::Right, CGEventType::RightMouseDown, CGEventType::RightMouseUp, 2),
        MouseButton::Middle => (CGMouseButton::Center, CGEventType::OtherMouseDown, CGEventType::OtherMouseUp, 3),
    }
}

fn mouse(kind: CGEventType, at: CGPoint, button: CGMouseButton, clicks: i64) -> Result<()> {
    let e = CGEvent::new_mouse_event(source().as_deref(), kind, at, button);
    if clicks > 0 {
        CGEvent::set_integer_value_field(e.as_deref(), CGEventField::MouseEventClickState, clicks);
    }
    CGEvent::set_flags(e.as_deref(), CGEventFlags(HELD.load(Ordering::SeqCst)));
    post(e)
}

/// A move is a drag while a button is down: programs only follow the right one of the two.
fn move_event(x: i32, y: i32) -> Result<()> {
    allowed()?;
    let (kind, button) = match PRESSED.load(Ordering::SeqCst) {
        1 => (CGEventType::LeftMouseDragged, CGMouseButton::Left),
        2 => (CGEventType::RightMouseDragged, CGMouseButton::Right),
        3 => (CGEventType::OtherMouseDragged, CGMouseButton::Center),
        _ => (CGEventType::MouseMoved, CGMouseButton::Left),
    };
    *SENT.lock() = ((x, y), sys::ms());
    mouse(kind, sys::to_point(x, y), button, 0)
}

pub fn mouse_move(x: i32, y: i32) -> Result<()> {
    if ghost() {
        borrow_to(x, y);
        if PRESSED.load(Ordering::SeqCst) != 0 {
            tap::hold_user_mouse(true);
        }
    }
    move_event(x, y)
}

fn clicks(x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
    let (b, down, up, _) = button_of(button);
    let at = sys::to_point(x, y);
    for i in 1..=count.clamp(1, 3) as i64 {
        mouse(down, at, b, i)?;
        pause(PRESS_MS);
        mouse(up, at, b, i)?;
        if i < count as i64 {
            pause(PRESS_MS * 3);
        }
    }
    Ok(())
}

/// Move, let hover states register (menus, web buttons), then click `count` times.
pub fn click(x: i32, y: i32, button: MouseButton, count: u32, hover_ms: u64) -> Result<()> {
    allowed()?;
    if ghost() {
        return flash(x, y, || clicks(x, y, button, count));
    }
    move_event(x, y)?;
    pause(hover_ms);
    clicks(x, y, button, count)
}

pub fn mouse_button(button: MouseButton, down: bool) -> Result<()> {
    allowed()?;
    let (b, d, u, n) = button_of(button);
    let (sent, when) = *SENT.lock();
    let mut at = if when != 0 && sys::ms().saturating_sub(when) < 250 { sent } else { cursor_pos() };
    if ghost() {
        // a drag / long press: the user's mouse waits until the button is up again
        tap::hold_user_mouse(down);
        if let Some((_, left)) = *BORROW.lock() {
            at = left; // the user may have moved the mouse since phase put it here
        }
        if down {
            borrow_to(at.0, at.1);
            move_event(at.0, at.1)?;
        }
    }
    PRESSED.store(if down { n } else { 0 }, Ordering::SeqCst);
    mouse(if down { d } else { u }, sys::to_point(at.0, at.1), b, 1)
}

fn wheel_event(dx: f64, dy: f64) -> Result<()> {
    // in several steps, as a hand turns it: one jump of hundreds of points is cut short by some
    let n = ((dx.abs().max(dy.abs()) / 60.0).ceil() as i32).clamp(1, 24);
    for i in 0..n {
        let part = |v: f64| ((v * (i + 1) as f64 / n as f64).round() - (v * i as f64 / n as f64).round()) as i32;
        // the second axis counts to the left
        let e = CGEvent::new_scroll_wheel_event2(source().as_deref(), CGScrollEventUnit::Pixel, 2, part(dy), -part(dx), 0);
        CGEvent::set_flags(e.as_deref(), CGEventFlags(HELD.load(Ordering::SeqCst)));
        post(e)?;
        if n > 1 {
            pause(4);
        }
    }
    Ok(())
}

/// Wheel at (x, y) in WHEEL_DELTA units (120 = one notch): `dy` > 0 up, `dx` > 0 right.
pub fn wheel(x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
    allowed()?;
    let p = |d: i32| d as f64 / 120.0 * NOTCH;
    if ghost() {
        return flash(x, y, || wheel_event(p(dx), p(dy)));
    }
    move_event(x, y)?;
    pause(8);
    wheel_event(p(dx), p(dy))
}

// ───────────────────────────── the keyboard layout ─────────────────────────────

/// Character → (key code, modifier flags) on the layout that is switched on.
static LAYOUT: Mutex<Option<HashMap<char, (u16, u64)>>> = Mutex::new(None);
static LEARNED: AtomicU64 = AtomicU64::new(0);

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    #[allow(clippy::too_many_arguments)]
    fn UCKeyTranslate(layout: *const u8, key: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, dead: *mut u32, max: usize, len: *mut usize, out: *mut u16) -> i32;
}

fn read_layout() -> Option<HashMap<char, (u16, u64)>> {
    use objc2_core_foundation::CFData;
    // Carbon's modifier bits, shifted as UCKeyTranslate wants them
    const SHIFT: u32 = 2;
    const OPTION: u32 = 8;
    unsafe {
        let src = TISCopyCurrentKeyboardLayoutInputSource();
        let src = std::ptr::NonNull::new(src as *mut objc2_core_foundation::CFType)?;
        let src = CFRetained::from_raw(src);
        let data = TISGetInputSourceProperty(CFRetained::as_ptr(&src).as_ptr() as *const c_void, kTISPropertyUnicodeKeyLayoutData);
        let data = (data as *const CFData).as_ref()?;
        let layout = data.as_bytes_unchecked().as_ptr();
        let board = LMGetKbdType() as u32;
        let mut map = HashMap::new();
        for (state, flags) in [(0, 0), (SHIFT, flag::SHIFT), (OPTION, flag::OPTION), (OPTION | SHIFT, flag::OPTION | flag::SHIFT)] {
            for key in 0..0x33u16 {
                let (mut dead, mut n, mut out) = (0u32, 0usize, [0u16; 4]);
                // 3 = display, 1 = no dead keys
                if UCKeyTranslate(layout, key, 3, state, board, 1, &mut dead, out.len(), &mut n, out.as_mut_ptr()) != 0 || n == 0 {
                    continue;
                }
                let mut it = char::decode_utf16(out[..n.min(4)].iter().copied());
                if let (Some(Ok(c)), None) = (it.next(), it.next()) {
                    if !c.is_control() {
                        map.entry(c).or_insert((key, flags));
                    }
                }
            }
        }
        (map.len() > 30).then_some(map)
    }
}

/// Look at the layout again, on the main thread (Text Input Sources allows no other). Costs the
/// caller nothing; until it is known, keys are where they are on a US keyboard.
pub fn learn_layout() {
    let now = sys::ms();
    let last = LEARNED.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < 4000 {
        return;
    }
    LEARNED.store(now, Ordering::Relaxed);
    sys::main_async(|_| {
        if let Some(m) = read_layout() {
            *LAYOUT.lock() = Some(m);
        }
    });
}

fn char_key(c: char) -> Option<(u16, u64)> {
    learn_layout();
    if let Some(m) = LAYOUT.lock().as_ref() {
        if let Some(k) = m.get(&c) {
            return Some(*k);
        }
    }
    keymap::us(c).map(|(k, shift)| (k, if shift { flag::SHIFT } else { 0 }))
}

// ───────────────────────────── keys ─────────────────────────────

fn flag_of(m: Modifier) -> u64 {
    match m {
        Modifier::Ctrl => flag::CONTROL,
        Modifier::Alt => flag::OPTION,
        Modifier::Shift => flag::SHIFT,
        Modifier::Win => flag::COMMAND,
    }
}

/// The modifier a key code is (0 = an ordinary key).
fn modifier_flag(key: u16) -> u64 {
    match key {
        code::COMMAND | 0x36 => flag::COMMAND,
        code::SHIFT | 0x3C => flag::SHIFT,
        code::OPTION | 0x3D => flag::OPTION,
        code::CONTROL | 0x3E => flag::CONTROL,
        _ => 0,
    }
}

fn key(k: u16, down: bool, flags: u64) -> Result<()> {
    let e = CGEvent::new_keyboard_event(source().as_deref(), k, down);
    // arrows and the like come with flags of their own; the modifiers are phase's alone, whatever
    // the user is holding down right now
    let own = CGEvent::flags(e.as_deref()).0 & !flag::ALL;
    CGEvent::set_flags(e.as_deref(), CGEventFlags(own | flags | HELD.load(Ordering::SeqCst)));
    post(e)
}

const MODS: [(u64, u16); 4] = [(flag::CONTROL, code::CONTROL), (flag::OPTION, code::OPTION), (flag::SHIFT, code::SHIFT), (flag::COMMAND, code::COMMAND)];

fn stroke(k: u16, flags: u64) -> Result<()> {
    let held = HELD.load(Ordering::SeqCst);
    let mut on = 0;
    let mine: Vec<(u64, u16)> = MODS.into_iter().filter(|(f, _)| flags & f != 0 && held & f == 0).collect();
    for (f, m) in &mine {
        on |= f;
        key(*m, true, on)?;
    }
    if !mine.is_empty() {
        pause(4);
    }
    key(k, true, on)?;
    pause(4);
    key(k, false, on)?;
    for (f, m) in mine.iter().rev() {
        on &= !f;
        key(*m, false, on)?;
    }
    Ok(())
}

/// Volume, play, next: these are no keys but messages to the system.
fn media(kind: i64) -> Result<()> {
    for state in [0xA, 0xB] {
        let e = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::SystemDefined,
            objc2_foundation::NSPoint::new(0.0, 0.0),
            NSEventModifierFlags((state as usize) << 8),
            0.0,
            0,
            None,
            8, // NX_SUBTYPE_AUX_CONTROL_BUTTONS
            ((kind << 16) | (state << 8)) as isize,
            -1,
        );
        let e = e.and_then(|e| e.CGEvent()).ok_or_else(|| anyhow!("macOS made no media key"))?;
        CGEvent::set_integer_value_field(Some(&e), CGEventField::EventSourceUserData, INJECT_TAG as i64);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&e));
    }
    Ok(())
}

pub fn key_combo(s: &str) -> Result<()> {
    allowed()?;
    let combo = keys::parse_combo(s).map_err(|e| anyhow!(e))?;
    let mods = combo.mods.iter().fold(0, |a, m| a | flag_of(*m));
    let c = match combo.key {
        KeyToken::Vk(v) => {
            // "cmd+delete" on a Mac is the key above Enter, not the one that deletes forwards
            let v = if v == 0x2E && combo.mods.contains(&keys::Modifier::Win) { 0x08 } else { v };
            if let Some(m) = keymap::media(v) {
                return media(m);
            }
            if let Some((f, c)) = keymap::instead(v) {
                let (k, more) = char_key(c).ok_or_else(|| anyhow!("no key for {c:?}"))?;
                return stroke(k, f | more | mods);
            }
            if let Some(k) = keymap::named(v) {
                return stroke(k, mods);
            }
            keymap::character(v).ok_or_else(|| anyhow!("a Mac has no key {s:?}"))?
        }
        KeyToken::Char(c) => c,
    };
    match char_key(c) {
        Some((k, more)) => stroke(k, mods | more),
        // not on this layout: as text
        None if mods == 0 => type_keys(&c.to_string()),
        None => bail!("key {c:?} does not exist on the current keyboard layout"),
    }
}

/// Press (keep down) or release one key.
pub fn key_event(name: &str, up: bool) -> Result<()> {
    allowed()?;
    let n = name.trim().to_ascii_lowercase();
    let vk = keys::modifier(&n).map(|m| m.vk()).or_else(|| keys::named_vk(&n));
    let k = match vk {
        Some(v) => keymap::named(v).or_else(|| keymap::character(v).and_then(char_key).map(|k| k.0)),
        None => n.chars().next().filter(|_| n.chars().count() == 1).and_then(char_key).map(|k| k.0),
    }
    .ok_or_else(|| anyhow!("unknown key {name:?}"))?;
    let f = modifier_flag(k);
    if f != 0 {
        if up {
            HELD.fetch_and(!f, Ordering::SeqCst);
        } else {
            HELD.fetch_or(f, Ordering::SeqCst);
        }
    }
    key(k, !up, 0)
}

/// Text as text, whatever the layout: Turkish letters, emoji. Line breaks and tabs are keys.
pub fn type_keys(text: &str) -> Result<()> {
    allowed()?;
    for p in keymap::pieces(text) {
        match p {
            Piece::Key(k) => stroke(k, 0)?,
            Piece::Text(units) => {
                for down in [true, false] {
                    let e = CGEvent::new_keyboard_event(source().as_deref(), 0, down);
                    CGEvent::set_flags(e.as_deref(), CGEventFlags(0));
                    unsafe { CGEvent::keyboard_set_unicode_string(e.as_deref(), units.len() as _, units.as_ptr()) };
                    post(e)?;
                }
            }
        }
        // web pages drop letters that come faster than they can look
        pause(6);
    }
    Ok(())
}

pub fn paste() -> Result<()> {
    allowed()?;
    let (k, _) = char_key('v').unwrap_or((code::V, 0));
    stroke(k, flag::COMMAND)
}

/// Release what an interrupted batch left pressed.
pub fn release_modifiers() {
    HELD.store(0, Ordering::SeqCst);
    let now = CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0;
    for (f, k) in MODS {
        if now & f != 0 {
            let _ = key(k, false, 0);
        }
    }
    if PRESSED.load(Ordering::SeqCst) != 0 {
        let b = match PRESSED.load(Ordering::SeqCst) {
            2 => MouseButton::Right,
            3 => MouseButton::Middle,
            _ => MouseButton::Left,
        };
        let _ = mouse_button(b, false);
    }
}
