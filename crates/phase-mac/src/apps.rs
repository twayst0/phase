//! Installed applications, starting them, opening files and addresses.

use crate::sys;
use anyhow::{anyhow, bail, Result};
use block2::RcBlock;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration};
use objc2_foundation::{NSError, NSFileManager, NSString, NSURL};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const AGAIN: Duration = Duration::from_secs(30);

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Folders apps live in, and how deep to look.
fn places() -> Vec<(PathBuf, usize)> {
    vec![
        (PathBuf::from("/Applications"), 2),
        (home().join("Applications"), 2),
        (PathBuf::from("/System/Applications"), 1),
        (PathBuf::from("/System/Cryptexes/App/System/Applications"), 0), // Safari
    ]
}

fn collect(dir: &Path, deep: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for f in rd.flatten() {
        let p = f.path();
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("app")) {
            out.push(p);
        } else if deep > 0 && p.is_dir() && !f.file_name().to_string_lossy().starts_with('.') {
            collect(&p, deep - 1, out);
        }
    }
}

/// (name, path of the bundle): the name of its file and, when it has another one, the name the
/// Finder shows in the user's language ("Takvim" for Calendar).
pub fn apps() -> Vec<(String, String)> {
    static SEEN: Mutex<Option<(Instant, Vec<(String, String)>)>> = Mutex::new(None);
    if let Some((at, v)) = SEEN.lock().as_ref() {
        if at.elapsed() < AGAIN {
            return v.clone();
        }
    }
    let mut paths = Vec::new();
    for (d, deep) in places() {
        collect(&d, deep, &mut paths);
    }
    paths.push(PathBuf::from("/System/Library/CoreServices/Finder.app"));
    let mut out: Vec<(String, String)> = Vec::new();
    autoreleasepool(|_| {
        let fm = NSFileManager::defaultManager();
        for p in &paths {
            let id = p.to_string_lossy().to_string();
            let file = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let shown = fm.displayNameAtPath(&NSString::from_str(&id)).to_string();
            let shown = shown.trim_end_matches(".app").to_string();
            if !shown.is_empty() && !shown.eq_ignore_ascii_case(&file) {
                out.push((shown, id.clone()));
            }
            out.push((file, id));
        }
    });
    out.sort_by_key(|a| a.0.to_lowercase());
    out.dedup();
    *SEEN.lock() = Some((Instant::now(), out.clone()));
    out
}

/// Start an app (or bring it to the front when it runs already).
pub fn launch(path: &str) -> Result<()> {
    if !Path::new(path).is_dir() {
        bail!("there is no app at {path}");
    }
    let (tx, rx) = channel::<Option<String>>();
    autoreleasepool(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path));
        let conf = NSWorkspaceOpenConfiguration::configuration();
        conf.setActivates(true);
        let done = RcBlock::new(move |_: *mut NSRunningApplication, e: *mut NSError| {
            let _ = tx.send(unsafe { e.as_ref() }.map(|e| e.localizedDescription().to_string()));
        });
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(&url, &conf, Some(&done));
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(None) | Err(_) => Ok(()), // (still starting: a large app, a question of Gatekeeper's)
        Ok(Some(e)) => Err(anyhow!("{path} could not be started: {e}")),
    }
}

/// "https://…", "mailto:…", "spotify:…": it has a scheme (a path like "C:\…" does not count).
fn is_url(t: &str) -> bool {
    let Some((s, _)) = t.split_once(':') else { return false };
    s.len() > 1 && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

/// An address, a file, a folder or the name of an app.
pub fn open(target: &str) -> Result<()> {
    let t = target.trim();
    if t.is_empty() {
        bail!("nothing to open");
    }
    let path = match t.strip_prefix("~/") {
        Some(r) => home().join(r),
        None if t == "~" => home(),
        None => PathBuf::from(t),
    };
    if !(path.is_absolute() && path.exists()) && !is_url(t) {
        let want = t.trim_end_matches(".app").trim_end_matches(".exe").to_lowercase();
        let Some((_, id)) = apps().into_iter().find(|(n, _)| n.to_lowercase() == want) else { bail!("could not find {target:?}") };
        return launch(&id);
    }
    if path.is_absolute() && path.extension().is_some_and(|e| e == "app") {
        return launch(&path.to_string_lossy());
    }
    let ok = autoreleasepool(|_| {
        let url = if path.is_absolute() { Some(NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))) } else { NSURL::URLWithString(&NSString::from_str(t)) };
        url.map(|u| NSWorkspace::sharedWorkspace().openURL(&u))
    });
    match ok {
        Some(true) => Ok(()),
        Some(false) => bail!("nothing opens {target:?}"),
        None => bail!("this is no address: {target:?}"),
    }
}

pub fn has_url_handler(scheme: &str) -> bool {
    let s = scheme.trim().trim_end_matches(':');
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return false;
    }
    autoreleasepool(|_| NSURL::URLWithString(&NSString::from_str(&format!("{s}://x"))).is_some_and(|u| NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&u).is_some()))
}

pub fn pictures_dir() -> Option<PathBuf> {
    Some(home().join("Pictures")).filter(|p| p.is_dir())
}

/// Finder, Dock and the menu bar need the list warm, not the first command.
pub fn warm() {
    let _ = std::thread::Builder::new().name("phase-apps".into()).spawn(|| {
        let n = apps().len();
        log::debug!("{n} names of apps, {} ms after the start", sys::ms());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_an_address() {
        assert!(is_url("https://github.com") && is_url("mailto:a@example.com") && is_url("x-apple.systempreferences:com.apple.x"));
        assert!(!is_url("TextEdit") && !is_url("/tmp/a:b") && !is_url("C:\\x"));
    }
}
