//! MCP server: Antigravity, Claude Code/Desktop, Gemini CLI, Cursor, Codex … all connect here.
//!
//! A small, exact implementation of the MCP JSON-RPC subset phase needs (initialize, ping,
//! tools/list, tools/call + empty resources/prompts lists) over newline-delimited JSON on any
//! byte stream. Hand-written, Gemini-safe tool schemas (copied verbatim from the v0.3 server) —
//! no anyOf/oneOf/$ref/null/title/default/additionalProperties, every object has properties,
//! every array has items, and no outputSchema.

use crate::actions::coerce_actions;
use crate::elements::{find_elements, format_element};
use crate::exec::{results_text, BatchCtx};
use crate::os::Os;
use crate::{util, Engine, VERSION};
use base64::Engine as _;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

pub const INSTRUCTIONS: &str = include_str!("mcp_instructions.txt");
const TOOLS_JSON: &str = include_str!("mcp_tools.json");
/// v1.3: did the last action of a batch click a guessed point without any effect?
fn missed(results: &[Value]) -> bool {
    let Some(r) = results.iter().rev().find(|r| r["type"] != "done" && r["type"] != "answer" && r["type"] != "draw" && r["type"] != "dock" && r["type"] != "rest" && r["type"] != "capture") else { return false };
    let still = r["status"] == "ok" && r["changed"] == false && r["touched"] == false;
    // v1.4: a drag that moved nothing never is the end of the task, however well it was aimed
    still && ((r["kind"] == "click" && r["sure"] == false) || r["kind"] == "drag")
}

/// The numbers in `done`'s `did` (a list, or "1,2,3").
fn did_of(a: &Value) -> Option<Vec<usize>> {
    let v = a.get("did").or_else(|| a.get("parts")).filter(|v| !v.is_null())?;
    if let Some(l) = v.as_array() {
        return Some(l.iter().filter_map(|n| util::int(Some(n))).filter(|n| *n > 0).map(|n| n as usize).collect());
    }
    Some(util::as_text(v).split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect())
}

/// v1.2: what a tool call from a replaced task gets back
const STALE: &str = "This task was replaced by a newer instruction from the user. Do not call any more tools; reply with the single word: ok";
/// phase 1: mouse and keyboard untouched for this long: the user has let go
const HANDS_OFF_MS: u64 = 1600;
const HANDS_ON: &str = "The user is using the mouse and the keyboard right now, nothing was done. The task is NOT over: send the same `act` again, it waits until they let go.";
pub const LATEST_PROTOCOL: &str = "2025-06-18";

tokio::task_local! {
    /// v1.6: the warm session whose connection a call came in on
    static FROM: Option<u64>;
}

fn from_session() -> Option<u64> {
    FROM.try_with(|f| *f).ok().flatten()
}

/// `tools/list` payload (name, description, inputSchema, annotations).
pub fn tools() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(TOOLS_JSON).expect("embedded mcp_tools.json"))
}

/// [`tools`] in the words of the desktop they work on.
pub fn tools_on(os: Os) -> Value {
    fn walk(v: &mut Value, os: Os) {
        match v {
            Value::String(s) => *s = os.text(s),
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, os)),
            Value::Object(o) => o.values_mut().for_each(|x| walk(x, os)),
            _ => {}
        }
    }
    let mut t = tools().clone();
    if !os.windows() {
        walk(&mut t, os);
    }
    t
}

/// Keys allowed anywhere in a tool input schema (Gemini / Antigravity reject the rest).
pub const ALLOWED_SCHEMA_KEYS: [&str; 6] = ["type", "description", "properties", "required", "items", "enum"];

/// Lint a schema; returns the list of problems (empty = Gemini-safe).
pub fn lint_schema(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => {
            for (k, val) in o {
                if !ALLOWED_SCHEMA_KEYS.contains(&k.as_str()) {
                    out.push(format!("{path}: forbidden key '{k}'"));
                }
                if k == "type" && (val == "null" || val.as_array().is_some()) {
                    out.push(format!("{path}: type must be a single non-null string"));
                }
                if k == "properties" {
                    if let Value::Object(props) = val {
                        for (pk, pv) in props {
                            lint_schema(pv, &format!("{path}.properties.{pk}"), out);
                        }
                    }
                } else if k == "items" {
                    lint_schema(val, &format!("{path}.items"), out);
                }
            }
            if o.get("type").and_then(|t| t.as_str()) == Some("object") {
                let empty = o.get("properties").and_then(|p| p.as_object()).map(|p| p.is_empty()).unwrap_or(true);
                if empty {
                    out.push(format!("{path}: object without properties"));
                }
            }
            if o.get("type").and_then(|t| t.as_str()) == Some("array") && !o.contains_key("items") {
                out.push(format!("{path}: array without items"));
            }
        }
        _ => out.push(format!("{path}: schema is not an object")),
    }
}

fn text(t: impl Into<String>) -> Value {
    json!({"type": "text", "text": t.into()})
}

fn image(jpeg: &[u8]) -> Value {
    json!({"type": "image", "data": base64::engine::general_purpose::STANDARD.encode(jpeg), "mimeType": "image/jpeg"})
}

fn arg_i64(args: &Value, k: &str) -> Option<i64> {
    util::int(args.get(k))
}
fn arg_f64(args: &Value, k: &str) -> Option<f64> {
    util::num(args.get(k))
}
fn arg_bool(args: &Value, k: &str, default: bool) -> bool {
    match args.get(k) {
        None | Some(Value::Null) => default,
        v => util::truthy(v),
    }
}
fn arg_str(args: &Value, k: &str, default: &str) -> String {
    args.get(k).and_then(|v| v.as_str()).map(String::from).unwrap_or_else(|| default.to_string())
}

/// The elements inside the front window.
fn own_elements(s: &crate::elements::Snap) -> Vec<&crate::elements::El> {
    let Some(w) = s.windows.iter().find(|w| w.foreground) else { return vec![] };
    s.elements
        .iter()
        .filter(|e| {
            let (x, y) = e.center();
            e.role != "icon" && w.rect.contains(x, y)
        })
        .collect()
}

fn same_list(a: &crate::elements::Snap, b: &crate::elements::Snap) -> bool {
    let (a, b) = (own_elements(a), own_elements(b));
    a.len() >= 12 && a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| x.name == y.name && x.bbox == y.bbox)
}

/// An app whose list shows all of it (Spotify, Discord, Settings) — not a browser: what matters on
/// a page may be its pictures.
fn list_is_whole(s: &crate::elements::Snap) -> bool {
    s.windows.iter().find(|w| w.foreground).is_some_and(|w| !crate::quickrun::is_browser(w) && !w.process.to_lowercase().starts_with("photos")) && own_elements(s).len() >= 24
}

impl Engine {
    /// observe → content blocks (text + image), with the UI thumbnail event when attached.
    async fn mcp_view(&self, mode: &str, max_elements: Option<usize>, allow_unchanged: bool, after_act: bool) -> Vec<Value> {
        if self.external_touch() {
            // give the shell a moment to apply WDA_EXCLUDEFROMCAPTURE to the bar before capturing
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        let was = if after_act { self.last_obs.lock().clone() } else { None };
        let mut obs = self.observe(mode, max_elements, allow_unchanged, self.ui_attached).await;
        // v2.0: the picture is another one, the list still the old one: web apps tell UI Automation
        // about a new page a moment after they have drawn it
        if let Some(was) = &was {
            for _ in 0..3 {
                let drawn = match (&was.fp, &obs.fp) {
                    (Some(a), Some(b)) => self.changed_in(a, b, None),
                    _ => 0,
                };
                if drawn < 1500 || !same_list(&was.snap, &obs.snap) {
                    break;
                }
                log::info!("view: the page has changed ({drawn} blocks), its list has not yet");
                tokio::time::sleep(Duration::from_millis(130)).await;
                obs = self.observe(mode, max_elements, allow_unchanged, self.ui_attached).await;
            }
        }
        if self.ui_attached {
            if let Some(th) = &obs.thumb {
                self.emit(
                    "observation",
                    json!({"window": obs.snap.active_window, "elements": obs.snap.elements.len(),
                           "unchanged": obs.unchanged,
                           "thumb": base64::engine::general_purpose::STANDARD.encode(th)}),
                );
            }
        }
        let mut body = obs.text_part("");
        let mut blind = false;
        if mode != "vision" {
            // a web page / game / Blender that UI Automation cannot see into: its text by OCR
            if let Some(o) = self.ocr_brief(&obs).await {
                body.push('\n');
                body.push_str(&o);
                blind = true;
            }
        }
        // what moves by itself is learned while the model reads this (v1.3)
        self.watch_motion();
        if self.file_shots.load(Ordering::SeqCst) {
            // v1.3: Antigravity cannot see an attached picture, it opens files. Name a fresh one in
            // every view: without it the model re-read the picture from before its click, or spent
            // a turn on `observe` to get one
            // v2.0: … but not where the list says it all: Hydrogen and Helium open it all the same,
            // and that is a turn and a picture to read (4.7 s in Spotify)
            let whole = after_act && !blind && list_is_whole(&obs.snap);
            if whole {
                body.push_str("\n(This list is the whole window: go on from it. `observe` brings a picture if you cannot do without one.)");
            } else if !obs.unchanged {
                if let Some(path) = self.save_shot(&obs) {
                    body.push_str(&format!(
                        "\nScreenshot of this view, ids drawn on it ({}): {path}",
                        if blind { "open it with read_file if you need an icon or a picture" } else { "the list above is enough; open it with read_file only for a picture or a colour" }
                    ));
                }
            }
            return vec![text(body)];
        }
        // v1.2: after `act` the picture only comes when the lists cannot show the window (each
        // picture costs the agent a read_file step, 2–3 s); `observe` always brings it
        let with_image = !after_act || blind || mode == "vision";
        if !with_image && obs.image.is_some() && !obs.unchanged {
            body.push_str("\n(No screenshot this time — the elements above show the window. If you must see it, call observe {\"mode\":\"hybrid\"}.)");
        }
        let mut out = vec![text(body)];
        if let Some(img) = &obs.image {
            if !obs.unchanged && with_image {
                out.push(image(img));
            }
        }
        out
    }

    /// If the user stopped / took over: ask before continuing (UI card or message box).
    async fn ensure_control(&self) -> Option<String> {
        let c = &self.control;
        if !(c.stopped() || c.paused()) {
            return None;
        }
        let reason = c.reason();
        if self.external_run.load(Ordering::SeqCst) {
            if c.paused() && !c.stopped() {
                self.emit("paused", json!({"reason": reason}));
                // v1.2: never hold the act lock for minutes (a newer task's calls queue behind it)
                if self.hands_off(Duration::from_secs(40)).await {
                    return None;
                }
                if !c.stopped() {
                    return Some(HANDS_ON.into());
                }
            }
            let r = if reason.is_empty() { "took control".to_string() } else { reason };
            return Some(format!("The user stopped the agent ({r}). Stop now and report what was done."));
        }
        let why = if reason.is_empty() { self.m("the user took control", "kullanıcı kontrolü aldı") } else { reason.clone() };
        let label = self.m("Give control back to the agent?", "Bilgisayarın kontrolü tekrar ajana verilsin mi?");
        let r = self.m(&format!("The agent was stopped ({why})."), &format!("Ajan durdurulmuştu ({why})."));
        if !self.confirm(&label, &r, None, None).await {
            return Some(format!(
                "The user has control ({why}) and did not allow continuing. Ask the user in chat before trying again."
            ));
        }
        c.reset();
        None
    }

    /// phase 1: the user's hand on the mouse used to end the whole task ("ask the user before
    /// continuing"). It only pauses it: when mouse and keyboard have been let go for a moment
    /// (or "Devam et" is pressed) phase goes on by itself. False: still in use, or stopped.
    async fn hands_off(&self, most: Duration) -> bool {
        let t0 = Instant::now();
        while t0.elapsed() < most {
            if self.control.wait_resumed(Duration::from_millis(150)).await {
                return true;
            }
            if self.control.stopped() {
                return false;
            }
            let idle = self.backend.idle_ms().unwrap_or(t0.elapsed().as_millis() as u64);
            if idle >= HANDS_OFF_MS {
                log::info!("control: the user has let go for {idle} ms, going on");
                self.control.resume();
                return true;
            }
        }
        false
    }

    /// v1.6: may this call go ahead? Its session's instruction may still be on the user's lips,
    /// may have grown, or may not exist (any more). Some = the answer instead.
    async fn at_gate(&self, name: &str) -> Option<String> {
        use crate::connectors::intake::{told_text, Gate, CANCELLED};
        let from = from_session();
        let i = {
            let m = self.intakes.lock();
            match from {
                Some(s) => m.get(&s).cloned(),
                // an agy that does not pass the session on: with one task under way it is that one
                None if m.len() == 1 && self.ext_idle() => m.values().next().cloned(),
                None => None,
            }
        };
        let Some(i) = i else {
            return from.is_some().then(|| {
                log::info!("{name}: refused, its session has no task");
                "There is no task: the last one is finished. Do not call any tools; reply with the single word: ok".to_string()
            });
        };
        match i.gate(name == "act").await {
            Gate::Go => None,
            Gate::Tell(want) => {
                log::info!("early: the instruction has grown, the agent is told: {:?}", want.chars().take(120).collect::<String>());
                if i.committed() {
                    let goal = self.goal_set(&want);
                    *self.job.lock() = crate::Job { parts: crate::parts::split(&want), goal, ..Default::default() };
                }
                Some(told_text(&want))
            }
            Gate::Cancelled => Some(CANCELLED.into()),
        }
    }

    async fn tool_act(&self, args: &Value) -> Vec<Value> {
        let actions = coerce_actions(args.get("actions"));
        if actions.is_empty() {
            return vec![text("No actions given. `actions` must be a list of objects like {\"type\": \"click\", \"id\": 3}.")];
        }
        let observe_after = arg_bool(args, "observe_after", true);
        let mode = arg_str(args, "mode", "hybrid");
        if !self.external_run.load(Ordering::SeqCst) && self.draining.load(Ordering::SeqCst) > 0 && !self.busy() {
            // a warm session's closing turn after `done` (v1.1): nothing more on the screen
            return vec![text("The task is already finished. Do not call any tools; reply with the single word: ok")];
        }
        // v1.2: a call that began before a newer instruction / a stop is stale — it must not
        // run (1.1 let one wait for the lock and then type into the next task's screen)
        let gen = self.gen();
        let ext0 = self.external_run.load(Ordering::SeqCst);
        let t_lock = Instant::now();
        let guard = self.act_lock.lock().await;
        let waited = t_lock.elapsed().as_millis();
        if waited > 400 {
            log::info!("act: waited {waited} ms for the previous act");
        }
        if ext0 && self.gen() != gen {
            log::info!("act: refused a stale call (a newer instruction replaced its task)");
            return vec![text(STALE)];
        }
        if let Some(blocked) = self.ensure_control().await {
            return vec![text(blocked)];
        }
        if ext0 && self.gen() != gen {
            log::info!("act: refused a stale call after a pause");
            return vec![text(STALE)];
        }
        // phase 1: a pattern that went on while the model was thinking ends here
        let went_on = self.loop_end().await;
        let needs_ids = actions.iter().any(|a| a.get("id").is_some() || a.get("to_id").is_some());
        if self.last_obs.lock().is_none() && needs_ids {
            self.observe("text", None, false, false).await;
        }
        let external = self.external_run.load(Ordering::SeqCst);
        if external {
            self.walk_act();
            self.control.set_active(true);
        } else {
            self.external_activity();
            self.begin(crate::MCP_TASK).await;
        }
        self.motion_pause();
        let mut ctx = BatchCtx::new(self.last_obs.lock().clone());
        let mut note = String::new();
        let mut goes_on = None;
        let mut pictures = Vec::new();
        let kind_of = |a: &Value| a.get("type").or_else(|| a.get("action")).and_then(|t| t.as_str()).unwrap_or("").to_string();
        for (i, raw) in actions.iter().enumerate() {
            // `done` next (cards and drawings in between do not count): its settled view is not needed
            ctx.next_done = external
                && actions[i + 1..].iter().map(|a| kind_of(a)).find(|k| !matches!(k.as_str(), "answer" | "draw" | "highlight" | "dock" | "rest")).is_some_and(|k| matches!(k.as_str(), "done" | "finish"));
            ctx.next_type = actions.get(i + 1).is_some_and(|a| kind_of(a) == "type");
            if external && self.gen() != gen {
                note = "\nSTOPPED: a newer instruction from the user replaced this task. Do not continue.".into();
                break;
            }
            // on-screen answers and drawings ride along in the batch (v0.6.7)
            match raw.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                "dock" => {
                    // v1.4: phase's own bar — the agent could not move it ("Kendi logoma erişemiyorum")
                    let place = arg_str(raw, "place", "default");
                    self.emit("dock", json!({"place": place}));
                    ctx.results.push(json!({"status": "ok", "type": "dock"}));
                    ctx.index += 1;
                    continue;
                }
                "rest" => {
                    // v1.5: "kendini kapat" in a sentence of its own words reached the agent, which
                    // said it had no such power
                    self.emit("rest", json!({}));
                    ctx.results.push(json!({"status": "ok", "type": "rest"}));
                    ctx.index += 1;
                    continue;
                }
                "look" | "zoom" | "magnify" if !ctx.aborted => {
                    // phase 1: one part of the screen, sharp
                    let r = match self.look_at(raw, &ctx).await {
                        Ok((jpg, what)) if self.file_shots.load(Ordering::SeqCst) => match self.save_picture(&jpg) {
                            Some(p) => json!({"status": "ok", "type": "look", "note": format!("{what}: {p} — open it with read_file")}),
                            None => json!({"status": "error", "error": "the picture could not be written"}),
                        },
                        Ok((jpg, what)) => {
                            pictures.push(image(&jpg));
                            json!({"status": "ok", "type": "look", "note": format!("{what}, attached below")})
                        }
                        Err(e) => json!({"status": "error", "error": e}),
                    };
                    ctx.results.push(r);
                    ctx.index += 1;
                    continue;
                }
                "capture" | "save_screenshot" => {
                    let r = self.capture_action(raw, &ctx).await;
                    if r["status"] == "ok" {
                        self.job.lock().steps += 1;
                    }
                    ctx.results.push(r);
                    ctx.index += 1;
                    continue;
                }
                "repeat" | "loop" if !ctx.aborted => {
                    let r = match self.repeat_action(raw, gen).await {
                        Ok((r, on)) => {
                            goes_on = on;
                            r
                        }
                        Err(i) => {
                            note = self.cut_note(&i).await;
                            break;
                        }
                    };
                    // the steps behind it were written for the screen after it
                    if r["status"] == "error" {
                        ctx.aborted = true;
                        ctx.abort_reason = "the step before it did not happen".into();
                    }
                    ctx.results.push(r);
                    ctx.index += 1;
                    continue;
                }
                "answer" => {
                    let mut a = raw.clone();
                    a["done"] = json!(false);
                    let r = self.tool_answer(&a).await;
                    ctx.results.push(json!({"status": "ok", "type": "answer", "note": r.first().and_then(|v| v["text"].as_str()).unwrap_or("")}));
                    ctx.index += 1;
                    continue;
                }
                "draw" => {
                    let mut a = json!({"shapes": [raw.clone()], "clear": ctx.results.iter().all(|r| r["type"] != "draw")});
                    if let Some(ms) = raw.get("ms") {
                        a["ms"] = ms.clone();
                    }
                    let r = self.tool_draw(&a).await;
                    ctx.results.push(json!({"status": "ok", "type": "draw", "note": r.first().and_then(|v| v["text"].as_str()).unwrap_or("")}));
                    ctx.index += 1;
                    continue;
                }
                _ => {}
            }
            // phase 1: keys in a row (moves in a game): only the last one waits for the screen
            if let (Some(keys), true) = (crate::repeat::plain_key(raw), !ctx.aborted && actions.get(i + 1).and_then(crate::repeat::plain_key).is_some()) {
                let t0 = Instant::now();
                if let Err(i) = self.keys_ahead(&keys).await {
                    note = self.cut_note(&i).await;
                    break;
                }
                self.recent.lock().action(&format!("Key {}", keys[0]));
                self.job.lock().steps += 1;
                ctx.results.push(json!({"status": "ok", "kind": "key", "ms": t0.elapsed().as_millis() as u64}));
                ctx.index += 1;
                continue;
            }
            if let Err(i) = self.run_one(raw, &mut ctx).await {
                note = self.cut_note(&i).await;
                break;
            }
        }
        self.control.set_active(false);
        self.control.arm_escape(30);
        let b = self.backend.clone();
        let _ = self.screen.run(move || {
            b.release_modifiers();
            // ghost mode: a pointer a hover kept goes back to the user
            b.give_back_cursor();
        })
        .await;
        // the batch ended with `done`: in a connector run phase ends the task now (the agent's
        // closing turn would cost several seconds and say the same thing)
        let clean = !ctx.results.iter().any(|r| r["status"] == "error");
        let mut done = ctx.final_action.as_ref().filter(|a| a.kind == "done" && clean).map(|a| a.summary.clone());
        // v1.3: the last click hit a guessed point (x,y / an icon / words) and nothing at all
        // happened: that is a miss, not the end of the task. Once per task the model looks again.
        if external && done.is_some() && note.is_empty() && missed(&ctx.results) && self.done_held.swap(gen, Ordering::SeqCst) != gen {
            log::info!("act: done held back — the last step changed nothing on the screen");
            done = None;
            note = "\nNOT finished yet: the last step changed nothing on the screen, it probably missed. Look at the view below and hit the right thing — or send done again if it really is finished.".into();
        }
        // phase 1: a game, "until …", "until I say stop": is it over?
        if external && done.is_some() && note.is_empty() {
            let over = actions.iter().rev().find(|a| matches!(kind_of(a).as_str(), "done" | "finish")).and_then(crate::goal::over_of);
            if let Some(why) = self.too_early(over).await {
                done = None;
                note = why;
            }
        }
        // v1.5: a long instruction: is every part of it done? Once per task the agent gets its own
        // list back instead of an end ("yarısını yapıyor, yarısını bırakıyor")
        if external && done.is_some() && note.is_empty() {
            let did = actions.iter().rev().find(|a| matches!(kind_of(a).as_str(), "done" | "finish")).and_then(did_of);
            let mut j = self.job.lock();
            if !j.held {
                if let Some(why) = crate::parts::unfinished(&j.parts, did.as_deref(), j.steps) {
                    j.held = true;
                    log::info!("act: done held back — {why}");
                    done = None;
                    note = format!(
                        "\nNOT finished yet ({why}). The instruction was:\n{}\nGo through it part by part and look at the view below: do what is still missing, then send done with `did` = the numbers you carried out. If all of it really is done, just send that done.",
                        crate::parts::numbered(&j.parts)
                    );
                }
            }
        }
        // v1.6: a warm session keeps this call open: its answer is the next task
        let mut held = None;
        if let (Some(summary), true) = (done.clone(), external && note.is_empty()) {
            if let Some(h) = self.cli.lock().clone() {
                log::info!("act: done → ending the run ({:?})", summary.chars().take(80).collect::<String>());
                held = h.session.lock().clone().filter(|s| from_session().is_none_or(|f| f == s.id)).and_then(|s| s.hold().map(|rx| (s, rx)));
                // the answer gets out before the run ends (not needed when the call stays open)
                let wait = if held.is_some() { 0 } else { 120 };
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    h.finish(summary).await;
                });
            }
        }
        let mut body = went_on.unwrap_or_default() + &results_text(&actions, &ctx.results) + &note;
        // v1.2: `ask` in a connector run — the question goes on screen, the answer comes back here
        let asked = ctx.final_action.as_ref().filter(|a| a.kind == "ask" && clean).map(|a| a.question.clone());
        if let (Some(q), true) = (asked, external && note.is_empty()) {
            let options: Vec<String> = actions
                .iter()
                .find(|a| a.get("type").and_then(|t| t.as_str()).is_some_and(|t| t == "ask" || t == "ask_user" || t == "question"))
                .and_then(|a| a.get("options").or_else(|| a.get("choices")))
                .and_then(|o| o.as_array())
                .map(|v| v.iter().map(util::as_text).filter(|t| !t.trim().is_empty()).take(5).collect())
                .unwrap_or_default();
            body += &self.ask_user(&q, &options, gen).await;
            let mut out = vec![text(body)];
            if observe_after {
                out.extend(self.mcp_view(&mode, None, true, true).await);
            }
            return out;
        }
        if done.is_some() && external {
            if let Some((s, rx)) = held {
                drop(guard);
                let t0 = Instant::now();
                if let Some(next) = s.next_task(&self.arc(), rx).await {
                    log::info!("act: the next task goes out as its answer after {:.1} s", t0.elapsed().as_secs_f64());
                    return vec![text(body + &next)];
                }
            }
            // a warm session closes this turn and waits for the next task (v1.1)
            body += "\nThe task is finished. Do not call any more tools. Reply with the single word: ok";
        }
        if arg_bool(args, "trace", false) {
            body += &format!("\n{}", crate::exec::trace_line(&ctx.results));
        }
        let mut out = vec![text(body)];
        out.append(&mut pictures);
        if observe_after && done.is_none() && !note.starts_with("\nSTOPPED") {
            out.extend(self.mcp_view(&mode, None, true, true).await);
        }
        if let (Some((p, n)), true, true) = (goes_on, done.is_none() && note.is_empty(), self.gen() == gen) {
            self.loop_on(p, n, gen);
        }
        out
    }

    /// The batch was cut off: by Esc, or by the user's own hand on the mouse.
    async fn cut_note(&self, i: &crate::control::Interrupted) -> String {
        if i.kind == "stopped" {
            return "\nSTOPPED by the user (Esc). Do not continue; ask the user.".into();
        }
        if self.external_run.load(Ordering::SeqCst) {
            self.emit("paused", json!({"reason": i.reason}));
            if self.hands_off(Duration::from_secs(40)).await {
                return "\nThe user used the mouse or the keyboard for a moment, so the batch was cut off at that step; they have let go again. The task goes on: look at the view below and do the rest right away.".into();
            }
            if !self.control.stopped() {
                return format!("\n{HANDS_ON}");
            }
            return "\nSTOPPED by the user. Do not continue.".into();
        }
        "\nPAUSED: the user took over the mouse/keyboard. Ask the user before continuing.".into()
    }

    /// v1.2: show the agent's question (with answer chips) and wait for the user's answer —
    /// typed, spoken or a chip. The run keeps going with the answer in the tool result.
    async fn ask_user(&self, question: &str, options: &[String], gen: u64) -> String {
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        *self.ask_tx.lock() = Some(tx);
        log::info!("ask: {:?} options {:?}", question.chars().take(80).collect::<String>(), options);
        // the question runs over the screen like an answer does (phase 1: no window for it)
        let say = crate::spoken::plain(question);
        self.emit("ask", json!({"question": question, "options": options, "say": say}));
        let words = if options.is_empty() { say } else { format!("{say}\n{}", options.iter().map(|o| o.trim()).collect::<Vec<_>>().join("  ·  ")) };
        self.show_words(&words, None, 60_000).await;
        // under a minute: an MCP client may give up on a longer tool call
        let r = tokio::time::timeout(Duration::from_secs(55), rx).await;
        let stale = self.gen() != gen;
        self.ask_tx.lock().take();
        self.emit("ask_end", json!({}));
        self.overlay.fx(phase_types::Fx::ClearNotes);
        match r {
            Ok(Ok(a)) if !a.trim().is_empty() && !stale => {
                log::info!("ask: answered {:?}", a.chars().take(80).collect::<String>());
                format!("\nThe user answered: “{}”. Go on with the task using this answer — do not ask again.", a.trim())
            }
            _ if stale || self.control.stopped() => "\nSTOPPED: the user gave a new instruction instead of answering. Do not continue.".into(),
            _ => "\nNo answer came. Choose the most sensible option yourself and go on.".into(),
        }
    }

    /// `monitor` of `observe`: that one is looked at until another window comes to the front.
    async fn look_there(&self, args: &Value) -> Result<(), String> {
        let Some(n) = arg_i64(args, "monitor") else { return Ok(()) };
        if self.external_touch() {
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        let front = self.front_now().await;
        self.eye.ask(usize::try_from(n - 1).map_err(|_| "monitor: 1 is the main one, 2 the next".to_string())?, front.as_ref())
    }

    async fn tool_highlight(&self, args: &Value) -> Vec<Value> {
        let label = arg_str(args, "label", "");
        let ms = arg_i64(args, "ms").filter(|m| *m != 0).unwrap_or(2500);
        let mut a = json!({"type": "highlight", "label": label, "ms": ms});
        match (arg_i64(args, "id"), arg_f64(args, "x"), arg_f64(args, "y")) {
            (Some(id), _, _) if id >= 0 => a["id"] = json!(id),
            (_, Some(x), Some(y)) if x >= 0.0 && y >= 0.0 => {
                a["x"] = json!(x);
                a["y"] = json!(y);
            }
            _ => return vec![text("Give id or x,y.")],
        }
        if self.last_obs.lock().is_none() && a.get("id").is_some() {
            self.observe("text", None, false, false).await;
        }
        let mut ctx = BatchCtx::new(self.last_obs.lock().clone());
        let _ = self.run_one(&a, &mut ctx).await;
        vec![text(results_text(std::slice::from_ref(&a), &ctx.results))]
    }

    /// Run one tool; returns (content, is_error) or None for an unknown tool. Logged with its
    /// duration (where a slow run spends its time).
    pub(crate) async fn call_tool(&self, name: &str, args: &Value) -> Option<(Vec<Value>, bool)> {
        log::info!("tool {name} called");
        if let Some(t) = self.at_gate(name).await {
            return Some((vec![text(t)], false));
        }
        let t0 = Instant::now();
        let r = self.call_tool_inner(name, args).await;
        let what = match name {
            "act" => coerce_actions(args.get("actions"))
                .iter()
                .map(|a| a.get("type").and_then(|t| t.as_str()).unwrap_or("?").to_string())
                .collect::<Vec<_>>()
                .join(","),
            "observe" => arg_str(args, "mode", "hybrid"),
            "find" => arg_str(args, "query", "").chars().take(40).collect(),
            _ => String::new(),
        };
        log::info!("tool {name}({what}) {} ms", t0.elapsed().as_millis());
        r
    }

    async fn call_tool_inner(&self, name: &str, args: &Value) -> Option<(Vec<Value>, bool)> {
        let content = match name {
            "observe" => {
                let me = arg_i64(args, "max_elements").filter(|m| *m > 0).map(|m| m as usize);
                if let Err(e) = self.look_there(args).await {
                    return Some((vec![text(e)], true));
                }
                self.mcp_view(&arg_str(args, "mode", "hybrid"), Some(me.unwrap_or(120)), false, false).await
            }
            "act" => self.tool_act(args).await,
            // v0.6.6 names, still accepted (0.6.7 moved them into `act`)
            "answer" => self.tool_answer(args).await,
            "draw" => self.tool_draw(args).await,
            "screenshot" => {
                if let Err(e) = self.look_there(args).await {
                    return Some((vec![text(e)], true));
                }
                if self.external_touch() {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                let obs = self.observe("vision", None, false, false).await;
                let mut v = vec![text(format!("{}x{}", obs.image_size.0, obs.image_size.1))];
                if let Some(img) = &obs.image {
                    v.push(image(img));
                }
                v
            }
            "find" => {
                let q = arg_str(args, "query", "");
                let limit = arg_i64(args, "limit").filter(|l| *l > 0).unwrap_or(10) as usize;
                let obs = self.observe("text", None, false, false).await;
                let hits = find_elements(&obs.snap.elements, &q, limit);
                if hits.is_empty() {
                    // not in the accessibility tree: read the screen (OCR) — web pages, games,
                    // Blender and other apps that draw their own UI (v0.6.7)
                    let ocr = self.ocr_find(&q, limit).await;
                    if ocr.is_empty() {
                        vec![text(format!("No element matches {} in '{}' ({} and on-screen text).", util::py_repr(&q), obs.snap.active_window, self.os().text("UI Automation")))]
                    } else {
                        vec![text(format!(
                            "No {} matches {}; on-screen text (OCR) found — click these with x,y:\n{}",
                            self.os().text("UI Automation element"),
                            util::py_repr(&q),
                            ocr.join("\n")
                        ))]
                    }
                } else {
                    vec![text(hits.iter().map(|e| format_element(e, &obs.space)).collect::<Vec<_>>().join("\n"))]
                }
            }
            "windows" => {
                let limit = arg_i64(args, "limit").filter(|l| *l > 0).unwrap_or(30) as usize;
                let b = self.backend.clone();
                match self.uia.run(move || b.snapshot(0)).await {
                    Ok(Ok(s)) => {
                        let lines: Vec<String> = s
                            .windows
                            .iter()
                            .take(limit)
                            .map(|w| format!("- {} ({}){}", w.title, w.process, self.eye.elsewhere(w.rect)) + if w.minimized { " [minimized]" } else { "" })
                            .collect();
                        vec![text(format!("Active: {}\n{}", s.active_window, lines.join("\n")))]
                    }
                    Ok(Err(e)) => return Some((vec![text(format!("Error: {e:#}"))], true)),
                    Err(e) => return Some((vec![text(format!("Error: {e:#}"))], true)),
                }
            }
            "highlight" => self.tool_highlight(args).await,
            "recall" => {
                let limit = arg_i64(args, "limit").filter(|l| *l > 0).unwrap_or(5) as usize;
                let (t, bad) = self.tool_recall(&arg_str(args, "query", ""), limit).await;
                return Some((vec![text(t)], bad));
            }
            "remember" => {
                let (t, bad) = self.tool_remember(&arg_str(args, "text", ""));
                return Some((vec![text(t)], bad));
            }
            "status" => {
                let c = &self.control;
                let r = c.reason();
                let mut s = c.state().to_string() + &if r.is_empty() { String::new() } else { format!(" — {r}") };
                if arg_bool(args, "verbose", false) {
                    s += &format!(
                        "\nbackend: {} · capture: {} · pid {}",
                        self.backend.name(),
                        self.backend.capture_kind(),
                        std::process::id()
                    );
                }
                vec![text(s)]
            }
            _ => return None,
        };
        Some((content, false))
    }
}

fn rpc_result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn negotiate(requested: Option<&str>) -> String {
    match requested {
        Some(v) if v.len() == 10 && v.as_bytes()[4] == b'-' && v.as_bytes()[7] == b'-' && v.chars().filter(|c| c.is_ascii_digit()).count() == 8 => {
            v.to_string()
        }
        _ => LATEST_PROTOCOL.to_string(),
    }
}

/// Handle one JSON-RPC message; returns the response (None for notifications).
pub async fn handle_message(engine: &Arc<Engine>, msg: Value) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(rpc_error(&Value::Null, -32600, "Invalid Request"));
    };
    let method = obj.get("method").and_then(|m| m.as_str());
    let id = obj.get("id").cloned();
    let Some(method) = method else {
        return None; // a response to a server→client request (we send none)
    };
    let Some(id) = id else {
        // notification: notifications/initialized, notifications/cancelled, … nothing to answer
        return None;
    };
    let params = obj.get("params").cloned().unwrap_or(json!({}));
    let t0 = std::time::Instant::now();
    let res = handle_request(engine, method, &id, params).await;
    if method != "tools/call" {
        log::info!("MCP {method} answered in {} ms", t0.elapsed().as_millis());
    }
    res
}

async fn handle_request(engine: &Arc<Engine>, method: &str, id: &Value, params: Value) -> Option<Value> {
    let id = id.clone();
    let res = match method {
        "initialize" => {
            let v = negotiate(params.get("protocolVersion").and_then(|v| v.as_str()));
            let client = params.pointer("/clientInfo/name").and_then(|v| v.as_str()).unwrap_or("?");
            log::info!("MCP initialize from {client} (protocol {v})");
            rpc_result(
                &id,
                json!({
                    "protocolVersion": v,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "phase", "title": "phase", "version": VERSION},
                    "instructions": format!("{}{}", engine.os().text(INSTRUCTIONS), engine.os().about()),
                }),
            )
        }
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => rpc_result(&id, json!({"tools": tools_on(engine.os())})),
        "tools/call" => {
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            let args = params.get("arguments").cloned().filter(|a| a.is_object()).unwrap_or(json!({}));
            match engine.call_tool(&name, &args).await {
                Some((content, is_error)) => rpc_result(&id, json!({"content": content, "isError": is_error})),
                None => rpc_error(&id, -32602, &format!("Unknown tool: {name}")),
            }
        }
        "resources/list" => rpc_result(&id, json!({"resources": []})),
        "resources/templates/list" => rpc_result(&id, json!({"resourceTemplates": []})),
        "prompts/list" => rpc_result(&id, json!({"prompts": []})),
        "logging/setLevel" => rpc_result(&id, json!({})),
        _ => rpc_error(&id, -32601, &format!("Method not found: {method}")),
    };
    Some(res)
}

/// Serve one MCP session until the peer closes its side. In-flight tool calls are finished
/// (never abandoned half-way through an action batch).
pub async fn serve<R, W>(engine: Arc<Engine>, r: R, mut w: W, session: Option<u64>) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if w.write_all(line.as_bytes()).await.is_err() || w.write_all(b"\n").await.is_err() || w.flush().await.is_err() {
                break;
            }
        }
        let _ = w.shutdown().await;
    });
    let mut lines = BufReader::with_capacity(1 << 16, r).lines();
    let mut tasks = JoinSet::new();
    loop {
        let line = match lines.next_line().await {
            Ok(Some(l)) => l,
            Ok(None) => break,
            Err(e) => {
                log::warn!("MCP read error: {e}");
                break;
            }
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => {
                let _ = tx.send(rpc_error(&Value::Null, -32700, "Parse error").to_string());
                continue;
            }
        };
        let eng = engine.clone();
        let tx2 = tx.clone();
        tasks.spawn(FROM.scope(session, async move {
            match msg {
                Value::Array(batch) => {
                    let mut out = Vec::new();
                    for m in batch {
                        if let Some(r) = handle_message(&eng, m).await {
                            out.push(r);
                        }
                    }
                    if !out.is_empty() {
                        let _ = tx2.send(Value::Array(out).to_string());
                    }
                }
                m => {
                    if let Some(r) = handle_message(&eng, m).await {
                        let _ = tx2.send(r.to_string());
                    }
                }
            }
        }));
        // reap finished tasks so the set does not grow forever
        while tasks.try_join_next().is_some() {}
    }
    // v1.2: the client is gone (a warm session killed for a newer instruction): its calls in
    // flight must not go on acting on the screen — 1.1 let one finish 60 s later on the next task
    if !tasks.is_empty() {
        log::info!("MCP client gone: cancelling {} call(s) in flight", tasks.len());
        tasks.abort_all();
        let b = engine.backend.clone();
        let _ = engine.screen.run(move || b.release_modifiers()).await;
    }
    while tasks.join_next().await.is_some() {}
    drop(tx);
    let _ = writer.await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_tools_are_gemini_safe() {
        let t = tools().as_array().unwrap();
        assert_eq!(t.len(), 9);
        let mut problems = Vec::new();
        for tool in t {
            assert!(tool.get("outputSchema").is_none());
            lint_schema(&tool["inputSchema"], tool["name"].as_str().unwrap(), &mut problems);
        }
        assert!(problems.is_empty(), "{problems:?}");
        let mut bad = Vec::new();
        lint_schema(&json!({"type": "object", "properties": {"a": {"anyOf": [{"type": "integer"}, {"type": "null"}]}}}), "x", &mut bad);
        lint_schema(&json!({"type": "object", "additionalProperties": true}), "y", &mut bad);
        lint_schema(&json!({"type": "array"}), "z", &mut bad);
        assert_eq!(bad.len(), 4, "{bad:?}");
    }

    fn test_engine() -> Arc<Engine> {
        let d = std::env::temp_dir().join(format!("phase-mcp-v12-{}-{}", std::process::id(), util::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        Engine::new(crate::EngineOptions {
            backend: crate::fake::desktop(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: std::path::PathBuf::from("/opt/phase/phase.exe"),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap()
    }

    fn joined(v: &[Value]) -> String {
        v.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
    }

    /// v1.2: a call that waited behind another while a newer instruction came is refused, and
    /// one that started after it runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stale_acts_are_refused() {
        let e = test_engine();
        e.external_run.store(true, Ordering::SeqCst);
        let g = e.act_lock.lock().await; // an earlier act still running
        let e2 = e.clone();
        let old = tokio::spawn(async move { e2.tool_act(&json!({"actions": [{"type": "key", "keys": "ctrl+a"}], "observe_after": false})).await });
        tokio::time::sleep(Duration::from_millis(80)).await;
        e.bump_gen(); // the user said something new
        drop(g);
        let r = joined(&old.await.unwrap());
        assert!(r.contains("replaced by a newer instruction"), "{r}");
        let r = joined(&e.tool_act(&json!({"actions": [{"type": "key", "keys": "ctrl+a"}], "observe_after": false})).await);
        assert!(r.contains("1. key: ok"), "{r}");
    }

    /// v1.2: `ask` in a connector run shows the question with its chips and returns the answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ask_waits_for_the_answer() {
        let e = test_engine();
        e.external_run.store(true, Ordering::SeqCst);
        let mut rx = e.subscribe();
        let e2 = e.clone();
        let call = tokio::spawn(async move {
            e2.tool_act(&json!({"actions": [{"type": "ask", "question": "Hangi filmi, nereden açayım?", "options": ["Netflix", "YouTube"]}], "observe_after": false})).await
        });
        let mut shown = None;
        for _ in 0..100 {
            if let Ok(Ok(v)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
                if v["type"] == "ask" {
                    shown = Some(v);
                    break;
                }
            }
        }
        let shown = shown.expect("ask event");
        assert_eq!(shown["options"], json!(["Netflix", "YouTube"]));
        let tx = e.ask_tx.lock().take().expect("waiting for an answer");
        tx.send("YouTube'dan".into()).unwrap();
        let r = joined(&call.await.unwrap());
        assert!(r.contains("The user answered: “YouTube'dan”"), "{r}");
        // a new instruction instead of an answer ends the wait at once
        let e3 = e.clone();
        let call = tokio::spawn(async move { e3.tool_act(&json!({"actions": [{"type": "ask", "question": "Kime?"}], "observe_after": false})).await });
        for _ in 0..100 {
            if e.ask_tx.lock().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        e.bump_gen();
        let r = joined(&call.await.unwrap());
        assert!(r.contains("STOPPED"), "{r}");
    }

    fn voice_engine(stream: bool) -> (Arc<Engine>, Arc<crate::fake::FakeDesktop>) {
        let fake = crate::fake::desktop();
        {
            let mut s = fake.st.lock();
            s.window = "lobi | Gezgin Dostları - Discord".into();
            s.process = "Discord.exe".into();
            s.windows = vec![(s.window.clone(), s.process.clone())];
            s.voice = Some(crate::fake::Voice {
                people: ["guest4410938", "mirza", "slowerrs", "qQqQQqqQQQ!!!!"].map(String::from).to_vec(),
                stream,
                ..Default::default()
            });
        }
        let d = std::env::temp_dir().join(format!("phase-mcp-v13-{}-{}", std::process::id(), util::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        let e = Engine::new(crate::EngineOptions {
            backend: fake.clone(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: std::path::PathBuf::from("/opt/phase/phase.exe"),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap();
        // as in a connector run
        e.cli_running.store(true, Ordering::SeqCst);
        e.external_run.store(true, Ordering::SeqCst);
        (e, fake)
    }

    fn id_of(e: &Engine, name: &str) -> i64 {
        e.last_obs.lock().as_ref().unwrap().snap.elements.iter().find(|x| x.name == name).unwrap().id as i64
    }

    /// v1.3: "qQq'ye sağ tıkla, bağlantıyı kes" with a stream playing.
    /// Then: 3 turns, 3.1 s per click, once the channel's menu. Now: one batch, well under 2 s,
    /// the person's menu item (not the user's own button of the same name).
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn right_click_and_menu_item_in_one_batch_with_a_stream_playing() {
        let (e, fake) = voice_engine(true);
        e.mcp_view("text", None, false, false).await; // the view the model plans with (+ the look at what moves)
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(e.known_motion().is_some_and(|m| m.blocks() > 5000), "the stream was not noticed");
        let id = id_of(&e, "qQqQQqqQQQ!!!!");
        // meanwhile someone above leaves: the rows move up
        {
            let mut s = fake.st.lock();
            s.voice.as_mut().unwrap().people.remove(1);
            s.version += 1;
        }
        let t0 = Instant::now();
        let r = joined(
            &e.tool_act(&json!({"actions": [
                {"type": "click", "id": id, "button": "right"},
                {"type": "click", "text": "Bağlantıyı Kes"},
                {"type": "done", "text": "Bağlantısını kestim."}]}))
            .await,
        );
        let ms = t0.elapsed().as_millis();
        eprintln!("LATENCY right-click + menu item + done, stream playing: {ms} ms");
        assert_eq!(fake.st.lock().voice.as_ref().unwrap().kicked, vec!["qQqQQqqQQQ!!!!".to_string()], "{r}");
        assert!(r.contains("The task is finished"), "{r}");
        assert!(ms < 2600, "{ms} ms\n{r}");
    }

    /// v1.3: a window UI Automation cannot see into keeps its words although icons were found in
    /// its picture (1.2 lost Instagram's text that way), and the view names a fresh picture.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_blind_window_shows_words_and_icons() {
        let (e, fake) = voice_engine(false);
        let mut snap = crate::elements::Snap::default();
        snap.windows = vec![phase_types::WindowInfo {
            hwnd: 1,
            title: "Instagram - Opera".into(),
            process: "opera.exe".into(),
            pid: 1,
            rect: phase_types::Rect::new(0, 0, 1600, 900),
            minimized: false,
            foreground: true,
        }];
        let icon = |i: u32| crate::elements::El { id: i, role: "icon".into(), bbox: (50, 40 * i as i32, 70, 40 * i as i32 + 20), enabled: true, ..Default::default() };
        snap.elements = (1..=20).map(icon).collect();
        let old = e.observe("text", None, false, false).await;
        let obs = crate::observe::Observation {
            text: String::new(), image: None, image_size: old.image_size, snap: snap.clone(), space: old.space, fp: None,
            unchanged: false, timings: json!({}), seq: 1, thumb: None, at: Instant::now(), frame: None,
        };
        assert!(e.ocr_brief(&obs).await.is_none(), "no words on the fake screen yet");
        *fake.words.lock() = [("selim_demirq", 150, 460, 1), ("Sen:", 150, 490, 2), ("knaka", 200, 490, 2)]
            .map(|(t, x, y, line)| phase_types::OcrWord { text: t.into(), rect: phase_types::Rect::new(x, y, 45, 14), line })
            .to_vec();
        let t = e.ocr_brief(&obs).await.expect("the window's words");
        assert!(t.contains("selim_demirq") && t.contains("Sen: knaka"), "{t}");
        let line = crate::elements::format_snapshot(&snap, &old.space, true);
        assert_eq!(line.matches("icon").count(), 0, "{line}");
        assert!(line.contains("Icons without a name") && line.contains("[20]@("), "{line}");
    }

    fn tabs_engine(names: &[&str]) -> (Arc<Engine>, Arc<crate::fake::FakeDesktop>) {
        let (e, fake) = voice_engine(false);
        {
            let mut s = fake.st.lock();
            s.voice = None;
            s.window = "Opera".into();
            s.process = "opera.exe".into();
            s.windows = vec![(s.window.clone(), s.process.clone())];
            s.tabs = Some(crate::fake::Tabs { names: names.iter().map(|n| n.to_string()).collect(), ..Default::default() });
            s.version += 1;
        }
        (e, fake)
    }

    /// v1.5: "dört sekme var, dördünü kapat" — four middle clicks at
    /// places read from one view. Closing one moves the others; 1.4 closed the wrong ones.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn tabs_are_closed_where_they_are_now() {
        let (e, fake) = tabs_engine(&["Gmail", "Belge", "Video", "Harita", "Muzik", "Haber", "Oyun"]);
        e.mcp_view("text", None, false, false).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let sp = e.last_obs.lock().as_ref().unwrap().space;
        let at = |i: usize| {
            let (x, y) = fake.st.lock().tabs.as_ref().unwrap().at(i);
            sp.to_model(x as f64, y as f64)
        };
        // Belge, Harita, Haber — left to right, the way that goes wrong
        let clicks: Vec<Value> = [1, 3, 5].iter().map(|i| at(*i)).map(|(x, y)| json!({"type": "click", "x": x, "y": y, "button": "middle"})).collect();
        let r = joined(&e.tool_act(&json!({"actions": clicks})).await);
        let s = fake.st.lock().clone();
        assert_eq!(s.tabs.as_ref().unwrap().closed, ["Belge", "Harita", "Haber"], "{r}");
        // the same place again and again (the first tab, over and over) is taken as it is
        e.mcp_view("text", None, false, false).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (x, y) = at(0);
        let c = json!({"type": "click", "x": x, "y": y, "button": "middle"});
        let r = joined(&e.tool_act(&json!({"actions": [c, c]})).await);
        assert_eq!(fake.st.lock().tabs.as_ref().unwrap().names, ["Muzik", "Oyun"], "{r}");
        // something that is gone is not clicked: the agent gets the view instead
        e.mcp_view("text", None, false, false).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let (a, b) = (at(1), at(0));
        fake.st.lock().tabs.as_mut().unwrap().names = vec!["Muzik".into(), "Oyun".into()];
        let r = joined(
            &e.tool_act(&json!({"actions": [
                {"type": "click", "x": a.0, "y": a.1, "button": "middle"},
                {"type": "click", "x": a.0 + 30, "y": a.1, "button": "middle"},
                {"type": "click", "x": b.0, "y": b.1, "button": "middle"}]}))
            .await,
        );
        assert!(r.contains("is not there any more") && r.contains("3. click: skipped"), "{r}");
        assert_eq!(fake.st.lock().tabs.as_ref().unwrap().names, ["Muzik"], "{r}");
    }

    /// v1.5: a double-click on the desktop comes back when the program's window is there.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_program_that_starts_is_waited_for() {
        let (e, fake) = tabs_engine(&["Proje"]);
        {
            let mut s = fake.st.lock();
            s.window = "Masaüstü".into();
            s.process = "explorer.exe".into();
            s.tabs.as_mut().unwrap().opens = Some(("Proje - Blender".into(), "blender.exe".into(), 900));
        }
        e.mcp_view("text", None, false, false).await;
        let t0 = Instant::now();
        let r = joined(&e.tool_act(&json!({"actions": [{"type": "click", "x": 60, "y": 14, "count": 2}]})).await);
        assert!(r.contains("opened 'Proje - Blender'"), "{r}");
        assert!(t0.elapsed() < Duration::from_millis(2600), "{:?}", t0.elapsed());
    }

    /// v1.5: "bu klasörü de kapat, bu pyd'yi de kapat, bu zamanlayıcıyı da kapat": one was left out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_long_instruction_ends_when_all_of_it_is_done() {
        let e = test_engine();
        e.cli_running.store(true, Ordering::SeqCst);
        e.external_run.store(true, Ordering::SeqCst);
        let job = |t: &str| *e.job.lock() = crate::Job { parts: crate::parts::split(t), ..Default::default() };
        job("bu klasörü kapat, bu pyd'yi de kapat, bu zamanlayıcıyı da kapat");
        let key = json!({"type": "key", "keys": "ctrl+a"});
        let r = joined(&e.tool_act(&json!({"actions": [key, key, {"type": "done", "text": "Kapattım", "did": [1, 3]}]})).await);
        assert!(r.contains("NOT finished yet (part 2 not carried out)") && r.contains("2) bu pyd'yi de kapat"), "{r}");
        let r = joined(&e.tool_act(&json!({"actions": [key, {"type": "done", "text": "Kapattım", "did": [1, 2, 3]}]})).await);
        assert!(r.contains("The task is finished"), "{r}");
        // held back once, never twice
        job("bu klasörü kapat, bu pyd'yi de kapat, bu zamanlayıcıyı da kapat");
        let done = json!({"actions": [{"type": "done", "text": "Oldu"}]});
        assert!(joined(&e.tool_act(&done).await).contains("NOT finished yet"));
        assert!(joined(&e.tool_act(&done).await).contains("The task is finished"));
        // one instruction: at once
        job("Discord'u aç");
        assert!(joined(&e.tool_act(&done).await).contains("The task is finished"));
    }

    /// v1.5: `capture` saves a picture without phase's bar and tells the UI; `rest` puts phase to sleep.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn capture_and_rest() {
        let e = test_engine();
        e.cli_running.store(true, Ordering::SeqCst);
        e.external_run.store(true, Ordering::SeqCst);
        let mut rx = e.subscribe();
        let r = joined(&e.tool_act(&json!({"actions": [{"type": "capture", "of": "screen"}, {"type": "rest"}], "observe_after": false})).await);
        assert!(r.contains("1. capture: ok saved") && r.contains("2. rest: ok"), "{r}");
        let mut seen = Vec::new();
        while let Ok(v) = rx.try_recv() {
            seen.push(v);
        }
        let shot = seen.iter().find(|v| v["type"] == "shot").expect("shot event");
        assert!(std::path::Path::new(shot["path"].as_str().unwrap()).is_file());
        assert_eq!((shot["w"].as_u64(), shot["h"].as_u64(), shot["copied"].as_bool()), (Some(1600), Some(900), Some(true)));
        let order: Vec<&str> = seen.iter().filter_map(|v| v["type"].as_str()).filter(|t| t.starts_with("shot") || *t == "rest").collect();
        assert_eq!(order, ["shot_begin", "shot_end", "shot", "rest"]);
        let _ = std::fs::remove_dir_all(std::path::Path::new(shot["path"].as_str().unwrap()).parent().unwrap());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn someone_who_left_is_not_clicked() {
        let (e, fake) = voice_engine(false);
        e.mcp_view("text", None, false, false).await;
        let id = id_of(&e, "mirza");
        {
            let mut s = fake.st.lock();
            s.voice.as_mut().unwrap().people.remove(1);
            s.version += 1;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        let r = joined(&e.tool_act(&json!({"actions": [{"type": "click", "id": id, "button": "right"}, {"type": "click", "text": "Bağlantıyı Kes"}, {"type": "done", "text": "x"}]})).await);
        assert!(r.contains("is not on the screen any more") && !r.contains("The task is finished"), "{r}");
        assert!(!fake.log.lock().iter().any(|l| l.starts_with("click")), "{:?}", fake.log.lock());
        assert!(fake.st.lock().voice.as_ref().unwrap().kicked.is_empty());
    }

    /// v1.3: a click on nothing does not end the task — once; a second `done` does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn done_after_a_miss_is_held_back_once() {
        let (e, _fake) = voice_engine(true);
        e.mcp_view("text", None, false, false).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        let miss = json!({"actions": [{"type": "click", "x": 300, "y": 600}, {"type": "done", "text": "Açtım."}]});
        let r = joined(&e.tool_act(&miss).await);
        assert!(r.contains("NOT finished yet") && !r.contains("The task is finished"), "{r}");
        let r = joined(&e.tool_act(&miss).await);
        assert!(r.contains("The task is finished"), "{r}");
    }

    #[test]
    fn protocol_negotiation() {
        assert_eq!(negotiate(Some("2025-03-26")), "2025-03-26");
        assert_eq!(negotiate(Some("garbage")), LATEST_PROTOCOL);
        assert_eq!(negotiate(None), LATEST_PROTOCOL);
    }
}
