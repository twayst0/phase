//! Simulated desktop for tests, demos and `--fake`: never touches the real mouse/keyboard.
//! A Notepad-like window with menu, editor, Save / Send buttons, a Save As dialog and a Start
//! menu search; actions change the state and the rendered frame.

use crate::frames::{draw_text, fill_rect, outline_rect, Rgb};
use parking_lot::Mutex;
use phase_types::{Monitor, Backend, Element, Frame, MouseButton, Rect, Snapshot, TypeMode, WindowInfo};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub const W: i32 = 1600;
pub const H: i32 = 900;

#[derive(Debug, Clone)]
pub struct State {
    pub text: String,
    pub focus: &'static str,
    pub status: String,
    pub start_open: bool,
    pub search: String,
    pub dialog: bool,
    pub file_name: String,
    pub window: String,
    pub process: String,
    pub windows: Vec<(String, String)>,
    pub cursor: (i32, i32),
    pub saved: bool,
    pub sent: bool,
    pub select_all: bool,
    pub version: u64,
    /// v1.3: a voice-channel window with a 30-fps stream in it (the Discord case)
    pub voice: Option<Voice>,
    pub board: Option<Board>,
    /// v1.5: a browser UI Automation sees nothing of: its tabs. Closing one moves the others.
    pub tabs: Option<Tabs>,
    /// v1.9: YouTube in a browser that shows nothing to UI Automation; its pages take a while
    pub tube: Option<Tube>,
    /// v2.0: apps that show UI Automation everything by name (Spotify, Discord as they are)
    pub player: Option<Player>,
    pub chat: Option<Chat>,
    /// v1.5: a program that was double-clicked: its window comes up at that moment
    pub opening: Option<(Instant, String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Tabs {
    pub names: Vec<String>,
    pub closed: Vec<String>,
    /// double-click opens (title, process) after this many ms
    pub opens: Option<(String, String, u64)>,
}

/// v2.0: Spotify: a search leaves its pane empty until the results are there.
#[derive(Debug, Clone, Default)]
pub struct Player {
    /// "home" | "blank" | "results" | "artist"
    pub page: String,
    pub next: Option<(Instant, String)>,
    pub load_ms: u64,
    pub field: String,
    pub in_field: bool,
    pub all: bool,
    pub query: String,
    pub playing: String,
    pub went: Vec<String>,
}

impl Player {
    pub fn new(load_ms: u64) -> Self {
        Player { page: "home".into(), load_ms, ..Default::default() }
    }
    fn title(&self) -> String {
        if self.playing.is_empty() { "Spotify Premium".into() } else { format!("Tarkan - {}", self.playing) }
    }
    fn go(&mut self, to: &str) {
        self.went.push(to.to_string());
        self.page = "blank".into();
        self.next = Some((Instant::now() + std::time::Duration::from_millis(self.load_ms), to.to_string()));
    }
    fn elements(&self) -> Vec<(&'static str, String, Rect, String, bool)> {
        let u = "https://xpui.app.spotify.com/";
        let mut v: Vec<(&'static str, String, Rect, String, bool)> = Vec::new();
        {
            let mut add = |role: &'static str, name: &str, value: &str, x: i32, y: i32, w: i32, h: i32| v.push((role, name.to_string(), Rect::new(x - w / 2, y - h / 2, w, h), value.to_string(), false));
            for (n, x) in [("Geri git", 230), ("Ana sayfa", 480), ("Yenilikler", 930), ("Dinleme etkinliği", 957), ("deniz", 989)] {
                add("button", n, "", x, 65, 22, 22);
            }
            for (i, n) in ["Beğenilen Şarkılar", "UpdateSubClass", "Daily Mix 1", "sakin"].iter().enumerate() {
                add("button", &format!("{n} Çalma listesi • deniz"), "", 300, 207 + i as i32 * 43, 180, 40);
                add("button", &format!("Çal: {n}"), "", 190, 207 + i as i32 * 43, 32, 32);
            }
            for (n, x) in [("Önceki", 608), ("Çal", 640), ("Sonraki", 672)] {
                add("button", n, "", x, 811, 22, 22);
            }
            add("hyperlink", "LUMI", &format!("{u}intl-tr/artist/2"), 239, 827, 30, 12);
            match self.page.as_str() {
                "home" => {
                    for i in 0..6 {
                        add("button", &format!("Daily Mix {} karışık bir liste ve daha fazlası", i + 1), "", 520 + (i % 3) * 200, 200 + (i / 3) * 220, 180, 200);
                    }
                }
                "results" => {
                    let q = crate::instant::encode(&self.query).replace('+', "%20");
                    add("hyperlink", "Tümü", &format!("{u}search/{q}"), 431, 107, 40, 21);
                    add("hyperlink", "Şarkılar", &format!("{u}search/{q}/tracks"), 490, 107, 50, 21);
                    add("dataitem", "Tarkan", "", 640, 163, 458, 69);
                    add("hyperlink", "Tarkan", &format!("{u}intl-tr/artist/1"), 510, 156, 48, 20);
                    add("button", "Çal", "", 841, 163, 33, 32);
                    for (i, n) in ["Şımarık", "Adımı Kalbine Yaz", "Öp"].iter().enumerate() {
                        let y = 420 + i as i32 * 43;
                        add("button", &format!("Çal: {n}"), "", 435, y, 33, 33);
                        add("hyperlink", n, &format!("{u}intl-tr/track/{i}"), 520, y - 7, 90, 15);
                        add("hyperlink", "Tarkan", &format!("{u}intl-tr/artist/1"), 502, y + 9, 30, 14);
                    }
                }
                "artist" => {
                    add("button", "Keşfet: Tarkan", "", 473, 359, 26, 32);
                    for (i, (n, c)) in [("Şımarık", "88.104.223"), ("Kuzu Kuzu", "214.900.118"), ("Dudu", "120.004.991"), ("Yolla", "99.421.007")].iter().enumerate() {
                        let y = 445 + i as i32 * 37;
                        add("button", &format!("Tarkan'dan {n} parçasını {}", if self.playing == *n { "duraklat" } else { "çal" }), "", 429, y, 14, 14);
                        add("dataitem", &format!("{n} Tarkan"), "", 548, y, 160, 36);
                        add("dataitem", c, "", 714, y, 104, 36);
                    }
                }
                _ => {}
            }
        }
        v.push(("combobox", "Ne çalmak istiyorsun?".into(), Rect::new(520, 49, 280, 32), self.field.clone(), self.in_field));
        v
    }
}

/// v2.0: Discord with its quick switcher.
#[derive(Debug, Clone, Default)]
pub struct Chat {
    /// the title without " - Discord": "@pixelayy", "genel | Gezgin Dostları"
    pub at: String,
    /// what the switcher can find
    pub known: Vec<String>,
    /// the switcher is open, with this in it
    pub switcher: Option<String>,
    pub draft: String,
    /// (to whom, what)
    pub sent: Vec<(String, String)>,
}

impl Chat {
    fn elements(&self) -> Vec<(&'static str, String, Rect, String, bool)> {
        let mut v: Vec<(&'static str, String, Rect, String, bool)> = Vec::new();
        for (i, n) in ["Arkadaşlar", "Nitro", "Mağaza", "Direkt Mesajlar", "Sustur", "Sağırlaştır", "Kullanıcı Ayarları", "Gelen Kutusu", "Yardım"].iter().enumerate() {
            v.push(("button", n.to_string(), Rect::new(60, 80 + i as i32 * 40, 180, 30), String::new(), false));
        }
        if let Some(who) = self.at.strip_prefix('@') {
            v.push(("edit", format!("@{who} kullanıcısına mesaj gönder"), Rect::new(300, 820, 1200, 40), self.draft.clone(), self.switcher.is_none()));
        }
        if let Some(q) = &self.switcher {
            v.push(("combobox", "Hızlı Değiştirici".into(), Rect::new(500, 300, 600, 50), q.clone(), true));
        }
        v
    }
}

/// v1.9: the pages of one channel. A click that hits nothing is noted in `went` as "miss".
#[derive(Debug, Clone, Default)]
pub struct Tube {
    /// "tab" (a new one) | "results" | "channel" | "videos" | "video:…"
    pub page: String,
    pub next: Option<(Instant, String)>,
    /// how long a page takes
    pub load_ms: u64,
    pub query: String,
    pub typed: String,
    pub went: Vec<String>,
    pub since: Option<Instant>,
    /// the player takes keys this long after its page came
    pub player_ms: u64,
    pub full: bool,
    /// no shelf of the newest videos among the results
    pub no_shelf: bool,
}

impl Tube {
    pub fn new(load_ms: u64) -> Self {
        Tube { page: "tab".into(), load_ms, player_ms: 500, ..Default::default() }
    }
    fn title(&self) -> String {
        match self.page.as_str() {
            "tab" => "Hızlı Erişim - Opera".into(),
            "results" => format!("(5) {} - YouTube - Opera", self.query),
            "channel" | "videos" => "(5) Serap Özkan - YouTube - Opera".into(),
            p => format!("(5) {} - YouTube - Opera", p.trim_start_matches("video:")),
        }
    }
    /// (words, x, y, where a click on them leads)
    fn lines(&self) -> Vec<(String, i32, i32, &'static str)> {
        let t = |s: &str, x: i32, y: i32, to: &'static str| (s.to_string(), x, y, to);
        let mut v = vec![t("Bir dakika lütfen...", 100, 16, "tab2"), t("YouTube videolarını ücretsiz indir", 900, 16, "tab2")];
        if self.page != "tab" && !self.page.starts_with("video:") {
            v.extend([t("Ana Sayfa", 100, 139, "home"), t("Shorts", 100, 172, "shorts")]);
        }
        match self.page.as_str() {
            "results" => {
                v.extend([
                    t(&self.query, 570, 88, ""), t("Tümü", 402, 134, ""), t("Shorts", 458, 133, ""), t("Vkleolar", 620, 134, "filter"), t("Canlı", 798, 134, ""),
                    t("Serap Özkan", 821, 189, "channel"), t("@SerapOzkan • 3,14 Mn abone", 821, 214, ""), t("Abone ol", 1374, 207, "subscribe"),
                ]);
                if !self.no_shelf {
                    v.push(t("Serap Özkan kanalından en yeniler", 391, 321, ""));
                }
                v.extend([
                    t(if self.no_shelf { "Eski Ama Çok İzlenen" } else { "Kahveyi Demli Sevenler" }, 821, 360, if self.no_shelf { "video:Eski" } else { "video:Kahveyi Demli Sevenler" }),
                    t("318 B • 4 gün önce", 821, 379, ""), t("Denizin Dibi Neresi?", 821, 607, "video:Denizin"), t("256 B • 10 gün önce", 821, 626, ""),
                ]);
            }
            "channel" | "videos" => {
                v.extend([
                    t("Serap Özkan", 590, 287, ""), t("@SerapÖzkan • 3,14 Mn abone", 590, 320, ""), t("Ana Sayfa", 391, 465, "channel"), t("Videolar", 480, 465, "videos"), t("Shorts", 560, 465, "shorts"),
                    t("Oynatma Listeleri", 640, 465, "lists"),
                ]);
                if self.page == "videos" {
                    v.extend([
                        t("En yeni", 401, 502, ""), t("Popüler", 480, 502, "popular"), t("En eski", 560, 502, "oldest"), t("Kahveyi Demli", 391, 720, "video:Kahveyi Demli Sevenler"), t("Sevenler", 391, 738, "video:Kahveyi Demli Sevenler"),
                        t("318 B görüntüleme • 4 gün önce", 391, 758, ""), t("Denizin Dibi Neresi?", 820, 720, "video:Denizin"), t("256 B görüntüleme • 10 gün önce", 820, 740, ""),
                    ]);
                } else {
                    v.extend([t("Sizin için", 391, 520, ""), t("Eski Ama Çok İzlenen", 391, 760, "video:Eski"), t("9 Mn görüntüleme • 3 yıl önce", 391, 780, "")]);
                }
            }
            _ => {}
        }
        v
    }
    fn words(&self) -> Vec<phase_types::OcrWord> {
        let mut out = Vec::new();
        for (n, (s, x, y, _)) in self.lines().into_iter().enumerate() {
            let mut x = x;
            for w in s.split(' ') {
                let len = w.chars().count() as i32 * 8;
                out.push(phase_types::OcrWord { text: w.to_string(), rect: Rect::new(x, y - 7, len, 14), line: n as u32 });
                x += len + 5;
            }
        }
        out
    }
    fn click(&mut self, x: i32, y: i32) {
        let hit = self.lines().into_iter().find(|(s, lx, ly, _)| (y - ly).abs() <= 10 && x >= *lx && x <= lx + s.chars().count() as i32 * 8).map(|l| l.3).unwrap_or("");
        if hit.is_empty() {
            self.went.push(format!("miss {x},{y} on {}", self.page));
            return;
        }
        self.went.push(hit.to_string());
        self.next = Some((Instant::now() + std::time::Duration::from_millis(self.load_ms), hit.to_string()));
    }
}

impl Tabs {
    pub fn width(&self) -> i32 {
        (1500 / self.names.len().max(1) as i32).min(250)
    }
    /// The middle of a tab, left part (where its title is).
    pub fn at(&self, i: usize) -> (i32, i32) {
        (20 + i as i32 * self.width() + 70, 20)
    }
}

/// People in a voice channel (their rows move up when someone leaves), a context menu per person,
/// the user's own "Bağlantıyı Kes" button, a stream playing.
#[derive(Debug, Clone, Default)]
pub struct Voice {
    pub people: Vec<String>,
    pub menu: Option<(String, i32, i32)>,
    /// who was disconnected ("ME" = the user's own button was hit)
    pub kicked: Vec<String>,
    pub stream: bool,
}

/// v1.4: things to drag onto a folder, taken only the way real apps take them: the button down,
/// a few px of movement, a moment for the drag to start, movement *over* the target, release.
#[derive(Debug, Clone, Default)]
pub struct Board {
    pub items: Vec<(String, Rect)>,
    pub target: (String, Rect),
    pub dropped: Vec<String>,
    /// ms the button must be down before the first movement (a long-press sensor)
    pub press_ms: u64,
    press: Option<(i32, i32, Instant)>,
    held: Option<(usize, Instant)>,
    over: u32,
}

impl Board {
    pub fn new(press_ms: u64) -> Self {
        Board {
            items: vec![("rapor.pdf".into(), Rect::new(200, 200, 640, 26)), ("notlar.txt".into(), Rect::new(200, 226, 640, 26))],
            target: ("Arşiv".into(), Rect::new(1100, 500, 160, 120)),
            press_ms,
            ..Default::default()
        }
    }
    fn moved(&mut self, x: i32, y: i32) {
        let Some((px, py, at)) = self.press else { return };
        match self.held {
            None if (x - px).abs().max((y - py).abs()) >= 5 => {
                // only the icon and the name of a row are the item
                let hit = self.items.iter().position(|(_, r)| r.contains(px, py) && px < r.x + 150);
                match hit {
                    Some(i) if at.elapsed().as_millis() as u64 >= self.press_ms => self.held = Some((i, Instant::now())),
                    _ => self.press = None,
                }
            }
            Some((_, t)) if t.elapsed().as_millis() >= 80 && self.target.1.contains(x, y) => self.over += 1,
            _ => {}
        }
    }
    fn up(&mut self, x: i32, y: i32) -> bool {
        self.press = None;
        let held = self.held.take();
        let over = std::mem::take(&mut self.over);
        let Some((i, _)) = held else { return false };
        if over >= 2 && self.target.1.contains(x, y) {
            let (n, _) = self.items.remove(i);
            self.dropped.push(n);
            return true;
        }
        false
    }
}

/// Where the stream plays.
pub const STREAM: Rect = Rect { x: 500, y: 100, w: 1000, h: 620 };

/// A second monitor with a window of its own.
#[derive(Debug, Clone)]
pub struct Second {
    pub rect: Rect,
    /// its window (hwnd 50)
    pub title: String,
    pub process: String,
    pub window: Rect,
    pub elements: Vec<(&'static str, String, Rect)>,
    /// its window is the active one
    pub active: bool,
    /// what was clicked there
    pub clicked: Vec<String>,
}

impl Second {
    pub const HWND: isize = 50;
    fn info(&self) -> WindowInfo {
        WindowInfo { hwnd: Self::HWND, title: self.title.clone(), process: self.process.clone(), pid: 50, rect: self.window, minimized: false, foreground: self.active }
    }
    fn elements(&self, max: usize) -> Vec<Element> {
        let of = |(i, (role, name, rect)): (usize, &(&'static str, String, Rect))| Element { id: i as u32 + 1, role: role.to_string(), name: name.clone(), rect: *rect, enabled: true, window: self.title.clone(), ..Default::default() };
        self.elements.iter().enumerate().take(max).map(of).collect()
    }
}

pub struct FakeDesktop {
    /// tests of several monitors
    pub second: Mutex<Option<Second>>,
    pub st: Mutex<State>,
    pub log: Mutex<Vec<String>>,
    /// answer for `confirm_box` (tests)
    pub auto_confirm: AtomicBool,
    cache: Mutex<Option<(u64, Arc<Vec<u8>>)>>,
    excluded: Mutex<Vec<isize>>,
    windows_rects: Mutex<Vec<(isize, Rect)>>,
    windows_regions: Mutex<Vec<(isize, Rect)>>,
    pub clipboard: Mutex<String>,
    /// what `ocr` reads (tests)
    pub words: Mutex<Vec<phase_types::OcrWord>>,
    /// "fake" (as on Windows), or the system it stands for: "linux", "macos"
    system: &'static str,
    /// … with these apps (name, id) and this volume
    pub installed: Vec<(String, String)>,
    pub loud: Mutex<Option<u8>>,
}

pub fn desktop() -> Arc<FakeDesktop> {
    Arc::new(FakeDesktop::new())
}

/// The simulated desktop as a `Backend`.
pub fn backend() -> Arc<dyn Backend> {
    desktop()
}

impl Default for FakeDesktop {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeDesktop {
    fn first_snapshot(&self, max_elements: usize) -> anyhow::Result<Snapshot> {
        let t = Instant::now();
        self.arrive();
        let s = self.st.lock().clone();
        let els: Vec<Element> = Self::elements(&s)
            .into_iter()
            .take(max_elements)
            .enumerate()
            .map(|(i, (role, name, rect, value, focused))| Element {
                id: (i + 1) as u32,
                role: role.into(),
                name,
                value,
                rect,
                enabled: true,
                focused,
                is_password: false,
                automation_id: String::new(),
                window: s.window.clone(),
            })
            .collect();
        let focused = els.iter().find(|e| e.focused).map(|e| e.id);
        let (aw, ap) = if s.start_open {
            ("Start".to_string(), "StartMenuExperienceHost.exe".to_string())
        } else if s.dialog {
            ("Save As".to_string(), s.process.clone())
        } else {
            (s.window.clone(), s.process.clone())
        };
        Ok(Snapshot {
            active_window: aw,
            active_process: ap,
            active_hwnd: 1,
            focused,
            elements: els,
            windows: s
                .windows
                .iter()
                .enumerate()
                .map(|(i, (t, p))| WindowInfo {
                    hwnd: (i + 1) as isize,
                    title: t.clone(),
                    process: p.clone(),
                    pid: 100 + i as u32,
                    rect: Rect::new(0, 0, W, H),
                    minimized: false,
                    foreground: i == 0,
                })
                .collect(),
            screen: (W as u32, H as u32),
            uia_ms: t.elapsed().as_millis() as u32,
        })
    }

    pub fn new() -> Self {
        FakeDesktop {
            second: Mutex::new(None),
            st: Mutex::new(State {
                text: String::new(),
                focus: "editor",
                status: String::new(),
                start_open: false,
                search: String::new(),
                dialog: false,
                file_name: "untitled.txt".into(),
                window: "Untitled - Notepad".into(),
                process: "notepad.exe".into(),
                windows: vec![
                    ("Untitled - Notepad".into(), "notepad.exe".into()),
                    ("Inbox - Mail".into(), "olk.exe".into()),
                ],
                cursor: (W / 2, H / 2),
                saved: false,
                sent: false,
                select_all: false,
                version: 0,
                voice: None,
                board: None,
                tabs: None,
                tube: None,
                player: None,
                chat: None,
                opening: None,
            }),
            log: Mutex::new(Vec::new()),
            auto_confirm: AtomicBool::new(false),
            cache: Mutex::new(None),
            excluded: Mutex::new(Vec::new()),
            windows_rects: Mutex::new(Vec::new()),
            windows_regions: Mutex::new(Vec::new()),
            clipboard: Mutex::new(String::new()),
            words: Mutex::new(Vec::new()),
            system: "fake",
            installed: Vec::new(),
            loud: Mutex::new(None),
        }
    }

    /// A simulated Linux ("linux") or Mac ("macos") with these apps (name, id).
    pub fn on(system: &'static str, apps: &[(&str, &str)]) -> Self {
        let d = FakeDesktop { system, installed: apps.iter().map(|(n, i)| (n.to_string(), i.to_string())).collect(), loud: Mutex::new(Some(40)), ..FakeDesktop::new() };
        {
            let mut s = d.st.lock();
            s.process = "texteditor".into();
            s.window = "Untitled".into();
            s.windows = vec![("Untitled".into(), "texteditor".into()), ("Inbox - Mail".into(), "mail".into())];
        }
        d
    }

    pub fn state(&self) -> State {
        self.st.lock().clone()
    }

    /// A fake window that the engine can "dodge" (tests of the UI bar).
    pub fn add_window_rect(&self, hwnd: isize, r: Rect) {
        self.windows_rects.lock().push((hwnd, r));
    }

    /// Its window region's bounding box, relative to the window's top-left corner.
    pub fn set_window_region(&self, hwnd: isize, rel: Rect) {
        self.windows_regions.lock().push((hwnd, rel));
    }

    fn elements(s: &State) -> Vec<(&'static str, String, Rect, String, bool)> {
        // (role, name, rect, value, focused)
        if let Some(p) = s.player.as_ref().filter(|_| s.process == "Spotify.exe") {
            return p.elements();
        }
        if let Some(c) = s.chat.as_ref().filter(|_| s.process == "Discord.exe") {
            return c.elements();
        }
        if s.start_open {
            return vec![("edit", "Type here to search".into(), Rect::new(400, 200, 800, 50), s.search.clone(), true)];
        }
        if let Some(b) = &s.board {
            let mut out: Vec<(&'static str, String, Rect, String, bool)> =
                b.items.iter().map(|(n, r)| ("listitem", n.clone(), *r, String::new(), false)).collect();
            out.push(("button", b.target.0.clone(), b.target.1, String::new(), false));
            return out;
        }
        if s.tabs.is_some() || s.tube.is_some() {
            return vec![];
        }
        if let Some(v) = &s.voice {
            let mut out: Vec<(&'static str, String, Rect, String, bool)> = v
                .people
                .iter()
                .enumerate()
                .map(|(i, p)| ("button", p.clone(), Rect::new(60, 300 + i as i32 * 36, 220, 30), String::new(), false))
                .collect();
            let end = 300 + v.people.len() as i32 * 36;
            out.push(("button", "tunaboyu (ses kanalı)".into(), Rect::new(40, end + 10, 260, 30), String::new(), false));
            out.push(("button", "Bağlantıyı Kes".into(), Rect::new(280, 760, 40, 34), String::new(), false));
            for n in ["Sustur", "Sağırlaştır", "Kullanıcı Ayarları"] {
                let x = 330 + out.len() as i32 * 12;
                out.push(("button", n.into(), Rect::new(x, 820, 10, 30), String::new(), false));
            }
            if let Some((_, x, y)) = &v.menu {
                for (i, n) in ["Profil", "Mesaj", "Bağlantıyı Kes"].iter().enumerate() {
                    out.push(("menuitem", n.to_string(), Rect::new(x + 10, y + 10 + i as i32 * 32, 180, 30), String::new(), false));
                }
            }
            return out;
        }
        let mut v = vec![
            ("menuitem", "File".into(), Rect::new(10, 40, 60, 24), String::new(), false),
            ("menuitem", "Edit".into(), Rect::new(80, 40, 60, 24), String::new(), false),
            ("edit", "Text editor".into(), Rect::new(10, 80, W - 20, H - 200), s.text.clone(), s.focus == "editor" && !s.dialog),
            ("button", "Save".into(), Rect::new(W - 330, H - 100, 140, 40), String::new(), false),
            ("button", "Send".into(), Rect::new(W - 170, H - 100, 140, 40), String::new(), false),
            ("hyperlink", "Help".into(), Rect::new(20, H - 95, 80, 30), String::new(), false),
        ];
        if !s.status.is_empty() {
            v.push(("text", s.status.clone(), Rect::new(120, H - 95, 480, 30), String::new(), false));
        }
        if s.dialog {
            v = vec![
                ("edit", "File name".into(), Rect::new(560, 380, 480, 36), s.file_name.clone(), s.focus == "filename"),
                ("button", "Save".into(), Rect::new(760, 450, 130, 38), String::new(), false),
                ("button", "Cancel".into(), Rect::new(910, 450, 130, 38), String::new(), false),
            ];
        }
        v
    }

    fn hit(s: &State, x: i32, y: i32) -> Option<(&'static str, String)> {
        Self::elements(s).into_iter().find(|e| e.2.contains(x, y)).map(|e| (e.0, e.1))
    }

    /// A program that was started has its window now?
    fn arrive(&self) {
        let mut s = self.st.lock();
        if s.opening.as_ref().is_some_and(|o| Instant::now() >= o.0) {
            let (_, title, process) = s.opening.take().unwrap();
            (s.window, s.process) = (title.clone(), process.clone());
            s.windows.insert(0, (title, process));
            s.version += 1;
        }
        if let Some(p) = s.player.as_mut() {
            if p.next.as_ref().is_some_and(|n| Instant::now() >= n.0) {
                p.page = p.next.take().unwrap().1;
                s.version += 1;
            }
        }
        if let Some(t) = s.tube.as_mut() {
            if t.next.as_ref().is_some_and(|n| Instant::now() >= n.0) {
                t.page = t.next.take().unwrap().1;
                t.since = Some(Instant::now());
            } else if !t.title().starts_with(s.window.as_str()) || s.window.is_empty() {
                // (its title is not in the window yet)
            } else {
                return;
            }
            let title = s.tube.as_ref().unwrap().title();
            s.window = title.clone();
            s.process = "opera.exe".into();
            s.windows[0] = (title, "opera.exe".into());
            s.version += 1;
        }
    }

    fn bump(s: &mut State) {
        s.version += 1;
    }

    fn render(s: &State) -> Vec<u8> {
        let mut img = Rgb { w: W as usize, h: H as usize, px: vec![243; (W * H * 3) as usize] };
        fill_rect(&mut img, 0, 0, W, 32, [32, 32, 32]);
        let title = if s.start_open { "Start".to_string() } else { s.window.clone() };
        draw_text(&mut img, 12, 9, &title, 2, [255, 255, 255], false);
        if let Some(t) = &s.tube {
            // every page looks different: a picture as big as a player, thumbnails, a banner
            let k = t.page.bytes().fold(7i32, |a, b| (a * 31 + b as i32) % 997);
            fill_rect(&mut img, 390, 230 + k % 90, 1300 + k % 200, 700, [(60 + k % 120) as u8, 90, (200 - k % 150) as u8]);
            for (s, x, y, _) in t.lines() {
                draw_text(&mut img, x, y - 7, &s, 1, [30, 30, 30], false);
            }
            draw_text(&mut img, 200, 58, &t.typed, 1, [30, 30, 30], false);
            if t.full {
                fill_rect(&mut img, 0, 0, W, H, [10, 10, 10]);
            }
        }
        for (role, name, r, value, focused) in Self::elements(s) {
            let (x1, y1, x2, y2) = (r.x, r.y, r.x + r.w, r.y + r.h);
            match role {
                "edit" => {
                    fill_rect(&mut img, x1, y1, x2, y2, [255, 255, 255]);
                    let c = if focused { [0, 120, 215] } else { [180, 180, 180] };
                    outline_rect(&mut img, x1, y1, x2 - 1, y2 - 1, c);
                    outline_rect(&mut img, x1 + 1, y1 + 1, x2 - 2, y2 - 2, c);
                    let shown = if value.is_empty() && !focused { name.clone() } else { value.clone() };
                    let col = if value.is_empty() { [150, 150, 150] } else { [20, 20, 20] };
                    for (i, line) in shown.lines().rev().take(((r.h - 20) / 22).max(1) as usize).collect::<Vec<_>>().iter().rev().enumerate() {
                        draw_text(&mut img, x1 + 10, y1 + 10 + i as i32 * 22, line, 2, col, false);
                    }
                }
                "button" => {
                    fill_rect(&mut img, x1, y1, x2, y2, [0, 103, 192]);
                    draw_text(&mut img, x1 + 14, y1 + 12, &name, 2, [255, 255, 255], false);
                }
                "listitem" => draw_text(&mut img, x1 + 30, y1 + 6, &name, 2, [0, 0, 0], false),
                "menuitem" => draw_text(&mut img, x1 + 6, y1 + 4, &name, 2, [0, 0, 0], false),
                "hyperlink" => draw_text(&mut img, x1 + 6, y1 + 7, &name, 2, [0, 90, 200], false),
                "text" => draw_text(&mut img, x1, y1 + 7, &name, 2, [0, 130, 60], false),
                _ => {}
            }
        }
        if let Some(t) = &s.tabs {
            fill_rect(&mut img, 0, 0, W, 44, [38, 38, 42]);
            let w = t.width();
            for (i, n) in t.names.iter().enumerate() {
                let x = 20 + i as i32 * w;
                fill_rect(&mut img, x, 4, x + w - 4, 40, if i == 0 { [96, 96, 104] } else { [60, 60, 66] });
                fill_rect(&mut img, x + 10, 14, x + 24, 28, [90, 160, 90]);
                draw_text(&mut img, x + 34, 14, n, 2, [235, 235, 235], false);
            }
            draw_text(&mut img, 60, 120, &s.window, 3, [30, 30, 30], true);
        }
        if s.dialog {
            outline_rect(&mut img, 540, 330, 1060, 510, [120, 120, 120]);
            draw_text(&mut img, 560, 345, "Save As", 2, [0, 0, 0], true);
        }
        let mut bgra = vec![255u8; (W * H * 4) as usize];
        for i in 0..(W * H) as usize {
            bgra[i * 4] = img.px[i * 3 + 2];
            bgra[i * 4 + 1] = img.px[i * 3 + 1];
            bgra[i * 4 + 2] = img.px[i * 3];
        }
        bgra
    }

    fn type_into(s: &mut State, text: &str) {
        if let Some(p) = s.player.as_mut().filter(|_| s.process == "Spotify.exe") {
            if p.in_field {
                if std::mem::take(&mut p.all) {
                    p.field.clear();
                }
                p.field.push_str(text);
            }
            return;
        }
        if let Some(c) = s.chat.as_mut().filter(|_| s.process == "Discord.exe") {
            match c.switcher.as_mut() {
                Some(q) => q.push_str(text),
                None => c.draft.push_str(text),
            }
            return;
        }
        if let Some(t) = s.tube.as_mut() {
            t.typed.push_str(text);
            return;
        }
        if s.start_open {
            s.search.push_str(text);
        } else if s.dialog {
            if s.select_all {
                s.file_name.clear();
                s.select_all = false;
            }
            s.file_name.push_str(text);
        } else {
            if s.select_all {
                s.text.clear();
                s.select_all = false;
            }
            s.text.push_str(text);
        }
    }

    fn press(&self, s: &mut State, keys: &str) {
        self.log.lock().push(format!("key {keys}"));
        let keys = crate::os::Os::of(self.system).plain(keys);
        let keys = keys.as_str();
        if let Some(p) = s.player.as_mut().filter(|_| s.process == "Spotify.exe") {
            match keys {
                "ctrl+a" => p.all = p.in_field,
                "delete" | "backspace" if p.all => {
                    p.all = false;
                    p.field.clear();
                }
                "enter" if p.in_field && !p.field.is_empty() => {
                    p.query = p.field.clone();
                    p.in_field = false;
                    p.go("results");
                }
                _ => {}
            }
            Self::bump(s);
            return;
        }
        if let Some(c) = s.chat.as_mut().filter(|_| s.process == "Discord.exe") {
            match keys {
                "ctrl+k" => c.switcher = Some(String::new()),
                "escape" => c.switcher = None,
                "enter" => match c.switcher.clone() {
                    Some(q) => {
                        let name = |t: &str| t.trim_start_matches(['@', '*', '#']).to_lowercase();
                        let hit = c.known.iter().find(|k| k.starts_with('@') == q.starts_with('@') && k.to_lowercase().contains(&name(&q))).cloned();
                        if let Some(k) = hit {
                            c.at = k;
                            c.switcher = None;
                            c.draft.clear();
                        }
                    }
                    None if !c.draft.is_empty() => {
                        let t = std::mem::take(&mut c.draft);
                        c.sent.push((c.at.clone(), t));
                    }
                    None => {}
                },
                _ => {}
            }
            s.window = format!("{} - Discord", c.at);
            s.windows[0].0 = s.window.clone();
            Self::bump(s);
            return;
        }
        if let Some(t) = s.tube.as_mut() {
            match keys {
                "ctrl+t" => {
                    (t.page, t.typed) = ("tab".into(), String::new());
                    t.next = None;
                }
                "ctrl+l" => t.typed.clear(),
                "enter" => {
                    let u = std::mem::take(&mut t.typed);
                    t.went.push(u.clone());
                    let q: Vec<u8> = {
                        // %C4%B1 → ı
                        let (b, mut out, mut i) = (u.rsplit('=').next().unwrap_or("").as_bytes().to_vec(), Vec::new(), 0);
                        while i < b.len() {
                            match b[i] {
                                b'%' => {
                                    out.push(u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap(), 16).unwrap());
                                    i += 2;
                                }
                                b'+' => out.push(b' '),
                                c => out.push(c),
                            }
                            i += 1;
                        }
                        out
                    };
                    t.query = String::from_utf8_lossy(&q).to_string();
                    let to = if u.contains("results?") { "results" } else if u.ends_with("/videos") { "videos" } else { "home" };
                    t.next = Some((Instant::now() + std::time::Duration::from_millis(t.load_ms), to.into()));
                }
                "f" if t.page.starts_with("video:") => {
                    if t.since.is_some_and(|x| x.elapsed().as_millis() as u64 >= t.player_ms) {
                        t.full = !t.full;
                        t.went.push(format!("full {}", t.full));
                    }
                }
                _ => {}
            }
            Self::bump(s);
            return;
        }
        match keys {
            "win" => {
                s.start_open = !s.start_open;
                s.search.clear();
            }
            "enter" if s.start_open => {
                s.start_open = false;
                let name = if s.search.trim().is_empty() { "App".to_string() } else { s.search.trim().to_string() };
                let mut t = name.clone();
                if let Some(f) = t.get_mut(0..1) {
                    f.make_ascii_uppercase();
                }
                s.window = t;
                s.process = format!("{}.exe", name.to_lowercase().replace(' ', ""));
                s.windows.insert(0, (s.window.clone(), s.process.clone()));
            }
            "enter" if s.dialog => {
                s.dialog = false;
                s.saved = true;
                s.status = "Saved".into();
                s.focus = "editor";
            }
            "enter" => s.text.push('\n'),
            "ctrl+a" => s.select_all = true,
            "delete" | "backspace" => {
                if s.select_all {
                    if s.dialog {
                        s.file_name.clear()
                    } else {
                        s.text.clear()
                    }
                    s.select_all = false;
                } else if s.dialog {
                    s.file_name.pop();
                } else {
                    s.text.pop();
                }
            }
            "ctrl+s" => {
                s.saved = true;
                s.status = "Saved".into();
            }
            "escape" => {
                s.start_open = false;
                s.dialog = false;
            }
            _ => {}
        }
        Self::bump(s);
    }
}

impl Backend for FakeDesktop {
    fn name(&self) -> &'static str {
        self.system
    }
    fn apps(&self) -> Vec<(String, String)> {
        self.installed.clone()
    }
    fn launch(&self, id: &str) -> anyhow::Result<()> {
        let Some((name, _)) = self.installed.iter().find(|(_, i)| i == id) else { anyhow::bail!("no app {id}") };
        let mut s = self.st.lock();
        self.log.lock().push(format!("launch {id}"));
        s.window = name.clone();
        s.process = name.to_lowercase();
        let w = (s.window.clone(), s.process.clone());
        s.windows.insert(0, w);
        Self::bump(&mut s);
        Ok(())
    }
    fn volume(&self) -> Option<u8> {
        *self.loud.lock()
    }
    fn set_volume(&self, pct: u8) -> anyhow::Result<()> {
        anyhow::ensure!(self.system != "fake", "no volume");
        self.log.lock().push(format!("volume {pct}"));
        *self.loud.lock() = Some(pct);
        Ok(())
    }
    fn capture_kind(&self) -> &'static str {
        "fake"
    }
    fn screen_size(&self) -> (u32, u32) {
        (W as u32, H as u32)
    }
    fn scale_factor(&self) -> f64 {
        1.0
    }
    fn capture(&self) -> anyhow::Result<Frame> {
        let t = Instant::now();
        self.arrive();
        let s = self.st.lock().clone();
        let mut c = self.cache.lock();
        let px = match c.as_ref() {
            Some((v, px)) if *v == s.version => px.clone(),
            _ => {
                let px = Arc::new(Self::render(&s));
                *c = Some((s.version, px.clone()));
                px
            }
        };
        let px = if s.voice.as_ref().is_some_and(|v| v.stream) {
            // the stream: big shapes on the move, a new picture every 33 ms
            static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
            let n = (T0.get_or_init(Instant::now).elapsed().as_millis() / 33) as i32;
            let mut v = px.as_ref().clone();
            for y in STREAM.y..STREAM.y + STREAM.h {
                for x in STREAM.x..STREAM.x + STREAM.w {
                    let c = (((x + n * 31) / 60 + (y + n * 17) / 60) % 5 * 50) as u8;
                    let i = ((y * W + x) * 4) as usize;
                    v[i..i + 3].fill(c);
                }
            }
            Arc::new(v)
        } else {
            px
        };
        Ok(Frame { at: (0, 0), width: W as u32, height: H as u32, bgra: px, capture_ms: t.elapsed().as_millis() as u32 })
    }
    fn monitors(&self) -> Vec<Monitor> {
        let mut v = vec![Monitor { rect: Rect::new(0, 0, W, H), scale: 1.0 }];
        v.extend(self.second.lock().as_ref().map(|s| Monitor { rect: s.rect, scale: 1.5 }));
        v
    }
    fn capture_monitor(&self, m: Rect) -> anyhow::Result<Frame> {
        let s = self.second.lock();
        let s = s.as_ref().filter(|s| s.rect == m).ok_or_else(|| anyhow::anyhow!("no such monitor"))?;
        let mut img = Rgb { w: m.w as usize, h: m.h as usize, px: vec![60; (m.w * m.h * 3) as usize] };
        let l = |r: Rect| r.shift(-m.x, -m.y);
        let r = l(s.window);
        fill_rect(&mut img, r.x, r.y, r.x + r.w, r.y + r.h, if s.active { [235; 3] } else { [215; 3] });
        for (i, (_, _, r)) in s.elements.iter().enumerate() {
            let r = l(*r);
            fill_rect(&mut img, r.x, r.y, r.x + r.w, r.y + r.h, [40 + 30 * (i as u8 % 5), 90, 160]);
        }
        let bgra = img.px.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
        Ok(Frame { at: (m.x, m.y), width: m.w as u32, height: m.h as u32, bgra: Arc::new(bgra), capture_ms: 1 })
    }
    fn snapshot_on(&self, max_elements: usize, monitor: Rect) -> anyhow::Result<Snapshot> {
        let mut s = self.snapshot(max_elements)?;
        if let Some(b) = self.second.lock().as_ref() {
            if b.rect == monitor {
                s.elements = b.elements(max_elements);
                s.focused = None;
            } else if b.active {
                s.elements.clear();
            }
        }
        Ok(s)
    }
    fn snapshot(&self, max_elements: usize) -> anyhow::Result<Snapshot> {
        if let Some(b) = self.second.lock().clone() {
            let mut s = self.first_snapshot(max_elements)?;
            if b.active {
                s.windows.iter_mut().for_each(|w| w.foreground = false);
                s.windows.insert(0, b.info());
                (s.active_window, s.active_process, s.active_hwnd) = (b.title.clone(), b.process.clone(), Second::HWND);
                s.elements = b.elements(max_elements);
                s.focused = None;
            } else {
                s.windows.push(b.info());
            }
            return Ok(s);
        }
        self.first_snapshot(max_elements)
    }
    fn cursor_pos(&self) -> (i32, i32) {
        self.st.lock().cursor
    }
    fn mouse_move(&self, x: i32, y: i32) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        s.cursor = (x, y);
        if let Some(b) = s.board.as_mut() {
            b.moved(x, y);
        }
        self.log.lock().push(format!("move {x},{y}"));
        Ok(())
    }
    fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> anyhow::Result<()> {
        if let Some(b) = self.second.lock().as_mut() {
            b.active = b.rect.contains(x, y);
            if b.active {
                self.log.lock().push(format!("click {x},{y} {button:?} x{count}"));
                self.st.lock().cursor = (x, y);
                b.clicked.extend(b.elements.iter().find(|e| e.2.contains(x, y)).map(|e| e.1.clone()));
                return Ok(());
            }
        }
        let mut s = self.st.lock();
        s.cursor = (x, y);
        self.log.lock().push(format!("click {x},{y} {button:?} x{count}"));
        let hit = Self::elements(&s).into_iter().rev().find(|e| e.2.contains(x, y)).map(|e| (e.0, e.1));
        let spotify = s.process == "Spotify.exe";
        if let Some(p) = s.player.as_mut().filter(|_| spotify) {
            let (role, name) = hit.unwrap_or(("", String::new()));
            p.in_field = role == "combobox";
            match (role, name.as_str()) {
                ("hyperlink", "Tarkan") => p.go("artist"),
                ("button", n) if n.starts_with("Çal: ") => p.playing = n[6..].trim().to_string(),
                ("button", "Çal") => p.playing = "Yolla".into(),
                ("button", n) if n.ends_with(" parçasını çal") => p.playing = n.trim_start_matches("Tarkan'dan ").trim_end_matches(" parçasını çal").to_string(),
                ("combobox", _) => {}
                (_, n) => p.went.push(format!("click {n}")),
            }
            s.window = p.title();
            s.windows[0].0 = s.window.clone();
            Self::bump(&mut s);
            return Ok(());
        }
        if s.chat.is_some() && s.process == "Discord.exe" {
            Self::bump(&mut s);
            return Ok(());
        }
        if let Some(t) = s.tube.as_mut() {
            t.click(x, y);
            Self::bump(&mut s);
            return Ok(());
        }
        if let Some(t) = s.tabs.as_mut() {
            let i = ((x - 20) / t.width()) as usize;
            if button == MouseButton::Middle && y < 44 && x >= 20 && i < t.names.len() {
                let n = t.names.remove(i);
                t.closed.push(n);
            }
            if let (Some((title, process, ms)), 2) = (t.opens.clone(), count) {
                s.opening = Some((Instant::now() + std::time::Duration::from_millis(ms), title, process));
            }
            Self::bump(&mut s);
            return Ok(());
        }
        if let Some(v) = s.voice.as_mut() {
            let who = v.menu.take().map(|m| m.0);
            match (hit, button) {
                (Some(("button", n)), MouseButton::Right) if v.people.contains(&n) => v.menu = Some((n, x, y)),
                (Some(("button", n)), _) if n == "Bağlantıyı Kes" => v.kicked.push("ME".into()),
                (Some(("menuitem", n)), _) if n == "Bağlantıyı Kes" => {
                    if let Some(w) = who {
                        v.people.retain(|p| *p != w);
                        v.kicked.push(w);
                    }
                }
                _ => {}
            }
            Self::bump(&mut s);
            return Ok(());
        }
        if let Some((role, name)) = Self::hit(&s, x, y) {
            match (role, name.as_str(), s.dialog) {
                ("edit", _, false) => s.focus = "editor",
                ("edit", _, true) => s.focus = "filename",
                ("button", "Save", false) => {
                    s.dialog = true;
                    s.focus = "filename";
                }
                ("button", "Save", true) => {
                    s.dialog = false;
                    s.saved = true;
                    s.status = format!("Saved {}", s.file_name);
                    s.focus = "editor";
                }
                ("button", "Cancel", true) => {
                    s.dialog = false;
                    s.focus = "editor";
                }
                ("button", "Send", _) => {
                    s.sent = true;
                    s.status = "Sent".into();
                }
                _ => {}
            }
            Self::bump(&mut s);
        }
        Ok(())
    }
    fn mouse_down(&self, b: MouseButton) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        let (x, y) = s.cursor;
        if let Some(b) = s.board.as_mut() {
            b.press = Some((x, y, Instant::now()));
        }
        self.log.lock().push(format!("down {b:?}"));
        Ok(())
    }
    fn mouse_up(&self, b: MouseButton) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        let (x, y) = s.cursor;
        if s.board.as_mut().is_some_and(|b| b.up(x, y)) {
            Self::bump(&mut s);
        }
        self.log.lock().push(format!("up {b:?}"));
        Ok(())
    }
    fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> anyhow::Result<()> {
        self.log.lock().push(format!("scroll {x},{y} {dx},{dy}"));
        Ok(())
    }
    fn key_combo(&self, keys: &str) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        let k = keys.to_lowercase();
        self.press(&mut s, &k);
        Ok(())
    }
    fn type_text(&self, text: &str, mode: TypeMode) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        self.log.lock().push(format!("type {mode:?} {text}"));
        Self::type_into(&mut s, text);
        Self::bump(&mut s);
        Ok(())
    }
    fn ocr(&self, _region: Rect, _lang: &str) -> anyhow::Result<Vec<phase_types::OcrWord>> {
        self.arrive();
        if let Some(t) = &self.st.lock().tube {
            return Ok(t.words());
        }
        Ok(self.words.lock().clone())
    }
    fn release_modifiers(&self) {}
    fn focus_window(&self, query: &str) -> anyhow::Result<Option<WindowInfo>> {
        let mut s = self.st.lock();
        let q = query.to_lowercase();
        let hit = s.windows.iter().position(|(t, p)| t.to_lowercase().contains(&q) || p.to_lowercase().contains(&q));
        if let Some(i) = hit {
            let (t, p) = s.windows[i].clone();
            s.window = t.clone();
            s.process = p.clone();
            if s.player.is_some() || s.chat.is_some() {
                let w = s.windows.remove(i);
                s.windows.insert(0, w);
            }
            Self::bump(&mut s);
            return Ok(Some(WindowInfo { hwnd: (i + 1) as isize, title: t, process: p, ..Default::default() }));
        }
        Ok(None)
    }
    fn shell_open(&self, target: &str) -> anyhow::Result<()> {
        let mut s = self.st.lock();
        self.log.lock().push(format!("open {target}"));
        s.window = format!("{target} - Browser");
        s.process = "msedge.exe".into();
        Self::bump(&mut s);
        Ok(())
    }
    fn set_excluded_hwnds(&self, hwnds: &[isize]) {
        *self.excluded.lock() = hwnds.to_vec();
    }
    fn window_rect(&self, hwnd: isize) -> Option<Rect> {
        self.windows_rects.lock().iter().find(|(h, _)| *h == hwnd).map(|(_, r)| *r)
    }
    fn visible_rect(&self, hwnd: isize) -> Option<Rect> {
        let r = self.window_rect(hwnd)?;
        match self.windows_regions.lock().iter().find(|(h, _)| *h == hwnd) {
            Some((_, rel)) => Some(Rect::new(r.x + rel.x, r.y + rel.y, rel.w, rel.h)),
            None => Some(r),
        }
    }
    fn move_window(&self, hwnd: isize, x: i32, y: i32) -> anyhow::Result<()> {
        for (h, r) in self.windows_rects.lock().iter_mut() {
            if *h == hwnd {
                r.x = x;
                r.y = y;
            }
        }
        self.log.lock().push(format!("move_window {hwnd} {x},{y}"));
        Ok(())
    }
    fn work_area(&self, x: i32, y: i32) -> Rect {
        if let Some(b) = self.second.lock().as_ref().filter(|b| b.rect.contains(x, y)) {
            return Rect::new(b.rect.x, b.rect.y, b.rect.w, b.rect.h - 40);
        }
        Rect::new(0, 0, W, H - 48)
    }
    fn confirm_box(&self, title: &str, _text: &str, _timeout_s: u32) -> bool {
        self.log.lock().push(format!("confirm_box {title}"));
        self.auto_confirm.load(Ordering::SeqCst)
    }
    fn key_down(&self, key: &str) -> anyhow::Result<()> {
        self.log.lock().push(format!("keydown {key}"));
        Ok(())
    }
    fn key_up(&self, key: &str) -> anyhow::Result<()> {
        self.log.lock().push(format!("keyup {key}"));
        Ok(())
    }
    fn wheel(&self, x: i32, y: i32, dx: i32, dy: i32) -> anyhow::Result<()> {
        self.log.lock().push(format!("wheel {x},{y} {dx},{dy}"));
        Ok(())
    }
    fn clipboard_get(&self) -> anyhow::Result<String> {
        Ok(self.clipboard.lock().clone())
    }
    fn front(&self) -> Option<WindowInfo> {
        self.arrive();
        if let Some(b) = self.second.lock().as_ref().filter(|b| b.active) {
            return Some(b.info());
        }
        let s = self.st.lock();
        let title = if s.start_open { "Start".to_string() } else { s.window.clone() };
        let process = if s.start_open { "StartMenuExperienceHost.exe".to_string() } else { s.process.clone() };
        let h = if s.tube.as_ref().is_some_and(|t| !t.full) { H - 48 } else { H };
        Some(WindowInfo { hwnd: 1, title, process, pid: 1, rect: Rect::new(0, 0, W, h), minimized: false, foreground: true })
    }
    fn clipboard_set_image(&self, w: u32, h: u32, _bgra: &[u8]) -> anyhow::Result<()> {
        self.log.lock().push(format!("clipboard image {w}x{h}"));
        Ok(())
    }
    fn clipboard_set(&self, text: &str) -> anyhow::Result<()> {
        *self.clipboard.lock() = text.to_string();
        self.log.lock().push("clipboard set".into());
        Ok(())
    }
    fn window_op(&self, sel: &phase_types::WinSel, op: phase_types::WinOp) -> anyhow::Result<Option<WindowInfo>> {
        let q = if sel.query.is_empty() && sel.pid == 0 { self.st.lock().window.clone() } else { sel.query.clone() };
        if sel.pid > 0 {
            // pid N = the N-th fake window
            let s = self.st.lock();
            let Some((t, p)) = s.windows.get(sel.pid as usize - 1).cloned() else { return Ok(None) };
            drop(s);
            self.log.lock().push(format!("window {op:?} pid {}", sel.pid));
            if op == phase_types::WinOp::Focus {
                return self.focus_window(&t);
            }
            return Ok(Some(WindowInfo { title: t, process: p, pid: sel.pid, ..Default::default() }));
        }
        self.log.lock().push(format!("window {op:?} {q}"));
        if let phase_types::WinOp::Place(r) = op {
            for (_, old) in self.windows_rects.lock().iter_mut().filter(|(h, _)| *h == sel.hwnd) {
                *old = if r.w > 0 { r } else { Rect::new(r.x, r.y, old.w, old.h) };
            }
        }
        if op == phase_types::WinOp::Focus {
            return self.focus_window(&q);
        }
        let s = self.st.lock();
        let ql = q.to_lowercase();
        Ok(s.windows.iter().find(|(t, p)| t.to_lowercase().contains(&ql) || p.to_lowercase().contains(&ql)).map(|(t, p)| WindowInfo {
            title: t.clone(),
            process: p.clone(),
            ..Default::default()
        }))
    }
}
