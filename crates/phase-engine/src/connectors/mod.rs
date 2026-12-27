//! Connectors ("API değil MCP"): the user's subscription agent CLIs (Antigravity CLI, Claude Code,
//! Codex, Gemini CLI) run the task and drive the desktop through phase's MCP server (`<phase.exe> mcp`).

pub mod agents;
pub mod cli;
pub(crate) mod intake;
pub mod session;

pub use cli::{find_exe, kill_tree, resolve_launcher, CliHandle, CliKind};

use crate::Engine;
use intake::Intake;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CLI_ORDER: [&str; 4] = ["antigravity-cli", "claude-code", "codex", "gemini-cli"];

#[derive(Debug, Clone, PartialEq)]
pub struct ConnInfo {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub available: bool,
    /// executable path, or the install hint when missing
    pub detail: String,
    pub path: String,
    pub model: String,
}

impl ConnInfo {
    /// The shape sent in `hello.connectors`.
    pub fn public(&self) -> Value {
        json!({"id": self.id, "label": self.label, "kind": self.kind, "available": self.available,
               "detail": self.detail, "model": self.model})
    }
}

pub fn kind_of(cid: &str) -> &'static str {
    if CLI_ORDER.contains(&cid) {
        "mcp"
    } else {
        ""
    }
}

pub fn detect_all(lang: &str) -> Vec<ConnInfo> {
    CLI_ORDER
        .iter()
        .filter_map(|id| CliKind::from_id(id))
        .map(|k| {
            let path = k.exe();
            ConnInfo {
                id: k.id().into(),
                label: k.label().into(),
                kind: "mcp".into(),
                available: path.is_some(),
                detail: path.clone().unwrap_or_else(|| k.install_hint(lang)),
                path: path.unwrap_or_default(),
                model: String::new(),
            }
        })
        .collect()
}

impl Engine {
    pub(crate) fn refresh_connectors(&self, force: bool) -> Vec<ConnInfo> {
        if !force {
            if let Some((t, v)) = self.conn_cache.lock().as_ref() {
                if t.elapsed() < Duration::from_secs(20) {
                    return v.clone();
                }
            }
        }
        let v = detect_all(&self.lang());
        *self.conn_cache.lock() = Some((Instant::now(), v.clone()));
        v
    }

    pub(crate) fn connectors_cached(&self) -> Vec<ConnInfo> {
        if let Some((_, v)) = self.conn_cache.lock().as_ref() {
            return v.clone();
        }
        self.refresh_connectors(true)
    }

    /// The selected connector, or the first available CLI, or "claude-code".
    pub(crate) fn current_connector(&self, conns: &[ConnInfo]) -> String {
        let chosen = self.connector_id.lock().clone();
        let gemini_key = std::env::var_os("GEMINI_API_KEY").is_some() || std::env::var_os("GOOGLE_API_KEY").is_some();
        pick_connector(&chosen, conns, gemini_key)
    }
}

/// The selected connector, or the first available CLI, or "antigravity-cli".
/// Gemini CLI lost Google sign-in for personal accounts (18 June 2026): without an API key it
/// cannot run, so a Gemini choice moves to Antigravity CLI once that is installed.
pub fn pick_connector(chosen: &str, conns: &[ConnInfo], gemini_key: bool) -> String {
    let agy_ready = conns.iter().any(|c| c.id == "antigravity-cli" && c.available);
    if chosen == "gemini-cli" && agy_ready && !gemini_key {
        return "antigravity-cli".into();
    }
    if conns.iter().any(|c| c.id == chosen) {
        return chosen.to_string();
    }
    conns.iter().find(|c| c.available).map(|c| c.id.clone()).unwrap_or_else(|| "antigravity-cli".into())
}

#[cfg(test)]
mod pick_tests {
    use super::*;
    fn c(id: &str, available: bool) -> ConnInfo {
        ConnInfo { id: id.into(), label: id.into(), kind: "mcp".into(), available, detail: String::new(), path: String::new(), model: String::new() }
    }
    #[test]
    fn gemini_moves_to_antigravity() {
        let conns = [c("antigravity-cli", true), c("claude-code", false), c("codex", false), c("gemini-cli", true)];
        assert_eq!(pick_connector("gemini-cli", &conns, false), "antigravity-cli");
        assert_eq!(pick_connector("gemini-cli", &conns, true), "gemini-cli"); // has an API key
        assert_eq!(pick_connector("codex", &conns, false), "codex");
        assert_eq!(pick_connector("", &conns, false), "antigravity-cli");
        let no_agy = [c("antigravity-cli", false), c("claude-code", false), c("codex", false), c("gemini-cli", true)];
        assert_eq!(pick_connector("gemini-cli", &no_agy, false), "gemini-cli");
        assert_eq!(pick_connector("", &[c("antigravity-cli", false)], false), "antigravity-cli");
    }
}

/// The installed apps, for the system prompt: speech recognition mishears names ("Operiyat"), and
/// with the real list the agent can pick the app that was meant.
pub(crate) fn apps_hint(e: &Arc<Engine>) -> String {
    let names = e.apps.lock().as_ref().map(|i| i.names_for_prompt(90)).unwrap_or_default();
    let about = e.os().about();
    if names.is_empty() {
        return about;
    }
    let from = if e.os().windows() { " (Start menu)" } else { "" };
    format!("{about}\nInstalled apps{from}: {}.\n", names.join(", "))
}

/// What the CLI's events go through on their way to the UI.
fn emitter(e: &Arc<Engine>, cid: &str, intake: Option<Arc<Intake>>) -> cli::EmitFn {
    let (ee, cid) = (e.clone(), cid.to_string());
    Arc::new(move |ty: &str, mut data: Value| {
        if ty == "conversation" {
            // Antigravity keeps every conversation on disk: remember which ones are phase's (v1.3)
            ee.note_conversation(data["id"].as_str().unwrap_or(""));
            return;
        }
        if let Value::Object(m) = &mut data {
            m.insert("connector".into(), json!(cid));
        }
        // a head start shows nothing until it is confirmed (v1.6)
        let data = match &intake {
            Some(i) => i.pass_event(ty, data),
            None => Some(data),
        };
        if let Some(d) = data {
            ee.emit(ty, d);
        }
    })
}

/// The visible beginning of a run.
async fn open_run(e: &Arc<Engine>, kind: CliKind, cid: &str, task: &str, handle: &Arc<CliHandle>) {
    *e.cli.lock() = Some(handle.clone());
    e.cli_running.store(true, Ordering::SeqCst);
    e.begin(task).await;
    e.external_run.store(true, Ordering::SeqCst);
    e.walk_begin();
    e.file_shots.store(kind == CliKind::Agy, Ordering::SeqCst);
    // only active while `act` runs; while the model thinks the mouse belongs to the user
    e.control.set_active(false);
    e.overlay.fx(phase_types::Fx::ClearNotes);
    e.emit(
        "run_start",
        json!({"task": task, "provider": cid, "model": "", "connector": cid, "kind": "mcp", "label": kind.label()}),
    );
}

/// … and its end.
async fn close_run(e: &Arc<Engine>, cid: &str, res: cli::RunResult) {
    e.loop_end().await;
    e.walk_end(res.ok);
    e.recent.lock().end(&if res.ok { res.summary.clone() } else { res.status.clone() });
    e.external_run.store(false, Ordering::SeqCst);
    e.file_shots.store(false, Ordering::SeqCst);
    *e.cli.lock() = None;
    e.end().await;
    e.cli_running.store(false, Ordering::SeqCst);
    if res.status == "error" {
        e.emit("error", json!({"message": res.summary, "code": res.code, "connector": cid}));
    }
    e.emit_run_end(json!({"status": res.status, "code": res.code, "summary": res.summary, "steps": res.steps, "ok": res.ok,
                          "cost": res.cost, "duration_ms": res.duration_ms, "connector": cid}));
}

/// The task as the agent gets it: the words, the list of its parts, what was done before, the
/// screen.
fn task_text(task: &str, parts: &[String], note: &str, screen: &str) -> String {
    let mut t = task.to_string();
    for add in [crate::parts::checklist(parts).as_str(), note] {
        if !add.is_empty() {
            t.push_str("\n\n");
            t.push_str(add);
        }
    }
    if !screen.is_empty() {
        t.push_str(&format!("\n\n[The screen right now — these element ids can be used in `act` immediately]\n{screen}"));
    }
    t
}

fn run_ctx(e: &Arc<Engine>, cid: &str, task: String) -> cli::RunCtx {
    cli::RunCtx {
        task,
        exe_path: e.exe_path.clone(),
        // (a game or "until I say stop" may take the evening)
        timeout: Duration::from_secs(if e.job.lock().goal.open() { 8 * 3600 } else { 1800 }),
        lang: e.lang(),
        hints: apps_hint(e),
        // the model chosen in the settings ("default" = the CLI's own; none = phase's pick)
        model: e.prefs.lock().models.get(cid).cloned().filter(|m| !m.is_empty()).unwrap_or_default(),
    }
}

/// One task in a warm session, with its [`Intake`].
async fn in_session(e: &Arc<Engine>, s: Arc<session::Session>, hot: bool, ctx: &cli::RunCtx, intake: &Arc<Intake>, emit: cli::EmitFn) -> Option<cli::RunResult> {
    let sid = s.id;
    let go_on = {
        // (steps at the last time, times in a row without a step)
        let (e, i, at) = (e.clone(), intake.clone(), parking_lot::Mutex::new((0usize, 0usize)));
        move |nudged: usize| {
            if !i.committed() {
                return None;
            }
            let steps = e.job.lock().steps;
            let stalled = {
                let mut a = at.lock();
                *a = (steps, if steps == a.0 { a.1 + 1 } else { 0 });
                a.1
            };
            e.go_on(nudged, stalled)
        }
    };
    e.intakes.lock().insert(sid, intake.clone());
    e.backend.set_priority(s.pid(), true);
    let (r, after) = session::run_task(&s, hot, ctx, &intake.handle, emit, &go_on).await;
    e.intakes.lock().remove(&sid);
    session::after_task(e, s, after);
    r
}

/// One connector run, start to finish (events: run_start … run_end).
pub(crate) async fn run(e: &Arc<Engine>, cid: &str, task: &str) {
    let Some(kind) = CliKind::from_id(cid) else {
        e.cli_running.store(false, Ordering::SeqCst);
        e.emit("error", json!({"message": format!("unknown connector: {cid}"), "code": "unknown_connector", "connector": cid}));
        e.emit_run_end(json!({"status": "error", "code": "unknown_connector", "summary": format!("unknown connector: {cid}"),
                              "steps": 0, "ok": false, "connector": cid}));
        return;
    };
    let t0 = Instant::now();
    let handle = Arc::new(CliHandle::default());
    // v1.9: what was done while the user was still speaking
    let (_, led, _) = e.lead_end(task, &[]).await;
    if !led.is_empty() {
        e.job.lock().steps += led.len();
        {
            let mut r = e.recent.lock();
            r.begin(task);
            r.adopt(led);
        }
        if !e.prepping.load(Ordering::SeqCst) && e.prep.lock().is_none() {
            e.calm(240, 1800).await;
        }
    }
    open_run(e, kind, cid, task, &handle).await;
    let emit = emitter(e, cid, None);
    // What the previous task did (a follow-up / a correction refers to it) — every task runs in
    // a fresh agent process (v1.0)
    let note = e.undo_brief.lock().take().unwrap_or_else(|| e.recent.lock().note(task));
    e.recent.lock().begin(task);
    // The screen as it is now: element ids the agent can act on in its very first turn (v0.6.7),
    // the window's text by OCR when UI Automation sees little of it, and a screenshot file for
    // Antigravity (v1.0). Meanwhile the warm agent process is taken.
    let warm = kind == CliKind::Agy;
    let (screen, spare) = tokio::join!(e.brief_now(warm), async {
        if warm { session::take(e, &handle).await } else { None }
    });
    // v1.5: a long instruction with the list of its parts
    let goal = e.goal_set(task);
    let parts = {
        let mut j = e.job.lock();
        if j.parts.is_empty() {
            j.parts = crate::parts::split(task);
        }
        j.goal = goal.clone();
        j.parts.clone()
    };
    log_parts(&parts);
    let note = [goal.brief().to_string(), e.lang_note(), crate::skills::hint(&e.data_dir, task, e.os()), e.brain_note(task), note, e.route_hint(task)].iter().filter(|n| !n.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
    let ctx = run_ctx(e, cid, task_text(task, &parts, &note, &screen));
    log::info!("run: the agent has the task {} ms after it was given", t0.elapsed().as_millis());
    let res = match spare {
        Some((s, hot)) => {
            // a spare for an interruption (or the next task) starts while this one works
            session::ensure_spare(e, SPARE_DURING);
            let intake = Intake::new(task, true, handle.clone());
            match in_session(e, s, hot, &ctx, &intake, emit.clone()).await {
                Some(r) => r,
                None => cli::run(kind, &ctx, &handle, emit.clone()).await,
            }
        }
        None if handle.stopping() => stopped(e),
        None => cli::run(kind, &ctx, &handle, emit.clone()).await,
    };
    let res = carry_on(e, kind, cid, task, &handle, emit, res).await;
    close_run(e, cid, res).await;
    if warm {
        session::ensure_spare(e, SPARE_AFTER);
    }
}

/// phase 1: the agent was cut off in the middle of the task — its process died, ran into its time
/// limit, its context was full, or a one-shot run ended without `done`. The task goes on with a
/// fresh one that is told what was done; never more than a few times without any progress.
async fn carry_on(e: &Arc<Engine>, kind: CliKind, cid: &str, task: &str, handle: &Arc<CliHandle>, emit: cli::EmitFn, mut res: cli::RunResult) -> cli::RunResult {
    let (mut tries, mut before) = (0, 0);
    loop {
        let (steps, open) = {
            let j = e.job.lock();
            (j.steps, j.goal.open())
        };
        let cut = handle.finished().is_none() && !handle.stopping() && !e.control.stopped() && if res.ok { open } else { matches!(res.code.as_str(), "cli_error" | "timeout") && (steps > 0 || open) };
        tries = if steps > before { 0 } else { tries };
        if !cut || tries >= 2 {
            return res;
        }
        (tries, before) = (tries + 1, steps);
        log::info!("run: cut off ({}: {:?}) after {steps} steps — a fresh agent goes on", res.code, res.summary.chars().take(80).collect::<String>());
        let done = {
            let r = e.recent.lock();
            if r.actions.is_empty() { "nothing yet".to_string() } else { r.actions.join("; ") }
        };
        let note = format!("[The agent that was working on this was cut off in the middle. Its last steps: {done}. Go on from the screen as it is now; do not begin again from the start.]");
        let (screen, spare) = tokio::join!(e.brief_now(kind == CliKind::Agy), async {
            if kind == CliKind::Agy { session::take(e, handle).await } else { None }
        });
        let (goal, parts) = {
            let j = e.job.lock();
            (j.goal.clone(), j.parts.clone())
        };
        let note = [goal.brief().to_string(), e.lang_note(), crate::skills::hint(&e.data_dir, task, e.os()), e.brain_note(task), note].iter().filter(|n| !n.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
        let ctx = run_ctx(e, cid, task_text(task, &parts, &note, &screen));
        res = match spare {
            Some((s, hot)) => {
                session::ensure_spare(e, SPARE_DURING);
                match in_session(e, s, hot, &ctx, &Intake::new(task, true, handle.clone()), emit.clone()).await {
                    Some(r) => r,
                    None => cli::run(kind, &ctx, handle, emit.clone()).await,
                }
            }
            None if handle.stopping() => stopped(e),
            None => cli::run(kind, &ctx, handle, emit.clone()).await,
        };
    }
}

/// The next spare starts this long after a task began …
const SPARE_DURING: Duration = Duration::from_millis(2500);
/// … or ended.
const SPARE_AFTER: Duration = Duration::from_millis(900);

fn log_parts(parts: &[String]) {
    if parts.len() > 1 {
        log::info!("run: {} parts: {:?}", parts.len(), parts.iter().map(|p| p.chars().take(40).collect::<String>()).collect::<Vec<_>>());
    }
}

fn stopped(e: &Engine) -> cli::RunResult {
    cli::RunResult { status: "stopped".into(), code: "stopped_by_user".into(), summary: e.m("stopped", "durduruldu"), ..Default::default() }
}

/// v1.6: the words stand still, the sentence sounds finished: the agent gets it now, nothing is
/// done before [`confirm`]. False when there is no session that can take it this moment (the
/// screen is read ahead then).
pub(crate) fn early(e: &Arc<Engine>, cid: &str, text: &str) -> bool {
    if CliKind::from_id(cid) != Some(CliKind::Agy) || !e.named.load(Ordering::SeqCst) {
        return false;
    }
    let Some((s, hot)) = session::take_now(e) else { return false };
    let handle = Arc::new(CliHandle::default());
    let intake = Intake::new(text, false, handle);
    *e.head_start.lock() = Some(intake.clone());
    log::info!("early: the agent starts on {:?} (session #{})", text.chars().take(80).collect::<String>(), s.id);
    let (e2, cid, text) = (e.clone(), cid.to_string(), text.to_string());
    e.spawn(async move {
        let e = &e2;
        // v1.9: the place it is about is coming up: the agent sees the screen as it is then
        let led = e.lead_peek().await;
        let note = if led.is_empty() {
            e.recent.lock().note(&text)
        } else {
            // (v2.0: read already, right after that step)
            if !e.prepping.load(Ordering::SeqCst) && e.prep.lock().is_none() {
                e.calm(240, 1800).await;
            }
            let mut r = e.recent.lock().clone();
            r.begin(&text);
            r.adopt(led);
            r.note(&text)
        };
        let screen = e.brief_now(true).await;
        let parts = crate::parts::split(&text);
        let note = [crate::goal::of(&text).brief().to_string(), e.lang_note(), crate::skills::hint(&e.data_dir, &text, e.os()), e.brain_note(&text), note, e.route_hint(&text)].iter().filter(|n| !n.is_empty()).cloned().collect::<Vec<_>>().join("\n\n");
        let ctx = run_ctx(e, &cid, task_text(&text, &parts, &note, &screen));
        let r = in_session(e, s, hot, &ctx, &intake, emitter(e, &cid, Some(intake.clone()))).await;
        // the model's turn is over; is the user's sentence?
        if !intake.settled().await {
            {
                let mut h = e.head_start.lock();
                if h.as_ref().is_some_and(|i| Arc::ptr_eq(i, &intake)) {
                    *h = None;
                }
            }
            log::info!("early: it was no instruction, nothing was done");
            session::ensure_spare(e, SPARE_AFTER);
            return;
        }
        // confirmed: wait until its run is open (`confirm` runs beside this)
        let t0 = Instant::now();
        while e.head_start.lock().as_ref().is_some_and(|i| Arc::ptr_eq(i, &intake)) && t0.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        match r {
            Some(res) if intake.acted() || intake.handle.stopping() || intake.handle.finished().is_some() => {
                let res = carry_on(e, CliKind::Agy, &cid, &intake.wanted(), &intake.handle, emitter(e, &cid, None), res).await;
                close_run(e, &cid, res).await;
                session::ensure_spare(e, SPARE_AFTER);
            }
            // it ended without doing anything (an error, a bare "ok"): the ordinary way
            _ => {
                log::info!("early: the head start came to nothing; the task runs the ordinary way");
                run(e, &cid, &intake.wanted()).await;
            }
        }
    });
    true
}

/// The instruction the head start was made for is confirmed (`text`: what it is in the end).
pub(crate) fn confirm(e: &Arc<Engine>, cid: &str, text: &str, intake: Arc<Intake>) {
    e.cli_running.store(true, Ordering::SeqCst);
    log::info!("early: confirmed{}", if intake::same(&intake.told(), text) { "" } else { " — with other words than it began with" });
    let (e2, cid, text) = (e.clone(), cid.to_string(), text.to_string());
    e.spawn(async move {
        let e = &e2;
        let (_, led, _) = e.lead_end(&text, &[]).await;
        let steps = led.len();
        open_run(e, CliKind::Agy, &cid, &text, &intake.handle).await;
        {
            let mut r = e.recent.lock();
            r.begin(&text);
            r.adopt(led);
        }
        let parts = crate::parts::split(&text);
        log_parts(&parts);
        // (what was done ahead counts as work on its parts)
        let goal = e.goal_set(&text);
        *e.job.lock() = crate::Job { parts, steps, goal, ..Default::default() };
        for (ty, data) in intake.commit(&text) {
            e.emit(&ty, data);
        }
        {
            let mut h = e.head_start.lock();
            if h.as_ref().is_some_and(|i| Arc::ptr_eq(i, &intake)) {
                *h = None;
            }
        }
        session::ensure_spare(e, SPARE_DURING);
    });
}
