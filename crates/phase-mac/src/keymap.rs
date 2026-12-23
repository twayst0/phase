//! phase's key names (Windows virtual keys, see `phase_draw::keys`) → macOS key codes. A key code
//! is a place on the keyboard, not a letter: letters go through the layout that is switched on, and
//! this table (US) is only the last resort.

pub mod code {
    pub const RETURN: u16 = 0x24;
    pub const TAB: u16 = 0x30;
    pub const SPACE: u16 = 0x31;
    pub const BACKSPACE: u16 = 0x33;
    pub const ESCAPE: u16 = 0x35;
    pub const COMMAND: u16 = 0x37;
    pub const SHIFT: u16 = 0x38;
    pub const OPTION: u16 = 0x3A;
    pub const CONTROL: u16 = 0x3B;
    pub const V: u16 = 0x09;
}

/// kCGEventFlagMask…
pub mod flag {
    pub const SHIFT: u64 = 0x0002_0000;
    pub const CONTROL: u64 = 0x0004_0000;
    pub const OPTION: u64 = 0x0008_0000;
    pub const COMMAND: u64 = 0x0010_0000;
    pub const ALL: u64 = SHIFT | CONTROL | OPTION | COMMAND;
}

/// The key code of a virtual key that is no character ("enter", "f5", "left" …).
pub fn named(vk: u16) -> Option<u16> {
    Some(match vk {
        0x08 => code::BACKSPACE,
        0x09 => code::TAB,
        0x0D => code::RETURN,
        0x10 | 0xA0 => code::SHIFT,
        0xA1 => 0x3C,
        0x11 | 0xA2 => code::CONTROL,
        0xA3 => 0x3E,
        0x12 | 0xA4 => code::OPTION,
        0xA5 => 0x3D,
        0x5B => code::COMMAND,
        0x5C => 0x36,
        0x14 => 0x39,
        0x1B => code::ESCAPE,
        0x20 => code::SPACE,
        0x21 => 0x74,
        0x22 => 0x79,
        0x23 => 0x77,
        0x24 => 0x73,
        0x25 => 0x7B,
        0x26 => 0x7E,
        0x27 => 0x7C,
        0x28 => 0x7D,
        0x2D => 0x72, // insert: where it is on a PC keyboard there is "help"
        0x2E => 0x75,
        // the number block
        0x60..=0x67 => 0x52 + (vk - 0x60),
        0x68 => 0x5B,
        0x69 => 0x5C,
        0x6A => 0x43,
        0x6B => 0x45,
        0x6D => 0x4E,
        0x6E => 0x41,
        0x6F => 0x4B,
        0x70..=0x83 => {
            const F: [u16; 20] = [0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F, 0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F, 0x50, 0x5A];
            F[(vk - 0x70) as usize]
        }
        _ => return None,
    })
}

/// The character a virtual key stands for ("a", "7", "semicolon").
pub fn character(vk: u16) -> Option<char> {
    Some(match vk {
        0x30..=0x39 => (vk as u8) as char,
        0x41..=0x5A => (vk as u8).to_ascii_lowercase() as char,
        0xBA => ';',
        0xBB => '=',
        0xBC => ',',
        0xBD => '-',
        0xBE => '.',
        0xBF => '/',
        0xC0 => '`',
        0xDB => '[',
        0xDC => '\\',
        0xDD => ']',
        0xDE => '\'',
        _ => return None,
    })
}

/// Media keys go another way than keys: NX_KEYTYPE_…
pub fn media(vk: u16) -> Option<i64> {
    Some(match vk {
        0xAD => 7,  // mute
        0xAE => 1,  // sound down
        0xAF => 0,  // sound up
        0xB0 => 17, // next
        0xB1 => 18, // previous
        0xB2 | 0xB3 => 16, // play / pause (there is no stop)
        _ => return None,
    })
}

/// Keys a Mac does not have, as the shortcut that does the same: (flags, character).
pub fn instead(vk: u16) -> Option<(u64, char)> {
    Some(match vk {
        0xA6 => (flag::COMMAND, '['),                // back
        0xA7 => (flag::COMMAND, ']'),                // forward
        0xA8 => (flag::COMMAND, 'r'),                // reload
        0xA9 => (flag::COMMAND, '.'),                // stop
        0xAA => (flag::COMMAND, 'f'),                // search
        0x2C => (flag::COMMAND | flag::SHIFT, '3'), // print screen
        _ => return None,
    })
}

/// US layout: (key code, with shift).
pub fn us(c: char) -> Option<(u16, bool)> {
    const PLAIN: [(char, char, u16); 47] = [
        ('a', 'A', 0x00), ('s', 'S', 0x01), ('d', 'D', 0x02), ('f', 'F', 0x03), ('h', 'H', 0x04), ('g', 'G', 0x05), ('z', 'Z', 0x06), ('x', 'X', 0x07),
        ('c', 'C', 0x08), ('v', 'V', 0x09), ('b', 'B', 0x0B), ('q', 'Q', 0x0C), ('w', 'W', 0x0D), ('e', 'E', 0x0E), ('r', 'R', 0x0F), ('y', 'Y', 0x10),
        ('t', 'T', 0x11), ('1', '!', 0x12), ('2', '@', 0x13), ('3', '#', 0x14), ('4', '$', 0x15), ('6', '^', 0x16), ('5', '%', 0x17), ('=', '+', 0x18),
        ('9', '(', 0x19), ('7', '&', 0x1A), ('-', '_', 0x1B), ('8', '*', 0x1C), ('0', ')', 0x1D), (']', '}', 0x1E), ('o', 'O', 0x1F), ('u', 'U', 0x20),
        ('[', '{', 0x21), ('i', 'I', 0x22), ('p', 'P', 0x23), ('l', 'L', 0x25), ('j', 'J', 0x26), ('\'', '"', 0x27), ('k', 'K', 0x28), (';', ':', 0x29),
        ('\\', '|', 0x2A), (',', '<', 0x2B), ('/', '?', 0x2C), ('n', 'N', 0x2D), ('m', 'M', 0x2E), ('.', '>', 0x2F), ('`', '~', 0x32),
    ];
    if c == ' ' {
        return Some((code::SPACE, false));
    }
    PLAIN.iter().find_map(|(p, s, k)| if *p == c { Some((*k, false)) } else if *s == c { Some((*k, true)) } else { None })
}

/// Text in pieces an event can carry (20 UTF-16 units), never through the middle of a character.
/// Enter and Tab stay pieces of their own: they are keys.
pub fn pieces(text: &str) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for c in text.replace("\r\n", "\n").chars() {
        match c {
            '\n' | '\r' => out.push(Piece::Key(code::RETURN)),
            '\t' => out.push(Piece::Key(code::TAB)),
            _ => {
                let mut buf = [0u16; 2];
                let units = c.encode_utf16(&mut buf);
                match out.last_mut() {
                    Some(Piece::Text(t)) if t.len() + units.len() <= 20 => t.extend_from_slice(units),
                    _ => out.push(Piece::Text(units.to_vec())),
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Key(u16),
    Text(Vec<u16>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use phase_draw::keys::{named_vk, parse_combo, KeyToken};

    #[test]
    fn names_lead_to_keys() {
        let k = |n: &str| named(named_vk(n).unwrap());
        assert_eq!((k("enter"), k("esc"), k("backspace"), k("delete")), (Some(0x24), Some(0x35), Some(0x33), Some(0x75)));
        assert_eq!((k("left"), k("up"), k("pagedown"), k("home")), (Some(0x7B), Some(0x7E), Some(0x79), Some(0x73)));
        assert_eq!((k("f1"), k("f5"), k("f12"), k("f20")), (Some(0x7A), Some(0x60), Some(0x6F), Some(0x5A)));
        assert_eq!((k("num0"), k("num7"), k("num8"), k("num9")), (Some(0x52), Some(0x59), Some(0x5B), Some(0x5C)));
        // "cmd" and "win" are one key, ctrl stays ctrl
        assert_eq!((k("cmd"), k("win"), k("ctrl"), k("alt")), (Some(0x37), Some(0x37), Some(0x3B), Some(0x3A)));
        // letters are no places on the keyboard
        assert_eq!(k("a"), None);
        assert_eq!(character(named_vk("a").unwrap()), Some('a'));
        assert_eq!(character(named_vk("7").unwrap()), Some('7'));
        assert_eq!(character(named_vk("comma").unwrap()), Some(','));
        assert_eq!(media(named_vk("volumeup").unwrap()), Some(0));
        assert_eq!(media(named_vk("playpause").unwrap()), Some(16));
        assert_eq!(instead(named_vk("browserback").unwrap()), Some((flag::COMMAND, '[')));
    }

    #[test]
    fn every_named_key_goes_somewhere() {
        for n in ["tab", "space", "end", "right", "down", "pageup", "insert", "capslock", "shift", "rshift", "multiply", "add", "subtract", "divide", "decimal", "mute", "nexttrack", "prevtrack", "mediastop", "printscreen", "browserrefresh", "semicolon", "backquote", "quote"] {
            let v = named_vk(n).unwrap();
            assert!(named(v).is_some() || character(v).is_some() || media(v).is_some() || instead(v).is_some(), "{n}");
        }
        let KeyToken::Vk(v) = parse_combo("cmd+c").unwrap().key else { panic!() };
        assert_eq!(character(v), Some('c'));
    }

    #[test]
    fn the_us_layout() {
        assert_eq!((us('c'), us('C'), us('?'), us(' ')), (Some((0x08, false)), Some((0x08, true)), Some((0x2C, true)), Some((0x31, false))));
        assert_eq!(us('ş'), None);
        let mut all: Vec<u16> = ('a'..='z').chain('0'..='9').map(|c| us(c).unwrap().0).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 36);
    }

    #[test]
    fn text_in_pieces() {
        let p = pieces("ab\r\nş\t😀");
        assert_eq!(p, vec![Piece::Text(vec![97, 98]), Piece::Key(0x24), Piece::Text(vec![0x15F]), Piece::Key(0x30), Piece::Text("😀".encode_utf16().collect())]);
        // 19 letters and an emoji (two units) do not fit into one event
        let p = pieces(&format!("{}😀", "x".repeat(19)));
        assert_eq!(p.len(), 2);
        assert!(p.iter().all(|x| matches!(x, Piece::Text(t) if t.len() <= 20)));
        assert_eq!(p[1], Piece::Text("😀".encode_utf16().collect()));
    }
}
