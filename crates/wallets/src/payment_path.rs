//! Collects the evidence of a source-of-funds proof: the book's own
//! transactions that lead to one deposit, and the blocks they are in.
//!
//! [`plan`] only reads the book. [`gather`] asks the Electrum servers these
//! wallets last synced from, on the user's explicit export. Such a server
//! has seen the same transactions before; new to it is that they are asked
//! for together. It also hands out the block headers around them. No server
//! hears of a transaction or an address of a wallet that syncs elsewhere.
//!
//! The path only goes back through payments the user made: what someone else
//! paid them is where it begins, even if the book knows an earlier part of
//! those coins' history.
//!
//! Pairings in the book carry the path over steps it does not hold, as when
//! a wallet is missing. [`gather`] first looks for those steps in the
//! blockchain. Only a link it cannot find there counts as stated.
use crate::{bdk_state, database_error, freshness, sync::resolve_backend};
use bitcoin::{
    consensus::encode::{deserialize_hex, serialize},
    hashes::Hash as _,
    Transaction, Txid,
};
use kassiber_chain::{genesis, Backend, ElectrumClient};
use kassiber_envelope::AppError;
use kassiber_net::{Consent, Gate};
use kassiber_setup::backends::Config;
use kassiber_store::rusqlite::{params, Connection};
use kassiber_verify::{
    chain::{branch, double_sha, funds, nodes, Block, Step, GROUP, MAINNET},
    proof::{deadline, hex, Chain, Programs, PROGRAMS},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

mod held;
#[cfg(test)]
mod held_tests;
mod history;
pub use held::{held, Held, Holding, Signer, SIGNERS};
pub use history::{history, HistoryReview, SigningGroup, WalletProof};

type Result<T> = std::result::Result<T, AppError>;
type Hash = [u8; 32];

/// More steps than the largest proof holds. Nothing is fetched for them.
const LIMIT: usize = 64;
/// How far to look for the steps of a missing wallet.
const BRIDGE_DEPTH: usize = 4;
const BRIDGE_FETCHES: usize = 40;
const PATIENCE: Duration = Duration::from_secs(90);

fn refused(message: &str) -> AppError {
    AppError::new("proof_input_refused", message)
}

fn mismatch() -> AppError {
    AppError::new(
        "proof_input_refused",
        "The server's answer does not match this payment path",
    )
}

/// Check a local transaction before following any of its inputs or asking
/// the wallet's server about them. Server replies have the same check.
fn check_stored(txid: Txid, tx: &Transaction) -> Result<()> {
    if tx.compute_txid() != txid {
        return Err(refused(
            "Stored transaction bytes do not match this payment path",
        ));
    }
    Ok(())
}

#[derive(Clone, Default, PartialEq)]
struct Known {
    raw: Option<Transaction>,
    height: Option<u32>,
    /// Unix time of its block, where a wallet's own history has it.
    time: Option<u32>,
    /// Name of the server a wallet with this transaction last synced from.
    server: Option<String>,
    /// A wallet of the book paid it, so it spends the user's own coins.
    paid: bool,
    /// The server that wallet last synced from.
    payer: Option<String>,
}

/// What the book knows about a deposit and the transactions before it. Equal
/// plans lead to the same proof.
#[derive(Clone, PartialEq)]
pub struct Plan {
    known: HashMap<Txid, Known>,
    /// Pairings of the book: a transaction and the ones it follows.
    paired: HashMap<Txid, BTreeSet<Txid>>,
    servers: BTreeMap<String, Value>,
    network: String,
    deposit: Txid,
    /// Millisatoshis the book recorded, with and without the network fee.
    amounts: [i64; 2],
}

/// Everything a proof of this path needs, ready for the prover.
pub struct Evidence {
    pub private: Vec<u8>,
    pub chain: Chain,
    /// The deposit's id in wire order, and its output.
    pub deposit: String,
    pub vout: u32,
    pub sats: u64,
    pub transactions: usize,
    /// Transactions the path begins with.
    pub origins: usize,
    /// Links the blockchain does not show.
    pub stated: usize,
    /// Inputs that nothing on the path explains.
    pub open: usize,
    /// Unix time of the oldest block.
    pub since: u32,
    /// Present only on a wallet history request. Derived again by the guest.
    pub wallet_evidence: Option<kassiber_verify::proof::WalletEvidence>,
}

impl Evidence {
    /// The deposit's id as explorers and wallets write it.
    pub fn deposit_id(&self) -> String {
        let pairs = self.deposit.as_bytes().chunks(2).rev();
        pairs.flatten().map(|digit| char::from(*digit)).collect()
    }
}

/// Reads the book. `row` is the deposit's transaction in `profile`.
pub fn plan(conn: &Connection, backends: &Config, profile: &str, row: &str) -> Result<Plan> {
    // Pairings come from the journals, and a removed one stays there until
    // they are processed again.
    let current: bool = conn
        .query_row(
            "SELECT journal_input_version=last_processed_input_version FROM profiles WHERE id=?1",
            params![profile],
            |r| Ok(r.get::<_, Option<bool>>(0)?.unwrap_or(false)),
        )
        .map_err(database_error)?;
    if !current {
        return Err(refused("The journals of this book are not up to date")
            .with_hint("Process the journals, then export again."));
    }
    let mut statement = conn
        .prepare(
            "SELECT t.id,t.external_id,t.raw_json,t.amount,t.fee,w.id,w.kind,w.config_json,
                    t.direction='outbound'
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
             WHERE t.profile_id=?1 AND t.asset='BTC' AND t.external_id_kind='txid'
               AND t.excluded=0",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                (r.get::<_, i64>(3)?, r.get::<_, Option<i64>>(4)?),
                (r.get::<_, String>(5)?, r.get::<_, String>(6)?),
                (r.get::<_, String>(7)?, r.get::<_, bool>(8)?),
            ))
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut known: HashMap<Txid, Known> = HashMap::new();
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut servers = BTreeMap::new();
    let mut networks = BTreeSet::new();
    let mut deposit = None;
    let mut ids: HashMap<String, Txid> = HashMap::new();
    for (id, external, raw, (amount, fee), (wallet, kind), (config, paid)) in rows {
        let raw: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}")).unwrap_or_default();
        let settings: Value = serde_json::from_str(&config).unwrap_or_default();
        let Ok((chain, network)) = kassiber_custody::evidence::scope(&json!({
            "wallet_kind": kind, "asset": "BTC", "config_json": settings,
            "raw_json": {"chain": raw["chain"], "network": raw["network"]}
        })) else {
            continue;
        };
        let Some(txid) = external.parse::<Txid>().ok().filter(|_| chain == "bitcoin") else {
            continue;
        };
        networks.insert(network.clone());
        if id == row {
            let fee = fee.unwrap_or(0);
            deposit = Some((txid, [amount, amount.saturating_sub(fee)]));
        }
        ids.insert(id, txid);
        let entry = known.entry(txid).or_default();
        for text in [
            &raw["raw_hex"],
            &raw["hex"],
            &raw["tx"]["raw_hex"],
            &raw["tx"]["hex"],
        ] {
            let decoded = text.as_str().and_then(|text| deserialize_hex(text).ok());
            entry.raw = entry.raw.take().or(decoded);
        }
        let height = raw["status"]["block_height"].as_u64();
        entry.height = entry.height.or(height.and_then(|h| u32::try_from(h).ok()));
        let name = names.entry(wallet.clone()).or_insert_with(|| {
            let name = freshness::sources::onchain_backend_selection(&kind, &config)?;
            let backend = resolve_backend(conn, backends, &name).ok()?;
            let bitcoin = backend["chain"].as_str().unwrap_or("bitcoin") == "bitcoin";
            if backend["kind"] != "electrum"
                || !bitcoin
                || kassiber_custody::evidence::network("bitcoin", &backend["network"]).ok()?
                    != network
            {
                return None;
            }
            let name = backend["name"].as_str()?.to_owned();
            // A server chosen since the last sync has never seen this wallet.
            if !crate::transaction_bytes::synced_from(conn, &wallet, &name, &network) {
                return None;
            }
            servers.insert(name.clone(), backend);
            Some(name)
        });
        entry.server = entry.server.take().or_else(|| name.clone());
        if paid {
            entry.paid = true;
            entry.payer = entry.payer.take().or_else(|| name.clone());
        }
    }
    let Some((deposit, amounts)) = deposit else {
        return Err(refused(
            "This payment has no Bitcoin transaction that a proof could follow",
        ));
    };
    if servers.is_empty() {
        return Err(refused(
            "A source-of-funds proof needs a wallet that last synced from an Electrum server",
        )
        .with_hint("Sync the wallet, then export again."));
    }
    let network = networks.pop_first().ok_or_else(mismatch)?;
    let binding = crate::network::binding(conn, profile)?;
    if !networks.is_empty()
        || binding.as_ref().is_some_and(|(book, _)| book != &network)
        || network == "regtest"
            && binding
                .as_ref()
                .and_then(|(_, id)| id.as_deref())
                .is_none_or(str::is_empty)
    {
        return Err(refused(
            "The payment path must use one Bitcoin network in this book",
        ));
    }
    observed(conn, profile, &network, &mut known)?;
    let paired = pairings(conn, profile, &ids)?;
    Ok(Plan {
        known,
        paired,
        servers,
        network,
        deposit,
        amounts,
    })
}

/// What the book says follows what: transfers and conversions of the current
/// journals, paired by hand or not, and links reviewed for a source of funds.
/// Entries without a Bitcoin transaction, as on Lightning or an exchange,
/// only pass the path on.
fn pairings(
    conn: &Connection,
    profile: &str,
    ids: &HashMap<String, Txid>,
) -> Result<HashMap<Txid, BTreeSet<Txid>>> {
    let mut statement = conn
        .prepare(
            "SELECT out_transaction_id,in_transaction_id FROM journal_custody_projection_relations
             WHERE profile_id=?1 AND relation_kind IN ('move','conversion')
               AND out_transaction_id IS NOT NULL AND in_transaction_id IS NOT NULL
             UNION SELECT from_transaction_id,to_transaction_id FROM source_funds_links
             WHERE profile_id=?1 AND state='reviewed' AND from_transaction_id IS NOT NULL
               AND to_transaction_id IS NOT NULL",
        )
        .map_err(database_error)?;
    let links = statement
        .query_map(params![profile], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut before: HashMap<&str, Vec<&str>> = HashMap::new();
    for (from, to) in &links {
        before.entry(to).or_default().push(from);
    }
    let mut paired: HashMap<Txid, BTreeSet<Txid>> = HashMap::new();
    for (row, txid) in ids {
        let mut waiting = before.get(row.as_str()).cloned().unwrap_or_default();
        let mut seen: BTreeSet<&str> = waiting.iter().copied().collect();
        while let Some(from) = waiting.pop() {
            match ids.get(from) {
                Some(other) if other != txid => {
                    paired.entry(*txid).or_default().insert(*other);
                }
                Some(_) => {}
                None => waiting.extend(
                    before
                        .get(from)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|next| seen.insert(next)),
                ),
            }
        }
    }
    Ok(paired)
}

/// Full transactions and their heights from the wallets' stored history.
fn observed(
    conn: &Connection,
    profile: &str,
    network: &str,
    known: &mut HashMap<Txid, Known>,
) -> Result<()> {
    let mut statement = conn
        .prepare(
            "SELECT state_json FROM chain_observer_instances
             WHERE profile_id=?1 AND observer_kind='bdk' AND state_version=1 AND chain='bitcoin' AND network=?2",
        )
        .map_err(database_error)?;
    let states = statement
        .query_map(params![profile, network], |r| r.get::<_, String>(0))
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    for state in states {
        let Ok(state) = serde_json::from_str::<Value>(&state) else {
            continue;
        };
        let Ok(changes) = bdk_state::decode(&state["bdk_changeset"]) else {
            continue;
        };
        for tx in &changes.tx_graph.txs {
            if let Some(entry) = known.get_mut(&tx.compute_txid()) {
                entry.raw.get_or_insert_with(|| (**tx).clone());
            }
        }
        for (anchor, txid) in &changes.tx_graph.anchors {
            if let Some(entry) = known.get_mut(txid) {
                entry.height = Some(anchor.block_id.height);
                entry.time = u32::try_from(anchor.confirmation_time).ok();
            }
        }
    }
    Ok(())
}

/// Puts one question to a server. Tests answer it themselves.
type Ask<'a> = Box<dyn FnMut(&str, Value) -> Result<Value> + 'a>;

fn electrum(backend: &Value, gate: &Gate, deadline: Instant) -> Result<Ask<'static>> {
    let backend = Backend::new(backend, true)?;
    let consent = Consent::narrowly_scoped(backend.request());
    let mut client = ElectrumClient::connect(backend, gate, Some(consent), deadline)?;
    Ok(Box::new(move |method, params| {
        client.call(method, Some(&params), deadline)
    }))
}

/// One server, and the block hashes it already gave us.
struct Server<'a> {
    ask: Ask<'a>,
    groups: BTreeMap<u32, Vec<Hash>>,
}

impl<'a> Server<'a> {
    /// Asks for nothing before the server shows it serves this network.
    fn new(mut ask: Ask<'a>, network: &str) -> Result<Self> {
        let expected = genesis::hash("bitcoin", network).ok_or_else(mismatch)?;
        let first = ask("blockchain.block.header", json!([0]))?;
        let first = first.as_str().and_then(genesis::bitcoin_header_hash);
        if first.as_deref() != Some(expected) {
            return Err(mismatch());
        }
        Ok(Self {
            ask,
            groups: BTreeMap::new(),
        })
    }

    fn transaction(&mut self, txid: Txid) -> Result<Transaction> {
        let hex = (self.ask)("blockchain.transaction.get", json!([txid.to_string()]))?;
        hex.as_str()
            .and_then(|hex| deserialize_hex::<Transaction>(hex).ok())
            .filter(|tx| tx.compute_txid() == txid)
            .ok_or_else(mismatch)
    }

    /// The height of a transaction, from the server's own count of its
    /// confirmations. Not every server has one.
    fn counted(&mut self, txid: Txid) -> Option<u32> {
        let answer = (self.ask)(
            "blockchain.transaction.get",
            json!([txid.to_string(), true]),
        );
        let count = answer.ok()?["confirmations"].as_u64().filter(|n| *n > 0)?;
        let tip = (self.ask)("blockchain.headers.subscribe", json!([])).ok()?;
        let height = (tip["height"].as_u64()? + 1).checked_sub(count)?;
        u32::try_from(height).ok()
    }

    /// The height of a transaction, from the history of `script`, one of the
    /// user's own addresses in it.
    fn height(&mut self, txid: Txid, script: &[u8]) -> Option<u32> {
        let script = crate::scan::script_hash_bytes(script);
        let history = (self.ask)("blockchain.scripthash.get_history", json!([script])).ok()?;
        let id = txid.to_string();
        let mut entries = history.as_array()?.iter();
        let found = entries.find(|entry| entry["tx_hash"] == id.as_str())?;
        let height = found["height"].as_u64().filter(|height| *height > 0)?;
        u32::try_from(height).ok()
    }

    /// The height of a step that `next` follows. Of its addresses only the one
    /// whose coin the path takes is the user's.
    fn step_height(&mut self, step: &Transaction, next: &Transaction) -> Option<u32> {
        let txid = step.compute_txid();
        let coins = next.input.iter().map(|input| input.previous_output);
        let coin = coins.into_iter().find(|coin| coin.txid == txid)?;
        let script = &step.output.get(coin.vout as usize)?.script_pubkey;
        self.counted(txid)
            .or_else(|| self.height(txid, script.as_bytes()))
    }

    /// Looks for transactions that lead from `parent` to `child` through
    /// wallets the book does not hold. Returns them, oldest first, with their
    /// heights. `known` transactions belong to other wallets, so this server
    /// is not asked about them.
    fn bridge(
        &mut self,
        parent: Txid,
        child: &Transaction,
        known: &HashMap<Txid, Known>,
    ) -> Result<Vec<(Transaction, u32)>> {
        let mut routes: Vec<Vec<Transaction>> = vec![vec![]];
        let mut fetched = 0;
        let mut seen = BTreeSet::new();
        for _ in 0..BRIDGE_DEPTH {
            let mut longer = Vec::new();
            for route in routes {
                let last = route.last().unwrap_or(child);
                let before: BTreeSet<Txid> =
                    last.input.iter().map(|i| i.previous_output.txid).collect();
                if before.contains(&parent) {
                    // Without its block a step proves nothing.
                    let steps: Option<Vec<_>> = (0..route.len())
                        .rev()
                        .map(|n| {
                            let next = n.checked_sub(1).map_or(child, |n| &route[n]);
                            let height = self.step_height(&route[n], next)?;
                            Some((route[n].clone(), height))
                        })
                        .collect();
                    return Ok(steps.unwrap_or_default());
                }
                for txid in before {
                    if fetched == BRIDGE_FETCHES
                        || known.contains_key(&txid)
                        || txid == Txid::all_zeros()
                        || !seen.insert(txid)
                    {
                        continue;
                    }
                    fetched += 1;
                    let tx = self.transaction(txid)?;
                    longer.push(route.iter().cloned().chain([tx]).collect());
                }
            }
            routes = longer;
        }
        Ok(vec![])
    }

    /// Hashes of the 2,048 blocks from `start` on. A test network may end
    /// inside them; the missing ones stay zero.
    fn group(&mut self, start: u32) -> Result<Vec<Hash>> {
        if let Some(group) = self.groups.get(&start) {
            return Ok(group.clone());
        }
        let mut group: Vec<Hash> = Vec::with_capacity(GROUP);
        while group.len() < GROUP {
            let next = start + group.len() as u32;
            let count = (GROUP - group.len()).min(2016);
            let answer = (self.ask)("blockchain.block.headers", json!([next, count]))?;
            let joined: String = match answer["headers"].as_array() {
                Some(headers) => headers.iter().filter_map(Value::as_str).collect(),
                None => answer["hex"].as_str().ok_or_else(mismatch)?.to_owned(),
            };
            let (headers, []) = joined.as_bytes().as_chunks::<160>() else {
                return Err(mismatch());
            };
            if headers.is_empty() || headers.len() > count {
                break;
            }
            for header in headers {
                group.push(double_sha(&unhex(header).ok_or_else(mismatch)?));
            }
        }
        group.resize(GROUP, [0; 32]);
        self.groups.insert(start, group.clone());
        Ok(group)
    }

    fn block(&mut self, txid: Txid, height: u32) -> Result<Block> {
        let header = (self.ask)("blockchain.block.header", json!([height]))?;
        let header = header
            .as_str()
            .and_then(|header| unhex(header.as_bytes()))
            .filter(|header| header.len() == 80)
            .ok_or_else(mismatch)?;
        let proof = (self.ask)(
            "blockchain.transaction.get_merkle",
            json!([txid.to_string(), height]),
        )?;
        let merkle: Option<Vec<Hash>> = proof["merkle"]
            .as_array()
            .ok_or_else(mismatch)?
            .iter()
            .map(|node| {
                let mut node: Hash = unhex(node.as_str()?.as_bytes())?.try_into().ok()?;
                node.reverse();
                Some(node)
            })
            .collect();
        let position = proof["pos"].as_u64().and_then(|p| u32::try_from(p).ok());
        let block = Block {
            header,
            position: position.ok_or_else(mismatch)?,
            merkle: merkle.ok_or_else(mismatch)?,
            listed: None,
        };
        // Repeat the program's own check: a wrong answer ends here, not
        // after the proof was started.
        let mut node: Hash = *txid.as_byte_array();
        let mut at = block.position;
        for sibling in &block.merkle {
            node = double_sha(&if at & 1 == 0 {
                [node, *sibling].concat()
            } else {
                [*sibling, node].concat()
            });
            at >>= 1;
        }
        if at != 0 || block.header[36..68] != node {
            return Err(mismatch());
        }
        Ok(block)
    }
}

fn unhex(text: &[u8]) -> Option<Vec<u8>> {
    let (pairs, []) = text.as_chunks::<2>() else {
        return None;
    };
    pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// The bytes a transaction id is the hash of: without the witness.
fn stripped(tx: &Transaction) -> Vec<u8> {
    let mut tx = tx.clone();
    for input in &mut tx.input {
        input.witness.clear();
    }
    serialize(&tx)
}

/// The servers asked so far. Each transaction is only asked for where its own
/// wallet syncs.
struct Servers<'a> {
    configured: BTreeMap<String, Value>,
    open: BTreeMap<String, Server<'a>>,
    network: String,
    connect: &'a dyn Fn(&Value) -> Result<Ask<'a>>,
}

impl<'a> Servers<'a> {
    /// No other server may stand in: it would learn of a wallet it never saw.
    fn of(&mut self, name: Option<&str>) -> Result<&mut Server<'a>> {
        let name = name
            .ok_or_else(|| {
                refused("A transaction on this path belongs to a wallet that has not synced with a server yet")
            })?
            .to_owned();
        if !self.open.contains_key(&name) {
            let backend = self.configured.get(&name).ok_or_else(mismatch)?;
            let server = Server::new((self.connect)(backend)?, &self.network)?;
            self.open.insert(name.clone(), server);
        }
        self.open.get_mut(&name).ok_or_else(mismatch)
    }
}

/// Follows the deposit back through the book and fetches what is missing.
/// No question is asked once `stop` holds. The caller has already checked
/// each supplied signature, before asking a wallet server anything.
pub fn gather(
    plan: Plan,
    wallets: Option<&WalletProof>,
    gate: &Gate,
    stop: &dyn Fn() -> bool,
) -> Result<Evidence> {
    let deadline = Instant::now() + PATIENCE;
    collect(plan, wallets, &|backend| {
        let mut ask = electrum(backend, gate, deadline)?;
        Ok(Box::new(move |method: &str, params: Value| {
            if stop() {
                return Err(AppError::new("proof_stopped", "The proof was stopped"));
            }
            ask(method, params)
        }))
    })
}

fn collect<'a>(
    plan: Plan,
    wallets: Option<&WalletProof>,
    connect: &'a dyn Fn(&Value) -> Result<Ask<'a>>,
) -> Result<Evidence> {
    let Plan {
        mut known,
        paired,
        servers,
        network,
        deposit,
        amounts,
    } = plan;
    let mut servers = Servers {
        configured: servers,
        open: BTreeMap::new(),
        network: network.clone(),
        connect,
    };

    // The transactions first, from the deposit back.
    let mut path: Vec<Found> = Vec::new();
    let mut waiting = vec![deposit];
    let mut seen = BTreeSet::from([deposit]);
    while let Some(txid) = waiting.pop() {
        if path.len() == LIMIT {
            return Err(refused(
                "This payment path has too many transactions for one proof",
            ));
        }
        let entry = known.get_mut(&txid).ok_or_else(mismatch)?;
        let (own, paid) = (entry.server.clone(), entry.paid);
        let tx = match entry.raw.take() {
            Some(tx) => {
                check_stored(txid, &tx)?;
                tx
            }
            None => servers.of(own.as_deref())?.transaction(txid)?,
        };
        let spent: BTreeSet<Txid> = tx.input.iter().map(|i| i.previous_output.txid).collect();
        let mut before: Vec<Txid> = spent
            .iter()
            .copied()
            .filter(|from| paid && known.contains_key(from))
            .collect();
        let mut stated = Vec::new();
        for from in paired.get(&txid).into_iter().flatten() {
            if spent.contains(from) {
                continue;
            }
            // The payment's own server already knows what it spends.
            let steps = match &own {
                Some(own) => servers.of(Some(own))?.bridge(*from, &tx, &known)?,
                None => vec![],
            };
            let Some(last) = steps.last().map(|(tx, _)| tx.compute_txid()) else {
                stated.push(*from);
                before.push(*from);
                continue;
            };
            // The missing steps are in the blockchain: the path takes them.
            for (step, height) in steps {
                let entry = known.entry(step.compute_txid()).or_default();
                entry.raw.get_or_insert(step);
                entry.height = Some(height);
                entry.server = own.clone();
                entry.paid = true;
            }
            before.push(last);
        }
        let origin = before.is_empty();
        waiting.extend(before.into_iter().filter(|from| seen.insert(*from)));
        path.push(Found {
            txid,
            tx,
            origin,
            stated,
        });
    }
    if path[0].origin {
        return Err(refused(
            "No earlier transaction of this book leads to this payment",
        ));
    }
    let (vout, sats) = output(&path[0].tx, amounts)?;

    // Then the block of each one.
    let mainnet = network == "main";
    let mut blocks: Vec<(u32, Block, Option<Vec<Hash>>)> = Vec::new();
    let approved = Programs(PROGRAMS).chain("mainnet");
    for Found { txid, .. } in &path {
        let entry = &known[txid];
        // Imported entries have no height. The server knows it.
        let mut height = entry.height;
        if height.is_none() {
            height = servers.of(entry.server.as_deref())?.counted(*txid);
        }
        for (payer, script) in own_coins(&path, &known, *txid) {
            if height.is_none() {
                height = servers.of(Some(payer))?.height(*txid, script);
            }
        }
        let height = height.ok_or_else(|| {
            refused("The server does not show a transaction on this path as confirmed").with_hint(
                "Wait for a confirmation, sync the wallet and export again. Some servers do not tell.",
            )
        })?;
        let server = servers.of(entry.server.as_deref())?;
        let block = server.block(*txid, height)?;
        let listed = !mainnet || approved.as_ref().is_some_and(|list| height < list.blocks);
        let start = height - height % GROUP as u32;
        let group = listed.then(|| server.group(start)).transpose()?;
        blocks.push((height, block, group));
    }
    let list = if mainnet {
        MAINNET.to_vec()
    } else {
        test_list(&blocks)?
    };
    let chain = if mainnet {
        approved.ok_or_else(mismatch)?
    } else {
        Chain {
            network,
            blocks: (list.len() / 32 * GROUP) as u32,
            root: hex(&root(&list)?),
            target: "00".repeat(32),
        }
    };
    let stated = path.iter().map(|found| found.stated.len()).sum();
    let transactions = path.len();
    let origins = path.iter().filter(|found| found.origin).count();
    let on_path: BTreeSet<Txid> = path.iter().map(|found| found.txid).collect();
    let open = path
        .iter()
        .filter(|found| !found.origin && found.stated.is_empty())
        .flat_map(|found| &found.tx.input)
        .filter(|input| !on_path.contains(&input.previous_output.txid))
        .count();
    let time = |block: &Block| {
        let time = block.header[68..72].try_into().unwrap_or_default();
        u32::from_le_bytes(time)
    };
    let times = blocks.iter().map(|(_, block, _)| time(block));
    let since = times.min().unwrap_or(0);
    if let Some(WalletProof::Held(Holding { signed, .. })) = wallets {
        let mut begun = path.iter().zip(&blocks).filter(|(found, _)| found.origin);
        let before = signed.before.as_deref().map(deadline).transpose();
        let before = before.map_err(refused)?.unwrap_or(u32::MAX);
        if stated > 0 || open > 0 || begun.any(|(_, (_, block, _))| time(block) >= before) {
            return Err(refused(
                "The blockchain does not show that these wallets held every coin by then",
            ));
        }
    }
    let mut steps = Vec::new();
    for (found, (height, mut block, group)) in path.into_iter().zip(blocks) {
        if let Some(group) = group {
            block.list(height, group, &list).map_err(refused)?;
        }
        steps.push(found.step(block));
    }
    // The deposit was found first and comes last.
    steps.rotate_left(1);
    let (private, wallet_evidence) = match wallets {
        Some(WalletProof::History { history, .. }) => {
            let (bytes, evidence) =
                kassiber_verify::chain::continuity(steps, history).map_err(refused)?;
            (bytes, Some(evidence))
        }
        Some(WalletProof::Held(holding)) => {
            (funds(steps, Some(&holding.owners)).map_err(refused)?, None)
        }
        None => (funds(steps, None).map_err(refused)?, None),
    };
    Ok(Evidence {
        private,
        wallet_evidence,
        chain,
        deposit: hex(deposit.as_byte_array()),
        vout,
        sats,
        transactions,
        origins,
        stated,
        open,
        since,
    })
}

/// One transaction of the path.
struct Found {
    txid: Txid,
    tx: Transaction,
    origin: bool,
    stated: Vec<Txid>,
}

impl Found {
    fn step(self, block: Block) -> Step {
        Step {
            raw: stripped(&self.tx),
            origin: self.origin,
            stated: self.stated.iter().map(|id| *id.as_byte_array()).collect(),
            block,
        }
    }
}

/// The coins that came with `txid` or went into it and that a wallet of the
/// book spent: its own addresses, each with the server that knows it.
fn own_coins<'a>(
    path: &'a [Found],
    known: &'a HashMap<Txid, Known>,
    txid: Txid,
) -> Vec<(&'a str, &'a [u8])> {
    let mut coins = Vec::new();
    for spender in path {
        let Some(payer) = known[&spender.txid].payer.as_deref() else {
            continue;
        };
        for input in &spender.tx.input {
            let coin = input.previous_output;
            if spender.txid != txid && coin.txid != txid {
                continue;
            }
            let from = path.iter().find(|found| found.txid == coin.txid);
            if let Some(output) = from.and_then(|from| from.tx.output.get(coin.vout as usize)) {
                coins.push((payer, output.script_pubkey.as_bytes()));
            }
        }
    }
    coins
}

fn root(list: &[u8]) -> Result<Hash> {
    Ok(branch(nodes(list), 0).map_err(refused)?.1)
}

/// The recipient's output: the one that pays exactly the recorded amount.
fn output(tx: &Transaction, amounts: [i64; 2]) -> Result<(u32, u64)> {
    let fits = |sats: u64| {
        i64::try_from(sats)
            .ok()
            .and_then(|sats| sats.checked_mul(1000))
            .is_some_and(|msat| amounts.contains(&msat))
    };
    let mut found = tx
        .output
        .iter()
        .enumerate()
        .filter(|(_, output)| fits(output.value.to_sat()));
    match (found.next(), found.next()) {
        (Some((index, output)), None) => Ok((index as u32, output.value.to_sat())),
        _ => Err(refused(
            "The recorded amount does not name one output of this transaction",
        )),
    }
}

/// A test network has no list anyone vouches for. Its groups form one here,
/// and the proof says which network it is about.
fn test_list(blocks: &[(u32, Block, Option<Vec<Hash>>)]) -> Result<Vec<u8>> {
    let mut roots: BTreeMap<usize, Hash> = BTreeMap::new();
    for (height, _, group) in blocks {
        let group = group.clone().ok_or_else(mismatch)?;
        roots.insert(
            *height as usize / GROUP,
            branch(group, 0).map_err(refused)?.1,
        );
    }
    let last = roots.keys().next_back().copied().unwrap_or(0);
    Ok((0..=last)
        .flat_map(|index| roots.get(&index).copied().unwrap_or([0; 32]))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitcoin::{
        absolute, constants::genesis_block, transaction, Amount, Network, OutPoint, ScriptBuf,
        Sequence, TxIn, TxOut, Witness,
    };
    use std::{cell::RefCell, rc::Rc};

    /// The time of the first made-up block.
    const FIRST: u32 = 1_700_000_000;

    fn pay(from: &[(Txid, u32)], sats: &[u64]) -> Transaction {
        Transaction {
            version: transaction::Version::TWO,
            lock_time: absolute::LockTime::ZERO,
            input: from
                .iter()
                .map(|(txid, vout)| TxIn {
                    previous_output: OutPoint::new(*txid, *vout),
                    script_sig: ScriptBuf::new(),
                    sequence: Sequence::MAX,
                    witness: Witness::from_slice(&[[7u8; 70]]),
                })
                .collect(),
            output: sats
                .iter()
                .map(|sats| TxOut {
                    value: Amount::from_sat(*sats),
                    script_pubkey: ScriptBuf::from_bytes(sats.to_le_bytes().to_vec()),
                })
                .collect(),
        }
    }

    /// Coins the book knows nothing about, straight from a miner.
    pub(super) fn mined(n: u64) -> Transaction {
        pay(&[(Txid::all_zeros(), 0)], &[n])
    }

    fn elsewhere(n: u64) -> (Txid, u32) {
        (mined(n).compute_txid(), 0)
    }

    /// A regtest server with one transaction per block, a second apart from
    /// `start` on, and what it was asked.
    /// Not every server `counts` confirmations.
    pub(super) fn server(
        txs: &[Transaction],
        counts: bool,
        start: u32,
    ) -> (Ask<'static>, Rc<RefCell<Vec<String>>>) {
        let txs = txs.to_vec();
        let mut headers = vec![serialize(&genesis_block(Network::Regtest).header)];
        for (n, tx) in txs.iter().enumerate() {
            let mut header = headers[n].clone();
            header[4..36].copy_from_slice(&double_sha(&headers[n]));
            header[36..68].copy_from_slice(tx.compute_txid().as_byte_array());
            header[68..72].copy_from_slice(&(start + n as u32).to_le_bytes());
            headers.push(header);
        }
        let asked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&asked);
        let ask = move |method: &str, params: Value| {
            log.borrow_mut().push(format!("{method} {params}"));
            let find = |id: &Value| {
                let found = txs
                    .iter()
                    .position(|tx| tx.compute_txid().to_string() == *id);
                found.ok_or_else(mismatch)
            };
            Ok(match method {
                "blockchain.block.header" => {
                    json!(hex(&headers[params[0].as_u64().unwrap() as usize]))
                }
                "blockchain.block.headers" => {
                    let start = params[0].as_u64().unwrap() as usize;
                    json!({"hex": headers.iter().skip(start).map(|h| hex(h)).collect::<String>()})
                }
                "blockchain.transaction.get" if params[1] == true => {
                    if !counts {
                        return Err(mismatch());
                    }
                    json!({"confirmations": txs.len() - find(&params[0])?})
                }
                "blockchain.headers.subscribe" => json!({"height": txs.len()}),
                "blockchain.transaction.get" => {
                    let mined = [mined(1), mined(2)];
                    let found = txs
                        .iter()
                        .chain(&mined)
                        .find(|tx| tx.compute_txid().to_string() == params[0]);
                    json!(hex(&serialize(found.ok_or_else(mismatch)?)))
                }
                "blockchain.transaction.get_merkle" => {
                    find(&params[0])?;
                    json!({"pos": 0, "merkle": []})
                }
                "blockchain.scripthash.get_history" => json!(txs
                    .iter()
                    .enumerate()
                    .map(
                        |(n, tx)| json!({"tx_hash": tx.compute_txid().to_string(), "height": n + 1})
                    )
                    .collect::<Vec<_>>()),
                other => panic!("unexpected question {other}"),
            })
        };
        (Box::new(ask), asked)
    }

    pub(super) fn planned(own: &[&Transaction], paired: &[(&Transaction, &Transaction)]) -> Plan {
        let id = |tx: &Transaction| tx.compute_txid();
        let mut links: HashMap<Txid, BTreeSet<Txid>> = HashMap::new();
        for (from, to) in paired {
            links.entry(id(to)).or_default().insert(id(from));
        }
        let deposit = own.last().unwrap();
        let sats = deposit.output[0].value.to_sat() as i64;
        Plan {
            known: own
                .iter()
                .map(|tx| {
                    let entry = Known {
                        server: Some("own".into()),
                        paid: true,
                        payer: Some("own".into()),
                        ..Known::default()
                    };
                    (id(tx), entry)
                })
                .collect(),
            paired: links,
            servers: BTreeMap::from([("own".into(), json!({}))]),
            network: "regtest".into(),
            deposit: id(deposit),
            amounts: [sats * 1000, 0],
        }
    }

    fn run(plan: Plan, txs: &[Transaction]) -> (Result<Evidence>, Vec<String>) {
        run_with(plan, txs, true)
    }

    pub(super) fn run_with(
        plan: Plan,
        txs: &[Transaction],
        counts: bool,
    ) -> (Result<Evidence>, Vec<String>) {
        let (ask, asked) = server(txs, counts, FIRST);
        let ask = RefCell::new(Some(ask));
        let evidence = collect(plan, None, &|_| {
            Ok(ask.borrow_mut().take().expect("one connection"))
        });
        let asked = asked.borrow().clone();
        (evidence, asked)
    }

    #[test]
    fn the_steps_of_a_missing_wallet_are_found_in_the_blockchain() {
        let first = pay(&[elsewhere(1)], &[90, 5]);
        let lost = pay(&[(first.compute_txid(), 0)], &[80]);
        let again = pay(&[(lost.compute_txid(), 0), elsewhere(2)], &[70]);
        let deposit = pay(&[(again.compute_txid(), 0)], &[60, 9]);
        let txs = [first.clone(), lost, again.clone(), deposit.clone()];
        // Without the pairing the path starts at the gap.
        let own = [&first, &again, &deposit];
        let (short, _) = run(planned(&own, &[]), &txs);
        assert_eq!(short.unwrap().transactions, 2);
        let (whole, _) = run(planned(&own, &[(&first, &again)]), &txs);
        let whole = whole.unwrap();
        assert_eq!((whole.transactions, whole.stated), (4, 0));
        // The second coin of the regained wallet is no part of the path.
        assert_eq!((whole.origins, whole.open), (1, 1));
        assert_eq!((whole.vout, whole.sats), (0, 60));
        assert_eq!(whole.since, 1_700_000_000);
        assert_eq!(whole.chain.network, "regtest");
        assert_eq!(whole.deposit_id(), deposit.compute_txid().to_string());
    }

    #[test]
    fn a_pairing_the_blockchain_does_not_show_counts_as_stated() {
        let bought = pay(&[elsewhere(1)], &[90]);
        let returned = pay(&[elsewhere(2)], &[88]);
        let deposit = pay(&[(returned.compute_txid(), 0)], &[60]);
        let txs = [bought.clone(), returned.clone(), deposit.clone()];
        let own = [&bought, &returned, &deposit];
        let (evidence, asked) = run(planned(&own, &[(&bought, &returned)]), &txs);
        let evidence = evidence.unwrap();
        assert_eq!((evidence.transactions, evidence.stated), (3, 1));
        assert_eq!((evidence.origins, evidence.open), (1, 0));
        // The search stays small when it leads nowhere.
        let fetched = asked.iter().filter(|q| q.contains("transaction.get "));
        assert!(fetched.count() <= 3 + BRIDGE_FETCHES);
    }

    /// The user paid a shop in 2013, and the shop's coin came back to them
    /// later. The path starts there: the old coins were gone.
    #[test]
    fn a_path_starts_where_someone_else_paid() {
        let old = pay(&[elsewhere(1)], &[90, 5]);
        let returned = pay(&[(old.compute_txid(), 0)], &[80]);
        let deposit = pay(&[(returned.compute_txid(), 0)], &[60]);
        let txs = [old.clone(), returned.clone(), deposit.clone()];
        let mut plan = planned(&[&old, &returned, &deposit], &[]);
        let entry = plan.known.get_mut(&returned.compute_txid()).unwrap();
        (entry.paid, entry.payer) = (false, None);
        let (evidence, asked) = run(plan, &txs);
        let evidence = evidence.unwrap();
        assert_eq!((evidence.transactions, evidence.origins), (2, 1));
        assert_eq!(evidence.since, 1_700_000_001);
        let id = old.compute_txid().to_string();
        assert!(!asked.iter().any(|question| question.contains(&id)));
    }

    /// Two wallets, two servers: neither hears of the other's transactions
    /// or addresses, nor of anybody else's address.
    #[test]
    fn a_server_only_hears_of_its_own_wallet() {
        let first = pay(&[elsewhere(1)], &[90, 5]);
        let moved = pay(&[(first.compute_txid(), 0)], &[80, 7]);
        let lost = pay(&[(moved.compute_txid(), 1)], &[6]);
        let deposit = pay(
            &[(moved.compute_txid(), 0), (lost.compute_txid(), 0)],
            &[60, 9],
        );
        let txs = [first.clone(), moved.clone(), lost, deposit.clone()];
        let mut plan = planned(&[&first, &moved, &deposit], &[(&first, &deposit)]);
        plan.servers
            .insert("second".into(), json!({"second": true}));
        let entry = plan.known.get_mut(&deposit.compute_txid()).unwrap();
        (entry.server, entry.payer) = (Some("second".into()), Some("second".into()));
        let (one, heard_one) = server(&txs, false, FIRST);
        let (two, heard_two) = server(&txs, false, FIRST);
        let asks = RefCell::new([Some(one), Some(two)]);
        let evidence = collect(plan, None, &|backend| {
            let second = usize::from(backend["second"] == true);
            Ok(asks.borrow_mut()[second].take().expect("one connection"))
        });
        let evidence = evidence.unwrap();
        // The pairing leads through a transaction of the first wallet, where
        // the second one's server must not look. So it stays a statement.
        assert_eq!((evidence.transactions, evidence.stated), (3, 1));
        let script = |tx: &Transaction, vout: usize| {
            let script = tx.output[vout].script_pubkey.as_bytes();
            crate::scan::script_hash_bytes(script)
        };
        let told = |heard: &Rc<RefCell<Vec<String>>>, what: String| {
            heard
                .borrow()
                .iter()
                .any(|question| question.contains(&what))
        };
        let id = |tx: &Transaction| tx.compute_txid().to_string();
        assert!(!told(&heard_one, id(&deposit)) && !told(&heard_two, id(&moved)));
        assert!(!told(&heard_two, id(&first)));
        assert!(told(&heard_one, script(&first, 0)) && told(&heard_two, script(&moved, 0)));
        assert!(!told(&heard_one, script(&moved, 0)) && !told(&heard_two, script(&first, 0)));
        for (tx, vout) in [(&first, 1), (&moved, 1), (&deposit, 0), (&deposit, 1)] {
            for heard in [&heard_one, &heard_two] {
                assert!(!told(heard, script(tx, vout)));
            }
        }
    }

    /// A server that stops answering must not turn a real link into a claim.
    #[test]
    fn a_failing_server_ends_the_search() {
        let first = pay(&[elsewhere(1)], &[90]);
        let lost = pay(&[(first.compute_txid(), 0)], &[80]);
        let again = pay(&[(lost.compute_txid(), 0)], &[70]);
        let deposit = pay(&[(again.compute_txid(), 0)], &[60]);
        let plan = || planned(&[&first, &again, &deposit], &[(&first, &again)]);
        let gone = [first.clone(), again.clone(), deposit.clone()];
        assert!(run(plan(), &gone).0.is_err());
        // A server that counts no confirmations still knows the history of the
        // coins the path takes.
        let txs = [first.clone(), lost, again.clone(), deposit.clone()];
        let mut synced = plan();
        let entry = synced.known.get_mut(&first.compute_txid()).unwrap();
        entry.height = Some(1);
        let (evidence, _) = run_with(synced, &txs, false);
        let evidence = evidence.unwrap();
        assert_eq!((evidence.transactions, evidence.stated), (4, 0));
    }

    /// Which server may be asked and what the user paid come from the book.
    #[test]
    fn the_book_names_the_payments_and_the_server_each_wallet_last_used() {
        let folder = std::env::temp_dir().join(format!("kassiber-path-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let book = kassiber_store::Book::open_migrating(&folder, Default::default(), false);
        let book = book.unwrap();
        let conn = book.connection();
        let id = |n: u8| Txid::from_byte_array([n; 32]).to_string();
        conn.execute_batch(&format!(
            r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','W','2025');
            INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,tax_long_term_days,
              gains_algorithm,created_at,journal_input_version,last_processed_input_version)
              VALUES('p','w','P','EUR','at',365,'FIFO','2025',4,4);
            INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES
              ('one','electrum','bitcoin','main','ssl://one.example:1','{{}}','2025','2025'),
              ('two','electrum','bitcoin','main','ssl://two.example:1','{{}}','2025','2025');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
              ('synced','w','p','A','address','{{"addresses":["bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"],"chain":"bitcoin","network":"main","backend":"one","last_synced_at":"2025"}}','2025'),
              ('moved','w','p','B','address','{{"addresses":["bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu"],"chain":"bitcoin","network":"main","backend":"two","last_synced_at":"2025"}}','2025');
            INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,
              chain,network,last_seen_at) VALUES
              ('synced','w','p','one','electrum','bitcoin','main','2025'),
              ('moved','w','p','one','electrum','bitcoin','main','2025');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,
              fingerprint,occurred_at,direction,asset,amount,fee,created_at) VALUES
              ('got','w','p','synced','{}','txid','1','2025','inbound','BTC',9000,0,'2025'),
              ('paid','w','p','synced','{}','txid','2','2025','outbound','BTC',7000,1000,'2025'),
              ('moved','w','p','moved','{}','txid','3','2025','outbound','BTC',5000,0,'2025');"#,
            id(1),
            id(2),
            id(3),
        ))
        .unwrap();
        let backends = Config::load(&folder.join("none.env")).unwrap();
        let plan = || plan(conn, &backends, "p", "paid");
        let read = plan().unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(read.network, "main");
        assert_eq!(read.amounts, [7000, 6000]);
        let known = |n: u8| {
            let known = &read.known[&Txid::from_byte_array([n; 32])];
            (known.server.as_deref(), known.paid, known.payer.as_deref())
        };
        assert_eq!(known(1), (Some("one"), false, None));
        assert_eq!(known(2), (Some("one"), true, Some("one")));
        // This wallet has another server since its last sync. It never saw it.
        assert_eq!(known(3), (None, true, None));
        // Another read of the same book is the same plan, a changed one is not.
        assert!(plan().ok().as_ref() == Some(&read));
        let change = |sql: &str| conn.execute_batch(sql).unwrap();
        // A server name may survive a network correction. None of these
        // changes authorizes sending payment identifiers to a different chain.
        for (edit, restore) in [
            ("UPDATE wallet_utxo_refreshes SET network='test'", "UPDATE wallet_utxo_refreshes SET network='main'"),
            ("UPDATE backends SET network='test'", "UPDATE backends SET network='main'"),
            (r#"UPDATE transactions SET raw_json='{"network":"test"}' WHERE id='paid'"#,
             "UPDATE transactions SET raw_json='{}' WHERE id='paid'"),
            ("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
              VALUES('p','network','signet','{}','{}','test','2025')", "DELETE FROM book_network_bindings WHERE profile_id='p'"),
        ] {
            change(edit);
            assert_eq!(plan().err().unwrap().code, "proof_input_refused", "{edit}");
            change(restore);
            assert!(plan().ok().as_ref() == Some(&read));
        }
        change("UPDATE transactions SET direction='outbound' WHERE id='got'");
        assert!(plan().ok().as_ref() != Some(&read));
        change("UPDATE profiles SET journal_input_version=5");
        assert_eq!(plan().err().unwrap().code, "proof_input_refused");
        change(
            "UPDATE profiles SET last_processed_input_version=5; DELETE FROM wallet_utxo_refreshes",
        );
        assert_eq!(plan().err().unwrap().code, "proof_input_refused");
        drop(book);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn unrelated_stored_bytes_cannot_direct_a_payment_path_request() {
        let origin = pay(&[elsewhere(1)], &[90]);
        let deposit = pay(&[(origin.compute_txid(), 0)], &[60]);
        let mut plan = planned(&[&origin, &deposit], &[]);
        plan.known.get_mut(&plan.deposit).unwrap().raw = Some(origin);
        let error = collect(plan, None, &|_| panic!("unexpected network request"))
            .err()
            .unwrap();
        assert_eq!(error.code, "proof_input_refused");
    }

    /// Whatever a server gets wrong ends here, not after a long proof.
    #[test]
    fn a_wrong_answer_ends_the_export() {
        let first = pay(&[elsewhere(1)], &[90]);
        let deposit = pay(&[(first.compute_txid(), 0)], &[60]);
        let txs = [first.clone(), deposit.clone()];
        let other = json!(hex(&serialize(&pay(&[elsewhere(2)], &[90]))));
        let genesis = json!(hex(&serialize(&genesis_block(Network::Regtest).header)));
        let lies = [
            ("none", Value::Null),
            ("blockchain.transaction.get", other),
            ("blockchain.block.header", genesis),
            ("blockchain.block.headers", json!({"hex": ""})),
            (
                "blockchain.transaction.get_merkle",
                json!({"pos": 0, "merkle": ["00".repeat(32)]}),
            ),
            (
                "blockchain.transaction.get_merkle",
                json!({"pos": 1, "merkle": []}),
            ),
        ];
        for (lie, answer) in lies {
            let (mut ask, _) = server(&txs, true, FIRST);
            let ask = move |method: &str, params: Value| {
                // Confirmations and the first block are asked for the same way.
                let first = method == "blockchain.block.header" && params[0] == 0;
                let plain = params[1] != true && !first;
                match method == lie && plain {
                    true => Ok(answer.clone()),
                    false => ask(method, params),
                }
            };
            let ask = RefCell::new(Some(Box::new(ask) as Ask));
            let evidence = collect(planned(&[&first, &deposit], &[]), None, &|_| {
                Ok(ask.borrow_mut().take().expect("one connection"))
            });
            assert_eq!(evidence.is_ok(), lie == "none", "{lie}");
        }
    }

    #[test]
    fn a_wallet_without_a_server_is_told_to_nobody() {
        let imported = pay(&[elsewhere(1)], &[90]);
        let deposit = pay(&[(imported.compute_txid(), 0)], &[60]);
        let mut plan = planned(&[&imported, &deposit], &[]);
        let entry = plan.known.get_mut(&imported.compute_txid()).unwrap();
        entry.server = None;
        entry.height = Some(1);
        entry.raw = Some(imported.clone());
        let (refused, asked) = run(plan, &[imported.clone(), deposit]);
        assert_eq!(refused.err().unwrap().code, "proof_input_refused");
        let id = imported.compute_txid().to_string();
        assert!(!asked.iter().any(|question| question.contains(&id)));
    }

    #[test]
    fn offline_mode_refuses_before_any_connection() {
        let script = vec![(1, String::new()), (1, String::new())];
        let server = kassiber_net::test_support::FakeElectrum::script(script).unwrap();
        for state in [
            kassiber_net::Offline::Offline,
            kassiber_net::Offline::Unavailable,
        ] {
            let mut plan = planned(&[&pay(&[elsewhere(1)], &[60])], &[]);
            let backend = json!({"kind": "electrum", "url": server.url()});
            plan.servers.insert("own".into(), backend);
            let gate = Gate::new(move || state, kassiber_net::Ledger::default());
            let refused = gather(plan, None, &gate, &|| false).err().unwrap();
            assert_eq!(refused.code, "network_egress_disabled");
        }
        assert!(server.requests().is_empty());
    }

    #[test]
    fn a_path_without_a_beginning_or_a_clear_deposit_is_refused() {
        let alone = pay(&[elsewhere(1)], &[60]);
        let (refused, _) = run(planned(&[&alone], &[]), std::slice::from_ref(&alone));
        assert_eq!(refused.err().unwrap().code, "proof_input_refused");
        let twice = pay(&[(alone.compute_txid(), 0)], &[60, 60]);
        let (refused, _) = run(
            planned(&[&alone, &twice], &[]),
            &[alone.clone(), twice.clone()],
        );
        assert!(refused.is_err(), "two outputs carry the recorded amount");
        // Another network's server learns no transaction id.
        let mut plan = planned(&[&alone, &pay(&[(alone.compute_txid(), 0)], &[7])], &[]);
        plan.network = "main".into();
        let (refused, asked) = run(plan, &[alone]);
        assert!(refused.is_err());
        assert_eq!(asked, ["blockchain.block.header [0]"]);
    }
}
