//! Who runs on the main thread. macOS wants its windows made there, inside a run loop. The bar's
//! window brings one; `phase mcp --standalone` and `phase engine --headless` have none, so on macOS
//! their work goes to another thread and the main one waits for [`need`]. Elsewhere: no difference.

#[cfg(target_os = "macos")]
static ASK: std::sync::OnceLock<std::sync::mpsc::Sender<()>> = std::sync::OnceLock::new();

/// Do `work` and end the process with its code.
pub fn run(work: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = ASK.set(tx);
        let started = std::thread::Builder::new().name("phase-main".into()).spawn(move || std::process::exit(work()));
        if started.is_err() {
            return 1;
        }
        let _ = rx.recv();
        phase_mac::run_main_loop();
        // the loop only ends with the process
        loop {
            std::thread::park();
        }
    }
    #[cfg(not(target_os = "macos"))]
    work()
}

/// The desktop is about to be used in earnest: the main thread has to serve it.
pub fn need() {
    #[cfg(target_os = "macos")]
    if let Some(tx) = ASK.get() {
        let _ = tx.send(());
    }
}
