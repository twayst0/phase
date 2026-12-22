//! Local server of the app (and of `engine --headless`):
//!
//! * HTTP on `127.0.0.1:<port>`: `GET /` (the embedded UI), `GET /health`, `WS /ws?t=<ui token>`.
//! * MCP pipe on `127.0.0.1:<mcp_port>`: the client sends `<token>\n`, we answer `PHASE_MCP_OK\n`,
//!   then the socket carries newline-delimited JSON-RPC handled by `Engine::serve_mcp`
//!   (`phase.exe mcp` copies its stdin/stdout to it byte for byte).
//!
//! Both listen on loopback only; the WS needs the per-run UI token and a matching Origin/Host, the
//! pipe needs the MCP token from `%APPDATA%\phase\engine.token`.

use crate::eng::Engine;
use crate::state::{token_eq, PIPE_OK};
use anyhow::{Context, Result};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};

/// The UI, embedded at compile time.
pub const INDEX_HTML: &str = include_str!("../../../ui/index.html");
/// The speech-recognition page for phase's invisible browser window (see stt.rs).
pub const STT_HTML: &str = include_str!("stt.html");
pub const TTS_HTML: &str = include_str!("tts.html");
const FAVICON: &[u8] = include_bytes!("../../../brand/icon-32.png");

/// Commands that must never wait behind a long-running one.
const URGENT: [&str; 6] = ["stop", "resume", "answer", "confirm_reply", "pause", "say_event"];

#[derive(Clone)]
struct AppState {
    engine: Arc<Engine>,
    ui_token: Arc<String>,
    port: u16,
}

pub struct Server {
    pub port: u16,
    pub mcp_port: u16,
    pub ui_token: String,
    pub mcp_token: String,
}

/// Bind both listeners and start serving. Must be called inside the tokio runtime.
pub async fn start(engine: Arc<Engine>, port: u16, ui_token: Option<String>) -> Result<Server> {
    let http = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
        .await
        .with_context(|| format!("cannot listen on 127.0.0.1:{port}"))?;
    let port = http.local_addr()?.port();
    let pipe = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let mcp_port = pipe.local_addr()?.port();
    let ui_token = ui_token.filter(|t| !t.is_empty()).unwrap_or_else(crate::state::random_token);
    let mcp_token = crate::state::random_token();

    let st = AppState { engine: engine.clone(), ui_token: Arc::new(ui_token.clone()), port };
    let app = Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route("/health", get(|| async { "ok" }))
        .route("/favicon.ico", get(favicon))
        .route("/ws", get(ws))
        .route("/stt", get(stt_page))
        .route("/tts", get(tts_page))
        .route("/voice", post(voice).layer(DefaultBodyLimit::max(24 << 20)))
        .with_state(st);
    // voice events (download progress, server state) go to every UI client
    {
        let e = engine.clone();
        crate::voice::get().set_emit(Arc::new(move |v: Value| {
            let ty = v.get("type").and_then(Value::as_str).unwrap_or("voice_state").to_string();
            e.emit_app(&ty, v);
        }));
    }
    // browser speech recognition: its events go to every client (the UI and the stt page)
    {
        let e = engine.clone();
        crate::stt::get().set_emit(Arc::new(move |ty: &str, v: Value| e.emit_app(ty, v)));
    }
    // … and the natural voice's (v1.7)
    {
        let e = engine.clone();
        crate::tts::get().set_emit(Arc::new(move |ty: &str, v: Value| {
            if ty == "tts" {
                // the words on the screen follow the voice (phase 1)
                e.voice_event(&v);
                if v["state"] == "word" {
                    return;
                }
            }
            e.emit_app(ty, v)
        }));
    }
    tokio::spawn(async move {
        if let Err(e) = axum::serve(http, app).await {
            log::error!("http server stopped: {e}");
        }
    });
    let tok = mcp_token.clone();
    tokio::spawn(async move { accept_pipes(pipe, engine, tok).await });
    log::info!("server: http://127.0.0.1:{port}/ · mcp pipe 127.0.0.1:{mcp_port}");
    Ok(Server { port, mcp_port, ui_token, mcp_token })
}

// ───────────────────────── HTTP ─────────────────────────

fn host_ok(headers: &HeaderMap, port: u16) -> bool {
    match headers.get(header::HOST).and_then(|h| h.to_str().ok()) {
        Some(h) => h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"),
        None => false,
    }
}

/// Browsers always send Origin on WebSocket requests; it must be our own page.
pub fn origin_ok(origin: Option<&str>, port: u16) -> bool {
    match origin {
        None => true, // non-browser clients (tests, tools) — the token still applies
        Some(o) => o == format!("http://127.0.0.1:{port}") || o == format!("http://localhost:{port}"),
    }
}

async fn index(State(st): State<AppState>, headers: HeaderMap) -> Response {
    if !host_ok(&headers, st.port) {
        return (StatusCode::FORBIDDEN, "bad host").into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        INDEX_HTML,
    )
        .into_response()
}

/// `POST /voice?t=<ui token>[&lang=tr]` with a 16 kHz mono WAV body → `{"text": "…"}` from the
/// local whisper.cpp server (or `{"error": code, "message": …}`).
async fn voice(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Bytes) -> Response {
    let token_ok = q.get("t").is_some_and(|t| token_eq(t, &st.ui_token));
    let origin = headers.get(header::ORIGIN).and_then(|h| h.to_str().ok());
    if !token_ok || !host_ok(&headers, st.port) || !origin_ok(origin, st.port) {
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let json_resp = |code: StatusCode, v: Value| {
        (code, [(header::CONTENT_TYPE, "application/json; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], v.to_string()).into_response()
    };
    if body.len() < 44 || &body[..4] != b"RIFF" {
        return json_resp(StatusCode::BAD_REQUEST, serde_json::json!({"error": "bad_audio", "message": "expected a WAV body"}));
    }
    let v = crate::voice::get();
    if !v.is_installed() {
        return json_resp(StatusCode::CONFLICT, serde_json::json!({"error": "voice_missing", "message": "speech model not installed"}));
    }
    let setting = st.engine.setting("voice.lang");
    let ui = st.engine.setting("ui.lang");
    let lang = q
        .get("lang")
        .map(String::as_str)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::voice::pick_lang(setting.as_str().unwrap_or(""), ui.as_str().unwrap_or("en")));
    let t0 = std::time::Instant::now();
    match v.transcribe(body.to_vec(), &lang).await {
        Ok(text) => {
            log::info!("voice: {} bytes → {} chars in {} ms ({lang})", body.len(), text.chars().count(), t0.elapsed().as_millis());
            json_resp(StatusCode::OK, serde_json::json!({"text": text, "ms": t0.elapsed().as_millis() as u64, "lang": lang}))
        }
        Err(e) => {
            log::warn!("voice: {e:#}");
            json_resp(StatusCode::SERVICE_UNAVAILABLE, serde_json::json!({"error": "voice_failed", "message": format!("{e:#}").lines().next().unwrap_or("").to_string()}))
        }
    }
}

async fn stt_page(st: State<AppState>, headers: HeaderMap) -> Response {
    own_page(st, headers, STT_HTML)
}

async fn tts_page(st: State<AppState>, headers: HeaderMap) -> Response {
    own_page(st, headers, TTS_HTML)
}

fn own_page(State(st): State<AppState>, headers: HeaderMap, html: &'static str) -> Response {
    if !host_ok(&headers, st.port) {
        return (StatusCode::FORBIDDEN, "bad host").into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        html,
    )
        .into_response()
}

async fn favicon() -> Response {
    ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], FAVICON).into_response()
}

async fn ws(
    State(st): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let token_ok = q.get("t").is_some_and(|t| token_eq(t, &st.ui_token));
    let origin = headers.get(header::ORIGIN).and_then(|h| h.to_str().ok());
    if !token_ok || !host_ok(&headers, st.port) || !origin_ok(origin, st.port) {
        log::warn!("ws rejected (token ok: {token_ok}, origin: {origin:?})");
        return (StatusCode::FORBIDDEN, "forbidden").into_response();
    }
    let (port, token) = (st.port, st.ui_token.clone());
    upgrade
        .max_message_size(8 << 20)
        .on_upgrade(move |sock| ws_client(st.engine, sock, port, token))
}

async fn ws_client(engine: Arc<Engine>, sock: WebSocket, port: u16, token: Arc<String>) {
    let (mut is_stt_page, mut is_tts_page) = (false, false);
    let (mut sink, mut stream) = sock.split();
    let (out_tx, mut out_rx) = mpsc::channel::<String>(512);
    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if sink.send(Message::Text(m.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let _ = out_tx.send(engine.hello().to_string()).await;

    // engine events → this client
    let mut events = engine.subscribe();
    let ev_tx = out_tx.clone();
    let forward = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(ev) => {
                    if ev_tx.send(ev.to_string()).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(n)) => log::warn!("ws client lagged, {n} events dropped"),
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // commands: in order, except urgent ones which never wait behind a long command
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<Value>(128);
    let (eng, reply_tx) = (engine.clone(), out_tx.clone());
    let worker = tokio::spawn(async move {
        while let Some(v) = cmd_rx.recv().await {
            if let Some(r) = eng.handle_ui(v).await {
                let _ = reply_tx.send(r.to_string()).await;
            }
        }
    });

    while let Some(Ok(msg)) = stream.next().await {
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        if kind.starts_with("voice_") {
            if let Some(r) = crate::voice::get().handle(&v) {
                let _ = out_tx.send(r.to_string()).await;
            }
            continue;
        }
        if kind.starts_with("stt_") {
            crate::stt::get().handle(&v, port, &token, &mut is_stt_page);
            continue;
        }
        if kind.starts_with("tts_") {
            crate::tts::get().handle(&v, port, &token, &mut is_tts_page);
            continue;
        }
        if URGENT.contains(&kind.as_str()) {
            let (eng, tx) = (engine.clone(), out_tx.clone());
            tokio::spawn(async move {
                if let Some(r) = eng.handle_ui(v).await {
                    let _ = tx.send(r.to_string()).await;
                }
            });
        } else if cmd_tx.send(v).await.is_err() {
            break;
        }
    }
    if is_stt_page {
        crate::stt::get().page_gone();
    }
    if is_tts_page {
        crate::tts::get().page_gone();
    }
    forward.abort();
    worker.abort();
    drop(out_tx);
    let _ = writer.await;
}

// ───────────────────────── MCP pipe ─────────────────────────

async fn accept_pipes(listener: TcpListener, engine: Arc<Engine>, token: String) {
    let token = Arc::new(token);
    loop {
        let (stream, addr) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!("mcp pipe accept: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        if !addr.ip().is_loopback() {
            continue;
        }
        let (engine, token) = (engine.clone(), token.clone());
        tokio::spawn(async move {
            if let Err(e) = pipe_session(engine, stream, &token).await {
                log::info!("mcp pipe session ended: {e:#}");
            }
        });
    }
}

/// Read one `\n`-terminated line byte by byte (no read-ahead: the rest belongs to JSON-RPC).
pub async fn read_line_raw<R: tokio::io::AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<String> {
    let mut buf = Vec::with_capacity(80);
    loop {
        let mut b = [0u8; 1];
        let n = r.read(&mut b).await?;
        if n == 0 {
            anyhow::bail!("closed before end of line");
        }
        if b[0] == b'\n' {
            break;
        }
        if buf.len() >= max {
            anyhow::bail!("line too long");
        }
        buf.push(b[0]);
    }
    Ok(String::from_utf8_lossy(&buf).trim().to_string())
}

async fn pipe_session(engine: Arc<Engine>, mut stream: TcpStream, token: &str) -> Result<()> {
    let _ = stream.set_nodelay(true);
    let line = tokio::time::timeout(Duration::from_secs(3), read_line_raw(&mut stream, 256))
        .await
        .context("token timeout")??;
    // "<token>" or "<token> session=<n>" (the warm agent process it belongs to, v1.6)
    let (key, rest) = line.split_once(' ').unwrap_or((&line, ""));
    let session = rest.trim().strip_prefix("session=").and_then(|n| n.parse::<u64>().ok());
    if !token_eq(key, token) {
        let _ = stream.write_all(b"PHASE_MCP_DENIED\n").await;
        anyhow::bail!("bad token");
    }
    stream.write_all(format!("{PIPE_OK}\n").as_bytes()).await?;
    log::info!("mcp pipe client connected{}", session.map(|n| format!(" (agent session #{n})")).unwrap_or_default());
    let (r, w) = stream.into_split();
    engine.mcp_client_opened();
    let res = engine.serve_mcp_for(session, r, w).await;
    engine.mcp_client_closed();
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_and_ui() {
        assert!(origin_ok(None, 5));
        assert!(origin_ok(Some("http://127.0.0.1:5"), 5));
        assert!(origin_ok(Some("http://localhost:5"), 5));
        assert!(!origin_ok(Some("http://127.0.0.1:6"), 5));
        assert!(!origin_ok(Some("https://evil.example"), 5));
        assert!(!origin_ok(Some("null"), 5));
        assert!(INDEX_HTML.contains("<html") || INDEX_HTML.contains("<!doctype") || INDEX_HTML.contains("<!DOCTYPE"));
    }

    #[tokio::test]
    async fn raw_line_reader_stops_at_newline() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(b"tok123\n{\"jsonrpc\"").await.unwrap();
        assert_eq!(read_line_raw(&mut b, 64).await.unwrap(), "tok123");
        let mut rest = [0u8; 10];
        b.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"{\"jsonrpc\"");
    }
}
