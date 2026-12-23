//! More instant commands (v1.4): the everyday things that need no model at all.
//!
//! "Ekran görüntüsü al", "geri dön", "aşağı kaydır", "sekmeyi kapat", "YouTube'da lofi ara",
//! "sesi yüzde 30 yap", "10 dakika sonra çayı hatırlat", "145 çarpı 12 kaç eder", "sağ üste geç":
//! an agent needs 2.5–8 s for each of them, phase a tenth of a second. Only whole sentences that
//! say nothing else match; everything else goes on to [`crate::quick`] and the agent.

use crate::os::Os;
use crate::quick::{fold, verb_forms, Quick};

/// What an instant command needs to be the right thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Any,
    /// a browser in front ("sekmeyi kapat" in an editor would close a document)
    Browser,
    /// anything but a browser ("kaydet" on a page is a button, not Ctrl+S)
    NotBrowser,
}

type Row = (&'static [&'static str], Need, &'static str, &'static str, &'static str);

/// (what people say, needs, what to do, Turkish result, English result). `what`:
/// "key:…" · "scroll:down:7" · "win:close" · "full" · "seek:+" / "seek:-" · "lock".
const COMMANDS: &[Row] = &[
    // the browser
    (&["yeni sekme ac", "yeni sekme", "sekme ac", "new tab", "open new tab"], Need::Browser, "key:ctrl+t", "Yeni sekme açıldı.", "New tab."),
    (&["sekmeyi kapat", "sekmeyi kapa", "sekme kapat", "acik sekmeyi kapat", "close tab"], Need::Browser, "key:ctrl+w", "Sekme kapatıldı.", "Tab closed."),
    (&["kapattigim sekmeyi ac", "kapattigim sekmeyi geri ac", "kapanan sekmeyi ac", "kapanan sekmeyi geri ac", "son kapanan sekmeyi ac", "son kapatilan sekmeyi ac",
       "sekmeyi geri ac", "reopen tab", "reopen closed tab"], Need::Browser, "key:ctrl+shift+t", "Kapanan sekme geri açıldı.", "Tab reopened."),
    (&["sonraki sekme", "sonraki sekmeye gec", "sonraki sekmeye git", "diger sekmeye gec", "diger sekme", "yandaki sekmeye gec", "next tab"], Need::Browser, "key:ctrl+tab", "Sonraki sekme.", "Next tab."),
    (&["onceki sekme", "onceki sekmeye gec", "onceki sekmeye git", "onceki sekmeye don", "previous tab"], Need::Browser, "key:ctrl+shift+tab", "Önceki sekme.", "Previous tab."),
    (&["gizli sekme ac", "gizli pencere ac", "gizli sekme", "open incognito", "incognito"], Need::Browser, "key:ctrl+shift+n", "Gizli pencere açıldı.", "Private window."),
    (&["geri don", "geri git", "geri gel", "geri", "onceki sayfaya don", "onceki sayfaya git", "onceki sayfa", "sayfada geri git", "go back"], Need::Browser, "key:alt+left", "Geri dönüldü.", "Went back."),
    (&["ileri git", "ileri", "sonraki sayfaya git", "sayfada ileri git", "go forward"], Need::Browser, "key:alt+right", "İleri gidildi.", "Went forward."),
    (&["yenile", "sayfayi yenile", "refresh", "reload", "reload page", "refresh page"], Need::Browser, "key:f5", "Sayfa yenilendi.", "Reloaded."),
    // moving on a page
    (&["asagi kaydir", "asagi in", "asagi", "asagiya in", "asagiya kaydir", "asagi kay", "asagiya kay", "sayfayi asagi kaydir", "sayfayi kaydir", "ekrani asagi kaydir", "kaydir", "scroll down"],
     Need::Any, "scroll:down:7", "Aşağı kaydırıldı.", "Scrolled down."),
    (&["yukari kaydir", "yukari cik", "yukari", "yukariya cik", "yukariya kaydir", "yukari kay", "yukariya kay", "sayfayi yukari kaydir", "ekrani yukari kaydir", "scroll up"],
     Need::Any, "scroll:up:7", "Yukarı kaydırıldı.", "Scrolled up."),
    (&["en alta in", "en asagi in", "en asagiya in", "en alta git", "en alta kaydir", "en asagi kaydir", "en asagiya git", "sayfanin en altina in", "sayfanin sonuna git", "scroll to bottom"],
     Need::Any, "key:ctrl+end", "En alta inildi.", "Went to the bottom."),
    (&["en uste cik", "en yukari cik", "en yukariya cik", "en uste git", "en uste kaydir", "en basa don", "en basa git", "sayfanin en ustune cik", "sayfanin basina git", "sayfa basina don", "scroll to top"],
     Need::Any, "key:ctrl+home", "En üste çıkıldı.", "Went to the top."),
    // windows
    (&["pencereyi kapat", "pencereyi kapa", "bunu kapat", "uygulamayi kapat", "programi kapat", "acik pencereyi kapat", "onu kapat", "close window", "close"], Need::Any, "win:close", "Pencere kapatıldı.", "Window closed."),
    (&["pencereyi kucult", "bunu kucult", "simge durumuna kucult", "pencereyi indir", "pencereyi asagi al", "uygulamayi kucult", "minimize", "minimize window"], Need::Any, "win:minimize", "Pencere küçültüldü.", "Minimized."),
    (&["pencereyi buyut", "bunu buyut", "pencereyi tam ekran yap", "uygulamayi buyut", "ekrani kapla", "ekrani kaplasin", "maximize", "maximize window"], Need::Any, "win:maximize", "Pencere büyütüldü.", "Maximized."),
    (&["pencereyi diger ekrana tasi", "pencereyi diger ekrana al", "pencereyi diger ekrana gonder", "pencereyi oteki ekrana tasi", "pencereyi oteki ekrana al", "pencereyi ikinci ekrana tasi", "pencereyi ikinci ekrana al",
       "pencereyi diger monitore tasi", "pencereyi ikinci monitore tasi", "bunu diger ekrana tasi", "bunu diger ekrana al", "bunu ikinci ekrana tasi", "bunu oteki ekrana tasi", "diger ekrana tasi", "diger ekrana al",
       "move window to other screen", "move window to other monitor", "move window to second screen", "move window to second monitor", "move this to other screen", "move this to other monitor"],
     Need::Any, "win:monitor", "Pencere diğer ekrana taşındı.", "Moved to the other screen."),
    (&["masaustunu goster", "masaustune don", "masaustune gec", "masaustune git", "her seyi kucult", "hepsini kucult", "tum pencereleri kucult", "butun pencereleri kucult", "show desktop"],
     Need::Any, "key:win+d", "Masaüstü.", "Desktop."),
    (&["pencereyi sola al", "pencereyi sola yasla", "sola yasla", "ekranin soluna al"], Need::Any, "key:win+left", "Pencere sola alındı.", "Snapped left."),
    (&["pencereyi saga al", "pencereyi saga yasla", "saga yasla", "ekranin sagina al"], Need::Any, "key:win+right", "Pencere sağa alındı.", "Snapped right."),
    (&["onceki pencereye gec", "onceki pencereye don", "diger pencereye gec", "onceki uygulamaya gec", "onceki uygulamaya don", "diger uygulamaya gec", "alt tab", "alt tab yap", "switch window"],
     Need::Any, "key:alt+tab", "Önceki pencere.", "Switched window."),
    (&["acik pencereleri goster", "pencereleri goster", "gorev gorunumunu ac", "gorev gorunumu", "task view"], Need::Any, "key:win+tab", "Açık pencereler.", "Task view."),
    // video
    (&["videoyu durdur", "videoyu duraklat", "videoyu baslat", "videoyu devam ettir", "videoyu oynat", "videoya devam et", "video dursun", "filmi durdur", "filmi duraklat", "filmi devam ettir", "filmi baslat",
       "pause video", "play video", "resume video"], Need::Any, "key:playpause", "Video durduruldu/devam ediyor.", "Play/pause."),
    (&["tam ekran yap", "tam ekran", "tam ekrana gec", "tam ekrana al", "videoyu tam ekran yap", "tam ekrandan cik", "tam ekranı kapat", "tam ekrani kapat", "fullscreen", "full screen", "exit fullscreen"],
     Need::Any, "full", "Tam ekran açıldı/kapandı.", "Full screen toggled."),
    (&["ileri sar", "videoyu ileri sar", "ileriye sar", "videoyu ileriye sar", "ileri al", "videoyu ileri al", "skip forward"], Need::Any, "seek:+", "İleri sarıldı.", "Skipped forward."),
    (&["geri sar", "videoyu geri sar", "geriye sar", "videoyu geriye sar", "videoyu geri al", "skip back", "rewind"], Need::Any, "seek:-", "Geri sarıldı.", "Skipped back."),
    // editing
    (&["kopyala", "bunu kopyala", "seciliyi kopyala", "secili yaziyi kopyala", "copy", "copy this"], Need::Any, "key:ctrl+c", "Kopyalandı.", "Copied."),
    (&["yapistir", "buraya yapistir", "bunu yapistir", "paste", "paste it"], Need::Any, "key:ctrl+v", "Yapıştırıldı.", "Pasted."),
    (&["hepsini sec", "tumunu sec", "her seyi sec", "select all"], Need::Any, "key:ctrl+a", "Hepsi seçildi.", "Selected all."),
    (&["kaydet", "bunu kaydet", "dosyayi kaydet", "projeyi kaydet", "save", "save this"], Need::NotBrowser, "key:ctrl+s", "Kaydedildi.", "Saved."),
    (&["enter a bas", "entera bas", "enter bas", "enter tusuna bas", "enter", "press enter"], Need::Any, "key:enter", "Enter'a basıldı.", "Pressed Enter."),
    (&["esc bas", "esc ye bas", "escye bas", "escape bas", "esc tusuna bas", "press escape"], Need::Any, "key:escape", "Esc'ye basıldı.", "Pressed Esc."),
    (&["bosluga bas", "bosluk tusuna bas", "space bas", "space tusuna bas", "press space"], Need::Any, "key:space", "Boşluğa basıldı.", "Pressed Space."),
    (&["tab a bas", "taba bas", "tab tusuna bas", "press tab"], Need::Any, "key:tab", "Tab'a basıldı.", "Pressed Tab."),
    // the computer
    (&["ekran goruntusu al", "ekran goruntusunu al", "ekran resmi al", "ekran resmini al", "ekran goruntusu", "ss al", "screenshot al", "ekranin fotografini cek", "ekran fotografi cek", "ekranin resmini cek",
       "ekranin goruntusunu al", "tum ekranin goruntusunu al", "tum ekranin ekran goruntusunu al", "ekran goruntusu cek", "ekran goruntusunu cek", "ss cek", "ss", "ekrani cek", "ekranimin goruntusunu al",
       "buranin ekran goruntusunu al", "buranin goruntusunu al", "suranin ekran goruntusunu al", "bunun ekran goruntusunu al", "buranin ekran resmini al", "buranin resmini cek", "buranin fotografini cek", "buranin ss ini al",
       "screenshot", "take screenshot", "take screenshot of screen"], Need::Any, "shot:screen", "Ekran görüntüsü alındı.", "Screenshot taken."),
    (&["pencerenin ekran goruntusunu al", "pencerenin goruntusunu al", "pencerenin resmini al", "pencerenin fotografini cek", "sadece pencerenin ekran goruntusunu al", "acik pencerenin ekran goruntusunu al",
       "pencere goruntusu al", "pencere ekran goruntusu al", "pencerenin ss ini al", "pencerenin ssini al", "uygulamanin ekran goruntusunu al", "sayfanin ekran goruntusunu al", "sadece pencereyi cek",
       "screenshot window", "take screenshot of window"], Need::Any, "shot:window", "Pencerenin görüntüsü alındı.", "Screenshot of the window taken."),
    (&["ekran goruntusu klasorunu ac", "ekran goruntuleri klasorunu ac", "ekran goruntulerini ac", "ekran goruntulerimi ac", "ekran goruntulerini goster", "ekran goruntulerimi goster", "ekran goruntusu klasorunu goster",
       "ekran goruntuleri klasorunu goster", "ekran goruntusunun klasorunu ac", "ekran goruntusunun klasorunu goster", "ekran goruntulerinin klasorunu ac", "ekran goruntulerinin klasorunu goster",
       "ekran goruntusu aldigin klasoru ac", "ekran goruntusu aldigin klasor ac", "ekran goruntusu aldigin klasoru goster", "aldigin ekran goruntusunun klasorunu ac", "aldigin ekran goruntusunun klasorunu goster",
       "ekran goruntulerinin oldugu klasoru ac", "ekran goruntusunu kaydettigin klasoru ac", "screenshots folder", "open screenshots folder"], Need::Any, "shotdir", "Ekran görüntüleri açıldı.", "Opened the screenshots."),
    (&["son ekran goruntusunu ac", "son ekran goruntusunu goster", "aldigin ekran goruntusunu ac", "aldigin ekran goruntusunu goster", "son aldigin ekran goruntusunu ac", "son aldigin ekran goruntusunu goster",
       "ekran goruntusunu ac", "ekran goruntusunu goster", "aldigin goruntuyu ac", "aldigin goruntuyu goster", "open last screenshot"], Need::Any, "shotlast", "Son ekran görüntüsü açıldı.", "Opened the last screenshot."),
    (&["yakinlastir", "yaklastir", "yakinlas", "zoom yap", "zoomla", "ekrani yakinlastir", "sayfayi yakinlastir", "sayfayi buyut", "goruntuyu yakinlastir", "resmi yakinlastir", "zoom in"],
     Need::Any, "zoom:+", "Yakınlaştırıldı.", "Zoomed in."),
    (&["uzaklastir", "uzaklas", "ekrani uzaklastir", "sayfayi uzaklastir", "sayfayi kucult", "goruntuyu uzaklastir", "resmi uzaklastir", "zoom out"],
     Need::Any, "zoom:-", "Uzaklaştırıldı.", "Zoomed out."),
    // pointed at, not named: never a whole browser with its tabs (there the agent looks first)
    (&["burayi kapat", "burayi kapa", "seyi kapat", "sunu kapat", "sunu kapa", "burayi kapatabilirsin", "acik olani kapat", "actigini kapat", "son actigini kapat"],
     Need::NotBrowser, "win:close", "Kapatıldı.", "Closed."),
    (&["ekrandan parca al", "ekranin bir kismini al", "ekrandan bir parca al", "ekrandan bir yer sececegim", "ekranin bir bolumunu al", "ekrandan bolge al", "bolge sec", "ekran alintisi al", "ekrani kirp", "snip"], Need::Any, "key:win+shift+s", "Almak istediğin yeri çiz.", "Draw around the part you want."),
    (&["panoyu ac", "panoyu goster", "pano gecmisi", "pano gecmisini ac", "kopyaladiklarimi goster", "clipboard history"], Need::Any, "key:win+v", "Pano geçmişi.", "Clipboard history."),
    (&["bilgisayari kilitle", "ekrani kilitle", "pc yi kilitle", "pcyi kilitle", "lock computer", "lock screen", "lock pc"], Need::Any, "lock", "Bilgisayar kilitlendi.", "Locked."),
];

/// Words that change nothing in these short commands.
const EMPTY: &[&str] = &[
    "lutfen", "hemen", "simdi", "bi", "bir", "hadi", "kanka", "abi", "reis", "bana", "please", "hey", "phase", "tamam", "ok", "okay", "biraz", "artik", "su", "bu", "the", "a", "sen", "ya",
    "hizlica", "tekrar", "daha", "azicik", "evet", "oncelikle", "yani", "iste", "ee", "eee", "hizli", "oradan", "buradan", "burdan", "ordan", "surdan", "haydi", "peki", "sonra", "ve",
];

fn words_of(text: &str) -> Vec<String> {
    fold(text).replace('\'', " ").split_whitespace().map(String::from).collect()
}

fn trimmed(words: &[String]) -> Vec<String> {
    words.iter().filter(|w| !EMPTY.contains(&w.as_str())).cloned().collect()
}

/// The sentence as people may have said it: as it is, and with "… misin / …sana" taken off the verb.
fn forms(words: &[String]) -> Vec<String> {
    let mut out = vec![words.join(" ")];
    if let Some((stems, used)) = verb_forms(words) {
        let head = words[..words.len() - used].join(" ");
        for s in stems {
            let s = match s.as_str() {
                "gid" => "git",
                "ed" => "et",
                "don" | "done" => "don",
                x => x,
            };
            let p = if head.is_empty() { s.to_string() } else { format!("{head} {s}") };
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// v1.4: the user's own command `text` is ("oyun modu" → "Discord'u aç, Steam'i aç"), if any.
pub fn own_command<'a>(text: &str, commands: &'a [(String, String)]) -> Option<&'a str> {
    if text.chars().count() > 90 || commands.is_empty() {
        return None;
    }
    let key = |t: &str| {
        let w = words_of(t);
        let v = trimmed(&w);
        (if v.is_empty() { w } else { v }).join(" ")
    };
    let said = key(text);
    if said.is_empty() {
        return None;
    }
    // "oyun modu", and "oyun modunu aç / başlat / yap" for it
    let near = |k: &str| {
        said == k || {
            let (mut s, k): (Vec<&str>, Vec<&str>) = (said.split(' ').collect(), k.split(' ').collect());
            if s.len() == k.len() + 1 && ["ac", "baslat", "yap", "calistir", "gec", "start", "run"].contains(s.last().unwrap()) {
                s.pop();
            }
            s.len() == k.len() && s.iter().zip(&k).all(|(a, b)| a == b || (b.len() >= 3 && a.starts_with(b) && a.len() <= b.len() + 3))
        }
    };
    commands.iter().find(|(say, _)| near(&key(say))).map(|(_, d)| d.as_str())
}

/// The instant command `text` is, or None.
pub fn plan(text: &str) -> Option<Quick> {
    plan_on(text, Os::Windows)
}

/// Keys the user named themself ("F5'e bas"): pressed as they were said. Those of [`COMMANDS`] are
/// phase's own and mean what they do on Windows ([`Os::keys`]).
pub(crate) fn as_said(q: &Quick) -> bool {
    matches!(q, Quick::Do { what, label, .. } if what.starts_with("key:") && !COMMANDS.iter().any(|c| c.2 == what.as_str() && c.3 == label.as_str()))
}

pub fn plan_on(text: &str, os: Os) -> Option<Quick> {
    if text.chars().count() > 160 {
        return None;
    }
    let all = words_of(text);
    if all.is_empty() {
        return None;
    }
    if crate::undo::meant(&all) {
        return Some(Quick::Undo);
    }
    if text.chars().count() <= 90 {
        let w = trimmed(&all);
        for p in forms(&w).iter().chain(forms(&all).iter()) {
            if let Some((_, what)) = crate::clock::SAID.iter().find(|c| c.0.contains(&p.as_str())) {
                return Some(Quick::Time { what });
            }
        }
    }
    if let Some(q) = timer(text, &all) {
        return Some(q);
    }
    if text.chars().count() > 90 {
        return None;
    }
    let w = trimmed(&all);
    if let Some(q) = calc(text) {
        return Some(q);
    }
    if w.is_empty() {
        return None;
    }
    for p in forms(&w).iter().chain(forms(&all).iter()) {
        if let Some((_, need, what, tr, en)) = COMMANDS.iter().find(|c| c.0.contains(&p.as_str())) {
            return Some(Quick::Do { what: what.to_string(), need: *need, label: tr.to_string(), en: en.to_string() });
        }
    }
    // the same thing said twice in one breath ("burayı kapat, bu şeyi kapat") (v1.6)
    let find = |w: &[String]| forms(w).iter().find_map(|p| COMMANDS.iter().find(|c| c.0.contains(&p.as_str())));
    for i in 1..w.len() {
        if let (Some(a), Some(b)) = (find(&w[..i]), find(&w[i..])) {
            if a.2 == b.2 && !a.2.starts_with("scroll") {
                let need = if a.1 == Need::Any { b.1 } else { a.1 };
                return Some(Quick::Do { what: a.2.to_string(), need, label: a.3.to_string(), en: a.4.to_string() });
            }
        }
    }
    volume(&w).or_else(|| shortcut(&w, os)).or_else(|| dock(&w)).or_else(|| facts(&w)).or_else(|| search(text))
}

// ── "sağ üste geç": phase's own bar ─────────────────────────────────────────────────────────

fn dock(w: &[String]) -> Option<Quick> {
    forms(w).iter().find_map(|f| dock_words(f))
}

fn dock_words(sentence: &str) -> Option<Quick> {
    const ME: &[&str] = &["logo", "logonu", "logoyu", "logon", "logosunu", "cubuk", "cubugu", "cubugunu", "kendini", "bar", "bari", "barini", "phasei", "phaseyi", "feyz", "feyzi", "yourself"];
    const VERBS: &[&str] = &["git", "gec", "al", "tasi", "koy", "cek", "yerles", "dur", "gel", "surukle", "kay", "move", "go", "yapis", "don"];
    const REST: &[&str] = &["ekranin", "kose", "kosesi", "kosesine", "koseye", "koseden", "tarafa", "tarafina", "dogru", "kisma", "kismina", "yerine", "eski", "to", "corner", "in"];
    let (mut x, mut y, mut me, mut verb, mut mid, mut home) = ("", "", false, false, false, false);
    for f in sentence.split(' ') {
        match f {
            "sag" | "saga" | "sagda" | "sagina" | "sagdaki" | "right" => x = "right",
            "sol" | "sola" | "solda" | "soluna" | "soldaki" | "left" => x = "left",
            "ust" | "uste" | "ustte" | "ustune" | "ustunde" | "yukari" | "yukariya" | "yukarida" | "tepeye" | "top" | "up" => y = "top",
            "alt" | "alta" | "altta" | "altina" | "asagi" | "asagiya" | "asagida" | "bottom" | "down" => y = "bottom",
            "orta" | "ortaya" | "ortasina" | "ortada" | "merkeze" | "center" | "middle" => mid = true,
            m if ME.contains(&m) => me = true,
            v if VERBS.contains(&v) => verb = true,
            r if REST.contains(&r) => home |= r == "yerine",
            _ => return None,
        }
    }
    if !verb || (x.is_empty() && y.is_empty() && !mid && !home) {
        return None;
    }
    // "sağa git" alone may mean the app in front; "sağ üste geç" or "logonu sağa al" is phase
    if !me && !home && (x.is_empty() || y.is_empty()) {
        return None;
    }
    let place = match (x, y) {
        ("", "") if home => "default".to_string(),
        ("", "") => "center".to_string(),
        ("", y) => y.to_string(),
        (x, "") => x.to_string(),
        (x, y) => format!("{y}-{x}"),
    };
    Some(Quick::Bar { place })
}

// ── the volume, exactly ─────────────────────────────────────────────────────────────────────

fn tens(w: &str) -> Option<u32> {
    const T: [(&str, u32); 20] = [
        ("five", 5), ("ten", 10), ("fifteen", 15), ("twenty", 20), ("thirty", 30), ("forty", 40), ("fifty", 50), ("sixty", 60), ("seventy", 70), ("eighty", 80), ("ninety", 90), ("hundred", 100),
        ("on", 10), ("yirmi", 20), ("otuz", 30), ("kirk", 40), ("elli", 50), ("altmis", 60), ("yetmis", 70), ("seksen", 80),
    ];
    T.iter().find(|t| t.0 == w).map(|t| t.1)
}

fn volume(w: &[String]) -> Option<Quick> {
    if !w.iter().any(|x| matches!(x.as_str(), "ses" | "sesi" | "sesini" | "volume" | "seviyesini" | "sesin")) {
        return None;
    }
    let known = |x: &str| {
        matches!(x, "ses" | "sesi" | "sesini" | "sesin" | "volume" | "seviyesini" | "yuzde" | "yap" | "getir" | "al" | "ayarla" | "indir" | "cikar" | "kis" | "ac" | "olsun" | "dusur" | "yukselt" | "set" | "to" | "percent"
            | "e" | "a" | "ye" | "ya" | "kadar" | "bilgisayarin")
    };
    let mut n: Option<u32> = None;
    for x in w {
        if let Ok(v) = x.trim_end_matches(|c: char| c.is_alphabetic()).parse::<u32>() {
            n = Some(v);
        } else if let Some(v) = tens(x) {
            // "thirty five"
            n = Some(n.filter(|t| *t >= 20 && t % 10 == 0 && v < 10).map(|t| t + v).unwrap_or(v));
        } else {
            match x.as_str() {
                "yariya" | "yari" | "yarisina" | "half" => n = Some(50),
                "sonuna" | "full" | "fulle" | "fule" | "sona" | "max" => n = Some(100),
                k if known(k) => {}
                _ => return None,
            }
        }
    }
    n.filter(|v| *v <= 100).map(|v| Quick::Volume { percent: v as u8 })
}

// ── "ctrl c yap", "F5'e bas" ────────────────────────────────────────────────────────────────

fn shortcut(w: &[String], os: Os) -> Option<Quick> {
    let mut keys: Vec<String> = Vec::new();
    for x in w {
        for part in x.split('+') {
            match part {
                "ctrl" | "control" | "kontrol" | "kontrole" => keys.push("ctrl".into()),
                "shift" | "sift" => keys.push("shift".into()),
                "alt" => keys.push("alt".into()),
                "cmd" | "command" | "komut" | "komand" if os.mac() => keys.push("cmd".into()),
                "option" | "opsiyon" if os.mac() => keys.push("alt".into()),
                "yap" | "bas" | "tusuna" | "tuslarina" | "arti" | "plus" | "press" | "ye" | "e" | "a" | "ya" if !keys.is_empty() => {}
                f if f.len() >= 2 && f.starts_with('f') && f[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => keys.push(f.into()),
                k if k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) && keys.first().is_some_and(|k| k == "ctrl" || k == "cmd") => keys.push(k.into()),
                _ => return None,
            }
        }
    }
    let last = keys.last()?.clone();
    let plain = matches!(last.as_str(), "ctrl" | "shift" | "alt" | "cmd");
    // Alt+F4 & co. close things: said in words, or through the agent
    if plain || (keys.contains(&"alt".to_string()) && last.starts_with('f')) || keys.len() > 3 {
        return None;
    }
    let combo = keys.join("+");
    let shown = keys.iter().map(|k| k[..1].to_uppercase() + &k[1..]).collect::<Vec<_>>().join("+");
    Some(Quick::Do { what: format!("key:{combo}"), need: Need::Any, label: format!("{shown} basıldı."), en: format!("Pressed {shown}.") })
}

// ── "saat kaç", "şarjım kaç" ────────────────────────────────────────────────────────────────

fn facts(w: &[String]) -> Option<Quick> {
    let p = w.join(" ");
    let clock = ["saat kac", "saat kac oldu", "saat kactir", "saati soyle", "what time is it", "what time is"];
    let date = ["bugun gunlerden ne", "bugun hangi gun", "bugun ayin kaci", "tarih ne", "bugunun tarihi ne", "bugunun tarihi", "gunlerden ne", "hangi gundeyiz", "what day is it", "what is today"];
    let power = ["sarj kac", "sarjim kac", "sarj yuzde kac", "sarjim yuzde kac", "pil kac", "pilim kac", "pil yuzde kac", "pil durumu", "sarj durumu", "sarjim ne kadar", "battery"];
    let what = if clock.contains(&p.as_str()) {
        "time"
    } else if date.contains(&p.as_str()) {
        "date"
    } else if power.contains(&p.as_str()) {
        "battery"
    } else {
        return None;
    };
    Some(Quick::Fact { what })
}

// ── "YouTube'da lofi ara" ───────────────────────────────────────────────────────────────────

const ENGINES: &[(&[&str], &str, &str)] = &[
    (&["youtube", "yutup", "yutub"], "YouTube", "youtube.com/results?search_query="),
    (&["google", "gugil", "internet", "web"], "Google", "google.com/search?q="),
    (&["trendyol"], "Trendyol", "trendyol.com/sr?q="),
    (&["hepsiburada"], "Hepsiburada", "hepsiburada.com/ara?q="),
    (&["amazon"], "Amazon", "amazon.com.tr/s?k="),
    (&["github"], "GitHub", "github.com/search?q="),
    (&["vikipedi", "wikipedia"], "Vikipedi", "tr.wikipedia.org/w/index.php?search="),
    (&["haritalar", "harita", "maps"], "Google Haritalar", "google.com/maps/search/"),
    (&["twitter"], "X", "x.com/search?q="),
    (&["reddit"], "Reddit", "reddit.com/search/?q="),
    (&["twitch"], "Twitch", "twitch.tv/search?term="),
    (&["pinterest"], "Pinterest", "pinterest.com/search/pins/?q="),
];

pub fn encode(q: &str) -> String {
    let mut s = String::new();
    for b in q.trim().bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => s.push(b as char),
            b' ' => s.push('+'),
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

fn search(text: &str) -> Option<Quick> {
    let raw: Vec<&str> = text.split_whitespace().collect();
    let f: Vec<String> = raw.iter().map(|w| fold(w).replace('\'', "")).collect();
    let n = f.len();
    if n < 3 {
        return None;
    }
    // "… ara", "… arat", "… arar mısın", "… araması yap"
    let end = match (f[n - 2].as_str(), f[n - 1].as_str()) {
        ("arar" | "aratir" | "arayabilir" | "aratabilir", "misin") => n - 2,
        ("aramasi" | "arama", "yap") => n - 2,
        (_, "ara" | "arat" | "arasana") => n - 1,
        _ => {
            return search_en(&raw, &f);
        }
    };
    let suffix = |w: &str, name: &str| w.strip_prefix(name).is_some_and(|r| matches!(r, "da" | "de" | "ta" | "te" | "dan" | "den" | "tan" | "ten" | "" | "inda" | "nda" | "nden" | "ndan"));
    let at = f[..end].iter().position(|w| ENGINES.iter().any(|e| e.0.iter().any(|x| w != x && suffix(w, x))))?;
    let e = ENGINES.iter().find(|e| e.0.iter().any(|x| suffix(&f[at], x)))?;
    let browser = f[..end].iter().find_map(|w| crate::quick::browser_word(w));
    let skip = ["lutfen", "kanka", "hadi", "bana", "bi", "git", "gir", "sonra", "ve", "reis", "abi", "phase", "hey", "tamam", "simdi", "diye", "icin", "sunu", "bir"];
    let mut q: Vec<&str> = (0..end).filter(|i| *i != at && crate::quick::browser_word(&f[*i]).is_none()).map(|i| raw[i]).collect();
    while q.first().is_some_and(|w| skip.contains(&fold(w).as_str())) {
        q.remove(0);
    }
    while q.last().is_some_and(|w| skip.contains(&fold(w).as_str())) {
        q.pop();
    }
    // two instructions in one sentence: the agent
    if q.iter().any(|w| ["ac", "tikla", "gir", "yaz", "sonra"].contains(&fold(w).as_str())) {
        return None;
    }
    go(e, &q.join(" "), browser.map(String::from))
}

/// "search youtube for lofi", "search for lofi on youtube", "google cheap flights"
fn search_en(raw: &[&str], f: &[String]) -> Option<Quick> {
    // something is to be done with the results: the agent
    if f.iter().skip(1).any(|w| ["play", "open", "click", "then", "watch", "send", "write", "summarize", "compare"].contains(&w.trim_matches(|c: char| !c.is_alphanumeric())))
        || raw[..raw.len() - 1].iter().any(|w| w.ends_with(','))
    {
        return None;
    }
    let engine = |w: &str| ENGINES.iter().find(|e| e.0.contains(&w));
    match f[0].as_str() {
        "google" => go(engine("google")?, &raw[1..].join(" "), None),
        "search" | "find" | "look" => {
            let n = f.len();
            // "… on youtube"
            if n >= 4 && matches!(f[n - 2].as_str(), "on" | "in") {
                let from = if f[1] == "for" { 2 } else { 1 };
                if let Some(e) = engine(&f[n - 1]).filter(|_| from < n - 2) {
                    return go(e, &raw[from..n - 2].join(" "), None);
                }
            }
            let i = f.iter().position(|w| w == "for").filter(|i| f[0] == "search" && *i > 1)?;
            go(f[1..i].iter().find_map(|w| engine(w))?, &raw[i + 1..].join(" "), None)
        }
        _ => None,
    }
}

fn go(e: &(&[&str], &str, &str), query: &str, browser: Option<String>) -> Option<Quick> {
    let q = said_name(query.trim().trim_matches(|c: char| ",.!?\"“”".contains(c)).trim());
    if q.is_empty() || q.split_whitespace().count() > 9 {
        return None;
    }
    // (YouTube in small letters: the title of the results differs from the channel's own then, v1.9)
    let typed = if e.1 == "YouTube" { q.to_lowercase().replace('\u{307}', "") } else { q.to_string() };
    Some(Quick::Site { label: format!("{}: “{q}”", e.1), url: format!("{}{}", e.2, encode(&typed)), browser })
}

/// "Serap Özkan'ı" → "Serap Özkan" (v1.9: 1.8 searched for "serap ozkan'i").
fn said_name(q: &str) -> &str {
    let Some(i) = q.rfind(['\'', '’', '‘']) else { return q };
    let tail = fold(&q[i..]).replace('\'', "");
    if i > 1 && ["i", "u", "yi", "yu", "ni", "nu", "a", "e", "ya", "ye"].contains(&tail.trim()) { q[..i].trim_end() } else { q }
}

// ── sums ────────────────────────────────────────────────────────────────────────────────────

fn number(s: &str) -> Option<f64> {
    let s = s.trim_end_matches(|c: char| ".,".contains(c));
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return None;
    }
    // 1.250,5 (Turkish) and 12.5 both work
    let t = if s.contains(',') {
        s.replace('.', "").replace(',', ".")
    } else if s.split('.').skip(1).all(|p| p.len() == 3) && s.contains('.') {
        s.replace('.', "")
    } else {
        s.to_string()
    };
    t.parse().ok()
}

/// "145 çarpı 12 kaç eder", "350'nin yüzde 20'si", "(12+8)*3".
fn calc(text: &str) -> Option<Quick> {
    let mut t: String = text.to_lowercase().replace("i\u{307}", "i");
    t = t.replace(['’', '‘'], "'");
    let chars: Vec<char> = t.chars().collect();
    // tokens: numbers, operators, words
    let mut toks: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_digit() {
            let s = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || (".,".contains(chars[i]) && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))) {
                i += 1;
            }
            toks.push(chars[s..i].iter().collect());
        } else if c.is_alphabetic() || c == '\'' {
            let s = i;
            while i < chars.len() && (chars[i].is_alphabetic() || chars[i] == '\'') {
                i += 1;
            }
            toks.push(fold(&chars[s..i].iter().collect::<String>()).replace('\'', ""));
        } else {
            if "+-−*×/÷()%".contains(c) {
                toks.push(c.to_string());
            }
            i += 1;
        }
    }
    let fluff = ["kac", "eder", "yapar", "eder?", "hesapla", "nedir", "ne", "sonucu", "olur", "kanka", "bana", "bi", "what", "is", "by", "tir", "e", "un", "in", "ile", "yaptigini", "soyle", "lutfen", "peki", "hey", "phase", "reis", "abi", ""];
    let mut expr: Vec<String> = Vec::new();
    let mut nums = 0;
    let mut ops = 0;
    let mut k = 0;
    while k < toks.len() {
        let x = toks[k].as_str();
        if let Some(v) = number(x) {
            nums += 1;
            expr.push(format!("{v}"));
        } else {
            let op = match x {
                "+" | "arti" | "topla" | "plus" => "+",
                "-" | "−" | "eksi" | "cikar" | "minus" => "-",
                "*" | "×" | "x" | "carpi" | "kere" | "carp" | "times" => "*",
                "/" | "÷" | "bolu" | "bol" | "divided" => "/",
                "(" | ")" => x,
                // "350'nin yüzde 20'si" → 350 * 20 / 100
                "yuzde" | "%" => {
                    if let (Some(v), true) = (toks.get(k + 1).and_then(|n| number(n)), nums == 1) {
                        nums += 1;
                        ops += 1;
                        expr.extend(["*".into(), format!("{v}"), "/".into(), "100".into()]);
                        k += 2;
                        while toks.get(k).is_some_and(|w| ["i", "si", "u", "un", "ini", "ni", "sini"].contains(&w.as_str())) {
                            k += 1;
                        }
                        continue;
                    }
                    return None;
                }
                "nin" | "nun" => {
                    k += 1;
                    continue;
                }
                f if fluff.contains(&f) => {
                    k += 1;
                    continue;
                }
                _ => return None,
            };
            if op != "(" && op != ")" {
                ops += 1;
            }
            expr.push(op.to_string());
        }
        k += 1;
    }
    if nums < 2 || ops < 1 {
        return None;
    }
    let mut pos = 0;
    let v = sum(&expr, &mut pos)?;
    (pos == expr.len() && v.is_finite()).then(|| Quick::Say { body: show_number(v) })
}

fn sum(t: &[String], p: &mut usize) -> Option<f64> {
    let mut v = product(t, p)?;
    while let Some(o) = t.get(*p).filter(|o| *o == "+" || *o == "-").cloned() {
        *p += 1;
        let r = product(t, p)?;
        v = if o == "+" { v + r } else { v - r };
    }
    Some(v)
}

fn product(t: &[String], p: &mut usize) -> Option<f64> {
    let mut v = atom(t, p)?;
    while let Some(o) = t.get(*p).filter(|o| *o == "*" || *o == "/").cloned() {
        *p += 1;
        let r = atom(t, p)?;
        v = if o == "*" { v * r } else { v / r };
    }
    Some(v)
}

fn atom(t: &[String], p: &mut usize) -> Option<f64> {
    let x = t.get(*p)?;
    *p += 1;
    match x.as_str() {
        "(" => {
            let v = sum(t, p)?;
            (t.get(*p)? == ")").then(|| *p += 1)?;
            Some(v)
        }
        "-" => atom(t, p).map(|v| -v),
        n => n.parse().ok(),
    }
}

/// 1740 → "1.740", 0.125 → "0,125" (Turkish style).
pub fn show_number(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10_000.0;
    let s = format!("{:.4}", r.abs());
    let (a, b) = s.split_once('.').unwrap_or((&s, ""));
    let mut out = String::new();
    for (i, c) in a.chars().enumerate() {
        if i > 0 && (a.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    let b = b.trim_end_matches('0');
    if !b.is_empty() {
        out.push(',');
        out.push_str(b);
    }
    if r < 0.0 { format!("-{out}") } else { out }
}

// ── "10 dakika sonra çayı hatırlat" ─────────────────────────────────────────────────────────

fn spoken_number(w: &str) -> Option<f64> {
    if let Ok(v) = w.replace(',', ".").parse::<f64>() {
        return Some(v);
    }
    Some(match w {
        "bir" => 1.0, "iki" => 2.0, "uc" => 3.0, "dort" => 4.0, "bes" => 5.0, "alti" => 6.0, "yedi" => 7.0, "sekiz" => 8.0, "dokuz" => 9.0, "on" => 10.0,
        "yirmi" => 20.0, "otuz" => 30.0, "kirk" => 40.0, "elli" => 50.0, "altmis" => 60.0, "doksan" => 90.0,
        "one" => 1.0, "two" => 2.0, "three" => 3.0, "five" => 5.0, "ten" => 10.0,
        _ => return None,
    })
}

fn unit(w: &str) -> Option<f64> {
    Some(match w {
        "saniye" | "saniyelik" | "saniyeye" | "sn" | "second" | "seconds" => 1.0,
        "dakika" | "dakikalik" | "dakikaya" | "dk" | "minute" | "minutes" => 60.0,
        "saat" | "saatlik" | "saate" | "hour" | "hours" => 3600.0,
        _ => return None,
    })
}

fn timer(text: &str, all: &[String]) -> Option<Quick> {
    let remind = ["hatirlat", "hatirlatir", "hatirlatsana", "uyar", "uyarir", "haber", "seslen", "remind"];
    let clock = ["zamanlayici", "zamanlayicisi", "sayac", "alarm", "alarmi", "kronometre", "timer", "geri"];
    let has = |l: &[&str]| all.iter().any(|w| l.contains(&w.as_str()));
    if has(&["hatirlaticilari", "hatirlaticiyi", "hatirlatmayi", "hatirlatmalari", "zamanlayiciyi", "zamanlayicilari", "alarmi", "sayaci"])
        && has(&["iptal", "kapat", "sil", "kaldir", "durdur"])
        && all.len() <= 5
    {
        return Some(Quick::Timer { secs: 0, clock: None, text: String::new() });
    }
    let remind = has(&remind);
    if !remind && !(has(&clock) && has(&["kur", "baslat", "ac", "ayarla", "koy", "set", "start", "say"])) {
        return None;
    }
    // the length: "10 dakika", "yarım saat", "bir buçuk saat", "1 saat 20 dakika"
    let raw: Vec<&str> = text.split_whitespace().collect();
    let f: Vec<String> = raw.iter().map(|w| fold(w)).collect();
    let mut secs = 0.0;
    let mut used = vec![false; f.len()];
    let mut i = 0;
    while i < f.len() {
        let Some(u) = unit(&f[i]) else {
            i += 1;
            continue;
        };
        let mut n = 0.0;
        let mut j = i;
        let mut half = false;
        while j > 0 {
            let w = f[j - 1].as_str();
            if w == "bucuk" {
                half = true;
            } else if w == "yarim" {
                n += 0.5;
            } else if w == "ceyrek" {
                n += 0.25;
            } else if let Some(v) = spoken_number(w) {
                n += v;
            } else {
                break;
            }
            j -= 1;
            used[j] = true;
        }
        if half {
            n += 0.5;
        }
        if n > 0.0 {
            used[i] = true;
            secs += n * u;
        }
        i += 1;
    }
    // "saat 17:30'da", "saat 5'te hatırlat"
    let mut at = None;
    if secs <= 0.0 {
        for i in 0..f.len().saturating_sub(1) {
            if f[i] != "saat" {
                continue;
            }
            let digits: String = raw[i + 1].chars().take_while(|c| c.is_ascii_digit() || *c == ':' || *c == '.').collect();
            let mut p = digits.split([':', '.']).filter(|s| !s.is_empty());
            let h: u32 = p.next()?.parse().ok()?;
            let m: u32 = p.next().and_then(|m| m.parse().ok()).unwrap_or(0);
            if h > 23 || m > 59 {
                return None;
            }
            at = Some((h, m));
            used[i] = true;
            used[i + 1] = true;
        }
    }
    if secs <= 0.0 && at.is_none() {
        return None;
    }
    if secs > 24.0 * 3600.0 {
        return None;
    }
    let drop = [
        "sonra", "sonraya", "bana", "beni", "hatirlat", "hatirlatir", "hatirlatsana", "misin", "uyar", "uyarir", "haber", "ver", "verir", "seslen", "kur", "baslat", "ac", "ayarla", "koy", "say", "zamanlayici", "zamanlayicisi",
        "sayac", "alarm", "alarmi", "kronometre", "timer", "geri", "icin", "diye", "kanka", "reis", "abi", "lutfen", "hey", "phase", "tamam", "bir", "bi", "remind", "me", "to", "in", "set", "a", "for", "start",
    ];
    let left: Vec<&str> = (0..f.len()).filter(|i| !used[*i] && !drop.contains(&f[*i].replace('\'', "").as_str())).map(|i| raw[i]).collect();
    if !remind && left.len() > 3 {
        return None; // more than a timer was asked for
    }
    let mut what = left.join(" ").trim_matches(|c: char| ",.!?".contains(c)).to_string();
    if let Some(c) = what.chars().next() {
        let up: String = if c == 'i' { "İ".into() } else { c.to_uppercase().collect() };
        what = up + &what[c.len_utf8()..];
    }
    Some(Quick::Timer { secs: secs.round() as u64, clock: at, text: what })
}

/// "10 dakika", "1 saat 20 dakika".
pub fn show_span(secs: u64, tr: bool) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut v = Vec::new();
    for (n, t, e) in [(h, "saat", "h"), (m, "dakika", "min"), (s, "saniye", "s")] {
        if n > 0 {
            v.push(format!("{n} {}", if tr { t } else { e }));
        }
    }
    v.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str) -> String {
        match plan(t) {
            Some(Quick::Do { what, need, .. }) => format!("{what}{}", match need { Need::Any => "", Need::Browser => " [b]", Need::NotBrowser => " [!b]" }),
            Some(Quick::Bar { place }) => format!("bar:{place}"),
            Some(Quick::Volume { percent }) => format!("vol:{percent}"),
            Some(Quick::Fact { what }) => format!("fact:{what}"),
            Some(Quick::Time { what }) => format!("time:{what}"),
            Some(Quick::Site { url, browser, .. }) => format!("site:{url}{}", browser.map(|b| format!("|{b}")).unwrap_or_default()),
            Some(Quick::Say { body }) => format!("={body}"),
            Some(Quick::Timer { secs, clock, text }) => format!("timer:{secs}:{}:{text}", clock.map(|(h, m)| format!("{h}.{m:02}")).unwrap_or_default()),
            Some(q) => format!("{q:?}"),
            None => "-".into(),
        }
    }

    #[test]
    fn everyday_commands() {
        for (t, want) in [
            ("Ekran görüntüsü al", "shot:screen"),
            ("kanka bi ekran görüntüsü alır mısın", "shot:screen"),
            ("ekran görüntüsü çek", "shot:screen"),
            ("bu pencerenin ekran görüntüsünü al", "shot:window"),
            ("şu pencerenin ekran görüntüsünü alabilir misin", "shot:window"),
            ("geri dön", "key:alt+left [b]"),
            ("geri gider misin", "key:alt+left [b]"),
            ("Aşağı kaydır.", "scroll:down:7"),
            ("biraz daha aşağı kaydırır mısın", "scroll:down:7"),
            ("en üste çık", "key:ctrl+home"),
            ("yeni sekme aç", "key:ctrl+t [b]"),
            ("bu sekmeyi kapat", "key:ctrl+w [b]"),
            ("sekmeyi kapatır mısın", "key:ctrl+w [b]"),
            ("bu pencereyi kapat", "win:close"),
            ("pencereyi küçült", "win:minimize"),
            ("videoyu durdur", "key:playpause"),
            ("tam ekran yap", "full"),
            ("Enter'a bas", "key:enter"),
            ("ctrl z yap", "key:ctrl+z"),
            ("Ctrl+C", "key:ctrl+c"),
            ("F5'e bas", "key:f5"),
            ("bilgisayarı kilitle", "lock"),
            ("kaydet", "key:ctrl+s [!b]"),
            ("sayfayı yenile lütfen", "key:f5 [b]"),
        ] {
            assert_eq!(s(t), want, "{t}");
        }
        // said about something else, or together with something else: not these
        for t in ["alt f4 yap", "mesajı kopyala ve Volkan'a at", "ışığı kapat", "Discord'u kapat", "aşağıdaki videoyu aç", "geri dönüşüm kutusunu aç", "videoyu beğen", "ali'yi ara", "bana film aç", "enter şarkısını aç"] {
            assert_eq!(s(t), "-", "{t}");
        }
    }

    #[test]
    fn the_users_own_commands() {
        let c = vec![("oyun modu".to_string(), "Discord'u aç, Steam'i aç".to_string()), ("iyi geceler".to_string(), "bilgisayarı kilitle".to_string())];
        assert_eq!(own_command("Oyun modu!", &c), Some("Discord'u aç, Steam'i aç"));
        assert_eq!(own_command("kanka oyun modunu aç", &c), Some("Discord'u aç, Steam'i aç"));
        assert_eq!(own_command("iyi geceler reis", &c), Some("bilgisayarı kilitle"));
        assert_eq!(own_command("oyun modu ne demek", &c), None);
        assert_eq!(own_command("", &c), None);
    }

    #[test]
    fn the_bar_goes_where_it_is_told() {
        assert_eq!(s("sağ üste geç"), "bar:top-right");
        assert_eq!(s("logonu sağ üst köşeye taşır mısın"), "bar:top-right");
        assert_eq!(s("kendini sola al"), "bar:left");
        assert_eq!(s("ekranın sol alt köşesine git"), "bar:bottom-left");
        assert_eq!(s("eski yerine dön"), "bar:default");
        assert_eq!(s("sağa git"), "-");
        assert_eq!(s("sağ üstteki butona bas"), "-");
        assert_eq!(s("pencereyi sola al"), "key:win+left");
    }

    #[test]
    fn volume_facts_and_sums() {
        assert_eq!(s("sesi yüzde 30 yap"), "vol:30");
        assert_eq!(s("sesi %45'e getir"), "vol:45");
        assert_eq!(s("sesi yarıya indir"), "vol:50");
        assert_eq!(s("sesi sonuna kadar aç"), "vol:100");
        assert_eq!(s("sesli mesaj 30 saniye"), "-");
        assert_eq!(s("saat kaç"), "fact:time");
        assert_eq!(s("Şarjım kaç?"), "fact:battery");
        assert_eq!(s("145 çarpı 12 kaç eder"), "=1.740");
        assert_eq!(s("350'nin yüzde 20'si kaç"), "=70");
        assert_eq!(s("(12+8)*3"), "=60");
        assert_eq!(s("10 bölü 4"), "=2,5");
        assert_eq!(s("1.250,5 + 0,5 kaç yapar"), "=1.251");
        assert_eq!(s("10 bölü 0"), "-");
        assert_eq!(s("2023 model araba"), "-");
        assert_eq!(s("hesap makinesine 12*7 yaz"), "-");
        assert_eq!(show_number(-1234567.891), "-1.234.567,891");
    }

    #[test]
    fn searches_keep_the_words_as_said() {
        assert_eq!(s("YouTube'da lofi müzik ara"), "site:youtube.com/results?search_query=lofi+m%C3%BCzik");
        assert_eq!(s("youtubeda volkan challenge aratır mısın"), "site:youtube.com/results?search_query=volkan+challenge");
        assert_eq!(s("Google'da İstanbul hava durumu ara"), "site:google.com/search?q=%C4%B0stanbul+hava+durumu");
        assert_eq!(s("operadan youtube'da kedi videoları ara"), "site:youtube.com/results?search_query=kedi+videolar%C4%B1|opera");
        assert_eq!(s("trendyol'da kulaklık ara"), "site:trendyol.com/sr?q=kulakl%C4%B1k");
        assert_eq!(s("youtube'da ilk videoyu aç"), "-");
        assert_eq!(s("annemi ara"), "-");
    }

    #[test]
    fn clock_and_stopwatch() {
        for (t, w) in [
            ("Saati göster", "clock on"),
            ("ekranda saati gösterir misin", "clock on"),
            ("show the clock", "clock on"),
            ("ekrandaki saati kaldır", "clock off"),
            ("kronometre başlat", "watch start"),
            ("Süre tutar mısın", "watch start"),
            ("kronometreyi durdur", "watch stop"),
            ("ne kadar oldu", "watch say"),
            ("ne kadar kaldı", "left say"),
            ("bu iş ne kadar sürdü", "last say"),
            ("how long did that take", "last say"),
        ] {
            assert!(matches!(plan(t), Some(Quick::Time { what }) if what == w), "{t}: {:?}", plan(t));
        }
        assert!(matches!(plan("saat kaç"), Some(Quick::Fact { what: "time" })));
        assert!(matches!(plan("5 dakikalık zamanlayıcı kur"), Some(Quick::Timer { secs: 300, .. })));
    }

    #[test]
    fn plain_english() {
        let site = |t: &str| match plan(t) {
            Some(Quick::Site { url, .. }) => url,
            q => format!("{q:?}"),
        };
        assert_eq!(site("search youtube for lofi"), "youtube.com/results?search_query=lofi");
        assert_eq!(site("search for lofi beats on YouTube"), "youtube.com/results?search_query=lofi+beats");
        assert_eq!(site("google cheap flights to Rome"), "google.com/search?q=cheap+flights+to+Rome");
        assert!(plan("search youtube for lofi, play the first one").is_none());
        assert!(plan("search youtube for lofi and play it").is_none());
        assert!(matches!(plan("volume to thirty percent"), Some(Quick::Volume { percent: 30 })));
        assert!(matches!(plan("set the volume to twenty five"), Some(Quick::Volume { percent: 25 })));
        assert!(matches!(plan("what is 145 times 12"), Some(Quick::Say { body }) if body.contains("740")));
        assert!(matches!(plan("90 divided by 4"), Some(Quick::Say { body }) if body.contains("22")));
    }

    #[test]
    fn reminders() {
        assert_eq!(s("10 dakika sonra bana çayı hatırlat"), "timer:600::Çayı");
        assert_eq!(s("Yarım saat sonra toplantıyı hatırlatır mısın?"), "timer:1800::Toplantıyı");
        assert_eq!(s("5 dakikalık zamanlayıcı kur"), "timer:300::");
        assert_eq!(s("bir buçuk saat sonra beni uyar"), "timer:5400::");
        assert_eq!(s("1 saat 20 dakika sonra fırını kapat diye hatırlat"), "timer:4800::Fırını kapat");
        assert_eq!(s("saat 17:30'da ilacımı hatırlat"), "timer:0:17.30:İlacımı");
        assert_eq!(s("zamanlayıcıyı iptal et"), "timer:0::");
        assert_eq!(s("alarm uygulamasını aç"), "-");
        assert_eq!(s("2 dakikalık video aç"), "-");
        assert_eq!(show_span(4800, true), "1 saat 20 dakika");
    }
}
