//! Key names → Windows virtual-key codes (platform independent, unit tested on the host).

/// Virtual-key codes we use directly.
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const RETURN: u16 = 0x0D;
    pub const SHIFT: u16 = 0x10;
    pub const CONTROL: u16 = 0x11;
    pub const MENU: u16 = 0x12;
    pub const ESCAPE: u16 = 0x1B;
    pub const LWIN: u16 = 0x5B;
    pub const RWIN: u16 = 0x5C;
    pub const LSHIFT: u16 = 0xA0;
    pub const RSHIFT: u16 = 0xA1;
    pub const LCONTROL: u16 = 0xA2;
    pub const RCONTROL: u16 = 0xA3;
    pub const LMENU: u16 = 0xA4;
    pub const RMENU: u16 = 0xA5;
}

/// Named keys (lower-case). Single letters/digits are handled by [`named_vk`] as well.
const NAMED: &[(&str, u16)] = &[
    ("backspace", 0x08), ("back", 0x08), ("bksp", 0x08),
    ("tab", 0x09),
    ("enter", 0x0D), ("return", 0x0D),
    ("shift", 0x10), ("ctrl", 0x11), ("control", 0x11), ("alt", 0x12), ("menu", 0x12),
    ("pause", 0x13), ("break", 0x13),
    ("capslock", 0x14), ("caps", 0x14),
    ("escape", 0x1B), ("esc", 0x1B),
    ("space", 0x20), ("spacebar", 0x20),
    ("pageup", 0x21), ("pgup", 0x21), ("prior", 0x21),
    ("pagedown", 0x22), ("pgdn", 0x22), ("pgdown", 0x22), ("next", 0x22),
    ("end", 0x23), ("home", 0x24),
    ("left", 0x25), ("arrowleft", 0x25), ("up", 0x26), ("arrowup", 0x26),
    ("right", 0x27), ("arrowright", 0x27), ("down", 0x28), ("arrowdown", 0x28),
    ("printscreen", 0x2C), ("prtsc", 0x2C), ("prtscr", 0x2C), ("snapshot", 0x2C),
    ("insert", 0x2D), ("ins", 0x2D),
    ("delete", 0x2E), ("del", 0x2E),
    ("win", 0x5B), ("windows", 0x5B), ("lwin", 0x5B), ("rwin", 0x5C), ("super", 0x5B), ("meta", 0x5B),
    ("cmd", 0x5B), ("command", 0x5B),
    ("apps", 0x5D), ("contextmenu", 0x5D), ("application", 0x5D),
    ("sleep", 0x5F),
    ("multiply", 0x6A), ("add", 0x6B), ("separator", 0x6C), ("subtract", 0x6D), ("decimal", 0x6E), ("divide", 0x6F),
    ("numlock", 0x90), ("scrolllock", 0x91),
    ("lshift", 0xA0), ("rshift", 0xA1), ("lctrl", 0xA2), ("rctrl", 0xA3), ("lcontrol", 0xA2), ("rcontrol", 0xA3),
    ("lalt", 0xA4), ("ralt", 0xA5), ("altgr", 0xA5), ("option", 0x12),
    ("browserback", 0xA6), ("browserforward", 0xA7), ("browserrefresh", 0xA8), ("browserstop", 0xA9),
    ("browsersearch", 0xAA), ("browserfavorites", 0xAB), ("browserhome", 0xAC),
    ("volumemute", 0xAD), ("mute", 0xAD), ("volumedown", 0xAE), ("volumeup", 0xAF),
    ("medianext", 0xB0), ("nexttrack", 0xB0), ("mediaprev", 0xB1), ("mediaprevious", 0xB1), ("prevtrack", 0xB1),
    ("mediastop", 0xB2), ("mediaplaypause", 0xB3), ("playpause", 0xB3),
    ("launchmail", 0xB4), ("launchmediaselect", 0xB5), ("launchapp1", 0xB6), ("launchapp2", 0xB7),
    // common punctuation by name (US layout OEM keys)
    ("semicolon", 0xBA), ("plus", 0xBB), ("equals", 0xBB), ("comma", 0xBC), ("minus", 0xBD), ("period", 0xBE),
    ("dot", 0xBE), ("slash", 0xBF), ("backquote", 0xC0), ("grave", 0xC0), ("bracketleft", 0xDB),
    ("backslash", 0xDC), ("bracketright", 0xDD), ("quote", 0xDE),
];

/// Keys that need KEYEVENTF_EXTENDEDKEY.
pub fn is_extended(vk: u16) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2C | 0x2D | 0x2E | 0x5B | 0x5C | 0x5D | 0x6F | 0x90 | 0xA3 | 0xA5 | 0xA6..=0xB7
    )
}

/// Modifier name → canonical modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Win,
}

impl Modifier {
    pub fn vk(self) -> u16 {
        match self {
            Modifier::Ctrl => vk::CONTROL,
            Modifier::Alt => vk::MENU,
            Modifier::Shift => vk::SHIFT,
            Modifier::Win => vk::LWIN,
        }
    }
}

pub fn modifier(name: &str) -> Option<Modifier> {
    match name {
        "ctrl" | "control" | "lctrl" | "rctrl" | "lcontrol" | "rcontrol" | "ctl" | "strg" => Some(Modifier::Ctrl),
        "alt" | "lalt" | "ralt" | "option" | "menu" => Some(Modifier::Alt),
        "shift" | "lshift" | "rshift" => Some(Modifier::Shift),
        "win" | "windows" | "lwin" | "rwin" | "super" | "meta" | "cmd" | "command" => Some(Modifier::Win),
        _ => None,
    }
}

/// VK for a named key, a letter, a digit, f1–f24, num0–num9. Case-insensitive.
pub fn named_vk(name: &str) -> Option<u16> {
    let k = name.trim().to_ascii_lowercase();
    if k.is_empty() {
        return None;
    }
    if let Some((_, v)) = NAMED.iter().find(|(n, _)| *n == k) {
        return Some(*v);
    }
    let b = k.as_bytes();
    if b.len() == 1 {
        let c = b[0];
        if c.is_ascii_lowercase() {
            return Some(c.to_ascii_uppercase() as u16);
        }
        if c.is_ascii_digit() {
            return Some(c as u16);
        }
        return None;
    }
    if let Some(n) = k.strip_prefix('f').and_then(|r| r.parse::<u16>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    for p in ["num", "numpad", "kp"] {
        if let Some(d) = k.strip_prefix(p).and_then(|r| r.parse::<u16>().ok()) {
            if d <= 9 {
                return Some(0x60 + d);
            }
        }
    }
    None
}

/// One key of a combination after parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyToken {
    /// A virtual key.
    Vk(u16),
    /// A single character that is not a named key ("?", "ş", "@") — resolved against the active
    /// keyboard layout at send time (VkKeyScanW), or typed as Unicode when it has no key.
    Char(char),
}

/// A parsed combination: modifiers held + one final key (the final key may itself be a modifier,
/// e.g. "win" alone or "ctrl+shift").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub mods: Vec<Modifier>,
    pub key: KeyToken,
}

/// Parse "ctrl+shift+esc", "Alt+F4", "win", "enter", "ctrl++", "ctrl+plus", "?" .
pub fn parse_combo(keys: &str) -> Result<Combo, String> {
    let s = keys.trim();
    if s.is_empty() {
        return Err("empty key combination".into());
    }
    // split on '+', keeping a literal '+' when it is the final key ("+", "ctrl++")
    let (head, literal_plus) = if s == "+" {
        ("", true)
    } else if let Some(h) = s.strip_suffix("++") {
        (h, true)
    } else {
        (s, false)
    };
    let mut parts: Vec<String> =
        head.split('+').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    if literal_plus {
        parts.push("+".into());
    }
    if parts.is_empty() {
        return Err(format!("invalid key combination: {keys:?}"));
    }
    let (last, mods) = parts.split_last().expect("non-empty");
    let mut out_mods = Vec::new();
    for m in mods {
        match modifier(&m.to_ascii_lowercase()) {
            Some(md) => {
                if !out_mods.contains(&md) {
                    out_mods.push(md)
                }
            }
            None => return Err(format!("{m:?} is not a modifier in {keys:?} (use ctrl, alt, shift, win)")),
        }
    }
    let lower = last.to_ascii_lowercase();
    let key = if let Some(v) = named_vk(&lower) {
        KeyToken::Vk(v)
    } else if let Some(m) = modifier(&lower) {
        KeyToken::Vk(m.vk())
    } else {
        let mut it = last.chars();
        match (it.next(), it.next()) {
            (Some(c), None) => KeyToken::Char(c),
            _ => return Err(format!("unknown key {last:?} in {keys:?}")),
        }
    };
    Ok(Combo { mods: out_mods, key })
}

/// UTF-16 code units for KEYEVENTF_UNICODE typing ('\n' and '\t' are mapped to Enter/Tab by the caller).
pub fn utf16_units(c: char) -> Vec<u16> {
    let mut buf = [0u16; 2];
    c.encode_utf16(&mut buf).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_and_letters() {
        assert_eq!(named_vk("Enter"), Some(0x0D));
        assert_eq!(named_vk("esc"), Some(0x1B));
        assert_eq!(named_vk("a"), Some(0x41));
        assert_eq!(named_vk("Z"), Some(0x5A));
        assert_eq!(named_vk("7"), Some(0x37));
        assert_eq!(named_vk("f1"), Some(0x70));
        assert_eq!(named_vk("F24"), Some(0x87));
        assert_eq!(named_vk("f25"), None);
        assert_eq!(named_vk("num5"), Some(0x65));
        assert_eq!(named_vk("pagedown"), Some(0x22));
        assert_eq!(named_vk("mediaplaypause"), Some(0xB3));
        assert_eq!(named_vk("?"), None);
    }

    #[test]
    fn combos() {
        let c = parse_combo("ctrl+shift+esc").unwrap();
        assert_eq!(c.mods, vec![Modifier::Ctrl, Modifier::Shift]);
        assert_eq!(c.key, KeyToken::Vk(0x1B));
        let c = parse_combo("Alt+F4").unwrap();
        assert_eq!(c.mods, vec![Modifier::Alt]);
        assert_eq!(c.key, KeyToken::Vk(0x73));
        let c = parse_combo("win").unwrap();
        assert!(c.mods.is_empty());
        assert_eq!(c.key, KeyToken::Vk(vk::LWIN));
        let c = parse_combo("win+r").unwrap();
        assert_eq!(c.mods, vec![Modifier::Win]);
        assert_eq!(c.key, KeyToken::Vk(0x52));
        let c = parse_combo("ctrl++").unwrap();
        assert_eq!(c.mods, vec![Modifier::Ctrl]);
        assert_eq!(c.key, KeyToken::Char('+'));
        let c = parse_combo("ctrl+plus").unwrap();
        assert_eq!(c.key, KeyToken::Vk(0xBB));
        let c = parse_combo("?").unwrap();
        assert_eq!(c.key, KeyToken::Char('?'));
        let c = parse_combo("ş").unwrap();
        assert_eq!(c.key, KeyToken::Char('ş'));
        let c = parse_combo(" Ctrl + S ").unwrap();
        assert_eq!(c.mods, vec![Modifier::Ctrl]);
        assert_eq!(c.key, KeyToken::Vk(0x53));
        let c = parse_combo("ctrl+shift").unwrap();
        assert_eq!(c.mods, vec![Modifier::Ctrl]);
        assert_eq!(c.key, KeyToken::Vk(vk::SHIFT));
        assert!(parse_combo("").is_err());
        assert!(parse_combo("foo+a").is_err());
        assert!(parse_combo("ctrl+nosuchkey").is_err());
    }

    #[test]
    fn extended_flags() {
        assert!(is_extended(0x25)); // left
        assert!(is_extended(0x2E)); // delete
        assert!(is_extended(vk::LWIN));
        assert!(!is_extended(0x41));
        assert!(!is_extended(vk::RETURN));
    }

    #[test]
    fn surrogates() {
        assert_eq!(utf16_units('ş'), vec![0x015F]);
        assert_eq!(utf16_units('😀').len(), 2);
    }
}
