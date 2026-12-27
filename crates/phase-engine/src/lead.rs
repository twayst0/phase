//! Working while the user is still speaking (v1.9).
//!
//! "Tamamen cümlemin bitmesini bekliyor": in "YouTube'da Serap Özkan'ı ara, kanalına gir, en son
//! videosunu aç ve tam ekran yap" the first step is complete two seconds before the last word.
//! The bar sends the words every time they change; as soon as a step is complete — its verb has
//! been said and another one has begun — phase does it, then the next one.
//!
//! Only steps that open something are done ahead (an app, a site, a search, a folder, a channel, a
//! video): nothing that closes, sends, types or deletes. A clause counts when it was heard the
//! same way twice, because the recognizer changes its mind about the last words. When the
//! sentence is over its run takes over: it waits for the step in progress and leaves out what is
//! done ([`Engine::lead_end`]). If the words turned out differently, the run does them properly.

use crate::parts;
use crate::quick::{self, Quick};
use crate::quickrun::QErr;
use crate::Engine;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long what was done ahead waits for the end of its sentence.
const FRESH: Duration = Duration::from_secs(20);

pub(crate) struct Lead {
    /// what the sentence begins with
    pub steps: Vec<Quick>,
    /// how many of them are done
    pub done: usize,
    pub running: bool,
    /// a step came to nothing: the rest belongs to the run
    pub failed: bool,
    pub stopped: bool,
    /// the words it began with (the name of its work in the undo journal)
    pub words: String,
    pub begun: Instant,
    pub at: Instant,
}

impl Lead {
    fn fresh(&self) -> bool {
        self.running || self.at.elapsed() < FRESH
    }
}

/// May this be done before the sentence is over?
fn harmless(q: &Quick) -> bool {
    matches!(q, Quick::App { .. } | Quick::Site { .. } | Quick::Folder { .. } | Quick::Tube { .. }) || matches!(q, Quick::Seek { what, .. } if *what != "write")
}

/// The clauses that are complete: something else has begun behind them.
pub(crate) fn complete(text: &str, whole: &dyn Fn(&str) -> bool) -> Vec<String> {
    let c = quick::raw_clauses(text);
    // "… aç ve": there is more to come
    let on = text.trim_end().ends_with([',', ';']) || text.split_whitespace().last().is_some_and(|w| matches!(quick::fold(w).as_str(), "ve" | "sonra" | "ardindan" | "sonrasinda" | "oradan" | "and" | "then"));
    let n = c.len() + on as usize;
    let mut out = Vec::new();
    for (i, c) in c.into_iter().enumerate() {
        if i + 1 < n {
            out.extend(if whole(&c) { vec![c] } else { parts::split(&c) });
        } else {
            out.extend(parts::finished(&c));
        }
    }
    out
}

/// The clause that is still being said: the words behind the complete ones.
fn begun(text: &str, done: &[String]) -> Option<String> {
    let n: usize = done.iter().map(|c| c.split_whitespace().count()).sum();
    let words: Vec<String> = quick::raw_clauses(text).iter().flat_map(|c| c.split_whitespace().map(String::from).collect::<Vec<_>>()).collect();
    let rest = words.get(n..)?;
    (rest.len() >= 2).then(|| rest.join(" "))
}

impl Engine {
    /// Whom and what the words can lean on: YouTube in front, the name searched for last.
    pub(crate) fn around(&self) -> quick::Around {
        let front = self.backend.front().unwrap_or_default();
        let title = front.title;
        let there = title.contains("YouTube");
        let known = self.tube_name.lock().clone().filter(|n| {
            let t = |s: &str| quick::fold(s).chars().filter(|c| c.is_alphanumeric()).collect::<String>();
            there && !n.is_empty() && t(&title).contains(&t(n))
        });
        quick::Around { known, there, inside: crate::seek::In { app: crate::seek::app_of(&front.process) } }
    }

    /// The whole sentence as instant steps, or None.
    pub(crate) fn plan_all(&self, text: &str) -> Option<Vec<Quick>> {
        let idx = self.app_index();
        let b = self.backend.clone();
        quick::plan_steps_in(text, &idx, &|s| b.has_url_handler(s), &self.around_for(text))
    }

    /// … as it was when the sentence began: a step done ahead has changed what is in front.
    fn around_for(&self, _text: &str) -> quick::Around {
        let l = self.lead.lock();
        match l.as_ref().filter(|l| l.fresh()) {
            Some(_) => self.lead_around.lock().clone(),
            None => {
                drop(l);
                self.around()
            }
        }
    }

    /// The steps `text` begins with that may be done now.
    fn lead_steps(&self, text: &str) -> Vec<Quick> {
        if crate::brain::begins(text) {
            return vec![];
        }
        let idx = self.app_index();
        let b = self.backend.clone();
        let has = |s: &str| b.has_url_handler(s);
        let around = self.around_for(text);
        let mut steps: Vec<Quick> = Vec::new();
        let done = complete(text, &|c| quick::is_step(c, &idx, &has));
        let mut all = true;
        for (i, c) in done.iter().enumerate() {
            if crate::instant::own_command(c, &self.prefs.lock().commands).is_some() {
                all = false;
                break;
            }
            match quick::clause_steps(c, &steps, &idx, &has, &around) {
                Some(v) if v.iter().all(harmless) => steps.extend(v),
                _ => {
                    // "Spotify'da lumi'nin en çok dinlenen şarkısını bul …": where it takes place
                    if i == 0 {
                        steps.extend(quick::prelude(c, &idx, &has).filter(harmless));
                    }
                    all = false;
                    break;
                }
            }
        }
        // v2.0: what the clause that is being said has settled already ("Tarkan'ın en …")
        if let Some(c) = begun(text, &done).filter(|_| all) {
            steps.extend(quick::clause_ahead(&c, &steps, &idx, &has, &around).into_iter().filter(harmless));
        }
        steps
    }

    /// The words so far, every time they change (UI message `words`).
    pub(crate) fn words(&self, text: &str) {
        if !self.prefs.lock().quick || self.running() || self.head_start.lock().is_some() {
            return;
        }
        let steps = self.lead_steps(text);
        let mut seen = self.lead_seen.lock();
        if steps.is_empty() {
            *seen = None;
            return;
        }
        let key = format!("{steps:?}");
        if seen.as_ref() != Some(&key) {
            *seen = Some(key);
            return;
        }
        drop(seen);
        self.lead_go(steps, text);
    }

    /// Do these ahead. False when something else is under way already.
    pub(crate) fn lead_go(&self, steps: Vec<Quick>, text: &str) -> bool {
        {
            let mut l = self.lead.lock();
            match l.as_mut().filter(|l| l.fresh()) {
                Some(x) => {
                    let goes_on = steps.len() > x.steps.len() && steps[..x.steps.len()] == x.steps[..];
                    if x.failed || !goes_on {
                        return steps == x.steps;
                    }
                    x.steps = steps;
                    x.at = Instant::now();
                    if std::mem::replace(&mut x.running, true) {
                        return true;
                    }
                }
                None => {
                    let now = Instant::now();
                    *self.lead_around.lock() = self.around();
                    *l = Some(Lead { steps, done: 0, running: true, failed: false, stopped: false, words: text.to_string(), begun: now, at: now });
                }
            }
        }
        let e = self.arc();
        self.spawn(async move { e.lead_work().await });
        true
    }

    async fn lead_work(&self) {
        self.recent.lock().lead(true);
        loop {
            let (q, first, words) = {
                let mut l = self.lead.lock();
                let Some(x) = l.as_mut() else { break };
                match x.steps.get(x.done).cloned().filter(|_| !x.failed) {
                    Some(q) => (q, x.done == 0, x.words.clone()),
                    None => {
                        x.running = false;
                        x.at = Instant::now();
                        break;
                    }
                }
            };
            let t0 = Instant::now();
            self.leading_step.store(true, Ordering::SeqCst);
            self.begin(&words).await;
            let r = self.lead_step(&q, first).await;
            self.end().await;
            self.leading_step.store(false, Ordering::SeqCst);
            log::info!("lead: {q:?} → {} in {} ms, while the user is speaking", if r.is_ok() { "done" } else { "not done" }, t0.elapsed().as_millis());
            let mut l = self.lead.lock();
            let Some(x) = l.as_mut() else { break };
            match r {
                Ok(()) => x.done += 1,
                Err(e) => {
                    x.failed = true;
                    x.stopped = matches!(e, QErr::Stopped);
                }
            }
        }
        self.recent.lock().lead(false);
        // v2.0: the agent may get this sentence: the screen is read as it is now, not when the
        // words are over (0.7 s)
        self.calm(110, 900).await;
        *self.prep.lock() = None;
        self.prepare();
        // nothing came of the sentence: the agent's cursor does not stay on the screen
        tokio::time::sleep(Duration::from_secs(4)).await;
        if !self.running() && !self.lead.lock().as_ref().is_some_and(|l| l.running) {
            self.cursor_away_later();
        }
    }

    /// The step in progress is finished (or there is none).
    async fn lead_wait(&self) {
        let t0 = Instant::now();
        while self.lead.lock().as_ref().is_some_and(|l| l.running) && t0.elapsed() < Duration::from_secs(15) {
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        let ms = t0.elapsed().as_millis();
        if ms > 30 {
            log::info!("lead: the run waited {ms} ms for the step in progress");
        }
    }

    /// Something was (or is being) done ahead for the sentence that is being spoken.
    pub(crate) fn led(&self) -> bool {
        self.lead.lock().as_ref().is_some_and(|l| l.fresh() && (l.running || l.done > 0))
    }

    /// What was done ahead so far, for the agent; it stays with the sentence.
    pub(crate) async fn lead_peek(&self) -> Vec<String> {
        self.lead_wait().await;
        if self.led() { self.recent.lock().led.clone() } else { vec![] }
    }

    /// The run of the sentence begins: what was done ahead for it. (how many of `steps`, the
    /// actions, stopped by the user)
    pub(crate) async fn lead_end(&self, task: &str, steps: &[Quick]) -> (usize, Vec<String>, bool) {
        self.lead_wait().await;
        *self.lead_seen.lock() = None;
        *self.lead_miss.lock() = None;
        let l = self.lead.lock().take().filter(|l| l.fresh());
        let did = std::mem::take(&mut self.recent.lock().led);
        let Some(l) = l else { return (0, vec![], false) };
        if l.done == 0 {
            return (0, vec![], l.stopped);
        }
        // v2.0: looked for and not there: the run does not look for it again
        if l.failed && !l.stopped {
            *self.lead_miss.lock() = l.steps.get(l.done).filter(|q| matches!(q, Quick::Seek { .. })).cloned();
        }
        let n = l.steps[..l.done].iter().zip(steps).take_while(|(a, b)| a == b).count();
        self.undo.lock().goes_on(&l.words, task);
        log::info!("lead: {} step(s) were done before the sentence was over, {} ms since the first", l.done, l.begun.elapsed().as_millis());
        (n, did, l.stopped)
    }

    /// It was no instruction after all: nothing more is done for it.
    pub(crate) fn lead_off(&self) {
        *self.lead_seen.lock() = None;
        if let Some(l) = self.lead.lock().as_mut() {
            l.failed = true;
            if !l.running {
                l.at = Instant::now().checked_sub(FRESH * 2).unwrap_or(l.at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_complete_when_the_next_one_begins() {
        let c = |t: &str| complete(t, &|_| false).join(" | ");
        let s = "YouTube'da Serap Özkan'ı ara kanalına gir en son videosunu aç ve tam ekran yap";
        let w: Vec<&str> = s.split(' ').collect();
        let upto = |n: usize| c(&w[..n].join(" "));
        assert_eq!(upto(3), "");
        assert_eq!(upto(4), ""); // "… ara": may be "ara mısın", "ara bakalım"
        assert_eq!(upto(5), "YouTube'da Serap Özkan'ı ara");
        assert_eq!(upto(6), "YouTube'da Serap Özkan'ı ara");
        assert_eq!(upto(7), "YouTube'da Serap Özkan'ı ara | kanalına gir".replace(" | kanalına gir", "")); // "en" says nothing yet
        assert_eq!(upto(9), "YouTube'da Serap Özkan'ı ara | kanalına gir");
        assert_eq!(upto(11), "YouTube'da Serap Özkan'ı ara | kanalına gir | en son videosunu aç");
        // spoken about, not asked for
        assert_eq!(c("YouTube'u aç dedim sana"), "");
        assert_eq!(c("YouTube'u aç diye bağırdı"), "");
        assert_eq!(c("Discord'u aç yok yok boş ver"), "");
        assert_eq!(c("Discord'u açar mısın Volkan'a"), "Discord'u açar mısın");
        assert_eq!(c("Discord'u aç, Volkan'a"), "Discord'u aç");
        assert_eq!(c("Spotify'da lumi'nin en çok dinlenen şarkısını bulup sesi"), "Spotify'da lumi'nin en çok dinlenen şarkısını bulup");
        assert_eq!(c("ama sonuçta yani uzak yani bence"), "");
    }

    use crate::fake::{FakeDesktop, Tube};
    use serde_json::json;
    use std::sync::Arc;

    fn on_youtube(load_ms: u64) -> (Arc<Engine>, Arc<FakeDesktop>) {
        let d = std::env::temp_dir().join(format!("phase-lead-{}-{}", std::process::id(), crate::util::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        let b = crate::fake::desktop();
        {
            let mut s = b.st.lock();
            s.tube = Some(Tube::new(load_ms));
            s.windows = vec![("Hızlı Erişim - Opera".into(), "opera.exe".into())];
            (s.window, s.process) = s.windows[0].clone();
        }
        let e = Engine::new(crate::EngineOptions {
            backend: b.clone(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: "/opt/phase/phase.exe".into(),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap();
        (e, b)
    }

    /// Say it word by word, then the final sentence. How long after the last word the run ended.
    async fn say(e: &Arc<Engine>, words: &str, last: &str) -> (Value, u128) {
        let mut rx = e.subscribe();
        let w: Vec<&str> = words.split(' ').collect();
        for n in 1..=w.len() {
            e.handle_ui(json!({"type": "words", "task": w[..n].join(" ")})).await;
            tokio::time::sleep(Duration::from_millis(230)).await;
        }
        let t0 = Instant::now();
        // the recognizer's last word comes later
        tokio::time::sleep(Duration::from_millis(600)).await;
        e.handle_ui(json!({"type": "run", "task": last})).await;
        loop {
            let v = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.expect("run_end").unwrap();
            if v["type"] == "run_end" {
                return (v, t0.elapsed().as_millis());
            }
        }
    }
    use serde_json::Value;

    /// The sentence the user timed (25 s with 1.8, 15 s with the other program).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_whole_sentence() {
        let (e, b) = on_youtube(700);
        let s = "YouTube'da Serap Özkan'ı ara kanalına gir en son videosunu aç ve tam ekran yap";
        let (r, ms) = say(&e, s, s).await;
        let t = b.st.lock().tube.clone().unwrap();
        println!("{r}\n{:?}\n{}", e.plan_all(s), b.log.lock().join(" | "));
        assert_eq!(r["status"], "done", "{r} {:?}", t.went);
        assert_eq!(t.went, ["youtube.com/results?search_query=serap+%C3%B6zkan", "channel", "videos", "video:Kahveyi Demli Sevenler", "full true"]);
        println!("{ms} ms after the last word");
        assert!(ms < 6500, "{ms} ms");
        // "geri al" is about the whole sentence, the step that was done early too
        assert!(e.undo.lock().goes_back_to(s) >= 5);
    }

    /// Without the channel: straight to its newest video; with a shelf among the results and without.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_newest_video_of_somebody() {
        for no_shelf in [false, true] {
            let (e, b) = on_youtube(400);
            b.st.lock().tube.as_mut().unwrap().no_shelf = no_shelf;
            let s = "YouTube'da Serap Özkan'ın en son videosunu aç";
            let (r, _) = say(&e, s, s).await;
            let t = b.st.lock().tube.clone().unwrap();
            assert_eq!(r["status"], "done", "{r} {:?}", t.went);
            assert_eq!(t.went.last().unwrap(), "video:Kahveyi Demli Sevenler", "{:?}", t.went);
            assert_eq!(t.went.len(), if no_shelf { 4 } else { 2 }, "{:?}", t.went);
        }
    }

    /// The agent's own steps on slow pages: "Videolar" behind a click was found in
    /// another tab's title before the channel's page was there, and Enter behind an address came
    /// back with the old page.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_agent_waits_for_the_page() {
        let (e, b) = on_youtube(900);
        e.cli_running.store(true, Ordering::SeqCst);
        e.external_run.store(true, Ordering::SeqCst);
        e.begin("test").await;
        let act = async |a: Value| {
            let r = e.call_tool("act", &json!({"actions": a})).await.unwrap().0;
            r.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
        };
        let r = act(json!([{"type": "key", "keys": "ctrl+l"}, {"type": "type", "text": "youtube.com/results?search_query=serap+%C3%B6zkan", "enter": true}])).await;
        assert!(r.contains("(5) serap özkan - YouTube"), "the new page: {r}");
        let r = act(json!([{"type": "click", "text": "Serap Özkan"}, {"type": "click", "text": "Videolar"}])).await;
        let t = b.st.lock().tube.clone().unwrap();
        assert_eq!(t.went[1..], ["channel", "videos"], "{r}");
        assert!(r.contains("En eski"), "the page behind the last click: {r}");
        // a tab is meant when its whole title is given
        let r = act(json!([{"type": "click", "text": "YouTube videolarını ücretsiz indir"}])).await;
        assert_eq!(b.st.lock().tube.clone().unwrap().went.last().unwrap(), "tab2", "{r}");
    }

    /// A pause before the last step: the chain is running already, and goes on with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_rest_of_the_sentence_comes_later() {
        let (e, b) = on_youtube(400);
        let mut rx = e.subscribe();
        let s = "YouTube'da Serap Özkan'ı ara kanalına gir en son videosunu aç";
        e.handle_ui(json!({"type": "run", "task": s})).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        e.handle_ui(json!({"type": "run", "task": format!("{s} ve tam ekran yap"), "join": true})).await;
        loop {
            let v = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await.expect("run_end").unwrap();
            if v["type"] == "run_end" {
                assert_eq!(v["status"], "done");
                break;
            }
        }
        let t = b.st.lock().tube.clone().unwrap();
        assert_eq!(t.went.iter().filter(|w| w.contains("search_query")).count(), 1, "{:?}", t.went);
        assert_eq!(t.went.last().unwrap(), "full true", "{:?}", t.went);
    }

    /// The recognizer corrects itself, or the words turn out to be none for phase.
    #[tokio::test(flavor = "multi_thread")]
    async fn words_that_change() {
        let (e, b) = on_youtube(300);
        let (r, _) = say(&e, "YouTube'da Serap Can'ı ara kanalına gir", "YouTube'da Serap Özkan'ı ara kanalına gir").await;
        let t = b.st.lock().tube.clone().unwrap();
        assert_eq!(r["status"], "done", "{r} {:?}", t.went);
        assert_eq!(t.page, "channel");
        assert!(t.went.iter().any(|w| w.contains("%C3%B6zkan")), "searched again with the right name: {:?}", t.went);
        // nothing is done for words that ask for nothing
        let (e, b) = on_youtube(300);
        for w in ["dün", "dün YouTube'da", "dün YouTube'da Serap", "dün YouTube'da Serap Özkan'ı izledim", "dün YouTube'da Serap Özkan'ı izledim çok", "dün YouTube'da Serap Özkan'ı izledim çok güzeldi"] {
            e.handle_ui(json!({"type": "words", "task": w})).await;
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(b.st.lock().tube.as_ref().unwrap().went.is_empty() && !e.led());
        // … and no further step once it was no instruction
        for w in ["YouTube'da Serap Özkan'ı ara kanalına", "YouTube'da Serap Özkan'ı ara kanalına gir"] {
            e.handle_ui(json!({"type": "words", "task": w})).await;
        }
        e.handle_ui(json!({"type": "early_off"})).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(b.st.lock().tube.as_ref().unwrap().went.len() <= 1);
    }
}
