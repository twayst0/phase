//! Processes, volume, battery, clock, lock.

use anyhow::{bail, Result};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut, NonNull};

// ───────────────────────────── processes ─────────────────────────────

/// (parent, start time in µs)
fn about(pid: i32) -> Option<(i32, u64)> {
    let mut i: libc::proc_bsdinfo = unsafe { zeroed() };
    let n = size_of::<libc::proc_bsdinfo>() as i32;
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut i as *mut _ as *mut c_void, n) };
    (got == n).then_some((i.pbi_ppid as i32, i.pbi_start_tvsec * 1_000_000 + i.pbi_start_tvusec))
}

pub fn process_name(pid: i32) -> String {
    let mut buf = [0u8; 128];
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    String::from_utf8_lossy(&buf[..n.clamp(0, buf.len() as i32) as usize]).to_string()
}

fn all_pids() -> Vec<i32> {
    let n = unsafe { libc::proc_listallpids(null_mut(), 0) };
    let mut v = vec![0i32; n.max(0) as usize + 64];
    let n = unsafe { libc::proc_listallpids(v.as_mut_ptr() as *mut c_void, (v.len() * size_of::<i32>()) as i32) };
    v.truncate(n.max(0) as usize);
    v
}

/// End `pid` and everything it started, the parent first (it must not start another one). A
/// process older than its "parent" only has a reused number and is left alone.
pub fn kill_tree(pid: u32) -> bool {
    let pid = pid as i32;
    if pid <= 1 || pid == std::process::id() as i32 {
        return false;
    }
    let Some((_, born)) = about(pid) else { return false };
    let all: Vec<(i32, i32, u64)> = all_pids().into_iter().filter_map(|p| about(p).map(|(pp, t)| (p, pp, t))).collect();
    let mut seen: HashSet<i32> = HashSet::from([pid, std::process::id() as i32]);
    let (mut todo, mut found) = (vec![(pid, born)], vec![]);
    while let Some((parent, t)) = todo.pop() {
        for (c, _, b) in all.iter().filter(|(c, pp, b)| *pp == parent && *b >= t && *c > 1) {
            if seen.insert(*c) {
                todo.push((*c, *b));
                found.push(*c);
            }
        }
    }
    let ok = unsafe { libc::kill(pid, libc::SIGKILL) } == 0;
    for c in found {
        unsafe { libc::kill(c, libc::SIGKILL) };
    }
    ok
}

/// Below normal = macOS's background class: the slow cores, and room for everybody else. (`nice`
/// would not do: without root there is no way back.)
pub fn set_priority(pid: u32, normal: bool) {
    const PRIO_DARWIN_PROCESS: i32 = 4;
    const PRIO_DARWIN_BG: i32 = 0x1000;
    if pid != 0 {
        unsafe { libc::setpriority(PRIO_DARWIN_PROCESS, pid, if normal { 0 } else { PRIO_DARWIN_BG }) };
    }
}

// ───────────────────────────── volume ─────────────────────────────

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyData(id: u32, a: *const Address, qualifier: u32, q: *const c_void, size: *mut u32, data: *mut c_void) -> i32;
    fn AudioObjectSetPropertyData(id: u32, a: *const Address, qualifier: u32, q: *const c_void, size: u32, data: *const c_void) -> i32;
    fn AudioObjectHasProperty(id: u32, a: *const Address) -> u8;
}

const fn four(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const OUTPUT: u32 = four(b"outp");

fn output_device() -> Option<u32> {
    let a = Address { selector: four(b"dOut"), scope: four(b"glob"), element: 0 };
    let (mut id, mut n) = (0u32, 4u32);
    let e = unsafe { AudioObjectGetPropertyData(1, &a, 0, null(), &mut n, &mut id as *mut u32 as *mut c_void) };
    (e == 0 && id != 0).then_some(id)
}

/// The controls that together are "the volume" of a device: the one of the menu bar, a master, or
/// one per channel.
fn controls(dev: u32) -> Vec<Address> {
    let has = |a: &Address| unsafe { AudioObjectHasProperty(dev, a) } != 0;
    for a in [Address { selector: four(b"vmvc"), scope: OUTPUT, element: 0 }, Address { selector: four(b"volm"), scope: OUTPUT, element: 0 }] {
        if has(&a) {
            return vec![a];
        }
    }
    [1, 2].into_iter().map(|element| Address { selector: four(b"volm"), scope: OUTPUT, element }).filter(has).collect()
}

pub fn volume() -> Option<u8> {
    let dev = output_device()?;
    let mute = Address { selector: four(b"mute"), scope: OUTPUT, element: 0 };
    let (mut m, mut n) = (0u32, 4u32);
    if unsafe { AudioObjectGetPropertyData(dev, &mute, 0, null(), &mut n, &mut m as *mut u32 as *mut c_void) } == 0 && m != 0 {
        return Some(0);
    }
    let all: Vec<f32> = controls(dev)
        .iter()
        .filter_map(|a| {
            let (mut v, mut n) = (0f32, 4u32);
            let e = unsafe { AudioObjectGetPropertyData(dev, a, 0, null(), &mut n, &mut v as *mut f32 as *mut c_void) };
            (e == 0).then_some(v)
        })
        .collect();
    let max = all.into_iter().fold(None, |a: Option<f32>, v| Some(a.map_or(v, |a| a.max(v))))?;
    Some((max * 100.0).round().clamp(0.0, 100.0) as u8)
}

pub fn set_volume(pct: u8) -> Result<()> {
    let Some(dev) = output_device() else { bail!("there is no sound output") };
    let v = pct.min(100) as f32 / 100.0;
    let done = controls(dev).iter().filter(|a| unsafe { AudioObjectSetPropertyData(dev, *a, 0, null(), 4, &v as *const f32 as *const c_void) } == 0).count();
    if done == 0 {
        bail!("this output has no volume of its own (a monitor or an amplifier sets it)");
    }
    let mute = Address { selector: four(b"mute"), scope: OUTPUT, element: 0 };
    let off = (pct == 0) as u32;
    unsafe { AudioObjectSetPropertyData(dev, &mute, 0, null(), 4, &off as *const u32 as *const c_void) };
    Ok(())
}

// ───────────────────────────── battery ─────────────────────────────

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *const CFType;
    fn IOPSCopyPowerSourcesList(blob: *const CFType) -> *const CFArray;
    fn IOPSGetPowerSourceDescription(blob: *const CFType, source: *const CFType) -> *const CFDictionary;
}

/// (percent, plugged in)
pub fn battery() -> Option<(u8, bool)> {
    unsafe {
        let blob = CFRetained::from_raw(NonNull::new(IOPSCopyPowerSourcesInfo() as *mut CFType)?);
        let list = CFRetained::from_raw(NonNull::new(IOPSCopyPowerSourcesList(&*blob) as *mut CFArray)?);
        let list: &CFArray<CFType> = list.cast_unchecked();
        list.iter().find_map(|s| {
            let d = IOPSGetPowerSourceDescription(&*blob, &*s).as_ref()?;
            let d: &CFDictionary<CFString, CFType> = d.cast_unchecked();
            let get = |k: &'static str| d.get(&CFString::from_static_str(k));
            let text = |k| get(k).and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string())).unwrap_or_default();
            let num = |k| get(k).and_then(|v| v.downcast_ref::<CFNumber>().and_then(|n| n.as_i64())).unwrap_or(0);
            if text("Type") != "InternalBattery" || get("Is Present").is_some_and(|v| v.downcast_ref::<CFBoolean>().is_some_and(|b| !b.as_bool())) {
                return None; // a mouse has a battery, too
            }
            let max = num("Max Capacity").max(1);
            Some(((num("Current Capacity") * 100 / max).clamp(0, 100) as u8, text("Power Source State") == "AC Power"))
        })
    }
}

// ───────────────────────────── the rest ─────────────────────────────

/// (year, month, day, hour, minute, second, weekday with 0 = Sunday)
pub fn local_time() -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
    unsafe {
        let now = libc::time(null_mut());
        let mut t: libc::tm = zeroed();
        if libc::localtime_r(&now, &mut t).is_null() {
            return None;
        }
        let n = |v: i32| v.max(0) as u32;
        Some((n(t.tm_year + 1900), n(t.tm_mon + 1), n(t.tm_mday), n(t.tm_hour), n(t.tm_min), n(t.tm_sec), n(t.tm_wday)))
    }
}

pub fn idle_ms() -> Option<u64> {
    // ~0 = any input at all
    let s = CGEventSource::seconds_since_last_event_type(CGEventSourceStateID::HIDSystemState, CGEventType(u32::MAX));
    (s >= 0.0).then_some((s * 1000.0) as u64)
}

pub fn lock_screen() -> Result<()> {
    // what the Apple menu's "Lock Screen" calls; the shortcut may have been changed by the user
    unsafe {
        let lib = libc::dlopen(c"/System/Library/PrivateFrameworks/login.framework/Versions/Current/login".as_ptr(), libc::RTLD_LAZY);
        if !lib.is_null() {
            let f = libc::dlsym(lib, c"SACLockScreenImmediate".as_ptr());
            if !f.is_null() {
                let f: extern "C" fn() -> i32 = std::mem::transmute(f);
                if f() == 0 {
                    return Ok(());
                }
            }
        }
    }
    crate::input::key_combo("ctrl+cmd+q")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_tree_is_ended_with_its_children() {
        let mut c = std::process::Command::new("/bin/sh").args(["-c", "sleep 60 & sleep 60"]).spawn().unwrap();
        let t0 = Instant::now();
        let kids = loop {
            let k: Vec<i32> = all_pids().into_iter().filter(|p| about(*p).is_some_and(|a| a.0 == c.id() as i32)).collect();
            if k.len() >= 2 || t0.elapsed() > Duration::from_secs(5) {
                break k;
            }
            std::thread::sleep(Duration::from_millis(30));
        };
        assert!(!kids.is_empty());
        assert!(kill_tree(c.id()));
        c.wait().unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(kids.iter().all(|k| process_name(*k) != "sleep"), "nothing is left");
        assert!(!kill_tree(std::process::id()) && !kill_tree(1));
    }

    #[test]
    fn the_clock() {
        let t = local_time().unwrap();
        assert!(t.0 >= 2026 && (1..=12).contains(&t.1) && t.3 < 24 && t.6 < 7);
    }
}
