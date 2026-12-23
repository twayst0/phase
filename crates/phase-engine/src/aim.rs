//! Hitting what the agent means (v1.1).
//!
//! The model often clicks by x,y it read off a 1280-px screenshot — a few pixels off is the edge
//! of a link or a button ("kenarına tıklıyor"). Two helpers:
//!
//! * **click by text**: `{"type":"click","text":"Takip edilenler"}` — the element with that name
//!   (UI Automation) or, failing that, those words on the screen (OCR); clicked at their centre.
//! * **snapping**: an x,y click inside or right next to a small control (button, link, tab, menu
//!   item…) or a word read from the screen lands on its centre instead. Big areas (a canvas, a
//!   document, a text field) are left alone: there the exact point may matter.
//!
//! v1.3 adds two more:
//!
//! * **chaining**: a click by text that follows another step of the same batch waits (≤ 2.6 s)
//!   for its words to appear — "right-click the person, click “Bağlantıyı Kes”" is one batch, not
//!   three turns of the model. After a right-click the new menu's item wins over a button of the
//!   same name that was there before.
//! * **recheck**: before a click by id the element is looked up again; a list that moved while
//!   the model was thinking gets the click where the element is *now*.
//!
//! v1.5: points and nameless icons are rechecked too, by their picture ([`crate::track`]); words
//! are found in the whole screen when the front window does not have them; a click that is
//! already on a word stays where it is.

use crate::elements::{El, Snap};
use crate::exec::BatchCtx;
use crate::quick::{self, ocr_phrases, pick_element_scored};
use crate::track::{follow, Follow};
use crate::Engine;
use phase_types::Rect;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// How far (screen px) outside a control a click still counts as meant for it.
const NEAR_PX: i32 = 8;
/// … and outside a word read from the screen (v1.5: 8 px pulled clicks off the icon beside it).
const NEAR_WORD: i32 = 4;
/// OCR words read this recently can be snapped to.
const OCR_FRESH: Duration = Duration::from_secs(8);

const SNAP_ROLES: [&str; 14] = [
    "button", "link", "hyperlink", "menuitem", "tab", "tabitem", "listitem", "treeitem", "checkbox", "radiobutton", "splitbutton",
    "image", "text", "icon",
];

fn dist_to(b: (i32, i32, i32, i32), x: i32, y: i32) -> i32 {
    let dx = if x < b.0 { b.0 - x } else if x > b.2 { x - b.2 } else { 0 };
    let dy = if y < b.1 { b.1 - y } else if y > b.3 { y - b.3 } else { 0 };
    dx.max(dy)
}

fn center(b: (i32, i32, i32, i32)) -> (i32, i32) {
    ((b.0 + b.2) / 2, (b.1 + b.3) / 2)
}

/// What a click by text resolved to.
pub(crate) struct Aim {
    pub raw: Value,
    /// id 0: words read from the screen (OCR)
    pub el: El,
}

/// Is the element an id stands for still where the view showed it?
pub(crate) enum Recheck {
    Same,
    Moved(El),
    Gone,
    /// cannot tell (icons, nameless things, UI Automation silent): act as before
    Unknown,
}

/// The same element in a fresh list: by role and name — at its old place, else the one with the
/// same rank among its namesakes, else the nearest.
pub(crate) fn find_same<'a>(old: &El, before: &[El], now: &'a [El]) -> Option<&'a El> {
    let same = |e: &&El| e.role == old.role && e.name == old.name;
    let d = |e: &El| {
        let ((ax, ay), (bx, by)) = (e.center(), old.center());
        (ax - bx).abs().max((ay - by).abs())
    };
    let c: Vec<&El> = now.iter().filter(same).collect();
    if let Some(e) = c.iter().find(|e| d(e) <= 6) {
        return Some(e);
    }
    match c.len() {
        0 => {}
        1 => return Some(c[0]),
        n => {
            let b: Vec<&El> = before.iter().filter(same).collect();
            if b.len() == n {
                if let Some(k) = b.iter().position(|e| e.id == old.id) {
                    return Some(c[k]);
                }
            }
            return c.into_iter().min_by_key(|e| d(e));
        }
    }
    // a name that changes by itself ("Sistem Saati, 22:57", "3 yeni mesaj") at the same place
    now.iter().find(|e| {
        let (a, b) = (e.bbox, old.bbox);
        let close = (a.0 - b.0).abs() <= 8 && (a.1 - b.1).abs() <= 8 && (a.2 - b.2).abs() <= 8 && (a.3 - b.3).abs() <= 8;
        close && e.role == old.role && {
            let shared = e.name.chars().zip(old.name.chars()).take_while(|(x, y)| x == y).count();
            let letters = |s: &str| s.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            shared * 2 >= old.name.chars().count().max(1) || letters(&e.name) == letters(&old.name)
        }
    })
}

fn is_drag(kind: &str) -> bool {
    matches!(kind, "drag" | "left_click_drag" | "drag_and_drop" | "drag_drop" | "drag_select" | "select" | "select_text")
}

fn text_of(raw: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| raw.get(*k).and_then(|v| v.as_str())).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// The front window leaves most of the screen to others (the desktop, windows behind it).
pub(crate) fn small_front(front: Rect, work: Rect) -> bool {
    (front.w as i64 * front.h as i64) * 100 < (work.w as i64 * work.h as i64) * 55
}

/// The nearest point a little inside the box.
fn pull_in(b: (i32, i32, i32, i32), x: i32, y: i32) -> (i32, i32) {
    let m = |a: i32, z: i32| 3.min((z - a) / 2);
    (x.clamp(b.0 + m(b.0, b.2), b.2 - m(b.0, b.2)), y.clamp(b.1 + m(b.1, b.3), b.3 - m(b.1, b.3)))
}

/// How long a chained click waits for its words.
const CHAIN_WAIT: Duration = Duration::from_millis(2600);
/// After a right-click: only the new menu counts for this long.
const MENU_WAIT: Duration = Duration::from_millis(900);

/// v1.9: how long a chained click insists on just its words ("Videolar" was found in a tab's title,
/// “YouTube videolarını ücretsiz indir”, before the channel's page was there).
const SURE_FIRST: Duration = Duration::from_millis(1500);

/// The y below which a browser's page begins (its tabs and address bar are above); 0 = no browser.
pub(crate) fn strip_of(front: Option<&phase_types::WindowInfo>, r: Rect) -> i32 {
    let Some(w) = front else { return 0 };
    if crate::os::is_browser(&w.process) && r.h > 300 && w.rect.y <= r.y { r.y + 70 } else { 0 }
}

impl Engine {
    /// The accessibility tree right now (no picture, `last_obs` untouched).
    pub(crate) async fn fresh_snap(&self) -> Option<Snap> {
        let b = self.eye.clone();
        let here = self.here();
        match self.uia.run(move || b.snapshot(240)).await {
            Ok(Ok(s)) => Some(Snap::from_platform(&s, here, 240)),
            _ => None,
        }
    }

    /// v1.5: is what the view showed at this place still there? By its picture, in the picture of
    /// this moment. `half`: half the size of the piece that is compared.
    pub(crate) async fn look_again(&self, at: (i32, i32), half: (i32, i32), ctx: &BatchCtx) -> Follow {
        let Some(old) = ctx.obs.as_ref().and_then(|o| o.frame.clone()) else { return Follow::Blank };
        // a stream or a video under the point: its picture says nothing
        if self.known_motion().is_some_and(|m| m.at_px(at.0, at.1, old.width, old.height)) {
            return Follow::Blank;
        }
        let b = self.eye.clone();
        let t0 = Instant::now();
        let on = ctx.obs.as_ref().map(|o| o.space.monitor()).unwrap_or_else(|| self.here());
        let r = self.screen.run(move || b.capture_of(on).ok().map(|f| follow(&old, &f, at, half))).await.ok().flatten().unwrap_or(Follow::Blank);
        if !matches!(r, Follow::Same | Follow::Blank) {
            log::info!("aim: the picture at {},{} → {r:?} ({} ms)", at.0, at.1, t0.elapsed().as_millis());
        }
        r
    }

    /// An x,y the agent read off the view, before it is acted on.
    pub(crate) async fn recheck_point(&self, at: (i32, i32), ctx: &BatchCtx) -> Follow {
        let first = ctx.index <= 1;
        if first && ctx.obs.as_ref().is_none_or(|o| o.at.elapsed() < Duration::from_millis(250)) {
            return Follow::Same;
        }
        // the same place again ("next, next, next", closing tabs by the ✕ of the first one)
        if ctx.last_pt.is_some_and(|p| (p.0 - at.0).abs() <= 14 && (p.1 - at.1).abs() <= 14) {
            return Follow::Blank;
        }
        match self.look_again(at, (44, 13), ctx).await {
            // nothing was done in between: a page that redrew itself, a hover — only a sure move counts
            Follow::Gone if first => Follow::Blank,
            f => f,
        }
    }

    pub(crate) async fn recheck(&self, el: &El, ctx: &BatchCtx) -> Recheck {
        if el.role == "icon" || el.name.trim().is_empty() {
            let (w, h) = (el.bbox.2 - el.bbox.0, el.bbox.3 - el.bbox.1);
            if w < 8 || h < 8 || w > 420 || h > 160 || (ctx.index <= 1 && ctx.obs.as_ref().is_some_and(|o| o.at.elapsed() < Duration::from_millis(250))) {
                return Recheck::Unknown;
            }
            // a little of its surroundings tells two like icons apart
            return match self.look_again(el.center(), ((w / 2 + 6).max(14), (h / 2 + 6).max(12)), ctx).await {
                Follow::Same => Recheck::Same,
                Follow::Moved(dx, dy) => {
                    let b = el.bbox;
                    Recheck::Moved(El { bbox: (b.0 + dx, b.1 + dy, b.2 + dx, b.3 + dy), ..el.clone() })
                }
                Follow::Gone if ctx.index > 1 => Recheck::Gone,
                _ => Recheck::Unknown,
            };
        }
        let Some(obs) = ctx.obs.as_ref() else { return Recheck::Unknown };
        if ctx.index <= 1 && obs.at.elapsed() < Duration::from_millis(250) {
            return Recheck::Same;
        }
        let mut thin = false;
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(130)).await;
            }
            let Some(s) = self.fresh_snap().await else { return Recheck::Unknown };
            if !s.error.is_empty() || s.elements.is_empty() {
                return Recheck::Unknown;
            }
            if let Some(n) = find_same(el, &obs.snap.elements, &s.elements) {
                let ((ax, ay), (bx, by)) = (n.center(), el.center());
                return if (ax - bx).abs().max((ay - by).abs()) <= 3 { Recheck::Same } else { Recheck::Moved(n.clone()) };
            }
            // the same window with only a fraction of its elements: the tree is being rebuilt
            // (or a menu covers it) — not proof that this one is gone
            thin = s.active_window == obs.snap.active_window && s.elements.len() * 5 < obs.snap.elements.len() * 2;
        }
        if thin { Recheck::Unknown } else { Recheck::Gone }
    }

    /// A click / hover given by `text` (or `name`) instead of id / x,y → where that is.
    /// Ok(None) = nothing to do; Err = no such thing on the screen.
    pub(crate) async fn text_target(&self, raw: &Value, ctx: &BatchCtx) -> Result<Option<Aim>, String> {
        let kind = raw.get("type").or_else(|| raw.get("action")).and_then(|v| v.as_str()).unwrap_or("");
        let drag = is_drag(kind);
        if !drag && !matches!(kind, "click" | "double_click" | "right_click" | "move" | "hover") {
            return Ok(None);
        }
        let has = |k: &&str| raw.get(*k).is_some_and(|v| !v.is_null());
        if ["id", "x", "element", "element_id", "target", "coordinate", "coordinates", "point"].iter().any(|k| has(&k)) {
            return Ok(None);
        }
        if drag && ["from", "from_id", "from_x", "start_x", "start_coordinate", "path", "points"].iter().any(|k| has(&k)) {
            return Ok(None);
        }
        let keys: &[&str] = if drag { &["text", "from_text", "name"] } else { &["text", "name", "label"] };
        let Some(name) = text_of(raw, keys) else { return Ok(None) };
        let el = self.locate(&name, ctx).await?;
        let mut out = raw.clone();
        if let Some(o) = out.as_object_mut() {
            for k in keys {
                o.remove(*k);
            }
        }
        let (x, y) = self.to_view(el.center(), ctx);
        out["x"] = json!(x);
        out["y"] = json!(y);
        Ok(Some(Aim { raw: out, el }))
    }

    /// Screen px → pixels of the latest screenshot (what actions are written in).
    pub(crate) fn to_view(&self, p: (i32, i32), ctx: &BatchCtx) -> (f64, f64) {
        let sp = ctx.obs.as_ref().map(|o| o.space).unwrap_or_else(|| self.default_space());
        sp.view(p)
    }

    /// v1.4: `to_text` / `via_text` of a drag → what they mean now. Returns the action with the
    /// points filled in, and the drop target's element.
    pub(crate) async fn drag_ends(&self, raw: &Value, ctx: &BatchCtx) -> Result<Option<(Value, Option<El>)>, String> {
        let kind = raw.get("type").or_else(|| raw.get("action")).and_then(|v| v.as_str()).unwrap_or("");
        if !is_drag(kind) {
            return Ok(None);
        }
        let mut out: Option<Value> = None;
        let mut to: Option<El> = None;
        for (p, keys) in [("to_", ["to_text", "to_name", "onto"]), ("via_", ["via_text", "via_name", "over"])] {
            if ["id", "x", "coordinate", "element"].iter().any(|k| raw.get(format!("{p}{k}")).is_some_and(|v| !v.is_null())) {
                continue;
            }
            // `"to": "Çöp Kutusu"` means the same
            let short = raw.get(p.trim_end_matches('_')).and_then(|v| v.as_str()).map(str::to_string);
            let Some(name) = text_of(raw, &keys).or(short).filter(|s| !s.trim().is_empty()) else { continue };
            let over = ["via", "via_id", "via_x", "via_text", "over"].iter().any(|k| raw.get(*k).is_some_and(|v| !v.is_null()));
            let el = match self.locate(&name, ctx).await {
                Ok(el) => el,
                // it is in the window the pause at `via` brings up: found on the way
                Err(_) if p == "to_" && over => {
                    out.get_or_insert_with(|| raw.clone())["then"] = json!(name);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let (x, y) = self.to_view(el.center(), ctx);
            let o = out.get_or_insert_with(|| raw.clone());
            o[format!("{p}x")] = json!(x);
            o[format!("{p}y")] = json!(y);
            if p == "to_" {
                to = Some(el);
            }
        }
        Ok(out.map(|o| (o, to)))
    }

    /// Where `name` is right now: an element with that name, else those words on the screen.
    pub(crate) async fn locate(&self, name: &str, ctx: &BatchCtx) -> Result<El, String> {
        let cands: Vec<String> = {
            let n = quick::norm_text(name);
            let mut c = quick::candidates(&n);
            if !c.contains(&n) {
                c.insert(0, n);
            }
            c
        };
        let chained = ctx.index > 1;
        let t0 = Instant::now();
        let limit = if chained { CHAIN_WAIT } else { Duration::from_millis(350) };
        let mut wide = false;
        loop {
            // what the step before opened may be on another monitor
            self.follow_front().await;
            let work = self.quick_work();
            let w = (work.x, work.y, work.x + work.w, work.y + work.h);
            let find = |els: &[&El]| -> Option<El> {
                let v: Vec<(String, String, (i32, i32, i32, i32))> = els.iter().map(|e| (e.role.clone(), e.name.clone(), e.bbox)).collect();
                pick_element_scored(&v, &cands, w, None).filter(|(_, sc)| *sc >= 74).map(|(i, _)| els[i].clone())
            };
            // the accessibility tree first, as it is now
            let looked = self.fresh_snap().await;
            // (a page UI Automation cannot see into still tells which window is in front)
            let fg = looked
                .as_ref()
                .and_then(|s| s.windows.iter().find(|x| x.foreground))
                .or_else(|| ctx.obs.as_ref().and_then(|o| o.snap.windows.iter().find(|x| x.foreground)))
                .cloned();
            let snap = looked.filter(|s| !s.elements.is_empty());
            let els: Vec<&El> = match (&snap, ctx.obs.as_ref()) {
                (Some(s), _) => s.elements.iter().collect(),
                (None, Some(o)) => o.snap.elements.iter().filter(|e| e.role != "icon").collect(),
                _ => vec![],
            };
            if chained {
                // what the step before brought up: not in the view the agent planned with
                let old = ctx.obs.as_ref().map(|o| o.snap.elements.as_slice()).unwrap_or(&[]);
                let new: Vec<&El> = els
                    .iter()
                    .filter(|e| {
                        let (x, y) = e.center();
                        !old.iter().any(|o| {
                            let (ox, oy) = o.center();
                            o.role == e.role && o.name == e.name && (ox - x).abs() <= 6 && (oy - y).abs() <= 6
                        })
                    })
                    .copied()
                    .collect();
                if let Some(el) = find(&new) {
                    log::info!("aim: “{name}” → new {} “{}” after {} ms", el.role, el.name, t0.elapsed().as_millis());
                    return Ok(el);
                }
            }
            let only_new = chained && ctx.menu && t0.elapsed() < MENU_WAIT;
            if !only_new {
                if let Some(el) = find(&els) {
                    log::info!("aim: “{name}” → element “{}” ({})", el.name, el.role);
                    return Ok(el);
                }
            }
            // a menu is about to open in an app that shows its elements: no reading of old words
            if only_new && els.len() >= 24 {
                if self.control.should_abort() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(90)).await;
                continue;
            }
            // the words on the screen
            let front = fg.as_ref().map(|x| x.rect.intersect(&work)).filter(|r| r.w > 50 && r.h > 50).unwrap_or(work);
            let last = t0.elapsed() >= limit || self.control.should_abort();
            // v1.5: a small window in front (a dialog, a tray app): what is asked for may be
            // beside it, on the desktop — 1.4 only read the front window and gave up
            let all = small_front(front, work) || (last && !wide);
            wide |= all;
            let words = self.ocr_words(if all { work } else { front }).await;
            let phrases = ocr_phrases(&words);
            let strip = strip_of(fg.as_ref(), front);
            let sure = chained && t0.elapsed() < SURE_FIRST;
            let hit = |inside: bool, tabs: bool| {
                let mut v: Vec<_> = phrases
                    .iter()
                    .filter(|p| {
                        let (x, y) = center(p.2);
                        front.contains(x, y) == inside && (inside && y < strip) == tabs
                    })
                    .cloned()
                    .collect();
                // written exactly like that: that one, not its namesake in small letters
                let exact = |p: &(String, String, (i32, i32, i32, i32))| p.1.trim() == name.trim();
                if v.iter().any(exact) {
                    v.retain(exact);
                }
                pick_element_scored(&v, &cands, w, None)
                    // v1.9: behind another step the words may still be on their way: something that
                    // is only like them does not count at first. A tab's title only counts whole.
                    .filter(|(_, sc)| *sc >= if tabs { 87 } else if sure { 88 } else { 74 })
                    .map(|(i, sc)| (v[i].clone(), sc))
            };
            // the front window's words first; the rest only when they really are visible words
            let tabs_too = !chained || last;
            if let Some((p, sc)) = hit(true, false).or_else(|| if all { hit(false, false) } else { None }).or_else(|| if tabs_too { hit(true, true) } else { None }) {
                let (cx, cy) = center(p.2);
                log::info!("aim: “{name}” → on-screen text “{}” at {cx},{cy} (score {sc})", p.1);
                return Ok(El { id: 0, role: "text".into(), name: p.1.clone(), bbox: p.2, enabled: true, ..Default::default() });
            }
            if last {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        Err(if chained {
            format!("“{name}” did not appear after the step before it ({} ms); see the view", t0.elapsed().as_millis())
        } else {
            format!("nothing named “{name}” is on the screen (elements or text); click by id or x,y from the screenshot")
        })
    }

    /// An x,y click inside / right next to a small control or an on-screen word → its centre.
    pub(crate) fn snap_click(&self, x: i32, y: i32, ctx: &BatchCtx) -> Option<(i32, i32, String)> {
        let Rect { w: sw, h: sh, .. } = self.here();
        let small = |b: (i32, i32, i32, i32)| {
            let (w, h) = (b.2 - b.0, b.3 - b.1);
            w >= 4 && h >= 4 && w <= 520 && h <= 140 && (w as i64 * h as i64) < (sw as i64 * sh as i64) / 40
        };
        if let Some(obs) = ctx.obs.as_ref() {
            // a big container the point is inside (a document, a canvas, a text field) wins: leave it
            let best = obs
                .snap
                .elements
                .iter()
                .filter(|e| SNAP_ROLES.contains(&e.role.to_lowercase().as_str()) && small(e.bbox))
                .map(|e| (dist_to(e.bbox, x, y), e.area(), e))
                .filter(|(d, _, _)| *d <= NEAR_PX)
                .min_by_key(|(d, a, _)| (*d, *a));
            if let Some((d, _, e)) = best {
                let in_edit = obs.snap.elements.iter().any(|f| f.role.eq_ignore_ascii_case("edit") && f.contains(x, y) && f.area() < e.area());
                if !in_edit {
                    let (cx, cy) = e.center();
                    if (cx, cy) != (x, y) && (d > 0 || dist_to(e.bbox, x, y) == 0) {
                        return Some((cx, cy, format!("element “{}”", e.name.chars().take(40).collect::<String>())));
                    }
                }
            }
        }
        // words read from the screen a moment ago (web pages UI Automation cannot see)
        let ocr = self.last_ocr.lock().clone();
        if let Some((t, words)) = ocr.filter(|(t, _)| t.elapsed() < OCR_FRESH) {
            let _ = t;
            let hit = words
                .iter()
                .filter(|(txt, b, _)| txt.chars().count() >= 2 && small(*b))
                .map(|(txt, b, _)| (dist_to(*b, x, y), txt, *b))
                .filter(|(d, _, _)| *d <= NEAR_WORD)
                .min_by_key(|(d, _, b)| (*d, (b.2 - b.0) * (b.3 - b.1)));
            // v1.5: on the word already → right there; just beside it → its nearest edge. (1.4
            // went to the word's centre: from a tab's icon to its title, from one word of a
            // name to the next, up to 30 px away from what the agent meant)
            if let Some((d, txt, b)) = hit {
                if d > 0 {
                    let (cx, cy) = pull_in(b, x, y);
                    return Some((cx, cy, format!("text “{}”", txt.chars().take(40).collect::<String>())));
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(id: u32, role: &str, name: &str, x: i32, y: i32) -> El {
        El { id, role: role.into(), name: name.into(), bbox: (x, y, x + 100, y + 20), enabled: true, ..Default::default() }
    }

    /// Someone left the voice channel while the model was thinking.
    #[test]
    fn an_element_is_found_where_it_is_now() {
        let before = [el(20, "button", "mirza", 100, 340), el(21, "button", "slowerrs", 100, 370), el(23, "button", "qQqQ", 100, 390), el(24, "button", "tuna", 100, 420)];
        let now = [el(1, "button", "mirza", 100, 340), el(2, "button", "qQqQ", 100, 370), el(3, "button", "tuna", 100, 400)];
        assert_eq!(find_same(&before[2], &before, &now).unwrap().id, 2);
        assert_eq!(find_same(&before[0], &before, &now).unwrap().id, 1);
        assert!(find_same(&before[1], &before, &now).is_none()); // he is the one who left
        // namesakes keep their order when the list scrolls
        let b = [el(1, "button", "Takip et", 500, 100), el(2, "button", "Takip et", 500, 160), el(3, "button", "Takip et", 500, 220)];
        let n = [el(7, "button", "Takip et", 500, 130), el(8, "button", "Takip et", 500, 190), el(9, "button", "Takip et", 500, 250)];
        assert_eq!(find_same(&b[1], &b, &n).unwrap().id, 8);
        // a clock's name changes by itself
        let c = [el(5, "button", "Sistem Saati, 22:57", 1200, 700)];
        assert_eq!(find_same(&c[0], &c, &[el(9, "button", "Sistem Saati, 22:58", 1200, 700)]).unwrap().id, 9);
    }

    #[test]
    fn beside_a_word_goes_to_its_nearest_edge() {
        assert_eq!(pull_in((100, 40, 160, 56), 97, 48), (103, 48));
        assert_eq!(pull_in((100, 40, 160, 56), 130, 59), (130, 53));
        assert_eq!(pull_in((100, 40, 104, 43), 98, 40), (102, 41));
        let work = Rect::new(0, 0, 1920, 1040);
        assert!(small_front(Rect::new(1500, 600, 400, 420), work));
        assert!(!small_front(Rect::new(0, 0, 1400, 1000), work));
    }

    #[test]
    fn distance_to_a_box() {
        assert_eq!(dist_to((10, 10, 20, 20), 15, 15), 0);
        assert_eq!(dist_to((10, 10, 20, 20), 25, 15), 5);
        assert_eq!(dist_to((10, 10, 20, 20), 5, 30), 10);
    }
}
