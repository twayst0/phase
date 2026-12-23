//! One phase per user (Linux and macOS): a lock on a file, and a socket beside it over which a
//! second start asks the first one to show itself. (Windows: a mutex and a window message, `win.rs`.)

use parking_lot::Mutex;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

static ASKED: Mutex<Option<UnixListener>> = Mutex::new(None);

fn dir() -> PathBuf {
    let d = crate::paths::local_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}

/// A socket's path may only be about a hundred bytes long.
fn socket() -> PathBuf {
    let p = dir().join("summon");
    if p.as_os_str().len() < 100 {
        return p;
    }
    std::env::temp_dir().join(format!("phase-summon-{}", unsafe { libc::getuid() }))
}

/// The lock: keep it for as long as the process lives. None: another phase has it.
pub fn acquire_single_instance() -> Option<File> {
    let f = File::options().create(true).truncate(false).write(true).open(dir().join("lock"));
    let f = match f {
        Ok(f) => f,
        // a read-only home: rather start than refuse to
        Err(e) => {
            log::warn!("no lock file: {e}");
            return File::open("/dev/null").ok();
        }
    };
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return None;
    }
    let p = socket();
    let _ = std::fs::remove_file(&p); // left over from a phase that ended suddenly
    match UnixListener::bind(&p) {
        Ok(l) => *ASKED.lock() = Some(l),
        Err(e) => log::warn!("a second start will not be able to show this one: {e}"),
    }
    Some(f)
}

/// Call `f` whenever phase is started again.
pub fn on_summon(f: impl Fn() + Send + 'static) {
    let Some(l) = ASKED.lock().take() else { return };
    let _ = std::thread::Builder::new().name("phase-summon".into()).spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
            let mut b = [0u8; 4];
            if s.read_exact(&mut b).is_ok() && &b == b"show" {
                f();
            }
        }
    });
}

pub fn summon_existing_instance() -> bool {
    UnixStream::connect(socket()).and_then(|mut s| s.write_all(b"show")).is_ok()
}
