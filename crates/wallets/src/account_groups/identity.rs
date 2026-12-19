//! Preserve the stored policy binding, including key origins. Detect duplicate
//! scripts by public keys and chain codes even when origins or headers differ.
use super::*;
use bitcoin::bip32::ChildNumber;
use miniscript::{
    descriptor::{ShInner, Wildcard, WshInner},
    Descriptor, DescriptorPublicKey,
};
use std::str::FromStr;

fn branch_keys(
    mut keys: Vec<DescriptorPublicKey>,
    branch: u32,
) -> Result<Vec<DescriptorPublicKey>> {
    let mut seen = std::collections::BTreeSet::new();
    for key in &mut keys {
        let DescriptorPublicKey::XPub(x) = key else {
            return Err(unsupported());
        };
        if x.wildcard != Wildcard::Unhardened
            || x.derivation_path.as_ref() != [ChildNumber::Normal { index: branch }]
            || !seen.insert(x.xkey.public_key)
        {
            return Err(unsupported());
        }
        x.derivation_path = Default::default();
    }
    keys.sort();
    Ok(keys)
}

pub(super) struct Identity {
    pub binding: String,
    pub scripts: String,
}

type Policy = (&'static str, usize, Vec<DescriptorPublicKey>);

// Match the exact receive and change policies. Legacy redeem scripts fit at most 15 keys.
fn branch(source: &str, index: u32) -> Result<Policy> {
    let desc = Descriptor::<DescriptorPublicKey>::from_str(source).map_err(|_| unsupported())?;
    let (kind, key) = match desc {
        Descriptor::Pkh(k) => ("pkh", k.as_inner().clone()),
        Descriptor::Sh(s) => match s.as_inner() {
            ShInner::Wpkh(k) => ("sh-wpkh", k.as_inner().clone()),
            ShInner::SortedMulti(m) if (2..=15).contains(&m.n()) => {
                return Ok(("sh", m.k(), branch_keys(m.pks().to_vec(), index)?))
            }
            ShInner::Wsh(w) => match w.as_inner() {
                WshInner::SortedMulti(m) if (2..=16).contains(&m.n()) => {
                    return Ok(("sh-wsh", m.k(), branch_keys(m.pks().to_vec(), index)?))
                }
                _ => return Err(unsupported()),
            },
            _ => return Err(unsupported()),
        },
        Descriptor::Tr(t) if t.tap_tree().is_none() => ("tr", t.internal_key().clone()),
        Descriptor::Wpkh(w) => ("wpkh", w.as_inner().clone()),
        Descriptor::Wsh(w) => match w.as_inner() {
            WshInner::SortedMulti(m) if (2..=16).contains(&m.n()) => {
                return Ok(("wsh", m.k(), branch_keys(m.pks().to_vec(), index)?))
            }
            _ => return Err(unsupported()),
        },
        _ => return Err(unsupported()),
    };
    Ok((kind, 1, branch_keys(vec![key], index)?))
}

pub(super) fn identify(config: &Value, network: &str, instance: Option<&str>) -> Result<Identity> {
    if config
        .get("btcpay_provenance")
        .is_some_and(descriptors::truthy)
        || config.get("source_file").is_some_and(descriptors::truthy)
    {
        return Err(unsupported());
    }
    let plan = descriptors::load(config)
        .map_err(|_| unsupported())?
        .ok_or_else(unsupported)?;
    let [receive, change] = plan.branches.as_slice() else {
        return Err(unsupported());
    };
    let account = branch(&receive.selected_descriptor(), 0)?;
    if plan.chain != "bitcoin"
        || plan.network != network
        || branch(&change.selected_descriptor(), 1)? != account
    {
        return Err(unsupported());
    }
    let (kind, required, keys) = account;
    let mut scripts = Vec::new();
    for key in &keys {
        let DescriptorPublicKey::XPub(x) = key else {
            return Err(unsupported());
        };
        scripts.push((x.xkey.public_key.to_string(), x.xkey.chain_code.to_string()));
    }
    scripts.sort();
    let scripts = digest(&json!([kind, required, scripts]));
    let material = keys.iter().map(ToString::to_string).collect::<Vec<_>>();
    let binding = digest(&json!([network, instance, kind, required, material]));
    Ok(Identity { binding, scripts })
}
