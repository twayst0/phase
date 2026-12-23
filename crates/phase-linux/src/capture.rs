//! A picture of one monitor from the X server, without phase's own windows.
//!
//! X11 has no way to leave a window out of a picture. So phase looks what lies under its windows:
//! the compositor keeps the contents of every window, and the ones below are painted over the
//! place where phase's bar and cursor are.

use crate::x::{self, X};
use anyhow::{bail, Context, Result};
use phase_types::{Frame, Rect};
use std::sync::Arc;
use std::time::Instant;
use x11rb::connection::Connection;
use x11rb::protocol::composite::ConnectionExt as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK};
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, MapState, Window, WindowClass};

/// PHASE_QA=1: screenshots must show the bar and the agent cursor.
pub fn qa_mode() -> bool {
    std::env::var("PHASE_QA").map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false)
}

struct Pixels {
    data: Vec<u8>,
    /// 32: the fourth byte is how opaque it is (premultiplied)
    depth: u8,
}

fn get_image(x: &X, drawable: u32, r: Rect) -> Result<Pixels> {
    let i = x.conn.get_image(ImageFormat::Z_PIXMAP, drawable, r.x as i16, r.y as i16, r.w as u16, r.h as u16, !0)?.reply()?;
    let want = (r.w * r.h * 4) as usize;
    let mut data = i.data;
    if data.len() < want {
        bail!("the X server gave {} bytes for {}x{} (depth {})", data.len(), r.w, r.h, i.depth);
    }
    data.truncate(want);
    if i.depth == 30 {
        // ten bits a colour
        for p in data.chunks_exact_mut(4) {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            p.copy_from_slice(&[(v >> 2) as u8, (v >> 12) as u8, (v >> 22) as u8, 255]);
        }
    }
    Ok(Pixels { data, depth: i.depth })
}

/// Where phase's own windows can be seen, in X coordinates.
fn own_places(x: &X) -> Vec<(Window, Rect)> {
    let mut ours = crate::windows::excluded().lock().clone();
    if crate::bar::shown_in_pictures() {
        let stage = crate::overlay_ids();
        ours.retain(|w| stage.contains(w));
    }
    let mut out = Vec::new();
    for w in ours {
        let id = w as Window;
        let viewable = x.conn.get_window_attributes(id).ok().and_then(|c| c.reply().ok()).is_some_and(|a| a.map_state == MapState::VIEWABLE);
        if !viewable {
            continue;
        }
        let Some(r) = x.rect(id) else { continue };
        let shape = x.conn.shape_get_rectangles(id, SK::BOUNDING).ok().and_then(|c| c.reply().ok()).map(|s| s.rectangles).unwrap_or_default();
        match shape.is_empty() {
            true => out.push((id, r)),
            // a shape of many thin rows: its bounding box will do
            false => {
                let b = shape.iter().map(|s| Rect::new(s.x as i32, s.y as i32, s.width as i32, s.height as i32)).reduce(union).unwrap_or(r);
                out.push((id, Rect::new(r.x + b.x, r.y + b.y, b.w, b.h).intersect(&r)));
            }
        }
    }
    out.retain(|(_, r)| !r.is_empty());
    out
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x1, y1) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x1, y1, (a.x + a.w).max(b.x + b.w) - x1, (a.y + a.h).max(b.y + b.h) - y1)
}

/// Premultiplied BGRA over BGRX.
pub fn over(dst: &mut [u8], src: &[u8], opaque: bool) {
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        if opaque || s[3] == 255 {
            d[..3].copy_from_slice(&s[..3]);
        } else if s[3] > 0 {
            let k = 255 - s[3] as u32;
            for i in 0..3 {
                d[i] = (s[i] as u32 + (d[i] as u32 * k + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// What a place looks like that nobody can tell: the mean of the pixels around it.
pub fn around(bgra: &[u8], fw: i32, fh: i32, r: Rect) -> [u8; 3] {
    let (mut sum, mut n) = ([0u64; 3], 0u64);
    let mut add = |x: i32, y: i32| {
        if x >= 0 && y >= 0 && x < fw && y < fh {
            let i = ((y * fw + x) * 4) as usize;
            for k in 0..3 {
                sum[k] += bgra[i + k] as u64;
            }
            n += 1;
        }
    };
    for x in (r.x..r.x + r.w).step_by(4) {
        add(x, r.y - 2);
        add(x, r.y + r.h + 1);
    }
    for y in (r.y..r.y + r.h).step_by(4) {
        add(r.x - 2, y);
        add(r.x + r.w + 1, y);
    }
    match n {
        0 => [128; 3],
        n => [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8],
    }
}

pub fn fill(bgra: &mut [u8], fw: i32, fh: i32, r: Rect, c: [u8; 3]) {
    let r = r.intersect(&Rect::new(0, 0, fw, fh));
    for y in r.y..r.y + r.h {
        let a = ((y * fw + r.x) * 4) as usize;
        for p in bgra[a..a + (r.w * 4) as usize].chunks_exact_mut(4) {
            p[..3].copy_from_slice(&c);
        }
    }
}

/// Paint what lies below phase's windows over them.
fn uncover(x: &X, out: &mut [u8], mon: Rect) {
    let own = own_places(x);
    if own.is_empty() {
        return;
    }
    let ours: Vec<Window> = own.iter().map(|(w, _)| x.top(*w)).collect();
    // bottom to top
    let below: Vec<(Window, Rect)> = x
        .conn
        .query_tree(x.root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|t| t.children)
        .unwrap_or_default()
        .into_iter()
        .filter(|w| !ours.contains(w))
        .filter_map(|w| {
            let a = x.conn.get_window_attributes(w).ok()?.reply().ok()?;
            (a.map_state == MapState::VIEWABLE && a.class == WindowClass::INPUT_OUTPUT).then(|| x.rect(w).map(|r| (w, r))).flatten()
        })
        .collect();
    let wall = x.cards(x.root, x.atoms._XROOTPMAP_ID).first().copied().unwrap_or(0);
    for (_, place) in &own {
        let r = place.intersect(&mon);
        if r.is_empty() {
            continue;
        }
        let local = Rect::new(r.x - mon.x, r.y - mon.y, r.w, r.h);
        let c = around(out, mon.w, mon.h, local);
        let mut patch: Vec<u8> = [c[0], c[1], c[2], 255].repeat((r.w * r.h) as usize);
        if wall != 0 {
            if let Ok(p) = get_image(x, wall, r) {
                over(&mut patch, &p.data, true);
            }
        }
        for (w, wr) in &below {
            let i = r.intersect(wr);
            if i.is_empty() {
                continue;
            }
            let Ok(pix) = x.conn.generate_id() else { return };
            // only a window the compositor keeps has a picture of its own
            if x.conn.composite_name_window_pixmap(*w, pix).ok().and_then(|c| c.check().ok()).is_none() {
                continue;
            }
            let got = get_image(x, pix, Rect::new(i.x - wr.x, i.y - wr.y, i.w, i.h));
            let _ = x.conn.free_pixmap(pix);
            let Ok(p) = got else { continue };
            for row in 0..i.h {
                let d = (((i.y - r.y + row) * r.w + (i.x - r.x)) * 4) as usize;
                let s = (row * i.w * 4) as usize;
                let n = (i.w * 4) as usize;
                over(&mut patch[d..d + n], &p.data[s..s + n], p.depth != 32);
            }
        }
        for row in 0..r.h {
            let d = (((local.y + row) * mon.w + local.x) * 4) as usize;
            let s = (row * r.w * 4) as usize;
            let n = (r.w * 4) as usize;
            out[d..d + n].copy_from_slice(&patch[s..s + n]);
        }
    }
}

/// Of the primary monitor, or of the one with this rectangle.
pub fn capture(of: Option<Rect>) -> Result<Frame> {
    let t0 = Instant::now();
    let x = x::need()?;
    let all = x::monitors();
    let mon = match of {
        None => all.first().map(|m| m.0).context("no monitor")?,
        Some(r) => all.iter().map(|m| m.0).find(|m| x::from_x(*m) == r).context("that monitor is not there any more")?,
    };
    let at = x::from_x(mon);
    let mut p = get_image(x, x.root, mon)?;
    if !qa_mode() {
        uncover(x, &mut p.data, mon);
    }
    Ok(Frame { at: (at.x, at.y), width: mon.w as u32, height: mon.h as u32, bgra: Arc::new(p.data), capture_ms: t0.elapsed().as_millis() as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blending_and_filling() {
        let mut d = vec![100, 100, 100, 0, 100, 100, 100, 0, 100, 100, 100, 0];
        over(&mut d, &[10, 20, 30, 255, 0, 0, 0, 0, 50, 50, 50, 128], false);
        assert_eq!(d, [10, 20, 30, 0, 100, 100, 100, 0, 100, 100, 100, 0]);
        over(&mut d, &[1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0], true);
        assert_eq!(&d[..3], &[1, 2, 3]);
        // a dark hole in a bright picture is filled with what is around it
        let (w, h) = (40, 30);
        let mut f = vec![200u8; w * h * 4];
        let r = Rect::new(10, 10, 12, 8);
        fill(&mut f, w as i32, h as i32, r, [0; 3]);
        let c = around(&f, w as i32, h as i32, r);
        assert_eq!(c, [200; 3]);
        fill(&mut f, w as i32, h as i32, r, c);
        assert!(f.chunks(4).all(|p| p[0] == 200));
        fill(&mut f, w as i32, h as i32, Rect::new(30, 20, 100, 100), [1; 3]);
        assert_eq!(f[(29 * 40 + 39) * 4], 1);
    }
}
