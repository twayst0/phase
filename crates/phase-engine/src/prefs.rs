//! Settings the UI can change (allow-listed keys only) — `<data_dir>/prefs.json`.
//! Same file layout as v0.3: `{"agent": {...}, "ui": {...}, "safety": {...}}`.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub connector: String,
    pub motion: String,
    pub cursor: bool,
    pub auto_compact: bool,
    pub lang: String,
    pub safety_level: String,
    pub observation: String,
    /// When the phase bar is hidden from screen capture: "working" (only during runs), "always", "never".
    pub hide_from_capture: String,
    /// Speech-to-text language: one of `langs::ALL`; "" / "auto" = the UI's or the system's.
    pub voice_lang: String,
    /// Push-to-talk: send the task right after transcription when the key was held > 0.6 s.
    pub voice_auto_submit: bool,
    /// v0.6.4: the agent cursor shows no text chip ("Click · …") — just the cursor,
    /// the target ring and the pulse.
    pub cursor_labels: bool,
    /// v0.6.4: speech recognition: "auto" (Google's, through a hidden Chrome/Edge window, else
    /// whisper) | "browser" | "whisper".
    pub voice_engine: String,
    /// v0.6.5: "open X", volume and media commands run instantly, without the agent.
    pub quick: bool,
    /// v0.6.6: answers to questions are shown as a card on the screen.
    pub answers: bool,
    /// v0.6.6: the model chosen per connector ("default" = the CLI's own default; absent = phase's
    /// recommendation, e.g. Gemini 4 Hydrogen for Antigravity).
    pub models: std::collections::BTreeMap<String, String>,
    /// v1.0: an agent process is kept ready (and primed when the user shows up), so a task
    /// starts in about a second instead of 7–12.
    pub warm: bool,
    /// v1.0: the agent has its own cursor: the user's mouse is borrowed only for the instant of
    /// a click and put back at once (no gliding of the real pointer, mouse moves do not pause it).
    pub ghost: bool,
    /// v1.3: days phase's own Antigravity conversations are kept ("0" = for ever).
    pub keep_days: String,
    /// v1.2 (saved since 1.3): open the live panel when a task starts.
    pub live: bool,
    /// v1.2 (saved since 1.3): "kapan" hides the bar too.
    pub deaf_hides: bool,
    /// v1.4: the user's own commands: (what is said, what to do).
    pub commands: Vec<(String, String)>,
    /// v1.5: "Hey …" wakes phase while it is not listening. Off until the user turns it on: the
    /// microphone stays open for it.
    pub wake: bool,
    /// v1.5: the name after "hey".
    pub wake_name: String,
    /// v1.5: how the recognizer writes that name (learned when the user says it in the settings).
    pub wake_heard: Vec<String>,
    /// v1.5: a screenshot also goes to the clipboard.
    pub shot_copy: bool,
    /// v1.7: answers are also said: "natural" (Edge's voices, over the internet) | "local"
    /// (Windows' own voice) | "off".
    pub speak: String,
    /// v1.8: phase opens when the user signs in to Windows (the app keeps the Run key in step).
    pub startup: bool,
    /// phase 1: the time of day stands on the screen.
    pub clock: bool,
    /// phase 1.4: the folder with the user's notes ("" = phase's own).
    pub brain_folder: String,
    /// phase 1.4: agents may look things up in the notes, and add to them.
    pub brain_share: bool,
}

/// One spoken name: letters, digits and spaces, at most 24 characters.
fn wake_word(s: &str) -> String {
    let t: String = s.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '\'' | '-')).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    // "hey phase" typed whole: the "hey" is always there
    let low = t.to_lowercase();
    let t = if low.starts_with("hey ") { t.chars().skip(4).collect() } else { t };
    t.chars().take(24).collect::<String>().trim().to_string()
}

/// `[{"say": "oyun modu", "do": "Discord'u aç, Steam'i aç"}]` → pairs.
fn commands_of(v: &Value) -> Vec<(String, String)> {
    let s = |o: &Value, k: &str, n: usize| o.get(k).and_then(|x| x.as_str()).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect::<String>()).unwrap_or_default();
    v.as_array()
        .map(|a| a.iter().take(40).map(|o| (s(o, "say", 60), s(o, "do", 400))).filter(|(a, b)| !a.is_empty() && !b.is_empty()).collect())
        .unwrap_or_default()
}

fn commands_json(c: &[(String, String)]) -> Value {
    Value::Array(c.iter().map(|(a, b)| json!({"say": a, "do": b})).collect())
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            connector: String::new(),
            motion: "human".into(),
            cursor: true,
            auto_compact: true,
            lang: "en".into(),
            safety_level: "balanced".into(),
            observation: "hybrid".into(),
            hide_from_capture: "working".into(),
            voice_lang: String::new(),
            voice_auto_submit: true,
            cursor_labels: false,
            voice_engine: "auto".into(),
            quick: true,
            answers: true,
            models: Default::default(),
            warm: true,
            ghost: true,
            keep_days: "3".into(),
            live: false,
            deaf_hides: true,
            commands: Vec::new(),
            wake: false,
            wake_name: "phase".into(),
            wake_heard: Vec::new(),
            shot_copy: true,
            speak: "natural".into(),
            startup: false,
            clock: false,
            brain_folder: String::new(),
            brain_share: true,
        }
    }
}

fn choice(key: &str) -> Option<&'static [&'static str]> {
    Some(match key {
        "ui.motion" => &["max", "human", "demo"],
        "ui.lang" => &["en", "tr"],
        "safety.level" => &["strict", "balanced", "off"],
        "agent.observation" => &["hybrid", "vision", "text"],
        "ui.hide_from_capture" => &["working", "always", "never"],
        "voice.engine" => &["auto", "browser", "whisper"],
        "voice.speak" => &["natural", "local", "off"],
        "data.keep_days" => &["0", "1", "3", "7", "30"],
        _ => return None,
    })
}

const BOOL_KEYS: [&str; 15] =
    ["brain.share", "ui.clock", "app.startup", "voice.wake", "shot.copy", "ui.live", "voice.deaf_hides", "ui.cursor", "ui.auto_compact", "voice.auto_submit", "ui.cursor_labels", "agent.quick", "agent.answers", "agent.warm", "input.ghost"];
const STR_KEYS: [&str; 11] = [
    "voice.speak",
    "voice.wake_name",
    "data.keep_days",
    "voice.engine",
    "voice.lang",
    "agent.connector",
    "ui.motion",
    "ui.lang",
    "safety.level",
    "agent.observation",
    "ui.hide_from_capture",
];

impl Prefs {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("prefs.json")
    }

    pub fn load(data_dir: &Path) -> Prefs {
        let mut p = Prefs::default();
        if let Ok(txt) = std::fs::read_to_string(Self::path(data_dir)) {
            if let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&txt) {
                let mut flat = Map::new();
                for (sec, kv) in &root {
                    if let Value::Object(kv) = kv {
                        for (k, v) in kv {
                            flat.insert(format!("{sec}.{k}"), v.clone());
                        }
                    }
                }
                p.apply(&validate(&Value::Object(flat)));
            }
        }
        p
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data_dir)?;
        // keep unknown sections/keys written by older versions
        let path = Self::path(data_dir);
        let mut root = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        for (k, v) in self.flat() {
            let (sec, key) = k.split_once('.').unwrap();
            let s = root.entry(sec.to_string()).or_insert_with(|| json!({}));
            if !s.is_object() {
                *s = json!({});
            }
            s.as_object_mut().unwrap().insert(key.to_string(), v);
        }
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default())?;
        std::fs::rename(&tmp, &path)
    }

    fn flat(&self) -> Vec<(String, Value)> {
        vec![
            ("agent.connector".into(), json!(self.connector)),
            ("agent.observation".into(), json!(self.observation)),
            ("ui.motion".into(), json!(self.motion)),
            ("ui.cursor".into(), json!(self.cursor)),
            ("ui.auto_compact".into(), json!(self.auto_compact)),
            ("ui.lang".into(), json!(self.lang)),
            ("ui.hide_from_capture".into(), json!(self.hide_from_capture)),
            ("safety.level".into(), json!(self.safety_level)),
            ("voice.lang".into(), json!(self.voice_lang)),
            ("voice.auto_submit".into(), json!(self.voice_auto_submit)),
            ("ui.cursor_labels".into(), json!(self.cursor_labels)),
            ("voice.engine".into(), json!(self.voice_engine)),
            ("agent.quick".into(), json!(self.quick)),
            ("agent.answers".into(), json!(self.answers)),
            ("agent.models".into(), json!(self.models)),
            ("agent.warm".into(), json!(self.warm)),
            ("input.ghost".into(), json!(self.ghost)),
            ("data.keep_days".into(), json!(self.keep_days)),
            ("ui.live".into(), json!(self.live)),
            ("voice.deaf_hides".into(), json!(self.deaf_hides)),
            ("voice.commands".into(), commands_json(&self.commands)),
            ("voice.wake".into(), json!(self.wake)),
            ("voice.wake_name".into(), json!(self.wake_name)),
            ("voice.wake_heard".into(), json!(self.wake_heard)),
            ("shot.copy".into(), json!(self.shot_copy)),
            ("voice.speak".into(), json!(self.speak)),
            ("app.startup".into(), json!(self.startup)),
            ("ui.clock".into(), json!(self.clock)),
            ("brain.folder".into(), json!(self.brain_folder)),
            ("brain.share".into(), json!(self.brain_share)),
        ]
    }

    /// The `settings` object of `hello`.
    pub fn settings_json(&self) -> Value {
        Value::Object(self.flat().into_iter().collect())
    }

    pub fn apply(&mut self, changes: &Map<String, Value>) {
        for (k, v) in changes {
            match k.as_str() {
                "agent.connector" => self.connector = v.as_str().unwrap_or("").into(),
                "agent.observation" => self.observation = v.as_str().unwrap_or("hybrid").into(),
                "ui.motion" => self.motion = v.as_str().unwrap_or("human").into(),
                "ui.lang" => self.lang = v.as_str().unwrap_or("en").into(),
                "safety.level" => self.safety_level = v.as_str().unwrap_or("balanced").into(),
                "ui.hide_from_capture" => self.hide_from_capture = v.as_str().unwrap_or("working").into(),
                "ui.cursor" => self.cursor = v.as_bool().unwrap_or(true),
                "ui.auto_compact" => self.auto_compact = v.as_bool().unwrap_or(true),
                "voice.lang" => self.voice_lang = v.as_str().unwrap_or("").into(),
                "voice.auto_submit" => self.voice_auto_submit = v.as_bool().unwrap_or(true),
                "ui.cursor_labels" => self.cursor_labels = v.as_bool().unwrap_or(false),
                "voice.engine" => self.voice_engine = v.as_str().unwrap_or("auto").into(),
                "agent.quick" => self.quick = v.as_bool().unwrap_or(true),
                "agent.answers" => self.answers = v.as_bool().unwrap_or(true),
                "agent.warm" => self.warm = v.as_bool().unwrap_or(true),
                "input.ghost" => self.ghost = v.as_bool().unwrap_or(true),
                "ui.live" => self.live = v.as_bool().unwrap_or(false),
                "voice.deaf_hides" => self.deaf_hides = v.as_bool().unwrap_or(true),
                "data.keep_days" => self.keep_days = v.as_str().unwrap_or("3").into(),
                "voice.commands" => self.commands = commands_of(v),
                "voice.wake" => self.wake = v.as_bool().unwrap_or(false),
                "voice.wake_name" => self.wake_name = v.as_str().map(wake_word).filter(|n| !n.is_empty()).unwrap_or_else(|| "phase".into()),
                "voice.wake_heard" => {
                    self.wake_heard = v.as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(wake_word).filter(|n| !n.is_empty()).take(12).collect()).unwrap_or_default()
                }
                "voice.speak" => self.speak = v.as_str().unwrap_or("natural").to_string(),
                "app.startup" => self.startup = v.as_bool().unwrap_or(false),
                "ui.clock" => self.clock = v.as_bool().unwrap_or(false),
                "brain.folder" => self.brain_folder = v.as_str().unwrap_or("").into(),
                "brain.share" => self.brain_share = v.as_bool().unwrap_or(true),
                "shot.copy" => self.shot_copy = v.as_bool().unwrap_or(true),
                "agent.models" => {
                    if let Some(m) = v.as_object() {
                        self.models = m.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect();
                    }
                }
                _ => {}
            }
        }
    }
}

/// `{"ui.motion": "max", "bogus": 1}` → only allowed keys with valid values.
pub fn validate(values: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(obj) = values.as_object() else { return out };
    for (k, v) in obj {
        if k == "voice.commands" {
            if v.is_array() {
                out.insert(k.clone(), commands_json(&commands_of(v)));
            }
        } else if k == "brain.folder" {
            // (whether it can be used is asked again when it is: a stick may be out)
            if let Some(s) = v.as_str().map(str::trim).filter(|s| s.chars().count() <= 400 && !s.contains(['\n', '\0'])) {
                out.insert(k.clone(), json!(s));
            }
        } else if k == "voice.wake_heard" {
            if let Some(a) = v.as_array() {
                let clean: Vec<String> = a.iter().filter_map(|x| x.as_str()).map(wake_word).filter(|n| !n.is_empty()).take(12).collect();
                out.insert(k.clone(), json!(clean));
            }
        } else if k == "agent.models" {
            if let Some(m) = v.as_object() {
                let clean: Map<String, Value> = m
                    .iter()
                    .take(12)
                    .filter_map(|(c, s)| {
                        let s = s.as_str()?.trim();
                        let ok = c.len() <= 40 && s.len() <= 120 && s.chars().all(|ch| ch.is_ascii_alphanumeric() || "-._:[]/ ".contains(ch));
                        ok.then(|| (c.clone(), json!(s)))
                    })
                    .collect();
                out.insert(k.clone(), Value::Object(clean));
            }
        } else if BOOL_KEYS.contains(&k.as_str()) {
            out.insert(k.clone(), json!(crate::util::truthy(Some(v))));
        } else if STR_KEYS.contains(&k.as_str()) {
            let Some(s) = v.as_str() else { continue };
            let mut s: String = s.trim().chars().take(120).collect();
            if k == "ui.motion" && s == "balanced" {
                s = "human".into(); // v0.5 name
            }
            if let Some(ch) = choice(k) {
                if !ch.contains(&s.as_str()) {
                    continue;
                }
            }
            if k == "voice.lang" && !matches!(s.as_str(), "" | "auto") && !crate::langs::known(&s) {
                continue;
            }
            out.insert(k.clone(), json!(s));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_validation() {
        let dir = std::env::temp_dir().join(format!("phase-prefs-{}", crate::util::short_id()));
        let mut p = Prefs::load(&dir);
        assert_eq!(p, Prefs::default());
        // phase 1.1: it opens with Windows only for somebody who asked for it, also before
        assert!(!p.startup);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Prefs::path(&dir), r#"{"app": {"startup": true}}"#).unwrap();
        assert!(Prefs::load(&dir).startup);
        std::fs::remove_file(Prefs::path(&dir)).unwrap();
        let ch = validate(&json!({"ui.motion": "max", "ui.lang": "tr", "safety.level": "nope", "x.y": 1, "ui.cursor": 0}));
        assert_eq!(ch.len(), 3);
        p.apply(&ch);
        p.save(&dir).unwrap();
        let q = Prefs::load(&dir);
        assert_eq!((q.motion.as_str(), q.lang.as_str(), q.cursor), ("max", "tr", false));
        assert_eq!(q.hide_from_capture, "working");
        // the user's own commands survive a restart; empty ones are dropped
        let ch = validate(&json!({"voice.commands": [{"say": " oyun  modu ", "do": "Discord'u aç, Steam'i aç"}, {"say": "x", "do": ""}, 5]}));
        p.apply(&ch);
        p.save(&dir).unwrap();
        assert_eq!(Prefs::load(&dir).commands, [("oyun modu".to_string(), "Discord'u aç, Steam'i aç".to_string())]);
        // v1.5: the wake word: without its "hey", as short as a name
        p.apply(&validate(&json!({"voice.wake": true, "voice.wake_name": " Hey  Jarvis! ", "voice.wake_heard": ["carvis", 5, "", "hey servis"]})));
        p.save(&dir).unwrap();
        let q = Prefs::load(&dir);
        assert_eq!((q.wake, q.wake_name.as_str(), q.wake_heard.join(",").as_str()), (true, "Jarvis", "carvis,servis"));
        p.apply(&validate(&json!({"voice.wake_name": "  "})));
        assert_eq!(p.wake_name, "phase");
        let ch = validate(&json!({"ui.hide_from_capture": "never"}));
        assert_eq!(ch.len(), 1);
        assert!(validate(&json!({"ui.hide_from_capture": "sometimes"})).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
