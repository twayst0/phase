//! `phase.exe selftest [--real]` — run `phase.exe mcp` as a child, exactly like an MCP client
//! does, and talk MCP to it.
//!
//! * default: `phase.exe --fake mcp --standalone` (protocol + tools on the simulated desktop)
//! * `--real`: `phase.exe mcp` (pipe to / auto-start the app, real screen, read-only calls)

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

pub const REQUIRED_TOOLS: [&str; 9] = ["observe", "act", "find", "screenshot", "windows", "highlight", "status", "recall", "remember"];
const FORBIDDEN: [&str; 9] = ["anyOf", "oneOf", "allOf", "$ref", "$defs", "definitions", "title", "default", "additionalProperties"];

/// Gemini / Antigravity-safe schema lint. Returns the problems found (empty = OK).
pub fn lint_schema(path: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for k in m.keys() {
                if FORBIDDEN.contains(&k.as_str()) && path.rsplit('.').next() != Some("properties") {
                    out.push(format!("{path}: forbidden key {k:?}"));
                }
            }
            match m.get("type") {
                Some(Value::String(t)) if t == "null" => out.push(format!("{path}: null type")),
                Some(Value::Array(_)) => out.push(format!("{path}: type list")),
                Some(Value::String(t)) if t == "object" => {
                    let empty = m.get("properties").and_then(Value::as_object).map(|p| p.is_empty()).unwrap_or(true);
                    if empty {
                        out.push(format!("{path}: object without properties"));
                    }
                }
                Some(Value::String(t)) if t == "array" && !m.contains_key("items") => {
                    out.push(format!("{path}: array without items"))
                }
                _ => {}
            }
            for (k, child) in m {
                lint_schema(&format!("{path}.{k}"), child, out);
            }
        }
        Value::Array(a) => {
            for (i, child) in a.iter().enumerate() {
                lint_schema(&format!("{path}[{i}]"), child, out);
            }
        }
        _ => {}
    }
}

/// Lint a whole `tools/list` result.
pub fn lint_tools(tools: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for t in tools {
        let name = t.get("name").and_then(Value::as_str).unwrap_or("?");
        if t.get("outputSchema").is_some() {
            out.push(format!("{name}: has outputSchema"));
        }
        match t.get("inputSchema") {
            Some(s) => lint_schema(&format!("{name}.inputSchema"), s, &mut out),
            None => out.push(format!("{name}: no inputSchema")),
        }
    }
    out
}

struct Rpc {
    _child: Child,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Rpc {
    async fn send(&mut self, v: &Value) -> Result<()> {
        self.stdin.write_all(format!("{v}\n").as_bytes()).await?;
        self.stdin.flush().await?;
        Ok(())
    }

    async fn call(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        self.next += 1;
        let id = self.next;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = tokio::time::timeout(left, self.lines.next_line())
                .await
                .with_context(|| format!("{method}: no answer within {} s", timeout.as_secs()))??
                .with_context(|| format!("{method}: server closed stdout"))?;
            let v: Value = serde_json::from_str(&line)
                .with_context(|| format!("{method}: stdout is not JSON-RPC: {:?}", line.chars().take(120).collect::<String>()))?;
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue; // notification or another response
            }
            if let Some(e) = v.get("error") {
                bail!("{method}: error {e}");
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    async fn tool(&mut self, name: &str, args: Value) -> Result<(String, bool, u128)> {
        let t0 = Instant::now();
        let r = self.call("tools/call", json!({"name": name, "arguments": args}), Duration::from_secs(60)).await?;
        let ms = t0.elapsed().as_millis();
        let text = r["content"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        Ok((text, r.get("isError").and_then(Value::as_bool).unwrap_or(false), ms))
    }
}

fn first_line(s: &str) -> String {
    let l = s.lines().next().unwrap_or("").trim();
    if l.chars().count() > 90 {
        format!("{}…", l.chars().take(89).collect::<String>())
    } else {
        l.to_string()
    }
}

pub fn run(real: bool) -> i32 {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build();
    let rt = match rt {
        Ok(r) => r,
        Err(e) => {
            eprintln!("tokio: {e}");
            return 1;
        }
    };
    match rt.block_on(selftest(real)) {
        Ok(()) => {
            println!("\nMCP self-test OK");
            0
        }
        Err(e) => {
            println!(" ✗ {e:#}\n\nMCP self-test FAILED · log: {}", crate::logging::log_path("mcp").display());
            1
        }
    }
}

async fn selftest(real: bool) -> Result<()> {
    let exe = crate::paths::exe_path();
    let args: Vec<&str> = if real { vec!["mcp"] } else { vec!["--fake", "mcp", "--standalone"] };
    println!("{} self-test · {} {}", phase_engine::title(), exe.display(), args.join(" "));
    let mut cmd = tokio::process::Command::new(&exe);
    cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().with_context(|| format!("cannot start {}", exe.display()))?;
    let stdin = child.stdin.take().context("no stdin")?;
    let stdout = child.stdout.take().context("no stdout")?;
    let mut rpc = Rpc { _child: child, stdin, lines: BufReader::new(stdout).lines(), next: 0 };

    let t0 = Instant::now();
    let init = rpc
        .call(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "phase-selftest", "version": env!("CARGO_PKG_VERSION")}}),
            // the first call may auto-start the app (WebView2 cold start on a slow disk)
            Duration::from_secs(if real { 40 } else { 10 }),
        )
        .await?;
    let server = format!(
        "{} {}",
        init["serverInfo"]["name"].as_str().unwrap_or("?"),
        init["serverInfo"]["version"].as_str().unwrap_or("")
    );
    println!(" ✓ initialize: {server} ({} ms, protocol {})", t0.elapsed().as_millis(), init["protocolVersion"].as_str().unwrap_or("?"));
    rpc.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await?;

    let list = rpc.call("tools/list", json!({}), Duration::from_secs(10)).await?;
    let tools = list["tools"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let missing: Vec<&&str> = REQUIRED_TOOLS.iter().filter(|n| !names.contains(n)).collect();
    if !missing.is_empty() {
        bail!("tools/list is missing {missing:?} (got {names:?})");
    }
    let problems = lint_tools(&tools);
    if !problems.is_empty() {
        bail!("tool schemas are not Gemini/Antigravity-safe:\n   {}", problems.join("\n   "));
    }
    println!(" ✓ tools/list: {} tools, schemas Gemini-safe ({})", names.len(), names.join(", "));

    // every step runs even if an earlier one failed (one retry each); failures are summed up
    let mut failed: Vec<String> = Vec::new();
    macro_rules! step {
        ($label:expr, $name:expr, $args:expr, $check:expr) => {{
            let mut last = String::new();
            let mut ok = None;
            for attempt in 0..2 {
                match rpc.tool($name, $args).await {
                    Ok((t, false, ms)) if $check(&t) => {
                        ok = Some((t, ms));
                        break;
                    }
                    Ok((t, _, _)) => last = first_line(&t),
                    Err(e) => last = format!("{e:#}"),
                }
                if attempt == 0 {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
            }
            match ok {
                Some((t, ms)) => {
                    println!(" ✓ {} ({ms} ms): {}", $label, first_line(&t));
                    Some((t, ms))
                }
                None => {
                    println!(" ✗ {}: {last}", $label);
                    failed.push($label.to_string());
                    None
                }
            }
        }};
    }
    step!("status", "status", json!({"verbose": true}), |_t: &str| true);
    step!("observe text (cold)", "observe", json!({"mode": "text"}), |t: &str| !t.is_empty());
    let warm = step!("observe text (warm)", "observe", json!({"mode": "text"}), |t: &str| !t.is_empty());
    if real {
        step!("observe hybrid", "observe", json!({"mode": "hybrid"}), |t: &str| !t.is_empty());
        step!("windows", "windows", json!({}), |_t: &str| true);
        step!("find", "find", json!({"query": "a", "limit": 3}), |_t: &str| true);
        if let Some((_, ms)) = warm {
            if ms > 120 {
                println!("   (observe text took {ms} ms warm; target ≤ 60 ms — see `phase-cli bench --real`)");
            }
        }
    } else {
        step!(
            "act on the simulated desktop",
            "act",
            json!({"actions": [{"type": "key", "keys": "ctrl+home"}], "observe_after": false}),
            |t: &str| t.contains("ok")
        );
    }
    let t = Instant::now();
    let mut rt_ok = 0;
    for _ in 0..10 {
        if rpc.tool("status", json!({})).await.is_ok() {
            rt_ok += 1;
        }
    }
    if rt_ok == 10 {
        println!(" ✓ round-trip: {:.1} ms/call", t.elapsed().as_secs_f64() * 100.0);
    } else {
        println!(" ✗ round-trip: {rt_ok}/10 calls answered");
        failed.push("round-trip".into());
    }
    if !failed.is_empty() {
        bail!("{} step(s) failed: {}", failed.len(), failed.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_catches_unsafe_schemas() {
        let good = json!([{"name": "act", "inputSchema": {"type": "object", "properties": {
            "actions": {"type": "array", "description": "x", "items": {"type": "object", "properties": {"type": {"type": "string", "enum": ["click"]}}}},
            "title": {"type": "string"}, "default": {"type": "string"}
        }}}]);
        assert!(lint_tools(good.as_array().unwrap()).is_empty(), "{:?}", lint_tools(good.as_array().unwrap()));
        let bad = json!([
            {"name": "a", "inputSchema": {"type": "object", "properties": {"x": {"anyOf": [{"type": "integer"}, {"type": "null"}]}}}},
            {"name": "b", "inputSchema": {"type": "object", "properties": {"l": {"type": "array"}}}, "outputSchema": {}},
            {"name": "c", "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}},
            {"name": "d", "inputSchema": {"type": "object", "properties": {"x": {"type": ["string", "null"], "default": null}}}}
        ]);
        let p = lint_tools(bad.as_array().unwrap());
        assert!(p.iter().any(|s| s.contains("anyOf")));
        assert!(p.iter().any(|s| s.contains("null type")));
        assert!(p.iter().any(|s| s.contains("array without items")));
        assert!(p.iter().any(|s| s.contains("outputSchema")));
        assert!(p.iter().any(|s| s.contains("object without properties")));
        assert!(p.iter().any(|s| s.contains("additionalProperties")));
        assert!(p.iter().any(|s| s.contains("type list")));
        assert!(p.iter().any(|s| s.contains("\"default\"")));
    }
}
