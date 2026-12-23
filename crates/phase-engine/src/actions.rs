//! Action schema and lenient normalization (port of phase/core/actions.py).
//!
//! Different models write the same thing differently ("left_click", "coordinate": [x, y],
//! "press": "Enter" …). Everything is turned into one canonical form; fewer error/retry turns is
//! real speed.

use crate::os::Os;
use crate::util::{as_text, int, num, truthy};
use serde_json::{json, Map, Value};

pub const ACTION_TYPES: [&str; 14] = [
    "click", "move", "drag", "type", "key", "scroll", "wait", "focus", "launch", "highlight", "clipboard", "window", "done",
    "ask",
];

/// Window operations of the `window` action.
pub const WINDOW_OPS: [&str; 7] = ["focus", "minimize", "maximize", "restore", "close", "move", "resize"];

fn type_alias(t: &str) -> Option<(&'static str, Option<&'static str>, Option<u32>)> {
    // (canonical type, button, count)
    Some(match t {
        "left_click" | "leftclick" | "tap" => ("click", None, None),
        "right_click" | "rightclick" => ("click", Some("right"), None),
        "middle_click" => ("click", Some("middle"), None),
        "double_click" | "doubleclick" | "dblclick" => ("click", None, Some(2)),
        "triple_click" | "tripleclick" => ("click", None, Some(3)),
        "press_hold" | "long_press" | "hold" | "mouse_hold" => ("click", None, None),
        "hover" | "mouse_move" | "move_mouse" => ("move", None, None),
        "left_click_drag" | "drag_and_drop" | "drag_drop" | "drag_select" | "select" | "select_text" | "stroke" => ("drag", None, None),
        "write" | "input" | "type_text" | "fill" => ("type", None, None),
        "press" | "hotkey" | "keypress" | "key_press" | "shortcut" => ("key", None, None),
        "sleep" | "pause" => ("wait", None, None),
        "switch_window" | "activate" | "focus_window" => ("focus", None, None),
        "minimize" | "maximize" | "restore" | "close_window" | "move_window" | "resize_window" | "window_op" => ("window", None, None),
        "get_clipboard" | "clipboard_get" | "set_clipboard" | "clipboard_set" | "copy_text" | "read_clipboard" => ("clipboard", None, None),
        "wait_for" | "wait_text" | "wait_for_text" | "wait_element" => ("wait", None, None),
        "open" | "open_app" | "start" | "run" => ("launch", None, None),
        "annotate" | "point" | "show" => ("highlight", None, None),
        "finish" | "complete" | "stop" | "answer" => ("done", None, None),
        "ask_user" | "question" => ("ask", None, None),
        _ => return None,
    })
}

pub fn key_alias(k: &str) -> &str {
    match k {
        "control" | "ctl" | "strg" | "cmd" | "command" => "ctrl",
        "meta" | "super" | "windows" => "win",
        "option" | "opt" => "alt",
        "return" | "kp_enter" => "enter",
        "esc" => "escape",
        "del" => "delete",
        "ins" => "insert",
        "pgup" | "page_up" => "pageup",
        "pgdn" | "page_down" => "pagedown",
        "arrowup" | "arrow_up" => "up",
        "arrowdown" | "arrow_down" => "down",
        "arrowleft" | "arrow_left" => "left",
        "arrowright" | "arrow_right" => "right",
        "back" | "bksp" => "backspace",
        "spacebar" | " " => "space",
        "caps_lock" => "capslock",
        "print" | "prtsc" | "prtscr" => "printscreen",
        other => other,
    }
}

/// … on `os`: on a Mac the command key is a key of its own, not another name for Ctrl.
fn key_alias_on(k: &str, os: Os) -> &str {
    match k {
        "cmd" | "command" | "meta" | "super" | "windows" | "win" if os.mac() => "cmd",
        k => key_alias(k),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Id(i64),
    Pt(f64, f64),
    /// a point in the view of that monitor (1 = the main one), whatever view came last
    On(i64, f64, f64),
}

impl Target {
    pub fn to_json(&self) -> Value {
        match *self {
            Target::Id(i) => json!({ "id": i }),
            Target::Pt(x, y) => json!({ "x": x, "y": y }),
            Target::On(m, x, y) => json!({ "x": x, "y": y, "monitor": m }),
        }
    }
}

/// Canonical action (only the fields of its `kind` are meaningful).
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub kind: &'static str,
    pub target: Option<Target>,
    pub to: Option<Target>,
    pub button: &'static str,
    pub count: u32,
    pub modifiers: Vec<String>,
    pub text: String,
    pub clear: bool,
    pub enter: bool,
    pub keys: String,
    pub repeat: u32,
    pub direction: &'static str,
    pub amount: u32,
    pub until: &'static str,
    pub ms: u32,
    pub window: String,
    pub app: String,
    pub label: String,
    pub summary: String,
    pub success: bool,
    pub question: String,
    /// click: press-and-hold ms (0 = normal click); key: hold the combo this long.
    pub hold_ms: u32,
    /// type: "auto" | "keys" | "paste" | "human".
    pub type_mode: &'static str,
    /// scroll: "notch" | "line" | "page".
    pub unit: &'static str,
    /// clipboard: "get" | "set"; window: one of [`WINDOW_OPS`].
    pub op: &'static str,
    /// window: exact process id (0 = match by `window`).
    pub pid: u32,
    /// window move/resize (screenshot pixels; w/h ≤ 0 keep the size).
    pub rect: Option<(f64, f64, f64, f64)>,
    /// window move/resize: x,y are of this monitor (1 = the main one); without x,y it goes there.
    pub monitor: Option<i64>,
    /// drag (v1.4): where to pause on the way (a taskbar button that brings its window up).
    pub via: Option<Target>,
    /// drag: "" = on the target, "before" / "after" = next to it (reordering).
    pub drop: &'static str,
    /// drag: selecting text or drawing — exact line, no nudge.
    pub exact: bool,
    /// drag: a pen stroke through these points (screenshot pixels), start and end included.
    pub path: Vec<(f64, f64)>,
    /// wait for words: the agent said how long; without that a screen that stands still ends it
    /// (v2.0).
    pub patient: bool,
}

impl Action {
    fn new(kind: &'static str) -> Self {
        Action {
            kind,
            target: None,
            to: None,
            button: "left",
            count: 1,
            modifiers: vec![],
            text: String::new(),
            clear: false,
            enter: false,
            keys: String::new(),
            repeat: 1,
            direction: "down",
            amount: 5,
            until: "time",
            ms: 0,
            window: String::new(),
            app: String::new(),
            label: String::new(),
            summary: String::new(),
            success: true,
            question: String::new(),
            hold_ms: 0,
            type_mode: "auto",
            unit: "notch",
            op: "",
            pid: 0,
            rect: None,
            monitor: None,
            via: None,
            drop: "",
            exact: false,
            path: vec![],
            patient: false,
        }
    }

    /// The normalized dict, shaped like the Python one (sent to the UI in `action` events).
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("type".into(), json!(self.kind));
        let tg = |t: &Option<Target>| t.map(|t| t.to_json()).unwrap_or(Value::Null);
        match self.kind {
            "click" => {
                m.insert("target".into(), tg(&self.target));
                m.insert("button".into(), json!(self.button));
                m.insert("count".into(), json!(self.count));
                m.insert("modifiers".into(), json!(self.modifiers));
                if self.hold_ms > 0 {
                    m.insert("hold_ms".into(), json!(self.hold_ms));
                }
            }
            "move" => {
                m.insert("target".into(), tg(&self.target));
                if self.ms > 0 {
                    m.insert("ms".into(), json!(self.ms));
                }
            }
            "drag" => {
                m.insert("target".into(), tg(&self.target));
                m.insert("to".into(), tg(&self.to));
                m.insert("button".into(), json!(self.button));
                if self.via.is_some() {
                    m.insert("via".into(), tg(&self.via));
                }
                if !self.drop.is_empty() {
                    m.insert("drop".into(), json!(self.drop));
                }
                if self.exact {
                    m.insert("exact".into(), json!(true));
                }
                if !self.modifiers.is_empty() {
                    m.insert("modifiers".into(), json!(self.modifiers));
                }
            }
            "type" => {
                m.insert("text".into(), json!(self.text));
                m.insert("target".into(), tg(&self.target));
                m.insert("clear".into(), json!(self.clear));
                m.insert("enter".into(), json!(self.enter));
                m.insert("mode".into(), json!(self.type_mode));
            }
            "key" => {
                m.insert("keys".into(), json!(self.keys));
                m.insert("repeat".into(), json!(self.repeat));
                if self.hold_ms > 0 {
                    m.insert("hold_ms".into(), json!(self.hold_ms));
                }
            }
            "scroll" => {
                m.insert("target".into(), tg(&self.target));
                m.insert("direction".into(), json!(self.direction));
                m.insert("amount".into(), json!(self.amount));
                m.insert("unit".into(), json!(self.unit));
                if !self.modifiers.is_empty() {
                    m.insert("modifiers".into(), json!(self.modifiers));
                }
            }
            "wait" => {
                m.insert("until".into(), json!(self.until));
                m.insert("ms".into(), json!(self.ms));
                if !self.text.is_empty() {
                    m.insert("text".into(), json!(self.text));
                }
            }
            "clipboard" => {
                m.insert("op".into(), json!(self.op));
                if self.op == "set" {
                    m.insert("text".into(), json!(self.text));
                }
            }
            "window" => {
                m.insert("op".into(), json!(self.op));
                m.insert("window".into(), json!(self.window));
                if self.pid > 0 {
                    m.insert("pid".into(), json!(self.pid));
                }
                if let Some((x, y, w, h)) = self.rect {
                    m.insert("rect".into(), json!([x, y, w, h]));
                }
                if let Some(n) = self.monitor {
                    m.insert("monitor".into(), json!(n));
                }
            }
            "focus" => {
                m.insert("window".into(), json!(self.window));
            }
            "launch" => {
                m.insert("app".into(), json!(self.app));
            }
            "highlight" => {
                m.insert("target".into(), tg(&self.target));
                m.insert("label".into(), json!(self.label));
                m.insert("ms".into(), json!(self.ms));
            }
            "done" => {
                m.insert("summary".into(), json!(self.summary));
                m.insert("success".into(), json!(self.success));
            }
            "ask" => {
                m.insert("question".into(), json!(self.question));
            }
            _ => {}
        }
        Value::Object(m)
    }
}

fn get<'a>(raw: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    raw.get(k)
}

/// First present (non-null) value among keys, like chained `raw.get(a, raw.get(b, ...))`.
fn first<'a>(raw: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    for k in keys {
        if let Some(v) = raw.get(*k) {
            return Some(v);
        }
    }
    None
}

/// `monitor` / `to_monitor` … of an action (the end of a drag: its own, else the start's).
fn monitor(raw: &Map<String, Value>, p: &str) -> Option<i64> {
    [format!("{p}monitor"), format!("{p}screen"), "monitor".to_string()].iter().find_map(|k| int(raw.get(k))).filter(|n| (1..=16).contains(n))
}

fn target(raw: &Map<String, Value>, p: &str) -> Option<Target> {
    match (place(raw, p)?, monitor(raw, p)) {
        (Target::Pt(x, y), Some(n)) => Some(Target::On(n, x, y)),
        (t, _) => Some(t),
    }
}

fn place(raw: &Map<String, Value>, p: &str) -> Option<Target> {
    for k in ["id", "element", "element_id", "ref", "index", "mark", "som"] {
        let key = format!("{p}{k}");
        if let Some(v) = raw.get(&key) {
            if v.is_null() {
                continue;
            }
            if let Value::Object(o) = v {
                return target(o, "");
            }
            let iv = if let Value::String(s) = v {
                let s = s.trim().trim_start_matches(['[', '#']).trim_end_matches(']');
                int(Some(&Value::String(s.to_string())))
            } else {
                int(Some(v))
            };
            if let Some(i) = iv {
                return Some(Target::Id(i));
            }
        }
    }
    for k in ["coordinate", "coordinates", "coords", "point", "position", "pos", "xy"] {
        let key = format!("{p}{k}");
        match raw.get(&key) {
            Some(Value::Array(a)) if a.len() >= 2 => {
                if let (Some(x), Some(y)) = (num(a.first()), num(a.get(1))) {
                    return Some(Target::Pt(x, y));
                }
            }
            Some(Value::Object(o)) => {
                if let Some(t) = target(o, "") {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    let x = num(raw.get(&format!("{p}x")));
    let y = num(raw.get(&format!("{p}y")));
    match (x, y) {
        (Some(x), Some(y)) => Some(Target::Pt(x, y)),
        _ => None,
    }
}

fn obj_target(v: Option<&Value>) -> Option<Target> {
    match v {
        Some(Value::Object(o)) => target(o, ""),
        _ => None,
    }
}

pub fn normalize_keys(keys: Option<&Value>) -> Result<String, String> {
    normalize_keys_on(keys, Os::Windows)
}

fn normalize_keys_on(keys: Option<&Value>, os: Os) -> Result<String, String> {
    let parts: Vec<String> = match keys {
        Some(Value::Array(a)) => a.iter().map(as_text).collect(),
        other => {
            let s = other.map(as_text).unwrap_or_default();
            let s = s.trim();
            if s.is_empty() {
                return Err("key: 'keys' is empty".into());
            }
            if s.chars().count() == 1 {
                let c = s.chars().next().unwrap();
                return Ok(if c.is_alphabetic() { s.to_lowercase() } else { s.to_string() });
            }
            let sep = if s.contains('+') {
                '+'
            } else if s.trim_matches('-').contains('-') && s.chars().count() > 2 {
                '-'
            } else {
                ' '
            };
            let mut p: Vec<String> = if sep != ' ' {
                s.split(sep).filter(|x| !x.is_empty()).map(String::from).collect()
            } else {
                s.split_whitespace().map(String::from).collect()
            };
            if p.is_empty() {
                p.push(s.to_string());
            }
            p
        }
    };
    let out: Vec<String> = parts
        .iter()
        .map(|p| p.trim().to_lowercase())
        .map(|k| key_alias_on(&k, os).to_string())
        .filter(|k| !k.is_empty())
        .collect();
    if out.is_empty() {
        return Err("key: could not parse keys".into());
    }
    Ok(out.join("+"))
}

fn clamp(v: i64, lo: i64, hi: i64) -> i64 {
    v.max(lo).min(hi)
}

pub fn normalize_action(raw: &Value) -> Result<Action, String> {
    normalize_action_on(raw, Os::Windows)
}

/// [`normalize_action`] with the keys as they are named on `os`.
pub fn normalize_action_on(raw: &Value, os: Os) -> Result<Action, String> {
    let parsed;
    let raw = match raw {
        Value::String(s) => {
            parsed = serde_json::from_str::<Value>(s).map_err(|_| {
                let short: String = s.chars().take(60).collect();
                format!("action is not an object: {}", crate::util::py_repr(&short))
            })?;
            &parsed
        }
        v => v,
    };
    let raw = raw.as_object().ok_or_else(|| "action must be an object".to_string())?;
    let t0 = first(raw, &["type", "action", "name"])
        .filter(|v| truthy(Some(v)))
        .map(as_text)
        .unwrap_or_default();
    let mut t = t0.trim().to_lowercase().replace(['-', ' '], "_");
    let mut ex_button: Option<&'static str> = None;
    let mut ex_count: Option<u32> = None;
    let orig = t.clone();
    if let Some((c, b, n)) = type_alias(&t) {
        t = c.to_string();
        ex_button = b;
        ex_count = n;
    }
    let kind = ACTION_TYPES
        .iter()
        .find(|k| **k == t)
        .copied()
        .ok_or_else(|| format!("unknown action type {}; use one of {}", crate::util::py_repr(&t), ACTION_TYPES.join(", ")))?;
    let mut a = Action::new(kind);
    let tgt = target(raw, "");
    match kind {
        "click" => {
            a.target = tgt;
            if tgt.is_none() {
                return Err("click needs id or x,y".into());
            }
            let b = get(raw, "button")
                .filter(|v| truthy(Some(v)))
                .map(|v| as_text(v).to_lowercase())
                .unwrap_or_else(|| ex_button.unwrap_or("left").to_string());
            a.button = match b.as_str() {
                "right" => "right",
                "middle" => "middle",
                _ => "left",
            };
            let c = int(first(raw, &["count"]).or_else(|| raw.get("clicks"))).unwrap_or(ex_count.unwrap_or(1) as i64);
            a.count = clamp(if c == 0 { 1 } else { c }, 1, 3) as u32;
            let mods = first(raw, &["modifiers"]).filter(|v| truthy(Some(v))).or_else(|| raw.get("hold"));
            a.modifiers = match mods {
                Some(Value::String(s)) => normalize_keys_on(Some(&Value::String(s.clone())), os)
                    .map(|k| k.split('+').map(String::from).collect())
                    .unwrap_or_default(),
                Some(Value::Array(arr)) => arr.iter().map(|m| key_alias_on(&as_text(m).to_lowercase(), os).to_string()).collect(),
                _ => vec![],
            };
            a.modifiers.retain(|m| !m.is_empty());
            let hold = int(first(raw, &["hold_ms"]).or_else(|| raw.get("duration_ms")).or_else(|| raw.get("press_ms")));
            let default_hold = if ["press_hold", "long_press", "hold", "mouse_hold"].contains(&orig.as_str()) { 800 } else { 0 };
            a.hold_ms = clamp(hold.unwrap_or(default_hold), 0, 10_000) as u32;
        }
        "move" => {
            a.target = tgt;
            if tgt.is_none() {
                return Err("move needs id or x,y".into());
            }
            a.ms = clamp(int(first(raw, &["ms"]).or_else(|| raw.get("dwell_ms"))).unwrap_or(0), 0, 10_000) as u32;
        }
        "drag" => {
            let start = tgt
                .or_else(|| target(raw, "from_"))
                .or_else(|| obj_target(raw.get("from")))
                .or_else(|| target(raw, "start_"));
            let mut end = target(raw, "to_")
                .or_else(|| obj_target(raw.get("to")))
                .or_else(|| target(raw, "end_"));
            if end.is_none() {
                if let Some(Value::Array(e)) = raw.get("end_coordinate") {
                    if let (Some(x), Some(y)) = (num(e.first()), num(e.get(1))) {
                        end = Some(Target::Pt(x, y));
                    }
                }
            }
            // v1.4: a pen stroke / lasso through several points
            if let Some(Value::Array(p)) = raw.get("path").or_else(|| raw.get("points")) {
                a.path = p
                    .iter()
                    .filter_map(|q| match q {
                        Value::Array(c) => Some((num(c.first())?, num(c.get(1))?)),
                        Value::Object(o) => Some((num(o.get("x"))?, num(o.get("y"))?)),
                        _ => None,
                    })
                    .take(400)
                    .collect();
            }
            let mut start = start;
            if a.path.len() >= 2 {
                start = Some(Target::Pt(a.path[0].0, a.path[0].1));
                let l = a.path[a.path.len() - 1];
                end = Some(Target::Pt(l.0, l.1));
            } else {
                a.path.clear();
            }
            a.via = target(raw, "via_").or_else(|| obj_target(raw.get("via")));
            // the drop target is looked for by name once the pause at `via` has opened its window
            a.text = raw.get("then").map(as_text).unwrap_or_default();
            let later = a.via.is_some() && !a.text.is_empty();
            if start.is_none() || (end.is_none() && !later) {
                return Err("drag needs a start (id | text | x,y) and an end (to_id | to_text | to_x,to_y)".into());
            }
            a.target = start;
            a.to = end;
            a.drop = match raw.get("drop").map(|v| as_text(v).to_lowercase()).unwrap_or_default().as_str() {
                "before" | "above" | "left" | "top" => "before",
                "after" | "below" | "right" | "bottom" => "after",
                _ => "",
            };
            a.exact = !a.path.is_empty()
                || ["drag_select", "select", "select_text", "stroke"].contains(&orig.as_str())
                || truthy(raw.get("select"))
                || truthy(raw.get("exact"));
            // over the target before letting go (a folder that springs open, a slow page)
            a.hold_ms = clamp(int(first(raw, &["hold_ms"]).or_else(|| raw.get("ms"))).unwrap_or(0), 0, 3000) as u32;
            let b = raw.get("button").map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            a.button = match b.as_str() {
                "right" => "right",
                "middle" => "middle",
                _ => "left",
            };
            a.modifiers = match raw.get("modifiers") {
                Some(Value::String(s)) => normalize_keys_on(Some(&Value::String(s.clone())), os)
                    .map(|k| k.split('+').map(String::from).collect())
                    .unwrap_or_default(),
                Some(Value::Array(arr)) => arr.iter().map(|m| key_alias_on(&as_text(m).to_lowercase(), os).to_string()).collect(),
                _ => vec![],
            };
            a.modifiers.retain(|m| !m.is_empty());
        }
        "type" => {
            let text = first(raw, &["text"])
                .or_else(|| raw.get("value"))
                .or_else(|| raw.get("content"))
                .or_else(|| raw.get("string"))
                .filter(|v| !v.is_null());
            let Some(text) = text else { return Err("type needs text".into()) };
            a.text = as_text(text);
            a.target = tgt;
            a.clear = truthy(raw.get("clear")) || truthy(raw.get("replace"));
            a.enter = truthy(raw.get("enter")) || truthy(raw.get("submit")) || truthy(raw.get("press_enter"));
            let mode = first(raw, &["mode"]).or_else(|| raw.get("speed")).map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            a.type_mode = match mode.as_str() {
                "keys" | "unicode" | "fast" => "keys",
                "paste" | "clipboard" => "paste",
                "human" | "slow" | "natural" => "human",
                _ => "auto",
            };
        }
        "key" => {
            let keys = first(raw, &["keys"])
                .or_else(|| raw.get("key"))
                .or_else(|| raw.get("combo"))
                .or_else(|| raw.get("text"));
            a.keys = normalize_keys_on(keys, os)?;
            let r = int(first(raw, &["repeat"]).or_else(|| raw.get("times"))).unwrap_or(1);
            a.repeat = clamp(if r == 0 { 1 } else { r }, 1, 50) as u32;
            a.hold_ms = clamp(int(first(raw, &["hold_ms"])).unwrap_or(0), 0, 10_000) as u32;
        }
        "scroll" => {
            a.target = tgt;
            // v1.6: ctrl + wheel zooms at that very place
            a.modifiers = match first(raw, &["modifiers"]).filter(|v| truthy(Some(v))) {
                Some(Value::String(s)) => normalize_keys_on(Some(&Value::String(s.clone())), os).map(|k| k.split('+').map(String::from).collect()).unwrap_or_default(),
                Some(Value::Array(arr)) => arr.iter().map(|m| key_alias_on(&as_text(m).to_lowercase(), os).to_string()).collect(),
                _ => vec![],
            };
            a.modifiers.retain(|m| matches!(m.as_str(), "ctrl" | "shift" | "cmd"));
            let mut direction = raw.get("direction").filter(|v| truthy(Some(v))).map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            let mut amount = int(first(raw, &["amount"]).or_else(|| raw.get("clicks")).or_else(|| raw.get("notches")));
            let dy = num(first(raw, &["dy"]).or_else(|| raw.get("delta_y")));
            let dx = num(first(raw, &["dx"]).or_else(|| raw.get("delta_x")));
            if !["up", "down", "left", "right"].contains(&direction.as_str()) {
                let fallback = |d: f64| -> i64 {
                    let q = (d.abs().trunc() as i64) / 100;
                    if q == 0 { 3 } else { q.max(1) }
                };
                if let Some(dy) = dy.filter(|v| *v != 0.0) {
                    direction = if dy > 0.0 { "down" } else { "up" }.into();
                    amount = Some(amount.filter(|a| *a != 0).unwrap_or_else(|| fallback(dy)));
                } else if let Some(dx) = dx.filter(|v| *v != 0.0) {
                    direction = if dx > 0.0 { "right" } else { "left" }.into();
                    amount = Some(amount.filter(|a| *a != 0).unwrap_or_else(|| fallback(dx)));
                } else {
                    direction = "down".into();
                }
            }
            a.direction = match direction.as_str() {
                "up" => "up",
                "left" => "left",
                "right" => "right",
                _ => "down",
            };
            let am = amount.filter(|a| *a != 0).unwrap_or(5);
            a.amount = clamp(am, 1, 50) as u32;
            let unit = raw.get("unit").or_else(|| raw.get("by")).map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            a.unit = match unit.trim_end_matches('s') {
                "line" => "line",
                "page" | "screen" => "page",
                _ => "notch",
            };
            if a.unit == "page" {
                a.amount = a.amount.min(20);
            }
        }
        "wait" => {
            let txt = first(raw, &["text"]).or_else(|| raw.get("query")).or_else(|| raw.get("for")).filter(|v| truthy(Some(v))).map(as_text);
            let dflt = if txt.is_some() { "text" } else { "time" };
            let until = raw.get("until").filter(|v| truthy(Some(v))).map(|v| as_text(v).to_lowercase()).unwrap_or_else(|| dflt.into());
            a.until = match until.as_str() {
                "change" | "changed" => "change",
                "text" | "appear" | "appears" | "element" | "visible" => "text",
                "gone" | "disappear" | "disappears" | "hidden" => "gone",
                _ => "time",
            };
            if matches!(a.until, "text" | "gone") {
                let Some(t) = txt else { return Err("wait until text/gone needs text".into()) };
                a.text = t.chars().take(120).collect();
            }
            let mut ms = int(first(raw, &["ms"]).or_else(|| raw.get("milliseconds")));
            if ms.is_none() {
                let s = first(raw, &["seconds"]).or_else(|| raw.get("duration"));
                if let Some(sec) = num(s) {
                    ms = Some((sec * 1000.0).trunc() as i64);
                }
            }
            let def = match a.until {
                "change" => 3000,
                "text" | "gone" => 8000,
                _ => 500,
            };
            a.patient = ms.is_some();
            a.ms = clamp(ms.unwrap_or(def), 0, 30_000) as u32;
        }
        "clipboard" => {
            let op = raw.get("op").map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            let text = first(raw, &["text"]).or_else(|| raw.get("value")).filter(|v| !v.is_null()).map(as_text);
            let set = op == "set" || op == "write" || op == "copy" || orig.contains("set") || orig == "copy_text"
                || (op.is_empty() && text.is_some() && !orig.contains("get") && !orig.contains("read"));
            a.op = if set { "set" } else { "get" };
            if set {
                let Some(t) = text else { return Err("clipboard set needs text".into()) };
                a.text = t;
            }
        }
        "window" => {
            let op = raw.get("op").or_else(|| raw.get("operation")).map(|v| as_text(v).to_lowercase()).unwrap_or_default();
            let op = if op.is_empty() {
                match orig.as_str() {
                    "close_window" => "close".to_string(),
                    "move_window" => "move".to_string(),
                    "resize_window" => "resize".to_string(),
                    "minimize" | "maximize" | "restore" => orig.clone(),
                    _ => "focus".to_string(),
                }
            } else {
                op
            };
            a.op = WINDOW_OPS.iter().find(|o| **o == op).copied().ok_or_else(|| {
                format!("window op {} is not one of {}", crate::util::py_repr(&op), WINDOW_OPS.join(", "))
            })?;
            a.window = first(raw, &["window"]).or_else(|| raw.get("title")).or_else(|| raw.get("app")).filter(|v| truthy(Some(v))).map(as_text).unwrap_or_default();
            a.pid = int(raw.get("pid")).filter(|p| *p > 0).unwrap_or(0) as u32;
            if a.window.trim().is_empty() && a.pid == 0 && a.op != "focus" {
                a.window = String::new(); // the foreground window
            }
            if a.op == "focus" && a.window.trim().is_empty() && a.pid == 0 {
                return Err("window focus needs window (title/app) or pid".into());
            }
            if matches!(a.op, "move" | "resize") {
                let x = num(raw.get("x")).unwrap_or(f64::NAN);
                let y = num(raw.get("y")).unwrap_or(f64::NAN);
                let w = num(first(raw, &["w"]).or_else(|| raw.get("width"))).unwrap_or(0.0);
                let h = num(first(raw, &["h"]).or_else(|| raw.get("height"))).unwrap_or(0.0);
                a.monitor = monitor(raw, "").or_else(|| monitor(raw, "to_"));
                if a.op == "move" && (x.is_nan() || y.is_nan()) && a.monitor.is_none() {
                    return Err("window move needs x,y or monitor".into());
                }
                if a.op == "resize" && (w <= 0.0 || h <= 0.0) {
                    return Err("window resize needs w,h".into());
                }
                a.rect = Some((x, y, w, h));
            }
        }
        "focus" => {
            let w = first(raw, &["window"])
                .or_else(|| raw.get("title"))
                .or_else(|| raw.get("app"))
                .or_else(|| raw.get("text"))
                .filter(|v| truthy(Some(v)));
            a.pid = int(raw.get("pid")).filter(|p| *p > 0).unwrap_or(0) as u32;
            match w {
                Some(w) => a.window = as_text(w),
                None if a.pid > 0 => {}
                None => return Err("focus needs window".into()),
            }
        }
        "launch" => {
            let app = first(raw, &["app"])
                .or_else(|| raw.get("url"))
                .or_else(|| raw.get("target_app"))
                .or_else(|| raw.get("text"))
                .or_else(|| raw.get("name_of_app"))
                .filter(|v| truthy(Some(v)));
            let Some(app) = app else { return Err("launch needs app".into()) };
            a.app = as_text(app);
        }
        "highlight" => {
            a.target = tgt;
            if tgt.is_none() {
                return Err("highlight needs id or x,y".into());
            }
            let l = first(raw, &["label"]).or_else(|| raw.get("text")).map(as_text).unwrap_or_default();
            a.label = l.chars().take(80).collect();
            let ms = int(raw.get("ms")).unwrap_or(2500);
            a.ms = clamp(if ms == 0 { 2500 } else { ms }, 300, 15_000) as u32;
        }
        "done" => {
            a.summary = first(raw, &["summary"])
                .or_else(|| raw.get("text"))
                .or_else(|| raw.get("answer"))
                .or_else(|| raw.get("result"))
                .map(as_text)
                .unwrap_or_default();
            a.success = raw.get("success").map(|v| truthy(Some(v))).unwrap_or(true);
        }
        "ask" => {
            let q = first(raw, &["question"])
                .or_else(|| raw.get("text"))
                .or_else(|| raw.get("message"))
                .filter(|v| truthy(Some(v)));
            let Some(q) = q else { return Err("ask needs question".into()) };
            a.question = as_text(q);
        }
        _ => {}
    }
    Ok(a)
}

/// Accept the shapes models produce for `actions`: list, single object, JSON string.
pub fn coerce_actions(v: Option<&Value>) -> Vec<Value> {
    let parsed;
    let v = match v {
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
            Ok(p) => {
                parsed = p;
                &parsed
            }
            Err(_) => return vec![],
        },
        Some(v) => v,
        None => return vec![],
    };
    let list: Vec<Value> = match v {
        Value::Object(o) => {
            if !o.contains_key("type") {
                if let Some(Value::Array(a)) = o.get("actions") {
                    a.clone()
                } else {
                    vec![v.clone()]
                }
            } else {
                vec![v.clone()]
            }
        }
        Value::Array(a) => a.clone(),
        _ => return vec![],
    };
    list.into_iter().filter(|a| a.is_object()).collect()
}

fn where_(a: &Action) -> String {
    match a.target {
        Some(Target::Id(i)) => format!("#{i}"),
        Some(Target::Pt(x, y)) => format!("({},{})", crate::util::py_round(x), crate::util::py_round(y)),
        Some(Target::On(n, x, y)) => format!("({},{}) on monitor {n}", crate::util::py_round(x), crate::util::py_round(y)),
        None => String::new(),
    }
}

fn click_verb(a: &Action) -> &'static str {
    if a.hold_ms > 0 {
        return "Press and hold";
    }
    if a.button == "right" {
        return "Right-click";
    }
    if a.button == "middle" {
        return "Middle-click";
    }
    match a.count {
        2 => "Double-click",
        3 => "Triple-click",
        _ => "Click",
    }
}

/// Short English description for the UI (`text` of `action`/`result` events).
pub fn describe(a: &Action) -> String {
    let w = where_(a);
    match a.kind {
        "click" => format!("{} {w}", click_verb(a)).trim().to_string(),
        "move" => format!("Hover {w}").trim().to_string(),
        "drag" => {
            let to = match a.to {
                Some(Target::Id(i)) => format!("#{i}"),
                Some(Target::Pt(x, y)) => format!("({},{})", crate::util::py_round(x), crate::util::py_round(y)),
                Some(Target::On(n, x, y)) => format!("({},{}) on monitor {n}", crate::util::py_round(x), crate::util::py_round(y)),
                None => String::new(),
            };
            format!("Drag {w} → {to}")
        }
        "type" => {
            let shown: String = if a.text.chars().count() <= 40 {
                a.text.clone()
            } else {
                a.text.chars().take(39).collect::<String>() + "…"
            };
            format!("Type {w} “{shown}”").replace("  ", " ")
        }
        "key" => format!("Key {}", a.keys) + &if a.repeat > 1 { format!(" ×{}", a.repeat) } else { String::new() },
        "scroll" => format!("Scroll {} {} {w}", a.direction, a.amount).trim().to_string(),
        "wait" => match a.until {
            "change" => "Wait for change".into(),
            "text" => format!("Wait for “{}”", a.text),
            "gone" => format!("Wait until “{}” is gone", a.text),
            _ => format!("Wait {} ms", a.ms),
        },
        "focus" => format!("Switch to window: {}", if a.window.is_empty() { format!("pid {}", a.pid) } else { a.window.clone() }),
        "launch" => format!("Open: {}", a.app),
        "clipboard" => if a.op == "set" { "Set clipboard".into() } else { "Read clipboard".into() },
        "window" => {
            let who = if !a.window.is_empty() { a.window.clone() } else if a.pid > 0 { format!("pid {}", a.pid) } else { "active window".into() };
            match a.monitor {
                Some(n) => format!("Window {} to monitor {n}: {who}", a.op),
                None => format!("Window {}: {who}", a.op),
            }
        }
        "highlight" => format!("Highlight {w} {}", a.label).trim().to_string(),
        "done" => "Done".into(),
        "ask" => "Asking".into(),
        k => k.to_string(),
    }
}

pub fn arrow(direction: &str) -> &'static str {
    match direction {
        "down" => "↓",
        "up" => "↑",
        "left" => "←",
        "right" => "→",
        _ => "",
    }
}

/// "ctrl+shift+s" → "Ctrl+Shift+S"
pub fn pretty_keys(keys: &str) -> String {
    keys.split('+')
        .map(|p| {
            if p.chars().count() > 1 {
                let mut c = p.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                    None => String::new(),
                }
            } else {
                p.to_uppercase()
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// Label next to the agent cursor / in the UI step list ("Click · Save").
pub fn overlay_label(a: &Action, element_name: Option<&str>) -> String {
    let name = element_name.unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
    let nm = if name.is_empty() { String::new() } else { format!(" · {}", name.chars().take(32).collect::<String>()) };
    match a.kind {
        "click" => format!("{}{nm}", click_verb(a)),
        "type" => {
            let txt = a.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let shown: String = if txt.chars().count() <= 34 { txt } else { txt.chars().take(33).collect::<String>() + "…" };
            format!("Type · “{shown}”") + if a.enter { " ⏎" } else { "" }
        }
        "key" => format!("Key · {}", pretty_keys(&a.keys)),
        "scroll" => format!("Scroll {}", arrow(a.direction)),
        "drag" => format!("Drag{nm}"),
        "move" => format!("Hover{nm}"),
        "launch" => format!("Open · {}", a.app.chars().take(32).collect::<String>()),
        "focus" => format!("Window · {}", a.window.chars().take(32).collect::<String>()),
        "window" => format!("Window · {}", a.op),
        "clipboard" => "Clipboard".into(),
        "highlight" => a.label.clone(),
        "wait" => "Wait".into(),
        _ => describe(a),
    }
}

/// English verb → Turkish, for labels drawn on screen next to the agent cursor.
const TR_VERBS: [(&str, &str); 17] = [
    ("Press and hold", "Basılı tut"),
    ("Double-click", "Çift tıkla"),
    ("Triple-click", "Üçlü tıkla"),
    ("Right-click", "Sağ tıkla"),
    ("Middle-click", "Orta tıkla"),
    ("Click", "Tıkla"),
    ("Hover", "Üzerine gel"),
    ("Drag", "Sürükle"),
    ("Typing…", "Yazıyor…"),
    ("Type", "Yaz"),
    ("Key", "Tuş"),
    ("Scroll", "Kaydır"),
    ("Open", "Aç"),
    ("Window", "Pencere"),
    ("Clipboard", "Pano"),
    ("Wait", "Bekle"),
    ("Select", "Seç"),
];

/// Localize an on-screen label made by [`overlay_label`] ("Click · Save" → "Tıkla · Save").
pub fn localize_label(label: &str, lang: &str) -> String {
    if lang != "tr" {
        return label.to_string();
    }
    let ops = [("· focus", "· öne getir"), ("· minimize", "· küçült"), ("· maximize", "· büyüt"), ("· restore", "· geri yükle"),
               ("· close", "· kapat"), ("· move", "· taşı"), ("· resize", "· boyutlandır")];
    let mut l = label.to_string();
    for (en, tr) in ops {
        if let Some(head) = l.strip_suffix(en) {
            l = format!("{head}{tr}");
            break;
        }
    }
    for (en, tr) in TR_VERBS {
        if l == en || l.starts_with(&format!("{en} ")) {
            return format!("{tr}{}", &l[en.len()..]);
        }
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The command key: another name for Ctrl on Windows, a key of its own on a Mac.
    #[test]
    fn the_command_key() {
        let k = |k: &str, os| normalize_action_on(&json!({"type": "key", "keys": k}), os).unwrap().keys;
        assert_eq!((k("command+c", Os::Windows), k("command+c", Os::Mac), k("Meta+Shift+T", Os::Mac), k("control+w", Os::Mac)), ("ctrl+c".into(), "cmd+c".into(), "cmd+shift+t".into(), "ctrl+w".to_string()));
        assert_eq!((k("super+d", Os::Linux(Default::default())), k("super+d", Os::Mac)), ("win+d".into(), "cmd+d".to_string()));
        let m = |os| normalize_action_on(&json!({"type": "click", "x": 5, "y": 5, "modifiers": ["cmd"]}), os).unwrap().modifiers;
        assert_eq!((m(Os::Windows), m(Os::Mac)), (vec!["ctrl".to_string()], vec!["cmd".to_string()]));
    }

    #[test]
    fn v06_actions() {
        let a = n(json!({"type": "press_hold", "id": 4}));
        assert_eq!((a.kind, a.hold_ms), ("click", 800));
        let a = n(json!({"type": "click", "x": 1, "y": 2, "modifiers": ["Control", "shift"]}));
        assert_eq!(a.modifiers, vec!["ctrl", "shift"]);
        let a = n(json!({"type": "scroll", "direction": "right", "amount": 3, "unit": "lines"}));
        assert_eq!((a.direction, a.amount, a.unit), ("right", 3, "line"));
        let a = n(json!({"type": "type", "text": "Çay", "mode": "human"}));
        assert_eq!(a.type_mode, "human");
        let a = n(json!({"type": "clipboard"}));
        assert_eq!(a.op, "get");
        let a = n(json!({"type": "set_clipboard", "text": "x"}));
        assert_eq!((a.op, a.text.as_str()), ("set", "x"));
        assert!(normalize_action(&json!({"type": "clipboard", "op": "set"})).is_err());
        let a = n(json!({"type": "maximize", "window": "Notepad"}));
        assert_eq!((a.kind, a.op, a.window.as_str()), ("window", "maximize", "Notepad"));
        let a = n(json!({"type": "window", "op": "move", "x": 10, "y": 20, "pid": 77}));
        assert_eq!((a.op, a.pid, a.rect), ("move", 77, Some((10.0, 20.0, 0.0, 0.0))));
        assert!(normalize_action(&json!({"type": "window", "op": "explode"})).is_err());
        assert!(normalize_action(&json!({"type": "window", "op": "resize", "w": 0})).is_err());
        let a = n(json!({"type": "wait", "text": "Kaydedildi"}));
        assert_eq!((a.until, a.ms, a.text.as_str()), ("text", 8000, "Kaydedildi"));
        let a = n(json!({"type": "wait_for", "until": "gone", "text": "Yükleniyor"}));
        assert_eq!(a.until, "gone");
        let a = n(json!({"type": "focus", "pid": 1234}));
        assert_eq!((a.pid, a.window.as_str()), (1234, ""));
        let a = n(json!({"type": "drag_select", "x": 1, "y": 1, "to_x": 50, "to_y": 1, "modifiers": "shift"}));
        assert_eq!((a.kind, a.modifiers.clone()), ("drag", vec!["shift".to_string()]));
        assert_eq!(localize_label("Click · Kaydet", "tr"), "Tıkla · Kaydet");
        assert_eq!(localize_label("Typing…", "tr"), "Yazıyor…");
        assert_eq!(localize_label("Window · close", "tr"), "Pencere · kapat");
        assert_eq!(localize_label("Click · Save", "en"), "Click · Save");
    }

    fn n(v: Value) -> Action {
        normalize_action(&v).unwrap()
    }

    #[test]
    fn aliases_and_targets() {
        let a = n(json!({"action": "left_click", "coordinate": [10, 20]}));
        assert_eq!(a.kind, "click");
        assert_eq!(a.target, Some(Target::Pt(10.0, 20.0)));
        let a = n(json!({"type": "double_click", "element": "[#7]"}));
        assert_eq!((a.count, a.target), (2, Some(Target::Id(7))));
        let a = n(json!({"type": "right-click", "id": 3}));
        assert_eq!(a.button, "right");
        let a = n(json!({"type": "click", "id": "12", "count": 9}));
        assert_eq!((a.count, a.target), (3, Some(Target::Id(12))));
        assert!(normalize_action(&json!({"type": "click"})).is_err());
        assert!(normalize_action(&json!({"type": "fly"})).unwrap_err().contains("unknown action type 'fly'"));
    }

    #[test]
    fn keys() {
        let k = |s: &str| normalize_keys(Some(&json!(s))).unwrap();
        assert_eq!(k("Control+Shift+S"), "ctrl+shift+s");
        assert_eq!(k("Return"), "enter");
        assert_eq!(k("A"), "a");
        assert_eq!(k("ctrl-l"), "ctrl+l");
        assert_eq!(k("alt tab"), "alt+tab");
        assert_eq!(k("Esc"), "escape");
        assert_eq!(normalize_keys(Some(&json!(["Cmd", "C"]))).unwrap(), "ctrl+c");
        let a = n(json!({"type": "press", "key": "PgDn", "times": 3}));
        assert_eq!((a.keys.as_str(), a.repeat), ("pagedown", 3));
    }

    #[test]
    fn scroll_wait_type_drag() {
        let a = n(json!({"type": "scroll", "dy": 300}));
        assert_eq!((a.direction, a.amount), ("down", 3));
        let a = n(json!({"type": "scroll", "dy": -50}));
        assert_eq!((a.direction, a.amount), ("up", 3));
        let a = n(json!({"type": "wait", "seconds": 1.5}));
        assert_eq!((a.until, a.ms), ("time", 1500));
        let a = n(json!({"type": "wait", "until": "change"}));
        assert_eq!(a.ms, 3000);
        let a = n(json!({"type": "write", "value": "hi", "submit": true}));
        assert_eq!((a.text.as_str(), a.enter), ("hi", true));
        let a = n(json!({"type": "drag", "from": {"x": 1, "y": 2}, "to_id": 5}));
        assert_eq!((a.target, a.to), (Some(Target::Pt(1.0, 2.0)), Some(Target::Id(5))));
    }

    #[test]
    fn labels_are_english() {
        let a = n(json!({"type": "click", "id": 1}));
        assert_eq!(overlay_label(&a, Some("  Save \n file ")), "Click · Save file");
        let a = n(json!({"type": "type", "text": "hello", "enter": true}));
        assert_eq!(overlay_label(&a, None), "Type · “hello” ⏎");
        let a = n(json!({"type": "key", "keys": "ctrl+s"}));
        assert_eq!(overlay_label(&a, None), "Key · Ctrl+S");
        let a = n(json!({"type": "scroll", "direction": "down"}));
        assert_eq!(overlay_label(&a, None), "Scroll ↓");
        let a = n(json!({"type": "open", "app": "notepad"}));
        assert_eq!(overlay_label(&a, None), "Open · notepad");
        assert_eq!(describe(&n(json!({"type": "click", "x": 10.5, "y": 3}))), "Click (10,3)");
    }

    #[test]
    fn coerce() {
        assert_eq!(coerce_actions(Some(&json!("[{\"type\":\"click\",\"id\":1}]"))).len(), 1);
        assert_eq!(coerce_actions(Some(&json!({"type": "key", "keys": "a"}))).len(), 1);
        assert_eq!(coerce_actions(Some(&json!({"actions": [{"type": "key"}, 3]}))).len(), 1);
        assert!(coerce_actions(Some(&json!(5))).is_empty());
    }
}
