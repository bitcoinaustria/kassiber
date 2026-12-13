//! Wallet-export intake. Normalization never grants ownership or network consent.
use crate::descriptors::{self as d, Error, Result};
use kassiber_envelope::AppError;
use serde_json::{json, Value};

pub(crate) fn validation(message: impl Into<String>) -> Error {
    AppError::new("validation", message).into()
}
fn invalid_script(kind: &str) -> Error {
    AppError::new("validation", format!("Unsupported script type '{kind}'"))
        .with_hint("Supported script types are p2pkh, p2sh-p2wpkh, p2wpkh, and p2tr.")
        .into()
}

pub fn script_types(values: &Value) -> Result<Vec<String>> {
    let values = match values {
        Value::Null => return Ok(vec![]),
        Value::Array(values) => values.clone(),
        _ => vec![values.clone()],
    };
    let mut result = std::collections::BTreeSet::new();
    for value in values {
        let kind = if d::truthy(&value) {
            kassiber_pytext::strip(&d::text(&value)).to_lowercase()
        } else {
            String::new()
        };
        if kind.is_empty() {
            continue;
        }
        if !d::SCRIPT_TYPES.contains(&kind.as_str()) {
            return Err(invalid_script(&kind));
        }
        result.insert(kind);
    }
    Ok(result.into_iter().collect())
}
fn lines(text: &str) -> Vec<String> {
    text.replace('\r', "\n")
        .split('\n')
        .map(|s| kassiber_pytext::strip(s).to_owned())
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
        .collect()
}
fn looks_like(text: &str) -> bool {
    [
        "pkh(", "wpkh(", "sh(", "wsh(", "tr(", "combo(", "addr(", "raw(", "ct(", "elwpkh(",
        "elwsh(", "elsh(", "eltr(",
    ]
    .iter()
    .any(|p| text.to_lowercase().starts_with(p))
}
pub fn bsms(text: &str) -> Result<Option<Value>> {
    bsms_for(text, &Value::Null)
}

/// Bind the coordinator record to the selected chain, network and change
/// branch before normalization discards the coordinator's address.
pub fn bsms_for(text: &str, options: &Value) -> Result<Option<Value>> {
    let lines = lines(text);
    if !lines
        .first()
        .is_some_and(|s| s.to_lowercase() == "bsms 1.0")
    {
        return Ok(None);
    }
    if lines.len() != 4 {
        return Err(AppError::new("validation","Incomplete BSMS descriptor record").with_hint("Paste the plaintext coordinator descriptor record, not an encrypted .dat payload.").into());
    }
    // The address is part of the BSMS record. Verify it before any caller
    // discards the original text, including CLI and desktop normalization.
    let checked = |record: Value| -> Result<Option<Value>> {
        let mut config = validate(record.clone())?;
        let expected = &lines[3];
        let change = d::field(options, "change_descriptor");
        if !change.is_empty() && change != d::field(&record, "change_descriptor") {
            return Err(validation("BSMS change descriptor override"));
        }
        let chain = d::field(options, "chain");
        if !chain.is_empty() && d::normalize_chain(&chain)? != "bitcoin" {
            return Err(validation("BSMS requires a Bitcoin wallet"));
        }
        let network = d::field(options, "network");
        if !network.is_empty() {
            config["network"] = json!(network);
        } else if expected.starts_with("bcrt1") {
            config["network"] = json!("regtest");
        } else if expected.starts_with("tb1") || expected.starts_with(['m', 'n', '2']) {
            config["network"] = json!("test");
        }
        let plan = d::load(&config)?.ok_or_else(|| validation("Invalid BSMS descriptor"))?;
        let rows = plan.derive(Some(0), 0, 1)?;
        if plan.chain != "bitcoin"
            || rows.first().and_then(|row| row["address"].as_str()) != Some(expected)
        {
            return Err(validation(
                "BSMS first address does not match the descriptor",
            ));
        }
        Ok(Some(record))
    };
    let descriptor = if let Some((body, supplied)) = lines[1].split_once('#') {
        if miniscript::descriptor::checksum::desc_checksum(body)
            .ok()
            .as_deref()
            != Some(supplied)
        {
            return Err(validation("Invalid BSMS descriptor checksum"));
        }
        body
    } else {
        lines[1].as_str()
    };
    if !looks_like(descriptor) {
        return Err(
            AppError::new("validation", "BSMS key records are not wallet descriptors")
                .with_hint("Paste the coordinator descriptor record, not a signer key record.")
                .into(),
        );
    }
    if lines[2].to_lowercase() == "no path restrictions" {
        if descriptor.contains("/**") {
            return Err(validation(
                "BSMS descriptor template requires path restrictions",
            ));
        }
        return checked(
            json!({"descriptor":descriptor,"descriptor_source":"bsms","synthesize_change":false}),
        );
    }
    let restrictions: Vec<_> = lines[2]
        .split(',')
        .map(kassiber_pytext::strip)
        .filter(|s| !s.is_empty())
        .collect();
    if restrictions.is_empty() {
        return Err(validation(
            "BSMS descriptor record has no path restrictions",
        ));
    }
    let regex = regex::Regex::new(r"^/(?:\d+/)*(\*|\d+)$").expect("constant regex");
    for restriction in &restrictions {
        if !regex.is_match(restriction) {
            return Err(validation(
                "BSMS path restrictions must be non-hardened paths like /0/*",
            ));
        }
    }
    if !descriptor.contains("/**") {
        return Err(validation(
            "BSMS path restrictions require a descriptor template containing /**",
        ));
    }
    if restrictions.len() > 2 {
        return Err(validation(
            "BSMS records with more than receive/change path restrictions are not supported",
        ));
    }
    let mut result = json!({"descriptor":descriptor.replace("/**",restrictions[0]),"descriptor_source":"bsms","synthesize_change":false});
    if restrictions.len() > 1 {
        result["change_descriptor"] = json!(descriptor.replace("/**", restrictions[1]));
    }
    checked(result)
}
fn unique_field(payload: &Value, keys: &[&str]) -> Result<Option<String>> {
    let mut values = keys.iter().filter_map(|key| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .map(kassiber_pytext::strip)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    });
    let field = values.next();
    if values.next().is_some() {
        return Err(validation("Ambiguous descriptor fields"));
    }
    Ok(field)
}
fn from_json(payload: &Value) -> Result<Option<Value>> {
    let receive = unique_field(
        payload,
        &[
            "descriptor",
            "recv_descriptor",
            "receive_descriptor",
            "external_descriptor",
            "receive",
            "external",
        ],
    )?;
    let change = unique_field(
        payload,
        &[
            "change_descriptor",
            "internal_descriptor",
            "change",
            "internal",
        ],
    )?;
    if payload.get("extendedPublicKeys").is_some() || payload.get("wallet_type").is_some() {
        if receive.is_some() || change.is_some() || payload.get("descriptors").is_some() {
            return Err(validation("Mixed wallet formats"));
        }
        return crate::interchange::json_wallet(payload).map(Some);
    }
    if let Some(rows) = payload
        .get("descriptors")
        .or_else(|| payload.is_array().then_some(payload))
    {
        if receive.is_some() || change.is_some() {
            return Err(validation("Mixed wallet formats"));
        }
        let mut pairs = crate::interchange::core(
            rows.as_array()
                .ok_or_else(|| validation("Invalid descriptor list"))?,
        )?;
        if pairs.len() != 1 {
            return Err(validation(
                "Select one account from the descriptor list before importing",
            ));
        }
        let mut v = pairs.remove(0);
        v.as_object_mut().unwrap().remove("kind");
        v.as_object_mut().unwrap().remove("origin");
        return Ok(Some(v));
    }
    Ok(receive.map(|receive| pair(receive, change)))
}
fn pair(receive: String, change: Option<String>) -> Value {
    let mut result = json!({"descriptor":receive});
    if let Some(change) = change {
        result["change_descriptor"] = json!(change);
    }
    result
}
fn from_text(text: &str) -> Result<Option<Value>> {
    if text.starts_with("addwallet ") {
        let (_, body) = text
            .split_once('&')
            .ok_or_else(|| validation("Invalid Specter DIY configuration"))?;
        return Ok(Some(pair(body.trim().to_owned(), None)));
    }
    if lines(text)
        .iter()
        .any(|l| l.to_ascii_lowercase().starts_with("policy:"))
    {
        return crate::interchange::multisig_file(text).map(Some);
    }
    let mut receive = None;
    let mut change = None;
    let mut descriptors = vec![];
    for line in lines(text) {
        if let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) {
            let key = kassiber_pytext::strip(key).to_lowercase().replace('-', "_");
            if [
                "descriptor",
                "receive",
                "receive_descriptor",
                "external",
                "external_descriptor",
            ]
            .contains(&key.as_str())
            {
                if receive
                    .replace(kassiber_pytext::strip(value).to_owned())
                    .is_some()
                {
                    return Err(validation("Duplicate descriptor field"));
                }
                continue;
            }
            if [
                "change",
                "change_descriptor",
                "internal",
                "internal_descriptor",
            ]
            .contains(&key.as_str())
            {
                if change
                    .replace(kassiber_pytext::strip(value).to_owned())
                    .is_some()
                {
                    return Err(validation("Duplicate descriptor field"));
                }
                continue;
            }
        }
        if looks_like(&line) {
            descriptors.push(line);
        }
    }
    if (!descriptors.is_empty() && (receive.is_some() || change.is_some())) || descriptors.len() > 3
    {
        return Err(validation("Select one unambiguous wallet configuration"));
    }
    if descriptors.len() == 3 {
        return crate::interchange::sparrow(&descriptors).map(Some);
    }
    Ok(receive
        .or_else(|| descriptors.first().cloned())
        .map(|receive| pair(receive, change.or_else(|| descriptors.get(1).cloned()))))
}
fn decode(key: &str) -> Result<Vec<u8>> {
    if key
        .chars()
        .any(|c| !"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz".contains(c))
    {
        return Err(validation("Invalid base58 extended public key"));
    }
    match bitcoin::base58::decode_check(key) {
        Ok(raw) => Ok(raw),
        Err(_) => {
            let raw = bitcoin::base58::decode(key).unwrap_or_default();
            Err(validation(if raw.len() < 5 {
                "Invalid base58check payload"
            } else {
                "Invalid extended public key checksum"
            }))
        }
    }
}
fn contains_secret(value: &Value) -> bool {
    match value {
        Value::Object(o) => o.iter().any(|(k, v)| {
            (!v.is_null()
                && matches!(
                    k.to_ascii_lowercase().as_str(),
                    "xprv"
                        | "seed"
                        | "mnemonic"
                        | "passphrase"
                        | "private_key"
                        | "xpriv"
                        | "privkey"
                ))
                || contains_secret(v)
        }),
        Value::Array(a) => a.iter().any(contains_secret),
        _ => false,
    }
}
fn validate(value: Value) -> Result<Value> {
    d::assert_standalone_watch_only(&d::field(&value, "xpub"))?;
    d::assert_watch_only(&d::field(&value, "descriptor"))?;
    d::assert_watch_only(&d::field(&value, "change_descriptor"))?;
    let r = d::field(&value, "descriptor");
    let c = d::field(&value, "change_descriptor");
    if !r.starts_with("ct(") && !r.starts_with("el") && !r.starts_with("blinded(") {
        for text in [&r, &c] {
            if let Some((body, checksum)) = text.split_once('#') {
                if miniscript::descriptor::checksum::desc_checksum(body)
                    .ok()
                    .as_deref()
                    != Some(checksum)
                {
                    return Err(validation("Invalid descriptor checksum"));
                }
            }
        }
        if !c.is_empty() && (r.contains("/0/*") || c.contains("/1/*") || r.contains("/<0;1>/*")) {
            crate::interchange::check_pair(&r, &c)?;
        }
    }
    Ok(value)
}

pub fn normalize(input: &str, options: &Value) -> Result<Value> {
    let material = kassiber_pytext::strip(input);
    if material.is_empty() {
        return Err(AppError::new("validation", "Wallet export is required")
            .with_hint("Paste a descriptor, descriptor export, or supported extended public key.")
            .into());
    }
    d::assert_standalone_watch_only(material)?;
    if let Ok(payload) = serde_json::from_str::<Value>(material) {
        if contains_secret(&payload) {
            return Err(validation("Only public wallet configurations are accepted"));
        }
        if let Some(parsed) = from_json(&payload)? {
            return validate(parsed);
        }
    }
    if material.starts_with('[') && material.contains(']') {
        return validate(crate::interchange::origin_account(material)?);
    }
    if let Some(parsed) = bsms_for(material, options)? {
        return validate(parsed);
    }
    if let Some(parsed) = from_text(material)? {
        return validate(parsed);
    }
    let prefix = material.get(..4).unwrap_or(material);
    if ["ypub", "zpub", "upub", "vpub"].contains(&prefix) {
        let mut raw = decode(material)?;
        if raw.len() < 4 {
            return Err(validation("Invalid extended public key"));
        }
        let main = prefix == "ypub" || prefix == "zpub";
        raw[..4].copy_from_slice(if main {
            &[0x04, 0x88, 0xb2, 0x1e]
        } else {
            &[0x04, 0x35, 0x87, 0xcf]
        });
        let key = bitcoin::base58::encode_check(&raw);
        let kind = if prefix == "ypub" || prefix == "upub" {
            "p2sh-p2wpkh"
        } else {
            "p2wpkh"
        };
        let mut result = pair(
            d::template(kind, &key, "0"),
            Some(d::template(kind, &key, "1")),
        );
        result["network"] = json!(if main { "main" } else { "test" });
        return Ok(result);
    }
    if prefix == "xpub" || prefix == "tpub" {
        let types = script_types(&options["script_types"])?;
        let network = if prefix == "xpub" { "main" } else { "test" };
        if !types.is_empty() {
            decode(material)?;
            return validate(json!({"xpub":material,"script_types":types,"network":network}));
        }
        if let Some(kind) = options["script_type"].as_str().filter(|s| !s.is_empty()) {
            if !d::SCRIPT_TYPES.contains(&kind) {
                return Err(invalid_script(kind));
            }
            decode(material)?;
            let mut result = pair(
                d::template(kind, material, "0"),
                Some(d::template(kind, material, "1")),
            );
            result["network"] = json!(network);
            return validate(result);
        }
        return Err(AppError::new("validation", "Bare xpub/tpub is ambiguous")
            .with_hint(
                "Paste an output descriptor or a wallet export that includes the script type.",
            )
            .into());
    }
    Err(AppError::new("validation","Unsupported wallet export format").with_hint("Paste a descriptor, a BSMS descriptor record, Bitcoin Core descriptor JSON, Sparrow-style descriptor text, or a ypub/zpub/upub/vpub key.").into())
}

/// The legacy BSMS examples used a placeholder. Check its rejection before
/// exercising the original projection with the address from the frozen plan.
#[cfg(test)]
pub(crate) fn bsms_vector(
    vectors: &Value,
    case: &Value,
    input: &mut Value,
    check: impl FnOnce() -> AppError,
) {
    let name = case["name"].as_str().unwrap();
    let name = name
        .strip_prefix("plan-")
        .or_else(|| name.strip_prefix("material-"))
        .unwrap_or(name);
    if !matches!(name, "bsms-/0/*,/1/*" | "bsms-/0/*") {
        return;
    }
    let err = check();
    assert_eq!(err.code, "validation");
    let prefix = if case["name"].as_str().unwrap().starts_with("plan-") {
        "Could not parse descriptor: "
    } else {
        ""
    };
    assert_eq!(
        err.message,
        format!("{prefix}BSMS first address does not match the descriptor")
    );
    let plan = vectors["plans"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap();
    let address = plan["expected"]["ok"]["targets"][0]["address"]
        .as_str()
        .unwrap();
    let record = input
        .as_str()
        .unwrap()
        .strip_suffix("first-address")
        .unwrap();
    *input = json!(format!("{record}{address}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn python_material_vectors() {
        let vectors: Value =
            serde_json::from_str(include_str!("../tests/vectors/python_descriptors.json")).unwrap();
        for case in vectors["materials"].as_array().unwrap() {
            let mut input = case["material"].clone();
            bsms_vector(&vectors, case, &mut input, || {
                normalize(case["material"].as_str().unwrap(), &case["options"])
                    .err()
                    .unwrap()
                    .into_app()
            });
            let actual = match normalize(input.as_str().unwrap(), &case["options"]) {
                Ok(v) => json!({"ok":v}),
                Err(e) => e.projection(),
            };
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
}
