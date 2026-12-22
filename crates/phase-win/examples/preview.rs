//! Renders the v0.6 overlay sprites onto sample desktops and saves PNG previews:
//! `cargo run -p phase-win --example preview -- <out-dir> [scale]`  (runs on any host)
//!
//! * `v6-cursor-states.png` — every feedback state on a light app (glide, lock, pulse, double,
//!   right-click, typing caret, scroll, drag path, highlight)
//! * `v6-cursor-dark.png`   — the same cursor + labels over a dark app and a photo-like wallpaper
//! * `v6-cursor-zoom.png`   — 3× zoom of the cursor and label for pixel checks
//! * `v66-notes.png`   — v0.6.6 "show me" markers (circle, box, underline, arrow, spot) and an
//!   answer card on the light desktop

use phase_types::{CursorKind, Dir, NoteShape, Rect as PRect};
use phase_win::render::{self, Fonts, Side};
use tiny_skia::{Color, Paint, Pixmap, PixmapPaint, Rect, Transform};

fn fill(p: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, c: (u8, u8, u8)) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(c.0, c.1, c.2, 255));
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        p.fill_rect(r, &paint, Transform::identity(), None);
    }
}

fn text(p: &mut Pixmap, f: &Fonts, s: &str, x: f32, y: f32, px: f32, c: (u8, u8, u8)) {
    f.draw(p, s, x, y, px, (c.0, c.1, c.2, 255));
}

/// A light desktop: soft wallpaper, a Notepad-like editor, a settings dialog with buttons.
fn light_desktop(w: u32, h: u32, f: &Fonts) -> Pixmap {
    let mut p = Pixmap::new(w, h).unwrap();
    for y in 0..h {
        let t = y as f32 / h as f32;
        fill(&mut p, 0.0, y as f32, w as f32, 1.0, ((214.0 + 12.0 * t) as u8, (222.0 + 6.0 * t) as u8, (232.0 - 4.0 * t) as u8));
    }
    // editor
    fill(&mut p, 40.0, 40.0, 760.0, 560.0, (250, 250, 250));
    fill(&mut p, 40.0, 40.0, 760.0, 32.0, (238, 238, 240));
    text(&mut p, f, "Adsız - Not Defteri", 54.0, 61.0, 12.0, (40, 40, 40));
    fill(&mut p, 40.0, 72.0, 760.0, 24.0, (246, 246, 246));
    for (i, m) in ["Dosya", "Düzen", "Biçim", "Görünüm", "Yardım"].iter().enumerate() {
        text(&mut p, f, m, 52.0 + i as f32 * 66.0, 89.0, 12.0, (30, 30, 30));
    }
    let lines = [
        "Merhaba! Bu satırı phase yazdı.",
        "Alışveriş listesi: süt, ekmek, peynir, çay",
        "Toplantı notları — perşembe 14:00",
        "",
        "Kısayollar: Ctrl+A, Ctrl+C, Alt → Biçim",
    ];
    for (i, l) in lines.iter().enumerate() {
        text(&mut p, f, l, 52.0, 120.0 + i as f32 * 22.0, 14.0, (20, 20, 20));
    }
    // a dialog with buttons on the right
    fill(&mut p, 840.0, 120.0, 520.0, 360.0, (243, 243, 243));
    fill(&mut p, 840.0, 120.0, 520.0, 34.0, (230, 230, 232));
    text(&mut p, f, "Ayarlar", 856.0, 142.0, 13.0, (30, 30, 30));
    fill(&mut p, 864.0, 184.0, 472.0, 32.0, (255, 255, 255));
    text(&mut p, f, "kullanici@ornek.com", 876.0, 205.0, 13.0, (60, 60, 60));
    for (i, (label, blue)) in [("Kaydet", true), ("İptal", false)].iter().enumerate() {
        let x = 1100.0 + i as f32 * 124.0;
        fill(&mut p, x, 420.0, 112.0, 34.0, if *blue { (0, 95, 184) } else { (225, 225, 225) });
        text(&mut p, f, label, x + 34.0, 442.0, 13.0, if *blue { (255, 255, 255) } else { (30, 30, 30) });
    }
    for i in 0..6 {
        fill(&mut p, 864.0, 240.0 + i as f32 * 26.0, 14.0, 14.0, (255, 255, 255));
        text(&mut p, f, &format!("Seçenek {}", i + 1), 888.0, 252.0 + i as f32 * 26.0, 12.0, (40, 40, 40));
    }
    p
}

fn dark_desktop(w: u32, h: u32, f: &Fonts) -> Pixmap {
    let mut p = Pixmap::new(w, h).unwrap();
    for y in 0..h {
        let t = y as f32 / h as f32;
        fill(&mut p, 0.0, y as f32, w as f32, 1.0, ((70.0 + 90.0 * t) as u8, (60.0 + 60.0 * t) as u8, (52.0 + 30.0 * t) as u8));
    }
    fill(&mut p, 60.0, 60.0, 700.0, 520.0, (30, 31, 35));
    fill(&mut p, 60.0, 60.0, 700.0, 36.0, (40, 41, 46));
    text(&mut p, f, "Terminal", 76.0, 84.0, 13.0, (220, 220, 220));
    for i in 0..9 {
        text(&mut p, f, &format!("> komut {} çalıştırıldı", i + 1), 80.0, 130.0 + i as f32 * 22.0, 13.0, (180, 220, 180));
    }
    fill(&mut p, 820.0, 140.0, 520.0, 400.0, (245, 245, 245));
    p
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or_else(|| ".".into());
    let s: f32 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(1.25);
    let fonts = Fonts::load();
    let (w, h) = (1400u32, 640u32);

    // ── light: all states ──
    let mut p = light_desktop(w, h, &fonts);
    let edge_t = (10.0 * s) as u32;
    for (side, x, y, len) in [(Side::Top, 0, 0, w), (Side::Bottom, 0, h as i32 - edge_t as i32, w), (Side::Left, 0, 0, h), (Side::Right, w as i32 - edge_t as i32, 0, h)] {
        let e = render::render_edge(len, edge_t, side);
        p.draw_pixmap(x, y, e.as_ref(), &PixmapPaint { opacity: 0.85, ..Default::default() }, Transform::identity(), None);
    }
    // 1. typing: caret at the end of line 1 + cursor with "Typing…"
    let caret = render::render_caret((18.0 * s) as i32, s);
    render::stamp(&mut p, &caret, 285, 106);
    let c = render::compose_cursor(s, "Typing… · Merhaba", CursorKind::Type, false, false, false, &fonts);
    render::stamp(&mut p, &c, 300, 128);
    // 2. drag-select across line 2 (path) + cursor at its end
    let path = render::render_path(52, 140, 330, 141, 1.0, s);
    render::stamp(&mut p, &path, 52, 140);
    // 3. double-click pulse on a word in line 3 (two pulses)
    let dbl = render::pulse_frames(s, 18, CursorKind::DoubleClick);
    render::stamp(&mut p, &dbl[3], 120, 160);
    render::stamp(&mut p, &dbl[9], 120, 160);
    // 4. right-click ring + label
    let rr = render::pulse_frames(s, 18, CursorKind::RightClick);
    render::stamp(&mut p, &rr[5], 420, 300);
    let c = render::compose_cursor(s, "Right-click · Seçim", CursorKind::RightClick, false, false, false, &fonts);
    render::stamp(&mut p, &c, 420, 300);
    // 5. scroll chevrons
    let ch = render::chevron_frames(Dir::Down, s, 12);
    render::stamp(&mut p, &ch[6], 640, 420);
    let c = render::compose_cursor(s, "Scroll ↓", CursorKind::Scroll, false, false, false, &fonts);
    render::stamp(&mut p, &c, 640, 420);
    // 6. target lock around "Kaydet" + cursor arriving (label)
    let lock = render::render_lock_rect(112, 34, 2.0 * s, s);
    render::stamp(&mut p, &lock, 1100, 420);
    let c = render::compose_cursor(s, "Click · Kaydet", CursorKind::Click, false, true, false, &fonts);
    render::stamp(&mut p, &c, 1156, 437);
    // 7. click pulse on a checkbox
    let pl = render::pulse_frames(s, 18, CursorKind::Click);
    render::stamp(&mut p, &pl[5], 871, 273);
    // 8. the corners of a screenshot of the dialog
    for (i, (x, y)) in [(852, 132), (1314, 132), (852, 434), (1314, 434)].iter().enumerate() {
        render::stamp(&mut p, &render::render_corner(i, s), *x, *y);
    }
    // 9. highlight with a label
    let hl = render::render_highlight(472, 32, "Önce e-postayı kontrol et", s, &fonts);
    render::stamp(&mut p, &hl, 864, 184);
    // 10. mid-glide cursor with an "Open" label near the right edge (label flips left)
    let c = render::compose_cursor(s, "Open · https://www.instagram.com", CursorKind::Open, false, true, true, &fonts);
    render::stamp(&mut p, &c, 1370, 610);
    let path_out = format!("{out}/v6-cursor-states.png");
    p.save_png(&path_out).expect("save");

    // ── dark ──
    let mut d = dark_desktop(w, h, &fonts);
    let c = render::compose_cursor(s, "Click · Çalıştır", CursorKind::Click, false, false, false, &fonts);
    render::stamp(&mut d, &c, 300, 260);
    let pl = render::pulse_frames(s, 18, CursorKind::Click);
    render::stamp(&mut d, &pl[4], 560, 300);
    let lock = render::render_lock_rect(220, 30, 2.0 * s, s);
    render::stamp(&mut d, &lock, 80, 420);
    let c = render::compose_cursor(s, "Key · Ctrl+Shift+Esc", CursorKind::Key, false, false, false, &fonts);
    render::stamp(&mut d, &c, 900, 220);
    let c = render::compose_cursor(s, "Drag · Dosya.txt", CursorKind::Drag, false, false, false, &fonts);
    let path = render::render_path(880, 420, 1180, 330, 0.8, s);
    render::stamp(&mut d, &path, 880, 420);
    render::stamp(&mut d, &c, 1150, 340);
    d.save_png(format!("{out}/v6-cursor-dark.png")).expect("save");

    // ── 3× zoom on light / dark halves ──
    let z = render::compose_cursor(s, "Click · Kaydet", CursorKind::Click, false, false, false, &fonts);
    let (zw, zh) = (z.pixmap.width() + 20, z.pixmap.height() + 20);
    let mut zoom = Pixmap::new(zw * 3 * 2, zh * 3).unwrap();
    fill(&mut zoom, 0.0, 0.0, (zw * 3) as f32, (zh * 3) as f32, (236, 233, 229));
    fill(&mut zoom, (zw * 3) as f32, 0.0, (zw * 3) as f32, (zh * 3) as f32, (30, 31, 35));
    for (i, ox) in [0u32, zw * 3].iter().enumerate() {
        let _ = i;
        zoom.draw_pixmap(
            0,
            0,
            z.pixmap.as_ref(),
            &PixmapPaint { quality: tiny_skia::FilterQuality::Nearest, ..Default::default() },
            Transform::from_translate(*ox as f32 + 30.0, 30.0).pre_scale(3.0, 3.0),
            None,
        );
    }
    zoom.save_png(format!("{out}/v6-cursor-zoom.png")).expect("save");

    // ── v0.6.6: notes ──
    let mut n = light_desktop(w, h, &fonts);
    let circ = render::render_note(NoteShape::Circle, 92, 30, 1.0, "Kaydet burada", s, &fonts);
    render::stamp(&mut n, &circ, 880, 470);
    let bx = render::render_note(NoteShape::Box, 170, 24, 1.0, "", s, &fonts);
    render::stamp(&mut n, &bx, 52, 76);
    let ul = render::render_note(NoteShape::Underline, 230, 18, 1.0, "", s, &fonts);
    render::stamp(&mut n, &ul, 52, 128);
    let ar = render::render_note(NoteShape::Arrow, 80, 26, 1.0, "Biçim menüsü", s, &fonts);
    render::stamp(&mut n, &ar, 184, 76);
    let sp = render::render_note(NoteShape::Spot, 160, 22, 1.0, "", s, &fonts);
    render::stamp(&mut n, &sp, 52, 196);
    let half = render::render_note(NoteShape::Circle, 92, 30, 0.45, "", s, &fonts);
    render::stamp(&mut n, &half, 1010, 470);
    n.save_png(format!("{out}/v66-notes.png")).expect("save");
    let _ = PRect::default();
    println!("wrote {path_out} + dark + zoom (scale {s}, font: {})", if fonts.semibold.is_some() { "yes" } else { "none" });
}
