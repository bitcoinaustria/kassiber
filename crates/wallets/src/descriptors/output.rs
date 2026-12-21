//! An explicit, local handoff of one Bitcoin wallet's public output policy.
//! Never return stored strings, parser diagnostics or other configuration.
use super::{load, Branch, Descriptor, DescriptorPublicKey, Parsed};
use crate::{database_error, network};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_store::rusqlite::{Connection, OptionalExtension};
use serde_json::Value as Json;

type Public = Descriptor<DescriptorPublicKey>;

fn public(branch: &Branch) -> Option<&Public> {
    let Parsed::Bitcoin(descriptor, _) = &branch.selected else {
        return None;
    };
    descriptor.sanity_check().ok()?;
    Some(descriptor)
}

pub(crate) fn encode(config: &Json) -> Option<String> {
    if super::normalize_chain(&super::field(config, "chain")).ok()? != "bitcoin"
        || !config["sp_descriptor"].is_null()
        || !config["blinding_key"].is_null()
        || config["descriptor"].as_str()?.trim().is_empty()
    {
        return None;
    }
    // The compatibility loader strips checksums. Never repair a bad one on export.
    for value in [&config["descriptor"], &config["change_descriptor"]] {
        if !value.is_null() {
            if let Some((body, check)) = value.as_str()?.trim().split_once('#') {
                if miniscript::descriptor::checksum::desc_checksum(body).ok()? != check {
                    return None;
                }
            }
        }
    }
    let plan = load(config).ok()??;
    let [receive, change] = plan.branches.as_slice() else {
        return match plan.branches.as_slice() {
            [only] => Some(public(only)?.to_string()),
            _ => None,
        };
    };
    let r = public(receive)?;
    let c = public(change)?;
    let combined = if receive.selector.is_some() {
        let Parsed::Bitcoin(d, _) = Parsed::parse("bitcoin", receive.descriptor_text()).ok()?
        else {
            return None;
        };
        *d
    } else {
        format!("{r:#}")
            .replace("/0/*", "/<0;1>/*")
            .parse::<Public>()
            .ok()?
    };
    // A multipath export must reproduce both actual branches exactly, including
    // key origins, order and every derivation step.
    let branches = combined.clone().into_single_descriptors().ok()?;
    match branches.as_slice() {
        [first, second] if first == r && second == c => Some(combined.to_string()),
        _ => None,
    }
}

/// Read the exact wallet id in the active book, independently of sync state.
pub fn output_descriptor(conn: &Connection, args: &Value) -> Result<Value, AppError> {
    let unavailable = || AppError::new("validation", "Public output descriptor unavailable");
    let Some(Value::Str(id)) = get(args, "wallet") else {
        return Err(unavailable());
    };
    let id = id
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(unavailable)?;
    if !matches!(args, Value::Dict(fields) if fields.len() == 1) {
        return Err(unavailable());
    }
    kassiber_setup::networks::read_snapshot(conn, || {
        let context = kassiber_setup::context::snapshot(conn)?;
        let scope = |key| match get(&context, key) {
            Some(Value::Str(v)) => v.as_str().filter(|v| !v.is_empty()).ok_or_else(unavailable),
            _ => Err(unavailable()),
        };
        let profile = scope("profile_id")?;
        let workspace = scope("workspace_id")?;
        let raw: String = conn
            .query_row(
                "SELECT config_json FROM wallets WHERE id=? AND kind='descriptor'
             AND profile_id=? AND workspace_id=?",
                [id, profile, workspace],
                |row| row.get(0),
            )
            .optional()
            .map_err(database_error)?
            .ok_or_else(unavailable)?;
        let config: Json = serde_json::from_str(&raw).map_err(|_| unavailable())?;
        let descriptor = encode(&config).ok_or_else(unavailable)?;
        network::guard(conn, profile, &config, None)?;
        Ok(dict([("wallet", s(id)), ("descriptor", s(descriptor))]))
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const SINGLE:&str="wpkh([3442193e/84'/1'/0']tpubDDNRbZGvdA33cgpY5uy2mmphT7sK4uciRjcQScSd64S5KRyZDxHcPuzs24or84Hywugb2JbEEt2jWH8fduiN9cmZzkSj8sSSx6txXkhXyZs/<0;1>/*)#hvc6s07u";
    const MULTI:&str="wsh(sortedmulti(2,[3442193e/48'/1'/0'/2']tpubDEC8p4skY4i7mNjxt9yF3u7my5T6KtGLcvEDcH5rKA6XVtJN4JV3SsHWoePTqsHNh47WBkQ79r77KsUYc2PAmaqqasBJMvidbxiupZpJexg/<0;1>/*,[f915f65b/48'/1'/0'/2']tpubDEQbasQqQjW5rdgdTeyX1fQSvHXKkT6rHATySU2Nu4txRzduM5ggAPjQ9i96Wu17p7QwS9ogHCBAELynpvJ577WHGfK1fPCRcdMRUbAMpnC/<0;1>/*,[0c327bcc/48'/1'/0'/2']tpubDFiDVXxqdYZYmtCKEqkMxAszYFF8JUKM6jBNnoAiguM9TxaSPKzzkL9SjFJ8WtqCqcs8r7dRPhJKWQV4oGjxHJ13twSFuxL5LprgEFSQB6f/<0;1>/*))#yppjxqpc";
    #[test]
    fn public_output_is_checksummed_and_preserves_only_the_actual_branches() {
        for descriptor in [SINGLE, MULTI] {
            let d = descriptor.parse::<Public>().ok().unwrap();
            let branches = d.clone().into_single_descriptors().unwrap();
            let r = branches[0].to_string();
            let c = branches[1].to_string();
            for cfg in [
                json!({"descriptor":descriptor}),
                json!({"descriptor":r,"change_descriptor":c}),
                json!({"descriptor":r}),
            ] {
                assert_eq!(encode(&cfg), Some(d.to_string()));
            }
            assert_eq!(
                encode(&json!({"descriptor":r,"synthesize_change":false})),
                Some(r.clone())
            );
            for cfg in [
                json!({"descriptor":r,"change_descriptor":r}),
                json!({"descriptor":r,"chain":"liquid"}),
                json!({"descriptor":r,"sp_descriptor":"sensitive"}),
                json!({"descriptor":r,"blinding_key":"sensitive"}),
                json!({"descriptor":"wpkh(invalid)"}),
                json!({"descriptor":format!("{r}#extra")}),
                json!({"descriptor":format!("wpkh({})", bitcoin::bip32::Xpriv::new_master(bitcoin::Network::Regtest, &[42; 32]).unwrap())}),
            ] {
                assert!(encode(&cfg).is_none());
            }
        }
    }
}
