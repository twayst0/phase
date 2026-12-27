//! End-to-end tests on the simulated desktop: MCP over an in-memory pipe, WS commands,
//! confirmations, interruption, dodging, text-view parity with the v0.3 Python engine, latency.

use phase_engine::elements::{find_elements, format_element, format_snapshot, CoordSpace, Snap};
use phase_engine::fake::FakeDesktop;
use phase_engine::{mcp, Engine, EngineOptions};
use phase_types::{Element, NullOverlay, NullWatch, Rect, Snapshot, WindowInfo};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::broadcast;

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("phase-test-{tag}-{}-{}", std::process::id(), phase_engine::util::short_id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The agents installed on this computer must not hear of a test: they would work on its real screen.
fn no_real_agents() {
    for k in ["PHASE_AGY_PATH", "PHASE_CLAUDE_PATH", "PHASE_CODEX_PATH", "PHASE_GEMINI_PATH"] {
        std::env::set_var(k, "none");
    }
}

fn engine(ui: bool) -> (Arc<Engine>, Arc<FakeDesktop>) {
    no_real_agents();
    let fake = phase_engine::fake::desktop();
    let e = Engine::new(EngineOptions {
        backend: fake.clone(),
        overlay: Arc::new(NullOverlay),
        watch: Arc::new(NullWatch),
        exe_path: PathBuf::from("/opt/phase/phase.exe"),
        data_dir: tmpdir("data"),
        ui_attached: ui,
    })
    .unwrap();
    (e, fake)
}

struct Client {
    w: tokio::io::WriteHalf<DuplexStream>,
    r: Lines<BufReader<tokio::io::ReadHalf<DuplexStream>>>,
    id: i64,
}

impl Client {
    fn start(e: &Arc<Engine>) -> Client {
        let (a, b) = tokio::io::duplex(1 << 22);
        let (sr, sw) = tokio::io::split(b);
        let e2 = e.clone();
        tokio::spawn(async move {
            e2.serve_mcp(sr, sw).await.unwrap();
        });
        let (cr, cw) = tokio::io::split(a);
        Client { w: cw, r: BufReader::new(cr).lines(), id: 0 }
    }
    async fn send(&mut self, v: Value) {
        self.w.write_all(format!("{v}\n").as_bytes()).await.unwrap();
    }
    async fn call(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(20), self.r.next_line()).await.unwrap().unwrap().unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            if v["id"] == json!(id) {
                return v;
            }
        }
    }
    async fn tool(&mut self, name: &str, args: Value) -> Value {
        let r = self.call("tools/call", json!({"name": name, "arguments": args})).await;
        r["result"].clone()
    }
}

fn texts(res: &Value) -> String {
    res["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n")
}
fn has_image(res: &Value) -> bool {
    res["content"].as_array().unwrap().iter().any(|c| c["type"] == "image" && c["mimeType"] == "image/jpeg")
}

async fn drain(rx: &mut broadcast::Receiver<Value>) -> Vec<Value> {
    let mut out = vec![];
    while let Ok(Ok(v)) = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await {
        out.push(v);
    }
    out
}

async fn wait_for(rx: &mut broadcast::Receiver<Value>, ty: &str, secs: u64) -> (Value, Vec<Value>) {
    let mut seen = vec![];
    let end = Instant::now() + Duration::from_secs(secs);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let v = tokio::time::timeout(left, rx.recv()).await.unwrap_or_else(|_| panic!("timeout waiting for {ty}; saw {seen:?}")).unwrap();
        seen.push(v.clone());
        if v["type"] == ty {
            return (v, seen);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_end_to_end_over_a_pipe() {
    let (e, fake) = engine(true);
    let mut rx = e.subscribe();
    let mut c = Client::start(&e);
    let init = c.call("initialize", json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "phase");
    assert!(init["result"]["instructions"].as_str().unwrap().contains("observe"));
    c.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(c.call("ping", json!({})).await["result"], json!({}));

    // tools/list: Gemini-safe schemas, no outputSchema
    let tools = c.call("tools/list", json!({})).await["result"]["tools"].clone();
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["observe", "act", "screenshot", "find", "windows", "highlight", "status", "recall", "remember"]);
    let mut problems = vec![];
    for t in tools.as_array().unwrap() {
        assert!(t.get("outputSchema").is_none());
        mcp::lint_schema(&t["inputSchema"], t["name"].as_str().unwrap(), &mut problems);
        assert_eq!(t["annotations"]["destructiveHint"], false);
    }
    assert!(problems.is_empty(), "{problems:?}");

    // observe: text + numbered screenshot
    let obs = c.tool("observe", json!({})).await;
    let t = texts(&obs);
    assert!(t.starts_with("Active window: Untitled - Notepad (notepad.exe)"), "{t}");
    assert!(t.contains("edit \"Text editor\" FOCUSED"), "{t}");
    assert!(t.contains("button \"Save\""));
    assert!(has_image(&obs));
    let ev = drain(&mut rx).await;
    assert!(ev.iter().any(|v| v["type"] == "observation" && v["thumb"].as_str().map(|s| s.len() > 100).unwrap_or(false)));
    // external session starts with the FIRST tool call (so the shell can hide the bar before the capture)
    let types0: Vec<&str> = ev.iter().map(|v| v["type"].as_str().unwrap()).collect();
    let rs0 = types0.iter().position(|t| *t == "run_start").expect("run_start on first observe");
    let ob0 = types0.iter().position(|t| *t == "observation").expect("observation");
    assert!(rs0 < ob0, "{types0:?}");
    assert_eq!(e.hello()["running"], true);

    // act: click the editor (by id), type, ctrl+s — returns the new view in the same response
    let editor_id = t.lines().find(|l| l.starts_with('[') && l.contains("\"Text editor\"")).unwrap()[1..].split(']').next().unwrap().to_string();
    let r = c
        .tool("act", json!({"actions": [
            {"type": "click", "id": editor_id.parse::<i64>().unwrap()},
            {"type": "type", "text": "hello phase"},
            {"type": "key", "keys": "ctrl+s"}]}))
        .await;
    let rt = texts(&r);
    assert!(rt.starts_with("1. click: ok"), "{rt}");
    assert!(rt.contains("2. type: ok\n3. key: ok"), "{rt}");
    assert!(rt.contains("value='hello phase'"), "{rt}");
    let s = fake.state();
    assert_eq!((s.text.as_str(), s.saved), ("hello phase", true));
    // same external session continues: actions, no second run_start
    let ev = drain(&mut rx).await;
    let types: Vec<&str> = ev.iter().map(|v| v["type"].as_str().unwrap()).collect();
    assert!(!types.contains(&"run_start"), "{types:?}");
    assert!(types.contains(&"action"), "{types:?}");
    let a0 = ev.iter().find(|v| v["type"] == "action").unwrap();
    assert_eq!(a0["label"], "Click · Text editor");
    assert_eq!(a0["kind"], "click");
    assert_eq!(e.hello()["running"], true);

    // lenient input: a JSON string, a single object; unknown ids; screenshot; find; windows; status
    let r = texts(&c.tool("act", json!({"actions": "[{\"type\":\"press\",\"key\":\"Return\"}]", "observe_after": false})).await);
    assert!(r.starts_with("1. press: ok"), "{r}");
    let r = texts(&c.tool("act", json!({"actions": {"type": "click", "id": 999}, "observe_after": false})).await);
    assert!(r.contains("1. click: ERROR — element id 999 is not in the current element list"), "{r}");
    let sc = c.tool("screenshot", json!({})).await;
    assert!(texts(&sc).starts_with("1280x720") && has_image(&sc));
    let f = texts(&c.tool("find", json!({"query": "save"})).await);
    assert!(f.contains("button \"Save\""), "{f}");
    let f = texts(&c.tool("find", json!({"query": "zzz"})).await);
    assert_eq!(f, "No element matches 'zzz' in 'Untitled - Notepad' (UI Automation and on-screen text).");
    let w = texts(&c.tool("windows", json!({})).await);
    assert!(w.starts_with("Active: Untitled - Notepad\n- Untitled - Notepad (notepad.exe)"), "{w}");
    assert_eq!(texts(&c.tool("status", json!({})).await), "idle");
    assert!(texts(&c.tool("status", json!({"verbose": true})).await).contains("backend: fake · capture: fake"));
    assert_eq!(texts(&c.tool("highlight", json!({"label": "here"})).await), "Give id or x,y.");
    assert_eq!(texts(&c.tool("highlight", json!({"label": "here", "x": 10, "y": 10})).await), "1. highlight: ok");
    let bad = c.call("tools/call", json!({"name": "nope", "arguments": {}})).await;
    assert_eq!(bad["error"]["code"], -32602);
    let bad = c.call("frobnicate", json!({})).await;
    assert_eq!(bad["error"]["code"], -32601);
    assert_eq!(c.call("prompts/list", json!({})).await["result"]["prompts"], json!([]));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unchanged_view_is_not_resent_and_big_change_skips() {
    let (e, fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({"protocolVersion": "2025-06-18"})).await;
    c.tool("observe", json!({})).await;
    // a wait does not change the screen → act's view says "unchanged" and carries no image
    let r = c.tool("act", json!({"actions": [{"type": "wait", "ms": 10}]})).await;
    assert!(texts(&r).contains("(Screen unchanged since the last view.)"), "{}", texts(&r));
    assert!(!has_image(&r));
    // open the Start menu (big change) → the following id-targeted click is skipped
    let r = texts(&c.tool("act", json!({"actions": [{"type": "key", "keys": "win"}, {"type": "click", "id": 1}], "observe_after": false})).await);
    assert!(r.contains("1. key: ok screen changed"), "{r}");
    assert!(r.contains("2. click: skipped (screen changed a lot; re-plan using the fresh view)"), "{r}");
    assert!(fake.state().start_open);
    // launch via Start menu search
    fake.key_combo_test("escape");
    let r = texts(&c.tool("act", json!({"actions": [{"type": "launch", "app": "calculator"}], "observe_after": false})).await);
    assert!(r.starts_with("1. launch: ok"), "{r}");
    assert_eq!(fake.state().process, "calculator.exe");
}

trait KeyTest {
    fn key_combo_test(&self, k: &str);
}
impl KeyTest for FakeDesktop {
    fn key_combo_test(&self, k: &str) {
        phase_types::Backend::key_combo(self, k).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn risky_click_asks_the_ui_and_respects_the_answer() {
    let (e, fake) = engine(true);
    let mut rx = e.subscribe();
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    let t = texts(&c.tool("observe", json!({"mode": "text"})).await);
    let send_id: i64 = t.lines().find(|l| l.contains("\"Send\"")).unwrap()[1..].split(']').next().unwrap().parse().unwrap();

    // deny
    let e2 = e.clone();
    let mut rx2 = e.subscribe();
    let denier = tokio::spawn(async move {
        let (req, _) = wait_for(&mut rx2, "confirm_request", 10).await;
        assert!(req["label"].as_str().unwrap().contains("“Send”"), "{req}");
        e2.handle_ui(json!({"type": "confirm_reply", "id": req["id"], "allow": false})).await;
    });
    let r = texts(&c.tool("act", json!({"actions": [{"type": "click", "id": send_id}, {"type": "key", "keys": "a"}], "observe_after": false})).await);
    denier.await.unwrap();
    assert!(r.contains("1. click: DENIED — user denied: the 'Send' button may do something irreversible"), "{r}");
    assert!(r.contains("2. key: skipped (user denied a previous action)"), "{r}");
    assert!(!fake.state().sent);

    // allow + always → second click needs no confirmation
    let e3 = e.clone();
    let mut rx3 = e.subscribe();
    let allower = tokio::spawn(async move {
        let (req, _) = wait_for(&mut rx3, "confirm_request", 10).await;
        e3.handle_ui(json!({"type": "confirm_reply", "id": req["id"], "allow": true, "always": true})).await;
    });
    let r = texts(&c.tool("act", json!({"actions": [{"type": "click", "id": send_id}], "observe_after": false})).await);
    allower.await.unwrap();
    assert!(r.starts_with("1. click: ok"), "{r}");
    assert!(fake.state().sent);
    drain(&mut rx).await;
    let r = texts(&c.tool("act", json!({"actions": [{"type": "click", "id": send_id}], "observe_after": false})).await);
    assert!(r.starts_with("1. click: ok"));
    assert!(!drain(&mut rx).await.iter().any(|v| v["type"] == "confirm_request"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_confirm_uses_the_message_box() {
    let (e, fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    c.tool("observe", json!({"mode": "text"})).await;
    let r = texts(&c.tool("act", json!({"actions": [{"type": "type", "text": "rm -rf /"}], "observe_after": false})).await);
    assert!(r.contains("DENIED — user denied: dangerous command pattern"), "{r}");
    assert!(fake.log.lock().iter().any(|l| l.starts_with("confirm_box")));
    fake.auto_confirm.store(true, std::sync::atomic::Ordering::SeqCst);
    let r = texts(&c.tool("act", json!({"actions": [{"type": "type", "text": "rm -rf /"}], "observe_after": false})).await);
    assert!(r.starts_with("1. type: ok"), "{r}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn esc_stops_a_batch_and_next_act_asks_first() {
    let (e, _fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    let e2 = e.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        e2.stop("Esc");
    });
    let t0 = Instant::now();
    let r = texts(&c.tool("act", json!({"actions": [{"type": "wait", "ms": 3000}, {"type": "key", "keys": "a"}]})).await);
    assert!(t0.elapsed() < Duration::from_millis(1500));
    assert!(r.contains("STOPPED by the user (Esc)"), "{r}");
    // stopped: the next act needs the user's OK (message box answers "no" by default)
    let r = texts(&c.tool("act", json!({"actions": [{"type": "key", "keys": "a"}]})).await);
    assert!(r.starts_with("The user has control (Esc) and did not allow continuing."), "{r}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bar_dodges_the_click_point() {
    let (e, fake) = engine(true);
    // v0.6.2: the bar window is tall (fixed size) and clipped to its visible part by a region
    fake.add_window_rect(77, Rect::new(500, -400, 440, 720));
    fake.set_window_region(77, Rect::new(0, 532, 440, 188)); // on screen: 500..940 × 132..320
    e.set_ui_window(77);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    let moves = || fake.log.lock().iter().filter(|l| l.starts_with("move_window 77")).cloned().collect::<Vec<_>>();
    // a click in the clipped-away (transparent) part of the window: no dodge
    let r = texts(&c.tool("act", json!({"actions": [{"type": "click", "x": 560, "y": 60}], "observe_after": false})).await);
    assert!(r.starts_with("1. click: ok"));
    assert!(moves().is_empty(), "{:?}", moves());
    // a click on the visible bar: it glides sideways (same height) in several small steps
    let r = texts(&c.tool("act", json!({"actions": [{"type": "click", "x": 560, "y": 200}], "observe_after": false})).await);
    assert!(r.starts_with("1. click: ok"));
    let moved = moves();
    assert_eq!(moved.len(), 7, "{moved:?}");
    assert_eq!(moved.last().unwrap(), "move_window 77 22,-400", "{moved:?}");
    assert!(moved.iter().all(|m| m.ends_with(",-400")), "stays at the same height: {moved:?}");
    // back home after the batch (idle → 4 s), gliding again
    tokio::time::sleep(Duration::from_millis(4800)).await;
    let back = moves();
    assert_eq!(back.len(), 14, "{back:?}");
    assert_eq!(back.last().unwrap(), "move_window 77 500,-400", "{back:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ws_commands_settings_hello_and_codes() {
    let (e, _fake) = engine(true);
    let mut rx = e.subscribe();
    let h = e.hello();
    assert_eq!(h["type"], "hello");
    assert_eq!(h["version"], phase_engine::VERSION);
    assert_eq!(h["mcp_command"], "\"/opt/phase/phase.exe\" mcp");
    let ids: Vec<&str> = h["connectors"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["antigravity-cli", "claude-code", "codex", "gemini-cli"]);
    for c in h["connectors"].as_array().unwrap() {
        let keys: Vec<&str> = c.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        assert_eq!(keys.len(), 6, "{keys:?}");
    }
    assert_eq!(h["clients"].as_array().unwrap().len(), 7);
    assert_eq!(h["running"], false);
    e.set_app_info(json!({"hotkey": "ctrl+shift+space", "os_build": 19045, "shell": true}));
    assert_eq!(e.hello()["hotkey"], "ctrl+shift+space");
    assert_eq!(e.hello()["shell"], true);

    let r = e.handle_ui(json!({"type": "settings", "values": {"ui.motion": "max", "ui.lang": "tr", "safety.level": "bad"}})).await.unwrap();
    assert_eq!((r["type"].as_str(), r["code"].as_str(), r["text"].as_str()), (Some("info"), Some("settings_saved"), Some("Settings saved.")));
    let ev = drain(&mut rx).await;
    let hello = ev.iter().find(|v| v["type"] == "hello").unwrap();
    assert_eq!(hello["settings"]["ui.motion"], "max");
    assert_eq!(hello["settings"]["safety.level"], "balanced");
    assert!(e.handle_ui(json!({"type": "run", "task": "  "})).await.unwrap()["code"] == "no_task");
    let r = e.handle_ui(json!({"type": "run", "task": "x", "connector": "api:anthropic"})).await.unwrap();
    assert_eq!(r["code"], "connector_unavailable");
    assert!(r["message"].as_str().unwrap().is_ascii(), "English only");
    let r = e.handle_ui(json!({"type": "select_connector", "id": "nope"})).await.unwrap();
    assert_eq!(r["code"], "unknown_connector");
    assert!(e.handle_ui(json!({"type": "select_connector", "id": "codex"})).await.is_none());
    assert_eq!(e.hello()["connector"], "codex");
    let st = e.handle_ui(json!({"type": "get_state"})).await.unwrap();
    assert_eq!(st["settings"]["agent.connector"], "codex");
    let r = e.handle_ui(json!({"type": "connect_client", "client": "bogus"})).await;
    assert!(r.is_none());
    let ev = drain(&mut rx).await;
    let cr = ev.iter().find(|v| v["type"] == "connect_result").unwrap();
    assert_eq!((cr["ok"].as_bool(), cr["code"].as_str()), (Some(false), Some("unknown_client")));
    assert!(!cr["detail"].as_str().unwrap().contains('\n'));
}

fn platform_snapshot(raw: &Value) -> Snapshot {
    let els: Vec<Element> = raw
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let r = r.as_array().unwrap();
            let rect = r[3].as_array().unwrap();
            Element {
                id: (i + 1) as u32,
                role: r[0].as_str().unwrap().into(),
                name: r[2].as_str().unwrap().into(),
                value: r[4].as_str().unwrap().into(),
                rect: Rect::new(rect[0].as_i64().unwrap() as i32, rect[1].as_i64().unwrap() as i32, rect[2].as_i64().unwrap() as i32, rect[3].as_i64().unwrap() as i32),
                enabled: r[5].as_bool().unwrap(),
                focused: r[6].as_bool().unwrap(),
                is_password: r[7].as_bool().unwrap(),
                automation_id: r[8].as_str().unwrap().into(),
                window: String::new(),
            }
        })
        .collect();
    Snapshot {
        active_window: "Adsız - Not Defteri  — çok   boşluklu".into(),
        active_process: "notepad.exe".into(),
        active_hwnd: 1,
        focused: None,
        elements: els,
        windows: vec![
            WindowInfo { title: "Adsız - Not Defteri".into(), process: "notepad.exe".into(), ..Default::default() },
            WindowInfo { title: "Gelen Kutusu - Posta".into(), process: "olk.exe".into(), minimized: true, ..Default::default() },
        ],
        screen: (1920, 1080),
        uia_ms: 0,
    }
}

#[test]
fn text_view_matches_the_python_engine() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("raw.json")).unwrap()).unwrap();
    for (sw, sh) in [(1920u32, 1080u32), (2560, 1440), (1366, 768)] {
        let snap = Snap::from_platform(&platform_snapshot(&raw), Rect::new(0, 0, sw as i32, sh as i32), 120);
        let space = CoordSpace::for_screen(sw, sh, 1280);
        let got = format_snapshot(&snap, &space, true);
        let want = std::fs::read_to_string(dir.join(format!("snapshot_{sw}x{sh}.txt"))).unwrap();
        assert_eq!(got, want, "format_snapshot differs for {sw}x{sh}");
        let hits = find_elements(&snap.elements, "kaydet dosya", 10);
        let got = hits.iter().map(|e| format_element(e, &space)).collect::<Vec<_>>().join("\n");
        let want = std::fs::read_to_string(dir.join(format!("find_{sw}x{sh}.txt"))).unwrap();
        assert_eq!(got, want, "find differs for {sw}x{sh}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn latency_on_the_fake_desktop() {
    let (e, _fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    c.tool("observe", json!({})).await; // warm
    let med = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[v.len() / 2]
    };
    let mut t_obs_h = vec![];
    let mut t_obs_t = vec![];
    let mut t_act = vec![];
    let mut t_rt = vec![];
    for _ in 0..15 {
        let t = Instant::now();
        c.tool("observe", json!({})).await;
        t_obs_h.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        c.tool("observe", json!({"mode": "text"})).await;
        t_obs_t.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        c.tool("act", json!({"actions": [{"type": "move", "x": 5, "y": 5}], "observe_after": false})).await;
        t_act.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        c.tool("status", json!({})).await;
        t_rt.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let (a, b, cc, d) = (med(t_obs_h), med(t_obs_t), med(t_act), med(t_rt));
    eprintln!("LATENCY observe hybrid {a:.1} ms · observe text {b:.1} ms · act(move, incl. settle quiet 120 ms) {cc:.1} ms · status round-trip {d:.2} ms");
    assert!(d < 20.0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uia_failure_is_explained_in_the_view() {
    struct NoUia(Arc<FakeDesktop>);
    impl phase_types::Backend for NoUia {
        fn name(&self) -> &'static str { "windows" }
        fn capture_kind(&self) -> &'static str { "gdi" }
        fn screen_size(&self) -> (u32, u32) { self.0.screen_size() }
        fn scale_factor(&self) -> f64 { 1.0 }
        fn capture(&self) -> anyhow::Result<phase_types::Frame> { self.0.capture() }
        fn snapshot(&self, _: usize) -> anyhow::Result<Snapshot> {
            let mut s = self.0.snapshot(0)?;
            s.elements.clear();
            s.focused = None;
            Ok(s)
        }
        fn cursor_pos(&self) -> (i32, i32) { (0, 0) }
        fn mouse_move(&self, x: i32, y: i32) -> anyhow::Result<()> { self.0.mouse_move(x, y) }
        fn click(&self, x: i32, y: i32, b: phase_types::MouseButton, c: u32) -> anyhow::Result<()> { self.0.click(x, y, b, c) }
        fn mouse_down(&self, b: phase_types::MouseButton) -> anyhow::Result<()> { self.0.mouse_down(b) }
        fn mouse_up(&self, b: phase_types::MouseButton) -> anyhow::Result<()> { self.0.mouse_up(b) }
        fn scroll(&self, x: i32, y: i32, dx: i32, dy: i32) -> anyhow::Result<()> { self.0.scroll(x, y, dx, dy) }
        fn key_combo(&self, k: &str) -> anyhow::Result<()> { self.0.key_combo(k) }
        fn type_text(&self, t: &str, m: phase_types::TypeMode) -> anyhow::Result<()> { self.0.type_text(t, m) }
        fn release_modifiers(&self) {}
        fn focus_window(&self, q: &str) -> anyhow::Result<Option<WindowInfo>> { self.0.focus_window(q) }
        fn shell_open(&self, t: &str) -> anyhow::Result<()> { self.0.shell_open(t) }
        fn set_excluded_hwnds(&self, h: &[isize]) { self.0.set_excluded_hwnds(h) }
        fn window_rect(&self, h: isize) -> Option<Rect> { self.0.window_rect(h) }
        fn move_window(&self, h: isize, x: i32, y: i32) -> anyhow::Result<()> { self.0.move_window(h, x, y) }
        fn work_area(&self, x: i32, y: i32) -> Rect { self.0.work_area(x, y) }
        fn confirm_box(&self, a: &str, b: &str, c: u32) -> bool { self.0.confirm_box(a, b, c) }
    }

    let e = Engine::new(EngineOptions {
        backend: Arc::new(NoUia(phase_engine::fake::desktop())),
        overlay: Arc::new(NullOverlay),
        watch: Arc::new(NullWatch),
        exe_path: PathBuf::from("/opt/phase/phase.exe"),
        data_dir: tmpdir("nouia"),
        ui_attached: false,
    })
    .unwrap();
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    let r = c.tool("observe", json!({})).await;
    let t = texts(&r);
    assert!(t.contains("(UI tree unavailable: UI Automation returned no elements; target by x,y; use the screenshot)"), "{t}");
    assert!(has_image(&r));
}

/// v0.6: the full human-like action set end to end on the fake desktop (real-mouse path, lock,
/// modifiers, hold, drag, scroll units, human typing, clipboard, window ops, wait-for, trace).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn v06_human_control_end_to_end() {
    let (e, fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
    let act = |actions: Value| json!({"actions": actions, "observe_after": false, "trace": true});
    // v1.0 default: the agent has its own cursor — the real mouse does not glide, the click
    // still lands after the agent cursor's glide + lock
    fake.log.lock().clear();
    let t0 = Instant::now();
    let r = c.tool("act", act(json!([{"type": "click", "x": 300, "y": 300}]))).await;
    assert!(texts(&r).contains("1. click: ok"));
    let log = fake.log.lock().clone();
    assert_eq!(log.iter().filter(|l| l.starts_with("move ")).count(), 0, "ghost: no real-mouse path: {log:?}");
    assert!(log.iter().any(|l| l.starts_with("click ")), "{log:?}");
    assert!(t0.elapsed() >= Duration::from_millis(120), "the agent cursor still glides");
    // human preset with the real mouse: it travels along a curve before the click lands
    assert!(e.handle_ui(json!({"type": "settings", "values": {"input.ghost": false}})).await.is_some());
    fake.log.lock().clear();
    let t0 = Instant::now();
    let r = c.tool("act", act(json!([{"type": "click", "x": 100, "y": 100, "modifiers": ["ctrl"]}]))).await;
    let txt = texts(&r);
    assert!(txt.contains("1. click: ok"), "{txt}");
    assert!(txt.contains("TRACE [{"), "{txt}");
    let log = fake.log.lock().clone();
    let moves = log.iter().filter(|l| l.starts_with("move ")).count();
    assert!(moves >= 8, "real mouse path has intermediate points: {log:?}");
    let kd = log.iter().position(|l| l == "keydown ctrl").expect("ctrl down");
    let ck = log.iter().position(|l| l.starts_with("click ")).expect("click");
    let ku = log.iter().position(|l| l == "keyup ctrl").expect("ctrl up");
    assert!(kd < ck && ck < ku, "{log:?}");
    assert!(t0.elapsed() >= Duration::from_millis(120 + 60), "glide + lock took time");
    let trace: Value = serde_json::from_str(txt.split("TRACE ").nth(1).unwrap().trim()).unwrap();
    assert!(trace[0]["glide"].as_u64().unwrap() >= 120 && trace[0]["lock"].as_u64().unwrap() == 60, "{trace}");

    // press-hold, drag-select with shift, scroll lines + pages, human typing, clipboard, windows
    fake.log.lock().clear();
    let r = c
        .tool(
            "act",
            act(json!([
                {"type": "press_hold", "x": 50, "y": 60, "hold_ms": 120},
                {"type": "drag", "x": 10, "y": 10, "to_x": 300, "to_y": 12, "modifiers": "shift"},
                {"type": "scroll", "x": 200, "y": 200, "direction": "down", "amount": 3, "unit": "lines"},
                {"type": "scroll", "direction": "left", "amount": 2},
                {"type": "type", "text": "Çağrı", "mode": "human"},
                {"type": "clipboard", "op": "set", "text": "ışık"},
                {"type": "clipboard"},
                {"type": "maximize", "window": "Notepad"},
                {"type": "window", "op": "focus", "pid": 2},
                {"type": "wait", "until": "text", "text": "Mail", "ms": 2000},
                {"type": "key", "keys": "alt+tab"},
                {"type": "key", "keys": "volumeup", "repeat": 2}
            ])),
        )
        .await;
    let txt = texts(&r);
    for i in 1..=12 {
        assert!(txt.contains(&format!("{i}. ")) && !txt.contains(&format!("{i}. ERROR")), "{txt}");
    }
    assert!(txt.contains("clipboard text: \"ışık\""), "{txt}");
    assert!(txt.contains("→ 'Inbox - Mail'"), "{txt}");
    assert!(txt.contains("found after"), "{txt}");
    let log = fake.log.lock().clone();
    let has = |p: &str| log.iter().any(|l| l.starts_with(p));
    assert!(has("down Left") && has("up Left"), "{log:?}");
    assert!(has("keydown shift") && has("keyup shift"));
    assert!(log.iter().any(|l| l.starts_with("wheel ") && l.ends_with(" 0,-120")), "3 lines = 120 delta with 3 lines/notch: {log:?}");
    assert!(log.iter().filter(|l| l.starts_with("wheel ") && l.ends_with("-120,0")).count() == 2, "human scroll = one notch at a time");
    assert_eq!(log.iter().filter(|l| l.starts_with("type Keys ")).count(), "Çağrı".chars().count(), "human typing = one key at a time");
    assert!(has("window Maximize Notepad"));
    assert_eq!(fake.state().window, "Inbox - Mail");

    // errors are clear
    let r = c.tool("act", act(json!([{"type": "wait", "text": "Nope-nothing", "ms": 300}]))).await;
    assert!(texts(&r).contains("timed out after 300 ms"), "{}", texts(&r));
    let r = c.tool("act", act(json!([{"type": "window", "op": "close", "window": "Photoshop"}]))).await;
    assert!(texts(&r).contains("no open window matches"), "{}", texts(&r));

    // max preset: instant, no path
    e.handle_ui(json!({"type": "settings", "values": {"ui.motion": "max"}})).await;
    fake.log.lock().clear();
    let t0 = Instant::now();
    c.tool("act", act(json!([{"type": "click", "x": 400, "y": 300}]))).await;
    let moves = fake.log.lock().iter().filter(|l| l.starts_with("move ")).count();
    assert_eq!(moves, 0, "max = no path");
    assert!(t0.elapsed() < Duration::from_millis(900));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnecting_mcp_client_ends_its_session_quickly() {
    let (e, _fake) = engine(true);
    let mut rx = e.subscribe();
    let (a, b) = tokio::io::duplex(1 << 22);
    let (sr, sw) = tokio::io::split(b);
    let e2 = e.clone();
    e.mcp_client_opened();
    let server = tokio::spawn(async move {
        let _ = e2.serve_mcp(sr, sw).await;
        e2.mcp_client_closed();
    });
    {
        let (cr, cw) = tokio::io::split(a);
        let mut c = Client { w: cw, r: BufReader::new(cr).lines(), id: 0 };
        c.call("initialize", json!({"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
        c.tool("observe", json!({"mode": "text"})).await;
        assert_eq!(e.hello()["running"], true);
    } // client dropped: the pipe closes
    let t0 = std::time::Instant::now();
    let (end, _) = wait_for(&mut rx, "run_end", 6).await;
    assert_eq!(end["connector"], "external");
    assert_eq!(end["status"], "done");
    assert!(t0.elapsed() < Duration::from_secs(4), "ended after {:?} (should not wait for the 20 s idle timeout)", t0.elapsed());
    assert_eq!(e.hello()["running"], false);
    let _ = server.await;
}

/// v0.6.5/0.6.6: "X'i aç", "X'e tıkla", volume and media commands never wait for an agent, and
/// they are done on the screen like a person (Start / clicks / typing — never ShellExecute).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instant_commands_skip_the_agent() {
    let (e, fake) = engine(true);
    let mut rx = e.subscribe();
    assert!(e.handle_ui(json!({"type": "run", "task": "Hesap makinesini açar mısın?"})).await.is_none());
    let (end, seen) = wait_for(&mut rx, "run_end", 10).await;
    assert_eq!((end["status"].as_str(), end["connector"].as_str()), (Some("done"), Some("phase")), "{seen:?}");
    assert_eq!(end["summary"], "Opened Calculator.");
    assert!(seen.iter().any(|v| v["type"] == "run_start" && v["kind"] == "quick"));
    {
        let log = fake.log.lock();
        assert!(log.iter().any(|l| l == "key win"), "{log:?}");
        assert!(log.iter().any(|l| l.starts_with("type") && l.contains("Hesap Makinesi")), "{log:?}");
        assert!(!log.iter().any(|l| l.starts_with("open ")), "no ShellExecute: {log:?}");
    }
    assert_eq!(e.hello()["running"], false);

    // "click X": the element on the screen, with the agent cursor
    let n = fake.log.lock().len();
    e.handle_ui(json!({"type": "run", "task": "Send'e tıkla"})).await;
    let (end, seen) = wait_for(&mut rx, "run_end", 10).await;
    assert_eq!((end["status"].as_str(), end["connector"].as_str()), (Some("done"), Some("phase")), "{seen:?}");
    assert!(fake.log.lock()[n..].iter().any(|l| l.starts_with("click ")), "{:?}", &fake.log.lock()[n..]);
    assert!(seen.iter().any(|v| v["type"] == "action" && v["kind"] == "click"));

    e.handle_ui(json!({"type": "run", "task": "sesi biraz kıs"})).await;
    let (end, _) = wait_for(&mut rx, "run_end", 5).await;
    assert_eq!(end["status"], "done");
    assert_eq!(fake.log.lock().iter().filter(|l| *l == "key volumedown").count(), 5);

    // nothing by that name on the screen → the agent takes over (not installed here: its error)
    e.handle_ui(json!({"type": "run", "task": "Gizli düğmeye tıkla"})).await;
    let (end, _) = wait_for(&mut rx, "run_end", 15).await;
    assert_ne!(end["connector"], "phase");
    // two steps → the agent
    e.handle_ui(json!({"type": "run", "task": "Hesap makinesini aç ve 2+2 yaz"})).await;
    let (end, _) = wait_for(&mut rx, "run_end", 10).await;
    assert_ne!(end["connector"], "phase");
    // switched off in the settings → always the agent
    e.handle_ui(json!({"type": "settings", "values": {"agent.quick": false}})).await;
    e.handle_ui(json!({"type": "run", "task": "Hesap makinesini aç"})).await;
    let (end, _) = wait_for(&mut rx, "run_end", 10).await;
    assert_ne!(end["connector"], "phase");
}

/// v0.6.6: answers and drawings go on the screen (overlay), the UI hears about them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answer_and_draw_tools() {
    let (e, _fake) = engine(true);
    let mut rx = e.subscribe();
    let mut c = Client::start(&e);
    c.call("initialize", json!({"protocolVersion": "2025-06-18", "clientInfo": {"name": "t"}})).await;
    let v = c.tool("observe", json!({"mode": "text"})).await;
    assert!(texts(&v).contains("Send"));
    let r = c.tool("answer", json!({"text": "Gönder düğmesi sağ altta.\n- Kısayol: Ctrl+Enter", "id": 5})).await;
    assert!(texts(&r).starts_with("On the screen"), "{r}");
    let r = c.tool("draw", json!({"shapes": [{"shape": "circle", "id": 5, "label": "burada"}, {"shape": "arrow", "x": 100, "y": 100}]})).await;
    assert!(texts(&r).starts_with("Drew 2 shape(s)"), "{r}");
    let r = c.tool("draw", json!({"shapes": [{"shape": "box"}]})).await;
    assert!(texts(&r).contains("Skipped [0]"), "{r}");
    // v0.6.7: the same through `act` (the tool list stays at 7 tools)
    let r = c.tool("act", json!({"actions": [{"type": "draw", "shape": "circle", "id": 5, "label": "burada"},
                                             {"type": "answer", "text": "Gönder burada."}], "observe_after": false})).await;
    let t = texts(&r);
    assert!(t.contains("draw") && t.contains("answer"), "{t}");
    let ev = drain(&mut rx).await;
    let a = ev.iter().find(|v| v["type"] == "answer").expect("answer event");
    assert!(a["text"].as_str().unwrap().starts_with("Gönder"));
    assert_eq!(a["say"], "Gönder düğmesi sağ altta.\nKısayol: Ctrl+Enter.", "what is read aloud and runs over the screen");
    // switched off: only the UI gets it
    e.handle_ui(json!({"type": "settings", "values": {"agent.answers": false}})).await;
    let r = c.tool("answer", json!({"text": "x"})).await;
    assert!(texts(&r).contains("on-screen answers are off"), "{r}");
}

/// v0.6.5: an `act` batch that ends with `done` returns no fresh view (the agent is finished).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn done_action_skips_the_view() {
    let (e, _fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({"protocolVersion": "2025-06-18", "clientInfo": {"name": "t"}})).await;
    let r = c.tool("act", json!({"actions": [{"type": "launch", "app": "calc.exe"}, {"type": "done", "text": "Hesap makinesi açıldı."}]})).await;
    assert!(!has_image(&r), "no screenshot after done");
    let tools = c.call("tools/list", json!({})).await;
    let act = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "act").unwrap().clone();
    assert!(act["inputSchema"]["properties"]["actions"]["items"]["properties"]["type"]["enum"].as_array().unwrap().contains(&json!("done")));
}

/// v0.6.6 settings → "Ajan": models, usage, setup over the UI socket.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_settings_messages() {
    let (e, _fake) = engine(true);
    let mut rx = e.subscribe();
    let conns = e.hello()["connectors"].clone();
    let agy = conns.as_array().unwrap().iter().find(|c| c["id"] == "antigravity-cli").unwrap().clone();
    assert_eq!(agy["model"], "gemini-4-hydrogen", "phase's pick when nothing is chosen");
    e.handle_ui(json!({"type": "list_models", "connector": "claude-code"})).await;
    let (m, _) = wait_for(&mut rx, "models", 5).await;
    assert_eq!(m["connector"], "claude-code");
    assert!(m["models"].as_array().unwrap().iter().any(|x| x["id"] == "sonnet"));
    assert_eq!(m["selected"], "");
    // choose one → persisted, hello shows it, a fresh models event follows
    assert!(e.handle_ui(json!({"type": "select_model", "connector": "claude-code", "model": "haiku"})).await.is_none());
    let (m, _) = wait_for(&mut rx, "models", 5).await;
    assert_eq!(m["selected"], "haiku");
    assert_eq!(e.setting("agent.models")["claude-code"], "haiku");
    let c = e.hello()["connectors"].as_array().unwrap().iter().find(|c| c["id"] == "claude-code").unwrap().clone();
    assert_eq!(c["model"], "haiku");
    // "Varsayılan" = the CLI's own default
    e.handle_ui(json!({"type": "select_model", "connector": "antigravity-cli", "model": ""})).await;
    let (m, _) = wait_for(&mut rx, "models", 10).await;
    assert_eq!((m["connector"].as_str(), m["selected"].as_str()), (Some("antigravity-cli"), Some("")));
    assert!(m["error"].is_string(), "agy is not installed in the test: {m}");
    assert_eq!(m["recommended"], "gemini-4-hydrogen");
    let r = e.handle_ui(json!({"type": "select_model", "connector": "nope", "model": "x"})).await.unwrap();
    assert_eq!(r["code"], "unknown_connector");
    // usage: Claude explains where its limits are
    e.handle_ui(json!({"type": "get_usage", "connector": "claude-code"})).await;
    let (u, _) = wait_for(&mut rx, "usage", 5).await;
    assert_eq!(u["items"], json!([]));
    assert!(u["note"].as_str().unwrap().contains("/usage"));
    e.handle_ui(json!({"type": "get_usage", "connector": "antigravity-cli"})).await;
    let (u, _) = wait_for(&mut rx, "usage", 10).await;
    assert!(u["error"].is_string());
    // setup: opens a terminal on Windows only
    e.handle_ui(json!({"type": "setup_connector", "connector": "gemini-cli", "action": "login"})).await;
    let (s, _) = wait_for(&mut rx, "connector_setup", 5).await;
    assert_eq!(s["state"], "error");
}

/// v1.1: clicks land on what the agent means — by text, and a few pixels off snaps to the
/// control's centre (big areas such as the editor are left alone).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aimed_clicks() {
    let (e, fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    c.tool("observe", json!({"mode": "text"})).await;
    let act = |actions: Value| json!({"actions": actions, "observe_after": false});
    // 4 px (image) left of "Save" (1270..1410 × 800..840 on the 1600×900 screen)
    fake.log.lock().clear();
    let r = c.tool("act", act(json!([{"type": "click", "x": 1012, "y": 650}]))).await;
    assert!(texts(&r).contains("1. click: ok"), "{}", texts(&r));
    assert!(fake.log.lock().iter().any(|l| l.starts_with("click 1340,820")), "{:?}", fake.log.lock());
    // by its words (the Save As dialog is open now: its Cancel button, 910..1040 × 450..488)
    c.tool("observe", json!({"mode": "text"})).await;
    fake.log.lock().clear();
    let r = c.tool("act", act(json!([{"type": "click", "text": "cancel"}]))).await;
    assert!(texts(&r).contains("1. click: ok"), "{}", texts(&r));
    assert!(fake.log.lock().iter().any(|l| l.starts_with("click 975,469")), "{:?}", fake.log.lock());
    c.tool("observe", json!({"mode": "text"})).await;
    // nothing by that name: a clear error, nothing clicked
    fake.log.lock().clear();
    let r = c.tool("act", act(json!([{"type": "click", "text": "Bambaşka bir şey"}]))).await;
    assert!(texts(&r).contains("nothing named"), "{}", texts(&r));
    assert!(!fake.log.lock().iter().any(|l| l.starts_with("click ")));
    // inside the editor: the exact point is kept
    fake.log.lock().clear();
    c.tool("act", act(json!([{"type": "click", "x": 400, "y": 300}]))).await;
    assert!(fake.log.lock().iter().any(|l| l.starts_with("click 500,375")), "{:?}", fake.log.lock());
}

/// v1.4: drag & drop as real apps take it (threshold, a moment to start, movement over the
/// target), by name, grabbed at the name of a wide row; a long-press list on the second try.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drags_like_a_hand() {
    use phase_engine::fake::Board;
    let (e, fake) = engine(true);
    e.handle_ui(json!({"type": "settings", "values": {"ui.motion": "human"}})).await;
    let mut c = Client::start(&e);
    c.call("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}})).await;
    let act = |actions: Value| json!({"actions": actions, "observe_after": false});
    fake.st.lock().board = Some(Board::new(0));
    fake.st.lock().version += 1;
    let t0 = Instant::now();
    let r = c.tool("act", act(json!([{"type": "drag", "text": "rapor.pdf", "to_text": "Arşiv"}]))).await;
    eprintln!("drag took {:?}", t0.elapsed());
    assert_eq!(fake.state().board.unwrap().dropped, ["rapor.pdf"], "{} {:?}", texts(&r), fake.log.lock());
    assert!(texts(&r).contains("screen changed"), "{}", texts(&r));

    // ids, and a list that wants a long press first
    fake.st.lock().board = Some(Board::new(300));
    fake.st.lock().version += 1;
    c.tool("observe", json!({"mode": "text"})).await;
    let r = c.tool("act", act(json!([{"type": "drag", "id": 2, "to_id": 3}]))).await;
    assert_eq!(fake.state().board.unwrap().dropped, ["notlar.txt"], "{}", texts(&r));

    // nothing takes it: said so
    fake.st.lock().board = Some(Board::new(60_000));
    fake.st.lock().version += 1;
    let r = c.tool("act", act(json!([{"type": "drag", "text": "rapor.pdf", "to_text": "Arşiv"}]))).await;
    assert!(texts(&r).contains("nothing moved"), "{}", texts(&r));
    // a missing target: the button never goes down
    fake.log.lock().clear();
    let r = c.tool("act", act(json!([{"type": "drag", "text": "rapor.pdf", "to_text": "Yok böyle bir şey"}]))).await;
    assert!(texts(&r).contains("nothing named"), "{}", texts(&r));
    assert!(!fake.log.lock().iter().any(|l| l.starts_with("down")));
}

/// v1.4: everyday things without the agent: shortcuts, phase's own bar, sums, reminders, the
/// user's own commands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn everyday_instant_commands() {
    let (e, fake) = engine(true);
    e.handle_ui(json!({"type": "settings", "values": {"ui.lang": "tr", "ui.motion": "max"}})).await;
    let mut rx = e.subscribe();
    async fn say(e: &Arc<Engine>, rx: &mut broadcast::Receiver<Value>, t: &str) -> (Value, Vec<Value>, Duration) {
        let t0 = Instant::now();
        e.handle_ui(json!({"type": "run", "task": t})).await;
        let (end, seen) = wait_for(rx, "run_end", 8).await;
        (end, seen, t0.elapsed())
    }
    let has = |f: &FakeDesktop, p: &str| f.log.lock().iter().any(|l| l.starts_with(p));

    // v1.5: phase takes the picture itself, copies it and shows a preview that can be opened
    let (end, seen, took) = say(&e, &mut rx, "Ekran görüntüsü al").await;
    assert!(end["ok"] == true && has(&fake, "clipboard image 1600x900"), "{end}");
    assert!(took < Duration::from_millis(1500), "{took:?}");
    let shot = seen.iter().find(|v| v["type"] == "shot").expect("shot event").clone();
    assert!(shot["name"].as_str().unwrap().starts_with("Ekran görüntüsü") && std::path::Path::new(shot["path"].as_str().unwrap()).is_file());
    assert!(shot["thumb"].as_str().unwrap().len() > 400);
    e.handle_ui(json!({"type": "shot_open", "id": shot["id"], "what": "file"})).await;
    e.handle_ui(json!({"type": "shot_open", "id": 99, "what": "file"})).await; // not one of phase's
    tokio::time::sleep(Duration::from_millis(120)).await;
    let opened: Vec<String> = fake.log.lock().iter().filter(|l| l.starts_with("open ")).cloned().collect();
    assert_eq!(opened, [format!("open {}", shot["path"].as_str().unwrap())]);
    let (_, seen, _) = say(&e, &mut rx, "bu pencerenin ekran görüntüsünü al").await;
    assert!(seen.iter().any(|v| v["type"] == "shot" && v["of"].as_str().is_some_and(|o| o.ends_with("- Browser"))));
    let (end, _, _) = say(&e, &mut rx, "aşağı kaydır").await;
    assert!(end["ok"] == true && has(&fake, "scroll 800,450 0,-7") || has(&fake, "wheel 800,450 0,-120"), "{end} {:?}", fake.log.lock());
    // Notepad is in front: "sekmeyi kapat" must not press Ctrl+W there
    let (end, _, _) = say(&e, &mut rx, "sekmeyi kapat").await;
    assert!(end["ok"] != true && !has(&fake, "key ctrl+w"), "{end}");
    let (end, _, _) = say(&e, &mut rx, "sesi yüzde 10 yap").await;
    assert_eq!(end["summary"], "Ses %10.");
    assert_eq!(fake.log.lock().iter().filter(|l| *l == "key volumeup").count(), 5);
    let (_, seen, _) = say(&e, &mut rx, "logonu sağ üst köşeye taşı").await;
    assert!(seen.iter().any(|v| v["type"] == "dock" && v["place"] == "top-right"), "{seen:?}");
    let (end, seen, _) = say(&e, &mut rx, "145 çarpı 12 kaç eder").await;
    assert_eq!(end["summary"], "1.740");
    assert!(seen.iter().any(|v| v["type"] == "answer" && v["text"] == "1.740"));
    // a reminder comes when it is due; a cancelled one does not
    let (end, _, _) = say(&e, &mut rx, "1 saniye sonra çayı hatırlat").await;
    assert_eq!(end["summary"], "1 saniye sonra haber veririm.");
    let (r, _) = wait_for(&mut rx, "reminder", 5).await;
    assert_eq!((r["title"].as_str(), r["text"].as_str()), (Some("Hatırlatma"), Some("Çayı")));
    say(&e, &mut rx, "2 saniye sonra beni uyar").await;
    say(&e, &mut rx, "zamanlayıcıyı iptal et").await;
    tokio::time::sleep(Duration::from_millis(2600)).await;
    assert!(!drain(&mut rx).await.iter().any(|v| v["type"] == "reminder"));
    // the user's own command, two steps
    e.handle_ui(json!({"type": "settings", "values": {"voice.commands": [{"say": "sunum modu", "do": "masaüstünü göster, sesi kapat"}]}})).await;
    fake.log.lock().clear();
    let (end, _, _) = say(&e, &mut rx, "sunum modunu aç").await;
    assert!(end["ok"] == true && has(&fake, "key win+d") && has(&fake, "key volumemute"), "{end} {:?}", fake.log.lock());
}

/// v1.4: a task for the agent begins on the right screen: phase brings the app up itself first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_begins_where_it_is_about() {
    let (e, fake) = engine(true);
    let mut rx = e.subscribe();
    // Discord is open behind Notepad (no agent is installed here: its error ends the run)
    fake.st.lock().windows.push(("Volkan - Discord".into(), "Discord.exe".into()));
    e.handle_ui(json!({"type": "run", "task": "Discord'dan Volkan'a selam yaz"})).await;
    let (_, seen) = wait_for(&mut rx, "run_end", 15).await;
    let started: Vec<_> = seen.iter().filter(|v| v["type"] == "run_start").map(|v| v["kind"].clone()).collect();
    assert_eq!(started, ["quick", "mcp"], "{seen:?}");
    assert_eq!(fake.state().window, "Volkan - Discord");
}

fn side_monitor() -> phase_engine::fake::Second {
    phase_engine::fake::Second {
        // right of the main one (1600×900) and a little higher
        rect: Rect::new(1600, -100, 1280, 720),
        title: "Team chat".into(),
        process: "chat.exe".into(),
        window: Rect::new(1700, 0, 1000, 560),
        elements: vec![
            ("button", "Attach".into(), Rect::new(1800, 100, 120, 40)),
            ("edit", "Message".into(), Rect::new(1800, 480, 600, 40)),
            ("listitem", "holiday.png".into(), Rect::new(2100, 200, 200, 30)),
        ],
        active: false,
        clicked: vec![],
    }
}

/// Two monitors: the view follows the window in front, another one can be asked for, and a point
/// is the same place on the desktop whichever view it was read from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_monitors() {
    let (e, fake) = engine(false);
    let mut c = Client::start(&e);
    c.call("initialize", json!({})).await;
    // one monitor: not a word about it, and no other to look at
    let v = c.tool("observe", json!({})).await;
    assert!(!texts(&v).to_lowercase().contains("monitor"), "{}", texts(&v));
    let v = c.tool("observe", json!({"monitor": 2})).await;
    assert!(v["isError"] == true && texts(&v).contains("only one monitor"), "{v}");

    *fake.second.lock() = Some(side_monitor());
    tokio::time::sleep(Duration::from_millis(750)).await;
    let v = texts(&c.tool("observe", json!({"mode": "text"})).await);
    assert!(v.contains("1 (main) = this view | 2 (right of the main one)"), "{v}");
    assert!(v.contains("On monitor 2: “Team chat”") && v.contains("Text editor") && !v.contains("Attach"), "{v}");

    // the other one: its picture, its window's elements, in its own coordinates
    let v = c.tool("observe", json!({"monitor": 2})).await;
    let t = texts(&v);
    assert!(has_image(&v) && t.contains("2 (right of the main one) = this view"), "{t}");
    assert!(t.contains("The active window is on monitor 1; the elements below are of “Team chat”"), "{t}");
    assert!(t.contains("\"Attach\" @(260,220) 120x40") && !t.contains("Text editor"), "{t}");
    let act = |a: Value| json!({"actions": a, "observe_after": false});
    let log = || fake.log.lock().clone();
    let has = |l: &str| log().iter().any(|x| x.starts_with(l));

    // by x,y of that view
    let r = texts(&c.tool("act", act(json!([{"type": "click", "x": 262, "y": 221}]))).await);
    assert!(r.contains("1. click: ok") && r.contains("screen changed"), "{r}");
    assert!(has("click 1860,120") || has("click 1862,121"), "{:?}", log());
    assert_eq!(fake.second.lock().as_ref().unwrap().clicked, ["Attach"]);

    // its window is the active one now: the view goes there by itself; ids and words work there
    let v = texts(&c.tool("observe", json!({"mode": "text"})).await);
    assert!(v.contains("2 (right of the main one) = this view") && v.contains("Active window: Team chat") && !v.contains("The active window is on"), "{v}");
    fake.log.lock().clear();
    let r = texts(&c.tool("act", act(json!([{"type": "click", "text": "holiday.png"}]))).await);
    assert!(r.contains("1. click: ok") && has("click 2200,215"), "{r} {:?}", log());

    // a point on the main one, named from here
    fake.log.lock().clear();
    let r = texts(&c.tool("act", act(json!([{"type": "click", "x": 400, "y": 300, "monitor": 1}]))).await);
    assert!(r.contains("ok") && has("click 500,375"), "{r} {:?}", log());
    assert!(!fake.second.lock().as_ref().unwrap().active);
    let r = texts(&c.tool("act", act(json!([{"type": "click", "x": 1, "y": 1, "monitor": 3}]))).await);
    assert!(r.contains("there is no monitor 3; there are 2"), "{r}");

    // words on a monitor that was asked for, while the active window is on the main one
    c.tool("observe", json!({"mode": "text", "monitor": 2})).await;
    fake.log.lock().clear();
    let r = texts(&c.tool("act", act(json!([{"type": "click", "text": "Attach"}]))).await);
    assert!(r.contains("1. click: ok") && has("click 1860,120"), "{r} {:?}", log());
    c.tool("act", act(json!([{"type": "click", "x": 400, "y": 300, "monitor": 1}]))).await;

    // from the main one across to the other one
    c.tool("observe", json!({"mode": "text"})).await;
    fake.log.lock().clear();
    let r = texts(&c.tool("act", act(json!([{"type": "drag", "x": 400, "y": 300, "to_x": 700, "to_y": 330, "to_monitor": 2}]))).await);
    let l = log();
    let (down, up) = (l.iter().position(|x| x.starts_with("down")).unwrap(), l.iter().rposition(|x| x.starts_with("up")).unwrap());
    assert!(l[..down].iter().any(|x| x == "move 500,375") && l[down..up].iter().any(|x| x == "move 2300,230"), "{r} {l:?}");

    // a window goes over and keeps its place
    fake.add_window_rect(1, Rect::new(0, 0, 800, 500));
    let r = texts(&c.tool("act", act(json!([{"type": "window", "op": "move", "window": "Notepad", "monitor": 2}]))).await);
    assert!(r.contains("ok"), "{r}");
    use phase_types::Backend;
    assert_eq!(fake.window_rect(1), Some(Rect::new(1600, -100, 800, 500)), "{:?}", log());

    // a cable is pulled: back to the main one
    c.tool("observe", json!({"monitor": 2, "mode": "text"})).await;
    *fake.second.lock() = None;
    tokio::time::sleep(Duration::from_millis(750)).await;
    let v = texts(&c.tool("observe", json!({"mode": "text"})).await);
    assert!(v.contains("Text editor") && !v.contains("Monitors:"), "{v}");
}

/// "Pencereyi diğer ekrana taşı", without an agent; phase itself keeps to the monitor of the window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_window_to_the_other_screen_by_voice() {
    use phase_types::Backend;
    let (e, fake) = engine(true);
    *fake.second.lock() = Some(side_monitor());
    fake.add_window_rect(1, Rect::new(800, 0, 800, 500));
    let mut rx = e.subscribe();
    e.handle_ui(json!({"type": "run", "task": "pencereyi diğer ekrana taşı"})).await;
    let (end, _) = wait_for(&mut rx, "run_end", 15).await;
    assert_eq!((end["ok"].as_bool(), end["summary"].as_str()), (Some(true), Some("Moved to the other screen.")), "{end}");
    // it stood at the right edge: there, too
    assert_eq!(fake.window_rect(1), Some(Rect::new(2080, -100, 800, 500)), "{:?}", fake.log.lock());
}
