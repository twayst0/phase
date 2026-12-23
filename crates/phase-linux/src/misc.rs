//! Small things the system knows: the time, the battery, the volume, processes, folders.

use anyhow::{bail, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn run(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

/// (year, month, day, hour, minute, second, weekday 0 = Sunday)
pub fn local_time() -> Option<(u32, u32, u32, u32, u32, u32, u32)> {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        Some((tm.tm_year as u32 + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32, tm.tm_wday as u32))
    }
}

/// (percent, plugged in)
pub fn battery() -> Option<(u8, bool)> {
    let mut found = None;
    let mut mains = false;
    for d in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let read = |f: &str| std::fs::read_to_string(d.path().join(f)).unwrap_or_default().trim().to_string();
        match read("type").as_str() {
            // a mouse has a battery, too: "Device"
            "Battery" if read("scope") != "Device" => {
                if let Ok(p) = read("capacity").parse::<u8>() {
                    mains |= matches!(read("status").as_str(), "Charging" | "Full" | "Not charging");
                    found.get_or_insert(p.min(100));
                }
            }
            "Mains" | "USB" => mains |= read("online") == "1",
            _ => {}
        }
    }
    found.map(|p| (p, mains))
}

/// "Volume: 0.45 [MUTED]" (PipeWire), "… / 45% / …" (PulseAudio)
pub fn parse_volume(s: &str) -> Option<u8> {
    if let Some(v) = s.trim().strip_prefix("Volume: ").and_then(|r| r.split_whitespace().next()).and_then(|n| n.parse::<f64>().ok()) {
        return Some((v * 100.0).round().clamp(0.0, 100.0) as u8);
    }
    s.split('/').find_map(|p| p.trim().strip_suffix('%')?.trim().parse::<u32>().ok()).map(|p| p.min(100) as u8)
}

pub fn volume() -> Option<u8> {
    run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .or_else(|| run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]))
        .and_then(|s| parse_volume(&s))
}

pub fn set_volume(pct: u8) -> Result<()> {
    let p = format!("{}%", pct.min(100));
    if run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &p]).is_some() || run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &p]).is_some() {
        return Ok(());
    }
    bail!("neither PipeWire nor PulseAudio answers")
}

pub fn lock_screen() -> Result<()> {
    if run("loginctl", &["lock-session"]).is_some() || run("xdg-screensaver", &["lock"]).is_some() {
        return Ok(());
    }
    bail!("this desktop cannot be locked from a program")
}

pub fn idle_ms() -> Option<u64> {
    use x11rb::protocol::screensaver::ConnectionExt as _;
    if crate::x::wayland() {
        return None; // the X server does not see what happens over Wayland windows
    }
    let x = crate::x::get()?;
    x.conn.screensaver_query_info(x.root).ok()?.reply().ok().map(|r| r.ms_since_user_input as u64)
}

/// `XDG_PICTURES_DIR="$HOME/Resimler"` in user-dirs.dirs
pub fn user_dir(text: &str, key: &str, home: &str) -> Option<PathBuf> {
    let l = text.lines().find_map(|l| l.trim().strip_prefix(key)?.trim().strip_prefix('='))?;
    let p = l.trim().trim_matches('"').replace("$HOME", home);
    (p.starts_with('/') && p.trim_end_matches('/') != home.trim_end_matches('/')).then(|| PathBuf::from(p))
}

pub fn pictures_dir() -> Option<PathBuf> {
    let home = crate::apps::home();
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let text = std::fs::read_to_string(cfg.join("user-dirs.dirs")).unwrap_or_default();
    Some(user_dir(&text, "XDG_PICTURES_DIR", &home.to_string_lossy()).unwrap_or_else(|| home.join("Pictures")))
}

/// (pid, parent) of every process.
fn table() -> Vec<(i32, i32)> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
    rd.flatten()
        .filter_map(|e| {
            let pid: i32 = e.file_name().to_string_lossy().parse().ok()?;
            let stat = std::fs::read_to_string(e.path().join("stat")).ok()?;
            Some((pid, parent_of(&stat)?))
        })
        .collect()
}

/// The name in `/proc/<pid>/stat` is in brackets and may hold anything, brackets too.
pub fn parent_of(stat: &str) -> Option<i32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// Did `pid`, or somebody it started, start this one?
pub fn is_child_of(child: u32, pid: u32) -> bool {
    let mut p = child as i32;
    for _ in 0..12 {
        match std::fs::read_to_string(format!("/proc/{p}/stat")).ok().and_then(|s| parent_of(&s)) {
            Some(q) if q == pid as i32 => return true,
            Some(q) if q > 1 => p = q,
            _ => return false,
        }
    }
    false
}

/// End a process and everything it started, the parent first (it must not start another one).
pub fn kill_tree(pid: u32) -> bool {
    let me = std::process::id();
    if pid <= 1 || pid == me {
        return false;
    }
    let all = table();
    let mut found = vec![pid as i32];
    let mut i = 0;
    while i < found.len() {
        let p = found[i];
        found.extend(all.iter().filter(|(c, q)| *q == p && *c != me as i32).map(|(c, _)| *c).filter(|c| !found.contains(c)).collect::<Vec<_>>());
        i += 1;
    }
    let ok = unsafe { libc::kill(pid as i32, libc::SIGKILL) } == 0;
    for p in &found[1..] {
        unsafe { libc::kill(*p, libc::SIGKILL) };
    }
    ok
}

/// Below normal, and back as far as the system lets an ordinary user go back.
pub fn set_priority(pid: u32, normal: bool) {
    if pid != 0 {
        unsafe { libc::setpriority(libc::PRIO_PROCESS, pid, if normal { 0 } else { 5 }) };
    }
}

/// A yes/no question when phase has no bar to ask in. No dialog program: no.
pub fn confirm_box(title: &str, text: &str, timeout_s: u32) -> bool {
    let secs = timeout_s.max(1);
    let mut c = if crate::apps::on_path("zenity").is_some() {
        let mut c = Command::new("zenity");
        c.args(["--question", "--no-markup", "--title", title, "--text", text, "--timeout", &secs.to_string()]);
        c
    } else if crate::apps::on_path("kdialog").is_some() {
        let mut c = Command::new("kdialog");
        c.args(["--title", title, "--yesno", text]);
        c
    } else {
        log::warn!("a question could not be asked (zenity and kdialog are missing): answered with no");
        return false;
    };
    let Ok(mut child) = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if t0.elapsed().as_secs() <= secs as u64 + 1 => std::thread::sleep(std::time::Duration::from_millis(80)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_tools_say() {
        assert_eq!(parse_volume("Volume: 0.45\n"), Some(45));
        assert_eq!(parse_volume("Volume: 1.20 [MUTED]"), Some(100));
        assert_eq!(parse_volume("Volume: front-left: 29491 /  45% / -20.81 dB,   front-right: 29491 /  45% / -20.81 dB"), Some(45));
        assert_eq!(parse_volume("nothing"), None);
        assert_eq!(parent_of("812 (we (ird) name) S 77 812 812 0 -1"), Some(77));
        let t = "# x\nXDG_DESKTOP_DIR=\"$HOME/Masaüstü\"\nXDG_PICTURES_DIR=\"$HOME/Resimler\"\nXDG_VIDEOS_DIR=\"$HOME/\"\n";
        assert_eq!(user_dir(t, "XDG_PICTURES_DIR", "/home/me"), Some("/home/me/Resimler".into()));
        assert_eq!(user_dir(t, "XDG_VIDEOS_DIR", "/home/me"), None, "switched off");
        assert!(local_time().is_some_and(|t| t.0 >= 2026 && t.1 <= 12 && t.6 < 7));
    }

    #[test]
    fn a_process_and_its_children_end() {
        let mut c = Command::new("sh").args(["-c", "sleep 60 & sleep 60"]).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let kids: Vec<i32> = table().into_iter().filter(|(_, p)| *p == c.id() as i32).map(|(k, _)| k).collect();
        assert!(!kids.is_empty());
        assert!(kill_tree(c.id()));
        let _ = c.wait();
        std::thread::sleep(std::time::Duration::from_millis(200));
        let alive = |p: i32| std::fs::read_to_string(format!("/proc/{p}/stat")).is_ok_and(|s| !s.contains(") Z "));
        assert!(!kids.iter().any(|k| alive(*k)));
        assert!(!kill_tree(1) && !kill_tree(std::process::id()));
    }
}
