//! A look at the pointer: `cargo run -p phase-win --example pointer -- out.png`
use phase_win::pointer::{Feel, Pointer, Pose, Travel};
use tiny_skia::Pixmap;

fn blend(dst: &mut Pixmap, at: (i32, i32), size: (usize, usize), px: &[u8]) {
    let (w, h) = (dst.width() as i32, dst.height() as i32);
    let d = dst.data_mut();
    for y in 0..size.1 as i32 {
        for x in 0..size.0 as i32 {
            let (dx, dy) = (at.0 + x, at.1 + y);
            if dx < 0 || dy < 0 || dx >= w || dy >= h {
                continue;
            }
            let (i, o) = (((y * size.0 as i32 + x) * 4) as usize, ((dy * w + dx) * 4) as usize);
            let inv = 255 - px[i + 3] as u32;
            for (c, s) in [(0, 2), (1, 1), (2, 0)] {
                d[o + c] = (px[i + s] as u32 + d[o + c] as u32 * inv / 255).min(255) as u8;
            }
        }
    }
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or("pointer.png".into());
    let mut p = Pixmap::new(1280, 560).unwrap();
    for (i, c) in p.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (i % 1280, i / 1280);
        let v: [u8; 3] = if y > 300 { [30, 31, 36] } else if x < 640 { [250, 249, 247] } else { [120, 150, 175] };
        c.copy_from_slice(&[v[0], v[1], v[2], 255]);
    }
    let (mut buf, mut acc) = (Vec::new(), Vec::new());
    let one = Pointer::new(1.0);
    for (i, (tilt, size)) in [(0.0, 1.0), (-0.2, 1.0), (0.2, 1.0), (0.0, 0.86)].iter().enumerate() {
        for y in [60.0, 400.0] {
            let (at, sz) = one.draw(Pose { x: 60.0 + i as f64 * 60.0, y, tilt: *tilt, size: *size, alpha: 1.0 }, &[], &mut buf, &mut acc);
            blend(&mut p, at, sz, &buf);
        }
    }
    let big = Pointer::new(4.0);
    for (x, y) in [(400.0, 40.0), (760.0, 40.0), (400.0, 340.0)] {
        let (at, sz) = big.draw(Pose { x, y, tilt: 0.0, size: 1.6, alpha: 1.0 }, &[], &mut buf, &mut acc);
        blend(&mut p, at, sz, &buf);
    }
    // a move at 60 Hz: every frame of it
    let t = Travel::new((60.0, 480.0), (0.0, 0.0), (0.0, 0.0), (1200.0, 440.0), 0.3);
    let mut feel = Feel::default();
    let dt = 1.0 / 60.0;
    let mut s = 0.0;
    while s < 0.3 + dt {
        let (q, v, _) = t.at(s);
        let (tilt, size) = feel.step(v, false, dt);
        let head = Pose { x: q.0, y: q.1, tilt, size, alpha: 1.0 };
        let (at, sz) = one.draw(head, &Pointer::trail(t.at(s - dt * 0.8).0, head), &mut buf, &mut acc);
        blend(&mut p, at, sz, &buf);
        s += dt;
    }
    p.save_png(out).unwrap();
}
