//! Screen capture, one monitor at a time: DXGI Desktop Duplication on a dedicated thread, GDI
//! BitBlt fallback. Frames are top-down BGRA.

use super::windows::screen_size;
use anyhow::{anyhow, Result};
use phase_types::{Frame, Rect};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, SRCCOPY,
};

pub const KIND_GDI: u8 = 0;
pub const KIND_DXGI: u8 = 1;

/// A picture of this monitor (None: the primary one), and who gets it.
type Ask = (Option<Rect>, Sender<Result<Frame>>);

/// Handle to the capture thread.
pub struct Capturer {
    tx: Sender<Ask>,
    kind: Arc<AtomicU8>,
}

impl Capturer {
    pub fn start() -> Capturer {
        let (tx, rx) = channel::<Ask>();
        let kind = Arc::new(AtomicU8::new(KIND_GDI));
        let k = kind.clone();
        let spawned = std::thread::Builder::new().name("phase-capture".into()).spawn(move || capture_thread(rx, k));
        if let Err(e) = spawned {
            log::error!("capture thread failed to start: {e}");
        }
        Capturer { tx, kind }
    }

    pub fn kind(&self) -> &'static str {
        if self.kind.load(Ordering::Relaxed) == KIND_DXGI {
            "dxgi"
        } else {
            "gdi"
        }
    }

    pub fn capture(&self, monitor: Option<Rect>) -> Result<Frame> {
        let (rtx, rrx) = channel();
        if self.tx.send((monitor, rtx)).is_ok() {
            match rrx.recv_timeout(Duration::from_secs(3)) {
                Ok(r) => return r,
                Err(_) => log::warn!("capture thread did not answer in 3 s; using GDI on the caller thread"),
            }
        }
        let mut g = Gdi::default();
        let f = g.grab(monitor.unwrap_or_else(primary));
        g.release();
        f
    }
}

// ───────────────────────────── capture thread ─────────────────────────────

fn primary() -> Rect {
    let (w, h) = screen_size();
    Rect::new(0, 0, w as i32, h as i32)
}

/// What the thread keeps for one monitor.
struct Eye {
    /// None: the primary one, whatever its size is now
    of: Option<Rect>,
    dx: Option<Dxgi>,
    retry_at: Instant,
    backoff: Duration,
    gdi: Gdi,
    last: Option<Frame>,
    used: Instant,
}

impl Eye {
    fn new(of: Option<Rect>) -> Eye {
        Eye { of, dx: None, retry_at: Instant::now(), backoff: Duration::from_secs(10), gdi: Gdi::default(), last: None, used: Instant::now() }
    }

    fn look(&mut self, kind: &AtomicU8) -> Result<Frame> {
        let t0 = Instant::now();
        self.used = t0;
        let r = self.of.unwrap_or_else(primary);
        if self.dx.is_none() && t0 >= self.retry_at {
            match Dxgi::new(r) {
                Ok(d) => {
                    log::info!("capture: DXGI desktop duplication {}x{} at {},{}", d.w, d.h, r.x, r.y);
                    self.dx = Some(d);
                    self.backoff = Duration::from_secs(10);
                }
                Err(e) => {
                    // e.g. remote desktop, Wine, basic display driver: retry rarely (creation can take 100s of ms)
                    log::info!("capture: DXGI unavailable ({e}); using GDI, retry in {:?}", self.backoff);
                    self.retry_at = Instant::now() + self.backoff;
                    self.backoff = (self.backoff * 3).min(Duration::from_secs(300));
                }
            }
        }
        let mut result: Option<Result<Frame>> = None;
        if let Some(d) = self.dx.as_mut() {
            match d.grab(r, self.last.as_ref()) {
                Ok(Some(f)) => {
                    kind.store(KIND_DXGI, Ordering::Relaxed);
                    result = Some(Ok(f));
                }
                Ok(None) => {} // no frame yet → GDI below
                Err(e) => {
                    let lost = e.code() == DXGI_ERROR_ACCESS_LOST;
                    log::info!("capture: DXGI {} ({e}); falling back to GDI", if lost { "access lost" } else { "error" });
                    self.dx = None;
                    self.retry_at = Instant::now() + if lost { Duration::from_millis(250) } else { Duration::from_secs(5) };
                }
            }
        }
        let result = match result {
            Some(r) => r,
            None => {
                kind.store(KIND_GDI, Ordering::Relaxed);
                self.gdi.grab(r)
            }
        };
        result.map(|mut f| {
            f.capture_ms = t0.elapsed().as_millis() as u32;
            self.last = Some(f.clone());
            f
        })
    }
}

fn capture_thread(rx: Receiver<Ask>, kind: Arc<AtomicU8>) {
    let mut eyes: Vec<Eye> = Vec::new();
    while let Ok((of, reply)) = rx.recv() {
        // the others are let go after a while: each one holds a duplication and a picture
        eyes.retain(|e| {
            let keep = e.of == of || e.of.is_none() || e.used.elapsed() < Duration::from_secs(60);
            if !keep {
                log::debug!("capture: the monitor at {:?} is let go", e.of.map(|r| (r.x, r.y)));
            }
            keep
        });
        let i = eyes.iter().position(|e| e.of == of).unwrap_or_else(|| {
            eyes.push(Eye::new(of));
            eyes.len() - 1
        });
        let _ = reply.send(eyes[i].look(&kind));
    }
}

// ───────────────────────────── DXGI ─────────────────────────────

struct Dxgi {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: Option<ID3D11Texture2D>,
    w: u32,
    h: u32,
}

impl Dxgi {
    /// Of the monitor with this rectangle.
    fn new(of: Rect) -> windows::core::Result<Dxgi> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut i = 0;
            loop {
                let adapter = factory.EnumAdapters1(i)?; // ends with DXGI_ERROR_NOT_FOUND
                i += 1;
                let mut j = 0;
                while let Ok(output) = adapter.EnumOutputs(j) {
                    j += 1;
                    let desc = output.GetDesc()?;
                    let r = desc.DesktopCoordinates;
                    if !desc.AttachedToDesktop.as_bool() || (r.left, r.top) != (of.x, of.y) {
                        continue; // another monitor
                    }
                    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED {
                        return Err(windows::core::Error::new(DXGI_ERROR_ACCESS_LOST, "rotated monitor"));
                    }
                    let base: IDXGIAdapter = adapter.cast()?;
                    let levels: [D3D_FEATURE_LEVEL; 4] =
                        [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
                    let mut device: Option<ID3D11Device> = None;
                    let mut ctx: Option<ID3D11DeviceContext> = None;
                    D3D11CreateDevice(
                        &base,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        Some(&levels),
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut ctx),
                    )?;
                    let (Some(device), Some(ctx)) = (device, ctx) else {
                        return Err(windows::core::Error::new(DXGI_ERROR_ACCESS_LOST, "no D3D11 device"));
                    };
                    let out1: IDXGIOutput1 = output.cast()?;
                    let dup = out1.DuplicateOutput(&device)?;
                    let dd = dup.GetDesc();
                    return Ok(Dxgi {
                        device,
                        ctx,
                        dup,
                        staging: None,
                        w: dd.ModeDesc.Width,
                        h: dd.ModeDesc.Height,
                    });
                }
            }
        }
    }

    /// Ok(Some) = a frame (new, or `last` when nothing changed), Ok(None) = no frame available yet.
    fn grab(&mut self, of: Rect, last: Option<&Frame>) -> windows::core::Result<Option<Frame>> {
        if (of.w as u32, of.h as u32) != (self.w, self.h) {
            return Err(windows::core::Error::new(DXGI_ERROR_ACCESS_LOST, "display mode changed"));
        }
        let usable_last = last.filter(|f| f.width == self.w && f.height == self.h);
        let timeout = if usable_last.is_some() { 0 } else { 120 };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        let acquired = unsafe { self.dup.AcquireNextFrame(timeout, &mut info, &mut res) };
        match acquired {
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(usable_last.cloned()),
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        // From here on the frame must be released.
        let out = (|| -> windows::core::Result<Option<Frame>> {
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                if let Some(l) = usable_last {
                    return Ok(Some(l.clone())); // pointer-only update
                }
            }
            let Some(res) = res.as_ref() else { return Ok(usable_last.cloned()) };
            let tex: ID3D11Texture2D = res.cast()?;
            let staging = self.staging()?;
            unsafe {
                self.ctx.CopyResource(&staging, &tex);
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { self.ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))? };
            let row = (self.w * 4) as usize;
            let mut buf = vec![0u8; row * self.h as usize];
            unsafe {
                let src = mapped.pData as *const u8;
                for y in 0..self.h as usize {
                    std::ptr::copy_nonoverlapping(src.add(y * mapped.RowPitch as usize), buf.as_mut_ptr().add(y * row), row);
                }
                self.ctx.Unmap(&staging, 0);
            }
            Ok(Some(Frame { at: (of.x, of.y), width: self.w, height: self.h, bgra: Arc::new(buf), capture_ms: 0 }))
        })();
        unsafe {
            let _ = self.dup.ReleaseFrame();
        }
        out
    }

    fn staging(&mut self) -> windows::core::Result<ID3D11Texture2D> {
        if let Some(s) = &self.staging {
            return Ok(s.clone());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.w,
            Height: self.h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex))? };
        let tex = tex.ok_or_else(|| windows::core::Error::new(DXGI_ERROR_ACCESS_LOST, "staging texture"))?;
        self.staging = Some(tex.clone());
        Ok(tex)
    }
}

// ───────────────────────────── GDI ─────────────────────────────

impl Drop for Gdi {
    fn drop(&mut self) {
        self.release();
    }
}

/// Cached memory DC + DIB section for BitBlt captures.
#[derive(Default)]
struct Gdi {
    mem: Option<(HDC, HBITMAP, *mut u8, u32, u32)>,
}

impl Gdi {
    fn grab(&mut self, of: Rect) -> Result<Frame> {
        let (w, h) = (of.w.max(1) as u32, of.h.max(1) as u32);
        if self.mem.map(|m| (m.3, m.4)) != Some((w, h)) {
            self.release();
            self.mem = Some(Self::alloc(w, h)?);
        }
        let (mem, _bmp, bits, _, _) = self.mem.ok_or_else(|| anyhow!("GDI capture buffer missing"))?;
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return Err(anyhow!("GetDC(screen) failed"));
            }
            let ok = BitBlt(mem, 0, 0, w as i32, h as i32, screen, of.x, of.y, SRCCOPY | CAPTUREBLT);
            ReleaseDC(std::ptr::null_mut(), screen);
            if ok == 0 {
                return Err(anyhow!("BitBlt failed (secure desktop or no display?)"));
            }
            let len = (w * h * 4) as usize;
            let buf = std::slice::from_raw_parts(bits, len).to_vec();
            Ok(Frame { at: (of.x, of.y), width: w, height: h, bgra: Arc::new(buf), capture_ms: 0 })
        }
    }

    fn alloc(w: u32, h: u32) -> Result<(HDC, HBITMAP, *mut u8, u32, u32)> {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if mem.is_null() {
                return Err(anyhow!("CreateCompatibleDC failed"));
            }
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem);
                return Err(anyhow!("CreateDIBSection {w}x{h} failed"));
            }
            SelectObject(mem, bmp);
            Ok((mem, bmp, bits as *mut u8, w, h))
        }
    }

    fn release(&mut self) {
        if let Some((mem, bmp, _, _, _)) = self.mem.take() {
            unsafe {
                DeleteDC(mem);
                DeleteObject(bmp);
            }
        }
    }
}
