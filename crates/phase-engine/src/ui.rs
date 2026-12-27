//! WebSocket UI protocol (port of phase/panel/server.py `state()` / `handle()`).

use crate::connectors::{self, kind_of};
use crate::prefs::validate;
use crate::{clients, Engine, VERSION};
use serde_json::{json, Map, Value};
use std::sync::atomic::Ordering;

pub(crate) fn hello(e: &Engine) -> Value {
    let conns = e.connectors_cached();
    let cid = e.current_connector(&conns);
    let prefs = e.prefs.lock().clone();
    let mut settings = prefs.settings_json();
    settings["agent.connector"] = json!(cid);
    let exe = e.exe_path.to_string_lossy().to_string();
    let mcp_command = format!("\"{exe}\" mcp");
    let mut m = Map::new();
    let base = json!({
        "type": "hello",
        "version": VERSION,
        "providers": [],
        "settings": settings,
        "connectors": conns.iter().map(|c| {
            let mut v = c.public();
            let sel = e.prefs.lock().models.get(&c.id).cloned();
            v["model"] = json!(match sel.as_deref() {
                None => connectors::agents::recommended(&c.id),
                Some("default") | Some("") => String::new(),
                Some(m) => m.to_string(),
            });
            v
        }).collect::<Vec<_>>(),
        "connector": cid,
        "mcp": {"url": "", "token_hint": "", "command": mcp_command},
        "mcp_command": mcp_command,
        "exe": exe,
        "backend": e.backend.name(),
        "capture": e.backend.capture_kind(),
        "live_model": "",
        "live_ready": false,
        "running": e.running(),
        "state": e.control.state(),
        "confirm_panel": e.ui_attached,
        "shell": false,
        "hidden_from_model": false,
        "hotkey": "ctrl+shift+space",
        "ptt_hotkey": "",
        "clients": clients::list(&e.exe_path),
        "lang": prefs.lang,
        "warm": e.warm.lock().status(),
    });
    if let Value::Object(b) = base {
        m.extend(b);
    }
    if let Value::Object(app) = e.app_info() {
        for (k, v) in app {
            m.insert(k, v);
        }
    }
    m.insert("type".into(), json!("hello"));
    Value::Object(m)
}

fn info(code: &str, text: String) -> Option<Value> {
    Some(json!({"type": "info", "code": code, "text": text}))
}

fn error(code: &str, message: String) -> Option<Value> {
    Some(json!({"type": "error", "code": code, "message": message}))
}

pub(crate) async fn handle(e: &Engine, msg: Value) -> Option<Value> {
    let t = msg.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
    match t.as_str() {
        "run" => {
            let text = msg.get("task").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if text.is_empty() {
                return info("no_task", "Type a task first.".into());
            }
            let connector = msg.get("connector").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from);
            // v1.5: spoken in one breath with the instruction that has just started ("…cmd'yi açıp"
            // + "Bilgisayarım'a gir"): one instruction, not an interruption
            let joins = crate::util::truthy(msg.get("join"));
            if joins {
                log::info!("run: the rest of the sentence: {:?}", text.chars().take(120).collect::<String>());
                e.recent.lock().join(&text);
            }
            // v1.6: nothing has been done for it yet: the agent is told the whole sentence at its
            // first action, its process goes on (1.5 killed it and began again)
            if joins && e.busy() && (e.amend(&text) || e.chain_on(&text)) {
                return None;
            }
            // v1.9: … or all of it is done by now: only the rest
            if joins && !e.busy() {
                if let Some(rest) = e.chain_rest(&text) {
                    let cid = connector.clone().unwrap_or_else(|| e.current_connector(&e.connectors_cached()));
                    e.start_quick_run(rest, &text, (kind_of(&cid) == "mcp").then_some(cid));
                    return None;
                }
            }
            if e.busy() {
                // a new instruction while working is a correction or a change of plan: stop at
                // once and do the new one, knowing what the old one did (v1.0)
                e.redirect(text, connector);
                return None;
            }
            e.dispatch_run(&text, connector)
        }
        "warm" => {
            // the user opened the bar / started talking or typing: the agent gets ready
            connectors::session::intent(&e.arc());
            None
        }
        // v1.9: the words so far: what is complete of them is done while the user goes on
        "words" => {
            let text = msg.get("task").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !text.is_empty() {
                e.words(text);
            }
            None
        }
        // v1.6: the words stand still and sound like a whole instruction (it is not confirmed yet)
        "early" => {
            let text = msg.get("task").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if text.is_empty() || e.running() {
                return None;
            }
            Some(e.early(&text, crate::util::truthy(msg.get("start"))))
        }
        // … and it was none, or something else became of it
        "early_off" => {
            e.early_off();
            e.lead_off();
            None
        }
        // the user has begun to speak
        "prepare" => {
            e.prepare();
            None
        }
        // how long the way from the last word to the task was (for the log)
        "spoken" => {
            log::info!("spoken: {}", msg.get("note").and_then(|v| v.as_str()).unwrap_or("").chars().take(300).collect::<String>());
            None
        }
        "select_connector" => {
            let cid = msg.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let conns = e.refresh_connectors(true);
            if !conns.iter().any(|c| c.id == cid) {
                return error("unknown_connector", e.m(&format!("unknown connector: {cid}"), &format!("bilinmeyen bağlayıcı: {cid}")));
            }
            *e.connector_id.lock() = cid.clone();
            e.apply_settings(&json!({"agent.connector": cid}));
            e.emit_hello();
            connectors::session::reset(&e.arc());
            None
        }
        "list_models" | "get_usage" => {
            let cid = msg.get("connector").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let e2 = e.arc();
            let usage = t == "get_usage";
            e.spawn(async move {
                if usage {
                    let v = connectors::agents::usage(&e2, &cid).await;
                    e2.emit("usage", v);
                } else {
                    let force = msg.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                    let v = connectors::agents::models(&e2, &cid, force).await;
                    e2.emit("models", v);
                }
            });
            None
        }
        "select_model" => {
            let cid = msg.get("connector").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let model = msg.get("model").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if connectors::CliKind::from_id(&cid).is_none() {
                return error("unknown_connector", e.m(&format!("unknown connector: {cid}"), &format!("bilinmeyen bağlayıcı: {cid}")));
            }
            let mut models = e.prefs.lock().models.clone();
            models.insert(cid.clone(), if model.is_empty() { "default".into() } else { model });
            e.apply_settings(&json!({"agent.models": models}));
            e.emit_hello();
            connectors::session::reset(&e.arc());
            let e2 = e.arc();
            e.spawn(async move {
                let v = connectors::agents::models(&e2, &cid, false).await;
                e2.emit("models", v);
            });
            None
        }
        "test_connector" => {
            let cid = msg.get("connector").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let e2 = e.arc();
            e.spawn(async move { connectors::agents::test(&e2, &cid).await });
            None
        }
        "setup_connector" => {
            let cid = msg.get("connector").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let action = msg.get("action").and_then(|v| v.as_str()).unwrap_or("login").to_string();
            let v = connectors::agents::setup(e, &cid, &action);
            e.emit("connector_setup", v);
            None
        }
        "storage" | "storage_clean" => {
            let e2 = e.arc();
            let clean = t == "storage_clean";
            e.spawn(async move {
                let r = tokio::task::spawn_blocking(move || {
                    let done = clean.then(|| e2.storage_clean(std::time::Duration::ZERO, true));
                    let mut v = e2.storage();
                    if let Some(d) = done {
                        v["removed"] = json!({"conversations": d.conversations, "bytes": d.bytes});
                    }
                    e2.emit("storage", v);
                })
                .await;
                if let Err(err) = r {
                    log::warn!("storage: {err}");
                }
            });
            None
        }
        // v1.5
        "shot" => {
            let area = if msg["of"] == "window" { crate::shots::Area::Window } else { crate::shots::Area::Screen };
            let e2 = e.arc();
            e.spawn(async move {
                if let Err(err) = e2.take_shot(area).await {
                    e2.emit("error", json!({"message": err, "code": "shot_failed"}));
                }
            });
            None
        }
        "shot_open" => {
            let id = crate::util::int(msg.get("id")).unwrap_or(0).max(0) as usize;
            let folder = msg["what"] == "folder";
            let e2 = e.arc();
            e.spawn(async move {
                e2.shot_open(id, folder).await;
            });
            None
        }
        "stop" => {
            let r = e.m("stopped from the panel", "panelden durduruldu");
            e.stop(&r);
            None
        }
        "resume" => {
            e.control.resume();
            None
        }
        // the page reads the answer with a voice of this computer: how far it is
        "say_event" => {
            e.voice_event(&msg);
            None
        }
        // phase 1: the skills in the settings, and the user's own folder of them
        "skills" => {
            let mut v = crate::skills::listing(&e.data_dir, e.os());
            v["type"] = json!("skills");
            Some(v)
        }
        "skills_open" => match crate::skills::make_folder(&e.data_dir, e.os()) {
            Ok(dir) => {
                let b = e.backend.clone();
                let _ = tokio::task::spawn_blocking(move || b.shell_open(&dir.to_string_lossy())).await;
                None
            }
            Err(err) => {
                log::warn!("skills: could not make the folder: {err}");
                None
            }
        },
        // phase 1.4: the notes in the settings
        "brain" => {
            let e = e.arc();
            tokio::task::spawn_blocking(move || e.brain_state()).await.ok()
        }
        "brain_open" => {
            let _ = e.brain_do("open", "", "").await;
            None
        }
        "brain_use" => {
            let dir = msg.get("folder").and_then(|f| f.as_str()).unwrap_or("").trim().trim_matches('"').to_string();
            if !dir.is_empty() && !crate::brain::usable(&dir) {
                return error("brain_folder", e.say("That folder cannot be used. It has to exist, and be neither a whole drive nor your home folder.", "Bu klasör kullanılamaz. Var olmalı; bütün bir disk ya da kullanıcı klasörünün kendisi olamaz."));
            }
            e.apply_settings(&json!({"brain.folder": dir}));
            e.emit_hello();
            let e = e.arc();
            tokio::task::spawn_blocking(move || e.brain_state()).await.ok()
        }
        "answer" => {
            // v1.2: the answer to the agent's `ask` question (typed, spoken or a chip)
            if let Some(tx) = e.ask_tx.lock().take() {
                let t = msg.get("text").map(crate::util::as_text).unwrap_or_default();
                let _ = tx.send(t);
                return None;
            }
            if e.busy() {
                return info("cli_no_followup", e.m(
                    "This connector can't take extra messages while it runs; give a new task when it is done.",
                    "Bu bağlayıcı çalışırken ek mesaj alamıyor; görev bitince yeni görev ver.",
                ));
            }
            None
        }
        "new_chat" => info("new_chat", e.m("New chat started.", "Yeni sohbet başlatıldı.")),
        "settings" => {
            let changed = e.apply_settings(msg.get("values").unwrap_or(&json!({})));
            e.emit_hello();
            if changed {
                info("settings_saved", e.m("Settings saved.", "Ayarlar kaydedildi."))
            } else {
                None
            }
        }
        "confirm_reply" => {
            let id = msg.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let allow = crate::util::truthy(msg.get("allow"));
            let always = crate::util::truthy(msg.get("always"));
            e.confirm_reply(id, allow, always);
            None
        }
        "get_state" => {
            if crate::util::truthy(msg.get("refresh")) {
                let ee = e.arc();
                let _ = tokio::task::spawn_blocking(move || {
                    ee.refresh_connectors(true);
                })
                .await;
            }
            Some(e.hello())
        }
        "connect_client" => {
            let client = msg.get("client").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let exe = e.exe_path.clone();
            let c2 = client.clone();
            let r = tokio::task::spawn_blocking(move || clients::write(&c2, &exe)).await;
            let ev = match r {
                Ok(Ok(path)) => json!({"client": client, "ok": true, "code": "connected", "path": path.to_string_lossy(),
                    "detail": "Saved. Restart the client or refresh its MCP servers."}),
                Ok(Err(err)) => {
                    let full = format!("{err:#}");
                    let code = if full.contains("could not be parsed") {
                        "config_unparseable"
                    } else if full.contains("unknown client") {
                        "unknown_client"
                    } else {
                        "write_failed"
                    };
                    let line = full.lines().next().unwrap_or("").chars().take(240).collect::<String>();
                    json!({"client": client, "ok": false, "code": code, "path": "", "detail": line})
                }
                Err(err) => json!({"client": client, "ok": false, "code": "write_failed", "path": "", "detail": err.to_string()}),
            };
            e.emit("connect_result", ev);
            e.emit_hello();
            None
        }
        "live_start" | "dictate_start" | "voice_typing" => info("not_available", e.m(
            "Hold the mic button (or the push-to-talk key) and speak; release to send.",
            "Mikrofon düğmesini (ya da bas-konuş tuşunu) basılı tutup konuş; bırakınca gönderilir.",
        )),
        "live_stop" | "dictate_stop" | "compact" => None,
        _ => None,
    }
}

impl Engine {
    pub(crate) fn emit_hello(&self) {
        let h = self.hello();
        if let Value::Object(mut m) = h {
            m.remove("type");
            self.emit("hello", Value::Object(m));
        }
    }

    /// Apply validated settings, persist them; returns whether anything changed.
    pub(crate) fn apply_settings(&self, values: &Value) -> bool {
        let ch = validate(values);
        if ch.is_empty() {
            return false;
        }
        let p = {
            let mut p = self.prefs.lock();
            p.apply(&ch);
            p.clone()
        };
        {
            let mut s = self.safety.lock();
            s.level = p.safety_level.clone();
            s.lang = p.lang.clone();
        }
        if let Some(c) = ch.get("agent.connector").and_then(|v| v.as_str()) {
            *self.connector_id.lock() = c.to_string();
        }
        if !p.cursor {
            self.overlay.hide_cursor();
        }
        if ch.contains_key("input.ghost") {
            self.backend.set_ghost(p.ghost);
        }
        if ch.contains_key("agent.warm") {
            connectors::session::reset(&self.arc());
        }
        if let Err(err) = p.save(&self.data_dir) {
            log::warn!("could not save prefs: {err}");
        }
        true
    }

    /// An instant command ("Opera'yı aç", "instagrama gir", "mesajlara tıkla", "sesi kıs"): done on
    /// the screen by phase itself, with the same run_start / run_end events as an agent run. When
    /// it cannot be done (nothing by that name on the screen, a step failed) the agent takes over.
    pub(crate) fn start_quick_run(&self, q: Vec<crate::quick::Quick>, task: &str, fallback: Option<String>) {
        use crate::quickrun::QErr;
        self.cli_running.store(true, Ordering::SeqCst);
        self.overlay.fx(phase_types::Fx::ClearNotes);
        let e = self.arc();
        let task = task.to_string();
        self.spawn(async move {
            let t0 = std::time::Instant::now();
            // v1.9: the first steps may have been done while the user was speaking
            let (n, led, stopped) = e.lead_end(&task, &q).await;
            let all = q;
            let q = all[n..].to_vec();
            e.emit("run_start", json!({"task": task, "provider": "phase", "model": "", "connector": "phase", "kind": "quick", "label": "phase"}));
            {
                let mut r = e.recent.lock();
                r.begin(&task);
                r.adopt(led);
            }
            let r = match all.last() {
                _ if stopped => Err(QErr::Stopped),
                _ if q.first().is_some_and(|f| e.lead_miss.lock().as_ref() == Some(f)) => {
                    e.lead_miss.lock().take();
                    Err(QErr::NotFound("what it needs".into()))
                }
                Some(l) if q.is_empty() => Ok(crate::quick::summary(l, &e.lang())),
                _ => e.quick_exec(&all, &task, n).await,
            };
            match &r {
                Ok(s) => e.recent.lock().end(s),
                Err(_) => e.recent.lock().end("stopped"),
            }
            let ms = t0.elapsed().as_millis() as u64;
            let why = match r {
                Ok(summary) => {
                    log::info!("quick: {task:?} → {q:?} in {ms} ms");
                    e.cli_running.store(false, Ordering::SeqCst);
                    e.emit_run_end(json!({"status": "done", "code": "done", "summary": summary, "steps": 1, "ok": true,
                                             "duration_ms": ms, "connector": "phase"}));
                    return;
                }
                Err(QErr::Stopped) => {
                    log::info!("quick: {task:?} stopped by the user after {ms} ms");
                    e.cli_running.store(false, Ordering::SeqCst);
                    e.emit_run_end(json!({"status": "stopped", "code": "stopped_by_user", "summary": "", "steps": 0, "ok": false,
                                             "duration_ms": ms, "connector": "phase"}));
                    return;
                }
                Err(QErr::NotFound(n)) => format!("nothing named {n:?} on the screen"),
                Err(QErr::Failed(w)) => w,
            };
            log::info!("quick: {task:?} → {q:?}: {why} after {ms} ms; handing the task to the agent");
            match fallback {
                Some(cid) => crate::connectors::run(&e, &cid, &task).await,
                None => {
                    e.cli_running.store(false, Ordering::SeqCst);
                    let msg = e.m(&format!("Could not do it: {why}"), &format!("Yapılamadı: {why}"));
                    e.emit("error", json!({"message": msg, "code": "quick_failed"}));
                    e.emit_run_end(json!({"status": "error", "code": "quick_failed", "summary": msg, "steps": 0, "ok": false, "connector": "phase"}));
                }
            }
        });
    }

    /// Start a task: an instant command when it is one, else the agent. Returns an error for
    /// the UI when there is nothing to run it with.
    pub(crate) fn dispatch_run(&self, text: &str, connector: Option<String>) -> Option<Value> {
        let e = self;
        // the user's own command: do what they wrote for it (v1.4)
        let own = crate::instant::own_command(text, &e.prefs.lock().commands).map(str::to_string);
        if let Some(d) = &own {
            log::info!("own command: {text:?} → {:?}", d.chars().take(80).collect::<String>());
        }
        let text = own.as_deref().unwrap_or(text);
        *e.job.lock() = crate::Job::default();
        let conns = e.connectors_cached();
        let mut cid = connector.unwrap_or_else(|| e.current_connector(&conns));
        if cid == "gemini-cli" {
            // the UI may still say Gemini CLI; it cannot sign in any more (see pick_connector)
            let fresh = e.refresh_connectors(false);
            let gemini_key = std::env::var_os("GEMINI_API_KEY").is_some() || std::env::var_os("GOOGLE_API_KEY").is_some();
            let to = connectors::pick_connector(&cid, &fresh, gemini_key);
            if to != cid {
                cid = to;
                *e.connector_id.lock() = cid.clone();
                e.apply_settings(&json!({"agent.connector": cid}));
                e.emit_hello();
            }
        }
        let quick_on = e.prefs.lock().quick;
        if quick_on {
            if let Some(steps) = e.plan_all(text) {
                e.early_off();
                let fallback = (kind_of(&cid) == "mcp").then(|| cid.clone());
                e.start_quick_run(steps, text, fallback);
                return None;
            }
        }
        if kind_of(&cid) != "mcp" {
            return error("connector_unavailable", e.m(
                &format!("'{cid}' is not available in this version. Pick Antigravity, Claude, Codex or Gemini."),
                &format!("'{cid}' bu sürümde yok. Antigravity, Claude, Codex ya da Gemini seç."),
            ));
        }
        // v1.4: the app or site it is about comes up while nobody has to think about it (v1.9: it may
        // have come up while the user was speaking)
        if quick_on && !e.led() && !text.trim_end().ends_with('?') {
            let idx = e.app_index();
            let b = e.backend.clone();
            if let Some(q) = crate::quick::prelude(text, &idx, &|s| b.has_url_handler(s)) {
                e.early_off();
                e.cli_running.store(true, Ordering::SeqCst);
                e.recent.lock().begin(text);
                e.emit("run_start", json!({"task": text, "provider": "phase", "model": "", "connector": "phase", "kind": "quick", "label": "phase"}));
                let (e2, task, cid) = (e.arc(), text.to_string(), cid.clone());
                e.spawn(async move {
                    let t0 = std::time::Instant::now();
                    let r = e2.quick_prelude(&q, &task).await;
                    log::info!("prelude: {q:?} → {} in {} ms; the agent goes on", if r.is_ok() { "ok" } else { "failed" }, t0.elapsed().as_millis());
                    if matches!(r, Err(crate::quickrun::QErr::Stopped)) || e2.control.stopped() {
                        e2.recent.lock().end("stopped");
                        e2.cli_running.store(false, Ordering::SeqCst);
                        e2.emit_run_end(json!({"status": "stopped", "code": "stopped_by_user", "summary": "", "steps": 0, "ok": false, "connector": "phase"}));
                        return;
                    }
                    crate::connectors::run(&e2, &cid, &task).await;
                });
                return None;
            }
        }
        // v1.6: the agent is at it already
        let early = e.head_start.lock().clone().filter(|i| i.open());
        if let Some(i) = early {
            if cid == "antigravity-cli" && !(i.better_fresh(text) && connectors::session::another_ready(e)) {
                connectors::confirm(&e.arc(), &cid, text, i);
                return None;
            }
            log::info!("early: the sentence became another one; starting over");
            e.early_off();
        }
        e.start_connector_run(&cid, text);
        None
    }

    /// What `text` would be done with, before it is confirmed: `kind` "quick" (phase does it
    /// itself; `hold` = ms the words have to stand still before that may happen without waiting for
    /// the recognizer's last word, 0 = it has to be waited for) | "agent" (with `start`, the agent
    /// begins now; nothing is done on the screen before the task is given).
    pub(crate) fn early(&self, text: &str, start: bool) -> Value {
        let own = crate::instant::own_command(text, &self.prefs.lock().commands).is_some();
        let quick_on = self.prefs.lock().quick;
        let say = |kind: &str, hold: u64| json!({"type": "early_plan", "task": text, "kind": kind, "hold": hold});
        if own {
            return say("own", 0);
        }
        if quick_on {
            if let Some(steps) = self.plan_all(text) {
                return say("quick", crate::quick::patience(&steps));
            }
            // "note that Spotify …": nothing of it is done before the last word
            if crate::brain::begins(text) {
                return say("quick", 0);
            }
            let idx = self.app_index();
            let b = self.backend.clone();
            if let Some(q) = crate::quick::prelude(text, &idx, &|s| b.has_url_handler(s)).filter(|_| !text.trim_end().ends_with('?')) {
                // it begins with bringing that app up: now (v1.9), and the agent gets the task as
                // soon as it is there; what the agent does waits at the gate
                let agy = self.named.load(Ordering::SeqCst) && self.current_connector(&self.connectors_cached()) == "antigravity-cli";
                if !agy {
                    return say("quick", 650);
                }
                if !self.led() {
                    self.lead_go(vec![q], text);
                }
            }
        }
        let open = self.head_start.lock().clone().filter(|i| i.open());
        if let Some(i) = open {
            i.grow(text);
        } else if start {
            let conns = self.connectors_cached();
            let cid = self.current_connector(&conns);
            if !connectors::early(&self.arc(), &cid, text) {
                self.prepare();
            }
        } else {
            self.prepare();
        }
        say("agent", 0)
    }

    /// A head start nobody needs any more: its session is free again in a moment.
    pub(crate) fn early_off(&self) {
        if let Some(i) = self.head_start.lock().take() {
            if i.open() {
                i.cancel();
            }
        }
    }

    /// The steps of `whole` behind those that have just been done.
    fn chain_rest(&self, whole: &str) -> Option<Vec<crate::quick::Quick>> {
        let done = self.chain_done.lock().take().filter(|d| d.1.elapsed() < std::time::Duration::from_secs(4))?.0;
        let steps = self.plan_all(whole)?;
        (steps.len() > done.len() && steps[..done.len()] == done[..]).then(|| steps[done.len()..].to_vec())
    }

    /// v1.9: the running chain of instant steps goes on: the new ones are put behind it.
    fn chain_on(&self, whole: &str) -> bool {
        if self.chain.lock().is_none() {
            return false;
        }
        let Some(steps) = self.plan_all(whole) else { return false };
        let mut c = self.chain.lock();
        let Some((now, more)) = c.as_mut() else { return false };
        if steps.len() <= now.len() || steps[..now.len()] != now[..] {
            return false;
        }
        log::info!("run: {} more step(s) behind the running ones", steps.len() - now.len());
        more.extend_from_slice(&steps[now.len()..]);
        *now = steps;
        *self.task.lock() = whole.to_string();
        true
    }

    /// The running instruction goes on, and nothing has been done for it yet.
    fn amend(&self, whole: &str) -> bool {
        let i = self.intakes.lock().values().find(|i| i.committed() && !i.acted() && !i.handle.stopping()).cloned();
        let ok = i.is_some_and(|i| i.grow(whole));
        if ok {
            log::info!("run: nothing was done yet; the agent gets the whole sentence at its first action");
            *self.task.lock() = whole.to_string();
        }
        ok
    }

    /// A new instruction while a task runs: stop it now (mid-typing too) and run the new one;
    /// the old run's end is not shown, the agent gets what it did as context (v1.0).
    pub(crate) fn redirect(&self, text: String, connector: Option<String>) {
        log::info!("redirect: {:?} while a task runs → stopping it", text.chars().take(80).collect::<String>());
        {
            let mut r = self.recent.lock();
            r.interrupted = r.task.trim() != text.trim();
        }
        self.redirecting.store(true, Ordering::SeqCst);
        self.stop(&self.m("replaced by a new instruction", "yeni talimatla değiştirildi"));
        let e = self.arc();
        self.spawn(async move {
            let t0 = std::time::Instant::now();
            while e.busy() && t0.elapsed() < std::time::Duration::from_secs(6) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            if e.busy() {
                log::warn!("redirect: the old run did not end in 6 s; starting the new one anyway");
                e.cli_running.store(false, Ordering::SeqCst);
            }
            e.redirecting.store(false, Ordering::SeqCst);
            e.control.reset();
            log::info!("redirect: old run ended in {} ms", t0.elapsed().as_millis());
            if let Some(err) = e.dispatch_run(&text, connector) {
                if let Value::Object(mut m) = err {
                    let ty = m.remove("type").and_then(|t| t.as_str().map(String::from)).unwrap_or_else(|| "error".into());
                    e.emit(&ty, Value::Object(m));
                }
            }
        });
    }

    /// Start a CLI connector run in the background.
    pub(crate) fn start_connector_run(&self, cid: &str, task: &str) {
        self.cli_running.store(true, Ordering::SeqCst);
        let e = self.arc();
        let (cid, task) = (cid.to_string(), task.to_string());
        self.spawn(async move {
            connectors::run(&e, &cid, &task).await;
        });
    }
}
