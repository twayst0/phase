//! The stage's surfaces on Linux: small ARGB windows the window manager leaves alone
//! (override-redirect), above everything, with an empty input shape so that every click goes
//! through. Under Wayland they are XWayland windows, which desktops keep on top as well.

use crate::x::{self, X};
use phase_draw::lyric::TextMask;
use phase_draw::stage::{Desk, Stage, Surface};
use phase_types::{Overlay as _, Rect};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClipOrdering, Colormap, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, Gcontext, ImageFormat, Pixmap,
    PropMode, StackMode, VisualClass, Visualid, Window, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

pub fn start() -> anyhow::Result<Arc<Stage>> {
    let (tx, rx) = channel::<()>();
    let stage = Stage::start(
        move || XDesk::new(rx).map(|d| Box::new(d) as Box<dyn Desk>).map_err(|e| format!("{e:#}")),
        Box::new(move || {
            let _ = tx.send(());
        }),
    )?;
    crate::windows::excluded().lock().extend(stage.hwnds());
    Ok(stage)
}

struct Common {
    x: X,
    visual: Visualid,
    colormap: Colormap,
    gc: Gcontext,
    blended: bool,
}

struct XDesk {
    c: Rc<Common>,
    rx: Receiver<()>,
    frame: Duration,
    last: Instant,
}

impl XDesk {
    fn new(rx: Receiver<()>) -> anyhow::Result<XDesk> {
        // a connection of its own: drawing does not wait for a snapshot, nor the other way round
        let x = x::connect()?;
        let screen = &x.conn.setup().roots[x.screen];
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .map(|v| v.visual_id)
            .ok_or_else(|| anyhow::anyhow!("this X server has no transparent windows"))?;
        let colormap = x.conn.generate_id()?;
        x.conn.create_colormap(ColormapAlloc::NONE, colormap, x.root, visual)?;
        // a graphics context belongs to a depth: made with a pixmap of 32 bits
        let (p, gc) = (x.conn.generate_id()?, x.conn.generate_id()?);
        x.conn.create_pixmap(32, p, x.root, 1, 1)?;
        x.conn.create_gc(gc, p, &CreateGCAux::new())?.check()?;
        x.conn.free_pixmap(p)?;
        let blended = x.composited() || x::wayland();
        if !blended {
            log::info!("overlay: no compositor; the agent cursor gets hard edges");
        }
        let hz = refresh(&x).unwrap_or(60.0).clamp(30.0, 240.0);
        Ok(XDesk { c: Rc::new(Common { x, visual, colormap, gc, blended }), rx, frame: Duration::from_secs_f64(1.0 / hz), last: Instant::now() })
    }
}

/// Pictures per second of the primary monitor.
fn refresh(x: &X) -> Option<f64> {
    let r = x.conn.randr_get_screen_resources_current(x.root).ok()?.reply().ok()?;
    let hz = |id: u32| {
        let m = r.modes.iter().find(|m| m.id == id)?;
        let dots = m.htotal as f64 * m.vtotal as f64;
        (dots > 0.0).then(|| m.dot_clock as f64 / dots)
    };
    r.crtcs
        .iter()
        .filter_map(|c| x.conn.randr_get_crtc_info(*c, r.config_timestamp).ok()?.reply().ok())
        .filter_map(|c| hz(c.mode))
        .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))))
}

impl Desk for XDesk {
    fn surface(&mut self) -> Option<Box<dyn Surface>> {
        XSurface::new(self.c.clone()).map_err(|e| log::warn!("overlay: {e:#}")).ok().map(|s| Box::new(s) as Box<dyn Surface>)
    }
    fn scale_at(&self, _x: i32, _y: i32) -> f32 {
        (x::scale() as f32).clamp(1.0, 4.0)
    }
    fn cursor_pos(&self) -> (i32, i32) {
        crate::input::cursor_pos()
    }
    fn work_area(&self, px: i32, py: i32) -> Rect {
        crate::windows::work_area(px, py)
    }
    fn monitor_rect(&self, px: i32, py: i32) -> Rect {
        let (ax, ay) = x::to_x(px, py);
        let m = x::monitors();
        let r = m.iter().map(|m| m.0).find(|r| r.contains(ax, ay)).or_else(|| m.first().map(|m| m.0));
        r.map(x::from_x).unwrap_or(Rect::new(0, 0, 1280, 720))
    }
    fn caret(&self) -> Option<Rect> {
        None // AT-SPI knows it, but asking thirty times a second would slow the program down
    }
    fn local_hm(&self) -> (u32, u32) {
        crate::misc::local_time().map(|t| (t.3, t.4)).unwrap_or((0, 0))
    }
    fn text(&self, text: &str, px: f32) -> TextMask {
        pango_mask(text, px)
    }
    fn pump(&mut self) -> bool {
        // nothing in there is of interest, but it must not pile up
        loop {
            match self.c.x.conn.poll_for_event() {
                Ok(Some(_)) => {}
                Ok(None) => return true,
                Err(e) => {
                    log::warn!("overlay: the X server is gone ({e})");
                    return false;
                }
            }
        }
    }
    fn next_frame(&mut self) {
        let _ = self.c.x.conn.flush();
        let due = self.last + self.frame;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
            self.last = due;
        } else {
            self.last = now;
        }
    }
    fn wait(&mut self, d: Option<Duration>) {
        let _ = self.c.x.conn.flush();
        let r = match d {
            Some(d) => self.rx.recv_timeout(d),
            None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if r.is_ok() {
            while self.rx.try_recv().is_ok() {}
        }
        self.last = Instant::now();
    }
}

struct XSurface {
    c: Rc<Common>,
    win: Window,
    /// the picture as it was given (premultiplied BGRA), to fade it
    data: Vec<u8>,
    size: (u32, u32),
    at: (i32, i32),
}

impl XSurface {
    fn new(c: Rc<Common>) -> anyhow::Result<XSurface> {
        let win = c.x.conn.generate_id()?;
        let aux = CreateWindowAux::new().background_pixel(0).border_pixel(0).colormap(c.colormap).override_redirect(1);
        c.x.conn.create_window(32, win, c.x.root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, c.visual, &aux)?.check()?;
        c.x.conn.change_property32(PropMode::REPLACE, win, c.x.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[c.x.atoms._NET_WM_WINDOW_TYPE_TOOLTIP])?;
        c.x.conn.change_property8(PropMode::REPLACE, win, c.x.atoms._NET_WM_NAME, c.x.atoms.UTF8_STRING, b"phase overlay")?;
        c.x.conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"phase\0phase\0")?;
        // no input anywhere: clicks go to what is below
        c.x.conn.shape_rectangles(SO::SET, SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[])?;
        Ok(XSurface { c, win, data: vec![], size: (0, 0), at: (0, 0) })
    }

    /// Give the window a new picture: as its background, so that the server repaints it by itself.
    fn submit(&mut self, alpha: u8) -> anyhow::Result<()> {
        let (w, h) = self.size;
        let conn = &self.c.x.conn;
        let faded: Vec<u8>;
        let px: &[u8] = if alpha == 255 {
            &self.data
        } else {
            faded = self.data.iter().map(|b| (*b as u32 * alpha as u32 / 255) as u8).collect();
            &faded
        };
        let pix: Pixmap = conn.generate_id()?;
        conn.create_pixmap(32, pix, self.win, w as u16, h as u16)?;
        // in strips: a request has a largest size
        let row = (w * 4) as usize;
        let rows = ((conn.maximum_request_bytes().min(4 << 20) - 64) / row).max(1);
        for (i, strip) in px.chunks(rows * row).enumerate() {
            conn.put_image(ImageFormat::Z_PIXMAP, pix, self.c.gc, w as u16, (strip.len() / row) as u16, 0, (i * rows) as i16, 0, 32, strip)?;
        }
        conn.change_window_attributes(self.win, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
        let (ox, oy) = x::to_x(self.at.0, self.at.1);
        conn.configure_window(self.win, &ConfigureWindowAux::new().x(ox).y(oy).width(w).height(h))?;
        if !self.c.blended {
            self.cut(px)?;
        }
        conn.clear_area(false, self.win, 0, 0, 0, 0)?;
        conn.free_pixmap(pix)?;
        conn.flush()?;
        Ok(())
    }

    /// Without a compositor nothing is half transparent: only what is fairly solid is shown.
    fn cut(&self, px: &[u8]) -> anyhow::Result<()> {
        use x11rb::protocol::xproto::Rectangle;
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let mut parts: Vec<Rectangle> = Vec::new();
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let solid = |x: usize| px[(y * w + x) * 4 + 3] >= 110;
                if !solid(x) {
                    x += 1;
                    continue;
                }
                let a = x;
                while x < w && solid(x) {
                    x += 1;
                }
                parts.push(Rectangle { x: a as i16, y: y as i16, width: (x - a) as u16, height: 1 });
            }
        }
        self.c.x.conn.shape_rectangles(SO::SET, SK::BOUNDING, ClipOrdering::YX_BANDED, self.win, 0, 0, &parts)?;
        Ok(())
    }
}

impl Drop for XSurface {
    fn drop(&mut self) {
        let _ = self.c.x.conn.destroy_window(self.win);
        let _ = self.c.x.conn.flush();
    }
}

impl Surface for XSurface {
    fn id(&self) -> isize {
        self.win as isize
    }
    fn put(&mut self, data: &[u8], w: u32, h: u32, x: i32, y: i32, alpha: u8) -> bool {
        if w == 0 || h == 0 || w > 16_000 || h > 16_000 {
            return false;
        }
        self.data.clear();
        self.data.extend_from_slice(&data[..(w * h * 4) as usize]);
        self.size = (w, h);
        self.at = (x, y);
        self.submit(alpha).map_err(|e| log::debug!("overlay: {e:#}")).is_ok()
    }
    fn place(&mut self, x: i32, y: i32) {
        self.at = (x, y);
        let (ox, oy) = x::to_x(x, y);
        let _ = self.c.x.conn.configure_window(self.win, &ConfigureWindowAux::new().x(ox).y(oy));
        let _ = self.c.x.conn.flush();
    }
    fn fade(&mut self, alpha: u8) {
        let _ = self.submit(alpha);
    }
    fn show(&mut self) {
        let _ = self.c.x.conn.map_window(self.win);
        self.raise();
    }
    fn raise(&mut self) {
        let _ = self.c.x.conn.configure_window(self.win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));
        let _ = self.c.x.conn.flush();
    }
    fn hide(&mut self) {
        let _ = self.c.x.conn.unmap_window(self.win);
        let _ = self.c.x.conn.flush();
    }
}

/// A word drawn by Pango: it finds a font for every script and joins letters that belong together.
fn pango_mask(text: &str, px: f32) -> TextMask {
    let empty = TextMask { w: 1, h: 1, adv: px * 0.3, base: px * 0.8, a: vec![0] };
    draw(text, px).unwrap_or(empty)
}

fn draw(text: &str, px: f32) -> Option<TextMask> {
    let measure = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?;
    let layout_of = |cr: &cairo::Context| {
        let l = pangocairo::functions::create_layout(cr);
        let mut f = pango::FontDescription::from_string("Sans");
        f.set_weight(pango::Weight::Semibold);
        f.set_absolute_size(px as f64 * pango::SCALE as f64);
        l.set_font_description(Some(&f));
        l.set_text(text);
        l
    };
    let l = layout_of(&cairo::Context::new(&measure).ok()?);
    let (tw, th) = l.pixel_size();
    let base = l.baseline() as f32 / pango::SCALE as f32;
    let (w, h) = ((tw + (px * 0.3) as i32).max(1), th.max(1));
    let mut s = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let cr = cairo::Context::new(&s).ok()?;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        pangocairo::functions::show_layout(&cr, &layout_of(&cr));
    }
    s.flush();
    let stride = s.stride() as usize;
    let d = s.data().ok()?;
    let mut a = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        a.extend(d[y * stride..y * stride + w as usize * 4].chunks_exact(4).map(|p| p[3]));
    }
    Some(TextMask { w: w as usize, h: h as usize, adv: tw as f32, base, a })
}
