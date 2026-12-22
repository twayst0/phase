//! The languages phase listens to and speaks (phase 1). Recognition is the browser's, the voices are
//! Edge's or Windows' own: a language costs phase one line here (and one in `langs.ts`), not a
//! megabyte.

/// (setting, BCP-47 tag, name in English)
pub const ALL: &[(&str, &str, &str)] = &[
    ("tr", "tr-TR", "Turkish"),
    ("en", "en-US", "English"),
    ("en-GB", "en-GB", "British English"),
    ("de", "de-DE", "German"),
    ("fr", "fr-FR", "French"),
    ("es", "es-ES", "Spanish"),
    ("es-MX", "es-MX", "Latin American Spanish"),
    ("it", "it-IT", "Italian"),
    ("pt-BR", "pt-BR", "Brazilian Portuguese"),
    ("pt", "pt-PT", "Portuguese"),
    ("nl", "nl-NL", "Dutch"),
    ("pl", "pl-PL", "Polish"),
    ("ru", "ru-RU", "Russian"),
    ("uk", "uk-UA", "Ukrainian"),
    ("ar", "ar-SA", "Arabic"),
    ("az", "az-AZ", "Azerbaijani"),
    ("fa", "fa-IR", "Persian"),
    ("hi", "hi-IN", "Hindi"),
    ("ur", "ur-PK", "Urdu"),
    ("bn", "bn-BD", "Bengali"),
    ("id", "id-ID", "Indonesian"),
    ("ms", "ms-MY", "Malay"),
    ("vi", "vi-VN", "Vietnamese"),
    ("th", "th-TH", "Thai"),
    ("zh", "zh-CN", "Chinese (Simplified)"),
    ("zh-TW", "zh-TW", "Chinese (Traditional)"),
    ("ja", "ja-JP", "Japanese"),
    ("ko", "ko-KR", "Korean"),
    ("el", "el-GR", "Greek"),
    ("bg", "bg-BG", "Bulgarian"),
    ("ro", "ro-RO", "Romanian"),
    ("hu", "hu-HU", "Hungarian"),
    ("cs", "cs-CZ", "Czech"),
    ("sk", "sk-SK", "Slovak"),
    ("hr", "hr-HR", "Croatian"),
    ("sr", "sr-RS", "Serbian"),
    ("sl", "sl-SI", "Slovenian"),
    ("sq", "sq-AL", "Albanian"),
    ("sv", "sv-SE", "Swedish"),
    ("da", "da-DK", "Danish"),
    ("nb", "nb-NO", "Norwegian"),
    ("fi", "fi-FI", "Finnish"),
    ("he", "he-IL", "Hebrew"),
    ("ka", "ka-GE", "Georgian"),
    ("kk", "kk-KZ", "Kazakh"),
    ("uz", "uz-UZ", "Uzbek"),
    ("ta", "ta-IN", "Tamil"),
    ("sw", "sw-KE", "Swahili"),
];

fn find(code: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let c = code.trim();
    ALL.iter()
        .find(|l| l.0.eq_ignore_ascii_case(c) || l.1.eq_ignore_ascii_case(c))
        .or_else(|| ALL.iter().find(|l| l.0.eq_ignore_ascii_case(c.split(['-', '_']).next().unwrap_or(""))))
}

pub fn known(code: &str) -> bool {
    ALL.iter().any(|l| l.0 == code)
}

/// "de" → "de-DE"; an unknown one stays as it is.
pub fn bcp47(code: &str) -> String {
    find(code).map(|l| if code.contains('-') && !l.0.eq_ignore_ascii_case(code) { code.to_string() } else { l.1.to_string() }).unwrap_or_else(|| code.to_string())
}

pub fn name(code: &str) -> Option<&'static str> {
    find(code).map(|l| l.2)
}

/// What whisper calls it ("nb" → "no", "zh-TW" → "zh"); "auto" when it is not one of ours.
pub fn whisper(code: &str) -> String {
    match find(code).map(|l| l.0) {
        Some("nb") => "no".into(),
        Some(c) => c.split('-').next().unwrap_or("auto").to_string(),
        None => "auto".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags() {
        assert_eq!((bcp47("de").as_str(), bcp47("pt-BR").as_str(), bcp47("de-AT").as_str(), bcp47("xx").as_str()), ("de-DE", "pt-BR", "de-AT", "xx"));
        assert_eq!((whisper("nb").as_str(), whisper("zh-TW").as_str(), whisper("").as_str(), whisper("tr").as_str()), ("no", "zh", "auto", "tr"));
        assert_eq!((name("ja"), name("fil")), (Some("Japanese"), None));
        assert!(ALL.len() >= 45);
    }
}
