//! Data-driven offline localization catalogs for JetMan.
//!
//! Every user-facing string (including English) lives in `locales/<tag>.json` so UI
//! code references semantic keys (`nav.traffic`, `settings.language.title`, ...) with
//! zero hardcoded display copy and full key/placeholder parity verified by tests.

use std::{collections::HashMap, sync::LazyLock};

type Catalog = HashMap<String, String>;

pub struct Language {
    pub tag: &'static str,
    pub native_name: &'static str,
    catalog: &'static LazyLock<Catalog>,
}

impl Language {
    /// Looks up a static localized string by semantic key, falling back to `en` then the key.
    pub fn tr<'a>(&'static self, key: &'a str) -> &'a str {
        if let Some(val) = self.catalog.get(key) {
            return val.as_str();
        }
        if let Some(val) = ENGLISH.catalog.get(key) {
            return val.as_str();
        }
        key
    }

    /// Formats a localized template string replacing `{name}` placeholders cleanly.
    pub fn fmt(&'static self, key: &str, args: &[(&str, &str)]) -> String {
        let mut out = self.tr(key).to_string();
        for (name, val) in args {
            out = out.replace(&format!("{{{name}}}"), val);
        }
        out
    }
}

macro_rules! define_language {
    ($ident:ident, $tag:literal, $name:literal) => {
        static $ident: Language = {
            static DATA: LazyLock<Catalog> = LazyLock::new(|| {
                serde_json::from_str(include_str!(concat!("../locales/", $tag, ".json")))
                    .expect(concat!("invalid embedded locale catalog: ", $tag))
            });
            Language {
                tag: $tag,
                native_name: $name,
                catalog: &DATA,
            }
        };
    };
}

define_language!(EN_LANG, "en", "English");
define_language!(ZH_CN_LANG, "zh-CN", "简体中文");
define_language!(ZH_TW_LANG, "zh-TW", "繁體中文");
define_language!(JA_LANG, "ja", "日本語");
define_language!(KO_LANG, "ko", "한국어");

pub static ENGLISH: &Language = &EN_LANG;

pub static LANGUAGES: &[&Language] = &[&EN_LANG, &ZH_CN_LANG, &ZH_TW_LANG, &JA_LANG, &KO_LANG];

/// Matches BCP-47 tags and POSIX locale identifiers (e.g. `zh-Hans-CN`, `zh_TW.UTF-8`, `ja-JP`).
pub fn lookup(input: &str) -> Option<&'static Language> {
    let raw = input.trim().split(['.', '@']).next()?.to_ascii_lowercase();
    if raw.is_empty() || raw == "system" {
        return None;
    }
    let mut parts = raw.split(['-', '_']);
    let tag = match parts.next()? {
        "zh" => {
            let mut traditional = false;
            for part in parts {
                match part {
                    "hant" | "tw" | "hk" | "mo" => {
                        traditional = true;
                        break;
                    }
                    "hans" | "cn" | "sg" => {
                        traditional = false;
                        break;
                    }
                    _ => {}
                }
            }
            if traditional { "zh-TW" } else { "zh-CN" }
        }
        "jp" | "ja" => "ja",
        "kr" | "ko" => "ko",
        "en" => "en",
        other => other,
    };
    LANGUAGES.iter().copied().find(|l| l.tag == tag)
}

/// Resolves the active language from user preference (`"system"` or explicit tag) plus OS locales.
pub fn resolve(
    preference: &str,
    system_locales: impl IntoIterator<Item = impl AsRef<str>>,
) -> &'static Language {
    lookup(preference)
        .or_else(|| system_locales.into_iter().find_map(|s| lookup(s.as_ref())))
        .unwrap_or(ENGLISH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn extract_placeholders(text: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '{' {
                let mut name = String::new();
                for inner in chars.by_ref() {
                    if inner == '}' {
                        if !name.is_empty() {
                            out.insert(name);
                        }
                        break;
                    }
                    name.push(inner);
                }
            }
        }
        out
    }

    #[test]
    fn all_locale_catalogs_have_exact_key_and_placeholder_parity() {
        let base_keys: BTreeSet<&String> = ENGLISH.catalog.keys().collect();
        assert!(!base_keys.is_empty(), "en.json must not be empty");

        for lang in LANGUAGES {
            let keys: BTreeSet<&String> = lang.catalog.keys().collect();
            let missing: Vec<_> = base_keys.difference(&keys).collect();
            let extra: Vec<_> = keys.difference(&base_keys).collect();
            assert!(
                missing.is_empty(),
                "locale `{}` missing keys: {:?}",
                lang.tag,
                missing
            );
            assert!(
                extra.is_empty(),
                "locale `{}` has unknown extra keys: {:?}",
                lang.tag,
                extra
            );
            for (k, base_val) in ENGLISH.catalog.iter() {
                let val = lang.catalog.get(k).unwrap();
                assert!(
                    !val.trim().is_empty(),
                    "locale `{}` has empty value for `{k}`",
                    lang.tag
                );
                assert_eq!(
                    extract_placeholders(base_val),
                    extract_placeholders(val),
                    "locale `{}` placeholder mismatch on key `{k}`",
                    lang.tag
                );
            }
        }
    }

    #[test]
    fn resolves_bcp47_and_posix_locale_tags() {
        assert_eq!(lookup("zh-CN").unwrap().tag, "zh-CN");
        assert_eq!(lookup("zh_Hans_HK.UTF-8").unwrap().tag, "zh-CN");
        assert_eq!(lookup("zh-Hant-TW").unwrap().tag, "zh-TW");
        assert_eq!(lookup("zh_HK").unwrap().tag, "zh-TW");
        assert_eq!(lookup("ja-JP").unwrap().tag, "ja");
        assert_eq!(lookup("ko_KR.UTF-8").unwrap().tag, "ko");
        assert_eq!(resolve("system", ["fr-FR", "zh-CN"]).tag, "zh-CN");
        assert_eq!(resolve("system", ["fr-FR"]).tag, "en");
    }
}
