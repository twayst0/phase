//! phase.exe — the phase bar, the MCP server and the CLI in one executable.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod autostart;
mod cli;
mod connect;
mod doctor;
mod eng;
mod engine_cmd;
mod logging;
mod main_loop;
mod mcp_cmd;
mod paths;
mod platform;
mod qa;
mod voice;
mod stt;
mod tts;
mod selftest;
mod server;
mod shell_core;
mod state;
#[cfg(not(feature = "real"))]
mod stub;

mod gui;

use cli::Cmd;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = match cli::parse(&args) {
        Ok(c) => c,
        Err(e) => {
            #[cfg(windows)]
            gui::win::attach_parent_console();
            eprintln!("phase: {e}");
            std::process::exit(2);
        }
    };
    #[cfg(windows)]
    if cli.is_console() {
        gui::win::attach_parent_console();
    }
    let code = match cli.cmd {
        Cmd::App { background, startup } => app(cli.fake, background, startup),
        Cmd::Mcp { standalone } => mcp_cmd::run(cli.fake, standalone),
        Cmd::Connect { client, write } => connect::run(client.as_deref(), write),
        Cmd::Doctor => doctor::run(cli.fake),
        Cmd::Selftest { real } => selftest::run(real),
        Cmd::Engine { port, token } => engine_cmd::run(cli.fake, port, token),
        Cmd::Shot { out } => qa::run_shot(&out),
        Cmd::Bench { real, n } => qa::run_bench(real, n),
        Cmd::Demo { shots } => qa::run_demo(&shots),
        Cmd::Version => {
            println!("{}", phase_engine::title());
            0
        }
        Cmd::Help => {
            print!("{}", cli::help());
            0
        }
    };
    std::process::exit(code);
}

fn app(fake: bool, background: bool, startup: bool) -> i32 {
    gui::main(fake, background, startup)
}
