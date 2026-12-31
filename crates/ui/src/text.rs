use std::{collections::HashMap, sync::Arc};
use windows_sys::Win32::Globalization::{
    GetUserDefaultLocaleName, GetUserDefaultUILanguage, LCIDToLocaleName,
};

const PACKS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/language_packs.rs"));
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("", "", ""),
    ("zh-Hans", "简体中文", "zh-CN"),
    ("zh-Hant", "繁體中文", "zh-TW"),
    ("en", "English", "en-US"),
    ("ja", "日本語", "ja-JP"),
    ("ko", "한국어", "ko-KR"),
    ("fr", "Français", "fr-FR"),
    ("de", "Deutsch", "de-DE"),
    ("es", "Español", "es-ES"),
    ("pt-BR", "Português (Brasil)", "pt-BR"),
    ("it", "Italiano", "it-IT"),
    ("ru", "Русский", "ru-RU"),
    ("tr", "Türkçe", "tr-TR"),
    ("hi", "हिन्दी", "hi-IN"),
    ("ar", "العربية", "ar-EG"),
];

fn system_language() -> String {
    let mut text = [0; 85];
    let mut n =
        unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, text.as_mut_ptr(), 85, 0) };
    if n <= 1 {
        n = unsafe { GetUserDefaultLocaleName(text.as_mut_ptr(), 85) };
    }
    String::from_utf16_lossy(&text[..n.saturating_sub(1).max(0) as usize])
}

pub fn resolve(code: &str, system: &str) -> &'static str {
    if !code.is_empty()
        && let Some(&(key, _, _)) = LANGUAGES
            .iter()
            .find(|(key, _, _)| code.eq_ignore_ascii_case(key))
    {
        return key;
    }
    let lower = system.to_ascii_lowercase();
    let mut parts = lower.split(['-', '_']);
    let lang = parts.next().unwrap_or_default();
    if lang == "zh" {
        let mut traditional = false;
        for part in parts {
            match part {
                "hant" | "cht" => return "zh-Hant",
                "hans" | "chs" => return "zh-Hans",
                "tw" | "hk" | "mo" => traditional = true,
                _ => {}
            }
        }
        return if traditional { "zh-Hant" } else { "zh-Hans" };
    }
    LANGUAGES
        .iter()
        .skip(1)
        .find(|(k, _, _)| k.split('-').next() == Some(lang))
        .map_or("en", |row| row.0)
}

#[derive(Clone)]
pub struct Locale {
    pub code: &'static str,
    pub culture: &'static str,
    pub name: &'static str,
    pub rtl: bool,
    values: Arc<HashMap<String, String>>,
}
impl Locale {
    pub fn new(code: &str) -> Self {
        let code = resolve(code, &system_language());
        let &(_, name, culture) = LANGUAGES
            .iter()
            .find(|row| row.0 == code)
            .expect("known language");
        let (_, packed) = PACKS
            .iter()
            .find(|row| row.0 == code)
            .expect("checked language pack");
        let bytes = miniz_oxide::inflate::decompress_to_vec_with_limit(packed, 1_048_576)
            .expect("embedded language");
        let values = serde_json::from_slice(&bytes).expect("validated catalog");
        Self {
            code,
            culture,
            name,
            rtl: code == "ar",
            values: Arc::new(values),
        }
    }
    pub fn lookup(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }
    pub fn has(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }
    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.values.get(key).map_or(key, String::as_str)
    }
    pub fn t(&self, key: &str) -> String {
        self.get(key).to_string()
    }
    pub fn format(&self, key: &str, args: &[&dyn std::fmt::Display]) -> String {
        // Parse placeholders only in trusted resources. User text containing
        // braces is never interpreted as a second formatting directive.
        let mut result = String::new();
        let mut rest = self.get(key);
        while let Some((before, tail)) = rest.split_once('{') {
            result.push_str(before);
            let Some((field, next)) = tail.split_once('}') else {
                result.push('{');
                rest = tail;
                break;
            };
            let index = field
                .split(':')
                .next()
                .and_then(|n| n.parse::<usize>().ok());
            if let Some(value) = index.and_then(|n| args.get(n)) {
                result.push_str(&value.to_string())
            } else {
                result.push('{');
                result.push_str(field);
                result.push('}');
            }
            rest = next;
        }
        result.push_str(rest);
        result
    }
    pub fn font(&self) -> &'static str {
        match self.code {
            "zh-Hans" => "Microsoft YaHei UI",
            "zh-Hant" => "Microsoft JhengHei UI",
            "ja" => "Yu Gothic UI",
            "ko" => "Malgun Gothic",
            "hi" => "Nirmala UI",
            _ => "Segoe UI",
        }
    }
}

#[test]
fn languages_are_complete() {
    assert_eq!(resolve("", "zh-HK"), "zh-Hant");
    assert_eq!(resolve("", "zh_CN"), "zh-Hans");
    assert_eq!(resolve("", "pt-PT"), "pt-BR");
    assert_eq!(resolve("ja", "en"), "ja");
    assert_eq!(LANGUAGES.len(), 15);
    for &(code, _, _) in &LANGUAGES[1..] {
        let l = Locale::new(code);
        assert!(l.values.len() > 585);
        assert!(l.has("Guide.Basic") && l.has("ActiveProtectionHelp"));
        assert!(l.format("Minutes", &[&42]).contains("42"));
    }
}
