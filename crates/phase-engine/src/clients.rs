//! MCP client config writers — `phase.exe connect <client> [--write]` and the UI's
//! "Connect to Antigravity" button (port of phase/clients.py).
//!
//! Every client gets the stdio entry `{"command": "<abs phase.exe>", "args": ["mcp"]}`.
//! `write` makes a timestamped backup, keeps every other server, and replaces `phase`.
//! Unparseable files are never touched.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const CLIENTS: [&str; 7] = ["antigravity", "claude-desktop", "claude-code", "cursor", "gemini-cli", "codex", "vscode"];

pub fn label(client: &str) -> &'static str {
    match client {
        "antigravity" => "Antigravity",
        "claude-desktop" => "Claude Desktop",
        "claude-code" => "Claude Code",
        "cursor" => "Grok Build (Cursor)",
        "gemini-cli" => "Gemini CLI",
        "codex" => "Codex",
        "vscode" => "VS Code",
        _ => "?",
    }
}

/// Where the user's config files live.
#[derive(Debug, Clone)]
pub struct Dirs {
    pub home: PathBuf,
    pub appdata: PathBuf,
}

impl Dirs {
    pub fn real() -> Dirs {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
        Dirs { home, appdata }
    }
}

pub fn config_path_in(client: &str, d: &Dirs) -> Option<PathBuf> {
    let h = &d.home;
    Some(match client {
        "antigravity" => h.join(".gemini").join("config").join("mcp_config.json"),
        "claude-desktop" => {
            if cfg!(windows) {
                d.appdata.join("Claude").join("claude_desktop_config.json")
            } else if cfg!(target_os = "macos") {
                h.join("Library/Application Support/Claude/claude_desktop_config.json")
            } else {
                h.join(".config/Claude/claude_desktop_config.json")
            }
        }
        "cursor" => h.join(".cursor").join("mcp.json"),
        "gemini-cli" => h.join(".gemini").join("settings.json"),
        "codex" => std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| h.join(".codex")).join("config.toml"),
        "vscode" => {
            if cfg!(windows) {
                d.appdata.join("Code").join("User").join("mcp.json")
            } else if cfg!(target_os = "macos") {
                h.join("Library/Application Support/Code/User/mcp.json")
            } else {
                h.join(".config/Code/User/mcp.json")
            }
        }
        // Claude Code keeps user-scope servers in ~/.claude.json
        "claude-code" => h.join(".claude.json"),
        _ => return None,
    })
}

pub fn entry(exe: &Path) -> Value {
    json!({"command": exe.to_string_lossy(), "args": ["mcp"]})
}

/// Strip `//` and `/* */` comments and trailing commas (strings are preserved).
pub fn strip_jsonc(text: &str) -> String {
    let b: Vec<char> = text.chars().collect();
    let (mut out, mut i, n, mut in_str) = (String::with_capacity(text.len()), 0usize, b.len(), false);
    while i < n {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < n {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == '/' && i + 1 < n && b[i + 1] == '/' {
            while i < n && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < n && b[i + 1] == '*' {
            i += 2;
            while i + 1 < n && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(n);
        } else {
            out.push(c);
            i += 1;
        }
    }
    // trailing commas before } or ]
    let re = regex::Regex::new(r",(\s*[}\]])").unwrap();
    re.replace_all(&out, "$1").to_string()
}

fn load_json(p: &Path) -> Result<Map<String, Value>> {
    let raw = match std::fs::read(p) {
        Ok(b) => String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string(),
        Err(_) => return Ok(Map::new()),
    };
    if raw.trim().is_empty() {
        return Ok(Map::new());
    }
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(_) => serde_json::from_str(&strip_jsonc(&raw)).map_err(|e| anyhow!("{e}"))?,
    };
    match v {
        Value::Object(m) => Ok(m),
        _ => bail!("root is not a JSON object"),
    }
}

fn servers_key(client: &str) -> &'static str {
    if client == "vscode" {
        "servers"
    } else {
        "mcpServers"
    }
}

pub fn merged_json(client: &str, mut cur: Map<String, Value>, exe: &Path) -> Result<Map<String, Value>> {
    let key = servers_key(client);
    let servers = cur.entry(key.to_string()).or_insert_with(|| json!({}));
    let Value::Object(s) = servers else { bail!("'{key}' is not an object") };
    let mut e = entry(exe);
    if client == "vscode" {
        e["type"] = json!("stdio");
    }
    s.insert("phase".into(), e);
    Ok(cur)
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub fn codex_block(exe: &Path) -> String {
    format!(
        "[mcp_servers.phase]\ncommand = {}\nargs = [\"mcp\"]\nstartup_timeout_sec = 30\ntool_timeout_sec = 300\n",
        toml_str(&exe.to_string_lossy())
    )
}

/// Replace/add only `[mcp_servers.phase]` (and its sub-tables); drop the legacy table.
pub fn merged_codex(text: &str, exe: &Path) -> String {
    let hdr = regex::Regex::new(r#"^\s*\[\[?\s*([^\]]+?)\s*\]\]?\s*(#.*)?$"#).unwrap();
    let mut out: Vec<&str> = Vec::new();
    let mut skipping = false;
    for ln in text.lines() {
        if let Some(m) = hdr.captures(ln) {
            let name = m[1].replace(['"', '\''], "");
            let name = name.trim();
            skipping = name == "mcp_servers.phase" || name.starts_with("mcp_servers.phase.");
        }
        if !skipping {
            out.push(ln);
        }
    }
    let body = out.join("\n");
    let body = body.trim_end();
    if body.is_empty() {
        codex_block(exe)
    } else {
        format!("{body}\n\n{}", codex_block(exe))
    }
}

pub fn claude_code_args(exe: &Path) -> Vec<String> {
    vec![
        "mcp".into(),
        "add".into(),
        "--scope".into(),
        "user".into(),
        "--transport".into(),
        "stdio".into(),
        "phase".into(),
        "--".into(),
        exe.to_string_lossy().to_string(),
        "mcp".into(),
    ]
}

fn quote(a: &str) -> String {
    if a.contains(' ') || a.contains('\\') {
        format!("\"{a}\"")
    } else {
        a.to_string()
    }
}

/// The snippet to show (nothing is written).
pub fn render(client: &str, exe: &Path) -> Result<(PathBuf, String)> {
    render_in(client, exe, &Dirs::real())
}

pub fn render_in(client: &str, exe: &Path, d: &Dirs) -> Result<(PathBuf, String)> {
    let p = config_path_in(client, d).ok_or_else(|| anyhow!("unknown client: {client} (one of {})", CLIENTS.join(", ")))?;
    let text = match client {
        "claude-code" => {
            let mut v = vec!["claude".to_string()];
            v.extend(claude_code_args(exe));
            v.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
        }
        "codex" => codex_block(exe),
        _ => serde_json::to_string_pretty(&Value::Object(merged_json(client, Map::new(), exe)?))?,
    };
    Ok((p, text))
}

fn backup(p: &Path) -> Option<PathBuf> {
    if !p.is_file() {
        return None;
    }
    let name = p.file_name()?.to_string_lossy().to_string();
    let b = p.with_file_name(format!("{name}.bak-{}", crate::util::stamp()));
    std::fs::copy(p, &b).ok().map(|_| b)
}

fn write_atomic(p: &Path, text: &str) -> Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let tmp = p.with_file_name(format!("{}.phase-tmp", p.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()));
    std::fs::write(&tmp, text).with_context(|| format!("write {}", tmp.display()))?;
    std::fs::rename(&tmp, p).with_context(|| format!("replace {}", p.display()))?;
    Ok(())
}

/// Write the config; returns the file that was changed.
pub fn write(client: &str, exe: &Path) -> Result<PathBuf> {
    write_in(client, exe, &Dirs::real())
}

pub fn write_in(client: &str, exe: &Path, d: &Dirs) -> Result<PathBuf> {
    let p = config_path_in(client, d).ok_or_else(|| anyhow!("unknown client: {client} (one of {})", CLIENTS.join(", ")))?;
    if client == "claude-code" {
        return write_claude_code(exe, &p);
    }
    let new = if client == "codex" {
        let text = std::fs::read_to_string(&p).unwrap_or_default();
        merged_codex(&text, exe)
    } else {
        let cur = load_json(&p).map_err(|e| {
            let snippet = render_in(client, exe, d).map(|r| r.1).unwrap_or_default();
            anyhow!("{} could not be parsed ({e}); the file was not touched. Add this by hand:\n{snippet}", p.display())
        })?;
        serde_json::to_string_pretty(&Value::Object(merged_json(client, cur, exe)?))? + "\n"
    };
    backup(&p);
    write_atomic(&p, &new)?;
    Ok(p)
}

/// Claude Code: use its own CLI when available (`claude mcp add --scope user`), otherwise edit
/// `~/.claude.json` directly (only `mcpServers.phase`).
fn write_claude_code(exe: &Path, p: &Path) -> Result<PathBuf> {
    if let Some(claude) = crate::connectors::find_exe(&["claude"], &std::env::var("PHASE_CLAUDE_PATH").unwrap_or_default()) {
        let launcher = crate::connectors::resolve_launcher(&claude);
        let run = |args: &[String]| -> std::io::Result<std::process::Output> {
            let mut c = std::process::Command::new(&launcher[0]);
            c.args(&launcher[1..]).args(args);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            c.output()
        };
        let _ = run(&["mcp".into(), "remove".into(), "--scope".into(), "user".into(), "phase".into()]);
        if let Ok(out) = run(&claude_code_args(exe)) {
            if out.status.success() {
                return Ok(p.to_path_buf());
            }
            let msg = String::from_utf8_lossy(if out.stderr.is_empty() { &out.stdout } else { &out.stderr }).trim().to_string();
            log::warn!("claude mcp add failed: {msg}");
        }
    }
    // fallback: edit ~/.claude.json
    let cur = load_json(p).map_err(|e| anyhow!("{} could not be parsed ({e}); the file was not touched", p.display()))?;
    let merged = merged_json("claude-code", cur, exe)?;
    backup(p);
    write_atomic(p, &(serde_json::to_string_pretty(&Value::Object(merged))? + "\n"))?;
    Ok(p.to_path_buf())
}

fn same_exe(a: &str, exe: &Path) -> bool {
    let b = exe.to_string_lossy();
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// `[{id, label, configured, path}]` — configured = a `phase` entry pointing at this exe exists.
pub fn list(exe: &Path) -> Vec<Value> {
    list_in(exe, &Dirs::real())
}

pub fn list_in(exe: &Path, d: &Dirs) -> Vec<Value> {
    CLIENTS
        .iter()
        .map(|c| {
            let p = config_path_in(c, d).unwrap_or_default();
            let configured = if *c == "codex" {
                std::fs::read_to_string(&p)
                    .map(|t| t.contains("[mcp_servers.phase]") && t.contains(&*toml_str(&exe.to_string_lossy())))
                    .unwrap_or(false)
            } else {
                load_json(&p)
                    .ok()
                    .and_then(|m| m.get(servers_key(c)).and_then(|s| s.get("phase")).cloned())
                    .and_then(|e| e.get("command").and_then(|v| v.as_str()).map(|s| same_exe(s, exe)))
                    .unwrap_or(false)
            };
            json!({"id": c, "label": label(c), "configured": configured, "path": p.to_string_lossy(), "exists": p.is_file()})
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs() -> Dirs {
        let root = std::env::temp_dir().join(format!("phase-clients-{}", crate::util::short_id()));
        std::fs::create_dir_all(&root).unwrap();
        Dirs { home: root.join("home"), appdata: root.join("appdata") }
    }

    #[test]
    fn antigravity_merge_keeps_others_and_drops_legacy() {
        let d = dirs();
        let exe = PathBuf::from(r"D:\Apps\phase\phase.exe");
        let p = config_path_in("antigravity", &d).unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            &p,
            r#"{
  // user comment
  "mcpServers": {
    "colab-mcp": {"command": "C:\\Users\\A\\.local\\bin\\colab-mcp.exe", "args": []},
    "phase": {"command": "python.exe", "args": ["-m", "phase", "mcp"]},
  },
  "other": 1
}"#,
        )
        .unwrap();
        assert!(!list_in(&exe, &d)[0]["configured"].as_bool().unwrap());
        let out = write_in("antigravity", &exe, &d).unwrap();
        assert_eq!(out, p);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert!(v["mcpServers"]["colab-mcp"].is_object());
        assert_eq!(v["mcpServers"]["phase"], json!({"command": r"D:\Apps\phase\phase.exe", "args": ["mcp"]}));
        assert_eq!(v["other"], 1);
        let backups = std::fs::read_dir(p.parent().unwrap()).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains(".bak-")).count();
        assert_eq!(backups, 1);
        assert!(list_in(&exe, &d)[0]["configured"].as_bool().unwrap());
    }

    #[test]
    fn refuses_unparseable_and_creates_missing() {
        let d = dirs();
        let exe = PathBuf::from("/x/phase");
        let p = config_path_in("cursor", &d).unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "{ this is not json").unwrap();
        assert!(write_in("cursor", &exe, &d).unwrap_err().to_string().contains("not touched"));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ this is not json");
        let p2 = write_in("vscode", &exe, &d).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p2).unwrap()).unwrap();
        assert_eq!(v["servers"]["phase"]["type"], "stdio");
    }

    #[test]
    fn codex_toml_only_touches_phase() {
        let exe = PathBuf::from(r"C:\p\phase.exe");
        let t = "model = \"o\"\n\n[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.phase]\ncommand = \"old\"\n[mcp_servers.phase.env]\nA = \"1\"\n\n[profiles.a]\nx = 1\n";
        let m = merged_codex(t, &exe);
        assert!(m.contains("[mcp_servers.other]") && m.contains("[profiles.a]"));
        assert!(!m.contains("old") && !m.contains("A = \"1\""));
        assert!(m.contains("command = \"C:\\\\p\\\\phase.exe\""));
        assert_eq!(m.matches("[mcp_servers.phase]").count(), 1);
    }

    #[test]
    fn jsonc() {
        assert_eq!(strip_jsonc("{\"a\": \"//x\", /* c */ \"b\": [1,2,],}"), "{\"a\": \"//x\",  \"b\": [1,2]}");
    }
}
