//! Warm Antigravity sessions with a fake `agy` (v1.0): the spare starts, the user's intent
//! primes it, the task goes in as a short message, and a new spare follows. Own binary: it
//! changes process env vars.
#![cfg(unix)]

use phase_engine::{Engine, EngineOptions};
use phase_types::{NullOverlay, NullWatch};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

async fn until(rx: &mut broadcast::Receiver<Value>, ty: &str, secs: u64) -> (Value, Vec<Value>) {
    let mut seen = vec![];
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let v = tokio::time::timeout(left, rx.recv()).await.unwrap_or_else(|_| panic!("timeout waiting for {ty}: {seen:#?}")).unwrap();
        seen.push(v.clone());
        if v["type"] == ty {
            return (v, seen);
        }
    }
}

async fn wait_for(e: &Engine, secs: u64, what: &str, f: impl Fn(&Value) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let h = e.hello();
        if f(&h["warm"]) {
            return;
        }
        assert!(Instant::now() < end, "{what}: {}", h["warm"]);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_antigravity_sessions() {
    if std::process::Command::new("python3").arg("-V").output().is_err() {
        eprintln!("python3 missing: skipped");
        return;
    }
    let root = std::env::temp_dir().join(format!("phase-senv-{}", std::process::id()));
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fakecli/fake_agy.py");
    let agy = bin.join("agy");
    std::fs::copy(src, &agy).unwrap();
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("PHASE_AGY_PATH", &agy);
    std::env::set_var("PHASE_CLAUDE_PATH", "/nonexistent/claude");
    std::env::set_var("PHASE_CODEX_PATH", "/nonexistent/codex");
    std::env::set_var("PHASE_GEMINI_PATH", "/nonexistent/gemini");
    std::env::set_var("HOME", &home);
    std::env::set_var("PATH", "/usr/bin:/bin");

    let e = Engine::new(EngineOptions {
        backend: phase_engine::fake::backend(),
        overlay: Arc::new(NullOverlay),
        watch: Arc::new(NullWatch),
        exe_path: PathBuf::from("/opt/phase/phase.exe"),
        data_dir: root.join("data"),
        ui_attached: true,
    })
    .unwrap();
    let h = e.handle_ui(json!({"type": "get_state", "refresh": true})).await.unwrap();
    assert_eq!(h["connector"], "antigravity-cli");

    // a spare starts and primes itself right away (agy's slow start-up out of the user's way)
    assert!(e.handle_ui(json!({"type": "warm"})).await.is_none());
    wait_for(&e, 15, "spare primed", |w| w["spare"]["primed"] == true).await;

    let mut rx = e.subscribe();
    let t0 = Instant::now();
    assert!(e.handle_ui(json!({"type": "run", "task": "do the thing"})).await.is_none());
    let (end, seen) = until(&mut rx, "run_end", 15).await;
    assert_eq!(end["status"], "done", "{seen:#?}");
    assert_eq!(end["summary"], "Did: do the thing [primed]");
    assert!(t0.elapsed() < Duration::from_secs(3), "a warm task starts at once: {:?}", t0.elapsed());
    assert!(seen.iter().any(|v| v["type"] == "connector_status" && v["detail"].as_str().unwrap_or("").starts_with("warm #")), "{seen:#?}");

    // its process stays: the next task goes into the same conversation (no start-up, context kept)
    wait_for(&e, 10, "hot session", |w| w["hot"]["tasks"] == 1).await;
    e.handle_ui(json!({"type": "run", "task": "and another one"})).await;
    let (end, seen) = until(&mut rx, "run_end", 15).await;
    assert_eq!(end["status"], "done", "{seen:#?}");
    assert_eq!(end["summary"], "Did: and another one [hot]");
    assert!(seen.iter().any(|v| v["type"] == "connector_status" && v["detail"].as_str().unwrap_or("").starts_with("hot #")), "{seen:#?}");
    // and a primed spare stands by for an interruption
    wait_for(&e, 15, "next spare", |w| w["spare"]["primed"] == true && w["hot"]["tasks"] == 2).await;

    // v1.3 clean-up: phase counts the conversations it opened, never the user's own; the two
    // that are open right now stay
    let base = home.join(".gemini/antigravity-cli");
    let mine = base.join("conversations/33333333-4444-4555-8666-777777777777.db");
    std::fs::write(&mine, b"the user's own").unwrap();
    std::fs::File::options().write(true).open(&mine).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(9 * 86_400)).unwrap();
    e.handle_ui(json!({"type": "storage"})).await;
    let (st, _) = until(&mut rx, "storage", 10).await;
    assert_eq!((st["conversations"].as_u64(), st["bytes"].as_u64()), (Some(2), Some(11_400)), "{st}");
    e.handle_ui(json!({"type": "storage_clean"})).await;
    let (st, _) = until(&mut rx, "storage", 10).await;
    assert_eq!((st["removed"]["conversations"].as_u64(), st["conversations"].as_u64()), (Some(0), Some(2)), "{st}");

    // phase 1: a game is not over because the agent falls silent or its process dies: it is sent on,
    // and a fresh one goes on where the first was cut off
    e.handle_ui(json!({"type": "run", "task": "play chess and die"})).await;
    let (end, seen) = until(&mut rx, "run_end", 60).await;
    let turns = std::fs::read_to_string(home.join("turns.txt")).unwrap();
    let t: Vec<&str> = turns.lines().collect();
    assert_eq!(&t[..3], ["dies", "goes on", "sent on"], "{seen:#?}");
    assert!(t.iter().filter(|x| **x == "goes on").count() <= 3 && t.len() < 20, "it does not go round in circles for ever: {t:?}");
    assert_eq!(seen.iter().filter(|v| v["type"] == "run_start").count(), 1, "one task for the user");
    assert_eq!(end["status"], "done", "{end}");
    wait_for(&e, 15, "a spare after it", |w| w["spare"]["primed"] == true).await;

    // turned off in the settings: no spare, one-shot runs (the fake rejects one-shot argv)
    e.handle_ui(json!({"type": "settings", "values": {"agent.warm": false}})).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(e.hello()["warm"]["spare"].is_null() && e.hello()["warm"]["hot"].is_null());
    // closed now: they go; the user's own conversation is still there
    e.handle_ui(json!({"type": "storage_clean"})).await;
    let (st, _) = until(&mut rx, "storage", 10).await;
    assert!(st["removed"]["conversations"].as_u64() >= Some(2) && st["conversations"].as_u64() == Some(0), "{st}");
    assert_eq!(std::fs::read_dir(base.join("conversations")).unwrap().count(), 1);
    assert!(mine.exists() && std::fs::read_dir(base.join("brain")).unwrap().count() == 0);
    e.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
