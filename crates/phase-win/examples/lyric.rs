//! The running words over a dark and a bright screen, a few moments side by side:
//! `cargo run -p phase-win --example lyric -- out.png` (any host).
use phase_win::lyric::{dial, mask, Lyric};
use phase_win::render::Fonts;
use tiny_skia::{IntSize, Pixmap, PixmapPaint, Transform};

fn pix(mut d: Vec<u8>, w: u32, h: u32) -> Pixmap {
    d.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    Pixmap::from_vec(d, IntSize::from_wh(w, h).unwrap()).unwrap()
}

fn main() {
    let f = Fonts::load();
    let draw = |t: &str, px: f32| mask(&f, t, px);
    let text = "Tarkan'ın en çok dinlenen şarkısı Kuzu Kuzu. İki yüz on dört milyon kez dinlenmiş, şimdi çalıyor. İstersen sıradaki şarkıyı da açabilirim.";
    let mut out = Pixmap::new(1500, 940).unwrap();
    for (i, light) in [true, false].into_iter().enumerate() {
        let x0 = i as i32 * 750;
        for y in 0..940usize {
            for x in 0..750usize {
                let p = (y * 1500 + x + x0 as usize) * 4;
                // busy ground: stripes, blocks, a gradient
                let v = if light { 30 + (y / 14 % 5) * 9 + (x / 90 % 3) * 14 } else { 250 - (y / 14 % 5) * 7 - (x / 90 % 3) * 9 } as u8;
                out.data_mut()[p..p + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let l = Lyric::new(text, 600.0, 1.0, light, &draw);
        let mut b = Vec::new();
        for (k, (pos, top)) in [(0.0, 0.0), (4.4, 0.0), (9.5, l.top_for(l.line_of(9.5))), (13.0, l.top_for(l.line_of(13.0)) - 0.4)].into_iter().enumerate() {
            l.draw(pos, top, &mut b);
            let (w, h) = l.size();
            out.draw_pixmap(x0 + (750 - w as i32) / 2, 10 + k as i32 * 200, pix(b.clone(), w, h).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        let (d, w, h) = dial("02:14.6", 44.0, light, &draw);
        out.draw_pixmap(x0 + 40, 820, pix(d, w, h).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        let (d, w, h) = dial("17:30", 44.0, light, &draw);
        out.draw_pixmap(x0 + 420, 820, pix(d, w, h).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    out.save_png(std::env::args().nth(1).unwrap_or("lyric.png".into())).unwrap();
}
