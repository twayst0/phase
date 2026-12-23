//! Platform-independent geometry: SendInput coordinate normalization, UIA element selection and
//! reading order, bubble flipping, the agent cursor's glide path.

use phase_types::{Element, Rect};
use std::collections::HashMap;

/// Map a physical pixel to SendInput absolute coordinates (0..=65535) over the virtual desktop.
/// `virt` = (left, top, width, height) of the virtual screen (SM_XVIRTUALSCREEN …).
pub fn normalize_abs(x: i32, y: i32, virt: (i32, i32, i32, i32)) -> (i32, i32) {
    let (vx, vy, vw, vh) = virt;
    let vw = vw.max(2) as f64;
    let vh = vh.max(2) as f64;
    // +0.5 px so that the denormalized position lands inside the target pixel
    let nx = ((x - vx) as f64 * 65535.0 / (vw - 1.0)).round();
    let ny = ((y - vy) as f64 * 65535.0 / (vh - 1.0)).round();
    (nx.clamp(0.0, 65535.0) as i32, ny.clamp(0.0, 65535.0) as i32)
}

/// Inverse of [`normalize_abs`] as Windows does it (used by tests).
pub fn denormalize_abs(nx: i32, ny: i32, virt: (i32, i32, i32, i32)) -> (i32, i32) {
    let (vx, vy, vw, vh) = virt;
    let x = vx as f64 + nx as f64 * (vw.max(2) as f64 - 1.0) / 65535.0;
    let y = vy as f64 + ny as f64 * (vh.max(2) as f64 - 1.0) / 65535.0;
    (x.round() as i32, y.round() as i32)
}

pub const INTERACTIVE_ROLES: &[&str] = &[
    "button", "edit", "hyperlink", "checkbox", "radiobutton", "combobox", "listitem", "menuitem", "tabitem",
    "treeitem", "splitbutton", "slider", "dataitem", "spinner", "headeritem", "menu", "document",
];

pub fn is_interactive(role: &str) -> bool {
    INTERACTIVE_ROLES.contains(&role)
}

pub fn role_priority(role: &str) -> u8 {
    match role {
        "edit" => 0,
        "button" | "hyperlink" | "checkbox" | "radiobutton" | "combobox" | "menuitem" | "splitbutton" => 1,
        "tabitem" | "listitem" | "treeitem" | "slider" | "spinner" => 2,
        "dataitem" | "headeritem" | "menu" => 3,
        "document" => 4,
        "text" => 5,
        "image" => 6,
        "group" => 7,
        "pane" => 8,
        "window" => 9,
        _ => 6,
    }
}

/// Roles never reported (containers / chrome that only add noise).
pub const SKIP_ROLES: &[&str] = &[
    "scrollbar", "thumb", "separator", "titlebar", "tooltip", "progressbar", "statusbar", "menubar", "toolbar",
    "tab", "list", "tree", "header", "table", "datagrid", "custom", "semanticzoom", "appbar",
];

/// Lower-case UIA control type name from its id (UIA_ButtonControlTypeId = 50000 …).
pub fn role_for_control_type(id: i32) -> &'static str {
    match id {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "listitem",
        50008 => "list",
        50009 => "menu",
        50010 => "menubar",
        50011 => "menuitem",
        50012 => "progressbar",
        50013 => "radiobutton",
        50014 => "scrollbar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "statusbar",
        50018 => "tab",
        50019 => "tabitem",
        50020 => "text",
        50021 => "toolbar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "treeitem",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "datagrid",
        50029 => "dataitem",
        50030 => "document",
        50031 => "splitbutton",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "headeritem",
        50036 => "table",
        50037 => "titlebar",
        50038 => "separator",
        50039 => "semanticzoom",
        50040 => "appbar",
        _ => "custom",
    }
}

fn clean_key(s: &str, limit: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(limit).collect()
}

/// Select meaningful, visible elements; dedupe; keep at most `max` by priority; sort in reading
/// order. Rects are clipped to `clip` (screen ∩ owning window). Ids are NOT assigned here.
pub fn select_elements(raw: Vec<Element>, clip: Rect, max: usize) -> Vec<Element> {
    let mut seen: HashMap<(i32, i32, i32, i32, String), Element> = HashMap::new();
    let mut order: Vec<(i32, i32, i32, i32, String)> = Vec::new();
    for mut e in raw {
        if SKIP_ROLES.contains(&e.role.as_str()) {
            continue;
        }
        let r = e.rect.intersect(&clip);
        if r.w < 3 || r.h < 3 {
            continue;
        }
        if e.name.trim().is_empty()
            && e.value.trim().is_empty()
            && !matches!(e.role.as_str(), "edit" | "document" | "combobox" | "checkbox" | "radiobutton" | "slider")
        {
            continue;
        }
        if matches!(e.role.as_str(), "pane" | "window" | "group") && !e.focused {
            continue;
        }
        e.rect = r;
        let key = (r.x / 4, r.y / 4, (r.x + r.w) / 4, (r.y + r.h) / 4, clean_key(&e.name, 40));
        match seen.get(&key) {
            None => {
                order.push(key.clone());
                seen.insert(key, e);
            }
            Some(prev) => {
                if role_priority(&e.role) < role_priority(&prev.role) || (e.focused && !prev.focused) {
                    seen.insert(key, e);
                }
            }
        }
    }
    let mut items: Vec<Element> = order.into_iter().filter_map(|k| seen.remove(&k)).collect();
    // priority: focused > interactive > role priority > larger area
    items.sort_by(|a, b| {
        let ka = (!a.focused, !is_interactive(&a.role), role_priority(&a.role), -(a.rect.w as i64 * a.rect.h as i64));
        let kb = (!b.focused, !is_interactive(&b.role), role_priority(&b.role), -(b.rect.w as i64 * b.rect.h as i64));
        ka.cmp(&kb)
    });
    items.truncate(max);
    reading_order(&mut items);
    items
}

/// Top-to-bottom in 12 px bands, then left-to-right.
pub fn reading_order(items: &mut [Element]) {
    items.sort_by_key(|e| (e.rect.y.div_euclid(12), e.rect.x, e.rect.y));
}

/// Assign ids 1..N in order.
pub fn assign_ids(items: &mut [Element], first: u32) {
    for (i, e) in items.iter_mut().enumerate() {
        e.id = first + i as u32;
    }
}

/// Should the label bubble open to the left / upwards so it stays on screen?
/// (x, y) = cursor tip; (bw, bh) = bubble size; `area` = visible area (work area of the monitor).
pub fn bubble_flip(x: i32, y: i32, bw: i32, bh: i32, area: Rect) -> (bool, bool) {
    let right = area.x + area.w;
    let bottom = area.y + area.h;
    let flip_x = x + 10 + bw > right - 4 && x - 8 - bw >= area.x;
    let flip_y = y + 16 + bh > bottom - 4 && y - 12 - bh >= area.y;
    (flip_x, flip_y)
}

/// Ease-out cubic.
pub fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Point on the glide from (x0,y0) to (x1,y1) at time t∈[0,1]: a quadratic Bézier bowed sideways
/// by `arc` × distance, eased out (fast start, soft landing).
pub fn glide_point(x0: f64, y0: f64, x1: f64, y1: f64, t: f64, arc: f64) -> (f64, f64) {
    let e = ease_out(t);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (dx, dy) = (x1 - x0, y1 - y0);
    let dist = (dx * dx + dy * dy).sqrt().max(1.0);
    let (nx, ny) = (-dy / dist, dx / dist);
    let (cx, cy) = (mx + nx * dist * arc, my + ny * dist * arc);
    let u = 1.0 - e;
    (u * u * x0 + 2.0 * u * e * cx + e * e * x1, u * u * y0 + 2.0 * u * e * cy + e * e * y1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(role: &str, name: &str, x: i32, y: i32, w: i32, h: i32) -> Element {
        Element { role: role.into(), name: name.into(), rect: Rect::new(x, y, w, h), enabled: true, ..Default::default() }
    }

    #[test]
    fn abs_roundtrip_single_and_multi_monitor() {
        for virt in [(0, 0, 1920, 1080), (-1280, 0, 3200, 1080), (0, -300, 2560, 1740), (0, 0, 3840, 2160)] {
            for (x, y) in [(0, 0), (1919, 1079), (960, 540), (17, 1003), (1, 1)] {
                let (nx, ny) = normalize_abs(x, y, virt);
                assert!((0..=65535).contains(&nx) && (0..=65535).contains(&ny));
                let (bx, by) = denormalize_abs(nx, ny, virt);
                assert_eq!((bx, by), (x, y), "virt {virt:?} point {x},{y}");
            }
        }
        // the virtual-desktop origin maps to 0 and the far edge to 65535
        assert_eq!(normalize_abs(-1280, 0, (-1280, 0, 3200, 1080)), (0, 0));
        assert_eq!(normalize_abs(1919, 1079, (-1280, 0, 3200, 1080)).1, 65535);
    }

    #[test]
    fn select_dedupes_filters_and_orders() {
        let raw = vec![
            el("button", "Save", 500, 300, 80, 30),
            el("text", "Save", 501, 301, 80, 30), // duplicate of the button (lower priority role)
            el("edit", "", 10, 100, 400, 30),    // nameless edit kept
            el("image", "", 10, 10, 20, 20),     // nameless image dropped
            el("pane", "Pane", 0, 0, 900, 900),   // pane dropped unless focused
            el("scrollbar", "Vertical", 890, 0, 10, 900),
            el("menuitem", "File", 10, 5, 40, 20),
            el("menuitem", "Edit", 60, 6, 40, 20), // same 12 px band as File → after it
            el("button", "Offscreen", 2000, 10, 50, 20), // clipped away
            el("button", "Tiny", 50, 50, 2, 2),
        ];
        let out = select_elements(raw, Rect::new(0, 0, 1000, 800), 100);
        let names: Vec<(&str, &str)> = out.iter().map(|e| (e.role.as_str(), e.name.as_str())).collect();
        assert_eq!(names, vec![("menuitem", "File"), ("menuitem", "Edit"), ("edit", ""), ("button", "Save")]);
    }

    #[test]
    fn select_keeps_most_important_when_capped() {
        let mut raw = vec![el("text", "label", 0, 0, 50, 20)];
        for i in 0..10 {
            raw.push(el("button", &format!("b{i}"), 10 + i * 60, 400, 50, 20));
        }
        let mut f = el("edit", "Search", 10, 700, 200, 24);
        f.focused = true;
        raw.push(f);
        let out = select_elements(raw, Rect::new(0, 0, 1000, 800), 5);
        assert_eq!(out.len(), 5);
        assert!(out.iter().any(|e| e.focused), "focused element must survive the cap");
        assert!(!out.iter().any(|e| e.role == "text"), "text loses against buttons");
        // reading order: buttons (y=400) before the focused edit (y=700)
        assert_eq!(out.last().unwrap().name, "Search");
    }

    #[test]
    fn ids() {
        let mut v = vec![el("button", "a", 0, 0, 10, 10), el("button", "b", 20, 0, 10, 10)];
        assign_ids(&mut v, 5);
        assert_eq!((v[0].id, v[1].id), (5, 6));
    }

    #[test]
    fn flip_logic() {
        let area = Rect::new(0, 0, 1920, 1040);
        assert_eq!(bubble_flip(100, 100, 200, 40, area), (false, false));
        assert_eq!(bubble_flip(1800, 100, 200, 40, area), (true, false));
        assert_eq!(bubble_flip(100, 1020, 200, 40, area), (false, true));
        assert_eq!(bubble_flip(1900, 1030, 200, 40, area), (true, true));
        // no room on either side → stay right/below
        assert_eq!(bubble_flip(100, 100, 5000, 40, Rect::new(0, 0, 400, 300)), (false, false));
    }

    #[test]
    fn glide_endpoints_and_bow() {
        let (x, y) = glide_point(0.0, 0.0, 100.0, 0.0, 0.0, 0.1);
        assert!((x, y) == (0.0, 0.0));
        let (x, y) = glide_point(0.0, 0.0, 100.0, 0.0, 1.0, 0.1);
        assert!((x - 100.0).abs() < 1e-9 && y.abs() < 1e-9);
        let (_, ym) = glide_point(0.0, 0.0, 100.0, 0.0, 0.5, 0.1);
        assert!(ym > 1.0, "path must bow sideways");
        // ease-out: more than half way at t=0.5
        let (xm, _) = glide_point(0.0, 0.0, 100.0, 0.0, 0.5, 0.0);
        assert!(xm > 70.0);
    }

    #[test]
    fn roles() {
        assert_eq!(role_for_control_type(50000), "button");
        assert_eq!(role_for_control_type(50013), "radiobutton");
        assert_eq!(role_for_control_type(50019), "tabitem");
        assert_eq!(role_for_control_type(1), "custom");
    }
}
