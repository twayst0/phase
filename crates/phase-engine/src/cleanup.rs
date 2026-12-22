//! Cleaning up what phase's tasks leave behind (v1.3).
//!
//! Antigravity keeps every conversation on disk — a database of 0.5–1 MB and the screenshots the
//! agent looked at — and phase opens one or more per task: about 60 MB on a busy day, and nothing
//! ever removes them. phase remembers the ids of the conversations **it** opened and deletes only
//! those, after the number of days set in the settings (`data.keep_days`, "0" = never) or when the
//! user presses "clean now". Conversations of the user's own Antigravity sessions are not touched:
//! an id phase did not note itself is never deleted.
//!
//! Per conversation: `brain/<id>/`, `conversations/<id>.db[-shm|-wal]`, `annotations/<id>.pbtxt`;
//! and the CLI's own log files whose workspace was one of phase's.

use crate::connectors::cli;
use crate::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Never delete what was written to this recently (a task may still be using it).
const FRESH: Duration = Duration::from_secs(120);

/// `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`, lower-case hex: the only names that ever become a path.
pub fn is_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) })
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tally {
    pub conversations: usize,
    pub bytes: u64,
}

struct Item {
    paths: Vec<PathBuf>,
    bytes: u64,
    newest: SystemTime,
}

/// Size and newest change of a file or a folder (links are not followed).
fn measure(p: &Path, bytes: &mut u64, newest: &mut SystemTime) -> bool {
    let Ok(m) = std::fs::symlink_metadata(p) else { return false };
    if m.file_type().is_symlink() {
        return false;
    }
    if m.is_dir() {
        let Ok(rd) = std::fs::read_dir(p) else { return true };
        for e in rd.flatten() {
            measure(&e.path(), bytes, newest);
        }
    } else {
        *bytes += m.len();
        if let Ok(t) = m.modified() {
            *newest = (*newest).max(t);
        }
    }
    true
}

/// What the conversations `ids` occupy under `base` (`~/.gemini/antigravity-cli`).
fn items(base: &Path, ids: &HashSet<String>) -> HashMap<String, Item> {
    let mut out = HashMap::new();
    for id in ids.iter().filter(|i| is_id(i)) {
        let conv = base.join("conversations");
        let mut it = Item { paths: vec![], bytes: 0, newest: SystemTime::UNIX_EPOCH };
        for p in [
            conv.join(format!("{id}.db")),
            conv.join(format!("{id}.db-shm")),
            conv.join(format!("{id}.db-wal")),
            base.join("annotations").join(format!("{id}.pbtxt")),
            base.join("brain").join(id),
        ] {
            if measure(&p, &mut it.bytes, &mut it.newest) {
                it.paths.push(p);
            }
        }
        if !it.paths.is_empty() {
            out.insert(id.clone(), it);
        }
    }
    out
}

pub fn tally(base: &Path, ids: &HashSet<String>) -> Tally {
    let v = items(base, ids);
    Tally { conversations: v.len(), bytes: v.values().map(|i| i.bytes).sum() }
}

/// Delete the conversations in `ids` last touched more than `older` ago, except `open` ones.
/// Returns what went and the ids that are gone.
pub fn clean(base: &Path, ids: &HashSet<String>, open: &HashSet<String>, older: Duration) -> (Tally, Vec<String>) {
    let mut t = Tally::default();
    let mut gone = Vec::new();
    let limit = older.max(FRESH);
    for (id, it) in items(base, ids) {
        if open.contains(&id) || it.newest.elapsed().map(|e| e < limit).unwrap_or(true) {
            continue;
        }
        let mut ok = true;
        for p in &it.paths {
            let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
            if let Err(e) = r {
                // in use (the user has it open): next time
                log::info!("cleanup: {} stays: {e}", p.display());
                ok = false;
            }
        }
        if ok {
            t.conversations += 1;
            t.bytes += it.bytes;
            gone.push(id);
        }
    }
    (t, gone)
}

/// The CLI's log files of phase's own runs (their workspace is one of phase's temp folders).
fn clean_logs(base: &Path, older: Duration) -> u64 {
    let mut bytes = 0;
    let Ok(rd) = std::fs::read_dir(base.join("log")) else { return 0 };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(m) = e.metadata() else { continue };
        if !name.starts_with("cli-") || !name.ends_with(".log") || !m.is_file() || m.len() > 4_000_000 {
            continue;
        }
        if m.modified().ok().and_then(|t| t.elapsed().ok()).is_none_or(|a| a < older.max(FRESH)) {
            continue;
        }
        let Ok(txt) = std::fs::read(e.path()) else { continue };
        let txt = String::from_utf8_lossy(&txt);
        let ours = txt.lines().any(|l| l.contains("workspace") && (l.contains("phase-agy-warm-") || l.contains("phase-antigravity-cli-")));
        if ours && std::fs::remove_file(e.path()).is_ok() {
            bytes += m.len();
        }
    }
    bytes
}

/// Ids in phase's own log lines ("antigravity-cli … "conversation_id":"…""): the conversations
/// opened before 1.3 began to write them down.
fn ids_in_log(txt: &str) -> Vec<String> {
    let mut out = Vec::new();
    for l in txt.lines().filter(|l| l.contains("antigravity-cli")) {
        for part in l.split("\"conversation_id\":\"").skip(1) {
            if let Some(id) = part.get(..36).filter(|i| is_id(i)) {
                out.push(id.to_string());
            }
        }
    }
    out
}

fn agy_base() -> Option<PathBuf> {
    cli::agy_brain_dir().and_then(|b| b.parent().map(Path::to_path_buf))
}

impl Engine {
    fn conv_file(&self) -> PathBuf {
        self.data_dir.join("antigravity-conversations.txt")
    }

    /// phase opened this conversation.
    pub(crate) fn note_conversation(&self, id: &str) {
        if !is_id(id) {
            return;
        }
        let _g = self.conv_lock.lock();
        let p = self.conv_file();
        if std::fs::read_to_string(&p).unwrap_or_default().lines().any(|l| l == id) {
            return;
        }
        let _ = std::fs::create_dir_all(&self.data_dir);
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            let _ = writeln!(f, "{id}");
        }
    }

    /// Every conversation phase opened: the noted ones and those in its logs (written down now,
    /// before the logs rotate).
    fn own_conversations(&self) -> HashSet<String> {
        let mut ids: HashSet<String> =
            std::fs::read_to_string(self.conv_file()).unwrap_or_default().lines().filter(|l| is_id(l)).map(String::from).collect();
        if let Some(dir) = cli::shots_dir().and_then(|d| d.parent().map(|p| p.join("logs"))) {
            for n in ["phase.log", "phase.log.1", "phase.log.2"] {
                if let Ok(b) = std::fs::read(dir.join(n)) {
                    for id in ids_in_log(&String::from_utf8_lossy(&b)) {
                        if ids.insert(id.clone()) {
                            self.note_conversation(&id);
                        }
                    }
                }
            }
        }
        ids
    }

    /// What there is to clean (settings → Temizlik).
    pub(crate) fn storage(&self) -> Value {
        let t = agy_base().map(|b| tally(&b, &self.own_conversations())).unwrap_or_default();
        json!({"conversations": t.conversations, "bytes": t.bytes, "keep_days": self.prefs.lock().keep_days})
    }

    /// Delete phase's Antigravity conversations older than `older` (zero = all that are not in
    /// use), with their logs; "clean now" also takes phase's own screenshots and old logs.
    pub(crate) fn storage_clean(&self, older: Duration, now: bool) -> Tally {
        let mut t = Tally::default();
        if let Some(base) = agy_base() {
            let ids = self.own_conversations();
            let open: HashSet<String> = self.warm.lock().open_conversations().into_iter().collect();
            let (done, gone) = clean(&base, &ids, &open, older);
            t = done;
            t.bytes += clean_logs(&base, older);
            // forget the ones that are gone
            let _g = self.conv_lock.lock();
            let gone: HashSet<String> = gone.into_iter().collect();
            let left: Vec<String> = std::fs::read_to_string(self.conv_file())
                .unwrap_or_default()
                .lines()
                .filter(|l| is_id(l) && !gone.contains(*l))
                .map(String::from)
                .collect();
            let _ = std::fs::write(self.conv_file(), left.iter().map(|l| format!("{l}\n")).collect::<String>());
        }
        if now {
            if let Some(shots) = cli::shots_dir() {
                for n in 0..8 {
                    let p = shots.join(format!("screen-{n}.jpg"));
                    if let Ok(m) = std::fs::metadata(&p) {
                        if std::fs::remove_file(&p).is_ok() {
                            t.bytes += m.len();
                        }
                    }
                }
            }
        }
        if t.conversations > 0 || t.bytes > 0 {
            log::info!("cleanup: {} conversations, {} KB removed (older than {} h)", t.conversations, t.bytes / 1024, older.as_secs() / 3600);
        }
        t
    }

    /// The automatic clean-up: old conversations go when nothing is running.
    pub(crate) fn storage_auto(&self) {
        let days: u64 = self.prefs.lock().keep_days.parse().unwrap_or(0);
        if days > 0 && !self.busy() {
            self.storage_clean(Duration::from_secs(days * 86_400), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "11111111-2222-4333-8444-555555555559";
    const B: &str = "22222222-3333-4444-8555-666666666666";
    const MINE: &str = "33333333-4444-4555-8666-777777777777"; // the user's own conversation
    const OPEN: &str = "44444444-5555-4666-8777-888888888888";

    fn put(p: PathBuf, n: usize, days: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, vec![b'x'; n]).unwrap();
        let t = SystemTime::now() - Duration::from_secs(days * 86_400 + 600);
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
    }

    fn store(days: &[(&str, u64)]) -> PathBuf {
        let base = std::env::temp_dir().join(format!("phase-clean-{}", crate::util::short_id()));
        for (id, d) in days {
            put(base.join("conversations").join(format!("{id}.db")), 1000, *d);
            put(base.join("conversations").join(format!("{id}.db-wal")), 0, *d);
            put(base.join("brain").join(id).join(".system_generated/steps/4/media_0.jpg"), 500, *d);
        }
        base
    }

    fn set(v: &[&str]) -> HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_old_conversations_of_phase_go() {
        let base = store(&[(A, 5), (B, 1), (MINE, 40), (OPEN, 9)]);
        let own = set(&[A, B, OPEN]);
        assert_eq!(tally(&base, &own), Tally { conversations: 3, bytes: 4500 });
        let (t, gone) = clean(&base, &own, &set(&[OPEN]), Duration::from_secs(3 * 86_400));
        assert_eq!((t, gone), (Tally { conversations: 1, bytes: 1500 }, vec![A.to_string()]));
        let there = |id: &str| base.join("conversations").join(format!("{id}.db")).exists() && base.join("brain").join(id).exists();
        assert!(!base.join("brain").join(A).exists() && !base.join("conversations").join(format!("{A}.db-wal")).exists());
        assert!(there(B) && there(MINE) && there(OPEN));
        // "clean now": everything of phase's that is not open; still never the user's own
        let (t, _) = clean(&base, &own, &set(&[OPEN]), Duration::ZERO);
        assert_eq!(t.conversations, 1);
        assert!(!there(B) && there(MINE) && there(OPEN));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn a_strange_id_is_never_a_path() {
        for bad in ["", "..", "../../Documents", "11111111-2222-4333-8444-55555555555", "1111111A-2222-4333-8444-555555555559", "11111111/2222-4333-8444-555555555559"] {
            assert!(!is_id(bad), "{bad}");
        }
        assert!(is_id(A));
        let base = store(&[(A, 9)]);
        std::fs::create_dir_all(base.join("keep")).unwrap();
        let (t, _) = clean(&base, &set(&["../keep", "", "."]), &set(&[]), Duration::ZERO);
        assert_eq!(t, Tally::default());
        assert!(base.join("keep").exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn something_just_written_stays() {
        let base = store(&[(A, 0)]);
        std::fs::write(base.join("brain").join(A).join("now.txt"), "x").unwrap();
        assert_eq!(clean(&base, &set(&[A]), &set(&[]), Duration::ZERO).0, Tally::default());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn logs_name_phases_conversations() {
        let l = format!(
            "2026-12-21 INFO phase_engine::connectors::session: antigravity-cli warm#1 event +5 ms: {{\"event\":\"init\",\"conversation_id\":\"{A}\"}}\n\
             2026-12-21 INFO something else \"conversation_id\":\"{MINE}\"\n"
        );
        assert_eq!(ids_in_log(&l), vec![A.to_string()]);
        // only the CLI logs of phase's workspaces
        let base = store(&[]);
        put(base.join("log/cli-1.log"), 10, 5);
        put(base.join("log/cli-2.log"), 10, 5);
        std::fs::write(base.join("log/cli-1.log"), r"I1221 Creating backend workspaceDirs=[C:\Temp\phase-agy-warm-f594d43adc]").unwrap();
        std::fs::write(base.join("log/cli-2.log"), r"I1221 Creating backend workspaceDirs=[D:\kod\proje]").unwrap();
        for n in ["cli-1.log", "cli-2.log"] {
            let t = SystemTime::now() - Duration::from_secs(5 * 86_400);
            std::fs::File::options().write(true).open(base.join("log").join(n)).unwrap().set_modified(t).unwrap();
        }
        assert!(clean_logs(&base, Duration::from_secs(3 * 86_400)) > 0);
        assert!(!base.join("log/cli-1.log").exists() && base.join("log/cli-2.log").exists());
        let _ = std::fs::remove_dir_all(base);
    }
}
