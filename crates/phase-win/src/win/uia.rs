//! UI Automation on a dedicated COM MTA worker thread. One CacheRequest + FindAllBuildCache per
//! window: every property is fetched in a single cross-process call.
//! A hung worker is abandoned and replaced (UIA can block on frozen apps despite the timeouts).

use crate::geom::role_for_control_type;
use parking_lot::Mutex;
use phase_types::{Element, Rect};
use std::mem::ManuallyDrop;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{HWND, VARIANT_FALSE};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_BSTR};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, AutomationElementMode_None, TreeScope_Descendants, UIA_AutomationIdPropertyId, UIA_BoundingRectanglePropertyId,
    UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId, UIA_NamePropertyId, UIA_ValueValuePropertyId,
};

/// Cap on raw elements read from one window (huge documents / grids).
const MAX_RAW: i32 = 4000;
/// How long a caller waits for the worker before giving up on UIA for this snapshot.
const JOB_TIMEOUT: Duration = Duration::from_millis(4000);
/// Taskbar contents rarely change: reuse them for this long (refreshed in the background, after
/// a reply, so a snapshot almost never waits for it).
const TASKBAR_TTL: Duration = Duration::from_millis(2500);

pub struct RawRead {
    pub window: Vec<Element>,
    pub taskbar: Vec<Element>,
    pub focused: Option<Element>,
    pub error: String,
}

struct Job {
    hwnd: isize,
    taskbar: isize,
    /// None = warm-up only (create the session, read the taskbar).
    reply: Option<Sender<RawRead>>,
}

pub struct Uia {
    worker: Mutex<Option<Sender<Job>>>,
}

impl Uia {
    pub fn new() -> Uia {
        Uia { worker: Mutex::new(None) }
    }

    fn sender(&self) -> Option<Sender<Job>> {
        let mut w = self.worker.lock();
        if w.is_none() {
            let (tx, rx) = channel::<Job>();
            let ok = std::thread::Builder::new().name("phase-uia".into()).spawn(move || worker(rx)).is_ok();
            if !ok {
                return None;
            }
            *w = Some(tx);
        }
        w.clone()
    }

    /// Start the worker and read the taskbar now, so the first real snapshot is already warm.
    pub fn warm(&self, taskbar: isize) {
        if let Some(tx) = self.sender() {
            let _ = tx.send(Job { hwnd: 0, taskbar, reply: None });
        }
    }

    /// Queue a read of the window (and the taskbar). Never fails: errors are reported in
    /// `RawRead::error` by [`Uia::finish_read`]. Queue a read and return at once (the caller can do other work meanwhile).
    pub fn start_read(&self, hwnd: isize, taskbar: isize) -> PendingRead {
        let Some(tx) = self.sender() else { return PendingRead(Err("UI Automation worker could not start")) };
        let (rtx, rrx) = channel();
        if tx.send(Job { hwnd, taskbar, reply: Some(rtx) }).is_err() {
            *self.worker.lock() = None;
            return PendingRead(Err("UI Automation worker stopped"));
        }
        PendingRead(Ok(rrx))
    }

    pub fn finish_read(&self, p: PendingRead) -> RawRead {
        let empty = |e: &str| RawRead { window: vec![], taskbar: vec![], focused: None, error: e.to_string() };
        let rrx = match p.0 {
            Ok(r) => r,
            Err(e) => return empty(e),
        };
        match rrx.recv_timeout(JOB_TIMEOUT) {
            Ok(r) => r,
            Err(_) => {
                log::warn!("UI Automation did not answer in {JOB_TIMEOUT:?}; abandoning the worker");
                *self.worker.lock() = None; // the stuck thread exits when its channel closes
                empty("UI Automation timed out (the app may be busy)")
            }
        }
    }
}

/// A read in flight (see [`Uia::start_read`]).
pub struct PendingRead(Result<Receiver<RawRead>, &'static str>);

struct Session {
    uia: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    cond: IUIAutomationCondition,
}

impl Session {
    fn new() -> windows::core::Result<Session> {
        unsafe {
            // CUIAutomation8 (Windows 8+) exposes IUIAutomation2 (timeouts); fall back to the v1 class.
            let uia: IUIAutomation = match CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) {
                Ok(u) => u,
                Err(_) => CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?,
            };
            if let Ok(u2) = uia.cast::<IUIAutomation2>() {
                let _ = u2.SetConnectionTimeout(1500);
                let _ = u2.SetTransactionTimeout(1500);
            }
            let cache = uia.CreateCacheRequest()?;
            // lightweight results: only the cached properties cross the process boundary
            let _ = cache.SetAutomationElementMode(AutomationElementMode_None);
            for p in [
                UIA_BoundingRectanglePropertyId,
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsEnabledPropertyId,
                UIA_AutomationIdPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_ValueValuePropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            let not_off = VARIANT {
                Anonymous: VARIANT_0 {
                    Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                        vt: VT_BOOL,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: VARIANT_0_0_0 { boolVal: VARIANT_FALSE },
                    }),
                },
            };
            let off_cond = uia.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &not_off)?;
            let cond = uia.CreateAndCondition(&uia.ControlViewCondition()?, &off_cond)?;
            Ok(Session { uia, cache, cond })
        }
    }

    fn element(&self, e: &IUIAutomationElement, window: &str) -> Option<Element> {
        unsafe {
            let r = e.CachedBoundingRectangle().ok()?;
            let ct = e.CachedControlType().ok()?.0;
            let role = role_for_control_type(ct);
            let name = e.CachedName().map(|b| b.to_string()).unwrap_or_default();
            let is_password = e.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
            let value = if is_password { String::new() } else { cached_string(e) };
            Some(Element {
                id: 0,
                role: role.to_string(),
                name,
                value: value.chars().take(200).collect(),
                rect: Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
                enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                focused: e.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
                is_password,
                automation_id: e.CachedAutomationId().map(|b| b.to_string()).unwrap_or_default(),
                window: window.to_string(),
            })
        }
    }

    fn read_window(&self, hwnd: isize, window: &str) -> windows::core::Result<Vec<Element>> {
        unsafe {
            let root = self.uia.ElementFromHandle(HWND(hwnd as *mut _))?;
            let arr = root.FindAllBuildCache(TreeScope_Descendants, &self.cond, &self.cache)?;
            let n = arr.Length()?.min(MAX_RAW);
            let mut out = Vec::with_capacity(n.max(0) as usize);
            for i in 0..n {
                if let Ok(e) = arr.GetElement(i) {
                    if let Some(el) = self.element(&e, window) {
                        out.push(el);
                    }
                }
            }
            Ok(out)
        }
    }

    fn focused(&self) -> Option<Element> {
        unsafe {
            let e = self.uia.GetFocusedElementBuildCache(&self.cache).ok()?;
            self.element(&e, "")
        }
    }
}

/// String value of a cached VT_BSTR property (ValuePattern.Value), "" otherwise.
unsafe fn cached_string(e: &IUIAutomationElement) -> String {
    let Ok(mut v) = e.GetCachedPropertyValue(UIA_ValueValuePropertyId) else { return String::new() };
    let s = if v.Anonymous.Anonymous.vt == VT_BSTR {
        let b: &BSTR = &v.Anonymous.Anonymous.Anonymous.bstrVal;
        b.to_string()
    } else {
        String::new()
    };
    let _ = VariantClear(&mut v);
    s
}

fn worker(rx: Receiver<Job>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let session = Session::new();
    if let Err(e) = &session {
        log::warn!("UI Automation unavailable: {e}");
    }
    let mut tb_cache: Option<(isize, Instant, Vec<Element>)> = None;
    while let Ok(job) = rx.recv() {
        let Some(reply) = job.reply else {
            // warm-up: fill the taskbar cache
            if let (Ok(s), true) = (&session, job.taskbar != 0) {
                let v = s.read_window(job.taskbar, "Taskbar").unwrap_or_default();
                tb_cache = Some((job.taskbar, Instant::now(), v));
            }
            continue;
        };
        let out = match &session {
            Err(e) => RawRead { window: vec![], taskbar: vec![], focused: None, error: format!("UI Automation unavailable: {e}") },
            Ok(s) => {
                let title = super::windows::title(job.hwnd as _);
                let (window, error) = if job.hwnd != 0 {
                    match s.read_window(job.hwnd, &title) {
                        Ok(v) => {
                            if v.len() < 12 {
                                super::a11y::wake(job.hwnd, v.len());
                            }
                            (v, String::new())
                        }
                        Err(e) => (vec![], format!("UI Automation: {e}")),
                    }
                } else {
                    (vec![], String::new())
                };
                let taskbar = if job.taskbar != 0 && job.taskbar != job.hwnd {
                    match &tb_cache {
                        // a stale cache is still served once; it is refreshed right after the reply
                        Some((h, t, v)) if *h == job.taskbar && t.elapsed() < TASKBAR_TTL * 4 => v.clone(),
                        _ => {
                            let v = s.read_window(job.taskbar, "Taskbar").unwrap_or_default();
                            tb_cache = Some((job.taskbar, Instant::now(), v.clone()));
                            v
                        }
                    }
                } else {
                    vec![]
                };
                RawRead { window, taskbar, focused: s.focused(), error }
            }
        };
        let _ = reply.send(out);
        // idle now: refresh a stale taskbar cache off the critical path
        if let (Ok(s), Some((h, t, _))) = (&session, &tb_cache) {
            if t.elapsed() >= TASKBAR_TTL {
                let h = *h;
                let v = s.read_window(h, "Taskbar").unwrap_or_default();
                tb_cache = Some((h, Instant::now(), v));
            }
        }
    }
    drop(session);
    unsafe { CoUninitialize() };
}
