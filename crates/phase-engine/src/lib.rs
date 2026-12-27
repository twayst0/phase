//! phase engine (native port of the v0.3 Python engine).
//!
//! One `Engine` per process. The app's WebSocket UI, every MCP session (stdio or the app's TCP
//! pipe) and the CLI connectors (Claude Code / Gemini CLI / Codex) share it: one cursor, one safety
//! layer, one event stream — every action shows up live in the UI.

pub mod actions;
pub mod brain;
pub mod clients;
pub mod connectors;
pub mod control;
pub mod elements;
mod exec;
pub mod fake;
pub mod frames;
pub mod mcp;
mod observe;
pub mod os;
pub mod prefs;
pub mod instant;
pub mod quick;
mod timers;
mod quickrun;
mod notes;
pub mod safety;
mod ui;
mod undo;
pub mod util;
mod worker;
mod recent;
mod brief;
mod aim;
mod track;
mod parts;
mod seek;
mod english;
mod routes;
mod goal;
mod repeat;
pub mod skills;
mod spoken;
mod clock;
pub mod langs;
mod tube;
mod lead;
mod shots;
mod screens;
pub mod drag;
pub mod icons;
pub mod cleanup;

pub use exec::results_text;
pub use observe::Observation;

use crate::actions::Action;
use crate::connectors::{CliHandle, ConnInfo};
use crate::control::Control;
use crate::elements::El;
use crate::prefs::Prefs;
use crate::safety::Safety;
use crate::worker::Worker;
use parking_lot::Mutex;
use phase_types::{Backend, Fx, HumanSignal, InputWatch, Overlay, Rect};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What people read: "phase 1" (1.0.0), "phase 1.1" (1.1.0).
pub fn title() -> String {
    let mut v = VERSION;
    while let Some(s) = v.strip_suffix(".0") {
        v = s;
    }
    format!("phase {v}")
}

pub struct EngineOptions {
    pub backend: Arc<dyn Backend>,
    pub overlay: Arc<dyn Overlay>,
    pub watch: Arc<dyn InputWatch>,
    /// absolute path of phase.exe (for connector/client MCP configs)
    pub exe_path: PathBuf,
    /// %APPDATA%\phase (tests: temp dir)
    pub data_dir: PathBuf,
    /// true in the app: confirmations go to the UI, thumbnails are emitted
    pub ui_attached: bool,
}

/// Tunables (the Python `cfg["speed"]` / `cfg["agent"]` defaults).
pub(crate) mod tune {
    pub const MAX_IMAGE_WIDTH: u32 = 1280;
    pub const JPEG_QUALITY: u8 = 70;
    pub const THUMB_WIDTH: usize = 360;
    pub const THUMB_QUALITY: u8 = 55;
    pub const MAX_ELEMENTS: usize = 120;
    pub const SOM: bool = true;
    pub const DIFF_MIN_BLOCKS: usize = 3;
    pub const BIG_CHANGE: f64 = 0.25;
    pub const PASTE_THRESHOLD: usize = 60;
    pub const CONFIRM_TIMEOUT_S: u64 = 60;
    pub const EXTERNAL_IDLE_S: u64 = 20;
    pub const DODGE_IDLE_S: u64 = 4;
    /// After a run ends the agent cursor fades out this long after (the last pulse stays visible).
    pub const CURSOR_LINGER_MS: u64 = 900;
    /// An outside MCP client that disconnects ends its session after this grace period.
    pub const PIPE_GONE_MS: u64 = 1200;
}

/// How the agent moves (setting `ui.motion`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// Move the REAL mouse along the agent's curve (SendInput intermediate points), like a hand.
    pub real_mouse: bool,
    /// Fitts' law `a + b·log2(1 + D/W)` in ms, clamped to [lo, hi]. hi = 0 → instant.
    pub a: f64,
    pub b: f64,
    pub lo: f64,
    pub hi: f64,
    /// Target lock shown (and waited for) before a click / drag / typing lands.
    pub lock_ms: u64,
    /// Real-mouse sample interval.
    pub step_ms: f64,
}

/// Presets: `human` (default) · `demo` (slower, for recordings) · `max` (instant).
pub fn pace(name: &str) -> Pace {
    match name {
        "max" => Pace { real_mouse: false, a: 0.0, b: 0.0, lo: 0.0, hi: 0.0, lock_ms: 0, step_ms: 8.0 },
        "demo" => Pace { real_mouse: true, a: 230.0, b: 48.0, lo: 240.0, hi: 560.0, lock_ms: 160, step_ms: 8.0 },
        _ => Pace { real_mouse: true, a: 118.0, b: 27.0, lo: 120.0, hi: 260.0, lock_ms: 60, step_ms: 7.0 },
    }
}

/// Glide duration for a move of `dist` px onto a target `width` px wide.
pub fn glide_ms(dist: f64, width: f64, name: &str) -> f64 {
    let p = pace(name);
    if dist < 2.0 {
        return 0.0;
    }
    phase_types::motion::fitts_ms(dist, width, p.a, p.b, p.lo, p.hi)
}

pub(crate) struct PendingConfirm {
    pub tx: oneshot::Sender<bool>,
    pub action: Action,
    pub el: Option<El>,
}

#[derive(Default)]
struct ExtSession {
    active: bool,
    steps: u32,
    t0: Option<Instant>,
    gen: u64,
}

#[derive(Default)]
struct DodgeState {
    home: Option<(i32, i32)>,
    moved_to: Option<(i32, i32)>,
    gen: u64,
}

/// The task of a client that calls the tools without one of phase's own tasks: call by call.
pub(crate) const MCP_TASK: &str = "(MCP client task)";

pub struct Engine {
    me: Weak<Engine>,
    rt: tokio::runtime::Handle,
    pub(crate) backend: Arc<dyn Backend>,
    /// … and the monitor it looks at
    pub(crate) eye: screens::Eye,
    pub(crate) overlay: Arc<dyn Overlay>,
    watch: Arc<dyn InputWatch>,
    pub(crate) exe_path: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) ui_attached: bool,
    tx: broadcast::Sender<Value>,
    pub(crate) control: Arc<Control>,
    pub(crate) safety: Mutex<Safety>,
    pub(crate) prefs: Mutex<Prefs>,
    pub(crate) screen: Worker,
    pub(crate) uia: Worker,
    pub(crate) last_obs: Mutex<Option<Arc<Observation>>>,
    pub(crate) obs_seq: AtomicU64,
    pub(crate) act_lock: tokio::sync::Mutex<()>,
    pub(crate) pending: Mutex<HashMap<String, PendingConfirm>>,
    app_info: Mutex<Value>,
    pub(crate) connector_id: Mutex<String>,
    pub(crate) conn_cache: Mutex<Option<(Instant, Vec<ConnInfo>)>>,
    pub(crate) cli: Mutex<Option<Arc<CliHandle>>>,
    pub(crate) cli_running: AtomicBool,
    pub(crate) external_run: AtomicBool,
    ext: Mutex<ExtSession>,
    pipe_clients: AtomicUsize,
    /// bumped by every run_start and (v1.2) every stop — a tool call from before is stale
    pub(crate) run_gen: AtomicU64,
    ui_hwnd: AtomicIsize,
    dodge: Mutex<DodgeState>,
    pub(crate) cursor_at: Mutex<Option<(i32, i32)>>,
    /// v1.5: a move of the pointer that was started ahead: where to, and when it lands
    pub(crate) leading: Mutex<Option<((i32, i32), Instant)>>,
    pub(crate) task: Mutex<String>,
    /// Start-menu shortcuts for instant "open X" commands (scanned in the background).
    pub(crate) apps: Mutex<Option<Arc<quick::AppIndex>>>,
    /// v1.0: the warm Antigravity process waiting for the next task.
    pub(crate) warm: Mutex<connectors::session::Pool>,
    /// v1.0: what the last task did (context for a follow-up or a correction).
    pub(crate) recent: Mutex<recent::Recent>,
    /// v1.0: a new instruction replaced the running task: its run_end is not shown.
    pub(crate) redirecting: AtomicBool,
    /// v1.1: the words OCR read last (screen px) — x,y clicks snap to them.
    pub(crate) last_ocr: Mutex<Option<(Instant, Vec<(String, (i32, i32, i32, i32), u32)>)>>,
    /// v1.1: warm sessions closing their turn after `done` (their tool calls are refused)
    pub(crate) draining: AtomicUsize,
    /// v1.2: the agent asked the user a question (`ask`): the answer goes here
    pub(crate) ask_tx: Mutex<Option<tokio::sync::oneshot::Sender<String>>>,
    /// v1.3: what moves on the screen on its own (a stream, a video), seen while the model thinks
    pub(crate) motion: Mutex<Option<Arc<frames::Motion>>>,
    motion_gen: AtomicU64,
    /// v1.3: the running agent reads pictures from files (Antigravity): views name a fresh one
    pub(crate) file_shots: AtomicBool,
    /// v1.3: the run whose `done` was held back once (its last click had changed nothing)
    pub(crate) done_held: AtomicU64,
    /// v1.5: the parts of the running instruction and what has been done for it
    pub(crate) job: Mutex<Job>,
    /// v1.5: screenshots taken for the user in this session (the preview opens them by number)
    pub(crate) shots: Mutex<Vec<std::path::PathBuf>>,
    /// v1.6: the task each warm session is at (see [`connectors::intake`])
    pub(crate) intakes: Mutex<HashMap<u64, Arc<connectors::intake::Intake>>>,
    /// the agent's connections say which session they belong to (else no head start: two sessions
    /// could not be told apart)
    pub(crate) named: AtomicBool,
    /// … and the one that was begun before the user had finished speaking
    pub(crate) head_start: Mutex<Option<Arc<connectors::intake::Intake>>>,
    /// v1.6: the screen as it was read while the user was speaking
    pub(crate) prep: Mutex<Option<brief::Prep>>,
    pub(crate) prepping: AtomicBool,
    /// v1.7: what was done, with the way back ("geri al")
    pub(crate) undo: Mutex<undo::Journal>,
    /// … what the agent is told when it has to undo something itself
    pub(crate) undo_brief: Mutex<Option<String>>,
    pub(crate) undoing: AtomicBool,
    /// v1.9: what is done while the user is still speaking (`lead.rs`)
    pub(crate) lead: Mutex<Option<lead::Lead>>,
    pub(crate) lead_seen: Mutex<Option<String>>,
    /// a step is being done ahead: phase itself is at work, no outside client
    pub(crate) leading_step: AtomicBool,
    pub(crate) lead_around: Mutex<quick::Around>,
    /// v1.9: the chain of instant steps that is running, and what was said behind it meanwhile
    pub(crate) chain: Mutex<Option<(Vec<quick::Quick>, Vec<quick::Quick>)>>,
    /// … and the one that has just been done
    pub(crate) chain_done: Mutex<Option<(Vec<quick::Quick>, Instant)>>,
    /// v2.0: the step that was looked for while the user was speaking and is not there
    pub(crate) lead_miss: Mutex<Option<quick::Quick>>,
    /// v2.0: the way earlier tasks went (`routes.rs`), and the one that is going on
    pub(crate) routes: Mutex<Option<Vec<routes::Route>>>,
    pub(crate) walk: Mutex<Option<routes::Walk>>,
    /// phase 1: the clock, the stopwatch, the last task's length (`clock.rs`)
    pub(crate) watch_time: Mutex<clock::Watch>,
    pub(crate) dial_poke: Arc<tokio::sync::Notify>,
    /// phase 1: the kind of the last task ("devam et")
    pub(crate) last_goal: Mutex<Option<(goal::Goal, Instant)>>,
    /// phase 1: a pattern that goes on while the agent thinks (`repeat.rs`)
    pub(crate) looping: Mutex<Option<repeat::Loop>>,
    /// v2.0: what a step inside an app came to ("Tarkan – Kuzu Kuzu"), for the summary
    pub(crate) sought: Mutex<Option<String>>,
    /// v1.9: whom YouTube was last searched for
    pub(crate) tube_name: Mutex<Option<String>>,
    /// v1.8: started with Windows: agents wait until Google can be reached
    pub(crate) await_net: AtomicBool,
    /// v1.6: what OCR read, and in which picture: the same picture is not read twice
    pub(crate) ocr_seen: Mutex<Option<quickrun::OcrSeen>>,
    pub(crate) conv_lock: Mutex<()>,
    /// v1.4: reminders that are running
    pub(crate) timers: Mutex<Vec<timers::Timer>>,
    /// phase 1.4: the user's notes (`brain.rs`)
    pub(crate) brain: Mutex<brain::Shelf>,
    shut: AtomicBool,
}

/// What the running instruction consists of (v1.5, see [`parts`]).
#[derive(Default)]
pub(crate) struct Job {
    pub parts: Vec<String>,
    /// actions that did something (looks, waits and cards do not count)
    pub steps: usize,
    /// its `done` was held back once already
    pub held: bool,
    /// phase 1: how long it lasts (`goal.rs`); how often `done` came too early, and after how many
    /// steps the last time
    pub goal: goal::Goal,
    pub refused: u32,
    pub refused_at: usize,
}

impl Engine {
    /// Must be called inside a tokio runtime.
    pub fn new(opts: EngineOptions) -> anyhow::Result<Arc<Engine>> {
        let rt = tokio::runtime::Handle::try_current()
            .map_err(|_| anyhow::anyhow!("Engine::new must be called inside a tokio runtime"))?;
        let prefs = Prefs::load(&opts.data_dir);
        let mut safety = Safety::new(&prefs.safety_level);
        safety.lang = prefs.lang.clone();
        safety.os = os::Os::of(opts.backend.name());
        let (tx, _) = broadcast::channel(4096);
        let eng = Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            rt,
            eye: screens::Eye::new(opts.backend.clone()),
            backend: opts.backend,
            overlay: opts.overlay,
            watch: opts.watch,
            exe_path: opts.exe_path,
            data_dir: opts.data_dir,
            ui_attached: opts.ui_attached,
            tx,
            control: Arc::new(Control::new()),
            safety: Mutex::new(safety),
            connector_id: Mutex::new(prefs.connector.clone()),
            prefs: Mutex::new(prefs),
            screen: Worker::new("phase-screen"),
            uia: Worker::new("phase-uia"),
            last_obs: Mutex::new(None),
            obs_seq: AtomicU64::new(0),
            act_lock: tokio::sync::Mutex::new(()),
            pending: Mutex::new(HashMap::new()),
            app_info: Mutex::new(json!({})),
            conn_cache: Mutex::new(None),
            cli: Mutex::new(None),
            cli_running: AtomicBool::new(false),
            external_run: AtomicBool::new(false),
            ext: Mutex::new(ExtSession::default()),
            pipe_clients: AtomicUsize::new(0),
            run_gen: AtomicU64::new(0),
            ui_hwnd: AtomicIsize::new(0),
            dodge: Mutex::new(DodgeState::default()),
            cursor_at: Mutex::new(None),
            leading: Mutex::new(None),
            task: Mutex::new(String::new()),
            apps: Mutex::new(None),
            warm: Mutex::new(Default::default()),
            recent: Mutex::new(Default::default()),
            redirecting: AtomicBool::new(false),
            last_ocr: Mutex::new(None),
            intakes: Mutex::new(HashMap::new()),
            named: AtomicBool::new(false),
            head_start: Mutex::new(None),
            prep: Mutex::new(None),
            prepping: AtomicBool::new(false),
            undo: Mutex::new(undo::Journal::default()),
            undo_brief: Mutex::new(None),
            undoing: AtomicBool::new(false),
            await_net: AtomicBool::new(false),
            lead: Mutex::new(None),
            lead_seen: Mutex::new(None),
            leading_step: AtomicBool::new(false),
            lead_around: Mutex::new(Default::default()),
            tube_name: Mutex::new(None),
            chain: Mutex::new(None),
            chain_done: Mutex::new(None),
            sought: Mutex::new(None),
            last_goal: Mutex::new(None),
            watch_time: Mutex::new(Default::default()),
            dial_poke: Default::default(),
            looping: Mutex::new(None),
            routes: Mutex::new(None),
            walk: Mutex::new(None),
            lead_miss: Mutex::new(None),
            ocr_seen: Mutex::new(None),
            draining: AtomicUsize::new(0),
            ask_tx: Mutex::new(None),
            motion: Mutex::new(None),
            motion_gen: AtomicU64::new(0),
            file_shots: AtomicBool::new(false),
            done_held: AtomicU64::new(u64::MAX),
            job: Mutex::new(Job::default()),
            shots: Mutex::new(Vec::new()),
            conv_lock: Mutex::new(()),
            timers: Mutex::new(Vec::new()),
            brain: Mutex::new(Default::default()),
            shut: AtomicBool::new(false),
        });
        // the agent's own cursor (the user's mouse stays theirs)
        let ghost = eng.prefs.lock().ghost;
        eng.backend.set_ghost(ghost);
        connectors::cli::set_killer(eng.backend.clone());
        // control → events, overlay, hooks, dodger, connector stop
        let w = Arc::downgrade(&eng);
        eng.control.set_listener(Arc::new(move |state, reason| {
            if let Some(e) = w.upgrade() {
                e.on_control_change(state, reason);
            }
        }));
        // human-in-the-loop hooks
        let w = Arc::downgrade(&eng);
        let cb: Arc<dyn Fn(HumanSignal) + Send + Sync> = Arc::new(move |sig| {
            if let Some(e) = w.upgrade() {
                e.on_human(sig);
            }
        });
        if let Err(err) = eng.watch.start(cb) {
            log::warn!("input hooks unavailable: {err:#}");
        }
        // overlay windows are never part of what the model sees
        let ex = eng.overlay.hwnds();
        if !ex.is_empty() {
            eng.backend.set_excluded_hwnds(&ex);
        }
        // index the Start menu (elsewhere: the installed apps) for instant "open X" commands
        let w = Arc::downgrade(&eng);
        let b = eng.backend.clone();
        eng.rt.spawn(async move {
            let t0 = Instant::now();
            if let Ok(idx) = tokio::task::spawn_blocking(move || quick::AppIndex::of(&*b)).await {
                log::info!("quick: {} shortcuts indexed in {} ms", idx.apps.len(), t0.elapsed().as_millis());
                if let Some(e) = w.upgrade() {
                    *e.apps.lock() = Some(Arc::new(idx));
                }
            }
        });
        // the notes are read before the first task asks for them
        eng.brain_warm();
        // the agent's model list (cached on disk, refreshed in the background when old)
        connectors::agents::warm(&eng);
        // a warm agent process, ready for the first task; replaced when it has idled too long
        let w = Arc::downgrade(&eng);
        eng.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(4)).await;
            loop {
                let Some(e) = w.upgrade() else { return };
                if e.shut.load(Ordering::SeqCst) {
                    return;
                }
                if !e.busy() {
                    connectors::session::maintain(&e);
                }
                drop(e);
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
        });
        // phase's old Antigravity conversations go after a few days (v1.3)
        let w = Arc::downgrade(&eng);
        eng.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(90)).await;
            loop {
                let Some(e) = w.upgrade() else { return };
                if e.shut.load(Ordering::SeqCst) {
                    return;
                }
                let _ = tokio::task::spawn_blocking(move || {
                    connectors::cli::sweep_temp();
                    e.storage_auto()
                })
                .await;
                tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
            }
        });
        // reminders set before phase was closed (v1.4)
        if eng.ui_attached {
            let w = Arc::downgrade(&eng);
            eng.rt.spawn(async move {
                tokio::time::sleep(Duration::from_secs(4)).await;
                if let Some(e) = w.upgrade() {
                    e.timers_load();
                    e.dial_refresh();
                }
            });
        }
        // pick the default connector (and warm the CLI detection cache) off the async thread
        let w = Arc::downgrade(&eng);
        eng.rt.spawn(async move {
            if let Some(e) = w.upgrade() {
                let _ = tokio::task::spawn_blocking(move || {
                    e.refresh_connectors(true);
                })
                .await;
            }
        });
        Ok(eng)
    }

    pub(crate) fn arc(&self) -> Arc<Engine> {
        self.me.upgrade().expect("engine alive")
    }

    /// UI events in the WS protocol shapes.
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    /// Broadcast an event `{type, t, ...data}`.
    pub(crate) fn emit(&self, ty: &str, data: Value) {
        let mut m = Map::new();
        m.insert("type".into(), json!(ty));
        m.insert("t".into(), json!(util::now_secs_f64()));
        if let Value::Object(d) = data {
            for (k, v) in d {
                m.insert(k, v);
            }
        }
        // v1.9: a step that is done while the user is still speaking is no run yet: the bar shows none
        if self.leading_step.load(Ordering::SeqCst) && matches!(ty, "action" | "result" | "status" | "observation") {
            return;
        }
        let _ = self.tx.send(Value::Object(m));
        match ty {
            "action" | "result" => self.external_tick(ty),
            "run_start" => {
                self.run_gen.fetch_add(1, Ordering::SeqCst);
            }
            "run_end" => {
                self.undo_settled();
                self.dodge_restore_now();
                self.cursor_away_later();
            }
            _ => {}
        }
    }

    /// Emit an event to every UI client on behalf of the app (voice, shell notices).
    pub fn emit_app(&self, ty: &str, data: Value) {
        self.emit(ty, data);
    }

    /// Current settings (for the app: voice language, UI language).
    /// v1.8: Windows has just signed the user in: no agent is started before the network is there.
    pub fn wait_for_network(&self) {
        self.await_net.store(true, Ordering::SeqCst);
    }

    pub fn setting(&self, key: &str) -> Value {
        self.prefs.lock().settings_json().get(key).cloned().unwrap_or(Value::Null)
    }

    /// The desktop phase is at work on.
    pub(crate) fn os(&self) -> os::Os {
        os::Os::of(self.backend.name())
    }

    /// What is installed; before it has been read: nothing, on the right desktop.
    pub(crate) fn app_index(&self) -> Arc<quick::AppIndex> {
        self.apps.lock().clone().unwrap_or_else(|| Arc::new(quick::AppIndex { os: self.os(), ..Default::default() }))
    }

    /// One of phase's own shortcuts as it is pressed here; Err: a sentence for the user, there is
    /// none that does the same.
    pub(crate) fn own_keys(&self, k: &str) -> Result<String, String> {
        self.os().keys(k).ok_or_else(|| self.no_way(k))
    }

    /// Why a thing people say on Windows cannot be done with a key here.
    pub(crate) fn no_way(&self, k: &str) -> String {
        match k {
            "win+v" => self.say("There is no clipboard history here that phase could open.", "Burada phase'in açabileceği bir pano geçmişi yok."),
            "win+shift+s" => self.say("This desktop has no shortcut for a part of the screen. Say “take a screenshot” for all of it.", "Bu masaüstünde ekranın bir parçasını almanın kısayolu yok. Tamamı için “ekran görüntüsü al” de."),
            "win+tab" => self.say("This desktop has no shortcut that shows all windows.", "Bu masaüstünde bütün pencereleri gösteren bir kısayol yok."),
            _ => self.say("There is no shortcut for that on this system.", "Bunun bu sistemde bir kısayolu yok."),
        }
    }

    pub(crate) fn lang(&self) -> String {
        self.prefs.lock().lang.clone()
    }

    /// Words phase puts on the screen itself (cards): in the user's language (v1.4; the title of
    /// every answer card said "Answer" in Turkish, too).
    /// The language the user speaks when it is neither Turkish nor English (for the agent), and the
    /// one the screen is read in ("" = Windows' own).
    pub(crate) fn lang_note(&self) -> String {
        let l = self.prefs.lock().voice_lang.clone();
        match langs::name(&l).filter(|_| !matches!(l.get(..2), Some("tr" | "en"))) {
            Some(n) => format!("[The user speaks {n}: answer, ask and finish in {n}.]"),
            None => String::new(),
        }
    }

    pub(crate) fn reading_lang(&self) -> String {
        let p = self.prefs.lock();
        if langs::known(&p.voice_lang) {
            langs::bcp47(&p.voice_lang)
        } else if p.lang == "tr" {
            "tr-TR".into()
        } else {
            String::new()
        }
    }

    pub(crate) fn say(&self, en: &str, tr: &str) -> String {
        if self.lang() == "tr" { tr } else { en }.to_string()
    }

    pub(crate) fn m(&self, en: &str, tr: &str) -> String {
        safety::msg(&self.lang(), en, tr)
    }

    /// Full `hello` payload merged with the app's fields.
    pub fn hello(&self) -> Value {
        ui::hello(self)
    }

    /// Extra hello fields owned by the app (hotkey, os_build, exe, backdrop, shell, …).
    pub fn set_app_info(&self, info: Value) {
        let mut cur = self.app_info.lock();
        if let (Value::Object(c), Value::Object(n)) = (&mut *cur, info) {
            for (k, v) in n {
                c.insert(k, v);
            }
        }
    }

    pub(crate) fn app_info(&self) -> Value {
        self.app_info.lock().clone()
    }

    /// One WS command from the UI. Replies/broadcasts go through `subscribe()`; returns an
    /// optional direct reply for the sender.
    pub async fn handle_ui(&self, msg: Value) -> Option<Value> {
        ui::handle(self, msg).await
    }

    /// Serve one MCP session (newline-delimited JSON-RPC) on any byte stream.
    pub async fn serve_mcp<R, W>(self: &Arc<Self>, r: R, w: W) -> anyhow::Result<()>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        mcp::serve(self.clone(), r, w, None).await
    }

    /// v1.6: … whose calls come from the warm agent session `session`.
    pub async fn serve_mcp_for<R, W>(self: &Arc<Self>, session: Option<u64>, r: R, w: W) -> anyhow::Result<()>
    where
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
    {
        if session.is_some() {
            self.named.store(true, Ordering::SeqCst);
        }
        mcp::serve(self.clone(), r, w, session).await
    }

    /// The bar window: excluded from snapshots/capture, dodged out of the way and moved back.
    pub fn set_ui_window(&self, hwnd: isize) {
        self.ui_hwnd.store(hwnd, Ordering::SeqCst);
        let mut ex = self.overlay.hwnds();
        if hwnd != 0 {
            ex.push(hwnd);
        }
        self.backend.set_excluded_hwnds(&ex);
    }

    /// Esc / Stop button / tray. Also takes the answer card and drawings off the screen.
    pub fn stop(&self, reason: &str) {
        self.early_off();
        self.bump_gen();
        self.overlay.fx(Fx::ClearNotes);
        self.control.stop(reason);
        self.external_end("stopped");
        self.stop_cli();
    }

    /// v1.3: look at the screen for ~0.6 s in the background (after a view went to the agent) and
    /// remember what moves by itself; the next action's settle ignores it. An action ends the look.
    pub(crate) fn watch_motion(&self) {
        let gen = self.motion_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let w = self.me.clone();
        let b = self.eye.clone();
        self.rt.spawn_blocking(move || {
            let w2 = w.clone();
            let m = frames::watch_motion(
                || b.capture().ok().map(|f| frames::fingerprint(&f)),
                600.0,
                45,
                move || w2.upgrade().is_none_or(|e| e.motion_gen.load(Ordering::SeqCst) != gen || e.shut.load(Ordering::SeqCst)),
            );
            if let (Some(m), Some(e)) = (m, w.upgrade()) {
                let n = m.blocks();
                if n > 0 {
                    log::debug!("motion: {} % of the screen moves on its own", n * 100 / m.area.len().max(1));
                }
                *e.motion.lock() = Some(Arc::new(m));
            }
        });
    }

    /// An action begins: stop watching (its own effects must not count).
    pub(crate) fn motion_pause(&self) {
        self.motion_gen.fetch_add(1, Ordering::SeqCst);
    }

    /// What was moving before this action, if that look is recent enough.
    pub(crate) fn known_motion(&self) -> Option<Arc<frames::Motion>> {
        self.motion.lock().clone().filter(|m| m.at.elapsed() < Duration::from_secs(20))
    }

    /// v1.2: a new run or a stop: tool calls that started before it are refused, and a
    /// question the agent asked is dropped.
    pub(crate) fn bump_gen(&self) -> u64 {
        // the number first: whoever waits for an answer wakes up and looks at it (v1.3)
        let g = self.run_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(tx) = self.ask_tx.lock().take() {
            drop(tx);
            self.emit("ask_end", json!({}));
        }
        g
    }

    pub(crate) fn gen(&self) -> u64 {
        self.run_gen.load(Ordering::SeqCst)
    }

    /// Kill connector process trees, hide the cursor, stop hooks and workers.
    pub fn shutdown(&self) {
        if self.shut.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(c) = self.cli.lock().clone() {
            c.kill_now();
        }
        self.warm.lock().clear();
        self.overlay.hide_cursor();
        self.overlay.set_working(false);
        self.watch.stop();
        self.screen.shutdown();
        self.uia.shutdown();
    }

    pub(crate) fn stop_cli(&self) {
        if let Some(c) = self.cli.lock().clone() {
            self.rt.spawn(async move { c.stop().await });
        }
    }

    /// A connector run is in progress.
    pub(crate) fn busy(&self) -> bool {
        self.cli_running.load(Ordering::SeqCst)
    }

    pub(crate) fn running(&self) -> bool {
        self.busy() || self.ext.lock().active
    }

    // ── control & hooks ──────────────────────────────────────────────────────────────────────

    fn on_control_change(&self, state: &str, reason: &str) {
        self.emit("status", json!({"state": state, "reason": reason}));
        let cursor = self.prefs.lock().cursor;
        match state {
            "running" => {
                if cursor {
                    self.overlay.set_working(true);
                }
                self.watch.set_agent_active(true);
                self.dodge_cancel();
            }
            "paused" | "stopped" => {
                self.overlay.set_working(false);
                self.overlay.hide_cursor();
                self.watch.set_agent_active(false);
                self.dodge_restore_now();
                if state == "stopped" {
                    self.stop_cli();
                }
            }
            _ => {
                self.overlay.set_working(false);
                self.watch.set_agent_active(false);
                if !self.busy() {
                    self.dodge_restore_later(Duration::from_secs(tune::DODGE_IDLE_S));
                }
            }
        }
    }

    fn on_human(&self, sig: HumanSignal) {
        match sig {
            HumanSignal::Escape => {
                let armed = self.control.esc_armed() || self.busy() || self.ext.lock().active;
                if armed {
                    let r = self.m("Esc: stopped by the user", "Esc: kullanıcı durdurdu");
                    self.stop(&r);
                }
            }
            HumanSignal::Takeover => {
                if self.control.active() && !self.control.paused() {
                    let r = self.m(
                        "you used the mouse/keyboard — you have control",
                        "fareyi/klavyeyi kullandın — kontrol sende",
                    );
                    self.control.pause(&r);
                }
            }
        }
    }

    pub(crate) async fn begin(&self, task: &str) {
        self.control.reset();
        if task != MCP_TASK {
            self.eye.home();
        }
        {
            let p = self.prefs.lock().clone();
            let mut s = self.safety.lock();
            s.reset();
            s.level = p.safety_level.clone();
            s.lang = p.lang.clone();
        }
        *self.task.lock() = task.to_string();
        if !self.undoing.load(Ordering::SeqCst) {
            self.undo.lock().open(task);
        }
        self.control.set_active(true);
    }

    pub(crate) async fn end(&self) {
        self.control.set_active(false);
        let b = self.backend.clone();
        let _ = self.screen.run(move || b.release_modifiers()).await;
    }

    // ── external MCP sessions (Antigravity etc.) ──────────────────────────────────────────────

    /// Called right before an MCP `act` batch (so run_start precedes the actions).
    pub(crate) fn external_activity(&self) {
        self.external_tick("begin");
    }

    /// Any MCP tool call from an outside client (observe/screenshot/find/…): starts the external
    /// session if idle, so the shell hides the bar from capture BEFORE the first screenshot.
    /// Returns true when a new session was started (the caller waits a moment for the shell).
    pub(crate) fn external_touch(&self) -> bool {
        if !self.ui_attached || self.external_run.load(Ordering::SeqCst) || self.busy() || self.leading_step.load(Ordering::SeqCst) {
            return false;
        }
        let was_active = self.ext.lock().active;
        self.external_tick("begin");
        !was_active
    }

    /// No outside client is at work.
    pub(crate) fn ext_idle(&self) -> bool {
        !self.ext.lock().active
    }

    fn external_tick(&self, t: &str) {
        if self.leading_step.load(Ordering::SeqCst) {
            return;
        }
        if self.busy() {
            let active = self.ext.lock().active;
            if active {
                self.external_end("done");
            }
            return;
        }
        let (start, gen) = {
            let mut x = self.ext.lock();
            let mut start = false;
            if !x.active {
                if t != "begin" && t != "action" {
                    return;
                }
                x.active = true;
                x.steps = 0;
                x.t0 = Some(Instant::now());
                start = true;
            }
            if t == "action" {
                x.steps += 1;
            }
            x.gen += 1;
            (start, x.gen)
        };
        if start {
            self.emit(
                "run_start",
                json!({"task": "", "provider": "mcp", "model": "", "connector": "external", "kind": "mcp", "label": "MCP"}),
            );
        }
        let w = self.me.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(tune::EXTERNAL_IDLE_S)).await;
            if let Some(e) = w.upgrade() {
                let same = e.ext.lock().gen == gen;
                if same {
                    e.external_end("done");
                }
            }
        });
    }

    /// Fade the agent cursor (and its label) out shortly after a run ends, unless a new run began.
    pub(crate) fn cursor_away_later(&self) {
        let gen = self.run_gen.load(Ordering::SeqCst);
        let w = self.me.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(tune::CURSOR_LINGER_MS)).await;
            if let Some(e) = w.upgrade() {
                if e.run_gen.load(Ordering::SeqCst) == gen && !e.running() {
                    e.overlay.hide_cursor();
                    e.overlay.set_working(false);
                }
            }
        });
    }

    /// An MCP pipe client (phase.exe mcp / phase-cli) connected.
    pub fn mcp_client_opened(&self) {
        self.pipe_clients.fetch_add(1, Ordering::SeqCst);
    }

    /// An MCP pipe client went away: when it was the last one, its external session ends now
    /// (after a short grace) instead of after the idle timeout.
    pub fn mcp_client_closed(&self) {
        let left = self.pipe_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
        if left > 0 {
            return;
        }
        let w = self.me.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(tune::PIPE_GONE_MS)).await;
            if let Some(e) = w.upgrade() {
                if e.pipe_clients.load(Ordering::SeqCst) == 0 && !e.busy() {
                    e.external_end("done");
                }
            }
        });
    }

    pub(crate) fn external_end(&self, status: &str) {
        let (steps, ms) = {
            let mut x = self.ext.lock();
            if !x.active {
                return;
            }
            x.active = false;
            x.gen += 1;
            (x.steps, x.t0.map(|t| t.elapsed().as_millis() as u64).unwrap_or(0))
        };
        self.emit(
            "run_end",
            json!({"status": status, "code": if status == "done" { "done" } else { "stopped_by_user" },
                   "summary": "", "steps": steps, "ok": status == "done", "connector": "external", "duration_ms": ms}),
        );
    }

    // ── the bar dodges the agent's click point ────────────────────────────────────────────────

    /// The bar slides out of the way when the agent is about to click under it. Only its
    /// visible part counts (the window is tall and mostly clipped away): it moves sideways first,
    /// so it stays at the bottom of the screen, and it glides there in ~110 ms instead of jumping.
    pub(crate) async fn dodge(&self, x: i32, y: i32) {
        let hwnd = self.ui_hwnd.load(Ordering::SeqCst);
        if hwnd == 0 {
            return;
        }
        self.dodge_cancel();
        let Some(r) = self.backend.window_rect(hwnd) else { return };
        let v = self.backend.visible_rect(hwnd).filter(|v| v.w > 0 && v.h > 0).unwrap_or(r);
        let (ox, oy) = (v.x - r.x, v.y - r.y);
        let (pad, margin) = (16, 22);
        let inside = |vx: i32, vy: i32| vx - pad <= x && x <= vx + v.w + pad && vy - pad <= y && y <= vy + v.h + pad;
        if !inside(v.x, v.y) {
            return;
        }
        let wa = self.backend.work_area(x, y);
        let cands = [
            (wa.x + margin, v.y),
            (wa.x + wa.w - v.w - margin, v.y),
            (v.x, wa.y + wa.h - v.h - margin),
            (v.x, wa.y + margin),
            (wa.x + margin, wa.y + wa.h - v.h - margin),
            (wa.x + wa.w - v.w - margin, wa.y + wa.h - v.h - margin),
            (wa.x + margin, wa.y + margin),
        ];
        for (nx, ny) in cands {
            if !inside(nx, ny) {
                let to = (nx - ox, ny - oy);
                if self.slide_window(hwnd, (r.x, r.y), to).await {
                    let mut d = self.dodge.lock();
                    if d.home.is_none() {
                        d.home = Some((r.x, r.y));
                    }
                    d.moved_to = Some(to);
                }
                return;
            }
        }
    }

    /// Glide a window from `from` to `to` (top-left corners) with an ease-out in ~110 ms.
    async fn slide_window(&self, hwnd: isize, from: (i32, i32), to: (i32, i32)) -> bool {
        const STEPS: i32 = 7;
        let mut ok = true;
        for i in 1..=STEPS {
            let t = i as f64 / STEPS as f64;
            let e = 1.0 - (1.0 - t).powi(3);
            let x = from.0 + ((to.0 - from.0) as f64 * e).round() as i32;
            let y = from.1 + ((to.1 - from.1) as f64 * e).round() as i32;
            ok = self.backend.move_window(hwnd, x, y).is_ok();
            if !ok {
                break;
            }
            if i < STEPS {
                tokio::time::sleep(Duration::from_millis(16)).await;
            }
        }
        ok
    }

    /// The user put the bar somewhere else: that is its home now, wherever a dodge had moved it.
    pub fn bar_moved(&self) {
        let mut d = self.dodge.lock();
        d.gen += 1;
        d.home = None;
        d.moved_to = None;
    }

    fn dodge_cancel(&self) {
        self.dodge.lock().gen += 1;
    }

    pub(crate) fn dodge_restore_now(&self) {
        let hwnd = self.ui_hwnd.load(Ordering::SeqCst);
        let (home, moved) = {
            let mut d = self.dodge.lock();
            d.gen += 1;
            (d.home.take(), d.moved_to.take())
        };
        let (Some(home), Some(moved)) = (home, moved) else { return };
        if hwnd == 0 {
            return;
        }
        // only if the user did not move the bar meanwhile
        if let Some(cur) = self.backend.window_rect(hwnd) {
            if (cur.x, cur.y) == moved {
                let w = self.me.clone();
                self.rt.spawn(async move {
                    if let Some(e) = w.upgrade() {
                        e.slide_window(hwnd, moved, home).await;
                    }
                });
            }
        }
    }

    fn dodge_restore_later(&self, after: Duration) {
        let gen = {
            let mut d = self.dodge.lock();
            if d.home.is_none() {
                return;
            }
            d.gen += 1;
            d.gen
        };
        let w = self.me.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(after).await;
            if let Some(e) = w.upgrade() {
                let same = e.dodge.lock().gen == gen;
                if same {
                    e.dodge_restore_now();
                }
            }
        });
    }

    /// `run_end` — unless a new instruction is replacing this run (the UI is already on the new
    /// one; v1.0).
    pub(crate) fn emit_run_end(&self, data: Value) {
        {
            let mut w = self.watch_time.lock();
            if let (false, Some(ms)) = (std::mem::take(&mut w.skip), data.get("duration_ms").and_then(|v| v.as_u64()).filter(|m| *m > 0)) {
                w.last_task = Some(Duration::from_millis(ms));
            }
        }
        if self.redirecting.load(Ordering::SeqCst) {
            log::info!("run superseded by a new instruction: {}", data.get("status").and_then(|v| v.as_str()).unwrap_or(""));
            self.emit("run_superseded", data);
        } else {
            self.emit("run_end", data);
        }
    }

    /// The motion preset, with the ghost cursor applied (the real mouse never glides then).
    pub(crate) fn pace_now(&self, motion: &str) -> Pace {
        let mut p = pace(motion);
        if self.prefs.lock().ghost {
            p.real_mouse = false;
            if motion != "demo" {
                // v1.5: long enough to be seen as a movement (1.4: 90–195 ms, six to twelve
                // frames for the whole screen). It costs next to nothing: the pointer sets off
                // while phase still checks where the target is ([`Engine::lead`])
                (p.a, p.b, p.lo, p.hi) = (92.0, 36.0, 150.0, 310.0);
                p.lock_ms = 30;
            }
        }
        p
    }

    pub(crate) fn highlight_rect(&self, el: Option<&El>, pt: Option<(i32, i32)>) -> Option<Rect> {
        if let Some(e) = el {
            let (x1, y1, x2, y2) = e.bbox;
            return Some(Rect::new(x1, y1, x2 - x1, y2 - y1));
        }
        pt.map(|(x, y)| Rect::new(x - 20, y - 20, 40, 40))
    }

    pub(crate) fn spawn<F>(&self, f: F)
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        self.rt.spawn(f);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(c) = self.cli.lock().clone() {
            c.kill_now();
        }
    }
}
