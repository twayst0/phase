//! The same steps again and again (phase 1): `{"type":"repeat","actions":[…],…}`.
//!
//! Every look of the model costs seconds; a game, a feed to scroll or a page to reload needs many
//! small steps. The agent gives the pattern once, phase carries it out by itself: a number of
//! times, until words appear or go away, until nothing on the screen changes any more, for some
//! seconds. With `keep` it goes on while the model looks and thinks, up to its next `act`.

use crate::actions::coerce_actions;
use crate::control::Interrupted;
use crate::exec::BatchCtx;
use crate::goal::Goal;
use crate::Engine;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One call of a tool never lasts longer (an MCP client gives up on it) …
const LIMIT: f64 = 50.0;
/// … but Antigravity waits for minutes: what goes on until the user says stop needs fewer looks.
const LIMIT_LONG: f64 = 230.0;
/// A pattern that nobody looks after any more ends.
const ALONE: Duration = Duration::from_secs(240);
/// Between two keys of a pattern: a game's own animation takes about that long.
const KEY_GAP: u64 = 110;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Why {
    Times,
    Found(String),
    Over(String),
    Still,
    Time,
    Failed(String),
    Stopped,
}

#[derive(Clone)]
pub(crate) struct Pattern {
    actions: Vec<Value>,
    /// nothing but plain keys: pressed one after the other, without a look after each
    keys: Option<Vec<String>>,
    times: Option<u32>,
    until: Option<String>,
    gone: Option<String>,
    limit: Duration,
    gap: u64,
    pause: Duration,
    keep: bool,
    /// ends when the screen stands still
    still_ends: bool,
    /// a game: its last words end it
    game: bool,
}

/// The pattern that goes on while the agent thinks.
pub(crate) struct Loop {
    stop: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
    state: Arc<Mutex<(u32, Option<Why>)>>,
    begun: Instant,
}

/// A key that types or moves and does nothing else: safe and quick to press many times.
pub(crate) fn plain_key(a: &Value) -> Option<Vec<String>> {
    let kind = a.get("type").or_else(|| a.get("action")).and_then(|t| t.as_str())?;
    if !matches!(kind, "key" | "press" | "keypress" | "key_press") || a.get("hold_ms").and_then(|v| v.as_i64()).unwrap_or(0) > 0 {
        return None;
    }
    let k = a.get("keys").or_else(|| a.get("key"))?.as_str()?.trim().to_lowercase();
    let known = matches!(k.as_str(), "up" | "down" | "left" | "right" | "arrowup" | "arrowdown" | "arrowleft" | "arrowright" | "space" | "pageup" | "pagedown" | "pgup" | "pgdn");
    if !known && !(k.chars().count() == 1 && k.chars().all(|c| c.is_alphanumeric())) {
        return None;
    }
    let k = k.strip_prefix("arrow").map(String::from).unwrap_or(k);
    let n = a.get("repeat").or_else(|| a.get("times")).and_then(|v| v.as_i64()).unwrap_or(1).clamp(1, 60) as usize;
    Some(vec![k; n])
}

fn num(a: &Value, names: &[&str]) -> Option<f64> {
    names.iter().find_map(|n| a.get(*n)).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))).filter(|v| *v > 0.0)
}

fn words(a: &Value, name: &str) -> Option<String> {
    a.get(name).and_then(|v| v.as_str()).map(|t| t.trim().to_string()).filter(|t| t.chars().count() >= 2)
}

pub(crate) fn pattern(a: &Value, goal: &Goal, long: bool) -> Result<Pattern, String> {
    let actions: Vec<Value> = coerce_actions(a.get("actions").or_else(|| a.get("steps")).or_else(|| a.get("do")));
    if actions.is_empty() {
        return Err("repeat needs `actions`: the steps of one round".into());
    }
    if actions.len() > 40 {
        return Err("repeat: at most 40 steps in one round".into());
    }
    let kind = |a: &Value| a.get("type").or_else(|| a.get("action")).and_then(|t| t.as_str()).unwrap_or("").to_string();
    if let Some(k) = actions.iter().map(kind).find(|k| matches!(k.as_str(), "done" | "finish" | "ask" | "answer" | "repeat" | "rest" | "capture" | "draw" | "dock")) {
        return Err(format!("repeat: “{k}” cannot stand inside the pattern; put it behind the repeat"));
    }
    let keys = actions.iter().map(plain_key).collect::<Option<Vec<_>>>().map(|v| v.concat());
    let keep = a.get("keep").and_then(|v| v.as_bool()).unwrap_or(false);
    let times = num(a, &["times", "count", "n"]).map(|n| n.min(100_000.0) as u32);
    let until = words(a, "until").or_else(|| words(a, "until_text"));
    let gone = words(a, "gone").or_else(|| words(a, "until_gone"));
    let most = if long && *goal == Goal::Endless { LIMIT_LONG } else { LIMIT };
    let limit = num(a, &["seconds", "secs", "for"]).unwrap_or(match (times, keep, goal) {
        (Some(_), ..) => most,
        (None, true, Goal::Endless) => most,
        (None, true, _) => 12.0,
        _ if until.is_some() || gone.is_some() => most,
        _ => 30.0,
    });
    let pause = Duration::from_millis(num(a, &["pause_ms", "every_ms", "pause"]).unwrap_or(0.0).min(30_000.0) as u64);
    Ok(Pattern {
        still_ends: until.is_none() && gone.is_none() && *goal != Goal::Endless && pause < Duration::from_millis(800),
        game: *goal == Goal::Play,
        limit: Duration::from_secs_f64(limit.clamp(1.0, most)),
        gap: num(a, &["gap_ms"]).unwrap_or(KEY_GAP as f64).clamp(20.0, 2000.0) as u64,
        actions,
        keys,
        times,
        until,
        gone,
        pause,
        keep,
    })
}

/// What stands on the screen when a game is over.
const GAME_OVER: &[&str] = &["game over", "oyun bitti", "you win", "you won", "you lose", "you lost", "kazandın", "kaybettin", "no more moves", "hamle kalmadı", "checkmate", "şah mat", "partida terminada", "spiel vorbei", "partie terminée"];

fn told(rounds: u32, secs: f64, why: &Why) -> String {
    let r = format!("{rounds} round{} in {secs:.1} s", if rounds == 1 { "" } else { "s" });
    match why {
        Why::Times => r,
        Why::Time => format!("{r} (its time was up)"),
        Why::Found(t) => format!("{r}; ended because {t}"),
        Why::Over(t) => format!("{r}; the screen says “{t}”: the game is over"),
        Why::Still => format!("{r}; ended because nothing on the screen changed any more in the last rounds — this pattern does nothing now, choose another"),
        Why::Failed(e) => format!("{r}; ended because a step failed: {e}"),
        Why::Stopped => format!("{r}; ended"),
    }
}

impl Engine {
    /// Plain keys, one after the other.
    async fn press_all(&self, keys: &[String], gap: u64, stop: &Arc<AtomicBool>) -> Result<(), Interrupted> {
        let (b, c, s, keys) = (self.backend.clone(), self.control.clone(), stop.clone(), keys.to_vec());
        let r = self
            .screen
            .run(move || {
                for k in &keys {
                    if c.should_abort() || s.load(Ordering::SeqCst) {
                        break;
                    }
                    b.key_combo(k)?;
                    std::thread::sleep(Duration::from_millis(gap));
                }
                Ok::<(), anyhow::Error>(())
            })
            .await;
        if let Ok(Err(e)) = r {
            log::info!("repeat: a key failed: {e:#}");
        }
        self.control.check()
    }

    /// Some plain keys in a row inside an ordinary batch: only the last one is looked at.
    pub(crate) async fn keys_ahead(&self, keys: &[String]) -> Result<(), Interrupted> {
        self.press_all(keys, KEY_GAP, &Arc::new(AtomicBool::new(false))).await
    }

    /// Rounds of the pattern up to its end or `end`. The number of rounds is kept in `state`.
    async fn rounds(&self, p: &Pattern, end: Instant, gen: u64, stop: &Arc<AtomicBool>, state: &Arc<Mutex<(u32, Option<Why>)>>) -> Result<Why, Interrupted> {
        let mut before = if p.still_ends { self.capture_fp().await } else { None };
        let (mut still, mut fails, mut looked) = (0, 0, Instant::now());
        loop {
            self.control.check()?;
            if stop.load(Ordering::SeqCst) || self.gen() != gen {
                return Ok(Why::Stopped);
            }
            if p.times.is_some_and(|t| state.lock().0 >= t) {
                return Ok(Why::Times);
            }
            if Instant::now() >= end {
                return Ok(Why::Time);
            }
            let t0 = Instant::now();
            match &p.keys {
                Some(k) => self.press_all(k, p.gap, stop).await?,
                None => {
                    let obs = self.last_obs.lock().clone();
                    let mut failed = None;
                    for a in &p.actions {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        // (a point is meant as it is: the screen changes from round to round)
                        let mut ctx = BatchCtx::new(if a.get("id").is_some() { obs.clone() } else { None });
                        let r = self.run_one(a, &mut ctx).await?;
                        if r["status"] != "ok" {
                            failed = Some(r["error"].as_str().or_else(|| r["reason"].as_str()).unwrap_or("it was not carried out").to_string());
                            break;
                        }
                    }
                    match failed {
                        Some(e) => {
                            fails += 1;
                            // once may be a page that was still loading
                            if fails >= 2 {
                                return Ok(Why::Failed(e));
                            }
                        }
                        None => fails = 0,
                    }
                }
            }
            state.lock().0 += 1;
            if p.keys.is_some() {
                self.job.lock().steps += 1;
            }
            if p.still_ends {
                let now = self.capture_fp().await;
                if let (Some(a), Some(b)) = (&before, &now) {
                    still = if self.changed_in(a, b, None) <= 2 { still + 1 } else { 0 };
                    if still >= 4 {
                        return Ok(Why::Still);
                    }
                }
                before = now;
            }
            if (p.until.is_some() || p.gone.is_some() || p.game) && (t0.elapsed() > Duration::from_millis(600) || looked.elapsed() > Duration::from_millis(1100)) {
                if let Some(u) = &p.until {
                    if self.on_screen(u).await {
                        return Ok(Why::Found(format!("“{u}” is on the screen")));
                    }
                }
                if let Some(g) = &p.gone {
                    if !self.on_screen(g).await {
                        return Ok(Why::Found(format!("“{g}” is gone")));
                    }
                }
                if p.game {
                    if let Some(t) = self.any_on_screen(GAME_OVER).await {
                        return Ok(Why::Over(t.to_string()));
                    }
                }
                looked = Instant::now();
            }
            // the pause between rounds, in small pieces
            let next = Instant::now() + p.pause;
            while Instant::now() < next && Instant::now() < end && !stop.load(Ordering::SeqCst) {
                self.control.check()?;
                tokio::time::sleep(Duration::from_millis(60).min(next - Instant::now())).await;
            }
        }
    }

    /// The `repeat` action. The pattern that is to go on afterwards comes back too.
    pub(crate) async fn repeat_action(&self, a: &Value, gen: u64) -> Result<(Value, Option<(Pattern, u32)>), Interrupted> {
        let goal = self.job.lock().goal.clone();
        let p = match pattern(a, &goal, self.file_shots.load(Ordering::SeqCst)) {
            Ok(p) => p,
            Err(e) => return Ok((json!({"status": "error", "error": e}), None)),
        };
        let (stop, state) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new((0u32, None))));
        let t0 = Instant::now();
        log::info!("repeat: {} step(s){}{}, up to {:.0} s", p.actions.len(), p.times.map(|t| format!(" ×{t}")).unwrap_or_default(), if p.keep { ", goes on" } else { "" }, p.limit.as_secs_f64());
        self.recent.lock().action(&format!("repeat of {} step(s)", p.actions.len()));
        let why = self.rounds(&p, t0 + p.limit, gen, &stop, &state).await?;
        let n = state.lock().0;
        let mut note = told(n, t0.elapsed().as_secs_f64(), &why);
        log::info!("repeat: {note}");
        let status = if matches!(why, Why::Failed(_)) && n == 0 { "error" } else { "ok" };
        let goes_on = (why == Why::Time && p.keep).then_some((p, n));
        if goes_on.is_some() {
            note += "; it GOES ON while you think, up to your next `act`";
        }
        Ok((json!({"status": status, "type": "repeat", "note": note, "error": note}), goes_on))
    }

    /// Let the pattern go on beside the model.
    pub(crate) fn loop_on(&self, p: Pattern, done: u32, gen: u64) {
        let (stop, state) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new((done, None))));
        let (e, s2, st2) = (self.arc(), stop.clone(), state.clone());
        let begun = Instant::now();
        let task = tokio::spawn(async move {
            e.control.set_active(true);
            let why = match e.rounds(&p, begun + ALONE, gen, &s2, &st2).await {
                Ok(w) => w,
                Err(_) => Why::Stopped,
            };
            st2.lock().1 = Some(why);
            e.control.set_active(false);
        });
        *self.looping.lock() = Some(Loop { stop, task, state, begun });
    }

    /// The agent is back (or the run is over): the pattern ends. What it did meanwhile.
    pub(crate) async fn loop_end(&self) -> Option<String> {
        let l = self.looping.lock().take()?;
        l.stop.store(true, Ordering::SeqCst);
        let _ = tokio::time::timeout(Duration::from_secs(12), l.task).await;
        let (n, why) = l.state.lock().clone();
        let s = told(n, l.begun.elapsed().as_secs_f64(), &why.unwrap_or(Why::Stopped));
        log::info!("repeat: beside the model: {s}");
        Some(format!("(The repeat went on meanwhile: {s}. It has ended now.)\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        let k = |t: &str| json!({"type": "key", "keys": t});
        let p = pattern(&json!({"actions": [k("Left"), k("ArrowDown"), {"type": "key", "keys": "up", "repeat": 2}], "times": 5}), &Goal::Play, false).unwrap();
        assert_eq!(p.keys.unwrap(), ["left", "down", "up", "up"]);
        assert!(p.times == Some(5) && p.game && p.still_ends && !p.keep);
        let p = pattern(&json!({"actions": [{"type": "scroll", "direction": "down"}], "keep": true}), &Goal::Endless, true).unwrap();
        assert!(p.keys.is_none() && !p.still_ends && p.limit.as_secs() == 230);
        let p = pattern(&json!({"actions": [k("f5")], "until": "Stokta", "pause_ms": 3000, "seconds": 500}), &Goal::Until, true).unwrap();
        assert!(p.keys.is_none(), "F5 is looked at");
        assert!(p.limit.as_secs() == 50 && p.pause.as_secs() == 3 && !p.still_ends);
        assert!(pattern(&json!({"actions": [{"type": "done"}]}), &Goal::Once, false).is_err());
        assert!(pattern(&json!({}), &Goal::Once, false).is_err());
        assert!(plain_key(&k("ctrl+w")).is_none() && plain_key(&k("enter")).is_none() && plain_key(&k("delete")).is_none());
    }

    #[test]
    fn what_the_agent_is_told() {
        assert_eq!(told(1, 0.51, &Why::Times), "1 round in 0.5 s");
        assert!(told(9, 4.0, &Why::Found("“Bitti” is gone".into())).contains("ended because “Bitti” is gone"));
    }
}
