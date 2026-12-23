//! Speech recognition through the browser (v0.6.4).
//!
//! A small local whisper model hears Turkish poorly and only after you stop. Chrome's built-in
//! `webkitSpeechRecognition` uses Google's recognizer (the one behind Chrome voice search): very
//! good Turkish, results while you talk, end of speech detected by the service. phase starts a
//! dedicated, invisible Chrome (or Edge) app window with its own profile, pointed at `/stt`, and
//! the page talks to phase over the UI WebSocket:
//!
//! ```text
//!   UI    → {type:"stt_start", lang} · {type:"stt_stop"}            handled here
//!   phase → {type:"stt_ctl", on, lang}                               to the page
//!   page  → {type:"stt_hello", supported} · {type:"stt_event", …}    handled here
//!   phase → {type:"stt", state, text?, error?, browser}              to the UI
//! ```
//! `state` for the UI: ready | listening | speech | partial | final | error | ended | unavailable.
//! When there is no browser, the page never connects, or it says unsupported, the UI gets
//! `unavailable` and falls back to whisper. No API key: the browser's own service.

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// How long the page may take to connect after the browser starts.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The browser is closed after this long without listening.
/// v1.0: an hour (v0.6.7 closed it after 15 min, and the first command after a break waited
/// ~1.5 s for the browser to start again).
const IDLE_CLOSE: Duration = Duration::from_secs(60 * 60);

/// How long the browser's window may take to come up; a cold start on a slow PC took ten seconds,
/// and a window that comes later than this stays in sight.
const COMES_UP: Duration = Duration::from_secs(45);
/// … and how long phase keeps an eye on it once it is there (it may take the focus again).
#[cfg(windows)]
const KEEP_AN_EYE: Duration = Duration::from_secs(7);

pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<crate::voice::Job>,
    pid: u32,
    connected: bool,
    supported: Option<bool>,
    want: bool,
    lang: String,
    browser: String,
    launched: Option<Instant>,
    last_use: Option<Instant>,
    /// bumped on every launch: a late watchdog must not report a newer browser as failed
    gen: u64,
}

pub struct Stt {
    inner: Mutex<Inner>,
    emit: Mutex<Option<Emit>>,
}

static STT: OnceLock<Arc<Stt>> = OnceLock::new();

pub fn get() -> Arc<Stt> {
    STT.get_or_init(|| Arc::new(Stt { inner: Mutex::new(Inner::default()), emit: Mutex::new(None) })).clone()
}

/// Chrome first (Google's recognizer), then Edge (Microsoft's), as installed on this machine.
pub fn find_browser() -> Option<(PathBuf, &'static str)> {
    if let Some(p) = std::env::var_os("PHASE_STT_BROWSER").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some((p, "custom"));
    }
    #[cfg(target_os = "linux")]
    {
        // a browser in a sandbox (snap, flatpak) cannot use a profile phase gives it
        let at = |names: &[&str]| names.iter().find_map(|n| phase_linux::apps::on_path(n)).filter(|p| !p.starts_with("/snap"));
        // (Chromium has no recognizer of its own: Google gives that to Chrome only)
        at(&["google-chrome-stable", "google-chrome", "google-chrome-beta"]).map(|p| (p, "chrome")).or_else(|| at(&["microsoft-edge-stable", "microsoft-edge"]).map(|p| (p, "edge")))
    }
    #[cfg(target_os = "macos")]
    {
        let at = |app: &str, exe: &str| {
            [PathBuf::from("/Applications"), crate::paths::home().join("Applications")].into_iter().map(|d| d.join(app).join("Contents/MacOS").join(exe)).find(|p| p.is_file())
        };
        at("Google Chrome.app", "Google Chrome").map(|p| (p, "chrome")).or_else(|| at("Microsoft Edge.app", "Microsoft Edge").map(|p| (p, "edge")))
    }
    #[cfg(windows)]
    installed_on_windows()
}

#[cfg(windows)]
fn installed_on_windows() -> Option<(PathBuf, &'static str)> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut cands: Vec<(PathBuf, &'static str)> = Vec::new();
    for base in [env("ProgramFiles"), env("ProgramFiles(x86)"), env("LOCALAPPDATA")].into_iter().flatten() {
        cands.push((base.join("Google").join("Chrome").join("Application").join("chrome.exe"), "chrome"));
    }
    for base in [env("ProgramFiles(x86)"), env("ProgramFiles"), env("LOCALAPPDATA")].into_iter().flatten() {
        cands.push((base.join("Microsoft").join("Edge").join("Application").join("msedge.exe"), "edge"));
    }
    cands.into_iter().find(|(p, _)| p.is_file())
}

/// phase 1: Chrome and Edge fetch language models of gigabytes into every profile that is used for a
/// while; phase's own invisible one has no use for them. Nor for a big cache.
pub const NO_MODELS: &str = "OptimizationGuideModelDownloading,OptimizationGuideOnDeviceModel,OptimizationHints,OptimizationTargetPrediction";
pub const CACHE: &str = "--disk-cache-size=16000000";
/// A profile that has grown beyond this is made anew.
const PROFILE_MAX: u64 = 350 * 1024 * 1024;

fn size_of(dir: &Path, left: &mut u32) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut n = 0;
    for f in rd.flatten() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        match f.metadata() {
            Ok(m) if m.is_dir() => n += size_of(&f.path(), left),
            Ok(m) => n += m.len(),
            _ => {}
        }
    }
    n
}

/// Before phase's own browser starts: its profile must not eat the disk over the months.
pub fn trim_profile(dir: &Path) {
    if dir.parent() != Some(crate::paths::local_dir().as_path()) {
        return;
    }
    let n = size_of(dir, &mut 20_000);
    if n > PROFILE_MAX {
        log::info!("{}: {} MB, made anew", dir.file_name().unwrap_or_default().to_string_lossy(), n >> 20);
        if let Err(e) = std::fs::remove_dir_all(dir) {
            log::info!("… not all of it: {e}");
        }
    }
}

/// What hides a window differs, and so does what the browser needs for it.
pub fn system_args() -> Vec<String> {
    if cfg!(target_os = "linux") {
        // phase can make an X11 window invisible, not a Wayland one
        vec!["--ozone-platform=x11".into(), "--password-store=basic".into()]
    } else if cfg!(target_os = "macos") {
        vec!["--use-mock-keychain".into(), "--window-position=20000,20000".into()]
    } else {
        vec![]
    }
}

/// Start a helper that ends with phase, however phase ends. (Windows: the caller puts it into a job.)
pub fn spawn(cmd: Command) -> std::io::Result<Child> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        use std::sync::mpsc::{channel, Sender};
        // Linux ends the child with the *thread* that started it: so one that stays starts them all
        type Order = (Command, Sender<std::io::Result<Child>>);
        static STARTER: Mutex<Option<Sender<Order>>> = Mutex::new(None);
        let mut cmd = cmd;
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut g = STARTER.lock();
        if g.is_none() {
            let (tx, rx) = channel::<Order>();
            std::thread::Builder::new().name("phase-starter".into()).spawn(move || {
                while let Ok((mut c, back)) = rx.recv() {
                    let _ = back.send(c.spawn());
                }
            })?;
            *g = Some(tx);
        }
        let (tx, rx) = channel();
        let gone = || std::io::Error::other("the thread that starts helpers is gone");
        g.as_ref().ok_or_else(gone)?.send((cmd, tx)).map_err(|_| gone())?;
        rx.recv().map_err(|_| gone())?
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut cmd = cmd;
        cmd.spawn()
    }
}

/// phase's own browser window is there (a hidden or minimized page stops listening), but nobody
/// sees it, and the window the user was in keeps the keyboard.
pub fn hide_window_of(pid: u32) {
    #[cfg(windows)]
    let front = win::foreground();
    #[cfg(target_os = "linux")]
    let front = phase_linux::bar::front();
    std::thread::spawn(move || {
        #[cfg(windows)]
        win::hide_browser_windows(pid, front, COMES_UP);
        #[cfg(target_os = "linux")]
        phase_linux::bar::hide_browser_windows(pid, front, COMES_UP);
        #[cfg(target_os = "macos")]
        phase_mac::shell::hide_browser_windows(pid, COMES_UP);
    });
}

/// Browser flags: an app window (no tabs, no address bar) on a throw-away profile, microphone
/// allowed without a prompt (only in this profile), never throttled in the background.
pub fn browser_args(url: &str, profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        format!("--app={url}"),
        "--use-fake-ui-for-media-stream".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-extensions".into(),
        "--disable-sync".into(),
        "--disable-session-crashed-bubble".into(),
        "--hide-crash-restore-bubble".into(),
        "--disable-background-timer-throttling".into(),
        "--disable-renderer-backgrounding".into(),
        "--disable-backgrounding-occluded-windows".into(),
        format!("--disable-features=CalculateNativeWinOcclusion,Translate,MediaRouter,GlobalMediaControls,MacWebContentsOcclusion,{NO_MODELS}"),
        "--disable-component-update".into(),
        CACHE.into(),
        "--autoplay-policy=no-user-gesture-required".into(),
        "--mute-audio".into(),
        "--window-size=320,200".into(),
    ]
    .into_iter()
    .chain(system_args())
    .collect()
}

/// "tr" / "en" / "tr-TR" → a BCP-47 tag for the recognizer.
pub fn bcp47(lang: &str) -> String {
    match lang.trim() {
        "" => "en-US".into(),
        l => phase_engine::langs::bcp47(l),
    }
}

impl Stt {
    pub fn set_emit(&self, f: Emit) {
        *self.emit.lock() = Some(f);
    }

    fn emit(&self, ty: &str, v: Value) {
        if let Some(f) = self.emit.lock().clone() {
            f(ty, v);
        }
    }

    fn to_ui(&self, mut v: Value) {
        let browser = self.inner.lock().browser.clone();
        if let Value::Object(m) = &mut v {
            m.remove("type");
            m.insert("browser".into(), json!(browser));
        }
        self.emit("stt", v);
    }

    /// One `stt_*` message from a WebSocket client. `is_page`: set when this connection said hello.
    pub fn handle(self: &Arc<Self>, v: &Value, port: u16, token: &str, is_page: &mut bool) {
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "stt_start" => {
                let lang = bcp47(v.get("lang").and_then(Value::as_str).unwrap_or(""));
                let ready = {
                    let mut g = self.inner.lock();
                    g.want = true;
                    g.lang = lang.clone();
                    g.last_use = Some(Instant::now());
                    g.connected && g.supported == Some(true)
                };
                if ready {
                    self.emit("stt_ctl", json!({"on": true, "lang": lang}));
                } else if !self.alive() {
                    self.launch(port, token);
                }
                // else: the page is starting; it gets stt_ctl when it says hello
            }
            "stt_stop" => {
                {
                    let mut g = self.inner.lock();
                    g.want = false;
                    g.last_use = Some(Instant::now());
                }
                self.emit("stt_ctl", json!({"on": false}));
            }
            "stt_warm" => {
                // the mic button went down / the bar opened: start the browser early (a tap
                // follows) and keep it open a while longer
                self.inner.lock().last_use = Some(Instant::now());
                if !self.alive() && find_browser().is_some() {
                    self.launch(port, token);
                }
            }
            "stt_hello" => {
                *is_page = true;
                let supported = v.get("supported").and_then(Value::as_bool).unwrap_or(false);
                let (want, lang) = {
                    let mut g = self.inner.lock();
                    g.connected = true;
                    g.supported = Some(supported);
                    (g.want, g.lang.clone())
                };
                log::info!("stt: page connected (supported: {supported})");
                if !supported {
                    self.to_ui(json!({"state": "unavailable", "reason": "unsupported"}));
                    return;
                }
                self.to_ui(json!({"state": "ready"}));
                if want {
                    self.emit("stt_ctl", json!({"on": true, "lang": lang}));
                }
            }
            "stt_event" => {
                // (silence every few seconds is no news)
                if v["state"] == "error" && !matches!(v["error"].as_str(), Some("no-speech" | "aborted")) {
                    log::info!("stt: {}", v);
                }
                self.to_ui(v.clone());
            }
            _ => {}
        }
    }

    /// The page's WebSocket closed (the browser went away or reloads).
    pub fn page_gone(&self) {
        let mut g = self.inner.lock();
        g.connected = false;
    }

    fn alive(&self) -> bool {
        let mut g = self.inner.lock();
        match g.child.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(None) => true,
                _ => {
                    g.child = None;
                    g.connected = false;
                    false
                }
            },
            None => false,
        }
    }

    fn launch(self: &Arc<Self>, port: u16, token: &str) {
        let Some((exe, name)) = find_browser() else {
            self.to_ui(json!({"state": "unavailable", "reason": "no_browser"}));
            return;
        };
        let profile = crate::paths::local_dir().join("stt-browser");
        trim_profile(&profile);
        let _ = std::fs::create_dir_all(&profile);
        let lang = self.inner.lock().lang.clone();
        let url = format!("http://127.0.0.1:{port}/stt?t={token}&lang={}", bcp47(&lang));
        let mut cmd = Command::new(&exe);
        cmd.args(browser_args(&url, &profile)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let child = match spawn(cmd) {
            Ok(c) => c,
            Err(e) => {
                log::warn!("stt: cannot start {}: {e}", exe.display());
                self.to_ui(json!({"state": "unavailable", "reason": "spawn_failed"}));
                return;
            }
        };
        let pid = child.id();
        log::info!("stt: started {name} (pid {pid})");
        let gen = {
            let mut g = self.inner.lock();
            #[cfg(windows)]
            {
                g.job = Some(crate::voice::Job::assign(&child));
            }
            g.child = Some(child);
            g.pid = pid;
            g.connected = false;
            g.supported = None;
            g.browser = name.into();
            g.launched = Some(Instant::now());
            g.last_use = Some(Instant::now());
            g.gen += 1;
            g.gen
        };
        // make the window invisible and give the focus back, as soon as it exists
        hide_window_of(pid);
        // watchdog: the page must connect; then close the browser when unused for a while
        let me = self.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(250));
                let (connected, cur) = {
                    let g = me.inner.lock();
                    (g.connected, g.gen)
                };
                if cur != gen {
                    return;
                }
                if connected {
                    break;
                }
                if t0.elapsed() > CONNECT_TIMEOUT {
                    log::warn!("stt: the page did not connect in {} s", CONNECT_TIMEOUT.as_secs());
                    me.to_ui(json!({"state": "unavailable", "reason": "timeout"}));
                    me.close();
                    return;
                }
            }
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let idle = {
                    let g = me.inner.lock();
                    if g.gen != gen || g.child.is_none() {
                        return;
                    }
                    !g.want && g.last_use.map(|t| t.elapsed() > IDLE_CLOSE).unwrap_or(true)
                };
                if idle {
                    log::info!("stt: idle, closing the browser");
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
        g.supported = None;
    }

    #[cfg(test)]
    fn set_connected(&self, supported: bool) {
        let mut g = self.inner.lock();
        g.connected = true;
        g.supported = Some(supported);
    }
}

#[cfg(windows)]
pub(crate) mod win {
    use std::time::{Duration, Instant};
    use windows_sys::core::BOOL;
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
        SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_BOTTOM,
        LWA_ALPHA, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT,
    };

    pub fn foreground() -> isize {
        unsafe { GetForegroundWindow() as isize }
    }

    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        let (pid, out) = &mut *(lp as *mut (u32, Vec<isize>));
        let mut p = 0u32;
        GetWindowThreadProcessId(h, &mut p);
        if p == *pid && IsWindowVisible(h) != 0 {
            out.push(h as isize);
        }
        1
    }

    fn windows_of(pid: u32) -> Vec<isize> {
        let mut data: (u32, Vec<isize>) = (pid, Vec::new());
        unsafe { EnumWindows(Some(collect), &mut data as *mut _ as LPARAM) };
        data.1
    }

    /// The browser's window stays "shown" (a hidden or minimized page stops recognizing), but is
    /// fully transparent, click-through, out of the taskbar and Alt+Tab, never activated, and
    /// parked in a corner; the window the user was in gets the focus back.
    pub fn hide_browser_windows(pid: u32, fg_before: isize, wait: Duration) {
        let t0 = Instant::now();
        let mut done: Vec<isize> = Vec::new();
        let mut first: Option<Instant> = None;
        while first.map_or(t0.elapsed() < wait, |f| f.elapsed() < super::KEEP_AN_EYE) {
            for h in windows_of(pid) {
                if done.contains(&h) {
                    continue;
                }
                unsafe {
                    let hw = h as HWND;
                    let ex = GetWindowLongPtrW(hw, GWL_EXSTYLE);
                    let want = ex | (WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
                    SetWindowLongPtrW(hw, GWL_EXSTYLE, want);
                    SetLayeredWindowAttributes(hw, 0, 0, LWA_ALPHA);
                    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                    SetWindowPos(hw, HWND_BOTTOM, sw - 24, sh - 24, 320, 200, SWP_NOACTIVATE);
                    if GetForegroundWindow() == hw && fg_before != 0 {
                        SetForegroundWindow(fg_before as HWND);
                    }
                }
                done.push(h);
                first.get_or_insert_with(Instant::now);
                log::info!("stt: browser window {h:#x} made invisible");
            }
            if first.is_some_and(|f| f.elapsed() > Duration::from_millis(700)) {
                // late focus steal after the page loads
                unsafe {
                    let fg = GetForegroundWindow() as isize;
                    if done.contains(&fg) && fg_before != 0 {
                        SetForegroundWindow(fg_before as HWND);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_language_and_messages() {
        let a = browser_args("http://127.0.0.1:5/stt?t=x&lang=tr-TR", Path::new("/tmp/p"));
        assert!(a.contains(&"--app=http://127.0.0.1:5/stt?t=x&lang=tr-TR".to_string()));
        assert!(a.contains(&"--use-fake-ui-for-media-stream".to_string()));
        assert!(a.iter().any(|x| x.starts_with("--user-data-dir=")));
        assert_eq!((bcp47(""), bcp47("tr")), ("en-US".into(), "tr-TR".into()));
        assert_eq!(bcp47("en"), "en-US");
        assert_eq!(bcp47("de-DE"), "de-DE");

        let s = Arc::new(Stt { inner: Mutex::new(Inner::default()), emit: Mutex::new(None) });
        let got: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let g2 = got.clone();
        s.set_emit(Arc::new(move |t: &str, v: Value| g2.lock().push((t.to_string(), v))));
        // the page says hello before anyone asked: ready, no control message
        let mut page = false;
        s.handle(&json!({"type": "stt_hello", "supported": true}), 1, "t", &mut page);
        assert!(page);
        assert_eq!(got.lock().last().unwrap().0, "stt");
        assert_eq!(got.lock().last().unwrap().1["state"], "ready");
        // start while connected → control message with the language
        let mut ui = false;
        s.handle(&json!({"type": "stt_start", "lang": "tr"}), 1, "t", &mut ui);
        assert!(!ui);
        let (t, v) = got.lock().last().unwrap().clone();
        assert_eq!((t.as_str(), v["on"].as_bool(), v["lang"].as_str()), ("stt_ctl", Some(true), Some("tr-TR")));
        // page events go to the UI without their type
        s.handle(&json!({"type": "stt_event", "state": "final", "text": "Discord'u aç"}), 1, "t", &mut page);
        let (t, v) = got.lock().last().unwrap().clone();
        assert_eq!(t, "stt");
        assert_eq!((v["state"].as_str(), v["text"].as_str()), (Some("final"), Some("Discord'u aç")));
        assert!(v.get("type").is_none());
        // stop
        s.handle(&json!({"type": "stt_stop"}), 1, "t", &mut ui);
        assert_eq!(got.lock().last().unwrap().1["on"], false);
        // an unsupported page (no webkitSpeechRecognition) → the UI falls back to whisper
        s.handle(&json!({"type": "stt_hello", "supported": false}), 1, "t", &mut page);
        assert_eq!(got.lock().last().unwrap().1["state"], "unavailable");
        s.set_connected(true);
    }
}
