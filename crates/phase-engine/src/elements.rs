//! UI elements, coordinate space, the model-visible text view (port of phase/core/elements.py).
//!
//! The model never sees raw screen pixels: it sees the scaled screenshot ("model space").
//! `CoordSpace` converts between the two.

use crate::util::{clean, py_repr, py_round};
use phase_types::{Element, Rect, Snapshot, WindowInfo};

pub const INTERACTIVE_ROLES: [&str; 19] = [
    "button", "edit", "link", "checkbox", "radio", "combobox", "listitem", "menuitem", "tab", "treeitem",
    "splitbutton", "slider", "dataitem", "spinner", "headeritem", "hyperlink", "menu", "document",
    // v1.2: found in the screenshot of a window UI Automation cannot see into
    "icon",
];

/// Roles the UIA reader of v0.3 never reported (noise for the model).
pub const SKIP_ROLES: [&str; 18] = [
    "scrollbar", "thumb", "separator", "titlebar", "tooltip", "progressbar", "statusbar", "menubar", "toolbar",
    "tablist", "list", "tree", "header", "table", "datagrid", "custom", "semanticzoom", "appbar",
];

pub fn role_priority(role: &str) -> i32 {
    match role {
        "edit" => 0,
        "button" | "link" | "checkbox" | "radio" | "combobox" | "menuitem" | "splitbutton" => 1,
        "tab" | "listitem" | "treeitem" | "slider" | "spinner" => 2,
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

/// Map platform control-type names to the short role names the v0.3 engine used.
pub fn normalize_role(role: &str) -> String {
    let r = role.trim().to_lowercase();
    let r = r.strip_suffix("control").unwrap_or(&r).to_string();
    match r.as_str() {
        "hyperlink" => "link".into(),
        "radiobutton" => "radio".into(),
        "tabitem" => "tab".into(),
        "" => "custom".into(),
        _ => r,
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct El {
    pub id: u32,
    pub role: String,
    pub name: String,
    /// screen pixels: x1, y1, x2, y2
    pub bbox: (i32, i32, i32, i32),
    pub value: String,
    pub enabled: bool,
    pub focused: bool,
    pub password: bool,
    pub automation_id: String,
}

impl El {
    pub fn center(&self) -> (i32, i32) {
        let (x1, y1, x2, y2) = self.bbox;
        ((x1 + x2).div_euclid(2), (y1 + y2).div_euclid(2))
    }
    pub fn area(&self) -> i64 {
        let (x1, y1, x2, y2) = self.bbox;
        ((x2 - x1).max(0) as i64) * ((y2 - y1).max(0) as i64)
    }
    pub fn interactive(&self) -> bool {
        INTERACTIVE_ROLES.contains(&self.role.as_str())
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.bbox.0 <= x && x <= self.bbox.2 && self.bbox.1 <= y && y <= self.bbox.3
    }
    pub fn from_platform(e: &Element) -> El {
        El {
            id: e.id,
            role: normalize_role(&e.role),
            name: e.name.clone(),
            bbox: (e.rect.x, e.rect.y, e.rect.x + e.rect.w, e.rect.y + e.rect.h),
            value: if e.is_password { String::new() } else { e.value.clone() },
            enabled: e.enabled,
            focused: e.focused,
            password: e.is_password,
            automation_id: e.automation_id.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snap {
    pub elements: Vec<El>,
    pub focused: Option<El>,
    pub active_window: String,
    pub active_process: String,
    pub windows: Vec<WindowInfo>,
    pub ms: f64,
    pub error: String,
}

impl Snap {
    pub fn by_id(&self, id: i64) -> Option<&El> {
        self.elements.iter().find(|e| e.id as i64 == id)
    }

    /// Platform snapshot → engine snapshot: role normalization, skip noise roles, then the same
    /// selection/ordering/numbering the v0.3 engine used.
    /// `screen`: what the view shows of the desktop (one monitor).
    pub fn from_platform(s: &Snapshot, screen: Rect, max_elements: usize) -> Snap {
        let raw: Vec<El> = s.elements.iter().map(El::from_platform).collect();
        let focused_raw = s
            .focused
            .and_then(|fid| raw.iter().find(|e| e.id == fid).cloned())
            .or_else(|| raw.iter().find(|e| e.focused).cloned());
        let filtered: Vec<El> = raw.into_iter().filter(|e| !SKIP_ROLES.contains(&e.role.as_str())).collect();
        let mut els = select_elements(filtered, screen, max_elements);
        if let Some(f) = &focused_raw {
            // mark the focused one in the selected list (by geometry + role) so FOCUSED shows up
            if let Some(m) = els.iter_mut().find(|e| e.focused || (e.bbox == f.bbox && e.role == f.role)) {
                m.focused = true;
            }
        }
        let focused = els.iter().find(|e| e.focused).cloned().or(focused_raw.filter(|f| !SKIP_ROLES.contains(&f.role.as_str())));
        Snap {
            elements: els,
            focused,
            active_window: s.active_window.clone(),
            active_process: s.active_process.clone(),
            windows: s.windows.clone(),
            ms: s.uia_ms as f64,
            error: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoordSpace {
    /// where the monitor of the picture begins on the desktop
    pub ox: i32,
    pub oy: i32,
    pub sw: i32,
    pub sh: i32,
    pub iw: i32,
    pub ih: i32,
}

impl CoordSpace {
    pub fn new(sw: u32, sh: u32, iw: u32, ih: u32) -> Self {
        CoordSpace { ox: 0, oy: 0, sw: sw.max(1) as i32, sh: sh.max(1) as i32, iw: iw.max(1) as i32, ih: ih.max(1) as i32 }
    }
    /// Screenshot space for a screen, capped at `max_width` (same rounding as Python).
    pub fn for_screen(sw: u32, sh: u32, max_width: u32) -> Self {
        let iw = sw.min(max_width).max(1);
        let ih = py_round(sh as f64 * iw as f64 / sw.max(1) as f64).max(1) as u32;
        CoordSpace::new(sw, sh, iw, ih)
    }
    /// … for one of several monitors.
    pub fn for_monitor(r: Rect, max_width: u32) -> Self {
        CoordSpace { ox: r.x, oy: r.y, ..CoordSpace::for_screen(r.w.max(1) as u32, r.h.max(1) as u32, max_width) }
    }
    /// The monitor the picture shows.
    pub fn monitor(&self) -> Rect {
        Rect::new(self.ox, self.oy, self.sw, self.sh)
    }
    pub fn to_model(&self, x: f64, y: f64) -> (i64, i64) {
        (py_round((x - self.ox as f64) * self.iw as f64 / self.sw as f64), py_round((y - self.oy as f64) * self.ih as f64 / self.sh as f64))
    }
    /// A pixel of the desktop as the agent writes it.
    pub fn view(&self, p: (i32, i32)) -> (f64, f64) {
        (((p.0 - self.ox) as f64 * self.iw as f64 / self.sw as f64).round(), ((p.1 - self.oy) as f64 * self.ih as f64 / self.sh as f64).round())
    }
    pub fn to_screen(&self, x: f64, y: f64) -> (i32, i32) {
        let sx = x * self.sw as f64 / self.iw as f64;
        let sy = y * self.sh as f64 / self.ih as f64;
        (
            self.ox + (py_round(sx).max(0) as i32).min(self.sw - 1),
            self.oy + (py_round(sy).max(0) as i32).min(self.sh - 1),
        )
    }
    pub fn describe(&self) -> String {
        format!("coordinates are pixels of the {}x{} screenshot (x right, y down)", self.iw, self.ih)
    }
}

/// Visible, meaningful elements; de-duplicated, in reading order, numbered from 1.
pub fn select_elements(elements: Vec<El>, screen: Rect, max_elements: usize) -> Vec<El> {
    // insertion-ordered "dict" keyed like the Python version
    let mut keys: Vec<(i32, i32, i32, i32, String)> = Vec::new();
    let mut vals: Vec<El> = Vec::new();
    for mut e in elements {
        let (x1, y1, x2, y2) = e.bbox;
        let (x1, y1) = (x1.max(screen.x), y1.max(screen.y));
        let (x2, y2) = (x2.min(screen.x + screen.w), y2.min(screen.y + screen.h));
        if x2 - x1 < 3 || y2 - y1 < 3 {
            continue;
        }
        if e.name.is_empty()
            && e.value.is_empty()
            && !["edit", "document", "combobox", "checkbox", "radio", "slider"].contains(&e.role.as_str())
        {
            continue;
        }
        if ["pane", "window", "group"].contains(&e.role.as_str()) && !e.focused {
            continue;
        }
        e.bbox = (x1, y1, x2, y2);
        let key = (x1.div_euclid(4), y1.div_euclid(4), x2.div_euclid(4), y2.div_euclid(4), clean(&e.name, 40));
        if let Some(i) = keys.iter().position(|k| *k == key) {
            if role_priority(&e.role) < role_priority(&vals[i].role) {
                vals[i] = e;
            }
        } else {
            keys.push(key);
            vals.push(e);
        }
    }
    // priority: focus > interactive > role priority > large area (stable sort like Python)
    vals.sort_by_key(|e| (!e.focused, !e.interactive(), role_priority(&e.role), -e.area()));
    vals.truncate(max_elements);
    // reading order (row bands of ~12 px)
    vals.sort_by_key(|e| (e.bbox.1.div_euclid(12), e.bbox.0));
    for (i, e) in vals.iter_mut().enumerate() {
        e.id = (i + 1) as u32;
    }
    vals
}

pub fn format_element(e: &El, space: &CoordSpace) -> String {
    let (cx, cy) = e.center();
    let (cx, cy) = space.to_model(cx as f64, cy as f64);
    let (x1, y1) = space.to_model(e.bbox.0 as f64, e.bbox.1 as f64);
    let (x2, y2) = space.to_model(e.bbox.2 as f64, e.bbox.3 as f64);
    let mut bits = vec![format!("[{}] {}", e.id, e.role)];
    if !e.name.is_empty() {
        bits.push(format!("\"{}\"", clean(&e.name, 60)));
    }
    if !e.value.is_empty() && e.value != e.name && !e.password {
        bits.push(format!("value={}", py_repr(&clean(&e.value, 40))));
    }
    if e.password {
        bits.push("PASSWORD".into());
    }
    if e.focused {
        bits.push("FOCUSED".into());
    }
    if !e.enabled {
        bits.push("disabled".into());
    }
    bits.push(format!("@({cx},{cy}) {}x{}", (x2 - x1).max(1), (y2 - y1).max(1)));
    bits.join(" ")
}

pub fn format_snapshot(snap: &Snap, space: &CoordSpace, include_windows: bool) -> String {
    let mut lines: Vec<String> = Vec::new();
    let aw = clean(&snap.active_window, 90);
    let mut head = format!("Active window: {}", if aw.is_empty() { "?".to_string() } else { aw });
    if !snap.active_process.is_empty() {
        head += &format!(" ({})", snap.active_process);
    }
    lines.push(head);
    if let Some(f) = &snap.focused {
        lines.push(format!("Keyboard focus: {} \"{}\"", f.role, clean(&f.name, 50)) + if f.password { " PASSWORD FIELD" } else { "" });
    }
    if include_windows && !snap.windows.is_empty() {
        let ws: Vec<String> = snap
            .windows
            .iter()
            .take(12)
            .map(|w| clean(&w.title, 50) + if w.minimized { " (minimized)" } else { "" })
            .collect();
        lines.push(format!("Open windows: {}", ws.join(" | ")));
    }
    if !snap.elements.is_empty() {
        lines.push(format!("Elements ({}):", space.describe()));
        lines.extend(snap.elements.iter().filter(|e| e.role != "icon").map(|e| format_element(e, space)));
        // v1.3: nameless icons on one line (49 lines of `icon @(…)` told the model little)
        let icons: Vec<String> = snap
            .elements
            .iter()
            .filter(|e| e.role == "icon")
            .map(|e| {
                let (cx, cy) = e.center();
                let (x, y) = space.to_model(cx as f64, cy as f64);
                format!("[{}]@({x},{y})", e.id)
            })
            .collect();
        if !icons.is_empty() {
            lines.push(format!("Icons without a name (found in the picture, ids drawn on the screenshot): {}", icons.join(" ")));
        }
    } else if !snap.error.is_empty() {
        lines.push(format!("(UI tree unavailable: {}; use the screenshot)", snap.error));
    }
    lines.join("\n")
}

/// Simple fuzzy search: elements containing all words first.
pub fn find_elements<'a>(elements: &'a [El], query: &str, limit: usize) -> Vec<&'a El> {
    let q: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
    if q.is_empty() {
        return vec![];
    }
    let mut scored: Vec<(i64, bool, usize, &El)> = Vec::new();
    for e in elements {
        let hay = format!("{} {} {} {}", e.name, e.value, e.role, e.automation_id).to_lowercase();
        let hits = q.iter().filter(|w| hay.contains(w.as_str())).count();
        if hits > 0 {
            scored.push((-(hits as i64), !e.interactive(), e.name.chars().count(), e));
        }
    }
    scored.sort_by_key(|t| (t.0, t.1, t.2));
    scored.into_iter().take(limit).map(|t| t.3).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn el(role: &str, name: &str, bbox: (i32, i32, i32, i32)) -> El {
        El {
            id: 0,
            role: role.into(),
            name: name.into(),
            bbox,
            value: String::new(),
            enabled: true,
            focused: false,
            password: false,
            automation_id: String::new(),
        }
    }

    #[test]
    fn roles() {
        assert_eq!(normalize_role("Hyperlink"), "link");
        assert_eq!(normalize_role("ButtonControl"), "button");
        assert_eq!(normalize_role("tabitem"), "tab");
    }

    #[test]
    fn selection_dedup_and_order() {
        let els = vec![
            el("text", "Save", (100, 100, 160, 130)),
            el("button", "Save", (100, 100, 160, 130)),
            el("pane", "Big", (0, 0, 1000, 1000)),
            el("button", "", (5, 5, 6, 6)),
            el("edit", "", (10, 50, 300, 80)),
        ];
        let out = select_elements(els, Rect::new(0, 0, 1920, 1080), 120);
        let names: Vec<(&str, &str, u32)> = out.iter().map(|e| (e.role.as_str(), e.name.as_str(), e.id)).collect();
        assert_eq!(names, vec![("edit", "", 1), ("button", "Save", 2)]);
    }

    #[test]
    fn space_math() {
        let s = CoordSpace::for_screen(1920, 1080, 1280);
        assert_eq!((s.iw, s.ih), (1280, 720));
        assert_eq!(s.to_model(960.0, 540.0), (640, 360));
        assert_eq!(s.to_screen(640.0, 360.0), (960, 540));
        assert_eq!(s.to_screen(5000.0, -3.0), (1919, 0));
    }
}
