//! Spotify, YouTube and Discord said in English (phase 1.4): "play Blinding Lights by The Weeknd on
//! Spotify", "play the latest video by Veritasium on YouTube", "message Mia on Discord: I'm late".
//!
//! The steps are the ones the Turkish sentences have had for longer (`seek.rs`, `tube.rs`); here is
//! only what was said. English puts the verb first and the place last, so it is read the other way
//! round. Whatever is not clearly one of these goes to the agent, as before.

use crate::quick::{fold, Quick};
use crate::seek::{In, DISCORD, SPOTIFY};

const YOUTUBE: &str = "youtube";

fn seek(app: &'static str, what: &'static str, name: impl Into<String>, text: impl Into<String>) -> Quick {
    Quick::Seek { app, what, name: name.into(), text: text.into() }
}

fn clean(w: &str) -> &str {
    w.trim_matches(|c: char| ",.!?:;\"“”()".contains(c))
}

/// The words between, as they were said.
fn name(raw: &[&str]) -> Option<String> {
    let t = raw.iter().map(|w| clean(w)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    (t.chars().filter(|c| c.is_alphanumeric()).count() >= 2 && raw.len() <= 8).then_some(t)
}

/// "Tarkan's", "The Beatles'": without the ending; None when it is nobody's.
fn owner(w: &str) -> Option<&str> {
    let w = clean(w);
    ["'s", "’s", "‘s"].iter().find_map(|e| w.strip_suffix(e)).or_else(|| ["s'", "s’"].iter().any(|e| w.ends_with(e)).then(|| &w[..w.len() - w.chars().last().map(|c| c.len_utf8()).unwrap_or(0)])).filter(|w| !w.is_empty())
}

/// Words that name nothing in particular: which one is a choice, the agent's.
const VAGUE: &[&str] = &["something", "anything", "some", "a", "an", "random", "this", "that", "it", "next", "previous", "another", "one", "video", "videos", "song", "songs", "music", "movie", "game", "playlist", "my", "good", "funny", "nice", "relaxing"];

fn vague(f: &[String]) -> bool {
    f.is_empty() || f.iter().all(|w| VAGUE.contains(&w.as_str())) || matches!(f[0].as_str(), "something" | "anything" | "some" | "a" | "an" | "my" | "this" | "that" | "another" | "random")
}

fn place(w: &str) -> Option<&'static str> {
    [SPOTIFY, DISCORD, YOUTUBE].into_iter().find(|a| w == *a)
}

/// `clause` as steps, or None. `inside`: the app it takes place in; `there`: YouTube is in front.
pub(crate) fn plan(clause: &str, inside: In, there: bool, open: &dyn Fn(&str) -> Option<Quick>) -> Option<Vec<Quick>> {
    let mut raw: Vec<&str> = clause.split_whitespace().filter(|w| !clean(w).is_empty()).collect();
    let word = |w: &str| fold(clean(w));
    while raw.first().is_some_and(|w| ["hey", "phase", "please", "can", "could", "would", "you", "ok", "okay", "now", "just"].contains(&word(w).as_str())) {
        raw.remove(0);
    }
    while raw.last().is_some_and(|w| ["please", "now"].contains(&word(w).as_str())) {
        raw.pop();
    }
    if raw.len() < 2 || raw.len() > 40 {
        return None;
    }
    // "… on Spotify", wherever it stands
    let mut app = None;
    let mut at = raw.len();
    for i in 1..raw.len() {
        if let Some(a) = place(&word(raw[i])).filter(|_| ["on", "in", "from", "using", "with"].contains(&word(raw[i - 1]).as_str())) {
            // (a message may speak of Spotify: the first place named is the one)
            app = Some(a);
            at = i - 1;
            raw.drain(i - 1..=i);
            break;
        }
    }
    if raw.len() < 2 {
        return None;
    }
    let f: Vec<String> = raw.iter().map(|w| word(w)).collect();
    let steps = match app {
        Some(YOUTUBE) => return youtube(&raw, &f, true),
        Some(DISCORD) => discord(&raw, &f, at)?,
        Some(_) => spotify(&raw, &f, true)?,
        None if there && inside.app.is_none() => return youtube(&raw, &f, false),
        None if inside.app == Some(DISCORD) => discord(&raw, &f, raw.len())?,
        None if inside.app == Some(SPOTIFY) => spotify(&raw, &f, false)?,
        // no place named: a song says itself that it is one
        None if f[0] == "play" && f.len() > 3 && f[1] == "the" && f[2] == "song" => spotify(&raw, &f, true)?,
        None => return None,
    };
    let to = match steps.first()? {
        Quick::Seek { app, .. } => *app,
        _ => return None,
    };
    let mut out = Vec::new();
    if inside.app != Some(to) || app.is_some() {
        out.push(open(to)?);
    }
    out.extend(steps);
    Some(out)
}

/// Does `clause` begin with telling somebody something?
pub(crate) fn tells(clause: &str) -> bool {
    let skip = ["hey", "phase", "please", "can", "could", "you", "ok", "okay", "now", "just"];
    let first = clause.split_whitespace().map(|w| fold(clean(w))).find(|w| !w.is_empty() && !skip.contains(&w.as_str())).unwrap_or_default();
    matches!(first.as_str(), "message" | "dm" | "text" | "tell" | "write" | "send" | "say")
}

/// How many words at the front mean "play".
fn plays(f: &[String]) -> usize {
    match (f[0].as_str(), f.get(1).map(|w| w.as_str())) {
        ("play" | "stream", _) => 1,
        ("put", Some("on")) | ("listen", Some("to")) | ("start", Some("playing")) => 2,
        _ => 0,
    }
}

fn spotify(raw: &[&str], f: &[String], named: bool) -> Option<Vec<Quick>> {
    let n = plays(f);
    if n == 0 {
        if ["search", "find"].contains(&f[0].as_str()) {
            let k = 1 + (f[1] == "for") as usize;
            return (named && !vague(&f[k..])).then(|| name(&raw[k..])).flatten().map(|q| vec![seek(SPOTIFY, "find", q, "")]);
        }
        return None;
    }
    let (raw, f) = (&raw[n..], &f[n..]);
    if f.is_empty() {
        return None;
    }
    let line = f.join(" ");
    if matches!(line.as_str(), "my liked songs" | "liked songs" | "my likes" | "my favorites" | "my favourites" | "my favorite songs" | "my favourite songs" | "the songs i like" | "songs i like") {
        return Some(vec![seek(SPOTIFY, "liked", "", "")]);
    }
    if named && matches!(line.as_str(), "music" | "some music" | "something" | "a song" | "some songs") {
        return Some(vec![seek(SPOTIFY, "resume", "", "")]);
    }
    let song = |w: &str| matches!(w, "song" | "songs" | "track" | "tracks" | "hit" | "hits" | "music" | "tune" | "tunes");
    // which of an artist's songs: the words before "song"
    let which = |w: &[String]| -> Option<&'static str> {
        let w: Vec<&str> = w.iter().map(|w| w.as_str()).filter(|w| !matches!(*w, "the" | "a" | "some" | "any")).collect();
        match w.as_slice() {
            ["most", "played" | "streamed" | "listened"] | ["most", "listened", "to"] => Some("top"),
            ["most", "popular" | "famous" | "known"] | ["best" | "top" | "biggest" | "greatest" | "popular" | "famous"] | ["best", "known"] => Some("hit"),
            [] => Some("play"),
            _ => None,
        }
    };
    let of = |what: &'static str, who: String| {
        let last = if what == "play" { seek(SPOTIFY, "play", who.clone(), "artist") } else { seek(SPOTIFY, what, who.clone(), "") };
        Some(vec![seek(SPOTIFY, "find", who, ""), last])
    };
    // "Tarkan's most played song"
    if let Some(k) = (0..raw.len().min(6)).find(|&k| owner(raw[k]).is_some() && k + 1 < raw.len()) {
        if song(f.last()?) {
            let mut who: Vec<&str> = raw[..k].to_vec();
            who.push(owner(raw[k])?);
            // "Queen's song": one of them; the newest, the second …: the agent
            let what = which(&f[k + 1..f.len() - 1])?;
            return of(if what == "play" { "hit" } else { what }, name(&who)?);
        }
    }
    // "… by The Weeknd": the last "by", a title may have one of its own ("Stand by Me by …")
    if let Some(k) = (1..f.len().saturating_sub(1)).rev().find(|&k| matches!(f[k].as_str(), "by" | "from")) {
        let who = name(&raw[k + 1..])?;
        if f[..k].last().is_some_and(|w| song(w)) {
            let what = which(&f[..k - 1])?;
            // "the song by Queen"
            return of(what, who);
        }
        if f[k] == "from" {
            return None;
        }
        let (title, kind) = titled(&raw[..k], &f[..k])?;
        let q = format!("{who} {title}");
        return Some(vec![seek(SPOTIFY, "find", q.clone(), ""), seek(SPOTIFY, "play", q, if kind.is_empty() { "track" } else { kind })]);
    }
    let (title, kind) = titled(raw, f)?;
    Some(vec![seek(SPOTIFY, "find", title.clone(), ""), seek(SPOTIFY, "play", title, kind)])
}

/// "the song Kuzu Kuzu" → ("Kuzu Kuzu", "track").
fn titled(raw: &[&str], f: &[String]) -> Option<(String, &'static str)> {
    let kind = |w: &str| match w {
        "song" | "track" => "track",
        "album" => "album",
        "playlist" => "playlist",
        "artist" | "band" | "singer" => "artist",
        _ => "",
    };
    let the = (f[0] == "the") as usize;
    if f.len() > the + 1 && !kind(&f[the]).is_empty() {
        return Some((name(&raw[the + 1..])?, kind(&f[the])));
    }
    // "the Thriller album"
    let last = kind(f.last()?);
    if f.len() > the + 1 && matches!(last, "album" | "playlist") {
        return (!vague(&f[..f.len() - 1])).then(|| name(&raw[the..raw.len() - 1])).flatten().map(|t| (t, last));
    }
    (!vague(f)).then(|| name(raw)).flatten().map(|t| (t, ""))
}

fn youtube(raw: &[&str], f: &[String], named: bool) -> Option<Vec<Quick>> {
    let n = match (f[0].as_str(), f.get(1).map(|w| w.as_str())) {
        ("play" | "watch" | "open" | "show", _) => 1 + (f.get(1).is_some_and(|w| w == "me")) as usize,
        ("put", Some("on")) | ("go", Some("to")) => 2,
        _ => return None,
    };
    let (raw, f) = (raw.get(n..)?, f.get(n..)?);
    if f.is_empty() {
        return None;
    }
    let newest = |w: &[String]| w.iter().any(|w| matches!(w.as_str(), "latest" | "newest" | "recent" | "last")) && w.iter().all(|w| matches!(w.as_str(), "the" | "latest" | "newest" | "most" | "recent" | "last"));
    let film = |w: &str| matches!(w, "video" | "upload");
    let on = |who: String, what: &'static str| Some(vec![crate::tube::search(&who, None), Quick::Tube { what, name: who, n: 1 }]);
    // "Veritasium's latest video", "Veritasium's channel"
    if let Some(k) = (0..raw.len().min(5)).find(|&k| owner(raw[k]).is_some() && k + 1 < raw.len()) {
        let mut who: Vec<&str> = raw[..k].to_vec();
        who.push(owner(raw[k])?);
        let rest = &f[k + 1..];
        if rest.len() == 1 && rest[0] == "channel" {
            return on(name(&who)?, "channel");
        }
        if film(f.last()?) && newest(&rest[..rest.len() - 1]) {
            return on(name(&who)?, "latest");
        }
    }
    // "the latest video by / from / of Veritasium"
    if let Some(k) = (1..f.len().saturating_sub(1)).find(|&k| matches!(f[k].as_str(), "by" | "from" | "of")) {
        if film(&f[k - 1]) && newest(&f[..k - 1]) {
            return on(name(&raw[k + 1..])?, "latest");
        }
    }
    // "the second video" on the page that is open
    let nth = ["first", "second", "third", "fourth", "fifth"].iter().position(|o| f.len() <= 3 && f.iter().any(|w| w == o));
    if let Some(i) = nth.filter(|_| film(f.last().map(|w| w.as_str()).unwrap_or(""))) {
        return (!named).then(|| vec![Quick::Tube { what: "nth", name: String::new(), n: i as u32 + 1 }]);
    }
    // "play lofi hip hop on YouTube": the first one
    if named && matches!(n, 1 | 2) && !f.iter().any(|w| matches!(w.as_str(), "channel" | "subscriptions" | "history" | "shorts" | "live" | "playlist" | "comments" | "settings" | "studio" | "latest" | "newest")) && !vague(f) && raw.len() <= 12 {
        let what = raw.iter().map(|w| clean(w)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        let Quick::Site { url, browser, .. } = crate::tube::search(&what, None) else { return None };
        return Some(vec![Quick::Site { label: "YouTube".into(), url, browser }, Quick::Tube { what: "nth", name: String::new(), n: 1 }]);
    }
    None
}

/// `at`: where "on Discord" stood (the end when it was not said).
fn discord(raw: &[&str], f: &[String], at: usize) -> Option<Vec<Quick>> {
    let n = f.len();
    let dm = |who: &str| seek(DISCORD, "dm", who, "");
    let send = |who: String, text: &str| {
        let text = text.trim_matches(|c: char| "\"“”:, ".contains(c)).to_string();
        let first = fold(text.split_whitespace().next().unwrap_or(""));
        // "tell Mia to call me", "that she …": it has to be put into other words; "the picture":
        // it has to be found
        if text.is_empty() || ["to", "she", "he", "they", "about", "if", "whether", "her", "his", "their", "this", "the", "a", "an", "it"].contains(&first.as_str()) {
            return None;
        }
        Some(vec![dm(&who), seek(DISCORD, "write", who, text)])
    };
    match f[0].as_str() {
        "message" | "dm" | "text" | "tell" => {
            // where the name ends: a colon, "that", or the place that was named
            let sep = (1..n.min(5)).find(|&i| raw[i].ends_with([':', ','])).map(|i| (i + 1, i + 1));
            let that = (2..n.min(6)).find(|&i| matches!(f[i].as_str(), "that" | "saying")).map(|i| (i, i + 1));
            let there = (at > 1 && at < n && at <= 4).then_some((at, at));
            let (to, from) = match (there, sep, that) {
                (Some((a, _)), _, Some((t, b))) if t == a => (a, b),
                (Some(x), ..) => x,
                (_, Some(s), _) => s,
                (_, _, Some(t)) => t,
                // "message Mia"
                _ if f[0] != "tell" && n <= 3 => return Some(vec![dm(&name(&raw[1..])?)]),
                _ => return None,
            };
            let who = name(&raw[1..to])?;
            if from >= n {
                return (f[0] != "tell").then(|| vec![dm(&who)]);
            }
            send(who, &raw[from..].join(" "))
        }
        "write" | "send" | "say" => {
            // "send a message to Mia (saying …)"
            let k = (1..n).rev().find(|&k| f[k] == "to" && k + 1 < n)?;
            let what = &f[1..k];
            if what.iter().all(|w| matches!(w.as_str(), "a" | "message" | "dm" | "direct")) {
                let say = (k + 1..n).find(|&i| matches!(f[i].as_str(), "saying" | "that"));
                let to = say.unwrap_or(n);
                let colon = (k + 1..to).find(|&i| raw[i].ends_with(':')).map(|i| i + 1).unwrap_or(to);
                let who = name(&raw[k + 1..colon.min(to)])?;
                let from = if colon < to { colon } else { say.map(|i| i + 1).unwrap_or(n) };
                return if from < n { send(who, &raw[from..].join(" ")) } else { Some(vec![dm(&who)]) };
            }
            // behind the name nothing: "send hello to Mia tomorrow" is no name
            if n - k - 1 > 3 || f[1..k].iter().any(|w| matches!(w.as_str(), "picture" | "photo" | "file" | "link" | "video" | "screenshot" | "gif" | "emoji")) {
                return None;
            }
            send(name(&raw[k + 1..])?, &raw[1..k].join(" "))
        }
        "open" | "go" | "show" | "join" => {
            let from = 1 + (f[1] == "to") as usize;
            let (raw, f) = (raw.get(from..)?, f.get(from..)?);
            let the = f.first().is_some_and(|w| matches!(w.as_str(), "the" | "my")) as usize;
            // "my chat with Mia"
            if let Some(k) = f.iter().position(|w| w == "with") {
                let talk = f[..k].iter().any(|w| matches!(w.as_str(), "chat" | "dm" | "dms" | "messages" | "conversation"));
                return talk.then(|| name(&raw[k + 1..])).flatten().map(|w| vec![dm(&w)]);
            }
            let last = f.last()?.as_str();
            let body = raw.get(the..raw.len() - 1).filter(|b| !b.is_empty())?;
            match last {
                "server" => Some(vec![seek(DISCORD, "server", name(body)?, "")]),
                // (a voice channel is joined, not opened)
                "channel" if !f.iter().any(|w| w == "voice") => Some(vec![seek(DISCORD, "channel", name(body)?.trim_start_matches('#').to_string(), "")]),
                "dm" | "dms" | "chat" | "messages" => {
                    let mut who = body.to_vec();
                    let o = owner(who.pop()?)?;
                    who.push(o);
                    Some(vec![dm(&name(&who)?)])
                }
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(t: &str, app: Option<&'static str>, there: bool) -> String {
        let open = |a: &str| Some(Quick::Keys { label: a.into(), keys: String::new(), repeat: 1, what: "" });
        let Some(v) = plan(t, In { app }, there, &open) else { return "-".into() };
        v.iter()
            .map(|q| match q {
                Quick::Keys { label, .. } => format!("[{label}]"),
                Quick::Site { url, .. } => url.rsplit('/').next().unwrap_or("").replace("results?search_query=", "yt:"),
                Quick::Tube { what, name, n } => format!("{what}({name},{n})"),
                Quick::Seek { what, name, text, .. } => if text.is_empty() { format!("{what}({name})") } else { format!("{what}({name}|{text})") },
                x => format!("{x:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn songs() {
        for (t, r) in [
            ("play Blinding Lights by The Weeknd on Spotify", "[spotify] find(The Weeknd Blinding Lights) play(The Weeknd Blinding Lights|track)"),
            ("Can you play Stand by Me by Ben E. King on Spotify please", "[spotify] find(Ben E King Stand by Me) play(Ben E King Stand by Me|track)"),
            ("play Daft Punk on spotify", "[spotify] find(Daft Punk) play(Daft Punk)"),
            ("play the album Thriller on Spotify", "[spotify] find(Thriller) play(Thriller|album)"),
            ("play the Discovery album by Daft Punk on Spotify", "[spotify] find(Daft Punk Discovery) play(Daft Punk Discovery|album)"),
            ("play Queen's most played song on Spotify", "[spotify] find(Queen) top(Queen)"),
            ("play the most popular song by Queen on Spotify", "[spotify] find(Queen) hit(Queen)"),
            ("play some songs by Queen on Spotify", "[spotify] find(Queen) play(Queen|artist)"),
            ("play my liked songs on Spotify", "[spotify] liked()"),
            ("play some music on spotify", "[spotify] resume()"),
            ("search for Daft Punk on Spotify", "[spotify] find(Daft Punk)"),
            ("play the song Bohemian Rhapsody", "[spotify] find(Bohemian Rhapsody) play(Bohemian Rhapsody|track)"),
        ] {
            assert_eq!(p(t, None, false), r, "{t}");
        }
        assert_eq!(p("play One More Time", Some(SPOTIFY), false), "find(One More Time) play(One More Time)");
        for t in ["play something relaxing on Spotify", "play Queen's newest song on Spotify", "play Blinding Lights", "play a game", "open settings in Spotify", "play chess on Steam", "play my workout playlist on spotify"] {
            assert_eq!(p(t, None, false), "-", "{t}");
        }
    }

    #[test]
    fn videos() {
        for (t, r) in [
            ("play lofi hip hop on YouTube", "yt:lofi+hip+hop nth(,1)"),
            ("play the latest video by Veritasium on YouTube", "yt:veritasium latest(Veritasium,1)"),
            ("open Mark Rober's latest video on YouTube", "yt:mark+rober latest(Mark Rober,1)"),
            ("open Veritasium's channel on YouTube", "yt:veritasium channel(Veritasium,1)"),
        ] {
            assert_eq!(p(t, None, false), r, "{t}");
        }
        assert_eq!(p("play the second video", None, true), "nth(,2)");
        for t in ["open my subscriptions on YouTube", "play something funny on YouTube", "like the video on YouTube", "play the second video"] {
            assert_eq!(p(t, None, false), "-", "{t}");
        }
    }

    /// As a whole sentence, with what else is said in it.
    #[test]
    fn whole_sentences() {
        let idx = crate::quick::AppIndex::listed(crate::os::Os::Windows, vec![("Spotify".into(), "s".into()), ("Discord".into(), "d".into())]);
        let n = |t: &str| crate::quick::plan_steps(t, &idx, &|_| false).map(|v| v.len()).unwrap_or(0);
        assert_eq!(n("play Daft Punk on Spotify"), 3);
        assert_eq!(n("open Spotify and play Daft Punk"), 3);
        assert_eq!(n("message Mia on Discord: I'm late"), 3);
        assert_eq!(n("open Spotify, then message Mia on Discord: I'm late"), 4);
        // where the message ends is anybody's guess
        assert_eq!(n("message Mia on Discord: bring bread and open Spotify"), 0);
        // nothing in a note is a command
        assert_eq!(n("note: open Spotify and play Daft Punk, then message Mia"), 1);
        assert_eq!(n("what time is it"), 1);
    }

    #[test]
    fn chats() {
        for (t, r) in [
            ("message Mia on Discord: I'm late", "[discord] dm(Mia) write(Mia|I'm late)"),
            ("tell Mia on Discord that I'm late", "[discord] dm(Mia) write(Mia|I'm late)"),
            ("write good morning to Mia Rose on Discord", "[discord] dm(Mia Rose) write(Mia Rose|good morning)"),
            ("send a message to Mia on Discord saying see you at five", "[discord] dm(Mia) write(Mia|see you at five)"),
            ("send Mia: hello", "-"),
            ("message Mia on Discord", "[discord] dm(Mia)"),
            ("open my chat with Mia on Discord", "[discord] dm(Mia)"),
            ("open Mia's dms on Discord", "[discord] dm(Mia)"),
            ("go to the Rust Community server on Discord", "[discord] server(Rust Community)"),
            ("open the general channel on Discord", "[discord] channel(general)"),
        ] {
            assert_eq!(p(t, None, false), r, "{t}");
        }
        for t in [
            "tell Mia on Discord to call me",
            "tell Mia on Discord that she should call me",
            "send the last screenshot to Mia on Discord",
            "send this picture to Mia on Discord",
            "join the voice channel on Discord",
            "ask Mia on Discord if she is coming",
            "message Mia hello there my friend",
            "delete my last message on Discord",
        ] {
            assert_eq!(p(t, None, false), "-", "{t}");
        }
    }
}
