//! The clock on the screen, a stopwatch and countdowns (phase 1).
//!
//! "Saati göster", "kronometre başlat", "süre tut", "ne kadar oldu", "ne kadar kaldı", "son iş ne
//! kadar sürdü". No window: the digits stand on the screen at the upper right, light or dark after
//! what is behind them. One thing at a time: a stopwatch before a countdown before the clock.

use crate::Engine;
use phase_types::{Fx, Rect, TimeShow};
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(crate) struct Watch {
    run: Option<TimeShow>,
    /// the countdown is not to be shown (the user hid it)
    hidden: bool,
    /// what stands on the screen now
    shown: Option<(TimeShow, bool)>,
    /// somebody looks after it
    tended: bool,
    /// how long the last task took
    pub last_task: Option<Duration>,
    /// the run that ends now was a question about the time itself
    pub skip: bool,
}

pub(crate) fn unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// What is wanted: (folded words, what). Whole sentences only; `instant.rs` strips the fluff.
pub(crate) const SAID: &[(&[&str], &str)] = &[
    (&["saati goster", "saat goster", "saati ekranda goster", "ekranda saati goster", "ekranda saat goster", "saati ekrana koy", "saati ekrana getir", "saat ekranda dursun", "ekranda saat dursun", "ekranda saat olsun", "saati ac", "saat ac",
       "bilgisayarin saatini goster", "pcnin saatini goster", "pc nin saatini goster", "show clock", "show time", "show clock on screen", "show time on screen"], "clock on"),
    (&["saati kapat", "saati gizle", "saati kaldir", "ekrandaki saati kapat", "ekrandaki saati kaldir", "ekrandan saati kaldir", "ekrandaki saati gizle", "hide clock", "hide time", "remove clock"], "clock off"),
    (&["kronometre baslat", "kronometreyi baslat", "kronometre ac", "kronometreyi ac", "kronometre kur", "kronometre", "sure tut", "zaman tut", "sureyi baslat", "sureyi tut", "zamani tut", "sure tutmaya basla", "zaman tutmaya basla", "sureyi olc",
       "start stopwatch", "stopwatch", "start timing", "start timing me", "time me"], "watch start"),
    (&["kronometreyi durdur", "kronometre durdur", "kronometre dursun", "sureyi durdur", "sure dursun", "zamani durdur", "stop stopwatch", "stop timing", "stop time", "stop clock"], "watch stop"),
    (&["kronometreye devam et", "kronometre devam et", "kronometre devam etsin", "kronometreyi devam ettir", "sureye devam et", "resume stopwatch", "continue stopwatch"], "watch on"),
    (&["kronometreyi sifirla", "sureyi sifirla", "kronometre sifirla", "kronometreyi bastan baslat", "reset stopwatch", "restart stopwatch"], "watch zero"),
    (&["kronometreyi kapat", "kronometre kapat", "kronometreyi kaldir", "kronometreyi gizle", "sureyi kapat", "sureyi kaldir", "close stopwatch", "hide stopwatch"], "watch off"),
    (&["ne kadar oldu", "ne kadar gecti", "kac dakika oldu", "kac dakika gecti", "kac saniye oldu", "kac saniye gecti", "sure ne kadar oldu", "kronometre kac oldu", "kronometre kac", "kronometre ne kadar oldu", "ne kadar sure gecti",
       "how long has it been", "how much time has passed", "how long so far"], "watch say"),
    (&["ne kadar kaldi", "kac dakika kaldi", "kac saniye kaldi", "ne kadar sure kaldi", "sure ne kadar kaldi", "zamanlayici ne kadar kaldi", "zamanlayicida ne kadar kaldi", "zamanlayicinin bitmesine ne kadar kaldi", "ne kadar zaman kaldi",
       "how much time is left", "how long is left", "time left"], "left say"),
    (&["geri sayimi goster", "zamanlayiciyi goster", "kalan sureyi goster", "sayaci goster", "show timer", "show countdown"], "left on"),
    (&["geri sayimi gizle", "zamanlayiciyi gizle", "kalan sureyi gizle", "geri sayimi kaldir", "hide timer", "hide countdown"], "left off"),
    (&["son is ne kadar surdu", "bu is ne kadar surdu", "ne kadar surdu", "kac saniye surdu", "kac saniyede yaptin", "kac saniyede bitirdin", "ne kadar surede yaptin", "son gorev ne kadar surdu", "bunu kac saniyede yaptin",
       "how long did it take", "how long did that take", "how long did you take"], "last say"),
];

/// "2 dakika 14 saniye"
pub(crate) fn span(ms: i64, tr: bool) -> String {
    let s = (ms.max(0) + 500) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    let w = |n: i64, t: &str, e: &str| if tr { format!("{n} {t}") } else { format!("{n} {e}{}", if n == 1 { "" } else { "s" }) };
    let mut v = Vec::new();
    if h > 0 {
        v.push(w(h, "saat", "hour"));
    }
    if m > 0 {
        v.push(w(m, "dakika", "minute"));
    }
    if (s > 0 && h == 0) || v.is_empty() {
        v.push(w(s, "saniye", "second"));
    }
    v.join(" ")
}

impl Engine {
    /// What belongs on the screen right now.
    fn dial_wanted(&self) -> Option<TimeShow> {
        let w = self.watch_time.lock();
        if let Some(r) = w.run {
            return Some(r);
        }
        if !w.hidden {
            if let Some(due) = self.countdown_due() {
                return Some(TimeShow::Down { to: due as i64 * 1000 });
            }
        }
        self.prefs.lock().clock.then_some(TimeShow::Clock)
    }

    /// Bring the screen in line with it; as long as something is shown it is looked after (the
    /// background changes, a countdown ends).
    pub(crate) fn dial_refresh(&self) {
        let me = self.me.clone();
        if std::mem::replace(&mut self.watch_time.lock().tended, true) {
            self.dial_poke.notify_one();
            return;
        }
        self.spawn(async move {
            loop {
                let Some(e) = me.upgrade() else { return };
                let poke = e.dial_poke.clone();
                if !e.dial_draw().await {
                    let mut w = e.watch_time.lock();
                    w.tended = false;
                    drop(w);
                    // (wanted again in this very moment)
                    if e.dial_wanted().is_none() || std::mem::replace(&mut e.watch_time.lock().tended, true) {
                        return;
                    }
                }
                drop(e);
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(6)) => {}
                    _ = poke.notified() => {}
                }
            }
        });
    }

    async fn dial_draw(&self) -> bool {
        let Some(show) = self.dial_wanted() else {
            if self.watch_time.lock().shown.take().is_some() {
                self.overlay.fx(Fx::TimeOff);
            }
            return false;
        };
        let scale = self.backend.scale_factor().max(0.5);
        let work = self.quick_work();
        let (w, h) = ((250.0 * scale) as i32, (70.0 * scale) as i32);
        let r = Rect::new(work.x + work.w - w - (18.0 * scale) as i32, work.y + (52.0 * scale) as i32, w, h); // below the buttons of a maximised window
        let b = self.backend.clone();
        let light = match self.screen.run(move || b.capture()).await {
            Ok(Ok(f)) => crate::notes::is_dark(&f, r),
            _ => true,
        };
        let mut s = self.watch_time.lock();
        if s.shown != Some((show, light)) {
            s.shown = Some((show, light));
            self.overlay.fx(Fx::Time { x: r.x + w / 2, y: r.y + h / 2, light, show });
        }
        true
    }

    /// One of [`SAID`]; the sentence phase says to it ("" = nothing to say, it can be seen).
    pub(crate) async fn time_cmd(&self, what: &str) -> String {
        let now = unix_ms();
        let tr = self.lang() == "tr";
        let gone = |r: TimeShow| match r {
            TimeShow::Up { from } => now - from,
            TimeShow::Held { ms } => ms,
            _ => 0,
        };
        let run = {
            let mut w = self.watch_time.lock();
            w.skip = true;
            w.run
        };
        let mut say = String::new();
        match what {
            "clock on" | "clock off" => {
                let on = what == "clock on";
                self.apply_settings(&json!({"ui.clock": on}));
                self.emit_hello();
            }
            "watch start" | "watch zero" => self.watch_time.lock().run = Some(TimeShow::Up { from: now }),
            "watch on" => self.watch_time.lock().run = Some(TimeShow::Up { from: now - run.map(gone).unwrap_or(0) }),
            "watch stop" => match run {
                Some(r) => {
                    self.watch_time.lock().run = Some(TimeShow::Held { ms: gone(r) });
                    say = span(gone(r), tr) + ".";
                }
                None => say = self.say("No stopwatch is running.", "Çalışan bir kronometre yok."),
            },
            "watch off" => self.watch_time.lock().run = None,
            "watch say" => {
                say = match run {
                    Some(r) => span(gone(r), tr) + ".",
                    None => self.say("No stopwatch is running.", "Çalışan bir kronometre yok."),
                }
            }
            "left say" => {
                say = match self.next_due() {
                    Some((due, text)) => {
                        let left = span(due as i64 * 1000 - now, tr);
                        match (text.is_empty(), tr) {
                            (true, true) => format!("{left} kaldı."),
                            (true, _) => format!("{left} left."),
                            (_, true) => format!("{left} kaldı: {text}."),
                            _ => format!("{left} left: {text}."),
                        }
                    }
                    None => self.say("No timer is running.", "Kurulu bir zamanlayıcı yok."),
                }
            }
            "left on" | "left off" => self.watch_time.lock().hidden = what == "left off",
            "last say" => {
                let t = self.watch_time.lock().last_task;
                say = match t {
                    Some(d) if tr => format!("Son iş {} sürdü.", span(d.as_millis() as i64, true)),
                    Some(d) => format!("The last task took {}.", span(d.as_millis() as i64, false)),
                    None => self.say("I have not done anything yet.", "Henüz bir iş yapmadım."),
                }
            }
            _ => {}
        }
        self.dial_refresh();
        if !say.is_empty() {
            self.show_answer(&say, None).await;
        }
        say
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans() {
        assert_eq!(span(134_200, true), "2 dakika 14 saniye");
        assert_eq!(span(3_720_000, true), "1 saat 2 dakika");
        assert_eq!(span(61_000, false), "1 minute 1 second");
        assert_eq!(span(200, true), "0 saniye");
    }
    #[test]
    fn nothing_is_said_twice() {
        let mut all: Vec<&str> = SAID.iter().flat_map(|s| s.0.iter().copied()).collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
