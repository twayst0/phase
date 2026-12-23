//! Per-agent settings (v0.6.6): the models an agent CLI offers, its remaining quota, and one-click
//! install / sign-in. Used by the settings window's "Ajan" section.
//!
//! * Antigravity CLI: `agy models` ("gemini-4-neon-high<TAB>Gemini Neon (High)" lines) and
//!   `agy usage --json` (v1.5.22+; one row per quota limit).
//! * Codex: the rate limits it writes into its own session logs (`~/.codex/sessions/…/*.jsonl`,
//!   `token_count` events with `rate_limits.primary/secondary`).
//! * Claude Code: no non-interactive way to read the plan's limits; the note says so.

use super::cli::{pick_fast_model, resolve_launcher, CliKind, AGY_DEFAULT_MODEL};
use crate::Engine;
use parking_lot::Mutex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

static AGY_MODELS: Mutex<Option<(Instant, Vec<(String, String)>, Option<String>)>> = Mutex::new(None);
/// One `agy` helper at a time (v0.6.7: three concurrent `agy models` / `agy usage` processes at
/// startup took ~24 s each on one PC and the first task's agent sat silent meanwhile).
static AGY_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const MODELS_FRESH: Duration = Duration::from_secs(6 * 3600);

fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// An `agy models` / `agy usage` helper is running (the warm session waits for it).
pub(crate) fn helper_running() -> bool {
    AGY_LOCK.try_lock().is_err()
}

/// Run `<cli> args…` hidden, with a timeout; stdout + stderr.
async fn run_cli(kind: CliKind, args: &[&str], secs: u64) -> Result<String, String> {
    let exe = kind.exe().ok_or_else(|| format!("{} is not installed", kind.label()))?;
    let launcher = resolve_launcher(&exe);
    let mut cmd = tokio::process::Command::new(&launcher[0]);
    cmd.args(&launcher[1..]).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    cmd.env_remove("GEMINI_API_KEY").env_remove("GOOGLE_API_KEY").env("NO_COLOR", "1");
    if let Some(p) = crate::os::child_path_here(&launcher[0]) {
        cmd.env("PATH", p);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    match tokio::time::timeout(Duration::from_secs(secs), cmd.output()).await {
        Ok(Ok(o)) => {
            let out = String::from_utf8_lossy(&o.stdout).to_string();
            let err = String::from_utf8_lossy(&o.stderr).to_string();
            if !o.status.success() && out.trim().is_empty() {
                return Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("failed").trim().chars().take(300).collect());
            }
            Ok(format!("{out}\n{err}"))
        }
        Ok(Err(e)) => Err(format!("{e}")),
        Err(_) => Err(format!("timed out after {secs} s")),
    }
}

// ── models ───────────────────────────────────────────────────────────────────────────────────

/// `agy models` → [(slug, label)].
pub fn parse_agy_models(text: &str) -> Vec<(String, String)> {
    let re = regex::Regex::new(r"^([a-z0-9][a-z0-9._-]*-[a-z0-9._-]+)(?:\s+(.*))?$").expect("regex");
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let l = line.trim().trim_start_matches(['*', '-', '•', '>']).trim();
        let Some(c) = re.captures(l) else { continue };
        let slug = c[1].to_string();
        let label = c.get(2).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
        if out.iter().any(|(s, _)| *s == slug) {
            continue;
        }
        let label = if label.is_empty() { slug.clone() } else { label };
        out.push((slug, label));
    }
    out
}

fn cache_file(e: &Engine) -> PathBuf {
    e.data_dir.join("agy-models.json")
}

/// The model list saved by the last `agy models` (so the settings show names at once).
pub(crate) fn load_cache(e: &Engine) {
    let Ok(txt) = std::fs::read_to_string(cache_file(e)) else { return };
    let Ok(v) = serde_json::from_str::<Value>(&txt) else { return };
    let list: Vec<(String, String)> = v["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| Some((m.get(0)?.as_str()?.to_string(), m.get(1)?.as_str()?.to_string()))).collect())
        .unwrap_or_default();
    if list.is_empty() {
        return;
    }
    let age = Duration::from_secs(now_s().saturating_sub(v["at"].as_u64().unwrap_or(0)));
    let t = Instant::now().checked_sub(age).unwrap_or_else(|| Instant::now() - Duration::from_secs(1));
    let fast = v["fast"].as_str().map(str::to_string);
    log::info!("agy models from the cache: {} ({} s old), fast {fast:?}", list.len(), age.as_secs());
    *AGY_MODELS.lock() = Some((t, list, fast));
}

/// `agy models` → memory + disk. One helper at a time, never during a task.
pub(crate) async fn refresh_agy_models(e: &Engine) -> Result<(), String> {
    let _g = AGY_LOCK.lock().await;
    if e.busy() {
        return Err(e.m("Not while a task runs.", "Görev çalışırken sorgulanmıyor."));
    }
    // no other agy process meanwhile (the waiting one comes back right after)
    super::session::suspend(&e.arc());
    let t0 = Instant::now();
    let text = run_cli(CliKind::Agy, &["models"], 40).await?;
    let l = parse_agy_models(&text);
    let r = pick_fast_model(&text);
    log::info!(
        "agy models in {} ms: {} models, fast {r:?}: {}",
        t0.elapsed().as_millis(),
        l.len(),
        l.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join(", ").chars().take(900).collect::<String>()
    );
    if l.is_empty() {
        return Err("agy listed no models (signed in?)".into());
    }
    let disk = json!({"at": now_s(), "models": l.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(), "fast": r});
    let _ = std::fs::create_dir_all(&e.data_dir);
    let _ = std::fs::write(cache_file(e), disk.to_string());
    *AGY_MODELS.lock() = Some((Instant::now(), l, r));
    Ok(())
}

/// At startup: the cached list now, a fresh one in the background when it is old.
pub(crate) fn warm(e: &std::sync::Arc<Engine>) {
    load_cache(e);
    let stale = AGY_MODELS.lock().as_ref().is_none_or(|(t, _, _)| t.elapsed() > MODELS_FRESH);
    if !stale || CliKind::Agy.exe().is_none() {
        return;
    }
    let w = e.clone();
    e.spawn(async move {
        tokio::time::sleep(Duration::from_secs(8)).await;
        super::session::network(&w).await;
        if !w.busy() {
            let _ = refresh_agy_models(&w).await;
        }
    });
}

/// Shown while `agy models` cannot be read: what an account listed in 12.2026.
fn known_agy_models() -> Vec<(String, String)> {
    [
        ("gemini-4-hydrogen-low", "Gemini Hydrogen (Low)"),
        ("gemini-4-hydrogen-medium", "Gemini Hydrogen (Medium)"),
        ("gemini-4-neon-low", "Gemini Neon (Low)"),
        ("gemini-4-neon-medium", "Gemini Neon (Medium)"),
        ("gemini-4-neon-high", "Gemini Neon (High)"),
        ("gemini-4-neon-xhigh", "Gemini Neon (XHigh)"),
        ("gemini-4-carbon-medium", "Gemini Carbon (Medium)"),
        ("gemini-4-carbon-high", "Gemini Carbon (High)"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

/// The model phase recommends when the user picked none ("" = the CLI's own default).
pub fn recommended(cid: &str) -> String {
    match cid {
        "antigravity-cli" => AGY_MODELS
            .lock()
            .as_ref()
            .and_then(|(_, _, r)| r.clone())
            .unwrap_or_else(|| AGY_DEFAULT_MODEL.to_string()),
        _ => String::new(),
    }
}

/// `model = "…"` from Codex's config.toml.
fn codex_config_model() -> Option<String> {
    let home = codex_home()?;
    let txt = std::fs::read_to_string(home.join("config.toml")).ok()?;
    txt.lines().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix("model")?.trim_start();
        let v = rest.strip_prefix('=')?.trim().trim_matches('"').to_string();
        (!v.is_empty()).then_some(v)
    })
}

/// The `models` event body for a connector.
pub(crate) async fn models(e: &Engine, cid: &str, force: bool) -> Value {
    let selected = e.prefs.lock().models.get(cid).cloned();
    let (list, rec, err): (Vec<(String, String)>, String, Option<String>) = match CliKind::from_id(cid) {
        Some(CliKind::Agy) => {
            let cached = AGY_MODELS.lock().clone().filter(|(_, l, _)| !l.is_empty());
            match cached {
                Some((t, l, r)) => {
                    // instant from the cache (disk or memory); refresh in the background when old
                    if force || t.elapsed() > MODELS_FRESH {
                        let w = e.arc();
                        e.spawn(async move {
                            if refresh_agy_models(&w).await.is_ok() {
                                if let Some((_, l, r)) = AGY_MODELS.lock().clone() {
                                    let sel = w.prefs.lock().models.get("antigravity-cli").cloned();
                                    let v = models_value("antigravity-cli", sel, &l, r.unwrap_or_else(|| AGY_DEFAULT_MODEL.into()), None);
                                    w.emit("models", v);
                                }
                            }
                        });
                    }
                    (l, r.unwrap_or_else(|| AGY_DEFAULT_MODEL.into()), None)
                }
                None => match refresh_agy_models(e).await {
                    Ok(()) => {
                        let (_, l, r) = AGY_MODELS.lock().clone().unwrap_or((Instant::now(), vec![], None));
                        let err = l.is_empty().then(|| "agy listed no models (signed in?)".to_string());
                        (l, r.unwrap_or_else(|| AGY_DEFAULT_MODEL.into()), err)
                    }
                    // never an empty picker: the models an account listed before
                    Err(er) => (known_agy_models(), AGY_DEFAULT_MODEL.into(), Some(er)),
                },
            }
        }
        Some(CliKind::Claude) => (
            vec![
                ("sonnet".into(), "Claude Sonnet".into()),
                ("opus".into(), "Claude Opus".into()),
                ("haiku".into(), "Claude Haiku".into()),
            ],
            String::new(),
            CliKind::Claude.exe().is_none().then(|| "Claude Code is not installed".to_string()),
        ),
        Some(CliKind::Codex) => {
            let mut l = vec![];
            if let Some(m) = codex_config_model() {
                l.push((m.clone(), m));
            }
            (l, String::new(), CliKind::Codex.exe().is_none().then(|| "Codex is not installed".to_string()))
        }
        Some(CliKind::Gemini) => (vec![], String::new(), Some(e.m(
            "Gemini CLI no longer accepts personal Google sign-in; use Antigravity.",
            "Gemini CLI kişisel Google girişini kapattı; Antigravity'yi kullan.",
        ))),
        None => (vec![], String::new(), Some(format!("unknown connector: {cid}"))),
    };
    models_value(cid, selected, &list, rec, err)
}

fn models_value(cid: &str, selected: Option<String>, list: &[(String, String)], rec: String, err: Option<String>) -> Value {
    let sel = match selected.as_deref() {
        None => rec.clone(),
        Some("default") | Some("") => String::new(),
        Some(m) => m.to_string(),
    };
    json!({
        "connector": cid,
        "models": list.iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>(),
        "selected": sel,
        "recommended": rec,
        "error": err,
    })
}

// ── usage ────────────────────────────────────────────────────────────────────────────────────

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().trim_end_matches('%').parse().ok()))
}

fn key_of<'a>(m: &'a Map<String, Value>, keys: &[&str]) -> Option<(&'a str, &'a Value)> {
    for (k, v) in m {
        let n: String = k.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
        if keys.contains(&n.as_str()) && !v.is_null() {
            return Some((k.as_str(), v));
        }
    }
    None
}

/// "2026-12-21T20:00:00Z" or epoch seconds / milliseconds → (iso string, seconds from now).
fn reset_of(v: &Value) -> (Option<String>, Option<i64>) {
    if let Some(n) = num(v) {
        let secs = if n > 1e12 { n / 1000.0 } else { n };
        if secs > 1e9 {
            let left = secs as i64 - now_s() as i64;
            return (Some(crate::util::iso_utc(secs as u64)), Some(left.max(0)));
        }
    }
    if let Some(s) = v.as_str() {
        return (Some(s.to_string()), None);
    }
    (None, None)
}

/// Tolerant reader for `agy usage --json` (and similar shapes): every object that carries a
/// remaining / used share becomes one row.
pub fn usage_items(v: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    walk_usage(v, "", &mut out);
    out
}

fn walk_usage(v: &Value, parent: &str, out: &mut Vec<Value>) {
    match v {
        Value::Array(a) => {
            for x in a {
                walk_usage(x, parent, out);
            }
        }
        Value::Object(m) => {
            let label = key_of(m, &["modelgroup", "group", "model", "displayname", "name", "label", "limitname", "quota", "id"])
                .and_then(|(_, v)| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| parent.to_string());
            let remaining_frac = key_of(m, &["remainingfraction", "fractionremaining", "remainingratio"]).and_then(|(_, v)| num(v));
            let remaining_pct = key_of(m, &["remainingpercent", "remainingpercentage", "percentremaining", "percentleft", "leftpercent"]).and_then(|(_, v)| num(v));
            let used_pct = key_of(m, &["usedpercent", "usedpercentage", "percentused", "utilization", "usage"]).and_then(|(_, v)| num(v));
            let remaining = key_of(m, &["remaining", "left", "remainingcount", "remainingrequests"]).and_then(|(_, v)| num(v));
            let limit = key_of(m, &["limit", "total", "max", "quotalimit"]).and_then(|(_, v)| num(v));
            let rem = remaining_frac
                .map(|f| if f <= 1.0 { f * 100.0 } else { f })
                .or(remaining_pct.map(|p| if p <= 1.0 && remaining_frac.is_none() && p > 0.0 && p < 1.0 { p * 100.0 } else { p }))
                .or(used_pct.map(|u| 100.0 - if u <= 1.0 && u > 0.0 { u * 100.0 } else { u }))
                .or(match (remaining, limit) {
                    (Some(r), Some(l)) if l > 0.0 => Some(r / l * 100.0),
                    _ => None,
                });
            let found = rem.is_some() || remaining.is_some();
            if found && !label.is_empty() {
                let (reset_at, mut reset_in) =
                    key_of(m, &["resettime", "resetat", "resetsat", "reset", "resetsattime", "nextreset"]).map(|(_, v)| reset_of(v)).unwrap_or((None, None));
                if reset_in.is_none() {
                    reset_in = key_of(m, &["resetinseconds", "resetsinseconds", "secondsuntilreset", "resetin"]).and_then(|(_, v)| num(v)).map(|s| s as i64);
                }
                let window = key_of(m, &["window", "period", "windowname", "type"]).and_then(|(_, v)| v.as_str()).unwrap_or("");
                let detail = match (remaining, limit, rem) {
                    (Some(r), Some(l), _) => format!("{} / {}", r.round(), l.round()),
                    (Some(r), None, None) => format!("{} kaldı", r.round()),
                    _ => String::new(),
                };
                let detail = [window, detail.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
                out.push(json!({
                    "label": label,
                    "remaining_pct": rem.map(|r| (r.clamp(0.0, 100.0) * 10.0).round() / 10.0),
                    "used_pct": rem.map(|r| ((100.0 - r.clamp(0.0, 100.0)) * 10.0).round() / 10.0),
                    "resets_at": reset_at,
                    "resets_in_s": reset_in,
                    "detail": detail,
                }));
                return;
            }
            for (k, x) in m {
                let p = if label.is_empty() || label == parent { k.as_str() } else { label.as_str() };
                walk_usage(x, p, out);
            }
        }
        _ => {}
    }
}

/// Plain-text `agy usage` rows ("Gemini models   72% left   resets in 2h") as detail-only items.
fn usage_text_items(text: &str) -> Vec<Value> {
    let pct = regex::Regex::new(r"(\d{1,3}(?:\.\d+)?)\s*%").expect("regex");
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.chars().any(|c| c.is_alphabetic()))
        .filter(|l| pct.is_match(l))
        .take(8)
        .map(|l| {
            let p: Option<f64> = pct.captures(l).and_then(|c| c[1].parse().ok());
            let used = l.to_lowercase().contains("used") || l.to_lowercase().contains("kullan");
            let rem = p.map(|p| if used { 100.0 - p } else { p });
            let label = l.split("  ").next().unwrap_or(l).trim().to_string();
            json!({"label": label, "remaining_pct": rem, "used_pct": rem.map(|r| 100.0 - r), "resets_at": null, "resets_in_s": null, "detail": l})
        })
        .collect()
}

fn codex_home() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("CODEX_HOME") {
        return Some(PathBuf::from(h));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".codex"))
}

fn newest_jsonl(dir: &Path, depth: usize, best: &mut Option<(SystemTime, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if depth < 4 {
                newest_jsonl(&p, depth + 1, best);
            }
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            let t = md.modified().unwrap_or(UNIX_EPOCH);
            if best.as_ref().is_none_or(|(bt, _)| t > *bt) {
                *best = Some((t, p));
            }
        }
    }
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

fn window_label(minutes: Option<f64>, lang: &str) -> String {
    match minutes.map(|m| m.round() as i64) {
        Some(300) => if lang == "tr" { "5 saatlik limit".into() } else { "5-hour limit".into() },
        Some(10080) => if lang == "tr" { "Haftalık limit".into() } else { "Weekly limit".into() },
        Some(m) if m >= 1440 => format!("{} gün", m / 1440),
        Some(m) if m > 0 => format!("{} saat", (m as f64 / 60.0).round()),
        _ => "Limit".into(),
    }
}

/// The latest Codex rate limits from its session logs.
pub fn codex_usage(home: &Path, lang: &str) -> Option<(Vec<Value>, u64)> {
    let mut best = None;
    newest_jsonl(&home.join("sessions"), 0, &mut best);
    let (t, path) = best?;
    let data = std::fs::read(&path).ok()?;
    let tail = &data[data.len().saturating_sub(512 * 1024)..];
    let text = String::from_utf8_lossy(tail);
    for line in text.lines().rev() {
        if !line.contains("rate_limits") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let Some(rl) = find_key(&v, "rate_limits").filter(|r| r.is_object()) else { continue };
        let mut items = Vec::new();
        for k in ["primary", "secondary"] {
            let Some(w) = rl.get(k).filter(|w| w.is_object()) else { continue };
            let used = w.get("used_percent").and_then(num);
            let (reset_at, mut reset_in) = w.get("resets_at").map(reset_of).unwrap_or((None, None));
            if reset_in.is_none() {
                reset_in = w.get("resets_in_seconds").and_then(num).map(|s| s as i64);
            }
            items.push(json!({
                "label": window_label(w.get("window_minutes").and_then(num), lang),
                "remaining_pct": used.map(|u| (100.0 - u).clamp(0.0, 100.0)),
                "used_pct": used,
                "resets_at": reset_at,
                "resets_in_s": reset_in,
                "detail": "",
            }));
        }
        if !items.is_empty() {
            let at = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            return Some((items, at));
        }
    }
    None
}

/// The `usage` event body for a connector.
pub(crate) async fn usage(e: &Engine, cid: &str) -> Value {
    let lang = e.lang();
    let mut note = String::new();
    let mut err: Option<String> = None;
    let mut updated = now_s();
    let items: Vec<Value> = match CliKind::from_id(cid) {
        Some(CliKind::Agy) => match async {
            let _g = AGY_LOCK.lock().await;
            if e.busy() {
                return Err(e.m("Not while a task runs; refresh afterwards.", "Görev çalışırken okunmuyor; bitince yenile."));
            }
            super::session::suspend(&e.arc());
            run_cli(CliKind::Agy, &["usage", "--json"], 30).await
        }
        .await
        {
            Ok(text) => {
                let start = text.find(['{', '[']).unwrap_or(0);
                match serde_json::Deserializer::from_str(&text[start..]).into_iter::<Value>().next() {
                    Some(Ok(v)) => usage_items(&v),
                    _ => usage_text_items(&text),
                }
            }
            Err(er) => {
                let low = er.to_lowercase();
                err = Some(if low.contains("unknown") || low.contains("usage") && low.contains("command") {
                    e.m("This Antigravity CLI is too old for `agy usage` (needs 1.5.22+); update it.", "Bu Antigravity CLI `agy usage` için eski (1.5.22+ gerekir); güncelle.")
                } else {
                    er
                });
                vec![]
            }
        },
        Some(CliKind::Codex) => match codex_home().and_then(|h| codex_usage(&h, &lang)) {
            Some((items, at)) => {
                updated = at;
                note = e.m("From Codex's last session.", "Codex'in son oturumundan.");
                items
            }
            None => {
                note = e.m("Codex reports its limits after a task; run one first.", "Codex limitlerini bir görevden sonra bildiriyor; önce bir görev çalıştır.");
                vec![]
            }
        },
        Some(CliKind::Claude) => {
            note = e.m(
                "Claude Code shows its plan limits only in its own /usage screen: open it with the button and type /usage.",
                "Claude Code plan limitlerini yalnızca kendi /usage ekranında gösteriyor: düğmeyle aç ve /usage yaz.",
            );
            vec![]
        }
        Some(CliKind::Gemini) => {
            note = e.m("Gemini CLI: no personal sign-in any more.", "Gemini CLI: kişisel giriş artık yok.");
            vec![]
        }
        None => {
            err = Some(format!("unknown connector: {cid}"));
            vec![]
        }
    };
    if items.is_empty() && err.is_none() && note.is_empty() {
        note = e.m("No quota information was reported.", "Kota bilgisi gelmedi.");
    }
    json!({"connector": cid, "items": items, "note": note, "error": err, "updated_at": updated})
}

// ── one-click install / sign-in ─────────────────────────────────────────────────────────────

/// Open a visible terminal for the user (install script or sign-in).
pub(crate) fn setup(e: &Engine, cid: &str, action: &str) -> Value {
    let Some(kind) = CliKind::from_id(cid) else {
        return json!({"connector": cid, "action": action, "state": "error", "detail": format!("unknown connector: {cid}")});
    };
    let exe = kind.exe();
    if !cfg!(windows) && kind != CliKind::Gemini {
        let lang = e.lang();
        return match unix_line(kind, action, exe.as_deref()) {
            Some(line) => started(e, cid, action, open_terminal(&unix_title(kind, action, &lang), &line)),
            None => not_there(e, cid, action, kind),
        };
    }
    let (title, line): (String, Option<String>) = match (kind, action) {
        (CliKind::Agy, "install") => {
            let bat = e.exe_path.parent().map(|d| d.join("antigravity-kur.bat")).filter(|p| p.exists());
            match bat {
                Some(b) => ("phase · Antigravity kurulumu".into(), Some(format!("\"{}\"", b.display()))),
                None => (
                    "phase · Antigravity kurulumu".into(),
                    Some("powershell -NoProfile -ExecutionPolicy Bypass -Command \"irm https://antigravity.google/cli/install.ps1 | iex\"".into()),
                ),
            }
        }
        (CliKind::Agy, _) => ("phase · Antigravity giriş".into(), exe.map(|x| format!("\"{x}\" login"))),
        (CliKind::Claude, "install") => (
            "phase · Claude Code kurulumu".into(),
            Some("powershell -NoProfile -ExecutionPolicy Bypass -Command \"irm https://claude.ai/install.ps1 | iex\"".into()),
        ),
        (CliKind::Claude, _) => ("phase · Claude Code".into(), exe.map(|x| format!("\"{x}\""))),
        (CliKind::Codex, "install") => ("phase · Codex kurulumu".into(), Some("npm install -g @openai/codex".into())),
        (CliKind::Codex, _) => ("phase · Codex giriş".into(), exe.map(|x| format!("\"{x}\" login"))),
        (CliKind::Gemini, _) => {
            return json!({"connector": cid, "action": action, "state": "error", "detail": e.m(
                "Gemini CLI no longer accepts personal Google sign-in; choose Antigravity.",
                "Gemini CLI kişisel Google girişini kapattı; Antigravity'yi seç.")});
        }
    };
    let Some(line) = line else { return not_there(e, cid, action, kind) };
    started(e, cid, action, open_terminal(&title, &line))
}

fn not_there(e: &Engine, cid: &str, action: &str, kind: CliKind) -> Value {
    json!({"connector": cid, "action": action, "state": "error",
           "detail": e.m(&format!("{} is not installed yet: install it first.", kind.label()),
                         &format!("{} henüz kurulu değil: önce kur.", kind.label()))})
}

fn started(e: &Engine, cid: &str, action: &str, opened: Result<(), String>) -> Value {
    match opened {
        Ok(()) => {
            log::info!("setup {cid} {action}: terminal opened");
            // pick up the new install / sign-in when the user is done with the terminal
            let w = e.arc();
            e.spawn(async move {
                for secs in [20u64, 60, 120] {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    let ww = w.clone();
                    let _ = tokio::task::spawn_blocking(move || ww.refresh_connectors(true)).await;
                    w.emit_hello();
                }
            });
            json!({"connector": cid, "action": action, "state": "started",
                   "detail": e.m("A terminal opened: finish there.", "Terminal açıldı, işlemi orada tamamla.")})
        }
        Err(er) => json!({"connector": cid, "action": action, "state": "error", "detail": er}),
    }
}

#[cfg(windows)]
fn open_terminal(title: &str, line: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let title = title.replace('"', "'");
    std::process::Command::new("cmd.exe")
        .raw_arg(format!("/c start \"{title}\" cmd.exe /k {line}"))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{e}"))
}

// ── … on Linux and on a Mac (the texts are made everywhere, so that every system tests them) ──────

/// A word for `sh`.
fn sh(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn unix_title(kind: CliKind, action: &str, lang: &str) -> String {
    let what = match (action, lang) {
        ("install", "tr") => "kurulum",
        ("install", _) => "set-up",
        (_, "tr") => "giriş",
        _ => "sign-in",
    };
    format!("phase · {} · {what}", kind.label())
}

/// What the terminal runs: each maker's own install line (antigravity.google/docs/cli,
/// code.claude.com/docs/en/setup, github.com/openai/codex), all of which put the program into
/// `~/.local/bin`; then its sign-in. None: it is not installed.
fn unix_line(kind: CliKind, action: &str, exe: Option<&str>) -> Option<String> {
    Some(match (kind, action) {
        (CliKind::Agy, "install") => "curl -fsSL https://antigravity.google/cli/install.sh | bash\n[ -x \"$HOME/.local/bin/agy\" ] && \"$HOME/.local/bin/agy\" login".into(),
        (CliKind::Claude, "install") => "curl -fsSL https://claude.ai/install.sh | bash".into(),
        (CliKind::Codex, "install") => "curl -fsSL https://chatgpt.com/codex/install.sh | sh".into(),
        (CliKind::Agy | CliKind::Codex, _) => format!("{} login", sh(exe?)),
        (CliKind::Claude, _) => sh(exe?),
        (CliKind::Gemini, _) => return None,
    })
}

/// The script a terminal is given. A Mac's Terminal keeps its window when the script has ended,
/// the others close it: they wait for Enter.
#[cfg_attr(windows, allow(dead_code))]
fn unix_script(title: &str, line: &str, mac: bool) -> String {
    let wait = if mac { "" } else { "\nprintf '\\n[Enter] '\nread -r _\n" };
    format!("#!/bin/bash\nexport PATH=\"$HOME/.local/bin:$PATH\"\nprintf '\\033]0;%s\\007' {t}\nprintf '%s\\n\\n' {t}\n{line}\n{wait}", t = sh(title))
}

/// The terminals of Linux and what stands before a command there, the user's own choice first.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("gnome-terminal", &["--"]),
    ("ptyxis", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("kitty", &[]),
    ("alacritty", &["-e"]),
    ("foot", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("xterm", &["-e"]),
];

#[cfg(not(windows))]
fn open_terminal(title: &str, line: &str) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let mac = cfg!(target_os = "macos");
    // in a folder only the user can write to: nobody puts another script in its place
    let dir = std::env::temp_dir().join(format!("phase-setup-{}", crate::util::short_id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).map_err(|e| format!("{e}"))?;
    let file = dir.join("phase-setup.command");
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o700).open(&file).map_err(|e| format!("{e}"))?;
    std::io::Write::write_all(&mut f, unix_script(title, line, mac).as_bytes()).map_err(|e| format!("{e}"))?;
    drop(f);
    let quiet = |mut c: std::process::Command| {
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|mut child| {
            // (nobody waits for it otherwise, and it would stay as a zombie)
            std::thread::spawn(move || child.wait());
        })
    };
    if mac {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg("-a").arg("Terminal").arg(&file);
        return quiet(c).map_err(|e| format!("Terminal: {e}"));
    }
    for (name, before) in TERMINALS {
        let Some(exe) = super::cli::find_exe(&[name], "") else { continue };
        let mut c = std::process::Command::new(&exe);
        c.args(*before).arg("/bin/bash").arg(&file);
        match quiet(c) {
            Ok(()) => return Ok(()),
            Err(e) => log::info!("setup: {name}: {e}"),
        }
    }
    Err(format!("no terminal was found; run this in one: {}", line.replace('\n', " ; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_unix_terminal_runs() {
        let l = |k, a: &str, x: Option<&str>| unix_line(k, a, x).unwrap_or("-".into());
        assert!(l(CliKind::Agy, "install", None).starts_with("curl -fsSL https://antigravity.google/cli/install.sh | bash\n"));
        assert_eq!(l(CliKind::Claude, "install", None), "curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(l(CliKind::Codex, "install", None), "curl -fsSL https://chatgpt.com/codex/install.sh | sh");
        assert_eq!(l(CliKind::Codex, "login", Some("/home/o'neil/.local/bin/codex")), "'/home/o'\\''neil/.local/bin/codex' login");
        assert_eq!((l(CliKind::Claude, "login", None), l(CliKind::Gemini, "install", None)), ("-".into(), "-".to_string()));
        assert_eq!((unix_title(CliKind::Agy, "install", "tr"), unix_title(CliKind::Codex, "login", "en")), ("phase · Antigravity · kurulum".into(), "phase · Codex · sign-in".to_string()));
        let s = unix_script("phase · Codex · sign-in", "'codex' login", false);
        assert!(s.starts_with("#!/bin/bash\n") && s.contains("\n'codex' login\n") && s.contains("read -r _") && !unix_script("x", "y", true).contains("read -r"));
        assert!(TERMINALS.iter().position(|t| t.0 == "xdg-terminal-exec") == Some(0) && TERMINALS.iter().any(|t| t.0 == "xterm"));
    }

    #[test]
    fn agy_models_list() {
        // real output
        let out = "gemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-xhigh\tGemini Neon (XHigh)\ngemini-4-neon-medium\tGemini Neon (Medium)\n\
                   gemini-4-neon-low\tGemini Neon (Low)\ngemini-4-carbon-medium\tGemini Carbon (Medium)\ngemini-4-hydrogen-low\tGemini Hydrogen (Low)\n\
                   claude-opus-5-5-thinking\tClaude Opus 5.5 (Thinking)\nAvailable models:\n";
        let l = parse_agy_models(out);
        assert_eq!(l.len(), 7);
        assert_eq!(l[0], ("gemini-4-neon-high".into(), "Gemini Neon (High)".into()));
        assert!(l.iter().any(|(s, _)| s == "gemini-4-hydrogen-low"));
        assert_eq!(pick_fast_model(out).as_deref(), Some("gemini-4-hydrogen-low"));
    }

    #[test]
    fn usage_shapes() {
        let v = json!({"quotas": [
            {"modelGroup": "Gemini models", "remainingFraction": 0.72, "resetTime": "2026-12-21T20:00:00Z", "window": "5h"},
            {"model_group": "Claude & GPT", "remaining_fraction": 0.05, "reset_in_seconds": 3600}
        ]});
        let items = usage_items(&v);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["label"], "Gemini models");
        assert_eq!(items[0]["remaining_pct"], 72.0);
        assert_eq!(items[0]["resets_at"], "2026-12-21T20:00:00Z");
        assert_eq!(items[1]["resets_in_s"], 3600);
        let v2 = json!([{"name": "Requests", "used_percent": 40}, {"name": "Credits", "remaining": 120, "limit": 400}]);
        let it2 = usage_items(&v2);
        assert_eq!(it2[0]["remaining_pct"], 60.0);
        assert_eq!(it2[1]["remaining_pct"], 30.0);
        assert_eq!(it2[1]["detail"], "120 / 400");
        let txt = usage_text_items("Model group      Left    Resets\nGemini models    72%     in 2h\nClaude/GPT  5% left\n");
        assert_eq!(txt.len(), 2);
        assert_eq!(txt[0]["remaining_pct"], 72.0);
    }

    #[test]
    fn codex_rate_limits_from_session_logs() {
        let home = std::env::temp_dir().join(format!("phase-codex-{}", crate::util::short_id()));
        let d = home.join("sessions/2026/12/21");
        std::fs::create_dir_all(&d).unwrap();
        let line = json!({"timestamp": "2026-12-21T12:00:00Z", "type": "event_msg", "payload": {"type": "token_count",
            "rate_limits": {"primary": {"used_percent": 25.0, "window_minutes": 300, "resets_at": 4102444800u64},
                            "secondary": {"used_percent": 61.0, "window_minutes": 10080, "resets_in_seconds": 7200}}}});
        std::fs::write(d.join("rollout-a.jsonl"), format!("{{\"type\":\"session_meta\"}}\n{line}\n")).unwrap();
        let (items, _) = codex_usage(&home, "tr").unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["label"], "5 saatlik limit");
        assert_eq!(items[0]["remaining_pct"], 75.0);
        assert_eq!(items[0]["resets_at"], "2100-01-01T00:00:00Z");
        assert_eq!(items[1]["label"], "Haftalık limit");
        assert_eq!(items[1]["resets_in_s"], 7200);
        assert!(codex_usage(&home.join("nope"), "tr").is_none());
    }
}

// ── connection test (v1.0) ───────────────────────────────────────────────────────────────────

/// phase's own MCP server, as an agent sees it: `<phase.exe> mcp`, initialize, tools/list.
/// Ok((tools, ms)).
pub(crate) async fn mcp_selftest(exe: &Path) -> Result<(usize, u64), String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    if !exe.is_file() {
        return Err(format!("{} not found", exe.display()));
    }
    let t0 = Instant::now();
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("mcp").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("{e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let msgs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "phase-selftest", "version": crate::VERSION}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ];
    for m in msgs {
        stdin.write_all(format!("{m}\n").as_bytes()).await.map_err(|e| format!("{e}"))?;
    }
    stdin.flush().await.map_err(|e| format!("{e}"))?;
    let mut lines = BufReader::new(stdout).lines();
    let read = async {
        while let Ok(Some(l)) = lines.next_line().await {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                if v["id"] == 2 {
                    return v["result"]["tools"].as_array().map(|a| a.len()).ok_or_else(|| format!("tools/list: {}", v["error"]));
                }
            }
        }
        Err("the MCP server closed without answering".to_string())
    };
    let r = tokio::time::timeout(Duration::from_secs(12), read).await.map_err(|_| "no answer in 12 s".to_string())?;
    drop(stdin);
    let _ = child.kill().await;
    r.map(|n| (n, t0.elapsed().as_millis() as u64))
}

/// "Bağlantıyı test et": installed → runs → signed in → phase's MCP server answers → (Antigravity)
/// the warm agent. Each check is emitted as it finishes (`connector_test`).
pub(crate) async fn test(e: &std::sync::Arc<Engine>, cid: &str) {
    let Some(kind) = CliKind::from_id(cid) else { return };
    let lang = e.lang();
    let tr = |en: &str, tr_: &str| crate::safety::msg(&lang, en, tr_);
    let mut checks: Vec<Value> = Vec::new();
    let send = |checks: &Vec<Value>, done: bool| e.emit("connector_test", json!({"connector": cid, "checks": checks, "done": done}));
    let check = |id: &str, ok: Option<bool>, detail: String| json!({"id": id, "ok": ok, "detail": detail.chars().take(220).collect::<String>()});
    // 1) installed
    let Some(path) = kind.exe() else {
        checks.push(check("exe", Some(false), kind.install_hint(&lang)));
        send(&checks, true);
        return;
    };
    checks.push(check("exe", Some(true), path.clone()));
    send(&checks, false);
    // 2) runs
    let v = run_cli(kind, &["--version"], 15).await;
    match &v {
        Ok(t) => checks.push(check("version", Some(true), t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("ok").to_string())),
        Err(er) => checks.push(check("version", Some(false), er.clone())),
    }
    send(&checks, false);
    // 3) signed in
    let signin = match kind {
        CliKind::Agy => match refresh_agy_models(e).await {
            Ok(()) => {
                let n = AGY_MODELS.lock().as_ref().map(|(_, l, _)| l.len()).unwrap_or(0);
                check("signin", Some(true), tr(&format!("signed in · {n} models"), &format!("giriş yapılmış · {n} model")))
            }
            Err(er) if e.busy() => check("signin", None, er),
            Err(er) => check("signin", Some(false), format!("{er} — {}", tr("sign in with the button above", "yukarıdaki düğmeyle giriş yap"))),
        },
        CliKind::Codex => match run_cli(kind, &["login", "status"], 15).await {
            Ok(t) if t.to_lowercase().contains("logged in") => check("signin", Some(true), t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()),
            Ok(t) => check("signin", Some(false), t.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()),
            Err(er) => check("signin", Some(false), er),
        },
        CliKind::Claude => check("signin", None, tr("checked on the first task", "ilk görevde anlaşılır")),
        CliKind::Gemini => check("signin", Some(false), tr(
            "Gemini CLI no longer accepts personal Google sign-in; use Antigravity.",
            "Gemini CLI kişisel Google girişini kapattı; Antigravity'yi kullan.",
        )),
    };
    checks.push(signin);
    send(&checks, false);
    // 4) phase's MCP server, the way the agent starts it
    match mcp_selftest(&e.exe_path).await {
        Ok((n, ms)) => checks.push(check("mcp", Some(n >= 5), tr(&format!("{n} tools · {ms} ms"), &format!("{n} araç · {ms} ms")))),
        Err(er) => checks.push(check("mcp", Some(false), er)),
    }
    send(&checks, kind != CliKind::Agy);
    // 5) the warm agent (Antigravity)
    if kind == CliKind::Agy {
        // it stepped aside for the sign-in check: give it a few seconds to come back
        let tw = Instant::now();
        while e.prefs.lock().warm && tw.elapsed() < Duration::from_secs(8) {
            let st = e.warm.lock().status();
            if st["spare"].is_object() || st["hot"].is_object() || !st["disabled"].is_null() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let (on, st) = (e.prefs.lock().warm, e.warm.lock().status());
        let c = if !on {
            check("warm", None, tr("off in the settings", "ayarlarda kapalı"))
        } else if let Some(d) = st["disabled"].as_str() {
            check("warm", Some(false), format!("{} {d}", tr("not available on this PC (one-shot runs):", "bu bilgisayarda çalışmadı (tek seferlik çalışma):")))
        } else if st["hot"].is_object() {
            check("warm", Some(true), tr("ready — the last task's agent is waiting", "hazır — son görevin ajanı bekliyor"))
        } else if st["spare"]["primed"] == true {
            check("warm", Some(true), tr("ready and primed", "hazır ve ısınmış"))
        } else if st["spare"]["priming"] == true {
            check("warm", None, tr("warming up (Google is answering slowly)…", "ısınıyor (Google yavaş cevap veriyor)…"))
        } else if st["spare"].is_object() {
            check("warm", Some(true), tr("ready", "hazır"))
        } else {
            super::session::ensure_spare(e, Duration::ZERO);
            check("warm", None, tr("starting…", "başlıyor…"))
        };
        checks.push(c);
        send(&checks, true);
    }
}
