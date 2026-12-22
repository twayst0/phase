//! The way it went last time (v2.0).
//!
//! Most of a task's time is the model's: 2 s before its first word, every turn. It needs several
//! turns when it cannot know what the next page will say ("Mesaj yaz…", "Çal: …"). The user does
//! the same kinds of things every day, so phase keeps the steps of a task that took the agent more
//! than one turn, and shows them to it the next time something alike is asked: then it can do all
//! of it in one go. Only a hint: a click by words waits for them and stops the batch when they do
//! not come.
//!
//! `<data_dir>/routes.json`, at most [`MAX`]; deleting the file forgets them all.

use crate::actions::Action;
use crate::elements::El;
use crate::quick::fold;
use crate::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

const MAX: usize = 60;
const LONGEST: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Route {
    /// the app it ended in ("discord")
    app: String,
    task: String,
    steps: Vec<Value>,
}

/// The run that is going on.
#[derive(Debug, Clone, Default)]
pub(crate) struct Walk {
    app: String,
    steps: Vec<Value>,
    /// batches the agent sent
    pub acts: u32,
    /// a step nobody can repeat by words (a nameless icon, a point, a drag)
    lost: bool,
}

const LITTLE: &[&str] = &[
    "bana", "hadi", "kanka", "reis", "abi", "simdi", "sonra", "ve", "lutfen", "hemen", "bi", "bir", "tamam", "oradan", "buradan", "da", "de", "su", "bu", "o", "asiri", "cok", "hizlica", "hizli", "sekilde", "misin", "musun", "the", "a", "to", "please",
];

/// What a task is about, roughly: its words without endings.
fn words(task: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for w in task.split_whitespace() {
        let f = fold(w);
        let f: String = f.split('\'').next().unwrap_or("").chars().filter(|c| c.is_alphanumeric()).collect();
        if f.chars().count() < 2 || LITTLE.contains(&f.as_str()) {
            continue;
        }
        let s: String = f.chars().take(5).collect();
        if !v.contains(&s) {
            v.push(s);
        }
    }
    v
}

/// How alike two tasks are: the words they share, 0 when they are different things.
fn alike(a: &[String], b: &[String]) -> usize {
    let common = a.iter().filter(|w| b.contains(w)).count();
    let same_end = matches!((a.last(), b.last()), (Some(x), Some(y)) if x == y);
    if common >= 2 && (same_end || common * 2 >= a.len().min(b.len()).max(1)) { common * 2 + same_end as usize } else { 0 }
}

fn app_of(process: &str) -> String {
    fold(process.trim_end_matches(".exe").trim_end_matches(".EXE")).chars().filter(|c| c.is_alphanumeric()).collect()
}

/// "Hayır hayır yanlış anladın", "devam et": what was done then is the way of another task.
fn complains(task: &str) -> bool {
    let f = fold(task);
    let first = f.split_whitespace().next().unwrap_or("").to_string();
    matches!(first.as_str(), "hayir" | "yok" | "yanlis" | "aslinda" | "no" | "wrong" | "actually")
        || ["yanlis anla", "yanlis oldu", "oyle degil", "onu demedim", "dur demedim", "devam et", "olmadi", "yapmadin", "geri al", "not what i", "keep going", "go on"].iter().any(|p| f.contains(p))
        || crate::goal::of(task).open()
}

/// The best earlier way for `task`; `front`: the app in front now.
pub(crate) fn find<'a>(all: &'a [Route], task: &str, front: &str) -> Option<&'a Route> {
    let (t, said) = (words(task), fold(task));
    all.iter()
        .rev()
        .filter(|r| r.app == front || (r.app.len() >= 4 && said.contains(&r.app[..r.app.len().min(6)])) || words(&r.task).first() == t.first())
        .map(|r| (alike(&words(&r.task), &t), r))
        .filter(|(n, _)| *n > 0)
        .max_by_key(|(n, _)| *n)
        .map(|(_, r)| r)
}

fn short(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n { format!("{t}…") } else { t }
}

impl Route {
    pub fn hint(&self) -> String {
        format!(
            "[How a task like this went here before — “{}”: {}. If this one is alike, do it the same way in ONE `act` with the names changed: every click by text waits until its words are there. Leave out what was a detour. If it is something else, ignore this.]",
            short(&self.task, 120),
            Value::Array(self.steps.clone())
        )
    }
    fn json(&self) -> Value {
        json!({"app": self.app, "task": self.task, "steps": self.steps})
    }
    fn from(v: &Value) -> Option<Route> {
        Some(Route { app: v["app"].as_str()?.into(), task: v["task"].as_str()?.into(), steps: v["steps"].as_array()?.clone() })
    }
}

impl Engine {
    fn routes_file(&self) -> PathBuf {
        self.data_dir.join("routes.json")
    }

    fn routes_all(&self) -> Vec<Route> {
        let mut r = self.routes.lock();
        r.get_or_insert_with(|| {
            let v: Value = std::fs::read_to_string(self.routes_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            v.as_array().map(|a| a.iter().filter_map(Route::from).collect()).unwrap_or_default()
        })
        .clone()
    }

    /// For the agent's task ("" when nothing alike was done before).
    pub(crate) fn route_hint(&self, task: &str) -> String {
        let front = self.backend.front().map(|w| app_of(&w.process)).unwrap_or_default();
        let all = self.routes_all();
        match find(&all, task, &front) {
            Some(r) => {
                log::info!("route: like {:?} ({} steps)", short(&r.task, 60), r.steps.len());
                r.hint()
            }
            None => String::new(),
        }
    }

    pub(crate) fn walk_begin(&self) {
        *self.walk.lock() = Some(Walk::default());
    }

    pub(crate) fn walk_act(&self) {
        if let Some(w) = self.walk.lock().as_mut() {
            w.acts += 1;
        }
    }

    /// One step of the agent's that worked.
    pub(crate) fn walk_step(&self, a: &Action, el: Option<&El>) {
        if !self.external_run.load(Ordering::SeqCst) || self.leading_step.load(Ordering::SeqCst) {
            return;
        }
        let name = el.filter(|e| e.role != "icon").map(|e| short(e.name.trim(), 60)).filter(|n| !n.is_empty());
        let step = match a.kind {
            "click" | "move" => name.map(|n| {
                let mut v = json!({"type": a.kind, "text": n});
                if a.button != "left" {
                    v["button"] = json!(a.button);
                }
                if a.count > 1 {
                    v["count"] = json!(a.count);
                }
                vec![v]
            }),
            "type" => {
                let secret = el.is_some_and(|e| e.password);
                let mut v = json!({"type": "type", "text": short(&a.text, 80)});
                if a.enter {
                    v["enter"] = json!(true);
                }
                if a.clear {
                    v["clear"] = json!(true);
                }
                let field = match (a.target.is_some(), name) {
                    (true, Some(n)) => Some(json!({"type": "click", "text": n})),
                    (true, None) => None,
                    (false, _) => Some(Value::Null),
                };
                field.filter(|_| !secret).map(|f| if f.is_null() { vec![v] } else { vec![f, v] })
            }
            "key" => Some(vec![json!({"type": "key", "keys": a.keys})]),
            "scroll" => Some(vec![json!({"type": "scroll", "direction": a.direction, "amount": a.amount})]),
            "launch" => Some(vec![json!({"type": "launch", "app": a.app})]),
            "focus" => Some(vec![json!({"type": "focus", "window": short(&a.window, 60)})]),
            "wait" | "highlight" => return,
            _ => None,
        };
        let app = self.backend.front().map(|w| app_of(&w.process)).unwrap_or_default();
        if let Some(w) = self.walk.lock().as_mut() {
            match step {
                Some(s) => w.steps.extend(s),
                None => w.lost = true,
            }
            w.app = app;
        }
    }

    /// The run is over: worth remembering?
    pub(crate) fn walk_end(&self, ok: bool) {
        let Some(w) = self.walk.lock().take() else { return };
        let task = self.task.lock().trim().to_string();
        if !ok || complains(&task) || w.lost || w.acts < 2 || w.steps.len() < 2 || w.steps.len() > LONGEST || words(&task).len() < 2 {
            return;
        }
        let r = Route { app: w.app, task: short(&task, 160), steps: w.steps };
        let mut all = self.routes_all();
        // the newer way for the same thing
        all.retain(|x| words(&x.task) != words(&r.task));
        log::info!("route: remembered {:?} ({} steps in {})", short(&r.task, 60), r.steps.len(), r.app);
        all.push(r);
        let n = all.len().saturating_sub(MAX);
        all.drain(..n);
        let _ = std::fs::create_dir_all(&self.data_dir);
        let text = Value::Array(all.iter().map(Route::json).collect()).to_string();
        let tmp = self.routes_file().with_extension("tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, self.routes_file())) {
            log::warn!("route: could not be saved: {e}");
        }
        *self.routes.lock() = Some(all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(app: &str, task: &str) -> Route {
        Route { app: app.into(), task: task.into(), steps: vec![json!({"type": "click", "text": "Selim"})] }
    }

    #[test]
    fn a_complaint_teaches_nothing() {
        for t in ["Hayır hayır yanlış anladın", "Ben sana dur demedim devam et", "2048 oyna", "öyle değil diğer sekmeyi aç"] {
            assert!(complains(t), "{t}");
        }
        assert!(!complains("Discord'u aç mesaj yaz") && !complains("Instagram'da mesajları aç"));
    }

    #[test]
    fn a_task_like_one_before() {
        let all = [
            r("opera", "Instagram'da Selim'e selam yaz"),
            r("opera", "Instagram'da ana sayfaya dön"),
            r("discord", "Discord'da qqq'ye sağ tıkla bağlantısını kes"),
            r("steam", "Steam'de kütüphanemi aç"),
        ];
        let f = |t: &str, front: &str| find(&all, t, front).map(|r| r.task.as_str()).unwrap_or("-");
        assert_eq!(f("Instagram'da Metin'e naber kanka yaz", "opera"), "Instagram'da Selim'e selam yaz");
        assert_eq!(f("instagramda metin'e naber yaz", "notepad"), "Instagram'da Selim'e selam yaz");
        assert_eq!(f("Discord'da Ali'ye sağ tıkla bağlantısını kes", "discord"), "Discord'da qqq'ye sağ tıkla bağlantısını kes");
        assert_eq!(f("Ali'ye sağ tıkla bağlantısını kes", "discord"), "Discord'da qqq'ye sağ tıkla bağlantısını kes");
        for t in ["Instagram'da en son gönderiyi beğen", "Blender'da küpü sil", "Discord'da yayını aç", "bir film aç"] {
            assert_eq!(f(t, "opera"), "-", "{t}");
        }
    }
}
