//! Inside an app without the model (v2.0): "Spotify'da Tarkan'ın en çok dinlenen şarkısını aç",
//! "Spotify'dan Sezen Aksu Gülümse çal", "Discord'dan Volkan'a DC gel yaz".
//!
//! The first of these once took 26.8 s. The model needed
//! four turns of 2–3 s, waited 8 s for words Spotify does not show, and then took the first song
//! among the results for the most played one. These apps show UI Automation everything by name —
//! the search field, "Çal: Şımarık", the play counts on an artist's page, a chat's message box —
//! so phase finds its way by the names, checks every step (the results are for these words, the
//! chat's title has this person's name, the window's title has the song), and hands over to the
//! agent as soon as something is not as expected.
//!
//! Two halves: what was said ([`plan`], [`ahead`]) and what the screen says ([`Page`]).

use crate::elements::El;
use crate::quick::{fold, Quick};
use crate::quickrun::QErr;
use crate::Engine;
use phase_types::Rect;
use serde_json::json;
use std::time::{Duration, Instant};

pub(crate) const SPOTIFY: &str = "spotify";
pub(crate) const DISCORD: &str = "discord";

// ── what was said ───────────────────────────────────────────────────────────────────────────

/// Which of these apps a window belongs to.
pub(crate) fn app_of(process: &str) -> Option<&'static str> {
    let p = fold(process);
    [SPOTIFY, DISCORD].into_iter().find(|a| p.starts_with(a))
}

/// "Spotify'da", "spotifydan", "Discord'dan" → the app it names as the place.
fn place(w: &str) -> Option<&'static str> {
    const NAMES: [(&str, &[&str]); 2] = [(SPOTIFY, &["spotify", "spotifay", "spotfy", "sipotify", "sipotifay"]), (DISCORD, &["discord", "diskord", "discort", "diskort", "dc"])];
    let w = w.replace('\'', "");
    NAMES
        .iter()
        .find(|(_, n)| n.iter().any(|n| w.strip_prefix(n).is_some_and(|r| matches!(r, "da" | "de" | "ta" | "te" | "dan" | "den" | "tan" | "ten" | "ndan" | "nden" | "nda" | "nde"))))
        .map(|(a, _)| *a)
}

/// "spotify da tarkan": the recognizer writes the ending apart now and then.
fn joined(clause: &str) -> String {
    let w: Vec<&str> = clause.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(w.len());
    let mut i = 0;
    while i < w.len() {
        let end = w.get(i + 1).map(|n| fold(clean(n))).filter(|n| matches!(n.as_str(), "da" | "de" | "dan" | "den"));
        match end.filter(|e| place(&format!("{}{e}", fold(clean(w[i])))).is_some()) {
            Some(e) => {
                out.push(format!("{}'{e}", clean(w[i])));
                i += 2;
            }
            None => {
                out.push(w[i].to_string());
                i += 1;
            }
        }
    }
    out.join(" ")
}

const LITTLE: &[&str] = &[
    "bana", "bize", "hadi", "kanka", "reis", "abi", "simdi", "sonra", "ve", "lutfen", "hemen", "bi", "bir", "tamam", "oradan", "ordan", "buradan", "orada", "da", "de", "su", "o", "asiri", "hizlica", "hizli", "sekilde", "direkt", "git", "gir",
    "gidip", "girip", "acip", "ya", "hey", "phase", "sen", "benim", "icin", "acele", "cabuk", "cabucak",
];
const PLAY: &[&str] = &["ac", "cal", "oynat", "baslat", "dinlet", "koy", "dinle"];
const GO: &[&str] = &["gir", "git", "gec", "gel", "goster", "ac", "bak", "tikla", "bas"];
const FIND: &[&str] = &["ara", "arat", "bul"];
const WRITE: &[&str] = &["yaz", "de", "soyle", "gonder", "at"];
/// Not the name of something to play.
const NO_NAME: &[&str] = &[
    "siradaki", "sonraki", "onceki", "rastgele", "karisik", "karistir", "listeye", "listeme", "listesine", "listemi", "listelerim", "listelerimi", "ekle", "sil", "kaldir", "begen", "takip", "indir", "paylas", "sozlerini", "sozleri", "durdur", "devam",
    "sesi", "sesini", "sarkiyi", "parcayi", "muzigi", "bunu", "sunu", "onu", "bu", "ayar", "ayarlar", "ayarlari", "ayarlarini", "ayarlarina", "kitaplik", "kitapligi", "kitapligimi", "kutuphane", "kutuphanemi", "anasayfa", "anasayfayi", "arama", "kuyruk", "kuyrugu", "sirayi",
    "profil", "profilimi", "profilime", "hesabimi", "hesabima", "cihaz", "cihazi", "esitleyici", "podcast", "tekrar", "tekrarla", "ekrani", "ekran", "pencereyi", "uygulamayi", "uygulamasini", "ustteki", "alttaki", "ilk", "ikinci", "ucuncu", "sagdaki", "soldaki",
];

fn clean(w: &str) -> &str {
    w.trim_matches(|c: char| ",.!?;:\"“”()".contains(c))
}

/// "Tarkan'ın", "lumi'nin": the ending behind the apostrophe, folded.
fn ending(w: &str) -> Option<String> {
    let w = clean(w);
    let i = w.rfind(['\'', '’', '‘', '`'])?;
    (i > 0).then(|| fold(&w[i..]).replace(['\'', '`'], ""))
}

fn is_of(w: &str) -> bool {
    ending(w).is_some_and(|e| matches!(e.as_str(), "in" | "un" | "nin" | "nun"))
}
fn is_from(w: &str) -> bool {
    ending(w).is_some_and(|e| matches!(e.as_str(), "dan" | "den" | "tan" | "ten" | "ndan" | "nden"))
}
fn is_to(w: &str) -> bool {
    ending(w).is_some_and(|e| matches!(e.as_str(), "a" | "e" | "ya" | "ye"))
}

/// The words of a name; the case ending of the last one is cut ("Barış Manço'nun" → "Barış Manço").
fn name_of(raw: &[&str]) -> Option<String> {
    if raw.is_empty() || raw.len() > 7 {
        return None;
    }
    let mut v: Vec<&str> = raw.iter().map(|w| clean(w)).filter(|w| !w.is_empty()).collect();
    let last = v.pop()?;
    let cut = match last.rfind(['\'', '’', '‘', '`']) {
        Some(i) if i > 0 => {
            let e = fold(&last[i..]).replace(['\'', '`'], "");
            let known = ["in", "un", "nin", "nun", "dan", "den", "tan", "ten", "ndan", "nden", "a", "e", "ya", "ye", "i", "u", "yi", "yu", "ni", "nu"];
            if known.contains(&e.as_str()) { &last[..i] } else { last }
        }
        _ => last,
    };
    v.push(cut);
    let n = v.join(" ");
    (n.chars().filter(|c| c.is_alphanumeric()).count() >= 2).then_some(n)
}

fn seek(app: &'static str, what: &'static str, name: impl Into<String>, text: impl Into<String>) -> Quick {
    Quick::Seek { app, what, name: name.into(), text: text.into() }
}

struct Said<'a> {
    /// the words in between: no app, no little words in front, no verb
    raw: Vec<&'a str>,
    f: Vec<String>,
    verbs: Vec<String>,
    app: Option<&'static str>,
}

fn said(clause: &str) -> Option<Said<'_>> {
    let raw: Vec<&str> = clause.split_whitespace().filter(|w| !clean(w).is_empty()).collect();
    if raw.len() < 2 || raw.len() > 40 {
        return None;
    }
    let f: Vec<String> = raw.iter().map(|w| fold(clean(w)).trim_matches('\'').to_string()).collect();
    let at = f.iter().take(9).position(|w| place(w).is_some());
    let app = at.and_then(|i| place(&f[i]));
    let mut idx: Vec<usize> = (0..raw.len()).filter(|i| Some(*i) != at).collect();
    // "bulup aç", "bulur musun", "açıp çal": every verb at the end
    let mut verbs: Vec<String> = Vec::new();
    loop {
        let words: Vec<String> = idx.iter().map(|i| f[*i].clone()).collect();
        let Some((v, used)) = crate::quick::verb_forms(&words) else { break };
        let v: Vec<String> = v.into_iter().map(|v| crate::parts::verb_stem(&v).map(str::to_string).unwrap_or(v)).collect();
        let known = |v: &String| [PLAY, GO, FIND, WRITE].iter().any(|l| l.contains(&v.as_str()));
        if !v.iter().any(known) || (!verbs.is_empty() && used == 1 && matches!(words.last().map(|w| w.as_str()), Some("de" | "at" | "ara"))) {
            break;
        }
        verbs.extend(v.into_iter().filter(|v| known(v)));
        idx.truncate(idx.len() - used);
        // what stands before "yaz" is the message: "DC gel yaz"
        if idx.is_empty() || verbs.first().is_some_and(|v| WRITE.contains(&v.as_str())) {
            break;
        }
    }
    loop {
        let Some(&i) = idx.first() else { break };
        let much = f[i] == "cok" && idx.get(1).is_some_and(|k| f[*k].starts_with("hizli"));
        if !(LITTLE.contains(&f[i].as_str()) || much) {
            break;
        }
        idx.remove(0);
    }
    Some(Said { raw: idx.iter().map(|i| raw[*i]).collect(), f: idx.iter().map(|i| f[*i].clone()).collect(), verbs, app })
}

fn is_song(w: &str) -> bool {
    ["sarki", "parca", "muzik", "muzig"].iter().any(|s| w.starts_with(s))
}

/// Nothing but "aç", "çal", "oynat".
pub(crate) fn only_verb(c: &str) -> bool {
    let f: Vec<String> = c.split_whitespace().map(|w| fold(clean(w))).collect();
    !f.is_empty() && f.iter().all(|w| PLAY.contains(&w.as_str()) || LITTLE.contains(&w.as_str())) && f.iter().any(|w| PLAY.contains(&w.as_str()))
}

/// What the sentence can lean on.
#[derive(Debug, Clone, Copy, Default)]
pub struct In {
    /// the app the clause takes place in (the step before it, the window in front)
    pub(crate) app: Option<&'static str>,
}

/// `clause` as steps inside Spotify or Discord, or None. `open`: how that app is brought up (None =
/// it is not installed: its page in the browser is the agent's).
pub(crate) fn plan(clause: &str, inside: In, open: &dyn Fn(&str) -> Option<Quick>) -> Option<Vec<Quick>> {
    let clause = joined(clause);
    let s = said(&clause)?;
    if s.verbs.is_empty() {
        return None;
    }
    // some other place is named ("YouTube'dan Tarkan çal")
    if s.app.is_none() && s.f.iter().take(4).any(|w| ["youtube", "yutup", "yutub", "google", "netflix", "instagram", "opera", "chrome", "steam", "whatsapp", "twitch", "tiktok"].iter().any(|n| w.starts_with(n))) {
        return None;
    }
    let steps = match s.app.or(inside.app) {
        Some(DISCORD) => discord(&s, inside.app)?,
        Some(_) => spotify(&s, inside.app)?,
        // "Gezgin Dostları sunucusuna gir": there are servers in Discord only; "Tarkan'dan Şımarık
        // şarkısını çal": a song
        None if s.f.last().is_some_and(|w| w.starts_with("sunucu")) => discord(&s, Some(DISCORD))?,
        None if s.f.iter().any(|w| is_song(w)) && s.verbs.iter().any(|v| matches!(v.as_str(), "cal" | "dinlet" | "oynat")) => spotify(&s, Some(SPOTIFY))?,
        None => return None,
    };
    let app = match steps.first()? {
        Quick::Seek { app, .. } => *app,
        _ => return None,
    };
    let mut out = Vec::new();
    if inside.app != Some(app) || s.app.is_some() {
        out.push(open(app)?);
    }
    out.extend(steps);
    Some(out)
}

fn spotify(s: &Said, inside: Option<&str>) -> Option<Vec<Quick>> {
    let (raw, f) = (&s.raw, &s.f);
    let has = |l: &[&str]| s.verbs.iter().any(|v| l.contains(&v.as_str()));
    let named = s.app.is_some();
    if raw.is_empty() {
        return None;
    }
    let line = f.join(" ");
    if ["begenilen sarki", "begendigim sarki", "begendigim muzik", "begendiklerim"].iter().any(|x| line.contains(x)) {
        return has(PLAY).then(|| vec![seek(SPOTIFY, "liked", "", "")]);
    }
    // "Spotify'dan müzik aç"
    if named && has(PLAY) && f.iter().all(|w| matches!(w.as_str(), "muzik" | "sarki" | "bir" | "seyler" | "sey" | "biraz" | "birkac" | "guzel")) {
        return Some(vec![seek(SPOTIFY, "resume", "", "")]);
    }
    if f.iter().any(|w| NO_NAME.contains(&w.as_str())) {
        return None;
    }
    // two steps in one breath ("Spotify'ı aç Tarkan'ın …"): they are cut first
    if f.iter().any(|w| crate::parts::verb_stem(w).is_some_and(|v| ["ac", "gir", "git", "ara", "tikla", "kapat", "cal", "oynat", "bas", "yaz"].contains(&v))) {
        return None;
    }
    // whose: "Tarkan'ın …", "uzinin en …"
    let of = (0..f.len()).find(|&k| k + 1 < f.len() && (is_of(raw[k]) || (["in", "un"].iter().any(|e| f[k].ends_with(e)) && f[k].chars().count() >= 5 && f[k + 1] == "en")));
    if let Some(k) = of {
        let mut who: Vec<&str> = raw[..=k].to_vec();
        let mut last = clean(who.pop()?).to_string();
        if !is_of(raw[k]) {
            let n = last.chars().count();
            last = last.chars().take(n - 2).collect();
        }
        who.push(&last);
        let who = name_of(&who)?;
        let t: Vec<&str> = f[k + 1..].iter().map(|w| w.as_str()).collect();
        let song = t.iter().any(|w| is_song(w) || w.starts_with("hit"));
        let find = seek(SPOTIFY, "find", who.clone(), "");
        if ["sayfa", "profil", "kanal"].iter().any(|p| t.last().is_some_and(|w| w.starts_with(p))) && t.len() == 1 {
            return Some(vec![find, seek(SPOTIFY, "page", who, "")]);
        }
        // the newest one, the second one …: the agent, on that artist's page
        if t.iter().any(|w| ["son", "yeni", "eski", "ikinci", "ucuncu", "uzun", "kisa"].contains(w)) {
            return None;
        }
        if song && (has(PLAY) || has(FIND)) {
            let most = t.contains(&"en") && t.iter().any(|w| ["dinlenen", "calinan", "oynatilan", "calan", "dinlenilen"].contains(w));
            let hit = t.iter().any(|w| ["populer", "sevilen", "meshur", "unlu", "bilinen", "begenilen", "iyi", "guzel", "tutulan"].contains(w) || w.starts_with("hit"));
            if most || hit {
                return Some(vec![find, seek(SPOTIFY, if most { "top" } else { "hit" }, who, "")]);
            }
            if t.len() == 1 && (t[0].starts_with("sarkilar") || t[0].starts_with("parcalar") || t[0].starts_with("muzikler")) {
                return Some(vec![find, seek(SPOTIFY, "play", who, "artist")]);
            }
        }
        if t.len() == 1 && song {
            // "Tarkan'ın şarkısını aç": one of them
            return has(PLAY).then(|| vec![find, seek(SPOTIFY, "hit", who, "")]);
        }
        let title = bare_title(&raw[k + 1..], &f[k + 1..])?;
        return has(PLAY).then(|| both(&who, &title.0, title.1));
    }
    if let Some(k) = (0..f.len()).find(|&k| k + 1 < f.len() && is_from(raw[k])) {
        let who = name_of(&raw[..=k])?;
        if f[k + 1..].iter().all(|w| is_song(w) || w == "bir") {
            return has(PLAY).then(|| vec![seek(SPOTIFY, "find", who.clone(), ""), seek(SPOTIFY, "play", who, "artist")]);
        }
        let title = bare_title(&raw[k + 1..], &f[k + 1..])?;
        return has(PLAY).then(|| both(&who, &title.0, title.1));
    }
    let (title, kind) = bare_title(raw, f)?;
    if s.verbs.iter().all(|v| FIND.contains(&v.as_str())) {
        return named.then(|| vec![seek(SPOTIFY, "find", title, "")]);
    }
    // in Spotify, not named: "Discord'u aç" is no song
    let sure = named || !kind.is_empty() || s.verbs.iter().any(|v| matches!(v.as_str(), "cal" | "dinlet"));
    (has(PLAY) && sure && (named || inside == Some(SPOTIFY))).then(|| vec![seek(SPOTIFY, "find", title.clone(), ""), seek(SPOTIFY, "play", title, kind)])
}

/// Search for both, play the one.
fn both(who: &str, title: &str, kind: &'static str) -> Vec<Quick> {
    let q = format!("{who} {title}");
    vec![seek(SPOTIFY, "find", q.clone(), ""), seek(SPOTIFY, "play", q, if kind.is_empty() { "track" } else { kind })]
}

/// "Kuzu Kuzu şarkısını" → ("Kuzu Kuzu", "track").
fn bare_title(raw: &[&str], f: &[String]) -> Option<(String, &'static str)> {
    let mut n = raw.len().min(f.len());
    let mut kind = "";
    if n >= 2 {
        let w = f[n - 1].as_str();
        kind = if ["sarkisini", "sarkisi", "parcasini", "parcasi", "sarkisina"].contains(&w) {
            "track"
        } else if w.starts_with("album") {
            "album"
        } else if w.starts_with("playlist") || (w.starts_with("listesi") && f[n - 2] == "calma") {
            "playlist"
        } else {
            ""
        };
        if !kind.is_empty() {
            n -= 1;
            if kind == "playlist" && f[n - 1] == "calma" {
                n -= 1;
            }
        }
    }
    // "adlı", "isimli"
    while n > 1 && matches!(f[n - 1].as_str(), "adli" | "isimli" | "diye" | "olan") {
        n -= 1;
    }
    if n == 0 || f[..n].iter().any(|w| is_song(w)) && n == 1 {
        return None;
    }
    Some((name_of(&raw[..n])?, kind))
}

fn discord(s: &Said, inside: Option<&str>) -> Option<Vec<Quick>> {
    let (raw, f) = (&s.raw, &s.f);
    let has = |l: &[&str]| s.verbs.iter().any(|v| l.contains(&v.as_str()));
    let n = f.len();
    if n == 0 || f.iter().any(|w| w.starts_with("ses") || matches!(w.as_str(), "arama" | "yayin" | "yayini" | "sagir" | "mikrofon")) && !s.verbs.iter().any(|v| WRITE.contains(&v.as_str())) {
        return None;
    }
    // "Volkan'a … yaz"
    if s.verbs.first().is_some_and(|v| WRITE.contains(&v.as_str())) {
        let k = (0..n.min(4)).find(|&k| is_to(raw[k]))?;
        let who = name_of(&raw[..=k])?;
        let (mut a, mut b) = (k + 1, n);
        // "… 'a de ki DC gelsene", "… 'a şunu yaz: …"
        if a + 1 < b && f[a] == "de" && f[a + 1] == "ki" {
            a += 2;
        }
        while a < b && matches!(f[a].as_str(), "mesaj" | "mesaji" | "sunu" | "soyle" | "bir") && b - a > 1 {
            a += 1;
        }
        while b > a && matches!(f[b - 1].as_str(), "diye" | "mesaji" | "mesaj" | "mesajini" | "yazip") {
            b -= 1;
        }
        let dm = seek(DISCORD, "dm", who.clone(), "");
        let text = raw[a..b].join(" ");
        let text = text.trim_matches(|c: char| "\"“”':, ".contains(c)).to_string();
        // a picture, a file, a link that is somewhere on the screen: not words to type
        if f[a..b].iter().any(|w| ["resmi", "resim", "gorsel", "gorseli", "goruntu", "goruntusu", "goruntusunu", "fotograf", "fotografi", "dosya", "dosyasini", "dosyayi", "link", "linki", "video", "videoyu", "bunu", "emoji", "gif"].contains(&w.as_str())) {
            return None;
        }
        return Some(if text.is_empty() { vec![dm] } else { vec![dm, seek(DISCORD, "write", who, text)] });
    }
    if !has(GO) {
        return None;
    }
    let last = f[n - 1].as_str();
    let name = |m: usize| if m == 0 { None } else { name_of(&raw[..m]) };
    if last.starts_with("sunucu") {
        return Some(vec![seek(DISCORD, "server", name(n - 1)?, "")]);
    }
    if matches!(last, "kanalina" | "kanalini") {
        return Some(vec![seek(DISCORD, "channel", name(n - 1)?, "")]);
    }
    let talk = |w: &str| ["mesaj", "dm", "sohbet", "konusma", "ozel"].iter().any(|t| w.starts_with(t));
    if talk(last) && n >= 2 {
        let k = (0..n - 1).rev().find(|&k| is_of(raw[k]) || is_to(raw[k]))?;
        return Some(vec![seek(DISCORD, "dm", name(k + 1)?, "")]);
    }
    // "Discord'dan Volkan'a gir"
    if s.app.is_some() && inside.is_none_or(|_| true) && n <= 3 && is_to(raw[n - 1]) && s.verbs.iter().any(|v| matches!(v.as_str(), "gir" | "git" | "gec")) {
        return Some(vec![seek(DISCORD, "dm", name(n)?, "")]);
    }
    None
}

/// What an unfinished clause already asks for: "Spotify'da Tarkan'ın en …" is a search for Tarkan,
/// whatever comes. The same steps the whole sentence will have, or nothing.
pub(crate) fn ahead(clause: &str, inside: In, open: &dyn Fn(&str) -> Option<Quick>) -> Vec<Quick> {
    let clause = joined(clause);
    let raw: Vec<&str> = clause.split_whitespace().collect();
    let f: Vec<String> = raw.iter().map(|w| fold(clean(w))).collect();
    let next = |k: usize| f.get(k + 1).map(|w| w.as_str()).unwrap_or("");
    let at = f.iter().take(9).position(|w| place(w).is_some());
    let app = at.and_then(|i| place(&f[i])).or(inside.app);
    let from = at.map(|i| i + 1).unwrap_or(0);
    match app {
        Some(SPOTIFY) => {
            if let Some(k) = (from..raw.len()).find(|&k| (is_of(raw[k]) || (["in", "un"].iter().any(|e| f[k].ends_with(e)) && f[k].chars().count() >= 5)) && next(k) == "en" && k + 2 < raw.len()) {
                let whole = format!("{} en çok dinlenen şarkısını aç", raw[..=k].join(" "));
                if let Some(mut v) = plan(&whole, inside, open) {
                    v.pop();
                    return v;
                }
            }
            // it is named as the place, and there is more
            match at {
                Some(i) if raw.len() >= i + 3 => open(SPOTIFY).into_iter().collect(),
                _ => vec![],
            }
        }
        Some(DISCORD) if at.is_some() => match (from..raw.len().min(from + 4)).find(|&k| is_to(raw[k]) && k + 1 < raw.len()) {
            Some(k) => plan(&format!("{} mesaj yaz", raw[..=k].join(" ")), inside, open).unwrap_or_default(),
            None => vec![],
        },
        _ => vec![],
    }
}

// ── what the screen says ────────────────────────────────────────────────────────────────────

fn tight(s: &str) -> String {
    fold(s).chars().filter(|c| c.is_alphanumeric()).collect()
}

fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut prev = std::mem::replace(&mut row[0], i + 1);
        for j in 0..b.len() {
            let t = row[j + 1];
            row[j + 1] = (prev + (x != b[j]) as usize).min(t + 1).min(row[j] + 1);
            prev = t;
        }
    }
    row[b.len()]
}

/// The same name, give or take a letter the recognizer heard differently.
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (tight(a), tight(b));
    let n = b.chars().count();
    !a.is_empty() && n > 0 && (a == b || (n >= 5 && lev(&a, &b) <= n / 5))
}

fn percent(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 3;
            }
            (b'+', _) => {
                out.push(b' ');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Artist,
    Track,
    Album,
    Playlist,
}

#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub name: String,
    pub kind: Kind,
    /// its link
    pub id: u32,
    /// its play button
    pub play: Option<u32>,
    /// it is the one that plays now
    pub playing: bool,
    /// whose it is (songs)
    pub by: Vec<String>,
    y: i32,
}

/// One song on an artist's page.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub song: String,
    pub play: u32,
    pub playing: bool,
    pub plays: u64,
    y: i32,
}

/// Spotify's window as its elements tell it.
pub(crate) struct Page<'a> {
    els: Vec<&'a El>,
    /// a line of small print
    u: i32,
}

const PLAY_ONE: [&str; 2] = ["Çal: ", "Play "];
const STOP_ONE: [&str; 2] = ["Duraklat: ", "Pause "];

impl<'a> Page<'a> {
    pub fn new(els: &'a [El], win: Rect) -> Self {
        let mut own: Vec<&El> = els.iter().filter(|e| e.role != "icon" && win.contains(e.center().0, e.center().1)).collect();
        // the player at the bottom has the running song's names: no results
        let bar = own.iter().filter(|e| e.role == "button" && matches!(fold(&e.name).as_str(), "onceki" | "previous")).map(|e| e.bbox.1).max();
        let mut h: Vec<i32> = own.iter().filter(|e| e.role == "link" || e.role == "hyperlink").map(|e| e.bbox.3 - e.bbox.1).filter(|h| *h >= 8).collect();
        h.sort_unstable();
        let u = h.first().copied().unwrap_or(20).clamp(10, 44);
        if let Some(b) = bar.filter(|b| *b > win.y + win.h / 2) {
            own.retain(|e| e.center().1 < b - u);
        }
        Page { els: own, u }
    }

    /// The field "Ne çalmak istiyorsun?".
    pub fn search_box(&self) -> Option<&'a El> {
        let field = |e: &&&El| matches!(e.role.as_str(), "combobox" | "edit" | "searchbox");
        let named = |e: &&&El| {
            let n = fold(&e.name);
            n.contains("calmak istiyorsun") || n.contains("want to play") || n.contains("dinlemek istiyorsun") || n == "ara" || n == "search"
        };
        self.els.iter().filter(field).find(named).copied()
    }

    /// The results on the screen are for `q`.
    pub fn results_for(&self, q: &str) -> bool {
        let q = tight(q);
        let linked = self.els.iter().any(|e| {
            e.value.split_once("/search/").is_some_and(|(_, r)| {
                let mut p = r.split(['/', '?', '#']);
                tight(&percent(p.next().unwrap_or(""))) == q
            })
        });
        linked && !self.hits().is_empty()
    }

    fn row(&self, a: &El, b: &El, k: i32) -> bool {
        (a.center().1 - b.center().1).abs() <= self.u * k / 2
    }

    /// Artists, songs, albums and lists among the results, in reading order.
    pub fn hits(&self) -> Vec<Hit> {
        let kind = |e: &El| {
            if e.role != "link" && e.role != "hyperlink" {
                return None;
            }
            [("/artist/", Kind::Artist), ("/track/", Kind::Track), ("/album/", Kind::Album), ("/playlist/", Kind::Playlist)].iter().find(|(p, _)| e.value.contains(p)).map(|(_, k)| *k)
        };
        let links: Vec<(&El, Kind)> = self.els.iter().filter(|e| !e.name.trim().is_empty()).filter_map(|e| Some((*e, kind(e)?))).collect();
        let button = |e: &&&El| e.role == "button";
        let mut out: Vec<Hit> = Vec::new();
        for (l, k) in &links {
            // the names under a song's title
            let over = |t: &El| {
                let d = l.center().1 - t.center().1;
                d > 0 && d <= self.u * 2 && (l.bbox.0 - t.bbox.0).abs() <= self.u * 12
            };
            if *k == Kind::Artist && links.iter().any(|(t, k)| matches!(k, Kind::Track | Kind::Album) && over(t)) {
                continue;
            }
            let by = if *k == Kind::Track {
                links.iter().filter(|(a, k)| *k == Kind::Artist && (0..=self.u * 2).contains(&(a.center().1 - l.center().1)) && (a.bbox.0 - l.bbox.0).abs() <= self.u * 14).map(|(a, _)| a.name.clone()).collect()
            } else {
                vec![]
            };
            let own = |p: &[&str]| {
                let near = |e: &&&El| p.iter().any(|p| e.name.strip_prefix(p).is_some_and(|n| tight(n) == tight(&l.name))) && (e.center().1 - l.center().1).abs() <= self.u * 6;
                self.els.iter().filter(button).filter(near).min_by_key(|e| (e.center().1 - l.center().1).abs() * 4 + (e.center().0 - l.center().0).abs()).map(|e| e.id)
            };
            let bare = |names: &[&str]| self.els.iter().filter(button).find(|e| names.contains(&fold(&e.name).as_str()) && self.row(e, l, 4) && e.bbox.0 > l.bbox.0).map(|e| e.id);
            let stop = own(&STOP_ONE).or_else(|| bare(&["duraklat", "pause"]));
            out.push(Hit { name: l.name.trim().to_string(), kind: *k, id: l.id, play: own(&PLAY_ONE).or_else(|| bare(&["cal", "play"])), playing: stop.is_some(), by, y: l.center().1 });
        }
        out.sort_by_key(|h| h.y);
        out
    }

    /// The artist's name on a search's results: the top one, or one that is written like it.
    pub fn artist(&self, name: &str) -> Option<Hit> {
        let a: Vec<Hit> = self.hits().into_iter().filter(|h| h.kind == Kind::Artist).collect();
        a.iter().find(|h| tight(&h.name) == tight(name)).or_else(|| a.iter().find(|h| alike(&h.name, name))).cloned()
    }

    /// What "X çal" means among the results. `kind`: said with it ("albümünü"), or "".
    pub fn best(&self, q: &str, kind: &str) -> Option<Hit> {
        let want: Vec<String> = fold(q).replace('\'', " ").split_whitespace().map(String::from).collect();
        let words = |s: &str| -> Vec<String> { fold(s).replace(['\'', '-', '(', ')', '.', ',', '&'], " ").split_whitespace().map(String::from).collect() };
        let score = |h: &Hit| -> i32 {
            let fits = match kind {
                "artist" => h.kind == Kind::Artist,
                "track" => h.kind == Kind::Track,
                "album" => h.kind == Kind::Album,
                "playlist" => h.kind == Kind::Playlist,
                _ => true,
            };
            if !fits {
                return 0;
            }
            if tight(&h.name) == tight(q) {
                return 100;
            }
            let n = words(&h.name);
            if n.is_empty() {
                return 0;
            }
            let in_name = want.iter().filter(|w| n.contains(w)).count();
            let by: Vec<String> = h.by.iter().flat_map(|b| words(b)).collect();
            let all = want.iter().all(|w| n.contains(w) || by.contains(w));
            if h.kind == Kind::Track && all && in_name > 0 {
                // "Tarkan Şımarık": every word of the title was said → that one; a remix has more
                return if n.iter().all(|w| want.contains(w)) { 98 } else { 90 };
            }
            if want.iter().all(|w| n.contains(w)) {
                return 84;
            }
            if alike(&h.name, q) {
                return 80;
            }
            0
        };
        let v = self.hits();
        let top = v.iter().map(score).max().filter(|s| *s >= 80)?;
        v.iter().find(|h| score(h) == top).cloned()
    }

    /// The songs on an artist's page.
    pub fn songs(&self) -> Vec<Row> {
        let mut out: Vec<Row> = Vec::new();
        for e in self.els.iter().filter(|e| e.role == "button") {
            let n = e.name.trim();
            let (inner, playing) = if let Some(x) = n.strip_suffix(" parçasını çal") {
                (x, false)
            } else if let Some(x) = n.strip_suffix(" parçasını duraklat") {
                (x, true)
            } else if let Some(x) = n.strip_prefix("Play ").filter(|x| x.contains(" by ")) {
                (x, false)
            } else if let Some(x) = n.strip_prefix("Pause ").filter(|x| x.contains(" by ")) {
                (x, true)
            } else {
                continue;
            };
            let song = if n.starts_with("Play ") || n.starts_with("Pause ") {
                inner.rsplit_once(" by ").map(|x| x.0)
            } else {
                ["'den ", "'dan ", "'ten ", "'tan ", "’den ", "’dan ", "’ten ", "’tan "].iter().filter_map(|s| inner.find(s).map(|i| (i, s.len()))).min().map(|(i, l)| &inner[i + l..])
            };
            let y = e.center().1;
            // "108.916.240" in the same row
            let plays = self
                .els
                .iter()
                .filter(|x| (x.center().1 - y).abs() <= self.u / 2 && x.bbox.0 > e.bbox.2)
                .filter_map(|x| {
                    let t = x.name.trim();
                    let d: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
                    (d.len() >= 3 && t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' ' | '\u{a0}'))).then(|| d.parse::<u64>().ok())?
                })
                .max()
                .unwrap_or(0);
            out.push(Row { song: song.unwrap_or(inner).trim().to_string(), play: e.id, playing, plays, y });
        }
        out.sort_by_key(|r| r.y);
        out
    }

    /// "Çal: Beğenilen Şarkılar" and the like: a button that plays `name`, wherever it is.
    pub fn plays(&self, name: &str) -> Option<&'a El> {
        self.els.iter().filter(|e| e.role == "button").find(|e| PLAY_ONE.iter().any(|p| e.name.strip_prefix(p).is_some_and(|n| tight(n) == tight(name)))).copied()
    }
}

/// The one "en çok dinlenen" means: the highest count; without counts the first.
pub(crate) fn most_played(rows: &[Row]) -> Option<&Row> {
    let top = rows.iter().map(|r| r.plays).max()?;
    rows.iter().find(|r| r.plays == top)
}

/// Is that the title of this chat / server / channel? "@volkan - Discord", "genel | Sunucu - Discord".
pub(crate) fn title_is(title: &str, what: &str, name: &str) -> bool {
    let t = title.trim_start_matches(|c: char| c == '(' || c == ')' || c == '•' || c.is_ascii_digit() || c.is_whitespace());
    let Some(t) = t.strip_suffix(" - Discord").or_else(|| t.rsplit_once(" - ").map(|x| x.0)) else { return false };
    let part = match what {
        "dm" => match t.strip_prefix('@') {
            Some(p) => p,
            None => return false,
        },
        "server" => match t.rsplit_once(" | ") {
            Some((_, s)) => s,
            None => return false,
        },
        _ => match t.rsplit_once(" | ") {
            Some((c, _)) => c,
            None => return false,
        },
    };
    let (p, n) = (tight(part), tight(name));
    let k = n.chars().count();
    if k < 2 {
        return false;
    }
    let head: String = p.chars().take(k).collect();
    p == n || (k >= 3 && p.contains(&n)) || (k >= 5 && lev(&head, &n) <= k / 5)
}

impl Engine {
    async fn seek_els(&self) -> (std::sync::Arc<crate::observe::Observation>, Rect, String) {
        let o = self.quick_obs().await;
        let w = o.snap.windows.iter().find(|w| w.foreground).cloned().unwrap_or_default();
        (o, w.rect, w.title)
    }

    /// One step inside an app ([`Quick::Seek`]).
    pub(crate) async fn quick_seek(&self, app: &str, what: &str, name: &str, text: &str) -> Result<(), QErr> {
        if !self.wait_front(app, 7000).await {
            return Err(if self.control.should_abort() { QErr::Stopped } else { QErr::NotFound(app.to_string()) });
        }
        if self.front_now().await.and_then(|w| app_of(&w.process)) != Some(match app {
            SPOTIFY => SPOTIFY,
            _ => DISCORD,
        }) {
            return Err(QErr::NotFound(format!("the window of {app}")));
        }
        let t0 = Instant::now();
        let r = match (app, what) {
            (SPOTIFY, "find") => self.spotify_find(name).await,
            (SPOTIFY, "top" | "hit" | "page") => self.spotify_artist(name, what).await,
            (SPOTIFY, "play") => self.spotify_play(name, text).await,
            (SPOTIFY, _) => self.spotify_library(what).await,
            (DISCORD, "write") => self.discord_write(name, text).await,
            (DISCORD, _) => self.discord_go(what, name).await,
            _ => Err(QErr::Failed("not a place I know".into())),
        };
        log::info!("seek: {app} {what} {name:?} → {} after {} ms", if r.is_ok() { "done" } else { "not done" }, t0.elapsed().as_millis());
        r
    }

    fn stopped(&self) -> Result<(), QErr> {
        if self.control.should_abort() { Err(QErr::Stopped) } else { Ok(()) }
    }

    async fn spotify_find(&self, name: &str) -> Result<(), QErr> {
        let t0 = Instant::now();
        let mut typed: Option<Instant> = None;
        let mut tries = 0;
        loop {
            self.stopped()?;
            let (o, r, _) = self.seek_els().await;
            let page = Page::new(&o.snap.elements, r);
            if page.results_for(name) {
                return Ok(());
            }
            // typed, and nothing came: a window that was still empty swallows it
            let again = typed.is_none_or(|t| t.elapsed() > Duration::from_millis(2300)) && tries < 2;
            if let Some(b) = page.search_box().filter(|_| again) {
                let act = json!({"type": "type", "id": b.id, "text": name, "clear": true, "enter": true});
                match self.q_act_as(act, Some(o.clone()), true).await {
                    Ok(()) => {}
                    Err(QErr::Stopped) => return Err(QErr::Stopped),
                    Err(e) => log::info!("seek: typing did not work: {e:?}"),
                }
                tries += 1;
                typed = Some(Instant::now());
            }
            if t0.elapsed() > Duration::from_millis(if typed.is_some() { 6500 } else { 5000 }) {
                return Err(QErr::NotFound(format!("results for {name}")));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the song that was clicked plays: its name is in the window's title.
    async fn spotify_plays(&self, song: &str, before: &str) -> bool {
        let end = Instant::now() + Duration::from_millis(1900);
        let s = tight(song.split(" - ").next().unwrap_or(song));
        while Instant::now() < end && !self.control.should_abort() {
            if let Some(w) = self.front_now().await {
                let other = w.title != before && !fold(&w.title).starts_with("spotify");
                if other || (!s.is_empty() && tight(&w.title).contains(&s)) {
                    *self.sought.lock() = Some(w.title.replace(" - ", " – "));
                    return true;
                }
            }
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
        false
    }

    /// Click a play button and see that it plays; once more when it did not take the click.
    async fn spotify_click(&self, song: &str, id: u32) -> Result<(), QErr> {
        let mut id = Some(id);
        for again in [false, true] {
            let (o, r, title) = self.seek_els().await;
            let Some(b) = id.and_then(|i| o.snap.by_id(i as i64)) else { break };
            // the second time like a person: a double click on the song's row
            let row = Some(b).filter(|_| again).and_then(|b| {
                let (y, half) = (b.center().1, (b.bbox.3 - b.bbox.1).max(16));
                o.snap.elements.iter().find(|e| e.role == "dataitem" && (e.center().1 - y).abs() <= half && e.bbox.0 > b.bbox.2 && r.contains(e.center().0, y) && tight(&e.name).starts_with(&tight(song)))
            });
            let act = match row {
                Some(e) => json!({"type": "click", "id": e.id, "count": 2}),
                None => json!({"type": "click", "id": b.id}),
            };
            self.q_act_as(act, Some(o.clone()), true).await?;
            if self.spotify_plays(song, &title).await {
                return Ok(());
            }
            self.stopped()?;
            // (it may play without saying so in its title)
            let (o, r, _) = self.seek_els().await;
            let page = Page::new(&o.snap.elements, r);
            if page.songs().iter().any(|r| r.playing && r.song == song) || page.hits().iter().any(|h| h.playing && h.name == song) {
                return Ok(());
            }
            id = page.songs().iter().find(|r| r.song == song).map(|r| r.play).or_else(|| page.hits().iter().find(|h| h.name == song).and_then(|h| h.play));
        }
        Err(QErr::Failed(format!("“{song}” did not start")))
    }

    async fn spotify_artist(&self, name: &str, what: &str) -> Result<(), QErr> {
        // his page: from the results, unless it is open
        let t0 = Instant::now();
        let mut went: Option<Instant> = None;
        let mut last: Vec<Row> = Vec::new();
        loop {
            self.stopped()?;
            let (o, r, _) = self.seek_els().await;
            let page = Page::new(&o.snap.elements, r);
            let found = page.results_for(name) || !page.hits().is_empty();
            let songs = page.songs();
            if went.is_none() {
                if let Some(a) = page.artist(name).filter(|_| found && songs.is_empty()) {
                    self.q_act_as(json!({"type": "click", "id": a.id}), Some(o.clone()), true).await?;
                    went = Some(Instant::now());
                    continue;
                }
            } else {
                if what == "page" && !songs.is_empty() {
                    return Ok(());
                }
                // the list stands: the same twice, with its counts
                if songs.len() >= 3 && songs.iter().map(|r| (&r.song, r.plays)).eq(last.iter().map(|r| (&r.song, r.plays))) && (what == "hit" || songs.iter().all(|r| r.plays > 0) || went.is_some_and(|t| t.elapsed() > Duration::from_millis(1500))) {
                    let pick = if what == "top" { most_played(&songs) } else { songs.first() }.cloned();
                    let Some(pick) = pick else { return Err(QErr::NotFound(format!("songs of {name}"))) };
                    log::info!("seek: {:?}", songs.iter().map(|r| format!("{} {}", r.song, r.plays)).collect::<Vec<_>>());
                    if pick.playing {
                        *self.sought.lock() = Some(format!("{name} – {}", pick.song));
                        return Ok(());
                    }
                    return self.spotify_pick(&pick).await;
                }
                last = songs;
            }
            let limit = if went.is_some() { 6000 } else { 3000 };
            if went.unwrap_or(t0).elapsed() > Duration::from_millis(limit) {
                return Err(QErr::NotFound(format!("{} of {name}", if went.is_some() { "the songs" } else { "the page" })));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn spotify_pick(&self, row: &Row) -> Result<(), QErr> {
        // (ids belong to one reading of the screen)
        let (o, r, _) = self.seek_els().await;
        let id = Page::new(&o.snap.elements, r).songs().iter().find(|x| x.song == row.song).map(|x| x.play).unwrap_or(row.play);
        self.spotify_click(&row.song, id).await
    }

    async fn spotify_play(&self, name: &str, kind: &str) -> Result<(), QErr> {
        let t0 = Instant::now();
        loop {
            self.stopped()?;
            let (o, r, _) = self.seek_els().await;
            let page = Page::new(&o.snap.elements, r);
            if let Some(h) = page.best(name, kind) {
                if h.playing {
                    *self.sought.lock() = Some(h.name.clone());
                    return Ok(());
                }
                if let Some(id) = h.play {
                    return self.spotify_click(&h.name, id).await;
                }
            }
            if t0.elapsed() > Duration::from_millis(1500) {
                return Err(QErr::NotFound(format!("{name} among the results")));
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }

    /// The liked songs; "müzik aç": what was played last.
    async fn spotify_library(&self, what: &str) -> Result<(), QErr> {
        let t0 = Instant::now();
        loop {
            self.stopped()?;
            let (o, r, title) = self.seek_els().await;
            let button = |names: &[&str]| {
                o.snap.elements.iter().filter(|e| e.role == "button" && r.contains(e.center().0, e.center().1) && names.contains(&fold(&e.name).as_str())).max_by_key(|e| e.center().1).map(|e| e.id)
            };
            if what == "resume" {
                if button(&["duraklat", "pause"]).is_some() {
                    return Ok(());
                }
                if let Some(id) = button(&["cal", "play"]) {
                    self.q_act_as(json!({"type": "click", "id": id}), Some(o.clone()), true).await?;
                    return if self.spotify_plays("", &title).await { Ok(()) } else { Err(QErr::Failed("it did not start".into())) };
                }
            } else {
                let page = Page::new(&o.snap.elements, r);
                if let Some(b) = page.plays("Beğenilen Şarkılar").or_else(|| page.plays("Liked Songs")) {
                    self.q_act_as(json!({"type": "click", "id": b.id}), Some(o.clone()), true).await?;
                    return if self.spotify_plays("", &title).await { Ok(()) } else { Err(QErr::Failed("it did not start".into())) };
                }
            }
            if t0.elapsed() > Duration::from_millis(2500) {
                return Err(QErr::NotFound(what.to_string()));
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }

    /// A person, a server, a channel in Discord: its quick switcher. Whether it is the right one is
    /// read in the window's title.
    async fn discord_go(&self, what: &str, name: &str) -> Result<(), QErr> {
        let title = |w: Option<phase_types::WindowInfo>| w.map(|w| w.title).unwrap_or_default();
        let before = title(self.front_now().await);
        if title_is(&before, what, name) {
            return Ok(());
        }
        // its window has just come up: the keys would go nowhere
        self.wait_content(3000).await;
        self.q_act_as(json!({"type": "key", "keys": "ctrl+k"}), None, true).await?;
        let sign = match what {
            "dm" => "@",
            "server" => "*",
            _ => "#",
        };
        tokio::time::sleep(Duration::from_millis(130)).await;
        self.q_act_as(json!({"type": "type", "text": format!("{sign}{name}")}), None, true).await?;
        self.calm(150, 700).await;
        self.stopped()?;
        self.q_act_as(json!({"type": "key", "keys": "enter"}), None, true).await?;
        let end = Instant::now() + Duration::from_millis(1700);
        while Instant::now() < end {
            self.stopped()?;
            let now = title(self.front_now().await);
            if title_is(&now, what, name) {
                return Ok(());
            }
            if now != before && !now.trim().is_empty() && Instant::now() + Duration::from_millis(900) > end {
                return Err(QErr::Failed(format!("another one came up: {now}")));
            }
            tokio::time::sleep(Duration::from_millis(45)).await;
        }
        // nobody of that name: the switcher goes away again
        self.q_act_as(json!({"type": "key", "keys": "escape"}), None, true).await?;
        Err(QErr::NotFound(format!("{name} in Discord")))
    }

    /// Only into the chat with that person, and only into an empty message box.
    async fn discord_write(&self, name: &str, text: &str) -> Result<(), QErr> {
        let t0 = Instant::now();
        loop {
            self.stopped()?;
            let (o, r, title) = self.seek_els().await;
            if !title_is(&title, "dm", name) {
                return Err(QErr::Failed(format!("the chat in front is not {name}'s: {title}")));
            }
            let field = o.snap.elements.iter().find(|e| {
                let n = fold(&e.name);
                e.role == "edit" && r.contains(e.center().0, e.center().1) && (n.contains("mesaj gonder") || n.starts_with("message @"))
            });
            if let Some(b) = field {
                if !b.value.trim().is_empty() && !fold(&b.value).contains("mesaj gonder") {
                    return Err(QErr::Failed("there is a draft in the message box".into()));
                }
                return self.q_act_as(json!({"type": "type", "id": b.id, "text": text, "enter": true}), Some(o.clone()), true).await;
            }
            if t0.elapsed() > Duration::from_millis(1800) {
                return Err(QErr::NotFound("the message box".into()));
            }
            tokio::time::sleep(Duration::from_millis(70)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(app: &str) -> Option<Quick> {
        let n = if app == SPOTIFY { "Spotify" } else { "Discord" };
        Some(Quick::App { label: n.into(), en: n.into(), search: n.into(), hint: app.into() })
    }
    fn show(v: &[Quick]) -> String {
        v.iter()
            .map(|q| match q {
                Quick::App { label, .. } => format!("[{label}]"),
                Quick::Seek { what, name, text, .. } if text.is_empty() => format!("{what} {name}").trim().to_string(),
                Quick::Seek { what, name, text, .. } => format!("{what} {name}: {text}"),
                q => format!("{q:?}"),
            })
            .collect::<Vec<_>>()
            .join(" → ")
    }
    fn p(t: &str, app: Option<&'static str>) -> String {
        plan(t, In { app }, &open).map(|v| show(&v)).unwrap_or("agent".into())
    }

    #[test]
    fn songs() {
        let s = |t: &str| p(t, None);
        // two ways to say it
        assert_eq!(s("spotify'da Tarkan'ın en çok dinlenen şarkısını aç"), "[Spotify] → find Tarkan → top Tarkan");
        assert_eq!(s("bana aşırı hızlı bir şekilde spotify'da lumi'nin en çok dinlenen şarkısını bulup aç"), "[Spotify] → find lumi → top lumi");
        assert_eq!(s("spotifyda tarkanın en çok dinlenen şarkısını aç"), "[Spotify] → find tarkan → top tarkan");
        assert_eq!(s("Spotify da Tarkan'ın en çok dinlenen şarkısını aç"), "[Spotify] → find Tarkan → top Tarkan");
        assert_eq!(s("Barış Manço'nun en popüler şarkısını Spotify'dan açar mısın"), "[Spotify] → find Barış Manço → hit Barış Manço");
        assert_eq!(s("Spotify'da Sezen Aksu'nun en sevilen şarkısını çalar mısın?"), "[Spotify] → find Sezen Aksu → hit Sezen Aksu");
        assert_eq!(s("Spotify'da Tarkan'ın Kuzu Kuzu şarkısını çal"), "[Spotify] → find Tarkan Kuzu Kuzu → play Tarkan Kuzu Kuzu: track");
        assert_eq!(s("Spotify'dan Tarkan'dan Şımarık'ı çal"), "[Spotify] → find Tarkan Şımarık → play Tarkan Şımarık: track");
        assert_eq!(s("Spotify'da Şımarık çal"), "[Spotify] → find Şımarık → play Şımarık");
        assert_eq!(s("Spotify'da Bohemian Rhapsody aç"), "[Spotify] → find Bohemian Rhapsody → play Bohemian Rhapsody");
        assert_eq!(s("Kanka Spotify'dan bir Tarkan şarkısı aç"), "[Spotify] → find Tarkan → play Tarkan: track");
        assert_eq!(s("Spotify'da Tarkan'ın şarkılarını çal"), "[Spotify] → find Tarkan → play Tarkan: artist");
        assert_eq!(s("Spotify'da Türkçe Pop 2026 çalma listesini aç"), "[Spotify] → find Türkçe Pop 2026 → play Türkçe Pop 2026: playlist");
        assert_eq!(s("Spotify'da beğenilen şarkılarımı çal"), "[Spotify] → liked");
        assert_eq!(s("Spotify'dan müzik aç"), "[Spotify] → resume");
        assert_eq!(s("Spotify'da Tarkan'ın sayfasına gir"), "[Spotify] → find Tarkan → page Tarkan");
        assert_eq!(s("Spotify'da Tarkan ara"), "[Spotify] → find Tarkan");
        assert_eq!(s("Tarkan'dan Şımarık şarkısını çal"), "[Spotify] → find Tarkan Şımarık → play Tarkan Şımarık: track");
        // what phase does not do itself
        for t in [
            "Spotify'da Tarkan'ın en son şarkısını aç", "Spotify'da ayarları aç", "Spotify'da sıradaki şarkıya geç", "Spotify'da bu şarkıyı listeme ekle", "Spotify'ı aç", "Spotify'da çalan şarkı ne", "Spotify'da sesi kıs",
            "YouTube'dan Tarkan'ın en çok dinlenen şarkısını aç", "Tarkan'ı aç", "Tarkan çal", "şarkıyı durdur", "Discord'u aç", "Spotify'da ilk şarkıyı aç", "Spotify'da Tarkan'ın ikinci şarkısını aç", "Spotify'da arama kutusuna tıkla",
        ] {
            assert_eq!(s(t), "agent", "{t}");
        }
        // Spotify is in front, or the step before has opened it
        let i = |t: &str| p(t, Some(SPOTIFY));
        assert_eq!(i("Tarkan'ın en çok dinlenen şarkısını aç"), "find Tarkan → top Tarkan");
        assert_eq!(i("Tarkan'dan Şımarık çal"), "find Tarkan Şımarık → play Tarkan Şımarık: track");
        assert_eq!(i("Discord'u aç"), "agent");
        assert_eq!(i("Notepad'i aç"), "agent");
        assert_eq!(i("Instagram'a gir"), "agent");
        assert!(only_verb("aç") && only_verb("hemen çal") && !only_verb("sesi aç"));
    }

    #[test]
    fn chats() {
        let s = |t: &str| p(t, None);
        assert_eq!(s("Discord'dan Volkan'a DC gel yaz"), "[Discord] → dm Volkan → write Volkan: DC gel");
        assert_eq!(s("Discord'da pixelay'a naber kanka de"), "[Discord] → dm pixelay → write pixelay: naber kanka");
        assert_eq!(s("Discord'dan Volkan'a de ki DC gelsene kanka ne yapıyorsun yaz"), "[Discord] → dm Volkan → write Volkan: DC gelsene kanka ne yapıyorsun");
        assert_eq!(s("Discord'da Volkan'a mesaj yaz"), "[Discord] → dm Volkan");
        assert_eq!(s("Discord'dan Volkan'ın mesajlarını aç"), "[Discord] → dm Volkan");
        assert_eq!(s("Discord'da Gezgin Dostları sunucusuna gir"), "[Discord] → server Gezgin Dostları");
        assert_eq!(s("Gezgin dostları sunucusuna gir"), "[Discord] → server Gezgin dostları");
        assert_eq!(s("Discord'da genel kanalına gir"), "[Discord] → channel genel");
        for t in [
            "Discord'da ses kanalına gir", "Discord'dan Volkan'a şu resmi gönder", "Volkan'a DC gel yaz", "Discord'da Volkan'ı ara", "Discord'u kapat", "Discord'da Volkan'ın bağlantısını kes", "Discord'dan çık", "Discord'da volkana selam yaz",
        ] {
            assert_eq!(s(t), "agent", "{t}");
        }
    }

    #[test]
    fn what_is_settled_before_the_end() {
        let a = |t: &str, app| show(&ahead(t, In { app }, &open));
        let whole = "spotify'da Tarkan'ın en çok dinlenen şarkısını aç";
        let w: Vec<&str> = whole.split(' ').collect();
        let upto = |n: usize| a(&w[..n].join(" "), None);
        assert_eq!(upto(1), "");
        assert_eq!(upto(2), "");
        assert_eq!(upto(3), "[Spotify]");
        assert_eq!(upto(4), "[Spotify] → find Tarkan");
        assert_eq!(upto(6), "[Spotify] → find Tarkan");
        assert_eq!(a("Tarkan'ın en çok", Some(SPOTIFY)), "find Tarkan");
        assert_eq!(a("spotify da tarkanın en çok", None), "[Spotify] → find tarkan");
        assert_eq!(a("Discord'dan Volkan'a DC", None), "[Discord]".to_string() + " → dm Volkan");
        assert_eq!(a("Discord'da dün neler oldu", None), "");
        assert_eq!(a("Tarkan'ın en çok", None), "");
    }

    // ── the pages as they were (transcripts of 18:12 and 19:09, coordinates × 1.5) ──

    fn el(id: u32, role: &str, name: &str, value: &str, x: i32, y: i32, w: i32, h: i32) -> El {
        let (x, y, w, h) = (x * 3 / 2, y * 3 / 2, w * 3 / 2, h * 3 / 2);
        El { id, role: role.into(), name: name.into(), value: value.into(), bbox: (x - w / 2, y - h / 2, x + w / 2, y + h / 2), enabled: true, ..Default::default() }
    }
    const WIN: Rect = Rect { x: 262, y: 64, w: 1396, h: 910 };

    fn results() -> Vec<El> {
        let u = "https://xpui.app.spotify.com/";
        let l = |id, name: &str, v: &str, x, y, w, h| el(id, "link", name, &format!("{u}{v}"), x, y, w, h);
        let b = |id, name: &str, x, y, w, h| el(id, "button", name, "", x, y, w, h);
        vec![
            el(4, "combobox", "Ne çalmak istiyorsun?", "Tarkan", 659, 65, 316, 32),
            b(5, "Ara", 517, 65, 32, 32), l(15, "Tümü", "search/Tarkan", 431, 107, 40, 21), l(16, "Şarkılar", "search/Tarkan/tracks", 480, 107, 50, 21),
            el(24, "dataitem", "Tarkan", "", 640, 163, 458, 69), l(25, "Tarkan", "intl-tr/artist/1", 510, 156, 48, 20), b(26, "Çal", 841, 163, 33, 32), b(27, "Kitaplığın'da ara", 201, 169, 21, 21),
            el(28, "combobox", "Yakın tarihli, Varsayılan liste görünümü", "Yakın tarihli", 345, 169, 65, 21), b(30, "Çal: Beğenilen Şarkılar", 207, 207, 32, 32),
            b(47, "Çal: Türkçe Pop 2026", 471, 311, 32, 32), b(48, "Çal: Tarkan Radyosu", 559, 311, 33, 32), l(54, "Türkçe Pop 2026", "playlist/3a", 452, 347, 66, 30), l(55, "Tarkan Radyosu", "playlist/3b", 541, 347, 65, 30),
            b(64, "Çal: Şımarık", 435, 420, 33, 33), l(65, "Şımarık", "intl-tr/track/9", 477, 413, 37, 15), l(68, "Tarkan", "intl-tr/artist/1", 502, 429, 30, 14),
            b(70, "Çal: Adımı Kalbine Yaz", 435, 463, 33, 32), l(71, "Adımı Kalbine Yaz", "intl-tr/track/8", 502, 456, 86, 15), l(74, "Tarkan", "intl-tr/artist/1", 502, 471, 30, 14),
            l(88, "Işıklar Meydanda Kalsın", "intl-tr/album/7", 278, 614, 90, 14), b(90, "Önceki", 608, 611, 22, 22), b(91, "Çal", 640, 611, 22, 22), l(101, "LUMI", "intl-tr/artist/2", 239, 627, 13, 12),
        ]
    }

    #[test]
    fn a_page_of_results() {
        let e = results();
        let p = Page::new(&e, WIN);
        assert_eq!(p.search_box().unwrap().id, 4);
        assert!(p.results_for("tarkan") && !p.results_for("lumi"));
        let h: Vec<String> = p.hits().iter().map(|h| format!("{:?} {} {:?}", h.kind, h.name, h.play)).collect();
        assert_eq!(h, ["Artist Tarkan Some(26)", "Playlist Türkçe Pop 2026 Some(47)", "Playlist Tarkan Radyosu Some(48)", "Track Şımarık Some(64)", "Track Adımı Kalbine Yaz Some(70)"]);
        assert_eq!(p.artist("tarkan").unwrap().id, 25);
        let best = |q: &str, k: &str| p.best(q, k).map(|h| h.name).unwrap_or_default();
        assert_eq!(best("Şımarık", ""), "Şımarık");
        assert_eq!(best("Tarkan Şımarık", "track"), "Şımarık");
        assert_eq!(best("Tarkan", ""), "Tarkan");
        assert_eq!(best("Türkçe Pop 2026", "playlist"), "Türkçe Pop 2026");
        assert_eq!(best("Tarkan Dudu", "track"), "");
        // (the player's own names are no results)
        assert_eq!(best("LUMI", ""), "");
        assert_eq!(p.plays("beğenilen şarkılar").unwrap().id, 30);
    }

    #[test]
    fn an_artists_page() {
        let mut e = vec![el(1, "button", "Önceki", "", 608, 611, 22, 22), el(2, "link", "LUMI", "https://xpui.app.spotify.com/intl-tr/artist/2", 487, 452, 16, 14)];
        for (i, (song, n)) in [("Yağmur Geç Geldi", "31.204.517"), ("Işıklar Meydanda Kalsın", "108.916.240"), ("Pencere", "6.041.388"), ("Karıncalar", "24.770.905")].iter().enumerate() {
            let (id, y) = (10 + i as u32 * 10, 445 + i as i32 * 37);
            e.push(el(id, "button", &format!("LUMI'den {song} parçasını çal"), "", 429, y, 12, 12));
            e.push(el(id + 1, "dataitem", &format!("{} LUMI'den {song} parçasını çal", i + 1), "", 429, y, 12, 36));
            e.push(el(id + 2, "dataitem", n, "", 714, y, 104, 36));
            e.push(el(id + 3, "dataitem", &format!("Beğenilen Şarkılar çalma listesine ekle 3:15 LUMI - {song} için"), "", 816, y, 81, 36));
        }
        let p = Page::new(&e, WIN);
        let s = p.songs();
        assert_eq!(s.iter().map(|r| (r.song.as_str(), r.plays)).collect::<Vec<_>>(), [("Yağmur Geç Geldi", 31204517), ("Işıklar Meydanda Kalsın", 108916240), ("Pencere", 6041388), ("Karıncalar", 24770905)]);
        assert_eq!(most_played(&s).unwrap().play, 20);
    }

    #[test]
    fn whose_chat_is_it() {
        assert!(title_is("@pixelayy - Discord", "dm", "pixelay"));
        assert!(title_is("(3) @pixelayy - Discord", "dm", "Pixelayy"));
        assert!(title_is("@qQqQQqqQQQ!!!! - Discord", "dm", "qqq"));
        assert!(!title_is("@pixelayy - Discord", "dm", "Volkan"));
        assert!(!title_is("@pixelayy - Discord", "server", "pixelay"));
        assert!(title_is("lobi😱😱 | Gezgin Dostları - Discord", "server", "gezgin dostları"));
        assert!(title_is("genel | Gezgin Dostları - Discord", "channel", "genel"));
        assert!(!title_is("genel | Volkan'ın yeri - Discord", "dm", "Volkan"));
        assert!(!title_is("Discord", "dm", "Volkan"));
    }

    // ── the whole way, on slow pages ──

    use crate::fake::{Chat, FakeDesktop, Player};
    use serde_json::Value;
    use std::sync::Arc;

    struct Out;
    impl log::Log for Out {
        fn enabled(&self, _: &log::Metadata) -> bool {
            true
        }
        fn log(&self, r: &log::Record) {
            println!("{}: {}", r.target(), r.args());
        }
        fn flush(&self) {}
    }

    fn on_desk(player: Option<Player>, chat: Option<Chat>) -> (Arc<Engine>, Arc<FakeDesktop>) {
        let _ = log::set_logger(&Out).map(|_| log::set_max_level(log::LevelFilter::Info));
        let d = std::env::temp_dir().join(format!("phase-seek-{}-{}", std::process::id(), crate::util::short_id()));
        let sm = d.join("Programs");
        std::fs::create_dir_all(&sm).unwrap();
        for n in ["Spotify", "Discord"] {
            std::fs::write(sm.join(format!("{n}.lnk")), b"x").unwrap();
        }
        let b = crate::fake::desktop();
        {
            let mut s = b.st.lock();
            s.windows = vec![("Untitled - Notepad".into(), "notepad.exe".into()), ("Spotify Premium".into(), "Spotify.exe".into()), ("@pixelayy - Discord".into(), "Discord.exe".into())];
            (s.player, s.chat) = (player, chat);
        }
        let e = Engine::new(crate::EngineOptions {
            backend: b.clone(),
            overlay: Arc::new(phase_types::NullOverlay),
            watch: Arc::new(phase_types::NullWatch),
            exe_path: "/opt/phase/phase.exe".into(),
            data_dir: d,
            ui_attached: true,
        })
        .unwrap();
        // (this computer's own Start menu is read first)
        while e.apps.lock().is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        *e.apps.lock() = Some(Arc::new(crate::quick::AppIndex::scan(&[sm])));
        (e, b)
    }

    /// Say it word by word (a word every 260 ms), then the sentence. (run_end, ms after the last word)
    async fn say(e: &Arc<Engine>, s: &str) -> (Value, u128) {
        let mut rx = e.subscribe();
        let w: Vec<&str> = s.split(' ').collect();
        for n in 2..=w.len() {
            e.handle_ui(json!({"type": "words", "task": w[..n].join(" ")})).await;
            tokio::time::sleep(Duration::from_millis(260)).await;
        }
        let t0 = Instant::now();
        // (an instant command does not wait for the recognizer's final word)
        tokio::time::sleep(Duration::from_millis(430)).await;
        // (no agent to hand over to in these tests)
        e.handle_ui(json!({"type": "run", "task": s, "connector": "none"})).await;
        loop {
            let v = tokio::time::timeout(Duration::from_secs(25), rx.recv()).await.expect("run_end").unwrap();
            if v["type"] == "run_end" {
                return (v, t0.elapsed().as_millis());
            }
        }
    }

    /// 26.8 s with 1.9.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_most_played_song() {
        let (e, b) = on_desk(Some(Player::new(700)), None);
        let (r, ms) = say(&e, "spotify'da Tarkan'ın en çok dinlenen şarkısını aç").await;
        let p = b.st.lock().player.clone().unwrap();
        println!("{ms} ms after the last word; {r}\n{:?}\n{}", p.went, b.log.lock().join(" | "));
        assert_eq!(r["status"], "done", "{r} {:?}", p.went);
        assert_eq!((p.playing.as_str(), p.went.as_slice()), ("Kuzu Kuzu", &["results".to_string(), "artist".to_string()][..]), "the highest count, not the first one");
        assert!(r["summary"].as_str().unwrap().contains("Kuzu Kuzu"), "{r}");
        assert!(ms < 3600, "{ms} ms");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_song_by_name_and_a_page_already_there() {
        let (e, b) = on_desk(Some(Player::new(400)), None);
        let (r, _) = say(&e, "Spotify'dan Tarkan'dan Şımarık çal").await;
        assert_eq!(r["status"], "done", "{r}");
        assert_eq!(b.st.lock().player.clone().unwrap().playing, "Şımarık");
        // and on from there: Spotify is in front, the rest is said without its name
        let (r, _) = say(&e, "Tarkan'ın en popüler şarkısını çal ve sesi yüzde 40 yap").await;
        let p = b.st.lock().player.clone().unwrap();
        assert_eq!(r["status"], "done", "{r} {:?}", p.went);
        assert_eq!(p.playing, "Şımarık", "the first of the list; it plays already");
        // nothing like it: the agent's (there is none here), with the results on the screen
        let (r, _) = say(&e, "Spotify'da Tarkan'ın Gül Döktüm Yollarına şarkısını çal").await;
        assert_eq!(r["status"], "error", "{r}");
        assert_eq!(b.st.lock().player.clone().unwrap().query, "Tarkan Gül Döktüm Yollarına");
    }

    /// The agent's own way through Spotify, as it was at 22:09: the view came back with an empty
    /// pane (it opened the picture, 4.7 s), then it waited 8 s for words Spotify does not have.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_agent_does_not_wait_for_nothing() {
        let (e, b) = on_desk(Some(Player::new(1100)), None);
        e.backend.focus_window("Spotify").unwrap();
        e.cli_running.store(true, std::sync::atomic::Ordering::SeqCst);
        e.external_run.store(true, std::sync::atomic::Ordering::SeqCst);
        e.file_shots.store(true, std::sync::atomic::Ordering::SeqCst);
        e.begin("Spotify'da Tarkan'ın en yeni şarkısını aç").await;
        e.walk_begin();
        let act = async |a: Value| {
            let t0 = Instant::now();
            let r = e.call_tool("act", &json!({"actions": a})).await.unwrap().0;
            (r.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n"), t0.elapsed().as_millis())
        };
        let (r, ms) = act(json!([{"type": "click", "text": "Ne çalmak istiyorsun?"}, {"type": "type", "text": "Tarkan", "enter": true}])).await;
        println!("search: {ms} ms");
        assert!(r.contains("Çal: Şımarık"), "the results, not the empty pane: {r}");
        assert!(!r.contains(".jpg") && r.contains("This list is the whole window"), "no picture to open: {r}");
        let (r, ms) = act(json!([{"type": "wait", "text": "En iyi sonuç"}])).await;
        assert!(r.contains("is not on the screen") && ms < 2600, "{ms} ms: {r}");
        let (r, ms) = act(json!([{"type": "click", "text": "Çal: Şımarık"}])).await;
        println!("click: {ms} ms");
        assert_eq!(b.st.lock().player.clone().unwrap().playing, "Şımarık", "{r}");
        // three turns: the next time it is told how it went
        assert!(e.route_hint("Spotify'da Sezen Aksu'nun en yeni şarkısını aç").is_empty());
        e.walk_end(true);
        let h = e.route_hint("Spotify'da Sezen Aksu'nun en yeni şarkısını aç");
        assert!(h.contains("Tarkan'ın en yeni") && h.contains(r#"{"enter":true,"text":"Tarkan","type":"type"}"#) && h.contains("Çal: Şımarık") && !h.contains("En iyi sonuç"), "{h}");
        assert!(e.route_hint("Spotify'da sesi kıs").is_empty());
        // … also after phase was started again
        *e.routes.lock() = None;
        assert_eq!(e.route_hint("Spotify'da Sezen Aksu'nun en yeni şarkısını aç"), h);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_message_only_to_the_right_one() {
        let chat = Chat { at: "@pixelayy".into(), known: vec!["@volkan".into(), "@pixelayy".into(), "genel | Gezgin Dostları".into()], ..Default::default() };
        let (e, b) = on_desk(None, Some(chat));
        let (r, _) = say(&e, "Discord'dan Volkan'a DC gel kanka yaz").await;
        let c = b.st.lock().chat.clone().unwrap();
        assert_eq!(r["status"], "done", "{r}");
        assert_eq!(c.sent, [("@volkan".to_string(), "DC gel kanka".to_string())]);
        assert_eq!(b.log.lock().iter().filter(|l| *l == "key ctrl+k").count(), 1, "the chat was opened while he spoke");
        // nobody of that name: nothing is written, the switcher is closed again
        let (r, _) = say(&e, "Discord'dan Sercan'a selam yaz").await;
        let c = b.st.lock().chat.clone().unwrap();
        assert_eq!(r["status"], "error", "{r}");
        assert_eq!((c.sent.len(), c.switcher.is_none(), c.draft.as_str()), (1, true, ""));
        // a draft of the user's own is not touched
        b.st.lock().chat.as_mut().unwrap().draft = "yarım kalan".into();
        let (r, _) = say(&e, "Discord'dan Volkan'a selam yaz").await;
        let c = b.st.lock().chat.clone().unwrap();
        assert_eq!((r["status"].as_str().unwrap(), c.sent.len(), c.draft.as_str()), ("error", 1, "yarım kalan"));
    }
}
