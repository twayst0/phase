//! phase on a simulated Linux and a simulated Mac: the same words, other shortcuts and apps.
//! (What the real ones do is tested where they are.)

use phase_engine::fake::FakeDesktop;
use phase_engine::{Engine, EngineOptions};
use phase_types::{NullOverlay, NullWatch};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::broadcast;

const MAC: &[(&str, &str)] = &[
    ("Calculator", "com.apple.calculator"),
    ("Safari", "com.apple.Safari"),
    ("System Settings", "com.apple.systempreferences"),
    ("Finder", "com.apple.finder"),
    ("Spotify", "com.spotify.client"),
];
const LINUX: &[(&str, &str)] = &[
    ("Calculator", "org.gnome.Calculator.desktop"),
    ("Firefox", "firefox.desktop"),
    ("Settings", "org.gnome.Settings.desktop"),
    ("Files", "org.gnome.Nautilus.desktop"),
];

/// The agents installed on this computer must not hear of a test: they would work on its real screen.
fn no_real_agents() {
    for k in ["PHASE_AGY_PATH", "PHASE_CLAUDE_PATH", "PHASE_CODEX_PATH", "PHASE_GEMINI_PATH"] {
        std::env::set_var(k, "none");
    }
}

struct Desk {
    e: Arc<Engine>,
    fake: Arc<FakeDesktop>,
    rx: broadcast::Receiver<Value>,
}

impl Desk {
    async fn new(system: &'static str, apps: &[(&str, &str)]) -> Desk {
        let dir = std::env::temp_dir().join(format!("phase-sys-{}-{}", std::process::id(), phase_engine::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = Arc::new(FakeDesktop::on(system, apps));
        no_real_agents();
        let e = Engine::new(EngineOptions {
            backend: fake.clone(),
            overlay: Arc::new(NullOverlay),
            watch: Arc::new(NullWatch),
            exe_path: "/opt/phase/phase".into(),
            data_dir: dir,
            ui_attached: true,
        })
        .unwrap();
        e.handle_ui(json!({"type": "settings", "values": {"ui.lang": "tr", "ui.motion": "max"}})).await;
        // (the list of apps is read in the background)
        tokio::time::sleep(Duration::from_millis(150)).await;
        let rx = e.subscribe();
        Desk { e, fake, rx }
    }

    /// Said; the end of the run and what was done on the desktop.
    async fn say(&mut self, t: &str) -> (Value, Vec<String>) {
        self.fake.log.lock().clear();
        self.e.handle_ui(json!({"type": "run", "task": t})).await;
        loop {
            let v = tokio::time::timeout(Duration::from_secs(12), self.rx.recv()).await.unwrap_or_else(|_| panic!("no run_end for {t}")).unwrap();
            if v["type"] == "run_end" {
                return (v, self.fake.log.lock().iter().filter(|l| !l.starts_with("move ")).cloned().collect());
            }
        }
    }

    fn front(&self, title: &str, process: &str) {
        let mut s = self.fake.st.lock();
        (s.window, s.process) = (title.into(), process.into());
        s.windows = vec![(title.into(), process.into())];
        s.version += 1;
    }

    /// One MCP request on a connection of its own.
    async fn mcp(&self, method: &str, params: Value) -> Value {
        let (a, b) = tokio::io::duplex(1 << 22);
        let (sr, sw) = tokio::io::split(b);
        let e = self.e.clone();
        tokio::spawn(async move { e.serve_mcp(sr, sw).await });
        let (r, mut w) = tokio::io::split(a);
        w.write_all(format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).as_bytes()).await.unwrap();
        let mut lines = BufReader::new(r).lines();
        loop {
            let l = tokio::time::timeout(Duration::from_secs(20), lines.next_line()).await.unwrap().unwrap().unwrap();
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["id"] == 1 {
                return v["result"].clone();
            }
        }
    }

    async fn act(&self, actions: Value) -> String {
        let r = self.mcp("tools/call", json!({"name": "act", "arguments": {"actions": actions, "observe_after": false}})).await;
        r["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
    }
}

fn has(log: &[String], l: &str) -> bool {
    log.iter().any(|x| x == l)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mac() {
    let mut d = Desk::new("macos", MAC).await;
    // apps are started, nothing is typed into a Start menu
    let (end, log) = d.say("Hesap makinesini aç").await;
    assert!(end["ok"] == true && has(&log, "launch com.apple.calculator") && !log.iter().any(|l| l.starts_with("key ") || l.starts_with("type ")), "{end} {log:?}");
    let (end, log) = d.say("ayarları aç").await;
    assert!(end["ok"] == true && has(&log, "launch com.apple.systempreferences"), "{end} {log:?}");
    let (end, log) = d.say("indirilenler klasörünü aç").await;
    assert!(end["ok"] == true && log.iter().any(|l| l.starts_with("open ") && l.ends_with("Downloads")) && !log.iter().any(|l| l.starts_with("key ")), "{end} {log:?}");
    // a page that is called like it is not the app
    d.front("Calculator tips", "Safari");
    let (_, log) = d.say("Hesap makinesini aç").await;
    assert!(has(&log, "launch com.apple.calculator"), "{log:?}");
    // the browser's shortcuts are the Mac's
    d.front("Haberler", "Safari");
    for (t, k) in [("yeni sekme aç", "key cmd+t"), ("sonraki sekme", "key ctrl+tab"), ("geri dön", "key cmd+["), ("sayfayı yenile", "key cmd+r"), ("en alta in", "key cmd+down"), ("kopyala", "key cmd+c"), ("masaüstünü göster", "key f11")] {
        let (end, log) = d.say(t).await;
        assert!(end["ok"] == true && has(&log, k), "{t}: {end} {log:?}");
    }
    let (_, log) = d.say("sekmeyi kapat").await;
    assert!(has(&log, "key cmd+w"), "{log:?}");
    let (end, log) = d.say("geri al").await;
    assert!(end["status"] == "done" && has(&log, "key cmd+shift+t"), "{end} {log:?}");
    // keys the user names are pressed as they were named
    let (_, log) = d.say("ctrl k yap").await;
    assert!(has(&log, "key ctrl+k"), "{log:?}");
    let (_, log) = d.say("komut k yap").await;
    assert!(has(&log, "key cmd+k"), "{log:?}");
    // no such thing there: said, nothing pressed
    let (end, log) = d.say("pano geçmişini aç").await;
    assert!(end["summary"].as_str().unwrap().contains("pano geçmişi yok") && log.is_empty(), "{end} {log:?}");
    // the volume at once
    let (end, log) = d.say("sesi biraz kıs").await;
    assert!(end["ok"] == true && has(&log, "volume 30") && !has(&log, "key volumedown"), "{end} {log:?}");
    let (end, log) = d.say("sesi yüzde 10 yap").await;
    assert!(end["summary"] == "Ses %10." && log == ["volume 10"], "{end} {log:?}");
    // half of the screen: the window is moved, there is no shortcut
    let (end, log) = d.say("pencereyi sola yasla").await;
    assert!(end["ok"] == true && log.iter().any(|l| l.starts_with("window Place")) && !log.iter().any(|l| l.starts_with("key ")), "{end} {log:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mac_over_mcp() {
    let d = Desk::new("macos", MAC).await;
    let init = d.mcp("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
    let i = init["instructions"].as_str().unwrap();
    assert!(i.contains("this Mac") && i.contains("cmd+c") && !i.contains("Windows PC") && !i.contains("from the taskbar"), "{i}");
    let tools = d.mcp("tools/list", json!({})).await["tools"].to_string();
    assert!(tools.contains("cmd+l") && !tools.contains("from Start") && !tools.contains("ctrl+l"), "{tools}");
    // what a client sends is pressed as it is
    let r = d.act(json!([{"type": "key", "keys": "cmd+z"}, {"type": "key", "keys": "ctrl+e"}, {"type": "launch", "app": "safari"}])).await;
    let log = d.fake.log.lock().clone();
    assert!(has(&log, "key cmd+z") && has(&log, "key ctrl+e") && has(&log, "launch com.apple.Safari"), "{r}\n{log:?}");
    // a field is emptied with the Mac's own shortcut
    d.act(json!([{"type": "type", "text": "selam", "clear": true}])).await;
    assert!(has(&d.fake.log.lock(), "key cmd+a"));
    let r = d.act(json!([{"type": "launch", "app": "Photoshop"}])).await;
    assert!(r.contains("no app called “Photoshop”") && r.contains("Calculator"), "{r}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_linux() {
    let mut d = Desk::new("linux", LINUX).await;
    let (end, log) = d.say("Hesap makinesini aç").await;
    assert!(end["ok"] == true && has(&log, "launch org.gnome.Calculator.desktop") && !has(&log, "key win"), "{end} {log:?}");
    let (end, log) = d.say("çöp kutusunu aç").await;
    assert!(end["ok"] == true && has(&log, "open trash:///"), "{end} {log:?}");
    d.front("Haberler — Mozilla Firefox", "firefox");
    for (t, k) in [("yeni sekme aç", "key ctrl+t"), ("geri dön", "key alt+left"), ("sekmeyi kapat", "key ctrl+w")] {
        let (end, log) = d.say(t).await;
        assert!(end["ok"] == true && has(&log, k), "{t}: {end} {log:?}");
    }
    let (end, log) = d.say("geri al").await;
    assert!(end["status"] == "done" && has(&log, "key ctrl+shift+t"), "{end} {log:?}");
    let (end, log) = d.say("sesi yüzde 65 yap").await;
    assert!(end["ok"] == true && log == ["volume 65"], "{end} {log:?}");
    // whatever this desktop has for it, the windows are gone
    let (end, log) = d.say("masaüstünü göster").await;
    assert!(end["ok"] == true && log.iter().any(|l| l == "key win+d" || l == "key ctrl+alt+d" || l.starts_with("window Minimize")), "{end} {log:?}");
    // a site with no browser open: the user's own one
    d.front("Untitled", "texteditor");
    let (end, log) = d.say("YouTube'u aç").await;
    assert!(end["ok"] == true && log.iter().any(|l| l.starts_with("launch firefox") || l.starts_with("open https://")), "{end} {log:?}");
    let init = d.mcp("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
    let i = init["instructions"].as_str().unwrap();
    assert!(i.contains("this Linux computer") && i.contains("ctrl+l") && !i.contains("from the taskbar"), "{i}");
}

/// Windows (and the simulated desktop) hear what they always heard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_is_as_it_was() {
    let d = Desk::new("fake", &[]).await;
    let init = d.mcp("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
    assert_eq!(init["instructions"], phase_engine::mcp::INSTRUCTIONS);
    assert_eq!(&d.mcp("tools/list", json!({})).await["tools"], phase_engine::mcp::tools());
}
