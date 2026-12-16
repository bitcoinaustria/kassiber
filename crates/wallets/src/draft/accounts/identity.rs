//! Public account identity is independent of signer nicknames and origins.
//! Extended key headers (including parent fingerprints) are not script identity.
use super::*;
use miniscript::descriptor::ShInner;

pub(super) struct Identity {
    pub binding: String,
    pub scripts: String,
    pub kind: &'static str,
    pub required: usize,
    pub total: usize,
    pub path: Option<String>,
    pub index: Option<u32>,
}

type Policy = (&'static str, usize, Vec<DescriptorPublicKey>);

// All account configurations. Payment construction keeps draft::policy.
pub(crate) fn branch(source: &str, index: u32) -> Result<Policy> {
    let desc = Descriptor::<DescriptorPublicKey>::from_str(source).map_err(|_| unsupported())?;
    let (kind, key) = match desc {
        Descriptor::Pkh(k) => ("pkh", k.as_inner().clone()),
        Descriptor::Sh(s) => match s.as_inner() {
            ShInner::Wpkh(k) => ("sh-wpkh", k.as_inner().clone()),
            ShInner::SortedMulti(m)
                if (2..=crate::draft::script::Script::Sh.max_signers()).contains(&m.n()) =>
            {
                return Ok(("sh", m.k(), branch_keys(m.pks().to_vec(), index)?))
            }
            ShInner::Wsh(w) => match w.as_inner() {
                WshInner::SortedMulti(m)
                    if (2..=crate::draft::script::Script::ShWsh.max_signers()).contains(&m.n()) =>
                {
                    return Ok(("sh-wsh", m.k(), branch_keys(m.pks().to_vec(), index)?))
                }
                _ => return Err(unsupported()),
            },
            _ => return Err(unsupported()),
        },
        Descriptor::Tr(t) if t.tap_tree().is_none() => ("tr", t.internal_key().clone()),
        Descriptor::Wpkh(_) | Descriptor::Wsh(_) => {
            let (m, keys) = policy(source, index)?;
            return Ok((if keys.len() == 1 { "wpkh" } else { "wsh" }, m, keys));
        }
        _ => return Err(unsupported()),
    };
    Ok((kind, 1, branch_keys(vec![key], index)?))
}

fn standard_path(kind: &str, keys: &[DescriptorPublicKey], main: bool) -> Option<(u32, String)> {
    let purpose = match kind {
        "pkh" => 44,
        "sh-wpkh" => 49,
        "tr" => 86,
        "sh-wsh" | "wsh" => 48,
        "wpkh" => 84,
        _ => return None,
    };
    let variant = if kind == "sh-wsh" { 1 } else { 2 };
    let coin = u32::from(!main);
    let mut index = None;
    for key in keys {
        let DescriptorPublicKey::XPub(x) = key else {
            return None;
        };
        let (_, path) = x.origin.as_ref()?;
        let p = path.to_u32_vec();
        let h = 1 << 31;
        if p.len() != if purpose == 48 { 4 } else { 3 }
            || p[0] != h + purpose
            || p[1] != h + coin
            || p[2] < h
            || (purpose == 48 && p[3] != h + variant)
            || x.xkey.depth as usize != p.len()
            || path.as_ref().last() != Some(&x.xkey.child_number)
            || index.is_some_and(|i| i != p[2] - h)
        {
            return None;
        }
        index = Some(p[2] - h);
    }
    let i = index?;
    let tail = if kind == "sh-wsh" {
        "/1'"
    } else if purpose == 48 {
        "/2'"
    } else {
        ""
    };
    Some((i, format!("m/{purpose}'/{coin}'/{i}'{tail}")))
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
    let (index, path) = standard_path(kind, &keys, network == "main").unzip();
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
    Ok(Identity {
        binding,
        scripts,
        kind,
        required,
        total: keys.len(),
        index,
        path,
    })
}
