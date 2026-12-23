//! Installed programs: the desktop entries (`*.desktop`) that menus are made from.

use anyhow::{bail, Context, Result};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Folders with desktop entries, the user's own first (an entry there replaces the system's).
fn dirs() -> Vec<PathBuf> {
    let env = |k: &str, d: &str| std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
    let mut v = vec![PathBuf::from(env("XDG_DATA_HOME", &home().join(".local/share").to_string_lossy()))];
    v.extend(env("XDG_DATA_DIRS", "/usr/local/share:/usr/share").split(':').filter(|p| !p.is_empty()).map(PathBuf::from));
    v.push(home().join(".local/share/flatpak/exports/share"));
    v.push("/var/lib/flatpak/exports/share".into());
    v.push("/var/lib/snapd/desktop".into());
    let mut seen = HashSet::new();
    v.into_iter().map(|p| p.join("applications")).filter(|p| seen.insert(p.clone())).collect()
}

#[derive(Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    /// the name in the user's language, if the entry has one
    pub local: String,
    pub exec: String,
    pub terminal: bool,
}

/// None: not a program for the menu.
pub fn parse(text: &str, lang: &str, desktop: &str) -> Option<Entry> {
    let mut kv: HashMap<&str, &str> = HashMap::new();
    let mut on = false;
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            // actions ("New private window") have sections of their own
            on = l == "[Desktop Entry]";
        } else if on && !l.starts_with('#') {
            if let Some((k, v)) = l.split_once('=') {
                kv.entry(k.trim()).or_insert(v.trim());
            }
        }
    }
    let yes = |k: &str| kv.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let here = |k: &str| kv.get(k).map(|v| v.split(';').any(|d| !d.is_empty() && desktop.split(':').any(|x| x.eq_ignore_ascii_case(d))));
    if kv.get("Type").is_some_and(|t| *t != "Application") || yes("NoDisplay") || yes("Hidden") || here("OnlyShowIn") == Some(false) || here("NotShowIn") == Some(true) {
        return None;
    }
    let name = kv.get("Name").copied().unwrap_or("").to_string();
    let exec = kv.get("Exec").copied().unwrap_or("").to_string();
    if name.is_empty() || (exec.is_empty() && !yes("DBusActivatable")) {
        return None;
    }
    // "tr_TR.UTF-8" → Name[tr_TR], Name[tr]
    let full = lang.split(['.', '@']).next().unwrap_or("");
    let short = full.split('_').next().unwrap_or("");
    let local = [full, short].iter().filter(|l| !l.is_empty()).find_map(|l| kv.get(format!("Name[{l}]").as_str())).map(|s| s.to_string()).unwrap_or_default();
    Some(Entry { name, local, exec, terminal: yes("Terminal") })
}

fn lang() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty()).unwrap_or_default()
}

/// (name, path of its desktop entry); a program whose name is translated appears under both.
pub fn list() -> Vec<(String, String)> {
    let (lang, desktop) = (lang(), std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default());
    let mut ids = HashSet::new();
    let mut out = Vec::new();
    for d in dirs() {
        let mut todo = vec![d.clone()];
        while let Some(dir) = todo.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for f in rd.flatten() {
                let p = f.path();
                if p.is_dir() {
                    todo.push(p);
                    continue;
                }
                if p.extension().is_none_or(|e| e != "desktop") {
                    continue;
                }
                let id = p.strip_prefix(&d).unwrap_or(&p).to_string_lossy().replace('/', "-");
                if !ids.insert(id) {
                    continue; // the user's own entry was first
                }
                let Some(e) = std::fs::read_to_string(&p).ok().and_then(|t| parse(&t, &lang, &desktop)) else { continue };
                let path = p.to_string_lossy().to_string();
                if !e.local.is_empty() && e.local != e.name {
                    out.push((e.local, path.clone()));
                }
                out.push((e.name, path));
            }
        }
    }
    out.sort();
    out
}

/// `Exec=` → program and arguments: quotes undone, the places for files left out.
pub fn split_exec(exec: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut it = exec.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => cur.extend(it.next()),
            '%' => match it.next() {
                Some('%') => cur.push('%'),
                _ => {}
            },
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() || any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

pub fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|f| f.is_file()))
}

/// Start something that lives on without phase, with nothing of phase's attached.
pub fn detach(mut c: Command) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // phase itself runs on XWayland; that is no reason for others to
    c.env_remove("GDK_BACKEND").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn().with_context(|| format!("cannot start {:?}", c.get_program()))?;
    // collect it when it ends (a zombie per started program would pile up over weeks)
    std::thread::Builder::new().name("phase-child".into()).spawn(move || {
        let _ = child.wait();
    })?;
    Ok(())
}

pub fn launch(id: &str) -> Result<()> {
    let p = Path::new(id);
    if p.extension().is_none_or(|e| e != "desktop") || !p.is_file() {
        bail!("no such program: {id}");
    }
    // gio knows D-Bus activation and terminals
    if let Some(gio) = on_path("gio") {
        let mut c = Command::new(gio);
        c.arg("launch").arg(p);
        return detach(c);
    }
    let e = parse(&std::fs::read_to_string(p)?, "", "").context("not a program")?;
    let argv = split_exec(&e.exec);
    let (first, rest) = argv.split_first().context("the entry names no program")?;
    let mut c = match e.terminal.then(|| ["xdg-terminal-exec", "x-terminal-emulator"].iter().find_map(|t| on_path(t))).flatten() {
        Some(t) => {
            let mut c = Command::new(t);
            c.arg("-e").arg(first);
            c
        }
        None => Command::new(first),
    };
    c.args(rest);
    detach(c)
}

pub fn open(target: &str) -> Result<()> {
    let t = target.trim();
    if t.is_empty() {
        bail!("nothing to open");
    }
    // a program by its name ("gedit"), else whatever the desktop opens this with
    let looks_like_a_name = !t.contains(['/', ':', '.', ' ']);
    if let Some(exe) = looks_like_a_name.then(|| on_path(t)).flatten() {
        return detach(Command::new(exe));
    }
    let t = match t.strip_prefix("~/") {
        Some(r) => home().join(r).to_string_lossy().to_string(),
        None => t.to_string(),
    };
    let url = t.split_once(':').is_some_and(|(s, _)| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    if !url && !Path::new(&t).exists() {
        bail!("could not find {target:?}");
    }
    let tool = ["xdg-open", "gio"].iter().find_map(|n| on_path(n).map(|p| (*n, p))).context("xdg-open is missing (package xdg-utils)")?;
    let mut c = Command::new(tool.1);
    if tool.0 == "gio" {
        c.arg("open");
    }
    c.arg(&t);
    detach(c)
}

pub fn has_url_handler(scheme: &str) -> bool {
    let s = scheme.trim().trim_end_matches(':');
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return false;
    }
    Command::new("xdg-mime")
        .args(["query", "default", &format!("x-scheme-handler/{s}")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIREFOX: &str = "[Desktop Entry]\nType=Application\nName=Files\nName[tr]=Dosyalar\nName[de]=Dateien\nExec=nautilus --new-window %U\n# x\n[Desktop Action new]\nName=New Window\nExec=other\n";

    #[test]
    fn desktop_entries() {
        let e = parse(FIREFOX, "tr_TR.UTF-8", "GNOME").unwrap();
        assert_eq!((e.name.as_str(), e.local.as_str(), e.exec.as_str()), ("Files", "Dosyalar", "nautilus --new-window %U"));
        assert_eq!(parse(FIREFOX, "C", "").unwrap().local, "");
        let with = |l: &str| format!("[Desktop Entry]\nName=X\nExec=x\n{l}\n");
        assert!(parse(&with("NoDisplay=true"), "", "").is_none());
        assert!(parse(&with("Type=Link"), "", "").is_none());
        assert!(parse(&with("OnlyShowIn=KDE;"), "", "ubuntu:GNOME").is_none());
        assert!(parse(&with("OnlyShowIn=GNOME;Unity;"), "", "ubuntu:GNOME").is_some());
        assert!(parse(&with("NotShowIn=GNOME;"), "", "ubuntu:GNOME").is_none());
        assert!(parse("[Desktop Entry]\nName=X\n", "", "").is_none(), "nothing to start");
    }

    #[test]
    fn command_lines() {
        assert_eq!(split_exec("nautilus --new-window %U"), ["nautilus", "--new-window"]);
        assert_eq!(split_exec(r#""/opt/My App/app" --x="a b" %f 100%%"#), ["/opt/My App/app", "--x=a b", "100%"]);
        assert_eq!(split_exec(r#"sh -c "echo \"hi\"""#), ["sh", "-c", "echo \"hi\""]);
    }
}
