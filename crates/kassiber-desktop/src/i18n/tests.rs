//! The bundles themselves: both languages ship the same namespaces with the same keys, each
//! object declares a key once, and every namespace on disk is embedded. Ported from the web
//! app's `locales.test.ts` and `i18n.test.ts`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;

fn locales_dir() -> PathBuf {
    PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/i18n/locales"
    ))
}

/// The `*.json` namespaces of one locale directory, sorted.
fn namespaces_on_disk(lang: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(locales_dir().join(lang))
        .unwrap_or_else(|e| panic!("{lang}: {e}"))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
        .collect();
    names.sort();
    names
}

fn embedded(lang: Lang) -> &'static [(&'static str, &'static str)] {
    match lang.base() {
        Lang::En => EN,
        Lang::De | Lang::DeDe | Lang::DeCh => DE,
    }
}

/// Splits a leaf key into `(plural_stem, suffix)` if it ends with a CLDR plural suffix.
fn split_plural(key: &str) -> Option<(&str, &'static str)> {
    PluralCategory::ALL_SUFFIXES
        .iter()
        .find_map(|&suffix| key.strip_suffix(suffix).map(|stem| (stem, suffix)))
}

/// Dotted leaf paths of a bundle, sorted; arrays are leaves (`leafKeys` in `i18n.test.ts`).
fn leaf_keys(prefix: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                leaf_keys(&path, v, out);
            }
        }
        _ => out.push(prefix.to_owned()),
    }
}

/// Every object path that declares the same key more than once, e.g. `privacy.evidence`.
/// A JSON parser keeps one of the values and silently drops the other, so this reads the raw
/// text: one `seen` set per open object, and a string followed by `:` is a key.
fn duplicate_key_paths(json: &str) -> Vec<String> {
    let bytes = json.as_bytes();
    let mut duplicates: Vec<String> = Vec::new();
    let mut stack: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut current: Option<String> = None;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                assert!(i < bytes.len(), "unterminated string in bundle");
                let value = json[start..i].to_owned();
                i += 1;
                let mut probe = i;
                while probe < bytes.len() && bytes[probe].is_ascii_whitespace() {
                    probe += 1;
                }
                if bytes.get(probe) == Some(&b':') {
                    if let Some((path, seen)) = stack.last_mut()
                        && !seen.insert(value.clone())
                    {
                        let dup = if path.is_empty() {
                            value.clone()
                        } else {
                            format!("{path}.{value}")
                        };
                        if !duplicates.contains(&dup) {
                            duplicates.push(dup);
                        }
                    }
                    current = Some(value);
                }
                continue;
            }
            b'{' => {
                let parent = stack.last().map(|(p, _)| p.clone()).unwrap_or_default();
                let path = match current.take() {
                    Some(key) if parent.is_empty() => key,
                    Some(key) => format!("{parent}.{key}"),
                    None => parent,
                };
                stack.push((path, BTreeSet::new()));
            }
            b'}' => {
                stack.pop();
                current = None;
            }
            _ => {}
        }
        i += 1;
    }
    duplicates
}

#[test]
fn every_language_ships_the_same_namespaces_and_embeds_them_all() {
    let mut dirs: Vec<String> = std::fs::read_dir(locales_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    dirs.sort();
    let mut codes: Vec<String> = Lang::BASE.iter().map(|l| l.code().to_owned()).collect();
    codes.sort();
    assert_eq!(
        dirs, codes,
        "a bundle directory for every base language, and no other"
    );
    let reference = namespaces_on_disk(Lang::En.code());
    assert!(reference.len() > 10, "{reference:?}");
    for lang in Lang::BASE {
        assert_eq!(
            namespaces_on_disk(lang.code()),
            reference,
            "{} namespaces must match en",
            lang.code()
        );
        let mut built: Vec<String> = embedded(lang)
            .iter()
            .map(|(ns, _)| (*ns).to_owned())
            .collect();
        built.sort();
        assert_eq!(
            built,
            reference,
            "{}: every namespace on disk is embedded",
            lang.code()
        );
    }
}

#[test]
fn every_language_keeps_the_english_keys() {
    // Parity, not non-emptiness: no language drifts from another (no half-translated
    // namespace). Plural keys (`_zero`, `_one`, `_two`, `_few`, `_many`, `_other`) are grouped by
    // stem so future languages with different CLDR category counts (e.g. Slavic few/many or
    // Japanese other-only) are checked against their own `required_plural_categories()`.
    use std::collections::BTreeMap;

    struct NsKeys {
        plain: BTreeSet<String>,
        plurals: BTreeMap<String, BTreeSet<&'static str>>,
    }

    let keys = |lang: Lang| -> Vec<(String, NsKeys)> {
        embedded(lang)
            .iter()
            .map(|(ns, src)| {
                let v: Value = serde_json::from_str(src)
                    .unwrap_or_else(|e| panic!("{}/{ns}: {e}", lang.code()));
                let mut out = Vec::new();
                leaf_keys("", &v, &mut out);
                let mut plain = BTreeSet::new();
                let mut plurals: BTreeMap<String, BTreeSet<&'static str>> = BTreeMap::new();
                for key in out {
                    if let Some((stem, suffix)) = split_plural(&key) {
                        plurals.entry(stem.to_owned()).or_default().insert(suffix);
                    } else {
                        plain.insert(key);
                    }
                }
                ((*ns).to_owned(), NsKeys { plain, plurals })
            })
            .collect()
    };
    let reference = keys(Lang::En);
    for lang in Lang::BASE {
        let required: BTreeSet<&'static str> = lang
            .required_plural_categories()
            .iter()
            .map(|c| c.suffix())
            .collect();
        for ((ns, want), (got_ns, got)) in reference.iter().zip(keys(lang)) {
            assert_eq!(*ns, got_ns);
            let missing_plain: Vec<&String> = want.plain.difference(&got.plain).collect();
            let extra_plain: Vec<&String> = got.plain.difference(&want.plain).collect();
            assert!(
                missing_plain.is_empty() && extra_plain.is_empty(),
                "{}/{ns} plain keys must match en/{ns}: missing {missing_plain:?}, extra {extra_plain:?}",
                lang.code()
            );
            let want_stems: BTreeSet<&String> = want.plurals.keys().collect();
            let got_stems: BTreeSet<&String> = got.plurals.keys().collect();
            let missing_stems: Vec<&&String> = want_stems.difference(&got_stems).collect();
            let extra_stems: Vec<&&String> = got_stems.difference(&want_stems).collect();
            assert!(
                missing_stems.is_empty() && extra_stems.is_empty(),
                "{}/{ns} plural stems must match en/{ns}: missing {missing_stems:?}, extra {extra_stems:?}",
                lang.code()
            );
            for (stem, want_suffixes) in &want.plurals {
                let got_suffixes = &got.plurals[stem];
                let mut expected = required.clone();
                if want_suffixes.contains("_zero") {
                    expected.insert("_zero");
                }
                let missing_forms: Vec<&&str> = expected.difference(got_suffixes).collect();
                assert!(
                    missing_forms.is_empty(),
                    "{}/{ns} plural stem `{stem}` missing required CLDR forms {missing_forms:?} (has {got_suffixes:?})",
                    lang.code()
                );
            }
        }
    }
}

#[test]
fn every_object_declares_each_key_once() {
    let mut offenders = Vec::new();
    for lang in Lang::BASE {
        for ns in namespaces_on_disk(lang.code()) {
            let path = locales_dir().join(lang.code()).join(format!("{ns}.json"));
            let dups = duplicate_key_paths(&std::fs::read_to_string(&path).unwrap());
            if !dups.is_empty() {
                offenders.push(format!("{}/{ns}: {dups:?}", lang.code()));
            }
        }
    }
    assert!(offenders.is_empty(), "duplicate keys: {offenders:#?}");
}

#[test]
fn regional_overlays_only_override_existing_base_keys() {
    let base = table(Lang::De);
    for (name, src) in [("de-DE", DE_DE_OVERLAY), ("de-CH", DE_CH_OVERLAY)] {
        let v: Value = serde_json::from_str(src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let obj = v.as_object().unwrap();
        let unknown: Vec<&String> = obj.keys().filter(|k| !base.contains_key(*k)).collect();
        assert!(
            unknown.is_empty(),
            "{name} overlay references keys missing from base de bundle: {unknown:#?}"
        );
    }
}

#[test]
fn regional_german_overlays_and_swiss_sharp_s() {
    assert_eq!(t_in("common:datePicker.monthsFull.jan", Lang::De), "Jänner");
    assert_eq!(
        t_in("common:datePicker.monthsFull.jan", Lang::DeDe),
        "Januar"
    );
    assert_eq!(
        t_in("common:datePicker.monthsFull.jan", Lang::DeCh),
        "Januar"
    );
    assert_eq!(t_in("settings:bookPage.holding", Lang::De), "Behaltedauer");
    assert_eq!(t_in("settings:bookPage.holding", Lang::DeDe), "Haltedauer");
    assert_eq!(t_in("settings:bookPage.holding", Lang::DeCh), "Haltedauer");
    assert_eq!(
        t_in("overview:widgets.tax.realized", Lang::De),
        "Realisierte Gewinne heuer"
    );
    assert_eq!(
        t_in("overview:widgets.tax.realized", Lang::DeDe),
        "Realisierte Gewinne dieses Jahr"
    );

    // Swiss High German (`de-CH`) must never contain `ß` or `ẞ`.
    let ch_offenders: Vec<(&String, &String)> = table(Lang::DeCh)
        .iter()
        .filter(|(_, v)| v.contains('ß') || v.contains('ẞ'))
        .collect();
    assert!(
        ch_offenders.is_empty(),
        "de-CH bundle contains sharp-s (ß/ẞ): {ch_offenders:#?}"
    );

    // Language parsing accepts stored codes and BCP 47 variants.
    assert_eq!(Lang::De.bcp47(), "de-AT");
    assert_eq!(Lang::DeDe.bcp47(), "de-DE");
    assert_eq!(Lang::DeCh.bcp47(), "de-CH");
    assert_eq!(Lang::En.bcp47(), "en");
    assert_eq!(Lang::parse("de"), Some(Lang::De));
    assert_eq!(Lang::parse("de-AT"), Some(Lang::De));
    assert_eq!(Lang::parse("de_at"), Some(Lang::De));
    assert_eq!(Lang::parse("de-DE"), Some(Lang::DeDe));
    assert_eq!(Lang::parse("de-CH"), Some(Lang::DeCh));
    assert_eq!(Lang::parse("en"), Some(Lang::En));
    assert_eq!(Lang::parse("en-US"), Some(Lang::En));
    assert_eq!(Lang::parse("fr"), None);
}

#[test]
fn cldr_plural_dispatch_picks_zero_one_and_other() {
    assert_eq!(Lang::En.plural_category(0.0), PluralCategory::Other);
    assert_eq!(Lang::En.plural_category(1.0), PluralCategory::One);
    assert_eq!(Lang::En.plural_category(1.5), PluralCategory::Other);
    assert_eq!(Lang::De.plural_category(1.0), PluralCategory::One);
    assert_eq!(Lang::DeCh.plural_category(2.0), PluralCategory::Other);
    // Exact `_zero` override wins for 0 when present in the bundle.
    assert_eq!(
        tr_in("overview:stats.heldIn", Lang::En, &[("count", "0")]),
        "No wallet holds bitcoin yet"
    );
    assert_eq!(
        tr_in("overview:stats.heldIn", Lang::De, &[("count", "0")]),
        "Noch kein Bitcoin-Bestand in den Wallets"
    );
    assert_eq!(
        tr_in("overview:stats.heldIn", Lang::De, &[("count", "1")]),
        "in 1 Wallet"
    );
    assert_eq!(
        tr_in("overview:stats.heldIn", Lang::De, &[("count", "3")]),
        "in 3 Wallets"
    );
}

#[test]
fn the_duplicate_scan_finds_a_repeated_key() {
    // Pins the checker itself: a false negative would make the guard above pass vacuously.
    assert_eq!(
        duplicate_key_paths(r#"{"a":{"b":{"c":1},"b":{"d":2}},"e":3}"#),
        ["a.b"]
    );
    assert!(duplicate_key_paths(r#"{"a":{"b":1},"c":{"b":2}}"#).is_empty());
    // A repeated key inside a string value is not a key.
    assert!(duplicate_key_paths(r#"{"a":"\"b\": 1","b":2}"#).is_empty());
    assert_eq!(duplicate_key_paths(r#"{"x": 1, "x" : 2}"#), ["x"]);
}

#[test]
fn bundles_load_and_plurals_interpolate() {
    set_lang(Lang::En);
    assert!(table(Lang::En).len() > 7000, "{}", table(Lang::En).len());
    assert!(table(Lang::De).len() > 7000);
    assert_eq!(
        interpolate("{{a}} and {{b}} {{c}}", &[("a", "1"), ("b", "2")]),
        "1 and 2 {{c}}"
    );
    assert_eq!(t("nav:book.overview"), "Overview");
    assert_eq!(tc("nav:badge.review", 3, &[]), "3 left to review");
    assert_eq!(t("no:such.key"), "no:such.key");
    set_lang(Lang::De);
    assert_eq!(
        t("nav:book.transactions"),
        table(Lang::De)["nav:book.transactions"]
    );
    assert_ne!(t("nav:book.transactions"), "Transactions");
    set_lang(Lang::En);
}

fn placeholders(template: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let name = after[..end].split(',').next().unwrap_or("").trim();
        out.push(name.to_owned());
        rest = &after[end + 2..];
    }
    out.sort();
    out
}

#[test]
fn every_language_keeps_the_english_placeholders() {
    let reference = table(Lang::En);
    for lang in Lang::ALL {
        if lang == Lang::En {
            continue;
        }
        let target = table(lang);
        let mut mismatches = Vec::new();
        for (key, en_val) in reference {
            let Some(other_val) = target.get(key) else {
                continue;
            };
            let want = placeholders(en_val);
            let got = placeholders(other_val);
            if want != got {
                mismatches.push(format!("{}/{key}: en={want:?} != {got:?}", lang.code()));
            }
        }
        mismatches.sort();
        assert!(
            mismatches.is_empty(),
            "placeholder mismatches in {}:\n{}",
            lang.code(),
            mismatches.join("\n")
        );
    }
}

fn collect_rs_files(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs_files(&path, base, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let rel = path
                .strip_prefix(base)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
}

/// Ratchet: new UI copy belongs in `assets/i18n/locales/`, not inline `Lang::De` / `is_german()`
/// branches in Rust source files. Only locale-formatting/layout/native-integration modules remain
/// on this allowlist; remove entries as formatting consolidates into `format.rs`.
#[test]
fn no_new_file_hardcodes_inline_german() {
    const CORE_I18N: &[&str] = &[
        "app.rs",
        "checks.rs",
        "format.rs",
        "i18n.rs",
        "i18n/tests.rs",
        "main.rs",
        "native/mod.rs",
        "persist/model.rs",
    ];
    const LEGACY_INLINE: &[&str] = &[
        "assistant/composer.rs",
        "assistant/mod.rs",
        "assistant/page.rs",
        "assistant/thread/message.rs",
        "assistant/thread/visual.rs",
        "assistant/thread/work.rs",
        "chart/axes.rs",
        "chart/toolbar.rs",
        "custody/components/model.rs",
        "custody/model.rs",
        "custody/suggestions/model.rs",
        "native/menu.rs",
        "overview/goal.rs",
        "reports/books/model.rs",
        "reports/diag/time.rs",
        "reports/ledger/exit_tax.rs",
        "reports/ledger/journals.rs",
        "reports/report/files.rs",
        "reports/report/model.rs",
        "review/model.rs",
        "review/tools.rs",
        "settings/certtrust.rs",
        "settings/effects.rs",
        "wallets/add/btcpay/mod.rs",
        "wallets/add/ledger_preview.rs",
        "wallets/coverage.rs",
        "wallets/detail/coins.rs",
        "wallets/detail/history.rs",
        "wallets/list.rs",
    ];

    let src_dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &src_dir, &mut files);
    files.sort();

    let mut found = BTreeSet::new();
    for rel in files {
        if CORE_I18N.contains(&rel.as_str()) || rel.ends_with("scenes.rs") {
            continue;
        }
        let text = std::fs::read_to_string(src_dir.join(&rel))
            .unwrap()
            .replace("\r\n", "\n");
        let prod = text.split("#[cfg(test)]\nmod ").next().unwrap_or(&text);
        let prod = prod.split("#[cfg(all(test,").next().unwrap_or(prod);
        let has_inline = prod.lines().any(|line| {
            let s = line.trim();
            !s.starts_with("//")
                && !s.contains("prefs.lang =")
                && !s.contains("set_lang(")
                && (s.contains("Lang::De") || s.contains("is_german()"))
        });
        if has_inline {
            found.insert(rel);
        }
    }

    let allowed: BTreeSet<String> = LEGACY_INLINE.iter().map(|s| (*s).to_owned()).collect();
    let added: Vec<&String> = found.difference(&allowed).collect();
    let retired: Vec<&String> = allowed.difference(&found).collect();
    assert!(
        added.is_empty(),
        "new files branch on `Lang::De` / `is_german()` instead of using `assets/i18n/locales/`: {added:#?}"
    );
    assert!(
        retired.is_empty(),
        "remove migrated files from LEGACY_INLINE ratchet in i18n/tests.rs: {retired:#?}"
    );
}
