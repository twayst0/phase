//! File logger behind the `log` facade (the engine and platform crates log through it too).
//!
//! `%LOCALAPPDATA%\phase\logs\<name>.log`, rotated at 1 MB, 3 generations (`.log.1`, `.log.2`).
//! Never writes to stdout (stdout is the MCP channel in `phase.exe mcp`).

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;

const MAX_BYTES: u64 = 1024 * 1024;
const GENERATIONS: u32 = 3;

struct Sink {
    path: PathBuf,
    file: Option<File>,
    size: u64,
}

struct Logger {
    sink: Mutex<Sink>,
    stderr: bool,
    level: log::LevelFilter,
}

static LOGGER: OnceLock<Logger> = OnceLock::new();

/// Rotate `path` → `.1` → `.2` (oldest dropped).
pub fn rotate(path: &Path, generations: u32) {
    let gen = |i: u32| PathBuf::from(format!("{}.{i}", path.display()));
    let _ = fs::remove_file(gen(generations - 1));
    for i in (1..generations - 1).rev() {
        let _ = fs::rename(gen(i), gen(i + 1));
    }
    let _ = fs::rename(path, gen(1));
}

fn open(path: &Path) -> (Option<File>, u64) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if fs::metadata(path).map(|m| m.len() > MAX_BYTES).unwrap_or(false) {
        rotate(path, GENERATIONS);
    }
    let f = OpenOptions::new().create(true).append(true).open(path).ok();
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    (f, size)
}

/// `YYYY-MM-DD HH:MM:SS.mmmZ`
pub fn stamp() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let base = crate::shell_core::format_utc(d.as_secs());
    // "…:SSZ" → "…:SS.mmmZ"
    format!("{}.{:03}Z", base.trim_end_matches('Z'), d.subsec_millis())
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= self.level
            && !(m.target().starts_with("hyper") || m.target().starts_with("tungstenite") || m.target().starts_with("mio"))
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = format!("{} {:<5} {}: {}\n", stamp(), r.level(), r.target(), r.args());
        if self.stderr {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        let mut s = self.sink.lock();
        if s.size + line.len() as u64 > MAX_BYTES {
            s.file = None;
            rotate(&s.path, GENERATIONS);
            let (f, size) = open(&s.path.clone());
            s.file = f;
            s.size = size;
        }
        if let Some(f) = s.file.as_mut() {
            if f.write_all(line.as_bytes()).is_ok() {
                s.size += line.len() as u64;
            }
        }
    }

    fn flush(&self) {
        if let Some(f) = self.sink.lock().file.as_mut() {
            let _ = f.flush();
        }
    }
}

/// Install the logger (first call wins). `name` = file stem ("phase", "mcp").
pub fn init(name: &str, stderr: bool) {
    let path = crate::paths::logs_dir().join(format!("{name}.log"));
    let (file, size) = open(&path);
    let level = match std::env::var("PHASE_LOG").unwrap_or_default().to_ascii_lowercase().as_str() {
        "trace" => log::LevelFilter::Trace,
        "debug" => log::LevelFilter::Debug,
        "warn" => log::LevelFilter::Warn,
        "error" => log::LevelFilter::Error,
        _ => log::LevelFilter::Info,
    };
    let logger = LOGGER.get_or_init(|| Logger {
        sink: Mutex::new(Sink { path, file, size }),
        stderr,
        level,
    });
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}

pub fn log_path(name: &str) -> PathBuf {
    crate::paths::logs_dir().join(format!("{name}.log"))
}

/// Panic hook: log the panic; one on the main thread in GUI mode also shows a message box (the
/// process has no console).
pub fn install_panic_hook(gui: bool) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("PANIC: {info}");
        log::logger().flush();
        // anywhere but on the main thread it is caught, or ends that one task: phase goes on
        let fatal = std::thread::current().name() == Some("main");
        if gui && !fatal {
            return;
        }
        if gui {
            #[cfg(windows)]
            crate::gui::win::message_box(
                "phase",
                &format!(
                    "phase beklenmeyen bir hatayla kapandı.\nphase closed after an unexpected error.\n\n{info}\n\nGünlük / Log: {}",
                    log_path("phase").display()
                ),
            );
        } else {
            default(info);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_three_generations() {
        let dir = std::env::temp_dir().join(format!("phase-log-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.log");
        for i in 0..5 {
            fs::write(&p, format!("gen{i}")).unwrap();
            rotate(&p, 3);
        }
        assert!(!p.exists());
        assert_eq!(fs::read_to_string(dir.join("x.log.1")).unwrap(), "gen4");
        assert_eq!(fs::read_to_string(dir.join("x.log.2")).unwrap(), "gen3");
        assert!(!dir.join("x.log.3").exists());
        let _ = fs::remove_dir_all(&dir);
        assert!(stamp().ends_with('Z') && stamp().contains('.'));
    }
}
