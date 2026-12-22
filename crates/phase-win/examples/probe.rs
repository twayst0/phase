//! Smoke test of the Windows platform layer.
//!
//! `probe.exe`                 capture / snapshot / window list / overlay creation (read-only)
//! `probe.exe --input`         + launches Notepad, focuses it, clicks, types Turkish text, presses keys
//! `probe.exe --overlay`       + shows the agent cursor gliding, clicking, a highlight and the edge glow
//! `probe.exe --save <file>`   save one captured frame as PNG (after the overlay demo if requested)
//! `probe.exe --watch <secs>`  keep the agent "active" and print human signals (Esc / takeover)

#[cfg(not(windows))]
fn main() {
    eprintln!("probe is Windows-only (cross-compile for x86_64-pc-windows-gnu and run it there or under Wine)");
}

#[cfg(windows)]
fn main() {
    if let Err(e) = real::main() {
        eprintln!("probe failed: {e:#}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod real {
    use phase_types::{Backend, CursorKind, HumanSignal, InputWatch, MouseButton, Overlay, Rect, TypeMode};
    use phase_win::{HookWatch, LayeredOverlay, WinBackend};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn ms(t: Instant) -> f64 {
        t.elapsed().as_secs_f64() * 1000.0
    }

    pub fn main() -> anyhow::Result<()> {
        let args: Vec<String> = std::env::args().collect();
        let has = |f: &str| args.iter().any(|a| a == f);
        let save = args.iter().position(|a| a == "--save").and_then(|i| args.get(i + 1)).cloned();

        let t = Instant::now();
        let b = WinBackend::new()?;
        println!("backend: {} (init {:.1} ms)", b.name(), ms(t));
        let (w, h) = b.screen_size();
        println!("screen: {w}x{h} · scale {:.2} · work area {:?}", b.scale_factor(), b.work_area(10, 10));
        println!("cursor: {:?}", b.cursor_pos());

        // capture timing
        let mut times = Vec::new();
        let mut last = None;
        for _ in 0..10 {
            let t = Instant::now();
            let f = b.capture()?;
            times.push(ms(t));
            last = Some(f);
        }
        let f = last.expect("frame");
        let nonzero = f.bgra.chunks_exact(4).filter(|p| p[0] | p[1] | p[2] != 0).count();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "capture: kind={} {}x{} first={:.1} ms median={:.1} ms max={:.1} ms · non-black px {:.1}%",
            b.capture_kind(),
            f.width,
            f.height,
            times[0],
            times[times.len() / 2],
            times[times.len() - 1],
            100.0 * nonzero as f64 / (f.width * f.height).max(1) as f64
        );

        // UIA snapshot
        let t = Instant::now();
        let s = b.snapshot(120)?;
        println!(
            "snapshot: {:.1} ms (uia {} ms) · active={:?} ({}) · {} elements · focused {:?} · {} windows",
            ms(t),
            s.uia_ms,
            s.active_window,
            s.active_process,
            s.elements.len(),
            s.focused,
            s.windows.len()
        );
        if !b.uia_error().is_empty() {
            println!("  uia: {}", b.uia_error());
        }
        for e in s.elements.iter().take(8) {
            println!("  [{}] {} {:?} {:?}", e.id, e.role, e.name, e.rect);
        }
        for wi in s.windows.iter().take(10) {
            println!("  window {:#x} {:?} ({}) {:?}{}", wi.hwnd, wi.title, wi.process, wi.rect, if wi.foreground { " *fg*" } else { "" });
        }

        // overlay creation
        let t = Instant::now();
        let ov = match LayeredOverlay::start() {
            Ok(o) => {
                println!("overlay: {} windows in {:.1} ms", o.hwnds().len(), ms(t));
                b.set_excluded_hwnds(&o.hwnds());
                Some(o)
            }
            Err(e) => {
                println!("overlay: FAILED {e:#}");
                None
            }
        };

        // hooks
        let hooks = HookWatch::new();
        let seen = Arc::new(std::sync::Mutex::new(Vec::<HumanSignal>::new()));
        let s2 = seen.clone();
        match hooks.start(Arc::new(move |sig| s2.lock().unwrap().push(sig))) {
            Ok(()) => println!("hooks: installed"),
            Err(e) => println!("hooks: FAILED {e:#}"),
        }
        hooks.set_agent_active(true);

        if has("--input") {
            input_demo(&b, ov.as_deref())?;
        }
        if has("--overlay") {
            if let Some(o) = ov.as_deref() {
                overlay_demo(o, w as i32, h as i32);
            }
        }
        if let Some(secs) = args.iter().position(|a| a == "--watch").and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<u64>().ok()) {
            println!("watch: agent active for {secs} s — move the mouse / press keys / Esc");
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(secs) {
                std::thread::sleep(Duration::from_millis(100));
            }
            // our own injected input must NOT be reported
            let before = seen.lock().unwrap().len();
            let (x, y) = b.cursor_pos();
            b.mouse_move(x + 80, y + 60)?;
            b.key_combo("esc")?;
            std::thread::sleep(Duration::from_millis(200));
            println!("watch: signals from our own SendInput: {}", seen.lock().unwrap().len() - before);
        }
        if let Some(path) = save {
            std::thread::sleep(Duration::from_millis(150));
            let f = b.capture()?;
            save_png(&path, &f)?;
            println!("saved {path}");
        }
        hooks.set_agent_active(false);
        println!("human signals seen (ours must be ignored): {:?}", seen.lock().unwrap());
        hooks.stop();
        if let Some(o) = ov {
            o.shutdown();
        }
        Ok(())
    }

    fn input_demo(b: &WinBackend, ov: Option<&LayeredOverlay>) -> anyhow::Result<()> {
        let t = Instant::now();
        b.shell_open("notepad.exe")?;
        let mut found = None;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            if let Some(w) = b.focus_window("notepad")? {
                found = Some(w);
                break;
            }
        }
        let Some(w) = found else { anyhow::bail!("notepad window not found") };
        println!("input: notepad {:?} focused after {:.0} ms", w.rect, ms(t));
        std::thread::sleep(Duration::from_millis(300));
        let (cx, cy) = (w.rect.x + w.rect.w / 2, w.rect.y + w.rect.h / 2);
        if let Some(o) = ov {
            o.glide_to(cx, cy, 160, CursorKind::Click, "Click · Notepad");
            std::thread::sleep(Duration::from_millis(170));
            o.click_fx(cx, cy, CursorKind::Click);
        }
        let t = Instant::now();
        b.click(cx, cy, MouseButton::Left, 1)?;
        println!("input: click {:.1} ms, cursor now {:?}", ms(t), b.cursor_pos());
        let t = Instant::now();
        b.type_text("phase çalışıyor: ğüşıöç İĞÜŞÖÇ ✓\n", TypeMode::Keys)?;
        println!("input: typed 36 chars in {:.1} ms", ms(t));
        b.type_text("pano ile yapıştırılan uzun metin — clipboard paste path", TypeMode::Paste)?;
        b.key_combo("ctrl+a")?;
        b.key_combo("end")?;
        b.scroll(cx, cy, 0, -2)?;
        std::thread::sleep(Duration::from_millis(300));
        let s = b.snapshot(60)?;
        println!("input: after typing → active {:?} ({}) · {} elements · {} windows: {:?}", s.active_window, s.active_process, s.elements.len(), s.windows.len(), s.windows.iter().map(|w| w.title.as_str()).collect::<Vec<_>>());
        if !b.uia_error().is_empty() {
            println!("input: uia: {}", b.uia_error());
        }
        if let Some(e) = s.elements.iter().find(|e| e.role == "edit" || e.role == "document") {
            println!("input: editor value = {:?}", e.value);
        }
        b.release_modifiers();
        Ok(())
    }

    fn overlay_demo(o: &LayeredOverlay, w: i32, h: i32) {
        o.set_working(true);
        let pts = [(w / 4, h / 3, "Click · Kaydet", CursorKind::Click), (w - 60, h / 2, "Scroll ↓", CursorKind::Scroll), (w / 2, h - 40, "Type · “Alışveriş listesi”", CursorKind::Type)];
        for (x, y, label, kind) in pts {
            o.glide_to(x, y, 220, kind, label);
            std::thread::sleep(Duration::from_millis(240));
            o.click_fx(x, y, kind);
            std::thread::sleep(Duration::from_millis(120));
        }
        o.highlight(Rect::new(w / 3, h / 4, 160, 40), "Önce burayı kaydet", 1500);
        std::thread::sleep(Duration::from_millis(400));
    }

    fn save_png(path: &str, f: &phase_types::Frame) -> anyhow::Result<()> {
        let mut pix = tiny_skia::Pixmap::new(f.width, f.height).ok_or_else(|| anyhow::anyhow!("pixmap"))?;
        let d = pix.data_mut();
        for (i, px) in f.bgra.chunks_exact(4).enumerate() {
            d[i * 4] = px[2];
            d[i * 4 + 1] = px[1];
            d[i * 4 + 2] = px[0];
            d[i * 4 + 3] = 255;
        }
        pix.save_png(path)?;
        Ok(())
    }
}
