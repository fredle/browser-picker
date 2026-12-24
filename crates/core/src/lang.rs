//! The 14 languages and the one place that decides which to use.

use windows::Win32::Globalization::{
    GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
};
use windows::core::PWSTR;

/// For test runs and screenshots: a language code such as `de` or `zh-Hant`.
pub const LANG_ENV: &str = "BROWSER_PICKER_LANG";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
    Fr,
    Es,
    It,
    Pt,
    Nl,
    Pl,
    Tr,
    Ru,
    Ja,
    Ko,
    ZhHans,
    ZhHant,
}

impl Lang {
    pub const ALL: [Lang; 14] = [
        Lang::En,
        Lang::De,
        Lang::Fr,
        Lang::Es,
        Lang::It,
        Lang::Pt,
        Lang::Nl,
        Lang::Pl,
        Lang::Tr,
        Lang::Ru,
        Lang::Ja,
        Lang::Ko,
        Lang::ZhHans,
        Lang::ZhHant,
    ];

    /// Maps `de`, `pt-BR`, `zh-Hant-TW` and the like; unknown gets English.
    pub fn from_locale(locale: &str) -> Lang {
        let lower = locale.to_ascii_lowercase();
        let mut parts = lower.split(['-', '_']);
        match parts.next().unwrap_or("") {
            "de" => Lang::De,
            "fr" => Lang::Fr,
            "es" => Lang::Es,
            "it" => Lang::It,
            "pt" => Lang::Pt,
            "nl" => Lang::Nl,
            "pl" => Lang::Pl,
            "tr" => Lang::Tr,
            "ru" => Lang::Ru,
            "ja" => Lang::Ja,
            "ko" => Lang::Ko,
            "zh" if parts.any(|p| ["hant", "tw", "hk", "mo"].contains(&p)) => Lang::ZhHant,
            "zh" => Lang::ZhHans,
            _ => Lang::En,
        }
    }

    /// The language Windows is displayed in (read once).
    pub fn system() -> Lang {
        static LANG: std::sync::OnceLock<Lang> = std::sync::OnceLock::new();
        *LANG.get_or_init(|| Lang::from_locale(&system_locale()))
    }
}

/// Windows' display language as a locale name. This is the language of
/// Windows' own menus, not the regional format (dates, currency), which many
/// people set to another country.
pub fn system_locale() -> String {
    if let Ok(forced) = std::env::var(LANG_ENV)
        && !forced.is_empty()
    {
        return forced;
    }
    unsafe {
        let (mut count, mut len) = (0u32, 0u32);
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_ok()
            && len > 1
        {
            let mut buf = vec![0u16; len as usize];
            if GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
            )
            .is_ok()
            {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
                if end > 0 {
                    return String::from_utf16_lossy(&buf[..end]);
                }
            }
        }
        let mut buf = [0u16; 85];
        let n = GetUserDefaultLocaleName(&mut buf);
        if n > 1 {
            String::from_utf16_lossy(&buf[..n as usize - 1])
        } else {
            "en".to_owned()
        }
    }
}

/// Fills `{key}` placeholders.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_owned();
    for (key, value) in values {
        text = text.replace(&format!("{{{key}}}"), value);
    }
    text
}

/// Splits `plain **bold** plain` into (text, bold) runs.
pub fn runs(text: &str) -> Vec<(&str, bool)> {
    text.split("**")
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .map(|(i, s)| (s, i % 2 == 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_map() {
        for (locale, lang) in [
            ("de", Lang::De),
            ("pt-BR", Lang::Pt),
            ("zh-Hant-TW", Lang::ZhHant),
            ("zh-HK", Lang::ZhHant),
            ("zh-CN", Lang::ZhHans),
            ("zh", Lang::ZhHans),
            ("sv-SE", Lang::En),
            ("", Lang::En),
        ] {
            assert_eq!(Lang::from_locale(locale), lang, "{locale}");
        }
        assert!(!system_locale().is_empty());
    }

    #[test]
    fn runs_split_on_bold_markers() {
        assert_eq!(
            runs("a **b** c"),
            vec![("a ", false), ("b", true), (" c", false)]
        );
        assert_eq!(runs("**b** c"), vec![("b", true), (" c", false)]);
    }

    #[test]
    fn placeholders() {
        assert_eq!(fill("{a} and {b}", &[("a", "1"), ("b", "2")]), "1 and 2");
    }
}
