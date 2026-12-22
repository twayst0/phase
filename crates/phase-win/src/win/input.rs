//! SendInput: mouse, keyboard combos, Unicode typing. Every event carries INJECT_TAG.

use crate::geom::normalize_abs;
use crate::keys::{self, is_extended, KeyToken, Modifier};
use anyhow::{anyhow, bail, Result};
use phase_types::{MouseButton, INJECT_TAG};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GetLastError, POINT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
    MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

const WHEEL_DELTA: i32 = 120;

// ── ghost mode (v1.0): the agent's own cursor ────────────────────────────────────────────────
// Windows has one pointer. In ghost mode the agent borrows it only for the instant of a click
// or a wheel turn (≈25 ms, the user's own mouse input is held back meanwhile) and puts it back
// where the user had it, so the user can keep using the mouse while the agent works. Hover
// moves and drags keep it until the batch ends (`give_back`).

use std::sync::atomic::{AtomicBool, Ordering};

static GHOST: AtomicBool = AtomicBool::new(false);
/// Where the user's pointer was before a hover / drag borrowed it, and where phase left it.
static BORROW: parking_lot::Mutex<Option<((i32, i32), (i32, i32))>> = parking_lot::Mutex::new(None);

pub fn set_ghost(on: bool) {
    GHOST.store(on, Ordering::SeqCst);
}

pub fn ghost() -> bool {
    GHOST.load(Ordering::SeqCst)
}

/// Holds back the user's mouse while phase uses the pointer (always released, even on errors).
struct Hold;
impl Hold {
    fn new() -> Hold {
        super::hooks::hold_user_mouse(true);
        Hold
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        super::hooks::hold_user_mouse(false);
    }
}

/// The user's position to return to: the one saved by an earlier hover, else where it is now.
fn home() -> (i32, i32) {
    BORROW.lock().take().map(|(h, _)| h).unwrap_or_else(cursor_pos)
}

/// A hover / drag keeps the pointer: remember where the user had it.
fn borrow_to(x: i32, y: i32) {
    let mut b = BORROW.lock();
    let h = b.map(|(h, _)| h).unwrap_or_else(cursor_pos);
    *b = Some((h, (x, y)));
}

/// End of a batch: the pointer goes back to the user (unless the user has moved it meanwhile —
/// then it is theirs already).
pub fn give_back() {
    let Some((home, left)) = BORROW.lock().take() else { return };
    let (cx, cy) = cursor_pos();
    if (cx - left.0).abs() <= 2 && (cy - left.1).abs() <= 2 {
        let _ = send(&[move_input(home.0, home.1)]);
    }
}

fn flash(x: i32, y: i32, then: impl FnOnce() -> Result<()>) -> Result<()> {
    let back = home();
    let _hold = Hold::new();
    send(&[move_input(x, y)])?;
    std::thread::sleep(Duration::from_millis(8));
    let r = then();
    // the target gets its down/up before the pointer leaves
    std::thread::sleep(Duration::from_millis(18));
    let _ = send(&[move_input(back.0, back.1)]);
    r
}

fn send(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        let err = unsafe { GetLastError() };
        bail!(
            "SendInput delivered {sent}/{} events (error {err}). The target window may run as administrator \
             (UIPI): start phase as administrator too.",
            inputs.len()
        );
    }
    Ok(())
}

fn key_input(vk: u16, up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if up { KEYEVENTF_KEYUP } else { 0 };
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: INJECT_TAG } },
    }
}

fn unicode_input(unit: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0,
                wScan: unit,
                dwFlags: KEYEVENTF_UNICODE | if up { KEYEVENTF_KEYUP } else { 0 },
                time: 0,
                dwExtraInfo: INJECT_TAG,
            },
        },
    }
}

fn mouse_input(flags: u32, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: INJECT_TAG },
        },
    }
}

fn virtual_screen() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

fn move_input(x: i32, y: i32) -> INPUT {
    let (nx, ny) = normalize_abs(x, y, virtual_screen());
    mouse_input(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, nx, ny, 0)
}

fn button_flags(b: MouseButton) -> (u32, u32) {
    match b {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// A button phase holds down (a drag): the user's mouse stays held back however long it takes.
static PRESSED: AtomicBool = AtomicBool::new(false);

pub fn mouse_move(x: i32, y: i32) -> Result<()> {
    if ghost() {
        borrow_to(x, y);
        if PRESSED.load(Ordering::SeqCst) {
            super::hooks::hold_user_mouse(true);
        }
    }
    send(&[move_input(x, y)])
}

/// Move, let hover states register (menus, web buttons), then click `count` times in one batch.
pub fn click(x: i32, y: i32, button: MouseButton, count: u32, hover_ms: u64) -> Result<()> {
    if ghost() {
        let (down, up) = button_flags(button);
        let mut seq = Vec::with_capacity(6);
        for _ in 0..count.clamp(1, 3) {
            seq.push(mouse_input(down, 0, 0, 0));
            seq.push(mouse_input(up, 0, 0, 0));
        }
        return flash(x, y, || {
            if hover_ms > 8 {
                std::thread::sleep(Duration::from_millis(hover_ms - 8));
            }
            send(&seq)
        });
    }
    send(&[move_input(x, y)])?;
    if hover_ms > 0 {
        std::thread::sleep(Duration::from_millis(hover_ms));
    }
    let (down, up) = button_flags(button);
    let mut seq = Vec::with_capacity(6);
    for _ in 0..count.clamp(1, 3) {
        seq.push(mouse_input(down, 0, 0, 0));
        seq.push(mouse_input(up, 0, 0, 0));
    }
    send(&seq)
}

pub fn mouse_button(button: MouseButton, down: bool) -> Result<()> {
    let (d, u) = button_flags(button);
    if ghost() {
        // a drag / long press: the user's mouse waits until the button is up again
        super::hooks::hold_user_mouse(down);
        PRESSED.store(down, Ordering::SeqCst);
        if down {
            // the user may have moved the mouse since phase put it here: press where phase aimed
            let at = BORROW.lock().map(|(_, l)| l);
            let (x, y) = at.unwrap_or_else(cursor_pos);
            borrow_to(x, y);
            return send(&[move_input(x, y), mouse_input(d, 0, 0, 0)]);
        }
    }
    send(&[mouse_input(if down { d } else { u }, 0, 0, 0)])
}

/// Wheel at (x, y): `dy` > 0 up, `dx` > 0 right, in notches.
pub fn scroll(x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
    if ghost() {
        let mut seq = vec![];
        if dy != 0 {
            seq.push(mouse_input(MOUSEEVENTF_WHEEL, 0, 0, dy * WHEEL_DELTA));
        }
        if dx != 0 {
            seq.push(mouse_input(MOUSEEVENTF_HWHEEL, 0, 0, dx * WHEEL_DELTA));
        }
        return flash(x, y, || send(&seq));
    }
    let mut seq = vec![move_input(x, y)];
    if dy != 0 {
        seq.push(mouse_input(MOUSEEVENTF_WHEEL, 0, 0, dy * WHEEL_DELTA));
    }
    if dx != 0 {
        seq.push(mouse_input(MOUSEEVENTF_HWHEEL, 0, 0, dx * WHEEL_DELTA));
    }
    send(&seq)
}

/// Resolve a single character against the active keyboard layout: (vk, needs shift/ctrl/alt).
fn char_key(c: char) -> Option<(u16, bool, bool, bool)> {
    let mut buf = [0u16; 2];
    let units = c.encode_utf16(&mut buf);
    if units.len() != 1 {
        return None;
    }
    let r = unsafe { VkKeyScanW(units[0]) };
    if r == -1 {
        return None;
    }
    let vk = (r as u16) & 0xFF;
    let st = ((r as u16) >> 8) & 0xFF;
    Some((vk, st & 1 != 0, st & 2 != 0, st & 4 != 0))
}

/// Build the event sequence for one combination.
pub fn combo_inputs(keys_s: &str) -> Result<Vec<INPUT>> {
    let combo = keys::parse_combo(keys_s).map_err(|e| anyhow!(e))?;
    let mut mods: Vec<u16> = combo.mods.iter().map(|m| m.vk()).collect();
    let vk = match combo.key {
        KeyToken::Vk(v) => v,
        KeyToken::Char(c) => match char_key(c) {
            Some((v, shift, ctrl, alt)) => {
                for (need, m) in [(ctrl, Modifier::Ctrl), (alt, Modifier::Alt), (shift, Modifier::Shift)] {
                    if need && !mods.contains(&m.vk()) {
                        mods.push(m.vk());
                    }
                }
                v
            }
            None if combo.mods.is_empty() => {
                // not on this layout: type it as Unicode
                let units = keys::utf16_units(c);
                let mut seq: Vec<INPUT> = units.iter().map(|&u| unicode_input(u, false)).collect();
                seq.extend(units.iter().map(|&u| unicode_input(u, true)));
                return Ok(seq);
            }
            None => bail!("key {c:?} does not exist on the current keyboard layout"),
        },
    };
    let mut seq: Vec<INPUT> = mods.iter().map(|&m| key_input(m, false)).collect();
    seq.push(key_input(vk, false));
    seq.push(key_input(vk, true));
    seq.extend(mods.iter().rev().map(|&m| key_input(m, true)));
    Ok(seq)
}

/// Virtual key for one key name ("ctrl", "shift", "a", "f5", "enter" …).
fn vk_for(name: &str) -> Result<u16> {
    let n = name.trim().to_ascii_lowercase();
    if let Some(m) = keys::modifier(&n) {
        return Ok(m.vk());
    }
    if let Some(v) = keys::named_vk(&n) {
        return Ok(v);
    }
    let mut it = n.chars();
    if let (Some(c), None) = (it.next(), it.next()) {
        if let Some((v, _, _, _)) = char_key(c) {
            return Ok(v);
        }
    }
    bail!("unknown key {name:?}")
}

/// Press (keep down) or release one key.
pub fn key_event(name: &str, up: bool) -> Result<()> {
    let vk = vk_for(name)?;
    send(&[key_input(vk, up)])
}

/// Wheel at (x, y) in raw WHEEL_DELTA units (120 = one notch; smaller values for precise scrolling).
pub fn wheel(x: i32, y: i32, dx: i32, dy: i32) -> Result<()> {
    if ghost() {
        let mut seq = vec![];
        if dy != 0 {
            seq.push(mouse_input(MOUSEEVENTF_WHEEL, 0, 0, dy));
        }
        if dx != 0 {
            seq.push(mouse_input(MOUSEEVENTF_HWHEEL, 0, 0, dx));
        }
        return flash(x, y, || send(&seq));
    }
    let mut seq = vec![move_input(x, y)];
    if dy != 0 {
        seq.push(mouse_input(MOUSEEVENTF_WHEEL, 0, 0, dy));
    }
    if dx != 0 {
        seq.push(mouse_input(MOUSEEVENTF_HWHEEL, 0, 0, dx));
    }
    send(&seq)
}

pub fn key_combo(keys_s: &str) -> Result<()> {
    let seq = combo_inputs(keys_s)?;
    send(&seq)
}

/// Unicode typing: '\n' → Enter, '\t' → Tab, others KEYEVENTF_UNICODE (surrogate pairs OK).
pub fn type_keys(text: &str) -> Result<()> {
    const CHUNK: usize = 128; // events per SendInput call
    let mut batch: Vec<INPUT> = Vec::with_capacity(CHUNK + 4);
    let text = text.replace("\r\n", "\n");
    for c in text.chars() {
        match c {
            '\n' => {
                batch.push(key_input(keys::vk::RETURN, false));
                batch.push(key_input(keys::vk::RETURN, true));
            }
            '\t' => {
                batch.push(key_input(keys::vk::TAB, false));
                batch.push(key_input(keys::vk::TAB, true));
            }
            '\r' => {}
            _ => {
                let units = keys::utf16_units(c);
                for &u in &units {
                    batch.push(unicode_input(u, false));
                }
                for &u in &units {
                    batch.push(unicode_input(u, true));
                }
            }
        }
        if batch.len() >= CHUNK {
            send(&batch)?;
            batch.clear();
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    send(&batch)
}

/// Release modifiers that are physically or logically stuck down.
pub fn release_modifiers() {
    use keys::vk::*;
    let seq: Vec<INPUT> = [LSHIFT, RSHIFT, LCONTROL, RCONTROL, LMENU, RMENU, LWIN, RWIN]
        .into_iter()
        .filter(|&v| unsafe { GetAsyncKeyState(v as i32) } as u16 & 0x8000 != 0)
        .map(|v| key_input(v, true))
        .collect();
    let _ = send(&seq);
}
