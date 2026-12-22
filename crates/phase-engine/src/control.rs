//! Run state and instant interruption (Esc / human takeover) — port of phase/core/control.py.
//! Thread-safe: hooks call it from their own thread.

use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interrupted {
    /// "stopped" | "paused"
    pub kind: &'static str,
    pub reason: String,
}

#[derive(Default)]
struct St {
    stop: bool,
    pause: bool,
    active: bool,
    reason: String,
    esc_armed_until: Option<Instant>,
}

type Listener = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Default)]
pub struct Control {
    st: Mutex<St>,
    listener: Mutex<Option<Listener>>,
}

impl Control {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_listener(&self, f: Listener) {
        *self.listener.lock() = Some(f);
    }

    fn notify(&self) {
        let l = self.listener.lock().clone();
        if let Some(l) = l {
            let (state, reason) = (self.state(), self.reason());
            l(state, &reason);
        }
    }

    pub fn state(&self) -> &'static str {
        let s = self.st.lock();
        if s.stop {
            "stopped"
        } else if s.pause {
            "paused"
        } else if s.active {
            "running"
        } else {
            "idle"
        }
    }
    pub fn reason(&self) -> String {
        self.st.lock().reason.clone()
    }
    pub fn stopped(&self) -> bool {
        self.st.lock().stop
    }
    pub fn paused(&self) -> bool {
        self.st.lock().pause
    }
    pub fn active(&self) -> bool {
        self.st.lock().active
    }

    /// Listen for Esc for a while even when not active (e.g. while an MCP client is thinking).
    pub fn arm_escape(&self, secs: u64) {
        self.st.lock().esc_armed_until = Some(Instant::now() + Duration::from_secs(secs));
    }
    pub fn esc_armed(&self) -> bool {
        let s = self.st.lock();
        s.active || s.esc_armed_until.is_some_and(|t| Instant::now() < t)
    }

    pub fn set_active(&self, on: bool) {
        {
            let mut s = self.st.lock();
            if s.active == on {
                return;
            }
            s.active = on;
        }
        self.notify();
    }

    pub fn stop(&self, reason: &str) {
        {
            let mut s = self.st.lock();
            s.reason = reason.to_string();
            s.stop = true;
        }
        self.notify();
    }

    pub fn pause(&self, reason: &str) {
        {
            let mut s = self.st.lock();
            if s.stop || s.pause {
                return;
            }
            s.reason = reason.to_string();
            s.pause = true;
        }
        self.notify();
    }

    pub fn resume(&self) {
        {
            let mut s = self.st.lock();
            s.pause = false;
            s.reason.clear();
        }
        self.notify();
    }

    pub fn reset(&self) {
        {
            let mut s = self.st.lock();
            s.stop = false;
            s.pause = false;
            s.reason.clear();
        }
        self.notify();
    }

    pub fn check(&self) -> Result<(), Interrupted> {
        let s = self.st.lock();
        if s.stop {
            return Err(Interrupted { kind: "stopped", reason: s.reason.clone() });
        }
        if s.pause {
            return Err(Interrupted { kind: "paused", reason: s.reason.clone() });
        }
        Ok(())
    }

    pub fn should_abort(&self) -> bool {
        let s = self.st.lock();
        s.stop || s.pause
    }

    /// Wait until the pause is lifted; false if stopped (or timeout).
    pub async fn wait_resumed(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            {
                let s = self.st.lock();
                if s.stop {
                    return false;
                }
                if !s.pause {
                    return true;
                }
            }
            if Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn transitions_and_listener() {
        let c = Control::new();
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        c.set_listener(Arc::new(move |_, _| {
            n2.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(c.state(), "idle");
        c.set_active(true);
        assert_eq!(c.state(), "running");
        assert!(c.esc_armed());
        c.pause("mouse");
        assert_eq!(c.check().unwrap_err().kind, "paused");
        c.stop("esc");
        assert_eq!(c.check().unwrap_err().kind, "stopped");
        c.pause("again"); // ignored while stopped
        assert_eq!(c.reason(), "esc");
        c.reset();
        assert!(c.check().is_ok());
        assert!(n.load(Ordering::SeqCst) >= 4);
        c.set_active(false);
        assert!(!c.esc_armed());
        c.arm_escape(5);
        assert!(c.esc_armed());
    }
}
