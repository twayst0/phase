//! Tries every part of the macOS layer on a real Mac and says what works, one line each:
//!
//! ```text
//! cargo run -p phase-mac --example probe          everything (it opens TextEdit and types into it)
//! cargo run -p phase-mac --example probe -- look  only what does not touch anything
//! ```
//! Needs the Accessibility and the Screen Recording permission (for the terminal it runs in). Ends
//! with 1 when something failed. CI runs it on GitHub's Macs.

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("this probe is for macOS");
}

#[cfg(target_os = "macos")]
fn main() {
    // no dialogs: nobody is there to answer them
    std::env::set_var("PHASE_NO_ASK", "1");
    let arg = std::env::args().nth(1).unwrap_or_default();
    phase_mac::init_process();
    std::thread::spawn(move || {
        let failed = match arg.as_str() {
            "overlay" => probe::overlay_part(true),
            "look" => probe::looking(),
            _ => probe::looking() + probe::doing() + probe::overlay_part(false) + probe::again_with_qa(),
        };
        println!("{}", if failed == 0 { "all well".to_string() } else { format!("{failed} failed") });
        std::process::exit((failed > 0) as i32);
    });
    // the agent cursor's window and the keyboard layout need a main loop
    phase_mac::run_main_loop();
}

#[cfg(target_os = "macos")]
mod probe {
    use phase_types::{Backend, Frame, MouseButton, Overlay, Rect, TypeMode, WinOp, WinSel, WindowInfo};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn say(ok: bool, what: &str, detail: impl std::fmt::Display) -> u32 {
        println!("{} {what:<22} {detail}", if ok { "ok  " } else { "FAIL" });
        !ok as u32
    }

    fn note(what: &str, detail: impl std::fmt::Display) {
        println!("  .  {what:<22} {detail}");
    }

    fn nap(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    fn until<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        let t0 = Instant::now();
        loop {
            if let Some(v) = f() {
                return Some(v);
            }
            if t0.elapsed() > Duration::from_secs(secs) {
                return None;
            }
            nap(120);
        }
    }

    fn backend() -> Arc<dyn Backend> {
        phase_mac::backend().expect("backend")
    }

    /// How many of the pixels in `r` are not the same (in ‰).
    fn changed(a: &Frame, b: &Frame, r: Rect) -> usize {
        let (mut n, mut all) = (0, 0);
        for y in r.y.max(0)..(r.y + r.h).min(a.height.min(b.height) as i32) {
            for x in r.x.max(0)..(r.x + r.w).min(a.width.min(b.width) as i32) {
                let i = (y as usize * a.width as usize + x as usize) * 4;
                all += 1;
                n += (0..3).any(|k| a.bgra[i + k].abs_diff(b.bgra[i + k]) > 12) as usize;
            }
        }
        if all == 0 {
            0
        } else {
            n * 1000 / all
        }
    }

    // ───────────────────────────── only looking ─────────────────────────────

    pub fn looking() -> u32 {
        let b = backend();
        let mut bad = 0;
        let missing = b.missing();
        bad += say(missing.is_empty(), "permissions", if missing.is_empty() { "both granted".to_string() } else { missing.join(" · ") });
        let (w, h) = b.screen_size();
        bad += say(w > 300 && h > 200, "screen", format!("{w}×{h} @ {}", b.scale_factor()));
        let mut times = Vec::new();
        for _ in 0..4 {
            match b.capture() {
                Ok(f) => times.push(f),
                Err(e) => bad += say(false, "capture", format!("{e:#}")),
            }
        }
        if let Some(f) = times.last() {
            let size = (f.width, f.height) == (w, h) && f.bgra.len() == (w * h * 4) as usize;
            let first = &f.bgra[..3];
            let plain = f.bgra.chunks_exact(4).all(|p| p[..3] == *first);
            let ms: Vec<u32> = times.iter().map(|f| f.capture_ms).collect();
            bad += say(size && !plain, "capture", format!("{} {}×{}, {ms:?} ms{}", b.capture_kind(), f.width, f.height, if plain { ", one colour only" } else { "" }));
        }
        match b.snapshot(200) {
            Ok(s) => {
                let bars = s.elements.iter().filter(|e| e.window == "Taskbar").count();
                bad += say(bars > 0, "menu bar and Dock", format!("{bars} elements: {:?}", s.elements.iter().filter(|e| e.window == "Taskbar").map(|e| e.name.as_str()).take(8).collect::<Vec<_>>()));
                note("in front", format!("{:?} of {:?}, {} elements, {} windows, {} ms", s.active_window, s.active_process, s.elements.len(), s.windows.len(), s.uia_ms));
            }
            Err(e) => bad += say(false, "snapshot", format!("{e:#}")),
        }
        let apps = b.apps();
        bad += say(apps.iter().any(|a| a.0 == "TextEdit") && apps.iter().any(|a| a.0 == "Finder"), "apps", format!("{} names", apps.len()));
        bad += say(b.has_url_handler("https") && !b.has_url_handler("phase-nobody-has-this"), "address handlers", "https yes, nonsense no");
        let work = b.work_area(10, 10);
        bad += say(work.w > 300 && work.h < h as i32 && work.y > 0, "work area", format!("{work:?}"));
        bad += say(b.local_time().is_some() && b.idle_ms().is_some(), "clock, idle", format!("{:?} {:?} ms", b.local_time(), b.idle_ms()));
        note("volume", format!("{:?}", b.volume()));
        note("battery", format!("{:?}", b.battery()));
        bad
    }

    // ───────────────────────────── doing ─────────────────────────────

    fn textedit(b: &Arc<dyn Backend>) -> Option<WindowInfo> {
        b.front().filter(|w| w.process == "TextEdit" && w.hwnd != 0)
    }

    /// What stands in the document in front, as the Accessibility API tells it.
    fn document(b: &Arc<dyn Backend>) -> String {
        b.snapshot(200).map(|s| s.elements.iter().filter(|e| e.role == "edit").map(|e| e.value.clone()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
    }

    pub fn doing() -> u32 {
        let b = backend();
        let mut bad = 0;
        for (x, y) in [(411, 317), (640, 402)] {
            let r = b.mouse_move(x, y);
            nap(120);
            let at = b.cursor_pos();
            bad += say(r.is_ok() && (at.0 - x).abs() <= 2 && (at.1 - y).abs() <= 2, "pointer", format!("sent to {x},{y}, is at {at:?}"));
        }
        let old = b.clipboard_get().ok();
        let set = b.clipboard_set("phase çığ 😀");
        bad += say(set.is_ok() && b.clipboard_get().ok().as_deref() == Some("phase çığ 😀"), "clipboard", "text there and back");

        let watch = phase_mac::watch();
        let heard = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let h2 = heard.clone();
        let started = watch.start(Arc::new(move |_| {
            h2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        bad += say(started.is_ok(), "input watch", started.err().map(|e| format!("{e:#}")).unwrap_or_else(|| "running".into()));
        watch.set_agent_active(true);

        let Some((_, id)) = b.apps().into_iter().find(|a| a.0 == "TextEdit") else { return bad + say(false, "TextEdit", "not installed") };
        let r = b.launch(&id);
        bad += say(r.is_ok(), "launch", r.err().map(|e| format!("{e:#}")).unwrap_or_else(|| id.clone()));
        until(15, || b.front().filter(|w| w.process == "TextEdit"));
        // it has to answer before it can take anything (the first start on a fresh Mac takes long)
        let t0 = Instant::now();
        let pid = b.front().map(|w| w.pid as i32).unwrap_or(0);
        let alive = until(45, || phase_mac::answers(pid).then_some(())).is_some();
        note("TextEdit answers", format!("{alive}, after {} ms", t0.elapsed().as_millis()));
        nap(900);
        // whatever it greets with (a file dialog, nothing): a new document
        let _ = b.key_combo("cmd+n");
        let Some(w) = until(10, || textedit(&b)) else {
            return bad + say(false, "TextEdit in front", format!("{:?}", b.front().map(|w| w.process)));
        };
        bad += say(true, "TextEdit in front", format!("{:?} {:?}", w.title, w.rect));
        nap(500);

        let typed = b.type_text("Hello phase\nşığ 42 😀", TypeMode::Keys);
        let doc = until(5, || Some(document(&b)).filter(|d| d.contains("42")));
        let d = doc.clone().unwrap_or_else(|| document(&b));
        let ok = typed.is_ok() && d.to_lowercase().contains("hello phase") && d.to_lowercase().contains("şığ 42"); // (TextEdit begins a line with a capital)
        bad += say(ok, "typing", format!("{d:?} {typed:?}"));
        if !ok {
            for l in phase_mac::explain(w.pid as i32) {
                note("why", l);
            }
            let _ = std::process::Command::new("screencapture").args(["-x", "/tmp/probe-typing.png"]).status();
        }
        let _ = b.key_combo("cmd+a");
        let _ = b.type_text("WALNUT garden 7351", TypeMode::Paste);
        let d = until(5, || Some(document(&b)).filter(|d| d.contains("7351"))).unwrap_or_else(|| document(&b));
        bad += say(d.contains("WALNUT garden 7351") && !d.contains("42"), "⌘A and paste", format!("{d:?}"));
        bad += say(b.clipboard_get().ok().as_deref() == Some("phase çığ 😀"), "clipboard restored", "");
        // large enough for any display
        for _ in 0..6 {
            let _ = b.key_combo("cmd+plus");
            nap(60);
        }
        nap(400);
        let at = textedit(&b).map(|w| w.rect).unwrap_or(w.rect);
        match b.ocr(at, "en-US") {
            Ok(words) => {
                let hit = words.iter().find(|w| w.text.contains("WALNUT"));
                bad += say(hit.is_some_and(|w| at.contains(w.rect.center().0, w.rect.center().1)), "reading the picture", format!("{:?} among {} words", hit, words.len()));
                // a double click on a word selects it: the box is where the word is, and so is the click
                if let Some(h) = hit {
                    let (x, y) = h.rect.center();
                    let _ = b.click(x, y, MouseButton::Left, 2);
                    nap(200);
                    let _ = b.type_text("cedar", TypeMode::Keys);
                    let d = until(5, || Some(document(&b)).filter(|d| d.contains("cedar"))).unwrap_or_else(|| document(&b));
                    bad += say(d.contains("cedar") && !d.contains("WALNUT"), "double click on it", format!("{d:?}"));
                }
            }
            Err(e) => bad += say(false, "reading the picture", format!("{e:#}")),
        }
        bad += say(b.caret_rect().is_some_and(|c| at.contains(c.x, c.y)), "text cursor", format!("{:?}", b.caret_rect()));
        bad += say(b.focused_element().is_some_and(|e| e.role == "edit"), "focused element", format!("{:?}", b.focused_element().map(|e| e.role)));

        let sel = WinSel { hwnd: textedit(&b).map(|w| w.hwnd).unwrap_or(0), ..Default::default() };
        let s = b.scale_factor() as i32;
        let want = Rect::new(120 * s, 90 * s, 640 * s, 420 * s);
        let _ = b.window_op(&sel, WinOp::Place(want));
        nap(400);
        let got = b.window_rect(sel.hwnd);
        bad += say(got.is_some_and(|g| (g.x - want.x).abs() <= 2 && (g.y - want.y).abs() <= 2 && (g.w - want.w).abs() <= 4), "placing a window", format!("{want:?} → {got:?}"));
        let _ = b.window_op(&sel, WinOp::Maximize);
        nap(400);
        let big = b.window_rect(sel.hwnd);
        let area = b.work_area(want.x, want.y);
        bad += say(big.is_some_and(|g| (g.w - area.w).abs() <= 8 && (g.x - area.x).abs() <= 4), "maximizing", format!("{area:?} → {big:?}"));
        let _ = b.window_op(&sel, WinOp::Minimize);
        let gone = until(5, || b.snapshot(10).ok().and_then(|s| s.windows.into_iter().find(|w| w.hwnd == sel.hwnd)).filter(|w| w.minimized));
        bad += say(gone.is_some(), "minimizing", "");
        let back = b.focus_window("TextEdit").ok().flatten().is_some() && until(5, || textedit(&b)).is_some();
        bad += say(back, "bringing it back", "");

        // the pointer is borrowed for a click only
        b.set_ghost(true);
        let _ = b.mouse_move(700, 500);
        nap(80);
        b.give_back_cursor();
        nap(80);
        let home = b.cursor_pos();
        let r = b.window_rect(sel.hwnd).unwrap_or(area);
        let _ = b.click(r.x + r.w / 2, r.y + r.h / 2, MouseButton::Left, 1);
        nap(120);
        let after = b.cursor_pos();
        b.set_ghost(false);
        bad += say((after.0 - home.0).abs() <= 2 && (after.1 - home.1).abs() <= 2, "borrowed pointer", format!("{home:?} → {after:?}"));
        bad += say(heard.load(std::sync::atomic::Ordering::SeqCst) == 0, "own input ignored", format!("{} signals", heard.load(std::sync::atomic::Ordering::SeqCst)));
        watch.stop();

        let t0 = Instant::now();
        let yes = b.confirm_box("phase", "Nobody answers this question.", 2);
        bad += say(!yes && t0.elapsed() < Duration::from_secs(8), "question without answer", format!("no, after {} ms", t0.elapsed().as_millis()));

        // without saving: it is only a test
        bad += say(b.kill_tree(w.pid), "ending a program", "");
        if let Some(o) = old {
            let _ = b.clipboard_set(&o);
        }
        bad
    }

    // ───────────────────────────── the agent cursor ─────────────────────────────

    /// With PHASE_QA=1 it has to be in the picture, otherwise it must not be.
    pub fn overlay_part(qa: bool) -> u32 {
        let b = backend();
        let what = if qa { "cursor in the picture" } else { "cursor not in it" };
        let t0 = Instant::now();
        note("first picture", format!("{:?} after {} ms", b.capture().map(|f| f.width).map_err(|e| format!("{e:#}")), t0.elapsed().as_millis()));
        let o = match phase_mac::start_overlay() {
            Ok(o) => o,
            Err(e) => return say(false, "agent cursor", format!("{e:#}")),
        };
        nap(1500); // its window comes with the main loop
        let (w, h) = b.screen_size();
        let r = Rect::new(w as i32 / 3, h as i32 / 3, w as i32 / 4, h as i32 / 5);
        let before = match b.capture() {
            Ok(f) => f,
            Err(e) => return say(false, what, format!("no picture before: {e:#}")),
        };
        nap(700);
        let still = b.capture().map(|f| changed(&before, &f, r)).unwrap_or(1000);
        o.glide_to(r.x + r.w / 2, r.y + r.h / 2, 200, phase_types::CursorKind::Click, "probe");
        o.highlight(r, "probe", 6000);
        o.set_working(true);
        nap(1200);
        let after = match b.capture() {
            Ok(f) => f,
            Err(e) => return say(false, what, format!("no picture after: {e:#}")),
        };
        let there = changed(&before, &after, r);
        o.set_working(false);
        o.hide_cursor();
        nap(300);
        o.shutdown();
        let ok = if qa { there > still + 5 } else { there <= still + 2 };
        say(ok, what, format!("{there} ‰ of the picture changed (by itself: {still} ‰)"))
    }

    /// PHASE_QA is looked at once per process: another one has to try it.
    pub fn again_with_qa() -> u32 {
        let me = std::env::current_exe().expect("path of this program");
        match std::process::Command::new(me).arg("overlay").env("PHASE_QA", "1").status() {
            Ok(s) => !s.success() as u32,
            Err(e) => say(false, "second process", e),
        }
    }
}
