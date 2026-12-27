//! Running instant commands on the screen, like a person (v0.6.6).
//!
//! Every step goes through [`Engine::run_one`], so it looks and behaves like an agent action: the
//! agent cursor glides to the taskbar button and clicks it, the address bar gets typed into with
//! the caret glow, Esc / grabbing the mouse stops it, safety rules apply.

use crate::exec::BatchCtx;
use crate::instant::Need;
use crate::observe::Observation;
use crate::os;
use crate::quick::{self, fold, hits, ocr_phrases, pick_element_scored, Quick, BROWSER_PROCESSES};
use crate::tube;
use crate::Engine;
use phase_types::{Rect, WindowInfo};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(crate) enum QErr {
    /// Esc / the user took the mouse: the run ends as "stopped".
    Stopped,
    /// Nothing by that name on the screen: the agent takes over.
    NotFound(String),
    /// A step failed: the agent takes over.
    Failed(String),
}

/// Words, with the picture they were read in.
pub(crate) struct OcrSeen {
    at: Instant,
    region: Rect,
    lang: String,
    fp: crate::frames::Fingerprint,
    words: Vec<(String, (i32, i32, i32, i32), u32)>,
}

fn stem(process: &str) -> String {
    os::stem(process)
}

pub(crate) fn is_browser(w: &WindowInfo) -> bool {
    os::is_browser(&w.process)
}

/// What a browser's title says about the page: without "(5) " in front and the browser's name.
pub(crate) fn page_of(title: &str) -> &str {
    let t = title.trim_start_matches(|c: char| c == '(' || c == ')' || c == '+' || c == '•' || c.is_ascii_digit() || c.is_whitespace());
    let t = if t.is_empty() { title } else { t };
    match t.rfind([' ', '\u{a0}']).map(|_| t.rsplit_once(" - ")) {
        Some(Some((page, app))) if BROWSER_PROCESSES.iter().any(|b| fold(app).contains(b)) || fold(app).contains("edge") => page,
        _ => t,
    }
}

fn matches_hint(w: &WindowInfo, hint: &str) -> bool {
    hits(&stem(&w.process), hint) || hits(&fold(&w.title), hint)
}

impl Engine {
    pub(crate) fn quick_work(&self) -> Rect {
        let (x, y) = self.here().center();
        self.backend.work_area(x, y)
    }

    pub(crate) async fn quick_obs(&self) -> Arc<Observation> {
        self.observe("text", Some(400), false, false).await
    }

    /// One action through the normal pipeline.
    async fn q_act(&self, v: Value, obs: Option<Arc<Observation>>) -> Result<(), QErr> {
        self.q_act_as(v, obs, false).await
    }

    /// `last`: nothing comes after it, its settled view is not needed (v1.4).
    pub(crate) async fn q_act_as(&self, v: Value, obs: Option<Arc<Observation>>, last: bool) -> Result<(), QErr> {
        let mut ctx = BatchCtx::new(obs);
        ctx.next_done = last;
        let v = self.own_action(v).map_err(QErr::Failed)?;
        match self.run_one(&v, &mut ctx).await {
            Err(_) => Err(QErr::Stopped),
            Ok(r) if r["status"] == "ok" => Ok(()),
            Ok(r) => Err(QErr::Failed(
                r.get("error").or_else(|| r.get("reason")).and_then(|x| x.as_str()).unwrap_or("action failed").to_string(),
            )),
        }
    }

    /// A step phase thought of itself: its shortcut as it is pressed on this desktop.
    fn own_action(&self, mut v: Value) -> Result<Value, String> {
        if v["type"] == "key" {
            if let Some(k) = v["keys"].as_str() {
                v["keys"] = json!(self.own_keys(k)?);
            }
        }
        Ok(v)
    }

    /// The taskbar button whose name contains `hint` (elements outside the work area).
    fn taskbar_button(obs: &Observation, hint: &str, work: Rect) -> Option<u32> {
        if hint.is_empty() {
            return None;
        }
        obs.snap
            .elements
            .iter()
            .filter(|e| {
                let (cx, cy) = e.center();
                let outside = cx < work.x || cx > work.x + work.w || cy < work.y || cy > work.y + work.h;
                outside && matches!(e.role.as_str(), "button" | "splitbutton" | "menuitem" | "listitem") && fold(&e.name).contains(hint)
            })
            .min_by_key(|e| e.name.len())
            .map(|e| e.id)
    }

    /// Windows list only (cheap), for waiting until an app shows up.
    async fn quick_windows(&self) -> Option<(String, Vec<WindowInfo>)> {
        let b = self.backend.clone();
        match self.uia.run(move || b.snapshot(0)).await {
            Ok(Ok(s)) => {
                self.eye.front(s.windows.iter().find(|w| w.foreground));
                Some((s.active_process, s.windows))
            }
            _ => None,
        }
    }

    /// Wait (≤ `ms`) until a window matching `hint` is in front.
    pub(crate) async fn wait_front(&self, hint: &str, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            if self.front_now().await.is_some_and(|w| matches_hint(&w, hint)) {
                return true;
            }
            if Instant::now() >= end || self.control.should_abort() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(35)).await;
        }
    }

    /// v2.0: straight to the front (the taskbar button took 1.2 s). False when Windows does not let
    /// it come up: the button then.
    async fn to_front(&self, w: &WindowInfo, hint: &str) -> Result<bool, QErr> {
        if w.title.trim().is_empty() {
            return Ok(false);
        }
        match self.q_act_as(json!({"type": "focus", "window": w.title}), None, true).await {
            Ok(()) if self.wait_front(hint, 350).await => Ok(true),
            Err(QErr::Stopped) => Err(QErr::Stopped),
            _ => {
                log::info!("quick: {} did not come to the front by itself", w.title);
                Ok(false)
            }
        }
    }

    /// Bring an app to the front like a person: its taskbar button, its window, or Start.
    async fn quick_app(&self, search: &str, hint: &str) -> Result<(), QErr> {
        let obs = self.quick_obs().await;
        let work = self.quick_work();
        // (its own window before a page that has its name in the title)
        let own = |w: &&WindowInfo| hits(&stem(&w.process), hint);
        // outside Windows a hint has several everyday words in it ("notes", "calendar"): a page called
        // so is not the app
        let page = |w: &&WindowInfo| !self.os().windows() && is_browser(w);
        let open = obs.snap.windows.iter().find(own).or_else(|| obs.snap.windows.iter().find(|w| matches_hint(w, hint) && !page(w))).cloned();
        if let Some(w) = open {
            if w.foreground || hits(&stem(&obs.snap.active_process), hint) {
                return Ok(()); // already in front
            }
            if self.to_front(&w, hint).await? {
                return Ok(());
            }
            if !self.os().windows() {
                // the system brings the window of an app that runs to the front
                return self.q_act(json!({"type": "launch", "app": search}), None).await;
            }
            return match Self::taskbar_button(&obs, hint, work) {
                Some(id) => self.q_act(json!({"type": "click", "id": id}), Some(obs.clone())).await,
                None => Err(QErr::Failed(format!("{} did not come to the front", w.title))),
            };
        }
        // (outside the work area there is a menu bar or a panel elsewhere, not a button per app)
        if let Some(id) = Self::taskbar_button(&obs, hint, work).filter(|_| self.os().windows()) {
            self.q_act(json!({"type": "click", "id": id}), Some(obs.clone())).await?;
            self.wait_front(hint, 6000).await;
            return Ok(());
        }
        // Start → type the name → Enter (what a person does when it is not on the taskbar)
        self.q_act(json!({"type": "launch", "app": search}), None).await
    }

    /// The name to type into Start for a browser process hint (from the Start-menu index).
    fn browser_app(&self, hint: &str) -> Option<(String, String)> {
        let idx = self.apps.lock().clone()?;
        let words: &[&str] = match hint {
            "opera" => &["opera gx", "opera"],
            "chrome" => &["google chrome", "chrome"],
            "msedge" => &["microsoft edge", "edge"],
            "firefox" => &["firefox", "mozilla firefox"],
            "brave" => &["brave"],
            "vivaldi" => &["vivaldi"],
            "browser" => &["yandex"],
            _ => &[],
        };
        let words = match (hint, self.os().windows()) {
            ("chrome", false) => &["google chrome", "chrome", "chromium"],
            _ => words,
        };
        let cands: Vec<String> = words.iter().map(|w| w.to_string()).collect();
        idx.find(&cands).filter(|(s, _)| *s >= 70).map(|(_, a)| (a.name.clone(), hint.to_string()))
    }

    /// The window in front (cheap: no UI Automation).
    pub(crate) async fn front_now(&self) -> Option<WindowInfo> {
        let b = self.backend.clone();
        let w = tokio::task::spawn_blocking(move || b.front()).await.ok().flatten();
        self.eye.front(w.as_ref());
        w
    }

    /// v1.9: wait until the title of the window in front is another one: the page has changed.
    pub(crate) async fn wait_title(&self, before: &str, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            if self.front_now().await.is_some_and(|w| !w.title.trim().is_empty() && page_of(&w.title) != page_of(before)) {
                return true;
            }
            if Instant::now() >= end || self.control.should_abort() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
    }

    /// v1.9: the page stands still (what a view for the agent needs).
    pub(crate) async fn calm(&self, still_ms: u64, max_ms: u64) {
        let t0 = Instant::now();
        let Some(mut prev) = self.capture_fp().await else { return };
        let mut since = Instant::now();
        while t0.elapsed() < Duration::from_millis(max_ms) && since.elapsed() < Duration::from_millis(still_ms) {
            tokio::time::sleep(Duration::from_millis(70)).await;
            let Some(now) = self.capture_fp().await else { return };
            if self.changed_in(&prev, &now, None) > 24 {
                since = Instant::now();
            }
            prev = now;
        }
    }

    /// v1.9: an app that has just come up has something in its window. (Spotify came back blank;
    /// what the agent typed into it went nowhere.)
    pub(crate) async fn wait_content(&self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        let work = self.quick_work();
        while Instant::now() < end && !self.control.should_abort() {
            let obs = self.quick_obs().await;
            let r = Self::front_rect(&obs, work);
            let own = obs.snap.elements.iter().filter(|e| e.role != "icon" && !e.name.trim().is_empty() && r.contains(e.center().0, e.center().1)).count();
            if own >= 8 || self.ocr_words(r).await.len() >= 6 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(140)).await;
        }
    }

    /// `more`: another step follows: go on as soon as the new page has its title.
    async fn quick_site(&self, url: &str, browser: Option<&str>, more: bool) -> Result<(), QErr> {
        *self.tube_name.lock() = None;
        let obs = self.quick_obs().await;
        let work = self.quick_work();
        let wanted = browser.filter(|b| *b != "*" && !b.is_empty());
        let wins = &obs.snap.windows;
        let target = match wanted {
            Some(h) => wins.iter().find(|w| stem(&w.process).contains(h)).cloned(),
            None => wins.iter().find(|w| w.foreground && is_browser(w)).or_else(|| wins.iter().find(|w| is_browser(w))).cloned(),
        };
        let fresh = match target {
            Some(w) => {
                if !w.foreground {
                    let hint = stem(&w.process);
                    if !self.to_front(&w, &hint).await? {
                        match Self::taskbar_button(&obs, &hint, work).filter(|_| hint.len() >= 4 && self.os().windows()) {
                            Some(id) => self.q_act(json!({"type": "click", "id": id}), Some(obs.clone())).await?,
                            None => self.q_act(json!({"type": "focus", "pid": w.pid}), None).await?,
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(110)).await;
                }
                false
            }
            None => {
                let order = ["opera", "chrome", "firefox", "brave", "vivaldi", "msedge"];
                let pick = match wanted {
                    Some(h) => self.browser_app(h),
                    None => order.iter().find_map(|h| self.browser_app(h)),
                };
                if !self.os().windows() && pick.is_none() {
                    if let Some(h) = wanted {
                        return Err(QErr::NotFound(format!("{h} (not installed)")));
                    }
                }
                if !self.os().windows() && wanted.is_none() {
                    // no browser is open: the user's own one, whichever that is
                    let before = self.front_now().await.map(|w| w.title).unwrap_or_default();
                    let to = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
                    self.q_act_as(json!({"type": "launch", "app": to}), None, more).await?;
                    if more {
                        self.wait_title(&before, 6000).await;
                    }
                    return Ok(());
                }
                let (search, hint) = pick.unwrap_or_else(|| ("Microsoft Edge".into(), "msedge".into()));
                self.quick_app(&search, &hint).await?;
                self.wait_front(&hint, 9000).await;
                tokio::time::sleep(Duration::from_millis(450)).await;
                true
            }
        };
        // a fresh window: its address bar; an open one: a new tab (the page there stays)
        self.q_act(json!({"type": "key", "keys": if fresh { "ctrl+l" } else { "ctrl+t" }}), None).await?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        let before = self.front_now().await.map(|w| w.title).unwrap_or_default();
        self.q_act_as(json!({"type": "type", "text": url, "enter": true}), None, more).await?;
        if more {
            self.wait_title(&before, 4000).await;
        }
        Ok(())
    }

    /// v1.9: a step on a YouTube page (`tube.rs`). `fresh`: the page has just been opened.
    async fn quick_tube(&self, what: &str, name: &str, n: u32, fresh: bool) -> Result<(), QErr> {
        let work = self.quick_work();
        let t0 = Instant::now();
        let mut limit = Duration::from_millis(match (fresh, what, name.is_empty()) {
            (true, ..) => 5000,
            (false, "latest", true) => 700,
            _ => 1600,
        });
        let (mut tabbed, mut entered): (Option<Instant>, bool) = (None, false);
        let plain = |s: &str| fold(s).chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        loop {
            if self.control.should_abort() {
                return Err(QErr::Stopped);
            }
            let front = self.front_now().await.unwrap_or_default();
            if front.title.contains("YouTube") && is_browser(&front) {
                let r = front.rect.intersect(&work);
                let words = self.ocr_words(if r.w > 200 && r.h > 200 { r } else { work }).await;
                let ls = tube::lines(&words);
                let below = |y: i32| tube::videos(&ls).into_iter().find(|v| v.at().1 > y);
                match what {
                    "channel" => {
                        if let Some(c) = tube::channel(&ls, name) {
                            return self.tube_open(c.at(), true).await;
                        }
                        // it is open already
                        if tube::tab(&words, &ls).is_some() && plain(&front.title).contains(&plain(name)) {
                            return Ok(());
                        }
                    }
                    "nth" => {
                        if let Some(v) = tube::videos(&ls).get((n as usize).saturating_sub(1)) {
                            return self.tube_open(v.at(), false).await;
                        }
                    }
                    _ => {
                        let tab = tube::tab(&words, &ls);
                        if let Some(v) = tube::sorted_row(&ls).and_then(below) {
                            return self.tube_open(v.at(), false).await;
                        } else if let Some((x, y)) = tab {
                            match tabbed {
                                None => {
                                    self.tube_click((x, y)).await?;
                                    tabbed = Some(Instant::now());
                                    limit = t0.elapsed() + Duration::from_millis(4500);
                                }
                                // a channel whose videos have no order to choose: they are sorted all the same
                                Some(at) if at.elapsed() > Duration::from_millis(2000) => {
                                    if let Some(v) = below(y) {
                                        return self.tube_open(v.at(), false).await;
                                    }
                                }
                                _ => {}
                            }
                        } else if let Some(v) = tube::newest_shelf(&ls, name).filter(|_| tabbed.is_none()) {
                            return self.tube_open(v.at(), false).await;
                        } else if !entered && t0.elapsed() > Duration::from_millis(1100) {
                            if let Some(c) = tube::channel(&ls, name) {
                                self.tube_open(c.at(), true).await?;
                                entered = true;
                                limit = t0.elapsed() + Duration::from_millis(5000);
                            }
                        }
                    }
                }
            }
            if t0.elapsed() > limit {
                return Err(QErr::NotFound(format!("{what} {name} on the YouTube page")));
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }

    async fn tube_click(&self, at: (i32, i32)) -> Result<(), QErr> {
        let (x, y) = self.default_space().to_model(at.0 as f64, at.1 as f64);
        self.q_act_as(json!({"type": "click", "x": x, "y": y}), None, true).await
    }

    /// Click a channel or a video and wait until its page is there.
    async fn tube_open(&self, at: (i32, i32), channel: bool) -> Result<(), QErr> {
        let before = self.front_now().await.map(|w| w.title).unwrap_or_default();
        for ms in [1900, 2600] {
            self.tube_click(at).await?;
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end {
                if self.wait_title(&before, 350).await {
                    if !channel {
                        // the player takes keys a moment later
                        tokio::time::sleep(Duration::from_millis(300)).await;
                    }
                    return Ok(());
                }
                if self.control.should_abort() {
                    return Err(QErr::Stopped);
                }
                // a channel whose name is written just like the search
                if channel {
                    let words = self.ocr_words(self.quick_work()).await;
                    if tube::tab(&words, &tube::lines(&words)).is_some() {
                        return Ok(());
                    }
                }
            }
        }
        Err(QErr::Failed("the page did not open".into()))
    }

    /// v1.9: F on a video page, and a look whether it did it: a player that is still loading
    /// swallows the key.
    async fn go_full(&self, last: bool) -> Result<(), QErr> {
        let before = self.front_now().await.map(|w| w.rect);
        let full = self.here();
        let before = before.unwrap_or(full);
        let act = json!({"type": "key", "keys": "f"});
        if before == full {
            // full already (or nobody can tell)
            return if self.backend.name() == "fake" { self.q_act_as(act, None, last).await } else { Ok(()) };
        }
        for _ in 0..3 {
            self.q_act_as(act.clone(), None, true).await?;
            let end = Instant::now() + Duration::from_millis(800);
            while Instant::now() < end {
                if self.front_now().await.is_some_and(|w| w.rect != before) {
                    return Ok(());
                }
                if self.control.should_abort() {
                    return Err(QErr::Stopped);
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        }
        Err(QErr::Failed("the video did not go full screen".into()))
    }

    /// v1.9: one step, while the user is still speaking.
    pub(crate) async fn lead_step(&self, q: &Quick, first: bool) -> Result<(), QErr> {
        let r = match q {
            Quick::App { search, hint, .. } => {
                let r = self.quick_app(search, hint).await;
                if r.is_ok() {
                    self.wait_front(hint, 6000).await;
                    self.wait_content(5000).await;
                }
                r
            }
            // the app of that name (Discord, WhatsApp) or its page, when that is open already
            Quick::Site { url, .. } if first && !url.contains('/') => self.prelude_open(q).await,
            Quick::Site { url, browser, .. } => self.quick_site(url, browser.as_deref(), true).await,
            Quick::Folder { path, .. } => self.quick_folder(path).await,
            Quick::Tube { what, name, n } => self.quick_tube(what, name, *n, true).await,
            Quick::Seek { app, what, name, text } if *what != "write" => self.quick_seek(app, what, name, text).await,
            _ => Err(QErr::Failed("not a step to do ahead".into())),
        };
        if r.is_ok() {
            self.note_name(q);
        }
        r
    }

    /// Whom YouTube is about now.
    fn note_name(&self, q: &Quick) {
        match q {
            Quick::Site { .. } => *self.tube_name.lock() = tube::searched(q),
            Quick::Tube { what: "channel", name, .. } => *self.tube_name.lock() = Some(name.clone()),
            _ => {}
        }
    }

    /// v1.4: bring up the app / site a task for the agent is about; nothing when it is in front.
    pub(crate) async fn quick_prelude(&self, q: &Quick, task: &str) -> Result<(), QErr> {
        self.begin(task).await;
        let r = self.prelude_open(q).await;
        self.end().await;
        r
    }

    async fn prelude_open(&self, q: &Quick) -> Result<(), QErr> {
        match q {
            Quick::App { search, hint, .. } => {
                let r = self.quick_app(search, hint).await;
                if r.is_ok() {
                    self.wait_front(hint, 6000).await;
                    self.wait_content(5000).await;
                }
                r
            }
            Quick::Site { label, url, browser } => {
                let name = fold(label);
                let wins = self.quick_windows().await.map(|w| w.1).unwrap_or_default();
                let wanted = browser.as_deref().filter(|b| *b != "*" && !b.is_empty());
                let there = wins.iter().find(|w| is_browser(w) && fold(&w.title).contains(&name) && wanted.is_none_or(|b| stem(&w.process).contains(b))).cloned();
                // its desktop app is open (Discord, WhatsApp): that, not the web version
                let app = wins.iter().find(|w| !is_browser(w) && wanted.is_none() && matches_hint(w, &name) && stem(&w.process).contains(&name)).cloned();
                let deep = url.contains('/') && app.is_none(); // a search, the inbox: that very page
                match app.or(there) {
                    Some(w) if w.foreground && !deep => Ok(()),
                    Some(w) if !deep => self.q_act(json!({"type": "focus", "window": w.title}), None).await,
                    _ => self.quick_site(url, browser.as_deref(), false).await,
                }
            }
            _ => Ok(()),
        }
    }

    async fn quick_folder(&self, path: &str) -> Result<(), QErr> {
        if let Some(name) = path.strip_prefix("dir:") {
            let to = os::folder_here(self.os(), name);
            return self.q_act(json!({"type": "launch", "app": to}), None).await;
        }
        self.q_act(json!({"type": "key", "keys": "win+e"}), None).await?;
        self.wait_front("explorer", 5000).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        self.q_act(json!({"type": "key", "keys": "ctrl+l"}), None).await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
        self.q_act(json!({"type": "type", "text": path, "enter": true}), None).await
    }

    /// The foreground window's rect (for OCR), clipped to the work area.
    pub(crate) fn front_rect(obs: &Observation, work: Rect) -> Rect {
        let r = obs.in_front().map(|w| w.rect).filter(|r| r.w > 50 && r.h > 50).unwrap_or(work);
        let x1 = r.x.max(work.x);
        let y1 = r.y.max(work.y);
        let x2 = (r.x + r.w).min(work.x + work.w);
        let y2 = (r.y + r.h).min(work.y + work.h);
        if x2 - x1 < 50 || y2 - y1 < 50 { work } else { Rect::new(x1, y1, x2 - x1, y2 - y1) }
    }

    /// Words on the screen (OCR) in `region`, minus phase's own bar.
    pub(crate) async fn ocr_words(&self, region: Rect) -> Vec<(String, (i32, i32, i32, i32), u32)> {
        let b = self.backend.clone();
        let lang = self.reading_lang();
        let t0 = Instant::now();
        // v1.6: the picture has not changed since it was read: neither have its words (a click by
        // text read the same screen up to four times, 120–190 ms each)
        let now = self.capture_fp().await;
        let known = self.ocr_seen.lock().as_ref().filter(|o| o.region == region && o.lang == lang && o.at.elapsed() < Duration::from_secs(30)).map(|o| (o.fp.clone(), o.words.clone()));
        if let (Some((fp, words)), Some(now)) = (known, now.as_ref()) {
            if self.changed_in(&fp, now, Some(region)) <= 2 {
                *self.last_ocr.lock() = Some((Instant::now(), words.clone()));
                return words;
            }
        }
        let lang2 = lang.clone();
        let r = self.screen.run(move || b.ocr(region, &lang2)).await;
        let bar = {
            let h = self.ui_hwnd.load(std::sync::atomic::Ordering::SeqCst);
            if h != 0 { self.backend.visible_rect(h) } else { None }
        };
        match r {
            Ok(Ok(words)) => {
                log::info!("ocr: {} words in {} ms", words.len(), t0.elapsed().as_millis());
                let v: Vec<(String, (i32, i32, i32, i32), u32)> = words
                    .into_iter()
                    .filter(|w| bar.is_none_or(|b| !b.contains(w.rect.x + w.rect.w / 2, w.rect.y + w.rect.h / 2)))
                    .map(|w| (w.text, (w.rect.x, w.rect.y, w.rect.x + w.rect.w, w.rect.y + w.rect.h), w.line))
                    .collect();
                *self.last_ocr.lock() = Some((Instant::now(), v.clone()));
                if let Some(fp) = now.filter(|_| !v.is_empty()) {
                    *self.ocr_seen.lock() = Some(OcrSeen { at: Instant::now(), region, lang, fp, words: v.clone() });
                }
                v
            }
            Ok(Err(e)) => {
                log::info!("ocr unavailable: {e:#}");
                vec![]
            }
            Err(_) => vec![],
        }
    }

    /// On-screen text matching `query` (OCR of the foreground window), as lines for the agent:
    /// "“Render” at x,y (w×h)" in screenshot pixels.
    pub(crate) async fn ocr_find(&self, query: &str, limit: usize) -> Vec<String> {
        let work = self.quick_work();
        let obs = self.last_obs.lock().clone();
        let region = match obs.as_ref() {
            Some(o) => Self::front_rect(o, work),
            None => work,
        };
        let words = self.ocr_words(region).await;
        let phrases = ocr_phrases(&words);
        let q = quick::norm_text(query);
        let qs = quick::stems_of(query);
        let sp = self.default_space();
        let mut hits: Vec<(usize, String)> = Vec::new();
        for (_, t, bb) in &phrases {
            let n = quick::norm_text(t);
            let ns = quick::stems_of(t);
            let ok = !q.is_empty() && (n.contains(&q) || (!qs.is_empty() && ns.windows(qs.len()).any(|w| w == qs.as_slice())));
            if !ok {
                continue;
            }
            let (cx, cy) = ((bb.0 + bb.2) / 2, (bb.1 + bb.3) / 2);
            let (ix, iy) = { let (x, y) = sp.view((cx, cy)); (x as i64, y as i64) };
            let line = format!("- “{t}” at x={ix}, y={iy} ({}×{} px)", bb.2 - bb.0, bb.3 - bb.1);
            if !hits.iter().any(|(_, l)| l.ends_with(&line[line.find(" at ").unwrap_or(0)..])) {
                hits.push((n.len(), line));
            }
        }
        hits.sort_by_key(|h| h.0);
        hits.into_iter().take(limit.max(1)).map(|h| h.1).collect()
    }

    /// Click the element named like `cands`: UI Automation first, the text on the screen (OCR)
    /// next; keeps looking for `wait_ms` (a page that is still loading).
    async fn quick_click(&self, cands: &[String], side: Option<&str>, strict: bool, wait_ms: u64) -> Result<(), QErr> {
        let work = self.quick_work();
        let w = (work.x, work.y, work.x + work.w, work.y + work.h);
        // wait_ms 0: one look (the screen is settled; a strict name is there or it is not)
        let end = Instant::now() + Duration::from_millis(if wait_ms == 0 { 0 } else { wait_ms.max(900) });
        let mut ocr_tried = false;
        loop {
            let obs = self.quick_obs().await;
            let els: Vec<(String, String, (i32, i32, i32, i32))> =
                obs.snap.elements.iter().map(|e| (e.role.clone(), e.name.clone(), e.bbox)).collect();
            // "X'e gir": only a clear match (exact name, its stem, a prefix) — else the agent
            let hit = pick_element_scored(&els, cands, w, side).filter(|(_, sc)| !strict || *sc >= 82);
            if let Some((i, _)) = hit {
                let el = obs.snap.elements[i].clone();
                let act = json!({"type": "click", "id": el.id});
                // the user named this element: no "are you sure?" for it (the run's safety
                // allowances are reset at the next run)
                if let Ok(a) = crate::actions::normalize_action(&act) {
                    self.safety.lock().remember_allow(&a, Some(&el));
                }
                return self.q_act(act, Some(obs.clone())).await;
            }
            if strict {
                // a word on a web page / in a game is not enough for "X'e gir": the agent sees
                // the screen and picks the right one (an icon, the inbox, not a chat bubble) …
                // v1.4: … unless the app shows no elements at all (Opera) and exactly one place
                // on the screen says it
                let own = obs.snap.elements.iter().filter(|e| e.role != "icon" && !e.name.is_empty() && work.contains(e.center().0, e.center().1)).count();
                if own < 8 {
                    let phrases = ocr_phrases(&self.ocr_words(Self::front_rect(&obs, work)).await);
                    if let Some(i) = quick::only_phrase(&phrases, cands, w, side) {
                        let (x1, y1, x2, y2) = phrases[i].2;
                        let (x, y) = self.default_space().to_model((x1 + x2) as f64 / 2.0, (y1 + y2) as f64 / 2.0);
                        log::info!("quick: the only {:?} on the screen, at {x},{y}", phrases[i].1);
                        return self.q_act(json!({"type": "click", "x": x, "y": y}), None).await;
                    }
                }
                if Instant::now() >= end || self.control.should_abort() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(350)).await;
                continue;
            }
            // not in the accessibility tree (web pages, games, Blender…): read the screen
            let region = Self::front_rect(&obs, work);
            let words = self.ocr_words(region).await;
            ocr_tried |= !words.is_empty();
            // v1.9: the page's own words come before the titles of a browser's other tabs
            let strip = crate::aim::strip_of(obs.snap.windows.iter().find(|x| x.foreground), region);
            let (tabs, page): (Vec<_>, Vec<_>) = ocr_phrases(&words).into_iter().partition(|p| (p.2 .1 + p.2 .3) / 2 < strip);
            let on_page = pick_element_scored(&page, cands, w, side).is_some();
            let phrases = if on_page { page } else { tabs };
            if let Some((i, _)) = pick_element_scored(&phrases, cands, w, side) {
                let (x1, y1, x2, y2) = phrases[i].2;
                let (cx, cy) = ((x1 + x2) / 2, (y1 + y2) / 2);
                let sp = self.default_space();
                let (ix, iy) = sp.view((cx, cy));
                log::info!("quick: clicking OCR text {:?} at {cx},{cy}", phrases[i].1);
                return self.q_act(json!({"type": "click", "x": ix, "y": iy}), None).await;
            }
            if Instant::now() >= end || self.control.should_abort() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(350)).await;
        }
        let _ = ocr_tried;
        Err(QErr::NotFound(cands.first().cloned().unwrap_or_default()))
    }

    /// Media keys: straight to the keyboard (no cursor, no run state).
    async fn quick_keys(&self, keys: &str, repeat: u32) -> Result<(), QErr> {
        // one press is 2 % on Windows and something else elsewhere: the same step for the ear
        if !self.os().windows() && matches!(keys, "volumeup" | "volumedown") {
            let b = self.backend.clone();
            if let Some(v) = tokio::task::spawn_blocking(move || b.volume()).await.ok().flatten() {
                let step = (repeat * 2) as i32;
                let to = (v as i32 + if keys == "volumeup" { step } else { -step }).clamp(0, 100) as u8;
                if self.set_volume(to).await {
                    if !self.undoing.load(std::sync::atomic::Ordering::SeqCst) {
                        self.undo_known("volume", crate::undo::Back::Volume(v));
                    }
                    return Ok(());
                }
            }
        }
        let b = self.backend.clone();
        let keys = keys.to_string();
        let keys2 = keys.clone();
        let r = self
            .uia
            .run(move || -> anyhow::Result<()> {
                for i in 0..repeat {
                    if i > 0 {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    b.key_combo(&keys)?;
                }
                Ok(())
            })
            .await;
        if matches!(r, Ok(Ok(()))) && !self.undoing.load(std::sync::atomic::Ordering::SeqCst) {
            let way = crate::undo::media(&keys2, repeat);
            self.undo_known(&keys2, way);
        }
        match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(QErr::Failed(format!("{e:#}"))),
            Err(e) => Err(QErr::Failed(format!("{e:#}"))),
        }
    }

    /// "Masaüstünü göster" where no shortcut does it: every window is minimised.
    async fn all_away(&self) -> Result<(), QErr> {
        let b = self.backend.clone();
        let r = self
            .uia
            .run(move || -> anyhow::Result<()> {
                let mut last = Ok(());
                for w in b.snapshot(0)?.windows.iter().filter(|w| !w.minimized && !os::is_shell(&w.process) && !os::is_desktop(&w.process, &w.title)) {
                    let sel = phase_types::WinSel { hwnd: w.hwnd, query: w.title.clone(), ..Default::default() };
                    last = b.window_op(&sel, phase_types::WinOp::Minimize).map(|_| ());
                }
                last
            })
            .await;
        self.undo_known("windows", crate::undo::Back::Unknown);
        match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) | Err(e) => Err(QErr::Failed(format!("{e:#}"))),
        }
    }

    /// The volume at once, where the system can; false: the keys have to do it.
    async fn set_volume(&self, percent: u8) -> bool {
        let b = self.backend.clone();
        matches!(tokio::task::spawn_blocking(move || b.set_volume(percent)).await, Ok(Ok(())))
    }

    /// v1.4: a shortcut, a scroll or a window operation on the app in front. `said`: the user named
    /// the keys themself.
    async fn quick_do(&self, what: &str, need: Need, last: bool, said: bool) -> Result<(), QErr> {
        let Some((_, wins)) = self.quick_windows().await else { return Err(QErr::Failed("cannot read the windows".into())) };
        let front = wins.iter().find(|w| w.foreground).cloned().unwrap_or_default();
        // File Explorer has tabs, back and forward too
        let browser = is_browser(&front) || (os::is_files(&front.process) && !front.title.is_empty());
        let fits = match need {
            Need::Any => true,
            Need::Browser => browser,
            Need::NotBrowser => !is_browser(&front),
        };
        if !fits {
            return Err(QErr::NotFound(format!("{what} (in front: {})", front.process)));
        }
        let (kind, arg) = what.split_once(':').unwrap_or((what, ""));
        if kind == "shotdir" || kind == "shotlast" {
            return if self.shots_show(kind == "shotdir").await { Ok(()) } else { Err(QErr::NotFound("a screenshot".into())) };
        }
        if kind == "shot" {
            let area = if arg == "window" { crate::shots::Area::Window } else { crate::shots::Area::Screen };
            return self.take_shot(area).await.map(|_| ()).map_err(QErr::Failed);
        }
        // players take F and J / L; elsewhere F11 and the arrow keys do it
        let title = fold(&front.title);
        let player = ["youtube", "netflix", "twitch", "vimeo", "disney", "prime video", "exxen", "blutv", "kick"].iter().any(|s| title.contains(s));
        let typing = || async {
            let b = self.backend.clone();
            self.uia.run(move || b.focused_element()).await.ok().flatten().is_some_and(|f| matches!(f.role.as_str(), "edit" | "combobox"))
        };
        if what == "key:win+d" && self.own_keys("win+d").is_err() {
            return self.all_away().await;
        }
        let act = match kind {
            "key" if matches!(arg, "win+left" | "win+right") && !self.os().snaps() => {
                // no shortcut for it on this desktop: the window goes to its half
                let w = self.quick_work();
                let (sp, x) = (self.default_space(), if arg == "win+left" { w.x } else { w.x + w.w / 2 });
                let ((x1, y1), (x2, y2)) = (sp.to_model(x as f64, w.y as f64), sp.to_model((x + w.w / 2) as f64, (w.y + w.h) as f64));
                json!({"type": "window", "op": "move", "window": front.title, "x": x1, "y": y1, "w": x2 - x1, "h": y2 - y1})
            }
            "key" => json!({"type": "key", "keys": arg}),
            "scroll" => {
                let (dir, n) = arg.split_once(':').unwrap_or((arg, "7"));
                let (x, y) = self.default_space().to_model((front.rect.x + front.rect.w / 2) as f64, (front.rect.y + front.rect.h / 2) as f64);
                json!({"type": "scroll", "direction": dir, "amount": n.parse::<u32>().unwrap_or(7), "x": x, "y": y})
            }
            "win" if arg == "monitor" => match self.next_monitor().await {
                Some(n) => json!({"type": "window", "op": "move", "monitor": n}),
                None => return Err(QErr::NotFound("a second monitor".into())),
            },
            "win" => json!({"type": "window", "op": arg}),
            "zoom" => json!({"type": "key", "keys": if arg == "-" { "ctrl+subtract" } else { "ctrl+add" }, "repeat": 2}),
            "full" if player && !typing().await => return self.go_full(last).await,
            "full" => json!({"type": "key", "keys": "f11"}),
            "seek" => {
                let yt = title.contains("youtube") && !typing().await;
                json!({"type": "key", "keys": match (arg, yt) { ("+", true) => "l", ("+", _) => "right", (_, true) => "j", _ => "left" }})
            }
            "lock" => {
                let b = self.backend.clone();
                return match self.uia.run(move || b.lock_screen()).await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e)) => Err(QErr::Failed(format!("{e:#}"))),
                    Err(e) => Err(QErr::Failed(format!("{e:#}"))),
                };
            }
            _ => return Err(QErr::Failed(format!("unknown step {what:?}"))),
        };
        // said in so many words: no "are you sure?" for it
        if let Ok(a) = crate::actions::normalize_action(&act) {
            self.safety.lock().remember_allow(&a, None);
        }
        if said {
            let mut ctx = BatchCtx::new(None);
            ctx.next_done = last;
            return match self.run_one(&act, &mut ctx).await {
                Err(_) => Err(QErr::Stopped),
                Ok(r) if r["status"] == "ok" => Ok(()),
                Ok(r) => Err(QErr::Failed(r["error"].as_str().or(r["reason"].as_str()).unwrap_or("action failed").to_string())),
            };
        }
        self.q_act_as(act, None, last).await
    }

    /// v1.6: "Spotify'ı kapat": the window of an app by its name — when there is exactly one.
    async fn quick_win(&self, op: &str, hint: &str, last: bool) -> Result<(), QErr> {
        let Some((_, wins)) = self.quick_windows().await else { return Err(QErr::Failed("cannot read the windows".into())) };
        // by its process; the title only for apps that run in another one's (a Store app)
        let own: Vec<&WindowInfo> = wins.iter().filter(|w| hits(&stem(&w.process), hint)).collect();
        let mine = if own.is_empty() { wins.iter().filter(|w| !is_browser(w) && matches_hint(w, hint)).collect() } else { own };
        let w = match mine.as_slice() {
            [w] => (*w).clone(),
            [] => return Err(QErr::NotFound(format!("{hint} (no open window)"))),
            many => return Err(QErr::Failed(format!("{} windows of {hint}", many.len()))),
        };
        let act = json!({"type": "window", "op": op, "window": w.title});
        if let Ok(a) = crate::actions::normalize_action(&act) {
            self.safety.lock().remember_allow(&a, None);
        }
        self.q_act_as(act, None, last).await
    }

    /// The volume keys move it by 2: all the way down, then up to `percent`.
    pub(crate) async fn quick_volume(&self, percent: u8) -> Result<(), QErr> {
        let (b, undoing) = (self.backend.clone(), self.undoing.load(std::sync::atomic::Ordering::SeqCst));
        let was = if undoing { None } else { tokio::task::spawn_blocking(move || b.volume()).await.ok().flatten() };
        if self.set_volume(percent).await {
            if !undoing {
                self.undo_known("volume", was.map(crate::undo::Back::Volume).unwrap_or(crate::undo::Back::Unknown));
            }
            return Ok(());
        }
        let b = self.backend.clone();
        let r = self
            .uia
            .run(move || -> anyhow::Result<()> {
                let up = (percent as u32).div_ceil(2);
                for i in 0..50 + up {
                    b.key_combo(if i < 50 { "volumedown" } else { "volumeup" })?;
                    std::thread::sleep(Duration::from_millis(3));
                }
                Ok(())
            })
            .await;
        if matches!(r, Ok(Ok(()))) && !undoing {
            self.undo_known("volume", was.map(crate::undo::Back::Volume).unwrap_or(crate::undo::Back::Unknown));
        }
        match r {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(QErr::Failed(format!("{e:#}"))),
            Err(e) => Err(QErr::Failed(format!("{e:#}"))),
        }
    }

    /// "Saat kaç", "bugün günlerden ne", "şarjım kaç": answered on the screen.
    async fn quick_fact(&self, what: &str) -> String {
        let tr = self.lang() == "tr";
        let t = self.backend.local_time();
        const DAYS: [(&str, &str); 7] = [("Pazar", "Sunday"), ("Pazartesi", "Monday"), ("Salı", "Tuesday"), ("Çarşamba", "Wednesday"), ("Perşembe", "Thursday"), ("Cuma", "Friday"), ("Cumartesi", "Saturday")];
        const MONTHS: [(&str, &str); 12] = [
            ("Ocak", "January"), ("Şubat", "February"), ("Mart", "March"), ("Nisan", "April"), ("Mayıs", "May"), ("Haziran", "June"), ("Temmuz", "July"), ("Ağustos", "August"), ("Eylül", "September"),
            ("Ekim", "October"), ("Kasım", "November"), ("Aralık", "December"),
        ];
        let pick = |p: (&'static str, &'static str)| if tr { p.0 } else { p.1 };
        let body = match (what, t) {
            ("battery", _) => match self.backend.battery() {
                Some((p, true)) => self.say(&format!("{p} percent, plugged in."), &format!("Şarj yüzde {p}, prizde.")),
                Some((p, false)) => self.say(&format!("{p} percent."), &format!("Şarj yüzde {p}.")),
                None => self.say("This computer has no battery.", "Bu bilgisayarda pil yok."),
            },
            ("time", Some(t)) => self.say(&format!("It is {:02}:{:02}.", t.3, t.4), &format!("Saat {:02}:{:02}.", t.3, t.4)),
            (_, Some(t)) => {
                let (d, m) = (pick(DAYS[(t.6 % 7) as usize]), pick(MONTHS[(t.1.clamp(1, 12) - 1) as usize]));
                if tr { format!("{} {m} {}, {d}", t.2, t.0) } else { format!("{d}, {m} {} {}", t.2, t.0) }
            }
            _ => self.say("I cannot read the clock.", "Saati okuyamıyorum."),
        };
        self.show_answer(&body, None).await;
        body
    }

    /// Do one instant command or a chain of them; Ok = the one-line summary for the UI.
    /// The first `led` steps were done while the user was speaking (v1.9).
    pub(crate) async fn quick_exec(&self, all: &[Quick], task: &str, led: usize) -> Result<String, QErr> {
        let steps = &all[led..];
        let lang = self.lang();
        if let [Quick::Undo] = steps {
            self.undoing.store(true, std::sync::atomic::Ordering::SeqCst);
            self.begin(task).await;
            let r = self.undo_last().await;
            self.end().await;
            self.undoing.store(false, std::sync::atomic::Ordering::SeqCst);
            return r;
        }
        // nothing here does the same: said, not tried
        if let [Quick::Do { what, .. }] = steps {
            let own_way = matches!(what.as_str(), "key:win+left" | "key:win+right" | "key:win+d");
            if let Some(k) = what.strip_prefix("key:").filter(|_| !own_way && !crate::instant::as_said(&steps[0])) {
                if let Err(t) = self.own_keys(k) {
                    return Ok(t);
                }
            }
        }
        self.undo.lock().open(task);
        if let [Quick::Keys { keys, repeat, .. }] = steps {
            return self.quick_keys(keys, *repeat).await.map(|_| quick::summary(&steps[0], &lang));
        }
        // nothing to do with the app in front (v1.4)
        if let [q] = steps {
            match q {
                Quick::Bar { place } => {
                    self.emit("dock", json!({"place": place}));
                    return Ok(quick::summary(q, &lang));
                }
                Quick::Volume { percent } => return self.quick_volume(*percent).await.map(|_| quick::summary(q, &lang)),
                Quick::Fact { what } => return Ok(self.quick_fact(what).await),
                Quick::Time { what } => {
                    return Ok(self.time_cmd(what).await);
                }
                Quick::Say { body } => {
                    self.show_answer(body, None).await;
                    return Ok(body.clone());
                }
                Quick::Timer { secs: 0, clock: None, .. } => {
                    self.timers_clear();
                    return Ok(quick::summary(q, &lang));
                }
                Quick::Timer { secs, clock, text } => {
                    let id = self.timer_set(*secs, *clock, text);
                    self.undo_known("reminder", crate::undo::Back::Timer(id));
                    return Ok(quick::summary(q, &lang));
                }
                Quick::Brain { what, text } => return self.brain_do(what, text, task).await,
                _ => {}
            }
        }
        self.begin(task).await;
        let mut r = Ok(());
        let mut navigated = led > 0;
        *self.chain.lock() = Some((all.to_vec(), vec![]));
        let mut steps = steps.to_vec();
        let mut i = 0;
        while i < steps.len() {
            let q = &steps[i].clone();
            // (a step inside an app looks for itself when it can go on)
            if i > 0 && !matches!(q, Quick::Seek { .. }) {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            r = match q {
                Quick::App { search, hint, .. } => self.quick_app(search, hint).await,
                Quick::Site { url, browser, .. } => self.quick_site(url, browser.as_deref(), i + 1 < steps.len()).await,
                Quick::Tube { what, name, n } => self.quick_tube(what, name, *n, navigated).await,
                Quick::Seek { app, what, name, text } => self.quick_seek(app, what, name, text).await,
                Quick::Folder { path, .. } => self.quick_folder(path).await,
                Quick::Hotkey { keys, .. } => self.q_act(json!({"type": "key", "keys": keys}), None).await,
                // after opening something the page may still be loading: keep looking a while
                Quick::Click { cands, side, strict, .. } => {
                    // a strict click right after opening a page: the page needs a moment; a
                    // long wait for a name that never comes would only delay the agent
                    let wait = match (navigated, *strict) {
                        (true, false) => 8000,
                        // (v1.9: the page is there by now; 1.8 looked for 2.5 s before it gave up)
                        (true, true) => 900,
                        (false, true) => 0,
                        // nothing was opened: it is on the screen or it is not (v1.3: three
                        // looks cost 1.3 s before the agent even started)
                        _ => 0,
                    };
                    self.quick_click(cands, *side, *strict, wait).await
                }
                Quick::Keys { keys, repeat, .. } => self.quick_keys(keys, *repeat).await,
                Quick::Do { what, need, .. } => self.quick_do(what, *need, i + 1 == steps.len(), crate::instant::as_said(q)).await,
                Quick::Win { op, hint, .. } => self.quick_win(op, hint, i + 1 == steps.len()).await,
                Quick::Volume { percent } => self.quick_volume(*percent).await,
                Quick::Bar { place } => {
                    self.emit("dock", json!({"place": place}));
                    Ok(())
                }
                Quick::Fact { .. } | Quick::Time { .. } | Quick::Say { .. } | Quick::Timer { .. } | Quick::Undo | Quick::Brain { .. } => Err(QErr::Failed("not a step of a chain".into())),
            };
            navigated = true;
            if r.is_err() {
                break;
            }
            self.note_name(q);
            i += 1;
            // v1.9: said while it was running: "… videosunu aç" + "ve tam ekran yap"
            if let Some((_, more)) = self.chain.lock().as_mut() {
                steps.append(more);
            }
        }
        let ran = self.chain.lock().take();
        *self.chain_done.lock() = ran.filter(|_| r.is_ok()).map(|(all, _)| (all, Instant::now()));
        self.end().await;
        let b = self.backend.clone();
        let _ = self.screen.run(move || b.give_back_cursor()).await;
        let sought = self.sought.lock().take();
        r.map(|_| match (steps.last(), sought) {
            (Some(Quick::Seek { what: "top" | "hit" | "play" | "liked" | "resume", .. }), Some(s)) => self.say(&format!("Playing: {s}"), &format!("Çalıyor: {s}")),
            (Some(q), _) => quick::summary(q, &lang),
            _ => String::new(),
        })
    }
}
