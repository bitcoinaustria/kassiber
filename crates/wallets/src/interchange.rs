//! Public Bitcoin coordinator formats. Never deserialize a spending keystore.
//! Conversion ends in a checked miniscript policy, not a second wallet engine.
use crate::descriptors::{Error, Result};
use bitcoin::bip32::{DerivationPath, Fingerprint, Xpub};
use miniscript::{Descriptor, DescriptorPublicKey};
use serde_json::{json, Value};
use std::collections::BTreeSet;

type Public = Descriptor<DescriptorPublicKey>;
fn bad() -> Error {
    super::material::validation("Invalid or ambiguous public Bitcoin wallet configuration. Check the network, account origins, threshold and both address branches.")
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or_else(bad)
}
fn parse(s: &str) -> Result<Public> {
    let d = s.parse::<Public>().map_err(|_| bad())?;
    d.sanity_check().map_err(|_| bad())?;
    Ok(d)
}
fn pair(r: String, c: String) -> Value {
    json!({"descriptor":r,"change_descriptor":c})
}
pub(crate) fn sparrow(lines: &[String]) -> Result<Value> {
    let [combined, receive, change] = lines else {
        return Err(bad());
    };
    let d = parse(combined)?;
    let branches = d.into_single_descriptors().map_err(|_| bad())?;
    if branches != [parse(receive)?, parse(change)?] {
        return Err(bad());
    }
    check_pair(receive, change)?;
    Ok(json!({"descriptor":combined}))
}
pub(crate) fn check_pair(receive: &str, change: &str) -> Result<()> {
    let a = parse(receive)?.to_string();
    let b = parse(change)?.to_string();
    let r = a.split('#').next().ok_or_else(bad)?;
    let c = b.split('#').next().ok_or_else(bad)?;
    if !r.contains("/0/*")
        || r.contains("/1/*")
        || r.contains('<')
        || r.replace("/0/*", "/1/*") != c
    {
        return Err(bad());
    }
    Ok(())
}

/// Core emits one row per branch, often interleaved by script type. Match
/// the entire canonical policy, including all key origins and leaf paths.
pub(crate) fn core(rows: &[Value]) -> Result<Vec<Value>> {
    if rows.len() > 512 {
        return Err(bad());
    }
    let mut external = Vec::new();
    let mut internal = std::collections::BTreeMap::new();
    for row in rows {
        if row.get("active").is_some_and(|v| !v.is_boolean())
            || (row.get("desc").is_some() && row.get("descriptor").is_some())
        {
            return Err(bad());
        }
        let desc = row
            .get("desc")
            .or_else(|| row.get("descriptor"))
            .and_then(Value::as_str)
            .ok_or_else(bad)?;
        crate::descriptors::assert_watch_only(desc)?;
        if row["active"] == false {
            continue;
        }
        let canonical = parse(desc)?.to_string();
        let body = canonical.split('#').next().ok_or_else(bad)?.to_owned();
        if row["internal"] == true {
            if !body.contains("/1/*") || internal.insert(body, desc).is_some() {
                return Err(bad());
            }
        } else if row.get("internal").is_none() || row["internal"] == false {
            external.push((body, desc))
        } else {
            return Err(bad());
        }
    }
    let mut pairs = Vec::new();
    for (body, r) in external {
        if body.contains("/1/*") {
            return Err(bad());
        }
        let v = if let Some(c) = internal.remove(&body.replace("/0/*", "/1/*")) {
            check_pair(r, c)?;
            pair(r.to_string(), c.to_string())
        } else if body.contains("/0/*") {
            if rows.len() > 1 {
                return Err(bad());
            }
            // A Core list enumerates the exported branches. The plain
            // descriptor shorthand for an implicit change branch doesn't apply.
            json!({"descriptor":r,"synthesize_change":false})
        } else {
            json!({"descriptor":r})
        };
        pairs.push(v);
    }
    if !internal.is_empty() || pairs.is_empty() {
        return Err(bad());
    }
    Ok(pairs)
}
pub(crate) fn origin_account(raw: &str) -> Result<Value> {
    let (origin, key) = raw
        .strip_prefix('[')
        .and_then(|v| v.split_once(']'))
        .ok_or_else(bad)?;
    let (fingerprint, path) = origin.split_once('/').ok_or_else(bad)?;
    Inputs {
        needed: 1,
        count: 1,
        keys: vec![(key, Some(fingerprint), Some(path))],
        electrum: key.starts_with("zpub") || key.starts_with("vpub"),
        main: None,
    }
    .policy()
}
fn version(main: bool, multi: bool) -> u32 {
    match (main, multi) {
        (true, false) => 0x04b24746,
        (true, true) => 0x02aa7ed3,
        (false, false) => 0x045f1cf6,
        (false, true) => 0x02575483,
    }
}
fn account(encoded: &str, electrum: bool, multi: bool) -> Result<Xpub> {
    if !(100..=120).contains(&encoded.len()) {
        return Err(bad());
    }
    if !electrum {
        return encoded.parse().map_err(|_| bad());
    }
    let mut raw = bitcoin::base58::decode_check(encoded).map_err(|_| bad())?;
    if raw.len() != 78 {
        return Err(bad());
    }
    let main = raw[..4] == version(true, multi).to_be_bytes();
    if !main && raw[..4] != version(false, multi).to_be_bytes() {
        return Err(bad());
    }
    raw[..4].copy_from_slice(&if main { 0x0488b21eu32 } else { 0x043587cfu32 }.to_be_bytes());
    Xpub::decode(&raw).map_err(|_| bad())
}
fn slip(x: &Xpub, multi: bool) -> String {
    let mut bytes = x.encode();
    bytes[..4]
        .copy_from_slice(&version(x.network == bitcoin::NetworkKind::Main, multi).to_be_bytes());
    bitcoin::base58::encode_check(&bytes)
}
struct Inputs<'a> {
    needed: usize,
    count: usize,
    // Optional origins are accepted only from Electrum watch-only files.
    keys: Vec<(&'a str, Option<&'a str>, Option<&'a str>)>,
    electrum: bool,
    main: Option<bool>,
}
impl Inputs<'_> {
    fn policy(&self) -> Result<Value> {
        if self.keys.len() != self.count
            || !(1..=16).contains(&self.count)
            || !(1..=self.count).contains(&self.needed)
        {
            return Err(bad());
        }
        let multi = self.count > 1;
        let mut seen = BTreeSet::new();
        let mut origins = BTreeSet::new();
        let mut network = self.main;
        let mut keys = vec![];
        for &(raw, fp, path) in &self.keys {
            let x = account(raw, self.electrum, multi)?;
            let main = x.network == bitcoin::NetworkKind::Main;
            if network.replace(main).is_some_and(|n| n != main) || !seen.insert(x.public_key) {
                return Err(bad());
            }
            match (fp, path) {
                (Some(fp), Some(path)) => {
                    let fp = fp.parse::<Fingerprint>().map_err(|_| bad())?;
                    let p = path.parse::<DerivationPath>().map_err(|_| bad())?;
                    let h = 1 << 31;
                    let v = p.to_u32_vec();
                    if !origins.insert(fp)
                        || v.len() != x.depth as usize
                        || p.as_ref().last() != Some(&x.child_number)
                        || v.len() != if multi { 4 } else { 3 }
                        || v[0] != h + if multi { 48 } else { 84 }
                        || v[1] != h + u32::from(!main)
                        || v[2] < h
                        || (multi && v[3] != h + 2)
                    {
                        return Err(bad());
                    }
                    keys.push(format!("[{fp}/{p}]{x}"));
                }
                (None, None) if self.electrum => keys.push(x.to_string()),
                _ => return Err(bad()),
            }
        }
        let branch = |b| -> Result<String> {
            let keys = keys
                .iter()
                .map(|k| format!("{k}/{b}/*"))
                .collect::<Vec<_>>()
                .join(",");
            let body = if multi {
                format!("wsh(sortedmulti({},{keys}))", self.needed)
            } else {
                format!("wpkh({keys})")
            };
            Ok(parse(&body)?.to_string())
        };
        Ok(pair(branch(0)?, branch(1)?))
    }
}
pub(crate) fn multisig_file(s: &str) -> Result<Value> {
    let mut path = None;
    let mut policy = None;
    let mut format = None;
    let mut keys = vec![];
    for line in s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (name, value) = line.split_once(':').ok_or_else(bad)?;
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "name" => (),
            "policy" if policy.is_none() => {
                let parts = value.split_whitespace().collect::<Vec<_>>();
                let [k, "of", n] = parts.as_slice() else {
                    return Err(bad());
                };
                policy = Some((
                    k.parse().map_err(|_| bad())?,
                    n.parse::<usize>().map_err(|_| bad())?,
                ));
            }
            "format" if format.is_none() => format = Some(value),
            "derivation" => path = Some(value),
            _ => keys.push((value, Some(name.trim()), path)),
        }
    }
    let (needed, count) = policy.ok_or_else(bad)?;
    if count < 2 || format != Some("P2WSH") {
        return Err(bad());
    }
    Inputs {
        needed,
        count,
        keys,
        electrum: false,
        main: None,
    }
    .policy()
}
pub(crate) fn json_wallet(v: &Value) -> Result<Value> {
    if v.get("extendedPublicKeys").is_some() {
        if v["addressType"] != "P2WSH" || v.get("wallet_type").is_some() {
            return Err(bad());
        }
        let main = match text(v, "network")? {
            "mainnet" | "main" => true,
            "testnet" | "test" | "regtest" | "signet" | "testnet4" => false,
            _ => return Err(bad()),
        };
        let q = &v["quorum"];
        let count = q["totalSigners"].as_u64().ok_or_else(bad)? as usize;
        if count < 2 {
            return Err(bad());
        }
        let needed = q["requiredSigners"].as_u64().ok_or_else(bad)? as usize;
        let mut keys = vec![];
        for key in v["extendedPublicKeys"].as_array().ok_or_else(bad)? {
            keys.push((
                text(key, "xpub")?,
                Some(text(key, "xfp")?),
                Some(text(key, "bip32Path")?),
            ))
        }
        return Inputs {
            needed,
            count,
            keys,
            electrum: false,
            main: Some(main),
        }
        .policy();
    }
    let (needed, count) = match text(v, "wallet_type")? {
        "standard" => (1, 1),
        raw => {
            let (k, n) = raw.split_once("of").ok_or_else(bad)?;
            (
                k.parse().map_err(|_| bad())?,
                n.parse::<usize>().map_err(|_| bad())?,
            )
        }
    };
    if v["use_encryption"] == true
        || count > 16
        || (count == 1 && v["wallet_type"] != "standard")
        || v.as_object()
            .ok_or_else(bad)?
            .keys()
            .filter(|k| *k == "keystore" || k.starts_with('x') && k.ends_with('/'))
            .count()
            != count
    {
        return Err(bad());
    }
    let mut keys = vec![];
    for i in 1..=count {
        let item = &v[if count == 1 {
            "keystore".to_owned()
        } else {
            format!("x{i}/")
        }];
        if item["type"] != "bip32" {
            return Err(bad());
        }
        keys.push((
            text(item, "xpub")?,
            item["root_fingerprint"].as_str(),
            item["derivation"].as_str(),
        ));
    }
    Inputs {
        needed,
        count,
        keys,
        electrum: true,
        main: None,
    }
    .policy()
}
pub(crate) fn export(
    out: &mut Value,
    keys: Vec<DescriptorPublicKey>,
    required: usize,
    network: &str,
) -> Result<()> {
    let multi = keys.len() > 1;
    let body = text(out, "multipath")?.to_owned();
    let checked = parse(&body)?.to_string();
    out["combined"] = json!(format!("{checked}\n"));
    let desc = text(out, "descriptor")?.lines().collect::<Vec<_>>();
    let [r, c] = desc.as_slice() else {
        return Err(bad());
    };
    // Bitcoin Core importdescriptors expects the request array, not the
    // listdescriptors response wrapper. Zero includes historical activity.
    let core = json!([{"desc":r,"active":true,"timestamp":0,"internal":false},{"desc":c,"active":true,"timestamp":0,"internal":true}]);
    let specter = json!({"label":"Kassiber","blockheight":0,"descriptor":r,"change_descriptor":c});
    out["core"] = json!(core.to_string());
    out["specter"] = json!(specter.to_string());
    let count = keys.len();
    let mut electrum = json!({"wallet_type":if multi{format!("{required}of{count}")}else{"standard".into()},"use_encryption":false});
    let mut caravan = vec![];
    let mut public = vec![];
    for (index, key) in keys.into_iter().enumerate() {
        let DescriptorPublicKey::XPub(x) = key else {
            return Err(bad());
        };
        let mut item = json!({"type":"bip32","xpub":slip(&x.xkey,multi),"pw_hash_version":1});
        if let Some((fp, path)) = x.origin {
            let path = format!("m/{path}");
            item["derivation"] = json!(path);
            item["root_fingerprint"] = json!(fp.to_string());
            caravan.push(json!({"name":format!("Key {}",index+1),"method":"text","bip32Path":path,"xpub":x.xkey.to_string(),"xfp":fp.to_string()}));
            public.push(json!({"fingerprint":fp.to_string(),"account":format!("[{fp}/{}]{}",path.trim_start_matches("m/"),x.xkey)}));
        }
        electrum[if multi {
            format!("x{}/", index + 1)
        } else {
            "keystore".into()
        }] = item;
    }
    out["accounts"] = json!(public);
    if json_wallet(&electrum).is_ok() {
        out["electrum"] = json!(electrum.to_string())
    }
    if multi && caravan.len() == count {
        let file = json!({"name":"Kassiber","addressType":"P2WSH","network":match network{"main"=>"mainnet","test"=>"testnet",other=>other},"client":{"type":"public"},"quorum":{"requiredSigners":required,"totalSigners":count},"extendedPublicKeys":caravan,"startingAddressIndex":0});
        if json_wallet(&file).is_ok() {
            out["caravan"] = json!(file.to_string())
        }
        out["diy"] = json!(format!("addwallet Kassiber&{}\n", body.replace('\'', "h")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{descriptors, material};
    const SINGLE:&str="wpkh([3442193e/84'/1'/0']tpubDDNRbZGvdA33cgpY5uy2mmphT7sK4uciRjcQScSd64S5KRyZDxHcPuzs24or84Hywugb2JbEEt2jWH8fduiN9cmZzkSj8sSSx6txXkhXyZs/<0;1>/*)#hvc6s07u";
    const MULTI:&str="wsh(sortedmulti(2,[3442193e/48'/1'/0'/2']tpubDEC8p4skY4i7mNjxt9yF3u7my5T6KtGLcvEDcH5rKA6XVtJN4JV3SsHWoePTqsHNh47WBkQ79r77KsUYc2PAmaqqasBJMvidbxiupZpJexg/<0;1>/*,[f915f65b/48'/1'/0'/2']tpubDEQbasQqQjW5rdgdTeyX1fQSvHXKkT6rHATySU2Nu4txRzduM5ggAPjQ9i96Wu17p7QwS9ogHCBAELynpvJ577WHGfK1fPCRcdMRUbAMpnC/<0;1>/*,[0c327bcc/48'/1'/0'/2']tpubDFiDVXxqdYZYmtCKEqkMxAszYFF8JUKM6jBNnoAiguM9TxaSPKzzkL9SjFJ8WtqCqcs8r7dRPhJKWQV4oGjxHJ13twSFuxL5LprgEFSQB6f/<0;1>/*))#yppjxqpc";
    #[test]
    fn native_multisig_exports_match_the_same_existing_descriptor() {
        let keys = MULTI
            .split('[')
            .skip(1)
            .map(|part| {
                let (origin, rest) = part.split_once(']').unwrap();
                let (fp, path) = origin.split_once('/').unwrap();
                let key = rest.split('/').next().unwrap();
                json!({"xfp":fp,"bip32Path":format!("m/{path}"),"xpub":key})
            })
            .collect::<Vec<_>>();
        let mut file = String::from("Policy: 2 of 3\nFormat: P2WSH\nDerivation: m/48'/1'/0'/2'\n");
        for key in &keys {
            file.push_str(&format!(
                "{}: {}\n",
                key["xfp"].as_str().unwrap(),
                key["xpub"].as_str().unwrap()
            ));
        }
        let mut caravan = json!({"network":"signet","addressType":"P2WSH",
          "quorum":{"requiredSigners":2,"totalSigners":3},"extendedPublicKeys":keys});
        let read = |s: &str| {
            let mut cfg = material::normalize(s, &json!({"network":"signet"})).ok()?;
            cfg["network"] = json!("signet");
            crate::descriptors::encode_public(&cfg)
        };
        let expected = read(MULTI).unwrap();
        assert_eq!(read(&file).unwrap(), expected);
        assert_eq!(read(&caravan.to_string()).unwrap(), expected);
        assert!(read(&file.replace("2 of 3", "4 of 3")).is_none());
        assert!(read(&caravan.to_string().replace("signet", "testnet4")).is_none());
        caravan["extendedPublicKeys"][1] = caravan["extendedPublicKeys"][0].clone();
        assert!(read(&caravan.to_string()).is_none());
    }

    fn addresses(input: &str) -> Vec<String> {
        let mut cfg = material::normalize(input, &json!({"network":"regtest"}))
            .map_err(crate::descriptors::Error::into_app)
            .unwrap_or_else(|e| panic!("{}: {input}", e.message));
        cfg["network"] = json!("regtest");
        let p = descriptors::load(&cfg).ok().unwrap().unwrap();
        p.derive(None, 0, 5)
            .ok()
            .expect("derive")
            .into_iter()
            .map(|r| r["address"].as_str().unwrap().to_string())
            .collect()
    }
    #[test]
    fn origin_and_electrum_export_require_compatible_key_versions_and_paths() {
        let key = SINGLE.split(']').nth(1).unwrap().split('/').next().unwrap();
        let origin = format!("[3442193e/84'/1'/0']{key}");
        let mut raw = bitcoin::base58::decode_check(key).unwrap();
        raw[..4].copy_from_slice(&version(false, false).to_be_bytes());
        let electrum = json!({"wallet_type":"standard","keystore":{"type":"bip32",
          "xpub":bitcoin::base58::encode_check(&raw),"root_fingerprint":"3442193e","derivation":"m/84'/1'/0'"}});
        let expected = origin_account(&origin).ok().unwrap();
        assert_eq!(json_wallet(&electrum).ok().unwrap(), expected);
        assert!(origin_account(&origin.replace("84'", "49'")).is_err());
        assert!(origin_account(&origin.replace("/1'/", "/0'/")).is_err());
        assert!(json_wallet(
            &json!({"use_encryption":true,"wallet_type":"standard","keystore":electrum["keystore"]})
        )
        .is_err());
    }

    #[test]
    fn public_formats_preserve_both_branches() {
        for d in [SINGLE, MULTI] {
            let multi = d == MULTI;
            let expected = addresses(d);
            assert_eq!(expected.len(), 10);
            let pair = parse(d).ok().unwrap().into_single_descriptors().unwrap();
            let text = format!("{}\n{}\n", pair[0], pair[1]);
            assert_eq!(addresses(&format!("# Receive and change descriptor:\n{d}\n# Receive descriptor:\n{}\n# Change descriptor:\n{}",pair[0],pair[1])),expected);
            assert!(
                material::normalize(&format!("{d}\n{}\n{}", pair[1], pair[0]), &Value::Null)
                    .is_err()
            );
            assert!(material::normalize(&format!("{d}x"), &Value::Null).is_err());
            let mut out = json!({"multipath":d.split('#').next(),"descriptor":text});
            let (k, keys) = crate::draft::policy(&pair[0].to_string(), 0).unwrap();
            export(&mut out, keys, k, "regtest").ok().unwrap();
            for key in [
                "descriptor",
                "combined",
                "core",
                "specter",
                "electrum",
                "caravan",
                "diy",
            ] {
                if !multi && matches!(key, "caravan" | "diy") {
                    continue;
                }
                let content = out[key].as_str().unwrap_or_else(|| panic!("{key}"));
                assert_eq!(addresses(content), expected, "{key}");
            }
            let account = out["accounts"][0]["account"].as_str().unwrap();
            if multi {
                assert!(material::normalize(account, &Value::Null).is_err());
            } else {
                assert_eq!(addresses(account), expected);
                assert!(material::normalize(&account.replace("/84", "/48"), &Value::Null).is_err());
            }
            let mut unsafe_file: Value =
                serde_json::from_str(out["electrum"].as_str().unwrap()).unwrap();
            unsafe_file["seed"] = json!("never accept private storage");
            assert!(material::normalize(&unsafe_file.to_string(), &Value::Null).is_err());
        }
    }

    #[test]
    fn core_pairs_by_policy_and_requires_explicit_account_selection() {
        let a = parse(SINGLE)
            .ok()
            .unwrap()
            .into_single_descriptors()
            .unwrap();
        let b = parse(MULTI)
            .ok()
            .unwrap()
            .into_single_descriptors()
            .unwrap();
        let items = json!([{"desc":a[0].to_string()},{"desc":b[0].to_string()},{"desc":b[1].to_string(),"internal":true},{"desc":a[1].to_string(),"internal":true}]);
        let rows = items.as_array().unwrap();
        let choices = core(rows).ok().unwrap();
        assert_eq!(choices[0]["change_descriptor"], a[1].to_string());
        assert_eq!(choices[1]["change_descriptor"], b[1].to_string());
        assert!(core(&rows[..3]).is_err());
        assert!(core(&[json!({"desc":SINGLE,"descriptor":MULTI})]).is_err());
        assert!(core(&[json!({"desc":SINGLE,"active":"false"})]).is_err());
        assert!(material::normalize(
            &json!({"descriptor":SINGLE,"receive":MULTI}).to_string(),
            &Value::Null
        )
        .is_err());
        assert!(
            material::normalize(&json!({"descriptors":items}).to_string(), &Value::Null).is_err()
        );
    }
}
