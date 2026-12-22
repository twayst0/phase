//! `phase.exe connect [<client>] [--write]`

use crate::eng::clients;
use serde_json::Value;

pub fn run(client: Option<&str>, write: bool) -> i32 {
    let exe = crate::paths::exe_path();
    let Some(client) = client else {
        println!("MCP clients (command: \"{}\" mcp)\n", exe.display());
        for c in clients::list(&exe) {
            let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let ok = c.get("configured").and_then(Value::as_bool).unwrap_or(false);
            println!("  {} {:<16} {}", if ok { "✓" } else { "·" }, s("id"), s("path"));
        }
        println!("\nphase.exe connect <client> --write   adds phase (a backup is made, other servers stay)");
        return 0;
    };
    if write {
        match clients::write(client, &exe) {
            Ok(p) => {
                println!("✓ phase added to {client}: {}", p.display());
                println!("  Restart the client (or refresh its MCP servers) to load it.");
                0
            }
            Err(e) => {
                println!("✗ {client}: {e:#}");
                1
            }
        }
    } else {
        match clients::render(client, &exe) {
            Ok((p, body)) => {
                println!("# {client} → {}\n{body}\n\n(write it with: phase.exe connect {client} --write)", p.display());
                0
            }
            Err(e) => {
                println!("✗ {client}: {e:#}");
                1
            }
        }
    }
}
