//! Starting with Windows (v1.8, `app.startup`): one value under the user's own Run key, no
//! administrator, no service, no scheduled task. Task Manager → Startup shows it and can switch it
//! off; that is respected: the switch in the settings then shows "off" until it is turned on there.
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

/// Make Windows do what the setting says. `Some(false)` = the setting has to be turned off.
#[cfg(windows)]
pub fn apply(want: bool, asked: bool) -> Option<bool> {
    if std::env::var_os("PHASE_HOME").is_some() {
        return None; // a test's own home
    }
    let cmd = command(&crate::paths::exe_path());
    let have = reg::read(reg::RUN);
    match decide(want, have.as_deref(), reg::switched_off(), asked, &cmd) {
        Do::Nothing => None,
        Do::Write => {
            let ok = reg::write(&cmd);
            if asked {
                reg::remove(reg::APPROVED);
            }
            log::info!("startup: {} {cmd}", if ok { "phase starts with Windows:" } else { "could not be written:" });
            (!ok).then_some(false)
        }
        Do::Remove => {
            reg::remove(reg::RUN);
            log::info!("startup: phase no longer starts with Windows");
            None
        }
        Do::TurnOff => {
            log::info!("startup: switched off in Task Manager; the setting follows");
            Some(false)
        }
    }
}

#[cfg(windows)]
mod reg {
    use super::NAME;
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ};

    pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    pub const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn read(key: &str) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut n = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(NAME).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(n as usize / 2).min(buf.len())]).trim_end_matches('\0').to_string())
    }

    /// Task Manager keeps its switch in the first byte: odd = off.
    pub fn switched_off() -> bool {
        let mut buf = [0u8; 64];
        let mut n = buf.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w(APPROVED).as_ptr(), w(NAME).as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
        r == 0 && n > 0 && buf[0] & 1 == 1
    }

    pub fn write(v: &str) -> bool {
        let d = w(v);
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w(RUN).as_ptr(), w(NAME).as_ptr(), REG_SZ, d.as_ptr().cast(), (d.len() * 2) as u32) == 0 }
    }

    pub fn remove(key: &str) {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, w(key).as_ptr(), w(NAME).as_ptr()) };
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
