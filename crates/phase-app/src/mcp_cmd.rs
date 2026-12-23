//! `phase.exe mcp` — the MCP stdio server MCP clients launch.
//!
//! 1. The app runs → copy stdin/stdout to its MCP pipe byte for byte (one engine, one cursor, every
//!    action visible in the bar).
//! 2. It doesn't → start `phase.exe --background`, wait ≤ 6 s, then pipe.
//! 3. Still nothing → standalone: the engine runs inside this process.
//!
//! stdout carries ONLY JSON-RPC. Logs go to `%LOCALAPPDATA%\phase\logs\mcp.log` and stderr.

use crate::eng::{Engine, EngineOptions};
use crate::server::read_line_raw;
use crate::state::PIPE_OK;
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub fn run(fake: bool, standalone: bool) -> i32 {
    crate::logging::init("mcp", true);
    crate::logging::install_panic_hook(false);
    log::info!(
        "phase {} mcp (pid {}, fake {fake}, standalone {standalone})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    // an agent process that starts in the background hands its low priority down: every action
    // goes through this one (v1.6)
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, NORMAL_PRIORITY_CLASS};
        SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
    if !fake {
        crate::platform::init_process();
    }
    crate::main_loop::run(move || work(fake, standalone))
}

fn work(fake: bool, standalone: bool) -> i32 {
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("phase-mcp")
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            log::error!("tokio: {e}");
            return 1;
        }
    };
    let code = match rt.block_on(main_async(fake, standalone)) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("mcp: {e:#}");
            1
        }
    };
    log::logger().flush();
    // stdin may still be blocked in a reader thread; don't wait for it
    std::process::exit(code);
}

async fn main_async(fake: bool, standalone: bool) -> Result<()> {
    if !standalone && !fake {
        let autostart = std::env::var_os("PHASE_NO_AUTOSTART").is_none();
        match connect_app(autostart).await {
            Ok(stream) => {
                log::info!("piping to the running phase app");
                return pipe_stdio(stream).await;
            }
            Err(e) => log::warn!("phase app not reachable ({e:#}); running the engine in this process"),
        }
    }
    standalone_serve(fake).await
}

/// Connect to the running app's MCP pipe and pass the token handshake.
pub async fn try_pipe() -> Result<TcpStream> {
    let (info, token) = crate::state::read().context("no engine.json (app not running)")?;
    let mut s = tokio::time::timeout(
        Duration::from_millis(800),
        TcpStream::connect(("127.0.0.1", info.mcp_port)),
    )
    .await
    .context("connect timeout")??;
    let _ = s.set_nodelay(true);
    // started by a warm agent process of the app: it says whose calls these are (v1.6)
    let who = std::env::var("PHASE_SESSION").ok().and_then(|v| v.trim().parse::<u64>().ok()).map(|n| format!(" session={n}")).unwrap_or_default();
    s.write_all(format!("{token}{who}\n").as_bytes()).await?;
    let line = tokio::time::timeout(Duration::from_secs(3), read_line_raw(&mut s, 64))
        .await
        .context("handshake timeout")??;
    anyhow::ensure!(line == PIPE_OK, "pipe refused ({line})");
    Ok(s)
}

pub(crate) async fn connect_app(autostart: bool) -> Result<TcpStream> {
    match try_pipe().await {
        Ok(s) => return Ok(s),
        Err(e) if !autostart => return Err(e),
        Err(e) => log::info!("{e:#}; starting phase in the background"),
    }
    spawn_background()?;
    let deadline = Instant::now() + Duration::from_secs(if cfg!(windows) { 6 } else { 12 });
    loop {
        tokio::time::sleep(Duration::from_millis(150)).await;
        match try_pipe().await {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() >= deadline => return Err(e.context("the app did not come up in time")),
            Err(_) => {}
        }
    }
}

/// Our stdin/stdout are the MCP client's pipes. Make them non-inheritable before spawning
/// anything: a child holding a copy of the stdout pipe would keep the client waiting for EOF after
/// we exit (and under Wine it even breaks our own stdin).
#[cfg(windows)]
fn make_std_handles_private() {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            let h = GetStdHandle(id);
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// Start `phase.exe --background`, detached so it outlives this MCP process.
///
/// On Windows this goes through ShellExecuteW: the new process inherits no handles at all (our
/// stdin/stdout are the MCP client's pipes; a child holding them would break the session or keep
/// the client waiting for EOF), is not part of our job and gets no console.
fn spawn_background() -> Result<()> {
    let exe = crate::paths::exe_path();
    #[cfg(windows)]
    {
        make_std_handles_private();
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
        let w = |s: &std::ffi::OsStr| s.encode_wide().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (op, file, args) = (w("open".as_ref()), w(exe.as_os_str()), w("--background".as_ref()));
        let dir = exe.parent().map(|d| w(d.as_os_str()));
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                args.as_ptr(),
                dir.as_ref().map(|d| d.as_ptr()).unwrap_or(std::ptr::null()),
                SW_HIDE,
            )
        };
        anyhow::ensure!(r as isize > 32, "ShellExecute({}) failed: {}", exe.display(), r as isize);
        log::info!("started {} --background", exe.display());
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // macOS asks whose child this is before it lets a program see the screen: started by Claude
        // or a terminal, phase would need *their* permission. `open` makes it a program of its own.
        #[cfg(target_os = "macos")]
        if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
            let ok = std::process::Command::new("/usr/bin/open").arg("-g").arg(app).args(["--args", "--background"]).status().is_ok_and(|s| s.success());
            if ok {
                log::info!("started {} --background", app.display());
                return Ok(());
            }
        }
        let mut cmd = std::process::Command::new(&exe);
        // the client may end and take its process group with it; the bar stays
        std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
        let child = cmd
            .arg("--background")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("cannot start {}", exe.display()))?;
        log::info!("started {} --background (pid {})", exe.display(), child.id());
        Ok(())
    }
}

/// Copy stdin → pipe and pipe → stdout until the app closes the session.
async fn pipe_stdio(stream: TcpStream) -> Result<()> {
    let (mut sr, mut sw) = stream.into_split();
    let up = tokio::spawn(async move {
        let mut stdin = tokio::io::stdin();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = stdin.read(&mut buf).await?;
            if n == 0 {
                let _ = sw.shutdown().await;
                return Ok::<(), std::io::Error>(());
            }
            sw.write_all(&buf[..n]).await?;
        }
    });
    let mut stdout = tokio::io::stdout();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = sr.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        stdout.write_all(&buf[..n]).await?;
        stdout.flush().await?;
    }
    up.abort();
    log::info!("pipe closed by the app");
    Ok(())
}

async fn standalone_serve(fake: bool) -> Result<()> {
    let t0 = Instant::now();
    if !fake {
        crate::main_loop::need();
    }
    let p = crate::platform::make(fake, !fake, !fake)?;
    let engine = Engine::new(EngineOptions {
        backend: p.backend,
        overlay: p.overlay,
        watch: p.watch,
        exe_path: crate::paths::exe_path(),
        data_dir: crate::paths::data_dir(),
        ui_attached: false,
    })?;
    log::info!("standalone engine ready in {} ms", t0.elapsed().as_millis());
    let res = engine.serve_mcp(tokio::io::stdin(), tokio::io::stdout()).await;
    engine.shutdown();
    res
}
