//! Warm Antigravity CLI sessions (v1.0, reworked in 1.1).
//!
//! `agy --input-format stream-json` keeps one conversation process alive between messages.
//!
//! * **The spare** — a process started ahead of time and *primed* right away (the system prompt
//!   in a short "reply ok" turn). Starting agy is not just the process: it signs in and asks
//!   Google for the model list (`loadCodeAssist`), which on one PC sometimes hung for
//!   ~30 s (IPv6 timeouts). Priming at once moves that wait
//!   out of the user's way; 1.0 primed only when the user showed up and then made the task wait
//!   for it (up to 12 s) or killed it after 30 s and started over cold.
//! * **The hot session** — the process of the last finished task. Its turn is closed after
//!   `done` in the background and it takes the next task: no start-up at all, the prompt prefix
//!   already cached, and the model remembers what it just did ("bu mesajı sil" after the fact).
//!   Retired after 6 tasks or 8 idle minutes (history grows, the cache goes cold).
//! * An interruption kills the busy process (agy cannot stop a turn); the spare takes the new
//!   instruction with a [Context] note about the interrupted one.
//!
//! * v1.6 **no closing turn**: the `act` that ended a task is not answered at once; its answer is
//!   the next task ("the task is finished — the next one: …"). 1.5 let the model say "ok" first
//!   (1.6–2.5 s in which the hot session was not free), and a task that comes as a tool result
//!   starts ~0.5 s sooner than one in a new message. After 25 s without a task the turn is closed
//!   as before.
//!
//! Anything odd (old agy without stream-json input, no sign-in, a crash before the first step)
//! falls back to the one-shot path in cli.rs, which reports the error properly.

use super::cli::{self, kill_tree, CliHandle, CliKind, EmitFn, ParseState, RunCtx, RunResult, RUN_PROMPT};
use crate::Engine;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A primed spare is replaced after this long (sign-in state stays fresh).
const SPARE_MAX_AGE: Duration = Duration::from_secs(40 * 60);
/// The hot session is retired after this long idle (its cache is cold, a fresh spare is as good).
const HOT_IDLE: Duration = Duration::from_secs(8 * 60);
/// … or after this many tasks (the conversation keeps growing).
const HOT_TASKS: u32 = 6;
/// Priming may wait out agy's slow start-up (its own network timeout is ~30 s).
const PRIME_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a task waits for a spare that is still starting / priming.
const TAKE_WAIT: Duration = Duration::from_secs(100);
/// The closing turn after `done` ("ok").
/// phase 1: longer than any single call of a tool or thought takes
const SILENT_MAX: Duration = Duration::from_secs(7 * 60);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(12);
/// v1.6: how long `done` waits for the next task before it is answered (agy took tool calls of
/// 27 s without a word on one PC; its limit is not documented).
const HOLD: Duration = Duration::from_secs(25);

fn hold_time() -> Duration {
    // (the tests do not wait that long)
    std::env::var("PHASE_HOLD_MS").ok().and_then(|v| v.parse().ok()).map(Duration::from_millis).unwrap_or(HOLD)
}
/// Models that answered "ok" to a task handed over that way: after two of those it is not done
/// any more (until phase starts again).
static HOLD_FAILS: AtomicU32 = AtomicU32::new(0);

/// The `act` call that ended a task.
#[derive(Default)]
enum Held {
    #[default]
    No,
    /// it waits for the next task
    Waiting(tokio::sync::oneshot::Sender<String>),
    /// it was answered: the closing turn runs
    Closing,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

/// One `agy` conversation process waiting on stdin.
pub struct Session {
    pub id: u64,
    pub model: String,
    pid: u32,
    stdin: tokio::sync::Mutex<Option<tokio::process::ChildStdin>>,
    rx: tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>,
    alive: Arc<AtomicBool>,
    born: Instant,
    /// the system prompt is in the conversation (priming turn or a task)
    primed: AtomicBool,
    priming: AtomicBool,
    primed_ok: AtomicBool,
    /// a turn (task or closing turn) is running
    busy: AtomicBool,
    /// tasks done in this conversation
    turns: AtomicU32,
    last_used: Mutex<Instant>,
    wd: PathBuf,
    tail: Arc<Mutex<Vec<String>>>,
    logged: Arc<AtomicUsize>,
    t_turn: Arc<Mutex<Instant>>,
    sys: String,
    /// Antigravity's id of this conversation (its records on disk carry it)
    conv: Arc<Mutex<Option<String>>>,
    held: Mutex<Held>,
}

/// Told the conversation id as soon as agy names it.
pub type ConvHook = Arc<dyn Fn(&str) + Send + Sync>;

impl Drop for Session {
    fn drop(&mut self) {
        let (pid, alive, wd) = (self.pid, self.alive.load(Ordering::SeqCst), self.wd.clone());
        std::thread::spawn(move || {
            if alive {
                kill_tree(pid);
            }
            std::thread::sleep(Duration::from_millis(400));
            let _ = std::fs::remove_dir_all(&wd);
        });
    }
}

pub enum TurnEnd {
    Result,
    Exit(Option<i32>),
    Timeout,
    /// `done` came in (the turn goes on in the background)
    Finished,
}

/// What happens to the session after a task.
pub enum After {
    /// its turn is closing after `done`: drain it, then it is the hot session
    Drain,
    /// the turn ended normally: hot session right away
    Idle,
    /// stopped, failed, timed out: kill it
    Kill,
}

impl Session {
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    /// Start `agy` in stream-json input mode with phase's workspace files.
    pub async fn spawn(exe_path: &Path, model: &str, hints: &str, on_conv: ConvHook) -> anyhow::Result<Arc<Session>> {
        let exe = CliKind::Agy.exe().ok_or_else(|| anyhow::anyhow!("agy not found"))?;
        let launcher = cli::resolve_launcher(&exe);
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let wd = std::env::temp_dir().join(format!("phase-agy-warm-{}", crate::util::short_id()));
        std::fs::create_dir_all(&wd)?;
        let sys = cli::system_prompt(hints);
        let sf = cli::write_agy_files(&exe_path.to_string_lossy(), &sys, &wd, Some(id))?;
        let mut argv = launcher.clone();
        let s = |v: &str| v.to_string();
        argv.extend([
            s("--input-format"), s("stream-json"), s("--output-format"), s("stream-json"),
            s("--settings"), sf.to_string_lossy().to_string(), s("--disable-slash-commands"),
        ]);
        let effort_in_name = ["-low", "-medium", "-high", "-xhigh"].iter().any(|e| model.ends_with(e));
        if !effort_in_name {
            argv.extend([s("--effort"), s("low")]);
        }
        if !model.is_empty() {
            argv.extend([s("--model"), model.to_string()]);
        }
        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(&wd)
            .kill_on_drop(true)
            .env("NO_COLOR", "1")
            // `phase.exe mcp`, which agy starts, tells phase whose calls it brings (v1.6)
            .env("PHASE_SESSION", id.to_string())
            .env_remove("GEMINI_API_KEY")
            .env_remove("GOOGLE_API_KEY");
        if let Some(p) = crate::os::child_path_here(&argv[0]) {
            cmd.env("PATH", p);
        }
        // below normal while it starts and primes: 1.5 s of start-up must not make the pointer or
        // the bar stutter (v1.6; a task puts it back to normal)
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | BELOW_NORMAL_PRIORITY_CLASS);
        #[cfg(unix)]
        cmd.process_group(0);
        log::info!("antigravity-cli warm#{id}: starting {} (model {:?})", argv[0], if model.is_empty() { "(default)" } else { model });
        let mut child = cmd.spawn()?;
        let pid = child.id().unwrap_or(0);
        let stdin = child.stdin.take();
        let alive = Arc::new(AtomicBool::new(true));
        let tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logged = Arc::new(AtomicUsize::new(0));
        let born = Instant::now();
        let t_turn = Arc::new(Mutex::new(born));
        let (tx, rx) = mpsc::unbounded_channel::<Value>();
        if let Some(se) = child.stderr.take() {
            let tail = tail.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(se).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let l = l.trim_end().to_string();
                    if !l.is_empty() {
                        log::info!("antigravity-cli warm#{id} stderr: {}", l.chars().take(400).collect::<String>());
                        let mut t = tail.lock();
                        t.push(l);
                        if t.len() > 40 {
                            t.remove(0);
                        }
                    }
                }
            });
        }
        let so = child.stdout.take();
        let conv: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        {
            let (alive, logged, t_turn, conv) = (alive.clone(), logged.clone(), t_turn.clone(), conv.clone());
            tokio::spawn(async move {
                if let Some(so) = so {
                    let mut lines = BufReader::with_capacity(1 << 16, so).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        let l = l.trim();
                        if l.is_empty() {
                            continue;
                        }
                        if logged.fetch_add(1, Ordering::SeqCst) < 80 {
                            log::info!("antigravity-cli warm#{id} event +{} ms: {}", t_turn.lock().elapsed().as_millis(), l.chars().take(240).collect::<String>());
                        }
                        if let Ok(v @ Value::Object(_)) = serde_json::from_str::<Value>(l) {
                            if v["event"] == "init" {
                                if let Some(id) = v["conversation_id"].as_str().or_else(|| v["init"]["conversation_id"].as_str()) {
                                    *conv.lock() = Some(id.to_string());
                                    on_conv(id);
                                }
                            }
                            let _ = tx.send(v);
                        }
                    }
                }
                let code = child.wait().await.ok().and_then(|s| s.code());
                alive.store(false, Ordering::SeqCst);
                log::info!("antigravity-cli warm#{id} exited: code {code:?} after {} s", born.elapsed().as_secs());
                let _ = tx.send(json!({"event": "__exit__", "code": code}));
            });
        }
        let sess = Arc::new(Session {
            id,
            model: model.to_string(),
            pid,
            stdin: tokio::sync::Mutex::new(stdin),
            rx: tokio::sync::Mutex::new(rx),
            alive,
            born,
            primed: AtomicBool::new(false),
            priming: AtomicBool::new(false),
            primed_ok: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            turns: AtomicU32::new(0),
            last_used: Mutex::new(born),
            wd,
            tail,
            logged,
            t_turn,
            sys,
            conv,
            held: Mutex::new(Held::No),
        });
        // an agy that does not know stream-json input (or is not signed in) exits right away
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if !sess.alive() {
            let t = sess.tail.lock().join("\n");
            // remembers a model name agy rejected (the next spare uses the default model)
            let _ = CliKind::Agy.retry_without_optional(&t);
            anyhow::bail!("agy exited at once: {}", t.chars().rev().take(400).collect::<String>().chars().rev().collect::<String>());
        }
        log::info!("antigravity-cli warm#{id}: ready (pid {pid}) in {} ms", born.elapsed().as_millis());
        Ok(sess)
    }

    /// `done` came: from now on the next task may be the answer to that call (v1.6). None when
    /// this model did not take tasks that way.
    pub fn hold(&self) -> Option<tokio::sync::oneshot::Receiver<String>> {
        if HOLD_FAILS.load(Ordering::SeqCst) >= 2 || !self.alive() || self.turns.load(Ordering::SeqCst) + 1 >= HOT_TASKS {
            return None;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        *self.held.lock() = Held::Waiting(tx);
        Some(rx)
    }

    /// The other end of [`hold`]: the next task, or None = answer the call, the turn closes.
    pub async fn next_task(self: &Arc<Self>, e: &Arc<Engine>, mut rx: tokio::sync::oneshot::Receiver<String>) -> Option<String> {
        if let Ok(r) = tokio::time::timeout(hold_time(), &mut rx).await {
            return r.ok();
        }
        {
            let mut h = self.held.lock();
            if let Held::Waiting(_) = *h {
                *h = Held::Closing;
            } else {
                // a task came in this very moment
                drop(h);
                return rx.try_recv().ok();
            }
        }
        // nobody owns the session right now: its closing turn is read here (a task that takes it
        // meanwhile does that itself)
        if !self.busy.swap(true, Ordering::SeqCst) {
            let (s, e2) = (self.clone(), e.clone());
            e.spawn(async move {
                e2.draining.fetch_add(1, Ordering::SeqCst);
                let ok = s.drain().await;
                e2.draining.fetch_sub(1, Ordering::SeqCst);
                *s.held.lock() = Held::No;
                if ok {
                    s.busy.store(false, Ordering::SeqCst);
                } else {
                    kill_tree(s.pid);
                }
            });
        }
        None
    }

    fn holds(&self) -> bool {
        matches!(*self.held.lock(), Held::Waiting(_))
    }

    /// Hand the next task to the waiting call. False: it does not wait any more.
    fn hand_over(&self, text: &str) -> bool {
        let mut h = self.held.lock();
        match std::mem::take(&mut *h) {
            Held::Waiting(tx) => {
                *self.t_turn.lock() = Instant::now();
                self.logged.store(0, Ordering::SeqCst);
                tx.send(text.to_string()).is_ok()
            }
            x => {
                *h = x;
                false
            }
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    async fn send(&self, text: &str) -> anyhow::Result<()> {
        let line = json!({"event": "user", "message": {"content": text}}).to_string() + "\n";
        let mut g = self.stdin.lock().await;
        let w = g.as_mut().ok_or_else(|| anyhow::anyhow!("stdin closed"))?;
        *self.t_turn.lock() = Instant::now();
        self.logged.store(0, Ordering::SeqCst);
        w.write_all(line.as_bytes()).await?;
        w.flush().await?;
        Ok(())
    }

    /// Events into `st` until the turn's `result` (or the process ends / time runs out / the
    /// handle says `done`).
    async fn read_turn(&self, st: &mut ParseState, timeout: Duration, handle: Option<&CliHandle>) -> TurnEnd {
        let mut rx = self.rx.lock().await;
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if let Some(h) = handle {
                if h.finished().is_some() && !h.stopping() {
                    return TurnEnd::Finished;
                }
            }
            let wake = async {
                match handle {
                    Some(h) => h.wake.notified().await,
                    None => std::future::pending::<()>().await,
                }
            };
            // (a process that says nothing at all for minutes hangs)
            let quiet = tokio::time::Instant::now() + SILENT_MAX;
            tokio::select! {
                r = tokio::time::timeout_at(deadline.min(quiet), rx.recv()) => match r {
                    Err(_) => return TurnEnd::Timeout,
                    Ok(None) => return TurnEnd::Exit(None),
                    Ok(Some(Value::Object(o))) => {
                        let ev = o.get("event").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if ev == "__exit__" {
                            return TurnEnd::Exit(o.get("code").and_then(|c| c.as_i64()).map(|c| c as i32));
                        }
                        CliKind::Agy.parse(&o, st);
                        if ev == "result" {
                            return TurnEnd::Result;
                        }
                    }
                    Ok(Some(_)) => {}
                },
                // `done` / stop: checked at the top of the loop (a stop kills the process, its
                // exit follows)
                _ = wake => {}
            }
        }
    }

    /// The priming turn: the system prompt, no task ("ok"). Right after the start, so agy's own
    /// start-up (sign-in, model list) is over before the user needs it.
    pub async fn prime(self: &Arc<Self>) {
        if self.primed.swap(true, Ordering::SeqCst) || !self.alive() {
            return;
        }
        self.priming.store(true, Ordering::SeqCst);
        let t0 = Instant::now();
        let text = format!(
            "{}\n\n---\nThe user's tasks come next, one per message. Do not call any tool now. Reply with the single word: ok",
            self.sys
        );
        let mut st = ParseState::new(Arc::new(|_: &str, _: Value| {}));
        let end = match self.send(&text).await {
            Ok(()) => self.read_turn(&mut st, PRIME_TIMEOUT, None).await,
            Err(_) => TurnEnd::Exit(None),
        };
        let ok = matches!(end, TurnEnd::Result) && !st.final_is_error;
        self.primed_ok.store(ok, Ordering::SeqCst);
        *self.last_used.lock() = Instant::now();
        if matches!(end, TurnEnd::Timeout) {
            // stuck for two minutes: of no use
            kill_tree(self.pid);
        }
        self.priming.store(false, Ordering::SeqCst);
        log::info!("antigravity-cli warm#{}: primed {} in {} ms", self.id, if ok { "ok" } else { "FAILED" }, t0.elapsed().as_millis());
    }

    /// The closing turn after `done` ("ok"); true = idle again.
    async fn drain(&self) -> bool {
        let mut st = ParseState::new(Arc::new(|_: &str, _: Value| {}));
        let t0 = Instant::now();
        let ok = matches!(self.read_turn(&mut st, DRAIN_TIMEOUT, None).await, TurnEnd::Result);
        log::info!("antigravity-cli warm#{}: closing turn {} in {} ms", self.id, if ok { "done" } else { "did not end" }, t0.elapsed().as_millis());
        ok
    }

    fn spare_stale(&self) -> bool {
        !self.alive() || self.born.elapsed() > SPARE_MAX_AGE
    }

    fn hot_usable(&self, model: &str) -> bool {
        self.alive()
            && !self.busy.load(Ordering::SeqCst)
            && self.model == model
            && self.turns.load(Ordering::SeqCst) < HOT_TASKS
            && self.last_used.lock().elapsed() < HOT_IDLE
    }
}

/// The spare, the hot session and their bookkeeping (in the engine).
#[derive(Default)]
pub struct Pool {
    spare: Option<Arc<Session>>,
    hot: Option<Arc<Session>>,
    starting: bool,
    fails: u32,
    /// warm sessions do not work right now (old agy, no network, …): the one-shot path only,
    /// until it is tried again (v1.8: a bad moment used to cost the whole day)
    disabled: Option<(String, Instant)>,
    /// how often that has happened
    given_up: u32,
}

/// How long the one-shot path is used before warm sessions are tried again.
fn pause_of(given_up: u32) -> Duration {
    Duration::from_secs(match given_up {
        0 | 1 => 3 * 60,
        2 => 15 * 60,
        _ => 60 * 60,
    })
}

/// v1.8: phase started with Windows; the network may take a while. Google's name resolves → there.
pub(crate) async fn network(e: &Engine) {
    if !e.await_net.load(Ordering::SeqCst) {
        return;
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(180) {
        let look = tokio::net::lookup_host(("daily-cloudcode-pa.googleapis.com", 443));
        if let Ok(Ok(mut a)) = tokio::time::timeout(Duration::from_secs(6), look).await {
            if a.next().is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    log::info!("startup: the network was there after {} ms", t0.elapsed().as_millis());
    e.await_net.store(false, Ordering::SeqCst);
}

impl Pool {
    /// Kill both (shutdown).
    pub fn clear(&mut self) {
        self.spare = None;
        self.hot = None;
    }

    /// Conversations that are open right now (never cleaned up).
    pub fn open_conversations(&self) -> Vec<String> {
        [&self.spare, &self.hot].into_iter().flatten().filter_map(|s| s.conv.lock().clone()).collect()
    }

    pub fn status(&self) -> Value {
        let one = |s: &Arc<Session>| {
            json!({"id": s.id, "model": s.model, "open": s.holds(), "primed": s.primed_ok.load(Ordering::SeqCst), "priming": s.priming.load(Ordering::SeqCst),
                   "tasks": s.turns.load(Ordering::SeqCst), "age_s": s.born.elapsed().as_secs()})
        };
        json!({
            "spare": self.spare.as_ref().map(one),
            "hot": self.hot.as_ref().map(one),
            "starting": self.starting,
            "disabled": self.disabled.as_ref().map(|d| &d.0),
        })
    }
}

/// The model the sessions should run (the settings' choice, else Hydrogen).
fn wanted_model(e: &Engine) -> String {
    let chosen = e.prefs.lock().models.get("antigravity-cli").cloned().unwrap_or_default();
    if cli::agy_model_bad() && chosen != "default" {
        return String::new();
    }
    let launcher = CliKind::Agy.exe().map(|x| cli::resolve_launcher(&x)).unwrap_or_default();
    cli::resolve_model(CliKind::Agy, &chosen, &launcher)
}

/// Warm sessions apply: the setting is on, Antigravity is the agent and installed.
fn enabled(e: &Engine) -> bool {
    if !e.prefs.lock().warm {
        return false;
    }
    {
        let mut p = e.warm.lock();
        match &p.disabled {
            Some((_, until)) if Instant::now() < *until => return false,
            Some(_) => {
                log::info!("antigravity-cli: trying warm sessions again");
                p.disabled = None;
                p.fails = 0;
            }
            None => {}
        }
    }
    let conns = e.connectors_cached();
    let cid = e.current_connector(&conns);
    cid == "antigravity-cli" && conns.iter().any(|c| c.id == cid && c.available)
}

/// Make sure a primed spare exists (or is starting) — in `delay` from now.
pub fn ensure_spare(e: &Arc<Engine>, delay: Duration) {
    if !enabled(e) {
        return;
    }
    let model = wanted_model(e);
    {
        let mut p = e.warm.lock();
        if p.starting {
            return;
        }
        if let Some(s) = &p.spare {
            if !s.spare_stale() && s.model == model {
                return;
            }
            log::info!("antigravity-cli warm#{}: replaced (stale or another model)", s.id);
            p.spare = None;
        }
        p.starting = true;
    }
    let e2 = e.clone();
    e.spawn(async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        network(&e2).await;
        // v1.6: not while the pointer is on its way (its start-up takes 1.5 s of a core)
        let tw = Instant::now();
        while e2.control.active() && tw.elapsed() < Duration::from_secs(6) {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        // never alongside an agy helper (models / usage)
        let tw = Instant::now();
        while super::agents::helper_running() && tw.elapsed() < Duration::from_secs(90) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let hints = super::apps_hint(&e2);
        let e3 = Arc::downgrade(&e2);
        let hook: ConvHook = Arc::new(move |id: &str| {
            if let Some(e) = e3.upgrade() {
                e.note_conversation(id);
            }
        });
        let r = Session::spawn(&e2.exe_path, &model, &hints, hook).await;
        let s = {
            let mut p = e2.warm.lock();
            p.starting = false;
            match r {
                Ok(s) => {
                    p.fails = 0;
                    p.given_up = 0;
                    p.spare = Some(s.clone());
                    s
                }
                Err(err) => {
                    p.fails += 1;
                    log::info!("antigravity-cli warm session failed ({}): {err:#}", p.fails);
                    if p.fails >= 2 {
                        p.given_up += 1;
                        let pause = pause_of(p.given_up);
                        p.disabled = Some((format!("{err:#}"), Instant::now() + pause));
                        log::info!("antigravity-cli: warm sessions off for {} min (one-shot runs until then)", pause.as_secs() / 60);
                    }
                    return;
                }
            }
        };
        // prime now: agy's start-up waits happen here, not when the user is waiting
        s.prime().await;
    });
}

/// The user is about to give a task (bar shown, talking, typing): a spare should be there.
pub fn intent(e: &Arc<Engine>) {
    ensure_spare(e, Duration::ZERO);
}

/// Every 30 s: retire an idle hot session, replace a stale or missing spare.
pub fn maintain(e: &Arc<Engine>) {
    if !enabled(e) {
        e.warm.lock().clear();
        return;
    }
    let model = wanted_model(e);
    {
        let mut p = e.warm.lock();
        if p.hot.as_ref().is_some_and(|h| !h.busy.load(Ordering::SeqCst) && !h.hot_usable(&model)) {
            log::info!("antigravity-cli warm: the hot session retires");
            p.hot = None;
        }
    }
    ensure_spare(e, Duration::ZERO);
}

/// Drop everything (connector / model / setting changed); a new spare follows.
pub fn reset(e: &Arc<Engine>) {
    e.warm.lock().clear();
    ensure_spare(e, Duration::from_millis(300));
}

/// Kept for the agy helpers: the spare is no longer killed for them (a primed spare costs a model
/// call); new spares just wait until a helper is done (`ensure_spare`).
pub fn suspend(_e: &Arc<Engine>) {}

/// The session for a task: the hot one if usable, else the spare (waiting for it to finish
/// starting / priming — never sending a task into a running turn). `Some((session, hot))`.
pub async fn take(e: &Arc<Engine>, handle: &CliHandle) -> Option<(Arc<Session>, bool)> {
    if !enabled(e) {
        return None;
    }
    let model = wanted_model(e);
    let t0 = Instant::now();
    let mut told = false;
    loop {
        {
            let mut p = e.warm.lock();
            if let Some(h) = p.hot.take() {
                if h.hot_usable(&model) {
                    h.busy.store(true, Ordering::SeqCst);
                    return Some((h, true));
                }
                if h.alive() && h.busy.load(Ordering::SeqCst) && h.model == model {
                    p.hot = Some(h); // still closing its last turn: maybe in a moment
                }
            }
            let ready = p.spare.as_ref().is_some_and(|s| s.alive() && s.model == model && !s.priming.load(Ordering::SeqCst));
            if ready {
                let s = p.spare.take().unwrap();
                s.busy.store(true, Ordering::SeqCst);
                return Some((s, false));
            }
            let waiting = p.starting || p.spare.as_ref().is_some_and(|s| s.alive() && s.model == model) || p.hot.is_some();
            if !waiting || p.disabled.is_some() || t0.elapsed() >= TAKE_WAIT || handle.stopping() {
                return None;
            }
        }
        if !told && t0.elapsed() > Duration::from_millis(2500) {
            told = true;
            e.emit("info", json!({"text": e.m("Antigravity is still getting ready (slow connection to Google)…",
                                                 "Antigravity hazırlanıyor (Google bağlantısı yavaş)…"), "level": "warning"}));
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// v1.6: a session that can take a task this very moment, or None (nobody waits for one).
pub fn take_now(e: &Arc<Engine>) -> Option<(Arc<Session>, bool)> {
    if !enabled(e) {
        return None;
    }
    let model = wanted_model(e);
    let mut p = e.warm.lock();
    if p.hot.as_ref().is_some_and(|h| h.hot_usable(&model)) {
        let h = p.hot.take()?;
        h.busy.store(true, Ordering::SeqCst);
        return Some((h, true));
    }
    if p.spare.as_ref().is_some_and(|s| s.alive() && s.model == model && !s.priming.load(Ordering::SeqCst) && s.primed_ok.load(Ordering::SeqCst)) {
        let s = p.spare.take()?;
        s.busy.store(true, Ordering::SeqCst);
        return Some((s, false));
    }
    None
}

/// Is there a session besides the one at work?
pub fn another_ready(e: &Engine) -> bool {
    let model = wanted_model(e);
    let p = e.warm.lock();
    p.spare.as_ref().is_some_and(|s| s.alive() && s.model == model && s.primed_ok.load(Ordering::SeqCst)) || p.hot.as_ref().is_some_and(|h| h.hot_usable(&model))
}

/// Run one task in a warm session. `None` = the session failed before doing anything (the caller
/// runs the task the one-shot way).
/// phase 1: `go_on` says whether a turn that ended without `done` really is the end (None), or
/// what the agent is told then.
pub async fn run_task(
    s: &Arc<Session>,
    hot: bool,
    ctx: &RunCtx,
    handle: &Arc<CliHandle>,
    emit: EmitFn,
    go_on: &(dyn Fn(usize) -> Option<String> + Send + Sync),
) -> (Option<RunResult>, After) {
    handle.keep_process(true);
    handle.set_pid(Some(s.pid));
    *handle.session.lock() = Some(s.clone());
    if handle.stopping() {
        handle.set_pid(None);
        let r = RunResult {
            status: "stopped".into(),
            code: "stopped_by_user".into(),
            summary: crate::safety::msg(&ctx.lang, "stopped", "durduruldu"),
            ..Default::default()
        };
        return (Some(r), After::Idle);
    }
    let primed = s.primed_ok.load(Ordering::SeqCst);
    s.primed.store(true, Ordering::SeqCst);
    let text = if hot {
        format!("New task from the user (the earlier tasks in this conversation are finished — do only this one):\n{}\n\n{RUN_PROMPT}", ctx.task)
    } else if primed {
        format!("Task from the user:\n{}\n\n{RUN_PROMPT}", ctx.task)
    } else {
        format!("{}\n\n---\nTask from the user:\n{}\n\n{RUN_PROMPT}", s.sys, ctx.task)
    };
    let mut st = ParseState::new(emit);
    st.emit("connector_status", json!({"id": "antigravity-cli", "state": "running",
        "detail": format!("{} #{} · pid {}", if hot { "hot" } else { "warm" }, s.id, s.pid)}));
    // v1.2 live view: which ready session took the task
    st.emit("live", json!({"k": "session", "hot": hot, "n": s.turns.load(Ordering::SeqCst) + 1, "id": s.id}));
    log::info!(
        "antigravity-cli warm#{}: task ({} chars, {}, primed {primed}, task #{} of this session, {} s old)",
        s.id,
        text.chars().count(),
        if s.holds() { "open call" } else if hot { "hot" } else { "spare" },
        s.turns.load(Ordering::SeqCst) + 1,
        s.born.elapsed().as_secs()
    );
    let t0 = Instant::now();
    // v1.6: the call that ended the last task is still open: the answer to it is this task
    let handed = s.holds() && s.hand_over(&format!("\n\nThe user's NEXT TASK (the one before is finished — carry out this one now, with `act`, up to its own `done`):\n{}\n\n{RUN_PROMPT}", ctx.task));
    if !handed {
        if matches!(*s.held.lock(), Held::Closing) {
            // it closes its turn right now
            let _ = s.drain().await;
            *s.held.lock() = Held::No;
        }
        if let Err(err) = s.send(&text).await {
            log::info!("antigravity-cli warm#{}: could not send the task: {err:#}", s.id);
            handle.set_pid(None);
            return (None, After::Kill);
        }
    }
    let mut end = s.read_turn(&mut st, ctx.timeout, Some(handle)).await;
    if handed && matches!(end, TurnEnd::Result) && st.steps == 0 && handle.finished().is_none() && !handle.stopping() {
        // it said "ok" to a task in a tool result: once more, as a message
        let n = HOLD_FAILS.fetch_add(1, Ordering::SeqCst) + 1;
        log::info!("antigravity-cli warm#{}: did not take the task from the open call ({n}×); sending it as a message", s.id);
        st.final_result = None;
        if s.send(&text).await.is_ok() {
            end = s.read_turn(&mut st, ctx.timeout, Some(handle)).await;
        }
    }
    // phase 1: it stopped talking in the middle of the task: it goes on in the same conversation
    let mut nudged = 0;
    while matches!(end, TurnEnd::Result) && !st.final_is_error && handle.finished().is_none() && !handle.stopping() {
        let Some(word) = go_on(nudged) else { break };
        nudged += 1;
        log::info!("antigravity-cli warm#{}: the turn ended without `done` ({nudged}×), the agent is sent on", s.id);
        st.final_result = None;
        if s.send(&word).await.is_err() {
            end = TurnEnd::Exit(None);
            break;
        }
        end = s.read_turn(&mut st, ctx.timeout, Some(handle)).await;
    }
    let dur = t0.elapsed().as_millis() as u64;
    st.text_final(None);
    let lang = ctx.lang.as_str();
    *s.last_used.lock() = Instant::now();
    if let TurnEnd::Finished = end {
        handle.set_pid(None);
        let done = handle.finished().unwrap_or_default();
        let summary = if done.trim().is_empty() { crate::safety::msg(lang, "Done.", "Tamam.") } else { done };
        log::info!("antigravity-cli warm#{} finished early (done action): steps={} {dur}ms", s.id, st.steps);
        let r = RunResult { status: "done".into(), code: "done".into(), ok: true, summary, steps: st.steps.max(1), cost: st.cost, duration_ms: dur };
        return (Some(r), After::Drain);
    }
    handle.set_pid(None);
    let tail = s.tail.lock().clone();
    let (code, timed_out, after) = match end {
        TurnEnd::Result => (Some(0), false, After::Idle),
        TurnEnd::Exit(c) => {
            if !handle.stopping() && st.steps == 0 && t0.elapsed() < Duration::from_secs(20) && st.final_result.is_none() {
                // died before doing anything: the one-shot run reports the real reason
                log::info!("antigravity-cli warm#{}: exited ({c:?}) before the first step; running the task the one-shot way", s.id);
                return (None, After::Kill);
            }
            (Some(c.filter(|c| *c != 0).unwrap_or(1)), false, After::Kill)
        }
        TurnEnd::Timeout => {
            // (the process only, not the task: `carry_on` may go on with a fresh one)
            kill_tree(s.pid);
            (None, true, After::Kill)
        }
        TurnEnd::Finished => (Some(0), false, After::Drain),
    };
    let r = cli::finalize(CliKind::Agy, lang, ctx.timeout, &mut st, code, timed_out, &tail, handle, dur);
    log::info!("antigravity-cli warm#{} finished: status={} steps={} {dur}ms", s.id, r.status, r.steps);
    let after = if handle.stopping() || !r.ok { After::Kill } else { after };
    (Some(r), after)
}

/// After a task: keep the session as the hot one (closing its turn first after `done`), or kill it.
pub fn after_task(e: &Arc<Engine>, s: Arc<Session>, after: After) {
    match after {
        After::Kill => {
            log::info!("antigravity-cli warm#{}: done with it", s.id);
            drop(s);
        }
        After::Drain if s.holds() => {
            // v1.6: nothing to close, it is free for the next task right away
            s.turns.fetch_add(1, Ordering::SeqCst);
            *s.last_used.lock() = Instant::now();
            s.busy.store(false, Ordering::SeqCst);
            if s.model != wanted_model(e) || !enabled(e) {
                return;
            }
            let old = e.warm.lock().hot.replace(s);
            drop(old);
        }
        After::Idle | After::Drain => {
            let e2 = e.clone();
            e.spawn(async move {
                if matches!(after, After::Drain) {
                    e2.draining.fetch_add(1, Ordering::SeqCst);
                    let ok = s.drain().await;
                    e2.draining.fetch_sub(1, Ordering::SeqCst);
                    if !ok {
                        return; // still talking / acting: dropped (killed)
                    }
                }
                s.turns.fetch_add(1, Ordering::SeqCst);
                *s.last_used.lock() = Instant::now();
                s.busy.store(false, Ordering::SeqCst);
                let model = wanted_model(&e2);
                if !s.hot_usable(&model) || !enabled(&e2) {
                    return;
                }
                let old = e2.warm.lock().hot.replace(s);
                drop(old);
            });
        }
    }
}
