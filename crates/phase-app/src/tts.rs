//! Spoken answers with a natural voice (v1.7).
//!
//! What phase answers on the screen it can also say. Windows' own Turkish voice (Tolga) is spoken by
//! the bar's page itself; Edge has much better ones ("Microsoft Emel Online (Natural)"), but only
//! inside Edge. So phase opens its own invisible Edge window on `/tts` — the same way `stt.rs`
//! uses Chrome to listen — only when there is something to say, and closes it when it has been
//! quiet for a while. The text to be spoken goes to Microsoft's speech service then; with "the
//! computer's voice" in the settings nothing is sent anywhere.
//!
//! ```text
//!   UI    → {type:"tts_say", id, text, lang} · {type:"tts_stop"} · {type:"tts_warm"}
//!   phase → {type:"tts_ctl", say:{…}} / {stop:true}                to the page
//!   page  → {type:"tts_hello", voice} · {type:"tts_event", id, state, at?}
//!   phase → {type:"tts", state: ready|start|end|error|unavailable, id?, voice?}   to the UI
//! ```

use crate::stt::Emit;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(9);
/// Edge goes away after this long without a word.
const IDLE_CLOSE: Duration = Duration::from_secs(12 * 60);

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<crate::voice::Job>,
    connected: bool,
    /// its natural voice ("" = it has none)
    voice: Option<String>,
    /// said before the page was there
    waiting: Option<Value>,
    last_use: Option<Instant>,
    gen: u64,
    /// the system's own voice, while it speaks
    speaker: Option<Child>,
}

/// The program that speaks with a voice of this system, for a page that has none (WebKitGTK).
fn speaker(text: &str, lang: &str) -> Option<Command> {
    let short = lang.split(['-', '_']).next().unwrap_or("en").to_string();
    #[cfg(target_os = "linux")]
    {
        use phase_linux::apps::on_path;
        if let Some(p) = on_path("espeak-ng").or_else(|| on_path("espeak")) {
            let mut c = Command::new(p);
            c.args(["-v", &short, "-s", "165", "--", text]);
            return Some(c);
        }
        let mut c = Command::new(on_path("spd-say")?);
        c.args(["--wait", "-l", &short, "--", text]);
        Some(c)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = short;
        let mut c = Command::new("/usr/bin/say");
        c.args(["--", text]);
        Some(c)
    }
    #[cfg(windows)]
    {
        let _ = (text, short);
        None
    }
}

pub struct Tts {
    inner: Mutex<Inner>,
    emit: Mutex<Option<Emit>>,
}

static TTS: OnceLock<Arc<Tts>> = OnceLock::new();

pub fn get() -> Arc<Tts> {
    TTS.get_or_init(|| Arc::new(Tts { inner: Mutex::new(Inner::default()), emit: Mutex::new(None) })).clone()
}

pub fn find_edge() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PHASE_TTS_BROWSER").map(PathBuf::from) {
        return Some(p).filter(|p| p.is_file());
    }
    #[cfg(target_os = "linux")]
    return ["microsoft-edge-stable", "microsoft-edge"].iter().find_map(|n| phase_linux::apps::on_path(n));
    #[cfg(target_os = "macos")]
    return [PathBuf::from("/Applications"), crate::paths::home().join("Applications")]
        .into_iter()
        .map(|d| d.join("Microsoft Edge.app/Contents/MacOS/Microsoft Edge"))
        .find(|p| p.is_file());
    #[cfg(windows)]
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .iter()
        .filter_map(|k| std::env::var_os(k).map(PathBuf::from))
        .map(|b| b.join("Microsoft").join("Edge").join("Application").join("msedge.exe"))
        .find(|p| p.is_file())
}

pub fn edge_args(url: &str, profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        format!("--app={url}"),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-sync".into(),
        "--disable-session-crashed-bubble".into(),
        "--hide-crash-restore-bubble".into(),
        "--disable-background-timer-throttling".into(),
        "--disable-renderer-backgrounding".into(),
        "--disable-backgrounding-occluded-windows".into(),
        format!("--disable-features=CalculateNativeWinOcclusion,Translate,MediaRouter,GlobalMediaControls,HardwareMediaKeyHandling,msEdgeSidebarV2,{}", crate::stt::NO_MODELS),
        crate::stt::CACHE.into(),
        // nobody clicks in this window: speaking must not wait for a click
        "--autoplay-policy=no-user-gesture-required".into(),
        "--window-size=320,200".into(),
    ]
    .into_iter()
    .chain(crate::stt::system_args())
    .collect()
}

impl Tts {
    pub fn set_emit(&self, f: Emit) {
        *self.emit.lock() = Some(f);
    }

    fn emit(&self, ty: &str, v: Value) {
        if let Some(f) = self.emit.lock().clone() {
            f(ty, v);
        }
    }

    pub fn handle(self: &Arc<Self>, v: &Value, port: u16, token: &str, is_page: &mut bool) {
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "tts_say" if v["local"] == true => self.say_here(v["id"].clone(), v["text"].as_str().unwrap_or(""), v["lang"].as_str().unwrap_or("")),
            "tts_say" => {
                let say = json!({"id": v["id"], "lang": v["lang"], "text": v["text"].as_str().unwrap_or("").chars().take(1500).collect::<String>()});
                let ready = {
                    let mut g = self.inner.lock();
                    g.last_use = Some(Instant::now());
                    match (g.connected, g.voice.as_deref()) {
                        (true, Some("")) => {
                            drop(g);
                            self.emit("tts", json!({"state": "unavailable", "reason": "no_voice", "id": v["id"]}));
                            return;
                        }
                        (true, Some(_)) => true,
                        _ => {
                            g.waiting = Some(say.clone());
                            false
                        }
                    }
                };
                if ready {
                    self.emit("tts_ctl", json!({"say": say}));
                } else if !self.alive() {
                    self.launch(port, token);
                }
            }
            "tts_stop" => {
                {
                    let mut g = self.inner.lock();
                    g.waiting = None;
                    if let Some(mut c) = g.speaker.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                }
                self.emit("tts_ctl", json!({"stop": true}));
            }
            "tts_warm" => {
                self.inner.lock().last_use = Some(Instant::now());
                if !self.alive() && find_edge().is_some() {
                    self.launch(port, token);
                }
            }
            "tts_hello" => {
                *is_page = true;
                let voice = v.get("voice").and_then(Value::as_str).unwrap_or("").to_string();
                let waiting = {
                    let mut g = self.inner.lock();
                    g.connected = true;
                    g.voice = Some(voice.clone());
                    g.waiting.take()
                };
                log::info!("tts: page connected (voice: {voice:?})");
                if voice.is_empty() {
                    self.emit("tts", json!({"state": "unavailable", "reason": "no_voice", "id": waiting.map(|w| w["id"].clone())}));
                    return;
                }
                self.emit("tts", json!({"state": "ready", "voice": voice}));
                if let Some(say) = waiting {
                    self.emit("tts_ctl", json!({"say": say}));
                }
            }
            "tts_event" => {
                if v["state"] == "error" {
                    log::info!("tts: {v}");
                }
                self.inner.lock().last_use = Some(Instant::now());
                let mut o = v.clone();
                if let Value::Object(m) = &mut o {
                    m.remove("type");
                }
                self.emit("tts", o);
            }
            _ => {}
        }
    }

    /// With a voice of this computer; nothing leaves it.
    fn say_here(self: &Arc<Self>, id: Value, text: &str, lang: &str) {
        let none = |me: &Self, id: Value| me.emit("tts", json!({"state": "unavailable", "reason": "no_local", "id": id}));
        let text: String = text.chars().take(1500).collect();
        let child = speaker(&text, lang).and_then(|mut c| {
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            crate::stt::spawn(c).map_err(|e| log::warn!("tts: {e}")).ok()
        });
        let Some(child) = child else { return none(self, id) };
        let pid = child.id();
        if let Some(mut old) = self.inner.lock().speaker.replace(child) {
            let _ = old.kill();
            let _ = old.wait();
        }
        self.emit("tts", json!({"state": "start", "id": id, "voice": ""}));
        let me = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(80));
            let mut g = me.inner.lock();
            match g.speaker.as_mut() {
                Some(c) if c.id() == pid => match c.try_wait() {
                    Ok(None) => continue,
                    _ => g.speaker = None,
                },
                // stopped, or something else is being said
                _ => return,
            }
            drop(g);
            me.emit("tts", json!({"state": "end", "id": id}));
            return;
        });
    }

    pub fn page_gone(&self) {
        self.inner.lock().connected = false;
    }

    fn alive(&self) -> bool {
        let mut g = self.inner.lock();
        // a window left over from before can take the page over: our own process is gone then, the
        // page is there all the same
        let on = g.connected || g.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !on {
            g.child = None;
            g.voice = None;
        }
        on
    }

    fn launch(self: &Arc<Self>, port: u16, token: &str) {
        let gone = |me: &Self, why: &str| {
            let id = me.inner.lock().waiting.take().map(|w| w["id"].clone());
            me.emit("tts", json!({"state": "unavailable", "reason": why, "id": id}));
        };
        let Some(exe) = find_edge() else {
            gone(self, "no_browser");
            return;
        };
        let profile = crate::paths::local_dir().join("tts-browser");
        crate::stt::trim_profile(&profile);
        let _ = std::fs::create_dir_all(&profile);
        let url = format!("http://127.0.0.1:{port}/tts?t={token}");
        let mut cmd = Command::new(&exe);
        cmd.args(edge_args(&url, &profile)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let child = match crate::stt::spawn(cmd) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("tts: cannot start {}: {e}", exe.display());
                gone(self, "spawn_failed");
                return;
            }
        };
        let pid = child.id();
        log::info!("tts: started edge (pid {pid})");
        let gen = {
            let mut g = self.inner.lock();
            #[cfg(windows)]
            {
                g.job = Some(crate::voice::Job::assign(&child));
            }
            g.child = Some(child);
            g.connected = false;
            g.voice = None;
            g.last_use = Some(Instant::now());
            g.gen += 1;
            g.gen
        };
        crate::stt::hide_window_of(pid);
        let me = self.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(300));
                let (there, cur) = {
                    let g = me.inner.lock();
                    (g.connected, g.gen)
                };
                if cur != gen {
                    return;
                }
                if there {
                    break;
                }
                if t0.elapsed() > CONNECT_TIMEOUT {
                    log::warn!("tts: the page did not connect");
                    gone(&me, "timeout");
                    me.close();
                    return;
                }
            }
            loop {
                std::thread::sleep(Duration::from_secs(20));
                let idle = {
                    let g = me.inner.lock();
                    if g.gen != gen || g.child.is_none() {
                        return;
                    }
                    g.last_use.is_none_or(|t| t.elapsed() > IDLE_CLOSE)
                };
                if idle {
                    log::info!("tts: quiet for a while, closing the window");
                    me.close();
                    return;
                }
            }
        });
    }

    pub fn close(&self) {
        let mut g = self.inner.lock();
        if let Some(mut c) = g.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        #[cfg(windows)]
        {
            g.job = None;
        }
        g.connected = false;
        g.voice = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_said_waits_for_the_voice() {
        let t = Arc::new(Tts { inner: Mutex::new(Inner::default()), emit: Mutex::new(None) });
        let got: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let g2 = got.clone();
        t.set_emit(Arc::new(move |ty: &str, v: Value| g2.lock().push((ty.to_string(), v))));
        let (mut page, mut ui) = (false, false);
        // said while the page is starting
        t.inner.lock().waiting = Some(json!({"id": 3, "text": "Saat 17:30", "lang": "tr"}));
        t.handle(&json!({"type": "tts_hello", "voice": "Microsoft Emel Online (Natural)"}), 1, "t", &mut page);
        assert!(page && !ui);
        assert_eq!(got.lock()[0].1["state"], "ready");
        let said = got.lock()[1].clone();
        assert_eq!((said.0.as_str(), said.1["say"]["text"].as_str()), ("tts_ctl", Some("Saat 17:30")));
        // … and at once when it is there
        t.handle(&json!({"type": "tts_say", "id": 4, "text": "Tamam", "lang": "tr"}), 1, "t", &mut ui);
        assert_eq!(got.lock().last().unwrap().1["say"]["id"], 4);
        t.handle(&json!({"type": "tts_event", "id": 4, "state": "end"}), 1, "t", &mut page);
        assert_eq!(got.lock().last().unwrap().1, json!({"id": 4, "state": "end"}));
        t.handle(&json!({"type": "tts_stop"}), 1, "t", &mut ui);
        assert_eq!(got.lock().last().unwrap().1, json!({"stop": true}));
        // an Edge without natural voices: the UI speaks itself
        t.handle(&json!({"type": "tts_hello", "voice": ""}), 1, "t", &mut page);
        assert_eq!(got.lock().last().unwrap().1["state"], "unavailable");
        t.handle(&json!({"type": "tts_say", "id": 5, "text": "Tamam", "lang": "tr"}), 1, "t", &mut ui);
        assert_eq!(got.lock().last().unwrap().1["id"], 5);
        assert!(!edge_args("u", Path::new("p")).iter().any(|a| a.contains("mute-audio")));
    }
}
