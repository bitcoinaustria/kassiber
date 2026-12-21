//! Desktop descriptor preview, with no provider lookup or network capability.
use crate::{descriptors as d, material};
use kassiber_envelope::{dict, s, AppError};
use kassiber_pyjson::Value as Wire;
use serde_json::{json, Value};

pub fn preview(args: &Value) -> Result<Wire, AppError> {
    let mut config = json!({});
    let mut descriptor = d::field(args, "descriptor");
    let mut change = d::field(args, "change_descriptor");
    let wallet_material = d::field(args, "wallet_material");
    if !wallet_material.is_empty() {
        let material = material::normalize(&wallet_material, args).map_err(d::Error::into_app)?;
        if let Some(network) = material.get("network") {
            config["network"] = network.clone();
        }
        if material.get("xpub").is_some() {
            config["xpub"] = material["xpub"].clone();
            config["script_types"] = material["script_types"].clone();
        } else {
            if descriptor.is_empty() {
                descriptor = d::field(&material, "descriptor");
            }
            if change.is_empty() {
                change = d::field(&material, "change_descriptor");
            }
            for key in ["descriptor_source", "synthesize_change"] {
                if let Some(value) = material.get(key) {
                    config[key] = value.clone();
                }
            }
        }
    }
    if config.get("xpub").is_none() {
        if descriptor.is_empty() {
            return Err(
                AppError::new("validation", "Descriptor or wallet material is required").with_hint(
                    "Paste a wallet export, descriptor, or supported extended public key.",
                ),
            );
        }
        config["descriptor"] = json!(descriptor);
        if !change.is_empty() {
            config["change_descriptor"] = json!(change);
        }
    }
    let chain = d::field(args, "chain");
    config["chain"] = json!(if chain.is_empty() { "bitcoin" } else { &chain });
    let network = d::field(args, "network");
    if !network.is_empty() {
        config["network"] = json!(network);
    }
    let plan = d::load(&config)
        .map_err(|error| match error {
            d::Error::App(e) if e.code == "wallet_spending_private_material" => e,
            d::Error::App(e) => AppError::new(
                "validation",
                format!("Could not parse descriptor: {}", e.message),
            ),
            d::Error::Value(message) => AppError::new(
                "validation",
                format!("Could not parse descriptor: {message}"),
            ),
        })?
        .ok_or_else(|| {
            AppError::new(
                "validation",
                "Descriptor preview requires a parseable descriptor",
            )
        })?;
    let raw_count = if args["count"] == Value::Bool(true) {
        Some(1)
    } else {
        args["count"].as_u64().or_else(|| {
            args["count"]
                .as_number()
                .filter(|n| !n.is_f64() && !n.to_string().starts_with('-'))
                .map(|_| 20)
        })
    };
    let count = raw_count.filter(|n| *n > 0).unwrap_or(5).min(20) as u32;
    let mut addresses = vec![];
    for branch in &plan.branches {
        let end = if branch.label.ends_with("change") {
            1
        } else {
            count
        };
        for target in plan
            .derive(Some(branch.index), 0, end)
            .map_err(d::Error::into_app)?
        {
            addresses.push(dict([
                ("branch", s(branch.label.as_str())),
                (
                    "index",
                    Wire::from(target["address_index"].as_u64().expect("derived index")),
                ),
                (
                    "address",
                    s(target["address"].as_str().expect("derived address")),
                ),
                (
                    "derivation_path",
                    target["derivation_path"].as_str().map_or(Wire::Null, s),
                ),
            ]));
        }
    }
    Ok(dict([
        ("chain", s(plan.chain)),
        ("network", s(plan.network)),
        ("addresses", Wire::List(addresses)),
        (
            "has_change_branch",
            Wire::Bool(plan.branches.iter().any(|b| b.label.ends_with("change"))),
        ),
    ]))
}

/// Review an already isolated public export against the active book. The
/// desktop saves this canonical policy, never a path that could change.
pub fn review_public(
    accounts: Vec<String>,
    network: &str,
    script_type: Option<&str>,
) -> Result<Wire, AppError> {
    use miniscript::descriptor::{DescriptorType, ShInner, WshInner};
    use miniscript::{Descriptor, DescriptorPublicKey, ForEachKey};
    let invalid = || AppError::new("validation", "Invalid public Bitcoin wallet export");
    let mut reviews = vec![];
    for account in accounts {
        let bare = account.starts_with("xpub") || account.starts_with("tpub");
        if !bare && script_type.is_some() {
            return Err(invalid());
        }
        if bare && script_type.is_none() {
            return Ok(dict([("bare_key", s(account))]));
        }
        let mut cfg = material::normalize(
            &account,
            &json!({"network":network,
            "script_types":script_type.map(|t| [t])}),
        )
        .map_err(|_| invalid())?;
        cfg["network"] = json!(network);
        let plan = d::load(&cfg).map_err(|_| invalid())?.ok_or_else(invalid)?;
        let first = plan.branches.first().ok_or_else(invalid)?;
        let desc = first
            .selected_descriptor()
            .parse::<Descriptor<DescriptorPublicKey>>()
            .map_err(|_| invalid())?;
        let script = match desc.desc_type() {
            DescriptorType::Wpkh => "P2WPKH",
            DescriptorType::ShWpkh => "P2SH-P2WPKH",
            DescriptorType::Pkh => "P2PKH",
            DescriptorType::Wsh | DescriptorType::WshSortedMulti => "P2WSH",
            DescriptorType::ShWsh | DescriptorType::ShWshSortedMulti => "P2SH-P2WSH",
            DescriptorType::Tr => "P2TR",
            DescriptorType::Sh | DescriptorType::ShSortedMulti => "P2SH",
            DescriptorType::Bare => return Err(invalid()),
        };
        let wsh_policy = |w: &miniscript::descriptor::Wsh<DescriptorPublicKey>| match w.as_inner() {
            WshInner::SortedMulti(m) => Some((m.k(), m.n())),
            WshInner::Ms(ms) => match &ms.node {
                miniscript::Terminal::Multi(m) => Some((m.k(), m.n())),
                _ => None,
            },
        };
        let policy = match &desc {
            Descriptor::Wsh(w) => wsh_policy(w),
            Descriptor::Sh(sh) => match sh.as_inner() {
                ShInner::Wsh(w) => wsh_policy(w),
                ShInner::SortedMulti(m) => Some((m.k(), m.n())),
                ShInner::Ms(ms) => match &ms.node {
                    miniscript::Terminal::Multi(m) => Some((m.k(), m.n())),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        let mut origins = vec![];
        desc.for_each_key(|key| {
            let origin = match key {
                DescriptorPublicKey::Single(x) => &x.origin,
                DescriptorPublicKey::XPub(x) => &x.origin,
                DescriptorPublicKey::MultiXPub(x) => &x.origin,
            };
            if let Some((fp, path)) = origin {
                origins.push(s(if path.is_empty() {
                    fp.to_string()
                } else {
                    format!("{fp} · m/{path}")
                }));
            }
            true
        });
        let mut addresses = vec![];
        for branch in &plan.branches {
            let targets = plan
                .derive(Some(branch.index), 0, 1)
                .map_err(|_| invalid())?;
            let address = targets
                .first()
                .and_then(|v| v["address"].as_str())
                .ok_or_else(invalid)?;
            addresses.push(dict([
                ("branch", s(branch.label.as_str())),
                ("address", s(address)),
            ]));
        }
        reviews.push(dict([
            ("wallet_material", s(account)),
            ("script", s(script)),
            (
                "policy",
                policy.map_or(Wire::Null, |(k, n)| s(format!("{k}/{n}"))),
            ),
            ("origins", Wire::List(origins)),
            ("addresses", Wire::List(addresses)),
        ]));
    }
    Ok(dict([
        ("network", s(network)),
        ("accounts", Wire::List(reviews)),
    ]))
}
