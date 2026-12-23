//! Starting when the user signs in (v1.8, `app.startup`), without administrator, service or
//! scheduled task. Windows: one value under the user's own Run key; Task Manager → Startup shows it
//! and can switch it off. Linux: a desktop entry in `~/.config/autostart`, which the desktops'
//! settings show and can switch off. macOS: a file in `~/Library/LaunchAgents`. Switched off there
//! is respected: the switch in phase's settings then shows "off" until it is turned on in phase.
//!
//! phase puts the value right at every start (the folder may have been moved), and only the bar
//! does: `phase.exe mcp`, the CLI and the tests never touch it.

use std::path::{Path, PathBuf};

pub const NAME: &str = "phase";
pub const FLAG: &str = "--startup";

/// What Windows runs: the installed name even when an update runs under its download name.
pub fn command(exe: &Path) -> String {
    let named = |n: &str| exe.with_file_name(n);
    let name = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let exe: PathBuf = if name.starts_with("phase-") && named("phase.exe").is_file() { named("phase.exe") } else { exe.to_path_buf() };
    format!("\"{}\" {FLAG}", exe.display())
}

/// A value of ours (somebody else's program may be called phase, too).
fn ours(v: &str) -> bool {
    v.trim_end().ends_with(FLAG)
}

#[derive(Debug, PartialEq)]
pub enum Do {
    Nothing,
    Write,
    Remove,
    /// it was switched off in Task Manager: the setting follows
    TurnOff,
}

/// `want`: the setting. `have`: the value there is. `off`: Task Manager says disabled.
/// `asked`: the user has just moved the switch.
pub fn decide(want: bool, have: Option<&str>, off: bool, asked: bool, cmd: &str) -> Do {
    match (want, have) {
        (_, Some(v)) if !ours(v) => Do::Nothing,
        (true, Some(_)) if off && !asked => Do::TurnOff,
        (true, Some(v)) if v == cmd && !off => Do::Nothing,
        (true, _) => Do::Write,
        (false, Some(_)) => Do::Remove,
        (false, None) => Do::Nothing,
    }
}

/// Make the system do what the setting says. `Some(false)` = the setting has to be turned off.
pub fn apply(want: bool, asked: bool) -> Option<bool> {
    if std::env::var_os("PHASE_HOME").is_some() {
        return None; // a test's own home
    }
    let cmd = command(&crate::paths::exe_path());
    let have = store::read();
    match decide(want, have.as_deref(), store::switched_off(), asked, &cmd) {
        Do::Nothing => None,
        Do::Write => {
            let ok = store::write(&cmd, asked);
            log::info!("startup: {} {cmd}", if ok { "phase starts at sign-in:" } else { "could not be written:" });
            (!ok).then_some(false)
        }
        Do::Remove => {
            store::remove();
            log::info!("startup: phase no longer starts at sign-in");
            None
        }
        Do::TurnOff => {
            log::info!("startup: switched off in the system's settings; the setting follows");
            Some(false)
        }
    }
}

#[cfg(windows)]
mod store {
    use super::NAME;
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn read() -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut n = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(NAME).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).min(buf.len())]).trim_end_matches('\0').to_string())
    }

    /// Task Manager keeps its switch in the first byte: odd = off.
    pub fn switched_off() -> bool {
        let mut buf = [0u8; 64];
        let mut n = buf.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(APPROVED).as_ptr(), w(NAME).as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
        r == 0 && n > 0 && buf[0] & 1 == 1
    }

    /// `asked`: the user has just switched it on in phase: Task Manager's "off" goes.
    pub fn write(v: &str, asked: bool) -> bool {
        if asked {
            delete(APPROVED);
        }
        let d = w(v);
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(NAME).as_ptr(), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) == 0 }
    }

    pub fn remove() {
        delete(RUN);
    }

    fn delete(key: &str) {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(NAME).as_ptr()) };
    }
}

/// `~/.config/autostart/phase.desktop`
#[cfg(target_os = "linux")]
mod store {
    use std::path::PathBuf;

    fn file() -> PathBuf {
        let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        cfg.unwrap_or_else(|| crate::paths::home().join(".config")).join("autostart").join("phase.desktop")
    }

    fn value(key: &str) -> Option<String> {
        let t = std::fs::read_to_string(file()).ok()?;
        t.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(|v| v.trim().to_string()))
    }

    pub fn read() -> Option<String> {
        value("Exec")
    }

    pub fn switched_off() -> bool {
        value("Hidden").is_some_and(|v| v == "true") || value("X-GNOME-Autostart-enabled").is_some_and(|v| v == "false")
    }

    pub fn write(cmd: &str, _asked: bool) -> bool {
        let f = file();
        let _ = f.parent().map(std::fs::create_dir_all);
        std::fs::write(f, format!("[Desktop Entry]\nType=Application\nName=phase\nExec={cmd}\nIcon=phase\nX-GNOME-Autostart-enabled=true\n")).is_ok()
    }

    pub fn remove() {
        let _ = std::fs::remove_file(file());
    }
}

/// `~/Library/LaunchAgents/io.github.twayst0.phase.plist`
#[cfg(target_os = "macos")]
mod store {
    use std::path::PathBuf;

    const ID: &str = "io.github.twayst0.phase";

    fn file() -> PathBuf {
        crate::paths::home().join("Library/LaunchAgents").join(format!("{ID}.plist"))
    }

    /// The program in it, as [`super::command`] writes it.
    pub fn read() -> Option<String> {
        let t = std::fs::read_to_string(file()).ok()?;
        let args: Vec<String> = t
            .split("<string>")
            .skip(1)
            .filter_map(|p| p.split("</string>").next())
            .map(|a| a.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
            .collect();
        let exe = args.get(1)?;
        Some(format!("\"{exe}\" {}", args.get(2)?))
    }

    /// System Settings → General → Login Items keeps its switch to itself.
    pub fn switched_off() -> bool {
        false
    }

    pub fn write(cmd: &str, _asked: bool) -> bool {
        let exe = cmd.trim_end().trim_end_matches(super::FLAG).trim().trim_matches('"').replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let f = file();
        let _ = f.parent().map(std::fs::create_dir_all);
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\"><dict>\n<key>Label</key><string>{ID}</string>\n<key>ProgramArguments</key><array><string>{exe}</string><string>{}</string></array>\n\
             <key>RunAtLoad</key><true/>\n<key>ProcessType</key><string>Interactive</string>\n</dict></plist>\n",
            super::FLAG
        );
        std::fs::write(f, body).is_ok()
    }

    pub fn remove() {
        let _ = std::fs::remove_file(file());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_done_with_the_run_value() {
        let c = "\"D:\\Apps\\phase\\phase.exe\" --startup";
        // the first start after the update, and every one after it
        assert_eq!(decide(true, None, false, false, c), Do::Write);
        assert_eq!(decide(true, Some(c), false, false, c), Do::Nothing);
        // the folder was moved
        assert_eq!(decide(true, Some("\"C:\\old\\phase.exe\" --startup"), false, false, c), Do::Write);
        // switched off in Task Manager: respected … until the user turns it on in phase
        assert_eq!(decide(true, Some(c), true, false, c), Do::TurnOff);
        assert_eq!(decide(true, Some(c), true, true, c), Do::Write);
        assert_eq!(decide(false, Some(c), false, true, c), Do::Remove);
        assert_eq!(decide(false, None, false, false, c), Do::Nothing);
        // another program of that name
        assert_eq!(decide(true, Some("C:\\Phase Audio\\phase.exe"), false, false, c), Do::Nothing);
        assert_eq!(decide(false, Some("C:\\Phase Audio\\phase.exe"), false, true, c), Do::Nothing);
    }

    /// Linux and macOS keep it in a file of their own.
    #[cfg(unix)]
    #[test]
    fn the_file_says_what_was_written() {
        let home = std::env::temp_dir().join(format!("phase-login-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let before = (std::env::var_os("HOME"), std::env::var_os("XDG_CONFIG_HOME"));
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", home.join("cfg"));
        let c = command(Path::new("/opt/my apps & co/phase"));
        assert_eq!(store::read(), None);
        assert!(store::write(&c, true));
        assert_eq!((store::read().as_deref(), store::switched_off()), (Some(c.as_str()), false));
        store::remove();
        assert_eq!(store::read(), None);
        for (k, v) in [("HOME", before.0), ("XDG_CONFIG_HOME", before.1)] {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_installed_name_is_started() {
        let d = std::env::temp_dir().join(format!("phase-autostart-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(command(&d.join("phase-new.exe")), format!("\"{}\" --startup", d.join("phase-new.exe").display()));
        std::fs::write(d.join("phase.exe"), b"").unwrap();
        assert_eq!(command(&d.join("phase-new.exe")), format!("\"{}\" --startup", d.join("phase.exe").display()));
        assert_eq!(command(&d.join("phase.exe")), format!("\"{}\" --startup", d.join("phase.exe").display()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
