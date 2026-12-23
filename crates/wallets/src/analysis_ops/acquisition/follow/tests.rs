//! A small made-up chain behind an Esplora server, an Electrum server and a
//! Bitcoin Core. All of them have to lead to the same answer.
use super::super::super::fixture::FixedSources;
use super::*;
use bitcoin::{absolute, consensus::encode, hashes::Hash, transaction, Amount, OutPoint, Sequence};
use bitcoin::{ScriptBuf, Transaction, TxIn, TxOut, Txid, Witness};
use kassiber_net::test_support::{FakeJsonRpc, Reply, ScriptedProvider};
use kassiber_net::{Gate, Ledger, Offline};
use serde_json::{json, Value as Json};
use std::sync::Arc;

const GENESIS: &str = "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f";
/// Scripts from here on belong to the book.
const MINE: u8 = 200;

fn script(owner: u8) -> ScriptBuf {
    ScriptBuf::new_p2wpkh(&bitcoin::WPubkeyHash::from_byte_array([owner; 20]))
}

fn spend(inputs: &[(&Transaction, u32)], outputs: &[(u8, u64)]) -> Transaction {
    let input = |previous_output| TxIn {
        previous_output,
        script_sig: ScriptBuf::new(),
        sequence: Sequence::MAX,
        witness: Witness::new(),
    };
    Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: inputs
            .iter()
            .map(|(tx, n)| input(OutPoint::new(tx.compute_txid(), *n)))
            .collect(),
        output: outputs
            .iter()
            .map(|(owner, sats)| TxOut {
                value: Amount::from_sat(*sats),
                script_pubkey: script(*owner),
            })
            .collect(),
    }
}

/// A transaction paid by somebody outside the made-up chain.
fn fund(seed: u8, outputs: &[(u8, u64)]) -> Transaction {
    let mut tx = spend(&[], outputs);
    let from = OutPoint::new(Txid::from_byte_array([seed; 32]), 0);
    tx.input.push(TxIn {
        previous_output: from,
        ..TxIn::default()
    });
    tx
}

#[derive(Default)]
struct Chain {
    txs: Vec<Transaction>,
    /// The server names a spender that does not spend it.
    lies: bool,
}

impl Chain {
    fn find(&self, txid: &str) -> Option<&Transaction> {
        self.txs
            .iter()
            .find(|t| t.compute_txid().to_string() == txid)
    }

    fn spender(&self, txid: &str, n: u32) -> Option<&Transaction> {
        if self.lies {
            return self.txs.last();
        }
        self.txs.iter().find(|t| {
            t.input
                .iter()
                .any(|i| i.previous_output.txid.to_string() == txid && i.previous_output.vout == n)
        })
    }

    fn esplora(&self, path: &str) -> Option<String> {
        if path == "/block-height/0" {
            return Some(GENESIS.into());
        }
        let rest = path.strip_prefix("/tx/")?;
        if let Some((txid, n)) = rest.split_once("/outspend/") {
            let by = self.spender(txid, n.parse().ok()?);
            return Some(match by {
                Some(tx) => json!({"spent":true,"txid":tx.compute_txid().to_string()}).to_string(),
                None => json!({"spent":false}).to_string(),
            });
        }
        let tx = self.find(rest)?;
        let vin: Vec<Json> = tx
            .input
            .iter()
            .map(|i| json!({"txid":i.previous_output.txid.to_string(),"vout":i.previous_output.vout,"sequence":i.sequence.0}))
            .collect();
        let vout: Vec<Json> = tx
            .output
            .iter()
            .map(|o| json!({"scriptpubkey":o.script_pubkey.to_hex_string(),"value":o.value.to_sat()}))
            .collect();
        Some(json!({"txid":rest,"version":2,"locktime":0,"vin":vin,"vout":vout,"status":{"confirmed":true}}).to_string())
    }

    fn electrum(&self, line: &str) -> String {
        let call: Json = serde_json::from_str(line).unwrap();
        let method = call["method"].as_str().unwrap();
        let first = call["params"][0].as_str().unwrap_or_default();
        let touches = |tx: &Transaction| {
            let hash = |s: &ScriptBuf| script_hash(&s.to_hex_string()).unwrap() == first;
            let spends = tx.input.iter().any(|i| {
                let from = self.find(&i.previous_output.txid.to_string());
                from.is_some_and(|t| hash(&t.output[i.previous_output.vout as usize].script_pubkey))
            });
            spends || tx.output.iter().any(|o| hash(&o.script_pubkey))
        };
        let result = match method {
            "server.version" => json!(["Fake", "1.6"]),
            "server.features" => json!({"genesis_hash":GENESIS}),
            "blockchain.transaction.get" => json!(encode::serialize_hex(self.find(first).unwrap())),
            "blockchain.scripthash.get_history" => json!(self
                .txs
                .iter()
                .filter(|tx| touches(tx))
                .map(|tx| json!({"tx_hash":tx.compute_txid().to_string(),"height":5}))
                .collect::<Vec<_>>()),
            other => panic!("unexpected {other}"),
        };
        json!({"jsonrpc":"2.0","id":call["id"],"result":result}).to_string()
    }
}

/// The same chain as a Bitcoin Core with a spender index would tell it.
fn core(chain: &Arc<Chain>, indexed: bool) -> ScriptedProvider {
    let server = ScriptedProvider::new().unwrap();
    let chain = chain.clone();
    let reply = Reply::computed(move |body| {
        let call: Json = serde_json::from_slice(body).unwrap();
        let first = &call["params"][0];
        let result = match call["method"].as_str().unwrap() {
            "getblockhash" => json!(GENESIS),
            "getindexinfo" if indexed => json!({"txospenderindex":{"synced":true}}),
            "getindexinfo" => json!({}),
            "gettxspendingprevout" => {
                let (txid, n) = (first[0]["txid"].as_str().unwrap(), &first[0]["vout"]);
                let by = chain.spender(txid, n.as_u64().unwrap() as u32);
                let mut row = json!({"txid":txid,"vout":n});
                if let Some(tx) = by {
                    row["spendingtxid"] = json!(tx.compute_txid().to_string());
                }
                json!([row])
            }
            "getrawtransaction" => {
                let tx = chain.find(first.as_str().unwrap()).unwrap();
                let vin: Vec<Json> = tx
                    .input
                    .iter()
                    .map(|i| json!({"txid":i.previous_output.txid.to_string(),"vout":i.previous_output.vout,"sequence":i.sequence.0}))
                    .collect();
                let vout: Vec<Json> = tx
                    .output
                    .iter()
                    .enumerate()
                    .map(|(n, o)| json!({"n":n,"value":o.value.to_btc(),"scriptPubKey":{"hex":o.script_pubkey.to_hex_string()}}))
                    .collect();
                json!({"txid":first,"version":2,"locktime":0,"confirmations":9,"vin":vin,"vout":vout})
            }
            other => panic!("unexpected {other}"),
        };
        let answer = json!({"id":call["id"],"error":null,"result":result});
        Reply::json(200, &answer.to_string())
    });
    server.queue("POST", "core", vec![reply; 100]);
    server
}

/// The same chain over HTTP, each path with its answer.
fn http(chain: &Chain) -> ScriptedProvider {
    let server = ScriptedProvider::new().unwrap();
    let mut paths = vec!["block-height/0".to_owned()];
    for tx in &chain.txs {
        let txid = tx.compute_txid();
        paths.push(format!("tx/{txid}"));
        paths.extend((0..tx.output.len()).map(|n| format!("tx/{txid}/outspend/{n}")));
    }
    for path in paths {
        let body = chain.esplora(&format!("/{path}")).unwrap();
        // The same server answers a second look as well.
        server.queue("GET", &path, vec![Reply::json(200, &body); 2]);
    }
    server
}

/// `stop_after`: cancelled once that many transactions were read.
#[derive(Default)]
struct Network {
    online: bool,
    stop_after: Option<usize>,
    read: std::cell::Cell<usize>,
}
impl Runtime for Network {
    fn epoch(&self) -> i64 {
        super::super::super::fixture::EPOCH
    }
    fn offline(&self) -> bool {
        !self.online
    }
    fn cancelled(&self) -> bool {
        self.stop_after.is_some_and(|n| self.read.get() >= n)
    }
    fn no_egress(&self) -> bool {
        false
    }
    fn gate(&self) -> Gate {
        Gate::new(|| Offline::Online, Ledger::default())
    }
}

fn online() -> Network {
    Network {
        online: true,
        ..Network::default()
    }
}

fn plan_of(conn: &Connection, id: &str, hops: Option<i64>) -> Result<Json> {
    let mut args = dict([("transaction", s(id))]);
    if let Some(hops) = hops {
        set(&mut args, "max_hops", int(hops));
    }
    let scope = Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    // Preparing is local, so it works offline as well.
    let mut offline = Network::default();
    let mut sources = FixedSources::default();
    execute_with_sources(
        conn,
        &scope,
        "follow.plan",
        &args,
        &mut sources,
        &mut offline,
    )
    .map(|v| to_serde(&v))
}

fn look(conn: &Connection, args: Value, network: &Network) -> Result<Json> {
    let mut sources = FixedSources::default();
    let read = |count| network.read.set(count);
    let result = apply(conn, "p", &args, &mut sources, network, &read);
    if !conn.is_autocommit() {
        conn.execute_batch("COMMIT").unwrap();
    }
    result.map(|v| to_serde(&v))
}

/// A synced wallet that paid `sent` with `source`, and what the book received.
/// `scripts` tells whether its receipts come with their scripts.
fn book(
    kind: &str,
    url: &str,
    source: &Transaction,
    sent: u64,
    received: &[(&Transaction, u64)],
    scripts: bool,
) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    for sql in [
        "PRAGMA foreign_keys=ON",
        include_str!("../../../../../reports/tests/data/privacy_hygiene_seed.sql"),
        include_str!("../../../../../reports/tests/data/book.sql"),
    ] {
        conn.execute_batch(sql).unwrap();
    }
    conn.execute_batch(&format!(
        r#"INSERT INTO book_network_bindings(profile_id,environment_id,environment,chain_instance_id,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env','main',NULL,'[{{"chain":"bitcoin","network":"main","domain_id":"bound-main","chain_instance_id":null}}]','[]','d','fixed');
        INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at) VALUES('mine','{kind}','bitcoin','main','{url}','{{"username":"u","password":"p"}}','fixed','fixed'),
            ('elsewhere','esplora','bitcoin','main','http://user:secret@127.0.0.1:9/api','{{}}','fixed','fixed');
        INSERT OR REPLACE INTO settings(key,value) VALUES('default_backend','elsewhere');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
            ('vault','ws','p','Vault','address','{{"addresses":["1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2"],"backend":"mine","last_synced_at":"2026"}}','fixed'),
            ('sparrow','ws','p','Sparrow','custom','{{}}','fixed'),('kraken','ws','p','Kraken','kraken','{{}}','fixed');"#
    ))
    .unwrap();
    let insert = |id: &str, wallet: &str, way: &str, tx: &Transaction, sats: u64| {
        let own: Vec<String> = tx
            .output
            .iter()
            .filter(|o| scripts && o.script_pubkey.as_bytes()[2] >= MINE)
            .map(|o| o.script_pubkey.to_hex_string())
            .collect();
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,external_id_kind,asset,direction,amount,fee,occurred_at,created_at,raw_json)
             VALUES(?1,'ws','p',?2,?1,?3,'txid','BTC',?4,?5,1000,'2026-01-01T00:00:00Z','fixed',?6)",
            params![id, wallet, tx.compute_txid().to_string(), way, sats as i64 * 1000, json!({"observer_owned_scripts":own}).to_string()],
        )
        .unwrap();
    };
    // Damaged data of another row must not get in the way.
    conn.execute_batch(
        "UPDATE transactions SET raw_json='{\"observer_owned_scripts\":' WHERE id='in'",
    )
    .unwrap();
    insert("sent", "vault", "outbound", source, sent);
    for (n, (tx, sats)) in received.iter().enumerate() {
        insert(&format!("got{n}"), "sparrow", "inbound", tx, *sats);
    }
    conn
}

fn reviewed(plan: &Json) -> Value {
    dict([
        ("transaction", from_serde(&plan["transaction_id"])),
        ("max_hops", from_serde(&plan["max_hops"])),
        ("plan_id", from_serde(&plan["plan_id"])),
    ])
}

fn ask(conn: &Connection, id: &str, hops: i64) -> Result<Json> {
    let plan = plan_of(conn, id, Some(hops))?;
    look(conn, reviewed(&plan), &online())
}

/// Asks all servers, checks that they agree and returns what they found.
fn follow(
    txs: Vec<Transaction>,
    sent: u64,
    received: &[(usize, u64)],
    scripts: bool,
    hops: i64,
) -> Json {
    let chain = Arc::new(Chain {
        txs,
        ..Chain::default()
    });
    let received: Vec<_> = received.iter().map(|&(n, v)| (&chain.txs[n], v)).collect();
    let electrum = {
        let chain = chain.clone();
        FakeJsonRpc::start(0, move |line| chain.electrum(line)).unwrap()
    };
    let esplora = http(&chain);
    let node = core(&chain, true);
    let mut answers = [
        ("esplora", esplora.base_url()),
        ("bitcoinrpc", format!("{}/core", node.base_url())),
        ("electrum", electrum.url().to_owned()),
    ]
    .map(|(kind, url)| {
        let conn = book(kind, &url, &chain.txs[0], sent, &received, scripts);
        let mut found = ask(&conn, "sent", hops).unwrap();
        assert_eq!(found["server"]["name"], "mine");
        assert_eq!(found["server"]["wallet_syncs_here"], true);
        assert!(found["request_count"].as_i64().unwrap() <= 40);
        for key in ["server", "request_count"] {
            found.as_object_mut().unwrap().remove(key);
        }
        // Nothing is booked, linked or claimed.
        for table in ["custody_components", "transaction_pair_dismissals"] {
            let sql = format!("SELECT COUNT(*) FROM {table}");
            let count: i64 = conn.query_row(&sql, [], |r| r.get(0)).unwrap();
            assert_eq!(count, 0);
        }
        found
    });
    let [first, second, third] = &mut answers;
    assert_eq!(first, second);
    assert_eq!(first, third);
    first.take()
}

#[test]
fn coins_that_came_back_are_followed_through_unknown_wallets() {
    // Vault pays wallet 1, that one pays wallet 2, and it pays Sparrow.
    let a = fund(1, &[(MINE, 7_000), (1, 100_000)]);
    let b = spend(&[(&a, 1)], &[(2, 99_000)]);
    let c = spend(&[(&b, 0)], &[(MINE + 1, 98_500)]);
    for scripts in [true, false] {
        let chain = vec![a.clone(), b.clone(), c.clone()];
        let found = follow(chain, 100_000, &[(2, 98_500)], scripts, 3);
        assert_eq!(
            (&found["status"], &found["whole"]),
            (&json!("returned"), &json!(true))
        );
        assert_eq!(
            (&found["fee_sat"], &found["returned_sat"]),
            (&json!(1_500), &json!(98_500))
        );
        let back = &found["returned"][0];
        assert_eq!(
            (&back["id"], &back["account"], &back["hops"]),
            (&json!("got0"), &json!("Sparrow"), &json!(2))
        );
    }
    // One step short of it, only a further look can tell.
    let chain = || {
        let c = spend(&[(&b, 0)], &[(4, 98_500)]);
        let d = spend(&[(&c, 0)], &[(3, 98_000)]);
        let e = spend(&[(&d, 0)], &[(5, 97_500)]);
        let f = spend(&[(&e, 0)], &[(MINE + 1, 97_000)]);
        vec![a.clone(), b.clone(), c, d, e, f]
    };
    let found = follow(chain(), 100_000, &[(5, 97_000)], true, 3);
    assert_eq!(
        (&found["status"], &found["stopped"]),
        (&json!("moved_on"), &json!(["hops"]))
    );
    let found = follow(chain(), 100_000, &[(5, 97_000)], true, 6);
    assert_eq!(
        (&found["status"], &found["whole"]),
        (&json!("returned"), &json!(true))
    );
}

#[test]
fn change_stays_in_the_missing_wallet_and_is_named_with_its_address() {
    // The missing wallet sends a part on and keeps the rest.
    let a = fund(1, &[(1, 100_000)]);
    let b = spend(&[(&a, 0)], &[(MINE, 60_000), (2, 39_000)]);
    let found = follow(vec![a.clone(), b], 100_000, &[(1, 60_000)], false, 3);
    assert_eq!(
        (&found["status"], &found["whole"]),
        (&json!("returned"), &json!(false))
    );
    assert_eq!(
        (
            &found["returned_sat"],
            &found["resting_sat"],
            &found["fee_sat"]
        ),
        (&json!(60_000), &json!(39_000), &json!(1_000))
    );
    let address = |owner: u8| {
        let found = bitcoin::Address::from_script(&script(owner), bitcoin::Network::Bitcoin);
        json!(found.unwrap().to_string())
    };
    assert_eq!(found["resting"][0]["address"], address(2));
    // Without the stop before it, the way there would stay open.
    let mut stops = [address(1), address(2)];
    stops.sort_by_key(|a| a.to_string());
    assert_eq!(found["addresses"], json!(stops));
    // Nothing moved at all.
    let found = follow(vec![a], 100_000, &[], true, 3);
    assert_eq!(
        (&found["status"], &found["resting_sat"], &found["stopped"]),
        (&json!("resting"), &json!(100_000), &json!([]))
    );
}

#[test]
fn parts_that_meet_again_count_as_one_way() {
    // The missing wallet splits the coins and spends both parts together.
    let a = fund(1, &[(1, 100_000)]);
    let b = spend(&[(&a, 0)], &[(2, 60_000), (3, 39_000)]);
    let c = spend(&[(&b, 0)], &[(4, 59_000)]);
    let d = spend(&[(&c, 0), (&b, 1)], &[(MINE, 97_000)]);
    let found = follow(vec![a, b, c, d], 100_000, &[(3, 97_000)], true, 3);
    assert_eq!(
        (&found["whole"], &found["fee_sat"]),
        (&json!(true), &json!(3_000))
    );
}

#[test]
fn coins_of_others_limit_what_can_be_said() {
    let a = fund(1, &[(1, 100_000)]);
    // Somebody adds coins and pays the book: at most the payment came back.
    let other = fund(2, &[(9, 50_000)]);
    let b = spend(&[(&a, 0), (&other, 0)], &[(MINE, 149_000)]);
    let chain = vec![a.clone(), b, other.clone()];
    let found = follow(chain, 100_000, &[(1, 149_000)], true, 3);
    assert_eq!(
        (&found["whole"], &found["fee_sat"], &found["returned_sat"]),
        (&json!(false), &Json::Null, &json!(100_000))
    );
    assert_eq!(found["returned"][0]["mixed"], true);
    // A payout to many people, or a mix of equal amounts, is not followed.
    assert_eq!(found["addresses"].as_array().unwrap().len(), 1);
    let crowd: Vec<(u8, u64)> = (10..20).map(|n| (n, 9_000 + u64::from(n))).collect();
    let b = spend(&[(&a, 0)], &crowd);
    let next = spend(&[(&b, 0)], &[(MINE, 8_000)]);
    // A receipt that fits no output says nothing about the rest.
    let short = spend(&[(&a, 0)], &[(MINE, 60_000), (2, 39_000)]);
    let found = follow(vec![a.clone(), short], 100_000, &[(1, 55_000)], true, 3);
    assert_eq!(
        (&found["whole"], &found["stopped"]),
        (&json!(false), &json!(["unclear"]))
    );
    let found = follow(vec![a.clone(), b, next], 100_000, &[(2, 8_000)], true, 3);
    assert_eq!(
        (&found["status"], &found["stopped"]),
        (&json!("moved_on"), &json!(["many_people"]))
    );
    let third = fund(3, &[(8, 50_000)]);
    let mix = spend(
        &[(&a, 0), (&other, 0), (&third, 0)],
        &[(30, 40_000), (31, 40_000), (32, 40_000), (33, 70_000)],
    );
    let found = follow(vec![a, mix, other, third], 100_000, &[], true, 3);
    assert_eq!(
        (&found["status"], &found["stopped"]),
        (&json!("moved_on"), &json!(["many_people"]))
    );
}

#[test]
fn a_batch_names_the_payment_by_its_amount_or_not_at_all() {
    let batch = |outputs: &[(u8, u64)]| fund(1, outputs);
    let found = follow(
        vec![batch(&[(1, 40_000), (2, 100_000), (3, 60_000)])],
        100_000,
        &[],
        true,
        3,
    );
    assert_eq!(found["resting"][0]["amountSat"], 100_000);
    let chain = Arc::new(Chain {
        txs: vec![batch(&[(1, 100_000), (2, 100_000)])],
        ..Chain::default()
    });
    let server = http(&chain);
    let conn = book(
        "esplora",
        &server.base_url(),
        &chain.txs[0],
        100_000,
        &[],
        true,
    );
    let error = ask(&conn, "sent", 3).unwrap_err();
    assert_eq!(error.code, "follow_unavailable");
    // Nobody else in it was looked at.
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn an_output_received_by_a_wallet_from_a_file_is_not_the_payment() {
    // As large as the payment, but the book has it already.
    let found = follow(
        vec![fund(1, &[(1, 100_000), (2, 40_000), (3, 60_000)])],
        100_000,
        &[(0, 100_000)],
        false,
        3,
    );
    let mut resting: Vec<_> = found["resting"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["amountSat"].as_i64().unwrap())
        .collect();
    resting.sort();
    assert_eq!(resting, [40_000, 60_000]);
}

#[test]
fn a_receipt_that_fits_several_outputs_never_picks_one() {
    // Change came back to a wallet from a file, as large as the payment. Which
    // of the two outputs is the payment is anybody's guess.
    let chain = Arc::new(Chain {
        txs: vec![fund(1, &[(MINE, 100_000), (2, 100_000)])],
        ..Chain::default()
    });
    let received = [(&chain.txs[0], 100_000)];
    let server = http(&chain);
    let url = server.base_url();
    let conn = book("esplora", &url, &chain.txs[0], 100_000, &received, false);
    let error = ask(&conn, "sent", 3).unwrap_err();
    assert_eq!(error.code, "follow_unavailable");
    // With its script the answer is clear.
    let conn = book("esplora", &url, &chain.txs[0], 100_000, &received, true);
    let found = ask(&conn, "sent", 3).unwrap();
    assert_eq!(found["resting_sat"], 100_000);
}

#[test]
fn nothing_is_sent_before_the_reviewed_plan_or_while_offline() {
    let a = fund(1, &[(1, 100_000)]);
    let chain = Arc::new(Chain {
        txs: vec![a],
        ..Chain::default()
    });
    let server = http(&chain);
    let conn = book(
        "esplora",
        &server.base_url(),
        &chain.txs[0],
        100_000,
        &[],
        true,
    );
    let args = |plan: &str| dict([("transaction", s("sent")), ("plan_id", s(plan))]);
    let plan = plan_of(&conn, "sent", None).unwrap();
    assert!(plan["server"]["host"]
        .as_str()
        .unwrap()
        .starts_with("127.0.0.1:"));
    let id = plan["plan_id"].as_str().unwrap().to_owned();
    let error = look(&conn, args("other"), &online()).unwrap_err();
    assert_eq!(error.code, "chain_analysis_stale");
    let error = look(&conn, args(&id), &Network::default()).unwrap_err();
    assert_eq!(error.code, "network_egress_disabled");
    conn.execute_batch("UPDATE backends SET updated_at='later' WHERE name='mine'")
        .unwrap();
    let error = look(&conn, args(&id), &online()).unwrap_err();
    assert_eq!(error.code, "chain_analysis_stale");
    assert!(server.requests().is_empty());
    let count = |conn: &Connection| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM chain_analysis_observations",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(count(&conn), 0);
}

#[test]
fn a_wallet_asks_only_its_own_server_and_others_name_theirs() {
    let a = fund(1, &[(1, 100_000)]);
    let conn = book("esplora", "http://127.0.0.1:9", &a, 100_000, &[], true);
    let host = |conn: &Connection| {
        let plan = plan_of(conn, "sent", None)?;
        Ok::<_, AppError>((
            plan["server"]["name"].clone(),
            plan["server"]["wallet_syncs_here"].clone(),
        ))
    };
    assert_eq!(host(&conn).unwrap(), (json!("mine"), json!(true)));
    // An exchange has no server. The one another wallet syncs from is next.
    conn.execute_batch("UPDATE transactions SET wallet_id='kraken' WHERE id='sent'")
        .unwrap();
    assert_eq!(host(&conn).unwrap(), (json!("mine"), json!(false)));
    conn.execute_batch("UPDATE wallets SET config_json='{}' WHERE id='vault'")
        .unwrap();
    assert_eq!(host(&conn).unwrap(), (json!("elsewhere"), json!(false)));
    // Credentials in an address are never shown.
    let plan = plan_of(&conn, "sent", None).unwrap();
    assert_eq!(plan["server"]["host"], "127.0.0.1:9");
    // The own server cannot help, and no other one stands in for it.
    conn.execute_batch(
        "UPDATE transactions SET wallet_id='vault' WHERE id='sent';
         UPDATE wallets SET config_json='{\"addresses\":[\"1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2\"],\"backend\":\"mine\",\"last_synced_at\":\"2026\"}' WHERE id='vault';
         UPDATE backends SET network='signet' WHERE name='mine'",
    )
    .unwrap();
    assert_eq!(host(&conn).unwrap_err().code, "follow_unavailable");
    // A book that never confirmed its network can ask as well, if it is public.
    conn.execute_batch(
        "UPDATE backends SET network='main' WHERE name='mine'; DELETE FROM book_network_bindings",
    )
    .unwrap();
    assert_eq!(host(&conn).unwrap(), (json!("mine"), json!(true)));
    // A payment without a transaction cannot be followed.
    conn.execute_batch(
        "UPDATE transactions SET external_id='W-1',external_id_kind=NULL WHERE id='sent'",
    )
    .unwrap();
    assert_eq!(host(&conn).unwrap_err().code, "follow_unavailable");
}

#[test]
fn a_server_that_does_not_answer_or_lies_leaves_the_question_open() {
    let a = fund(1, &[(1, 100_000)]);
    let stranger = fund(7, &[(5, 1_000)]);
    let chain = Arc::new(Chain {
        txs: vec![a.clone(), stranger],
        lies: true,
    });
    let server = http(&chain);
    let conn = book(
        "esplora",
        &server.base_url(),
        &chain.txs[0],
        100_000,
        &[],
        true,
    );
    let found = ask(&conn, "sent", 3).unwrap();
    assert_eq!(
        (&found["status"], &found["stopped"]),
        (&json!("unknown"), &json!(["unavailable"]))
    );
    // The server may know better next time.
    assert!(plan_of(&conn, "sent", None).unwrap()["last"].is_null());
    let conn = book("esplora", "http://127.0.0.1:9", &a, 100_000, &[], true);
    assert_eq!(
        ask(&conn, "sent", 3).unwrap_err().code,
        "follow_unreachable"
    );
}

#[test]
fn a_core_without_a_spender_index_says_so_and_reads_nothing() {
    let chain = Arc::new(Chain {
        txs: vec![fund(1, &[(1, 100_000)])],
        ..Chain::default()
    });
    let node = core(&chain, false);
    let url = format!("{}/core", node.base_url());
    let conn = book("bitcoinrpc", &url, &chain.txs[0], 100_000, &[], true);
    let error = ask(&conn, "sent", 3).unwrap_err();
    assert_eq!(error.code, "follow_unavailable");
    // Which network it is on, and which indexes it has.
    assert_eq!(node.requests().len(), 2);
}

#[test]
fn an_answer_is_kept_and_judged_by_what_the_book_knows_today() {
    let a = fund(1, &[(1, 100_000)]);
    let b = spend(&[(&a, 0)], &[(MINE, 60_000), (2, 39_000)]);
    let chain = Arc::new(Chain {
        txs: vec![a.clone(), b.clone()],
        ..Chain::default()
    });
    let server = http(&chain);
    let conn = book("esplora", &server.base_url(), &a, 100_000, &[], false);
    let last = |hops| plan_of(&conn, "sent", hops).unwrap()["last"].clone();
    assert!(last(None).is_null());
    let mut found = ask(&conn, "sent", 3).unwrap();
    assert_eq!(found["status"], "resting");
    let asked = server.requests().len();
    // The same again without the server, and with its date.
    let mut kept = last(None);
    assert!(kept["looked_up_at"].is_string());
    for (answer, extra) in [(&mut found, "server"), (&mut kept, "looked_up_at")] {
        answer.as_object_mut().unwrap().remove(extra);
        answer.as_object_mut().unwrap().remove("request_count");
    }
    assert_eq!(kept, found);
    // It does not stand in for a look that goes further.
    assert!(last(Some(6)).is_null());
    // The wallet that received a part was imported since.
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,external_id_kind,asset,direction,amount,fee,occurred_at,created_at,raw_json)
         VALUES('new','ws','p','sparrow','new',?1,'txid','BTC','inbound',60000000,0,'2026-02-01T00:00:00Z','fixed','{}')",
        [b.compute_txid().to_string()],
    )
    .unwrap();
    let kept = last(None);
    assert_eq!(
        (&kept["status"], &kept["returned"][0]["id"]),
        (&json!("returned"), &json!("new"))
    );
    assert_eq!(server.requests().len(), asked);
    // Without all of its observations there is nothing to judge.
    conn.execute(
        "DELETE FROM chain_analysis_observations WHERE txid=?",
        [b.compute_txid().to_string()],
    )
    .unwrap();
    assert!(last(None).is_null());
}

#[test]
fn an_answer_never_stands_in_for_another_payment_of_the_same_transaction() {
    let batch = fund(1, &[(1, 100_000), (2, 50_000)]);
    let chain = Arc::new(Chain {
        txs: vec![batch.clone()],
        ..Chain::default()
    });
    let server = http(&chain);
    let conn = book("esplora", &server.base_url(), &batch, 100_000, &[], true);
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,external_id_kind,asset,direction,amount,fee,occurred_at,created_at,raw_json)
         VALUES('other','ws','p','vault','other',?1,'txid','BTC','outbound',50000000,0,'2026-01-01T00:00:00Z','fixed','{}')",
        [batch.compute_txid().to_string()],
    )
    .unwrap();
    assert_eq!(ask(&conn, "sent", 3).unwrap()["resting_sat"], 100_000);
    assert!(plan_of(&conn, "sent", None).unwrap()["last"].is_object());
    assert!(plan_of(&conn, "other", None).unwrap()["last"].is_null());
}

#[test]
fn a_server_of_another_private_chain_is_never_asked() {
    let a = fund(1, &[(1, 100_000)]);
    let conn = book("esplora", "http://127.0.0.1:9", &a, 100_000, &[], true);
    assert_eq!(
        plan_of(&conn, "sent", None).unwrap()["server"]["name"],
        "mine"
    );
    conn.execute_batch("UPDATE backends SET config_json='{\"chain_instance_id\":\"another\"}'")
        .unwrap();
    let error = plan_of(&conn, "sent", None).unwrap_err();
    assert_eq!(error.code, "follow_unavailable");
}

#[test]
fn a_stop_counts_before_the_first_request_and_before_the_answer_is_kept() {
    let a = fund(1, &[(1, 100_000)]);
    let b = spend(&[(&a, 0)], &[(MINE, 99_000)]);
    for (read, requests) in [(0, 0), (2, 4)] {
        let chain = Arc::new(Chain {
            txs: vec![a.clone(), b.clone()],
            ..Chain::default()
        });
        let server = http(&chain);
        let url = server.base_url();
        let received = [(&b, 99_000)];
        let conn = book("esplora", &url, &a, 100_000, &received, true);
        let plan = plan_of(&conn, "sent", None).unwrap();
        let network = Network {
            stop_after: Some(read),
            ..online()
        };
        let error = look(&conn, reviewed(&plan), &network).unwrap_err();
        assert_eq!(error.code, "follow_cancelled");
        assert_eq!(server.requests().len(), requests);
        let sql = "SELECT COUNT(*) FROM chain_analysis_observations";
        let count: i64 = conn.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0);
    }
}

#[test]
fn a_stopped_lookup_asks_nothing_more_and_keeps_nothing() {
    let a = fund(1, &[(1, 100_000)]);
    let b = spend(&[(&a, 0)], &[(2, 99_000)]);
    let c = spend(&[(&b, 0)], &[(3, 98_000)]);
    let chain = Arc::new(Chain {
        txs: vec![a, b, c],
        ..Chain::default()
    });
    let server = http(&chain);
    let conn = book(
        "esplora",
        &server.base_url(),
        &chain.txs[0],
        100_000,
        &[],
        true,
    );
    let plan = plan_of(&conn, "sent", None).unwrap();
    let network = Network {
        stop_after: Some(2),
        ..online()
    };
    let error = look(&conn, reviewed(&plan), &network).unwrap_err();
    assert_eq!(error.code, "follow_cancelled");
    // The network check, the payment, its spend and the transaction behind it.
    assert_eq!(server.requests().len(), 4);
    let sql = "SELECT COUNT(*) FROM chain_analysis_observations";
    let count: i64 = conn.query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(count, 0);
}
