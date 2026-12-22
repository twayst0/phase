//! `%APPDATA%\phase\engine.json` + `engine.token`: how `phase.exe mcp` finds the running engine.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineInfo {
    /// HTTP/WS port of the UI server.
    pub port: u16,
    /// TCP port of the internal MCP pipe (first line = token, then newline-delimited JSON-RPC).
    pub mcp_port: u16,
    pub pid: u32,
    pub version: String,
    /// true for `phase.exe engine --headless`.
    #[serde(default)]
    pub headless: bool,
    /// Started with PHASE_QA=1 (bar + cursor visible to screen capture).
    #[serde(default)]
    pub qa: bool,
}

pub const PIPE_OK: &str = "PHASE_MCP_OK";

fn write_atomic(path: &Path, body: &str) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path).or_else(|_| {
        let r = std::fs::copy(&tmp, path).map(|_| ());
        let _ = std::fs::remove_file(&tmp);
        r
    })
}

pub fn write(info: &EngineInfo, token: &str) -> std::io::Result<()> {
    // token first: a reader that sees engine.json must also find the matching token
    write_atomic(&crate::paths::engine_token(), token)?;
    write_atomic(
        &crate::paths::engine_json(),
        &serde_json::to_string_pretty(info).map_err(std::io::Error::other)?,
    )
}

pub fn parse(json: &str, token: &str) -> Option<(EngineInfo, String)> {
    let info: EngineInfo = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let token = token.trim().to_string();
    (info.mcp_port != 0 && !token.is_empty()).then_some((info, token))
}

pub fn read() -> Option<(EngineInfo, String)> {
    let json = std::fs::read_to_string(crate::paths::engine_json()).ok()?;
    let token = std::fs::read_to_string(crate::paths::engine_token()).ok()?;
    parse(&json, &token)
}

/// Is the engine described by engine.json actually listening? (engine.json survives a crash/kill)
pub fn alive(info: &EngineInfo) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], info.mcp_port)),
        std::time::Duration::from_millis(300),
    )
    .is_ok()
}

/// engine.json of a live engine only.
pub fn read_alive() -> Option<(EngineInfo, String)> {
    read().filter(|(i, _)| alive(i))
}

/// Remove engine.json if it still describes this process.
pub fn remove_if_ours(pid: u32) {
    if let Some((info, _)) = read() {
        if info.pid != pid {
            return;
        }
    }
    let _ = std::fs::remove_file(crate::paths::engine_json());
    let _ = std::fs::remove_file(crate::paths::engine_token());
}

/// 32 random bytes as hex.
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    if getrandom::fill(&mut b).is_err() {
        // extremely unlikely; still unpredictable enough for a local token
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        b[..16].copy_from_slice(&t.to_le_bytes());
        b[16..20].copy_from_slice(&std::process::id().to_le_bytes());
    }
    crate::shell_core::hex(&b)
}

/// Constant-time comparison for tokens.
pub fn token_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_tokens() {
        let j = r#"{"port":1,"mcp_port":2,"pid":3,"version":"0.4.0"}"#;
        let (i, t) = parse(j, " abc\n").unwrap();
        assert_eq!((i.port, i.mcp_port, i.pid, i.headless, t.as_str()), (1, 2, 3, false, "abc"));
        assert!(parse(j, "  ").is_none());
        assert!(parse(r#"{"port":1,"mcp_port":0,"pid":3,"version":"x"}"#, "t").is_none());
        assert!(parse("{nope", "t").is_none());
        let a = random_token();
        assert_eq!(a.len(), 64);
        assert_ne!(a, random_token());
        assert!(token_eq("abc", "abc") && !token_eq("abc", "abd") && !token_eq("abc", "ab"));
    }
}
