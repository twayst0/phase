//! v1.6: the head start and the open call, with a fake agent that thinks and calls `act` over MCP.
//! Own binary: it changes process env vars.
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
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn drain(rx: &mut broadcast::Receiver<Value>) -> Vec<Value> {
    let mut v = vec![];
    while let Ok(x) = rx.try_recv() {
        v.push(x);
    }
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn the_agent_starts_before_the_last_word() {
    if std::process::Command::new("python3").arg("-V").output().is_err() {
        eprintln!("python3 missing: skipped");
        return;
    }
    let root = std::env::temp_dir().join(format!("phase-early-{}", std::process::id()));
    let (bin, home) = (root.join("bin"), root.join("home"));
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let agy = bin.join("agy");
    std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fakecli/fake_agent.py"), &agy).unwrap();
    std::fs::set_permissions(&agy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (k, v) in [
        ("PHASE_AGY_PATH", agy.to_string_lossy().to_string()),
        ("PHASE_CLAUDE_PATH", "/nonexistent/claude".into()),
        ("PHASE_CODEX_PATH", "/nonexistent/codex".into()),
        ("PHASE_GEMINI_PATH", "/nonexistent/gemini".into()),
        ("HOME", home.to_string_lossy().to_string()),
        ("PATH", "/usr/bin:/bin".into()),
        ("PHASE_HOLD_MS", "2500".into()),
        ("PHASE_FAKE_THINK", "1.0".into()),
        ("PHASE_FAKE_MCP", mcp.local_addr().unwrap().port().to_string()),
    ] {
        std::env::set_var(k, v);
    }
    let desk = phase_engine::fake::desktop();
    let e = Engine::new(EngineOptions {
        backend: desk.clone(),
        overlay: Arc::new(NullOverlay),
        watch: Arc::new(NullWatch),
        exe_path: PathBuf::from("/opt/phase/phase.exe"),
        data_dir: root.join("data"),
        ui_attached: true,
    })
    .unwrap();
    // what `phase.exe mcp` and the app's pipe do
    let e2 = e.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = mcp.accept().await {
            let e = e2.clone();
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let (mut r, w) = s.into_split();
                let mut first = vec![];
                while let Ok(b) = r.read_u8().await {
                    if b == b'\n' {
                        break;
                    }
                    first.push(b);
                }
                let id = String::from_utf8(first).unwrap().trim_start_matches("session=").parse::<u64>().ok();
                assert!(id.is_some(), "the agent knows its session");
                let _ = e.serve_mcp_for(id, r, w).await;
            });
        }
    });
    let log = || -> Vec<Value> { std::fs::read_to_string(home.join("agent.log")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect() };
    let last_task = || log().into_iter().filter(|v| v[1] == "task").last().unwrap();

    e.handle_ui(json!({"type": "get_state", "refresh": true})).await.unwrap();
    e.handle_ui(json!({"type": "warm"})).await;
    wait_for(&e, 15, "spare primed", |w| w["spare"]["primed"] == true).await;
    let mut rx = e.subscribe();

    // 1. it thinks while the last word is being confirmed; nothing shows and nothing happens before
    assert!(e.handle_ui(json!({"type": "prepare"})).await.is_none());
    let p = e.handle_ui(json!({"type": "early", "task": "bana bu sayfayı özetler misin", "start": true})).await.unwrap();
    assert_eq!((p["kind"].as_str(), p["type"].as_str()), (Some("agent"), Some("early_plan")));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let seen = drain(&mut rx);
    assert!(!seen.iter().any(|v| matches!(v["type"].as_str(), Some("run_start" | "action" | "live" | "run_end"))), "{seen:#?}");
    assert_eq!(e.hello()["running"], false);
    let t = Instant::now();
    e.handle_ui(json!({"type": "run", "task": "Bana bu sayfayı özetler misin."})).await;
    let (end, seen) = until(&mut rx, "run_end", 5).await;
    assert_eq!((end["status"].as_str(), end["summary"].as_str()), (Some("done"), Some("Did: bana bu sayfayı özetler misin")), "{seen:#?}");
    assert!(t.elapsed() < Duration::from_millis(800), "its thinking was over already: {:?}", t.elapsed());
    let kinds: Vec<&str> = seen.iter().filter_map(|v| v["type"].as_str()).collect();
    assert!(kinds.iter().position(|k| *k == "run_start") < kinds.iter().position(|k| *k == "action"), "{kinds:?}");
    assert!(kinds.contains(&"live"), "what was kept back is shown: {kinds:?}");

    // 2. the next task is the answer to the call that ended this one
    wait_for(&e, 3, "open call", |w| w["hot"]["open"] == true && w["hot"]["tasks"] == 1).await;
    e.handle_ui(json!({"type": "run", "task": "ikinci sayfayı özetle"})).await;
    let (end, _) = until(&mut rx, "run_end", 5).await;
    assert_eq!(end["summary"], "Did: ikinci sayfayı özetle");
    assert_eq!(last_task()[2], "open", "{:?}", log());

    // 3. half a sentence: the agent is told the rest instead of acting on the half
    wait_for(&e, 3, "open call", |w| w["hot"]["open"] == true).await;
    e.handle_ui(json!({"type": "early", "task": "son mesajı özetle", "start": true})).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    e.handle_ui(json!({"type": "run", "task": "son mesajı özetle sonra bana anlat"})).await;
    let (end, seen) = until(&mut rx, "run_end", 5).await;
    assert_eq!(end["summary"], "Did: son mesajı özetle sonra bana anlat");
    assert_eq!(seen.iter().filter(|v| v["type"] == "action" && v["kind"] == "key").count().max(1), 1, "done once: {seen:#?}");
    assert_eq!(last_task()[2], "grown");

    // 4. no instruction after all: nothing happens, the session is free again
    wait_for(&e, 3, "open call", |w| w["hot"]["open"] == true).await;
    drain(&mut rx);
    e.handle_ui(json!({"type": "early", "task": "bugün hava çok güzel olacak mı sence", "start": true})).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    e.handle_ui(json!({"type": "early_off"})).await;
    wait_for(&e, 5, "free again", |w| w["hot"].is_object()).await;
    assert!(!drain(&mut rx).iter().any(|v| matches!(v["type"].as_str(), Some("run_start" | "run_end" | "action"))));

    // 5. nobody says anything for a while: the turn closes, the next task is a message again
    e.handle_ui(json!({"type": "run", "task": "üçüncü sayfayı özetle"})).await;
    let (end, _) = until(&mut rx, "run_end", 5).await;
    assert_eq!(end["summary"], "Did: üçüncü sayfayı özetle");
    tokio::time::sleep(Duration::from_millis(3300)).await;
    wait_for(&e, 5, "closed", |w| w["hot"].is_object() && w["hot"]["open"] == false).await;
    e.handle_ui(json!({"type": "run", "task": "dördüncü sayfayı özetle"})).await;
    let (end, _) = until(&mut rx, "run_end", 5).await;
    assert_eq!(end["summary"], "Did: dördüncü sayfayı özetle");
    assert_eq!(last_task()[2], "message");

    // 6. the rest of the sentence comes while the agent still thinks: no restart
    wait_for(&e, 15, "a session", |w| w["hot"].is_object() || w["spare"]["primed"] == true).await;
    let sessions = |l: &[Value]| l.iter().map(|v| v[0].to_string()).collect::<std::collections::BTreeSet<_>>().len();
    let n = sessions(&log());
    e.handle_ui(json!({"type": "run", "task": "raporu bulup"})).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    e.handle_ui(json!({"type": "run", "task": "raporu bulup bana özetle", "join": true})).await;
    let (end, seen) = until(&mut rx, "run_end", 6).await;
    assert_eq!((end["status"].as_str(), end["summary"].as_str()), (Some("done"), Some("Did: raporu bulup bana özetle")), "{seen:#?}");
    assert!(!seen.iter().any(|v| v["type"] == "run_superseded"), "{seen:#?}");
    assert!(sessions(&log()) <= n + 1);

    // 7. v1.9: the page it is about comes up while the user is still speaking; the agent gets the
    // task with that page in front of it, and is told what was done
    {
        let mut s = desk.st.lock();
        s.tube = Some(phase_engine::fake::Tube::new(500));
        s.windows = vec![("Hızlı Erişim - Opera".into(), "opera.exe".into())];
        (s.window, s.process) = s.windows[0].clone();
    }
    wait_for(&e, 15, "a session", |w| w["hot"].is_object() || w["spare"]["primed"] == true).await;
    drain(&mut rx);
    let s = "YouTube'da Serap Özkan'ı ara ve çıkan videoları bana özetle";
    let w: Vec<&str> = s.split(' ').collect();
    for n in 1..=w.len() {
        e.handle_ui(json!({"type": "words", "task": w[..n].join(" ")})).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let p = e.handle_ui(json!({"type": "early", "task": s, "start": true})).await.unwrap();
    assert_eq!(p["kind"], "agent");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let went = desk.st.lock().tube.clone().unwrap().went;
    assert_eq!(went.len(), 1, "searched before the sentence was confirmed: {went:?}");
    assert!(!drain(&mut rx).iter().any(|v| matches!(v["type"].as_str(), Some("run_start" | "run_end" | "action"))), "no run yet");
    e.handle_ui(json!({"type": "run", "task": s})).await;
    let (end, seen) = until(&mut rx, "run_end", 8).await;
    let kinds: Vec<String> = seen.iter().map(|v| format!("{}{}", v["type"].as_str().unwrap_or(""), v["result"])).collect();
    assert_eq!((end["status"].as_str(), end["summary"].as_str()), (Some("done"), Some(format!("Did: {s}").as_str())), "{kinds:?}");
    let t = last_task();
    assert!(t[4].as_str().unwrap().contains("youtube.com/results?search_query"), "{t}");
    assert!(t[5].as_str().unwrap().starts_with("(5) serap özkan - YouTube"), "{t}");
    assert_eq!(desk.st.lock().tube.clone().unwrap().went.len(), 1, "not searched for twice");
    e.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
