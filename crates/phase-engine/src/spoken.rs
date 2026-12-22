//! An answer as somebody would say it (phase 1): the very same text is read aloud and runs over the
//! screen, so the voice's word events fit the words on it.

fn emoji(c: char) -> bool {
    matches!(c as u32, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0xFE0F | 0x200D | 0x20E3)
}

/// `[label](address)` → label, `https://www.example.com/a/b` → example.com.
fn links(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find(['[', 'h']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(end) = rest.strip_prefix('[').and_then(|r| r.find("](").map(|e| e + 1)) {
            if let Some(close) = rest[end..].find(')') {
                if !rest[1..end].contains('\n') {
                    out.push_str(&rest[1..end]);
                    rest = &rest[end + close + 1..];
                    continue;
                }
            }
        }
        if let Some(r) = rest.strip_prefix("https://").or_else(|| rest.strip_prefix("http://")) {
            let end = r.find(|c: char| c.is_whitespace() || c == ')' || c == '>').unwrap_or(r.len());
            let host = r[..end].split('/').next().unwrap_or("");
            out.push_str(host.strip_prefix("www.").unwrap_or(host));
            rest = &r[end..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// No markdown, no addresses, no pictures. Paragraphs and list items stay lines of their own, each
/// with an end the voice can hear.
pub fn plain(text: &str) -> String {
    let mut code = false;
    let mut lines: Vec<String> = Vec::new();
    for raw in links(&text.replace("\r\n", "\n")).split('\n') {
        let l = raw.trim();
        if l.starts_with("```") {
            code = !code;
            continue;
        }
        if code {
            continue;
        }
        let l = l.trim_start_matches(['#', '>']).trim_start();
        let l = ["- ", "* ", "• ", "· ", "– "].iter().find_map(|p| l.strip_prefix(p)).unwrap_or(l);
        let l: String = l.replace("**", "").replace("__", "").chars().filter(|c| !emoji(*c) && !matches!(c, '`' | '*' | '|' | '~')).collect();
        let mut l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() || l.chars().all(|c| !c.is_alphanumeric()) {
            continue;
        }
        if l.chars().last().is_some_and(|c| c.is_alphanumeric() || c == ')' || c == '"' || c == '”') {
            l.push('.');
        }
        lines.push(l);
    }
    // a single short line ("17:30", "1.740") needs no full stop
    if let [one] = lines.as_mut_slice() {
        if one.split(' ').count() <= 2 && one.ends_with('.') && !text.trim_end().ends_with('.') {
            one.pop();
        }
    }
    lines.join("\n")
}

/// At most `max` characters, up to the end of a sentence.
pub fn cut(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        return t.to_string();
    }
    let head: String = t.chars().take(max).collect();
    let end = head.char_indices().filter(|(i, c)| matches!(c, '.' | '!' | '?' | '…' | '。' | '\n') && head[i + c.len_utf8()..].chars().next().is_none_or(|n| n.is_whitespace())).map(|(i, c)| i + c.len_utf8()).last();
    match end {
        Some(e) if e * 2 > head.len() => head[..e].trim_end().to_string(),
        _ => head[..head.rfind(' ').unwrap_or(head.len())].to_string() + "…",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_it_is_said() {
        assert_eq!(plain("# Başlık\n**Kalın** metin\n\n- bir\n- iki!\n"), "Başlık.\nKalın metin.\nbir.\niki!");
        assert_eq!(plain("Kaynak: [Vikipedi](https://tr.wikipedia.org/wiki/x) ve https://www.example.com/a?b=1 sitesi 😀"), "Kaynak: Vikipedi ve example.com sitesi.");
        assert_eq!(plain("17:30"), "17:30");
        assert_eq!(plain("```\ncode\n```\nhepsi bu."), "hepsi bu.");
        assert_eq!(plain("[yarım parantez ve h harfi"), "[yarım parantez ve h harfi.");
        assert_eq!(plain("• Dune — 8.0"), "Dune — 8.0.");
        let long = "Bir cümle bu. ".repeat(40);
        let c = cut(long.trim(), 100);
        assert!(c.ends_with("bu.") && c.chars().count() <= 100);
        assert!(cut(&"kelime ".repeat(50), 60).ends_with('…'));
    }
}
