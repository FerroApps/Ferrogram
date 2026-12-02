//! UI translations. English is the source language: the literals in the code
//! are the keys, and `es::ES` maps each one to its Spanish text.
//!
//! * `tr("Chats")` returns the text for the current language (or the key).
//! * `trf(tr("{count} members"), &[("count", &n)])` fills `{name}` placeholders.
//!   Translate whole sentences; never glue translated fragments. Plurals are
//!   separate strings picked in code.
//! * The language is one global (`set_lang`), read by every view on each
//!   `view` call, so a change in Settings applies at once.
//!
//! Tests guard the catalog: no duplicate keys, no empty values, the same
//! placeholders on both sides, and every `tr("…")` literal in `src/` has a
//! translation (so an untranslated new string fails CI).

pub mod es;

use std::collections::HashMap;
use std::fmt::{Display, Write as _};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// A language the UI can be shown in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Es,
}

/// The Settings choice: follow the system locale, or pin a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LangPref {
    #[default]
    System,
    En,
    Es,
}

impl LangPref {
    /// The value stored in `settings.ini`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::En => "en",
            Self::Es => "es",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "system" => Some(Self::System),
            "en" => Some(Self::En),
            "es" => Some(Self::Es),
            _ => None,
        }
    }

    /// The language this choice means right now.
    pub fn resolve(self) -> Lang {
        match self {
            Self::System => system_lang(),
            Self::En => Lang::En,
            Self::Es => Lang::Es,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(Lang::En as u8);

/// Make `lang` the language every later `tr` call uses.
pub fn set_lang(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// The language in use.
pub fn lang() -> Lang {
    if CURRENT.load(Ordering::Relaxed) == Lang::Es as u8 {
        Lang::Es
    } else {
        Lang::En
    }
}

/// The language the environment asks for. `FERRO_LANG=es|en` wins (screenshots
/// and tests), then the first non-empty of `LC_ALL`, `LC_MESSAGES`, `LANG`;
/// anything starting with `es` is Spanish, everything else English.
///
/// Windows has no locale variables set by default and this crate does not
/// depend on `windows-sys`, so there the fallback is English unless
/// `FERRO_LANG` is set.
pub fn system_lang() -> Lang {
    lang_from_lookup(|k| std::env::var(k).ok())
}

/// `system_lang` with the environment passed in (pure, testable).
fn lang_from_lookup(get: impl Fn(&str) -> Option<String>) -> Lang {
    if let Some(l) = get("FERRO_LANG").and_then(|v| lang_from_tag(&v)) {
        return l;
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Some(v) = get(key)
            && !v.trim().is_empty()
        {
            return lang_from_tag(&v).unwrap_or(Lang::En);
        }
    }
    Lang::En
}

/// `es_ES.UTF-8` -> Spanish, `en_US` / `C` / `POSIX` -> English; `None` for
/// anything that is not a locale tag at all (such as an empty value).
fn lang_from_tag(tag: &str) -> Option<Lang> {
    let t = tag.trim().to_ascii_lowercase();
    if t.is_empty() {
        None
    } else if t == "es" || t.starts_with("es_") || t.starts_with("es-") || t.starts_with("es.") {
        Some(Lang::Es)
    } else if t == "en" || t.starts_with("en_") || t.starts_with("en-") || t.starts_with("en.") {
        Some(Lang::En)
    } else {
        // `C`, `POSIX`, `fr_FR`, ...: not Spanish, so English.
        Some(Lang::En)
    }
}

/// Translate a source string into the current language. Missing keys fall back
/// to the English source.
pub fn tr(s: &'static str) -> &'static str {
    translate(lang(), s)
}

fn translate(lang: Lang, s: &'static str) -> &'static str {
    match lang {
        Lang::En => s,
        Lang::Es => es_map().get(s).copied().unwrap_or(s),
    }
}

/// Translate text this app produced earlier (a stored label such as
/// "Voice message"): an exact catalog key is replaced, anything else (names,
/// message text, formatted values) is returned unchanged.
pub fn tr_text(s: &str) -> String {
    match lang() {
        Lang::En => s.to_owned(),
        Lang::Es => es_map()
            .get(s)
            .map_or_else(|| s.to_owned(), |v| (*v).to_owned()),
    }
}

fn es_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| es::ES.iter().copied().collect())
}

/// Replace each `{name}` in `template` with the matching argument's text.
/// Unknown placeholders are left as they are.
pub fn trf(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        let name = &after[..end];
        match args.iter().find(|(k, _)| *k == name) {
            Some((_, value)) => {
                let _ = write!(out, "{value}");
            }
            None => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
fn placeholders(s: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            break;
        };
        names.push(after[..end].to_owned());
        rest = &after[end + 1..];
    }
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn catalog_has_no_duplicate_keys() {
        let mut seen = std::collections::HashSet::new();
        for (key, _) in es::ES {
            assert!(seen.insert(*key), "duplicate catalog key: {key}");
        }
    }

    #[test]
    fn catalog_has_no_empty_values() {
        for (key, value) in es::ES {
            assert!(!value.trim().is_empty(), "empty translation for {key:?}");
            assert!(!key.trim().is_empty(), "empty catalog key");
        }
    }

    #[test]
    fn placeholders_match_between_source_and_translation() {
        for (key, value) in es::ES {
            assert_eq!(
                placeholders(key),
                placeholders(value),
                "placeholders differ for {key:?}"
            );
        }
    }

    #[test]
    fn translate_uses_catalog_and_falls_back_to_source() {
        assert_eq!(translate(Lang::En, "Chats"), "Chats");
        assert_eq!(translate(Lang::Es, "Chats"), "Chats");
        assert_eq!(translate(Lang::Es, "Settings"), "Ajustes");
        assert_eq!(
            translate(Lang::Es, "not in the catalog"),
            "not in the catalog"
        );
    }

    #[test]
    fn trf_fills_named_placeholders() {
        let n = 3;
        assert_eq!(trf("{count} members", &[("count", &n)]), "3 members");
        assert_eq!(trf("{a}-{b}-{a}", &[("a", &"x"), ("b", &2)]), "x-2-x");
        // Unknown names stay visible so a typo is easy to spot.
        assert_eq!(trf("{nope}", &[("a", &1)]), "{nope}");
        assert_eq!(trf("no placeholders", &[]), "no placeholders");
    }

    #[test]
    fn lang_tags_are_parsed() {
        assert_eq!(lang_from_tag("es_ES.UTF-8"), Some(Lang::Es));
        assert_eq!(lang_from_tag("es"), Some(Lang::Es));
        assert_eq!(lang_from_tag("en_US.UTF-8"), Some(Lang::En));
        assert_eq!(lang_from_tag("C"), Some(Lang::En));
        assert_eq!(lang_from_tag("fr_FR"), Some(Lang::En));
        assert_eq!(lang_from_tag("  "), None);
        assert_eq!(LangPref::parse("es"), Some(LangPref::Es));
        assert_eq!(LangPref::parse("nope"), None);
        for p in [LangPref::System, LangPref::En, LangPref::Es] {
            assert_eq!(LangPref::parse(p.as_str()), Some(p));
        }
    }

    /// Every `tr("…")` literal under `src/` must have a catalog entry.
    #[test]
    fn every_source_string_is_translated() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs(&src, &mut files);
        let catalog: std::collections::HashSet<&str> = es::ES.iter().map(|(k, _)| *k).collect();
        let mut missing = Vec::new();
        for file in files {
            if file.components().any(|c| c.as_os_str() == "i18n") {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for literal in tr_literals(&text) {
                if !catalog.contains(literal.as_str()) {
                    missing.push(format!("{}: {literal:?}", file.display()));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "untranslated strings (add them to src/i18n/es.rs):\n{}",
            missing.join("\n")
        );
    }

    fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// The string literals passed to `tr(` (whitespace allowed before the quote).
    fn tr_literals(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while let Some(pos) = text[i..].find("tr(") {
            let at = i + pos;
            i = at + 3;
            // `str(`, `ptr(`, `trf(`: only a bare `tr` call counts.
            if at > 0 {
                let prev = bytes[at - 1];
                if prev.is_ascii_alphanumeric() || prev == b'_' {
                    continue;
                }
            }
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'"' {
                continue;
            }
            // Quotes and backslashes are ASCII, so byte scanning is safe on
            // the UTF-8 text; the literal is then sliced out as a whole.
            let mut k = j + 1;
            while k < bytes.len() && bytes[k] != b'"' {
                k += if bytes[k] == b'\\' { 2 } else { 1 };
            }
            let Some(raw) = text.get(j + 1..k.min(bytes.len())) else {
                break;
            };
            let lit = raw
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
            out.push(lit);
            i = k;
        }
        out
    }

    #[test]
    fn locale_comes_from_the_environment_in_order() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert_eq!(
            lang_from_lookup(env(&[("FERRO_LANG", "es"), ("LANG", "en_US")])),
            Lang::Es
        );
        assert_eq!(
            lang_from_lookup(env(&[("FERRO_LANG", "en"), ("LANG", "es_ES")])),
            Lang::En
        );
        assert_eq!(
            lang_from_lookup(env(&[("LC_ALL", ""), ("LANG", "es_MX.UTF-8")])),
            Lang::Es
        );
        assert_eq!(
            lang_from_lookup(env(&[("LC_ALL", "C"), ("LANG", "es_ES")])),
            Lang::En
        );
        assert_eq!(lang_from_lookup(env(&[("LC_MESSAGES", "es_ES")])), Lang::Es);
        assert_eq!(lang_from_lookup(env(&[])), Lang::En);
    }

    #[test]
    fn scanner_finds_plain_and_wrapped_calls() {
        let found = tr_literals(
            "a(tr(\"One\")); trf(tr(\"{n} two\"), &[]); ptr(\"no\"); str(\"no\");\n tr(\n    \"Wrapped\",\n)",
        );
        assert_eq!(found, vec!["One", "{n} two", "Wrapped"]);
    }
}
