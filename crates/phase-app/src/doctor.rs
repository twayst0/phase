//! `phase.exe doctor` — what works on this machine.

use serde_json::Value;
use std::time::Instant;

fn line(ok: Option<bool>, label: &str, detail: impl AsRef<str>) {
    let mark = match ok {
        Some(true) => "✓",
        Some(false) => "✗",
        None => "·",
    };
    println!(" {mark} {label:<16} {}", detail.as_ref());
}

/// Backend + "why UI Automation is degraded" (WinBackend only).
type Made = anyhow::Result<(std::sync::Arc<dyn phase_types::Backend>, Box<dyn Fn() -> String>)>;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

pub fn run(fake: bool) -> i32 {
    crate::logging::init("phase", false);
    let exe = crate::paths::exe_path();
    println!("{} · {}\n", phase_engine::title(), exe.display());
    let mut failures = 0;

    #[cfg(windows)]
    line(None, "Windows", format!("build {}", crate::engine_cmd::os_build()));
    crate::platform::init_process();

    #[cfg(all(windows, feature = "real"))]
    let made: Made = if fake {
        crate::platform::make(true, false, false).map(|p| (p.backend, Box::new(String::new) as Box<dyn Fn() -> String>))
    } else {
        phase_win::WinBackend::new().map(|wb| {
            let w2 = wb.clone();
            (wb as std::sync::Arc<dyn phase_types::Backend>, Box::new(move || w2.uia_error()) as Box<dyn Fn() -> String>)
        })
    };
    #[cfg(not(all(windows, feature = "real")))]
    let made: Made =
        crate::platform::make(fake, false, false).map(|p| (p.backend, Box::new(String::new) as Box<dyn Fn() -> String>));
    let screen_text = if cfg!(windows) { "UI Automation" } else { "Accessibility" };
    match made {
        Ok((b, uia_error)) => {
            for m in b.missing() {
                // macOS: without the permissions nothing works; Linux: what is missing costs a part
                if cfg!(target_os = "macos") {
                    failures += 1;
                    line(Some(false), "Needed", m);
                } else {
                    line(None, "Note", m);
                }
            }
            let (w, h) = b.screen_size();
            line(Some(true), "Screen", format!("{w}×{h} @ {:.0}%", b.scale_factor() * 100.0));
            let mut times = Vec::new();
            let mut err = None;
            // macOS gives its pictures to one phase at a time; the running one has them
            let taken = cfg!(target_os = "macos") && !fake && crate::state::read_alive().is_some();
            for _ in 0..if taken { 0 } else { 5 } {
                let t = Instant::now();
                match b.capture() {
                    Ok(_) => times.push(t.elapsed().as_secs_f64() * 1000.0),
                    Err(e) => err = Some(format!("{e:#}")),
                }
            }
            match err {
                Some(e) if times.is_empty() => {
                    failures += 1;
                    line(Some(false), "Capture", e)
                }
                _ if taken => line(None, "Capture", "in use by the running phase; quit it to test it here"),
                _ => line(Some(true), "Capture", format!("{} · median {:.1} ms", b.capture_kind(), median(times))),
            }
            let t = Instant::now();
            match b.snapshot(200) {
                Ok(s) => line(
                    Some(true),
                    screen_text,
                    format!(
                        "{} elements, {} windows in {} ms · active: {}",
                        s.elements.len(),
                        s.windows.len(),
                        t.elapsed().as_millis(),
                        s.active_window
                    ),
                ),
                Err(e) => {
                    failures += 1;
                    line(Some(false), screen_text, format!("{e:#}"))
                }
            }
            let note = uia_error();
            if !note.is_empty() {
                line(Some(false), "UIA note", note);
            }
        }
        Err(e) => {
            failures += 1;
            line(Some(false), "Desktop control", format!("{e:#}"));
        }
    }

    #[cfg(not(windows))]
    {
        match wry::webview_version() {
            Ok(v) => line(Some(true), "Web page", format!("WebKit {v}")),
            Err(e) => line(None, "Web page", format!("WebKit: {e}")),
        }
        match crate::stt::find_browser() {
            Some((p, n)) => line(Some(true), "Listening", format!("{n} ({})", p.display())),
            None => line(None, "Listening", "neither Chrome nor Edge: only the offline model can listen"),
        }
    }

    #[cfg(windows)]
    {
        match wry::webview_version() {
            Ok(v) => line(Some(true), "WebView2", v),
            Err(e) => {
                failures += 1;
                line(Some(false), "WebView2", format!("not found ({e}) — https://go.microsoft.com/fwlink/p/?LinkId=2124703"))
            }
        }
        let wv = crate::paths::exe_path().with_file_name("WebView2Loader.dll");
        if !wv.exists() {
            line(None, "WebView2Loader", format!("{} missing (needed by the GNU build)", wv.display()));
        }
    }
    line(None, "Hotkey", crate::gui::hotkey_report());

    match crate::state::read_alive() {
        Some((info, _)) => line(
            Some(true),
            "phase app",
            format!("running (pid {}, ui :{}, mcp :{}{})", info.pid, info.port, info.mcp_port, if info.headless { ", headless" } else { "" }),
        ),
        None => line(None, "phase app", "not running"),
    }

    let clients = crate::eng::clients::list(&exe);
    let configured: Vec<String> = clients
        .iter()
        .filter(|c| c.get("configured").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    line(
        Some(!configured.is_empty()),
        "MCP clients",
        if configured.is_empty() {
            format!("none configured — {} connect antigravity --write", if cfg!(windows) { "phase.exe" } else { "phase" })
        } else {
            format!("configured in {}", configured.join(", "))
        },
    );
    line(None, "MCP command", format!("\"{}\" mcp", exe.display()));
    line(None, "Logs", crate::paths::logs_dir().display().to_string());
    println!();
    if failures == 0 {
        println!("All checks passed.");
        0
    } else {
        println!("{failures} check(s) failed.");
        1
    }
}
