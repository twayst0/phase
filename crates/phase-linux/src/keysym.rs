//! Key names → keysyms (what X11 and the desktop portal call a key), and characters → keysyms.

use phase_draw::keys::{self, KeyToken, Modifier};

pub const SHIFT: u32 = 0xFFE1;
pub const CONTROL: u32 = 0xFFE3;
pub const ALT: u32 = 0xFFE9;
pub const SUPER: u32 = 0xFFEB;
pub const LEVEL3: u32 = 0xFE03;
pub const ESCAPE: u32 = 0xFF1B;
pub const RETURN: u32 = 0xFF0D;
pub const TAB: u32 = 0xFF09;

pub fn modifier(m: Modifier) -> u32 {
    match m {
        Modifier::Ctrl => CONTROL,
        Modifier::Alt => ALT,
        Modifier::Shift => SHIFT,
        Modifier::Win => SUPER,
    }
}

/// The keysym of a character: Latin-1 as it is, everything else by its code point.
pub fn of_char(c: char) -> u32 {
    match c {
        '\n' | '\r' => RETURN,
        '\t' => TAB,
        // the letters of the old national sets have keysyms of their own; keyboard layouts use them
        'ğ' => 0x02BB,
        'Ğ' => 0x02AB,
        'ı' => 0x02B9,
        'İ' => 0x02A9,
        'ş' => 0x01BA,
        'Ş' => 0x01AA,
        '€' => 0x20AC,
        c if matches!(c as u32, 0x20..=0x7E | 0xA0..=0xFF) => c as u32,
        c => 0x0100_0000 | c as u32,
    }
}

/// The other name a layout may have for the same character.
pub fn unicode(c: char) -> u32 {
    0x0100_0000 | c as u32
}

/// phase's key names are Windows' virtual keys (see `phase_draw::keys`).
pub fn of_vk(vk: u16) -> Option<u32> {
    Some(match vk {
        0x08 => 0xFF08,
        0x09 => TAB,
        0x0D => RETURN,
        0x10 | 0xA0 => SHIFT,
        0xA1 => 0xFFE2,
        0x11 | 0xA2 => CONTROL,
        0xA3 => 0xFFE4,
        0x12 | 0xA4 => ALT,
        0xA5 => LEVEL3,
        0x13 => 0xFF13,
        0x14 => 0xFFE5,
        0x1B => ESCAPE,
        0x20 => 0x20,
        0x21 => 0xFF55,
        0x22 => 0xFF56,
        0x23 => 0xFF57,
        0x24 => 0xFF50,
        0x25 => 0xFF51,
        0x26 => 0xFF52,
        0x27 => 0xFF53,
        0x28 => 0xFF54,
        0x2C => 0xFF61,
        0x2D => 0xFF63,
        0x2E => 0xFFFF,
        0x30..=0x39 => vk as u32,
        0x41..=0x5A => vk as u32 + 0x20,
        0x5B => SUPER,
        0x5C => 0xFFEC,
        0x5D => 0xFF67,
        0x5F => 0x1008_FF2F,
        0x60..=0x69 => 0xFFB0 + (vk as u32 - 0x60),
        0x6A => 0xFFAA,
        0x6B => 0xFFAB,
        0x6C => 0xFFAC,
        0x6D => 0xFFAD,
        0x6E => 0xFFAE,
        0x6F => 0xFFAF,
        0x70..=0x87 => 0xFFBE + (vk as u32 - 0x70),
        0x90 => 0xFF7F,
        0x91 => 0xFF14,
        // XF86 keys: browser, volume, media, programs
        0xA6 => 0x1008_FF26,
        0xA7 => 0x1008_FF27,
        0xA8 => 0x1008_FF29,
        0xA9 => 0x1008_FF28,
        0xAA => 0x1008_FF1B,
        0xAB => 0x1008_FF30,
        0xAC => 0x1008_FF18,
        0xAD => 0x1008_FF12,
        0xAE => 0x1008_FF11,
        0xAF => 0x1008_FF13,
        0xB0 => 0x1008_FF17,
        0xB1 => 0x1008_FF16,
        0xB2 => 0x1008_FF15,
        0xB3 => 0x1008_FF14,
        0xB4 => 0x1008_FF19,
        0xB5 => 0x1008_FF32,
        0xB6 => 0x1008_FF33,
        0xB7 => 0x1008_FF1D,
        0xBA => ';' as u32,
        0xBB => '=' as u32,
        0xBC => ',' as u32,
        0xBD => '-' as u32,
        0xBE => '.' as u32,
        0xBF => '/' as u32,
        0xC0 => '`' as u32,
        0xDB => '[' as u32,
        0xDC => '\\' as u32,
        0xDD => ']' as u32,
        0xDE => '\'' as u32,
        _ => return None,
    })
}

/// "ctrl+shift+t" → the modifiers to hold and the key.
pub fn combo(s: &str) -> anyhow::Result<(Vec<u32>, u32)> {
    let c = keys::parse_combo(s).map_err(|e| anyhow::anyhow!(e))?;
    let mods = c.mods.iter().map(|m| modifier(*m)).collect();
    let key = match c.key {
        // "ctrl+plus": the character, on whatever key it is
        KeyToken::Vk(0xBB) if s.trim().to_ascii_lowercase().ends_with("plus") => '+' as u32,
        KeyToken::Vk(v) => of_vk(v).ok_or_else(|| anyhow::anyhow!("no such key here: {s:?}"))?,
        KeyToken::Char(c) => of_char(c),
    };
    Ok((mods, key))
}

/// One key by name ("ctrl", "a", "f5", "ş").
pub fn one(name: &str) -> anyhow::Result<u32> {
    let n = name.trim().to_lowercase();
    if let Some(m) = keys::modifier(&n) {
        return Ok(modifier(m));
    }
    if let Some(k) = keys::named_vk(&n).and_then(of_vk) {
        return Ok(k);
    }
    let mut it = n.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(of_char(c)),
        _ => anyhow::bail!("unknown key {name:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_letters() {
        assert_eq!(combo("ctrl+shift+t").unwrap(), (vec![CONTROL, SHIFT], 't' as u32));
        assert_eq!(combo("alt+f4").unwrap(), (vec![ALT], 0xFFC1));
        assert_eq!(combo("win").unwrap(), (vec![], SUPER));
        assert_eq!(combo("super+left").unwrap(), (vec![SUPER], 0xFF51));
        assert_eq!(combo("ctrl++").unwrap().1, '+' as u32);
        assert_eq!(combo("ctrl+plus").unwrap().1, '+' as u32);
        assert_eq!(combo("pagedown").unwrap().1, 0xFF56);
        assert_eq!(combo("volumeup").unwrap().1, 0x1008_FF13);
        assert_eq!((one("Ctrl").unwrap(), one("5").unwrap(), one("ş").unwrap()), (CONTROL, '5' as u32, 0x01BA));
        assert!(one("nokey").is_err() && combo("ctrl+nokey").is_err());
        assert_eq!((of_char('a'), of_char('é'), of_char('ж'), of_char('😀')), (0x61, 0xE9, 0x0100_0436, 0x0101_F600));
    }
}
