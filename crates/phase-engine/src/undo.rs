//! "Geri al" (v1.7): what phase did last, taken back.
//!
//! Every action of a task is written down with what is in front before and after it. From that the
//! way back is worked out: a window that came is closed, one that was left comes to the front
//! again, a closed tab is reopened, typed text goes, a page goes back, a scroll is scrolled back.
//! When every step of the last task has a way back, phase walks it itself, last step first; when
//! one has none (a message that was sent, a button in some program) the agent gets the list and
//! undoes it on the screen.
//!
//! Each way back looks first whether things still are as the step left them: a window that is
//! gone, another page, or keys the user has pressed since (they are counted, never read) → the
//! agent looks at it instead of phase pressing Ctrl+Z into the user's own work.

use crate::actions::Action;
use crate::os::Os;
use crate::quick::fold;
use crate::quickrun::QErr;
use crate::Engine;
use phase_types::{WinOp, WinSel, WindowInfo};
use std::time::{Duration, Instant};

/// How long ago a task may have been to be meant by "geri al".
const FRESH: Duration = Duration::from_secs(30 * 60);
/// The same outside client's calls within this time are one piece of work.
const ONE_WORK: Duration = Duration::from_secs(20);
const KEEP: usize = 12;

/// The way back from one action.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Back {
    /// nothing to take back (a look, a wait, a selection)
    Nothing,
    /// these keys, in the window it happened in; `typed`: they would take back the user's own
    /// typing if there was any since; `title`: the page must still be the one the step led to
    Keys { keys: String, repeat: u32, typed: bool, title: bool },
    /// this many characters, just typed
    Erase(usize),
    Scroll { at: (i32, i32), direction: &'static str, amount: u32, unit: &'static str, modifiers: Vec<String> },
    /// the window that came goes
    Close,
    /// the window that was in front before comes back
    Front,
    Window(WinOp),
    Volume(u8),
    Timer(u64),
    /// a line in the notes (`brain.rs`)
    Note,
    /// a browser window that was closed
    Reopen,
    /// nobody knows
    Unknown,
}

pub(crate) struct Step {
    pub what: String,
    action: Option<Action>,
    role: String,
    changed: Option<bool>,
    at: Option<(i32, i32)>,
    before: WindowInfo,
    /// windows that were open before it
    known: Vec<(isize, String)>,
    after: Option<WindowInfo>,
    back: Option<Back>,
    /// how many keys the user had pressed by then
    keys: u64,
}

pub(crate) struct Deed {
    pub task: String,
    at: Instant,
    pub steps: Vec<Step>,
}

/// What was done, the newest last.
#[derive(Default)]
pub(crate) struct Journal {
    deeds: Vec<Deed>,
}

impl Journal {
    /// A task begins (or goes on: handed over to the agent, a sentence that continued).
    pub fn open(&mut self, task: &str) {
        if let Some(d) = self.deeds.last_mut() {
            if d.steps.is_empty() || (d.task == task && d.at.elapsed() < ONE_WORK) {
                d.task = task.to_string();
                d.at = Instant::now();
                return;
            }
        }
        self.deeds.push(Deed { task: task.to_string(), at: Instant::now(), steps: Vec::new() });
        if self.deeds.len() > KEEP {
            self.deeds.remove(0);
        }
    }

    /// v1.9: what was begun while the user was speaking belongs to the sentence it became.
    pub fn goes_on(&mut self, words: &str, task: &str) {
        if let Some(d) = self.deeds.last_mut().filter(|d| d.task == words) {
            d.task = task.to_string();
            d.at = Instant::now();
        }
    }

    /// How many steps the last task has, if it is this one.
    #[cfg(test)]
    pub fn goes_back_to(&self, task: &str) -> usize {
        self.deeds.last().filter(|d| d.task == task).map(|d| d.steps.len()).unwrap_or(0)
    }

    fn push(&mut self, s: Step) {
        if self.deeds.is_empty() {
            self.open("");
        }
        let d = self.deeds.last_mut().unwrap();
        d.at = Instant::now();
        d.steps.push(s);
        if d.steps.len() > 60 {
            // too long a way back to be sure of it
            d.steps.remove(0);
            d.steps[0].back = Some(Back::Unknown);
        }
    }

    /// What is in front once the last step has had its effect.
    fn arrived(&mut self, w: &WindowInfo) {
        if let Some(s) = self.deeds.last_mut().and_then(|d| d.steps.last_mut()).filter(|s| s.after.is_none()) {
            s.after = Some(w.clone());
        }
    }

    /// The last task that did anything.
    fn take(&mut self) -> Option<Deed> {
        while let Some(d) = self.deeds.pop() {
            if d.at.elapsed() > FRESH {
                self.deeds.clear();
                return None;
            }
            if d.steps.iter().any(|s| s.back != Some(Back::Nothing)) {
                return Some(d);
            }
        }
        None
    }
}

fn browser(w: &WindowInfo) -> bool {
    crate::os::is_browser(&w.process)
}

fn explorer(w: &WindowInfo) -> bool {
    crate::os::is_files(&w.process)
}

/// The desktop, the taskbar, the Start menu: no window to go back to.
fn shell(w: &WindowInfo) -> bool {
    w.hwnd == 0 || crate::os::is_desktop(&w.process, &w.title) || crate::os::is_shell(&w.process)
}

/// A title without what changes by itself: "(3) Gelen Kutusu — Opera" = "Gelen Kutusu — Opera".
fn plain(title: &str) -> String {
    let t = title.trim_start_matches(|c: char| c == '(' || c.is_ascii_digit() || c == '+' || c == ')' || c == '•' || c == '●' || c == '*' || c.is_whitespace());
    fold(t).chars().take(28).collect()
}

fn same_window(a: &WindowInfo, b: &WindowInfo) -> bool {
    a.hwnd == b.hwnd && a.process == b.process
}

fn keys(k: &str, repeat: u32) -> Back {
    Back::Keys { keys: k.into(), repeat, typed: false, title: false }
}

/// Media and volume keys pressed for the user.
pub(crate) fn media(k: &str, n: u32) -> Back {
    match k {
        "volumeup" => keys("volumedown", n),
        "volumedown" => keys("volumeup", n),
        "nexttrack" => keys("prevtrack", n),
        "prevtrack" => keys("nexttrack", n),
        k => keys(k, n),
    }
}

/// Edits: what Ctrl+Z takes back.
fn edit(repeat: u32) -> Back {
    Back::Keys { keys: "ctrl+z".into(), repeat, typed: true, title: false }
}

/// A page that was left.
fn page() -> Back {
    Back::Keys { keys: "alt+left".into(), repeat: 1, typed: false, title: true }
}

/// The way back from `a`. `prev`: the keys pressed right before it (what an address was typed into).
#[allow(clippy::too_many_arguments)]
fn way_back(a: &Action, role: &str, changed: Option<bool>, at: Option<(i32, i32)>, before: &WindowInfo, after: &WindowInfo, known: &[(isize, String)], prev: Option<&str>) -> Back {
    let same = same_window(before, after);
    let turned = plain(&before.title) != plain(&after.title);
    match a.kind {
        "move" | "wait" | "highlight" | "clipboard" | "select" => return Back::Nothing,
        "window" | "focus" => {
            return match a.op {
                _ if a.kind == "focus" || a.op == "focus" => if same || shell(before) { Back::Nothing } else { Back::Front },
                "minimize" => Back::Window(WinOp::Restore),
                "maximize" | "move" | "resize" if before.rect.w > 0 => Back::Window(WinOp::Place(before.rect)),
                "restore" => Back::Window(WinOp::Maximize),
                "close" if browser(before) => Back::Reopen,
                _ => Back::Unknown,
            }
        }
        _ => {}
    }
    if !same && !shell(after) {
        // something else is in front now
        let new = !known.iter().any(|k| k.0 == after.hwnd && k.1 == after.process);
        return if new { Back::Close } else if shell(before) { Back::Window(WinOp::Minimize) } else { Back::Front };
    }
    match a.kind {
        "scroll" => {
            let opposite = match a.direction {
                "up" => "down",
                "left" => "right",
                "right" => "left",
                _ => "up",
            };
            match at {
                Some(at) => Back::Scroll { at, direction: opposite, amount: a.amount, unit: a.unit, modifiers: a.modifiers.clone() },
                None => Back::Unknown,
            }
        }
        "type" if a.enter => match prev {
            // the tab it was typed into goes by itself
            Some("ctrl+t") => Back::Nothing,
            Some("ctrl+l") if browser(before) || explorer(before) => page(),
            _ if browser(before) && turned => page(),
            _ => Back::Unknown,
        },
        "type" if a.text.is_empty() && !a.clear => Back::Nothing,
        "type" if a.clear || a.text.contains('\n') || a.text.chars().count() > 200 => edit(1),
        "type" => Back::Erase(a.text.chars().count()),
        "key" => {
            let k = a.keys.to_lowercase();
            let n = a.repeat.max(1);
            match k.as_str() {
                "ctrl+t" | "ctrl+shift+t" if browser(before) => keys("ctrl+w", n),
                "ctrl+w" if browser(before) => keys("ctrl+shift+t", n),
                "alt+left" | "browserback" => Back::Keys { keys: "alt+right".into(), repeat: n, typed: false, title: true },
                "alt+right" | "browserforward" => Back::Keys { keys: "alt+left".into(), repeat: n, typed: false, title: true },
                "ctrl+tab" => keys("ctrl+shift+tab", n),
                "ctrl+shift+tab" => keys("ctrl+tab", n),
                "ctrl+add" => keys("ctrl+subtract", n),
                "ctrl+subtract" => keys("ctrl+add", n),
                "f11" | "win+d" => keys(&k, n),
                "playpause" | "volumemute" | "volumeup" | "volumedown" | "nexttrack" | "prevtrack" => media(&k, n),
                "win+left" | "win+right" | "win+up" | "win+down" if before.rect.w > 0 && !shell(before) => Back::Window(WinOp::Place(before.rect)),
                "ctrl+z" => Back::Keys { keys: "ctrl+y".into(), repeat: n, typed: true, title: false },
                "ctrl+y" => edit(n),
                "ctrl+v" | "ctrl+x" | "delete" | "ctrl+b" | "ctrl+i" | "ctrl+u" | "backspace" => edit(if k == "backspace" { 1 } else { n }),
                "ctrl+l" | "ctrl+a" | "ctrl+c" | "ctrl+f" | "escape" | "tab" | "shift+tab" | "home" | "end" | "ctrl+home" | "ctrl+end" | "pageup" | "pagedown" | "left" | "right" | "up" | "down" | "win" | "alt" | "f5"
                | "ctrl+shift+c" | "f6" => Back::Nothing,
                "enter" if browser(before) && turned => page(),
                _ => Back::Unknown,
            }
        }
        "click" => {
            let role = role.to_lowercase();
            if a.button == "right" || changed == Some(false) || matches!(role.as_str(), "edit" | "combobox") {
                return Back::Nothing;
            }
            // the tab strip and the address bar: "back" would leaf through another tab's pages
            let on_page = at.is_some_and(|p| p.1 > before.rect.y + 78);
            if browser(before) && turned && on_page && a.button == "left" { page() } else { Back::Unknown }
        }
        // files: Explorer takes its own moves back
        "drag" if explorer(before) || explorer(after) => edit(1),
        _ => Back::Unknown,
    }
}

impl Deed {
    /// The way back, last step first; None when a step has none. Worked out in phase's own words
    /// for the shortcuts ([`Os::plain`]); [`Engine::press`] presses them as they are here.
    #[cfg(test)]
    fn way(&mut self) -> Option<Vec<(Back, WindowInfo, WindowInfo, u64)>> {
        self.way_on(Os::Windows)
    }

    fn way_on(&mut self, os: Os) -> Option<Vec<(Back, WindowInfo, WindowInfo, u64)>> {
        let mut prev: Option<String> = None;
        let mut out = Vec::new();
        for s in &mut self.steps {
            let after = s.after.clone().unwrap_or_else(|| s.before.clone());
            let mut action = s.action.clone();
            if let Some(a) = action.as_mut().filter(|a| a.kind == "key" && !os.windows()) {
                a.keys = os.plain(&a.keys);
            }
            let back = match (&s.back, &action) {
                (Some(b), _) => b.clone(),
                (None, Some(a)) => way_back(a, &s.role, s.changed, s.at, &s.before, &after, &s.known, prev.as_deref()),
                _ => Back::Unknown,
            };
            prev = action.as_ref().filter(|a| a.kind == "key").map(|a| a.keys.to_lowercase());
            log::info!("undo: {} ← {back:?}", s.what);
            match back {
                Back::Unknown => return None,
                Back::Nothing => {}
                b => out.push((b, s.before.clone(), after, s.keys)),
            }
        }
        out.reverse();
        Some(out)
    }
}

/// Is `words` (folded, without case endings of its own) a wish to take back the last thing?
/// "mesajı geri al", "videoyu geri al" name something else.
pub(crate) fn meant(words: &[String]) -> bool {
    const LEAD: &[&str] = &["hayir", "yok", "yanlis", "yanlislik", "oldu", "olmadi", "olmamis", "dur", "tamam", "onu", "bunu", "sunu", "hepsini", "hemen", "simdi", "lutfen", "kanka", "reis", "abi", "bi", "bir", "ya", "hadi", "sen", "su", "o", "ok"];
    const WHAT: &[&str] = &[
        "", "yaptigini", "son yaptigini", "en son yaptigini", "az once yaptigini", "demin yaptigini", "yaptigin seyi", "son yaptigin seyi", "yaptiklarini", "son yaptiklarini", "az onceki", "az oncekini", "son islemi",
        "islemi", "son isi", "yaptigin isi", "son yaptigin isi", "son hareketi", "son adimi", "seyi", "her seyi",
    ];
    let w: Vec<&str> = words.iter().map(String::as_str).skip_while(|w| LEAD.contains(w)).filter(|w| !matches!(*w, "lutfen" | "hemen" | "kanka" | "ya" | "bi")).collect();
    let t = w.join(" ");
    if matches!(t.as_str(), "undo" | "undo that" | "undo it" | "undo this" | "take it back" | "undo last action" | "eskisi gibi yap" | "eski haline getir" | "eski haline dondur" | "eski haline al" | "eskiye dondur" | "eski haline don") {
        return true;
    }
    let polite = |v: &str| matches!(v, "geri al" | "geri alsana" | "geri alir misin" | "geri alabilir misin" | "geri aliver" | "geri dondur" | "geri cevir");
    WHAT.iter().any(|x| t.strip_prefix(x).is_some_and(|r| (x.is_empty() || r.starts_with(' ')) && polite(r.trim())))
}

impl Engine {
    async fn in_front(&self) -> Option<WindowInfo> {
        let b = self.backend.clone();
        tokio::task::spawn_blocking(move || b.front()).await.ok().flatten()
    }

    /// Before an action: what is in front, which windows there are.
    pub(crate) async fn undo_before(&self, a: &Action) -> Option<(WindowInfo, Vec<(isize, String)>)> {
        if matches!(a.kind, "move" | "wait" | "highlight" | "done" | "ask") {
            return None;
        }
        let w = self.in_front().await?;
        self.undo.lock().arrived(&w);
        let opens = matches!(a.kind, "click" | "launch" | "focus") || (a.kind == "key" && a.keys.to_lowercase().contains("enter")) || (a.kind == "type" && a.enter) || (a.kind == "key" && self.os().plain(&a.keys).starts_with("win"));
        let known = if opens {
            let seen = self.last_obs.lock().as_ref().filter(|o| o.at.elapsed() < Duration::from_secs(12)).map(|o| o.snap.windows.clone());
            let list = match seen {
                Some(l) => l,
                None => {
                    let b = self.backend.clone();
                    self.uia.run(move || b.snapshot(0)).await.ok().and_then(|r| r.ok()).map(|s| s.windows).unwrap_or_default()
                }
            };
            list.into_iter().map(|w| (w.hwnd, w.process)).chain(std::iter::once((w.hwnd, w.process.clone()))).collect()
        } else {
            vec![]
        };
        Some((w, known))
    }

    /// … and after it went well.
    pub(crate) fn undo_note(&self, a: &Action, what: &str, role: &str, changed: Option<bool>, at: Option<(i32, i32)>, before: Option<(WindowInfo, Vec<(isize, String)>)>) {
        let Some((before, known)) = before else { return };
        let mut a = a.clone();
        if a.kind == "type" && a.text.chars().count() <= 200 && !a.text.contains('\n') {
            // how much, not what
            a.text = "x".repeat(a.text.chars().count());
        } else if a.kind == "type" {
            a.text = "x\n".into();
        }
        self.undo.lock().push(Step { what: what.chars().take(90).collect(), action: Some(a), role: role.into(), changed, at, before, known, after: None, back: None, keys: self.watch.keys_seen() });
    }

    /// A step whose way back is known at once (the volume, a reminder).
    pub(crate) fn undo_known(&self, what: &str, back: Back) {
        self.undo.lock().push(Step { what: what.into(), action: None, role: String::new(), changed: None, at: None, before: WindowInfo::default(), known: vec![], after: Some(WindowInfo::default()), back: Some(back), keys: self.watch.keys_seen() });
    }

    /// A task has ended: a moment later its last step has had its effect.
    pub(crate) fn undo_settled(&self) {
        let e = self.arc();
        self.spawn(async move {
            tokio::time::sleep(Duration::from_millis(1300)).await;
            if !e.running() {
                if let Some(w) = e.in_front().await {
                    e.undo.lock().arrived(&w);
                }
            }
        });
    }

    async fn window_do(&self, hwnd: isize, op: WinOp) -> Result<(), QErr> {
        let b = self.backend.clone();
        let sel = WinSel { hwnd, ..Default::default() };
        match self.uia.run(move || b.window_op(&sel, op)).await {
            Ok(Ok(Some(_))) => Ok(()),
            Ok(Ok(None)) => Err(QErr::Failed("that window is gone".into())),
            Ok(Err(e)) => Err(QErr::Failed(format!("{e:#}"))),
            Err(e) => Err(QErr::Failed(format!("{e:#}"))),
        }
    }

    async fn press(&self, k: &str, n: u32) -> Result<(), QErr> {
        let (b, k) = (self.backend.clone(), self.own_keys(k).map_err(QErr::Failed)?);
        let r = self
            .screen
            .run(move || -> anyhow::Result<()> {
                for i in 0..n {
                    if i > 0 {
                        std::thread::sleep(Duration::from_millis(35));
                    }
                    b.key_combo(&k)?;
                }
                Ok(())
            })
            .await;
        match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(QErr::Failed(format!("{e:#}"))),
            Err(e) => Err(QErr::Failed(format!("{e:#}"))),
        }
    }

    /// `w` in front (it may have been left since).
    async fn go_to(&self, w: &WindowInfo) -> Result<WindowInfo, QErr> {
        for i in 0..8 {
            match self.in_front().await {
                Some(f) if same_window(&f, w) => return Ok(f),
                _ if i == 0 => self.window_do(w.hwnd, WinOp::Focus).await?,
                _ => {}
            }
            tokio::time::sleep(Duration::from_millis(70)).await;
        }
        Err(QErr::Failed(format!("“{}” does not come to the front", w.title)))
    }

    async fn walk_back(&self, back: &Back, before: &WindowInfo, after: &WindowInfo, seen: u64) -> Result<(), QErr> {
        let typed_since = self.watch.keys_seen() != seen;
        match back {
            Back::Nothing => Ok(()),
            Back::Unknown => Err(QErr::Failed("no way back is known".into())),
            Back::Volume(p) => self.quick_volume(*p).await,
            Back::Timer(id) => {
                self.timer_drop(*id);
                Ok(())
            }
            Back::Note => {
                self.brain_drop();
                Ok(())
            }
            Back::Close => self.window_do(after.hwnd, WinOp::Close).await,
            Back::Front => self.window_do(before.hwnd, WinOp::Focus).await,
            Back::Window(op) => {
                let w = if *op == WinOp::Minimize { after } else { before };
                self.window_do(w.hwnd, *op).await?;
                if *op == WinOp::Restore {
                    self.window_do(w.hwnd, WinOp::Focus).await?;
                }
                Ok(())
            }
            Back::Reopen => {
                // any window of that browser takes the shortcut; with none left somebody has to look
                let b = self.backend.clone();
                let l = self.uia.run(move || b.snapshot(0)).await.ok().and_then(|r| r.ok()).map(|s| s.windows).unwrap_or_default();
                let w = l.iter().find(|w| w.process == before.process).cloned().ok_or_else(|| QErr::Failed("the browser is closed".into()))?;
                self.go_to(&w).await?;
                self.press("ctrl+shift+t", 1).await
            }
            Back::Scroll { at, direction, amount, unit, modifiers } => {
                self.go_to(after).await?;
                let (x, y) = self.default_space().to_model(at.0 as f64, at.1 as f64);
                self.undo_act(serde_json::json!({"type": "scroll", "direction": direction, "amount": amount, "unit": unit, "modifiers": modifiers, "x": x, "y": y})).await
            }
            Back::Erase(n) => {
                if typed_since {
                    return Err(QErr::Failed("keys were pressed since".into()));
                }
                self.go_to(after).await?;
                self.press("backspace", *n as u32).await
            }
            Back::Keys { keys, repeat, typed, title } => {
                if *typed && typed_since {
                    return Err(QErr::Failed("keys were pressed since".into()));
                }
                // media keys go to whoever plays
                let anywhere = keys.starts_with("volume") || matches!(keys.as_str(), "playpause" | "nexttrack" | "prevtrack" | "win+d");
                if !anywhere {
                    let f = self.go_to(after).await?;
                    if *title && plain(&f.title) != plain(&after.title) {
                        return Err(QErr::Failed("another page is open now".into()));
                    }
                }
                self.press(keys, *repeat).await?;
                if *title && plain(&before.title) != plain(&after.title) {
                    // did it lead back to where it was?
                    for _ in 0..22 {
                        tokio::time::sleep(Duration::from_millis(110)).await;
                        if self.in_front().await.is_some_and(|f| plain(&f.title) == plain(&before.title)) {
                            return Ok(());
                        }
                    }
                    return Err(QErr::Failed("the page did not go back".into()));
                }
                Ok(())
            }
        }
    }

    /// One action through the normal pipeline (the pointer shows it).
    async fn undo_act(&self, v: serde_json::Value) -> Result<(), QErr> {
        let mut ctx = crate::exec::BatchCtx::new(None);
        ctx.next_done = true;
        match self.run_one(&v, &mut ctx).await {
            Err(_) => Err(QErr::Stopped),
            Ok(r) if r["status"] == "ok" => Ok(()),
            Ok(r) => Err(QErr::Failed(r["error"].as_str().unwrap_or("it did not work").to_string())),
        }
    }

    /// "Geri al". Err(Failed) = the agent does it, with [`Engine::undo_brief`].
    pub(crate) async fn undo_last(&self) -> Result<String, QErr> {
        if let Some(w) = self.in_front().await {
            self.undo.lock().arrived(&w);
        }
        let Some(mut d) = self.undo.lock().take() else {
            let t = self.say("There is nothing of mine to undo.", "Geri alacağım bir şey yok.");
            self.emit("info", serde_json::json!({"code": "undo_none", "text": t}));
            return Ok(t);
        };
        let done: Vec<String> = d.steps.iter().map(|s| s.what.clone()).collect();
        let how = self.os().text("a message that was sent → unsend / delete that message; a tab that was closed → ctrl+shift+t; a page that was opened → alt+left or close its tab; typed text → ctrl+z; a window that was opened → close it; a file that was moved or deleted in Explorer → ctrl+z there; a switch that was flipped → flip it back.");
        *self.undo_brief.lock() = Some(format!(
            "[“{}” — the user wants what you did last taken back. The instruction was “{}”; done for it, in this order: {}. Undo exactly these effects on the screen, the last one first, and nothing else: {how} Steps that changed nothing need no undoing. If it cannot be undone, say so in `done`.]",
            self.say("Undo", "Geri al"),
            d.task.chars().take(200).collect::<String>(),
            done.join("; ")
        ));
        let Some(way) = d.way_on(self.os()) else { return Err(QErr::Failed("one of its steps has no known way back".into())) };
        let mut r = Ok(());
        for (i, (back, before, after, seen)) in way.iter().enumerate() {
            if self.control.should_abort() {
                r = Err(QErr::Stopped);
                break;
            }
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            r = self.walk_back(back, before, after, *seen).await;
            if let Err(QErr::Failed(w)) = &r {
                log::info!("undo: {back:?}: {w}");
                if i > 0 {
                    // part of the way is walked: the agent has to know
                    if let Some(b) = self.undo_brief.lock().as_mut() {
                        b.push_str(&format!("\n[phase has already undone the last {i} of these steps itself; go on with the ones before them.]"));
                    }
                }
                break;
            }
        }
        r?;
        *self.undo_brief.lock() = None;
        let t = d.task.chars().take(60).collect::<String>();
        Ok(if self.lang() == "tr" { format!("Geri alındı: “{t}”.") } else { format!("Undone: “{t}”.") })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::normalize_action;
    use phase_types::Rect;
    use serde_json::{json, Value};
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    fn win(hwnd: isize, title: &str, process: &str) -> WindowInfo {
        WindowInfo { hwnd, title: title.into(), process: process.into(), rect: Rect::new(0, 0, 1600, 900), foreground: true, ..Default::default() }
    }

    /// On the simulated desktop: said, done, taken back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn taken_back_on_the_desktop() {
        let d = std::env::temp_dir().join(format!("phase-undo-{}-{}", std::process::id(), crate::util::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        let b = crate::fake::desktop();
        let e = Engine::new(crate::EngineOptions {
            backend: b.clone(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: "/opt/phase/phase.exe".into(),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap();
        let mut rx = e.subscribe();
        let e2 = e.clone();
        let mut say = async move |t: &str| {
            e2.handle_ui(json!({"type": "run", "task": t})).await;
            let mut info = None;
            loop {
                let v = tokio::time::timeout(Duration::from_secs(8), rx.recv()).await.expect("run_end").unwrap();
                if v["type"] == "info" {
                    info = v["code"].as_str().map(String::from);
                }
                if v["type"] == "run_end" {
                    return (v["status"].as_str().unwrap().to_string(), info);
                }
            }
        };
        // nothing yet
        assert_eq!(say("geri al").await, ("done".into(), Some("undo_none".into())));
        // a scroll goes back up
        assert_eq!(say("aşağı kaydır").await.0, "done");
        let n = b.log.lock().len();
        assert_eq!(say("bunu geri al").await, ("done".into(), None));
        let l = b.log.lock()[n..].join(" | ");
        assert!(l.contains(" 0,120") || l.contains(" 0,7"), "scrolled up: {l}");
        // what an agent typed is erased, the rest of the text stays
        b.st.lock().text = "önce ".into();
        e.external_run.store(true, Ordering::SeqCst);
        e.begin("selam yaz").await;
        let r = e.call_tool("act", &json!({"actions": [{"type": "type", "text": "selam"}], "observe_after": false})).await.unwrap();
        e.external_run.store(false, Ordering::SeqCst);
        assert!(r.0[0]["text"].as_str().unwrap().contains("1. type: ok"), "{:?}", r.0);
        assert_eq!(b.st.lock().text, "önce selam");
        assert!(!format!("{:?}", e.undo.lock().deeds.last().unwrap().steps[0].action).contains("selam"), "the words themselves are not kept");
        assert_eq!(say("geri al").await.0, "done");
        assert_eq!(b.st.lock().text, "önce ");
        // a button of a program: phase does not guess, the agent gets the list
        e.external_run.store(true, Ordering::SeqCst);
        e.begin("bunu sakla").await;
        e.call_tool("act", &json!({"actions": [{"type": "click", "text": "Save"}], "observe_after": false})).await.unwrap();
        e.external_run.store(false, Ordering::SeqCst);
        assert!(matches!(e.undo_last().await, Err(QErr::Failed(_))));
        let brief = e.undo_brief.lock().take().unwrap();
        assert!(brief.contains("“bunu sakla”") && brief.contains("Save"), "{brief}");
    }

    fn back(a: Value, before: &WindowInfo, after: &WindowInfo, prev: Option<&str>) -> Back {
        let a = normalize_action(&a).unwrap();
        way_back(&a, "", Some(true), Some((700, 400)), before, after, &[(1, "opera.exe".into()), (2, "Discord.exe".into()), (3, "explorer.exe".into())], prev)
    }

    #[test]
    fn the_way_back_from_everyday_steps() {
        let yt = win(1, "YouTube - Opera", "opera.exe");
        let video = win(1, "(2) Kedi videosu - YouTube - Opera", "opera.exe");
        let dc = win(2, "@volkan - Discord", "Discord.exe");
        let ex = win(3, "Resimler", "explorer.exe");
        let note = win(9, "Adsız - Not Defteri", "notepad.exe");
        // windows
        assert_eq!(back(json!({"type": "launch", "app": "not defteri"}), &yt, &note, None), Back::Close);
        assert_eq!(back(json!({"type": "click", "x": 700, "y": 700}), &yt, &dc, None), Back::Front);
        assert_eq!(back(json!({"type": "click", "x": 700, "y": 700}), &win(7, "Program Manager", "explorer.exe"), &dc, None), Back::Window(WinOp::Minimize));
        assert_eq!(back(json!({"type": "window", "op": "minimize"}), &dc, &yt, None), Back::Window(WinOp::Restore));
        assert_eq!(back(json!({"type": "window", "op": "close"}), &yt, &dc, None), Back::Reopen);
        assert_eq!(back(json!({"type": "window", "op": "close"}), &note, &dc, None), Back::Unknown);
        // pages
        assert_eq!(back(json!({"type": "click", "x": 500, "y": 400}), &yt, &video, None), page());
        assert_eq!(back(json!({"type": "key", "keys": "ctrl+w"}), &yt, &video, None), keys("ctrl+shift+t", 1));
        assert_eq!(back(json!({"type": "type", "text": "youtube.com", "enter": true}), &yt, &video, Some("ctrl+t")), Back::Nothing);
        assert_eq!(back(json!({"type": "type", "text": "youtube.com", "enter": true}), &yt, &video, Some("ctrl+l")), page());
        // a message that was sent, a button somewhere: the agent
        assert_eq!(back(json!({"type": "type", "text": "selam", "enter": true}), &dc, &dc, None), Back::Unknown);
        assert_eq!(back(json!({"type": "click", "x": 700, "y": 400}), &dc, &dc, None), Back::Unknown);
        // text
        assert_eq!(back(json!({"type": "type", "text": "selam"}), &dc, &dc, None), Back::Erase(5));
        assert_eq!(back(json!({"type": "type", "text": "selam", "clear": true}), &note, &note, None), edit(1));
        assert_eq!(back(json!({"type": "key", "keys": "delete"}), &ex, &ex, None), edit(1));
        assert_eq!(back(json!({"type": "drag", "x": 1, "y": 1, "to_x": 90, "to_y": 90}), &ex, &ex, None), edit(1));
        assert_eq!(back(json!({"type": "drag", "x": 1, "y": 1, "to_x": 90, "to_y": 90}), &dc, &dc, None), Back::Unknown);
        // nothing to undo
        for a in [json!({"type": "key", "keys": "ctrl+a"}), json!({"type": "move", "x": 5, "y": 5}), json!({"type": "click", "x": 5, "y": 5, "button": "right"})] {
            assert_eq!(back(a.clone(), &dc, &dc, None), Back::Nothing, "{a}");
        }
        match back(json!({"type": "scroll", "direction": "down", "amount": 7}), &yt, &yt, None) {
            Back::Scroll { direction, amount, .. } => assert_eq!((direction, amount), ("up", 7)),
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn who_means_the_last_thing() {
        let m = |t: &str| meant(&fold(t).replace('\'', " ").split_whitespace().map(String::from).collect::<Vec<_>>());
        for t in ["geri al", "Bunu geri al", "yanlış oldu geri al", "hayır geri al kanka", "son yaptığını geri alır mısın", "yaptığın şeyi geri al", "eski haline getir", "tamam onu geri al", "undo that", "az önce yaptığını geri al"] {
            assert!(m(t), "{t}");
        }
        for t in ["mesajı geri al", "videoyu geri al", "geri", "geri dön", "geri sar", "kapattığın sekmeyi geri aç", "geri alma", "Volkan'dan kitabı geri al"] {
            assert!(!m(t), "{t}");
        }
    }

    #[test]
    fn the_journal_keeps_tasks_apart() {
        let mut j = Journal::default();
        assert!(j.take().is_none());
        let step = |b: Back| Step { what: "x".into(), action: None, role: String::new(), changed: None, at: None, before: win(1, "a", "a.exe"), known: vec![], after: None, back: Some(b), keys: 0 };
        j.open("bir");
        j.push(step(keys("a", 1)));
        j.open("iki");
        j.push(step(Back::Nothing)); // a look only
        j.open("iki"); // the agent goes on with it
        j.open("üç");
        j.push(step(keys("b", 1)));
        j.push(step(Back::Timer(5)));
        let mut d = j.take().unwrap();
        assert_eq!((d.task.as_str(), d.steps.len()), ("üç", 2));
        assert_eq!(d.way().unwrap()[0].0, Back::Timer(5), "last first");
        assert_eq!(j.take().unwrap().task, "bir", "what did nothing is passed over");
        assert!(j.take().is_none());
        j.open("dört");
        j.push(step(keys("a", 1)));
        j.push(step(Back::Unknown));
        assert!(j.take().unwrap().way().is_none());
        assert_eq!(plain("(3) Gelen Kutusu - Gmail"), plain("(12) Gelen Kutusu - Gmail"));
    }

    /// What was pressed is known by its Mac name, and the way back is in phase's own words.
    #[test]
    fn a_macs_shortcuts_are_understood() {
        let step = |k: &str| Step {
            what: k.into(),
            action: Some(crate::actions::normalize_action_on(&json!({"type": "key", "keys": k}), Os::Mac).unwrap()),
            role: String::new(),
            changed: Some(true),
            at: None,
            before: win(1, "a", "Safari"),
            known: vec![],
            after: None,
            back: None,
            keys: 0,
        };
        let way = |k: &str, os: Os| {
            let mut j = Journal::default();
            j.open("x");
            j.push(step(k));
            let mut d = j.take()?;
            let first = d.way_on(os).map(|w| w.len());
            assert_eq!(first, d.way_on(os).map(|w| w.len()), "asked twice, the same");
            d.way_on(os).and_then(|w| w.into_iter().next()).map(|w| w.0)
        };
        assert_eq!(way("cmd+w", Os::Mac), Some(keys("ctrl+shift+t", 1)));
        assert_eq!(way("command+[", Os::Mac), Some(Back::Keys { keys: "alt+right".into(), repeat: 1, typed: false, title: true }));
        assert_eq!(way("cmd+z", Os::Mac), Some(Back::Keys { keys: "ctrl+y".into(), repeat: 1, typed: true, title: false }));
        assert_eq!(way("cmd+backspace", Os::Mac), Some(edit(1)));
        assert_eq!(way("ctrl+w", Os::Mac), None, "Control+W closes no tab there");
    }
}
