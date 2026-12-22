//! What the last task did — the context a follow-up or a correction needs (v1.0).
//!
//! "Volkan'a dc gel yaz" … (while it types) "bu mesajı sil, beğenmedim": the new instruction
//! stops the running one at once and the agent learns what had been done, so "bu mesaj" means
//! the message being written. Every task runs in a fresh agent process, so this note is the
//! agent's memory of the previous one.

use std::time::{Duration, Instant};

/// How long a finished task still counts as "the previous one".
const FRESH: Duration = Duration::from_secs(4 * 60);

/// phase's instant path ended and hands the same task to the agent within this time.
const HANDOVER: Duration = Duration::from_secs(2);

#[derive(Default, Clone)]
pub(crate) struct Recent {
    pub task: String,
    pub actions: Vec<String>,
    pub ended: Option<Instant>,
    pub outcome: String,
    /// stopped by the next instruction
    pub interrupted: bool,
    pub running: bool,
    /// the instructions this one interrupted, oldest first (voice comes in pieces)
    pub earlier: Vec<String>,
    /// v1.4: what the agent should know about the task before this one, when phase itself began
    /// this one (the hand-over note alone would drop it)
    carry: String,
    /// v1.9: actions done while the sentence was still being spoken
    pub led: Vec<String>,
    leading: bool,
}

impl Recent {
    /// v1.9: a step is done ahead of its sentence: its actions are kept apart.
    pub fn lead(&mut self, on: bool) {
        self.leading = on;
    }

    /// … and belong to the task it became.
    pub fn adopt(&mut self, led: Vec<String>) {
        // (the run may have taken them over already)
        if self.actions.starts_with(&led) {
            return;
        }
        let mut a = led;
        a.append(&mut self.actions);
        self.actions = a;
    }

    /// v1.5: the running instruction goes on ("… cmd'yi açıp" + "Bilgisayarım'a gir"): `whole` is
    /// all of it, and what was done for its first piece counts.
    pub fn join(&mut self, whole: &str) {
        if self.running || self.ended.is_some_and(|t| t.elapsed() < HANDOVER) {
            self.task = whole.to_string();
            self.interrupted = false;
        }
    }

    pub fn begin(&mut self, task: &str) {
        let mut earlier = Vec::new();
        let same = !self.task.is_empty() && self.task.trim() == task.trim();
        // handed over (instant path → agent, a joined sentence): its steps stay known
        let going = same && (self.running || self.ended.is_some_and(|t| t.elapsed() < HANDOVER));
        let actions = if going { std::mem::take(&mut self.actions) } else { Vec::new() };
        let carry = if same { std::mem::take(&mut self.carry) } else { self.note(task) };
        if same && self.running {
            earlier = std::mem::take(&mut self.earlier);
        } else if (self.interrupted || self.running) && !self.task.is_empty() && self.task.trim() != task.trim() {
            earlier = std::mem::take(&mut self.earlier);
            earlier.push(self.task.clone());
            while earlier.len() > 3 {
                earlier.remove(0);
            }
        }
        let (led, leading) = (std::mem::take(&mut self.led), self.leading);
        *self = Recent { task: task.to_string(), actions, running: true, earlier, carry, led, leading, ..Default::default() };
    }

    pub fn action(&mut self, desc: &str) {
        let d: String = desc.chars().take(90).collect();
        if self.leading {
            if self.led.last() != Some(&d) && self.led.len() < 14 {
                self.led.push(d);
            }
            return;
        }
        if !self.running {
            return;
        }
        if self.actions.last() != Some(&d) {
            self.actions.push(d);
        }
        if self.actions.len() > 14 {
            self.actions.remove(0);
        }
    }

    pub fn end(&mut self, outcome: &str) {
        self.running = false;
        self.ended = Some(Instant::now());
        self.outcome = outcome.chars().take(240).collect();
    }

    /// The note for the agent's next task ("" when there is nothing relevant). `same_task`: the
    /// instant path already worked on this very task and hands it over.
    pub fn note(&self, next_task: &str) -> String {
        if self.task.is_empty() {
            return String::new();
        }
        let recent = self.running || self.interrupted || self.ended.is_some_and(|t| t.elapsed() < FRESH);
        if !recent {
            return String::new();
        }
        let done = if self.actions.is_empty() { "nothing yet".to_string() } else { self.actions.join("; ") };
        if self.task.trim() == next_task.trim() {
            if !self.running && self.ended.is_none_or(|t| t.elapsed() > HANDOVER) {
                // v1.4: said again word for word — 1.3 told the agent not to repeat what had
                // evidently not worked
                return format!(
                    "[The user gave this very instruction before ({} s ago; done then: {done}) and says it again: it was probably not done right. Look at the screen as it is now and do it properly.]",
                    self.ended.map(|t| t.elapsed().as_secs()).unwrap_or(0)
                );
            }
            let carry = if self.carry.is_empty() { String::new() } else { format!("{}\n\n", self.carry) };
            return format!(
                "{carry}[phase already started on this task with its instant path — done so far: {done}. Continue from the screen as it is now; do not repeat these steps.]"
            );
        }
        if self.interrupted || self.running {
            // v1.1: voice comes in pieces ("…bilim kurgu filmi" + "ve hızlı ol") and remarks
            // ("beni duyuyor musun") — not every new sentence is a new task
            return format!(
                "[The user interrupted you: while you were working on their instruction {} (done so far: {done}), they said the words above. Decide what they are:\n\
                 • a correction or a change of plan → do the new instruction instead;\n\
                 • an addition, a detail or a push (“ve hızlı ol”, “hepsine bak”, a name, the missing end of the sentence) → carry out the original instruction with it;\n\
                 • a question or a remark (“beni duyuyor musun”, “neden bunu seçtin”) → answer it in one `answer` card, then go on with the original instruction.\n\
                 A half-typed text may still be in the field.]",
                self.earlier
                    .iter()
                    .chain(std::iter::once(&self.task))
                    .map(|t| format!("“{}”", t.chars().take(200).collect::<String>()))
                    .collect::<Vec<_>>()
                    .join(" → ")
            );
        }
        // v1.9: words that became nothing (a remark to somebody in the room) are no context
        if self.actions.is_empty() && matches!(self.outcome.as_str(), "" | "stopped") {
            return String::new();
        }
        let s = self.ended.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let outcome = if self.outcome.is_empty() { String::new() } else { format!(" Result: {}.", self.outcome.trim_end_matches('.')) };
        format!(
            "[Context — the user's previous instruction was “{}” (finished {s} s ago). What was done: {done}.{outcome} If the new instruction refers to it (“bunu”, “bu mesajı”, “onu”, “geri al”, “sil”, “değiştir”, “yanlış”), act on that.]",
            self.task.chars().take(200).collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notes() {
        let mut r = Recent::default();
        assert_eq!(r.note("x"), "");
        r.begin("Volkan'a dc gel yaz");
        r.action("click “volkan”");
        r.action("type “DC gel”");
        r.interrupted = true;
        r.end("stopped");
        let n = r.note("bu mesajı sil");
        assert!(n.contains("Volkan'a dc gel yaz") && n.contains("interrupted") && n.contains("type “DC gel”"), "{n}");
        // pieces of one spoken instruction: the chain is kept
        r.begin("bu mesajı sil");
        r.interrupted = true;
        r.begin("ve hızlı ol");
        let n = r.note("hadi");
        assert!(n.contains("“Volkan'a dc gel yaz” → “bu mesajı sil” → “ve hızlı ol”"), "{n}");
        r.end("done");
        r.interrupted = false;
        r.begin("instagrama gir");
        assert!(r.earlier.is_empty());
        r.action("click Opera");
        let n = r.note("instagrama gir");
        assert!(n.contains("[phase already started") && n.contains("click Opera"), "{n}");
        // … together with what the user had interrupted
        r.interrupted = true;
        r.begin("discorddan yaz");
        r.action("focus Discord");
        let n = r.note("discorddan yaz");
        assert!(n.contains("interrupted you") && n.contains("“instagrama gir”") && n.contains("focus Discord"), "{n}");
        // v1.5: the rest of a sentence joins what is running
        r.begin("masaüstünden cmd'yi açıp");
        r.action("double-click “cmd”");
        r.join("masaüstünden cmd'yi açıp Bilgisayarım'a gir");
        r.end("stopped");
        let n = r.note("masaüstünden cmd'yi açıp Bilgisayarım'a gir");
        assert!(n.contains("already started") && n.contains("double-click “cmd”") && !n.contains("The user interrupted you: while you were working on their instruction “masaüstünden"), "{n}");
        r.begin("discorddan yaz");
        r.end("done");
        r.ended = Some(Instant::now() - Duration::from_secs(20));
        assert!(r.note("discorddan yaz").contains("says it again"));
    }
}
