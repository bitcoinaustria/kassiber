//! BCR-2020-010 crypto-output. Only native SegWit accounts with full
//! origins and the implicit /<0;1>/* children used by this wallet setup.
//! All decoded text goes through the daemon's normal descriptor validation.
use super::{Purpose, public_key};
use bitcoin::bip32::{DerivationPath, Xpub};
use minicbor::{Decoder, Encoder, data::Tag};
use serde_json::Value;

pub(super) fn decode(bytes: &[u8]) -> Option<String> {
    let mut d = Decoder::new(bytes);
    let mut kind = d.tag().ok()?.as_u64();
    if kind == 308 {
        kind = d.tag().ok()?.as_u64()
    }
    if kind == 404 {
        let key = public_key(&bytes[d.position()..], None, Purpose::Single).ok()?;
        return Some(format!("wpkh({key}/<0;1>/*)"));
    }
    if kind != 401 || d.tag().ok()?.as_u64() != 410 || d.map().ok()?? != 2 || d.u8().ok()? != 1 {
        return None;
    }
    let k = d.u8().ok()?;
    if d.u8().ok()? != 2 {
        return None;
    }
    let n = d.array().ok()??;
    if !(2..=15).contains(&n) || k == 0 || u64::from(k) > n {
        return None;
    }
    let mut keys = vec![];
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..n {
        let pos = d.position();
        d.skip().ok()?;
        let key = public_key(&bytes[pos..d.position()], None, Purpose::Multi).ok()?;
        let x = key.split_once(']')?.1.parse::<Xpub>().ok()?;
        if !seen.insert(x.public_key) {
            return None;
        }
        keys.push(format!("{key}/<0;1>/*"));
    }
    (d.position() == bytes.len()).then(|| format!("wsh(sortedmulti({k},{}))", keys.join(",")))
}
fn hd(e: &mut Encoder<&mut Vec<u8>>, value: &str) -> Option<()> {
    let (origin, xpub) = value.strip_prefix('[')?.split_once(']')?;
    let (fp, path) = origin.split_once('/')?;
    let fp = u32::from_str_radix(fp, 16).ok()?;
    let path = path.parse::<DerivationPath>().ok()?.to_u32_vec();
    let x = xpub.parse::<Xpub>().ok()?;
    if x.depth as usize != path.len() || !matches!(path.len(), 3 | 4) {
        return None;
    }
    e.tag(Tag::new(303))
        .ok()?
        .map(6)
        .ok()?
        .u8(2)
        .ok()?
        .bool(false)
        .ok()?
        .u8(3)
        .ok()?
        .bytes(&x.public_key.serialize())
        .ok()?
        .u8(4)
        .ok()?
        .bytes(x.chain_code.as_bytes())
        .ok()?
        .u8(5)
        .ok()?
        .tag(Tag::new(305))
        .ok()?
        .map(2)
        .ok()?
        .u8(1)
        .ok()?
        .u8(0)
        .ok()?
        .u8(2)
        .ok()?
        .u8(u8::from(x.network != bitcoin::NetworkKind::Main))
        .ok()?
        .u8(6)
        .ok()?
        .tag(Tag::new(304))
        .ok()?
        .map(3)
        .ok()?
        .u8(1)
        .ok()?
        .array(path.len() as u64 * 2)
        .ok()?;
    for child in &path {
        e.u32(child.checked_sub(1 << 31)?).ok()?.bool(true).ok()?;
    }
    e.u8(2)
        .ok()?
        .u32(fp)
        .ok()?
        .u8(3)
        .ok()?
        .u8(x.depth)
        .ok()?
        .u8(8)
        .ok()?
        .u32(u32::from_be_bytes(x.parent_fingerprint.to_bytes()))
        .ok()?;
    Some(())
}
pub(in crate::wallets) fn encode(data: &Value) -> Option<Vec<u8>> {
    let keys = data["accounts"].as_array()?;
    let total = data["names"].as_object()?.len();
    let k = u8::try_from(data["required"].as_u64()?).ok()?;
    if keys.len() != total || !(1..=15).contains(&total) || !(1..=total).contains(&(k as usize)) {
        return None;
    }
    let mut bytes = Vec::new();
    let mut e = Encoder::new(&mut bytes);
    if total == 1 {
        e.tag(Tag::new(404)).ok()?;
    } else {
        e.tag(Tag::new(401))
            .ok()?
            .tag(Tag::new(410))
            .ok()?
            .map(2)
            .ok()?
            .u8(1)
            .ok()?
            .u8(k)
            .ok()?
            .u8(2)
            .ok()?
            .array(total as u64)
            .ok()?;
    }
    for key in keys {
        hd(&mut e, key["account"].as_str()?)?
    }
    // Avoid representing a different policy when a source has unusual paths.
    let rebuilt = decode(&bytes)?;
    let policy = data["multipath"].as_str()?;
    let canonical = |s: &str| s.replace('\'', "h");
    let mut expected = policy.to_string();
    for key in keys {
        let raw = key["account"].as_str()?;
        let segment = format!("{raw}/<0;1>/*");
        if !canonical(&expected).contains(&canonical(&segment)) {
            return None;
        }
        expected = canonical(&expected).replacen(&canonical(&segment), "KEY", 1);
    }
    let template = if total == 1 {
        "wpkh(KEY)".into()
    } else {
        format!("wsh(sortedmulti({k},{}))", vec!["KEY"; total].join(","))
    };
    if expected != template || rebuilt.is_empty() {
        return None;
    }
    Some(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn sorted_multisig_keeps_the_quorum_and_all_origins() {
        let a = "[3442193e/48'/1'/0'/2']tpubDEC8p4skY4i7mNjxt9yF3u7my5T6KtGLcvEDcH5rKA6XVtJN4JV3SsHWoePTqsHNh47WBkQ79r77KsUYc2PAmaqqasBJMvidbxiupZpJexg";
        let b = "[f915f65b/48'/1'/0'/2']tpubDEQbasQqQjW5rdgdTeyX1fQSvHXKkT6rHATySU2Nu4txRzduM5ggAPjQ9i96Wu17p7QwS9ogHCBAELynpvJ577WHGfK1fPCRcdMRUbAMpnC";
        let mut data = json!({"names":{"3442193e":"A","f915f65b":"B"},"accounts":[{"account":a},{"account":b}],"required":2,"multipath":format!("wsh(sortedmulti(2,{a}/<0;1>/*,{b}/<0;1>/*))")});
        assert_eq!(decode(&encode(&data).unwrap()).unwrap(), data["multipath"]);
        data["required"] = json!(1);
        assert!(encode(&data).is_none());
    }
    #[test]
    fn public_output_is_bound_to_the_complete_policy() {
        let key = "[aa00bb11/84'/1'/0']tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";
        let mut data = json!({"names":{"aa00bb11":"local"},"accounts":[{"account":key}],"required":1,"multipath":format!("wpkh({key}/<0;1>/*)")});
        let bytes = encode(&data).unwrap();
        assert_eq!(decode(&bytes).unwrap(), data["multipath"]);
        let mut invalid = bytes.clone();
        invalid.push(0);
        assert!(decode(&invalid).is_none());
        data["names"]["other"] = json!("another");
        assert!(encode(&data).is_none());
    }
}
