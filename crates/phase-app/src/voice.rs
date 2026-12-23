//! Local speech-to-text with whisper.cpp (no cloud, works for Turkish).
//!
//! * First use: the UI shows a "one-time ~190 MB download" card; `voice_install` downloads the
//!   official whisper.cpp build for this system (pinned release, SHA-256 checked) and the
//!   `ggml-small-q5_1.bin` multilingual model (SHA-256 checked) into `%LOCALAPPDATA%\phase\voice`
//!   with the system's own `curl` and `tar`, emitting `voice_state` progress events.
//! * `whisper-server.exe` then runs on `127.0.0.1:<random port>`, kept warm (stopped after 10 min
//!   idle), inside a Job Object so it dies with phase.
//! * The page records 16 kHz mono WAV and POSTs it to `/voice?t=<ui token>`; we forward it to
//!   whisper's `/inference` and return `{"text": …}`.

use anyhow::{bail, Context, Result};
use parking_lot::Mutex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// whisper.cpp's own CPU build for this system: (address, size, SHA-256; "" = size and contents are
/// checked, no fixed hash). Pinned (the latest tag may ship without binaries); a second one is the
/// fallback. macOS: the project offers none; Homebrew's is used (`brew install whisper-cpp`).
#[cfg(windows)]
pub const ENGINES: &[(&str, u64, &str)] = &[
    ("https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.2/whisper-bin-x64.zip", 8_194_445, "49dcc16de826f20bd53d44f947a1ae49dfa81f86cad67a64d80820cb192d674a"),
    ("https://github.com/ggml-org/whisper.cpp/releases/download/b5454/whisper-bin-x64.zip", 8_194_445, ""),
];
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub const ENGINES: &[(&str, u64, &str)] =
    &[("https://github.com/ggml-org/whisper.cpp/releases/download/b5454/whisper-bin-ubuntu-x64.tar.gz", 10_364_195, "a72becf15d7917f990f6313867a52638b82b7f9ef237fb0c980dac56a135781c")];
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
pub const ENGINES: &[(&str, u64, &str)] =
    &[("https://github.com/ggml-org/whisper.cpp/releases/download/b5454/whisper-bin-ubuntu-arm64.tar.gz", 4_608_377, "6b95ebfc60447df48e70ef00a73bdc3f41679ed2d01ef465827206a2ff325149")];
#[cfg(not(any(windows, all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))))]
pub const ENGINES: &[(&str, u64, &str)] = &[];

/// What there is to download besides the model.
pub const ENGINE_SIZE: u64 = if ENGINES.is_empty() { 0 } else { ENGINES[0].1 };
/// Multilingual "small" model, 5-bit quantized: good Turkish at ~190 MB and real-time on a CPU.
/// (base is too weak for Turkish; medium-q5 is 540 MB and 3× slower.)
pub const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin";
pub const MODEL_FILE: &str = "ggml-small-q5_1.bin";
pub const MODEL_SIZE: u64 = 190_085_487;
pub const MODEL_SHA256: &str = "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb";
/// The server is stopped after this much idle time (it holds ~500 MB of RAM).
const IDLE_STOP: Duration = Duration::from_secs(600);
/// Recordings longer than this are cut at their quietest moments (whisper reads 30 s windows).
/// v0.6.4: the shortened audio context (`-ac 768`, 0.6.2) is gone again — it cost accuracy, and
/// whisper is now only the fallback behind the browser's recognizer.
pub const CHUNK_MAX_S: f32 = 28.0;

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Missing,
    Downloading { stage: &'static str, got: u64, total: u64 },
    Installed,
    Starting,
    Ready { port: u16 },
    Error { code: String, message: String },
}

impl State {
    pub fn to_json(&self) -> Value {
        let mb = ((MODEL_SIZE + ENGINE_SIZE) as f64 / 1_000_000.0).round();
        match self {
            State::Missing => json!({"state": "missing", "size_mb": mb}),
            State::Downloading { stage, got, total } => json!({
                "state": "downloading", "stage": stage, "got": got, "total": total, "size_mb": mb,
                "pct": if *total > 0 { ((*got as f64 / *total as f64) * 1000.0).round() / 10.0 } else { 0.0 },
            }),
            State::Installed => json!({"state": "installed", "size_mb": mb}),
            State::Starting => json!({"state": "starting", "size_mb": mb}),
            State::Ready { .. } => json!({"state": "ready", "size_mb": mb}),
            State::Error { code, message } => json!({"state": "error", "code": code, "message": message, "size_mb": mb}),
        }
    }
}

type Emit = Arc<dyn Fn(Value) + Send + Sync>;

pub struct Voice {
    dir: PathBuf,
    state: Mutex<State>,
    server: Mutex<Option<Server>>,
    cancel: Arc<AtomicBool>,
    emit: Mutex<Option<Emit>>,
    last_use: Mutex<Instant>,
}

struct Server {
    child: Child,
    port: u16,
    #[cfg(windows)]
    _job: Job,
}

static VOICE: OnceLock<Arc<Voice>> = OnceLock::new();

/// The process-wide voice manager (`%LOCALAPPDATA%\phase\voice`).
pub fn get() -> Arc<Voice> {
    VOICE.get_or_init(|| Arc::new(Voice::new(crate::paths::local_dir().join("voice")))).clone()
}

pub fn engine_exe(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    if cfg!(windows) {
        return bin.join("Release").join("whisper-server.exe");
    }
    // Homebrew's, or one the user has built
    let own = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].iter().map(|d| Path::new(d).join("whisper-server")).find(|p| p.is_file());
    // the archives keep it in a folder of their own
    let ours = std::iter::once(bin.clone())
        .chain(std::fs::read_dir(&bin).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()))
        .map(|d| d.join("whisper-server"))
        .find(|p| p.is_file());
    ours.or(own).unwrap_or_else(|| bin.join("whisper-server"))
}

impl Voice {
    pub fn new(dir: PathBuf) -> Voice {
        let v = Voice {
            dir,
            state: Mutex::new(State::Missing),
            server: Mutex::new(None),
            cancel: Arc::new(AtomicBool::new(false)),
            emit: Mutex::new(None),
            last_use: Mutex::new(Instant::now()),
        };
        if v.is_installed() {
            *v.state.lock() = State::Installed;
        }
        v
    }

    /// Where events go (`voice_state` to every UI client).
    pub fn set_emit(&self, f: Emit) {
        *self.emit.lock() = Some(f);
    }

    fn set(&self, s: State) {
        *self.state.lock() = s.clone();
        if let Some(e) = self.emit.lock().clone() {
            let mut v = s.to_json();
            v["type"] = json!("voice_state");
            e(v);
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().clone()
    }

    /// The model file: `PHASE_VOICE_MODEL` (any whisper.cpp ggml model, for QA or a bigger model)
    /// or the downloaded small-q5_1.
    pub fn model_path(&self) -> (PathBuf, bool) {
        match std::env::var_os("PHASE_VOICE_MODEL").map(PathBuf::from).filter(|p| p.is_file()) {
            Some(p) => (p, true),
            None => (self.dir.join(MODEL_FILE), false),
        }
    }

    pub fn is_installed(&self) -> bool {
        let (m, custom) = self.model_path();
        engine_exe(&self.dir).is_file() && std::fs::metadata(&m).map(|md| custom || md.len() == MODEL_SIZE).unwrap_or(false)
    }

    /// Handle a `voice_*` message from the UI; returns an immediate reply.
    pub fn handle(self: &Arc<Self>, msg: &Value) -> Option<Value> {
        let t = msg.get("type").and_then(Value::as_str).unwrap_or("");
        match t {
            "voice_status" => {}
            "voice_install" => self.install(),
            "voice_cancel" => self.cancel.store(true, Ordering::SeqCst),
            "voice_warm" => {
                if self.is_installed() {
                    let me = self.clone();
                    std::thread::spawn(move || {
                        let _ = me.ensure_server();
                    });
                }
            }
            "voice_remove" => {
                self.stop_server();
                let _ = std::fs::remove_dir_all(&self.dir);
                self.set(State::Missing);
            }
            _ => return None,
        }
        let mut v = self.state().to_json();
        v["type"] = json!("voice_state");
        Some(v)
    }

    /// Start the one-time download in the background (no-op if installed or already running).
    pub fn install(self: &Arc<Self>) {
        if self.is_installed() {
            if matches!(self.state(), State::Missing | State::Error { .. }) {
                self.set(State::Installed);
            }
            return;
        }
        if matches!(self.state(), State::Downloading { .. }) {
            return;
        }
        self.cancel.store(false, Ordering::SeqCst);
        self.set(State::Downloading { stage: "engine", got: 0, total: ENGINE_SIZE + MODEL_SIZE });
        let me = self.clone();
        std::thread::Builder::new()
            .name("phase-voice-dl".into())
            .spawn(move || match me.download_all() {
                Ok(()) => {
                    me.set(State::Installed);
                    let _ = me.ensure_server();
                }
                Err(e) => {
                    let msg = format!("{e:#}");
                    let code = if me.cancel.load(Ordering::SeqCst) {
                        "cancelled"
                    } else if msg.contains("engine_missing") {
                        "engine_missing"
                    } else if msg.contains("curl") && (msg.contains("not found") || msg.contains("cannot start")) {
                        "curl_missing"
                    } else if msg.contains("checksum") {
                        "checksum"
                    } else if msg.contains("tar") {
                        "extract_failed"
                    } else {
                        "download_failed"
                    };
                    log::warn!("voice download failed: {msg}");
                    me.set(State::Error { code: code.into(), message: msg.lines().next().unwrap_or("").chars().take(240).collect() });
                }
            })
            .ok();
    }

    fn download_all(&self) -> Result<()> {
        std::fs::create_dir_all(self.dir.join("dl"))?;
        let total = ENGINE_SIZE + MODEL_SIZE;
        // 1. whisper.cpp
        if !engine_exe(&self.dir).is_file() {
            if ENGINES.is_empty() {
                bail!("engine_missing: whisper-server is not installed (brew install whisper-cpp)");
            }
            let mut zip = PathBuf::new();
            let mut last_err = None;
            for (url, size, sha) in ENGINES {
                zip = self.dir.join("dl").join(url.rsplit('/').next().unwrap_or("engine"));
                match self.fetch(url, &zip, *size, Some(*sha).filter(|s| !s.is_empty()), "engine", 0, total) {
                    Ok(()) => {
                        last_err = None;
                        break;
                    }
                    Err(e) => {
                        if self.cancel.load(Ordering::SeqCst) {
                            return Err(e);
                        }
                        log::warn!("voice engine from {url}: {e:#}");
                        last_err = Some(e);
                    }
                }
            }
            if let Some(e) = last_err {
                return Err(e);
            }
            let bin = self.dir.join("bin");
            let _ = std::fs::remove_dir_all(&bin);
            std::fs::create_dir_all(&bin)?;
            unpack(&zip, &bin)?;
            if !engine_exe(&self.dir).is_file() {
                bail!("the whisper.cpp archive has no whisper-server");
            }
            let _ = std::fs::remove_file(&zip);
        }
        // 2. the model (resumable)
        let model = self.dir.join(MODEL_FILE);
        if std::fs::metadata(&model).map(|m| m.len() != MODEL_SIZE).unwrap_or(true) {
            let tmp = self.dir.join("dl").join(MODEL_FILE);
            self.fetch(MODEL_URL, &tmp, MODEL_SIZE, Some(MODEL_SHA256), "model", ENGINE_SIZE, total)?;
            std::fs::rename(&tmp, &model).or_else(|_| std::fs::copy(&tmp, &model).map(|_| ()))?;
        }
        let _ = std::fs::write(
            self.dir.join("installed.json"),
            serde_json::to_string_pretty(&json!({"engine": ENGINES.first().map(|e| e.0), "model": MODEL_FILE, "model_sha256": MODEL_SHA256}))?,
        );
        let _ = std::fs::remove_dir_all(self.dir.join("dl"));
        Ok(())
    }

    /// Download `url` to `out` with the system's curl (resuming a `.part`), reporting progress; verify the
    /// size (exact when `sha` is given) and the SHA-256.
    #[allow(clippy::too_many_arguments)]
    fn fetch(&self, url: &str, out: &Path, size: u64, sha: Option<&str>, stage: &'static str, base: u64, total: u64) -> Result<()> {
        if out.is_file() && sha.is_some_and(|h| sha256_file(out).map(|x| x == h).unwrap_or(false)) {
            return Ok(());
        }
        let part = out.with_extension("part");
        let curl = system_tool("curl")?;
        let mut cmd = Command::new(&curl);
        cmd.args(["-L", "--fail", "--silent", "--show-error", "--retry", "3", "--retry-delay", "2", "--connect-timeout", "20"]);
        if part.is_file() {
            cmd.args(["-C", "-"]);
        }
        cmd.arg("-o").arg(&part).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        no_window(&mut cmd);
        let mut child = cmd.spawn().with_context(|| format!("cannot start {}", curl.display()))?;
        let t0 = Instant::now();
        loop {
            if self.cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                bail!("cancelled");
            }
            let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            self.set(State::Downloading { stage, got: base + got.min(size), total });
            match child.try_wait()? {
                Some(st) => {
                    if !st.success() {
                        let mut err = String::new();
                        if let Some(mut e) = child.stderr.take() {
                            let _ = e.read_to_string(&mut err);
                        }
                        bail!("curl failed ({st}) for {url}: {}", err.trim());
                    }
                    break;
                }
                None => std::thread::sleep(Duration::from_millis(250)),
            }
            if t0.elapsed() > Duration::from_secs(3600) {
                let _ = child.kill();
                bail!("download took over an hour");
            }
        }
        let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if sha.is_some() && len != size {
            let _ = std::fs::remove_file(&part);
            bail!("{url}: got {len} bytes, expected {size}");
        }
        if len < 1_000_000 {
            let _ = std::fs::remove_file(&part);
            bail!("{url}: only {len} bytes");
        }
        if let Some(h) = sha {
            let got = sha256_file(&part)?;
            if got != h {
                let _ = std::fs::remove_file(&part);
                bail!("checksum mismatch for {url}");
            }
        }
        std::fs::rename(&part, out)?;
        Ok(())
    }

    /// Start whisper-server if needed and wait until it listens. Returns its port.
    pub fn ensure_server(&self) -> Result<u16> {
        *self.last_use.lock() = Instant::now();
        {
            let mut g = self.server.lock();
            if let Some(s) = g.as_mut() {
                if s.child.try_wait().ok().flatten().is_none() {
                    return Ok(s.port);
                }
                *g = None; // it died: start again
            }
        }
        if !self.is_installed() {
            bail!("voice_missing");
        }
        self.set(State::Starting);
        let port = free_port()?;
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        let exe = engine_exe(&self.dir);
        let mut cmd = Command::new(&exe);
        cmd.arg("-m")
            .arg(self.model_path().0)
            .args(["-l", "auto", "--host", "127.0.0.1", "--port", &port.to_string(), "-t", &threads.to_string(), "-sns", "-nth", "0.6"])
            .current_dir(exe.parent().unwrap_or(&self.dir))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        no_window(&mut cmd);
        let child = crate::stt::spawn(cmd).with_context(|| format!("cannot start {}", exe.display()))?;
        #[cfg(windows)]
        let job = Job::assign(&child);
        let mut srv = Server {
            child,
            port,
            #[cfg(windows)]
            _job: job,
        };
        let t0 = Instant::now();
        loop {
            if std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_ok() {
                break;
            }
            if let Ok(Some(st)) = srv.child.try_wait() {
                self.set(State::Error { code: "server_exited".into(), message: format!("whisper-server exited ({st})") });
                bail!("whisper-server exited ({st})");
            }
            if t0.elapsed() > Duration::from_secs(45) {
                let _ = srv.child.kill();
                self.set(State::Error { code: "server_timeout".into(), message: "whisper-server did not start in 45 s".into() });
                bail!("whisper-server did not start");
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        log::info!("whisper-server ready on 127.0.0.1:{port} in {} ms", t0.elapsed().as_millis());
        *self.server.lock() = Some(srv);
        self.set(State::Ready { port });
        self.schedule_idle_stop();
        Ok(port)
    }

    fn schedule_idle_stop(&self) {
        let Some(me) = VOICE.get().cloned() else { return };
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(30));
            if me.server.lock().is_none() {
                return;
            }
            if me.last_use.lock().elapsed() > IDLE_STOP {
                log::info!("whisper-server idle for {} min: stopping", IDLE_STOP.as_secs() / 60);
                me.stop_server();
                me.set(State::Installed);
                return;
            }
        });
    }

    pub fn stop_server(&self) {
        if let Some(mut s) = self.server.lock().take() {
            let _ = s.child.kill();
            let _ = s.child.wait();
        }
    }

    /// Transcribe a WAV (16 kHz mono PCM16 from the page). `lang`: "auto" or two letters.
    pub async fn transcribe(self: &Arc<Self>, wav: Vec<u8>, lang: &str) -> Result<String> {
        let me = self.clone();
        let port = tokio::task::spawn_blocking(move || me.ensure_server()).await??;
        *self.last_use.lock() = Instant::now();
        let lang = if lang.len() == 2 && lang.chars().all(|c| c.is_ascii_lowercase()) { lang } else { "auto" };
        let mut parts = Vec::new();
        for piece in split_wav(&wav, CHUNK_MAX_S) {
            let (ctype, body) = multipart(&piece, lang);
            let resp = http_post(port, "/inference", &ctype, &body, Duration::from_secs(90)).await?;
            *self.last_use.lock() = Instant::now();
            let v: Value = serde_json::from_str(&resp).with_context(|| format!("whisper answered {:?}", resp.chars().take(120).collect::<String>()))?;
            if let Some(e) = v.get("error") {
                bail!("whisper: {e}");
            }
            let t = clean_text(v.get("text").and_then(Value::as_str).unwrap_or(""));
            if !t.is_empty() {
                parts.push(t);
            }
        }
        Ok(clean_text(&parts.join(" ")))
    }
}

/// `%SystemRoot%\System32\<name>.exe` on Windows (curl.exe / tar.exe ship with Windows 10 1803+).
fn system_tool(name: &str) -> Result<PathBuf> {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let p = root.join("System32").join(format!("{name}.exe"));
        if p.is_file() {
            return Ok(p);
        }
        bail!("{name}.exe not found in {} (Windows 10 1803 or newer is needed)", root.join("System32").display());
    }
    Ok(PathBuf::from(name))
}

/// Every system's `tar` reads its own archives (Windows' reads .zip, too).
fn unpack(archive: &Path, dir: &Path) -> Result<()> {
    let mut cmd = Command::new(system_tool("tar")?);
    cmd.arg("-xf").arg(archive).arg("-C").arg(dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    no_window(&mut cmd);
    let out = cmd.output().context("cannot run tar")?;
    if !out.status.success() {
        bail!("tar could not extract {}: {}", archive.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
}
#[cfg(not(windows))]
fn no_window(_cmd: &mut Command) {}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(l.local_addr()?.port())
}

/// multipart/form-data body for whisper-server's `/inference`.
pub fn multipart(wav: &[u8], lang: &str) -> (String, Vec<u8>) {
    let boundary = format!("----phase{:016x}", wav.len() as u64 ^ 0x5eed_cafe_f00d);
    let mut b = Vec::with_capacity(wav.len() + 1024);
    let field = |b: &mut Vec<u8>, name: &str, val: &str| {
        b.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes());
    };
    field(&mut b, "response_format", "json");
    field(&mut b, "temperature", "0.0");
    field(&mut b, "temperature_inc", "0.2");
    field(&mut b, "language", lang);
    field(&mut b, "no_timestamps", "true");
    b.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes(),
    );
    b.extend_from_slice(wav);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), b)
}

/// Minimal HTTP/1.1 POST to 127.0.0.1 (Connection: close); returns the body of a 2xx answer.
async fn http_post(port: u16, path: &str, ctype: &str, body: &[u8], timeout: Duration) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).await?;
        s.write_all(body).await?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await?;
        anyhow::Ok(buf)
    };
    let buf = tokio::time::timeout(timeout, fut).await.context("whisper did not answer in time")??;
    parse_http(&buf)
}

pub fn parse_http(buf: &[u8]) -> Result<String> {
    let text = String::from_utf8_lossy(buf);
    let (head, body) = text.split_once("\r\n\r\n").context("bad HTTP answer from whisper")?;
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let body = if head.to_ascii_lowercase().contains("transfer-encoding: chunked") { dechunk(body) } else { body.to_string() };
    if !(200..300).contains(&status) {
        bail!("whisper HTTP {status}: {}", body.chars().take(200).collect::<String>());
    }
    Ok(body)
}

fn dechunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((len, tail)) = rest.split_once("\r\n") {
        let n = usize::from_str_radix(len.trim(), 16).unwrap_or(0);
        if n == 0 || tail.len() < n {
            break;
        }
        out.push_str(&tail[..n]);
        rest = tail[n..].trim_start_matches("\r\n");
    }
    out
}

/// Whisper output → one clean line; non-speech markers ("[MÜZİK]", "(gülüşmeler)", "*music*",
/// "[BLANK_AUDIO]") become "".
/// The PCM16 samples and sample rate of a mono 16-bit WAV (None for anything else).
pub fn wav_mono16(wav: &[u8]) -> Option<(u32, Vec<i16>)> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut rate, mut fmt_ok) = (12usize, 0u32, false);
    while i + 8 <= wav.len() {
        let id = &wav[i..i + 4];
        let len = u32::from_le_bytes(wav[i + 4..i + 8].try_into().ok()?) as usize;
        let body = i + 8;
        if id == b"fmt " && body + 16 <= wav.len() {
            let tag = u16::from_le_bytes([wav[body], wav[body + 1]]);
            let ch = u16::from_le_bytes([wav[body + 2], wav[body + 3]]);
            rate = u32::from_le_bytes(wav[body + 4..body + 8].try_into().ok()?);
            let bits = u16::from_le_bytes([wav[body + 14], wav[body + 15]]);
            fmt_ok = tag == 1 && ch == 1 && bits == 16;
        } else if id == b"data" {
            if !fmt_ok || rate == 0 {
                return None;
            }
            let end = (body + len).min(wav.len());
            let pcm = wav[body..end].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            return Some((rate, pcm));
        }
        i = body + len + (len & 1);
    }
    None
}

pub fn wav_bytes(rate: u32, pcm: &[i16]) -> Vec<u8> {
    let n = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + n as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&n.to_le_bytes());
    for s in pcm {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// Cut a long recording into pieces of at most `max_s` seconds, each cut at the quietest 100 ms
/// in the last 40 % of the piece (between words, not inside one). Short or unknown WAVs: as is.
pub fn split_wav(wav: &[u8], max_s: f32) -> Vec<Vec<u8>> {
    let Some((rate, pcm)) = wav_mono16(wav) else { return vec![wav.to_vec()] };
    let max = (max_s * rate as f32) as usize;
    if pcm.len() <= max || max < rate as usize {
        return vec![wav.to_vec()];
    }
    let frame = (rate / 10) as usize; // 100 ms
    let mut out = Vec::new();
    let mut pos = 0;
    while pcm.len() - pos > max {
        let (lo, hi) = (pos + max * 6 / 10, pos + max - frame);
        let mut best = (u64::MAX, pos + max);
        let mut f = lo;
        while f + frame <= hi {
            let e: u64 = pcm[f..f + frame].iter().map(|s| s.unsigned_abs() as u64).sum();
            if e < best.0 {
                best = (e, f + frame / 2);
            }
            f += frame / 2;
        }
        out.push(wav_bytes(rate, &pcm[pos..best.1]));
        pos = best.1;
    }
    out.push(wav_bytes(rate, &pcm[pos..]));
    out
}

/// Sentences whisper "hears" in silence or noise (subtitle credits from its training data).
const HALLUCINATIONS: [&str; 16] = [
    "altyazı m.k.",
    "altyazı m.k",
    "altyazı",
    "izlediğiniz için teşekkür ederim",
    "izlediğiniz için teşekkürler",
    "bu videoyu izlediğiniz için teşekkürler",
    "abone olmayı unutmayın",
    "abone ol",
    "beğenmeyi ve abone olmayı unutmayın",
    "thank you for watching",
    "thanks for watching",
    "thank you",
    "you",
    "subtitles by the amara.org community",
    "altyazılar amara.org topluluğu tarafından",
    "sesli betimleme",
];

/// Case- and punctuation-insensitive form for comparing phrases (Turkish İ/ı folded to i).
fn norm_phrase(t: &str) -> String {
    t.trim()
        .trim_matches(|c: char| c.is_ascii_punctuation() || c == '…' || c.is_whitespace())
        .to_lowercase()
        .chars()
        .filter(|c| *c != '\u{307}')
        .map(|c| if c == 'ı' { 'i' } else { c })
        .collect()
}

/// Drop whole-utterance hallucinations and the "Altyazı M.K." credit glued to real speech.
pub fn drop_hallucinations(t: &str) -> String {
    let mut t = t.trim().to_string();
    for tail in ["Altyazı M.K.", "Altyazı M.K", "altyazı m.k."] {
        if let Some(head) = t.strip_suffix(tail) {
            t = head.trim().to_string();
        }
    }
    let n = norm_phrase(&t);
    if n.is_empty() || HALLUCINATIONS.iter().any(|h| norm_phrase(h) == n) {
        return String::new();
    }
    t
}

pub fn clean_text(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim().trim_matches(|c| c == '-' || c == '"').trim().to_string();
    let only_marker = |t: &str| {
        let t = t.trim();
        (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')')) || (t.starts_with('*') && t.ends_with('*'))
    };
    if t.is_empty() || only_marker(&t) {
        return String::new();
    }
    // drop markers inside the text too
    let mut out = String::new();
    let mut depth = 0;
    for c in t.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    drop_hallucinations(&out.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Which language to ask whisper for: the `voice.lang` setting, else the UI language (TR UI →
/// "tr", which is both faster and far more accurate than auto-detect on short Turkish clips).
pub fn pick_lang(setting: &str, ui_lang: &str) -> String {
    match setting {
        "auto" => "auto".into(),
        "" if ui_lang == "tr" => "tr".into(),
        s => phase_engine::langs::whisper(s),
    }
}

// ───────────────────────────── Job Object (Windows) ─────────────────────────────

/// A Job Object with KILL_ON_JOB_CLOSE: when phase exits (even if it crashes), Windows ends
/// whisper-server too.
#[cfg(windows)]
pub(crate) struct Job(isize);

#[cfg(windows)]
impl Job {
    pub(crate) fn assign(child: &Child) -> Job {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return Job(0);
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            AssignProcessToJobObject(job, child.as_raw_handle() as _);
            Job(job as isize)
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0 as _) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleaning_and_language() {
        assert_eq!(clean_text(" [GÜZİK ÇALIYOR]\n"), "");
        assert_eq!(clean_text("(gülüşmeler)"), "");
        assert_eq!(clean_text("[BLANK_AUDIO]"), "");
        assert_eq!(clean_text("  Not Defteri'ni  aç [müzik] ve yaz.  "), "Not Defteri'ni aç ve yaz.");
        assert_eq!(clean_text("- Merhaba"), "Merhaba");
        assert_eq!(pick_lang("", "tr"), "tr");
        assert_eq!(pick_lang("", "en"), "auto");
        assert_eq!(pick_lang("en", "tr"), "en");
        assert_eq!(pick_lang("auto", "tr"), "auto");
    }

    #[test]
    fn hallucinations_are_dropped() {
        assert_eq!(clean_text("Altyazı M.K."), "");
        assert_eq!(clean_text(" İzlediğiniz için teşekkür ederim. "), "");
        assert_eq!(clean_text("Thank you."), "");
        assert_eq!(clean_text("Discord'u açar mısın? Altyazı M.K."), "Discord'u açar mısın?");
        assert_eq!(clean_text("Teşekkür ederim, Chrome'u aç"), "Teşekkür ederim, Chrome'u aç");
        assert_eq!(clean_text("YouTube'da abone ol butonuna bas"), "YouTube'da abone ol butonuna bas");
    }

    #[test]
    fn long_recordings_are_split_between_words() {
        let rate = 16000u32;
        // 30 s: "speech" everywhere except quiet gaps at 9.5 s and 21 s
        let mut pcm: Vec<i16> = (0..rate as usize * 30).map(|i| if i % 50 < 25 { 9000 } else { -9000 }).collect();
        for gap in [9.5f32, 21.0] {
            let at = (gap * rate as f32) as usize;
            for s in &mut pcm[at - 2400..at + 2400] {
                *s = 3;
            }
        }
        let wav = wav_bytes(rate, &pcm);
        assert_eq!(wav_mono16(&wav).unwrap().1.len(), pcm.len());
        let parts = split_wav(&wav, 14.0);
        assert_eq!(parts.len(), 3);
        let lens: Vec<f32> = parts.iter().map(|p| wav_mono16(p).unwrap().1.len() as f32 / rate as f32).collect();
        assert!((lens[0] - 9.5).abs() < 0.15, "{lens:?}");
        assert!((lens[0] + lens[1] - 21.0).abs() < 0.15, "{lens:?}");
        assert!((lens.iter().sum::<f32>() - 30.0).abs() < 0.01);
        assert!(lens.iter().all(|l| *l <= 14.0));
        // short recordings and foreign formats pass through untouched
        let short = wav_bytes(rate, &pcm[..rate as usize * 5]);
        assert_eq!(split_wav(&short, CHUNK_MAX_S), vec![short.clone()]);
        assert_eq!(split_wav(b"not a wav", CHUNK_MAX_S), vec![b"not a wav".to_vec()]);
    }

    #[test]
    fn multipart_and_http() {
        let (ct, body) = multipart(b"RIFFxxxx", "tr");
        let b = ct.split("boundary=").nth(1).unwrap();
        let s = String::from_utf8_lossy(&body);
        assert!(s.starts_with(&format!("--{b}\r\n")) && s.ends_with(&format!("--{b}--\r\n")));
        assert!(s.contains("name=\"language\"\r\n\r\ntr\r\n"));
        assert!(s.contains("filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFxxxx\r\n"));
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"text\":\"a\"}").unwrap(), "{\"text\":\"a\"}");
        assert_eq!(parse_http(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"t\":\r\n4\r\n\"x\"}\r\n0\r\n\r\n").unwrap(), "{\"t\":\"x\"}");
        assert!(parse_http(b"HTTP/1.1 500 Internal\r\n\r\nboom").unwrap_err().to_string().contains("500"));
    }

    #[test]
    fn state_json_and_install_detection() {
        let d = std::env::temp_dir().join(format!("phase-voice-{}", std::process::id()));
        let v = Voice::new(d.clone());
        assert_eq!(v.state(), State::Missing);
        assert!(!v.is_installed());
        let j = State::Downloading { stage: "model", got: 50, total: 200 }.to_json();
        assert_eq!((j["state"].as_str(), j["pct"].as_f64()), (Some("downloading"), Some(25.0)));
        assert_eq!(State::Missing.to_json()["size_mb"], ((MODEL_SIZE + ENGINE_SIZE) as f64 / 1e6).round());
        let _ = std::fs::remove_dir_all(d);
        let f = std::env::temp_dir().join(format!("phase-sha-{}", std::process::id()));
        std::fs::write(&f, b"abc").unwrap();
        assert_eq!(sha256_file(&f).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(f);
    }
}
