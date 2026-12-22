//! The parts of a long instruction (v1.5).
//!
//! "Uzun bir iş söyleyince yarısını yapıyor, yarısını bırakıyor": from "iptal et, bu klasörü de
//! kapat, bu pyd'yi de kapat, bu zamanlayıcıyı da kapat" one of the four was left out and the
//! task counted as done. phase splits the instruction at its verbs (Turkish puts them last),
//! gives the agent the list, and looks at the list again when the agent says it is finished.

use crate::quick::fold;

/// Verb stems a part ends with (folded).
const VERBS: &[&str] = &[
    "ac", "kapat", "kapa", "yaz", "tikla", "bas", "gir", "git", "sil", "gonder", "yolla", "at", "oynat", "cal", "bul", "ara", "arat", "indir", "yukle", "kaydet", "tasi", "surukle", "kopyala",
    "yapistir", "sec", "baslat", "durdur", "degistir", "ekle", "olustur", "ayarla", "goster", "oku", "begen", "cevapla", "yanitla", "kucult", "buyut", "paylas", "cek", "al", "koy", "birak",
    "cik", "kur", "kaldir", "duzenle", "isaretle", "doldur", "sor", "soyle", "hatirlat", "temizle", "yenile", "kes", "hazirla", "cevir", "hesapla", "izle", "dinle", "et", "yap", "gec", "getir",
    "don", "kaydir", "in", "calistir", "guncelle", "topla", "sirala", "adlandir", "bosalt", "listele", "ozetle", "anlat", "yerlestir", "bagla", "bitir", "sustur", "kis",
    "yakinlastir", "uzaklastir",
];

/// English imperatives a part begins with.
const EN: &[&str] = &[
    "open", "close", "write", "type", "click", "press", "go", "delete", "send", "play", "find", "search", "download", "save", "move", "drag", "copy", "paste", "select", "start", "stop", "change", "add",
    "create", "set", "show", "read", "like", "reply", "minimize", "maximize", "share", "take", "put", "remove", "edit", "mark", "fill", "ask", "tell", "clean", "refresh", "cut", "make", "watch", "turn",
];

/// Words that carry nothing: a part needs something besides them.
const EMPTY: &[&str] = &[
    "ve", "sonra", "ardindan", "simdi", "once", "de", "da", "bir", "bi", "tamam", "hadi", "kanka", "reis", "abi", "lutfen", "bana", "ya", "yani", "ayrica", "oradan", "ordan", "buradan", "daha", "en", "son", "olarak",
    "bunu", "onu", "sunu", "bunlari", "onlari", "hemen", "iste", "e", "eee", "sey", "artik", "beni", "benim", "icin", "misin", "musun", "olur", "mu", "mi", "bak", "peki", "ee", "ha", "evet", "yok", "hayir",
    // v1.6: how, not what ("böyle yakınlaştır yani büyüt", "hızlı bir şekilde yap"), and places
    // that are only pointed at ("burayı kapat, bu şeyi kapat" is one thing said twice)
    "bu", "su", "o", "boyle", "soyle", "oyle", "burayi", "orayi", "surayi", "buraya", "oraya", "suraya", "burada", "orada", "seyi", "seyleri", "var", "hizli", "hizlica", "cabuk", "cabucak", "sekilde", "guzelce",
    "duzgun", "duzgunce", "bununla", "onunla", "sununla", "istiyorum", "oncelikle", "ilk", "tekrar", "yine", "bidaha", "ne", "biliyor", "yapacaksin", "haydi", "mesela", "direkt", "gibi", "ayni", "dedigim", "kismi", "kisim", "kismini",
];

/// Said on the way to the instruction; no part of it ("ne yap biliyor musun bana git discord'u aç").
const ASIDES: &[&[&str]] = &[
    &["ne", "yap", "biliyor", "musun"],
    &["ne", "yapacaksin", "biliyor", "musun"],
    &["ne", "yapiyorsun", "biliyor", "musun"],
    &["ne", "yap"],
    &["biliyor", "musun"],
    &["bana", "git"],
    &["bi", "git"],
    &["bir", "git"],
];

/// Verbs that say what the words before them are: a message, a text to type.
const QUOTING: &[&str] = &["yaz", "de", "soyle", "gonder", "yolla", "sor", "ilet"];

pub(crate) fn verb_stem(w: &str) -> Option<&'static str> {
    let w = w.trim_matches(|c: char| !c.is_alphanumeric());
    if w.is_empty() || w.contains('\'') {
        return None;
    }
    let is = |s: &str| {
        let s = match s {
            "gid" => "git",
            "ed" => "et",
            x => x,
        };
        VERBS.iter().find(|v| **v == s).copied()
    };
    if let Some(v) = is(w) {
        return Some(v);
    }
    // -ıp / -ip / -up, -dıktan / -dikten (sonra), -ınca, -(y)acaksın, -manı (istiyorum), -sana, -ar (mısın)
    const TAILS: &[&str] = &[
        "yip", "yup", "ip", "up", "diktan", "dikten", "duktan", "tiktan", "tikten", "tuktan", "yinca", "yince", "inca", "ince", "unca", "unce", "yacaksin", "yeceksin", "acaksin", "eceksin", "mani", "meni",
        "mak", "mek", "sana", "sene", "abilir", "ebilir", "yabilir", "yebilir", "iver", "uver", "sin", "arsin", "ersin", "irsin", "ursun", "rsin", "ar", "er", "ir", "ur", "r",
    ];
    for t in TAILS {
        if let Some(s) = w.strip_suffix(t).filter(|s| s.len() >= 2) {
            if let Some(v) = is(s) {
                // "yazar", "alır", "atar" alone are other words; the polite question has its "mısın"
                return Some(v);
            }
        }
    }
    None
}

/// Is `b` the step `a` once more? The same kind of verb, and one of them names nothing the other
/// does not ("öbür mesajı", "bunu da" are other things).
fn restates(a: &[String], b: &[String]) -> bool {
    const OTHER: &[&str] = &["de", "da", "obur", "oburunu", "diger", "digerini", "oteki", "ikinci", "ucuncu", "sonraki", "sonra", "ayrica", "baska", "bir"];
    let verb = |p: &[String]| p.iter().rev().find_map(|w| verb_stem(w)).map(|v| if matches!(v, "goster" | "gir" | "getir") { "ac" } else { v });
    if verb(a).is_none() || verb(a) != verb(b) || b.iter().skip(1).any(|w| OTHER.contains(&w.as_str())) {
        return false;
    }
    let names = |p: &[String]| -> Vec<String> {
        p.iter().filter(|w| !w.is_empty() && !EMPTY.contains(&w.as_str()) && verb_stem(w).is_none()).map(|w| w.split('\'').next().unwrap_or(w).chars().take(5).collect()).collect()
    };
    let (x, y) = (names(a), names(b));
    !x.is_empty() && !y.is_empty() && (x.iter().all(|w| y.contains(w)) || y.iter().all(|w| x.contains(w)))
}

/// Word ranges of the steps in `words`, each up to its verb, and where the rest begins.
fn ranges(words: &[&str], folded: &[String]) -> (Vec<(usize, usize)>, usize) {
    let empty = |w: &str| w.is_empty() || EMPTY.contains(&w);
    // words that belong to an aside: neither verbs nor content
    let mut aside = vec![false; words.len()];
    for a in ASIDES {
        for i in 0..(words.len() + 1).saturating_sub(a.len()) {
            // "bana git": only before another instruction ("bana git" at the end is one)
            if folded[i..i + a.len()].iter().zip(a.iter()).all(|(f, w)| f == w) && i + a.len() < words.len() {
                aside[i..i + a.len()].fill(true);
            }
        }
    }
    let mut out: Vec<(usize, usize)> = Vec::new(); // word ranges
    let mut from = 0;
    let mut i = 0;
    while i < words.len() {
        if aside[i] {
            i += 1;
            continue;
        }
        let f = folded[i].as_str();
        let polite = folded.get(i + 1).is_some_and(|n| matches!(n.as_str(), "misin" | "musun" | "misiniz" | "musunuz"));
        // an aorist ("yazar", "açar") only counts with its "mısın"
        let aorist = f.ends_with('r') && !VERBS.contains(&f);
        if verb_stem(f).is_some_and(|_| !aorist || polite) {
            let mut end = i + 1;
            if polite {
                end += 1;
            }
            // "açtıktan sonra": the "sonra" belongs to it
            if f.ends_with("tan") || f.ends_with("ten") {
                end += folded.get(end).is_some_and(|n| n == "sonra") as usize;
            }
            // it needs words of its own: "al getir", "kapat kapat hepsini kapat" are one step
            let content = (from..i).any(|k| !aside[k] && !empty(&folded[k]) && verb_stem(&folded[k]).is_none());
            // v1.6: the same thing said again, in more words ("klasörü göster, ekran görüntüsü
            // aldığın klasörü aç")
            let again = content && out.last().is_some_and(|l| restates(&folded[l.0..l.1], &folded[from..end]));
            if content && !again {
                out.push((from, end));
            } else if let Some(l) = out.last_mut() {
                l.1 = end;
            }
            if content || !out.is_empty() {
                from = end;
            }
            i = end;
            continue;
        }
        i += 1;
    }
    (out, from)
}

/// Words behind a verb that do not begin another step: "aç dedim", "ara mısın", "aç yok yok".
const NOT_NEXT: &[&str] = &[
    "diye", "dedi", "dedim", "dedin", "dediler", "dese", "desem", "dersen", "dersem", "deme", "demis", "demedim", "demek", "derken", "diyor", "diyorum", "mi", "mu", "miyim", "miyiz", "misin", "musun", "bana", "yok", "hayir",
    "degil", "bos", "bosver", "iptal", "pardon", "vazgec", "vazgectim", "dur", "lazim", "lan", "bakalim", "bakayim", "bakim", "artik",
];

/// The steps of a sentence that is still being spoken: those behind which the next one has begun.
pub(crate) fn finished(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let folded: Vec<String> = words.iter().map(|w| fold(w)).collect();
    if let Some(mut v) = english(&words, &folded) {
        v.pop();
        return v;
    }
    let (mut out, from) = ranges(&words, &folded);
    let tail: Vec<&str> = folded[from.min(folded.len())..].iter().map(|w| w.as_str()).filter(|w| !w.is_empty()).collect();
    let next = tail.first().is_some_and(|w| !NOT_NEXT.contains(w)) && tail.iter().any(|w| w.chars().count() >= 2 && !EMPTY.contains(w) && !NOT_NEXT.contains(w));
    if !next {
        out.pop();
    }
    out.iter().map(|(a, b)| words[*a..*b].join(" ")).collect()
}

/// The parts of `text`, in its own words; one part (or none) = nothing to keep track of.
pub(crate) fn split(text: &str) -> Vec<String> {
    let text = text.trim();
    if text.chars().count() < 12 {
        return vec![text.to_string()];
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let folded: Vec<String> = words.iter().map(|w| fold(w)).collect();
    if let Some(v) = english(&words, &folded) {
        return v;
    }
    let (mut out, from) = ranges(&words, &folded);
    // what follows the last verb belongs to it ("… aç, YouTube'da")
    if let Some(l) = out.last_mut() {
        if from < words.len() {
            l.1 = words.len();
        }
    }
    // a message to someone: its words are not steps ("Volkan'a yarın kitabı al getir yaz")
    let quoted = folded.last().and_then(|w| verb_stem(w)).is_some_and(|v| QUOTING.contains(&v))
        // (the person comes before the first step: "Discord'u aç, Volkan'a selam yaz" is two)
        && folded.iter().take(4.min(out.first().map(|p| p.1).unwrap_or(4))).any(|w| w.rsplit_once('\'').is_some_and(|(_, s)| matches!(s, "a" | "e" | "ya" | "ye")));
    if quoted || out.len() < 2 {
        return vec![text.to_string()];
    }
    out.iter()
        .map(|(a, b)| {
            let mut a = *a;
            while a + 1 < *b && matches!(folded[a].as_str(), "ve" | "sonra" | "ardindan" | "simdi" | "") {
                a += 1;
            }
            words[a..*b].join(" ").trim_matches(|c: char| c == ',' || c == '.' || c == ';' || c.is_whitespace()).to_string()
        })
        .filter(|p| !p.is_empty())
        .take(9)
        .collect()
}

fn english(words: &[&str], folded: &[String]) -> Option<Vec<String>> {
    let begins = |i: usize| folded.get(i).is_some_and(|w| EN.contains(&w.as_str()));
    let mut starts: Vec<usize> = Vec::new();
    for i in 0..words.len() {
        if !begins(i) {
            continue;
        }
        let prev = i.checked_sub(1).map(|p| (words[p], folded[p].as_str()));
        let opens = match prev {
            None => true,
            Some((w, f)) => w.ends_with([',', '.', ';']) || matches!(f, "and" | "then" | "also" | "please" | "finally"),
        };
        if opens {
            starts.push(i);
        }
    }
    if starts.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    for (k, s) in starts.iter().enumerate() {
        let end = starts.get(k + 1).copied().unwrap_or(words.len());
        let mut e = end;
        while e > s + 1 && matches!(folded[e - 1].as_str(), "and" | "then" | "also" | "please" | "finally") && end != words.len() {
            e -= 1;
        }
        out.push(words[*s..e].join(" ").trim_matches([',', '.', ';', ' ']).to_string());
    }
    Some(out)
}

/// The checklist for the agent ("" when the instruction has one part).
pub(crate) fn checklist(parts: &[String]) -> String {
    if parts.len() < 2 {
        return String::new();
    }
    format!(
        "[The instruction has about {n} parts:\n{list}\nDo EVERY one of them, in this order, before `done` — none may be left out. If one is unclear or cannot be done, do the others and say so in `done`. End with {{\"type\":\"done\",\"did\":[1,…,{n}],\"text\":\"…\"}}: `did` = the numbers you really carried out.]",
        n = parts.len(),
        list = numbered(parts)
    )
}

pub(crate) fn numbered(parts: &[String]) -> String {
    parts.iter().enumerate().map(|(i, p)| format!("{}) {}", i + 1, p.chars().take(140).collect::<String>())).collect::<Vec<_>>().join("\n")
}

/// The agent says the task is finished. `did`: the parts it claims, `steps`: actions of the whole
/// run that did something. Some(why) = hold it back once and let it look again.
pub(crate) fn unfinished(parts: &[String], did: Option<&[usize]>, steps: usize) -> Option<String> {
    let n = parts.len();
    if n < 2 {
        return None;
    }
    match did {
        Some(d) => {
            let open: Vec<usize> = (1..=n).filter(|i| !d.contains(i)).collect();
            if !open.is_empty() {
                return Some(format!("part {} not carried out", open.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")));
            }
            // v1.6: it names every part — believed, unless hardly anything was done for a long list
            // (one click can do two parts, "burayı kapat" can be said twice: 1.5 asked again every
            // time there were fewer actions than parts, 2.6–5 s for nothing in 4 of 14 tasks)
            (steps == 0 || (n >= 4 && steps * 2 < n)).then(|| format!("{n} parts, but only {steps} action(s) that did something"))
        }
        None if n >= 3 || steps < n => Some(format!("{n} parts, and `did` does not say which were carried out")),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(t: &str) -> usize {
        split(t).len()
    }

    #[test]
    fn long_instructions_fall_into_their_parts() {
        let p = split("Tamam iptal et bu klasörü de kapat bu pyd'yi de kapat bu zamanlayıcı da kapat");
        assert_eq!(p.len(), 4, "{p:?}");
        assert!(p[2].contains("pyd'yi"), "{p:?}");
        let p = split("şimdi masaüstünden arama butonuna tıkla cmd yaz cmd'yi açıp Bilgisayarıma gir");
        assert_eq!(p.len(), 4, "{p:?}");
        let p = split("YouTube'u aç, lofi ara ve ilk videoyu oynat");
        assert_eq!(p, ["YouTube'u aç", "lofi ara", "ilk videoyu oynat"]);
        assert_eq!(n("Discord'a girip tuna kanalına tıkladıktan sonra mikrofonu kapatır mısın"), 3);
        assert_eq!(n("open notepad, write hello and then save it as note.txt"), 3);
        assert_eq!(n("masaüstündeki resimleri seç, yeni klasöre taşı, klasörün adını tatil yap"), 3);
    }

    #[test]
    fn one_thing_stays_one_thing() {
        assert_eq!(n("Discord'u aç"), 1);
        assert_eq!(n("YouTube'da lofi hip hop radio aç"), 1);
        assert_eq!(n("kapat kapat hepsini kapat"), 1);
        assert_eq!(n("Volkan'a yarın gelirken kitabı al getir yaz"), 1);
        assert_eq!(n("bu ekranda ne yazıyor bana anlat"), 1);
        assert_eq!(n("yukarıda hızlı erişim diye 4 tane sekme var dördünü kapat"), 1);
        assert_eq!(n("yazar kasanın fişini göster"), 1);
        assert_eq!(n("Instagram'da selim_demirq ile olan mesajları açar mısın"), 1);
        assert_eq!(n("masaüstünde yeni bir klasör oluşturup adını tatil yap"), 2);
        assert!(checklist(&split("Discord'u aç")).is_empty());
    }

    /// v1.6: the sentences of the user's 1.5 session that fell into parts that were none.
    #[test]
    fn asides_and_things_said_twice_are_no_parts() {
        for t in [
            "Tamam burayı kapat bu şeyi kapat",
            "Şimdi ne yap biliyor musun bana git discord'u aç",
            "Tamam klasörü göster de klasör ekran görüntüsü aldığın klasör aç",
            "tamam en sol üstteki Martı shorts yazan kısım var ya orayı büyüt böyle Yakınlaştır yani büyüt",
        ] {
            assert_eq!(n(t), 1, "{t}: {:?}", split(t));
        }
        let p = split("şimdi haldeki kısaya ya en son baktığımız görsel at en son baktığınız ekran görüntüsünü at hızlı bir şekilde yap bununla sürükleyip bırakmanı istiyorum Artı butonuna basarak değil sürükleyip bırak klasörü aç Evet");
        assert!(p.len() <= 4, "{p:?}");
        assert_eq!(n("Tamam şimdi YouTube'u aç yukarıda kanal analizi yazan yeri aç Öncelikle"), 2);
        // other things with the same verb stay apart
        assert_eq!(n("bu mesajı sil öbür mesajı da sil"), 2);
        assert_eq!(n("ilk sekmeyi kapat sonra ikinci sekmeyi kapat"), 2);
        assert_eq!(n("Discord'u aç Spotify'ı aç"), 2);
        assert_eq!(n("Discord'u aç Volkan'a selam yaz"), 2);
    }

    #[test]
    fn done_is_checked_against_the_list() {
        let p: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        assert!(unfinished(&p, Some(&[1, 2, 4]), 5).unwrap().contains("part 3"));
        assert!(unfinished(&p, Some(&[1, 2, 3, 4]), 1).is_some(), "one action for four parts");
        assert!(unfinished(&p, Some(&[1, 2, 3, 4]), 2).is_none(), "v1.6: its word is taken");
        assert!(unfinished(&p[..2], Some(&[1, 2]), 1).is_none(), "one click can do two");
        assert!(unfinished(&p[..2], Some(&[1, 2]), 0).is_some());
        assert!(unfinished(&p, Some(&[1, 2, 3, 4]), 4).is_none());
        assert!(unfinished(&p, None, 9).is_some());
        assert!(unfinished(&p[..2], None, 2).is_none());
        assert!(unfinished(&p[..1], None, 0).is_none());
        assert!(checklist(&p).contains("\"did\":[1,…,4]"));
    }
}
