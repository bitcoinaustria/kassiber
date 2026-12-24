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

/// One server, and the block hashes it already gave us.
struct Server {
    client: ElectrumClient,
    groups: BTreeMap<u32, Vec<Hash>>,
}

impl Server {
    fn connect(backend: &Value, gate: &Gate, network: &str, deadline: Instant) -> Result<Self> {
        let expected = genesis::hash("bitcoin", network).ok_or_else(mismatch)?;
        let backend = Backend::new(backend, true)?;
        let consent = Consent::narrowly_scoped(backend.request());
        let client = ElectrumClient::connect(backend, gate, Some(consent), deadline)?;
        let mut server = Self {
            client,
            groups: BTreeMap::new(),
        };
        let first = server.call("blockchain.block.header", json!([0]), deadline)?;
        let first = first.as_str().and_then(genesis::bitcoin_header_hash);
        if first.as_deref() != Some(expected) {
            return Err(mismatch());
        }
        Ok(server)
    }

    fn call(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        self.client.call(method, Some(&params), deadline)
    }

    fn transaction(&mut self, txid: Txid, deadline: Instant) -> Result<Transaction> {
        let hex = self.call(
            "blockchain.transaction.get",
            json!([txid.to_string()]),
            deadline,
        )?;
        hex.as_str()
            .and_then(|hex| deserialize_hex::<Transaction>(hex).ok())
            .filter(|tx| tx.compute_txid() == txid)
            .ok_or_else(mismatch)
    }

    /// The height of a transaction no wallet of the book holds, from the
    /// history of one of its own outputs.
    fn height(&mut self, tx: &Transaction, deadline: Instant) -> Result<Option<u32>> {
        let txid = tx.compute_txid().to_string();
        for output in tx.output.iter().take(3) {
            let script = crate::scan::script_hash_bytes(output.script_pubkey.as_bytes());
            let history = self.call(
                "blockchain.scripthash.get_history",
                json!([script]),
                deadline,
            );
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
    fn bridge(
        &mut self,
        parent: Txid,
        child: &Transaction,
        deadline: Instant,
    ) -> Result<Vec<Transaction>> {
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
                    let Ok(tx) = self.transaction(txid, deadline) else {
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
    fn group(&mut self, start: u32, deadline: Instant) -> Result<Vec<Hash>> {
        if let Some(group) = self.groups.get(&start) {
            return Ok(group.clone());
        }
        let mut group: Vec<Hash> = Vec::with_capacity(GROUP);
        while group.len() < GROUP {
            let next = start + group.len() as u32;
            let count = (GROUP - group.len()).min(2016);
            let answer = self.call("blockchain.block.headers", json!([next, count]), deadline)?;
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

    fn block(&mut self, txid: Txid, height: u32, deadline: Instant) -> Result<Block> {
        let header = self.call("blockchain.block.header", json!([height]), deadline)?;
        let header = header
            .as_str()
            .and_then(|header| unhex(header.as_bytes()))
            .filter(|header| header.len() == 80)
            .ok_or_else(mismatch)?;
        let proof = self.call(
            "blockchain.transaction.get_merkle",
            json!([txid.to_string(), height]),
            deadline,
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
    gate: &'a Gate,
    deadline: Instant,
}

impl Servers<'_> {
    fn of(&mut self, name: Option<&str>) -> Result<&mut Server> {
        let name = name
            .or_else(|| self.configured.keys().next().map(String::as_str))
            .ok_or_else(mismatch)?
            .to_owned();
        if !self.open.contains_key(&name) {
            let backend = self.configured.get(&name).ok_or_else(mismatch)?;
            let server = Server::connect(backend, self.gate, &self.network, self.deadline)?;
            self.open.insert(name.clone(), server);
        }
        self.open.get_mut(&name).ok_or_else(mismatch)
    }
}

/// Follows the deposit back through the book and fetches what is missing.
pub fn gather(plan: Plan, gate: &Gate) -> Result<Evidence> {
    let deadline = Instant::now() + PATIENCE;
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
        gate,
        deadline,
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
        let tx = match entry.raw.take() {
            Some(tx) => tx,
            None => servers
                .of(entry.server.as_deref())?
                .transaction(txid, deadline)?,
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
            let server = known[from].server.clone();
            let steps = servers
                .of(server.as_deref())?
                .bridge(*from, &tx, deadline)?;
            let Some(last) = steps.last().map(Transaction::compute_txid) else {
                stated.push(*from);
                before.push(*from);
                continue;
            };
            // The missing steps are in the blockchain: the path takes them.
            for step in steps {
                let height = servers.of(server.as_deref())?.height(&step, deadline)?;
                let entry = known.entry(step.compute_txid()).or_default();
                entry.height = entry.height.or(height);
                entry.raw.get_or_insert(step);
                entry.server = entry.server.take().or_else(|| server.clone());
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
    for Found { txid, .. } in &path[1..] {
        let entry = &known[txid];
        let height = entry
            .height
            .ok_or_else(|| refused("A transaction on this path is not confirmed yet"))?;
        let server = servers.of(entry.server.as_deref())?;
        let block = server.block(*txid, height, deadline)?;
        let listed = !mainnet || approved.as_ref().is_some_and(|list| height < list.blocks);
        let start = height - height % GROUP as u32;
        let group = listed.then(|| server.group(start, deadline)).transpose()?;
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
