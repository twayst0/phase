//! Development stand-in for `phase-engine` (only compiled with `--no-default-features`).
//! Implements the documented Engine API surface just enough to exercise the app: hello / events,
//! a tiny newline-delimited JSON-RPC MCP server, client config listing, a fake backend.

use anyhow::Result;
use parking_lot::Mutex;
use phase_types::{Backend, Frame, InputWatch, MouseButton, Overlay, Rect, Snapshot, TypeMode, WindowInfo};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::broadcast;

pub struct EngineOptions {
    pub backend: Arc<dyn Backend>,
    pub overlay: Arc<dyn Overlay>,
    pub watch: Arc<dyn InputWatch>,
    pub exe_path: PathBuf,
    pub data_dir: PathBuf,
    pub ui_attached: bool,
}

pub struct Engine {
    tx: broadcast::Sender<Value>,
    app_info: Mutex<Value>,
    opts: EngineOptions,
}

impl Engine {
    pub fn new(opts: EngineOptions) -> Result<Arc<Engine>> {
        let _ = tokio::runtime::Handle::try_current()?; // same contract as the real engine
        let (tx, _) = broadcast::channel(512);
        Ok(Arc::new(Engine { tx, app_info: Mutex::new(json!({})), opts }))
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }
    pub fn hello(&self) -> Value {
        let mut h = json!({
            "type": "hello", "version": env!("CARGO_PKG_VERSION"), "stub": true,
            "connectors": [], "connector": "", "settings": {}, "running": false, "state": "idle",
            "clients": clients::list(&self.opts.exe_path),
            "backend": self.opts.backend.name(), "capture": self.opts.backend.capture_kind(),
        });
        if let (Some(h), Some(a)) = (h.as_object_mut(), self.app_info.lock().as_object()) {
            for (k, v) in a {
                h.insert(k.clone(), v.clone());
            }
        }
        h
    }
    pub fn set_app_info(&self, info: Value) {
        *self.app_info.lock() = info;
    }
    pub fn emit_app(&self, ty: &str, mut data: Value) {
        data["type"] = json!(ty);
        let _ = self.tx.send(data);
    }
    pub fn setting(&self, _key: &str) -> Value {
        Value::Null
    }
    pub async fn handle_ui(&self, msg: Value) -> Option<Value> {
        match msg.get("type").and_then(Value::as_str).unwrap_or("") {
            "get_state" => Some(self.hello()),
            "run" => {
                let _ = self.tx.send(json!({"type": "run_start", "task": msg["task"], "connector": "stub"}));
                let _ = self.tx.send(json!({"type": "run_end", "status": "done", "summary": "stub", "steps": 0}));
                None
            }
            other => Some(json!({"type": "info", "text": format!("stub engine: {other}")})),
        }
    }
    pub async fn serve_mcp_for<R, W>(self: &Arc<Self>, _session: Option<u64>, r: R, w: W) -> Result<()>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        self.serve_mcp(r, w).await
    }

    pub async fn serve_mcp<R, W>(self: &Arc<Self>, r: R, mut w: W) -> Result<()>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let mut lines = BufReader::new(r).lines();
        while let Some(line) = lines.next_line().await? {
            let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(id) = req.get("id").cloned() else { continue };
            let result = match req.get("method").and_then(Value::as_str).unwrap_or("") {
                "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {"tools": {}},
                    "serverInfo": {"name": "phase", "version": env!("CARGO_PKG_VERSION")}}),
                "tools/list" => json!({"tools": [
                    {"name": "status", "description": "Agent status.", "inputSchema": {"type": "object", "properties": {"verbose": {"type": "boolean", "description": "details"}}}},
                    {"name": "observe", "description": "Observe.", "inputSchema": {"type": "object", "properties": {"mode": {"type": "string", "enum": ["text", "hybrid", "vision"], "description": "mode"}}}}
                ]}),
                "tools/call" => {
                    let _ = self.tx.send(json!({"type": "action", "kind": "click", "label": "stub"}));
                    json!({"content": [{"type": "text", "text": format!("stub {} ok", req["params"]["name"])}]})
                }
                _ => json!({}),
            };
            let resp = json!({"jsonrpc": "2.0", "id": id, "result": result});
            w.write_all(format!("{resp}\n").as_bytes()).await?;
            w.flush().await?;
        }
        Ok(())
    }
    pub fn set_ui_window(&self, _hwnd: isize) {}
    pub fn stop(&self, reason: &str) {
        let _ = self.tx.send(json!({"type": "info", "text": format!("stopped: {reason}")}));
    }
    pub fn shutdown(&self) {}
}

pub mod clients {
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};

    pub fn list(_exe: &Path) -> Vec<Value> {
        vec![json!({"id": "antigravity", "label": "Antigravity", "configured": false, "path": ""})]
    }
    pub fn render(client: &str, exe: &Path) -> anyhow::Result<(PathBuf, String)> {
        Ok((
            PathBuf::from(format!("{client}.json")),
            json!({"mcpServers": {"phase": {"command": exe, "args": ["mcp"]}}}).to_string(),
        ))
    }
    pub fn write(client: &str, exe: &Path) -> anyhow::Result<PathBuf> {
        let (p, body) = render(client, exe)?;
        let p = crate::paths::data_dir().join(p);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, body)?;
        Ok(p)
    }
}

pub mod fake {
    use super::*;

    struct FakeBackend {
        pos: Mutex<(i32, i32)>,
    }

    impl Backend for FakeBackend {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn capture_kind(&self) -> &'static str {
            "fake"
        }
        fn screen_size(&self) -> (u32, u32) {
            (1280, 720)
        }
        fn scale_factor(&self) -> f64 {
            1.0
        }
        fn capture(&self) -> Result<Frame> {
            Ok(Frame { at: (0, 0), width: 1280, height: 720, bgra: Arc::new(vec![40; 1280 * 720 * 4]), capture_ms: 1 })
        }
        fn snapshot(&self, _: usize) -> Result<Snapshot> {
            Ok(Snapshot { active_window: "Fake".into(), screen: (1280, 720), ..Default::default() })
        }
        fn cursor_pos(&self) -> (i32, i32) {
            *self.pos.lock()
        }
        fn mouse_move(&self, x: i32, y: i32) -> Result<()> {
            *self.pos.lock() = (x, y);
            Ok(())
        }
        fn click(&self, x: i32, y: i32, _: MouseButton, _: u32) -> Result<()> {
            self.mouse_move(x, y)
        }
        fn mouse_down(&self, _: MouseButton) -> Result<()> {
            Ok(())
        }
        fn mouse_up(&self, _: MouseButton) -> Result<()> {
            Ok(())
        }
        fn scroll(&self, _: i32, _: i32, _: i32, _: i32) -> Result<()> {
            Ok(())
        }
        fn key_combo(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn type_text(&self, _: &str, _: TypeMode) -> Result<()> {
            Ok(())
        }
        fn release_modifiers(&self) {}
        fn focus_window(&self, _: &str) -> Result<Option<WindowInfo>> {
            Ok(None)
        }
        fn shell_open(&self, _: &str) -> Result<()> {
            Ok(())
        }
        fn set_excluded_hwnds(&self, _: &[isize]) {}
        fn window_rect(&self, _: isize) -> Option<Rect> {
            None
        }
        fn move_window(&self, _: isize, _: i32, _: i32) -> Result<()> {
            Ok(())
        }
        fn work_area(&self, _: i32, _: i32) -> Rect {
            Rect::new(0, 0, 1280, 680)
        }
        fn confirm_box(&self, _: &str, _: &str, _: u32) -> bool {
            false
        }
    }

    pub fn backend() -> Arc<dyn Backend> {
        Arc::new(FakeBackend { pos: Mutex::new((0, 0)) })
    }
}
