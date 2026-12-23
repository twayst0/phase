//! Does phase's Linux layer do what it says, on this very desktop? One line per check; ends with 1
//! if something failed. It starts a text editor, types into it, clicks and closes it again.
//!
//!     cargo run -p phase-linux --example probe

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    std::process::exit(linux::run());
}

#[cfg(target_os = "linux")]
mod linux {
    use phase_types::{Backend, Fx, InputWatch, MouseButton, Overlay, Rect, TypeMode, WinOp, WinSel};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    struct Log;
    impl log::Log for Log {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() <= log::Level::Info
        }
        fn log(&self, r: &log::Record) {
            if self.enabled(r.metadata()) && r.target().starts_with("phase") {
                println!("   · {}", r.args());
            }
        }
        fn flush(&self) {}
    }

    fn until<T>(secs: f64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let t = Instant::now();
        loop {
            if let Some(v) = f() {
                return Some(v);
            }
            if t.elapsed().as_secs_f64() > secs {
                return None;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn nap(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// How many pixels of a region differ clearly.
    fn differ(a: &phase_types::Frame, b: &phase_types::Frame, r: Rect) -> usize {
        let r = r.intersect(&Rect::new(0, 0, a.width as i32, a.height as i32));
        let mut n = 0;
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                let i = ((y * a.width as i32 + x) * 4) as usize;
                n += usize::from((0..3).any(|k| a.bgra[i + k].abs_diff(b.bgra[i + k]) > 24));
            }
        }
        n
    }

    pub fn run() -> i32 {
        let _ = log::set_logger(&Log).map(|()| log::set_max_level(log::LevelFilter::Info));
        let editor = std::env::args().nth(1).unwrap_or_else(|| "mousepad".into());
        let mut bad = 0;
        let mut check = |what: &str, ok: bool, detail: String| {
            println!("{} {what}: {detail}", if ok { "✓" } else { "✗" });
            bad += i32::from(!ok);
        };
        phase_linux::init_process();
        let b = match phase_linux::LinuxBackend::new() {
            Ok(b) => b,
            Err(e) => {
                println!("✗ backend: {e:#}");
                return 1;
            }
        };
        for m in b.missing() {
            println!("   ! {m}");
        }

        // ── the picture ──
        let t = Instant::now();
        match b.capture() {
            Ok(f) => {
                let first = &f.bgra[..3];
                let varied = f.bgra.chunks_exact(4).any(|p| &p[..3] != first);
                check("capture", (f.width, f.height) == b.screen_size(), format!("{}x{} {} in {} ms, varied {varied}", f.width, f.height, b.capture_kind(), t.elapsed().as_millis()));
            }
            Err(e) => check("capture", false, format!("{e:#}")),
        }
        println!("   scale {} · work area {:?} · {} programs · pictures in {:?}", b.scale_factor(), b.work_area(5, 5), b.apps().len(), b.pictures_dir());

        // ── the pointer ──
        let r = b.mouse_move(321, 234);
        nap(80);
        check("pointer", r.is_ok() && b.cursor_pos() == (321, 234), format!("{r:?}, now at {:?}", b.cursor_pos()));

        // ── a program: found by name, started, seen ──
        let app = b.apps().into_iter().find(|(n, id)| n.to_lowercase().contains(&editor) || id.to_lowercase().contains(&editor));
        check("programs", app.is_some(), format!("{app:?}"));
        let started = match &app {
            Some((_, id)) => b.launch(id),
            None => b.shell_open(&editor),
        };
        check("start", started.is_ok(), format!("{started:?}"));
        let win = until(20.0, || b.snapshot(50).ok()?.windows.into_iter().find(|w| w.process.to_lowercase().contains(&editor)));
        let Some(win) = win else {
            check("window", false, format!("no window of {editor}; there are {:?}", b.snapshot(5).map(|s| s.windows)));
            return 1;
        };
        check("window", !win.title.is_empty() && win.rect.w > 100, format!("{win:?}"));
        nap(700);
        let f = b.focus_window(&editor);
        check("focus", b.front().is_some_and(|w| w.pid == win.pid), format!("{f:?}"));

        // ── typing, and reading it back three ways ──
        const TEXT: &str = "Hello phase 123, günaydın şehir ĞİÖÇ €";
        let read = |want: &str| {
            until(6.0, || {
                let s = b.snapshot(300).ok()?;
                s.elements.into_iter().find(|e| e.role == "edit" && e.value.contains(want))
            })
        };
        let r = b.type_text(TEXT, TypeMode::Keys);
        let seen = read(TEXT);
        check("typing", r.is_ok() && seen.is_some(), match (&r, &seen) {
            (Err(e), _) => format!("{e:#}"),
            (_, Some(e)) => format!("{:?} at {:?}, focused {}", e.value, e.rect, e.focused),
            _ => format!("not read back; the window has {:?}", b.snapshot(300).map(|s| s.elements.iter().map(|e| format!("{} {:?} {:?}", e.role, e.name, e.value)).collect::<Vec<_>>())),
        });
        let _ = b.key_combo("ctrl+a");
        nap(120);
        let _ = b.key_combo("ctrl+c");
        nap(300);
        let c = b.clipboard_get();
        check("copy", c.as_deref().is_ok_and(|c| c.trim() == TEXT), format!("{c:?}"));
        let _ = b.key_combo("end");
        let _ = b.clipboard_set("kept");
        let r = b.type_text("\nسلام 日本 😀 pasted", TypeMode::Paste);
        let seen = read("日本 😀 pasted");
        check("pasting", r.is_ok() && seen.is_some() && b.clipboard_get().is_ok_and(|c| c == "kept"), format!("{r:?}, clipboard afterwards {:?}", b.clipboard_get()));

        // ── text nobody describes ──
        let (w, h) = b.screen_size();
        let words = b.ocr(Rect::new(0, 0, w as i32, h as i32), "en-US");
        let hit = words.as_ref().ok().and_then(|v| v.iter().find(|w| w.text.contains("phase") || w.text.contains("Hello")).cloned());
        check("reading the picture", hit.is_some(), match &words {
            Ok(v) => format!("{} words, {hit:?}", v.len()),
            Err(e) => format!("{e:#}"),
        });

        // ── clicking: a menu opens, Esc closes it ──
        let s = b.snapshot(300).unwrap_or_default();
        let menu = s.elements.iter().find(|e| matches!(e.role.as_str(), "menuitem" | "menu" | "button") && !e.name.is_empty() && e.window != "Taskbar" && e.rect.w > 8);
        if let Some(m) = menu {
            let before = b.capture().ok();
            let (x, y) = m.rect.center();
            let r = b.click(x, y, MouseButton::Left, 1);
            nap(500);
            let after = b.capture().ok();
            let n = before.zip(after).map(|(a, c)| differ(&a, &c, Rect::new(0, 0, w as i32, h as i32))).unwrap_or(0);
            check("click", r.is_ok() && n > 300, format!("{} {:?} at {x},{y}: {n} pixels changed", m.role, m.name));
            let _ = b.key_combo("escape");
            nap(300);
        } else {
            check("click", false, format!("nothing to click in {:?}", s.elements.iter().map(|e| (&e.role, &e.name)).collect::<Vec<_>>()));
        }

        // ── phase's own events are not the user's ──
        let signals = Arc::new(AtomicU32::new(0));
        let n = signals.clone();
        let watch = phase_linux::HookWatch::new();
        let on = watch.start(Arc::new(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
        }));
        watch.set_agent_active(true);
        nap(200);
        let _ = b.mouse_move(400, 300);
        let _ = b.mouse_move(500, 400);
        let _ = b.key_combo("shift");
        nap(300);
        check("own input is not a takeover", on.is_ok() && signals.load(Ordering::SeqCst) == 0, format!("{on:?}, {} signals", signals.load(Ordering::SeqCst)));
        watch.stop();

        // ── the agent cursor: seen by the user, not by the agent ──
        match phase_linux::start_overlay() {
            Err(e) => check("agent cursor", false, format!("{e:#}")),
            Ok(o) => {
                let spot = Rect::new(560, 420, 60, 60);
                let plain = b.capture();
                o.glide_to(580, 440, 0, phase_types::CursorKind::Point, "");
                nap(500);
                let hidden = b.capture();
                std::env::set_var("PHASE_QA", "1");
                let shown = b.capture();
                std::env::remove_var("PHASE_QA");
                if let (Ok(p), Ok(h), Ok(s)) = (plain, hidden, shown) {
                    let (dh, ds) = (differ(&p, &h, spot), differ(&p, &s, spot));
                    // under Wayland nothing can be left out of the picture
                    let ok = ds > 60 && (dh < ds / 4 || b.capture_kind() != "x11");
                    check("agent cursor", ok, format!("{ds} pixels of it on the screen, {dh} in the agent's picture"));
                }
                o.fx(Fx::Lyric { rect: Rect::new(300, 200, 600, 200), text: "Merhaba مرحبا 你好".into(), light: false, voice: false, stay: 600 });
                o.set_working(true);
                nap(700);
                o.set_working(false);
                o.hide_cursor();
                nap(500);
                o.shutdown();
            }
        }

        // ── the window: placed, large, put away, brought back, closed ──
        let sel = WinSel { pid: win.pid, ..Default::default() };
        let now = || until(0.1, || b.snapshot(5).ok()?.windows.into_iter().find(|w| w.pid == win.pid));
        let want = Rect::new(140, 120, 700, 480);
        let r = b.window_op(&sel, WinOp::Place(want));
        nap(700);
        let got = now().map(|w| w.rect).unwrap_or_default();
        let near = (got.x - want.x).abs() <= 6 && (got.y - want.y).abs() <= 6 && (got.w - want.w).abs() <= 12 && (got.h - want.h).abs() <= 12;
        check("placing", r.is_ok() && near, format!("wanted {want:?}, is {got:?}"));
        let _ = b.window_op(&sel, WinOp::Maximize);
        nap(700);
        let big = now().map(|w| w.rect).unwrap_or_default();
        check("maximizing", big.w > w as i32 * 9 / 10, format!("{big:?}"));
        let _ = b.window_op(&sel, WinOp::Minimize);
        nap(700);
        let away = now().is_none_or(|w| w.minimized);
        let _ = b.window_op(&sel, WinOp::Restore);
        nap(700);
        let back = now().is_some_and(|w| !w.minimized);
        check("putting away and bringing back", away && back, format!("away {away}, back {back}"));
        let _ = b.window_op(&sel, WinOp::Close);
        nap(900);
        // it asks whether to save: "Don't save" is a click like any other
        let ask = b.snapshot(200).unwrap_or_default().elements.into_iter().find(|e| e.role == "button" && ["don", "discard", "without"].iter().any(|n| e.name.to_lowercase().replace('_', "").contains(n)));
        if let Some(e) = &ask {
            let (x, y) = e.rect.center();
            let _ = b.click(x, y, MouseButton::Left, 1);
        }
        let gone = until(5.0, || now().is_none().then_some(())).is_some();
        check("closing", gone, format!("asked about saving: {:?}", ask.map(|e| e.name)));

        println!("{}", if bad == 0 { "all good".to_string() } else { format!("{bad} check(s) failed") });
        i32::from(bad > 0)
    }
}
