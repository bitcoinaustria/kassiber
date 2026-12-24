//! Collects the evidence of a source-of-funds proof: the book's own
//! transactions that lead to one deposit, and the blocks they are in.
//!
//! [`plan`] only reads the book. [`gather`] asks the Electrum servers these
//! wallets already sync from, on the user's explicit export. Such a server
//! has seen the same transactions before; new to it is that they are asked
//! for together. It also hands out the block headers around them.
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
    proof::{hex, Chain, Programs, PROGRAMS},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    time::{Duration, Instant},
};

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

#[derive(Default)]
struct Known {
    raw: Option<Transaction>,
    height: Option<u32>,
    /// Name of the server a wallet with this transaction syncs from.
    server: Option<String>,
}

/// What the book knows about a deposit and the transactions before it.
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
    /// Links the blockchain does not show.
    pub stated: usize,
    /// Unix time of the oldest block.
    pub since: u32,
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
    let mut statement = conn
        .prepare(
            "SELECT t.id,t.external_id,t.raw_json,t.amount,t.fee,w.id,w.kind,w.config_json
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
                r.get::<_, String>(7)?,
            ))
        })
        .and_then(Iterator::collect::<std::result::Result<Vec<_>, _>>)
        .map_err(database_error)?;
    let mut known: HashMap<Txid, Known> = HashMap::new();
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut servers = BTreeMap::new();
    let mut deposit = None;
    let mut ids: HashMap<String, Txid> = HashMap::new();
    for (id, external, raw, (amount, fee), (wallet, kind), config) in rows {
        let raw: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}")).unwrap_or_default();
        let settings: Value = serde_json::from_str(&config).unwrap_or_default();
        let on_chain = kassiber_custody::evidence::scope(&json!({
            "wallet_kind": kind, "asset": "BTC", "config_json": settings,
            "raw_json": {"chain": raw["chain"], "network": raw["network"]}
        }))
        .is_ok_and(|(chain, _)| chain == "bitcoin");
        let Some(txid) = external.parse::<Txid>().ok().filter(|_| on_chain) else {
            continue;
        };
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
        let name = names.entry(wallet).or_insert_with(|| {
            let name = freshness::sources::onchain_backend_selection(&kind, &config)?;
            let backend = resolve_backend(conn, backends, &name).ok()?;
            let bitcoin = backend["chain"].as_str().unwrap_or("bitcoin") == "bitcoin";
            if backend["kind"] != "electrum" || !bitcoin {
                return None;
            }
            let name = backend["name"].as_str()?.to_owned();
            servers.insert(name.clone(), backend);
            Some(name)
        });
        entry.server = entry.server.take().or_else(|| name.clone());
    }
    let Some((deposit, amounts)) = deposit else {
        return Err(refused(
            "This payment has no Bitcoin transaction that a proof could follow",
        ));
    };
    observed(conn, profile, &mut known)?;
    let paired = pairings(conn, profile, &ids)?;
    let networks: BTreeSet<String> = servers
        .values()
        .filter_map(|b| kassiber_custody::evidence::network("bitcoin", &b["network"]).ok())
        .collect();
    let mut networks = networks.into_iter();
    let (Some(network), None) = (networks.next(), networks.next()) else {
        return Err(refused(
            "A source-of-funds proof needs a wallet that syncs from an Electrum server",
        ));
    };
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
fn observed(conn: &Connection, profile: &str, known: &mut HashMap<Txid, Known>) -> Result<()> {
    let mut statement = conn
        .prepare(
            "SELECT state_json FROM chain_observer_instances
             WHERE profile_id=?1 AND observer_kind='bdk' AND state_version=1 AND chain='bitcoin'",
        )
        .map_err(database_error)?;
    let states = statement
        .query_map(params![profile], |r| r.get::<_, String>(0))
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
            }
        }
    }
    Ok(())
}

/// Puts one question to a server. Tests answer it themselves.
type Ask = Box<dyn FnMut(&str, Value) -> Result<Value>>;

fn electrum(backend: &Value, gate: &Gate, deadline: Instant) -> Result<Ask> {
    let backend = Backend::new(backend, true)?;
    let consent = Consent::narrowly_scoped(backend.request());
    let mut client = ElectrumClient::connect(backend, gate, Some(consent), deadline)?;
    Ok(Box::new(move |method, params| {
        client.call(method, Some(&params), deadline)
    }))
}

/// One server, and the block hashes it already gave us.
struct Server {
    ask: Ask,
    groups: BTreeMap<u32, Vec<Hash>>,
}

impl Server {
    /// Asks for nothing before the server shows it serves this network.
    fn new(mut ask: Ask, network: &str) -> Result<Self> {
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

    /// The height of a transaction no wallet of the book holds, from the
    /// history of one of its own outputs.
    fn height(&mut self, tx: &Transaction) -> Result<Option<u32>> {
        let txid = tx.compute_txid().to_string();
        for output in tx.output.iter().take(3) {
            let script = crate::scan::script_hash_bytes(output.script_pubkey.as_bytes());
            let history = (self.ask)("blockchain.scripthash.get_history", json!([script]));
            // An address with a very long history is refused. Try the next.
            let Ok(history) = history else { continue };
            let found = history
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry["tx_hash"] == txid.as_str());
            if let Some(found) = found {
                let height = found["height"].as_u64().filter(|height| *height > 0);
                return Ok(height.and_then(|height| u32::try_from(height).ok()));
            }
        }
        Ok(None)
    }

    /// Looks for transactions that lead from `parent` to `child` through
    /// wallets the book does not hold. Returns them, oldest first.
    fn bridge(&mut self, parent: Txid, child: &Transaction) -> Result<Vec<Transaction>> {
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
                    return Ok(route.into_iter().rev().collect());
                }
                for txid in before {
                    if fetched == BRIDGE_FETCHES || !seen.insert(txid) {
                        continue;
                    }
                    fetched += 1;
                    let Ok(tx) = self.transaction(txid) else {
                        continue;
                    };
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
    open: BTreeMap<String, Server>,
    network: String,
    connect: &'a dyn Fn(&Value) -> Result<Ask>,
}

impl Servers<'_> {
    /// No other server may stand in: it would learn of a wallet it never saw.
    fn of(&mut self, name: Option<&str>) -> Result<&mut Server> {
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
pub fn gather(plan: Plan, gate: &Gate) -> Result<Evidence> {
    let deadline = Instant::now() + PATIENCE;
    collect(plan, &|backend| electrum(backend, gate, deadline))
}

fn collect(plan: Plan, connect: &dyn Fn(&Value) -> Result<Ask>) -> Result<Evidence> {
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
        let own = entry.server.clone();
        let tx = match entry.raw.take() {
            Some(tx) => tx,
            None => servers.of(own.as_deref())?.transaction(txid)?,
        };
        let spent: BTreeSet<Txid> = tx.input.iter().map(|i| i.previous_output.txid).collect();
        let mut before: Vec<Txid> = spent
            .iter()
            .copied()
            .filter(|from| known.contains_key(from))
            .collect();
        let mut stated = Vec::new();
        for from in paired.get(&txid).into_iter().flatten() {
            if spent.contains(from) {
                continue;
            }
            // The payment's own server already knows what it spends.
            let steps = match &own {
                Some(own) => servers.of(Some(own))?.bridge(*from, &tx)?,
                None => vec![],
            };
            let Some(last) = steps.last().map(Transaction::compute_txid) else {
                stated.push(*from);
                before.push(*from);
                continue;
            };
            // The missing steps are in the blockchain: the path takes them.
            for step in steps {
                let entry = known.entry(step.compute_txid()).or_default();
                entry.raw.get_or_insert(step);
                entry.server = entry.server.take().or_else(|| own.clone());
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

    // Then the block of each one. The recipient sees the deposit itself.
    let mainnet = network == "main";
    let mut blocks: Vec<(u32, Block, Option<Vec<Hash>>)> = Vec::new();
    let approved = Programs(PROGRAMS).chain("mainnet");
    for Found { txid, tx, .. } in &path[1..] {
        let entry = &known[txid];
        let server = servers.of(entry.server.as_deref())?;
        // Imported entries have no height. The server knows it.
        let height = match entry.height {
            Some(height) => Some(height),
            None => server.height(tx)?,
        };
        let height =
            height.ok_or_else(|| refused("A transaction on this path is not confirmed yet"))?;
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
    let times = blocks.iter().map(|(_, block, _)| {
        let time = block.header[68..72].try_into().unwrap_or_default();
        u32::from_le_bytes(time)
    });
    let since = times.min().unwrap_or(0);
    let mut steps = Vec::new();
    let mut path = path.into_iter();
    let last = path.next().map(|found| found.step(None));
    for (found, (height, mut block, group)) in path.zip(blocks) {
        if let Some(group) = group {
            block.list(height, group, &list).map_err(refused)?;
        }
        steps.push(found.step(Some(block)));
    }
    steps.extend(last);
    Ok(Evidence {
        private: funds(steps).map_err(refused)?,
        chain,
        deposit: hex(deposit.as_byte_array()),
        vout,
        sats,
        transactions,
        stated,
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
    fn step(self, block: Option<Block>) -> Step {
        Step {
            raw: stripped(&self.tx),
            origin: self.origin,
            stated: self.stated.iter().map(|id| *id.as_byte_array()).collect(),
            block,
        }
    }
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

    fn elsewhere(n: u8) -> (Txid, u32) {
        (Txid::from_byte_array([n; 32]), 0)
    }

    /// A regtest server with one transaction per block, and what it was asked.
    fn server(txs: &[Transaction]) -> (Ask, Rc<RefCell<Vec<String>>>) {
        let txs = txs.to_vec();
        let mut headers = vec![serialize(&genesis_block(Network::Regtest).header)];
        for (n, tx) in txs.iter().enumerate() {
            let mut header = headers[n].clone();
            header[4..36].copy_from_slice(&double_sha(&headers[n]));
            header[36..68].copy_from_slice(tx.compute_txid().as_byte_array());
            header[68..72].copy_from_slice(&(1_700_000_000 + n as u32).to_le_bytes());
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
                "blockchain.transaction.get" => json!(hex(&serialize(&txs[find(&params[0])?]))),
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

    fn planned(own: &[&Transaction], paired: &[(&Transaction, &Transaction)]) -> Plan {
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
                    let server = Some("own".into());
                    let entry = Known {
                        server,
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
        let (ask, asked) = server(txs);
        let ask = RefCell::new(Some(ask));
        let evidence = collect(plan, &|_| {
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
        // The search stays small when it leads nowhere.
        let fetched = asked.iter().filter(|q| q.contains("transaction.get "));
        assert!(fetched.count() <= 3 + BRIDGE_FETCHES);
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
            let refused = gather(plan, &gate).err().unwrap();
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
