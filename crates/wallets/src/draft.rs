//! Local descriptor inspection and Pro-only payment construction from a Bitcoin
//! observer. Only an explicit queue action persists a proposal.
use crate::{bdk_state, config, database_error, descriptors, network, observer_state};
#[cfg(feature = "pro")]
use bdk_chain::ChainPosition;
use bdk_wallet::{KeychainKind, Wallet};
use bitcoin::bip32::ChildNumber;
#[cfg(feature = "pro")]
use bitcoin::Address;
#[cfg(any(test, feature = "pro", feature = "test-harness"))]
use bitcoin::{Amount, OutPoint};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_store::rusqlite::{params, Connection, OptionalExtension};
use miniscript::{
    descriptor::{Wildcard, WshInner},
    Descriptor, DescriptorPublicKey,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::str::FromStr;

pub mod accounts;
#[cfg(feature = "pro")]
mod bip322;
#[cfg(feature = "pro")]
mod bump;
pub mod checks;
#[cfg(feature = "pro")]
mod external;
#[cfg(feature = "pro")]
mod organize;
#[cfg(feature = "pro")]
mod payment;
#[cfg(feature = "pro")]
pub mod peer;
pub mod policy_snapshot;
#[cfg(feature = "pro")]
mod price;
#[cfg(feature = "pro")]
mod queue;
pub(crate) mod script;
mod search;
pub mod setup;
pub mod signatures;
pub mod signers;
pub mod watch;
type Result<T> = std::result::Result<T, AppError>;
fn invalid() -> AppError {
    AppError::new("draft_invalid", "Check the network, recipients, selected inputs and fee. Use a rate of 1 to 100 sat/vB or a fixed fee in sats.")
}
fn unsupported() -> AppError {
    AppError::new("draft_unsupported", "Use a bound Bitcoin network book and a native SegWit descriptor with matching receive and change branches.")
}
fn stale() -> AppError {
    AppError::new(
        "draft_stale",
        "Refresh this wallet and review the coin again before exporting.",
    )
}
#[cfg(feature = "pro")]
fn insufficient() -> AppError {
    AppError::new("draft_amount", "Check the coins, dust limits and fee. The fee cannot exceed the payment budget or 10% of the amount.")
}

// A second wallet supplied as a 'change descriptor' must never receive change.
// Require the same policy and account keys with only /0/* vs /1/* varying.
pub(crate) fn policy(descriptor: &str, branch: u32) -> Result<(usize, Vec<DescriptorPublicKey>)> {
    let descriptor =
        Descriptor::<DescriptorPublicKey>::from_str(descriptor).map_err(|_| unsupported())?;
    let (threshold, keys) = match descriptor {
        Descriptor::Tr(t) if t.tap_tree().is_none() => (1, vec![t.internal_key().clone()]),
        Descriptor::Wpkh(w) => (1, vec![w.as_inner().clone()]),
        Descriptor::Wsh(w) => match w.as_inner() {
            WshInner::SortedMulti(m)
                if (2..=script::Script::Wsh.max_signers()).contains(&m.n()) =>
            {
                (m.k(), m.pks().to_vec())
            }
            _ => return Err(unsupported()),
        },
        _ => return Err(unsupported()),
    };
    Ok((threshold, branch_keys(keys, branch)?))
}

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

#[cfg(feature = "pro")]
struct Coin {
    amount_msat: i64,
    script: String,
    height: u32,
}

#[cfg(feature = "pro")]
struct Snapshot {
    backend: String,
    config: String,
    state: String,
    epoch: i64,
    version: i64,
    synced: String,
    checkpoint: String,
}

#[cfg(feature = "pro")]
fn snapshot(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    points: &[OutPoint],
    network_id: &str,
) -> Result<(Snapshot, Vec<Coin>)> {
    let id = observer_state::instance_id(wallet, wallet, "descriptor:default");
    let snapshot=conn.query_row(
        "SELECT w.config_json,o.state_json,o.state_epoch,p.journal_input_version,
                f.last_success_at,f.checkpoint_json,r.backend_name
         FROM wallets w JOIN profiles p ON p.id=w.profile_id AND p.workspace_id=w.workspace_id
         JOIN chain_observer_instances o ON o.source_wallet_id=w.id AND o.logical_wallet_id=w.id
             AND o.profile_id=p.id AND o.workspace_id=w.workspace_id
         JOIN wallet_utxo_refreshes r ON r.wallet_id=w.id AND r.profile_id=p.id AND r.workspace_id=w.workspace_id
             AND r.backend_kind='electrum' AND r.chain=o.chain AND r.network=o.network AND r.active_count>0
         JOIN freshness_source_states f ON f.profile_id=p.id AND f.source_key='onchain_wallet:' || w.id
         WHERE p.id=?1 AND w.id=?2 AND w.kind='descriptor' AND o.id=?3
             AND o.observer_kind='bdk' AND o.source_key='descriptor:default' AND o.state_version=1
             AND o.chain='bitcoin' AND o.network=?4 AND f.status='fresh'
             AND f.last_success_at IS NOT NULL AND f.blocking_reports=0 AND f.paused=0",
        params![profile, wallet, id, network_id],
        |r| Ok(Snapshot {
            config: r.get(0)?, state: r.get(1)?, epoch: r.get(2)?, version: r.get(3)?,
            synced: r.get(4)?, checkpoint: r.get(5)?, backend:r.get(6)?,
        }),
    ).optional().map_err(database_error)?.ok_or_else(stale)?;
    let mut statement=conn.prepare(
        "SELECT u.amount,u.script_pubkey,u.block_height FROM wallet_utxos u
         JOIN wallet_utxo_refreshes r ON r.wallet_id=u.wallet_id AND r.profile_id=u.profile_id AND r.workspace_id=u.workspace_id
             AND r.backend_name=u.backend_name AND r.backend_kind=u.backend_kind
             AND r.chain=u.chain AND r.network=u.network AND r.last_seen_at=u.last_seen_at
         WHERE u.profile_id=?1 AND u.wallet_id=?2 AND u.workspace_id=(SELECT workspace_id FROM profiles WHERE id=?1)
             AND u.backend_name=?3 AND u.chain='bitcoin' AND u.network=?4
             AND u.txid=?5 AND u.vout=?6 AND u.outpoint=?7 AND u.asset='BTC' AND u.backend_kind='electrum'
             AND u.spent_at IS NULL AND u.spent_by IS NULL AND u.confirmation_status='confirmed'
             AND u.block_height>0 AND u.script_pubkey IS NOT NULL"
    ).map_err(database_error)?;
    let mut coins = Vec::new();
    for coin in points {
        coins.push(
            statement
                .query_row(
                    params![
                        profile,
                        wallet,
                        snapshot.backend,
                        network_id,
                        coin.txid.to_string(),
                        coin.vout,
                        coin.to_string()
                    ],
                    |r| {
                        Ok(Coin {
                            amount_msat: r.get(0)?,
                            script: r.get(1)?,
                            height: r.get(2)?,
                        })
                    },
                )
                .optional()
                .map_err(database_error)?
                .ok_or_else(stale)?,
        );
    }
    Ok((snapshot, coins))
}

fn restore(state: &str, network_id: &str, config: &Value) -> Result<Wallet> {
    restore_checked(state, network_id, config, false)
}

fn restore_checked(
    state: &str,
    network_id: &str,
    config: &Value,
    address_read: bool,
) -> Result<Wallet> {
    let plan = descriptors::load(config)
        .map_err(|_| unsupported())?
        .ok_or_else(unsupported)?;
    let [external, internal] = plan.branches.as_slice() else {
        return Err(unsupported());
    };
    let receive = external.selected_descriptor();
    let change = internal.selected_descriptor();
    if plan.chain != "bitcoin"
        || plan.network != network_id
        || accounts::branch(&receive, 0)? != accounts::branch(&change, 1)?
        || (!address_read && policy(&receive, 0).is_err())
    {
        return Err(unsupported());
    }
    let stored: Value = serde_json::from_str(state).map_err(|_| stale())?;
    if stored["schema_version"] != 1 {
        return Err(stale());
    }
    let changes = bdk_state::decode(&stored["bdk_changeset"]).map_err(|_| stale())?;
    if changes.local_chain.blocks.keys().any(|h| *h >= 500_000_000) {
        return Err(stale());
    }
    Wallet::load()
        .descriptor(KeychainKind::External, Some(receive))
        .descriptor(KeychainKind::Internal, Some(change))
        .check_network(bdk_state::network(network_id)?)
        .load_wallet_no_persist(changes)
        .map_err(|_| stale())?
        .ok_or_else(stale)
}

fn checked_config(
    conn: &Connection,
    profile: &str,
    raw: &str,
    network_id: &str,
    instance: Option<&str>,
) -> Result<Value> {
    let config: Value = serde_json::from_str(raw).map_err(|_| stale())?;
    network::guard(conn, profile, &config, None)?;
    if config::boolean(config.get("deprecated"))?
        || config.get("samourai").is_some()
        || config.get("sync_source").is_some_and(descriptors::truthy)
        || (network_id == "regtest"
            && (instance.is_none_or(str::is_empty)
                || config["chain_instance_id"].as_str() != instance))
    {
        return Err(unsupported());
    }
    Ok(config)
}

fn check_tip(wallet: &Wallet, id: &str, raw: &str) -> Result<()> {
    // A compatibility sync can replace the inventory while leaving a former
    // BDK instance in the book. Its tip must belong to this exact refresh.
    let tip = wallet.latest_checkpoint().block_id();
    let checkpoint: Value = serde_json::from_str(raw).map_err(|_| stale())?;
    let observer = observer_state::instance_id(id, id, "descriptor:default");
    let observed = &checkpoint["observer_instances"][&observer];
    if observed["observer"] != "bdk"
        || observed["tip_hash"] != tip.hash.to_string()
        || observed["tip_height"] != tip.height
    {
        return Err(stale());
    }
    Ok(())
}

#[cfg(feature = "pro")]
fn number(args: &Value, key: &str, max: u64) -> Result<u64> {
    args[key]
        .as_str()
        .filter(|s| s.len() <= 16 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(invalid)
}

/// First call returns review fields only. An explicit second call must match
/// the exact reviewed PSBT, book, observer revision and chain instance.
#[cfg(feature = "pro")]
pub fn prepare(conn: &Connection, args: &Value) -> Result<Value> {
    // Let an unsigned batch show its actual BDK fee before the user can
    // confirm a large fee. An estimate has no review ID and cannot authorize
    // an export, hardware request, saved proposal or signature merge.
    if let Some(preview) = args.get("fee_preview") {
        if preview != true
            || args.get("review_id").is_some()
            || args.get("batch_fee_limit_sat").is_some()
        {
            return Err(invalid());
        }
        let mut estimate = args.clone();
        estimate
            .as_object_mut()
            .ok_or_else(invalid)?
            .remove("fee_preview");
        estimate["batch_fee_limit_sat"] = json!(payment::MAX_BATCH_FEE.to_string());
        let mut result = build(conn, &estimate, false)?;
        let fields = result.as_object_mut().ok_or_else(stale)?;
        fields.remove("batch_fee_limit_sat");
        fields.remove("review_id");
        result["fee_preview"] = json!(true);
        return Ok(result);
    }
    if args.get("price").is_some() {
        return price::quote(conn, args);
    }
    build(conn, args, false)
}

#[cfg(feature = "pro")]
struct Built {
    psbt: bitcoin::Psbt,
    input_values: Vec<u64>,
    amounts: Value,
    max_vbytes: u64,
}

#[cfg(feature = "pro")]
fn build(conn: &Connection, args: &Value, hardware: bool) -> Result<Value> {
    let fields = args.as_object().ok_or_else(invalid)?;
    if fields.keys().any(|k| {
        !matches!(
            k.as_str(),
            "wallet"
                | "fee_bump"
                | "outpoint"
                | "additional"
                | "recipient"
                | "amount_sat"
                | "sat_vb"
                | "fee_sat"
                | "batch_fee_limit_sat"
                | "subtract_fee_from"
                | "send_max"
                | "self_spend"
                | "recipients"
                | "rbf"
                | "selection"
                | "candidates"
                | "review_id"
                | "external"
                | "zero_lock"
                | "lock_height"
        )
    }) {
        return Err(invalid());
    }
    let text = |k: &str| {
        args[k]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .ok_or_else(invalid)
    };
    if (fields.contains_key("external") || fields.contains_key("zero_lock"))
        && (args["external"] != true
            || !args["fee_sat"].is_string()
            || fields.contains_key("selection")
            || fields.contains_key("subtract_fee_from")
            || args.get("zero_lock").is_some_and(|v| v != true))
    {
        return Err(invalid());
    }
    if fields.contains_key("self_spend")
        && (args["self_spend"] != true
            || [
                "external",
                "fee_bump",
                "send_max",
                "subtract_fee_from",
                "recipients",
            ]
            .iter()
            .any(|k| fields.contains_key(*k)))
    {
        return Err(invalid());
    }
    let bump = bump::Request::parse(args)?;
    let (selection, pool) = match &bump {
        Some(req) => (payment::Selection::Manual, req.coins()),
        None => payment::Selection::parse(args)?,
    };
    let suggesting = !matches!(selection, payment::Selection::Manual);
    if suggesting && hardware {
        return Err(invalid());
    }
    // Queue operations already hold an immediate write transaction.
    let read = if conn.is_autocommit() {
        Some(conn.unchecked_transaction().map_err(database_error)?)
    } else {
        None
    };
    let tx = read.as_deref().unwrap_or(conn);
    let context = kassiber_setup::context::snapshot(tx)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let account;
    let id = if let Some(req) = &bump {
        let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
        account = req.account(tx, &profile, &workspace)?;
        if !req.query() && text("wallet")? != account {
            return Err(stale());
        }
        account.as_str()
    } else {
        text("wallet")?
    };
    let reservations = queue::guard(tx, &profile, id, &args["review_id"])?;
    let (organization, allowed) = organize::load(tx, &profile, id)?;
    let locked = |p: &OutPoint| organize::locked(&organization, &p.to_string());
    if !suggesting {
        reservations.check(&pool)?;
    }
    let (network_id, instance) = network::binding(tx, &profile)?.ok_or_else(unsupported)?;
    if !matches!(
        network_id.as_str(),
        "main" | "regtest" | "signet" | "testnet4" | "test"
    ) || (network_id == "regtest" && instance.as_deref().is_none_or(str::is_empty))
    {
        return Err(unsupported());
    }
    let payment = if bump.is_none() {
        Some(payment::Payment::parse(
            args,
            bdk_state::network(&network_id)?,
        )?)
    } else {
        None
    };
    let (snapshot, coins) = snapshot(tx, &profile, id, &pool, &network_id)?;
    let config = checked_config(
        tx,
        &profile,
        &snapshot.config,
        &network_id,
        instance.as_deref(),
    )?;
    if snapshot.backend.is_empty()
        || config["backend"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != snapshot.backend)
    {
        return Err(unsupported());
    }
    // Keep signer labels and observer inputs on the same book snapshot.
    let mut wallet = restore(&snapshot.state, &network_id, &config)?;
    let gap = descriptors::load(&config)
        .map_err(|_| unsupported())?
        .ok_or_else(unsupported)?
        .gap_limit;
    let mut reserved_change = None;
    let tip = wallet.latest_checkpoint().block_id();
    check_tip(&wallet, id, &snapshot.checkpoint)?;
    let Built {
        psbt,
        input_values,
        amounts,
        max_vbytes,
    } = if let Some(req) = bump {
        let parent = req.resolve(tx, &wallet, &snapshot, &profile, id, &network_id)?;
        if req.query() {
            if hardware {
                return Err(invalid());
            }
            return Ok(parent.options(id, &network_id, &args["fee_bump"], &reservations));
        }
        let extra = pool
            .first()
            .map(|point| confirmed(&wallet, *point, &coins[0]))
            .transpose()?;
        let fresh_needed = parent.needs_fresh();
        let fresh = if fresh_needed {
            reservations.change(&mut wallet, gap)?
        } else {
            wallet.next_unused_address(KeychainKind::Internal).address
        };
        let built = parent.create(&mut wallet, args, extra, &fresh)?;
        if fresh_needed
            && built
                .psbt
                .unsigned_tx
                .output
                .iter()
                .any(|o| o.script_pubkey == fresh.script_pubkey())
        {
            reserved_change = Some(fresh.to_string());
        }
        built
    } else {
        let mut payment = payment.ok_or_else(invalid)?;
        let (change, own) = if args["send_max"] == true {
            (
                wallet.next_unused_address(KeychainKind::Internal).address,
                None,
            )
        } else {
            reservations.fresh(&mut wallet, gap, args["self_spend"] == true)?
        };
        if let Some(address) = own {
            payment.add_self_spend(address)?;
        }
        let candidates = pool
            .iter()
            .copied()
            .filter(|p| !reservations.blocked.contains_key(p) && !locked(p))
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return Err(stale());
        }
        let psbt = payment.create(&mut wallet, &candidates, &change, &selection)?;
        if psbt
            .unsigned_tx
            .output
            .iter()
            .any(|o| o.script_pubkey == change.script_pubkey())
        {
            reserved_change = Some(change.to_string());
        }
        let mut input_values = Vec::with_capacity(psbt.inputs.len());
        for input in &psbt.unsigned_tx.input {
            let point = input.previous_output;
            let metadata = &coins[pool.iter().position(|p| *p == point).ok_or_else(stale)?];
            input_values.push(confirmed(&wallet, point, metadata)?);
        }
        let max_vbytes = payment::max_vbytes(&wallet, &psbt)?;
        let amounts = payment.inspect(&psbt, &change, input_total(&input_values)?, max_vbytes)?;
        Built {
            psbt,
            input_values,
            amounts,
            max_vbytes,
        }
    };
    let points: Vec<_> = psbt
        .unsigned_tx
        .input
        .iter()
        .map(|i| i.previous_output)
        .collect();
    reservations.check(&points)?;
    reservations.check_outputs(&wallet, &psbt)?;
    if points.iter().any(locked) {
        return Err(AppError::new(
            "draft_locked",
            "Unlock the selected coins first.",
        ));
    }
    if (!suggesting && !fields.contains_key("fee_bump") && points != pool)
        || points
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != points.len()
        || points.len() != input_values.len()
    {
        return Err(stale());
    }
    let total = input_total(&input_values)?;
    organize::enforce(&organization, &allowed, &wallet, &psbt, total.to_sat())?;
    let coin = points.first().ok_or_else(stale)?;
    if suggesting {
        return Ok(
            json!({"wallet":id,"outpoints":points.iter().map(ToString::to_string).collect::<Vec<_>>(),
           "input_values_sat":input_values}),
        );
    }
    let receive = wallet.public_descriptor(KeychainKind::External).to_string();
    let (required, keys) = policy(&receive, 0)?;
    let taproot = receive.starts_with("tr(");
    if taproot && hardware {
        return Err(unsupported());
    }
    // Display the same origins used to identify approvals, taken only from
    // BDK's own unsigned proposal. A fingerprint must identify a single key.
    let origins = |input: &bitcoin::psbt::Input| {
        input
            .bip32_derivation
            .values()
            .map(|(fp, _)| fp.to_string())
            .chain(
                input
                    .tap_key_origins
                    .values()
                    .map(|(_, (fp, _))| fp.to_string()),
            )
            .collect::<std::collections::BTreeSet<_>>()
    };
    let fingerprints = origins(psbt.inputs.first().ok_or_else(stale)?);
    if fingerprints.len() != keys.len() || psbt.inputs.iter().any(|i| origins(i) != fingerprints) {
        return Err(unsupported());
    }
    let mut review = json!({
        "input_values_sat":input_values,"fingerprints":fingerprints,
        "backend":snapshot.backend,"tip_hash":tip.hash.to_string(),"required":required,"total":keys.len(),
        "wallet": id, "network": network_id, "outpoint": coin.to_string(),
        "outpoints":points.iter().map(ToString::to_string).collect::<Vec<_>>(),
        "input_sat": total.to_sat(), "recipient":null,"amount_sat":null,
        "change":null,"change_sat":null,"fee_sat":null,"sat_vb":null,
        "tip_height": tip.height, "last_sync": snapshot.synced
    });
    for (key, value) in amounts.as_object().ok_or_else(stale)? {
        review[key] = value.clone();
    }
    if taproot {
        review["taproot"] = json!(true);
    }
    if let Some(height) = args.get("lock_height") {
        review["lock_height"] = height.clone();
        review["waiting_height"] =
            json!(height.as_u64().ok_or_else(invalid)? > u64::from(tip.height));
    }
    if args["external"] == true {
        review["external"] = json!(true);
    }
    signers::bind(tx, id, &mut review)?;
    if let Some(read) = read {
        read.rollback().map_err(database_error)?;
    }
    let bytes = psbt.serialize();
    // Reserve room for a compressed public key and maximal DER+hashtype
    // entry for each required signature. Do not offer an unfinishable draft.
    if bytes.len() + 109 * required * psbt.inputs.len() > 128 * 1024 {
        return Err(payment::too_large());
    }
    let mut digest = Sha256::new();
    digest.update(
        json!([
            "kassiber-pro-v1",
            profile,
            instance,
            snapshot.epoch,
            snapshot.version,
            tip.hash.to_string(),
            review
        ])
        .to_string(),
    );
    digest.update(&bytes);
    let review_id: String = digest
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if fields.contains_key("review_id") {
        if text("review_id")? != review_id {
            return Err(stale());
        }
        // Native SegWit signatures change only the witness. Derive this
        // identifier from the reconstructed transaction after review binding
        // so older queued proposals keep their original digest.
        if let Some(address) = reserved_change {
            review["reserved_change"] = json!(address);
        }

        review["psbt"] = json!(bytes);
        if hardware {
            review["policy"] = json!(receive
                .split('#')
                .next()
                .ok_or_else(stale)?
                .replace("/0/*", "/<0;1>/*"));
        }
    }
    // These are derived from the exact digest-bound transaction and policy.
    // Keep existing queue commitments stable for whole-rate, single payments.
    review["proposal_txid"] = json!(psbt.unsigned_tx.compute_txid().to_string());
    review["max_vbytes"] = json!(max_vbytes);
    review["lock_time"] = json!(psbt.unsigned_tx.lock_time.to_consensus_u32());
    review["rbf"] = json!(psbt.unsigned_tx.is_explicitly_rbf());
    review["wallet_outputs"] = json!(psbt
        .unsigned_tx
        .output
        .iter()
        .map(|out| wallet.is_mine(out.script_pubkey.clone()))
        .collect::<Vec<_>>());
    review["hints"] = payment::privacy_hints(
        &psbt.unsigned_tx.output,
        &points,
        &organization,
        &review["wallet_outputs"],
    );
    // Advisory comparison against this exact quote only. A reduced input set
    // must be rebuilt by BDK, including change, fee and policy checks.
    if let Some(i) = single_input(&review, &input_values) {
        review["hints"]["single_input_index"] = json!(i);
    }
    review["review_id"] = json!(review_id);
    Ok(review)
}

#[cfg(feature = "pro")]
fn input_total(values: &[u64]) -> Result<Amount> {
    values.iter().try_fold(Amount::ZERO, |sum, &value| {
        sum.checked_add(Amount::from_sat(value))
            .filter(|n| *n <= Amount::MAX_MONEY)
            .ok_or_else(stale)
    })
}

// All ordinary inputs, including any extra input explicitly added to an
// RBF replacement, must pass the same two independent inventory checks.
#[cfg(feature = "pro")]
fn confirmed(wallet: &Wallet, coin: OutPoint, metadata: &Coin) -> Result<u64> {
    let utxo = wallet.get_utxo(coin).ok_or_else(stale)?;
    let funding = wallet.get_tx(coin.txid).ok_or_else(stale)?;
    let tip = wallet.latest_checkpoint().block_id();
    if !matches!(utxo.chain_position, ChainPosition::Confirmed { anchor, .. } if anchor.block_id.height==metadata.height)
        || wallet.is_outpoint_locked(coin)
        || metadata.height > tip.height
        || (funding.tx_node.tx.is_coinbase() && tip.height - metadata.height < 99)
        || funding.tx_node.tx.output.get(coin.vout as usize) != Some(&utxo.txout)
        || utxo.txout.value > Amount::MAX_MONEY
        || utxo.txout.value.to_sat().checked_mul(1000) != u64::try_from(metadata.amount_msat).ok()
        || utxo.txout.script_pubkey.to_hex_string() != metadata.script
    {
        return Err(stale());
    }
    Ok(utxo.txout.value.to_sat())
}

#[cfg(any(test, feature = "test-harness"))]
pub mod fixture;

#[cfg(test)]
mod observed_tests;

#[cfg(all(test, feature = "pro"))]
mod payment_tests;
#[cfg(all(test, feature = "pro"))]
mod tests;

#[cfg(all(test, feature = "pro"))]
#[test]
fn single_input_is_a_conservative_hint_for_ordinary_quotes_only() {
    let mut r =
        json!({"recipient":"demo","amount_sat":10000,"fee_sat":500,"wallet_outputs":[false,true]});
    assert_eq!(single_input(&r, &[11500, 10500, 8000]), Some(1));
    assert_eq!(single_input(&r, &[10499, 500]), None);
    assert_eq!(single_input(&r, &[11500]), None);
    for k in [
        "send_max",
        "fee_bump",
        "self_spend",
        "external",
        "absolute_fee",
        "recipients",
        "subtract_fee_from",
    ] {
        let mut special = r.clone();
        special[k] = json!(true);
        assert_eq!(single_input(&special, &[11500, 10500]), None);
    }
    r["amount_sat"] = json!(u64::MAX);
    assert_eq!(single_input(&r, &[u64::MAX, 500]), None);
}

#[cfg(feature = "pro")]
fn single_input(review: &Value, values: &[u64]) -> Option<usize> {
    if values.len() < 2
        || [
            "external",
            "acceleration",
            "fee_bump",
            "self_spend",
            "send_max",
            "subtract_fee_from",
            "recipients",
            "absolute_fee",
        ]
        .iter()
        .any(|key| review.get(key).is_some())
        || !review["recipient"].is_string()
        || !review["wallet_outputs"]
            .as_array()?
            .iter()
            .any(|mine| mine == false)
    {
        return None;
    }
    let needed = review["amount_sat"]
        .as_u64()?
        .checked_add(review["fee_sat"].as_u64()?)?;
    values
        .iter()
        .enumerate()
        .filter(|(_, value)| **value >= needed)
        .min_by_key(|(_, value)| **value)
        .map(|(i, _)| i)
}
