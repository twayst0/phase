//! Which desktop phase is at work on, and what is different there.
//!
//! The engine was written on Windows and speaks its language inside: "ctrl+t", "win+d",
//! "explorer". This is the one place that knows what the same thing is on Linux and on a Mac. The
//! system is the backend's ([`phase_types::Backend::name`]), never `cfg!`: the simulated desktop is
//! Windows wherever its tests run, and the other two can be tested anywhere. Only what belongs to
//! the machine's own file system (where logs are, where programs are installed) goes by
//! [`Os::host`].
//!
//! * [`Os::keys`]: one of phase's own shortcuts, as it is pressed here (what an agent or an MCP
//!   client sends is pressed as it is);
//! * [`Os::plain`]: the other way round, for "geri al": what a shortcut that was pressed means;
//! * [`Os::text`]: what an agent is told, without Windows' words in it.

use crate::quick::fold;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Os {
    /// and the simulated desktop
    #[default]
    Windows,
    Linux(De),
    Mac,
}

/// Linux has no shortcut that is the same everywhere: the desktop environment decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum De {
    Gnome,
    /// GNOME with a few shortcuts more
    Ubuntu,
    Kde,
    Cinnamon,
    Xfce,
    Mate,
    #[default]
    Other,
}

impl De {
    /// From `XDG_CURRENT_DESKTOP` ("ubuntu:GNOME", "KDE", "X-Cinnamon").
    pub fn of(v: &str) -> De {
        let v = v.to_lowercase();
        let has = |s: &str| v.split(':').any(|p| p.trim_start_matches("x-") == s);
        if has("ubuntu") {
            De::Ubuntu
        } else if has("gnome") || has("unity") || has("pantheon") || has("budgie") {
            De::Gnome
        } else if has("kde") {
            De::Kde
        } else if has("cinnamon") {
            De::Cinnamon
        } else if has("xfce") {
            De::Xfce
        } else if has("mate") {
            De::Mate
        } else {
            De::Other
        }
    }
}

/// Shortcuts of a Mac that are not simply "cmd instead of ctrl": (as phase says it, as it is there).
const MAC: &[(&str, &str)] = &[
    ("ctrl+tab", "ctrl+tab"),
    ("ctrl+shift+tab", "ctrl+shift+tab"),
    ("alt+left", "cmd+["),
    ("alt+right", "cmd+]"),
    ("f5", "cmd+r"),
    ("f11", "ctrl+cmd+f"),
    ("alt+f4", "cmd+q"),
    ("alt+tab", "cmd+tab"),
    ("home", "cmd+left"),
    ("end", "cmd+right"),
    ("ctrl+home", "cmd+up"),
    ("ctrl+end", "cmd+down"),
    ("ctrl+left", "alt+left"),
    ("ctrl+right", "alt+right"),
    ("ctrl+y", "cmd+shift+z"),
    ("ctrl+add", "cmd+plus"),
    ("ctrl+subtract", "cmd+minus"),
    // "Show Desktop" and Mission Control
    ("win+d", "f11"),
    ("win+tab", "ctrl+up"),
    // a part of the screen, onto the clipboard
    ("win+shift+s", "ctrl+shift+cmd+4"),
    ("shift+delete", "alt+cmd+backspace"),
];

fn modifier(k: &str) -> bool {
    matches!(k, "ctrl" | "alt" | "shift" | "cmd" | "win" | "fn")
}

/// "cmd+shift+t" and "shift+cmd+t" are one shortcut: ctrl, alt, shift, cmd, win, then the key.
fn sorted(k: &str) -> String {
    let rank = |m: &str| ["ctrl", "alt", "shift", "cmd", "win", "fn"].iter().position(|x| *x == m).unwrap_or(9);
    let k = k.to_lowercase();
    let (mut mods, rest): (Vec<&str>, Vec<&str>) = k.split('+').partition(|p| modifier(p));
    mods.sort_by_key(|m| rank(m));
    mods.dedup();
    mods.extend(rest);
    mods.join("+")
}

impl Os {
    /// The desktop behind a backend; `Backend::name`.
    pub fn of(name: &str) -> Os {
        match name {
            "linux" => Os::Linux(De::of(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())),
            "macos" => Os::Mac,
            _ => Os::Windows,
        }
    }

    /// The machine this runs on, for its file system.
    pub fn host() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux(De::Other)
        }
    }

    pub fn windows(self) -> bool {
        self == Os::Windows
    }

    pub fn mac(self) -> bool {
        self == Os::Mac
    }

    /// A shortcut phase presses for the user, as it is on this desktop. None: there is none that
    /// does the same (then phase says so instead of pressing something else).
    pub fn keys(self, k: &str) -> Option<String> {
        let same = || Some(k.to_string());
        match self {
            Os::Windows => same(),
            Os::Linux(de) => {
                let there = match (k, de) {
                    // (each desktop's own defaults; GNOME itself has none, Xfce's changes with its version)
                    ("win+d", De::Mate) => "ctrl+alt+d",
                    ("win+d", De::Ubuntu | De::Kde | De::Cinnamon) => k,
                    // the windows side by side: [`Os::snaps`]
                    ("win+left" | "win+right", De::Gnome | De::Ubuntu | De::Kde | De::Cinnamon) => k,
                    ("win+tab", De::Gnome | De::Ubuntu) => "win",
                    ("win+tab", De::Kde) => "win+w",
                    ("win+tab", De::Cinnamon) => "ctrl+alt+down",
                    ("win+shift+s", De::Gnome | De::Ubuntu) => "printscreen",
                    ("win+shift+s", De::Kde) => "win+shift+printscreen",
                    ("win+shift+s", De::Cinnamon | De::Xfce | De::Mate) => "shift+printscreen",
                    ("win+v", De::Kde) => "win+v",
                    ("win+d" | "win+left" | "win+right" | "win+tab" | "win+shift+s" | "win+v" | "win+e" | "win+i" | "win" | "ctrl+shift+esc" | "ctrl+shift+escape", _) => return None,
                    _ => k,
                };
                Some(there.to_string())
            }
            Os::Mac => {
                if let Some((_, m)) = MAC.iter().find(|(w, _)| *w == k) {
                    return Some(m.to_string());
                }
                let parts: Vec<&str> = k.split('+').collect();
                let key = *parts.last()?;
                if parts.contains(&"win") || k == "ctrl+shift+esc" || k == "ctrl+shift+escape" {
                    return None;
                }
                if parts.contains(&"ctrl") && !modifier(key) {
                    return Some(parts.iter().map(|p| if *p == "ctrl" { "cmd" } else { p }).collect::<Vec<_>>().join("+"));
                }
                same()
            }
        }
    }

    /// What a pressed shortcut is in phase's own words ("cmd+w" → "ctrl+w"). One that means
    /// something else here than on Windows (ctrl+w on a Mac) comes back marked, so that nobody
    /// takes it for the Windows one.
    pub fn plain(self, k: &str) -> String {
        match self {
            Os::Windows => k.to_lowercase(),
            Os::Linux(_) => sorted(k),
            Os::Mac => {
                let s = sorted(k);
                match s.as_str() {
                    "cmd+[" | "cmd+bracketleft" => return "alt+left".into(),
                    "cmd+]" | "cmd+bracketright" => return "alt+right".into(),
                    "shift+cmd+z" => return "ctrl+y".into(),
                    "cmd+plus" | "cmd++" | "cmd+equals" | "cmd+=" | "shift+cmd+plus" | "shift+cmd+=" | "cmd+add" => return "ctrl+add".into(),
                    "cmd+minus" | "cmd+-" | "cmd+subtract" => return "ctrl+subtract".into(),
                    "cmd+space" => return "win".into(),
                    "cmd+backspace" => return "delete".into(),
                    _ => {}
                }
                if let Some((w, _)) = MAC.iter().find(|(_, m)| sorted(m) == s) {
                    return w.to_string();
                }
                let parts: Vec<&str> = s.split('+').collect();
                if parts.contains(&"ctrl") {
                    return format!("mac:{s}");
                }
                if parts.contains(&"cmd") {
                    let mut v: Vec<&str> = parts.iter().filter(|p| **p != "cmd").copied().collect();
                    v.insert(0, "ctrl");
                    return v.join("+");
                }
                s
            }
        }
    }

    /// Does the desktop put a window on one half of the screen by a shortcut? Else phase moves it.
    pub fn snaps(self) -> bool {
        matches!(self, Os::Windows | Os::Linux(De::Gnome | De::Ubuntu | De::Kde | De::Cinnamon))
    }

    // ── words ───────────────────────────────────────────────────────────────────────────────

    /// What an agent is told, for this desktop. On Windows the text itself, untouched.
    pub fn text(self, t: &str) -> String {
        if self.windows() {
            return t.to_string();
        }
        let mac = self.mac();
        let mut s = t.to_string();
        // whole sentences first, then single words
        let both: &[(&str, &str, &str)] = &[
            // (said for Windows, on Linux, on a Mac)
            ("the user's Windows desktop", "the user's Linux desktop", "the user's Mac"),
            ("phase controls this Windows PC", "phase controls this Linux computer", "phase controls this Mac"),
            ("in a web page scroll{x,y of it, direction:\"up\", amount:3, modifiers:[\"ctrl\"]}; in the Photos app the same without modifiers;",
             "in a web page scroll{x,y of it, direction:\"up\", amount:3, modifiers:[\"ctrl\"]}; in a picture viewer the same;",
             "in a web page key{keys:\"cmd+plus\", repeat:3}, in Preview the same;"),
            ("scroll with [\"ctrl\"] zooms at that place", "scroll with [\"ctrl\"] zooms at that place", "to zoom use the key cmd+plus or cmd+minus"),
            ("Files between folders: ctrl+x / ctrl+c, then ctrl+v in the other folder is surer than dragging.",
             "Files between folders: ctrl+x / ctrl+c, then ctrl+v in the other folder is surer than dragging.",
             "Files between folders: cmd+c, then in the other folder cmd+v (copies) or alt+cmd+v (moves) is surer than dragging."),
            ("- Apps: click the taskbar button if it is there, else `launch` with the app's name.",
             "- Apps: `launch` with the app's name; one that is open already comes to the front.",
             "- Apps: `launch` with the app's name; one that is open already comes to the front."),
            ("`via_text` = its taskbar button (the drag waits there until the window comes up)",
             "`via_text` = its button in the dock or panel (the drag waits there until the window comes up)",
             "`via_text` = its icon in the Dock (the drag waits there until the window comes up)"),
            ("e.g. a taskbar button that brings the drop window up", "e.g. a button in the dock or panel that brings the drop window up", "e.g. an icon in the Dock that brings the drop window up"),
            ("(a taskbar button, a folder that opens)", "(a button in the dock or panel, a folder that opens)", "(an icon in the Dock, a folder that opens)"),
            ("open apps from the taskbar or Start (`launch` with the app name)", "open apps with `launch` and their name", "open apps with `launch` and their name"),
            ("phase opens it like a person via Start;", "phase starts it, or brings its window to the front;", "phase starts it, or brings its window to the front;"),
            ("app name to open from Start (e.g. 'notepad')", "name of the app to open (e.g. 'Files')", "name of the app to open (e.g. 'Notes')"),
            ("combo like \"ctrl+l\", \"alt+tab\", \"enter\", \"win\"", "combo like \"ctrl+l\", \"alt+tab\", \"enter\", \"win\" (the Super key)", "combo like \"cmd+l\", \"cmd+tab\", \"enter\" (alt = the Option key)"),
            ("a file that was moved or deleted in Explorer", "a file that was moved or deleted in the file manager", "a file that was moved or deleted in Finder"),
            ("pages → alt+left", "pages → alt+left", "pages → cmd+["),
            ("a page that was opened → alt+left", "a page that was opened → alt+left", "a page that was opened → cmd+["),
            ("to UI Automation", "to the accessibility interface", "to the accessibility interface"),
            ("which UI Automation cannot see into", "which shows nothing of itself to the accessibility interface", "which shows nothing of itself to the accessibility interface"),
            ("UI Automation element", "accessible element", "accessible element"),
            ("UI Automation", "the accessibility interface", "the accessibility interface"),
        ];
        for (w, linux, m) in both {
            if s.contains(w) {
                s = s.replace(w, if mac { m } else { linux });
            }
        }
        if mac {
            // the command key does on a Mac what Ctrl does elsewhere, but for the tabs
            s = s.replace("ctrl+tab", "\u{1}").replace("ctrl+shift+tab", "\u{2}");
            s = s.replace("ctrl+", "cmd+").replace("[\"ctrl\"]", "[\"cmd\"]");
            s = s.replace('\u{1}', "ctrl+tab").replace('\u{2}', "ctrl+shift+tab");
        }
        s
    }

    /// What is different here, for an agent that knows Windows best ("" there). The heading is how
    /// [`Os::told`] finds out which text the rest of a prompt needs.
    pub fn about(self) -> String {
        match self {
            Os::Windows => String::new(),
            Os::Mac => format!(
                "\n{MAC_HEAD}\n\
                 - The command key is the main modifier, written `cmd`: cmd+c, cmd+v, cmd+z, cmd+a, cmd+f, cmd+t, cmd+w, cmd+l. `ctrl` is the Control key and does something else; use it only where a Mac does (ctrl+tab for the next tab). `alt` is Option.\n\
                 - Back and forward in a browser: cmd+[ and cmd+]. Start and end of a page: cmd+up and cmd+down. Full screen: ctrl+cmd+f. Settings of the app in front: cmd+comma.\n\
                 - The menu bar at the top of the screen belongs to the app in front: its commands (File, Edit, View …) are there, not in its window.\n\
                 - Closing a window (cmd+w) leaves the app running; cmd+q quits it.\n\
                 - There is no Start menu and no taskbar. Files are in Finder: shift+cmd+g goes to a folder by its path, enter renames, cmd+down opens, cmd+backspace moves to the Trash.\n\
                 - Apps have their Mac names (Notes, TextEdit, System Settings, Finder, Preview, Safari).\n"
            ),
            Os::Linux(de) => {
                let (name, own) = match de {
                    De::Gnome | De::Ubuntu => ("GNOME", " Pressing `win` alone shows all windows and a search field."),
                    De::Kde => ("KDE Plasma", " Pressing `win` alone opens the application launcher."),
                    De::Cinnamon => ("Cinnamon", " Pressing `win` alone opens the menu."),
                    De::Xfce => ("Xfce", ""),
                    De::Mate => ("MATE", ""),
                    De::Other => ("", ""),
                };
                let on = if name.is_empty() { String::new() } else { format!(" The desktop is {name}.{own}") };
                format!(
                    "\n{LINUX_HEAD}\n\
                     - Shortcuts in apps are the ones you know, with ctrl. `win` is the Super key.{on}\n\
                     - There is no Start menu: `launch` with the app's name starts it. Windows programs (Notepad, Explorer, Paint) are not here; take what the list of installed apps has for the job.\n\
                     - In a terminal copy and paste are ctrl+shift+c and ctrl+shift+v.\n\
                     - Files are in the file manager: ctrl+l there takes a path, f2 renames, delete moves to the Trash.\n"
                )
            }
        }
    }

    /// The desktop whose [`Os::about`] is in `hints`.
    pub fn told(hints: &str) -> Os {
        if hints.contains(MAC_HEAD) {
            Os::Mac
        } else if hints.contains(LINUX_HEAD) {
            Os::Linux(De::Other)
        } else {
            Os::Windows
        }
    }
}

const MAC_HEAD: &str = "This computer is a Mac (macOS):";
const LINUX_HEAD: &str = "This computer runs Linux:";

// ── programs and windows ────────────────────────────────────────────────────────────────────

/// A process without its ".exe"; what is one name on Windows has several elsewhere ("Google
/// Chrome", "google-chrome-stable" → "chrome").
pub(crate) fn stem(process: &str) -> String {
    let bare = process.trim_end_matches(".exe").trim_end_matches(".EXE");
    let p = fold(bare);
    if bare.len() != process.len() {
        return p; // Windows
    }
    const SAME: &[(&str, &str)] = &[
        ("google chrome", "chrome"),
        ("google-chrome", "chrome"),
        ("chromium", "chrome"),
        ("microsoft edge", "msedge"),
        ("microsoft-edge", "msedge"),
        ("yandex", "browser"),
        ("org.mozilla.firefox", "firefox"),
        ("code oss", "code"),
    ];
    SAME.iter().find(|(n, _)| p.starts_with(n)).map(|(_, s)| s.to_string()).unwrap_or(p)
}

/// Not a program of Windows: its name has no ending there.
fn elsewhere(process: &str) -> bool {
    !process.is_empty() && !process.to_lowercase().ends_with(".exe")
}

pub(crate) fn is_browser(process: &str) -> bool {
    let p = stem(process);
    // browsers there are only on a Mac or on Linux
    const MORE: &[&str] = &["safari", "epiphany", "org.gnome.epiphany", "gnome web", "librewolf", "zen", "falkon", "konqueror", "orion", "duckduckgo", "waterfox", "floorp"];
    crate::quick::BROWSER_PROCESSES.iter().any(|b| p == *b || p.starts_with(b)) || (elsewhere(process) && MORE.contains(&p.as_str()))
}

/// The file manager: Explorer, Finder, Files, Dolphin …
pub(crate) fn is_files(process: &str) -> bool {
    if process.eq_ignore_ascii_case("explorer.exe") {
        return true;
    }
    let p = stem(process);
    elsewhere(process) && FILE_MANAGERS.iter().any(|f| p == *f || p.rsplit('.').next() == Some(f))
}

pub(crate) const FILE_MANAGERS: &[&str] = &["finder", "nautilus", "dolphin", "thunar", "nemo", "caja", "pcmanfm", "pcmanfm-qt"];

/// Launchers, panels, docks: never "the program that opened", never a window to go back to.
pub(crate) fn is_shell(process: &str) -> bool {
    let p = process.to_lowercase();
    if ["searchapp", "searchui", "searchhost", "startmenuexperiencehost", "shellexperiencehost"].iter().any(|s| p.starts_with(s)) {
        return true;
    }
    const SHELLS: &[&str] = &[
        "dock", "windowserver", "spotlight", "launchpad", "mission control", "notification center", "notificationcenter", "control center", "controlcenter", "systemuiserver", "loginwindow",
        "gnome-shell", "plasmashell", "kwin_x11", "kwin_wayland", "krunner", "xfdesktop", "xfce4-panel", "xfce4-appfinder", "nemo-desktop", "caja-desktop", "cinnamon", "mate-panel", "ulauncher", "rofi", "wofi", "albert",
    ];
    elsewhere(process) && SHELLS.contains(&p.as_str())
}

/// The desktop itself, when it is a window of the file manager.
pub(crate) fn is_desktop(process: &str, title: &str) -> bool {
    let t = title.trim();
    (process.eq_ignore_ascii_case("explorer.exe") && matches!(t, "" | "Program Manager")) || (elsewhere(process) && is_files(process) && matches!(t, "" | "Desktop" | "Masaüstü"))
}

// ── phase's own places, and the user's ──────────────────────────────────────────────────────

/// Reads the environment (tests have their own).
pub(crate) type Env<'a> = &'a dyn Fn(&str) -> Option<PathBuf>;

pub(crate) fn env(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// phase's folder for what is only of this computer; the same as the app's own `paths::local_dir`.
fn local_dir(os: Os, env: Env) -> Option<PathBuf> {
    if let Some(h) = env("PHASE_HOME") {
        return Some(h.join("local"));
    }
    Some(match os {
        Os::Mac => env("HOME")?.join("Library").join("Caches").join("phase"),
        _ => env("XDG_STATE_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("state")))?.join("phase"),
    })
}

/// The folder for screenshots an agent opens by their path.
pub(crate) fn shots_dir(os: Os, env: Env) -> Option<PathBuf> {
    if os.windows() {
        let base = env("LOCALAPPDATA").or_else(|| env("XDG_CACHE_HOME")).or_else(|| env("TMP"))?;
        return Some(base.join("phase").join("shots"));
    }
    Some(local_dir(os, env)?.join("shots"))
}

/// Where a set-up records the path of `agy`.
pub(crate) fn agy_path_file(os: Os, env: Env) -> Option<PathBuf> {
    if os.windows() {
        let base = env("LOCALAPPDATA").or_else(|| env("XDG_DATA_HOME"))?;
        return Some(base.join("phase").join("agy-path.txt"));
    }
    Some(local_dir(os, env)?.join("agy-path.txt"))
}

/// The log folder as a message names it.
pub(crate) fn logs_shown(os: Os) -> &'static str {
    match os {
        Os::Windows => "%LOCALAPPDATA%\\phase\\logs",
        Os::Linux(_) => "~/.local/state/phase/logs",
        Os::Mac => "~/Library/Logs/phase",
    }
}

/// One of the user's folders by the name [`crate::quick`] has for it ("Downloads"), as something
/// `shell_open` takes. `dirs`: the text of Linux' `user-dirs.dirs`.
pub(crate) fn folder(os: Os, what: &str, home: &Path, dirs: &str) -> String {
    if what == "Trash" {
        return if os.mac() { home.join(".Trash").to_string_lossy().into_owned() } else { "trash:///".into() };
    }
    if what == "Home" {
        return home.to_string_lossy().into_owned();
    }
    let mac_name = if what == "Videos" && os.mac() { "Movies" } else { what };
    if !os.mac() {
        let key = match what {
            "Downloads" => "XDG_DOWNLOAD_DIR",
            "Videos" => "XDG_VIDEOS_DIR",
            "Pictures" => "XDG_PICTURES_DIR",
            "Documents" => "XDG_DOCUMENTS_DIR",
            _ => "XDG_DESKTOP_DIR",
        };
        // XDG_DOWNLOAD_DIR="$HOME/İndirilenler"
        let named = dirs.lines().filter_map(|l| l.trim().split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().trim_matches('"').to_string()).filter(|v| !v.is_empty());
        if let Some(v) = named {
            return match v.strip_prefix("$HOME") {
                Some(r) => home.join(r.trim_start_matches('/')).to_string_lossy().into_owned(),
                None => v,
            };
        }
    }
    home.join(mac_name).to_string_lossy().into_owned()
}

/// [`folder`] on this machine.
pub(crate) fn folder_here(os: Os, what: &str) -> String {
    let home = env("HOME").or_else(|| env("USERPROFILE")).unwrap_or_else(|| PathBuf::from("/"));
    let conf = env("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    folder(os, what, &home, &std::fs::read_to_string(conf.join("user-dirs.dirs")).unwrap_or_default())
}

/// Places where agent programs are installed. An app that was started from a desktop has only the
/// short PATH of the system, not the one a terminal has.
pub(crate) fn tool_dirs(os: Os, home: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [".local/bin", ".claude/local", ".bun/bin"].iter().map(|d| home.join(d)).collect();
    out.extend(["/usr/local/bin", "/opt/homebrew/bin"].iter().map(PathBuf::from));
    out.extend([".npm-global/bin", ".volta/bin", ".asdf/shims", ".local/share/mise/shims", ".local/share/pnpm", "Library/pnpm", ".yarn/bin", ".deno/bin", ".cargo/bin", "bin"].iter().map(|d| home.join(d)));
    if !os.mac() {
        out.extend(["/home/linuxbrew/.linuxbrew/bin", "/snap/bin", "/var/lib/flatpak/exports/bin"].iter().map(PathBuf::from));
        out.push(home.join(".linuxbrew/bin"));
    }
    // every Node.js that nvm or fnm keeps, the newest first
    let mut nodes: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for (base, sub) in [(".nvm/versions/node", "bin"), (".local/share/fnm/node-versions", "installation/bin"), ("Library/Application Support/fnm/node-versions", "installation/bin")] {
        let Ok(rd) = std::fs::read_dir(home.join(base)) else { continue };
        for d in rd.flatten() {
            let v = d.file_name().to_string_lossy().trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect();
            nodes.push((v, d.path().join(sub)));
        }
    }
    nodes.sort_by(|a, b| b.0.cmp(&a.0));
    out.extend(nodes.into_iter().map(|n| n.1));
    out
}

/// PATH for an agent's program: what there is, then the program's own folder and the usual places
/// (a script that begins with `#!/usr/bin/env node` finds its Node.js). None on Windows.
pub(crate) fn child_path(os: Os, program: &str, path: Option<&str>, home: &Path) -> Option<String> {
    if os.windows() {
        return None;
    }
    let mut v: Vec<String> = path.unwrap_or("/usr/bin:/bin").split(':').filter(|p| !p.is_empty()).map(String::from).collect();
    let own = Path::new(program).parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf);
    for d in own.into_iter().chain(tool_dirs(os, home)) {
        let d = d.to_string_lossy().into_owned();
        if !v.contains(&d) {
            v.push(d);
        }
    }
    Some(v.join(":"))
}

/// [`child_path`] on this machine.
pub(crate) fn child_path_here(program: &str) -> Option<String> {
    let home = env("HOME")?;
    child_path(Os::host(), program, std::env::var("PATH").ok().as_deref(), &home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_desktop() {
        assert_eq!((Os::of("fake"), Os::of("windows"), Os::of("macos")), (Os::Windows, Os::Windows, Os::Mac));
        assert!(matches!(Os::of("linux"), Os::Linux(_)));
        assert_eq!((De::of("ubuntu:GNOME"), De::of("GNOME"), De::of("KDE"), De::of("X-Cinnamon"), De::of("XFCE"), De::of("sway")), (De::Ubuntu, De::Gnome, De::Kde, De::Cinnamon, De::Xfce, De::Other));
    }

    #[test]
    fn shortcuts_as_they_are_here() {
        let mac = |k: &str| Os::Mac.keys(k).unwrap_or("-".into());
        for (win, m) in [
            ("ctrl+t", "cmd+t"), ("ctrl+shift+t", "cmd+shift+t"), ("ctrl+tab", "ctrl+tab"), ("ctrl+shift+tab", "ctrl+shift+tab"), ("alt+left", "cmd+["), ("alt+right", "cmd+]"), ("f5", "cmd+r"),
            ("f11", "ctrl+cmd+f"), ("alt+f4", "cmd+q"), ("ctrl+end", "cmd+down"), ("win+tab", "ctrl+up"), ("ctrl+add", "cmd+plus"), ("ctrl+k", "cmd+k"), ("ctrl+z", "cmd+z"), ("enter", "enter"),
            ("playpause", "playpause"), ("volumeup", "volumeup"), ("backspace", "backspace"), ("win+v", "-"), ("win+left", "-"), ("win+i", "-"), ("ctrl+shift+esc", "-"),
        ] {
            assert_eq!(mac(win), m, "{win}");
        }
        for k in ["ctrl+t", "alt+left", "f5", "f11", "ctrl+z", "ctrl+end", "alt+tab"] {
            assert_eq!(Os::Linux(De::Gnome).keys(k).as_deref(), Some(k));
            assert_eq!(Os::Windows.keys(k).as_deref(), Some(k));
        }
        let on = |de, k: &str| Os::Linux(de).keys(k).unwrap_or("-".into());
        assert_eq!((on(De::Ubuntu, "win+d"), on(De::Mate, "win+d"), on(De::Gnome, "win+d"), on(De::Xfce, "win+d")), ("win+d".into(), "ctrl+alt+d".into(), "-".into(), "-".to_string()));
        assert_eq!((on(De::Gnome, "win+tab"), on(De::Kde, "win+tab"), on(De::Other, "win+tab")), ("win".into(), "win+w".into(), "-".to_string()));
        assert_eq!((on(De::Gnome, "win+v"), on(De::Kde, "win+v")), ("-".into(), "win+v".to_string()));
        assert_eq!((on(De::Kde, "win+left"), on(De::Xfce, "win+left")), ("win+left".into(), "-".to_string()));
        assert!(!Os::Mac.snaps() && Os::Linux(De::Gnome).snaps() && !Os::Linux(De::Other).snaps());
        // Windows: everything as it is, whatever it is
        for k in ["win+v", "win", "ctrl+shift+esc", "win+left"] {
            assert_eq!(Os::Windows.keys(k).as_deref(), Some(k));
        }
    }

    #[test]
    fn and_what_they_mean() {
        let p = |k: &str| Os::Mac.plain(k);
        for (k, w) in [
            ("cmd+z", "ctrl+z"), ("cmd+w", "ctrl+w"), ("cmd+shift+t", "ctrl+shift+t"), ("shift+cmd+z", "ctrl+y"), ("cmd+[", "alt+left"), ("cmd+l", "ctrl+l"), ("cmd+ctrl+f", "f11"), ("ctrl+cmd+f", "f11"),
            ("ctrl+tab", "ctrl+tab"), ("cmd+left", "home"), ("cmd+space", "win"), ("enter", "enter"), ("cmd+plus", "ctrl+add"),
        ] {
            assert_eq!(p(k), w, "{k}");
        }
        // Control+W is not "close the tab" there
        assert_eq!(p("ctrl+w"), "mac:ctrl+w");
        assert_eq!(Os::Windows.plain("Ctrl+W"), "ctrl+w");
        assert_eq!(Os::Linux(De::Kde).plain("shift+ctrl+t"), "ctrl+shift+t");
        // there and back
        for k in ["ctrl+t", "ctrl+w", "ctrl+shift+t", "alt+left", "alt+right", "ctrl+tab", "ctrl+add", "ctrl+subtract", "ctrl+z", "ctrl+y", "ctrl+l", "f11", "f5", "ctrl+home", "ctrl+end"] {
            assert_eq!(p(&Os::Mac.keys(k).unwrap()), k);
        }
    }

    #[test]
    fn programs_by_their_names() {
        assert_eq!((stem("Google Chrome"), stem("google-chrome-stable"), stem("chrome.exe"), stem("Microsoft Edge")), ("chrome".into(), "chrome".into(), "chrome".into(), "msedge".to_string()));
        for p in ["Safari", "firefox", "Brave Browser", "opera.exe", "chromium-browser", "org.gnome.Epiphany"] {
            assert!(is_browser(p), "{p}");
        }
        for p in ["Discord", "Finder", "zen.exe", "safari.exe", ""] {
            assert!(!is_browser(p), "{p}");
        }
        assert!(is_files("explorer.exe") && is_files("Finder") && is_files("org.gnome.Nautilus") && is_files("dolphin") && !is_files("finder.exe") && !is_files("Discord"));
        assert!(is_shell("SearchHost.exe") && is_shell("gnome-shell") && is_shell("Dock") && !is_shell("dock.exe") && !is_shell("Docker"));
        assert!(is_desktop("explorer.exe", "Program Manager") && is_desktop("Finder", "") && !is_desktop("Finder", "Downloads") && !is_desktop("explorer.exe", "Resimler"));
    }

    #[test]
    fn places() {
        let e = |k: &str| match k {
            "HOME" => Some(PathBuf::from("/h")),
            "LOCALAPPDATA" => Some(PathBuf::from("L")),
            _ => None,
        };
        let s = |p: Option<PathBuf>| p.unwrap().to_string_lossy().replace('\\', "/");
        assert_eq!(s(shots_dir(Os::Windows, &e)), "L/phase/shots");
        assert_eq!(s(shots_dir(Os::Linux(De::Gnome), &e)), "/h/.local/state/phase/shots");
        assert_eq!(s(shots_dir(Os::Mac, &e)), "/h/Library/Caches/phase/shots");
        assert_eq!(s(agy_path_file(Os::Mac, &e)), "/h/Library/Caches/phase/agy-path.txt");
        let f = |os, w: &str, d: &str| folder(os, w, Path::new("/h"), d).replace('\\', "/");
        let dirs = "# made by xdg-user-dirs\nXDG_DESKTOP_DIR=\"$HOME/Masaüstü\"\nXDG_DOWNLOAD_DIR=\"$HOME/İndirilenler\"\nXDG_VIDEOS_DIR=\"/data/video\"\n";
        assert_eq!((f(Os::Linux(De::Gnome), "Downloads", dirs), f(Os::Linux(De::Gnome), "Videos", dirs), f(Os::Linux(De::Gnome), "Pictures", dirs)), ("/h/İndirilenler".into(), "/data/video".into(), "/h/Pictures".to_string()));
        assert_eq!((f(Os::Mac, "Videos", ""), f(Os::Mac, "Trash", ""), f(Os::Linux(De::Kde), "Trash", "")), ("/h/Movies".into(), "/h/.Trash".into(), "trash:///".to_string()));
        // an app that was started from the desktop finds an agent and its Node.js
        let home = std::env::temp_dir().join(format!("phase-os-{}", crate::util::short_id()));
        for v in ["v9.1.0", "v22.4.1", "v20.19.0"] {
            std::fs::create_dir_all(home.join(".nvm/versions/node").join(v).join("bin")).unwrap();
        }
        let d: Vec<String> = tool_dirs(Os::Linux(De::Other), &home).iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect();
        let at = |s: &str| d.iter().position(|x| x.contains(s)).unwrap_or(usize::MAX);
        assert!(at("v22.4.1") < at("v20.19.0") && at("v20.19.0") < at("v9.1.0") && at("v9.1.0") < usize::MAX, "{d:?}");
        assert!(d.iter().any(|x| x == "/snap/bin") && !tool_dirs(Os::Mac, &home).iter().any(|p| p.ends_with("snap/bin")));
        let p = child_path(Os::Mac, "/opt/x/codex", Some("/usr/bin:/bin"), &home).unwrap();
        assert!(p.starts_with("/usr/bin:/bin:/opt/x:") && p.contains("/opt/homebrew/bin"), "{p}");
        assert!(child_path(Os::Windows, "agy", None, &home).is_none());
        let _ = std::fs::remove_dir_all(home);
    }

    /// Nothing an agent reads on a Mac or on Linux speaks of things only Windows has.
    #[test]
    fn what_agents_are_told() {
        fn strings(v: &serde_json::Value, out: &mut String) {
            match v {
                serde_json::Value::String(s) => out.push_str(&format!("{s}\n")),
                serde_json::Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
                serde_json::Value::Object(o) => o.values().for_each(|x| strings(x, out)),
                _ => {}
            }
        }
        let mut tools = String::new();
        strings(crate::mcp::tools(), &mut tools);
        let all = [crate::connectors::cli::SYSTEM_PROMPT, crate::mcp::INSTRUCTIONS, tools.as_str()];
        for t in all {
            assert_eq!(Os::Windows.text(t), t, "byte for byte");
            for os in [Os::Mac, Os::Linux(De::Gnome)] {
                let s = os.text(t);
                for w in ["Windows PC", "Windows desktop", "taskbar", "via Start", "from Start", "or Start", "UI Automation", "Explorer"] {
                    assert!(!s.contains(w), "{os:?}: {w} in {}", s.find(w).map(|i| s[i.saturating_sub(60)..].chars().take(140).collect::<String>()).unwrap_or_default());
                }
            }
            let m = Os::Mac.text(t).replace("ctrl+tab", "").replace("ctrl+shift+tab", "");
            assert!(!m.contains("ctrl+") && !m.contains("[\"ctrl\"]"), "a Mac's own keys");
        }
        assert!(Os::Mac.text(all[0]).contains("cmd+l") && Os::Linux(De::Gnome).text(all[0]).contains("ctrl+l"));
        assert_eq!((Os::told(&Os::Mac.about()), Os::told(&Os::Linux(De::Kde).about()), Os::told("\nInstalled apps (Start menu): Opera.\n")), (Os::Mac, Os::Linux(De::Other), Os::Windows));
        assert!(Os::Windows.about().is_empty() && Os::Linux(De::Kde).about().contains("KDE Plasma"));
    }
}
