//! Run a subscription agent CLI as a child process, connect it to phase over MCP
//! (`<phase.exe> mcp`, stdio), and turn its JSON-lines stream into UI events.
//!
//! Rules (port of phase/connectors/base.py + clis.py):
//!  - the task text is NEVER put on the command line; it goes through stdin (no Windows .cmd
//!    quoting / injection issues);
//!  - npm .cmd shims are resolved to `node <cli.js>` when possible (no cmd.exe);
//!  - stopping kills the whole process tree (Windows: taskkill /T /F, POSIX: process group).
//!
//! Flag sources (verified for v0.3, see docs/NOTES-engine.md):
//!  - Claude Code: https://code.claude.com/docs/en/cli-reference , …/headless
//!  - Gemini CLI:  https://geminicli.com/docs/cli/cli-reference , stream-json types
//!  - Codex:       https://learn.chatgpt.com/codex/non-interactive-mode , exec_events.rs
//!  - Antigravity CLI (`agy`, v0.6.3): https://antigravity.google/docs/cli/reference , …/headless ,
//!    …/permissions — replaces Gemini CLI for Google accounts (Gemini CLI's "Login with Google"
//!    stopped serving consumer accounts on 18 June 2026).

use crate::os::Os;
use parking_lot::Mutex;
use regex::RegexBuilder;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

pub const SYSTEM_PROMPT: &str = include_str!("system_prompt.md");
pub const RUN_PROMPT: &str = "Carry out the task above on this computer with the phase tools.";

pub type EmitFn = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// JSON pointer on a map ("/a/b").
fn ptr<'a>(obj: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    let mut parts = path.trim_start_matches('/').split('/');
    let first = obj.get(parts.next()?)?;
    parts.try_fold(first, |v, k| v.get(k))
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliKind {
    Claude,
    Gemini,
    Codex,
    /// Google Antigravity CLI (`agy`)
    Agy,
}

#[derive(Clone)]
pub struct RunCtx {
    pub task: String,
    pub exe_path: PathBuf,
    pub model: String,
    pub timeout: Duration,
    pub lang: String,
    /// Appended to the system prompt (the installed-apps list).
    pub hints: String,
}

#[derive(Debug, Clone)]
pub struct Launch {
    pub argv: Vec<String>,
    pub stdin: String,
    pub env: Vec<(String, String)>,
    pub drop_env: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RunResult {
    pub status: String,
    /// stable code for the UI: done | stopped_by_user | cli_missing | spawn_failed | login_required |
    /// mcp_unreachable | timeout | cli_error
    pub code: String,
    pub ok: bool,
    pub summary: String,
    pub steps: u32,
    pub cost: Option<f64>,
    pub duration_ms: u64,
}

/// The system prompt with `hints` (the desktop's own ways and the installed apps) behind it.
pub(crate) fn system_prompt(hints: &str) -> String {
    format!("{}{hints}", Os::told(hints).text(SYSTEM_PROMPT))
}

fn tr(lang: &str, en: &str, tr_: &str) -> String {
    crate::safety::msg(lang, en, tr_)
}

impl CliKind {
    pub fn from_id(id: &str) -> Option<CliKind> {
        match id {
            "claude-code" => Some(CliKind::Claude),
            "gemini-cli" => Some(CliKind::Gemini),
            "codex" => Some(CliKind::Codex),
            "antigravity-cli" | "agy" => Some(CliKind::Agy),
            _ => None,
        }
    }
    pub fn id(&self) -> &'static str {
        match self {
            CliKind::Claude => "claude-code",
            CliKind::Gemini => "gemini-cli",
            CliKind::Codex => "codex",
            CliKind::Agy => "antigravity-cli",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            CliKind::Claude => "Claude",
            CliKind::Gemini => "Gemini",
            CliKind::Codex => "Codex",
            CliKind::Agy => "Antigravity",
        }
    }
    fn names(&self) -> &'static [&'static str] {
        match self {
            CliKind::Claude => &["claude"],
            CliKind::Gemini => &["gemini"],
            CliKind::Codex => &["codex"],
            CliKind::Agy => &["agy"],
        }
    }
    /// `PHASE_CLAUDE_PATH` / `PHASE_GEMINI_PATH` / `PHASE_CODEX_PATH` override the lookup.
    fn env_override(&self) -> &'static str {
        match self {
            CliKind::Claude => "PHASE_CLAUDE_PATH",
            CliKind::Gemini => "PHASE_GEMINI_PATH",
            CliKind::Codex => "PHASE_CODEX_PATH",
            CliKind::Agy => "PHASE_AGY_PATH",
        }
    }
    pub fn exe(&self) -> Option<String> {
        let mut configured = std::env::var(self.env_override()).unwrap_or_default();
        if configured.is_empty() && *self == CliKind::Agy {
            // written by the set-up script: agy was installed after phase started, so its new
            // PATH entry is not in phase's environment yet
            configured = agy_path_file()
                .and_then(|f| std::fs::read_to_string(f).ok())
                .map(|t| t.lines().next().unwrap_or("").trim().trim_matches('"').to_string())
                .unwrap_or_default();
        }
        find_exe(self.names(), &configured)
    }
    pub fn install_hint(&self, lang: &str) -> String {
        match self {
            CliKind::Claude => tr(lang,
                "Claude Code is not installed: https://code.claude.com (then sign in once with `claude` in a terminal)",
                "Claude Code kurulu değil: https://code.claude.com (kurulumdan sonra terminalde `claude` ile giriş yap)"),
            CliKind::Gemini => tr(lang,
                "Gemini CLI is not installed: npm install -g @google/gemini-cli (then sign in with `gemini`)",
                "Gemini CLI kurulu değil: npm install -g @google/gemini-cli (sonra `gemini` ile Google hesabınla giriş yap)"),
            CliKind::Codex => tr(lang,
                "Codex CLI is not installed: npm install -g @openai/codex (then `codex login`)",
                "Codex CLI kurulu değil: npm install -g @openai/codex (sonra `codex` ile ChatGPT hesabınla giriş yap)"),
            CliKind::Agy => tr(lang,
                "Antigravity CLI is not installed: Settings → Agent → Install does it and opens the Google sign-in",
                "Antigravity CLI kurulu değil: Ayarlar → Ajan → Kur, kurar ve Google girişini açar"),
        }
    }
    fn login_hint(&self, lang: &str) -> String {
        match self {
            CliKind::Claude => tr(lang,
                "Claude Code is not signed in: run `claude` in a terminal, sign in with your Claude account, then try again.",
                "Claude Code oturumu yok: bir terminalde `claude` yazıp Claude hesabınla giriş yap, sonra tekrar dene."),
            CliKind::Gemini => tr(lang,
                "Gemini CLI no longer accepts Google sign-in for personal accounts (since 18 June 2026; it needs a paid API key). Choose Antigravity in the agent menu; Settings → Agent → Install sets it up.",
                "Gemini CLI kişisel Google hesaplarıyla girişi 18 Haziran 2026'da kapattı (artık ücretli API anahtarı istiyor). Ajan menüsünden Antigravity'yi seç; Ayarlar → Ajan → Kur kurar."),
            CliKind::Codex => tr(lang,
                "Codex is not signed in: run `codex login` in a terminal, then try again.",
                "Codex oturumu yok: bir terminalde `codex login` ile ChatGPT hesabınla giriş yap, sonra tekrar dene."),
            CliKind::Agy => tr(lang,
                "Antigravity CLI is not signed in: Settings → Agent → Sign in (or `agy login` in a terminal).",
                "Antigravity CLI oturumu yok: Ayarlar → Ajan → Giriş yap (ya da terminalde `agy login`)."),
        }
    }

    /// Command line + stdin for one run. `wd` is a fresh temp dir; `optional` enables settings that
    /// older CLI versions may reject (Codex retries once without them).
    pub fn build(&self, ctx: &RunCtx, launcher: &[String], wd: &Path, optional: bool) -> std::io::Result<Launch> {
        let exe = ctx.exe_path.to_string_lossy().to_string();
        let sys = system_prompt(&ctx.hints);
        let mut argv: Vec<String> = launcher.to_vec();
        let s = |v: &str| v.to_string();
        match self {
            CliKind::Claude => {
                let mcp = json!({"mcpServers": {"phase": {"type": "stdio", "command": exe, "args": ["mcp"]}}});
                std::fs::write(wd.join("mcp.json"), mcp.to_string())?;
                std::fs::write(wd.join("system.md"), &sys)?;
                argv.extend([
                    s("-p"),
                    s("--output-format"), s("stream-json"), s("--verbose"), s("--include-partial-messages"),
                    s("--mcp-config"), wd.join("mcp.json").to_string_lossy().to_string(), s("--strict-mcp-config"),
                    s("--allowedTools"), s("mcp__phase__*"),
                    s("--tools"), s(""),
                    s("--append-system-prompt-file"), wd.join("system.md").to_string_lossy().to_string(),
                    s("--no-session-persistence"),
                ]);
                if !ctx.model.is_empty() {
                    argv.extend([s("--model"), ctx.model.clone()]);
                }
                argv.push(s(RUN_PROMPT));
                // subscription, not API: an ANTHROPIC_API_KEY in the environment would bill the API
                Ok(Launch { argv, stdin: ctx.task.clone(), env: vec![(s("MCP_TIMEOUT"), s("20000"))], drop_env: vec![s("ANTHROPIC_API_KEY")] })
            }
            CliKind::Gemini => {
                let g = wd.join(".gemini");
                std::fs::create_dir_all(&g)?;
                let settings = json!({"mcpServers": {"phase": {"command": exe, "args": ["mcp"], "trust": true, "timeout": 600000}}});
                std::fs::write(g.join("settings.json"), settings.to_string())?;
                std::fs::write(wd.join("GEMINI.md"), &sys)?;
                argv.extend([s("-p"), s(RUN_PROMPT), s("--output-format"), s("stream-json"), s("--allowed-mcp-server-names"), s("phase")]);
                if !ctx.model.is_empty() {
                    argv.extend([s("-m"), ctx.model.clone()]);
                }
                Ok(Launch { argv, stdin: ctx.task.clone(), env: vec![(s("GEMINI_CLI_TRUST_WORKSPACE"), s("true"))], drop_env: vec![] })
            }
            CliKind::Agy => {
                let sf = write_agy_files(&exe, &sys, wd, None)?;
                let prompt = format!("{sys}\n\n---\nTask from the user:\n{}\n\n{RUN_PROMPT}", ctx.task);
                let via_shell = launcher.first().map(|l| {
                    let l = l.to_lowercase();
                    l.ends_with(".cmd") || l.ends_with(".bat")
                }).unwrap_or(false);
                let mut stdin = String::new();
                if via_shell {
                    // a .cmd wrapper would put the task through cmd.exe: send it on stdin instead
                    argv.extend([s("-p"), s("phase"), s("--input-format"), s("stream-json"), s("--output-format"), s("stream-json")]);
                    stdin = json!({"event": "user", "message": {"content": prompt}}).to_string() + "\n";
                } else {
                    // agy is a native exe: the prompt goes on argv safely (no cmd.exe in between)
                    argv.extend([s("-p"), prompt, s("--output-format"), s("stream-json")]);
                }
                if optional {
                    // speed: Gemini 4 Hydrogen (Google's fast model) with a short reasoning budget
                    argv.extend([s("--settings"), sf.to_string_lossy().to_string(), s("--disable-slash-commands")]);
                    let effort_in_name = ["-low", "-medium", "-high", "-xhigh"].iter().any(|e| ctx.model.ends_with(e));
                    if !effort_in_name {
                        argv.extend([s("--effort"), s("low")]);
                    }
                    if !ctx.model.is_empty() {
                        argv.extend([s("--model"), ctx.model.clone()]);
                    }
                }
                // the subscription, not an API key
                Ok(Launch { argv, stdin, env: vec![], drop_env: vec![s("GEMINI_API_KEY"), s("GOOGLE_API_KEY")] })
            }
            CliKind::Codex => {
                std::fs::write(wd.join("AGENTS.md"), &sys)?;
                let sid = "phase_desktop";
                let mut over = vec![
                    format!("mcp_servers.{sid}.command={exe}"),
                    format!("mcp_servers.{sid}.args=[\"mcp\"]"),
                    format!("mcp_servers.{sid}.startup_timeout_sec=30"),
                    format!("mcp_servers.{sid}.tool_timeout_sec=300"),
                    s("approval_policy=never"),
                ];
                if optional {
                    over.push(format!("mcp_servers.{sid}.default_tools_approval_mode=auto"));
                }
                argv.extend([s("exec"), s("--json"), s("--skip-git-repo-check"), s("--ephemeral")]);
                for o in over {
                    argv.extend([s("-c"), o]);
                }
                if !ctx.model.is_empty() {
                    argv.extend([s("-m"), ctx.model.clone()]);
                }
                argv.push(s("-"));
                let stdin = format!("{sys}\n\n---\nTask from the user:\n{}\n", ctx.task);
                Ok(Launch { argv, stdin, env: vec![], drop_env: vec![] })
            }
        }
    }

    pub(crate) fn retry_without_optional(&self, stderr: &str) -> bool {
        let low = stderr.to_lowercase();
        match self {
            CliKind::Codex => low.contains("default_tools_approval_mode") || low.contains("unknown field") || low.contains("unknown variant"),
            // an older agy without --settings / --disable-slash-commands / --effort, or a model name it
            // does not know: once more without the optional flags (and never that model again)
            CliKind::Agy => {
                let bad_model = low.contains("model") && (low.contains("unknown") || low.contains("invalid") || low.contains("not found") || low.contains("not available") || low.contains("unsupported"));
                if bad_model {
                    AGY_MODEL_BAD.store(true, Ordering::SeqCst);
                }
                bad_model
                    || ((low.contains("unknown flag") || low.contains("flag provided but not defined") || low.contains("unknown option") || low.contains("invalid"))
                        && (low.contains("settings") || low.contains("slash") || low.contains("effort")))
            }
            _ => false,
        }
    }

    pub fn parse(&self, obj: &Map<String, Value>, st: &mut ParseState) {
        let s = |v: Option<&Value>| v.and_then(|x| x.as_str()).unwrap_or("").to_string();
        let t = s(obj.get("type"));
        match self {
            CliKind::Claude => match t.as_str() {
                "stream_event" => {
                    let ev = obj.get("event").cloned().unwrap_or(json!({}));
                    let parent = obj.get("parent_tool_use_id").is_some_and(|p| !p.is_null());
                    if ev.get("type").and_then(|v| v.as_str()) == Some("content_block_delta") && !parent {
                        let d = ev.get("delta").cloned().unwrap_or(json!({}));
                        if d.get("type").and_then(|v| v.as_str()) == Some("text_delta") {
                            st.text_delta(d.get("text").and_then(|v| v.as_str()).unwrap_or(""));
                        }
                    }
                }
                "system" => {
                    let sub = s(obj.get("subtype"));
                    if sub == "init" {
                        let servers = obj.get("mcp_servers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                        let ph = servers.iter().find(|x| x.get("name").and_then(|n| n.as_str()) == Some("phase"));
                        let status = ph.and_then(|p| p.get("status")).and_then(|v| v.as_str()).unwrap_or("missing").to_string();
                        st.mcp_ok = Some(status == "connected" || status == "pending");
                        st.emit("info", json!({"text": format!("Claude Code · {} · phase MCP: {status}", s(obj.get("model")))}));
                        if st.mcp_ok == Some(false) {
                            st.error(&format!("phase MCP server could not connect to Claude Code (status: {status})"));
                        }
                        for e in obj.get("mcp_server_errors").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
                            let m = e.get("message").map(crate::util::as_text).unwrap_or_else(|| e.to_string());
                            st.error(&format!("MCP config error: {m}"));
                        }
                    } else if sub == "api_retry" {
                        st.emit("info", json!({"text": format!("Claude API retrying ({}/{}): {}",
                            obj.get("attempt").map(crate::util::as_text).unwrap_or_default(),
                            obj.get("max_retries").map(crate::util::as_text).unwrap_or_default(),
                            obj.get("error").map(crate::util::as_text).unwrap_or_default()), "level": "warning"}));
                    }
                }
                "assistant" => {
                    if obj.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
                        return;
                    }
                    let content = ptr(obj, "/message/content").and_then(|c| c.as_array()).cloned().unwrap_or_default();
                    for block in content {
                        match block.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                            "text" => st.text_final(Some(block.get("text").and_then(|v| v.as_str()).unwrap_or(""))),
                            "thinking" => {
                                let th = block.get("thinking").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                                if !th.is_empty() {
                                    st.emit("thought", json!({"text": th.chars().take(600).collect::<String>()}));
                                }
                            }
                            "tool_use" => {
                                st.text_final(None);
                                st.tool(block.get("name").and_then(|v| v.as_str()).unwrap_or(""), block.get("input"));
                            }
                            _ => {}
                        }
                    }
                }
                "user" => {
                    if let Some(content) = ptr(obj, "/message/content").and_then(|c| c.as_array()) {
                        for block in content {
                            if block.get("type").and_then(|v| v.as_str()) == Some("tool_result")
                                && block.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false)
                            {
                                let txt = match block.get("content") {
                                    Some(Value::String(x)) => x.clone(),
                                    Some(Value::Array(a)) => a
                                        .iter()
                                        .filter_map(|x| x.get("text").and_then(|t| t.as_str()))
                                        .collect::<Vec<_>>()
                                        .join(" "),
                                    _ => String::new(),
                                };
                                st.error(&format!("tool error: {}", txt.chars().take(300).collect::<String>()));
                            }
                        }
                    }
                }
                "result" => {
                    let sub = obj.get("subtype").and_then(|v| v.as_str());
                    let is_err = obj.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false) || !matches!(sub, None | Some("success"));
                    let mut result = s(obj.get("result"));
                    if is_err && !matches!(sub, None | Some("success")) && result.is_empty() {
                        result = format!("Claude Code: {}", sub.unwrap_or(""));
                    }
                    st.final_result = Some(result);
                    st.final_is_error = is_err;
                    st.cost = obj.get("total_cost_usd").and_then(|v| v.as_f64());
                }
                _ => {}
            },
            CliKind::Gemini => match t.as_str() {
                "init" => st.emit("info", json!({"text": format!("Gemini CLI · {}", s(obj.get("model")))})),
                "message" => {
                    if obj.get("role").and_then(|v| v.as_str()) != Some("assistant") {
                        return;
                    }
                    let c = s(obj.get("content"));
                    if obj.get("delta").and_then(|v| v.as_bool()).unwrap_or(false) {
                        st.text_delta(&c);
                    } else {
                        st.text_final(Some(&c));
                    }
                }
                "tool_use" => {
                    st.text_final(None);
                    st.tool(&s(obj.get("tool_name")), obj.get("parameters"));
                }
                "tool_result" => {
                    if obj.get("status").and_then(|v| v.as_str()) == Some("error") {
                        let m = ptr(obj, "/error/message")
                            .and_then(|v| v.as_str())
                            .map(String::from)
                            .unwrap_or_else(|| s(obj.get("output")));
                        st.error(&format!("tool error: {m}"));
                    }
                }
                "error" => {
                    let m = s(obj.get("message"));
                    if obj.get("severity").and_then(|v| v.as_str()) == Some("error") {
                        st.error(&m);
                    } else {
                        st.emit("info", json!({"text": format!("⚠ {}", m.chars().take(300).collect::<String>()), "level": "warning"}));
                    }
                }
                "result" => {
                    st.text_final(None);
                    let em = ptr(obj, "/error/message").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    st.final_is_error = obj.get("status").and_then(|v| v.as_str()) != Some("success");
                    st.final_result = Some(if st.last_text.is_empty() { em.clone() } else { st.last_text.clone() });
                    if !em.is_empty() {
                        st.errors.push(em);
                    }
                }
                _ => {}
            },
            CliKind::Agy => parse_agy(obj, st),
            CliKind::Codex => match t.as_str() {
                "thread.started" => st.emit("info", json!({"text": "Codex session started"})),
                "item.started" | "item.completed" | "item.updated" => {
                    let item = obj.get("item").cloned().unwrap_or(json!({}));
                    let it = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if it == "mcp_tool_call" {
                        if t == "item.started" {
                            st.text_final(None);
                            let name = format!("{}__{}", s(item.get("server")), s(item.get("tool")));
                            st.tool(&name, item.get("arguments"));
                        } else if t == "item.completed" && item.get("status").and_then(|v| v.as_str()) == Some("failed") {
                            let m = item.pointer("/error/message").and_then(|v| v.as_str()).unwrap_or("");
                            st.error(&format!("tool error: {m}"));
                        }
                    } else if t != "item.completed" {
                    } else if it == "agent_message" {
                        st.text_final(Some(item.get("text").and_then(|v| v.as_str()).unwrap_or("")));
                    } else if it == "reasoning" {
                        let txt = item.get("text").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                        if !txt.is_empty() {
                            st.emit("thought", json!({"text": txt.chars().take(600).collect::<String>()}));
                        }
                    } else if it == "command_execution" {
                        let cmd = item.get("command").map(crate::util::as_text).unwrap_or_default();
                        st.emit("info", json!({"text": format!("command: {}", cmd.chars().take(120).collect::<String>()), "level": "warning"}));
                    } else if it == "error" {
                        st.error(item.get("message").and_then(|v| v.as_str()).unwrap_or(""));
                    }
                }
                "turn.failed" => {
                    let m = ptr(obj, "/error/message").and_then(|v| v.as_str()).unwrap_or("turn failed").to_string();
                    st.error(&m);
                    st.final_is_error = true;
                    st.final_result = Some(m);
                }
                "error" => st.error(&s(obj.get("message"))),
                _ => {}
            },
        }
    }
}

/// Antigravity CLI `--output-format stream-json`: `{"event":"init"|"step_update"|"result", <event>: {…}}`.
/// step_update carries `step_type` (user_input | agent_response | tool | checkpoint) and `state`
/// (ACTIVE | DONE); `result` has the `--output-format json` envelope (status SUCCESS, response, error).
/// Field names inside a step are read defensively (the docs show only a few).
fn parse_agy(obj: &Map<String, Value>, st: &mut ParseState) {
    let ev = obj.get("event").and_then(|v| v.as_str()).unwrap_or("");
    let body = obj.get(ev).and_then(|v| v.as_object()).unwrap_or(obj);
    let txt = |o: &Map<String, Value>, keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| match o.get(*k) {
            Some(Value::String(v)) => Some(v.clone()),
            Some(Value::Object(m)) => m.get("message").or_else(|| m.get("text")).and_then(|v| v.as_str()).map(String::from),
            _ => None,
        })
    };
    match ev {
        "init" => {
            if let Some(id) = obj.get("conversation_id").or_else(|| body.get("conversation_id")).and_then(|v| v.as_str()) {
                st.emit("conversation", json!({"id": id}));
            }
            if let Some(tools) = body.get("tools") {
                let all = tools.to_string().to_lowercase();
                if tools.as_array().is_some_and(|a| !a.is_empty()) && !all.contains("phase") && !all.contains("observe") {
                    st.mcp_ok = Some(false);
                }
            }
        }
        "step_update" => {
            let ty = body.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
            let done = body.get("state").and_then(|v| v.as_str()).map(|s| s.eq_ignore_ascii_case("DONE")).unwrap_or(false);
            if let Some(e) = txt(body, &["error"]) {
                st.error(&e);
            }
            match ty {
                "agent_response" => {
                    if let Some(d) = txt(body, &["delta", "text_delta"]) {
                        st.text_delta(&d);
                    }
                    if done {
                        let full = txt(body, &["text", "response", "content", "message"]);
                        st.text_final(full.as_deref());
                        // v1.2 live view: one thinking step of the model, with its time
                        let secs = body.get("duration_seconds").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let usage = body.get("usage");
                        let tok = |k: &str| usage.and_then(|u| u.get(k)).and_then(|v| v.as_u64()).unwrap_or(0);
                        st.emit(
                            "live",
                            json!({"k": "think", "ms": (secs * 1000.0).round() as u64,
                                   "thinking_tokens": tok("thinking_tokens"), "input_tokens": tok("input_tokens"),
                                   "text": full.unwrap_or_default().chars().take(300).collect::<String>()}),
                        );
                    }
                }
                "tool" => {
                    let name = txt(body, &["tool_name", "name", "tool"]).unwrap_or_default();
                    // one step per tool call: its first update (ACTIVE) counts, the rest are progress
                    let key = format!("{}#{}", txt(body, &["step_id", "id"]).or_else(|| body.get("step_index").map(|v| v.to_string())).unwrap_or_default(), name);
                    if !name.is_empty() && st.seen_step != key {
                        st.seen_step = key;
                        st.text_final(None);
                        let args = body.get("args").or_else(|| body.get("arguments")).or_else(|| body.get("input")).or_else(|| body.get("parameters"));
                        let args = args.or_else(|| body.get("tool_info").and_then(|t| t.get("parameters")));
                        st.emit("live", json!({"k": "tool", "name": name, "detail": live_detail(&name, args)}));
                        st.tool(&name, args);
                    }
                }
                _ => {}
            }
        }
        "result" => {
            st.text_final(None);
            let status = body.get("status").and_then(|v| v.as_str()).unwrap_or("");
            let err = txt(body, &["error"]).unwrap_or_default();
            st.final_is_error = !status.eq_ignore_ascii_case("SUCCESS") || !err.is_empty();
            let resp = txt(body, &["response", "text"]).unwrap_or_default();
            st.final_result = Some(if !resp.trim().is_empty() { resp.trim().to_string() } else if !st.last_text.is_empty() { st.last_text.clone() } else { err.clone() });
            if !err.is_empty() {
                st.errors.push(err);
            }
        }
        _ => {}
    }
}

/// v1.2 live view: a few words about a tool call ("looks at the screen", "act: click, type").
fn live_detail(name: &str, args: Option<&Value>) -> String {
    let a = args.cloned().unwrap_or(Value::Null);
    let inner = a.get("Arguments").cloned().unwrap_or_else(|| a.clone());
    let tool = a.get("ToolName").and_then(|v| v.as_str()).unwrap_or(name);
    if name == "read_file" || name.ends_with("view_file") {
        return "screen".into();
    }
    match inner.get("actions").and_then(|v| v.as_array()) {
        Some(acts) => {
            let kinds: Vec<String> = acts
                .iter()
                .map(|x| {
                    let k = x.get("type").and_then(|v| v.as_str()).unwrap_or("?");
                    match (x.get("text").and_then(|v| v.as_str()), x.get("id")) {
                        (Some(t), _) if k != "answer" && k != "done" => format!("{k} “{}”", t.chars().take(28).collect::<String>()),
                        (_, Some(id)) => format!("{k} #{id}"),
                        _ => k.to_string(),
                    }
                })
                .collect();
            format!("{tool}: {}", kinds.join(", "))
        }
        None => tool.trim_start_matches("mcp_phase_").to_string(),
    }
}

static AGY_FAST: Mutex<Option<Option<String>>> = Mutex::new(None);
static AGY_MODEL_BAD: AtomicBool = AtomicBool::new(false);

/// Google's fast everyday model (Antigravity on Free, Plus, Pro and Ultra; the successor of the
/// Flash models, which are Enterprise-only since late 2026).
pub const AGY_DEFAULT_MODEL: &str = "gemini-4-hydrogen";

/// The fastest sensible model `agy models` offers. Since late 2026 the "Fast" Flash models are
/// Enterprise-only and Google describes Gemini 4 Hydrogen as the model for fast everyday tasks
/// (it is also the executor of the Orchestrator): Hydrogen first, else a Flash slug (not
/// lite/image/tts/live). None → agy uses the account's own default (Neon/Hydrogen, or whatever
/// was chosen with /model — that choice persists).
pub fn pick_fast_model(text: &str) -> Option<String> {
    let re = RegexBuilder::new(r"\b([a-z0-9][a-z0-9._-]*-[a-z0-9._-]+)").case_insensitive(true).build().ok()?;
    let slugs: Vec<String> = re.captures_iter(text).map(|m| m[1].to_lowercase()).collect();
    let bad = ["lite", "image", "tts", "live", "audio", "embedding", "thinking-exp"];
    let effort_suffix = |t: &str| ["-low", "-medium", "-high", "-xhigh"].iter().any(|e| t.ends_with(e));
    let pick = |key: &str| -> Option<String> {
        let mut c: Vec<&String> = slugs.iter().filter(|t| t.contains(key) && !bad.iter().any(|b| t.contains(b))).collect();
        // the plain name (effort comes from --effort) or its "-low" variant
        c.sort_by_key(|t| (if effort_suffix(t) { if t.ends_with("-low") { 1 } else { 2 } } else { 0 }, t.len()));
        c.first().map(|t| t.to_string())
    };
    pick("hydrogen").or_else(|| pick("flash"))
}

/// The model for this run, without waiting: Hydrogen (or the Hydrogen/Flash slug `agy models`
/// listed, once that background check is back); "" after agy rejected the name (→ the account's
/// default). v0.6.4 waited up to 8 s for `agy models` before every first run (5.7 s measured on
/// one PC) and then, finding no Flash model, ran the slow default model.
fn agy_model(launcher: &[String]) -> String {
    if AGY_MODEL_BAD.load(Ordering::SeqCst) {
        return String::new();
    }
    if let Some(Some(v)) = AGY_FAST.lock().clone() {
        return v;
    }
    // the list `agy models` gave (kept on disk by agents.rs, refreshed in the background)
    let _ = launcher;
    super::agents::recommended("antigravity-cli")
}

/// `%LOCALAPPDATA%\phase\agy-path.txt` (Windows) — where the set-up records agy.exe.
pub fn agy_path_file() -> Option<PathBuf> {
    crate::os::agy_path_file(Os::host(), &|k| std::env::var_os(k).map(PathBuf::from))
}

/// Antigravity keeps the screenshots of MCP results as files in the conversation's "brain"
/// folder and the model opens them with `read_file` (v0.6.7 denied every read_file, so the
/// model never saw a single pixel — "logoyu okuyamıyor").
pub fn agy_brain_dir() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".gemini").join("antigravity-cli").join("brain"))
}

/// Permissions for a headless agy run: phase's tools; reading the screenshots (Antigravity's
/// own copies and phase's shots folder); no shell, no file writes, no web.
pub fn agy_permissions(shots: Option<&Path>) -> Value {
    let mut allow = vec![json!("mcp(phase/*)")];
    let mut dirs: Vec<PathBuf> = agy_brain_dir().into_iter().collect();
    if let Some(s) = shots {
        dirs.push(s.to_path_buf());
    }
    for d in dirs {
        let back = d.to_string_lossy().to_string();
        let fwd = back.replace('\\', "/");
        allow.push(json!(format!("read_file({back})")));
        if fwd != back {
            allow.push(json!(format!("read_file({fwd})")));
        }
    }
    json!({"permissions": {
        "allow": allow,
        "deny": ["command(*)", "write_file(*)", "read_url(*)", "execute_url(*)", "download_url(*)"]
    }})
}

/// Where phase writes the screenshots it names in agent tasks (`%LOCALAPPDATA%\phase\shots`).
pub fn shots_dir() -> Option<PathBuf> {
    crate::os::shots_dir(Os::host(), &|k| std::env::var_os(k).map(PathBuf::from))
}

/// The workspace files of an agy run (MCP config, AGENTS.md, permissions); returns the
/// settings file for `--settings`.
pub fn write_agy_files(exe: &str, sys: &str, wd: &Path, session: Option<u64>) -> std::io::Result<PathBuf> {
    // phase over stdio, as a workspace MCP server (the global ~/.gemini/config one is shared with
    // the Antigravity app and may hold an old entry)
    let a = wd.join(".agents");
    std::fs::create_dir_all(&a)?;
    let mut mcp = json!({"mcpServers": {"phase": {"command": exe, "args": ["mcp"]}}});
    if let Some(n) = session {
        mcp["mcpServers"]["phase"]["env"] = json!({"PHASE_SESSION": n.to_string()});
    }
    std::fs::write(a.join("mcp_config.json"), mcp.to_string())?;
    std::fs::write(wd.join("AGENTS.md"), sys)?;
    // headless mode soft-denies anything that would ask: allow what the agent needs
    let sf = wd.join("phase-agy-settings.json");
    std::fs::write(&sf, agy_permissions(shots_dir().as_deref()).to_string())?;
    Ok(sf)
}

/// The model a run uses: "default" → none (the CLI's own), Antigravity without a choice →
/// Hydrogen (or what `agy models` recommends).
pub fn resolve_model(kind: CliKind, model: &str, launcher: &[String]) -> String {
    if model == "default" {
        String::new()
    } else if kind == CliKind::Agy && model.is_empty() {
        agy_model(launcher)
    } else {
        model.to_string()
    }
}

/// Is `agy` rejecting the model name we gave it? (then the account's default is used)
pub fn agy_model_bad() -> bool {
    AGY_MODEL_BAD.load(Ordering::SeqCst)
}

/// Streaming parse state: text accumulation, tool count, final result.
pub struct ParseState {
    emit: EmitFn,
    pub buf: String,
    pub last_text: String,
    pub steps: u32,
    pub final_result: Option<String>,
    pub final_is_error: bool,
    pub cost: Option<f64>,
    pub errors: Vec<String>,
    pub mcp_ok: Option<bool>,
    /// Antigravity CLI: the tool step last counted (its updates repeat)
    pub seen_step: String,
}

impl ParseState {
    pub fn new(emit: EmitFn) -> Self {
        ParseState {
            emit,
            buf: String::new(),
            last_text: String::new(),
            steps: 0,
            final_result: None,
            final_is_error: false,
            cost: None,
            errors: vec![],
            mcp_ok: None,
            seen_step: String::new(),
        }
    }
    pub fn emit(&self, ty: &str, data: Value) {
        (self.emit)(ty, data);
    }
    pub fn text_delta(&mut self, chunk: &str) {
        if !chunk.is_empty() {
            self.buf.push_str(chunk);
            self.emit("agent_text", json!({"text": chunk, "delta": true}));
        }
    }
    /// A model message is complete: the UI replaces the streaming bubble with this full text.
    pub fn text_final(&mut self, text: Option<&str>) {
        let full = text.map(String::from).unwrap_or_else(|| self.buf.clone());
        self.buf.clear();
        if !full.trim().is_empty() {
            self.last_text = full.trim().to_string();
            self.emit("agent_text", json!({"text": full, "delta": false}));
        }
    }
    pub fn tool(&mut self, name: &str, args: Option<&Value>) {
        self.steps += 1;
        self.emit("info", json!({"text": describe_tool(name, args), "tool": short_tool(name)}));
    }
    pub fn error(&mut self, msg: &str) {
        let m = msg.trim();
        if !m.is_empty() {
            self.errors.push(m.to_string());
            self.emit("info", json!({"text": format!("⚠ {}", m.chars().take(400).collect::<String>()), "level": "warning"}));
        }
    }
}

pub fn short_tool(name: &str) -> String {
    for pre in ["mcp__phase__", "mcp_phase_", "phase_desktop__", "phase__", "phase."] {
        if let Some(rest) = name.strip_prefix(pre) {
            return rest.to_string();
        }
    }
    name.to_string()
}

pub fn describe_tool(name: &str, args: Option<&Value>) -> String {
    let t = short_tool(name);
    if t == "act" {
        if let Some(acts) = args.and_then(|a| a.get("actions")).and_then(|a| a.as_array()) {
            let kinds: Vec<String> = acts
                .iter()
                .filter(|a| a.is_object())
                .map(|a| a.get("type").map(crate::util::as_text).unwrap_or_else(|| "?".into()))
                .collect();
            let more = if kinds.len() > 8 { " …" } else { "" };
            return format!("→ act: {}{more}", kinds.iter().take(8).cloned().collect::<Vec<_>>().join(", "));
        }
    }
    if t == "find" {
        if let Some(q) = args.and_then(|a| a.get("query")) {
            return format!("→ find: {}", crate::util::as_text(q).chars().take(60).collect::<String>());
        }
    }
    format!("→ {t}")
}

// ── process helpers ─────────────────────────────────────────────────────────────────────────

fn is_executable(p: &Path) -> bool {
    if !p.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return p.metadata().map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false);
    }
    #[allow(unreachable_code)]
    true
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: Vec<String> = if cfg!(windows) {
        let pe = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        let mut v: Vec<String> = pe.split(';').filter(|e| !e.is_empty()).map(|e| e.to_lowercase()).collect();
        if Path::new(name).extension().is_some() {
            v.insert(0, String::new());
        }
        v
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        for e in &exts {
            let p = dir.join(format!("{name}{e}"));
            if is_executable(&p) {
                return Some(p);
            }
        }
    }
    None
}

fn known_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    let mut out = vec![home.join(".local").join("bin"), home.join(".claude").join("local"), home.join(".bun").join("bin")];
    if cfg!(windows) {
        for env in ["APPDATA", "LOCALAPPDATA", "ProgramFiles", "USERPROFILE"] {
            if let Some(v) = std::env::var_os(env) {
                let b = PathBuf::from(v);
                for sub in ["npm", "nodejs", "pnpm", "Volta\\bin", ".local\\bin", "Programs\\claude", "AnthropicClaude",
                            "Programs\\agy", "Programs\\Antigravity CLI", "Programs\\antigravity-cli", "agy\\bin",
                            "antigravity-cli\\bin", "Google\\Antigravity CLI", "Microsoft\\WinGet\\Links"] {
                    out.push(b.join(sub));
                }
            }
        }
    } else {
        out = crate::os::tool_dirs(Os::host(), &home);
    }
    out
}

/// Find a CLI: configured path → PATH → well-known install dirs.
///
/// "none" = as if it were not installed. Unit tests always work like that: a test must never start
/// an agent that is really installed (it would act on the real screen through the real phase).
pub fn find_exe(names: &[&str], configured: &str) -> Option<String> {
    if configured == "none" || (cfg!(test) && configured.is_empty()) {
        return None;
    }
    if !configured.is_empty() {
        let p = Path::new(configured);
        if p.is_file() {
            return Some(configured.to_string());
        }
        if let Some(w) = which(configured) {
            return Some(w.to_string_lossy().to_string());
        }
    }
    for n in names {
        if let Some(w) = which(n) {
            return Some(w.to_string_lossy().to_string());
        }
    }
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    for d in known_dirs() {
        for n in names {
            for e in exts {
                let f = d.join(format!("{n}{e}"));
                if is_executable(&f) {
                    return Some(f.to_string_lossy().to_string());
                }
            }
        }
    }
    None
}

/// npm `.cmd` shim → `node script.js` (or the native exe it wraps); otherwise unchanged.
pub fn resolve_launcher(path: &str) -> Vec<String> {
    let p = Path::new(path);
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext != "cmd" && ext != "bat" {
        return vec![path.to_string()];
    }
    let Ok(txt) = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()) else { return vec![path.to_string()] };
    let re = RegexBuilder::new(r#""%(?:~?dp0)%\\?([^"%]+?\.(?:js|cjs|mjs|exe))""#).case_insensitive(true).build().unwrap();
    let Some(m) = re.captures_iter(&txt).last() else { return vec![path.to_string()] };
    let rel = m[1].replace('\\', std::path::MAIN_SEPARATOR_STR);
    let parent = p.parent().unwrap_or(Path::new("."));
    let target = parent.join(rel);
    if !target.is_file() {
        return vec![path.to_string()];
    }
    let tstr = target.to_string_lossy().to_string();
    if target.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) {
        return vec![tstr];
    }
    let node_local = parent.join(if cfg!(windows) { "node.exe" } else { "node" });
    let node = if node_local.is_file() { Some(node_local) } else { which("node") };
    match node {
        Some(n) => vec![n.to_string_lossy().to_string(), tstr],
        None => vec![path.to_string()],
    }
}

/// Kill a process and all its children.
static KILLER: Mutex<Option<Arc<dyn phase_types::Backend>>> = Mutex::new(None);

pub fn set_killer(b: Arc<dyn phase_types::Backend>) {
    *KILLER.lock() = Some(b);
}

pub fn kill_tree(pid: u32) {
    if pid == 0 {
        return;
    }
    // v1.3: an interruption waits for this — the platform's own way first (a few ms)
    if KILLER.lock().as_ref().is_some_and(|b| b.kill_tree(pid)) {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(windows))]
    {
        let grp = format!("-{pid}");
        let _ = std::process::Command::new("kill").args(["-TERM", "--", &grp]).stderr(Stdio::null()).status();
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(1500) {
            let alive = std::process::Command::new("kill")
                .args(["-0", "--", &grp])
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if !alive {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::process::Command::new("kill").args(["-KILL", "--", &grp]).stderr(Stdio::null()).status();
    }
}

/// Stop handle of a running connector.
#[derive(Default)]
pub struct CliHandle {
    pid: Mutex<Option<u32>>,
    stopping: AtomicBool,
    finished: Mutex<Option<String>>,
    /// a warm session (v1.1): `finish` ends the run but keeps the process for the next task
    keep: AtomicBool,
    pub(crate) wake: tokio::sync::Notify,
    /// v1.6: the warm session that does this task
    pub(crate) session: Mutex<Option<Arc<super::session::Session>>>,
}

impl CliHandle {
    /// The agent ended its last `act` batch with `done`: the task is complete, so phase ends the
    /// run right away instead of waiting a whole model turn for the closing sentence. A one-shot
    /// process is killed; a warm session closes its turn in the background and is reused.
    pub async fn finish(&self, summary: String) {
        *self.finished.lock() = Some(summary);
        self.wake.notify_one();
        if self.keep.load(Ordering::SeqCst) {
            return;
        }
        let pid = *self.pid.lock();
        if let Some(pid) = pid {
            let _ = tokio::task::spawn_blocking(move || kill_tree(pid)).await;
        }
    }
    /// Warm session: `finish` keeps the process.
    pub fn keep_process(&self, on: bool) {
        self.keep.store(on, Ordering::SeqCst);
    }
    pub fn finished(&self) -> Option<String> {
        self.finished.lock().clone()
    }
    /// The process that `stop` / `finish` kill (a warm session's agy).
    pub fn set_pid(&self, pid: Option<u32>) {
        *self.pid.lock() = pid;
    }
    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_one();
        let pid = *self.pid.lock();
        if let Some(pid) = pid {
            let _ = tokio::task::spawn_blocking(move || kill_tree(pid)).await;
        }
    }
    /// Synchronous kill (shutdown / drop).
    pub fn kill_now(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(pid) = *self.pid.lock() {
            kill_tree(pid);
        }
    }
}

fn explain_error(kind: CliKind, lang: &str, summary: &str, stderr_tail: &[String], st: &ParseState) -> (String, &'static str) {
    let low = format!("{summary} {}", stderr_tail.iter().rev().take(10).cloned().collect::<Vec<_>>().join(" ")).to_lowercase();
    let login = ["login", "log in", "not logged", "authenticat", "unauthorized", "/login", "oauth", "credentials", "api key",
                 "auth method", "_api_key", "set an auth", "sign in", "signed in", "no longer supported", "not signed"];
    if kind == CliKind::Agy && st.steps == 0 && (low.contains("soft-denied") || low.contains("permission denied") || low.contains("was denied")) {
        let m = tr(lang,
            "Antigravity CLI did not let the agent use phase's tools. Settings → Agent → Install once more puts it right (it adds mcp(phase/*) to permissions.allow).",
            "Antigravity CLI, ajanın phase araçlarını kullanmasına izin vermedi. Ayarlar → Ajan → Kur bir kez daha düzeltir (permissions.allow'a mcp(phase/*) ekler).");
        return (format!("{summary}\n\n{m}").trim().to_string(), "permission_denied");
    }
    // phase 1: the plan's limit is no fault to be tried again right away
    if ["quota", "rate limit", "rate_limit", "resource_exhausted", "too many requests", "usage limit", "limit reached", " 429"].iter().any(|k| low.contains(k)) {
        let m = tr(lang,
            "The usage limit of your subscription is reached for now. Wait until it resets, or pick a lighter model in the settings.",
            "Aboneliğinin kullanım sınırı şimdilik doldu. Yenilenmesini bekle ya da ayarlardan daha hafif bir model seç.");
        return (m, "quota");
    }
    if login.iter().any(|k| low.contains(k)) {
        return (format!("{summary}\n\n{}", kind.login_hint(lang)).trim().to_string(), "login_required");
    }
    if st.mcp_ok == Some(false) {
        let m = tr(lang,
            &format!("Could not connect to the phase MCP server. See the log ({}).", crate::os::logs_shown(Os::host())),
            &format!("phase MCP sunucusuna bağlanılamadı. Günlüğe bak ({}).", crate::os::logs_shown(Os::host())));
        return (format!("{summary}\n\n{m}").trim().to_string(), "mcp_unreachable");
    }
    (summary.to_string(), "cli_error")
}

/// Working folders of one-shot runs that were cut off (a crash, a shutdown): gone after two days.
pub(crate) fn sweep_temp() {
    let old = Duration::from_secs(48 * 3600);
    let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) else { return };
    for f in rd.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        let ours = name.starts_with("phase-agy-warm-") || [CliKind::Claude, CliKind::Gemini, CliKind::Codex, CliKind::Agy].iter().any(|k| name.starts_with(&format!("phase-{}-", k.id())));
        if ours && f.metadata().is_ok_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|e| e > old))) {
            let _ = std::fs::remove_dir_all(f.path());
        }
    }
}

/// Run a connector to completion (with one retry without optional settings for old Codex).
pub async fn run(kind: CliKind, ctx: &RunCtx, handle: &Arc<CliHandle>, emit: EmitFn) -> RunResult {
    let Some(exe) = kind.exe() else {
        return RunResult {
            status: "error".into(),
            code: "cli_missing".into(),
            summary: tr(&ctx.lang, &format!("{} not found. ", kind.label()), &format!("{} bulunamadı. ", kind.label()))
                + &kind.install_hint(&ctx.lang),
            ..Default::default()
        };
    };
    let launcher = resolve_launcher(&exe);
    let wd = std::env::temp_dir().join(format!("phase-{}-{}", kind.id(), crate::util::short_id()));
    if let Err(e) = std::fs::create_dir_all(&wd) {
        return RunResult { status: "error".into(), code: "spawn_failed".into(), summary: format!("temp dir: {e}"), ..Default::default() };
    }
    let with_model = |model: String| RunCtx {
        task: ctx.task.clone(),
        exe_path: ctx.exe_path.clone(),
        model,
        timeout: ctx.timeout,
        lang: ctx.lang.clone(),
        hints: ctx.hints.clone(),
    };
    let fast;
    let ctx = if ctx.model == "default" {
        // picked "Varsayılan" in the settings: no --model at all
        fast = with_model(String::new());
        &fast
    } else if kind == CliKind::Agy && ctx.model.is_empty() {
        fast = with_model(agy_model(&launcher));
        &fast
    } else {
        ctx
    };
    log::info!("{}: model {:?}", kind.id(), if ctx.model.is_empty() { "(the CLI's default)" } else { ctx.model.as_str() });
    let mut res = run_once(kind, ctx, &launcher, &wd, true, handle, emit.clone()).await;
    if res.is_none() && kind == CliKind::Agy && !ctx.model.is_empty() && AGY_MODEL_BAD.load(Ordering::SeqCst) {
        // agy does not know that model name: same flags, the account's default model
        log::info!("antigravity-cli: model {:?} rejected; retrying with the default model", ctx.model);
        let plain = with_model(String::new());
        res = run_once(kind, &plain, &launcher, &wd, true, handle, emit.clone()).await;
    }
    if res.is_none() {
        log::info!("{}: retrying without optional settings", kind.id());
        res = run_once(kind, ctx, &launcher, &wd, false, handle, emit).await;
    }
    let _ = std::fs::remove_dir_all(&wd);
    res.unwrap_or_else(|| RunResult { status: "error".into(), code: "cli_error".into(), summary: "retry failed".into(), ..Default::default() })
}

/// `None` = "retry without optional settings".
async fn run_once(
    kind: CliKind,
    ctx: &RunCtx,
    launcher: &[String],
    wd: &Path,
    optional: bool,
    handle: &Arc<CliHandle>,
    emit: EmitFn,
) -> Option<RunResult> {
    let mut st = ParseState::new(emit);
    let ln = match kind.build(ctx, launcher, wd, optional) {
        Ok(l) => l,
        Err(e) => return Some(RunResult { status: "error".into(), summary: format!("{e}"), ..Default::default() }),
    };
    let mut cmd = tokio::process::Command::new(&ln.argv[0]);
    cmd.args(&ln.argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(wd)
        .kill_on_drop(true)
        .env("NO_COLOR", "1");
    if let Some(p) = crate::os::child_path_here(&ln.argv[0]) {
        cmd.env("PATH", p);
    }
    for k in &ln.drop_env {
        cmd.env_remove(k);
    }
    for (k, v) in &ln.env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    #[cfg(unix)]
    cmd.process_group(0);
    {
        let line = ln.argv.join(" ");
        let short: String = line.chars().take(700).collect();
        log::info!("{} starting ({} chars): {short}{}", kind.id(), line.chars().count(), if short.len() < line.len() { " …" } else { "" });
    }
    st.emit("connector_status", json!({"id": kind.id(), "state": "starting",
        "detail": Path::new(&ln.argv[0]).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()}));
    let t0 = Instant::now();
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            st.emit("connector_status", json!({"id": kind.id(), "state": "error", "detail": e.to_string()}));
            return Some(RunResult { status: "error".into(), code: "spawn_failed".into(), summary: format!("{}: {e}", ln.argv[0]), ..Default::default() });
        }
    };
    let pid = child.id().unwrap_or(0);
    *handle.pid.lock() = Some(pid);
    if let Some(mut stdin) = child.stdin.take() {
        let data = ln.stdin.clone();
        let _ = stdin.write_all(data.as_bytes()).await;
        let _ = stdin.shutdown().await;
        drop(stdin);
    }
    st.emit("connector_status", json!({"id": kind.id(), "state": "running", "detail": format!("pid {pid}")}));

    let stderr_tail: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let err_task = child.stderr.take().map(|se| {
        let tail = stderr_tail.clone();
        let id = kind.id();
        tokio::spawn(async move {
            let mut lines = BufReader::new(se).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let l = l.trim_end().to_string();
                if !l.is_empty() {
                    log::info!("{id} stderr: {}", l.chars().take(500).collect::<String>());
                    let mut t = tail.lock();
                    t.push(l);
                    if t.len() > 40 {
                        t.remove(0);
                    }
                }
            }
        })
    });
    let stdout = child.stdout.take();
    let read_and_wait = async {
        if let Some(so) = stdout {
            let mut logged = 0usize;
            let mut lines = BufReader::with_capacity(1 << 16, so).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let l = l.trim();
                if l.is_empty() {
                    continue;
                }
                if logged < 60 {
                    // what the agent CLI does, step by step (v0.6.7: diagnosing silent runs)
                    logged += 1;
                    log::info!("{} event +{} ms: {}", kind.id(), t0.elapsed().as_millis(), l.chars().take(240).collect::<String>());
                }
                match serde_json::from_str::<Value>(l) {
                    Ok(Value::Object(o)) => kind.parse(&o, &mut st),
                    _ => log::debug!("{} stdout (not JSON): {}", kind.id(), l.chars().take(300).collect::<String>()),
                }
            }
        }
        child.wait().await.ok().and_then(|s| s.code())
    };
    let (code, timed_out) = match tokio::time::timeout(ctx.timeout, read_and_wait).await {
        Ok(c) => (c, false),
        Err(_) => {
            handle.stop().await;
            (None, true)
        }
    };
    if let Some(t) = err_task {
        let _ = tokio::time::timeout(Duration::from_secs(2), t).await;
    }
    *handle.pid.lock() = None;
    let dur = t0.elapsed().as_millis() as u64;
    st.text_final(None);
    let tail = stderr_tail.lock().clone();
    if let Some(done) = handle.finished().filter(|_| !handle.stopping()) {
        let summary = if done.trim().is_empty() { tr(&ctx.lang, "Done.", "Tamam.") } else { done };
        st.emit("connector_status", json!({"id": kind.id(), "state": "exited", "detail": format!("done · {dur} ms")}));
        log::info!("{} finished early (done action): steps={} {dur}ms", kind.id(), st.steps);
        return Some(RunResult { status: "done".into(), code: "done".into(), ok: true, summary, steps: st.steps.max(1), cost: st.cost, duration_ms: dur });
    }
    if !handle.stopping() && optional && code.is_some_and(|c| c != 0) && t0.elapsed() < Duration::from_secs(15)
        && kind.retry_without_optional(&tail.join("\n"))
    {
        return None;
    }
    Some(finalize(kind, &ctx.lang, ctx.timeout, &mut st, code, timed_out, &tail, handle, dur))
}

/// The run's outcome from the parsed stream, the exit code and the stderr tail (one-shot runs
/// and warm sessions alike).
pub(crate) fn finalize(
    kind: CliKind,
    lang: &str,
    timeout: Duration,
    st: &mut ParseState,
    code: Option<i32>,
    timed_out: bool,
    tail: &[String],
    handle: &CliHandle,
    dur: u64,
) -> RunResult {
    let mut ok = code == Some(0) && !st.final_is_error;
    if ok && kind == CliKind::Agy && st.steps == 0 {
        let low = tail.join("\n").to_lowercase();
        if low.contains("soft-denied") || low.contains("was denied") || low.contains("permission denied") {
            ok = false; // headless agy soft-denies tool calls and still exits 0
        }
    }
    let mut summary = st.final_result.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| st.last_text.clone());
    if kind == CliKind::Codex && st.final_result.as_deref().unwrap_or("").is_empty() && !st.last_text.is_empty() {
        summary = st.last_text.clone();
    }
    if !ok && summary.is_empty() {
        summary = st.errors.last().cloned().unwrap_or_else(|| {
            let t: Vec<String> = tail.iter().rev().take(6).rev().cloned().collect();
            if t.is_empty() { format!("exit code {}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())) } else { t.join("\n") }
        });
    }
    let mut status = if ok { "done" } else { "error" }.to_string();
    let mut code_s = if ok { "done" } else { "cli_error" };
    let mut ok_final = ok;
    if handle.stopping() {
        status = "stopped".into();
        code_s = "stopped_by_user";
        ok_final = false;
        if summary.is_empty() {
            summary = tr(lang, "stopped", "durduruldu");
        }
    } else if timed_out {
        status = "error".into();
        code_s = "timeout";
        ok_final = false;
        summary = tr(lang, &format!("timed out ({} s)", timeout.as_secs()), &format!("zaman aşımı ({} sn)", timeout.as_secs()));
    }
    if status == "error" && code_s != "timeout" {
        let (s2, c2) = explain_error(kind, lang, &summary, tail, st);
        summary = s2;
        code_s = c2;
    }
    st.emit("connector_status", json!({"id": kind.id(), "state": if status == "error" { "error" } else { "exited" },
        "detail": format!("code {} · {dur} ms", code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()))}));
    log::info!("{} finished: code={code:?} status={status} steps={} {dur}ms", kind.id(), st.steps);
    RunResult { status, code: code_s.into(), ok: ok_final, summary, steps: st.steps, cost: st.cost, duration_ms: dur }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect() -> (EmitFn, Arc<Mutex<Vec<(String, Value)>>>) {
        let v: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(vec![]));
        let v2 = v.clone();
        (Arc::new(move |t: &str, d: Value| v2.lock().push((t.to_string(), d))), v)
    }

    #[test]
    fn claude_stream_parsing() {
        let (emit, evs) = collect();
        let mut st = ParseState::new(emit);
        let k = CliKind::Claude;
        let lines = [
            json!({"type": "system", "subtype": "init", "model": "opus", "mcp_servers": [{"name": "phase", "status": "connected"}]}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "Hel"}}}),
            json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "lo"}}}),
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Hello"},
                  {"type": "tool_use", "name": "mcp__phase__act", "input": {"actions": [{"type": "click"}, {"type": "type"}]}}]}}),
            json!({"type": "result", "subtype": "success", "result": "Done.", "total_cost_usd": 0.01}),
        ];
        for l in lines {
            k.parse(l.as_object().unwrap(), &mut st);
        }
        assert_eq!(st.mcp_ok, Some(true));
        assert_eq!(st.steps, 1);
        assert_eq!(st.final_result.as_deref(), Some("Done."));
        assert!(!st.final_is_error);
        let e = evs.lock();
        assert!(e.iter().any(|(t, d)| t == "agent_text" && d["delta"] == true && d["text"] == "Hel"));
        assert!(e.iter().any(|(t, d)| t == "agent_text" && d["delta"] == false && d["text"] == "Hello"));
        assert!(e.iter().any(|(t, d)| t == "info" && d["text"] == "→ act: click, type" && d["tool"] == "act"));
    }

    #[test]
    fn gemini_and_codex_parsing() {
        let (emit, _evs) = collect();
        let mut st = ParseState::new(emit);
        for l in [
            json!({"type": "message", "role": "assistant", "content": "Working", "delta": true}),
            json!({"type": "tool_use", "tool_name": "observe", "parameters": {}}),
            json!({"type": "result", "status": "success"}),
        ] {
            CliKind::Gemini.parse(l.as_object().unwrap(), &mut st);
        }
        assert_eq!((st.steps, st.final_is_error, st.last_text.as_str()), (1, false, "Working"));
        let (emit, _evs) = collect();
        let mut st = ParseState::new(emit);
        for l in [
            json!({"type": "item.started", "item": {"type": "mcp_tool_call", "server": "phase_desktop", "tool": "act", "arguments": {"actions": [{"type": "key"}]}}}),
            json!({"type": "item.completed", "item": {"type": "agent_message", "text": "Saved the file."}}),
            json!({"type": "turn.completed", "usage": {}}),
        ] {
            CliKind::Codex.parse(l.as_object().unwrap(), &mut st);
        }
        assert_eq!((st.steps, st.last_text.as_str()), (1, "Saved the file."));
        assert_eq!(short_tool("phase_desktop__act"), "act");
    }

    #[test]
    fn antigravity_cli_launch() {
        let wd = std::env::temp_dir().join(format!("phase-agy-{}", crate::util::short_id()));
        std::fs::create_dir_all(&wd).unwrap();
        let ctx = RunCtx {
            task: "Discord'u aç & \"kontrol et\"".into(),
            exe_path: PathBuf::from("D:\\Apps\\phase\\phase.exe"),
            model: String::new(),
            timeout: Duration::from_secs(5),
            lang: "tr".into(),
            hints: String::new(),
        };
        assert_eq!(CliKind::from_id("antigravity-cli"), Some(CliKind::Agy));
        let ln = CliKind::Agy.build(&ctx, &["C:\\agy\\agy.exe".to_string()], &wd, true).unwrap();
        let p = ln.argv.iter().position(|a| a == "-p").unwrap();
        assert!(ln.argv[p + 1].contains("Discord'u aç & \"kontrol et\"") && ln.argv[p + 1].contains("phase"));
        assert!(ln.argv.windows(2).any(|w| w[0] == "--output-format" && w[1] == "stream-json"));
        let si = ln.argv.iter().position(|a| a == "--settings").unwrap();
        let perms: Value = serde_json::from_str(&std::fs::read_to_string(&ln.argv[si + 1]).unwrap()).unwrap();
        // phase's tools, and reading the screenshots (Antigravity's brain folder, phase's shots)
        let allow = perms["permissions"]["allow"].as_array().unwrap().clone();
        assert_eq!(allow[0], json!("mcp(phase/*)"));
        assert!(allow.iter().any(|a| a.as_str().unwrap().starts_with("read_file(") && a.as_str().unwrap().contains("antigravity-cli")));
        assert!(allow.iter().all(|a| a != "read_file(*)"));
        assert!(perms["permissions"]["deny"].as_array().unwrap().contains(&json!("command(*)")));
        let mcp: Value = serde_json::from_str(&std::fs::read_to_string(wd.join(".agents/mcp_config.json")).unwrap()).unwrap();
        assert_eq!(mcp["mcpServers"]["phase"]["command"], "D:\\Apps\\phase\\phase.exe");
        assert_eq!(mcp["mcpServers"]["phase"]["args"], json!(["mcp"]));
        assert!(ln.drop_env.contains(&"GEMINI_API_KEY".to_string()));
        // an older agy: retried without --settings
        assert!(ln.argv.windows(2).any(|w| w[0] == "--effort" && w[1] == "low"));
        // v0.6.7 denied every read_file: the model never saw a screenshot
        assert!(!perms["permissions"]["deny"].as_array().unwrap().contains(&json!("read_file(*)")));
        assert!(perms["permissions"]["deny"].as_array().unwrap().contains(&json!("write_file(*)")));
        let fast_ctx = RunCtx { model: "gemini-3.5-flash".into(), task: ctx.task.clone(), exe_path: ctx.exe_path.clone(), timeout: ctx.timeout, lang: ctx.lang.clone(), hints: "\nInstalled apps: Opera".into() };
        let f = CliKind::Agy.build(&fast_ctx, &["agy.exe".to_string()], &wd, true).unwrap();
        assert!(f.argv.windows(2).any(|w| w[0] == "--model" && w[1] == "gemini-3.5-flash"));
        assert!(f.argv.iter().any(|a| a.contains("Installed apps: Opera")));
        assert!(std::fs::read_to_string(wd.join("AGENTS.md")).unwrap().contains("Installed apps: Opera"));
        let low = RunCtx { model: "gemini-4-hydrogen-low".into(), ..fast_ctx.clone() };
        let l = CliKind::Agy.build(&low, &["agy.exe".to_string()], &wd, true).unwrap();
        assert!(!l.argv.contains(&"--effort".to_string()), "the model name already sets the effort");
        let old = CliKind::Agy.build(&fast_ctx, &["agy.exe".to_string()], &wd, false).unwrap();
        assert!(!old.argv.contains(&"--settings".to_string()) && !old.argv.contains(&"--model".to_string()) && !old.argv.contains(&"--effort".to_string()));
        assert!(CliKind::Agy.retry_without_optional("Error: unknown flag: --settings"));
        assert!(!CliKind::Agy.retry_without_optional("not signed in"));
        // a .cmd wrapper never gets the task on its command line
        let sh = CliKind::Agy.build(&ctx, &["C:\\x\\agy.cmd".to_string()], &wd, true).unwrap();
        assert!(!sh.argv.iter().any(|a| a.contains("Discord")));
        let line: Value = serde_json::from_str(sh.stdin.trim()).unwrap();
        assert_eq!(line["event"], "user");
        assert!(line["message"]["content"].as_str().unwrap().contains("Discord'u aç"));
        let _ = std::fs::remove_dir_all(wd);
    }

    #[test]
    fn antigravity_cli_stream_parsing() {
        let (emit, got) = collect();
        let mut st = ParseState::new(emit);
        let lines = [
            r#"{"event":"init","init":{"cwd":"C:\\t","tools":["read_file","mcp_phase_observe","mcp_phase_act"],"permission_mode":"request-review"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":1,"step_type":"user_input","state":"DONE"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":2,"step_type":"tool","state":"ACTIVE","tool_name":"mcp_phase_act","args":{"actions":[{"type":"launch","target":"discord"}]}}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":2,"step_type":"tool","state":"DONE","tool_name":"mcp_phase_act"}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":3,"step_type":"agent_response","state":"ACTIVE","delta":"Discord "}}"#,
            r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":3,"step_type":"agent_response","state":"DONE","text":"Discord açıldı."}}"#,
            r#"{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"Discord açıldı.","duration_ms":4100}}"#,
        ];
        for l in lines {
            let v: Value = serde_json::from_str(l).unwrap();
            CliKind::Agy.parse(v.as_object().unwrap(), &mut st);
        }
        assert_eq!(st.steps, 1);
        assert_eq!(st.mcp_ok, None);
        assert!(!st.final_is_error);
        assert_eq!(st.final_result.as_deref(), Some("Discord açıldı."));
        let evs = got.lock();
        assert!(evs.iter().any(|(t, d)| t == "info" && d["text"] == "→ act: launch"), "{evs:?}");
        drop(evs);
        // a failed run, and a session without the phase tools
        let (emit, _) = collect();
        let mut st = ParseState::new(emit);
        for l in [
            r#"{"event":"init","init":{"tools":["read_file","run_command"]}}"#,
            r#"{"event":"result","result":{"status":"ERROR","error":{"message":"quota exceeded"}}}"#,
        ] {
            let v: Value = serde_json::from_str(l).unwrap();
            CliKind::Agy.parse(v.as_object().unwrap(), &mut st);
        }
        assert_eq!(st.mcp_ok, Some(false));
        assert!(st.final_is_error);
        assert_eq!(st.final_result.as_deref(), Some("quota exceeded"));
    }

    #[test]
    fn fast_model_from_agy_models() {
        let out = "Available models:\n  Gemini 3.5 Pro (gemini-3.5-pro)\n  Gemini 3.5 Flash (gemini-3.5-flash)\n  Gemini 3.5 Flash-Lite (gemini-3.5-flash-lite)\n  Claude Sonnet 5 (claude-sonnet-5)";
        assert_eq!(pick_fast_model(out).as_deref(), Some("gemini-3.5-flash"));
        // the December 2026 line-up: Hydrogen is the fast one
        let now = "gemini-4-neon        Gemini 4 Neon (default)\ngemini-4-carbon      Gemini 4 Carbon\ngemini-4-hydrogen    Gemini 4 Hydrogen\nclaude-sonnet-5.5    Claude Sonnet 5.5 (thinking)\nclaude-opus-5.5      Claude Opus 5.5 (thinking)";
        assert_eq!(pick_fast_model(now).as_deref(), Some("gemini-4-hydrogen"));
        assert_eq!(pick_fast_model("gemini-4-hydrogen-high gemini-4-hydrogen-low gemini-4-hydrogen-xhigh").as_deref(), Some("gemini-4-hydrogen-low"));
        assert_eq!(pick_fast_model("gemini-4-neon\nclaude-opus-5.5"), None); // no fast model: agy's own default
        assert_eq!(pick_fast_model("gemini-3-flash-lite\ngemini-3-flash-image"), None);
        assert_eq!(pick_fast_model("Gemini 3.5 Flash"), None); // a label, not a slug
        assert_eq!(pick_fast_model("MODEL  ID\nFlash  gemini-3.5-flash-preview"), Some("gemini-3.5-flash-preview".into()));
    }

    #[test]
    fn the_plan_is_used_up() {
        let (emit, _) = collect();
        let st = ParseState::new(emit);
        for t in ["RESOURCE_EXHAUSTED: Quota exceeded for this model", "You've hit your usage limit · resets 5pm", "HTTP 429 Too Many Requests"] {
            assert_eq!(explain_error(CliKind::Agy, "en", t, &[], &st).1, "quota", "{t}");
        }
        assert_eq!(explain_error(CliKind::Agy, "en", "socket closed", &[], &st).1, "cli_error");
    }

    #[test]
    fn gemini_consumer_sign_in_is_gone() {
        let (emit, _) = collect();
        let st = ParseState::new(emit);
        let tail = vec!["Failed to sign in. Message: This client is no longer supported for Gemini Code Assist for individuals.".to_string()];
        let (msg, code) = explain_error(CliKind::Gemini, "tr", "", &tail, &st);
        assert_eq!(code, "login_required");
        assert!(msg.contains("Antigravity") && msg.contains("Settings → Agent"), "{msg}");
        let tail = vec!["Not signed in. Run `agy login`.".to_string()];
        let (msg, code) = explain_error(CliKind::Agy, "tr", "", &tail, &st);
        assert_eq!(code, "login_required");
        assert!(msg.contains("agy login"), "{msg}");
        let tail = vec!["mcp(phase/act) was soft-denied in headless mode".to_string()];
        let (_, code) = explain_error(CliKind::Agy, "en", "", &tail, &st);
        assert_eq!(code, "permission_denied");
    }

    #[test]
    fn launch_lines_use_stdio_mcp_and_no_task_on_argv() {
        let wd = std::env::temp_dir().join(format!("phase-build-{}", crate::util::short_id()));
        std::fs::create_dir_all(&wd).unwrap();
        let ctx = RunCtx {
            task: "delete \"everything\" & | %PATH%".into(),
            exe_path: PathBuf::from("/opt/phase/phase.exe"),
            model: String::new(),
            timeout: Duration::from_secs(5),
            lang: "en".into(),
            hints: String::new(),
        };
        for k in [CliKind::Claude, CliKind::Gemini, CliKind::Codex] {
            let ln = k.build(&ctx, &["cli".to_string()], &wd, true).unwrap();
            assert!(!ln.argv.iter().any(|a| a.contains("everything")), "{k:?}: task leaked to argv");
            assert!(ln.stdin.contains("everything"));
        }
        let claude: Value = serde_json::from_str(&std::fs::read_to_string(wd.join("mcp.json")).unwrap()).unwrap();
        assert_eq!(claude["mcpServers"]["phase"]["args"], json!(["mcp"]));
        assert_eq!(claude["mcpServers"]["phase"]["command"], "/opt/phase/phase.exe");
        let gem: Value = serde_json::from_str(&std::fs::read_to_string(wd.join(".gemini/settings.json")).unwrap()).unwrap();
        assert_eq!(gem["mcpServers"]["phase"]["trust"], true);
        let cx = CliKind::Codex.build(&ctx, &["codex".to_string()], &wd, true).unwrap();
        assert!(cx.argv.contains(&"mcp_servers.phase_desktop.args=[\"mcp\"]".to_string()));
        assert!(cx.argv.iter().any(|a| a.ends_with("default_tools_approval_mode=auto")));
        let cx2 = CliKind::Codex.build(&ctx, &["codex".to_string()], &wd, false).unwrap();
        assert!(!cx2.argv.iter().any(|a| a.contains("default_tools_approval_mode")));
        let cl = CliKind::Claude.build(&ctx, &["claude".to_string()], &wd, true).unwrap();
        assert!(cl.drop_env.contains(&"ANTHROPIC_API_KEY".to_string()));
        let _ = std::fs::remove_dir_all(wd);
    }

    #[test]
    fn npm_shim_resolution() {
        let d = std::env::temp_dir().join(format!("phase-shim-{}", crate::util::short_id()));
        std::fs::create_dir_all(d.join("node_modules/@anthropic-ai/claude-code")).unwrap();
        std::fs::write(d.join("node_modules/@anthropic-ai/claude-code/cli.js"), "//").unwrap();
        let shim = d.join("claude.cmd");
        std::fs::write(&shim, "@ECHO off\r\n\"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n").unwrap();
        let l = resolve_launcher(&shim.to_string_lossy());
        if which("node").is_some() {
            assert_eq!(l.len(), 2);
            assert!(l[1].ends_with("cli.js"));
        }
        let _ = std::fs::remove_dir_all(d);
    }
}


#[cfg(test)]
mod explain_tests {
    use super::*;
    #[test]
    fn gemini_auth_method_is_login_required() {
        let st = ParseState::new(std::sync::Arc::new(|_: &str, _: serde_json::Value| {}));
        let tail = vec!["Please set an Auth method in your C:\\Users\\x\\.gemini\\settings.json or specify one of the following environment variables before running: GEMINI_API_KEY, GOOGLE_GENAI_USE_VERTEXAI, GOOGLE_GENAI_USE_GCA".to_string()];
        let (msg, code) = explain_error(CliKind::Gemini, "tr", "", &tail, &st);
        assert_eq!(code, "login_required");
        assert!(msg.contains("Gemini CLI") && msg.contains("Antigravity"), "{msg}");
    }
}
