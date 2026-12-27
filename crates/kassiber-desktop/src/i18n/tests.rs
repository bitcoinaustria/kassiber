//! The bundles themselves: both languages ship the same namespaces with the same keys, each
//! object declares a key once, and every namespace on disk is embedded. Ported from the web
//! app's `locales.test.ts` and `i18n.test.ts`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;

#[test]
fn primary_os_language_selects_a_regional_bundle_or_english() {
    for (tag, expected) in [
        ("de", Lang::De),
        ("de-AT", Lang::De),
        ("de-DE", Lang::DeDe),
        ("DE_ch", Lang::DeCh),
        ("de-Latn-CH", Lang::DeCh),
        ("de-DE-u-co-phonebk", Lang::DeDe),
        ("de-LI", Lang::De),
        ("en-CA", Lang::En),
        ("fr-CH", Lang::En),
        ("den", Lang::En),
        ("", Lang::En),
    ] {
        assert_eq!(Lang::from_system_tag(Some(tag)), expected, "{tag}");
    }
    assert_eq!(Lang::from_system_tag(None), Lang::En);
}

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

/// Force every lazy namespace through the same load path as a display lookup.
fn table(lang: Lang) -> Table {
    embedded(lang)
        .iter()
        .flat_map(|(ns, _)| namespace(lang, ns).unwrap().clone())
        .collect()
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

// The consent card builds these keys from the daemon codes at runtime, so
// the literal-key check cannot catch a missing entry in both bundles.
#[test]
fn import_rollback_blockers_resolve_without_english_fallback() {
    for lang in Lang::ALL {
        // Check the source type before flattening turns null and numbers into text.
        let source = catalog(lang.base()).bundles["assistant"].source;
        let bundle: Value = serde_json::from_str(source).unwrap();
        let blockers = &bundle["consent"]["plan"]["blocker"];
        for code in [
            "nothing_to_roll_back",
            "rollback_removes_reviewed_work",
            "rollback_removes_import_originals",
            "rollback_detaches_custody_legs",
            "rollback_detaches_checkpoint_attachments",
        ] {
            let key = format!("assistant:consent.plan.blocker.{code}");
            assert!(
                blockers[code].is_string(),
                "{} expected a string for {key}",
                lang.code()
            );
            assert!(
                raw(&key, lang).is_some_and(|text| !text.trim().is_empty()),
                "{} missing {key}",
                lang.code()
            );
        }
    }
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
        for (key, en_val) in &reference {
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
