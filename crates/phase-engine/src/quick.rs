//! Instant commands, no model round trip (v0.6.5; v0.6.6: done on the screen, like a person).
//!
//! v0.6.6: the user did not want anything "from the console": apps are opened by clicking their
//! taskbar button (or switching to their window, or Win → typing the name → Enter), web sites by
//! switching to the browser, Ctrl+L / Ctrl+T and typing the address, folders through File
//! Explorer's address bar, and "X'e tıkla / mesajlara gir" clicks the element named X. All of it
//! goes through the normal action pipeline (agent cursor, safety, Esc / take-over).
//!
//! "Opera'yı aç", "discordu açar mısın", "hesap makinesini aç", "youtube'a gir", "open spotify",
//! "sesi kıs", "sonraki şarkı" are by far the most common voice commands, and an agent needs
//! 5–40 s for them (start the CLI, a model turn to call `launch`, another turn to say "done").
//! phase recognises them itself and does them in well under a second:
//!
//! * apps from the Start menu (and desktop) shortcuts, scanned once in the background — matched
//!   on the spoken name with Turkish case endings removed ("operayı" → "opera" → "Opera Browser"),
//!   word prefixes ("opera" → "Opera GX Browser") and one-letter slips ("discort" → "Discord");
//! * Windows' own apps (Hesap Makinesi, Ayarlar, Not Defteri, Dosya Gezgini, …) and folders
//!   (İndirilenler, Belgeler, Masaüstü, …);
//! * Store / protocol apps that registered a URL scheme (WhatsApp, Spotify, Discord, Steam, …);
//! * well-known web sites ("youtube", "gmail", "chatgpt", "trendyol", or anything like "x.com");
//! * volume and media keys.
//!
//! Anything else — or anything with "ve / sonra / and / then" in it — goes to the agent as before.

use crate::os::Os;
use phase_types::Backend;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// What to do instead of asking the agent.
#[derive(Debug, Clone, PartialEq)]
pub enum Quick {
    /// An installed app: its window if it is open, its taskbar button, else Start → `search` → Enter.
    /// `hint` (folded) matches its window title / process and taskbar button; outside Windows it may
    /// name several ("hesap makinesi|calculator"), see [`hits`].
    App { label: String, en: String, search: String, hint: String },
    /// A web site: switch to `browser` (folded hint) or the open / default browser, Ctrl+L (fresh
    /// window) or Ctrl+T, type `url`, Enter.
    Site { label: String, url: String, browser: Option<String> },
    /// A folder: File Explorer (Win+E), Ctrl+L, type `path`, Enter.
    Folder { label: String, en: String, path: String },
    /// A Windows shortcut key ("win+e" for Dosya Gezgini, "win+i" for Ayarlar).
    Hotkey { label: String, en: String, keys: String },
    /// Click the visible element (UI Automation, else the text on the screen via OCR) whose name
    /// matches one of `cands` (folded); `side` = "soldaki / sağdaki / üstteki / alttaki".
    /// `strict` (v1.0): "X'e gir / X'i aç" — not an explicit click — needs a clear accessibility
    /// match; a word that merely appears on the screen is not enough ("mesajları aç" on
    /// Instagram opened the chat bubble at the bottom right instead of the inbox): the agent,
    /// which sees the screen, takes it then.
    Click { name: String, cands: Vec<String>, side: Option<&'static str>, strict: bool },
    /// Press a (media) key `repeat` times.
    Keys { label: String, keys: String, repeat: u32, what: &'static str },
    // v1.4 (see `instant.rs`)
    /// A shortcut, a scroll, a window operation … on the app in front.
    Do { what: String, need: crate::instant::Need, label: String, en: String },
    /// v1.6: "Spotify'ı kapat", "Discord'u küçült": the window of an app that was named.
    Win { op: &'static str, label: String, hint: String },
    /// v1.7: "geri al": the last task, taken back.
    Undo,
    /// v1.9: on YouTube: "channel" (of `name`) | "latest" (its newest video) | "nth" (video `n` of
    /// the page); see `tube.rs`.
    Tube { what: &'static str, name: String, n: u32 },
    /// v2.0: inside Spotify or Discord (`seek.rs`): "find" | "top" | "hit" | "play" | "page" |
    /// "liked" | "resume"; "dm" | "server" | "channel" | "write" (`text` to `name`)
    Seek { app: &'static str, what: &'static str, name: String, text: String },
    /// Move phase's own bar.
    Bar { place: String },
    /// The system volume, exactly.
    Volume { percent: u8 },
    /// "saat kaç", "şarjım kaç": "time" | "date" | "battery".
    Fact { what: &'static str },
    /// The clock on the screen, the stopwatch, "ne kadar kaldı" (`clock.rs`).
    Time { what: &'static str },
    /// An answer phase knows itself (a sum).
    Say { body: String },
    /// A reminder in `secs`, or at a local (hour, minute); both empty = cancel them all.
    Timer { secs: u64, clock: Option<(u32, u32)>, text: String },
    /// phase 1.4: something for the notes, or from them (`brain.rs`): "memory" | "always" | "note" |
    /// "clip" | "ask" | "search" | "me" | "open" | "forget"
    Brain { what: &'static str, text: String },
}

/// One Start-menu / desktop shortcut.
#[derive(Debug, Clone)]
pub struct AppEntry {
    pub name: String,
    norm: String,
    /// `norm` without generic trailing words ("opera browser" → "opera").
    core: String,
    pub path: String,
    /// shown to the agent in the installed-apps list (not system/administrative folders)
    pub listed: bool,
}

#[derive(Debug, Default)]
pub struct AppIndex {
    pub apps: Vec<AppEntry>,
    /// the desktop these are on: what "ayarları aç" means there
    pub os: Os,
}

// ── text normalisation ─────────────────────────────────────────────────────────────────────

/// Lower-case ASCII fold (Turkish letters → a–z), apostrophes kept as `'`, other punctuation
/// → spaces (dots between letters stay, for "x.com"), spaces collapsed.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let m: &str = match c {
            'ç' | 'Ç' => "c",
            'ğ' | 'Ğ' => "g",
            'ı' | 'I' | 'İ' | 'î' | 'Î' => "i",
            'ö' | 'Ö' => "o",
            'ş' | 'Ş' => "s",
            'ü' | 'Ü' | 'û' | 'Û' => "u",
            'â' | 'Â' => "a",
            '\u{307}' => "",
            '\'' | '’' | '‘' | '`' | '´' => "'",
            '.' => {
                let prev = i > 0 && chars[i - 1].is_alphanumeric();
                let next = chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
                if prev && next { "." } else { " " }
            }
            '-' | '+' => {
                let prev = i > 0 && chars[i - 1].is_alphanumeric();
                let next = chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
                if prev && next { if c == '-' { "-" } else { "+" } } else { " " }
            }
            c if c.is_alphanumeric() => {
                let l = c.to_lowercase().collect::<String>();
                out.push_str(&l);
                continue;
            }
            _ => " ",
        };
        out.push_str(m);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// For shortcut names: fold, then apostrophes and dots become spaces too.
fn norm_name(s: &str) -> String {
    fold(s).replace(['\'', '.', '-', '+'], " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

const GENERIC_TAIL: [&str; 14] = [
    "browser", "app", "desktop", "client", "launcher", "for", "windows", "x64", "x86", "64", "bit", "beta", "stable", "64-bit",
];

fn core_of(norm: &str) -> String {
    let mut w: Vec<&str> = norm.split(' ').collect();
    while w.len() > 1 && GENERIC_TAIL.contains(w.last().unwrap()) {
        w.pop();
    }
    w.join(" ")
}

const SKIP_NAMES: [&str; 16] = [
    "uninstall", "kaldir", "readme", "read me", "help", "yardim", "website", "web site", "documentation", "release notes",
    "license", "lisans", "manual", "kilavuz", "what s new", "support",
];

const SYSTEM_FOLDERS: [&str; 16] = [
    "windows administrative tools", "windows yonetimsel araclar", "administrative tools", "yonetimsel araclar",
    "windows system", "windows sistem", "accessibility", "erisilebilirlik", "windows ease of access", "windows kolay erisim",
    "windows powershell", "system tools", "sistem araclari", "startup", "baslangic", "maintenance",
];

impl AppIndex {
    /// What is installed behind `b`: the Start menu, or the apps the backend knows.
    pub fn of(b: &dyn Backend) -> AppIndex {
        match Os::of(b.name()) {
            Os::Windows => AppIndex::scan(&AppIndex::default_dirs()),
            os => AppIndex::listed(os, b.apps()),
        }
    }

    /// From (name, what [`Backend::launch`] takes).
    pub fn listed(os: Os, apps: Vec<(String, String)>) -> AppIndex {
        let mut idx = AppIndex { os, ..Default::default() };
        let mut seen = HashSet::new();
        for (name, id) in apps {
            let norm = norm_name(&name);
            let helper = norm.split(' ').any(|w| matches!(w, "uninstaller" | "helper" | "updater" | "crashpad"));
            if norm.is_empty() || helper || SKIP_NAMES.iter().any(|k| norm.contains(k)) || !seen.insert(norm.clone()) {
                continue;
            }
            idx.apps.push(AppEntry { core: core_of(&norm), norm, name, path: id, listed: true });
        }
        idx.apps.sort_by(|a, b| a.norm.cmp(&b.norm));
        idx
    }

    /// The system's own app a word means ("hesap makinesi" → GNOME's Calculator or KCalc), found
    /// by its id, whatever it is called in the user's language.
    pub(crate) fn own(&self, cands: &[String]) -> Option<(&'static Own, Option<&AppEntry>)> {
        let own = table_hit(cands, owns(self.os), |o| o.said)?;
        let id = |a: &&AppEntry, i: &str| a.path.to_lowercase().contains(i);
        Some((own, own.ids.iter().find_map(|i| self.apps.iter().find(|a| id(a, i)))))
    }

    /// The app to start for `name`, outside Windows.
    pub(crate) fn to_launch(&self, name: &str) -> Option<&AppEntry> {
        let c = vec![fold(name)];
        self.own(&c).and_then(|o| o.1).or_else(|| self.find(&c).filter(|(s, _)| *s >= 55).map(|(_, a)| a))
    }

    /// Start menu (all users + this user) and both desktops; `PHASE_APP_DIRS` (";"-separated)
    /// replaces them (tests).
    pub fn default_dirs() -> Vec<PathBuf> {
        if let Some(v) = std::env::var_os("PHASE_APP_DIRS") {
            return v.to_string_lossy().split(';').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
        }
        let mut d = vec![];
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        if let Some(p) = env("ProgramData") {
            d.push(p.join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        if let Some(p) = env("APPDATA") {
            d.push(p.join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        if let Some(p) = env("USERPROFILE") {
            d.push(p.join("Desktop"));
            d.push(p.join("OneDrive").join("Desktop"));
            d.push(p.join("OneDrive").join("Masaüstü"));
        }
        if let Some(p) = env("PUBLIC") {
            d.push(p.join("Desktop"));
        }
        d
    }

    pub fn scan(dirs: &[PathBuf]) -> AppIndex {
        let mut idx = AppIndex::default();
        let mut seen = HashSet::new();
        for d in dirs {
            walk(d, 0, false, &mut idx, &mut seen);
        }
        idx.apps.sort_by(|a, b| a.norm.cmp(&b.norm));
        idx
    }

    /// Names for the agent's prompt (so it can map a mis-heard word to a real app).
    pub fn names_for_prompt(&self, max: usize) -> Vec<String> {
        let mut seen = HashSet::new();
        self.apps
            .iter()
            .filter(|a| a.listed && seen.insert(a.core.clone()))
            .take(max)
            .map(|a| a.name.clone())
            .collect()
    }

    /// Best shortcut for the spoken candidates (first candidates win ties), with its score.
    pub(crate) fn find(&self, cands: &[String]) -> Option<(u32, &AppEntry)> {
        let mut best: Option<(u32, usize, usize, &AppEntry)> = None; // (score, -cand order, -len)
        for (ci, c) in cands.iter().enumerate() {
            let c = c.replace(['\'', '.', '-', '+'], " ");
            let c = c.split_whitespace().collect::<Vec<_>>().join(" ");
            if c.chars().count() < 2 {
                continue;
            }
            for a in &self.apps {
                let s = score(&c, a);
                if s == 0 {
                    continue;
                }
                let key = (s, usize::MAX - ci, usize::MAX - a.name.len());
                if best.as_ref().map(|b| key > (b.0, b.1, b.2)).unwrap_or(true) {
                    best = Some((key.0, key.1, key.2, a));
                }
            }
        }
        best.map(|b| (b.0, b.3))
    }
}

fn walk(dir: &Path, depth: usize, system: bool, idx: &mut AppIndex, seen: &mut HashSet<String>) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            let n = norm_name(&e.file_name().to_string_lossy());
            if n == "startup" || n == "baslangic" {
                continue;
            }
            walk(&p, depth + 1, system || SYSTEM_FOLDERS.contains(&n.as_str()), idx, seen);
            continue;
        }
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "lnk" | "url" | "appref-ms") {
            continue;
        }
        let name = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let norm = norm_name(&name);
        if norm.is_empty() || SKIP_NAMES.iter().any(|k| norm.contains(k)) || !seen.insert(norm.clone()) {
            continue;
        }
        let core = core_of(&norm);
        idx.apps.push(AppEntry { name, core, norm, path: p.to_string_lossy().to_string(), listed: !system });
    }
}

/// Damerau-free Levenshtein, small strings only.
fn lev(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let c = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn score(c: &str, a: &AppEntry) -> u32 {
    let n = c.chars().count();
    if a.norm == c || a.core == c {
        return 100;
    }
    if a.norm.replace(' ', "") == c.replace(' ', "") {
        return 90;
    }
    if n >= 3 && a.norm.starts_with(&format!("{c} ")) {
        return 80;
    }
    if n >= 4 && (a.norm.ends_with(&format!(" {c}")) || a.norm.contains(&format!(" {c} "))) {
        return 70;
    }
    if n >= 5 {
        let tol = if n >= 8 { 2 } else { 1 };
        let first = a.core.split(' ').next().unwrap_or("");
        if lev(c, &a.core) <= tol || (first.chars().count() >= 5 && lev(c, first) <= tol) {
            return 55;
        }
    }
    0
}

// ── tables ──────────────────────────────────────────────────────────────────────────────────

/// How Windows' own apps are opened: (spoken names, label, English label, how). `how` is
/// "keys:<combo>" for a shortcut, otherwise the name typed into Start.
const BUILTINS: [(&[&str], &str, &str, &str); 15] = [
    (&["hesap makinesi", "hesap makinasi", "calculator", "calc"], "Hesap Makinesi", "Calculator", "start"),
    (&["ayarlar", "windows ayarlari", "bilgisayar ayarlari", "settings"], "Ayarlar", "Settings", "keys:win+i"),
    (&["not defteri", "notepad"], "Not Defteri", "Notepad", "start"),
    (&["paint"], "Paint", "Paint", "start"),
    (&["dosya gezgini", "gezgin", "explorer", "file explorer", "bu bilgisayar", "bilgisayarim", "dosyalar"], "Dosya Gezgini", "File Explorer", "keys:win+e"),
    (&["gorev yoneticisi", "task manager"], "Görev Yöneticisi", "Task Manager", "keys:ctrl+shift+esc"),
    (&["denetim masasi", "control panel"], "Denetim Masası", "Control Panel", "start"),
    (&["kamera", "camera"], "Kamera", "Camera", "start"),
    (&["fotograflar", "photos"], "Fotoğraflar", "Photos", "start"),
    (&["microsoft store", "magaza", "store"], "Microsoft Store", "Microsoft Store", "start"),
    (&["saat", "alarmlar", "alarm", "alarms", "clock"], "Saat", "Clock", "start"),
    (&["ekran alintisi araci", "ekran alintisi", "snipping tool"], "Ekran Alıntısı Aracı", "Snipping Tool", "start"),
    (&["wordpad"], "WordPad", "WordPad", "start"),
    (&["edge", "microsoft edge"], "Microsoft Edge", "Microsoft Edge", "start"),
    (&["takvim", "calendar"], "Takvim", "Calendar", "start"),
];

const FOLDERS: [(&[&str], &str, &str, &str); 6] = [
    (&["indirilenler", "indirilenlerim", "downloads", "indirmeler"], "İndirilenler", "Downloads", "shell:Downloads"),
    (&["belgeler", "belgelerim", "documents"], "Belgeler", "Documents", "shell:Personal"),
    (&["masaustu", "desktop"], "Masaüstü", "Desktop", "shell:Desktop"),
    (&["resimler", "resimlerim", "pictures"], "Resimler", "Pictures", "shell:My Pictures"),
    (&["videolar", "videolarim", "videos"], "Videolar", "Videos", "shell:My Video"),
    (&["geri donusum kutusu", "cop kutusu", "recycle bin"], "Geri Dönüşüm Kutusu", "Recycle Bin", "shell:RecycleBinFolder"),
];

/// The system's own apps outside Windows.
#[derive(Debug)]
pub struct Own {
    pub said: &'static [&'static str],
    pub label: &'static str,
    pub en: &'static str,
    /// parts of the ids it has (a bundle id, a .desktop file), the likeliest first
    pub ids: &'static [&'static str],
    /// … and what a window of it is called
    pub hint: &'static str,
}

const MAC_OWN: &[Own] = &[
    Own { said: &["hesap makinesi", "hesap makinasi", "calculator", "calc"], label: "Hesap Makinesi", en: "Calculator", ids: &["com.apple.calculator", "/calculator.app"], hint: "hesap makinesi|calculator" },
    Own { said: &["ayarlar", "sistem ayarlari", "mac ayarlari", "bilgisayar ayarlari", "settings", "system settings", "system preferences"], label: "Sistem Ayarları", en: "System Settings", ids: &["com.apple.systempreferences", "/system settings.app", "/system preferences.app"], hint: "sistem ayarlari|system settings|system preferences" },
    Own { said: &["not defteri", "metin duzenleyici", "notepad", "text editor", "textedit"], label: "TextEdit", en: "TextEdit", ids: &["com.apple.textedit", "/textedit.app"], hint: "textedit" },
    Own { said: &["notlar", "notes"], label: "Notlar", en: "Notes", ids: &["com.apple.notes", "/notes.app"], hint: "notlar|notes" },
    Own { said: &["finder", "dosya gezgini", "gezgin", "file explorer", "explorer", "bu bilgisayar", "bilgisayarim", "dosyalar", "files"], label: "Finder", en: "Finder", ids: &["com.apple.finder", "/finder.app"], hint: "finder" },
    Own { said: &["gorev yoneticisi", "etkinlik monitoru", "task manager", "activity monitor"], label: "Etkinlik Monitörü", en: "Activity Monitor", ids: &["com.apple.activitymonitor", "/activity monitor.app"], hint: "etkinlik monitoru|activity monitor" },
    Own { said: &["denetim masasi", "control panel"], label: "Sistem Ayarları", en: "System Settings", ids: &["com.apple.systempreferences", "/system settings.app", "/system preferences.app"], hint: "sistem ayarlari|system settings|system preferences" },
    Own { said: &["kamera", "camera"], label: "Photo Booth", en: "Photo Booth", ids: &["com.apple.photobooth", "/photo booth.app"], hint: "photo booth" },
    Own { said: &["fotograflar", "photos"], label: "Fotoğraflar", en: "Photos", ids: &["com.apple.photos", "/photos.app"], hint: "fotograflar|photos" },
    Own { said: &["app store", "magaza", "store", "uygulama magazasi"], label: "App Store", en: "App Store", ids: &["com.apple.appstore", "/app store.app"], hint: "app store" },
    Own { said: &["saat", "alarmlar", "alarm", "alarms", "clock"], label: "Saat", en: "Clock", ids: &["com.apple.clock", "/clock.app"], hint: "saat|clock" },
    Own { said: &["ekran alintisi araci", "ekran alintisi", "snipping tool"], label: "Ekran Görüntüsü", en: "Screenshot", ids: &["com.apple.screenshot", "/screenshot.app"], hint: "ekran goruntusu|screenshot" },
    Own { said: &["takvim", "calendar"], label: "Takvim", en: "Calendar", ids: &["com.apple.ical", "/calendar.app"], hint: "takvim|calendar" },
];

const LINUX_OWN: &[Own] = &[
    Own { said: &["hesap makinesi", "hesap makinasi", "calculator", "calc"], label: "Hesap Makinesi", en: "Calculator", ids: &["org.gnome.calculator", "gnome-calculator", "kcalc", "galculator", "mate-calc", "qalculate"], hint: "hesap makinesi|calculator|calc|qalculate" },
    Own { said: &["ayarlar", "sistem ayarlari", "bilgisayar ayarlari", "denetim masasi", "settings", "system settings", "control panel", "control center"], label: "Ayarlar", en: "Settings", ids: &["org.gnome.settings", "gnome-control-center", "systemsettings", "cinnamon-settings", "xfce-settings-manager", "xfce4-settings-manager", "matecc", "mate-control-center", "lxqt-config"], hint: "ayarlar|settings|control-center|control center" },
    Own { said: &["not defteri", "metin duzenleyici", "notepad", "text editor"], label: "Metin Düzenleyici", en: "Text Editor", ids: &["org.gnome.texteditor", "gedit", "kwrite", "org.kde.kate", "mousepad", "xed", "pluma", "featherpad", "l3afpad"], hint: "metin duzenleyici|text editor|text-editor|texteditor|gedit|kwrite|kate|mousepad|xed|pluma|featherpad|l3afpad" },
    Own { said: &["paint"], label: "Çizim", en: "Drawing", ids: &["kolourpaint", "drawing", "pinta", "mtpaint"], hint: "kolourpaint|drawing|pinta|mtpaint" },
    Own { said: &["dosya gezgini", "gezgin", "file explorer", "explorer", "file manager", "dosya yoneticisi", "bu bilgisayar", "bilgisayarim", "dosyalar", "files"], label: "Dosyalar", en: "Files", ids: &["org.gnome.nautilus", "dolphin", "thunar", "nemo", "caja", "pcmanfm"], hint: "nautilus|dolphin|thunar|nemo|caja|pcmanfm" },
    Own { said: &["gorev yoneticisi", "sistem izleyici", "task manager", "system monitor"], label: "Sistem İzleyici", en: "System Monitor", ids: &["org.gnome.systemmonitor", "gnome-system-monitor", "plasma-systemmonitor", "ksysguard", "missioncenter", "xfce4-taskmanager", "mate-system-monitor"], hint: "sistem izleyici|system monitor|system-monitor|systemmonitor|taskmanager|missioncenter|ksysguard" },
    Own { said: &["kamera", "camera"], label: "Kamera", en: "Camera", ids: &["org.gnome.snapshot", "cheese", "kamoso"], hint: "kamera|camera|snapshot|cheese|kamoso" },
    Own { said: &["fotograflar", "photos"], label: "Fotoğraflar", en: "Photos", ids: &["org.gnome.photos", "shotwell", "gwenview", "gthumb", "digikam"], hint: "fotograf|photos|shotwell|gwenview|gthumb|digikam" },
    Own { said: &["magaza", "store", "app store", "uygulama magazasi", "yazilim merkezi", "software"], label: "Yazılım", en: "Software", ids: &["org.gnome.software", "snap-store", "plasma-discover", "org.kde.discover", "mintinstall", "pamac"], hint: "yazilim|software|snap-store|discover|mintinstall|pamac" },
    Own { said: &["saat", "alarmlar", "alarm", "alarms", "clock"], label: "Saatler", en: "Clocks", ids: &["org.gnome.clocks", "kclock"], hint: "saatler|clocks|kclock" },
    Own { said: &["ekran alintisi araci", "ekran alintisi", "snipping tool"], label: "Ekran Görüntüsü", en: "Screenshot", ids: &["spectacle", "org.gnome.screenshot", "flameshot", "xfce4-screenshooter", "mate-screenshot"], hint: "spectacle|screenshot|flameshot|screenshooter" },
    Own { said: &["takvim", "calendar"], label: "Takvim", en: "Calendar", ids: &["org.gnome.calendar", "merkuro", "korganizer"], hint: "takvim|calendar|merkuro|korganizer" },
];

fn owns(os: Os) -> &'static [Own] {
    match os {
        Os::Windows => &[],
        Os::Linux(_) => LINUX_OWN,
        Os::Mac => MAC_OWN,
    }
}

/// Folders outside Windows: `path` is a name [`crate::os::folder`] knows.
const UNIX_FOLDERS: [(&[&str], &str, &str, &str); 7] = [
    (&["indirilenler", "indirilenlerim", "downloads", "indirmeler"], "İndirilenler", "Downloads", "dir:Downloads"),
    (&["belgeler", "belgelerim", "documents"], "Belgeler", "Documents", "dir:Documents"),
    (&["masaustu", "desktop"], "Masaüstü", "Desktop", "dir:Desktop"),
    (&["resimler", "resimlerim", "pictures"], "Resimler", "Pictures", "dir:Pictures"),
    (&["videolar", "videolarim", "videos", "filmler", "movies"], "Videolar", "Videos", "dir:Videos"),
    (&["cop kutusu", "cop sepeti", "geri donusum kutusu", "trash", "recycle bin"], "Çöp Kutusu", "Trash", "dir:Trash"),
    (&["ana klasor", "ev klasoru", "ev dizini", "home folder"], "Ana Klasör", "Home", "dir:Home"),
];

/// `hint` names what `text` (folded) belongs to: one of its words between the bars.
pub(crate) fn hits(text: &str, hint: &str) -> bool {
    !hint.is_empty() && hint.split('|').any(|h| text.contains(h))
}

/// Store / desktop apps with a URL scheme: (names, label, scheme to check, web fallback). When the
/// scheme is registered the app is installed (opened via Start), otherwise its web version.
const PROTOCOL_APPS: [(&[&str], &str, &str, &str); 10] = [
    (&["whatsapp", "whatsap", "watsap"], "WhatsApp", "whatsapp", "web.whatsapp.com"),
    (&["spotify"], "Spotify", "spotify", "open.spotify.com"),
    (&["discord"], "Discord", "discord", "discord.com/app"),
    (&["steam"], "Steam", "steam", ""),
    (&["telegram"], "Telegram", "tg", "web.telegram.org"),
    (&["netflix"], "Netflix", "netflix", "netflix.com"),
    (&["teams", "microsoft teams"], "Microsoft Teams", "msteams", "teams.microsoft.com"),
    (&["zoom"], "Zoom", "zoommtg", ""),
    (&["slack"], "Slack", "slack", ""),
    (&["epic games", "epic"], "Epic Games", "com.epicgames.launcher", ""),
];

/// Web sites: (spoken names, label, address typed into the address bar).
const SITES: [(&[&str], &str, &str); 27] = [
    (&["youtube", "yutup", "yutub"], "YouTube", "youtube.com"),
    (&["google"], "Google", "google.com"),
    (&["gmail", "google mail"], "Gmail", "mail.google.com"),
    (&["google drive", "drive"], "Google Drive", "drive.google.com"),
    (&["google haritalar", "haritalar", "harita", "google maps", "maps"], "Google Haritalar", "maps.google.com"),
    (&["google ceviri", "ceviri", "google translate", "translate"], "Google Çeviri", "translate.google.com"),
    (&["instagram", "insta", "instegram"], "Instagram", "instagram.com"),
    (&["twitter"], "X", "x.com"),
    (&["facebook", "face"], "Facebook", "facebook.com"),
    (&["chatgpt", "chat gpt", "cet gpt", "cat gpt"], "ChatGPT", "chatgpt.com"),
    (&["claude"], "Claude", "claude.ai"),
    (&["gemini"], "Gemini", "gemini.google.com"),
    (&["github"], "GitHub", "github.com"),
    (&["linkedin"], "LinkedIn", "linkedin.com"),
    (&["reddit"], "Reddit", "reddit.com"),
    (&["twitch"], "Twitch", "twitch.tv"),
    (&["tiktok", "tik tok"], "TikTok", "tiktok.com"),
    (&["wikipedia", "vikipedi"], "Vikipedi", "tr.wikipedia.org"),
    (&["amazon"], "Amazon", "amazon.com.tr"),
    (&["trendyol"], "Trendyol", "trendyol.com"),
    (&["hepsiburada"], "Hepsiburada", "hepsiburada.com"),
    (&["sahibinden"], "sahibinden.com", "sahibinden.com"),
    (&["eksi sozluk", "eksi"], "Ekşi Sözlük", "eksisozluk.com"),
    (&["outlook web", "hotmail"], "Outlook", "outlook.live.com"),
    (&["kick"], "Kick", "kick.com"),
    (&["pinterest"], "Pinterest", "pinterest.com"),
    (&["netflix web"], "Netflix", "netflix.com"),
];

/// Browsers by the word users say (folded) → process-name hint.
pub const BROWSERS: [(&str, &str); 9] = [
    ("opera", "opera"),
    ("chrome", "chrome"),
    ("krom", "chrome"),
    ("edge", "msedge"),
    ("firefox", "firefox"),
    ("brave", "brave"),
    ("vivaldi", "vivaldi"),
    ("yandex", "browser"),
    ("tarayici", ""),
];

/// Process names of browsers (to find an open browser window).
pub const BROWSER_PROCESSES: [&str; 8] = ["opera", "chrome", "msedge", "firefox", "brave", "vivaldi", "browser", "arc"];

/// Words that make "… aç" mean "turn on" rather than "open an app" — the agent decides.
const NOT_APPS: [&str; 30] = [
    "ses", "sesi", "muzik", "muzigi", "isik", "isigi", "isiklari", "bluetooth", "wifi", "wi fi", "internet", "mikrofon",
    "mikrofonu", "ekran", "ekrani", "pencere", "pencereyi", "sayfa", "sayfayi", "sekme", "sekmeyi", "dosya", "dosyayi", "video",
    "videoyu", "film", "filmi", "sarki", "sarkiyi", "radyo",
];

/// Turkish case endings (folded), longest first.
const SUFFIXES: [&str; 12] = ["yi", "yu", "ya", "ye", "ni", "nu", "na", "ne", "i", "u", "a", "e"];

/// Noise right before the verb: "Opera uygulamasını aç", "İndirilenler klasörünü aç",
/// "Gönder butonuna bas", "mesajlar kısmına tıkla".
const NOISE: &[&str] = &[
    "uygulamasini", "uygulamasi", "uygulamayi", "uygulamasina", "uygulama", "programini", "programi", "programina", "program",
    "app", "application", "appini", "sitesini", "sitesine", "sitesi", "siteyi", "klasorunu", "klasorune", "klasoru", "klasor",
    "butonuna", "butona", "dugmesine", "dugmeye", "tusuna", "linkine", "baglantisina", "sekmesine", "kismina", "kisma",
    "bolumune", "yazisina", "simgesine", "ikonuna", "menusune", "button", "tab", "link",
    // v1.6: "kanal analizi yazan yeri aç", "Kaydet butonunu bul"
    "yazan", "yazani", "yazana", "yazanin", "diyen", "diyene", "yer", "yeri", "yere", "yerine", "kisim", "kismi", "kismini", "yaziya", "yaziyi", "yazisini", "butonunu", "butonu", "buton", "dugmesini", "dugmeyi",
    "dugme", "linkini", "linki", "sekmesini", "bolumunu", "bolume", "simgesini", "ikonunu", "sayfasina", "sayfasini", "olan", "olana",
];

/// v1.6: endings that say "take me there" by themselves ("mesajlar kısmına sol taraftaki").
const PLACES: &[&str] = &["kismina", "bolumune", "sekmesine", "butonuna", "dugmesine", "menusune", "linkine", "sayfasina"];
/// … and words that mean: it is written on the screen.
const WRITTEN: &[&str] = &["yazan", "yazani", "yazana", "diyen", "diyene", "yazisina", "yazisini", "butonunu", "butonu", "dugmesini", "dugmeyi", "linkini"];

/// Said on the way to the command ("ne yap biliyor musun, bana git Discord'u aç").
const ASIDES: &[&[&str]] = &[
    &["ne", "yap", "biliyor", "musun"],
    &["ne", "yapacaksin", "biliyor", "musun"],
    &["biliyor", "musun"],
    &["bak", "simdi"],
    &["dinle", "simdi"],
    &["bana", "git"],
    &["bi", "git"],
    &["bir", "git"],
    &["git", "bana"],
];

const FILLERS: &[&str] = &[
    "buradan", "burda", "burada", "surdan", "suradan", "ordan", "orda", "orada", "sonra", "haydi",
    "lutfen", "hemen", "simdi", "bi", "bir", "hadi", "kanka", "abi", "reis", "bana", "please", "hey", "phase", "tamam", "ok",
    "okay", "can", "for me", "oradan", "burdan",
    "evet", "peki", "oncelikle", "once", "yani", "iste", "hizlica", "hizli", "ee", "eee", "ya", "sey",
];

const OPEN_VERBS: [&str; 7] = ["ac", "baslat", "calistir", "gir", "git", "gel", "gec"];

/// "soldaki mesajlar" → ("mesajlar", left): where on the screen, not part of the name.
const POSITIONS: &[(&str, &str)] = &[
    ("soldaki", "left"), ("soldan", "left"), ("sol", "left"), ("left", "left"),
    ("sagdaki", "right"), ("sagdan", "right"), ("sag", "right"), ("right", "right"),
    ("ustteki", "top"), ("yukaridaki", "top"), ("ust", "top"), ("top", "top"),
    ("alttaki", "bottom"), ("asagidaki", "bottom"), ("alt", "bottom"), ("bottom", "bottom"),
    ("solda", "left"), ("sagda", "right"), ("yukarida", "top"), ("yukarda", "top"), ("yukaridan", "top"), ("yukardaki", "top"), ("ustte", "top"),
    ("asagida", "bottom"), ("asagidan", "bottom"), ("altta", "bottom"),
];
const POSITION_NOISE: &[&str] = &["oradaki", "suradaki", "buradaki", "ekrandaki", "sayfadaki", "menudeki", "yandaki", "kenardaki", "taraftaki", "tarafta", "taraftan", "tarafindaki", "tarafinda", "taraf"];

/// Turkish suffix chains (folded), longest first: plural, possessive, case.
const STEM_SUFFIXES: [&str; 47] = [
    "larindan", "lerinden", "larimiz", "lerimiz", "lariniz", "leriniz", "larina", "lerine", "larini", "lerini", "larinda", "lerinde",
    "lari", "leri", "lar", "ler", "imiz", "iniz", "umuz", "unuz", "ndan", "nden", "nin", "nun", "dan", "den", "tan", "ten",
    "nda", "nde", "na", "ne", "ya", "ye", "yi", "yu", "da", "de", "ta", "te", "im", "in", "um", "un", "si", "su", "i",
];

/// A crude Turkish stem: suffixes peeled off while at least 3 letters stay
/// ("kanallarıma" → "kanal", "Kanalınız" → "kanal", "videolarım" → "video", "mesajlar" → "mesaj").
pub fn stem_word(w: &str) -> String {
    let mut w: String = norm_name(w).replace(' ', "");
    loop {
        let before = w.len();
        for suf in STEM_SUFFIXES.iter().chain(["a", "e", "u"].iter()) {
            if w.ends_with(suf) && w.len() >= suf.len() + 3 {
                w.truncate(w.len() - suf.len());
                break;
            }
        }
        if w.len() == before {
            break;
        }
    }
    w
}

/// Folded, punctuation-free text (for matching).
pub fn norm_text(s: &str) -> String {
    norm_name(s)
}

/// Turkish stems of every word.
pub fn stems_of(s: &str) -> Vec<String> {
    stems(s)
}

fn stems(phrase: &str) -> Vec<String> {
    norm_name(phrase).split(' ').filter(|w| !w.is_empty()).map(stem_word).collect()
}
const CLICK_VERBS: [&str; 5] = ["tikla", "bas", "sec", "dokun", "tikl"];

// ── parsing ─────────────────────────────────────────────────────────────────────────────────

fn strip_fillers(words: &mut Vec<String>) {
    loop {
        let before = words.len();
        while words.first().is_some_and(|w| FILLERS.contains(&w.as_str())) {
            words.remove(0);
        }
        while words.last().is_some_and(|w| FILLERS.contains(&w.as_str())) {
            words.pop();
        }
        if words.len() == before {
            break;
        }
    }
}

/// The verb stems a last word (or "… mısın") can be: "açar mısın" → ["ac"], "tıklar mısın" →
/// ["tikla"], "açabilir misin" → ["ac"], "açsana" → ["ac"].
pub(crate) fn verb_forms(words: &[String]) -> Option<(Vec<String>, usize)> {
    verb_at_end(words)
}

fn verb_at_end(words: &[String]) -> Option<(Vec<String>, usize)> {
    let n = words.len();
    let last = words.last()?;
    let polite = ["misin", "musun", "misiniz", "musunuz", "mi"];
    let (w, used) = if polite.contains(&last.as_str()) && n >= 2 { (words[n - 2].clone(), 2) } else { (last.clone(), 1) };
    let mut stem = w.clone();
    for suf in ["abilir", "ebilir", "sana", "sene", "iver", "uver", "yiver"] {
        if stem.len() > suf.len() + 1 && stem.ends_with(suf) {
            stem.truncate(stem.len() - suf.len());
            break;
        }
    }
    let mut out = vec![stem.clone()];
    if used == 2 && stem.ends_with('r') {
        // aorist before "mısın": "açar" "kapatır" "girer" (consonant stems) or "tıklar" "başlar"
        // (vowel stems: just the r)
        out.push(stem[..stem.len() - 1].to_string());
        for suf in ["ar", "er", "ir", "ur"] {
            if stem.len() > suf.len() + 1 && stem.ends_with(suf) {
                out.push(stem[..stem.len() - suf.len()].to_string());
                break;
            }
        }
    }
    Some((out, used))
}

/// A spoken command, parsed: the verb kind, the object name (folded) and a browser if one was
/// named ("operadan instagramı aç", "instagramı chrome'da aç", "opera üzerinden youtube'a gir").
#[derive(Debug, Clone, PartialEq)]
struct Command {
    click: bool,
    verb: String,
    name: String,
    browser: Option<String>,
}

pub(crate) fn browser_word(w: &str) -> Option<&'static str> {
    let w = w.replace('\'', "");
    for (word, hint) in BROWSERS {
        if let Some(rest) = w.strip_prefix(word) {
            if ["dan", "den", "tan", "ten", "da", "de", "ta", "te", "nden", "ndan"].contains(&rest) {
                return Some(if hint.is_empty() { "*" } else { hint });
            }
        }
    }
    None
}

/// "ne yap biliyor musun bana git Discord'u aç" → "Discord'u aç" (v1.6).
fn strip_asides(words: &mut Vec<String>) {
    loop {
        strip_fillers(words);
        let hit = ASIDES.iter().find(|a| words.len() > a.len() && words.iter().zip(a.iter()).all(|(w, x)| w == x));
        // a lone "git" before another verb: "git Discord'u aç"
        let go = words.len() >= 3 && words[0] == "git" && verb_at_end(words).is_some_and(|(v, _)| v.iter().any(|v| OPEN_VERBS.contains(&v.as_str()) || CLICK_VERBS.contains(&v.as_str())));
        match hit {
            Some(a) => drop(words.drain(..a.len())),
            None if go => drop(words.remove(0)),
            None => break,
        }
    }
}

fn parse_command(text: &str) -> Option<Command> {
    let f = fold(text);
    let mut words: Vec<String> = f.split(' ').map(String::from).filter(|w| !w.is_empty()).collect();
    strip_asides(&mut words);
    // said after the rest: "mesajlara tıkla sol taraftaki" (v1.6)
    let is_pos = |w: &String| POSITIONS.iter().any(|(p, _)| p == w) || POSITION_NOISE.contains(&w.as_str());
    let tail = words.iter().rev().take_while(|w| is_pos(w)).count();
    if tail > 0 && tail < words.len() {
        words.rotate_right(tail);
    }
    if words.is_empty() {
        return None;
    }
    // a browser named anywhere: "operadan", "chrome'da", "opera üzerinden"
    let mut browser = None;
    let mut i = 0;
    while i < words.len() {
        if let Some(b) = browser_word(&words[i]) {
            browser = Some(b.to_string());
            words.remove(i);
            continue;
        }
        if i + 1 < words.len() && words[i + 1] == "uzerinden" {
            if let Some((_, hint)) = BROWSERS.iter().find(|(w, _)| *w == words[i].replace('\'', "")) {
                browser = Some(if hint.is_empty() { "*".to_string() } else { hint.to_string() });
                words.drain(i..i + 2);
                continue;
            }
        }
        i += 1;
    }
    strip_fillers(&mut words);
    if words.is_empty() {
        return None;
    }
    // English: "open spotify", "launch the calculator app", "click send", "press save"
    let first = words[0].clone();
    let en_open = ["open", "launch", "start", "run", "go"].contains(&first.as_str());
    let en_click = ["click", "press", "tap", "select", "choose"].contains(&first.as_str());
    if (en_open || en_click) && words.len() >= 2 {
        let mut rest: Vec<String> = words[1..].to_vec();
        while rest.first().is_some_and(|w| ["the", "to", "on"].contains(&w.as_str())) {
            rest.remove(0);
        }
        while rest.last().is_some_and(|w| ["app", "application", "please", "up", "button", "tab", "link"].contains(&w.as_str())) {
            rest.pop();
        }
        let name = clean_name(rest)?;
        let verb = if en_click { "tikla" } else { "ac" };
        return Some(Command { click: en_click, verb: verb.into(), name, browser });
    }
    let (stems, used) = verb_at_end(&words)?;
    let verb = stems.iter().find(|v| OPEN_VERBS.contains(&v.as_str()) || CLICK_VERBS.contains(&v.as_str())).cloned();
    // no verb at all, but a place to go to: "mesajlar kısmına" (v1.6)
    let (verb, used) = match verb {
        Some(v) => (v, used),
        None if words.len() >= 2 && PLACES.contains(&words[words.len() - 1].as_str()) => ("gir".to_string(), 0),
        None => return None,
    };
    let mut click = CLICK_VERBS.contains(&verb.as_str());
    let mut rest: Vec<String> = words[..words.len() - used].to_vec();
    strip_fillers(&mut rest);
    while rest.last().is_some_and(|w| NOISE.contains(&w.as_str())) {
        // "… yazan yeri aç": those very words on the screen
        click |= rest.last().is_some_and(|w| WRITTEN.contains(&w.as_str()));
        rest.pop();
    }
    let name = clean_name(rest)?;
    Some(Command { click, verb: if click { "tikla".into() } else { verb }, name, browser })
}

/// "soldaki mesajlar" → ("mesajlar", Some("left")).
fn split_position(name: &str) -> (String, Option<&'static str>) {
    let mut side = None;
    let words: Vec<&str> = name
        .split(' ')
        .filter(|w| {
            let w2 = w.replace('\'', "");
            if let Some((_, s)) = POSITIONS.iter().find(|(p, _)| *p == w2) {
                side = Some(*s);
                return false;
            }
            !POSITION_NOISE.contains(&w2.as_str())
        })
        .collect();
    let rest = words.join(" ");
    if rest.is_empty() {
        (name.to_string(), None)
    } else {
        (rest, side)
    }
}

fn clean_name(rest: Vec<String>) -> Option<String> {
    if rest.is_empty() || rest.len() > 4 {
        return None;
    }
    let joined = rest.join(" ");
    let compound = [" ve ", " sonra ", " ardindan ", " and ", " then ", " ile ", " icin ", " uzerinden "];
    if compound.iter().any(|c| format!(" {joined} ").contains(c)) || joined.chars().count() < 2 {
        return None;
    }
    Some(joined)
}

/// "operayi" → ["operayi", "opera", "operay"]; "opera'yi" → ["opera"].
pub(crate) fn candidates(name: &str) -> Vec<String> {
    let mut words: Vec<String> = name.split(' ').map(String::from).collect();
    let last = words.pop().unwrap_or_default();
    let head = if words.is_empty() { String::new() } else { format!("{} ", words.join(" ")) };
    if let Some(i) = last.rfind('\'') {
        return vec![format!("{head}{}", &last[..i])];
    }
    let mut out = vec![format!("{head}{last}")];
    for suf in SUFFIXES {
        if last.len() >= suf.len() + 2 && last.ends_with(suf) {
            let c = format!("{head}{}", &last[..last.len() - suf.len()]);
            if !out.contains(&c) {
                out.push(c);
            }
        }
    }
    out
}

fn table_hit<'a, T>(cands: &[String], rows: &'a [T], names: impl Fn(&'a T) -> &'a [&'a str]) -> Option<&'a T> {
    for c in cands {
        for r in rows {
            if names(r).contains(&c.as_str()) {
                return Some(r);
            }
        }
    }
    None
}

const MEDIA: [(&[&str], &str, &str, u32, &str); 6] = [
    (&["sesi ac", "sesi artir", "sesi arttir", "sesi yukselt", "sesi biraz ac", "sesi biraz artir", "sesi yukari al", "ses ac",
       "sesi acar misin", "volume up", "turn up the volume", "turn the volume up", "louder"],
     "volumeup", "Ses açıldı.", 5, "volume_up"),
    (&["sesi kis", "sesi azalt", "sesi dusur", "sesi biraz kis", "sesi biraz azalt", "ses kis", "sesi kisar misin",
       "volume down", "turn down the volume", "turn the volume down", "quieter"],
     "volumedown", "Ses kısıldı.", 5, "volume_down"),
    (&["sesi kapat", "sessize al", "sesi sustur", "sesi kes", "sesi kapatir misin", "mute", "unmute", "sesi geri ac"],
     "volumemute", "Ses kapatıldı/açıldı.", 1, "mute"),
    (&["muzigi durdur", "muzigi duraklat", "sarkiyi durdur", "sarkiyi duraklat", "muzigi devam ettir", "sarkiyi devam ettir",
       "pause the music", "resume the music", "play pause"],
     "playpause", "Müzik durduruldu/devam ediyor.", 1, "play_pause"),
    (&["sonraki sarki", "sonraki sarkiya gec", "sarkiyi gec", "siradaki sarki", "sonraki parca", "next song", "next track", "skip song"],
     "nexttrack", "Sonraki şarkı.", 1, "next"),
    (&["onceki sarki", "onceki sarkiya gec", "onceki parca", "previous song", "previous track"],
     "prevtrack", "Önceki şarkı.", 1, "previous"),
];

fn media(text: &str) -> Option<Quick> {
    let f = fold(text).replace('\'', "");
    let mut words: Vec<String> = f.split(' ').map(String::from).filter(|w| !w.is_empty()).collect();
    strip_fillers(&mut words);
    let p = words.join(" ");
    for (phrases, keys, label, repeat, what) in MEDIA {
        if phrases.contains(&p.as_str()) {
            return Some(Quick::Keys { label: label.into(), keys: keys.into(), repeat, what });
        }
    }
    None
}

fn domain_like(c: &str) -> bool {
    let tlds = [".com", ".net", ".org", ".io", ".ai", ".tv", ".tr", ".dev", ".app", ".co", ".me", ".gg"];
    !c.contains(' ') && c.contains('.') && tlds.iter().any(|t| c.ends_with(t)) && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
}

/// A folded word that identifies an app's window / process / taskbar button: the first word of
/// its shortcut name that is not generic ("Opera GX tarayıcı" → "opera").
pub fn app_hint(name: &str) -> String {
    let n = norm_name(name);
    let skip = ["microsoft", "google", "the", "windows"];
    n.split(' ').find(|w| w.len() >= 3 && !skip.contains(w)).or_else(|| n.split(' ').next()).unwrap_or("").to_string()
}

/// "Spotify'ı kapat", "operayı küçült" (v1.6): a window operation on an app by its name.
fn app_window(text: &str, idx: &AppIndex) -> Option<Quick> {
    let f = fold(text);
    let mut words: Vec<String> = f.split(' ').map(String::from).filter(|w| !w.is_empty()).collect();
    strip_asides(&mut words);
    let (stems, used) = verb_at_end(&words)?;
    let op = stems.iter().find_map(|v| match v.as_str() {
        "kapat" | "kapa" => Some("close"),
        "kucult" => Some("minimize"),
        "buyut" => Some("maximize"),
        _ => None,
    })?;
    let mut rest: Vec<String> = words[..words.len() - used].to_vec();
    strip_fillers(&mut rest);
    while rest.last().is_some_and(|w| matches!(w.as_str(), "uygulamasini" | "uygulamayi" | "programini" | "penceresini" | "da" | "de")) {
        rest.pop();
    }
    if rest.is_empty() || rest.len() > 3 {
        return None;
    }
    let cands = candidates(&rest.join(" "));
    if cands.iter().any(|c| matches!(c.as_str(), "bilgisayar" | "pc" | "windows" | "phase" | "feyz") || (!idx.os.windows() && matches!(c.as_str(), "mac" | "macbook" | "linux")) || NOT_APPS.contains(&c.as_str())) {
        return None;
    }
    let (label, hint) = if let Some((o, _)) = idx.own(&cands) {
        (o.label.to_string(), o.hint.to_string())
    } else if let Some((_, label, _, _)) = table_hit(&cands, &BUILTINS, |r| r.0).filter(|r| idx.os.windows() && !r.3.starts_with("keys:")) {
        (label.to_string(), app_hint(label))
    } else if let Some((_, a)) = idx.find(&cands).filter(|(s, _)| *s >= 80) {
        (a.name.clone(), app_hint(&a.name))
    } else {
        let (_, label, _, _) = table_hit(&cands, &PROTOCOL_APPS, |r| r.0)?;
        (label.to_string(), app_hint(label))
    };
    Some(Quick::Win { op, label, hint })
}

/// The instant plan for a task, or None (→ the agent). `has_handler("whatsapp")` tells whether
/// a URL scheme is registered (= the app is installed).
pub fn plan(text: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool) -> Option<Quick> {
    if text.chars().count() > 80 {
        return None;
    }
    if let Some(q) = media(text).or_else(|| crate::instant::plan_on(text, idx.os)) {
        return Some(q);
    }
    if let Some(q) = app_window(text, idx) {
        return Some(q);
    }
    let cmd = parse_command(text)?;
    let cands = candidates(&cmd.name);
    let click = |cmd: &Command| {
        let (n, side) = split_position(&cmd.name);
        Some(Quick::Click { name: n.replace('\'', ""), cands: candidates(&n), side, strict: !cmd.click })
    };
    if cmd.click {
        return click(&cmd);
    }
    let site = |label: &str, url: &str| Some(Quick::Site { label: label.into(), url: url.into(), browser: cmd.browser.clone() });
    if let Some(c) = cands.iter().find(|c| domain_like(c)) {
        return site(c, c);
    }
    if cmd.browser.is_some() {
        // "operadan instagramı aç": it is a web site, whatever else matches
        if let Some((_, label, url)) = table_hit(&cands, &SITES, |r| r.0) {
            return site(label, url);
        }
        if let Some((_, label, _, web)) = table_hit(&cands, &PROTOCOL_APPS, |r| r.0).filter(|r| !r.3.is_empty()) {
            return site(label, web);
        }
    }
    if !idx.os.windows() {
        if let Some((o, a)) = idx.own(&cands) {
            // (nothing of the kind is installed: the agent sees what there is)
            return a.map(|a| Quick::App { label: o.label.into(), en: o.en.into(), search: a.name.clone(), hint: format!("{}|{}", o.hint, fold(&a.name)) });
        }
        if let Some((_, label, en, path)) = table_hit(&cands, &UNIX_FOLDERS, |r| r.0) {
            return Some(Quick::Folder { label: label.to_string(), en: en.to_string(), path: path.to_string() });
        }
    }
    if let Some((_, label, en, how)) = table_hit(&cands, &BUILTINS, |r| r.0).filter(|_| idx.os.windows()) {
        return Some(match how.strip_prefix("keys:") {
            Some(keys) => Quick::Hotkey { label: label.to_string(), en: en.to_string(), keys: keys.to_string() },
            None => Quick::App { label: label.to_string(), en: en.to_string(), search: label.to_string(), hint: app_hint(label) },
        });
    }
    if let Some((_, label, en, path)) = table_hit(&cands, &FOLDERS, |r| r.0).filter(|_| idx.os.windows()) {
        return Some(Quick::Folder { label: label.to_string(), en: en.to_string(), path: path.to_string() });
    }
    let app = idx.find(&cands);
    let exact_app = app.filter(|(s, _)| *s >= 90).map(|(_, a)| a);
    if exact_app.is_none()
        && cands.iter().any(|c| NOT_APPS.contains(&c.as_str()) || c.split(' ').any(|w| NOT_APPS.contains(&w)))
    {
        return None;
    }
    // risky tools stay with the agent (phase asks the user before opening them)
    let risky = ["cmd", "komut istemi", "powershell", "terminal", "regedit", "kayit defteri", "diskpart", "bcdedit"];
    if cands.iter().any(|c| risky.iter().any(|r| c.contains(r)) || (!idx.os.windows() && crate::safety::system_tool(c))) {
        return None;
    }
    if let Some((_, label, url)) = table_hit(&cands, &SITES, |r| r.0) {
        return site(label, url);
    }
    if let Some((_, a)) = app {
        return Some(Quick::App { label: a.name.clone(), en: a.name.clone(), search: a.name.clone(), hint: app_hint(&a.name) });
    }
    if let Some((_, label, scheme, web)) = table_hit(&cands, &PROTOCOL_APPS, |r| r.0) {
        if idx.os.windows() && has_handler(scheme) {
            return Some(Quick::App { label: label.to_string(), en: label.to_string(), search: label.to_string(), hint: app_hint(label) });
        }
        if !web.is_empty() {
            return site(label, web);
        }
        return None;
    }
    // "mesajlara gir", "ayarları aç": probably something on the screen → try clicking it (the
    // agent takes over when nothing by that name is visible)
    if cmd.name.split(' ').count() <= 3 {
        // "YouTube'da bir şeyler aç": a place and a wish, not the name of something here (v2.0)
        return click(&cmd).filter(|q| !matches!(q, Quick::Click { strict: true, .. }) || prelude(text, idx, has_handler).is_none());
    }
    None
}

/// v1.4: where a task for the agent begins. "Discord'dan Volkan'a selam yaz", "youtube'da lofi
/// aç", "instagramdan mesajlarıma bak": the first thing the agent did was to bring that app up or
/// type that address — a whole model turn (2.5–8 s). phase does it itself, right away, and the
/// agent starts on the right screen.
pub fn prelude(text: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool) -> Option<Quick> {
    if text.chars().count() > 260 {
        return None;
    }
    let raw: Vec<&str> = text.split_whitespace().collect();
    let words: Vec<String> = raw.iter().map(|w| fold(w).replace('\'', "")).collect();
    // named near the start, as the place where things happen: "… da / de / dan / den"
    let place = |w: &str| {
        ["ndan", "nden", "nda", "nde", "dan", "den", "tan", "ten", "da", "de", "ta", "te"]
            .iter()
            .filter_map(|s| w.strip_suffix(s))
            .filter(|b| b.chars().count() >= 4)
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let skip = |w: &str| FILLERS.contains(&w) || w.is_empty();
    // v1.6: "Discord'u aç, pixelay'a mesaj yaz": its first part is an app or a site to open
    let parts = crate::parts::split(text);
    if parts.len() >= 2 {
        if let Some(q @ (Quick::App { .. } | Quick::Site { .. })) = plan(&parts[0], idx, has_handler) {
            return Some(q);
        }
    }
    let start: Vec<usize> = (0..words.len()).filter(|i| !skip(&words[*i])).take(3).collect();
    let browser = start.iter().find_map(|i| browser_word(&words[*i])).map(String::from);
    for &i in &start {
        let names = place(&words[i]);
        if names.is_empty() || browser_word(&words[i]).is_some() {
            continue;
        }
        let app = || {
            idx.find(&names).filter(|(s, _)| *s >= 90).map(|(_, a)| Quick::App { label: a.name.clone(), en: a.name.clone(), search: a.name.clone(), hint: app_hint(&a.name) })
        };
        if let Some((_, label, url)) = table_hit(&names, &SITES, |r| r.0) {
            let rest: Vec<usize> = (0..words.len()).filter(|k| *k != i && browser_word(&words[*k]).is_none()).collect();
            let url = opening(label, url, &rest.iter().map(|k| (raw[*k], words[*k].as_str())).collect::<Vec<_>>());
            return Some(Quick::Site { label: label.to_string(), url, browser });
        }
        if browser.is_none() {
            if let Some(q) = app() {
                return Some(q);
            }
        }
        if let Some((_, label, scheme, web)) = table_hit(&names, &PROTOCOL_APPS, |r| r.0) {
            if browser.is_none() && idx.os.windows() && has_handler(scheme) {
                return Some(Quick::App { label: label.to_string(), en: label.to_string(), search: label.to_string(), hint: app_hint(label) });
            }
            if !web.is_empty() {
                return Some(Quick::Site { label: label.to_string(), url: web.to_string(), browser });
            }
        }
    }
    None
}

/// The address a task on a site begins at: YouTube's results for "youtube'da lofi aç",
/// Instagram's inbox for messages, else its start page.
fn opening(label: &str, home: &str, rest: &[(&str, &str)]) -> String {
    let has = |l: &[&str]| rest.iter().any(|(_, w)| l.iter().any(|x| w.starts_with(x)));
    if label == "Instagram" && has(&["mesaj", "dm"]) {
        return "instagram.com/direct/inbox/".into();
    }
    if label != "YouTube" {
        return home.into();
    }
    // something to watch, named by its own words: not a place on the site, not "the first one"
    let own = [
        "kanal", "abone", "gecmis", "bildirim", "video", "ayar", "short", "yorum", "profil", "ilk", "son", "ikinci", "ucuncu", "bu", "su", "mesaj", "analiz", "istatistik", "liste", "begen", "studyo", "studio", "ana",
        "rastgele", "sonra", "ve", "yaz", "gir", "tikla", "bak", "benim",
    ];
    let mut q: Vec<(&str, &str)> = rest.iter().filter(|(_, w)| !FILLERS.contains(w)).copied().collect();
    let polite = q.last().is_some_and(|(_, w)| matches!(*w, "misin" | "musun"));
    if polite {
        q.pop();
    }
    let verb = q.pop().map(|(_, w)| w).unwrap_or("");
    let watch = ["ac", "acar", "oynat", "oynatir", "cal", "calar", "izlet", "bul", "bulur", "koy", "acsana"].contains(&verb);
    if !watch || q.is_empty() || q.len() > 8 || q.iter().any(|(_, w)| own.iter().any(|o| w == o || (o.len() >= 5 && w.starts_with(o)))) {
        return home.into();
    }
    let words = q.iter().map(|(r, _)| *r).collect::<Vec<_>>().join(" ");
    format!("youtube.com/results?search_query={}", crate::instant::encode(words.trim_matches(|c: char| ",.!?".contains(c))))
}

/// The visible element a click command means: the best name match (exact, word, Turkish stem
/// — "kanallarım" finds "Kanalınız" —, prefix, one-letter slip), foreground window first (elements
/// outside `work` — the taskbar — only when nothing else matches), on the `side` asked for.
/// Elements are (role, name, x1,y1,x2,y2). Returns the index.
pub fn pick_element(
    elements: &[(String, String, (i32, i32, i32, i32))],
    cands: &[String],
    work: (i32, i32, i32, i32),
    side: Option<&str>,
) -> Option<usize> {
    pick_element_scored(elements, cands, work, side).map(|(i, _)| i)
}

/// [`pick_element`] with the match score (100 = the exact name). A side the user named
/// ("soldaki") is a requirement, not a preference (v1.0).
pub fn pick_element_scored(
    elements: &[(String, String, (i32, i32, i32, i32))],
    cands: &[String],
    work: (i32, i32, i32, i32),
    side: Option<&str>,
) -> Option<(usize, i32)> {
    let strong = ["button", "link", "hyperlink", "menuitem", "tab", "tabitem", "listitem", "treeitem"];
    let weak = ["checkbox", "radiobutton", "splitbutton", "combobox", "edit", "image", "text", "dataitem", "menu"];
    let cand_stems: Vec<Vec<String>> = cands.iter().map(|c| stems(&c.replace('\'', ""))).collect();
    let mut best: Option<(i32, usize)> = None;
    for (i, (role, name, bb)) in elements.iter().enumerate() {
        let n = norm_name(name);
        if n.is_empty() || (bb.2 - bb.0) < 3 || (bb.3 - bb.1) < 3 || n.chars().count() > 90 {
            continue;
        }
        let mut sc = name_score(name, &n, cands, &cand_stems);
        if sc == 0 {
            continue;
        }
        let r = role.to_lowercase();
        if strong.contains(&r.as_str()) {
            sc += 8;
        } else if weak.contains(&r.as_str()) {
            sc += 2;
        }
        // a short label is what people name; a long sentence that merely contains it is not
        sc -= (n.split(' ').count() as i32 - 3).max(0) * 3;
        let (cx, cy) = ((bb.0 + bb.2) / 2, (bb.1 + bb.3) / 2);
        let inside = cx >= work.0 && cx <= work.2 && cy >= work.1 && cy <= work.3;
        if !inside {
            sc -= 30; // the taskbar: only if nothing in the window matches
        }
        let (mx, my) = ((work.0 + work.2) / 2, (work.1 + work.3) / 2);
        let on_side = match side {
            Some("left") => cx < mx,
            Some("right") => cx > mx,
            Some("top") => cy < my,
            Some("bottom") => cy > my,
            _ => true,
        };
        if !on_side {
            continue;
        }
        if best.is_none_or(|b| sc > b.0) {
            best = Some((sc, i));
        }
    }
    best.filter(|b| b.0 >= 40).map(|b| (b.1, b.0))
}

/// v1.4: how a word *looks*: letters OCR mixes up are the same ("Analiz1er" = "Analizler").
fn look(norm: &str) -> String {
    norm.replace("rn", "m").replace("vv", "w").chars().map(|c| match c {
        'l' | '1' | '|' | '!' | 'j' | 't' => 'i',
        '0' | 'q' => 'o',
        '5' => 's',
        '8' => 'b',
        c => c,
    }).collect()
}

/// How well `name` (its folded form `n`) fits what the user said; 100 = exactly, 0 = not at all.
fn name_score(name: &str, n: &str, cands: &[String], cand_stems: &[Vec<String>]) -> i32 {
    let ns = stems(name);
    let ln = look(n);
    let mut sc = 0;
    for (ci, c) in cands.iter().enumerate() {
        let c = norm_name(&c.replace('\'', ""));
        let len = c.chars().count();
        if len < 2 {
            continue;
        }
        let cs = &cand_stems[ci];
        let contiguous = !cs.is_empty() && ns.windows(cs.len()).any(|w| w == cs.as_slice());
        let slip = |a: &str, b: &str| {
            // the first letter right, one or two wrong in a long name (a misread, a mis-heard word)
            let k = a.chars().count().min(b.chars().count());
            k >= 7 && a.chars().next() == b.chars().next() && lev(a, b) <= if k >= 11 { 2 } else { 1 }
        };
        let s = if n == c {
            100
        } else if !cs.is_empty() && ns == *cs {
            94
        } else if len >= 4 && ln == look(&c) {
            90
        } else if n.starts_with(&format!("{c} ")) || (n.starts_with(&c) && len >= 4) {
            82
        } else if contiguous {
            78
        } else if slip(&ln, &look(&c)) {
            76
        } else if n.split(' ').any(|w| w == c) {
            74
        } else if cs.iter().all(|x| x.len() >= 3 && ns.iter().any(|y| y.starts_with(x.as_str()) || (y.len() >= 4 && x.starts_with(y.as_str())))) {
            66
        } else if cut_title(n, &c).is_some() {
            cut_title(n, &c).unwrap_or(0)
        } else if len >= 4 && n.contains(&c) {
            58
        } else if len >= 5 && n.split(' ').any(|w| w.chars().count() >= 5 && lev(w, &c) <= 1) {
            50
        } else {
            0
        };
        sc = sc.max(s - ci as i32);
    }
    sc
}

/// v1.6: `n` is the beginning of what was asked for, cut off by the screen ("Kanal analizi -
/// YouTube Stu" in a narrow tab for "Kanal analizi - YouTube"); the more of it, the surer.
fn cut_title(n: &str, c: &str) -> Option<i32> {
    let (a, b) = (n.chars().count(), c.chars().count());
    if a < 8 || a >= b || a * 100 < b * 45 || !c.starts_with(n) {
        return None;
    }
    Some(68 + (18 * a / b) as i32)
}

/// v1.4: the one place on the screen that says just this ("videolarımıza gir" ↔ "Videolarınız"),
/// or None when there are none or several (then somebody has to look at the picture).
pub fn only_phrase(phrases: &[(String, String, (i32, i32, i32, i32))], cands: &[String], work: (i32, i32, i32, i32), side: Option<&str>) -> Option<usize> {
    let cand_stems: Vec<Vec<String>> = cands.iter().map(|c| stems(&c.replace('\'', ""))).collect();
    let mut hits: Vec<(usize, i32)> = Vec::new();
    for (i, (_, name, bb)) in phrases.iter().enumerate() {
        let n = norm_name(name);
        let sc = name_score(name, &n, cands, &cand_stems);
        let (cx, cy) = ((bb.0 + bb.2) / 2, (bb.1 + bb.3) / 2);
        let on = match side {
            Some("left") => cx < (work.0 + work.2) / 2,
            Some("right") => cx > (work.0 + work.2) / 2,
            Some("top") => cy < (work.1 + work.3) / 2,
            Some("bottom") => cy > (work.1 + work.3) / 2,
            _ => true,
        };
        if sc >= 87 && on && n.chars().count() >= 4 {
            hits.push((i, sc));
        }
    }
    let best = hits.iter().max_by_key(|h| h.1)?.0;
    let b = phrases[best].2;
    let apart = |o: (i32, i32, i32, i32)| o.2 < b.0 || o.0 > b.2 || o.3 < b.1 || o.1 > b.3;
    (!hits.iter().any(|(i, _)| apart(phrases[*i].2))).then_some(best)
}

/// OCR words → clickable phrases: every word and every run of 2–3 words on the same line.
pub fn ocr_phrases(words: &[(String, (i32, i32, i32, i32), u32)]) -> Vec<(String, String, (i32, i32, i32, i32))> {
    let mut out = Vec::new();
    for i in 0..words.len() {
        let mut text = String::new();
        let mut bb = words[i].1;
        for j in i..(i + 3).min(words.len()) {
            if words[j].2 != words[i].2 {
                break;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&words[j].0);
            let b = words[j].1;
            bb = (bb.0.min(b.0), bb.1.min(b.1), bb.2.max(b.2), bb.3.max(b.3));
            out.push(("text".to_string(), text.clone(), bb));
        }
        // v1.6: the whole line too ("@pixelayy kullanıcısına mesaj gönder" is four words)
        if i == 0 || words[i - 1].2 != words[i].2 {
            let line: Vec<_> = words[i..].iter().take_while(|w| w.2 == words[i].2).take(12).collect();
            if line.len() > 3 {
                let bb = line.iter().skip(1).fold(line[0].1, |b, w| (b.0.min(w.1 .0), b.1.min(w.1 .1), b.2.max(w.1 .2), b.3.max(w.1 .3)));
                out.push(("text".to_string(), line.iter().map(|w| w.0.as_str()).collect::<Vec<_>>().join(" "), bb));
            }
        }
    }
    out
}

/// What the sentence can lean on: whom YouTube was last searched for, and whether YouTube is in
/// front (v1.9).
#[derive(Debug, Clone, Default)]
pub struct Around {
    pub known: Option<String>,
    pub there: bool,
    /// v2.0: Spotify or Discord is in front
    pub inside: crate::seek::In,
}

/// How an app of that name is brought up; None when it is not installed.
pub(crate) fn opener<'a>(idx: &'a AppIndex, has_handler: &'a dyn Fn(&str) -> bool) -> impl Fn(&str) -> Option<Quick> + 'a {
    move |app| plan(&format!("{app}'ı aç"), idx, has_handler).filter(|q| matches!(q, Quick::App { .. }))
}

/// The clauses of a sentence in its own words: cut at commas, "ve", "sonra", "oradan" …
/// (v1.9: 1.8 cut the folded text, and searched for "serap ozkan'i").
pub(crate) fn raw_clauses(text: &str) -> Vec<String> {
    let c: Vec<char> = text.chars().collect();
    let mut marked = String::with_capacity(text.len() + 8);
    for (i, ch) in c.iter().enumerate() {
        let digit = |k: Option<usize>| k.and_then(|k| c.get(k)).is_some_and(|x| x.is_ascii_digit());
        let cut = match ch {
            ',' => !(digit(i.checked_sub(1)) && digit(Some(i + 1))),
            ';' | '\n' => true,
            // ("5. bölüm" is one thing)
            '.' => c.get(i + 1).is_some_and(|n| n.is_whitespace()) && !(digit(i.checked_sub(1)) && c.get(i + 2).is_some_and(|n| n.is_lowercase())),
            _ => false,
        };
        if cut { marked.push_str(" \u{1} ") } else { marked.push(*ch) }
    }
    let mut out: Vec<Vec<&str>> = vec![vec![]];
    for w in marked.split_whitespace() {
        let f = fold(w);
        if w == "\u{1}" || matches!(f.trim(), "ve" | "sonra" | "sonrasinda" | "ardindan" | "oradan" | "ordan" | "buradan" | "then" | "and") {
            if f.trim() == "sonra" && out.last().is_some_and(|l| l.last().is_some_and(|x| fold(x) == "daha")) {
                out.last_mut().unwrap().pop();
            }
            out.push(vec![]);
        } else {
            out.last_mut().unwrap().push(w);
        }
    }
    out.into_iter().map(|l| l.join(" ")).filter(|p| p.chars().any(|c| c.is_alphanumeric())).collect()
}

/// "Spotify'ı açıp", "YouTube'u açtıktan" → "Spotify'ı ac": a step that says there is more to come.
fn plain_verb(c: &str) -> Option<String> {
    let (head, last) = c.trim_end().rsplit_once(' ')?;
    let f = fold(last);
    let v = crate::parts::verb_stem(&f).filter(|v| *v != f)?;
    ["ip", "up", "tan", "ten"].iter().any(|e| f.ends_with(e)).then(|| format!("{head} {v}"))
}

/// A chain of simple steps ("YouTube'a gir, kanallarıma tıkla, oradan videolarıma gir"), each one
/// an instant command; None unless every step is one (then the agent does the whole task).
pub fn plan_steps(text: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool) -> Option<Vec<Quick>> {
    plan_steps_in(text, idx, has_handler, &Around::default())
}

pub fn plan_steps_in(text: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool, around: &Around) -> Option<Vec<Quick>> {
    // whatever is in it, it is to be noted and not to be done (phase 1.4)
    if let Some(q) = crate::brain::plan(text) {
        return Some(vec![q]);
    }
    if text.chars().count() > 240 {
        return None;
    }
    // whole sentences first: "10 dakika sonra çayı hatırlat" is not two steps (v1.4)
    if let Some(q) = crate::instant::plan_on(text, idx.os) {
        return Some(vec![q]);
    }
    let mut clauses = raw_clauses(text);
    if clauses.len() <= 1 {
        if let Some(v) = crate::english::plan(text, around.inside, around.there, &opener(idx, has_handler)) {
            return Some(v);
        }
        if let Some(v) = crate::tube::plan(clauses.first().map(|c| c.as_str()).unwrap_or(text), around.known.as_deref(), around.there) {
            return Some(v);
        }
        if let Some(v) = crate::seek::plan(clauses.first().map(|c| c.as_str()).unwrap_or(text), around.inside, &opener(idx, has_handler)) {
            return Some(v);
        }
        if let Some(v) = watch(clauses.first().map(|c| c.as_str()).unwrap_or(text), idx, has_handler) {
            return Some(v);
        }
        // "buradan videolarımıza gir": without the "buradan" (v1.4)
        if let Some(q) = plan(text, idx, has_handler).or_else(|| clauses.first().and_then(|c| plan(c, idx, has_handler))) {
            return Some(vec![q]);
        }
    }
    // v1.6: spoken without a pause, cut at its verbs ("YouTube'u aç yukarıda kanal analizi yazan
    // yeri aç")
    clauses = clauses
        .into_iter()
        .flat_map(|c| if is_step(&c, idx, has_handler) { vec![c] } else { crate::parts::split(&c) })
        .filter(|c| !c.trim().is_empty())
        .collect();
    if clauses.len() <= 1 || clauses.len() > 6 {
        return None;
    }
    let mut steps = Vec::new();
    for (i, c) in clauses.iter().enumerate() {
        // "tell Mia on Discord I'm late and bring bread": where the message ends is not known, and
        // half a message must not go out (phase 1.4)
        if i + 1 < clauses.len() && crate::english::tells(c) {
            return None;
        }
        steps.extend(clause_steps(c, &steps, idx, has_handler, around)?);
    }
    Some(steps)
}

/// One step as it stands, whatever verbs it holds ("… şarkısını bulup aç").
pub(crate) fn is_step(c: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool) -> bool {
    // (in whichever app: the clause before it may open it)
    let inside = |app| crate::seek::plan(c, crate::seek::In { app }, &opener(idx, has_handler)).is_some();
    plan(c, idx, has_handler).is_some() || inside(None) || inside(Some(crate::seek::SPOTIFY))
}

/// One clause of a chain, after `before`.
pub(crate) fn clause_steps(c: &str, before: &[Quick], idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool, around: &Around) -> Option<Vec<Quick>> {
    // whom / what the sentence is about by now
    let mut known = around.known.clone();
    let mut there = around.there;
    let mut inside = around.inside;
    for q in before {
        match q {
            Quick::Seek { app, .. } => (inside.app, there) = (Some(*app), false),
            Quick::App { hint, .. } => inside.app = crate::seek::app_of(hint),
            Quick::Site { .. } | Quick::Folder { .. } | Quick::Hotkey { .. } => inside.app = None,
            _ => {}
        }
        match q {
            Quick::Site { url, .. } => {
                there = url.starts_with("youtube.com");
                known = crate::tube::searched(q);
            }
            Quick::Tube { name, .. } => known = Some(name.clone()).filter(|n| !n.is_empty()),
            Quick::App { .. } | Quick::Folder { .. } | Quick::Hotkey { .. } => there = false,
            _ => {}
        }
    }
    if let Some(v) = crate::english::plan(c, inside, there, &opener(idx, has_handler)) {
        return Some(v);
    }
    let plain = plain_verb(c);
    for c in std::iter::once(c).chain(plain.as_deref()) {
        if let Some(v) = crate::tube::plan(c, known.as_deref(), there) {
            return Some(v);
        }
        if let Some(v) = crate::seek::plan(c, inside, &opener(idx, has_handler)) {
            return Some(v);
        }
        if let Some(v) = watch(c, idx, has_handler) {
            return Some(v);
        }
        // "… bul ve aç": the step before has done it
        if matches!(before.last(), Some(Quick::Seek { .. } | Quick::Tube { .. })) && crate::seek::only_verb(c) {
            return Some(vec![]);
        }
        let Some(mut q) = plan(c, idx, has_handler) else { continue };
        // after the first step we are inside something (a site, an app): "videolarıma gir" is the
        // Videos tab there, not the Videos folder
        if !before.is_empty() && matches!(q, Quick::Folder { .. }) {
            let cmd = parse_command(c)?;
            let (n, side) = split_position(&cmd.name);
            q = Quick::Click { name: n.replace('\'', ""), cands: candidates(&n), side, strict: true };
        }
        return Some(vec![q]);
    }
    None
}

/// v2.0: "YouTube'da lofi hip hop aç": the first video of that search. (The agent did the same in
/// two turns.)
fn watch(c: &str, idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool) -> Option<Vec<Quick>> {
    if crate::parts::split(c).len() > 1 || crate::instant::plan_on(c, idx.os).is_some() {
        return None;
    }
    let q = prelude(c, idx, has_handler)?;
    let Quick::Site { url, browser, .. } = &q else { return None };
    let words = url.strip_prefix("youtube.com/results?search_query=")?;
    // "bir şey", "komik bir şeyler", "canlı yayın": which one is a choice
    let vague = ["sey", "seyler", "birsey", "birseyler", "canli", "film", "dizi", "muzik", "sarki"];
    let f: Vec<String> = c.split_whitespace().map(|w| fold(w).replace('\'', "")).collect();
    if f.iter().any(|w| vague[..5].contains(&w.as_str())) || (words.split('+').count() == 1 && f.iter().any(|w| vague.contains(&w.as_str()))) {
        return None;
    }
    let site = Quick::Site { label: "YouTube".into(), url: url.clone(), browser: browser.clone() };
    Some(vec![site, Quick::Tube { what: "nth", name: String::new(), n: 1 }])
}

/// v2.0: the steps an unfinished clause begins with, whatever comes ("YouTube'da Serap Özkan'ın en
/// son …" is a search for him).
pub(crate) fn clause_ahead(c: &str, before: &[Quick], idx: &AppIndex, has_handler: &dyn Fn(&str) -> bool, around: &Around) -> Vec<Quick> {
    let words: Vec<&str> = c.split_whitespace().collect();
    // whose, and one word more than "en"
    for k in 0..words.len().saturating_sub(2) {
        let f = fold(words[k]);
        let of = ["'in", "'un", "'nin", "'nun"].iter().any(|e| f.ends_with(e));
        if of && matches!(fold(words[k + 1]).as_str(), "en" | "son") {
            let whole = format!("{} en son videosunu aç", words[..=k].join(" "));
            if let Some(v) = clause_steps(&whole, before, idx, has_handler, around) {
                if let [q @ Quick::Site { .. }, Quick::Tube { .. }] = v.as_slice() {
                    return vec![q.clone()];
                }
            }
        }
    }
    let inside = before.iter().rev().find_map(|q| match q {
        Quick::Seek { app, .. } => Some(Some(*app)),
        Quick::App { hint, .. } => Some(crate::seek::app_of(hint)),
        Quick::Site { .. } | Quick::Folder { .. } => Some(None),
        _ => None,
    });
    let inside = crate::seek::In { app: inside.unwrap_or(around.inside.app) };
    crate::seek::ahead(c, inside, &opener(idx, has_handler))
}

/// v1.6: how long (ms) the words of an instant command have to stand still before it is done
/// without the recognizer's final word; 0 = wait for that (it closes, sends or types something, or
/// its sentence may well go on).
pub fn patience(steps: &[Quick]) -> u64 {
    let one = |q: &Quick| match q {
        Quick::App { .. } | Quick::Folder { .. } | Quick::Hotkey { .. } | Quick::Keys { .. } | Quick::Volume { .. } | Quick::Bar { .. } | Quick::Fact { .. } | Quick::Time { .. } => 430,
        // "youtube'da … ara": the name may have another word
        Quick::Site { url, .. } => if url.contains('?') { 650 } else { 430 },
        Quick::Click { strict: false, .. } => 600,
        Quick::Tube { .. } => 430,
        // a message goes out with the final words only
        Quick::Seek { what, .. } => match *what {
            "write" => 0,
            "find" => 650,
            _ => 430,
        },
        Quick::Win { op, .. } if *op != "close" => 430,
        Quick::Do { what, .. } => {
            let calm = ["scroll:", "shot", "zoom:", "seek:", "full", "win:minimize", "win:maximize"].iter().any(|p| what.starts_with(p))
                || matches!(what.as_str(), "key:win+d" | "key:win+left" | "key:win+right" | "key:ctrl+tab" | "key:ctrl+shift+tab" | "key:alt+left" | "key:alt+right" | "key:playpause" | "key:win+tab" | "key:ctrl+t" | "key:ctrl+home" | "key:ctrl+end");
            if calm { 430 } else { 0 }
        }
        _ => 0,
    };
    let all: Vec<u64> = steps.iter().map(one).collect();
    if all.contains(&0) { 0 } else { all.into_iter().max().unwrap_or(0) }
}

/// One-line result for the UI ("Opera Browser açıldı.").
pub fn summary(q: &Quick, lang: &str) -> String {
    let tr = lang == "tr";
    match q {
        Quick::App { label, en, .. } | Quick::Folder { label, en, .. } | Quick::Hotkey { label, en, .. } => {
            if tr { format!("{label} açıldı.") } else { format!("Opened {en}.") }
        }
        Quick::Site { label, .. } => {
            if tr { format!("{label} açıldı.") } else { format!("Opened {label}.") }
        }
        Quick::Click { name, .. } => {
            if tr { format!("“{name}” tıklandı.") } else { format!("Clicked “{name}”.") }
        }
        Quick::Do { label, en, .. } => if tr { label.clone() } else { en.clone() },
        Quick::Win { op, label, .. } => match (*op, tr) {
            ("close", true) => format!("{label} kapatıldı."),
            ("close", _) => format!("Closed {label}."),
            ("minimize", true) => format!("{label} küçültüldü."),
            ("minimize", _) => format!("Minimized {label}."),
            (_, true) => format!("{label} büyütüldü."),
            _ => format!("Maximized {label}."),
        },
        Quick::Bar { .. } => if tr { "Buradayım.".into() } else { "Here I am.".into() },
        Quick::Volume { percent } => if tr { format!("Ses %{percent}.") } else { format!("Volume {percent} %.") },
        Quick::Fact { .. } | Quick::Undo | Quick::Time { .. } | Quick::Brain { .. } => String::new(),
        Quick::Tube { what, name, .. } => match (*what, tr) {
            ("channel", true) => format!("{name} kanalı açıldı."),
            ("channel", _) => format!("Opened {name}’s channel."),
            (_, true) => "Video açıldı.".into(),
            _ => "Opened the video.".into(),
        },
        Quick::Seek { what, name, .. } => match (*what, tr) {
            ("find", true) => format!("“{name}” arandı."),
            ("find", _) => format!("Searched for “{name}”."),
            ("write", true) => format!("Mesaj gönderildi: {name}"),
            ("write", _) => format!("Sent to {name}."),
            ("page" | "dm" | "server" | "channel", true) => format!("{name} açıldı."),
            ("page" | "dm" | "server" | "channel", _) => format!("Opened {name}."),
            (_, true) => "Çalıyor.".into(),
            _ => "Playing.".into(),
        },
        Quick::Say { body, .. } => body.clone(),
        Quick::Timer { secs: 0, clock: None, .. } => if tr { "Hatırlatıcılar iptal edildi.".into() } else { "Reminders cancelled.".into() },
        Quick::Timer { secs, clock, .. } => {
            let when = clock.map(|(h, m)| format!("{h:02}:{m:02}")).unwrap_or_else(|| crate::instant::show_span(*secs, tr));
            match (tr, clock.is_some()) {
                (true, true) => format!("Saat {when} için kuruldu."),
                (true, false) => format!("{when} sonra haber veririm."),
                (false, true) => format!("Set for {when}."),
                (false, false) => format!("I will tell you in {when}."),
            }
        }
        Quick::Keys { label, what, .. } => {
            if tr {
                label.clone()
            } else {
                match *what {
                    "volume_up" => "Volume up.".into(),
                    "volume_down" => "Volume down.".into(),
                    "mute" => "Mute toggled.".into(),
                    "play_pause" => "Play/pause.".into(),
                    "next" => "Next track.".into(),
                    _ => "Previous track.".into(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx() -> AppIndex {
        let dir = std::env::temp_dir().join(format!("phase-apps-{}", crate::util::short_id()));
        let sm = dir.join("Programs");
        for p in [
            "Opera GX tarayıcı.lnk", "Opera Browser.lnk", "Discord Inc/Discord.lnk", "Spotify.lnk", "Google Chrome.lnk",
            "Visual Studio Code/Visual Studio Code.lnk", "Visual Studio Code/Uninstall Visual Studio Code.lnk", "Steam/Steam.lnk",
            "Word.lnk", "Excel.lnk", "Windows PowerShell/Windows PowerShell.lnk", "Startup/Hidden thing.lnk", "Ses Kaydedici.lnk",
            "Counter-Strike 2.url", "notes.txt",
        ] {
            let f = sm.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, b"x").unwrap();
        }
        AppIndex::scan(&[sm])
    }

    fn show(q: Option<Quick>) -> String {
        match q {
            Some(Quick::App { search, hint, .. }) => format!("app:{search}|{hint}"),
            Some(Quick::Site { url, browser, .. }) => format!("site:{url}|{}", browser.unwrap_or_default()),
            Some(Quick::Folder { path, .. }) => format!("folder:{path}"),
            Some(Quick::Hotkey { keys, .. }) => format!("hotkey:{keys}"),
            Some(Quick::Click { cands, side, strict, .. }) => format!(
                "click:{}{}{}",
                cands.join("/"),
                side.map(|s| format!("@{s}")).unwrap_or_default(),
                if strict { "!" } else { "" }
            ),
            Some(Quick::Keys { keys, repeat, .. }) => format!("keys:{keys}x{repeat}"),
            Some(q) => format!("{q:?}"),
            None => "agent".into(),
        }
    }

    /// The same words on Linux and on a Mac: their own apps, folders and list of what is installed.
    #[test]
    fn on_linux_and_on_a_mac() {
        use crate::os::De;
        let list = |os, l: &[(&str, &str)]| AppIndex::listed(os, l.iter().map(|(n, i)| (n.to_string(), i.to_string())).collect());
        let mac = list(Os::Mac, &[
            ("Hesap Makinesi", "com.apple.calculator"), ("Sistem Ayarları", "com.apple.systempreferences"), ("TextEdit", "com.apple.TextEdit"), ("Notlar", "com.apple.Notes"), ("Finder", "com.apple.finder"),
            ("Terminal", "com.apple.Terminal"), ("Spotify", "com.spotify.client"), ("Google Chrome", "com.google.Chrome"), ("Google Chrome Helper", "com.google.Chrome.helper"), ("Uninstall Foo", "foo.uninstall"), ("Blender", "org.blenderfoundation.blender"),
        ]);
        let linux = list(Os::Linux(De::Gnome), &[
            ("Calculator", "org.gnome.Calculator.desktop"), ("Settings", "org.gnome.Settings.desktop"), ("Text Editor", "org.gnome.TextEditor.desktop"), ("Files", "org.gnome.Nautilus.desktop"), ("Terminal", "org.gnome.Terminal.desktop"),
            ("Firefox", "firefox.desktop"), ("Spotify", "spotify_spotify.desktop"), ("LibreOffice Writer", "libreoffice-writer.desktop"),
        ]);
        assert!(!mac.apps.iter().any(|a| a.name.contains("Helper") || a.name.contains("Uninstall")), "{:?}", mac.apps);
        // (a scheme says nothing there: the list does)
        let has = |_: &str| true;
        let app = |t: &str, i: &AppIndex| match plan(t, i, &has) {
            Some(Quick::App { search, .. }) => search,
            Some(Quick::Folder { path, .. }) => path,
            Some(Quick::Site { url, .. }) => url,
            q => format!("{q:?}"),
        };
        for (t, m, l) in [
            ("hesap makinesini aç", "Hesap Makinesi", "Calculator"),
            ("ayarları aç", "Sistem Ayarları", "Settings"),
            ("not defterini aç", "TextEdit", "Text Editor"),
            ("dosya gezginini aç", "Finder", "Files"),
            ("open settings", "Sistem Ayarları", "Settings"),
            ("Spotify'ı aç", "Spotify", "Spotify"),
            ("indirilenleri aç", "dir:Downloads", "dir:Downloads"),
            ("çöp kutusunu aç", "dir:Trash", "dir:Trash"),
            // the agent opens a terminal, after asking
            ("terminali aç", "None", "None"),
        ] {
            assert_eq!((app(t, &mac).as_str(), app(t, &linux).as_str()), (m, l), "{t}");
        }
        assert_eq!(app("notları aç", &mac), "Notlar");
        assert_eq!(app("Blender'ı aç", &mac), "Blender");
        // what is not there is not opened: neither Windows' tool nor its settings page
        for t in ["görev yöneticisini aç", "kamerayı aç"] {
            assert_eq!(app(t, &linux), "None", "{t}");
        }
        // whatever it is called, and by its id
        assert_eq!(linux.to_launch("calculator").map(|a| a.path.as_str()), Some("org.gnome.Calculator.desktop"));
        assert_eq!(linux.to_launch("hesap makinesi").map(|a| a.path.as_str()), Some("org.gnome.Calculator.desktop"));
        assert_eq!(mac.to_launch("system settings").map(|a| a.path.as_str()), Some("com.apple.systempreferences"));
        assert_eq!(mac.to_launch("chrome").map(|a| a.path.as_str()), Some("com.google.Chrome"));
        assert!(mac.to_launch("photoshop").is_none());
        // a window of it, by any of its names
        match plan("hesap makinesini kapat", &linux, &has) {
            Some(Quick::Win { hint, .. }) => assert!(hits("org.gnome.calculator", &hint) && hits("hesap makinesi", &hint) && !hits("firefox", &hint)),
            q => panic!("{q:?}"),
        }
        assert!(!hits("firefox", "") && hits("gnome-calculator", "calculator"));
    }

    #[test]
    fn folding_and_candidates() {
        assert_eq!(fold("Opera'yı AÇ!"), "opera'yi ac");
        assert_eq!(fold("İndirilenler klasörünü aç."), "indirilenler klasorunu ac");
        assert_eq!(fold("youtube.com'u aç"), "youtube.com'u ac");
        assert_eq!(candidates("operayi"), vec!["operayi", "opera", "operay"]);
        assert_eq!(candidates("opera'yi"), vec!["opera"]);
        assert_eq!(candidates("hesap makinesini")[..2], ["hesap makinesini".to_string(), "hesap makinesi".to_string()]);
        assert_eq!(app_hint("Opera GX tarayıcı"), "opera");
        assert_eq!(app_hint("Google Chrome"), "chrome");
        assert_eq!(app_hint("Microsoft Edge"), "edge");
    }

    /// v2.0: a video that is only named by its search.
    #[test]
    fn something_to_watch() {
        let i = idx();
        let s = |t: &str| {
            plan_steps(t, &i, &|_| false).map(|v| v.iter().map(|q| match q {
                Quick::Site { url, .. } => url.replace("youtube.com/results?search_query=", "?"),
                Quick::Tube { what, n, .. } => format!("{what}{n}"),
                Quick::Do { what, .. } => what.clone(),
                Quick::Seek { what, name, .. } => format!("{what} {name}"),
                Quick::App { label, .. } => format!("[{label}]"),
                q => format!("{q:?}"),
            }).collect::<Vec<_>>().join(" → ")).unwrap_or("agent".into())
        };
        assert_eq!(s("YouTube'da lofi hip hop aç"), "?lofi+hip+hop → nth1");
        assert_eq!(s("YouTube'dan Deniz Feneri 5. bölümü aç ve tam ekran yap"), "?Deniz+Feneri+5.+b%C3%B6l%C3%BCm%C3%BC → nth1 → full");
        for t in ["YouTube'da bir şeyler aç", "YouTube'da canlı yayın aç", "YouTube'da müzik aç", "YouTube'da kanalımı aç", "YouTube'da ilk videoyu yorumla"] {
            assert_eq!(s(t), "agent", "{t}");
        }
        assert_eq!(s("YouTube'da Serap Özkan'ı ara kanalına gir"), "?serap+%C3%B6zkan → channel1");
        // chains across apps
        assert_eq!(s("Spotify'ı aç Tarkan'ın en çok dinlenen şarkısını bul ve çal"), "[Spotify] → find Tarkan → top Tarkan");
        assert_eq!(s("Spotify'da Tarkan'ın en çok dinlenen şarkısını aç sonra Discord'u aç"), "[Spotify] → find Tarkan → top Tarkan → [Discord]");
        assert_eq!(s("Discord'u aç, Volkan'a selam yaz"), "[Discord] → dm Volkan → write Volkan");
    }

    #[test]
    fn spoken_commands() {
        let i = idx();
        let none = |_: &str| false;
        let p = |t: &str| show(plan(t, &i, &none));
        // apps: by clicking / Start, never ShellExecute
        assert_eq!(p("Opera uygulamasını aç"), "app:Opera Browser|opera");
        assert_eq!(p("operayı aç"), "app:Opera Browser|opera");
        assert_eq!(p("Opera'yı açar mısın?"), "app:Opera Browser|opera");
        assert_eq!(p("opera gx'i aç"), "app:Opera GX tarayıcı|opera");
        assert_eq!(p("Discord'u aç"), "app:Discord|discord");
        assert_eq!(p("discordu açabilir misin"), "app:Discord|discord");
        assert_eq!(p("discort aç"), "app:Discord|discord");
        assert_eq!(p("kanka spotify'ı aç"), "app:Spotify|spotify");
        assert_eq!(p("chrome'u aç"), "app:Google Chrome|chrome");
        assert_eq!(p("open visual studio code"), "app:Visual Studio Code|visual");
        assert_eq!(p("steami başlat"), "app:Steam|steam");
        assert_eq!(p("counter strike 2'yi aç"), "app:Counter-Strike 2|counter");
        assert_eq!(p("Hesap makinesini aç"), "app:Hesap Makinesi|hesap");
        assert_eq!(p("ayarları aç"), "hotkey:win+i");
        assert_eq!(p("dosya gezginini aç"), "hotkey:win+e");
        assert_eq!(p("İndirilenler klasörünü aç"), "folder:shell:Downloads");
        // web sites: in the browser, typed into the address bar
        assert_eq!(p("youtube'a gir"), "site:youtube.com|");
        assert_eq!(p("instagramı aç"), "site:instagram.com|");
        assert_eq!(p("operadan instagramı aç"), "site:instagram.com|opera");
        assert_eq!(p("Operadan instayı aç"), "site:instagram.com|opera");
        assert_eq!(p("instagramı chrome'da aç"), "site:instagram.com|chrome");
        assert_eq!(p("opera üzerinden youtube'a gir"), "site:youtube.com|opera");
        assert_eq!(p("youtube.com'u aç"), "site:youtube.com|");
        assert_eq!(p("whatsapp'ı aç"), "site:web.whatsapp.com|");
        assert_eq!(show(plan("whatsapp'ı aç", &i, &|s| s == "whatsapp")), "app:WhatsApp|whatsapp");
        assert_eq!(p("operadan whatsapp'a gir"), "site:web.whatsapp.com|opera");
        // clicking what is on the screen
        assert_eq!(p("mesajlara gir"), "click:mesajlara/mesajlar!");
        assert_eq!(p("Oradan mesajlar kısmına tıkla"), "click:mesajlar");
        assert_eq!(p("Kaydet'e tıkla"), "click:kaydet");
        assert_eq!(p("gönder butonuna bas"), "click:gonder");
        assert_eq!(p("ayarlara tıklar mısın"), "click:ayarlara/ayarlar");
        assert_eq!(p("click send"), "click:send");
        assert_eq!(p("mesajları aç"), "click:mesajlari/mesajlar!");
        assert_eq!(p("soldaki mesajlar kısmına tıklar mısın"), "click:mesajlar@left");
        assert_eq!(p("oradan mesajlar kısmına gel"), "click:mesajlar!");
        assert_eq!(stem_word("kanallarıma"), "kanal");
        assert_eq!(stem_word("Kanalınız"), "kanal");
        assert_eq!(stem_word("videolarım"), "video");
        assert_eq!(stem_word("mesajlar"), "mesaj");
        assert_eq!(stem_word("ana"), "ana");
        // chains of simple steps
        let steps = |t: &str| plan_steps(t, &i, &none).map(|v| v.into_iter().map(|q| show(Some(q))).collect::<Vec<_>>().join(" → "));
        assert_eq!(steps("YouTube'a gir, kanallarıma tıkla, oradan videolarıma gir").as_deref(),
                   Some("site:youtube.com| → click:kanallarima/kanallarim → click:videolarima/videolarim!"));
        assert_eq!(steps("operadan instagrama gir ve mesajlara tıkla").as_deref(), Some("site:instagram.com|opera → click:mesajlara/mesajlar"));
        assert_eq!(steps("hesap makinesini aç sonra 2+2 yaz"), None, "a step that is no instant command → the agent does all");
        assert_eq!(steps("blender'ı aç ve küp ekle"), None);
    }

    #[test]
    fn everything_else_goes_to_the_agent() {
        let i = idx();
        let none = |_: &str| false;
        for t in [
            "Opera'yı aç ve youtube'a gir",
            "Discord'u aç sonra mesaj at",
            "bluetooth'u aç",
            "ışıkları aç",
            "dosyayı aç",
            "videoyu aç",
            "komut istemini aç",
            "powershell'i aç",
            "Operiyat",
            "bana bir mail yaz",
            "notepad'e merhaba yaz",
            "ses ayarını aç",
            "ahmet'e mesaj gönder",
            "en son gelen mesajı oku",
        ] {
            assert_eq!(show(plan(t, &i, &none)), "agent", "{t}");
        }
    }

    #[test]
    fn media_keys() {
        let i = idx();
        let none = |_: &str| false;
        let k = |t: &str| show(plan(t, &i, &none));
        assert_eq!(k("Sesi aç"), "keys:volumeupx5");
        assert_eq!(k("sesi biraz kıs lütfen"), "keys:volumedownx5");
        assert_eq!(k("sesi kapat"), "keys:volumemutex1");
        assert_eq!(k("sonraki şarkı"), "keys:nexttrackx1");
        assert_eq!(k("müziği durdur"), "keys:playpausex1");
        assert_eq!(k("turn up the volume"), "keys:volumeupx5");
    }

    #[test]
    fn picking_the_element_to_click() {
        let work = (0, 0, 1920, 1040);
        let els = vec![
            ("text".to_string(), "Mesajlarını gör".to_string(), (10, 10, 200, 30)),
            ("link".to_string(), "Mesajlar".to_string(), (10, 300, 120, 330)),
            ("button".to_string(), "Mesajlar".to_string(), (900, 1045, 940, 1075)), // taskbar
            ("link".to_string(), "Mesajlar".to_string(), (1700, 300, 1800, 330)), // right side
            ("button".to_string(), "Kaydet".to_string(), (500, 500, 580, 530)),
            ("button".to_string(), "Kaydet ve kapat".to_string(), (600, 500, 700, 530)),
        ];
        assert_eq!(pick_element(&els, &candidates("mesajlara"), work, None), Some(1));
        assert_eq!(pick_element(&els, &["kaydet".into()], work, None), Some(4));
        assert_eq!(pick_element(&els, &["gonder".into()], work, None), None);
        // Turkish stems: "kanallarım" ↔ "Kanalınız", "videolarım" ↔ "Videolar"
        let yt = vec![
            ("link".to_string(), "Ana Sayfa".to_string(), (10, 100, 200, 130)),
            ("link".to_string(), "Kanalınız".to_string(), (10, 140, 200, 170)),
            ("tab".to_string(), "Videolar".to_string(), (400, 300, 480, 330)),
            ("tab".to_string(), "Oynatma listeleri".to_string(), (500, 300, 640, 330)),
            ("link".to_string(), "Mesajlar".to_string(), (1700, 100, 1800, 130)),
        ];
        assert_eq!(pick_element(&yt, &candidates("kanallarima"), work, None), Some(1));
        assert_eq!(pick_element(&yt, &candidates("videolarima"), work, None), Some(2));
        // on the side asked for
        assert_eq!(pick_element(&els, &candidates("mesajlar"), work, Some("left")), Some(1));
        assert_eq!(pick_element(&yt, &candidates("mesajlar"), work, Some("right")), Some(4));
        // a side the user named is a requirement (v1.0: "soldan mesajlara tıkla" clicked the
        // chat bubble at the bottom right)
        assert_eq!(pick_element(&yt, &candidates("mesajlar"), work, Some("left")), None);
        assert_eq!(pick_element_scored(&yt, &candidates("kanallarima"), work, None).map(|x| x.1 >= 82), Some(true));
    }

    /// v1.4: what OCR misreads, and words that stand on the screen once or more often.
    #[test]
    fn misread_words_and_unique_phrases() {
        let work = (0, 0, 1920, 1040);
        let t = |s: &str, x: i32, y: i32| ("text".to_string(), s.to_string(), (x, y, x + 100, y + 20));
        let els = vec![t("Ana1izIer", 10, 10), t("İçerik", 10, 60), t("Videolannız", 10, 110)];
        assert_eq!(pick_element_scored(&els, &candidates("analizler"), work, None).map(|x| (x.0, x.1 >= 88)), Some((0, true)));
        assert_eq!(pick_element(&els, &candidates("videolarimiza"), work, None), Some(2));
        let one = vec![t("Videolarınız", 10, 110), t("Kanalınız", 10, 60), t("video", 1200, 400)];
        assert_eq!(only_phrase(&one, &candidates("videolarimiza"), work, None), None, "two of them");
        assert_eq!(only_phrase(&one[..2], &candidates("videolarimiza"), work, None), Some(0));
        assert_eq!(only_phrase(&one, &candidates("videolarimiza"), work, Some("left")), Some(0));
        let ig = vec![t("Mesajlar", 60, 300), t("Mesajlar", 1500, 960)];
        assert_eq!(only_phrase(&ig, &candidates("mesajlari"), work, None), None);
        // "buradan" is only a pointer
        let i = idx();
        assert_eq!(show(plan_steps("buradan videolarımıza gir", &i, &|_| false).map(|v| v[0].clone())), "click:videolarimiza/videolarimiz!");
    }

    /// v1.4: tasks for the agent begin where they are about.
    #[test]
    fn where_a_task_begins() {
        let i = idx();
        let p = |t: &str| show(prelude(t, &i, &|_| false));
        assert_eq!(p("Discord'dan Volkan'a selam yaz"), "app:Discord|discord");
        assert_eq!(p("kanka discordda ses kanalına gir"), "app:Discord|discord");
        assert_eq!(p("youtube'da lofi müzik açar mısın"), "site:youtube.com/results?search_query=lofi+m%C3%BCzik|");
        assert_eq!(p("operadan youtube'da kedi belgeseli aç"), "site:youtube.com/results?search_query=kedi+belgeseli|opera");
        assert_eq!(p("youtube'da kanalıma gir"), "site:youtube.com|");
        assert_eq!(p("youtube'dan son videomun yorumlarına bak"), "site:youtube.com|");
        assert_eq!(p("instagramdan Cem'e mesaj at"), "site:instagram.com/direct/inbox/|");
        assert_eq!(p("spotify'da çalma listemi karıştır"), "app:Spotify|spotify");
        assert_eq!(p("whatsapptan anneme yaz"), "site:web.whatsapp.com|");
        for t in ["bana bir film aç", "oradan ikinciye tıkla", "bu sayfada ne yazıyor", "dosyadan kopyala", "Volkan'a mesaj at", "sayfada aşağıda ne var"] {
            assert_eq!(p(t), "agent", "{t}");
        }
    }

    /// v1.6: what went to the agent in the user's 1.5 session and needs no model.
    #[test]
    fn said_the_way_people_talk() {
        let i = idx();
        let steps = |t: &str| plan_steps(t, &i, &|_| false).map(|v| v.into_iter().map(|q| show(Some(q))).collect::<Vec<_>>().join(" → ")).unwrap_or("agent".into());
        assert_eq!(steps("Şimdi ne yap biliyor musun bana git discord'u aç"), "app:Discord|discord");
        assert_eq!(steps("Tamam şimdi mesajlar kısmına sol taraftaki"), "click:mesajlar@left!");
        assert_eq!(steps("mesajlara tıkla sol taraftaki"), "click:mesajlara/mesajlar@left");
        assert_eq!(steps("Tamam şimdi YouTube'u aç yukarıda kanal analizi yazan yeri aç Öncelikle"), "site:youtube.com| → click:kanal analizi/kanal analiz@top");
        assert_eq!(steps("Kaydet yazan butona tıkla"), "click:kaydet");
        assert!(steps("buranın ekran görüntüsünü al").contains("shot:screen"));
        assert!(steps("ekran görüntüsü aldığın klasörü aç").contains("shotdir"));
        assert!(steps("Tamam burayı kapat bu şeyi kapat").contains("win:close"));
        assert!(steps("biraz yakınlaştırır mısın").contains("zoom:+"));
        assert!(steps("Spotify'ı kapat").starts_with("Win { op: \"close\""), "{}", steps("Spotify'ı kapat"));
        assert!(steps("operayı küçültür müsün").contains("minimize"));
        for t in ["bilgisayarı kapat", "sekmelerin hepsini kapat", "mikrofonu kapat", "evet oraya yakınlaştır", "en üstteki mesaja tıkla sonra sil", "git gel yap", "haritada bana en yakın yeri göster"] {
            assert_eq!(steps(t), "agent", "{t}");
        }
        // the agent does the rest, phase opens the app at once
        assert_eq!(show(prelude("discord'u aç pixelay'a merhaba yaz", &i, &|_| false)), "app:Discord|discord");
    }

    #[test]
    fn what_may_be_done_before_the_last_word() {
        let i = idx();
        let ms = |t: &str| patience(&plan_steps(t, &i, &|_| false).unwrap());
        assert_eq!(ms("discord'u aç"), 430);
        assert_eq!(ms("mesajlara tıkla"), 600);
        assert_eq!(ms("aşağı kaydır"), 430);
        for t in ["pencereyi kapat", "sekmeyi kapat", "Spotify'ı kapat", "enter'a bas", "yapıştır", "bilgisayarı kilitle", "10 dakika sonra çayı hatırlat", "mesajlara gir", "discord'u aç sonra pencereyi kapat"] {
            assert_eq!(ms(t), 0, "{t}");
        }
    }

    /// v1.6: titles cut off in a tab, whole lines.
    #[test]
    fn cut_titles_and_whole_lines() {
        let work = (0, 0, 1920, 1040);
        let w = |t: &str, x: i32, l: u32| (t.to_string(), (x, 10, x + 40, 24), l);
        let words = vec![w("Kanal", 640, 1), w("analizi", 690, 1), w("-", 740, 1), w("YouTube", 750, 1), w("Stu", 800, 1), w("Hızlı", 1000, 2), w("Erişim", 1050, 2),
            w("@pixelayy", 300, 3), w("kullanıcısına", 400, 3), w("mesaj", 520, 3), w("gönder", 580, 3)];
        let ph = ocr_phrases(&words);
        let at = |t: &str| pick_element_scored(&ph, &candidates(&norm_text(t)), work, None).map(|(i, s)| (ph[i].1.clone(), s >= 74));
        assert_eq!(at("Kanal analizi - YouTube Studio - Opera"), Some(("Kanal analizi - YouTube Stu".into(), true)));
        assert_eq!(at("@pixelayy kullanıcısına mesaj gönder"), Some(("@pixelayy kullanıcısına mesaj gönder".into(), true)));
        assert_eq!(at("Kanalım"), at("Kanal"));
    }

    #[test]
    fn index_listing() {
        let i = idx();
        let names = i.names_for_prompt(50);
        assert!(names.contains(&"Opera Browser".to_string()));
        assert!(!names.iter().any(|n| n.contains("Uninstall") || n.contains("Hidden") || n.contains("PowerShell")));
        assert!(!i.apps.iter().any(|a| a.name.contains("notes")));
    }
}
