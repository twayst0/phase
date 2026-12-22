//! Safety layer 1 (local, < 1 ms): allow / review / confirm / block (port of phase/core/safety.py).
//! Layer 2 (model review) is not part of v0.4: "review" decisions become allow (balanced) or
//! confirm (strict), exactly like the Python engine without a verifier.

use crate::actions::Action;
use crate::elements::{El, Snap};
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decision {
    Allow = 0,
    Review = 1,
    Confirm = 2,
    Block = 3,
}

#[derive(Debug, Clone)]
pub struct Verdict {
    pub decision: Decision,
    pub reason: String,
    pub rules: Vec<String>,
}

impl Verdict {
    fn new() -> Self {
        Verdict { decision: Decision::Allow, reason: String::new(), rules: vec![] }
    }
    fn escalate(&mut self, d: Decision, reason: String) {
        if d > self.decision {
            self.decision = d;
            self.reason = reason.clone();
        }
        self.rules.push(reason);
    }
}

pub const RISKY_WORDS: &[&str] = &[
    "delete", "remove", "erase", "sil", "kaldır", "temizle", "çöp kutusunu boşalt", "empty trash", "empty recycle",
    "send", "gönder", "yolla", "reply all", "tümünü yanıtla",
    "pay", "öde", "ödeme yap", "ödemeyi tamamla", "checkout", "place order", "siparişi tamamla", "sipariş ver",
    "buy", "purchase", "satın al", "abone ol", "subscribe",
    "transfer", "havale", "eft", "para gönder", "withdraw", "para çek",
    "confirm", "onayla", "submit", "kaydet ve gönder", "publish", "yayınla", "paylaş", "post", "tweet", "gönderi",
    "uninstall", "factory reset", "fabrika ayarları", "sıfırla", "reset",
    "accept all", "tümünü kabul et", "agree", "kabul ediyorum", "i agree",
    "sign out everywhere", "deactivate", "hesabı sil", "delete account", "close account",
];

const DANGEROUS_TEXT: &[&str] = &[
    r"\bformat\s+[a-z]:", r"\brm\s+-[a-z]*r[a-z]*f", r"\brm\s+-[a-z]*f[a-z]*r", r"\bdel\s+/[sfq]", r"\berase\s+/[sfq]",
    r"\brd\s+/s", r"\brmdir\s+/s", r"remove-item\b.*-recurse", r"\bdiskpart\b", r"\bbcdedit\b",
    r"vssadmin\s+delete", r"\bcipher\s+/w", r"\breg\s+delete", r"\bshutdown\b", r"stop-computer", r"restart-computer",
    r"set-executionpolicy", r"invoke-expression", r"\biex\b", r"-enc(odedcommand)?\b", r"certutil.*-urlcache",
    r"\bmshta\b", r"\bbitsadmin\b", r"curl\b.*\|\s*(sh|bash)", r"wget\b.*\|\s*(sh|bash)", r"\bmkfs\b",
    r"\bdd\s+if=", r"clear-disk", r"format-volume", r"\btakeown\b", r"\bicacls\b.*/grant", r"net\s+user\b.*/add",
];

const TERMINAL_HINTS: &[&str] = &[
    "cmd.exe", "powershell", "pwsh", "windowsterminal", "terminal", "komut istemi", "çalıştır", "run", "bash", "wsl",
];

pub const DEFAULT_BLOCK_APPS: &[&str] = &[
    "1password", "bitwarden", "keepass", "lastpass", "dashlane", "enpass", "metamask", "exodus", "ledger live",
    "trezor", "atomic wallet",
];
pub const DEFAULT_CONFIRM_APPS: &[&str] = &[
    "internet şubesi", "internet bankacılığı", "online banking", "bank", "banka", "paypal", "papara", "binance",
    "coinbase", "btcturk", "paribu",
];

fn dangerous_re() -> &'static Vec<(String, Regex)> {
    static RE: OnceLock<Vec<(String, Regex)>> = OnceLock::new();
    RE.get_or_init(|| {
        DANGEROUS_TEXT
            .iter()
            .filter_map(|p| RegexBuilder::new(p).case_insensitive(true).build().ok().map(|r| (p.to_string(), r)))
            .collect()
    })
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `word` occurs in `hay` as a whole word (phrases with spaces: plain substring), case-insensitive.
pub fn contains_word(hay: &str, word: &str) -> bool {
    let hay = hay.to_lowercase();
    let w = word.to_lowercase();
    if w.is_empty() {
        return false;
    }
    if w.contains(' ') {
        return hay.contains(&w);
    }
    let mut start = 0;
    while let Some(pos) = hay[start..].find(&w) {
        let i = start + pos;
        let before = hay[..i].chars().next_back();
        let after = hay[i + w.len()..].chars().next();
        if !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char) {
            return true;
        }
        start = i + hay[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        if start >= hay.len() {
            break;
        }
    }
    false
}

fn is_terminal(win: &str) -> bool {
    TERMINAL_HINTS
        .iter()
        .any(|h| if h.chars().count() <= 4 { contains_word(win, h) } else { win.contains(h) })
}

/// Message helper. v0.4: every free-text message the engine emits is ENGLISH (the UI localises
/// via stable `code` fields); the Turkish text is kept next to it for a later i18n pass.
pub fn msg(_lang: &str, en: &str, _tr: &str) -> String {
    en.to_string()
}

pub struct Safety {
    pub level: String,
    pub block_apps: Vec<String>,
    pub confirm_apps: Vec<String>,
    pub words: Vec<String>,
    pub max_repeat: u32,
    pub lang: String,
    last_sig: Option<String>,
    repeat: u32,
    session_allow: HashSet<String>,
}

impl Safety {
    pub fn new(level: &str) -> Self {
        Safety {
            level: level.to_string(),
            block_apps: DEFAULT_BLOCK_APPS.iter().map(|s| s.to_string()).collect(),
            confirm_apps: DEFAULT_CONFIRM_APPS.iter().map(|s| s.to_string()).collect(),
            words: RISKY_WORDS.iter().map(|s| s.to_string()).collect(),
            max_repeat: 6,
            lang: "en".into(),
            last_sig: None,
            repeat: 0,
            session_allow: HashSet::new(),
        }
    }

    pub fn reset(&mut self) {
        self.last_sig = None;
        self.repeat = 0;
    }

    fn m(&self, en: String, _tr: String) -> String {
        en
    }

    /// v1.4: dropping something on the Recycle Bin is deleting it.
    pub fn check_drop(&self, a: &Action, to: Option<&El>, mut v: Verdict) -> Verdict {
        if a.kind != "drag" || self.level == "off" {
            return v;
        }
        let Some(name) = to.map(|e| e.name.to_lowercase()) else { return v };
        let bin = ["geri dönüşüm kutusu", "recycle bin", "çöp kutusu", "trash"].iter().any(|w| name.contains(w));
        if bin && !self.session_allow.contains(&Self::key(a, to)) {
            v.escalate(Decision::Confirm, self.m("dropping it on the Recycle Bin deletes it".into(), "Geri Dönüşüm Kutusu'na bırakmak siler".into()));
        }
        v
    }

    pub fn check(&mut self, a: &Action, el: Option<&El>, snap: Option<&Snap>) -> Verdict {
        let mut v = Verdict::new();
        if self.level == "off" {
            return v;
        }
        let t = a.kind;
        if ["wait", "highlight", "done", "ask"].contains(&t) || (t == "clipboard" && a.op == "get") {
            return v;
        }
        let win = format!(
            "{} {}",
            snap.map(|s| s.active_window.as_str()).unwrap_or(""),
            snap.map(|s| s.active_process.as_str()).unwrap_or("")
        )
        .to_lowercase();

        for app in &self.block_apps {
            if !app.is_empty() && win.contains(app.as_str()) {
                let r = self.m(
                    format!("phase does not work in '{app}' (password manager / wallet)"),
                    format!("'{app}' penceresinde ajan çalışmaz (parola yöneticisi / cüzdan)"),
                );
                v.escalate(Decision::Block, r);
                return v;
            }
        }
        for app in &self.confirm_apps {
            if !app.is_empty() && contains_word(&win, app) {
                let r = self.m(format!("sensitive app/site: '{app}'"), format!("hassas uygulama/site: '{app}'"));
                v.escalate(Decision::Confirm, r);
                break;
            }
        }

        // the same action again and again → loop
        let tg = a.target.map(|t| format!("{t:?}")).unwrap_or_default();
        let sig = format!("{t}:{tg}:{}:{}", a.keys, a.text);
        if self.last_sig.as_deref() == Some(sig.as_str()) {
            self.repeat += 1;
        } else {
            self.last_sig = Some(sig);
            self.repeat = 1;
        }
        if self.repeat >= self.max_repeat {
            let n = self.repeat;
            let r = self.m(
                format!("the same action repeated {n} times (possible loop)"),
                format!("aynı eylem {n} kez tekrarlandı (döngü olabilir)"),
            );
            v.escalate(Decision::Confirm, r);
        }

        let name = el.map(|e| e.name.as_str()).unwrap_or("");
        if t == "click" && !name.is_empty() {
            if self.words.iter().any(|w| contains_word(name, w)) {
                let short: String = name.chars().take(40).collect();
                let r = self.m(
                    format!("the '{short}' button may do something irreversible"),
                    format!("'{short}' düğmesi geri alınamaz bir işlem olabilir"),
                );
                v.escalate(Decision::Confirm, r);
            }
        }
        if t == "type" {
            let focused = snap.and_then(|s| s.focused.as_ref());
            let target_pw = el.is_some_and(|e| e.password) || (el.is_none() && focused.is_some_and(|f| f.password));
            if target_pw {
                v.escalate(Decision::Confirm, self.m("typing into a password field".into(), "parola alanına yazma".into()));
            }
            for (pat, rx) in dangerous_re() {
                if rx.is_match(&a.text) {
                    let d = if self.level == "strict" { Decision::Block } else { Decision::Confirm };
                    let r = self.m(format!("dangerous command pattern: {pat}"), format!("tehlikeli komut kalıbı: {pat}"));
                    v.escalate(d, r);
                    break;
                }
            }
            if is_terminal(&win) && (a.enter || a.text.contains('\n')) {
                let d = if self.level == "balanced" { Decision::Review } else { Decision::Confirm };
                v.escalate(d, self.m("running a command in a terminal".into(), "terminalde komut çalıştırma".into()));
            }
        }
        if t == "key" {
            match a.keys.as_str() {
                "shift+delete" => v.escalate(
                    Decision::Confirm,
                    self.m("permanent delete (skips the Recycle Bin)".into(), "kalıcı silme (Geri Dönüşüm Kutusu'nu atlar)".into()),
                ),
                "ctrl+shift+delete" => {
                    v.escalate(Decision::Confirm, self.m("clearing browsing data".into(), "tarama verisini temizleme".into()))
                }
                _ => {}
            }
            if a.keys == "enter" && is_terminal(&win) {
                let d = if self.level == "balanced" { Decision::Review } else { Decision::Confirm };
                v.escalate(d, self.m("Enter in a terminal".into(), "terminalde Enter".into()));
            }
        }
        if t == "clipboard" && a.op == "set" {
            for (pat, rx) in dangerous_re() {
                if rx.is_match(&a.text) {
                    let d = if self.level == "strict" { Decision::Block } else { Decision::Confirm };
                    let r = self.m(format!("dangerous command pattern on the clipboard: {pat}"), format!("panoda tehlikeli komut kalıbı: {pat}"));
                    v.escalate(d, r);
                    break;
                }
            }
        }
        if t == "window" && a.op == "close" {
            v.escalate(Decision::Review, self.m("closing a window".into(), "pencere kapatma".into()));
        }
        if t == "key" && a.keys == "alt+f4" {
            v.escalate(Decision::Review, self.m("closing a window (Alt+F4)".into(), "pencere kapatma (Alt+F4)".into()));
        }
        if t == "launch" {
            let app = a.app.to_lowercase();
            if ["cmd", "powershell", "pwsh", "regedit", "diskpart", "bcdedit"].iter().any(|h| app.contains(h)) {
                v.escalate(Decision::Confirm, self.m(format!("opening a system tool: {app}"), format!("sistem aracı açma: {app}")));
            } else if self.level == "strict" {
                v.escalate(Decision::Review, self.m("opening an app".into(), "uygulama açma".into()));
            }
        }

        if v.decision == Decision::Confirm && self.session_allow.contains(&Self::key(a, el)) {
            v.decision = Decision::Allow;
            v.reason = self.m("the user allowed this for the session".into(), "kullanıcı bu oturum için izin verdi".into());
        }
        // no second-layer verifier in v0.4
        if v.decision == Decision::Review {
            v.decision = if self.level == "strict" { Decision::Confirm } else { Decision::Allow };
        }
        v
    }

    fn key(a: &Action, el: Option<&El>) -> String {
        format!("{}|{}", a.kind, el.map(|e| e.name.chars().take(40).collect::<String>()).unwrap_or_default())
    }

    pub fn remember_allow(&mut self, a: &Action, el: Option<&El>) {
        self.session_allow.insert(Self::key(a, el));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::normalize_action;
    use serde_json::json;

    fn el(role: &str, name: &str) -> El {
        El {
            id: 1,
            role: role.into(),
            name: name.into(),
            bbox: (0, 0, 10, 10),
            value: String::new(),
            enabled: true,
            focused: false,
            password: false,
            automation_id: String::new(),
        }
    }
    fn snap(win: &str, proc_: &str) -> Snap {
        Snap { active_window: win.into(), active_process: proc_.into(), ..Default::default() }
    }

    #[test]
    fn words() {
        assert!(contains_word("Gönder", "gönder"));
        assert!(contains_word("Send now", "send"));
        assert!(!contains_word("Sender settings", "send"));
        assert!(!contains_word("Yayınlandı", "yayınla"));
        assert!(contains_word("Empty Trash now", "empty trash"));
        assert!(contains_word("Run dialog", "run"));
        assert!(!contains_word("Running", "run"));
    }

    #[test]
    fn rules() {
        let mut s = Safety::new("balanced");
        let click = normalize_action(&json!({"type": "click", "id": 1})).unwrap();
        assert_eq!(s.check(&click, Some(&el("button", "Gönder")), None).decision, Decision::Confirm);
        assert_eq!(s.check(&click, Some(&el("button", "Kaydet")), None).decision, Decision::Allow);
        let ty = normalize_action(&json!({"type": "type", "text": "rm -rf /"})).unwrap();
        assert_eq!(s.check(&ty, None, None).decision, Decision::Confirm);
        let mut strict = Safety::new("strict");
        assert_eq!(strict.check(&ty, None, None).decision, Decision::Block);
        let any = normalize_action(&json!({"type": "key", "keys": "a"})).unwrap();
        assert_eq!(s.check(&any, None, Some(&snap("Bitwarden", "bitwarden.exe"))).decision, Decision::Block);
        assert_eq!(s.check(&any, None, Some(&snap("Ziraat Internet Şubesi", "chrome.exe"))).decision, Decision::Confirm);
        let del = normalize_action(&json!({"type": "key", "keys": "shift+delete"})).unwrap();
        assert_eq!(s.check(&del, None, None).decision, Decision::Confirm);
        let ps = normalize_action(&json!({"type": "launch", "app": "PowerShell"})).unwrap();
        assert_eq!(s.check(&ps, None, None).decision, Decision::Confirm);
        let mut pw = el("edit", "Password");
        pw.password = true;
        let t = normalize_action(&json!({"type": "type", "text": "x", "id": 1})).unwrap();
        assert_eq!(s.check(&t, Some(&pw), None).decision, Decision::Confirm);
        // session allow
        s.remember_allow(&click, Some(&el("button", "Gönder")));
        assert_eq!(s.check(&click, Some(&el("button", "Gönder")), None).decision, Decision::Allow);
        // loop detection
        let mut l = Safety::new("balanced");
        let k = normalize_action(&json!({"type": "key", "keys": "tab"})).unwrap();
        let ds: Vec<Decision> = (0..6).map(|_| l.check(&k, None, None).decision).collect();
        assert_eq!(ds[4], Decision::Allow);
        assert_eq!(ds[5], Decision::Confirm);
        // off
        let mut off = Safety::new("off");
        assert_eq!(off.check(&ty, None, None).decision, Decision::Allow);
    }
}
