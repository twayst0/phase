//! A head start (v1.6): the agent begins while the last words are still being confirmed.
//!
//! A spoken instruction waited for the recognizer's final result
//! (~0.6–1 s after the last word), for the pause that says nothing more is coming (0.4–0.7 s) and
//! for the screen to be read (0.2–0.5 s) before the model even heard of it — and then the model
//! needed its 2.7 s. Now the model gets the words as soon as they stand still for a moment; what
//! it wants to do waits at a gate until the instruction is confirmed:
//!
//! * the words stay as they were → the gate opens; by then most of the model's time has passed,
//! * the user goes on ("Discord'u aç … ve Volkan'a yaz") → the first tool call comes back with the
//!   whole instruction instead of acting on half of it,
//! * it was no instruction at all → the call comes back empty and the session is free again.
//!
//! Nothing touches the screen before the gate is open. Every run of a warm session has an
//! [`Intake`]: an instruction that grows before its first action is told the same way, without
//! killing the process.

use crate::quick::fold;
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a finished thought of the model waits for the user's last word.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Default)]
struct State {
    /// what the model is working on
    told: String,
    told_at: Option<Instant>,
    /// what the user has said so far
    want: String,
    committed: bool,
    dropped: bool,
    /// an action was let through: from here on a change is a new instruction
    acted: bool,
    /// tool calls standing at the gate
    waiting: usize,
    /// events of a head start: shown when it is confirmed
    kept: Vec<(String, Value)>,
}

pub(crate) struct Intake {
    st: Mutex<State>,
    pub handle: Arc<super::CliHandle>,
}

pub(crate) enum Gate {
    Go,
    /// the instruction is another one by now
    Tell(String),
    Cancelled,
}

/// Words that change nothing about an instruction.
const SMALL: &[&str] = &["tamam", "simdi", "evet", "peki", "kanka", "reis", "abi", "hadi", "haydi", "lutfen", "bi", "ya", "hemen", "oncelikle", "ee", "eee", "sey", "hey", "phase", "please", "okay", "ok"];

fn key(t: &str) -> String {
    fold(t).replace('\'', "").split_whitespace().filter(|w| !SMALL.contains(w)).collect::<Vec<_>>().join(" ")
}

/// The same instruction, however it is written ("discord'u aç" = "Tamam Discord'u aç.").
pub(crate) fn same(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

impl Intake {
    pub fn new(text: &str, committed: bool, handle: Arc<super::CliHandle>) -> Arc<Intake> {
        Arc::new(Intake { st: Mutex::new(State { told: text.into(), want: text.into(), told_at: Some(Instant::now()), committed, ..Default::default() }), handle })
    }

    /// The user is still speaking: this is what it is so far. False when it is too late for that.
    pub fn grow(&self, text: &str) -> bool {
        let mut s = self.st.lock();
        if s.dropped || s.acted {
            return false;
        }
        s.want = text.to_string();
        true
    }

    /// The instruction is confirmed. Returns the events that were kept back.
    pub fn commit(&self, text: &str) -> Vec<(String, Value)> {
        let mut s = self.st.lock();
        s.want = text.to_string();
        s.committed = true;
        std::mem::take(&mut s.kept)
    }

    pub fn cancel(&self) {
        self.st.lock().dropped = true;
    }

    /// A head start that nobody has confirmed or cancelled yet.
    pub fn open(&self) -> bool {
        let s = self.st.lock();
        !s.committed && !s.dropped
    }

    pub fn committed(&self) -> bool {
        self.st.lock().committed
    }

    pub fn acted(&self) -> bool {
        self.st.lock().acted
    }

    pub fn told(&self) -> String {
        self.st.lock().told.clone()
    }

    pub fn wanted(&self) -> String {
        self.st.lock().want.clone()
    }

    /// Is it quicker to start over in another session than to correct this one? A turn that has
    /// just begun goes on for its ~2.7 s before it can be told anything.
    pub fn better_fresh(&self, text: &str) -> bool {
        let s = self.st.lock();
        !same(&s.told, text) && s.waiting == 0 && s.told_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1400))
    }

    /// An event of the run: Some = show it now, None = kept for later.
    pub fn pass_event(&self, ty: &str, data: Value) -> Option<Value> {
        let mut s = self.st.lock();
        if s.committed {
            return Some(data);
        }
        if s.kept.len() < 200 && !s.dropped {
            s.kept.push((ty.to_string(), data));
        }
        None
    }

    /// A tool call of the model: what happens to it. `acts`: it changes something on the screen.
    pub async fn gate(&self, acts: bool) -> Gate {
        let t0 = Instant::now();
        self.st.lock().waiting += 1;
        let r = loop {
            {
                let mut s = self.st.lock();
                if s.acted {
                    break Gate::Go;
                }
                if s.dropped {
                    break Gate::Cancelled;
                }
                if !same(&s.told, &s.want) {
                    s.told = s.want.clone();
                    s.told_at = Some(Instant::now());
                    break Gate::Tell(s.told.clone());
                }
                if s.committed {
                    s.acted |= acts;
                    break Gate::Go;
                }
                if t0.elapsed() > PATIENCE {
                    s.dropped = true;
                    break Gate::Cancelled;
                }
            }
            tokio::time::sleep(Duration::from_millis(12)).await;
        };
        self.st.lock().waiting -= 1;
        let ms = t0.elapsed().as_millis();
        if ms > 30 {
            log::info!("early: a call of the agent waited {ms} ms for the user's last word");
        }
        r
    }

    /// The model's turn is over: wait until the instruction is confirmed (true) or cancelled.
    pub async fn settled(&self) -> bool {
        let t0 = Instant::now();
        loop {
            {
                let mut s = self.st.lock();
                if s.committed || s.dropped {
                    return s.committed;
                }
                if t0.elapsed() > PATIENCE {
                    s.dropped = true;
                    return false;
                }
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }
}

/// What the model gets back when the instruction has grown under its hands.
pub(crate) fn told_text(want: &str) -> String {
    let parts = crate::parts::split(want);
    let list = crate::parts::checklist(&parts);
    format!(
        "Nothing was done: the user was still speaking. The whole instruction is now:\n{want}\n{}\nThe screen is still the one you were shown. Carry out this instruction now with `act`.",
        if list.is_empty() { String::new() } else { format!("\n{list}\n") }
    )
}

pub(crate) const CANCELLED: &str = "Nothing was done: it was not an instruction after all. There is no task. Do not call any more tools; reply with the single word: ok";

#[cfg(test)]
mod tests {
    use super::*;

    fn intake(t: &str, committed: bool) -> Arc<Intake> {
        Intake::new(t, committed, Default::default())
    }

    #[test]
    fn the_same_words_however_written() {
        assert!(same("discord'u aç", "Tamam Discord’u aç."));
        assert!(same("Şimdi mesajlara tıkla", "mesajlara tıkla"));
        assert!(!same("discord'u aç", "Discord'u aç ve Volkan'a yaz"));
        assert!(!same("mesajı sil", "mesajı silme"));
    }

    #[tokio::test]
    async fn the_gate_waits_for_the_last_word() {
        let i = intake("discord'u aç", false);
        let j = i.clone();
        let call = tokio::spawn(async move { matches!(j.gate(true).await, Gate::Go) });
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(!call.is_finished());
        assert!(i.pass_event("live", Value::Null).is_none());
        let kept = i.commit("Discord'u aç.");
        assert_eq!(kept.len(), 1);
        assert!(call.await.unwrap());
        assert!(i.acted() && !i.grow("discord'u kapat"), "too late to change it quietly");
        assert!(i.pass_event("live", Value::Null).is_some());
    }

    #[tokio::test]
    async fn half_an_instruction_is_not_carried_out() {
        let i = intake("discord'u aç", false);
        assert!(i.grow("discord'u aç volkan'a selam yaz"));
        assert!(i.better_fresh("discord'u aç volkan'a selam yaz"));
        match i.gate(true).await {
            Gate::Tell(t) => assert!(t.contains("selam")),
            _ => panic!("told"),
        }
        i.commit("Discord'u aç Volkan'a selam yaz");
        assert!(matches!(i.gate(true).await, Gate::Go));
        // cancelled: nothing happens
        let i = intake("tamam teşekkürler", false);
        i.cancel();
        assert!(matches!(i.gate(true).await, Gate::Cancelled) && !i.settled().await);
        // a normal run whose sentence went on before the first action
        let i = intake("cmd'yi açıp", true);
        assert!(i.grow("cmd'yi açıp bilgisayarıma gir"));
        assert!(matches!(i.gate(true).await, Gate::Tell(_)));
        assert!(matches!(i.gate(true).await, Gate::Go));
        assert!(told_text("discord'u aç, volkan'a selam yaz").contains("2) "));
    }
}
