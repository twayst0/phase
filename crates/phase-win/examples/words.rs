//! The running words, the clock and a stopwatch on the real screen (Windows, or under Wine):
//! `cargo run -p phase-win --example words`; with `PHASE_QA=1` and a folder it saves pictures there.

#[cfg(not(windows))]
fn main() {
    eprintln!("words is Windows-only");
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use phase_types::{Backend, Fx, Overlay, Rect, TimeShow};
    use std::time::Duration;
    let b = phase_win::WinBackend::new()?;
    let (w, h) = b.screen_size();
    let o = phase_win::LayeredOverlay::start()?;
    let dir = std::env::args().nth(1);
    let shot = |n: usize| {
        let Some(d) = &dir else { return };
        let f = b.capture().expect("capture");
        let mut p = tiny_skia::Pixmap::new(f.width, f.height).unwrap();
        for (d, s) in p.data_mut().chunks_exact_mut(4).zip(f.bgra.chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
        p.save_png(format!("{d}/words-{n}.png")).unwrap();
    };
    let mut n = 0;
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
    o.fx(Fx::Time { x: w as i32 - 160, y: 50, light: true, show: TimeShow::Up { from: ms } });
    let rect = Rect::new(w as i32 / 5, h as i32 - 220, w as i32 * 3 / 5, 170);
    for (text, voice) in [
        ("The running words light up one after the other, line after line, while they are read aloud. When the text is longer than three lines it moves on by itself, softly, and the lines that were read step back.", true),
        ("Merhaba dünya! Çağrı, ışık, şöyle güzel.", false),
        ("これは日本語です。مرحبا بك في البيت. नमस्ते दुनिया", false),
    ] {
        o.fx(Fx::Lyric { rect, text: text.into(), light: true, voice, stay: 700 });
        if voice {
            let mut at = 0;
            for (i, word) in text.split(' ').enumerate() {
                if i % 12 == 7 {
                    shot(n);
                    n += 1;
                }
                o.fx(Fx::LyricAt { at });
                at += word.encode_utf16().count() as u32 + 1;
                std::thread::sleep(Duration::from_millis(170));
            }
            o.fx(Fx::LyricEnd);
        }
        std::thread::sleep(Duration::from_millis(1200));
        shot(n);
        n += 1;
        std::thread::sleep(Duration::from_millis(3000));
    }
    o.fx(Fx::Time { x: w as i32 - 160, y: 50, light: true, show: TimeShow::Clock });
    std::thread::sleep(Duration::from_millis(900));
    shot(n);
    o.fx(Fx::TimeOff);
    std::thread::sleep(Duration::from_millis(600));
    println!("words: done");
    Ok(())
}
