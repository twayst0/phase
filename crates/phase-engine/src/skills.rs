//! Skills (phase 1): short how-tos for the agent, one Markdown file each.
//!
//! A task that is about drawing, a form, a spreadsheet … brings the fitting one along (at most
//! two), so the model does not have to find out anew how such a thing is done well. The built-in
//! ones are part of the program; files in `<data folder>/skills` are the user's own and win over a
//! built-in one of the same name. The format:
//!
//! ```text
//! ---
//! name: invoices
//! title: Invoices
//! when: invoice, fatura, bill
//! not: invoice address
//! ---
//! - What the agent should know, in a few lines.
//! ```

use crate::quick::fold;
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const BUILT_IN: &[&str] = &[
    include_str!("../../../skills/games.md"),
    include_str!("../../../skills/drawing.md"),
    include_str!("../../../skills/writing.md"),
    include_str!("../../../skills/forms.md"),
    include_str!("../../../skills/research.md"),
    include_str!("../../../skills/compare.md"),
    include_str!("../../../skills/files.md"),
    include_str!("../../../skills/spreadsheets.md"),
    include_str!("../../../skills/messages.md"),
    include_str!("../../../skills/media.md"),
    include_str!("../../../skills/windows-settings.md"),
    include_str!("../../../skills/feeds.md"),
];

/// A skill longer than this would slow every turn down.
const MAX_CHARS: usize = 4000;
const MAX_OWN: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
    pub name: String,
    pub title: String,
    pub title_tr: String,
    pub when: Vec<String>,
    pub not: Vec<String>,
    pub body: String,
    pub own: bool,
}

/// One file; None when it has no `when:` or no text.
pub fn parse(text: &str, fallback: &str, own: bool) -> Option<Skill> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let rest = text.trim_start().strip_prefix("---")?;
    let (head, body) = rest.split_once("\n---")?;
    let field = |k: &str| head.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().trim_matches('"').to_string())).unwrap_or_default();
    let list = |k: &str| -> Vec<String> { field(k).trim_matches(['[', ']']).split(',').map(|w| fold(w.trim().trim_matches('"')).replace('\'', "")).map(|w| w.trim().to_string()).filter(|w| w.chars().count() >= 2).collect() };
    let name = Some(field("name")).filter(|n| !n.is_empty()).unwrap_or_else(|| fallback.to_string());
    let (when, body) = (list("when"), body.trim_start_matches('-').trim().to_string());
    if when.is_empty() || body.is_empty() {
        return None;
    }
    let title = Some(field("title")).filter(|t| !t.is_empty()).unwrap_or_else(|| name.clone());
    Some(Skill { title_tr: Some(field("title.tr")).filter(|t| !t.is_empty()).unwrap_or_else(|| title.clone()), name, title, when, not: list("not"), body: body.chars().take(MAX_CHARS).collect(), own })
}

pub fn folder(data_dir: &Path) -> PathBuf {
    data_dir.join("skills")
}

fn own(dir: &Path) -> Vec<Skill> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut files: Vec<PathBuf> = rd.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md"))).collect();
    files.sort();
    files
        .iter()
        .take(MAX_OWN)
        .filter(|p| !p.file_stem().is_some_and(|n| n.eq_ignore_ascii_case("readme")))
        .filter_map(|p| {
            // (a big file by mistake is not read into memory)
            if std::fs::metadata(p).ok()?.len() > 200_000 {
                return None;
            }
            let t = String::from_utf8_lossy(&std::fs::read(p).ok()?).into_owned();
            let s = parse(&t, &p.file_stem()?.to_string_lossy(), true);
            if s.is_none() {
                log::info!("skills: {:?} has no `when:` line or no text", p.file_name().unwrap_or_default());
            }
            s
        })
        .collect()
}

/// All of them, the user's own first.
pub fn all(data_dir: &Path) -> Vec<Skill> {
    static SEEN: Mutex<Option<(PathBuf, Instant, Vec<Skill>)>> = Mutex::new(None);
    let dir = folder(data_dir);
    if let Some((d, t, v)) = SEEN.lock().as_ref() {
        if *d == dir && t.elapsed() < Duration::from_secs(5) {
            return v.clone();
        }
    }
    let mut v = own(&dir);
    for b in BUILT_IN {
        if let Some(s) = parse(b, "", false) {
            if !v.iter().any(|x| x.name.eq_ignore_ascii_case(&s.name)) {
                v.push(s);
            }
        }
    }
    *SEEN.lock() = Some((dir, Instant::now(), v.clone()));
    v
}

/// How well it fits (0 = not at all): the longer and the more of its words, the better.
fn score(s: &Skill, line: &str, words: &[&str]) -> usize {
    let hit = |t: &String| -> bool {
        if t.contains(' ') {
            return line.contains(t.as_str());
        }
        // Turkish and most languages add endings: "tabloya", "sketches"
        words.iter().any(|w| *w == t || (t.chars().count() >= 4 && w.starts_with(t.as_str()) && w.chars().count() <= t.chars().count() + 7) || (t.chars().count() == 3 && w.starts_with(t.as_str()) && w.chars().count() <= 6 && !w.is_ascii()))
    };
    if s.not.iter().any(hit) {
        return 0;
    }
    let mut n = 0;
    let mut seen: Vec<&str> = vec![];
    for t in s.when.iter().filter(|t| hit(t)) {
        // "çiz" and "çizim" are one hint
        if !seen.iter().any(|x| x.starts_with(t.as_str()) || t.starts_with(x)) {
            seen.push(t);
            n += 2 + (t.chars().count() >= 6) as usize;
        }
    }
    if n > 0 { n + s.own as usize * 2 } else { 0 }
}

/// The (at most two) skills a task needs.
pub fn fitting(data_dir: &Path, task: &str) -> Vec<Skill> {
    let line = fold(task).replace('\'', "");
    let words: Vec<&str> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut v: Vec<(usize, Skill)> = all(data_dir).into_iter().map(|s| (score(&s, &line, &words), s)).filter(|(n, _)| *n > 0).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    // the second one only when it fits about as well
    let best = v.first().map(|x| x.0).unwrap_or(0);
    v.into_iter().filter(|(n, _)| n * 2 >= best).take(2).map(|x| x.1).collect()
}

/// For the agent's task ("" = none fits).
pub(crate) fn hint(data_dir: &Path, task: &str) -> String {
    let v = fitting(data_dir, task);
    if v.is_empty() {
        return String::new();
    }
    log::info!("skills: {}", v.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "));
    v.iter().map(|s| format!("[How this is done well — {}]\n{}", s.title, s.body)).collect::<Vec<_>>().join("\n\n")
}

/// For the settings.
pub fn listing(data_dir: &Path) -> Value {
    json!({
        "folder": folder(data_dir).to_string_lossy(),
        "skills": all(data_dir).iter().map(|s| json!({"name": s.name, "title": s.title, "title_tr": s.title_tr, "own": s.own, "when": s.when.iter().take(6).collect::<Vec<_>>()})).collect::<Vec<_>>(),
    })
}

/// The user's folder, made with an example in it.
pub fn make_folder(data_dir: &Path) -> std::io::Result<PathBuf> {
    let dir = folder(data_dir);
    std::fs::create_dir_all(&dir)?;
    let readme = dir.join("README.md");
    if !readme.exists() {
        std::fs::write(&readme, include_str!("skills_readme.md"))?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_ones_are_whole() {
        let v: Vec<Skill> = BUILT_IN.iter().map(|b| parse(b, "", false).expect("a built-in skill")).collect();
        assert!(v.len() >= 12 && v.iter().all(|s| s.when.len() > 5 && s.body.len() > 200 && s.body.len() < 2200 && !s.title_tr.is_empty()));
    }

    #[test]
    fn a_task_brings_the_fitting_one() {
        let d = std::env::temp_dir().join(format!("phase-skills-{}", crate::util::short_id()));
        let f = |t: &str| fitting(&d, t).iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        for (t, n) in [
            ("2048 oyununu oyna", "games"),
            ("Paint'te bir ev çiz", "drawing"),
            ("draw a cat", "drawing"),
            ("Word'de küresel ısınma hakkında bir makale yaz", "writing"),
            ("şu formu doldur", "forms"),
            ("Excel'de tabloya yeni sütun ekle", "spreadsheets"),
            ("en ucuz RTX 4060'ı bul", "compare"),
            ("WhatsApp'tan anneme geç kalacağım diye mesaj at", "messages"),
            ("indirilenler klasörünü düzenle", "files"),
            ("Bluetooth'u aç", "windows-settings"),
            ("ben dur diyene kadar reels kaydır", "feeds"),
        ] {
            assert_eq!(f(t).first().map(String::as_str), Some(n), "{t}: {:?}", f(t));
        }
        for t in ["Discord'u aç", "hesap makinesini aç", "videoyu oynat ve sesi kıs lütfen", "Blender'da küp ekle"] {
            assert!(!f(t).iter().any(|n| n == "games" || n == "drawing"), "{t}: {:?}", f(t));
        }
        // the user's own
        std::fs::create_dir_all(folder(&d)).unwrap();
        std::fs::write(folder(&d).join("fatura.md"), "---\nname: fatura\nwhen: fatura, invoice\n---\n- Klasör: Faturalar\n").unwrap();
        std::fs::write(folder(&d).join("bos.md"), "yok").unwrap();
        let own_ones = super::own(&folder(&d));
        assert_eq!(own_ones.len(), 1);
        assert!(own_ones[0].own && own_ones[0].body == "- Klasör: Faturalar" && own_ones[0].title == "fatura");
        assert!(score(&own_ones[0], "faturayi ac", &["faturayi", "ac"]) > 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
