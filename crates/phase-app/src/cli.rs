//! Command line of phase.exe.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cmd {
    /// The bar window (default). `background` = start hidden until summoned or a run starts.
    /// `startup` = Windows started it (v1.8): the bar comes without taking the keyboard.
    App { background: bool, startup: bool },
    /// MCP stdio server (pipe to the running app, auto-start it, or standalone).
    Mcp { standalone: bool },
    Connect { client: Option<String>, write: bool },
    Doctor,
    Selftest { real: bool },
    /// Engine + HTTP/WS server without a window.
    Engine { port: u16, token: Option<String> },
    /// QA: one screenshot of the primary monitor.
    Shot { out: String },
    /// QA: read-only speed table.
    Bench { real: bool, n: usize },
    /// QA: drive a Notepad the demo starts itself, with screenshots + timings.
    Demo { shots: String },
    Version,
    Help,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub fake: bool,
    pub cmd: Cmd,
}

impl Cli {
    /// Commands that print to a terminal (attach to the parent console on Windows).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn is_console(&self) -> bool {
        !matches!(self.cmd, Cmd::App { .. } | Cmd::Mcp { .. })
    }
}

pub const HELP: &str = "phase — open-source computer-use agent for Windows

USAGE
  phase.exe                         open the phase bar (Ctrl+Shift+Space shows/hides it,
                                    hold Alt+Shift+Space to speak)
  phase.exe --background            start hidden (shown when an agent starts working)
  phase.exe --startup               what Windows runs at sign-in (Settings → General)
  phase.exe mcp                     MCP stdio server for Antigravity / Claude / Cursor / Codex / Gemini CLI
  phase.exe connect                 list MCP clients and whether phase is configured in them
  phase.exe connect <client> [--write]
                                    print (or write, with a backup) the client's MCP config
                                    clients: antigravity, claude-desktop, claude-code, cursor,
                                             gemini-cli, codex, vscode
  phase.exe doctor                  check capture, UI Automation, WebView2, hotkey, configs
  phase.exe selftest [--real]       run phase.exe mcp and talk MCP to it
  phase.exe engine --headless [--port N] [--token T]
                                    engine + local web UI without a window (tests)

QA (use phase-cli.exe; start the app with PHASE_QA=1 so screenshots include the bar and cursor)
  phase-cli shot --out <file.png>   screenshot of the primary monitor
  phase-cli bench --real [--n 20]   read-only speed table (capture, UIA, observe, MCP round trip)
  phase-cli demo --shots <dir>      drive a Notepad the demo starts itself (only that PID):
                                    click by UIA id, Turkish typing, double-click, drag-select,
                                    right-click, scroll, Ctrl+A/C, Format menu; PNGs + timings.json

OPTIONS
  --fake                            simulated desktop (no real mouse/keyboard)
  --standalone                      (mcp) do not use or start the app; run the engine in-process
  --version
";

/// The help with this system's names in it.
pub fn help() -> String {
    if cfg!(windows) {
        return HELP.into();
    }
    let (os, extra) = if cfg!(target_os = "macos") { ("macOS", "") } else { ("Linux", "") };
    let h = HELP.split("QA (use").next().unwrap_or(HELP);
    let opts = HELP.split("OPTIONS").nth(1).unwrap_or("");
    format!("{h}OPTIONS{opts}{extra}").replace("agent for Windows", &format!("agent for {os}")).replace("phase.exe", "phase").replace("what Windows runs", "what the system runs").replace("UI Automation, WebView2", "accessibility, web page")
}

fn need_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .filter(|v| !v.starts_with("--"))
        .ok_or_else(|| format!("{flag} needs a value"))
}

/// Parses `args` (without the program name). Flags may appear anywhere.
pub fn parse(args: &[String]) -> Result<Cli, String> {
    let mut fake = false;
    let mut background = false;
    let mut startup = false;
    let mut standalone = false;
    let mut write = false;
    let mut real = false;
    let mut headless = false;
    let mut port: u16 = 0;
    let mut token: Option<String> = None;
    let mut out: Option<String> = None;
    let mut shots: Option<String> = None;
    let mut n: usize = 20;
    let mut words: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--fake" => fake = true,
            "--background" | "--hidden" => background = true,
            "--startup" => startup = true,
            "--standalone" => standalone = true,
            "--write" => write = true,
            "--real" => real = true,
            "--headless" => headless = true,
            "--port" => {
                let v = need_value(args, &mut i, "--port")?;
                port = v.parse().map_err(|_| format!("bad --port {v:?}"))?;
            }
            "--token" => token = Some(need_value(args, &mut i, "--token")?),
            "--out" => out = Some(need_value(args, &mut i, "--out")?),
            "--shots" => shots = Some(need_value(args, &mut i, "--shots")?),
            "--n" => {
                let v = need_value(args, &mut i, "--n")?;
                n = v.parse().map_err(|_| format!("bad --n {v:?}"))?;
            }
            "--version" | "-V" => words.insert(0, "version".into()),
            "-h" | "--help" | "/?" => words.insert(0, "help".into()),
            _ if a.starts_with("--port=") => {
                let v = &a[7..];
                port = v.parse().map_err(|_| format!("bad --port {v:?}"))?;
            }
            _ if a.starts_with("--token=") => token = Some(a[8..].to_string()),
            _ if a.starts_with("--") => return Err(format!("unknown option {a}")),
            _ => words.push(args[i].clone()),
        }
        i += 1;
    }
    let cmd = match words.first().map(|s| s.to_ascii_lowercase()) {
        None => Cmd::App { background, startup },
        Some(w) => match w.as_str() {
            "app" | "open" => Cmd::App { background, startup },
            "mcp" => Cmd::Mcp { standalone },
            "connect" => Cmd::Connect {
                client: words.get(1).map(|s| s.to_ascii_lowercase()),
                write,
            },
            "doctor" => Cmd::Doctor,
            "selftest" | "self-test" | "mcp-selftest" => Cmd::Selftest { real },
            "engine" => {
                if !headless {
                    return Err("`engine` runs without a window: use `phase.exe engine --headless` (or just `phase.exe` for the app)".into());
                }
                Cmd::Engine { port, token }
            }
            "shot" | "screenshot" => Cmd::Shot { out: out.or_else(|| words.get(1).cloned()).unwrap_or_else(|| "phase-shot.png".into()) },
            "bench" => Cmd::Bench { real, n },
            "demo" => Cmd::Demo { shots: shots.or_else(|| words.get(1).cloned()).unwrap_or_else(|| "phase-demo".into()) },
            "version" => Cmd::Version,
            "help" => Cmd::Help,
            other => return Err(format!("unknown command {other:?} (see phase.exe --help)")),
        },
    };
    Ok(Cli { fake, cmd })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Cli, String> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn commands() {
        assert_eq!(p("").unwrap(), Cli { fake: false, cmd: Cmd::App { background: false, startup: false } });
        assert_eq!(p("--background").unwrap().cmd, Cmd::App { background: true, startup: false });
        assert_eq!(p("--startup").unwrap().cmd, Cmd::App { background: false, startup: true });
        assert_eq!(p("mcp").unwrap(), Cli { fake: false, cmd: Cmd::Mcp { standalone: false } });
        assert_eq!(p("--fake mcp --standalone").unwrap(), Cli { fake: true, cmd: Cmd::Mcp { standalone: true } });
        assert_eq!(p("mcp --fake").unwrap().fake, true);
        assert_eq!(
            p("connect Antigravity --write").unwrap().cmd,
            Cmd::Connect { client: Some("antigravity".into()), write: true }
        );
        assert_eq!(p("connect").unwrap().cmd, Cmd::Connect { client: None, write: false });
        assert_eq!(p("selftest --real").unwrap().cmd, Cmd::Selftest { real: true });
        assert_eq!(
            p("engine --headless --port 8765 --token abc --fake").unwrap(),
            Cli { fake: true, cmd: Cmd::Engine { port: 8765, token: Some("abc".into()) } }
        );
        assert_eq!(p("engine --headless --port=0").unwrap().cmd, Cmd::Engine { port: 0, token: None });
        assert!(p("engine").is_err());
        assert!(p("engine --headless --port x").is_err());
        assert!(p("engine --headless --token").is_err());
        assert!(p("frobnicate").is_err());
        assert!(p("--nope").is_err());
        assert_eq!(p("--version").unwrap().cmd, Cmd::Version);
        assert_eq!(p("shot --out a/b.png").unwrap().cmd, Cmd::Shot { out: "a/b.png".into() });
        assert_eq!(p("shot").unwrap().cmd, Cmd::Shot { out: "phase-shot.png".into() });
        assert_eq!(p("bench --real --n 5").unwrap().cmd, Cmd::Bench { real: true, n: 5 });
        assert_eq!(p("demo --shots C:\\qa").unwrap().cmd, Cmd::Demo { shots: "C:\\qa".into() });
        assert!(p("bench --n x").is_err());
        assert!(p("demo").unwrap().is_console());
        assert_eq!(p("doctor --help").unwrap().cmd, Cmd::Help);
        assert!(p("doctor").unwrap().is_console() && !p("mcp").unwrap().is_console() && !p("").unwrap().is_console());
    }
}
