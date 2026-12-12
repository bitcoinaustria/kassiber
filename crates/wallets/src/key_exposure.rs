//! Address reuse and public-key exposure of the book's own Bitcoin outputs.
//!
//! A local read over observations the book already holds: the stored
//! transaction graphs (`vin` with prevouts and witnesses, `vout`, and the
//! sync's `observer_owned_scripts`) and the wallet output inventory. It never
//! derives addresses from wallet material, syncs, or contacts a backend, so it
//! sees exactly the addresses wallet sync has already found.
//!
//! Most output types commit to a hash of a public key; the key appears on
//! chain only when the output is spent. Bare pay-to-pubkey and Taproot
//! outputs carry the key (Taproot: the tweaked output key) from the moment
//! they are funded. An address that still holds coins after its key became
//! public is what a future quantum attacker would target; an address that
//! received more than once links those payments together.
//!
//! [`Options::taproot_exposed`] follows Keyhole's "Count Taproot keys as
//! exposed" (on by default): off, a Taproot output counts like a hashed one,
//! exposed only once its address is spent from. Bare P2PK always counts.
use crate::{analysis_features, bitcoin_records, database_error};
use bitcoin::hashes::{hash160, Hash};
use kassiber_envelope::AppError;
use kassiber_store::rusqlite::{params_from_iter, types::Value as Sql, Connection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, AppError>;

/// Report schema version inside the shared envelope.
pub const SCHEMA_VERSION: u32 = 1;

/// How the report counts exposure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// A Taproot output's tweaked key counts as public from the receive (the quantum threat
    /// model). Off, Taproot counts as exposed only once its address is spent from.
    pub taproot_exposed: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            taproot_exposed: true,
        }
    }
}

/// Address status, most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    /// Still funded while its public key is already on chain.
    InDanger,
    /// Received more than once and still funded; its key is not public yet.
    ReusedFunded,
    /// Received more than once, now empty.
    Reused,
    /// Received once.
    Clean,
}

impl Status {
    pub fn code(self) -> &'static str {
        match self {
            Status::InDanger => "in_danger",
            Status::ReusedFunded => "reused_funded",
            Status::Reused => "reused",
            Status::Clean => "clean",
        }
    }
}

/// When the public key behind an address became public.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exposure {
    /// The output script carries the key (bare P2PK, Taproot).
    OnReceive,
    /// An output at this address was spent, revealing the key(s).
    Spent,
    /// Still hidden behind a hash.
    Hidden,
}

impl Exposure {
    fn code(self) -> &'static str {
        match self {
            Exposure::OnReceive => "on_receive",
            Exposure::Spent => "spent",
            Exposure::Hidden => "hidden",
        }
    }
}

/// One owned output paying to an address.
#[derive(Clone, Debug, Default)]
struct Received {
    txid: String,
    vout: u32,
    network: String,
    script: Vec<u8>,
    amount_msat: Option<i128>,
    wallets: BTreeSet<String>,
    occurred_at: Option<String>,
    /// The inventory reports this outpoint as no longer unspent.
    inventory_spent: bool,
    /// The inventory reports this outpoint as currently unspent.
    inventory_unspent: bool,
    /// Two observations named different amounts: the amount stays unknown.
    amount_conflict: bool,
}

impl Received {
    /// Takes `amount` for this output; observations that disagree leave the
    /// amount unknown instead of keeping the first one.
    fn observe_amount(&mut self, amount: Option<i128>) {
        match (self.amount_msat, amount) {
            _ if self.amount_conflict => {}
            (None, found) => self.amount_msat = found,
            (Some(known), Some(found)) if known != found => {
                self.amount_msat = None;
                self.amount_conflict = true;
            }
            _ => {}
        }
    }
}

/// An observed input spending an outpoint.
#[derive(Clone, Debug, Default)]
struct Spend {
    txid: Option<String>,
    /// The spending transaction is confirmed; a confirmed spender replaces an
    /// unconfirmed one it conflicts with.
    confirmed: bool,
    witness: Vec<Vec<u8>>,
    script_sig: Option<Vec<u8>>,
}

impl Spend {
    /// Records `id` as the spender: the first one, or a confirmed one over an
    /// unconfirmed (replaced) one. Unlocking data fills in from any input of
    /// the same spender. Returns the unconfirmed spender a confirmed one
    /// conflicts with: that transaction was replaced.
    fn record(
        &mut self,
        id: &str,
        confirmed: bool,
        witness: Vec<Vec<u8>>,
        sig: Option<Vec<u8>>,
    ) -> Option<String> {
        let mut replaced = None;
        match self.txid.clone() {
            Some(t) if t == id => {}
            Some(t) if confirmed && !self.confirmed => {
                *self = Spend::default();
                replaced = Some(t);
            }
            Some(_) => return (!confirmed && self.confirmed).then(|| id.to_owned()),
            None => {}
        }
        self.txid = Some(id.to_owned());
        self.confirmed |= confirmed;
        if self.witness.is_empty() {
            self.witness = witness;
        }
        if self.script_sig.is_none() {
            self.script_sig = sig.filter(|b| !b.is_empty());
        }
        replaced
    }
}

/// `(network, txid, vout)`: outpoints are kept apart per network.
type Outpoint = (String, String, u32);

/// Spends of one script, by the `(txid, vout)` they spent.
type SpendsByOutpoint = BTreeMap<(String, u32), Spend>;

/// Coverage of the examined observations.
#[derive(Clone, Debug, Default)]
struct Coverage {
    transactions: usize,
    with_graph: usize,
    without_graph: usize,
    without_ownership: usize,
    retracted: usize,
    other_chain: usize,
    custodial: usize,
    unreadable: usize,
    inventory_outputs: usize,
    /// Inventory outputs with neither a script nor an address that yields one.
    inventory_unreadable: usize,
    /// Unconfirmed transactions a confirmed one replaced (a spend of the same
    /// input); their outputs never existed.
    replaced: usize,
}

/// Everything read from the book, before classification.
#[derive(Default)]
struct Observations {
    received: BTreeMap<Outpoint, Received>,
    spends: BTreeMap<Outpoint, Spend>,
    /// Spends by the script of the output they spent (an input's `prevout`),
    /// for spends from the book's addresses whose funding output is not stored.
    script_spends: BTreeMap<(String, Vec<u8>), SpendsByOutpoint>,
    /// `(network, txid)` of unconfirmed transactions a confirmed one replaced,
    /// and of their unconfirmed descendants.
    replaced: BTreeSet<(String, String)>,
    /// The parents (by txid) of each unconfirmed transaction, by `(network, txid)`.
    unconfirmed_parents: BTreeMap<(String, String), BTreeSet<String>>,
    /// Outputs of replaced transactions: they never existed, but a spend of
    /// one still broadcast its unlocking data.
    discarded: Vec<Received>,
    /// Wallets that keep transaction history (any stored transaction row).
    history: BTreeSet<String>,
    /// `(wallet, txid)` of stored, unretracted transactions.
    stored: BTreeSet<(String, String)>,
    coverage: Coverage,
}

impl Observations {
    /// The spend was made by a replaced transaction: it never moved the coin,
    /// but its broadcast put the unlocking data out all the same.
    fn by_replaced(&self, network: &str, spend: &Spend) -> bool {
        spend
            .txid
            .as_ref()
            .is_some_and(|t| self.replaced.contains(&(network.to_owned(), t.clone())))
    }

    fn note_replaced(&mut self, network: &str, txid: Option<String>) {
        if let Some(txid) = txid {
            self.replaced.insert((network.to_owned(), txid));
        }
    }
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn txid(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim().to_ascii_lowercase();
    (text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) && text != "0".repeat(64))
        .then_some(text)
}

fn index(value: &Value) -> Option<u32> {
    match value {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn object(text: &str) -> Option<Value> {
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object)
}

/// Wallets whose transactions pay the book's own addresses: descriptor,
/// address-list and self-custody file sources, and BTCPay store wallets.
fn self_custody(kind: &str, config: &Value) -> bool {
    let text = |key: &str| config[key].as_str().map(str::trim).unwrap_or("");
    text("sync_source").eq_ignore_ascii_case("btcpay")
        || matches!(
            crate::completeness::class_of(kind, text("source_format")),
            "descriptor-derived" | "file-import" | "address-list"
        )
}

/// The book's spelling of a Bitcoin network (`main`, `test`, `signet`,
/// `regtest`); unknown spellings stay as they are.
fn network_name(network: &str) -> String {
    crate::descriptors::normalize_network("bitcoin", network).unwrap_or_else(|_| network.to_owned())
}

fn bitcoin_network(network: &str) -> bitcoin::Network {
    match network {
        "main" => bitcoin::Network::Bitcoin,
        "regtest" => bitcoin::Network::Regtest,
        "signet" => bitcoin::Network::Signet,
        _ => bitcoin::Network::Testnet,
    }
}

/// Decode only the observed script on the specified network.
pub fn address_for_script(script: &str, network: &str) -> Option<String> {
    address_of(&hex_bytes(script)?, network)
}

fn address_of(script: &[u8], network: &str) -> Option<String> {
    bitcoin::Address::from_script(
        bitcoin::Script::from_bytes(script),
        bitcoin_network(network),
    )
    .ok()
    .map(|a| a.to_string())
}

/// The locking script of `address` on `network`.
fn script_of(address: &str, network: &str) -> Option<Vec<u8>> {
    address
        .trim()
        .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
        .ok()?
        .require_network(bitcoin_network(network))
        .ok()
        .map(|a| a.script_pubkey().to_bytes())
}

/// Whether the stored transaction is confirmed.
fn confirmed(raw: &Value, graph: &Value) -> bool {
    raw["confirmations"].as_i64().is_some_and(|n| n > 0)
        || graph["status"]["confirmed"] == true
        || raw["status"]["confirmed"] == true
        || [&raw["block_height"], &graph["block_height"], &raw["height"]]
            .into_iter()
            .any(|h| h.as_i64().is_some_and(|n| n > 0))
}

fn amount_msat(output: &Value) -> Option<i128> {
    bitcoin_records::value_sats(output)
        .ok()
        .flatten()
        .filter(|sats| *sats >= 0)
        .and_then(|sats| sats.checked_mul(1000))
}

fn witness(input: &Value) -> Vec<Vec<u8>> {
    let items = input
        .get("witness")
        .filter(|v| v.is_array())
        .unwrap_or(&input["txinwitness"]);
    items
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|item| item.as_str().and_then(hex_bytes))
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn script_sig(input: &Value) -> Option<Vec<u8>> {
    let sig = input.get("scriptsig").unwrap_or(&input["scriptSig"]);
    let sig = if sig.is_object() { &sig["hex"] } else { sig };
    sig.as_str().and_then(hex_bytes).filter(|b| !b.is_empty())
}

/// The raw transaction in `value`, only when it is the transaction `id`.
fn decoded(value: &Value, id: &str) -> Option<bitcoin::Transaction> {
    let bytes = hex_bytes(value.as_str()?)?;
    let tx: bitcoin::Transaction = bitcoin::consensus::deserialize(&bytes).ok()?;
    (tx.compute_txid().to_string() == id).then_some(tx)
}

/// Data pushes of a push-only script, or None when it executes any opcode.
fn pushes(script: &[u8]) -> Option<Vec<Vec<u8>>> {
    bitcoin::Script::from_bytes(script)
        .instructions()
        .map(|item| match item.ok()? {
            bitcoin::script::Instruction::PushBytes(bytes) => Some(bytes.as_bytes().to_vec()),
            bitcoin::script::Instruction::Op(_) => None,
        })
        .collect()
}

fn is_key(bytes: &[u8]) -> bool {
    matches!(
        (bytes.len(), bytes.first()),
        (33, Some(2 | 3)) | (65, Some(4))
    )
}

fn hashes_to(key: &[u8], hash: &[u8]) -> bool {
    is_key(key) && hash160::Hash::hash(key).as_byte_array() == hash
}

/// The key a script carries itself (bare P2PK, Taproot output key).
fn carried_key(kind: &str, script: &[u8]) -> Option<Vec<u8>> {
    match kind {
        "p2tr" => Some(script[2..34].to_vec()),
        "p2pk" => Some(script[1..script.len() - 1].to_vec()).filter(|k| is_key(k)),
        _ => None,
    }
}

/// The single key a spend revealed for a hash-committed single-key script.
fn revealed_key(kind: &str, script: &[u8], spend: &Spend) -> Option<Vec<u8>> {
    let witness = &spend.witness;
    match kind {
        "p2wpkh" => (witness.len() == 2 && hashes_to(&witness[1], &script[2..22]))
            .then(|| witness[1].clone()),
        "p2pkh" => {
            let pushed = pushes(spend.script_sig.as_deref()?)?;
            (pushed.len() == 2 && hashes_to(&pushed[1], &script[3..23])).then(|| pushed[1].clone())
        }
        "p2sh" => {
            let pushed = pushes(spend.script_sig.as_deref()?)?;
            let redeem = pushed.first().filter(|_| pushed.len() == 1)?;
            let wrapped = redeem.len() == 22
                && redeem[..2] == [0, 0x14]
                && hash160::Hash::hash(redeem).as_byte_array() == &script[2..22];
            (wrapped && witness.len() == 2 && hashes_to(&witness[1], &redeem[2..22]))
                .then(|| witness[1].clone())
        }
        _ => None,
    }
}

fn key_encoding(key: &[u8]) -> &'static str {
    match key.len() {
        32 => "x_only",
        33 => "compressed",
        _ => "uncompressed",
    }
}

/// Reads the observations of `profile`, optionally restricted to one wallet's
/// owned outputs. Spends are read book-wide: any stored input can spend an
/// output, whichever wallet recorded it.
fn observe(conn: &Connection, profile: &str, wallet: Option<&str>) -> Result<Observations> {
    let mut seen = Observations::default();
    let mut statement = conn
        .prepare(
            "SELECT t.wallet_id, t.asset, t.raw_json, t.occurred_at, w.kind, w.config_json, t.external_id,
                    t.confirmed_at
             FROM transactions t JOIN wallets w ON w.id = t.wallet_id
             WHERE t.profile_id = ? ORDER BY t.occurred_at, t.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([profile], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
            ))
        })
        .map_err(database_error)?;
    for row in rows {
        let (wallet_id, asset, raw, occurred_at, kind, config, external, confirmed_at) =
            row.map_err(database_error)?;
        let in_scope = wallet.is_none_or(|w| w == wallet_id);
        seen.history.insert(wallet_id.clone());
        let Some(raw) = raw.as_deref().and_then(object) else {
            if in_scope {
                seen.coverage.transactions += 1;
                seen.coverage.unreadable += 1;
            }
            continue;
        };
        let config = config.as_deref().and_then(object).unwrap_or(json!({}));
        let scope = kassiber_custody::evidence::scope(&json!({
            "wallet_kind": kind, "asset": asset,
            "raw_json": {"chain": raw["chain"], "network": raw["network"]},
            "config_json": {"chain": config["chain"], "network": config["network"]},
        }));
        let Ok((chain, network)) = scope else {
            if in_scope {
                seen.coverage.transactions += 1;
                seen.coverage.unreadable += 1;
            }
            continue;
        };
        if chain != "bitcoin" {
            if in_scope {
                seen.coverage.transactions += 1;
                seen.coverage.other_chain += 1;
            }
            continue;
        }
        let graph = if raw["vout"].is_array() || !raw["tx"].is_object() {
            &raw
        } else {
            &raw["tx"]
        };
        let retracted =
            raw["removed"] == true || raw["confirmations"].as_i64().is_some_and(|n| n < 0);
        let own = self_custody(kind.as_deref().unwrap_or(""), &config);
        if in_scope {
            seen.coverage.transactions += 1;
            if !own {
                // Custodial and manual records have no address of the book's
                // own; they are no coverage gap.
                seen.coverage.custodial += 1;
            }
        }
        if retracted {
            if in_scope {
                seen.coverage.retracted += 1;
            }
            continue;
        }
        // Electrum graphs keep the txid only in `external_id`.
        let Some(id) = txid(&graph["txid"])
            .or_else(|| txid(&raw["txid"]))
            .or_else(|| txid(&json!(external)))
        else {
            if in_scope && own {
                seen.coverage.without_graph += 1;
            }
            continue;
        };
        seen.stored.insert((wallet_id.clone(), id.clone()));
        let network = network_name(&network);
        // Bitcoin Core graphs carry no confirmation; the row's column does.
        let settled = confirmed(&raw, graph)
            || confirmed_at
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty());
        let owned: Option<BTreeSet<String>> =
            raw["observer_owned_scripts"].as_array().map(|owned| {
                owned
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .collect()
            });
        // Prevout scripts by outpoint, for unlocking data only the raw
        // transaction carries.
        let mut prevouts: BTreeMap<(String, u32), Vec<u8>> = BTreeMap::new();
        for input in bitcoin_records::entries(graph, "vin") {
            let (Some(parent), Some(vout)) = (txid(&input["txid"]), index(&input["vout"])) else {
                continue;
            };
            let (w, sig) = (witness(input), script_sig(input));
            let prevout = bitcoin_records::script(&input["prevout"])
                .trim()
                .to_ascii_lowercase();
            if let Some(script) = hex_bytes(&prevout).filter(|b| !b.is_empty()) {
                let replaced = seen
                    .script_spends
                    .entry((network.clone(), script.clone()))
                    .or_default()
                    .entry((parent.clone(), vout))
                    .or_default()
                    .record(&id, settled, w.clone(), sig.clone());
                seen.note_replaced(&network, replaced);
                // An own input whose funding was never stored still received
                // to the address: the input's prevout names the output.
                if in_scope && own && owned.as_ref().is_some_and(|o| o.contains(&prevout)) {
                    let entry = seen
                        .received
                        .entry((network.clone(), parent.clone(), vout))
                        .or_default();
                    entry.txid = parent.clone();
                    entry.vout = vout;
                    entry.network = network.clone();
                    entry.script = script.clone();
                    entry.observe_amount(amount_msat(&input["prevout"]));
                    entry.wallets.insert(wallet_id.clone());
                }
                prevouts.insert((parent.clone(), vout), script);
            }
            if !settled {
                seen.unconfirmed_parents
                    .entry((network.clone(), id.clone()))
                    .or_default()
                    .insert(parent.clone());
            }
            let replaced = seen
                .spends
                .entry((network.clone(), parent, vout))
                .or_default()
                .record(&id, settled, w, sig);
            seen.note_replaced(&network, replaced);
        }
        if let Some(tx) = [&graph["raw_hex"], &raw["raw_hex"], &graph["hex"]]
            .into_iter()
            .find_map(|v| decoded(v, &id))
        {
            // Graphs that keep inputs without their unlocking data (Electrum)
            // still carry the raw transaction.
            for input in &tx.input {
                let point = (
                    input.previous_output.txid.to_string(),
                    input.previous_output.vout,
                );
                let (w, sig) = (input.witness.to_vec(), Some(input.script_sig.to_bytes()));
                if let Some(script) = prevouts.get(&point) {
                    let replaced = seen
                        .script_spends
                        .entry((network.clone(), script.clone()))
                        .or_default()
                        .entry(point.clone())
                        .or_default()
                        .record(&id, settled, w.clone(), sig.clone());
                    seen.note_replaced(&network, replaced);
                }
                if !settled {
                    seen.unconfirmed_parents
                        .entry((network.clone(), id.clone()))
                        .or_default()
                        .insert(point.0.clone());
                }
                let replaced = seen
                    .spends
                    .entry((network.clone(), point.0, point.1))
                    .or_default()
                    .record(&id, settled, w, sig);
                seen.note_replaced(&network, replaced);
            }
        }
        if !in_scope || !own {
            continue;
        }
        let outputs = bitcoin_records::entries(graph, "vout");
        if outputs.is_empty() {
            seen.coverage.without_graph += 1;
            continue;
        }
        let Some(owned) = owned else {
            seen.coverage.without_ownership += 1;
            continue;
        };
        seen.coverage.with_graph += 1;
        for (position, output) in outputs.iter().enumerate() {
            let script = bitcoin_records::script(output).trim().to_ascii_lowercase();
            if script.is_empty() || !owned.contains(&script) {
                continue;
            }
            let Some(bytes) = hex_bytes(&script) else {
                continue;
            };
            let vout = output.get("n").and_then(index).unwrap_or(position as u32);
            let entry = seen
                .received
                .entry((network.clone(), id.clone(), vout))
                .or_default();
            entry.txid = id.clone();
            entry.vout = vout;
            entry.network = network.clone();
            entry.script = bytes;
            entry.observe_amount(amount_msat(output));
            entry.wallets.insert(wallet_id.clone());
            if entry.occurred_at.is_none() {
                entry.occurred_at = occurred_at.clone();
            }
        }
    }
    inventory(conn, profile, wallet, &mut seen)?;
    // An unconfirmed child of a replaced transaction can never confirm either.
    loop {
        let children: Vec<(String, String)> = seen
            .unconfirmed_parents
            .iter()
            .filter(|(child, parents)| {
                !seen.replaced.contains(*child)
                    && parents
                        .iter()
                        .any(|p| seen.replaced.contains(&(child.0.clone(), p.clone())))
            })
            .map(|(child, _)| child.clone())
            .collect();
        if children.is_empty() {
            break;
        }
        seen.replaced.extend(children);
    }
    // Outputs of a replaced transaction never existed, unless the inventory
    // still reports one unspent.
    let (kept, discarded): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut seen.received)
        .into_iter()
        .partition(|((network, txid, _), r)| {
            r.inventory_unspent || !seen.replaced.contains(&(network.clone(), txid.clone()))
        });
    seen.received = kept;
    seen.discarded = discarded.into_values().collect();
    seen.coverage.replaced = seen.replaced.len();
    Ok(seen)
}

/// Merges the wallet output inventory: outputs a graph did not show (file
/// imports, inventory-only sources) and the inventory's spent state.
fn inventory(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
    seen: &mut Observations,
) -> Result<()> {
    // Every wallet's rows: another wallet's spent state of a shared outpoint
    // counts for a `--wallet` report too.
    let mut statement = conn
        .prepare(
            "SELECT wallet_id, chain, network, txid, vout, amount, address, script_pubkey,
                    spent_by, spent_at, block_time, first_seen_at, block_height, confirmations
             FROM wallet_utxos WHERE profile_id = ? ORDER BY wallet_id, txid, vout",
        )
        .map_err(database_error)?;
    let mut spent_elsewhere = BTreeSet::new();
    let rows = statement
        .query_map(params_from_iter([Sql::Text(profile.into())]), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i64>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, Option<String>>(9)?,
                row.get::<_, Option<String>>(10)?,
                row.get::<_, Option<String>>(11)?,
                row.get::<_, Option<i64>>(12)?,
                row.get::<_, Option<i64>>(13)?,
            ))
        })
        .map_err(database_error)?;
    for row in rows {
        let (
            wallet_id,
            chain,
            network,
            id,
            vout,
            amount,
            address,
            script,
            spent_by,
            spent_at,
            block_time,
            first_seen,
            block_height,
            confirmations,
        ) = row.map_err(database_error)?;
        if chain.as_deref() != Some("bitcoin") {
            continue;
        }
        let (Some(id), Some(vout)) = (txid(&json!(id)), vout.and_then(|v| u32::try_from(v).ok()))
        else {
            continue;
        };
        let network = network_name(network.as_deref().unwrap_or("main"));
        let address = address.filter(|a| !a.trim().is_empty());
        let key = (network.clone(), id.clone(), vout);
        let spender = spent_by.as_deref().and_then(|s| txid(&json!(s)));
        let spent = spender.is_some() || spent_at.as_deref().is_some_and(|s| !s.trim().is_empty());
        // An unconfirmed output that left the inventory without a spender,
        // while its wallet's history no longer holds the transaction (retracted
        // after a replacement), never existed: its disappearance is no spend.
        let unconfirmed =
            block_height.is_none() && block_time.is_none() && confirmations.is_none_or(|n| n <= 0);
        if spent
            && spender.is_none()
            && unconfirmed
            && seen.history.contains(&wallet_id)
            && !seen.stored.contains(&(wallet_id.clone(), id.clone()))
        {
            seen.replaced.insert((network, id));
            continue;
        }
        if wallet.is_some_and(|w| w != wallet_id) {
            if let Some(spender) = spender {
                seen.spends
                    .entry(key.clone())
                    .or_default()
                    .txid
                    .get_or_insert(spender);
            }
            if spent {
                spent_elsewhere.insert(key);
            }
            continue;
        }
        let known = seen.received.contains_key(&key);
        let Some(script) = script
            .as_deref()
            .and_then(hex_bytes)
            .filter(|s| !s.is_empty())
            .or_else(|| seen.received.get(&key).map(|r| r.script.clone()))
            .or_else(|| script_of(address.as_deref()?, &network))
        else {
            seen.coverage.inventory_unreadable += 1;
            continue;
        };
        seen.coverage.inventory_outputs += 1;
        let entry = seen.received.entry(key.clone()).or_default();
        if !known {
            entry.txid = id;
            entry.vout = vout;
            entry.network = network;
            entry.script = script;
            entry.occurred_at = block_time.or(first_seen);
        }
        // `wallet_utxos.amount` is stored in msat.
        entry.observe_amount(amount.filter(|a| *a >= 0).map(i128::from));
        entry.wallets.insert(wallet_id);
        if spent {
            entry.inventory_spent = true;
        } else {
            entry.inventory_unspent = true;
        }
        if let Some(spender) = spender {
            seen.spends
                .entry(key)
                .or_default()
                .txid
                .get_or_insert(spender);
        }
    }
    for key in spent_elsewhere {
        if let Some(entry) = seen.received.get_mut(&key) {
            entry.inventory_spent = true;
        }
    }
    Ok(())
}

/// One address of the report.
struct Assessed {
    network: String,
    script: Vec<u8>,
    kind: &'static str,
    address: Option<String>,
    wallets: BTreeSet<String>,
    status: Status,
    exposure: Exposure,
    public_key: Option<Vec<u8>>,
    received: usize,
    spent: usize,
    funded_outputs: usize,
    received_msat: Option<i128>,
    funded_msat: Option<i128>,
    first_seen: Option<String>,
    last_seen: Option<String>,
    outputs: Vec<Value>,
}

/// The single-key scripts of every key the addresses put on chain, with that
/// key. Taproot output keys are tweaked and never match.
/// Both encodings of a key count: a curve point revealed uncompressed also
/// controls the compressed key's scripts (SegWit takes only that one).
fn key_scripts(
    keys: impl IntoIterator<Item = (String, Vec<u8>)>,
) -> BTreeMap<(String, Vec<u8>), Vec<u8>> {
    let mut by_script: BTreeMap<(String, Vec<u8>), Vec<u8>> = BTreeMap::new();
    for (network, key) in keys {
        if !is_key(&key) {
            continue;
        }
        let Ok(point) = bitcoin::secp256k1::PublicKey::from_slice(&key) else {
            continue;
        };
        let compressed = point.serialize().to_vec();
        let uncompressed = point.serialize_uncompressed().to_vec();
        let hash = *hash160::Hash::hash(&compressed).as_byte_array();
        let wpkh = [&[0x00, 0x14][..], &hash].concat();
        let pkh = [&[0x76, 0xa9, 0x14][..], &hash, &[0x88, 0xac]].concat();
        let wrapped = *hash160::Hash::hash(&wpkh).as_byte_array();
        let sh = [&[0xa9, 0x14][..], &wrapped, &[0x87]].concat();
        let long = *hash160::Hash::hash(&uncompressed).as_byte_array();
        let pkh_long = [&[0x76, 0xa9, 0x14][..], &long, &[0x88, 0xac]].concat();
        for (script, encoding) in [
            (wpkh, &compressed),
            (pkh, &compressed),
            (sh, &compressed),
            (pkh_long, &uncompressed),
        ] {
            by_script
                .entry((network.clone(), script))
                .or_insert_with(|| encoding.clone());
        }
    }
    by_script
}

/// A key one script put on chain exposes the other single-key scripts of the
/// same key (a multi-script xpub watch wraps one key in P2PKH, P2WPKH and
/// P2SH-P2WPKH): such an address counts as revealed by a spend, with that key.
fn share_revealed_keys(out: &mut [Assessed], by_script: &BTreeMap<(String, Vec<u8>), Vec<u8>>) {
    for a in out.iter_mut().filter(|a| a.exposure == Exposure::Hidden) {
        if let Some(key) = by_script.get(&(a.network.clone(), a.script.clone())) {
            a.exposure = Exposure::Spent;
            a.public_key = Some(key.clone());
            if a.funded_outputs > 0 {
                a.status = Status::InDanger;
            }
        }
    }
}

fn add(total: Option<i128>, amount: Option<i128>) -> Option<i128> {
    total?.checked_add(amount?)
}

/// The report's addresses. `book` holds the whole book's observations when
/// `seen` covers one wallet: a key another wallet revealed counts too.
fn assess(seen: &Observations, options: Options, book: Option<&Observations>) -> Vec<Assessed> {
    let mut out = addresses(seen, options);
    let keys = match book {
        Some(book) => {
            let all = addresses(book, options);
            key_scripts(revealed_keys(&all, book))
        }
        None => key_scripts(revealed_keys(&out, seen)),
    };
    share_revealed_keys(&mut out, &keys);
    out.sort_by(|a, b| {
        a.status
            .cmp(&b.status)
            // A key a spend revealed leads; moving the coins helps there.
            .then_with(|| (b.exposure == Exposure::Spent).cmp(&(a.exposure == Exposure::Spent)))
            .then_with(|| {
                b.funded_msat
                    .unwrap_or(-1)
                    .cmp(&a.funded_msat.unwrap_or(-1))
            })
            .then_with(|| b.received.cmp(&a.received))
            .then_with(|| a.network.cmp(&b.network))
            .then_with(|| a.address.cmp(&b.address))
            .then_with(|| a.script.cmp(&b.script))
    });
    out
}

/// The keys on chain, by network: those of the assessed addresses, those any
/// stored input revealed for the script it spent (whether or not the book
/// watches that script), and those a replaced transaction's outputs carried
/// or their spends revealed (the outputs never existed, the broadcasts did).
fn revealed_keys(assessed: &[Assessed], seen: &Observations) -> Vec<(String, Vec<u8>)> {
    let mut keys: Vec<(String, Vec<u8>)> = assessed
        .iter()
        .filter_map(|a| Some((a.network.clone(), a.public_key.clone()?)))
        .collect();
    for output in &seen.discarded {
        let point = (output.network.clone(), output.txid.clone(), output.vout);
        let kind = analysis_features::script_type(&json!(hex(&output.script)));
        // A bare key the replaced transaction paid to was out with its broadcast.
        let key = carried_key(kind, &output.script)
            .or_else(|| revealed_key(kind, &output.script, seen.spends.get(&point)?));
        if let Some(key) = key {
            keys.push((output.network.clone(), key));
        }
    }
    for ((network, script), spends) in &seen.script_spends {
        let kind = analysis_features::script_type(&json!(hex(script)));
        keys.extend(
            spends
                .values()
                .filter_map(|spend| revealed_key(kind, script, spend))
                .map(|key| (network.clone(), key)),
        );
    }
    keys
}

/// Every address `seen` received to, assessed on its own.
fn addresses(seen: &Observations, options: Options) -> Vec<Assessed> {
    let mut groups: BTreeMap<(String, Vec<u8>), Vec<&Received>> = BTreeMap::new();
    for received in seen.received.values() {
        groups
            .entry((received.network.clone(), received.script.clone()))
            .or_default()
            .push(received);
    }
    let mut out = Vec::new();
    for ((network, script), outputs) in groups {
        let kind = analysis_features::script_type(&json!(hex(&script)));
        let mut wallets = BTreeSet::new();
        let mut spent = 0;
        let mut funded_outputs = 0;
        let mut received_msat = Some(0);
        let mut funded_msat = Some(0);
        let mut revealed = None;
        // A replaced spend moved nothing, but broadcast the unlocking data.
        let mut leaked = false;
        let mut first_seen: Option<String> = None;
        let mut last_seen: Option<String> = None;
        let mut rows = Vec::new();
        for output in &outputs {
            wallets.extend(output.wallets.iter().cloned());
            received_msat = add(received_msat, output.amount_msat);
            let key = (network.clone(), output.txid.clone(), output.vout);
            let mut spend = seen.spends.get(&key);
            if let Some(s) = spend.filter(|s| seen.by_replaced(&network, s)) {
                leaked = true;
                if revealed.is_none() {
                    revealed = revealed_key(kind, &script, s);
                }
                spend = None;
            }
            let is_spent = spend.is_some() || output.inventory_spent;
            if is_spent {
                spent += 1;
                if revealed.is_none() {
                    revealed = spend.and_then(|s| revealed_key(kind, &script, s));
                }
            } else if output.amount_msat != Some(0) {
                // A zero-value output holds nothing to move.
                funded_outputs += 1;
                funded_msat = add(funded_msat, output.amount_msat);
            }
            if let Some(at) = &output.occurred_at {
                if first_seen.as_ref().is_none_or(|f| at < f) {
                    first_seen = Some(at.clone());
                }
                if last_seen.as_ref().is_none_or(|l| at > l) {
                    last_seen = Some(at.clone());
                }
            }
            rows.push(json!({
                "outpoint": format!("{}:{}", output.txid, output.vout),
                "amount_msat": output.amount_msat.map(|a| a.to_string()),
                "spent": is_spent,
                "spent_by": spend.and_then(|s| s.txid.clone()),
                "occurred_at": output.occurred_at,
            }));
        }
        // Spends from this address whose funding output is not stored (found by
        // the input's `prevout` script) reveal its key all the same.
        if let Some(extra) = seen.script_spends.get(&(network.clone(), script.clone())) {
            let known: BTreeSet<(&str, u32)> =
                outputs.iter().map(|o| (o.txid.as_str(), o.vout)).collect();
            for ((txid, vout), spend) in extra {
                if known.contains(&(txid.as_str(), *vout)) {
                    continue;
                }
                if seen.by_replaced(&network, spend) {
                    leaked = true;
                } else {
                    spent += 1;
                }
                if revealed.is_none() {
                    revealed = revealed_key(kind, &script, spend);
                }
            }
        }
        let counts_type = kind != "p2tr" || options.taproot_exposed;
        let carried = carried_key(kind, &script);
        let exposure = if counts_type && (carried.is_some() || matches!(kind, "p2tr" | "p2pk")) {
            Exposure::OnReceive
        } else if spent > 0 || leaked {
            Exposure::Spent
        } else {
            Exposure::Hidden
        };
        let received = outputs.len();
        let funded = funded_outputs > 0;
        let status = if funded && exposure != Exposure::Hidden {
            Status::InDanger
        } else if received > 1 && funded {
            Status::ReusedFunded
        } else if received > 1 {
            Status::Reused
        } else {
            Status::Clean
        };
        out.push(Assessed {
            // The script decides; a script without an address form (bare P2PK)
            // shows none, whatever text was stored beside it.
            address: address_of(&script, &network),
            network,
            kind,
            wallets,
            status,
            exposure,
            // A Taproot key the options do not count shows once its address is spent from.
            public_key: if exposure == Exposure::Hidden {
                None
            } else {
                carried.or(revealed)
            },
            received,
            spent,
            funded_outputs,
            received_msat,
            funded_msat,
            first_seen,
            last_seen,
            outputs: rows,
            script,
        });
    }
    out
}

fn msat(value: Option<i128>) -> Value {
    value.map_or(Value::Null, |v| json!(v.to_string()))
}

/// The key-exposure report of `profile` (optionally one wallet). `wallets`
/// maps wallet ids to labels for display.
pub fn report(
    conn: &Connection,
    profile: &str,
    wallet: Option<&str>,
    wallets: &BTreeMap<String, String>,
    options: Options,
) -> Result<Value> {
    let outermost = conn.is_autocommit();
    conn.execute_batch("SAVEPOINT key_exposure_read")
        .map_err(database_error)?;
    let seen = observe(conn, profile, wallet).and_then(|seen| {
        // One wallet's report still takes keys and spends the rest of the
        // book revealed.
        let book = wallet.map(|_| observe(conn, profile, None)).transpose()?;
        Ok((seen, book))
    });
    kassiber_store::debug_assert_no_write(conn, outermost, "key_exposure_read");
    conn.execute_batch("RELEASE SAVEPOINT key_exposure_read")
        .map_err(database_error)?;
    let (seen, book) = seen?;
    Ok(render(&seen, book.as_ref(), wallets, options))
}

fn render(
    seen: &Observations,
    book: Option<&Observations>,
    wallets: &BTreeMap<String, String>,
    options: Options,
) -> Value {
    let assessed = assess(seen, options, book);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    let mut exposed_funded = Some(0);
    let mut reused_funded = Some(0);
    let mut funded = Some(0);
    // In danger split by how the key got out: a spend (fixable by moving the
    // coins) or the script type itself (P2TR/P2PK, exposed from the receive).
    let (mut by_spend, mut by_spend_msat) = (0, Some(0));
    let (mut on_receive, mut on_receive_msat) = (0, Some(0));
    let (mut clean_funded, mut clean_funded_msat) = (0, Some(0));
    let mut exposed_keys = 0;
    for a in &assessed {
        *counts.entry(a.status.code()).or_default() += 1;
        *types.entry(a.kind).or_default() += 1;
        funded = add(funded, a.funded_msat);
        match a.status {
            Status::InDanger => {
                exposed_funded = add(exposed_funded, a.funded_msat);
                if a.exposure == Exposure::OnReceive {
                    on_receive += 1;
                    on_receive_msat = add(on_receive_msat, a.funded_msat);
                } else {
                    by_spend += 1;
                    by_spend_msat = add(by_spend_msat, a.funded_msat);
                }
            }
            Status::ReusedFunded => reused_funded = add(reused_funded, a.funded_msat),
            Status::Clean if a.funded_outputs > 0 => {
                clean_funded += 1;
                clean_funded_msat = add(clean_funded_msat, a.funded_msat);
            }
            _ => {}
        }
        if a.exposure != Exposure::Hidden {
            exposed_keys += 1;
        }
    }
    let count = |status: Status| counts.get(status.code()).copied().unwrap_or(0);
    let state = if assessed.is_empty() {
        "no_addresses"
    } else if count(Status::InDanger) > 0 {
        "in_danger"
    } else if count(Status::ReusedFunded) + count(Status::Reused) > 0 {
        "reused"
    } else {
        "clean"
    };
    let c = &seen.coverage;
    let amount_conflicts = seen.received.values().filter(|r| r.amount_conflict).count();
    let addresses: Vec<Value> = assessed
        .iter()
        .map(|a| {
            json!({
                "network": a.network,
                "address": a.address,
                "script_pubkey": hex(&a.script),
                "script_type": a.kind,
                "status": a.status.code(),
                "exposure": a.exposure.code(),
                "public_key": a.public_key.as_deref().map(hex),
                "public_key_encoding": a.public_key.as_deref().map(key_encoding),
                "receive_count": a.received,
                "spend_count": a.spent,
                "funded_output_count": a.funded_outputs,
                "received_msat": msat(a.received_msat),
                "funded_msat": msat(a.funded_msat),
                "first_seen_at": a.first_seen,
                "last_seen_at": a.last_seen,
                "wallets": a.wallets.iter().map(|id| json!({
                    "id": id,
                    "label": wallets.get(id),
                })).collect::<Vec<_>>(),
                "outputs": a.outputs,
            })
        })
        .collect();
    json!({
        "schema_version": SCHEMA_VERSION,
        "options": {"taproot_exposed": options.taproot_exposed},
        "summary": {
            "state": state,
            "address_count": assessed.len(),
            "in_danger_count": count(Status::InDanger),
            "reused_funded_count": count(Status::ReusedFunded),
            "reused_count": count(Status::Reused),
            "clean_count": count(Status::Clean),
            "exposed_key_count": exposed_keys,
            "funded_msat": msat(funded),
            "in_danger_msat": msat(exposed_funded),
            "reused_funded_msat": msat(reused_funded),
            "in_danger_spent_count": by_spend,
            "in_danger_spent_msat": msat(by_spend_msat),
            "in_danger_on_receive_count": on_receive,
            "in_danger_on_receive_msat": msat(on_receive_msat),
            "clean_funded_count": clean_funded,
            "clean_funded_msat": msat(clean_funded_msat),
            "script_type_counts": types,
        },
        "coverage": {
            "local_only": true,
            "egress": "none",
            "transactions": c.transactions,
            "transactions_with_graph": c.with_graph,
            "transactions_without_graph": c.without_graph,
            "transactions_without_ownership": c.without_ownership,
            "transactions_retracted": c.retracted,
            "transactions_other_chain": c.other_chain,
            "transactions_custodial": c.custodial,
            "transactions_unreadable": c.unreadable,
            "inventory_outputs": c.inventory_outputs,
            "inventory_unreadable": c.inventory_unreadable,
            "transactions_replaced": c.replaced,
            "amount_conflicts": amount_conflicts,
            "complete": c.without_graph == 0
                && c.without_ownership == 0
                && c.unreadable == 0
                && c.inventory_unreadable == 0
                && amount_conflicts == 0,
        },
        "addresses": addresses,
    })
}

#[cfg(test)]
mod tests;
