//! phase-cli.exe — console-subsystem twin of phase.exe for terminals and scripts.
//!
//! phase.exe is a GUI-subsystem program (no console window pops up when MCP clients start it), so
//! cmd/PowerShell don't wait for it. phase-cli.exe runs `phase.exe <same args>` with this
//! console's stdin/stdout/stderr and returns its exit code — `phase-cli doctor` just works.

fn main() {
    let exe = std::env::current_exe().ok();
    let target = exe
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.join(if cfg!(windows) { "phase.exe" } else { "phase" }))
        .unwrap_or_else(|| "phase.exe".into());
    let args: Vec<String> = std::env::args().skip(1).collect();
    match std::process::Command::new(&target).args(&args).status() {
        Ok(st) => std::process::exit(st.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("phase-cli: cannot run {}: {e}", target.display());
            std::process::exit(1);
        }
    }
}
