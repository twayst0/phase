//! Connector runs with fake CLIs + the UI's connect button. This binary mutates process env vars
//! (PATH overrides, HOME), so everything runs inside ONE test, sequentially.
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

fn pgrep(pat: &str) -> bool {
    std::process::Command::new("pgrep").args(["-f", pat]).output().map(|o| o.status.success()).unwrap_or(false)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connectors_and_connect_button() {
    if std::process::Command::new("python3").arg("-V").output().is_err() {
        eprintln!("python3 missing: skipped");
        return;
    }
    let root = std::env::temp_dir().join(format!("phase-cenv-{}", std::process::id()));
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fakecli");
    for (f, name) in [("fake_claude.py", "claude"), ("fake_codex.py", "codex")] {
        let dst = bin.join(name);
        std::fs::copy(src.join(f), &dst).unwrap();
        std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::env::set_var("PHASE_CLAUDE_PATH", bin.join("claude"));
    std::env::set_var("PHASE_CODEX_PATH", bin.join("codex"));
    std::env::set_var("PHASE_GEMINI_PATH", "/nonexistent/gemini");
    std::env::set_var("PHASE_AGY_PATH", "/nonexistent/agy");
    std::env::set_var("ANTHROPIC_API_KEY", "sk-test-must-be-hidden");
    std::env::set_var("HOME", &home);
    std::env::set_var("PATH", "/usr/bin:/bin"); // no real CLIs leak in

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
    let av: Vec<(String, bool)> = h["connectors"].as_array().unwrap().iter().map(|c| (c["id"].as_str().unwrap().to_string(), c["available"].as_bool().unwrap())).collect();
    assert_eq!(av, vec![("antigravity-cli".into(), false), ("claude-code".into(), true), ("codex".into(), true), ("gemini-cli".into(), false)]);
    assert_eq!(h["connector"], "claude-code");
    let gem = &h["connectors"][3];
    assert!(gem["detail"].as_str().unwrap().contains("npm install -g @google/gemini-cli"));
    let agy = &h["connectors"][0];
    assert!(agy["detail"].as_str().unwrap().contains("Settings → Agent → Install"), "{agy}");

    // 1) happy path: Claude Code
    let mut rx = e.subscribe();
    assert!(e.handle_ui(json!({"type": "run", "task": "save the file"})).await.is_none());
    assert_eq!(e.hello()["running"], true);
    let (end, seen) = until(&mut rx, "run_end", 20).await;
    assert_eq!(end["status"], "done", "{seen:#?}");
    assert_eq!(end["code"], "done");
    // the task goes out with the screen as it is now (v0.6.7), so the agent can act at once
    let sum = end["summary"].as_str().unwrap();
    assert!(sum.starts_with("Did: save the file\n\n[The screen right now"), "{sum}");
    assert!(sum.contains("[4] button \"Save\""), "{sum}");
    assert_eq!(end["connector"], "claude-code");
    assert_eq!(end["steps"], 1);
    assert!((end["cost"].as_f64().unwrap() - 0.0123).abs() < 1e-9);
    let types: Vec<&str> = seen.iter().map(|v| v["type"].as_str().unwrap()).collect();
    assert_eq!(types.iter().filter(|t| **t == "run_start").count(), 1);
    let rs = seen.iter().find(|v| v["type"] == "run_start").unwrap();
    assert_eq!((rs["connector"].as_str(), rs["kind"].as_str(), rs["label"].as_str()), (Some("claude-code"), Some("mcp"), Some("Claude")));
    assert!(seen.iter().any(|v| v["type"] == "connector_status" && v["state"] == "running"));
    assert!(seen.iter().any(|v| v["type"] == "agent_text" && v["delta"] == true && v["text"] == "On "));
    assert!(seen.iter().any(|v| v["type"] == "agent_text" && v["delta"] == false && v["text"] == "On it"));
    assert!(seen.iter().any(|v| v["type"] == "info" && v["tool"] == "act" && v["text"] == "→ act: click, type"));
    assert!(seen.iter().filter(|v| ["agent_text", "info", "connector_status"].contains(&v["type"].as_str().unwrap())).all(|v| v["connector"] == "claude-code"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(e.hello()["running"], false);

    // 2) not signed in → clear error with the login hint
    let (end, seen) = {
        e.handle_ui(json!({"type": "run", "task": "LOGIN please"})).await;
        until(&mut rx, "run_end", 20).await
    };
    assert_eq!(end["status"], "error");
    assert_eq!(end["code"], "login_required");
    assert!(end["summary"].as_str().unwrap().contains("Claude Code is not signed in"), "{end}");
    assert!(seen.iter().any(|v| v["type"] == "error" && v["code"] == "login_required"));

    // 3) Stop kills the whole process tree
    e.handle_ui(json!({"type": "run", "task": "SLEEP forever"})).await;
    let _ = until(&mut rx, "connector_status", 10).await; // starting
    let _ = until(&mut rx, "info", 10).await; // init line → the script is running
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pgrep("time.sleep\\(60\\)"));
    let t0 = Instant::now();
    e.handle_ui(json!({"type": "stop"})).await;
    let (end, _) = until(&mut rx, "run_end", 10).await;
    assert_eq!((end["status"].as_str(), end["code"].as_str()), (Some("stopped"), Some("stopped_by_user")));
    assert!(t0.elapsed() < Duration::from_secs(5));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pgrep("time.sleep\\(60\\)"), "grandchild survived");

    // 3b) a new instruction while a task runs replaces it at once (v1.0): the old run's end is
    // not shown, and the new task knows what the old one was
    e.handle_ui(json!({"type": "run", "task": "SLEEP forever"})).await;
    let _ = until(&mut rx, "info", 10).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pgrep("time.sleep\\(60\\)"));
    let t0 = Instant::now();
    assert!(e.handle_ui(json!({"type": "run", "task": "save the file instead"})).await.is_none());
    let (sup, _) = until(&mut rx, "run_superseded", 10).await;
    assert_eq!(sup["status"], "stopped");
    let (end, seen) = until(&mut rx, "run_end", 20).await;
    assert_eq!(seen.iter().filter(|v| v["type"] == "run_end").count(), 1, "only the new run ends visibly");
    assert_eq!(end["status"], "done", "{seen:#?}");
    let sum = end["summary"].as_str().unwrap();
    assert!(sum.starts_with("Did: save the file instead"), "{sum}");
    assert!(sum.contains("SLEEP forever") && sum.contains("interrupted"), "{sum}");
    assert!(t0.elapsed() < Duration::from_secs(8));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pgrep("time.sleep\\(60\\)"), "the replaced run's process survived");

    // 4) Codex: old version rejects the optional setting → one retry without it
    assert!(e.handle_ui(json!({"type": "select_connector", "id": "codex"})).await.is_none());
    // ("open notepad" alone would be an instant command and never reach the agent)
    e.handle_ui(json!({"type": "run", "task": "write hello in notepad"})).await;
    let (end, seen) = until(&mut rx, "run_end", 20).await;
    assert_eq!(end["status"], "done", "{seen:#?}");
    assert!(end["summary"].as_str().unwrap().starts_with("Codex finished: write hello in notepad"), "{end}");
    assert!(seen.iter().any(|v| v["type"] == "info" && v["text"] == "→ observe"));

    // 5) the UI's "Connect to Antigravity" button (HOME is a temp dir)
    let cfg = home.join(".gemini/config/mcp_config.json");
    std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    std::fs::write(
        &cfg,
        r#"{"mcpServers": {"colab-mcp": {"command": "colab.exe", "args": []}}}"#,
    )
    .unwrap();
    assert!(e.handle_ui(json!({"type": "connect_client", "client": "antigravity"})).await.is_none());
    let (cr, _) = until(&mut rx, "connect_result", 5).await;
    assert_eq!((cr["ok"].as_bool(), cr["code"].as_str()), (Some(true), Some("connected")), "{cr}");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["phase"], json!({"command": "/opt/phase/phase.exe", "args": ["mcp"]}));
    assert!(v["mcpServers"]["colab-mcp"].is_object());
    let (hello, _) = until(&mut rx, "hello", 5).await;
    let ag = hello["clients"].as_array().unwrap().iter().find(|c| c["id"] == "antigravity").unwrap().clone();
    assert_eq!(ag["configured"], true);
    e.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
