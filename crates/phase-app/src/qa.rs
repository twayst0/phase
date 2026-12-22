#![cfg_attr(not(all(windows, feature = "real")), allow(dead_code))]
//! QA tools for checking phase on a real PC (used by the developer, not by agents):
//!
//! * `phase-cli shot --out <png>` — one screenshot of the primary monitor (start the app with
//!   `PHASE_QA=1` so the bar and the agent cursor are not hidden from capture).
//! * `phase-cli bench --real [--n 20]` — read-only speed table: capture, UI Automation snapshot,
//!   observe text / hybrid through the running app's MCP pipe, MCP round trip.
//! * `phase-cli demo --shots <dir>` — drives a Notepad that the demo starts itself (and only that
//!   one: every step checks the foreground window belongs to its PID), takes screenshots at
//!   mid-glide, target lock, click pulse and typing, writes `timings.json` and kills ONLY that PID.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

/// Newline-delimited JSON-RPC over the running app's MCP pipe.
pub struct PipeRpc {
    lines: Lines<BufReader<OwnedReadHalf>>,
    w: OwnedWriteHalf,
    next: u64,
}

impl PipeRpc {
    /// Connect to the running app (optionally starting it in the background) and initialize.
    pub async fn connect(autostart: bool) -> Result<PipeRpc> {
        let s = crate::mcp_cmd::connect_app(autostart).await?;
        let (r, w) = s.into_split();
        let mut rpc = PipeRpc { lines: BufReader::new(r).lines(), w, next: 0 };
        rpc.call(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "phase-qa", "version": env!("CARGO_PKG_VERSION")}}),
            Duration::from_secs(20),
        )
        .await?;
        rpc.w.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await?;
        Ok(rpc)
    }

    pub async fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.w.write_all(format!("{msg}\n").as_bytes()).await?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = tokio::time::timeout(left, self.lines.next_line())
                .await
                .with_context(|| format!("{method}: no answer within {} s", timeout.as_secs()))??
                .with_context(|| format!("{method}: the app closed the pipe"))?;
            let v: Value = serde_json::from_str(&line).context("pipe: not JSON")?;
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(e) = v.get("error") {
                bail!("{method}: {e}");
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    /// Call a tool; returns (text, is_error, ms).
    pub async fn tool(&mut self, name: &str, args: Value) -> Result<(String, bool, f64)> {
        let t0 = Instant::now();
        let r = self.call("tools/call", json!({"name": name, "arguments": args}), Duration::from_secs(90)).await?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let text = r["content"]
            .as_array()
            .map(|c| c.iter().filter_map(|p| p.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default();
        Ok((text, r.get("isError").and_then(Value::as_bool).unwrap_or(false), ms))
    }
}

/// min / median / p95 / max of a sample (ms).
pub fn stats(v: &[f64]) -> (f64, f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    (s[0], q(0.5), q(0.95), s[s.len() - 1])
}

pub fn table_row(name: &str, v: &[f64]) -> String {
    let (mn, md, p95, mx) = stats(v);
    format!("{name:<30} {:>4} {mn:>9.1} {md:>9.1} {p95:>9.1} {mx:>9.1}", v.len())
}

pub const TABLE_HEAD: &str = "step                              n    min ms    med ms    p95 ms    max ms";

/// The screenshot size printed in a text view ("… pixels of the 1280x720 screenshot …").
pub fn view_space(text: &str) -> Option<(f64, f64)> {
    let i = text.find("pixels of the ")?;
    let rest = &text[i + 14..];
    let dims: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == 'x').collect();
    let (w, h) = dims.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// First element line whose role is one of `roles` (optionally name containing one of `names`):
/// (id, centre x, centre y, w, h) in screenshot pixels.
pub fn find_element(text: &str, roles: &[&str], names: &[&str]) -> Option<(i64, f64, f64, f64, f64)> {
    for line in text.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix('[') else { continue };
        let Some((id, rest)) = rest.split_once("] ") else { continue };
        let role = rest.split_whitespace().next().unwrap_or("");
        if !roles.contains(&role) {
            continue;
        }
        if !names.is_empty() && !names.iter().any(|n| rest.to_lowercase().contains(&n.to_lowercase())) {
            continue;
        }
        let at = rest.rfind("@(")?;
        let tail = &rest[at + 2..];
        let (xy, size) = tail.split_once(") ")?;
        let (x, y) = xy.split_once(',')?;
        let (w, h) = size.trim().split_once('x')?;
        return Some((id.parse().ok()?, x.parse().ok()?, y.parse().ok()?, w.trim().parse().ok()?, h.trim().parse().ok()?));
    }
    None
}

/// The `TRACE [...]` line of an `act` result.
pub fn parse_trace(text: &str) -> Vec<Value> {
    text.lines()
        .find_map(|l| l.strip_prefix("TRACE "))
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

#[cfg(all(windows, feature = "real"))]
pub use imp::{run_bench, run_demo, run_shot};

#[cfg(not(all(windows, feature = "real")))]
pub fn run_shot(_out: &str) -> i32 {
    eprintln!("shot needs Windows");
    1
}
#[cfg(not(all(windows, feature = "real")))]
pub fn run_bench(_real: bool, _n: usize) -> i32 {
    eprintln!("bench needs Windows");
    1
}
#[cfg(not(all(windows, feature = "real")))]
pub fn run_demo(_dir: &str) -> i32 {
    eprintln!("demo needs Windows");
    1
}

#[cfg(all(windows, feature = "real"))]
mod imp {
    use super::*;
    use phase_types::{Backend, Frame, Rect};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    fn rt() -> Result<tokio::runtime::Runtime> {
        Ok(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?)
    }

    fn save_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
        let f = std::fs::File::create(path).with_context(|| format!("cannot write {}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header()?;
        wr.write_image_data(rgba)?;
        Ok(())
    }

    /// BGRA frame (or a crop of it) → RGBA bytes.
    fn crop_rgba(f: &Frame, r: Rect) -> (u32, u32, Vec<u8>) {
        let x0 = r.x.clamp(0, f.width as i32 - 1) as u32;
        let y0 = r.y.clamp(0, f.height as i32 - 1) as u32;
        let w = (r.w as u32).min(f.width - x0).max(1);
        let h = (r.h as u32).min(f.height - y0).max(1);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y0 + h {
            let row = &f.bgra[((y * f.width + x0) * 4) as usize..((y * f.width + x0 + w) * 4) as usize];
            for px in row.chunks_exact(4) {
                out.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        (w, h, out)
    }

    fn backend() -> Result<Arc<phase_win::WinBackend>> {
        phase_win::init_process();
        phase_win::WinBackend::new()
    }

    // ───────────────────────────── shot ─────────────────────────────

    pub fn run_shot(out: &str) -> i32 {
        let go = || -> Result<String> {
            let b = backend()?;
            // the first DXGI frame can be empty right after the duplication starts
            let mut f = b.capture()?;
            std::thread::sleep(Duration::from_millis(120));
            if let Ok(g) = b.capture() {
                f = g;
            }
            let (w, h, rgba) = crop_rgba(&f, Rect::new(0, 0, f.width as i32, f.height as i32));
            let p = PathBuf::from(out);
            if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(d)?;
            }
            save_png(&p, w, h, &rgba)?;
            Ok(format!("{} ({w}x{h}, {} capture)", p.display(), b.capture_kind()))
        };
        match go() {
            Ok(s) => {
                println!("saved {s}");
                if !app_in_qa_mode() {
                    println!("note: the running app hides its bar/cursor from screenshots while it works; start it with PHASE_QA=1 to include them");
                }
                0
            }
            Err(e) => {
                eprintln!("shot failed: {e:#}");
                1
            }
        }
    }

    fn app_in_qa_mode() -> bool {
        crate::state::read_alive().is_some_and(|(i, _)| i.qa)
    }

    // ───────────────────────────── bench ─────────────────────────────

    pub fn run_bench(real: bool, n: usize) -> i32 {
        if !real {
            eprintln!("bench measures the real desktop (read-only): use `phase-cli bench --real`");
            return 2;
        }
        let rt = match rt() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        };
        match rt.block_on(bench(n.clamp(3, 200))) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("bench failed: {e:#}");
                1
            }
        }
    }

    async fn bench(n: usize) -> Result<()> {
        println!("{} bench --real · {n} runs each · read-only\n", phase_engine::title());
        let b = backend()?;
        let (sw, sh) = b.screen_size();
        println!("screen {sw}x{sh} · scale {:.2} · capture {}", b.scale_factor(), b.capture_kind());
        println!("{TABLE_HEAD}");
        let mut rows: Vec<(String, Vec<f64>)> = Vec::new();
        let mut cap = Vec::new();
        let mut cap_err = None;
        for _ in 0..n {
            let t = Instant::now();
            match b.capture() {
                Ok(_) => cap.push(t.elapsed().as_secs_f64() * 1000.0),
                Err(e) => {
                    cap_err = Some(format!("{e:#}"));
                    break;
                }
            }
        }
        match cap_err {
            Some(e) => println!("{:<30} n/a — {e}", "capture (in-process)"),
            None => println!("{}", table_row("capture (in-process)", &cap)),
        }
        rows.push(("capture".into(), cap));
        let mut uia = Vec::new();
        let mut count = 0;
        let mut uia_err = None;
        for _ in 0..n {
            let t = Instant::now();
            match b.snapshot(120) {
                Ok(s) => {
                    count = s.elements.len();
                    uia.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                Err(e) => {
                    uia_err = Some(format!("{e:#}"));
                    break;
                }
            }
        }
        match uia_err {
            Some(e) => println!("{:<30} n/a — {e}", "UIA snapshot"),
            None => println!("{}", table_row(&format!("UIA snapshot ({count} el.)"), &uia)),
        }
        rows.push(("uia_snapshot".into(), uia));

        let t = Instant::now();
        let mut rpc = PipeRpc::connect(true).await?;
        println!("{}", table_row("MCP connect + initialize", &[t.elapsed().as_secs_f64() * 1000.0]));
        for (name, args) in [
            ("observe text", json!({"mode": "text"})),
            ("observe hybrid", json!({"mode": "hybrid"})),
            ("find", json!({"query": "a", "limit": 5})),
            ("status (round trip)", json!({})),
        ] {
            let tool = name.split_whitespace().next().unwrap_or(name);
            let mut v = Vec::new();
            for _ in 0..n {
                let (txt, err, ms) = rpc.tool(tool, args.clone()).await?;
                if err {
                    bail!("{tool}: {}", txt.lines().next().unwrap_or(""));
                }
                v.push(ms);
            }
            println!("{}", table_row(name, &v));
            rows.push((name.replace(' ', "_"), v));
        }
        let out = json!(rows.iter().map(|(k, v)| {
            let (mn, md, p95, mx) = stats(v);
            json!({"step": k, "n": v.len(), "min": mn, "median": md, "p95": p95, "max": mx})
        }).collect::<Vec<_>>());
        let path = std::env::current_dir().unwrap_or_default().join("phase-bench.json");
        if std::fs::write(&path, serde_json::to_string_pretty(&out)?).is_ok() {
            println!("\nwrote {}", path.display());
        }
        println!("targets: observe text ≤ 60 ms warm · observe hybrid ≤ 90 ms · status ≤ 2 ms");
        Ok(())
    }

    // ───────────────────────────── demo ─────────────────────────────

    struct Burst {
        stop: Arc<AtomicBool>,
        handle: std::thread::JoinHandle<Vec<(f64, u32, u32, Vec<u8>)>>,
    }

    /// Capture crops of `roi` ~20×/s on a thread, for at most `max_ms`, timestamps relative to now.
    fn burst(b: Arc<phase_win::WinBackend>, roi: Rect, max_ms: u64) -> Burst {
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let handle = std::thread::spawn(move || {
            let t0 = Instant::now();
            let mut frames = Vec::new();
            while !s2.load(Ordering::SeqCst) && t0.elapsed() < Duration::from_millis(max_ms) {
                let t = t0.elapsed().as_secs_f64() * 1000.0;
                if let Ok(f) = b.capture() {
                    let (w, h, rgba) = crop_rgba(&f, roi);
                    frames.push((t, w, h, rgba));
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            frames
        });
        Burst { stop, handle }
    }

    impl Burst {
        fn finish(self) -> Vec<(f64, u32, u32, Vec<u8>)> {
            self.stop.store(true, Ordering::SeqCst);
            self.handle.join().unwrap_or_default()
        }
    }

    fn pick<'a>(frames: &'a [(f64, u32, u32, Vec<u8>)], at_ms: f64) -> Option<&'a (f64, u32, u32, Vec<u8>)> {
        frames.iter().min_by(|a, b| (a.0 - at_ms).abs().partial_cmp(&(b.0 - at_ms).abs()).unwrap_or(std::cmp::Ordering::Equal))
    }

    struct Demo {
        rpc: PipeRpc,
        b: Arc<phase_win::WinBackend>,
        pid: u32,
        dir: PathBuf,
        roi: Rect,
        space: (f64, f64),
        screen: (u32, u32),
        steps: Vec<Value>,
        shots: Vec<String>,
    }

    impl Demo {
        fn to_view(&self, x: i32, y: i32) -> (f64, f64) {
            ((x as f64 * self.space.0 / self.screen.0 as f64).round(), (y as f64 * self.space.1 / self.screen.1 as f64).round())
        }

        /// Refuse to act unless the foreground window is OUR Notepad.
        fn ensure_ours(&self) -> Result<()> {
            match phase_win::foreground_window() {
                Some(w) if w.pid == self.pid => Ok(()),
                Some(w) => bail!("the foreground window is “{}” ({}), not the demo's Notepad (pid {}); stopping without touching it", w.title, w.process, self.pid),
                None => bail!("no foreground window; stopping"),
            }
        }

        async fn focus(&mut self) -> Result<()> {
            let (t, err, _) = self.rpc.tool("act", json!({"actions": [{"type": "window", "op": "focus", "pid": self.pid}], "observe_after": false})).await?;
            if err || t.contains("ERROR") {
                bail!("could not focus the demo Notepad: {t}");
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            self.ensure_ours()
        }

        /// Run one act batch with a capture burst; save the requested shots.
        /// `shots`: (file name, which action index, what moment).
        async fn step(&mut self, name: &str, actions: Value, shots: &[(&str, usize, &str)]) -> Result<Value> {
            self.ensure_ours()?;
            let burst = burst(self.b.clone(), self.roi, 2500);
            tokio::time::sleep(Duration::from_millis(40)).await; // the burst thread's first frame
            let sent = Instant::now();
            let lead = 40.0; // the burst started this much earlier
            let (text, err, ms) = self.rpc.tool("act", json!({"actions": actions, "observe_after": false, "trace": true})).await?;
            tokio::time::sleep(Duration::from_millis(260)).await; // let pulses/labels play out
            let frames = burst.finish();
            let _ = sent;
            let trace = parse_trace(&text);
            if err || text.contains("ERROR") || text.contains("BLOCKED") || text.contains("DENIED") {
                bail!("{name}: {}", text.lines().filter(|l| !l.starts_with("TRACE")).collect::<Vec<_>>().join(" | "));
            }
            for (file, idx, moment) in shots {
                let Some(r) = trace.get(*idx) else { continue };
                let g = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                let at = match *moment {
                    "glide" => g("t") + g("glide") * 0.5,
                    "lock" => g("t") + g("glide") + g("lock") * 0.6,
                    "pulse" => g("act_at") + 110.0,
                    "typing" => g("act_at").max(g("t") + g("glide")) + 140.0,
                    _ => (if g("act_at") > 0.0 { g("act_at") } else { g("t") }) + 240.0,
                } + lead;
                if let Some((_, w, h, rgba)) = pick(&frames, at) {
                    let p = self.dir.join(file);
                    save_png(&p, *w, *h, rgba)?;
                    self.shots.push(file.to_string());
                }
            }
            let row = json!({"step": name, "round_trip_ms": (ms * 10.0).round() / 10.0, "frames": frames.len(), "trace": trace});
            println!(" ✓ {name:<26} {ms:>7.0} ms  {}", summary_of(&trace));
            self.steps.push(row.clone());
            Ok(row)
        }
    }

    fn summary_of(trace: &[Value]) -> String {
        trace
            .iter()
            .map(|r| {
                let g = |k: &str| r.get(k).and_then(Value::as_u64).unwrap_or(0);
                format!("{}(glide {} lock {} total {})", r.get("kind").and_then(Value::as_str).unwrap_or("?"), g("glide"), g("lock"), g("ms"))
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn run_demo(dir: &str) -> i32 {
        let rt = match rt() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("{e}");
                return 1;
            }
        };
        let dir = PathBuf::from(dir);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            eprintln!("cannot create {}: {e}", dir.display());
            return 1;
        }
        // our own Notepad, remembered by PID
        let mut child = match std::process::Command::new("notepad.exe").spawn() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("cannot start notepad.exe: {e}");
                return 1;
            }
        };
        let pid = child.id();
        let b = match backend() {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{e:#}");
                let _ = child.kill();
                return 1;
            }
        };
        let saved_clip = b.clipboard_get().ok();
        let r = rt.block_on(demo(b.clone(), pid, &dir));
        // restore the user's clipboard text, then end ONLY our Notepad
        if let Some(c) = saved_clip {
            let _ = b.clipboard_set(&c);
        }
        let killed = child.kill().is_ok();
        let _ = child.wait();
        match r {
            Ok(()) => {
                println!("\nclosed the demo Notepad (pid {pid}{})", if killed { "" } else { ", already gone" });
                println!("shots + timings.json in {}", dir.display());
                0
            }
            Err(e) => {
                eprintln!("\ndemo stopped: {e:#}\n(closed only the demo Notepad, pid {pid})");
                1
            }
        }
    }

    async fn demo(b: Arc<phase_win::WinBackend>, pid: u32, dir: &Path) -> Result<()> {
        println!("{} demo · Notepad pid {pid}", phase_engine::title());
        if !app_in_qa_mode() {
            println!("note: the app is not in QA mode — shots will not show the agent cursor (start phase.exe with PHASE_QA=1)");
        }
        // wait for the Notepad window of OUR pid (Windows 11's Store Notepad re-launches elsewhere: refuse)
        let t0 = Instant::now();
        let win = loop {
            let found = b.snapshot(1).ok().and_then(|s| s.windows.into_iter().find(|w| w.pid == pid));
            if let Some(w) = found {
                break w;
            }
            if t0.elapsed() > Duration::from_secs(8) {
                bail!("no window for notepad.exe pid {pid} after 8 s (Store Notepad on Windows 11 is not supported by the demo; nothing was touched)");
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        };
        println!(" ✓ Notepad window “{}” after {} ms", win.title, t0.elapsed().as_millis());
        let mut rpc = PipeRpc::connect(false).await.context("the phase app must be running (start phase.exe, ideally with PHASE_QA=1)")?;
        let (obs, _, _) = rpc.tool("observe", json!({"mode": "text"})).await?;
        let space = view_space(&obs).unwrap_or((b.screen_size().0 as f64, b.screen_size().1 as f64));
        let screen = b.screen_size();
        let mut d = Demo { rpc, b: b.clone(), pid, dir: dir.to_path_buf(), roi: Rect::new(0, 0, 1, 1), space, screen, steps: vec![], shots: vec![] };

        // bring it to front and give it a known place
        d.focus().await?;
        let (sw, sh) = (screen.0 as i32, screen.1 as i32);
        let place = Rect::new(sw / 8, sh / 10, (sw * 3 / 5).max(900).min(sw - 40), (sh * 3 / 5).max(560).min(sh - 80));
        let (vx, vy) = d.to_view(place.x, place.y);
        let (vw, vh) = d.to_view(place.w, place.h);
        d.rpc
            .tool("act", json!({"actions": [{"type": "window", "op": "resize", "pid": pid, "x": vx, "y": vy, "w": vw, "h": vh}], "observe_after": false}))
            .await?;
        tokio::time::sleep(Duration::from_millis(250)).await;
        d.roi = Rect::new(place.x - 40, place.y - 40, place.w + 320, place.h + 140);
        d.ensure_ours()?;

        // 1. click the text area by its UIA id
        let (obs, _, _) = d.rpc.tool("observe", json!({"mode": "text"})).await?;
        let (id, _, _, _, _) = find_element(&obs, &["edit", "document"], &[]).context("Notepad's text area is not in the UI Automation view")?;
        // start the agent from a corner so the glide is long enough to see
        let (cx, cy) = d.to_view(place.x + place.w - 60, place.y + place.h - 40);
        d.rpc.tool("act", json!({"actions": [{"type": "move", "x": cx, "y": cy}], "observe_after": false})).await?;
        d.step("click text area (UIA id)", json!([{"type": "click", "id": id}]), &[("01-glide.png", 0, "glide"), ("02-lock.png", 0, "lock"), ("03-pulse.png", 0, "pulse")]).await?;

        // 2. type Turkish (human speed for the first line, keystrokes for the second)
        d.step(
            "type Turkish (human)",
            json!([{"type": "type", "text": "Merhaba dünya! Çağrı, ışık, şöyle güzel.", "mode": "human"}]),
            &[("04-typing.png", 0, "typing")],
        )
        .await?;
        d.step("type second line (keys)", json!([{"type": "type", "text": "\nİkinci satır: İstanbul’da öğle yemeği, ünlü çay.", "mode": "keys"}]), &[]).await?;

        // caret geometry for the word / line targets
        d.rpc.tool("act", json!({"actions": [{"type": "key", "keys": "ctrl+home"}], "observe_after": false})).await?;
        tokio::time::sleep(Duration::from_millis(120)).await;
        let caret = phase_win::system_caret().unwrap_or(Rect::new(place.x + 12, place.y + 80, 1, 18));
        let lh = caret.h.max(12);
        let (wx, wy) = d.to_view(caret.x + 26, caret.y + lh / 2);
        d.step("double-click a word", json!([{"type": "click", "x": wx, "y": wy, "count": 2}]), &[("05-double-click.png", 0, "pulse")]).await?;
        let (sx, sy) = d.to_view(caret.x + 2, caret.y + lh + lh / 2);
        let (ex, ey) = d.to_view(caret.x + 330, caret.y + lh + lh / 2);
        d.step("drag-select a line", json!([{"type": "drag", "x": sx, "y": sy, "to_x": ex, "to_y": ey}]), &[("06-drag-select.png", 0, "after")]).await?;
        let (rx, ry) = d.to_view(place.x + place.w / 2, place.y + place.h / 2);
        d.step("right-click + Esc", json!([{"type": "click", "x": rx, "y": ry, "button": "right"}, {"type": "key", "keys": "escape"}]), &[("07-right-click.png", 0, "pulse")]).await?;
        d.step("scroll down / up", json!([{"type": "scroll", "x": rx, "y": ry, "direction": "down", "amount": 3}, {"type": "scroll", "x": rx, "y": ry, "direction": "up", "amount": 3}]), &[("08-scroll.png", 0, "after")]).await?;
        d.step("Ctrl+A, Ctrl+C", json!([{"type": "key", "keys": "ctrl+a"}, {"type": "key", "keys": "ctrl+c"}, {"type": "clipboard"}]), &[]).await?;
        let clip = b.clipboard_get().unwrap_or_default();
        if !clip.contains("Merhaba dünya") || !clip.contains("İkinci satır") {
            bail!("copied text does not match what was typed (got {:?})", clip.chars().take(80).collect::<String>());
        }
        println!("   clipboard holds the Turkish text ✓");

        // Alt → Format menu (by UIA name, EN or TR), then Esc
        d.rpc.tool("act", json!({"actions": [{"type": "key", "keys": "alt"}], "observe_after": false})).await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (obs, _, _) = d.rpc.tool("observe", json!({"mode": "text"})).await?;
        match find_element(&obs, &["menuitem"], &["Format", "Biçim"]) {
            Some((mid, _, _, _, _)) => {
                d.step("Alt → Format menu", json!([{"type": "click", "id": mid}, {"type": "wait", "ms": 350}]), &[("09-format-menu.png", 0, "after")]).await?;
                d.rpc.tool("act", json!({"actions": [{"type": "key", "keys": "escape"}, {"type": "key", "keys": "escape"}], "observe_after": false})).await?;
            }
            None => {
                d.rpc.tool("act", json!({"actions": [{"type": "key", "keys": "escape"}], "observe_after": false})).await?;
                println!("   (no Format menu item found in the UIA view; skipped)");
            }
        }

        // timings
        let mut glides = Vec::new();
        let mut locks = Vec::new();
        let mut clicks = Vec::new();
        for s in &d.steps {
            for r in s["trace"].as_array().into_iter().flatten() {
                if r["kind"] == "click" {
                    glides.push(r["glide"].as_f64().unwrap_or(0.0));
                    locks.push(r["lock"].as_f64().unwrap_or(0.0));
                    clicks.push(r["ms"].as_f64().unwrap_or(0.0));
                }
            }
        }
        println!("\n{TABLE_HEAD}");
        println!("{}", table_row("click glide", &glides));
        println!("{}", table_row("click lock", &locks));
        println!("{}", table_row("click → settled (total)", &clicks));
        let out = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "screen": [screen.0, screen.1],
            "view": [space.0, space.1],
            "steps": d.steps,
            "shots": d.shots,
            "summary": {
                "click_glide_ms": stats(&glides).1, "click_lock_ms": stats(&locks).1, "click_total_ms_median": stats(&clicks).1,
            },
        });
        std::fs::write(dir.join("timings.json"), serde_json::to_string_pretty(&out)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_views_and_traces() {
        let obs = "Active window: Adsız - Not Defteri (notepad.exe)\nElements (coordinates are pixels of the 1280x720 screenshot (x right, y down)):\n[1] menuitem \"Dosya\" @(20,40) 40x20\n[3] edit \"Metin Düzenleyicisi\" FOCUSED @(640,380) 1200x600\n[7] menuitem \"Biçim\" @(130,40) 44x20";
        assert_eq!(view_space(obs), Some((1280.0, 720.0)));
        assert_eq!(find_element(obs, &["edit", "document"], &[]), Some((3, 640.0, 380.0, 1200.0, 600.0)));
        assert_eq!(find_element(obs, &["menuitem"], &["Format", "Biçim"]).map(|e| e.0), Some(7));
        assert!(find_element(obs, &["button"], &[]).is_none());
        let t = parse_trace("1. click: ok\nTRACE [{\"kind\":\"click\",\"glide\":180}]");
        assert_eq!(t[0]["glide"], 180);
        assert!(parse_trace("no trace").is_empty());
        let (mn, md, p95, mx) = stats(&[5.0, 1.0, 3.0, 2.0, 4.0]);
        assert_eq!((mn, md, p95, mx), (1.0, 3.0, 5.0, 5.0));
        assert!(table_row("x", &[1.0]).starts_with("x "));
    }
}
