//! Reminders and timers (v1.4): "10 dakika sonra çayı hatırlat", "5 dakikalık zamanlayıcı kur".
//!
//! Kept in `<data_dir>/timers.json`, so one that is due while phase is closed is shown at the next
//! start. When one is due: a chime, and the words on the screen, read aloud.

use crate::Engine;
use serde_json::{json, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Timer {
    id: u64,
    /// unix seconds
    due: u64,
    /// how long it was set for (0 = a clock time)
    span: u64,
    text: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A reminder that came due longer ago than this while phase was closed is dropped.
const TOO_LATE: u64 = 12 * 3600;

/// Seconds from local `now` (h, m, s) until the next h:mm; "5" in the afternoon means 17:00.
pub(crate) fn until(clock: (u32, u32), now: (u32, u32, u32)) -> u64 {
    let day = 24 * 3600i64;
    let n = (now.0 * 3600 + now.1 * 60 + now.2) as i64;
    let wait = |h: u32| ((h * 3600 + clock.1 * 60) as i64 - n).rem_euclid(day).max(1);
    let direct = wait(clock.0);
    let best = if (1..12).contains(&clock.0) { direct.min(wait(clock.0 + 12)) } else { direct };
    best as u64
}

impl Engine {
    fn timers_path(&self) -> std::path::PathBuf {
        self.data_dir.join("timers.json")
    }

    fn timers_save(&self) {
        let v: Vec<Value> = self.timers.lock().iter().map(|t| json!({"id": t.id, "due": t.due, "span": t.span, "text": t.text})).collect();
        let r = if v.is_empty() {
            match std::fs::remove_file(self.timers_path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            // (written beside it first: a power cut in between must not lose them)
            let tmp = self.timers_path().with_extension("tmp");
            std::fs::write(&tmp, Value::Array(v).to_string()).and_then(|_| std::fs::rename(&tmp, self.timers_path()))
        };
        if let Err(e) = r {
            log::warn!("timers: could not save: {e}");
        }
    }

    /// At start: pick up what was set before.
    pub(crate) fn timers_load(&self) {
        let Ok(t) = std::fs::read_to_string(self.timers_path()) else { return };
        let Ok(Value::Array(v)) = serde_json::from_str::<Value>(&t) else { return };
        let list: Vec<Timer> = v
            .iter()
            .filter_map(|t| {
                Some(Timer {
                    id: t.get("id")?.as_u64()?,
                    due: t.get("due")?.as_u64()?,
                    span: t.get("span").and_then(|s| s.as_u64()).unwrap_or(0),
                    text: t.get("text").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                })
            })
            .filter(|t| t.due + TOO_LATE > now())
            .take(50)
            .collect();
        *self.timers.lock() = list.clone();
        for t in list {
            self.timer_arm(t);
        }
    }

    pub(crate) fn timer_set(&self, secs: u64, clock: Option<(u32, u32)>, text: &str) -> u64 {
        let wait = match clock {
            Some(c) => {
                let n = self.backend.local_time().map(|t| (t.3, t.4, t.5)).unwrap_or((0, 0, 0));
                until(c, n)
            }
            None => secs,
        };
        let id = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let t = Timer { id, due: now() + wait, span: if clock.is_some() { 0 } else { secs }, text: text.to_string() };
        log::info!("timer: {:?} in {wait} s", t.text);
        self.timers.lock().push(t.clone());
        self.timers_save();
        self.timer_arm(t);
        self.dial_refresh();
        id
    }

    /// The nearest countdown (a timer without words): unix seconds.
    pub(crate) fn countdown_due(&self) -> Option<u64> {
        self.timers.lock().iter().filter(|t| t.text.is_empty() && t.span > 0 && t.due > now()).map(|t| t.due).min()
    }

    /// The next one of all of them.
    pub(crate) fn next_due(&self) -> Option<(u64, String)> {
        self.timers.lock().iter().filter(|t| t.due > now()).min_by_key(|t| t.due).map(|t| (t.due, t.text.clone()))
    }

    /// One reminder, taken back (v1.7).
    pub(crate) fn timer_drop(&self, id: u64) {
        self.timers.lock().retain(|t| t.id != id);
        self.timers_save();
        self.dial_refresh();
    }

    pub(crate) fn timers_clear(&self) -> usize {
        let n = std::mem::take(&mut *self.timers.lock()).len();
        self.timers_save();
        self.dial_refresh();
        log::info!("timers: {n} cancelled");
        n
    }

    fn timer_arm(&self, t: Timer) {
        let me = self.me.clone();
        self.spawn(async move {
            // short sleeps: a laptop that slept meanwhile still gets it on time
            loop {
                let left = t.due.saturating_sub(now());
                if left == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(left.min(20))).await;
            }
            let Some(e) = me.upgrade() else { return };
            let mine = {
                let mut l = e.timers.lock();
                let n = l.len();
                l.retain(|x| x.id != t.id);
                l.len() != n
            };
            if !mine {
                return; // cancelled
            }
            e.timers_save();
            e.dial_refresh();
            let tr = e.lang() == "tr";
            let title = if t.text.is_empty() { e.say("Time is up", "Süre doldu") } else { e.say("Reminder", "Hatırlatma") };
            let body = if t.text.is_empty() && t.span > 0 {
                let s = crate::instant::show_span(t.span, tr);
                if tr { format!("{s} geçti.") } else { format!("{s} have passed.") }
            } else if t.text.is_empty() {
                e.say("It is time.", "Vakti geldi.")
            } else {
                t.text.clone()
            };
            log::info!("timer: due — {title}: {body}");
            e.emit("reminder", json!({"title": title, "text": body}));
            let told = if t.text.is_empty() { format!("{title}. {body}") } else { format!("{title}: {body}") };
            e.show_answer(&told, None).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::until;
    #[test]
    fn the_next_time_the_clock_shows() {
        assert_eq!(until((17, 30), (17, 0, 0)), 1800);
        assert_eq!(until((5, 0), (14, 0, 0)), 3 * 3600, "five in the afternoon");
        assert_eq!(until((8, 0), (23, 0, 0)), 9 * 3600);
        assert_eq!(until((0, 15), (23, 45, 0)), 1800);
        assert_eq!(until((12, 0), (13, 0, 0)), 23 * 3600);
    }
}
