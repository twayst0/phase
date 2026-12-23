//! Tasks that are not over after one go (phase 1).
//!
//! "2048 oyna", "ben dur diyene kadar kaydır", "kazanana kadar devam et": the agent played twenty
//! moves and reported "done". Nothing told it otherwise. phase now knows from the words whether a
//! task has an end of its own ([`of`]), tells the agent, and does not take a `done` that comes too
//! early ([`Engine::too_early`]). A turn that ends without `done`, a session that dies or runs
//! full: the work goes on in the next one (`connectors::carry_on`).

use crate::quick::fold;
use crate::Engine;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Goal {
    /// over when it is done
    #[default]
    Once,
    /// a game: until it is over on the screen
    Play,
    /// until something is reached ("kazanana kadar", "until the download is finished")
    Until,
    /// until the user says stop
    Endless,
    /// every one of them ("hepsini sil")
    All,
}

fn words(t: &str) -> Vec<String> {
    fold(t).split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'').replace('\'', "")).filter(|w| !w.is_empty()).collect()
}

/// What kind of end the instruction has.
pub(crate) fn of(task: &str) -> Goal {
    let w = words(task);
    let line = format!(" {} ", w.join(" "));
    let has = |l: &[&str]| l.iter().any(|p| line.contains(&format!(" {p} ")));
    let any = |l: &[&str]| w.iter().any(|x| l.contains(&x.as_str()));
    if has(&[
        "dur diyene kadar", "dur deyene kadar", "dur demeden", "durdurana kadar", "soyleyene kadar", "durmadan", "hic durma", "sakin durma", "araliksiz", "sonsuza kadar", "until i say stop", "until i tell you to stop", "until i say so", "dont stop",
        "do not stop", "without stopping", "nonstop", "non stop", "keep going", "forever", "sin parar", "ohne pause", "sans arret", "senza fermarti", "sem parar",
    ]) {
        return Goal::Endless;
    }
    // "sürekli yenile": it stands right before what is to be done, not "sürekli kapanan program"
    if let Some(i) = w.iter().position(|x| matches!(x.as_str(), "surekli" | "devamli" | "continuously" | "constantly")) {
        let next = w.get(i + 1).map(|x| x.as_str()).unwrap_or("");
        if i + 4 >= w.len() && !next.ends_with("an") && !next.ends_with("en") {
            return Goal::Endless;
        }
    }
    // "bitene kadar", "kazanana kadar", "until …" ("saat 5'e kadar", "akşama kadar" too)
    if w.windows(2).any(|p| p[1] == "kadar" && !matches!(p[0].as_str(), "ne" | "bu" | "su" | "o" | "simdiye" | "sonuna" | "nereye")) || has(&["sonuna kadar", "until", "till", "hasta que", "bis", "jusqua ce", "finche", "ate que"]) {
        return Goal::Until;
    }
    // to play something, not to play a video ("oynat")
    let media = ["video", "videoyu", "sarki", "sarkiyi", "muzik", "muzigi", "film", "filmi", "song", "music", "movie", "track", "playlist", "liste", "album", "bolum", "bolumu", "youtube", "youtubeda", "spotify", "spotifyda"];
    let plays = w.iter().any(|x| {
        x.strip_prefix("oyna").is_some_and(|r| r.is_empty() || ["maya", "r", "rsin", "sana", "sin", "yabilir", "yip", "yarak", "maya", "mani", "yin", "yalim", "yi"].iter().any(|e| r == *e))
    }) || (any(&["play", "playing"]) && !any(&media))
        || any(&["spiele", "spiel", "juega", "jugar", "joue", "gioca", "jogue"]);
    if plays && !any(&["ac", "oynat"]) {
        return Goal::Play;
    }
    if any(&["hepsini", "tumunu", "hepsine", "tumune", "hepsinin", "tamamini", "butun", "tum", "all", "every", "each"]) {
        return Goal::All;
    }
    Goal::Once
}

/// "Devam et", "keep on": the task before goes on.
pub(crate) fn goes_on(task: &str) -> bool {
    let w = words(task);
    let line = format!(" {} ", w.join(" "));
    w.len() <= 12 && [" devam ", " devam et ", " devam etsene ", " surdur ", " durma ", " dur demedim ", " continue ", " go on ", " keep playing ", " carry on "].iter().any(|p| line.contains(p))
}

impl Goal {
    pub fn open(&self) -> bool {
        matches!(self, Goal::Play | Goal::Until | Goal::Endless)
    }

    /// For the agent's task ("" when it is over as soon as it is done).
    pub fn brief(&self) -> &'static str {
        match self {
            Goal::Once => "",
            Goal::All => "[The user wants ALL of them: what is on the screen may be only the beginning of the list. Scroll and look for more before `done`.]",
            Goal::Play => {
                "[A game to be played, not one go at it: it lasts until the game itself is over on the screen (won, lost, no move left) or the user says stop. A batch of moves is never the end. Work in rounds: read the position in the view, think about it briefly, make several good moves in one `act`, read the new position. Where the moves need no thought use `repeat`. When a level or a round ends, go on to the next one. `done` is only accepted with `over` = the words on the screen that show it is over.]"
            }
            Goal::Until => {
                "[This goes on until what the user named has happened. One go is not the end: act, look, go on. For waiting or the same steps again and again use `repeat` with `until`. `done` is only accepted with `over` = the words on the screen that show it has happened.]"
            }
            Goal::Endless => {
                "[The user wants this to go on until THEY say stop. Never send `done`. Use `repeat` with \"keep\":true so that it goes on while you think, look now and then whether it still does what it should, and adjust.]"
            }
        }
    }

    fn why(&self) -> &'static str {
        match self {
            Goal::Play => "the game is not over",
            Goal::Endless => "the user has not said stop",
            _ => "it goes on until what the user named has happened",
        }
    }
}

/// `{"type":"done","over":"Game over"}`
pub(crate) fn over_of(a: &Value) -> Option<String> {
    ["over", "because", "end"].iter().find_map(|k| a.get(*k)).and_then(|v| v.as_str()).map(|t| t.trim().to_string()).filter(|t| t.chars().count() >= 2)
}

impl Engine {
    /// The running task's kind; "devam et" keeps the one before.
    pub(crate) fn goal_set(&self, task: &str) -> Goal {
        let mut g = of(task);
        let mut last = self.last_goal.lock();
        if !g.open() && goes_on(task) {
            if let Some((old, at)) = last.as_ref() {
                if old.open() && at.elapsed() < std::time::Duration::from_secs(15 * 60) {
                    g = old.clone();
                }
            }
        }
        *last = Some((g.clone(), std::time::Instant::now()));
        if g != Goal::Once {
            log::info!("goal: {g:?} for {:?}", task.chars().take(80).collect::<String>());
        }
        g
    }

    /// The model's turn ended without `done`. Some = the task is not over, that is what it is told.
    /// `nudged`: how often it was told already, `stalled`: how often in a row without any effect.
    pub(crate) fn go_on(&self, nudged: usize, stalled: usize) -> Option<String> {
        let (goal, steps, parts) = {
            let j = self.job.lock();
            (j.goal.clone(), j.steps, j.parts.len())
        };
        // it acted (or was to go on) and just fell silent; words alone are an answer
        let over = if goal.open() { stalled >= 3 } else { steps == 0 || nudged > (parts > 1) as usize };
        if over {
            return None;
        }
        Some(if goal.open() {
            format!("You stopped, but the task is not over: {}. Look (`observe`) and go on right now with `act`.", goal.why())
        } else {
            "Your turn ended without `done`. Is every part of the task carried out? If not, go on right now with `act`. If it is: `act` [{\"type\":\"done\",\"text\":\"…\"}].".into()
        })
    }

    /// The agent says it is finished. Some = what it is told instead.
    pub(crate) async fn too_early(&self, over: Option<String>) -> Option<String> {
        let (goal, steps, held, at) = {
            let j = self.job.lock();
            (j.goal.clone(), j.steps, j.refused, j.refused_at)
        };
        if goal == Goal::Once {
            return None;
        }
        if goal == Goal::All {
            // once: is there really nothing left?
            let mut j = self.job.lock();
            if held > 0 || j.steps > 6 || over.is_some() {
                return None;
            }
            j.refused = 1;
            return Some("\nIs that ALL of them? Look at the view below; scroll on if the list goes on. If nothing is left, send done again.".into());
        }
        // it has nothing to add, three times: it is not to talk in circles
        let idle = if at == steps { held } else { 0 };
        if idle >= 3 {
            log::info!("goal: done accepted, the agent does nothing more");
            return None;
        }
        let seen = match &over {
            Some(o) => self.on_screen(o).await,
            None => false,
        };
        if seen && goal != Goal::Endless {
            return None;
        }
        // shown by a picture, not by words: the second time it is believed
        if over.is_some() && goal != Goal::Endless && idle >= 1 {
            return None;
        }
        {
            let mut j = self.job.lock();
            j.refused = idle + 1;
            j.refused_at = steps;
        }
        log::info!("act: done held back — {}", goal.why());
        Some(match (&goal, over) {
            (Goal::Endless, _) => "\nNOT finished: the user wants this to go on until they say stop, and they have not. Go on with the next `act` (`repeat` with \"keep\":true keeps it going while you think).".into(),
            (_, Some(o)) => format!("\nNOT finished yet: “{o}” is not on the screen. Look at the view below: if it really is over, send the same done again; if not, go on."),
            _ => format!("\nNOT finished: {}. Look at the view below and go on right away. (`done` needs `over` = the words on the screen that show the end.)", goal.why()),
        })
    }

    /// Are these words on the screen: an element, a window's title, the text of the front window?
    pub(crate) async fn on_screen(&self, text: &str) -> bool {
        self.any_on_screen(&[text]).await.is_some()
    }

    /// The first of these texts that stands on the screen.
    pub(crate) async fn any_on_screen<'a>(&self, texts: &[&'a str]) -> Option<&'a str> {
        let q: Vec<String> = texts.iter().map(|t| fold(t)).collect();
        let has = |s: &str| {
            let s = fold(s);
            q.iter().position(|q| s.contains(q.as_str()))
        };
        self.follow_front().await;
        let b = self.eye.clone();
        let Ok(Ok(snap)) = self.uia.run(move || b.snapshot(400)).await else { return None };
        if let Some(i) = snap.elements.iter().find_map(|e| has(&e.name).or_else(|| has(&e.value))).or_else(|| snap.windows.iter().find_map(|w| has(&w.title))) {
            return Some(texts[i]);
        }
        // a page UI Automation cannot see into (Opera, games): its words
        let w = snap.windows.iter().find(|w| w.foreground)?;
        let own = snap.elements.iter().filter(|e| w.rect.contains(e.rect.x + e.rect.w / 2, e.rect.y + e.rect.h / 2)).count();
        let r = w.rect.intersect(&self.quick_work());
        if own >= 12 || r.w <= 50 || r.h <= 50 {
            return None;
        }
        crate::quick::ocr_phrases(&self.ocr_words(r).await).iter().find_map(|p| has(&p.1)).map(|i| texts[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_has_an_end_of_its_own() {
        for (t, g) in [
            ("Şimdi senin hızını test ediyoruz şu anda 2048 oyununu aşırı hızlı bir şekilde oyna", Goal::Play),
            ("Ben sana dur demedim oynamaya devam et", Goal::Play),
            ("satranç oynar mısın", Goal::Play),
            ("play the game for me", Goal::Play),
            ("play chess", Goal::Play),
            ("ben dur diyene kadar aşağı kaydır", Goal::Endless),
            ("hiç durmadan sayfayı yenile", Goal::Endless),
            ("sayfayı sürekli yenile", Goal::Endless),
            ("keep going until I say stop", Goal::Endless),
            ("kazanana kadar devam et", Goal::Until),
            ("indirme bitene kadar bekle sonra dosyayı aç", Goal::Until),
            ("wait until the download is finished", Goal::Until),
            ("spam klasöründeki maillerin hepsini sil", Goal::All),
            ("delete all of them", Goal::All),
            ("Discord'u aç", Goal::Once),
            ("videoyu oynat", Goal::Once),
            ("play the song Şımarık", Goal::Once),
            ("operadan 2048 oyununu aç", Goal::Once),
            ("sürekli kapanan programı aç", Goal::Once),
            ("ne kadar yer kaldı", Goal::Once),
            ("Koray'a selam yaz", Goal::Once),
            ("bu oyunun oynanışını anlat", Goal::Once),
        ] {
            assert_eq!(of(t), g, "{t}");
        }
        assert!(goes_on("devam et") && goes_on("Ben sana dur demedim devam et") && !goes_on("Discord'u aç"));
    }

    use serde_json::json;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn running(task: &str) -> (Arc<Engine>, Arc<crate::fake::FakeDesktop>) {
        let d = std::env::temp_dir().join(format!("phase-goal-{}-{}", std::process::id(), crate::util::short_id()));
        std::fs::create_dir_all(&d).unwrap();
        let fake = crate::fake::desktop();
        let e = Engine::new(crate::EngineOptions {
            backend: fake.clone(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: "/opt/phase/phase.exe".into(),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap();
        e.cli_running.store(true, Ordering::SeqCst);
        e.external_run.store(true, Ordering::SeqCst);
        let goal = e.goal_set(task);
        *e.job.lock() = crate::Job { goal, ..Default::default() };
        (e, fake)
    }

    async fn act(e: &Arc<Engine>, actions: Value) -> String {
        let v = e.call_tool("act", &json!({"actions": actions})).await.unwrap().0;
        v.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
    }

    /// The 2048 of the log: twenty moves and "done".
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_game_is_not_over_after_one_go() {
        let (e, fake) = running("2048 oyununu oyna");
        let moves = |n: usize| -> Vec<Value> { (0..n).map(|i| json!({"type": "key", "keys": if i % 2 == 0 { "left" } else { "down" }})).collect() };
        let mut a = moves(20);
        a.push(json!({"type": "done", "text": "20 hamle yaptım"}));
        let t0 = Instant::now();
        let r = act(&e, json!(a)).await;
        assert!(r.contains("NOT finished: the game is not over") && !r.contains("The task is finished"), "{r}");
        assert_eq!(fake.log.lock().iter().filter(|l| l.starts_with("key ")).count(), 20);
        assert!(t0.elapsed() < Duration::from_millis(4600), "twenty keys took {:?}", t0.elapsed());
        // words that are not there
        let r = act(&e, json!([{"type": "key", "keys": "up"}, {"type": "done", "text": "Bitti", "over": "Game over"}])).await;
        assert!(r.contains("“Game over” is not on the screen"), "{r}");
        // now they are
        fake.st.lock().windows[1].0 = "2048 - Game Over!".into();
        let r = act(&e, json!([{"type": "key", "keys": "up"}, {"type": "done", "text": "Bitti", "over": "game over"}])).await;
        assert!(r.contains("The task is finished"), "{r}");
        // "devam et" is the same kind of task again
        assert_eq!(e.goal_set("Ben sana dur demedim devam et"), Goal::Play);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn until_the_user_says_stop() {
        let (e, _) = running("ben dur diyene kadar aşağı kaydır");
        let done = json!([{"type": "done", "text": "Kaydırdım", "over": "Untitled"}]);
        for _ in 0..3 {
            assert!(act(&e, done.clone()).await.contains("NOT finished: the user wants this to go on"));
        }
        // an agent that does nothing any more is let go
        assert!(act(&e, done).await.contains("The task is finished"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn phase_repeats_by_itself() {
        let (e, fake) = running("indirme bitene kadar bekle");
        let r = act(&e, json!([{"type": "repeat", "actions": [{"type": "scroll", "direction": "down", "amount": 3}], "times": 3}])).await;
        assert!(r.contains("1. repeat: ok — 3 rounds in"), "{r}");
        assert_eq!(fake.log.lock().iter().filter(|l| l.starts_with("wheel") || l.starts_with("scroll")).count() % 3, 0);
        // until words appear
        let f = fake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1300)).await;
            f.st.lock().windows[1].0 = "İndirme tamamlandı".into();
        });
        let t0 = Instant::now();
        let r = act(&e, json!([{"type": "repeat", "actions": [{"type": "key", "keys": "down"}], "until": "indirme tamamlandı", "pause_ms": 200, "seconds": 20}])).await;
        assert!(r.contains("ended because “indirme tamamlandı” is on the screen"), "{r}");
        assert!(t0.elapsed() < Duration::from_secs(6), "{:?}", t0.elapsed());
        // a pattern that does nothing ends
        *e.job.lock() = crate::Job::default();
        let r = act(&e, json!([{"type": "repeat", "actions": [{"type": "key", "keys": "right"}], "seconds": 20}])).await;
        assert!(r.contains("nothing on the screen changed any more"), "{r}");
        // it goes on beside the model
        e.job.lock().goal = Goal::Endless;
        let r = act(&e, json!([{"type": "repeat", "actions": [{"type": "key", "keys": "right"}], "seconds": 1, "keep": true}])).await;
        assert!(r.contains("GOES ON while you think"), "{r}");
        let n = fake.log.lock().len();
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(fake.log.lock().len() > n + 3, "it went on");
        let r = act(&e, json!([{"type": "key", "keys": "left"}])).await;
        assert!(r.starts_with("(The repeat went on meanwhile: "), "{r}");
        let n = fake.log.lock().len();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(fake.log.lock().len(), n, "and has ended");
        // a stop ends it as well
        act(&e, json!([{"type": "repeat", "actions": [{"type": "key", "keys": "right"}], "seconds": 1, "keep": true}])).await;
        e.stop("test");
        tokio::time::sleep(Duration::from_millis(500)).await;
        let n = fake.log.lock().len();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(fake.log.lock().len(), n, "stopped");
    }

    /// A hand on the mouse for a moment is no reason to leave the task.
    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn the_task_goes_on_when_the_user_lets_go() {
        let (e, _) = running("Discord'u aç");
        let e2 = e.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            e2.control.pause("mouse");
        });
        let r = act(&e, json!([{"type": "wait", "ms": 700}, {"type": "key", "keys": "ctrl+a"}, {"type": "done", "text": "x"}])).await;
        assert!(r.contains("The task goes on") && !r.contains("The task is finished"), "{r}");
        assert!(act(&e, json!([{"type": "done", "text": "x"}])).await.contains("The task is finished"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 3)]
    async fn a_closer_look() {
        let (e, _) = running("Discord'u aç");
        let v = e.call_tool("act", &json!({"actions": [{"type": "look", "x": 300, "y": 200, "w": 200, "h": 100}], "observe_after": false})).await.unwrap().0;
        assert!(v[0]["text"].as_str().unwrap().contains("1. look: ok — "), "{v:?}");
        assert_eq!(v[1]["mimeType"], "image/jpeg");
    }

    #[test]
    fn a_turn_that_ends_in_silence() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let _g = rt.enter();
        let (e, _) = running("2048 oyna");
        assert!(e.go_on(0, 0).unwrap().contains("the game is not over") && e.go_on(9, 1).is_some() && e.go_on(9, 3).is_none());
        *e.job.lock() = crate::Job { steps: 2, ..Default::default() };
        assert!(e.go_on(0, 0).unwrap().contains("without `done`") && e.go_on(1, 0).is_none());
        *e.job.lock() = crate::Job::default();
        assert!(e.go_on(0, 0).is_none(), "an answer in words");
    }
}
