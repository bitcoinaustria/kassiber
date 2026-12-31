//! Read a bounded range from a fresh local Bitcoin observer. Peeking neither
//! reserves an address nor extends the wallet's scan horizon.
use crate::{bdk_state, config, database_error, descriptors, network, observer_state};
use bdk_wallet::{KeychainKind, Wallet};
use bitcoin::bip32::ChildNumber;
use kassiber_envelope::{get, py_str, AppError};
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use miniscript::{
    descriptor::{ShInner, Wildcard, WshInner},
    Descriptor, DescriptorPublicKey,
};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, AppError>;
const LIMIT: u32 = 1 << 31;

fn invalid() -> AppError {
    AppError::new("validation", "Invalid Bitcoin address range")
}
pub(crate) fn unavailable() -> AppError {
    AppError::new(
        "addresses_unavailable",
        "A synced Bitcoin descriptor wallet with matching receive and change branches is required",
    )
}

/// Compare both account policies without their final /0/* and /1/* steps.
/// A separate, unrelated descriptor cannot be presented as this account's change.
fn account(source: &str, branch: u32) -> Result<(&'static str, usize, Vec<DescriptorPublicKey>)> {
    let desc = source
        .parse::<Descriptor<DescriptorPublicKey>>()
        .map_err(|_| unavailable())?;
    let (kind, threshold, mut keys) = match desc {
        Descriptor::Pkh(k) => ("pkh", 1, vec![k.as_inner().clone()]),
        Descriptor::Wpkh(k) => ("wpkh", 1, vec![k.as_inner().clone()]),
        Descriptor::Tr(t) if t.tap_tree().is_none() => ("tr", 1, vec![t.internal_key().clone()]),
        Descriptor::Sh(s) => match s.as_inner() {
            ShInner::Wpkh(k) => ("sh-wpkh", 1, vec![k.as_inner().clone()]),
            ShInner::SortedMulti(m) if (2..=15).contains(&m.n()) => ("sh", m.k(), m.pks().to_vec()),
            ShInner::Wsh(w) => match w.as_inner() {
                WshInner::SortedMulti(m) if (2..=16).contains(&m.n()) => {
                    ("sh-wsh", m.k(), m.pks().to_vec())
                }
                _ => return Err(unavailable()),
            },
            _ => return Err(unavailable()),
        },
        Descriptor::Wsh(w) => match w.as_inner() {
            WshInner::SortedMulti(m) if (2..=16).contains(&m.n()) => {
                ("wsh", m.k(), m.pks().to_vec())
            }
            _ => return Err(unavailable()),
        },
        _ => return Err(unavailable()),
    };
    let mut seen = std::collections::BTreeSet::new();
    for key in &mut keys {
        let DescriptorPublicKey::XPub(x) = key else {
            return Err(unavailable());
        };
        if x.wildcard != Wildcard::Unhardened
            || x.derivation_path.as_ref() != [ChildNumber::Normal { index: branch }]
            || !seen.insert(x.xkey.public_key)
        {
            return Err(unavailable());
        }
        x.derivation_path = Default::default();
    }
    keys.sort();
    Ok((kind, threshold, keys))
}

/// A Bitcoin account whose receive and change branches share one policy.
pub(crate) struct Account {
    pub receive: String,
    pub change: String,
    pub gap_limit: u32,
    pub kind: &'static str,
    pub required: usize,
    /// Account keys in a fixed order, without the final branch steps.
    pub keys: Vec<DescriptorPublicKey>,
}

/// The policy in a wallet's stored configuration, checked against the book's
/// network. Reads no observer state.
pub(crate) fn policy(
    conn: &Connection,
    profile: &str,
    network: &str,
    instance: Option<&str>,
    raw: &str,
) -> Result<Account> {
    account_policy(conn, profile, network, instance, raw, false)
}

/// Retired descriptors may explain a past output. They must never be
/// offered for a new receipt or treated as a fresh wallet observation.
pub(crate) fn historical_policy(
    conn: &Connection,
    profile: &str,
    network: &str,
    instance: Option<&str>,
    raw: &str,
) -> Result<Account> {
    account_policy(conn, profile, network, instance, raw, true)
}

fn account_policy(
    conn: &Connection,
    profile: &str,
    network: &str,
    instance: Option<&str>,
    raw: &str,
    historical: bool,
) -> Result<Account> {
    let config: Value = serde_json::from_str(raw).map_err(|_| unavailable())?;
    network::guard(conn, profile, &config, None)?;
    if (config::boolean(config.get("deprecated")).map_err(|_| unavailable())? && !historical)
        || config.get("samourai").is_some()
        || config.get("sync_source").is_some_and(descriptors::truthy)
        || (network == "regtest"
            && (instance.is_none_or(str::is_empty)
                || config["chain_instance_id"].as_str() != instance))
    {
        return Err(unavailable());
    }
    let plan = descriptors::load(&config)
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    let [external, internal] = plan.branches.as_slice() else {
        return Err(unavailable());
    };
    let receive = external.selected_descriptor();
    let change = internal.selected_descriptor();
    let branch = account(&receive, 0)?;
    if plan.chain != "bitcoin" || plan.network != network || branch != account(&change, 1)? {
        return Err(unavailable());
    }
    let (kind, required, keys) = branch;
    Ok(Account {
        receive,
        change,
        gap_limit: plan.gap_limit,
        kind,
        required,
        keys,
    })
}

/// Whether [`page`] lists this address at this index, on either branch. Retired
/// and additional keys of the wallet have other addresses there.
pub(crate) fn lists(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    address: &str,
    index: u32,
) -> Result<bool> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT config_json FROM wallets WHERE id=?1 AND profile_id=?2 AND kind='descriptor'",
            params![wallet, profile],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    let (Some(raw), Some((network, instance))) = (raw, network::binding(conn, profile)?) else {
        return Ok(false);
    };
    let Ok(account) = policy(conn, profile, &network, instance.as_deref(), &raw) else {
        return Ok(false);
    };
    let network = bdk_state::network(&network)?;
    let address = crate::identify::address_key(address);
    Ok([account.receive, account.change].iter().any(|branch| {
        branch
            .parse::<Descriptor<DescriptorPublicKey>>()
            .ok()
            .and_then(|keys| keys.at_derivation_index(index).ok())
            .and_then(|key| key.address(network).ok())
            .is_some_and(|listed| listed.to_string() == address)
    }))
}

pub(crate) fn snapshot(
    conn: &Connection,
    id: &str,
    scope: &Value,
) -> Result<(Wallet, String, i64)> {
    let ctx = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&ctx, "profile_id").ok_or_else(unavailable)?);
    let workspace = py_str(get(&ctx, "workspace_id").ok_or_else(unavailable)?);
    if scope["profile_id"].as_str() != Some(&profile)
        || scope["workspace_id"].as_str() != Some(&workspace)
    {
        return Err(AppError::new(
            "stale_context",
            "The active book changed before reading wallet addresses",
        ));
    }
    let (network, instance) = network::binding(conn, &profile)?.ok_or_else(unavailable)?;
    let observer = observer_state::instance_id(id, id, "descriptor:default");
    let (raw, state, checkpoint, epoch): (String, String, String, i64) = conn.query_row(
        "SELECT w.config_json,o.state_json,f.checkpoint_json,o.state_epoch FROM wallets w
         JOIN chain_observer_instances o ON o.source_wallet_id=w.id AND o.logical_wallet_id=w.id
             AND o.profile_id=w.profile_id AND o.workspace_id=w.workspace_id
         JOIN freshness_source_states f ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id
         WHERE w.profile_id=?1 AND w.workspace_id=?2 AND w.id=?3 AND w.kind='descriptor' AND o.id=?4
             AND o.observer_kind='bdk' AND o.source_key='descriptor:default' AND o.state_version=1
             AND o.chain='bitcoin' AND o.network=?5 AND f.status='fresh' AND f.paused=0
             AND f.last_success_at IS NOT NULL AND f.blocking_reports=0",
        params![profile, workspace, id, observer, network],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    ).optional().map_err(database_error)?.ok_or_else(unavailable)?;
    let account = policy(conn, &profile, &network, instance.as_deref(), &raw)?;
    let state: Value = serde_json::from_str(&state).map_err(|_| unavailable())?;
    if state["schema_version"] != 1 {
        return Err(unavailable());
    }
    let changes = bdk_state::decode(&state["bdk_changeset"]).map_err(|_| unavailable())?;
    if changes.local_chain.blocks.keys().any(|h| *h >= 500_000_000) {
        return Err(unavailable());
    }
    let wallet = Wallet::load()
        .descriptor(KeychainKind::External, Some(account.receive))
        .descriptor(KeychainKind::Internal, Some(account.change))
        .check_network(bdk_state::network(&network)?)
        .lookahead(account.gap_limit)
        .load_wallet_no_persist(changes)
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    // A compatibility sync can supersede an older, still stored BDK instance.
    let tip = wallet.latest_checkpoint().block_id();
    let checkpoint: Value = serde_json::from_str(&checkpoint).map_err(|_| unavailable())?;
    let observed = &checkpoint["observer_instances"][&observer];
    if observed["observer"] != "bdk"
        || observed["tip_hash"] != tip.hash.to_string()
        || observed["tip_height"] != tip.height
    {
        return Err(unavailable());
    }
    Ok((wallet, network, epoch))
}

pub fn page(conn: &Connection, args: &Value) -> Result<Value> {
    if args
        .as_object()
        .is_none_or(|a| a.len() != 6 || !a.contains_key("expected_scope"))
    {
        return Err(invalid());
    }
    let id = args["wallet"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?;
    let (branch, chain) = match args["branch"].as_u64() {
        Some(0) => (0, KeychainKind::External),
        Some(1) => (1, KeychainKind::Internal),
        _ => return Err(invalid()),
    };
    let start = args["index"]
        .as_u64()
        .filter(|n| *n < u64::from(LIMIT))
        .ok_or_else(invalid)? as u32;
    let export = args["export"].as_bool().ok_or_else(invalid)?;
    let limit = if export { 1000 } else { 100 };
    let count = args["count"]
        .as_u64()
        .filter(|n| (1..=limit).contains(n))
        .ok_or_else(invalid)? as u32;
    if export && start + count > LIMIT {
        return Err(invalid());
    }
    let end = (start + count).min(LIMIT);
    let (wallet, network, epoch) = kassiber_setup::networks::read_snapshot(conn, || {
        snapshot(conn, id, &args["expected_scope"])
    })?;
    let mut rows = vec![(0u64, 0u64, 0u64); (end - start) as usize];
    for coin in wallet.list_output() {
        if coin.keychain != chain || !(start..end).contains(&coin.derivation_index) {
            continue;
        }
        let (outputs, coins, sat) = &mut rows[(coin.derivation_index - start) as usize];
        *outputs += 1;
        if !coin.is_spent {
            *coins += 1;
            *sat = sat
                .checked_add(coin.txout.value.to_sat())
                .ok_or_else(unavailable)?;
        }
    }
    let rows = rows
        .into_iter()
        .zip(start..end)
        .map(|((outputs, coins, sat), index)| {
            let addr = wallet.peek_address(chain, index);
            json!({"index":index,"address":addr.address.to_string(),"outputs":outputs,
            "coins":coins,"balance_sat":sat})
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"wallet":id,"network":network,"branch":branch,"start":start,"rows":rows,
        "epoch":epoch,"tip":wallet.latest_checkpoint().block_id().height}),
    )
}

#[cfg(test)]
pub(crate) mod tests;
