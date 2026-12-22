//! The overlay on a real (or Wine's) desktop: moves, a redirected move, a click, the outline, the
//! screenshot corners; pictures of it → <dir>. `PHASE_QA=1 overlay.exe <dir>`
#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    use phase_types::{Backend, CursorKind, Fx, Overlay, Rect};
    use std::time::{Duration, Instant};
    let dir = std::env::args().nth(1).unwrap_or(".".into());
    let b = phase_win::WinBackend::new().expect("backend");
    let o = phase_win::LayeredOverlay::start().expect("overlay");
    let shot = |name: &str| {
        let f = b.capture().expect("capture");
        let mut p = tiny_skia::Pixmap::new(f.width, f.height).unwrap();
        for (d, s) in p.data_mut().chunks_exact_mut(4).zip(f.bgra.chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
        p.save_png(format!("{dir}/{name}.png")).unwrap();
    };
    let wait = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    o.glide_to(200, 200, 0, CursorKind::Click, "");
    wait(300);
    shot("a-rest");
    let t = Instant::now();
    o.glide_to(900, 500, 300, CursorKind::Click, "");
    wait(120);
    shot("b-moving");
    o.glide_to(600, 300, 260, CursorKind::Click, "");
    wait(420);
    o.fx(Fx::Lock { x: 600, y: 300, rect: Some(Rect::new(540, 284, 130, 34)) });
    wait(120);
    shot("c-outline");
    o.click_fx(600, 300, CursorKind::Click);
    wait(110);
    shot("d-click");
    wait(500);
    o.fx(Fx::Snap { rect: Rect::new(100, 80, 700, 420) });
    wait(260);
    shot("e-snap");
    wait(600);
    o.glide_to(760, 560, 220, CursorKind::Click, "Click · Kaydet");
    wait(400);
    shot("f-label");
    o.set_working(true);
    wait(500);
    shot("g-edges");
    o.hide_cursor();
    o.set_working(false);
    wait(600);
    shot("h-gone");
    println!("done in {:?}", t.elapsed());
    o.shutdown();
    wait(100);
}
