//! lib/walletMaterialFormat.ts: client-side detection of what was pasted into the "wallet
//! export" field (inline feedback only; the daemon validates for real).

use serde_json::Value;

use crate::i18n::{t, tr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    DescriptorJson,
    Bsms,
    Descriptor,
    Slip132,
    BareXpub,
    Empty,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detection {
    pub kind: Kind,
    pub label: String,
    pub hint: Option<String>,
}

/// Script types a bare xpub/tpub can be wrapped into, modern first (`BARE_XPUB_SCRIPT_TYPES`).
pub const BARE_XPUB_SCRIPT_TYPES: [&str; 4] = ["p2wpkh", "p2sh-p2wpkh", "p2pkh", "p2tr"];

const DESCRIPTOR_PREFIXES: [&str; 13] = [
    "pkh(", "wpkh(", "sh(", "wsh(", "tr(", "combo(", "addr(", "raw(", "ct(", "elwpkh(", "elwsh(",
    "elsh(", "eltr(",
];

fn slip132_label(head: &str) -> Option<String> {
    matches!(head, "ypub" | "zpub" | "upub" | "vpub")
        .then(|| t(&format!("connections:add.descriptor.material.{head}")))
}

/// `scriptTypesFromDetectionPayload`: Ok(types) after a real probe (native SegWit when the
/// probe found none), Err(reason) when the backend could not be probed.
pub fn script_types_from_detection_payload(
    payload: Option<&Value>,
) -> Result<Vec<String>, Option<String>> {
    let probed = payload
        .and_then(|p| p.get("probed"))
        .and_then(Value::as_bool)
        == Some(true);
    if !probed {
        let reason = payload
            .and_then(|p| p.get("reason"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_owned);
        return Err(reason);
    }
    let active: Vec<String> = payload
        .and_then(|p| p.get("active"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| BARE_XPUB_SCRIPT_TYPES.contains(s))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    Ok(if active.is_empty() {
        vec![BARE_XPUB_SCRIPT_TYPES[0].to_owned()]
    } else {
        active
    })
}

// Refuse private Electrum backups before staging file contents in a form.
pub fn private_fields(value: &str) -> bool {
    fn contains(v: &Value) -> bool {
        match v {
            Value::Object(o) => o.iter().any(|(k, v)| {
                (!v.is_null()
                    && matches!(
                        k.to_ascii_lowercase().as_str(),
                        "xprv"
                            | "xpriv"
                            | "private_key"
                            | "privkey"
                            | "seed"
                            | "mnemonic"
                            | "passphrase"
                    ))
                    || contains(v)
            }),
            Value::Array(a) => a.iter().any(contains),
            _ => false,
        }
    }
    let raw = value.trim();
    if raw.starts_with(['{', '[']) && serde_json::from_str::<Value>(raw).is_ok_and(|v| contains(&v))
    {
        return true;
    }
    raw.split(|c: char| !c.is_ascii_alphanumeric()).any(|s| {
        s.len() >= 100
            && [
                "xprv", "yprv", "zprv", "Yprv", "Zprv", "tprv", "uprv", "vprv", "Uprv", "Vprv",
            ]
            .iter()
            .any(|prefix| s.starts_with(prefix))
    })
}

/// Without any white space or invisible character copying can add inside a key.
pub fn joined(value: &str) -> String {
    let stray = |c: char| {
        c.is_whitespace() || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')
    };
    value.chars().filter(|c| !stray(*c)).collect()
}

/// Whether a break stands between two digits.
fn splits_a_number(value: &str) -> bool {
    let mut before = None;
    let mut broken = false;
    for c in value.trim().chars() {
        if joined(c.encode_utf8(&mut [0; 4])).is_empty() {
            broken = true;
            continue;
        }
        if broken && before.is_some_and(|b: char| b.is_ascii_digit()) && c.is_ascii_digit() {
            return true;
        }
        (before, broken) = (Some(c), false);
    }
    false
}

/// One key or descriptor that copying broke up, in one piece. Its checksum still decides
/// whether it is right. Records, files, labels and several keys stay as they are.
pub fn tidy(value: &str) -> String {
    let starts = |text: &str| {
        let text = text.trim_start().to_lowercase();
        text.starts_with('[') && !text.contains(['"', '{'])
            || DESCRIPTOR_PREFIXES.iter().any(|p| text.starts_with(p))
            || matches!(text.get(1..4), Some("pub"))
                && text.starts_with(['x', 't', 'y', 'z', 'u', 'v'])
    };
    let whole = joined(value);
    // Without a checksum nothing would notice that two numbers became one.
    let numbers = !whole.contains('#') && whole.contains(['/', '(']) && splits_a_number(value);
    let ends = match whole.split_once('#') {
        Some((_, sum)) => sum.len() == 8 && sum.bytes().all(|b| b.is_ascii_alphanumeric()),
        None if whole.contains('(') => whole.ends_with(')'),
        None => (whole
            .rsplit(']')
            .next()
            .unwrap_or_default()
            .split('/')
            .next())
        .is_some_and(|key| key.len() == 111 && key.bytes().all(|b| b.is_ascii_alphanumeric())),
    };
    if starts(&whole) && ends && !numbers && value.lines().filter(|line| starts(line)).count() == 1
    {
        whole
    } else {
        value.to_owned()
    }
}

/// `detectWalletMaterial`.
pub fn detect(value: &str) -> Detection {
    // Labels and hints are shown inline in the setup form, so they are translated here.
    let d = |kind, label: &str, hint: Option<&str>| Detection {
        kind,
        label: t(&format!("connections:add.descriptor.material.{label}")),
        hint: hint.map(|h| t(&format!("connections:add.descriptor.material.{h}"))),
    };
    let trimmed = value.trim();
    if trimmed.len() > 1024 * 1024 || private_fields(trimmed) {
        return d(Kind::Unknown, "unrecognized", Some("unrecognizedHint"));
    }
    if trimmed.is_empty() {
        return d(Kind::Empty, "empty", None);
    }
    if trimmed.starts_with('[')
        && trimmed.split_once(']').is_some_and(|(origin, key)| {
            !origin.contains('"')
                && ["xpub", "tpub", "zpub", "vpub"]
                    .iter()
                    .any(|prefix| key.starts_with(prefix))
        })
    {
        return d(Kind::Descriptor, "outputDescriptor", None);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return d(Kind::DescriptorJson, "descriptorJson", None);
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("bsms 1.0") {
        return d(Kind::Bsms, "bsms", None);
    }
    if lower.starts_with("addwallet ")
        || [
            "descriptor",
            "receive",
            "external",
            "receive_descriptor",
            "external_descriptor",
        ]
        .iter()
        .any(|k| {
            lower
                .strip_prefix(k)
                .is_some_and(|tail| tail.trim_start().starts_with([':', '=']))
        })
        || lower.lines().any(|line| line.trim().starts_with("policy:"))
        || (lower.starts_with('#')
            && lower.lines().any(|line| {
                DESCRIPTOR_PREFIXES
                    .iter()
                    .any(|prefix| line.trim().starts_with(prefix))
            }))
    {
        return d(Kind::Descriptor, "outputDescriptor", None);
    }
    if DESCRIPTOR_PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return d(Kind::Descriptor, "outputDescriptor", None);
    }
    // `slice(0, 4)` counts UTF-16 units; for the ASCII heads that matter, chars are the same.
    let head: String = trimmed.chars().take(4).collect();
    if let Some(label) = slip132_label(&head) {
        return Detection {
            kind: Kind::Slip132,
            label: format!("{head} · {label}"),
            hint: None,
        };
    }
    if head == "xpub" || head == "tpub" {
        return Detection {
            kind: Kind::BareXpub,
            label: tr(
                "connections:add.descriptor.material.bareXpub",
                &[("head", &head)],
            ),
            hint: Some(t("connections:add.descriptor.material.bareXpubHint")),
        };
    }
    d(Kind::Unknown, "unrecognized", Some("unrecognizedHint"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_broken_up_by_copying_becomes_whole_and_nothing_else_changes() {
        let key = format!("xpub{}", "A".repeat(107));
        let (a, b) = key.split_at(40);
        let descriptor = format!("wpkh([aabbccdd/84h/0h/0h]{key}/<0;1>/*)#abcdefgh");
        let (c, d) = descriptor.split_at(70);
        for (broken, whole) in [
            (format!("{a}\n  {b}\u{200b}"), &key),
            (format!("{c}\r\n{d} "), &descriptor),
        ] {
            assert_eq!(&tidy(&broken), whole);
        }
        for kept in [
            format!("{descriptor}\n{descriptor}"),
            format!("{key}\n{key}"),
            format!("{descriptor} savings"),
            format!("Savings: {key}"),
            "{ \"descriptor\": 1 }".into(),
            "BSMS 1.0\nwsh(x)".into(),
            // Without a checksum nobody can tell whether this was /1/2 or /12.
            format!("wpkh({key}/1\n2/0/*)"),
            format!("[aabbccdd/8\n4h]{key}"),
        ] {
            assert_eq!(tidy(&kept), kept);
        }
    }
    use serde_json::json;

    #[test]
    fn detects_formats() {
        assert_eq!(detect("   ").kind, Kind::Empty);
        assert_eq!(detect(r#"{"descriptors":[]}"#).kind, Kind::DescriptorJson);
        assert_eq!(detect("[]").kind, Kind::DescriptorJson);
        let listed = r#"[{"desc":"wpkh([01234567/84h/0h/0h]xpub.../0/*)"}]"#;
        assert_eq!(detect(listed).kind, Kind::DescriptorJson);
        assert_eq!(detect("wpkh(xpub.../0/*)").kind, Kind::Descriptor);
        assert_eq!(detect("sh(wpkh(xpub.../0/*))").kind, Kind::Descriptor);
        assert_eq!(detect("ct(slip77(...),elwpkh(...))").kind, Kind::Descriptor);
        assert_eq!(
            detect("BSMS 1.0\nwsh(sortedmulti(2,xpubA/**,xpubB/**))\n/0/*,/1/*\nbc1q...").kind,
            Kind::Bsms
        );
        for s in ["zpub6r...", "ypub6W...", "vpub5T...", "upub5E..."] {
            assert_eq!(detect(s).kind, Kind::Slip132);
        }
        assert_eq!(detect("xpub6C...").kind, Kind::BareXpub);
        assert_eq!(detect("tpub5...").kind, Kind::BareXpub);
        assert!(detect("xpub6C...").hint.is_some());
        assert_eq!(detect("hello world").kind, Kind::Unknown);
    }

    #[test]
    fn failed_probe_blocks() {
        let p = json!({"probed": false, "active": ["p2wpkh"], "reason": "backend unavailable"});
        assert_eq!(
            script_types_from_detection_payload(Some(&p)),
            Err(Some("backend unavailable".to_owned()))
        );
        assert_eq!(script_types_from_detection_payload(None), Err(None));
    }

    #[test]
    fn empty_probe_falls_back_to_native_segwit() {
        let p = json!({"probed": true, "active": []});
        assert_eq!(
            script_types_from_detection_payload(Some(&p)),
            Ok(vec!["p2wpkh".to_owned()])
        );
    }

    #[test]
    fn keeps_supported_names_only() {
        let p = json!({"probed": true, "active": ["p2tr", "p2wsh", 1, "p2wpkh"]});
        assert_eq!(
            script_types_from_detection_payload(Some(&p)),
            Ok(vec!["p2tr".to_owned(), "p2wpkh".to_owned()])
        );
    }
}
