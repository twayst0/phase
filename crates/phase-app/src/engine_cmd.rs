//! `phase.exe engine --headless` — engine + local web UI + MCP pipe without a window.

use crate::eng::{Engine, EngineOptions};
use crate::state::EngineInfo;
use anyhow::Result;
use serde_json::json;
use std::io::Write;

pub fn run(fake: bool, port: u16, token: Option<String>) -> i32 {
    crate::logging::init("phase", true);
    crate::logging::install_panic_hook(false);
    crate::platform::init_process();
    crate::main_loop::run(move || work(fake, port, token))
}

fn work(fake: bool, port: u16, token: Option<String>) -> i32 {
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("phase-engine").build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("tokio: {e}");
            return 1;
        }
    };
    let code = match rt.block_on(serve(fake, port, token)) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("engine: {e:#}");
            1
        }
    };
    log::logger().flush();
    std::process::exit(code);
}

async fn serve(fake: bool, port: u16, token: Option<String>) -> Result<()> {
    if !fake {
        crate::main_loop::need();
    }
    let p = crate::platform::make(fake, !fake, !fake)?;
    let exe = crate::paths::exe_path();
    let engine = Engine::new(EngineOptions {
        backend: p.backend,
        overlay: p.overlay,
        watch: p.watch,
        exe_path: exe.clone(),
        data_dir: crate::paths::data_dir(),
        ui_attached: true,
    })?;
    engine.set_app_info(json!({
        "shell": false, "headless": true, "exe": exe, "mcp_command": format!("\"{}\" mcp", exe.display()),
        "hotkey": "", "os": std::env::consts::OS, "os_build": os_build(), "backdrop": "none",
    }));
    let srv = crate::server::start(engine.clone(), port, token).await?;
    let pid = std::process::id();
    crate::state::write(
        &EngineInfo { port: srv.port, mcp_port: srv.mcp_port, pid, version: env!("CARGO_PKG_VERSION").into(), headless: true, qa: false },
        &srv.mcp_token,
    )?;
    let ready = json!({"port": srv.port, "mcp_port": srv.mcp_port, "pid": pid, "token": srv.ui_token});
    let mut out = std::io::stdout();
    let _ = writeln!(out, "PHASE_READY {ready}");
    let _ = out.flush();
    log::info!("headless engine ready: http://127.0.0.1:{}/?t=…", srv.port);
    wait_for_shutdown().await;
    engine.shutdown();
    crate::state::remove_if_ours(pid);
    Ok(())
}

pub fn os_build() -> u32 {
    #[cfg(windows)]
    {
        windows_version::OsVersion::current().build
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Ctrl+C (and SIGTERM on Unix hosts used for tests).
async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
