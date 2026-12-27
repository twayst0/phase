//! YouTube without the model (v1.9): "… kanalına gir", "en son videosunu aç", "ikinci videoyu aç".
//!
//! "YouTube'da Serap Özkan'ı ara, kanalına gir, en son videosunu aç ve tam
//! ekran yap" took 25 s, 16 of them in four turns of the model, for steps that look the same on
//! every channel. Opera shows UI Automation nothing of a page, so the places are found in the
//! words OCR reads, by what surrounds them:
//!
//! * the channel's card among the results: its name right above "… abone",
//! * the tab "Videolar": in one row with "Ana Sayfa" and "Shorts" / "Oynatma listeleri",
//! * a video: the line above "318 B • 4 gün önce"; the newest is the first on the Videos tab, or
//!   the first under "<name> kanalından en yeniler" among the results.
//!
//! Whether a step worked is seen by the window's title (it names the channel, then the video).
//! Anything unexpected → the agent, with what has been done so far.

use crate::quick::{fold, Quick};

pub(crate) type Bb = (i32, i32, i32, i32);
pub(crate) type Word = (String, Bb, u32);

#[derive(Debug, Clone)]
pub(crate) struct Line {
    /// folded, without apostrophes
    pub f: String,
    pub raw: String,
    pub bb: Bb,
}

impl Line {
    fn cy(&self) -> i32 {
        (self.bb.1 + self.bb.3) / 2
    }
    pub fn at(&self) -> (i32, i32) {
        ((self.bb.0 + self.bb.2) / 2, self.cy())
    }
}

pub(crate) fn lines(words: &[Word]) -> Vec<Line> {
    let mut out: Vec<(u32, Line)> = Vec::new();
    for (t, bb, n) in words {
        match out.last_mut().filter(|l| l.0 == *n) {
            Some((_, l)) => {
                l.raw.push(' ');
                l.raw.push_str(t);
                l.bb = (l.bb.0.min(bb.0), l.bb.1.min(bb.1), l.bb.2.max(bb.2), l.bb.3.max(bb.3));
            }
            None => out.push((*n, Line { f: String::new(), raw: t.clone(), bb: *bb })),
        }
    }
    out.into_iter()
        .map(|(_, mut l)| {
            l.f = fold(&l.raw).replace('\'', "");
            l
        })
        .collect()
}

/// The height of a line of small print on this page: what "near" is measured in.
fn unit(ls: &[Line]) -> i32 {
    let mut h: Vec<i32> = ls.iter().map(|l| l.bb.3 - l.bb.1).filter(|h| *h >= 6).collect();
    h.sort_unstable();
    h.get(h.len() / 2).copied().unwrap_or(14).clamp(9, 40)
}

fn lev(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let t = row[j + 1];
            row[j + 1] = (prev + (x != b[j]) as usize).min(t + 1).min(row[j] + 1);
            prev = t;
        }
    }
    row[b.len()]
}

fn tight(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// `text` begins with this name, give or take a misread letter ("Serao Özkan O").
fn names(text: &str, name: &str) -> bool {
    let (t, n) = (tight(text), tight(name));
    if n.chars().count() < 3 || t.is_empty() {
        return false;
    }
    let k = n.chars().count();
    let head: String = t.chars().take(k).collect();
    // nothing else of weight behind it: a video's title may begin with the name, too
    t.chars().count() <= k + 3 && lev(&head, &n) <= (k / 5).max(1)
}

/// "318 B • 4 gün önce", "1,2 M views • 3 days ago".
fn is_age(f: &str) -> bool {
    const UNIT: &[&str] = &["saniye", "dakika", "saat", "gun", "hafta", "ay", "yil", "second", "minute", "hour", "day", "week", "month", "year"];
    let w: Vec<&str> = f.split(' ').collect();
    w.windows(3).any(|t| {
        let n = t[0].trim_start_matches(|c: char| !c.is_ascii_digit());
        let count = (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) || t[0] == "bir";
        count && UNIT.iter().any(|u| t[1] == *u || t[1].strip_prefix(u) == Some("s")) && (t[2].starts_with("once") || t[2].starts_with("onc") || t[2] == "ago")
    })
}

/// The videos on the page in reading order: where to click (their titles).
pub(crate) fn videos(ls: &[Line]) -> Vec<Line> {
    let u = unit(ls);
    let mut out: Vec<Line> = Vec::new();
    for a in ls.iter().filter(|l| is_age(&l.f)) {
        // the title: the nearest line above that starts at the same edge
        let title = ls
            .iter()
            .filter(|t| !is_age(&t.f) && t.cy() < a.cy() - u / 3 && t.cy() >= a.cy() - u * 4 && (t.bb.0 - a.bb.0).abs() <= u * 2 && t.f.chars().count() >= 3)
            .max_by_key(|t| t.cy());
        // none was read: the middle of the picture above
        let l = title.cloned().unwrap_or_else(|| Line { f: String::new(), raw: String::new(), bb: (a.bb.0 + u * 4, a.bb.1 - u * 10, a.bb.0 + u * 8, a.bb.1 - u * 9) });
        out.push(l);
    }
    // row by row: a title of two lines stands one line lower than its neighbour's
    out.sort_by_key(|l| l.cy());
    let mut rows: Vec<Vec<Line>> = Vec::new();
    for l in out {
        match rows.last_mut().filter(|r| l.cy() - r[0].cy() <= u * 5) {
            Some(r) => r.push(l),
            None => rows.push(vec![l]),
        }
    }
    rows.into_iter()
        .flat_map(|mut r| {
            r.sort_by_key(|l| l.bb.0);
            r
        })
        .collect()
}

/// The channel's name on its card among the results.
pub(crate) fn channel(ls: &[Line], name: &str) -> Option<Line> {
    let u = unit(ls);
    let name = fold(name).replace('\'', "");
    for s in ls.iter().filter(|l| (l.f.contains("abone") || l.f.contains("subscriber")) && l.f.chars().any(|c| c.is_ascii_digit())) {
        let hit = ls
            .iter()
            .filter(|l| l.cy() < s.cy() && l.cy() >= s.cy() - u * 5 && l.bb.0 < s.bb.2 + u * 4 && l.bb.2 > s.bb.0 - u * 6 && names(&l.f, &name))
            .max_by_key(|l| l.cy());
        if let Some(l) = hit {
            return Some(l.clone());
        }
    }
    None
}

/// The tab "Videolar" of a channel's page.
pub(crate) fn tab(words: &[Word], ls: &[Line]) -> Option<(i32, i32)> {
    let u = unit(ls);
    let w: Vec<(String, Bb)> = words.iter().map(|(t, b, _)| (fold(t).replace('\'', ""), *b)).collect();
    let cy = |b: &Bb| (b.1 + b.3) / 2;
    // "Ana Sayfa" / "Home", with its neighbours on the right in the same row
    for i in 0..w.len() {
        let home = if w[i].0 == "home" {
            w[i].1
        } else if w[i].0 == "ana" && w.get(i + 1).is_some_and(|n| n.0.starts_with("sayfa")) {
            (w[i].1 .0, w[i].1 .1, w[i + 1].1 .2, w[i + 1].1 .3)
        } else {
            continue;
        };
        let row: Vec<&(String, Bb)> = w.iter().filter(|x| (cy(&x.1) - cy(&home)).abs() <= u * 2 / 3 && x.1 .0 > home.2 && x.1 .0 - home.2 <= u * 45).collect();
        let next = |names: &[&str], far: i32| row.iter().filter(|x| names.iter().any(|n| x.0 == *n || (n.len() >= 7 && lev(&x.0, n) <= 2)) && x.1 .0 - home.2 <= far).min_by_key(|x| x.1 .0);
        let others = next(&["shorts", "canli", "live", "oynatma", "playlists", "gonderiler", "posts", "podcastler", "podcasts", "topluluk", "community"], u * 45);
        if let (Some(v), Some(_)) = (next(&["videolar", "videos"], u * 9), others) {
            return Some(((v.1 .0 + v.1 .2) / 2, cy(&v.1)));
        }
        // its word was not read: it is what stands between the two
        if let Some(s) = next(&["shorts"], u * 16).filter(|s| s.1 .0 - home.2 >= u * 5) {
            return Some(((home.2 + s.1 .0) / 2, cy(&home)));
        }
    }
    None
}

/// The Videos tab is open: its "En yeni · Popüler · En eski" (y of that row).
pub(crate) fn sorted_row(ls: &[Line]) -> Option<i32> {
    let u = unit(ls);
    let old = |f: &str| f.contains("en eski") || f.contains("oldest");
    let pop = |f: &str| f.contains("populer") || f.contains("popular");
    ls.iter().filter(|l| pop(&l.f)).find(|p| ls.iter().any(|l| old(&l.f) && (l.cy() - p.cy()).abs() <= u)).map(|l| l.cy())
}

/// The first video under "<name> kanalından en yeniler" among the results.
pub(crate) fn newest_shelf(ls: &[Line], name: &str) -> Option<Line> {
    let n = tight(&fold(name));
    let head = ls.iter().find(|l| {
        let t = tight(&l.f);
        (l.f.contains("en yeni") || l.f.contains("latest from")) && (l.f.contains("kanal") || l.f.contains("latest")) && {
            let t = t.replacen("latestfrom", "", 1);
            let k = n.chars().count();
            k >= 3 && lev(&t.chars().take(k).collect::<String>(), &n) <= (k / 5).max(1)
        }
    })?;
    videos(ls).into_iter().find(|v| v.cy() > head.cy())
}

// ── what was said ───────────────────────────────────────────────────────────────────────────

const OPEN: &[&str] = &["ac", "oynat", "gir", "git", "gec", "gel", "tikla", "bas", "izle", "izlet", "baslat", "cal", "goster", "getir"];
const NEWEST: &[&str] = &["en", "son", "yeni", "guncel", "attigi", "attigini", "yukledigi", "paylastigi", "yayinladigi", "cektigi", "cikan", "cikardigi", "olan"];
const LITTLE: &[&str] = &[
    "bana", "hadi", "kanka", "reis", "abi", "simdi", "sonra", "ve", "lutfen", "hemen", "bi", "bir", "tamam", "oradan", "ordan", "buradan", "orada", "da", "de", "bu", "su", "o", "onun", "adamin", "hizlica", "direkt", "git", "gir", "youtube", "adli", "isimli",
];

/// The owner in "Serap Özkan'ın", "Sercan Kumralın": the words without the case ending.
fn owner(raw: &[&str]) -> Option<String> {
    if raw.is_empty() || raw.len() > 5 {
        return None;
    }
    let mut v: Vec<String> = raw.iter().map(|w| w.trim_matches(|c: char| ",.!?\"“”".contains(c)).to_string()).collect();
    let last = v.pop()?;
    let cut = match last.find(['\'', '’', '‘']) {
        Some(i) => last[..i].to_string(),
        None => {
            let f: Vec<char> = last.chars().collect();
            let end = fold(&last);
            let k = if ["nin", "nun"].iter().any(|s| end.ends_with(s)) && f.len() >= 6 { 3 } else if ["in", "un"].iter().any(|s| end.ends_with(s)) && f.len() >= 5 { 2 } else { return None };
            f[..f.len() - k].iter().collect()
        }
    };
    if cut.chars().count() < 2 {
        return None;
    }
    v.push(cut);
    Some(v.join(" "))
}

pub(crate) fn search(name: &str, browser: Option<String>) -> Quick {
    // small letters: the results' title differs from the channel's own then
    let q = name.to_lowercase().replace('\u{307}', "");
    Quick::Site { label: format!("YouTube: “{name}”"), url: format!("youtube.com/results?search_query={}", crate::instant::encode(&q)), browser }
}

/// The name a YouTube search is for ("youtube.com/results?search_query=serap+%C3%B6zkan").
pub(crate) fn searched(q: &Quick) -> Option<String> {
    let Quick::Site { url, label, .. } = q else { return None };
    url.starts_with("youtube.com/results?").then(|| label.split_once('“').map(|x| x.1.trim_end_matches('”').to_string()))?
}

/// `clause` as steps on YouTube, or None. `known`: whom the sentence (or the last one) searched
/// for; `there`: YouTube is what the clause is about, by the step before it or the window in front.
pub(crate) fn plan(clause: &str, known: Option<&str>, there: bool) -> Option<Vec<Quick>> {
    let raw: Vec<&str> = clause.split_whitespace().collect();
    let f: Vec<String> = raw.iter().map(|w| fold(w)).collect();
    if raw.len() < 2 || raw.len() > 14 {
        return None;
    }
    let (verbs, used) = crate::quick::verb_forms(&f)?;
    if !verbs.iter().any(|v| OPEN.contains(&v.as_str())) {
        return None;
    }
    let end = f.len() - used;
    let site = |w: &str| ["youtube", "yutup", "yutub"].iter().any(|y| w.replace('\'', "").strip_prefix(y).is_some_and(|r| ["", "da", "de", "ta", "dan", "den", "tan", "a", "e", "ta", "dan", "da"].contains(&r)));
    let named = f[..end].iter().any(|w| site(w));
    if !named && !there {
        return None;
    }
    let browser = f[..end].iter().find_map(|w| crate::quick::browser_word(w)).map(String::from);
    let mut idx: Vec<usize> = (0..end).filter(|i| !site(&f[*i]) && crate::quick::browser_word(&f[*i]).is_none()).collect();
    while idx.first().is_some_and(|i| LITTLE.contains(&f[*i].as_str())) {
        idx.remove(0);
    }
    while idx.last().is_some_and(|i| LITTLE.contains(&f[*i].as_str())) {
        idx.pop();
    }
    let noun = *idx.last()?;
    let mut rest: Vec<usize> = idx[..idx.len() - 1].to_vec();
    // "… en son attığı videosunu": the words that say which one
    let mut which: Vec<&str> = Vec::new();
    let is_nth = |w: &str| match w {
        "ilk" | "birinci" | "bastaki" => 1,
        "ikinci" => 2,
        "ucuncu" => 3,
        "dorduncu" => 4,
        "besinci" => 5,
        _ => 0,
    };
    while let Some(i) = rest.last().copied() {
        if NEWEST.contains(&f[i].as_str()) || is_nth(&f[i]) > 0 || matches!(f[i].as_str(), "ustteki" | "siradaki") {
            which.push(f[i].as_str());
            rest.pop();
        } else {
            break;
        }
    }
    let name = if rest.is_empty() {
        None
    } else {
        let w: Vec<&str> = rest.iter().map(|i| raw[*i]).collect();
        // somebody else's: "onun", "adamın"; one's own channel is another place
        if rest.iter().any(|i| ["benim", "kendi", "bizim", "senin"].contains(&f[*i].as_str())) {
            return None;
        }
        Some(owner(&w)?)
    };
    let thing = f[noun].replace('\'', "");
    let what = if ["kanalina", "kanalini", "kanala", "kanali", "profiline", "profilini", "kanalinin", "kanal"].contains(&thing.as_str()) && which.is_empty() {
        "channel"
    } else if thing.starts_with("video") && !thing.starts_with("videolar") && !thing.contains("um") {
        match which.iter().find_map(|w| Some(is_nth(w)).filter(|n| *n > 0)) {
            Some(_) if which.contains(&"son") => return None,
            Some(_) => "nth",
            None if which.iter().any(|w| matches!(*w, "son" | "yeni" | "guncel")) => "latest",
            None => return None,
        }
    } else {
        return None;
    };
    let n = which.iter().map(|w| is_nth(w)).find(|n| *n > 0).unwrap_or(1);
    let same = |a: &str, b: &str| tight(&fold(a)) == tight(&fold(b));
    let mut out = Vec::new();
    let who = match (&name, known) {
        (Some(n), Some(k)) if same(n, k) => k.to_string(),
        (Some(n), _) => {
            out.push(search(n, browser));
            n.clone()
        }
        (None, Some(k)) => k.to_string(),
        (None, None) if what == "channel" => return None,
        (None, None) if !there => return None,
        (None, None) => String::new(),
    };
    out.push(Quick::Tube { what, name: who, n });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines as they stood in the view of a YouTube page (Opera, 1280-px coordinates).
    fn page(l: &[(&str, i32, i32, i32)]) -> Vec<Word> {
        // (text, x1, x2, y): one word box per word, spread over the line
        let mut out = Vec::new();
        for (n, (t, x1, x2, y)) in l.iter().enumerate() {
            let ws: Vec<&str> = t.split(' ').collect();
            let w = (x2 - x1) / ws.len() as i32;
            for (i, s) in ws.iter().enumerate() {
                let x = x1 + w * i as i32;
                let k = |v: i32| v * 3 / 2;
                out.push((s.to_string(), (k(x), k(*y) - 7, k(x + w - 3), k(*y) + 7), n as u32));
            }
        }
        out
    }

    fn results() -> Vec<Word> {
        page(&[
            ("Bir dakika lütfen...", 75, 135, 13), ("serap özkan", 455, 495, 70), ("YouTube videolarını ücrets", 720, 804, 13), ("(5) serap öz", 965, 1001, 13), ("- YouTube", 1030, 1064, 13),
            ("Ana Sayfa", 79, 115, 111), ("Shorts", 76, 102, 138), ("Tümü", 321, 345, 107), ("Shorts", 366, 392, 106), ("Vkleolar", 496, 528, 107), ("Sm yiklenuıler", 556, 612, 107), ("Canlı", 638, 660, 107),
            ("Serap Özkan o", 657, 731, 151), ("@SerapOzkan • 3,14 Mn abone", 657, 765, 171), ("Abone ol", 1099, 1133, 166), ("Abonelikler", 78, 120, 277),
            ("Serap Özkan kanalından en yeniler", 313, 535, 257), ("DAHA", 370, 392, 310),
            ("Kahveyi Demli Sevenler Sabaha Kadar Okuyor", 657, 874, 288), ("318 B • 4 gün önce", 657, 725, 303), ("Serao Özkan O", 673, 735, 325),
            ("Yeni bir defter de bir başlangıç. Kırtasiyenln Bahar Kampanya…", 657, 1095, 349), ("24:28", 615, 639, 454),
            ("Denizin Dibi Neresi?", 657, 787, 486), ("256 B • 10 gün önce", 657, 729, 501), ("Serao Özkan O", 673, 735, 523),
        ])
    }

    #[test]
    fn the_results_of_a_search() {
        let w = results();
        let l = lines(&w);
        let c = channel(&l, "Serap Özkan").expect("the card");
        assert_eq!(c.cy(), 151 * 3 / 2);
        assert!(channel(&l, "Sercan Kumral").is_none());
        // the row of filters beside the site's own menu is no channel page
        assert_eq!(tab(&w, &l), None);
        assert_eq!(newest_shelf(&l, "Serap Özkan").unwrap().raw, "Kahveyi Demli Sevenler Sabaha Kadar Okuyor");
        assert!(newest_shelf(&l, "Avenox").is_none());
        let v: Vec<String> = videos(&l).into_iter().map(|v| v.raw).collect();
        assert_eq!(v, ["Kahveyi Demli Sevenler Sabaha Kadar Okuyor", "Denizin Dibi Neresi?"]);
    }

    #[test]
    fn a_channel_page_and_its_videos() {
        let w = page(&[
            ("Ana Sayfa", 79, 115, 111), ("Shorts", 76, 102, 138), ("Serap Özkan", 473, 640, 230), ("@SerapÖzkan • 3,14 Mn abone • 1,1 B video", 473, 700, 256),
            ("Ana Sayfa", 313, 352, 372), ("Videolar", 370, 402, 372), ("Shorts", 420, 446, 372), ("Canlı", 464, 486, 372), ("Oynatma Listeleri", 504, 574, 372), ("Gönderiler", 592, 636, 372),
        ]);
        assert_eq!(tab(&w, &lines(&w)).map(|p| (p.0 / 3 * 2, p.1 / 3 * 2)), Some((384, 372)));
        // its word misread: between its neighbours
        let w = page(&[("Ana Sayfa", 313, 352, 372), ("Vdxxxx", 370, 402, 372), ("Shorts", 420, 446, 372), ("Oynatma Listeleri", 504, 574, 372)]);
        let x = tab(&w, &lines(&w)).unwrap().0 * 2 / 3;
        assert!((370..402).contains(&x), "{x}");
        // the Videos tab: three columns, titles of one and two lines
        let w = page(&[
            ("Ana Sayfa", 313, 352, 372), ("Videolar", 370, 402, 372), ("Shorts", 420, 446, 372), ("Oynatma Listeleri", 504, 574, 372),
            ("En yeni", 321, 350, 402), ("Popüler", 370, 400, 402), ("En eski", 420, 450, 402),
            ("Kahveyi Demli Sevenler Sabaha", 313, 460, 590), ("Kadar Okuyor", 313, 380, 604), ("318 B görüntüleme • 4 gün önce", 313, 460, 621),
            ("Denizin Dibi Neresi?", 640, 760, 590), ("256 B görüntüleme • 10 gün önce", 640, 790, 607),
            ("Bir bisikletle ülke baştan sona geçilir mi?", 313, 500, 830), ("1,4 Mn görüntüleme • 1 ay önce", 313, 460, 847),
        ]);
        let l = lines(&w);
        assert!(sorted_row(&l).is_some());
        let v: Vec<String> = videos(&l).into_iter().map(|v| v.raw).collect();
        assert_eq!(v, ["Kadar Okuyor", "Denizin Dibi Neresi?", "Bir bisikletle ülke baştan sona geçilir mi?"]);
        assert!(is_age("1,2 m views • 3 days ago") && is_age("318 b 4 gun once") && !is_age("10 dakika sonra") && !is_age("bir ay daha"));
    }

    fn p(c: &str, known: Option<&str>, there: bool) -> String {
        match plan(c, known, there) {
            None => "-".into(),
            Some(v) => v
                .iter()
                .map(|q| match q {
                    Quick::Site { url, .. } => url.rsplit('=').next().unwrap().to_string(),
                    Quick::Tube { what, name, n } => format!("{what}{}({name})", if *what == "nth" { n.to_string() } else { String::new() }),
                    q => format!("{q:?}"),
                })
                .collect::<Vec<_>>()
                .join(" → "),
        }
    }

    #[test]
    fn what_is_said_about_a_channel() {
        let k = Some("Serap Özkan");
        assert_eq!(p("kanalına gir", k, true), "channel(Serap Özkan)");
        assert_eq!(p("en son videosunu aç", k, true), "latest(Serap Özkan)");
        assert_eq!(p("son attığı videoyu açar mısın", k, true), "latest(Serap Özkan)");
        assert_eq!(p("onun kanalını aç", k, true), "channel(Serap Özkan)");
        assert_eq!(p("ikinci videoyu aç", k, true), "nth2(Serap Özkan)");
        assert_eq!(p("ilk videoyu oynat", None, true), "nth1()");
        assert_eq!(p("Serap Özkan'ın kanalına gir", k, true), "channel(Serap Özkan)");
        // somebody else: searched for first
        assert_eq!(p("YouTube'da Sercan Kumral'ın en son videosunu aç", None, false), "sercan+kumral → latest(Sercan Kumral)");
        assert_eq!(p("Sercan Kumralın kanalına gir", k, true), "sercan+kumral → channel(Sercan Kumral)");
        assert_eq!(p("YouTube'dan Ekin Yavuz'un kanalını aç", None, false), "ekin+yavuz → channel(Ekin Yavuz)");
        // not for this
        for c in ["kanalıma gir", "benim kanalıma gir", "son videomun yorumlarına bak", "videoyu durdur", "videolarıma gir", "kedi videosu aç", "yorumları aç", "son mesajı aç", "bu videoyu beğen"] {
            assert_eq!(p(c, k, true), "-", "{c}");
        }
        assert_eq!(p("kanalına gir", None, true), "-");
        assert_eq!(p("en son videosunu aç", None, false), "-");
        assert_eq!(searched(&search("Serap Özkan", None)).as_deref(), k);
    }
}
