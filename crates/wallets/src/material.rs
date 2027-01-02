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
    checked_bsms(text, options, true)
}

/// Loading a saved raw record must never reinterpret its historical branches.
pub(crate) fn stored_bsms(text: &str, options: &Value) -> Result<Option<Value>> {
    checked_bsms(text, options, false)
}

fn checked_bsms(text: &str, options: &Value, importing: bool) -> Result<Option<Value>> {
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
    let record = expand_bsms(descriptor, &lines[2], BsmsUse::Intake)?;
    // Verify the coordinator's address before any caller discards the text.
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
    } else {
        // An address or tpub cannot distinguish the test-family environments.
        config["network"] = json!("main");
    }
    if matches_first(&config, expected)? {
        return Ok(Some(record));
    }

    // Nunchuk writes account/* but derives the coordinator address at account/0/0.
    // Only try that convention for a checksummed, unrestricted account export.
    // Explicit paths, overrides and literal matches always keep their meaning.
    if importing
        && lines[1].contains('#')
        && lines[2].eq_ignore_ascii_case("no path restrictions")
        && account_wildcards(descriptor)
    {
        let expanded = descriptor.replace("/*", "/<0;1>/*");
        config["descriptor"] = json!(expanded);
        if matches_first(&config, expected)? {
            let mut record = record;
            record["descriptor"] = config["descriptor"].take();
            return Ok(Some(record));
        }
    }
    Err(validation(
        "BSMS first address does not match the descriptor",
    ))
}

fn matches_first(config: &Value, expected: &str) -> Result<bool> {
    let plan = d::load(config)?.ok_or_else(|| validation("Invalid BSMS descriptor"))?;
    let rows = plan.derive(Some(0), 0, 1)?;
    Ok(plan.chain == "bitcoin"
        && rows.first().and_then(|row| row["address"].as_str()) == Some(expected))
}

fn account_wildcards(descriptor: &str) -> bool {
    use miniscript::{descriptor::Wildcard, Descriptor, DescriptorPublicKey, ForEachKey};
    descriptor
        .parse::<Descriptor<DescriptorPublicKey>>()
        .is_ok_and(|policy| {
            policy.has_wildcard()
                && policy.for_each_key(|key| {
                    matches!(key, DescriptorPublicKey::XPub(x)
                if x.origin.is_some() && x.derivation_path.is_empty()
                && x.wildcard == Wildcard::Unhardened)
                })
        })
}

#[derive(PartialEq)]
enum BsmsUse {
    Intake,
    StoredPolicyComparison,
}

fn expand_bsms(descriptor: &str, paths: &str, usage: BsmsUse) -> Result<Value> {
    if !looks_like(descriptor) {
        return Err(
            AppError::new("validation", "BSMS key records are not wallet descriptors")
                .with_hint("Paste the coordinator descriptor record, not a signer key record.")
                .into(),
        );
    }
    if paths.to_lowercase() == "no path restrictions" {
        if descriptor.contains("/**") {
            return Err(validation(
                "BSMS descriptor template requires path restrictions",
            ));
        }
        return Ok(
            json!({"descriptor":descriptor,"descriptor_source":"bsms","synthesize_change":false}),
        );
    }
    let restrictions: Vec<_> = paths
        .split(',')
        .map(kassiber_pytext::strip)
        .filter(|s| usage == BsmsUse::Intake || !s.is_empty())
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
    if (usage == BsmsUse::Intake && restrictions.first() == restrictions.get(1))
        || descriptor
            .matches("/**")
            .count()
            .saturating_mul(paths.len())
            > 65536
    {
        return Err(validation("Invalid BSMS path restrictions"));
    }
    let mut result = json!({"descriptor":descriptor.replace("/**",restrictions[0]),"descriptor_source":"bsms","synthesize_change":false});
    if restrictions.len() > 1 {
        result["change_descriptor"] = json!(descriptor.replace("/**", restrictions[1]));
    }
    Ok(result)
}

/// Older direct config writes could retain an unchecked coordinator record.
/// Only recover its plan fingerprint for comparing an explicit repair. Never
/// pass the legacy expansion to intake, storage, derivation or sync.
pub(crate) fn rejected_bsms_fingerprint(stored: &Value) -> Result<Option<String>> {
    let Some(raw) = stored["descriptor"].as_str() else {
        return Ok(None);
    };
    if stored_bsms(raw, stored).is_ok() {
        return Ok(None);
    }
    let record = lines(raw);
    if record.len() < 4 {
        return Err(validation("Incomplete stored BSMS record"));
    }
    d::assert_watch_only(raw)?;
    let expanded = expand_bsms(&record[1], &record[2], BsmsUse::StoredPolicyComparison)?;
    let mut previous = stored.clone();
    previous["descriptor"] = expanded["descriptor"].clone();
    previous["synthesize_change"] = json!(false);
    // Before address verification, an explicit change descriptor took
    // precedence over the coordinator's second path.
    if kassiber_pytext::strip(&d::field(stored, "change_descriptor")).is_empty() {
        previous["change_descriptor"] = expanded["change_descriptor"].clone();
    }
    let plan = d::load(&previous)?.ok_or_else(|| validation("Invalid stored BSMS policy"))?;
    Ok(Some(plan.fingerprint))
}

const RECEIVE: &[&str] = &[
    "descriptor",
    "recv_descriptor",
    "receive_descriptor",
    "external_descriptor",
    "receive",
    "external",
];
const CHANGE: &[&str] = &[
    "change_descriptor",
    "internal_descriptor",
    "change",
    "internal",
];

fn unique_field(payload: &Value, keys: &[&str]) -> Result<Option<String>> {
    let mut field = None;
    for key in keys {
        let Some(value) = payload.get(key).filter(|v| !v.is_null()) else {
            continue;
        };
        let text = value
            .as_str()
            .map(kassiber_pytext::strip)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| validation("Invalid descriptor field"))?;
        if field.replace(text.to_owned()).is_some() {
            return Err(validation("Ambiguous descriptor fields"));
        }
    }
    Ok(field)
}
// An export can confirm the caller's selection, never supply it. In particular,
// "main" and "test" have different meanings on Bitcoin and Liquid.
fn check_scope(payload: &Value, chain: &str, network: &str) -> Result<()> {
    let mismatch = || validation("Wallet export does not match the selected chain or network");
    for key in ["chain", "network", "chain_network", "bitcoin_network"] {
        let Some(value) = payload.get(key) else {
            continue;
        };
        let declared = value
            .as_str()
            .filter(|s| !kassiber_pytext::strip(s).is_empty())
            .ok_or_else(mismatch)?;
        let matches = match key {
            "chain" => d::normalize_chain(declared).is_ok_and(|c| c == chain),
            "bitcoin_network" if chain != "bitcoin" => false,
            _ => d::normalize_network(chain, declared).is_ok_and(|n| n == network),
        };
        if !matches {
            return Err(mismatch());
        }
    }
    Ok(())
}

fn from_json(payload: &Value, options: &Value) -> Result<Vec<Value>> {
    let invalid = || validation("Invalid wallet chain or network selection");
    let selected = |key: &str| match options.get(key) {
        None | Some(Value::Null) => Ok(""),
        Some(v) => v.as_str().ok_or_else(invalid),
    };
    let chain = d::normalize_chain(selected("chain")?).map_err(|_| invalid())?;
    let network = d::normalize_network(&chain, selected("network")?).map_err(|_| invalid())?;
    check_scope(payload, &chain, &network)?;
    if payload.get("xpub").is_some()
        || (payload.get("keystore").is_some() && payload.get("wallet_type").is_none())
    {
        return Err(validation("Mixed wallet formats"));
    }
    check_json_secrets(payload, chain == "liquid")?;
    let receive = unique_field(payload, RECEIVE)?;
    let change = unique_field(payload, CHANGE)?;
    if payload.get("extendedPublicKeys").is_some() || payload.get("wallet_type").is_some() {
        if chain != "bitcoin"
            || receive.is_some()
            || change.is_some()
            || payload.get("descriptors").is_some()
        {
            return Err(validation("Mixed wallet formats"));
        }
        return Ok(vec![crate::interchange::json_wallet(payload)?]);
    }
    if let Some(rows) = payload
        .get("descriptors")
        .or_else(|| payload.is_array().then_some(payload))
    {
        if chain != "bitcoin" || receive.is_some() || change.is_some() {
            return Err(validation("Mixed wallet formats"));
        }
        let rows = rows
            .as_array()
            .ok_or_else(|| validation("Invalid descriptor list"))?;
        for row in rows {
            check_scope(row, &chain, &network)?;
        }
        return crate::interchange::core(rows);
    }
    Ok(vec![pair(
        receive.ok_or_else(|| validation("Unsupported wallet configuration"))?,
        change,
    )])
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
    if !text.contains('(') {
        return Ok(None);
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
        if !looks_like(&line) {
            return Err(validation("Unsupported wallet export format"));
        }
        descriptors.push(line);
    }
    if receive.is_none() && change.is_none() && descriptors.is_empty() {
        return Ok(None);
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
    if key.len() > 120
        || key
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
// Do not let a later JSON member shadow a policy, network or secret field.
fn public_json(text: &str) -> Result<Value> {
    use serde::de::{Deserialize, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
    struct Checked;
    impl<'de> Deserialize<'de> for Checked {
        fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
            d.deserialize_any(Checked)
        }
    }
    impl<'de> Visitor<'de> for Checked {
        type Value = Checked;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("wallet JSON")
        }
        fn visit_map<M: MapAccess<'de>>(self, mut m: M) -> std::result::Result<Checked, M::Error> {
            let mut keys = std::collections::BTreeSet::new();
            while let Some(k) = m.next_key::<String>()? {
                if !keys.insert(k) {
                    return Err(M::Error::custom("duplicate field"));
                }
                m.next_value::<Checked>()?;
            }
            Ok(self)
        }
        fn visit_seq<S: SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> std::result::Result<Checked, S::Error> {
            while seq.next_element::<Checked>()?.is_some() {}
            Ok(self)
        }
        fn visit_bool<E>(self, _: bool) -> std::result::Result<Checked, E> {
            Ok(self)
        }
        fn visit_i64<E>(self, _: i64) -> std::result::Result<Checked, E> {
            Ok(self)
        }
        fn visit_u64<E>(self, _: u64) -> std::result::Result<Checked, E> {
            Ok(self)
        }
        fn visit_f64<E>(self, _: f64) -> std::result::Result<Checked, E> {
            Ok(self)
        }
        fn visit_str<E>(self, _: &str) -> std::result::Result<Checked, E> {
            Ok(self)
        }
        fn visit_unit<E>(self) -> std::result::Result<Checked, E> {
            Ok(self)
        }
    }
    let invalid = |_| validation("Invalid or ambiguous wallet JSON");
    serde_json::from_str::<Checked>(text).map_err(invalid)?;
    serde_json::from_str(text).map_err(invalid)
}

fn check_tokens(text: &str) -> Result<()> {
    for token in text.split(|ch: char| !ch.is_ascii_alphanumeric()) {
        if matches!(token.len(), 51 | 52 | 111 | 112) {
            d::assert_standalone_watch_only(token)?;
        }
    }
    Ok(())
}

fn confidential(text: &str) -> bool {
    text.starts_with("ct(") || text.starts_with("blinded(")
}

fn check_json_secrets(value: &Value, liquid: bool) -> Result<()> {
    match value {
        Value::Object(o) => o.iter().try_for_each(|(k, v)| {
            // A Liquid view key precedes the first comma. Keep scanning
            // everything after it, including any suffix the descriptor
            // parser strips. validate also checks both spending expressions.
            if liquid && (RECEIVE.contains(&k.as_str()) || CHANGE.contains(&k.as_str())) {
                if let Some((_, rest)) = v
                    .as_str()
                    .map(kassiber_pytext::strip)
                    .filter(|s| confidential(s))
                    .and_then(|s| s.split_once(','))
                {
                    return check_tokens(rest);
                }
            }
            // An empty field holds no key.
            if !v.is_null()
                && v.as_str() != Some("")
                && matches!(
                    k.to_ascii_lowercase().replace(['-', '_', ' '], "").as_str(),
                    "xprv"
                        | "seed"
                        | "mnemonic"
                        | "passphrase"
                        | "privatekey"
                        | "password"
                        | "seedphrase"
                        | "recoveryphrase"
                        | "encryptedseed"
                        | "encryptedsecret"
                        | "xpriv"
                        | "privkey"
                )
            {
                return Err(validation("Only public wallet configurations are accepted"));
            }
            check_tokens(k)?;
            check_json_secrets(v, false)
        }),
        Value::Array(a) => a.iter().try_for_each(|v| check_json_secrets(v, false)),
        Value::String(s) => check_tokens(s),
        _ => Ok(()),
    }
}
fn validate(value: Value) -> Result<Value> {
    d::assert_standalone_watch_only(&d::field(&value, "xpub"))?;
    d::assert_watch_only(&d::field(&value, "descriptor"))?;
    d::assert_watch_only(&d::field(&value, "change_descriptor"))?;
    let r = d::field(&value, "descriptor");
    let c = d::field(&value, "change_descriptor");
    if !confidential(&r) && !r.starts_with("el") {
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
    let mut accounts = public_accounts(input, options)?;
    if accounts.len() != 1 {
        return Err(validation(
            "Select one account from the descriptor list before importing",
        ));
    }
    let account = accounts.remove(0);
    if account["synthesize_change"] == false {
        for key in ["descriptor", "change_descriptor"] {
            let supplied = d::field(options, key);
            if !supplied.is_empty() && supplied != d::field(&account, key) {
                return Err(validation("Wallet export descriptor override"));
            }
        }
    }
    Ok(account)
}

pub(crate) fn public_accounts(input: &str, options: &Value) -> Result<Vec<Value>> {
    if input.len() > 1024 * 1024 {
        return Err(validation("Wallet export is too large"));
    }
    let material = kassiber_pytext::strip(input);
    if material.is_empty() {
        return Err(AppError::new("validation", "Wallet export is required")
            .with_hint("Paste a descriptor, descriptor export, or supported extended public key.")
            .into());
    }
    d::assert_standalone_watch_only(material)?;
    if !confidential(material) {
        let mut words = 0;
        for word in material.split(|ch: char| !ch.is_ascii_alphabetic()) {
            if word.is_empty() {
                continue;
            }
            if word.len() <= 8
                && bip39::Language::English
                    .find_word(&word.to_ascii_lowercase())
                    .is_some()
            {
                words += 1;
                if words >= 12 {
                    return Err(d::spending_error().into());
                }
            } else {
                words = 0;
            }
        }
    }
    if material.starts_with('{')
        || material.starts_with('[')
            // The first `]` of a JSON list can close a key's origin inside a
            // quoted descriptor. An `[origin]xpub` line has no quotes.
            && !material.split_once(']').is_some_and(|(origin, key)| {
                !origin.contains('"')
                    && ["xpub", "tpub", "zpub", "vpub"]
                        .iter()
                        .any(|prefix| key.starts_with(prefix))
            })
    {
        let payload = public_json(material)?;
        return from_json(&payload, options)?
            .into_iter()
            .map(validate)
            .collect();
    }
    if !confidential(material) {
        check_tokens(material)?;
    }
    Ok(vec![single(material, options)?])
}

fn single(material: &str, options: &Value) -> Result<Value> {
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
        let version: u32 = match prefix {
            "ypub" => 0x049d7cb2,
            "zpub" => 0x04b24746,
            "upub" => 0x044a5262,
            "vpub" => 0x045f1cf6,
            _ => unreachable!(),
        };
        if raw.len() != 78 || raw[..4] != version.to_be_bytes() {
            return Err(validation("Invalid extended public key"));
        }
        let main = prefix == "ypub" || prefix == "zpub";
        raw[..4].copy_from_slice(if main {
            &[0x04, 0x88, 0xb2, 0x1e]
        } else {
            &[0x04, 0x35, 0x87, 0xcf]
        });
        let key = bitcoin::bip32::Xpub::decode(&raw)
            .map_err(|_| validation("Invalid extended public key"))?
            .to_string();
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
            bitcoin::bip32::Xpub::decode(&decode(material)?)
                .map_err(|_| validation("Invalid extended public key"))?;
            return validate(json!({"xpub":material,"script_types":types,"network":network}));
        }
        if let Some(kind) = options["script_type"].as_str().filter(|s| !s.is_empty()) {
            if !d::SCRIPT_TYPES.contains(&kind) {
                return Err(invalid_script(kind));
            }
            bitcoin::bip32::Xpub::decode(&decode(material)?)
                .map_err(|_| validation("Invalid extended public key"))?;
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
    const PUBLIC: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

    #[test]
    fn descriptor_json_confirms_scope_without_selecting_it() {
        let descriptor = format!("wpkh({PUBLIC})");
        let parse = |options, mut export: Value| {
            export["descriptor"] = json!(descriptor);
            normalize(&export.to_string(), &options)
        };
        for (options, export) in [
            (
                json!({}),
                json!({"chain":" BTC ", "bitcoin_network":"mainnet"}),
            ),
            (
                json!({"chain":"onchain","network":"testnet"}),
                json!({"network":"test","bitcoin_network":"testnet"}),
            ),
            (
                json!({"chain":"liquid"}),
                json!({"network":"mainnet","chain_network":"liquidv1"}),
            ),
            (
                json!({"chain":" LBTC ","network":"test"}),
                json!({"chain":"Elements","network":"liquidtestnet"}),
            ),
            (
                json!({"chain":"elements","network":"elementsregtest"}),
                json!({"chain":"liquid","chain_network":"regtest"}),
            ),
        ] {
            assert_eq!(
                parse(options, export).ok(),
                Some(json!({"descriptor":descriptor}))
            );
        }
        for export in [
            json!({"chain":"bitcoin"}),
            json!({"chain":"PRIVATE_MARKER"}),
            json!({"chain":null}),
            json!({"chain":"  "}),
            json!({"chain":true}),
            json!({"bitcoin_network":"main"}),
            json!({"bitcoin_network":"liquidv1"}),
            json!({"network":"liquidv1", "chain_network":"test"}),
            json!({"network":"PRIVATE_MARKER"}),
            json!({"network":"signet"}),
            json!({"network":"testnet4"}),
            json!({"network":null}),
            json!({"network":" "}),
            json!({"chain_network":[]}),
        ] {
            let err = parse(json!({"chain":"liquid"}), export).err().unwrap();
            assert!(!err.projection().to_string().contains("PRIVATE_MARKER"));
        }
        assert!(parse(json!({}), json!({"chain":"elements"})).is_err());
        assert!(parse(json!({}), json!({"network":"liquidv1"})).is_err());
        assert!(parse(
            json!({"network":"testnet4"}),
            json!({"bitcoin_network":"test"})
        )
        .is_err());
        let rows = json!({"descriptors":[{"desc":descriptor,"chain":"liquid"}]});
        assert!(normalize(&rows.to_string(), &Value::Null).is_err());
    }

    #[test]
    fn a_core_descriptor_list_whose_keys_name_their_origin_is_a_list() {
        let key = "[4ba43603/84h/0h/0h]xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A";
        let [receive, change] = [0, 1].map(|branch| format!("wpkh({key}/{branch}/*)"));
        let list = json!([
            {"desc":receive, "active":true, "internal":false, "range":[0, 999], "timestamp":"now"},
            {"desc":change, "active":true, "internal":true, "range":[0, 999], "timestamp":"now"},
        ]);
        for export in [list.to_string(), format!("{list:#}")] {
            assert_eq!(
                normalize(&export, &Value::Null).ok(),
                Some(json!({"descriptor":receive, "change_descriptor":change}))
            );
        }
        // One key with its origin stays one account.
        let account = normalize(key, &Value::Null).ok().unwrap();
        let descriptor = account["descriptor"].as_str().unwrap();
        assert!(descriptor.contains("[4ba43603/84") && descriptor.contains("]xpub6CFtfy4QX"));
    }

    #[test]
    fn liquid_json_allows_private_view_keys_only_in_the_blinding_slot() {
        let key = bitcoin::PrivateKey::new(
            bitcoin::secp256k1::SecretKey::from_slice(&[13; 32]).unwrap(),
            bitcoin::Network::Bitcoin,
        )
        .to_wif();
        let descriptor = format!("ct({key},elwpkh({PUBLIC}))");
        let options = json!({"chain":"liquid"});
        let export = json!({"descriptor":descriptor}).to_string();
        assert!(normalize(&export, &Value::Null).is_err());
        for network in ["liquidv1", "liquidtestnet", "elementsregtest"] {
            let args = json!({"chain":"liquid","network":network,"wallet_material":export});
            let preview = crate::preview(&args).ok().unwrap();
            assert_eq!(
                kassiber_envelope::get(&preview, "network"),
                Some(&kassiber_envelope::s(network))
            );
            assert!(!format!("{preview:?}").contains(&key));
        }
        for invalid in [
            json!({"descriptor":format!("ct({key},elwpkh({key}))")}),
            json!({"descriptor":descriptor,"change_descriptor":format!("blinded({key},wpkh({key}))")}),
            json!({"descriptor":descriptor, "metadata":{"descriptor":descriptor}}),
            json!({"descriptor":descriptor, "note":key}),
            json!({"descriptor":format!("{descriptor}#{key}")}),
        ] {
            let err = normalize(&invalid.to_string(), &options).err().unwrap();
            assert!(!err.projection().to_string().contains(&key));
        }
    }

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
