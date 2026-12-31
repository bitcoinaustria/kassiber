//! Localization from the shared i18next bundles (`assets/i18n/locales/{en,de}` at the repository
//! root) plus thin regional overlays (`assets/i18n/overlays/{de-DE,de-CH}.json`), embedded at
//! build time.
//!
//! The subset of i18next the bundles use: namespaces (`"transactions:table.title"`, default
//! `common`), nested keys, `{{name}}` interpolation, and CLDR cardinal plurals (`_zero` / `_one` /
//! `_two` / `_few` / `_many` / `_other`) picked by a `count` argument. Regional German variants
//! (`de-DE`, `de-CH`) layer their vocabulary overrides on top of the Austrian German base (`de`),
//! and `de-CH` additionally converts `ß`/`ẞ` to `ss`/`SS`. A key missing in a non-English locale
//! falls back to English, as `fallbackLng: "en"` does; a key missing in both renders as the key
//! itself, so gaps stay visible. Every miss is recorded (`missing()`), and `--i18n-report <file>`
//! writes them out on exit.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use serde_json::Value;

/// CLDR cardinal plural categories matching i18next v4 key suffixes.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL_SUFFIXES: [&'static str; 6] =
        ["_zero", "_one", "_two", "_few", "_many", "_other"];

    pub const fn suffix(self) -> &'static str {
        match self {
            PluralCategory::Zero => "_zero",
            PluralCategory::One => "_one",
            PluralCategory::Two => "_two",
            PluralCategory::Few => "_few",
            PluralCategory::Many => "_many",
            PluralCategory::Other => "_other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    /// Austrian German (`de-AT`), stored as `"de"` for backward compatibility.
    De,
    /// German (Germany, `de-DE`): thin regional overlay on top of `De`.
    DeDe,
    /// Swiss High German (`de-CH`): thin regional overlay on top of `De`, without `ß`.
    DeCh,
}

impl Lang {
    /// Rune reads the user's preferred UI languages on Windows, macOS and Linux.
    /// Only the first preference decides. Unsupported languages fall back to English.
    pub fn system() -> Self {
        static SYSTEM: OnceLock<Lang> = OnceLock::new();
        *SYSTEM.get_or_init(|| {
            // Unit-test scenes have a fixed starting language on every build host.
            if cfg!(test) {
                return Self::En;
            }
            Self::from_system_tag(rune::system_languages().first().map(String::as_str))
        })
    }

    fn from_system_tag(tag: Option<&str>) -> Self {
        let Some(tag) = tag else { return Self::En };
        // Rune strips POSIX encodings. BCP 47 may also include a script or extensions.
        let mut parts = tag.split(['-', '_']);
        let language = parts.next().unwrap_or_default();
        let mut region = parts.next();
        if region.is_some_and(|part| part.len() == 4) {
            region = parts.next();
        }
        region
            .and_then(|r| Self::parse(&format!("{language}-{r}")))
            .or_else(|| Self::parse(language))
            .unwrap_or(Self::En)
    }

    /// Stored preference / CLI code (`"en"`, `"de"`, `"de-DE"`, `"de-CH"`).
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
            Lang::DeDe => "de-DE",
            Lang::DeCh => "de-CH",
        }
    }

    /// BCP 47 tag (`"en"`, `"de-AT"`, `"de-DE"`, `"de-CH"`).
    #[allow(dead_code)]
    pub fn bcp47(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de-AT",
            Lang::DeDe => "de-DE",
            Lang::DeCh => "de-CH",
        }
    }

    /// Parses a stored code or BCP 47 tag (case-insensitive, `-` or `_`).
    pub fn parse(code: &str) -> Option<Lang> {
        let normalized = code.trim().replace('_', "-").to_ascii_lowercase();
        match normalized.as_str() {
            "en" | "en-us" | "en-gb" => Some(Lang::En),
            "de" | "de-at" => Some(Lang::De),
            "de-de" => Some(Lang::DeDe),
            "de-ch" => Some(Lang::DeCh),
            _ => None,
        }
    }

    /// The native label the language switcher shows (`SUPPORTED_LANGUAGES`).
    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::De => "Deutsch (Österreich)",
            Lang::DeDe => "Deutsch (Deutschland)",
            Lang::DeCh => "Deutsch (Schweiz)",
        }
    }

    /// Whether this language is any German variant (`de-AT`, `de-DE`, or `de-CH`).
    pub const fn is_german(self) -> bool {
        matches!(self, Lang::De | Lang::DeDe | Lang::DeCh)
    }

    /// The full-bundle base language (`DeDe` and `DeCh` layer over `De`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn base(self) -> Lang {
        match self {
            Lang::En => Lang::En,
            Lang::De | Lang::DeDe | Lang::DeCh => Lang::De,
        }
    }

    /// CLDR cardinal plural category for `count`.
    /// Adding a language with additional categories (e.g. French `0..=1`, Slavic `few`/`many`,
    /// Japanese `other`-only) only requires extending this match and `required_plural_categories`.
    pub fn plural_category(self, count: f64) -> PluralCategory {
        match self {
            Lang::En | Lang::De | Lang::DeDe | Lang::DeCh => {
                if count == 1.0 {
                    PluralCategory::One
                } else {
                    PluralCategory::Other
                }
            }
        }
    }

    /// Cardinal plural categories required for every plural stem in this language's bundles.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn required_plural_categories(self) -> &'static [PluralCategory] {
        match self {
            Lang::En | Lang::De | Lang::DeDe | Lang::DeCh => {
                &[PluralCategory::One, PluralCategory::Other]
            }
        }
    }

    /// All languages offered in the UI switcher.
    pub const ALL: [Lang; 4] = [Lang::En, Lang::De, Lang::DeDe, Lang::DeCh];
    /// Base languages that ship full namespace directories under `assets/i18n/locales/`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const BASE: [Lang; 2] = [Lang::En, Lang::De];
}

macro_rules! bundles {
    ($lang:literal: $($ns:literal),* $(,)?) => {
        &[$(($ns, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/i18n/locales/", $lang, "/", $ns, ".json")))),*]
    };
}

const EN: &[(&str, &str)] = bundles!("en": "assistant", "chainAnalysis", "chrome", "common", "connections", "custodyGaps", "journals", "keyExposure", "nav", "onboarding", "overview", "privacyMirror", "reports", "review", "search", "settings", "sourceFunds", "transactions");
const DE: &[(&str, &str)] = bundles!("de": "assistant", "chainAnalysis", "chrome", "common", "connections", "custodyGaps", "journals", "keyExposure", "nav", "onboarding", "overview", "privacyMirror", "reports", "review", "search", "settings", "sourceFunds", "transactions");
const DE_DE_OVERLAY: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/i18n/overlays/de-DE.json"
));
const DE_CH_OVERLAY: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/i18n/overlays/de-CH.json"
));

type Table = HashMap<String, String>;

fn flatten(prefix: &str, v: &Value, out: &mut Table) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                flatten(
                    &if prefix.ends_with(':') {
                        format!("{prefix}{k}")
                    } else {
                        format!("{prefix}.{k}")
                    },
                    v,
                    out,
                );
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                flatten(&format!("{prefix}.{i}"), v, out);
            }
        }
        Value::String(s) => {
            out.insert(prefix.to_owned(), s.clone());
        }
        other => {
            out.insert(prefix.to_owned(), other.to_string());
        }
    }
}

fn apply_overlay(src: &str, name: &str, out: &mut Table) {
    let v: Value =
        serde_json::from_str(src).unwrap_or_else(|e| panic!("locale overlay {name}: {e}"));
    let obj = v
        .as_object()
        .unwrap_or_else(|| panic!("locale overlay {name}: expected JSON object"));
    for (k, val) in obj {
        let s = val
            .as_str()
            .unwrap_or_else(|| panic!("locale overlay {name} key {k}: expected string"));
        out.insert(k.clone(), s.to_owned());
    }
}

// A first frame needs only a few of the embedded namespaces. Parse each on
// first use, keeping the regional overrides and translated strings for later frames.
struct Namespace {
    source: &'static str,
    entries: OnceLock<Table>,
}

struct Catalog {
    bundles: HashMap<&'static str, Namespace>,
    overrides: Table,
}

fn catalog(lang: Lang) -> &'static Catalog {
    static EN_T: OnceLock<Catalog> = OnceLock::new();
    static DE_T: OnceLock<Catalog> = OnceLock::new();
    static DE_DE_T: OnceLock<Catalog> = OnceLock::new();
    static DE_CH_T: OnceLock<Catalog> = OnceLock::new();
    let slot = match lang {
        Lang::En => &EN_T,
        Lang::De => &DE_T,
        Lang::DeDe => &DE_DE_T,
        Lang::DeCh => &DE_CH_T,
    };
    slot.get_or_init(|| {
        let sources = if lang == Lang::En { EN } else { DE };
        let bundles = sources
            .iter()
            .map(|&(ns, source)| {
                (
                    ns,
                    Namespace {
                        source,
                        entries: OnceLock::new(),
                    },
                )
            })
            .collect();
        let mut overrides = Table::new();
        if matches!(lang, Lang::DeDe | Lang::DeCh) {
            apply_overlay(DE_DE_OVERLAY, "de-DE", &mut overrides);
        }
        if lang == Lang::DeCh {
            apply_overlay(DE_CH_OVERLAY, "de-CH", &mut overrides);
        }
        Catalog { bundles, overrides }
    })
}

fn namespace(lang: Lang, ns: &str) -> Option<&'static Table> {
    let c = catalog(lang);
    let bundle = c.bundles.get(ns)?;
    Some(bundle.entries.get_or_init(|| {
        let v: Value = serde_json::from_str(bundle.source)
            .unwrap_or_else(|e| panic!("locale bundle {ns}: {e}"));
        let prefix = format!("{ns}:");
        let mut t = Table::new();
        flatten(&prefix, &v, &mut t);
        for (k, v) in &c.overrides {
            if k.starts_with(&prefix) {
                t.insert(k.clone(), v.clone());
            }
        }
        if lang == Lang::DeCh {
            for val in t.values_mut() {
                if val.contains(['ß', 'ẞ']) {
                    *val = val.replace('ß', "ss").replace('ẞ', "SS");
                }
            }
        }
        t
    }))
}

thread_local! {
    static LANG: Cell<Lang> = const { Cell::new(Lang::En) };
    static MISSING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// The language views render in; set from the app's preference before each view.
pub fn set_lang(lang: Lang) {
    LANG.with(|l| l.set(lang));
}

pub fn lang() -> Lang {
    LANG.with(|l| l.get())
}

/// `ns:key` lookups that fell back to English (`de:` prefix) or to the key itself (`*:` prefix).
pub fn missing() -> Vec<String> {
    MISSING.with(|m| m.borrow().iter().cloned().collect())
}

fn qualify(key: &str) -> Cow<'_, str> {
    if key.contains(':') {
        Cow::Borrowed(key)
    } else {
        Cow::Owned(format!("common:{key}"))
    }
}

fn raw(key: &str, lang: Lang) -> Option<&'static str> {
    namespace(lang, key.split_once(':')?.0)?
        .get(key)
        .map(String::as_str)
}

fn lookup_in(key: &str, lang: Lang) -> Option<&'static str> {
    if let Some(s) = raw(key, lang) {
        return Some(s);
    }
    if lang != Lang::En
        && let Some(s) = raw(key, Lang::En)
    {
        MISSING.with(|m| m.borrow_mut().insert(format!("{}:{key}", lang.code())));
        return Some(s);
    }
    None
}

fn lookup(key: &str) -> Option<&'static str> {
    lookup_in(key, lang())
}

/// Plural key for `count` using CLDR cardinal categories (`_zero` exact-zero override when the
/// bundle ships one, then `lang.plural_category(count)`, then `_other` fallback).
fn plural_key_in(key: &str, count: f64, lang: Lang) -> Option<&'static str> {
    if count == 0.0
        && let Some(s) = lookup_in(&format!("{key}_zero"), lang)
    {
        return Some(s);
    }
    let cat = lang.plural_category(count);
    if let Some(s) = lookup_in(&format!("{key}{}", cat.suffix()), lang) {
        return Some(s);
    }
    if cat != PluralCategory::Other {
        return lookup_in(&format!("{key}_other"), lang);
    }
    None
}

fn plural_key(key: &str, count: f64) -> Option<&'static str> {
    plural_key_in(key, count, lang())
}

fn interpolate(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        // `{{name, format}}` keeps the name; formats are applied by callers before passing.
        let name = after[..end].split(',').next().unwrap_or("").trim();
        match args.iter().find(|(k, _)| *k == name) {
            Some((_, v)) => out.push_str(v),
            None => {
                out.push_str("{{");
                out.push_str(&after[..end]);
                out.push_str("}}");
            }
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Translates `key` in a specific language (`"ns:path"`, or `"path"` in `common`).
pub fn t_in(key: &str, lang: Lang) -> String {
    tr_in(key, lang, &[])
}

/// Translates with interpolation arguments in a specific language.
pub fn tr_in(key: &str, lang: Lang, args: &[(&str, &str)]) -> String {
    let key = qualify(key);
    let count = args
        .iter()
        .find(|(k, _)| *k == "count")
        .and_then(|(_, v)| v.replace([',', '.', '\u{a0}', ' '], "").parse::<f64>().ok());
    let found = count
        .and_then(|n| plural_key_in(&key, n, lang))
        .or_else(|| lookup_in(&key, lang));
    match found {
        Some(s) => interpolate(s, args),
        None => {
            MISSING.with(|m| m.borrow_mut().insert(format!("*:{key}")));
            key.into_owned()
        }
    }
}

/// Translates `key` (`"ns:path"`, or `"path"` in `common`).
pub fn t(key: &str) -> String {
    tr(key, &[])
}

/// Translates with interpolation arguments. A `count` argument that parses as a number picks
/// the plural form.
pub fn tr(key: &str, args: &[(&str, &str)]) -> String {
    tr_in(key, lang(), args)
}

/// Translates with a count (formatted with the language's grouping) and other arguments.
pub fn tc(key: &str, count: usize, args: &[(&str, &str)]) -> String {
    let n = crate::format::count_in(count, lang());
    let mut all: Vec<(&str, &str)> = vec![("count", n.as_str())];
    all.extend_from_slice(args);
    let key_q = qualify(key);
    let found = plural_key(&key_q, count as f64).or_else(|| lookup(&key_q));
    match found {
        Some(s) => interpolate(s, &all),
        None => {
            MISSING.with(|m| m.borrow_mut().insert(format!("*:{key_q}")));
            key_q.into_owned()
        }
    }
}

/// Whether a key exists in the current language or English.
pub fn has(key: &str) -> bool {
    let key = qualify(key);
    raw(&key, lang()).is_some() || raw(&key, Lang::En).is_some()
}

#[cfg(test)]
mod tests;
