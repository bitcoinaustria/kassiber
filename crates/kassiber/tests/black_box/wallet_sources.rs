//! Prototype: one wallet, several sources. A Wasabi history and the keys of
//! its SegWit and Taproot accounts describe one wallet, in either order: one
//! row per transaction, no second wallet, and nothing left after deleting it.
use crate::support::Sandbox;
use kassiber_net::test_support::HandledProvider;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The published BIP 84 and BIP 86 test vector accounts.
const SEGWIT: &str = "xpub6CatWdiZiodmUeTDp8LT5or8nmbKNcuyvz7WyksVFkKB4RHwCD3XyuvPEbvqAQY3rAPshWcMLoP2fMFMKHPJ4ZeZXYVUhLv1VMrjPC7PW6V";
const TAPROOT: &str = "xpub6BgBgsespWvERF3LHQu6CnqdvfEvtMcQjYrcRzx53QJjSxarj2afYWcLteoGVky7D3UKDP9QyrLprQ3VCECoY49yfdDEHGCtMMj92pReUsQ";
const LEDGER: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
const LEDGER_SCRIPT: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
const FOREIGN: &str = "0014ffffffffffffffffffffffffffffffffffffffff";

fn run(book: &Sandbox, args: &[&str]) -> Value {
    let out = book.machine(args);
    assert_eq!(out.code, 0, "{args:?}: {}", out.text());
    out.json()["data"].clone()
}
fn txid(n: usize) -> String {
    format!("{n}a").repeat(32)
}

fn script_hash(script: &str) -> String {
    let bytes: Vec<u8> = (0..script.len() / 2)
        .map(|i| u8::from_str_radix(&script[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The owner confirms that the round's loss was the mining fee.
fn answer(book: &Sandbox, n: usize, input: &str, output: &str) {
    use kassiber_transfers::{shared_answers, Scope, SystemSources};
    let conn =
        kassiber_store::rusqlite::Connection::open(book.root.join("kassiber.sqlite3")).unwrap();
    let (workspace, profile): (String, String) = conn
        .query_row(
            "SELECT workspace_id,id FROM profiles WHERE label='Home'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let lock = kassiber_store::WriteLock::begin(&conn, "answer").unwrap();
    shared_answers::append(
        &lock,
        &Scope {
            workspace_id: &workspace,
            profile_id: &profile,
        },
        &shared_answers::Answer {
            txid: txid(n),
            own_inputs: vec![input.into()],
            own_outputs: vec![output.into()],
            residual_msat: 500_000,
            classification: "network_fee".into(),
            payment_msat: None,
            total_fee_msat: None,
            note: None,
        },
        &SystemSources,
    )
    .unwrap();
    lock.commit().unwrap();
}

/// A server that knows `txs`: `(inputs, outputs)` as `(script, sat)` lists.
type Tx = (Vec<(usize, u32, String, i64)>, Vec<(String, i64)>);
fn server(txs: Vec<Tx>) -> HandledProvider {
    let shown: Vec<Value> = txs
        .iter()
        .enumerate()
        .map(|(n, (inputs, outputs))| {
            let total = |v: Vec<i64>| v.iter().sum::<i64>();
            let fee = total(inputs.iter().map(|i| i.3).collect())
                - total(outputs.iter().map(|o| o.1).collect());
            json!({"txid": txid(n), "version": 2, "locktime": 0, "size": 200, "weight": 800, "fee": fee,
                "vin": inputs.iter().map(|(tx, vout, script, value)| json!({
                    "txid": if *tx == 99 { "ff".repeat(32) } else { txid(*tx) }, "vout": vout, "sequence": 1,
                    "scriptsig": "", "witness": [], "is_coinbase": false,
                    "prevout": {"scriptpubkey": script, "value": value}})).collect::<Vec<_>>(),
                "vout": outputs.iter().map(|(script, value)| json!({"scriptpubkey": script, "value": value})).collect::<Vec<_>>(),
                "status": {"confirmed": true, "block_height": 878_000 + n, "block_hash": "00".repeat(32),
                    "block_time": 1_736_000_000 + n * 86_400}})
        })
        .collect();
    let mut by_script: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (n, (inputs, outputs)) in txs.iter().enumerate() {
        for script in inputs
            .iter()
            .map(|i| &i.2)
            .chain(outputs.iter().map(|o| &o.0))
        {
            let list = by_script.entry(script_hash(script)).or_default();
            if !list.contains(&n) {
                list.push(n);
            }
        }
    }
    let mut coins: BTreeMap<String, Value> = BTreeMap::new();
    for (n, (_, outputs)) in txs.iter().enumerate() {
        for (vout, (script, value)) in outputs.iter().enumerate() {
            let spent = txs
                .iter()
                .any(|(inputs, _)| inputs.iter().any(|i| i.0 == n && i.1 == vout as u32));
            if !spent {
                let list = coins.entry(script_hash(script)).or_insert(json!([]));
                list.as_array_mut()
                    .unwrap()
                    .push(json!({"txid": txid(n), "vout": vout, "value": value,
                    "status": shown[n]["status"]}));
            }
        }
    }
    HandledProvider::start(move |request| {
        let path = request.target.trim_start_matches('/').to_owned();
        let parts: Vec<&str> = path.split('/').collect();
        let empty = vec![];
        let known = |hash: &str| by_script.get(hash).unwrap_or(&empty).clone();
        let body = match parts.as_slice() {
            ["scripthash", hash] => {
                let count = known(hash).len();
                json!({"chain_stats": {"tx_count": count, "funded_txo_count": count, "funded_txo_sum": 0,
                    "spent_txo_count": 0, "spent_txo_sum": 0},
                    "mempool_stats": {"tx_count": 0, "funded_txo_count": 0, "funded_txo_sum": 0,
                    "spent_txo_count": 0, "spent_txo_sum": 0}})
                .to_string()
            }
            ["scripthash", hash, "txs"] | ["scripthash", hash, "txs", "chain"] => {
                let mut list = known(hash);
                list.reverse();
                Value::Array(list.iter().map(|n| shown[*n].clone()).collect()).to_string()
            }
            ["scripthash", _, "txs", ..] => "[]".into(),
            ["scripthash", hash, "utxo"] => coins.get(*hash).cloned().unwrap_or(json!([])).to_string(),
            ["blocks", "tip", "height"] => "900000".into(),
            ["blocks", "tip", "hash"] => "11".repeat(32),
            ["block-height", "0"] => {
                "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f".into()
            }
            ["block-height", _] => "00".repeat(32),
            ["tx", id] => match shown.iter().find(|tx| tx["txid"] == **id) {
                Some(tx) => tx.to_string(),
                None => return (404, "Transaction not found".into()),
            },
            _ => {
                eprintln!("UNSERVED {path}");
                return (404, String::new());
            }
        };
        (200, body)
    })
    .unwrap()
}

#[test]
fn one_wallet_takes_a_wasabi_history_and_both_of_its_keys_in_either_order() {
    let mut outcomes = vec![];
    for file_first in [true, false] {
        let mut book = crate::desktop::book();
        book.unset("KASSIBER_NO_EGRESS");
        run(
            &book,
            &[
                "profiles",
                "create",
                "Home",
                "--tax-country",
                "generic",
                "--fiat-currency",
                "EUR",
            ],
        );
        run(&book, &["context", "set", "--profile", "Home"]);
        run(
            &book,
            &[
                "wallets", "create", "--label", "Everyday", "--kind", "wasabi",
            ],
        );
        let add_key = |name: &str, key: &str, script: &str| {
            let path = book.path(name);
            std::fs::write(&path, key).unwrap();
            run(
                &book,
                &[
                    "wallets",
                    "add-key",
                    "--wallet",
                    "Everyday",
                    "--descriptor-file",
                    path.to_str().unwrap(),
                    "--script-type",
                    script,
                ],
            )
        };
        // The history is there before the keys, or the keys before it.
        let path = book.path("history.json");
        let import = || {
            run(
                &book,
                &[
                    "wallets",
                    "import-wasabi",
                    "--wallet",
                    "Everyday",
                    "--file",
                    path.to_str().unwrap(),
                ],
            )
        };
        let history: Vec<Value> = [1_000_000, 500_000, -500, -200_300]
            .iter()
            .enumerate()
            .map(|(n, sats)| {
                json!({"tx": txid(n), "datetime": 1_736_000_000 + n * 86_400, "height": 878_000 + n,
                "amount": sats, "label": format!("label {n}"), "islikelycoinjoin": n == 2})
            })
            .collect();
        std::fs::write(&path, json!({"gethistory": history}).to_string()).unwrap();
        if file_first {
            import();
        }
        add_key("segwit.txt", SEGWIT, "p2wpkh");
        let added = add_key("taproot.txt", TAPROOT, "p2tr");
        assert_eq!(added["kind"], "descriptor");
        assert!(!added.to_string().contains(TAPROOT) && !added.to_string().contains(SEGWIT));
        run(
            &book,
            &[
                "wallets",
                "update",
                "--wallet",
                "Everyday",
                "--gap-limit",
                "5",
            ],
        );
        let mut scripts: BTreeMap<(String, i64), String> = BTreeMap::new();
        for row in run(
            &book,
            &["wallets", "derive", "--wallet", "Everyday", "--count", "2"],
        )
        .as_array()
        .unwrap()
        {
            let key = (
                row["branch_label"].as_str().unwrap().to_owned(),
                row["address_index"].as_i64().unwrap(),
            );
            scripts.insert(key, row["script_pubkey"].as_str().unwrap().to_owned());
        }
        let own = |label: &str, n: i64| scripts[&(label.to_owned(), n)].clone();
        let (segwit, taproot, change) = ("receive", "key 2 receive", "key 2 change");
        let other = |value: i64| (FOREIGN.to_owned(), value);
        // Two receipts, a round from SegWit into Taproot, a payment to the
        // owner's hardware wallet.
        let server = server(vec![
            (
                vec![(99, 0, FOREIGN.into(), 1_001_000)],
                vec![(own(segwit, 0), 1_000_000)],
            ),
            (
                vec![(99, 1, FOREIGN.into(), 501_000)],
                vec![(own(taproot, 0), 500_000)],
            ),
            (
                vec![
                    (0, 0, own(segwit, 0), 1_000_000),
                    (99, 2, FOREIGN.into(), 2_000_000),
                ],
                vec![(own(change, 0), 999_500), other(999_500), other(1_000_000)],
            ),
            (
                vec![(1, 0, own(taproot, 0), 500_000)],
                vec![(LEDGER_SCRIPT.into(), 200_000), (own(change, 1), 299_700)],
            ),
        ]);
        let url = server.base().to_owned();
        run(
            &book,
            &[
                "backends",
                "create",
                "node",
                "--kind",
                "esplora",
                "--url",
                &url,
                "--chain",
                "bitcoin",
                "--network",
                "main",
            ],
        );
        run(
            &book,
            &[
                "wallets",
                "update",
                "--wallet",
                "Everyday",
                "--backend",
                "node",
            ],
        );
        run(
            &book,
            &[
                "wallets",
                "create",
                "--label",
                "Ledger",
                "--kind",
                "address",
                "--address",
                LEDGER,
                "--backend",
                "node",
                "--chain",
                "bitcoin",
                "--network",
                "main",
            ],
        );
        let sync = || run(&book, &["wallets", "sync", "--wallet", "Everyday"]);
        sync();
        if !file_first {
            import();
        }
        run(&book, &["wallets", "sync", "--wallet", "Ledger"]);
        // Reading both again changes nothing.
        import();
        sync();
        let rows = book.query_strings(
            "SELECT w.label||' '||substr(t.external_id,1,2)||' '||t.direction||' '||(t.amount/1000)||' '||(t.fee/1000)||' '||coalesce(t.note,'')
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.excluded=0 AND w.label IN ('Everyday','Ledger') ORDER BY 1",
        );
        book.sql(
            "UPDATE transactions SET fiat_currency='EUR',fiat_rate=90000,fiat_rate_exact='90000',fiat_price_source='manual',
             fiat_value=amount*90000.0/100000000000,fiat_value_exact=printf('%.8f',amount*90000.0/100000000000)",
        );
        let held = || {
            run(&book, &["journals", "process"]);
            book.query_strings(
                "SELECT DISTINCT coalesce(substr(t.external_id,1,2),'?')||' '||coalesce(q.reason,'?')
                 FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id
                 JOIN profiles p ON p.id=t.profile_id WHERE p.label='Home' ORDER BY 1",
            )
        };
        // The only question is the round's 500 sat, and the keys answer whose
        // inputs and outputs it had.
        let asked = held();
        assert!(
            asked.contains(&"2a shared_transaction_residual_unclassified".to_owned()),
            "{asked:?}"
        );
        assert!(
            asked
                .iter()
                .all(|h| h.starts_with("2a") || h.ends_with("custody_basis_barrier")),
            "{asked:?}"
        );
        answer(
            &book,
            2,
            &format!("{}:0", txid(0)),
            &format!("{}:0", txid(2)),
        );
        assert_eq!(held(), Vec::<String>::new());
        let lines =
            book.daemon(&[json!({"request_id": "r", "kind": "ui.overview.snapshot", "args": {}})]);
        let overview: Value = serde_json::from_str(&lines[0]).unwrap();
        let holdings: Vec<String> = overview["data"]["connections"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] != "backend")
            .map(|c| {
                let sats = |key: &str| (c[key].as_f64().unwrap_or(-1.0) * 1e8).round() as i64;
                format!(
                    "{} {} {}",
                    c["label"].as_str().unwrap(),
                    sats("bookBalance"),
                    sats("chainBalance")
                )
            })
            .collect();
        assert_eq!(
            holdings,
            ["Everyday 1299200 1299200", "Ledger 200000 200000"]
        );
        outcomes.push((rows, holdings));
        // No hidden wallet behind the one the user sees.
        let wallets = || {
            book.query_strings("SELECT w.label FROM wallets w JOIN profiles p ON p.id=w.profile_id WHERE p.label='Home' ORDER BY 1")
        };
        assert_eq!(wallets(), ["Everyday", "Ledger"]);
        // Older builds would read only the first key, so they stay out.
        let marked =
            book.query_strings("SELECT id FROM schema_migration_audits WHERE id='wallet-keys-v1'");
        assert_eq!(marked, ["wallet-keys-v1"]);
        // Each source can go on its own; the last one goes with the wallet.
        let keys = || run(&book, &["wallets", "keys", "--wallet", "Everyday"]);
        let sources = keys();
        assert_eq!(sources["histories"], json!(["wasabi_bundle"]));
        assert_eq!(sources["unexplained"], 0, "{sources}");
        let ids = sources["keys"].as_array().unwrap();
        assert_eq!(ids.len(), 2);
        assert!(
            ids.iter()
                .all(|key| key["used"] == true && key["removable"] == false),
            "{sources}"
        );
        let refused = |args: &[&str], why: &str| {
            let out = book.machine(args);
            assert!(
                out.code != 0 && out.text().contains(why),
                "{args:?}: {}",
                out.text()
            );
        };
        refused(
            &[
                "wallets",
                "add-key",
                "--wallet",
                "Everyday",
                "--descriptor-file",
                book.path("taproot.txt").to_str().unwrap(),
                "--script-type",
                "p2tr",
            ],
            "already has that key",
        );
        // One of two keys alone would misstate the payments between them, also
        // once the gap limit no longer reaches what it found.
        let gap = [
            "wallets",
            "update",
            "--wallet",
            "Everyday",
            "--gap-limit",
            "1",
        ];
        run(&book, &gap);
        let used = keys()["keys"].clone();
        assert!(
            used.as_array()
                .unwrap()
                .iter()
                .all(|key| key["used"] == true),
            "{used}"
        );
        refused(
            &[
                "wallets",
                "remove-key",
                "--wallet",
                "Everyday",
                "--key",
                ids[0]["id"].as_str().unwrap(),
            ],
            "needs all of its keys",
        );
        run(
            &book,
            &["wallets", "remove-key", "--wallet", "Everyday", "--all"],
        );
        assert_eq!(keys()["keys"], json!([]));
        assert_eq!(keys()["histories"], json!(["wasabi_bundle"]));
        assert_eq!(
            book.query_strings("SELECT kind FROM wallets WHERE label='Everyday'"),
            ["wasabi"]
        );
        // Removing the keys must also keep them out of saved Undo values.
        let prior = book.query_strings(&format!(
            "SELECT DISTINCT table_name || '.' || column_name FROM import_history_changes
             WHERE instr(prior, '{SEGWIT}') OR instr(prior, '{TAPROOT}')"
        ));
        assert!(prior.is_empty(), "keys retained in {prior:?}");
        // Deleting the wallet leaves nothing behind.
        run(
            &book,
            &["wallets", "delete", "--wallet", "Everyday", "--cascade"],
        );
        assert_eq!(wallets(), ["Ledger"]);
        let dump = book.dump();
        assert!(
            !dump.contains(SEGWIT) && !dump.contains(TAPROOT),
            "keys left behind"
        );
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

/// A bare extended public key does not say its address type, and Kassiber does
/// not ask: the wallet watches every type.
#[test]
fn a_bare_key_needs_no_address_type() {
    let book = home();
    run(
        &book,
        &["wallets", "create", "--label", "Old", "--kind", "custom"],
    );
    let path = book.path("key.txt");
    std::fs::write(&path, SEGWIT).unwrap();
    let file = path.to_str().unwrap();
    let add = |args: &[&str]| {
        let base = [
            "wallets",
            "add-key",
            "--wallet",
            "Old",
            "--descriptor-file",
            file,
        ];
        book.machine(&[&base[..], args].concat())
    };
    let added = add(&[]);
    assert_eq!(added.code, 0, "{}", added.text());
    let keys = run(&book, &["wallets", "keys", "--wallet", "Old"]);
    assert_eq!(keys["takes_keys"], true);
    let key = &keys["keys"][0];
    assert_eq!(key["script_types"].as_array().unwrap().len(), 4, "{keys}");
    // The wallet's only source goes with the wallet.
    assert_eq!(key["removable"], false, "{keys}");
    assert_ne!(add(&["--script-type", "p2wpkh"]).code, 0);
}

/// An export that names its network fits a wallet of that network.
#[test]
fn a_key_export_follows_the_wallets_network() {
    let book = home();
    let create = ["wallets", "create", "--label", "Test", "--kind", "custom"];
    let scope = ["--chain", "bitcoin", "--network", "test"];
    run(&book, &[&create[..], &scope].concat());
    let path = book.path("export.json");
    let key = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    let export = json!({"descriptor": format!("wpkh({key})"), "network": "test"});
    std::fs::write(&path, export.to_string()).unwrap();
    let add = [
        "wallets",
        "add-key",
        "--wallet",
        "Test",
        "--descriptor-file",
    ];
    run(&book, &[&add[..], &[path.to_str().unwrap()]].concat());
    let keys = run(&book, &["wallets", "keys", "--wallet", "Test"]);
    assert_eq!(keys["keys"][0]["script_types"], json!(["p2wpkh"]));
}

/// With only one of the wallet's two keys the chain view is incomplete: the
/// round into the other account looks like a million sat leaving. Wasabi knows
/// both accounts, so its net change stands and the missing key is named.
#[test]
fn a_missing_key_never_overrules_the_wallets_own_history() {
    let mut book = crate::desktop::book();
    book.unset("KASSIBER_NO_EGRESS");
    run(
        &book,
        &[
            "profiles",
            "create",
            "Home",
            "--tax-country",
            "generic",
            "--fiat-currency",
            "EUR",
        ],
    );
    run(&book, &["context", "set", "--profile", "Home"]);
    run(
        &book,
        &[
            "wallets", "create", "--label", "Everyday", "--kind", "wasabi",
        ],
    );
    let history: Vec<Value> = [1_000_000, -500]
        .iter()
        .enumerate()
        .map(|(n, sats)| {
            json!({"tx": txid(n), "datetime": 1_736_000_000 + n * 86_400, "height": 878_000 + n,
            "amount": sats, "label": "", "islikelycoinjoin": n == 1})
        })
        .collect();
    let path = book.path("history.json");
    std::fs::write(&path, json!({"gethistory": history}).to_string()).unwrap();
    run(
        &book,
        &[
            "wallets",
            "import-wasabi",
            "--wallet",
            "Everyday",
            "--file",
            path.to_str().unwrap(),
        ],
    );
    let add_key = |name: &str, key: &str, script: &str| {
        let path = book.path(name);
        std::fs::write(&path, key).unwrap();
        run(
            &book,
            &[
                "wallets",
                "add-key",
                "--wallet",
                "Everyday",
                "--descriptor-file",
                path.to_str().unwrap(),
                "--script-type",
                script,
            ],
        );
    };
    add_key("segwit.txt", SEGWIT, "p2wpkh");
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "Everyday",
            "--gap-limit",
            "5",
        ],
    );
    let derive = |n: usize| {
        run(
            &book,
            &["wallets", "derive", "--wallet", "Everyday", "--count", "1"],
        )[n]["script_pubkey"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let segwit = derive(0);
    // The published BIP 86 vector's first receive script.
    let taproot = "5120a60869f0dbcf1dc659c9cecbaf8050135ea9e8cdc487053f1dc6880949dc684c".to_owned();
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(segwit.clone(), 1_000_000)],
        ),
        (
            vec![
                (0, 0, segwit, 1_000_000),
                (99, 2, FOREIGN.into(), 2_000_000),
            ],
            vec![
                (taproot, 999_500),
                (FOREIGN.into(), 999_500),
                (FOREIGN.into(), 1_000_000),
            ],
        ),
    ]);
    run(
        &book,
        &[
            "backends",
            "create",
            "node",
            "--kind",
            "esplora",
            "--url",
            server.base(),
            "--chain",
            "bitcoin",
            "--network",
            "main",
        ],
    );
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "Everyday",
            "--backend",
            "node",
        ],
    );
    let rows = || {
        book.query_strings("SELECT substr(external_id,1,2)||' '||direction||' '||((amount+fee)/1000) FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='Everyday' ORDER BY 1")
    };
    let sync = || run(&book, &["wallets", "sync", "--wallet", "Everyday"]);
    let unexplained =
        || run(&book, &["wallets", "keys", "--wallet", "Everyday"])["unexplained"].clone();
    for _ in 0..2 {
        sync();
        assert_eq!(rows(), ["0a inbound 1000000", "1a outbound 500"]);
        assert_eq!(unexplained(), 1);
    }
    // The second key explains everything.
    add_key("taproot.txt", TAPROOT, "p2tr");
    sync();
    assert_eq!(rows(), ["0a inbound 1000000", "1a outbound 500"]);
    assert_eq!(unexplained(), 0);
    // The history read after such a sync names the missing key too.
    run(
        &book,
        &["wallets", "delete", "--wallet", "Everyday", "--cascade"],
    );
    let fresh = || {
        run(
            &book,
            &[
                "wallets",
                "create",
                "--label",
                "Keys first",
                "--kind",
                "wasabi",
            ],
        )
    };
    fresh();
    let path_of = |name: &str| book.path(name).to_str().unwrap().to_owned();
    run(
        &book,
        &[
            "wallets",
            "add-key",
            "--wallet",
            "Keys first",
            "--descriptor-file",
            &path_of("segwit.txt"),
            "--script-type",
            "p2wpkh",
        ],
    );
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "Keys first",
            "--gap-limit",
            "5",
            "--backend",
            "node",
        ],
    );
    run(&book, &["wallets", "sync", "--wallet", "Keys first"]);
    let refused = book.machine(&[
        "wallets",
        "import-wasabi",
        "--wallet",
        "Keys first",
        "--file",
        path.to_str().unwrap(),
    ]);
    assert!(
        refused.text().contains("wallet_key_missing"),
        "{}",
        refused.text()
    );
}

fn home() -> Sandbox {
    let mut book = crate::desktop::book();
    book.unset("KASSIBER_NO_EGRESS");
    run(
        &book,
        &[
            "profiles",
            "create",
            "Home",
            "--tax-country",
            "generic",
            "--fiat-currency",
            "EUR",
        ],
    );
    run(&book, &["context", "set", "--profile", "Home"]);
    book
}
/// Imports a Wasabi history of `(transaction, sat)` into the wallet `label`, creating it.
fn exported(book: &Sandbox, label: &str, rows: &[(usize, i64)]) {
    let history: Vec<Value> = rows
        .iter()
        .map(|(n, sats)| {
            json!({"tx": txid(*n), "datetime": 1_736_000_000 + n * 86_400, "height": 878_000 + n,
            "amount": sats, "label": format!("{label} {n}"), "islikelycoinjoin": false})
        })
        .collect();
    let path = book.path(&format!("{label}.json"));
    std::fs::write(&path, json!({"gethistory": history}).to_string()).unwrap();
    let made = book.machine(&["wallets", "create", "--label", label, "--kind", "wasabi"]);
    assert!(
        made.code == 0 || made.text().contains("already exists"),
        "{}",
        made.text()
    );
    run(
        book,
        &[
            "wallets",
            "import-wasabi",
            "--wallet",
            label,
            "--file",
            path.to_str().unwrap(),
        ],
    );
}
fn wallets(book: &Sandbox) -> Vec<String> {
    book.query_strings(
        "SELECT w.label||' '||w.kind||' '||(SELECT count(*) FROM transactions t WHERE t.wallet_id=w.id AND t.excluded=0)
         FROM wallets w JOIN profiles p ON p.id=w.profile_id WHERE p.label='Home' ORDER BY 1",
    )
}

/// The owner imports a history and later adds the same wallet as a new one, by
/// its keys: Kassiber makes it one, keeps the first name and every note.
#[test]
fn a_wallet_added_a_second_time_joins_the_first() {
    let book = home();
    exported(&book, "Everyday", &[(0, 1_000_000), (1, -200_300)]);
    run(&book, &["journals", "process"]);
    book.sql("UPDATE transactions SET note='Salary' WHERE external_id LIKE '0a%'");
    run(
        &book,
        &[
            "wallets", "create", "--label", "My xpub", "--kind", "wasabi",
        ],
    );
    let path = book.path("segwit.txt");
    std::fs::write(&path, SEGWIT).unwrap();
    run(
        &book,
        &[
            "wallets",
            "add-key",
            "--wallet",
            "My xpub",
            "--descriptor-file",
            path.to_str().unwrap(),
            "--script-type",
            "p2wpkh",
        ],
    );
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "My xpub",
            "--gap-limit",
            "5",
        ],
    );
    let scripts = run(
        &book,
        &["wallets", "derive", "--wallet", "My xpub", "--count", "1"],
    );
    let own = |n: usize| scripts[n]["script_pubkey"].as_str().unwrap().to_owned();
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(own(0), 1_000_000)],
        ),
        (
            vec![(0, 0, own(0), 1_000_000)],
            vec![(FOREIGN.into(), 200_000), (own(1), 799_700)],
        ),
    ]);
    run(
        &book,
        &[
            "backends",
            "create",
            "node",
            "--kind",
            "esplora",
            "--url",
            server.base(),
            "--chain",
            "bitcoin",
            "--network",
            "main",
        ],
    );
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "My xpub",
            "--backend",
            "node",
        ],
    );
    run(&book, &["wallets", "sync", "--wallet", "My xpub"]);
    assert_eq!(
        wallets(&book),
        ["Everyday wasabi 2", "My xpub descriptor 2"]
    );
    let processed = run(&book, &["journals", "process"]);
    assert_eq!(
        processed["wallets_joined"][0]["wallet"], "Everyday",
        "{processed}"
    );
    assert_eq!(processed["wallets_joined"][0]["joined"], "My xpub");
    assert_eq!(wallets(&book), ["Everyday descriptor 2"]);
    let rows = || {
        book.query_strings("SELECT (t.amount/1000)||' '||(t.fee/1000)||' '||t.note FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='Everyday' ORDER BY 1")
    };
    // The history's own figure, fee inside, until the chain attests it.
    assert_eq!(rows(), ["1000000 0 Salary", "200300 0 Everyday 1"]);
    // It keeps syncing, and nothing is left to join.
    run(&book, &["wallets", "sync", "--wallet", "Everyday"]);
    assert!(run(&book, &["journals", "process"])["wallets_joined"].is_null());
    assert_eq!(rows(), ["1000000 0 Salary", "200000 300 Everyday 1"]);
    let sources = run(&book, &["wallets", "keys", "--wallet", "Everyday"]);
    assert_eq!(sources["histories"], json!(["wasabi_bundle"]));
    assert_eq!(sources["keys"].as_array().unwrap().len(), 1);
}

/// Two exports of one wallet join too; a payment between two wallets, or one
/// shared receipt, is no reason to.
#[test]
fn only_the_same_history_joins() {
    let book = home();
    exported(&book, "January", &[(0, 1_000_000), (1, -200_300)]);
    exported(
        &book,
        "December",
        &[(0, 1_000_000), (1, -200_300), (2, 5_000)],
    );
    exported(&book, "Savings", &[(1, 200_000), (3, 70_000)]);
    exported(&book, "Payout", &[(3, 70_000)]);
    run(&book, &["journals", "process"]);
    assert_eq!(
        wallets(&book),
        ["January wasabi 3", "Payout wasabi 1", "Savings wasabi 2"]
    );
}

/// Wallets the owner already worked with are not joined behind their back:
/// the reports wait, and one command merges them.
#[test]
fn wallets_in_use_are_merged_on_request() {
    let book = home();
    exported(&book, "First", &[(0, 1_000_000)]);
    exported(&book, "Second", &[(2, 5_000)]);
    run(&book, &["journals", "process"]);
    let all = [(0, 1_000_000), (1, -200_300), (2, 5_000)];
    exported(&book, "First", &all);
    exported(&book, "Second", &all);
    assert!(run(&book, &["journals", "process"])["wallets_joined"].is_null());
    assert_eq!(wallets(&book), ["First wasabi 3", "Second wasabi 0"]);
    assert!(noted(&book));
    // What both have counts once until then.
    assert_eq!(held(&book), 804_700, "{:?}", wallets(&book));
    let refused = book.machine(&["wallets", "merge", "--wallet", "Second", "--into", "Second"]);
    assert_ne!(refused.code, 0);
    let merged = run(
        &book,
        &["wallets", "merge", "--wallet", "Second", "--into", "First"],
    );
    assert_eq!(merged["label"], "First");
    assert_eq!(wallets(&book), ["First wasabi 3"]);
    assert!(!noted(&book));
}

fn csv(book: &Sandbox, label: &str, rows: &str) {
    let path = book.path(&format!("{label}.csv"));
    let body = format!("date,txid,direction,asset,amount,fee\n{rows}");
    std::fs::write(&path, body).unwrap();
    let file = path.to_str().unwrap();
    book.machine(&["wallets", "create", "--label", label, "--kind", "custom"]);
    run(
        book,
        &[
            "wallets",
            "import-csv",
            "--wallet",
            label,
            "--file",
            file,
            "--amount-includes-fee",
            "false",
        ],
    );
}
fn report(book: &Sandbox) -> Value {
    let ask = json!({"request_id": "r", "kind": "ui.report.blockers", "args": {}});
    serde_json::from_str::<Value>(&book.daemon(&[ask])[0]).unwrap()["data"].clone()
}
fn names(list: &Value) -> Vec<&str> {
    let ids = list.as_array().unwrap().iter();
    ids.filter_map(|item| item["id"].as_str()).collect()
}
fn id(book: &Sandbox, wallet: &str, n: usize) -> String {
    book.query_strings(&format!(
        "SELECT t.id FROM transactions t JOIN wallets w ON w.id=t.wallet_id
         WHERE w.label='{wallet}' AND t.external_id='{}'",
        txid(n)
    ))
    .remove(0)
}

/// Whether the report offers to merge, without holding anything back.
fn noted(book: &Sandbox) -> bool {
    let report = report(book);
    assert!(
        !names(&report["blockers"]).contains(&"wallet_twice"),
        "{report}"
    );
    names(&report["warnings"]).contains(&"wallet_twice")
}
/// The book's holdings in sat, over all wallets.
fn held(book: &Sandbox) -> i64 {
    run(book, &["journals", "process"]);
    book.query_strings(
        "SELECT (coalesce(sum(CASE WHEN t.direction='inbound' THEN t.amount ELSE -t.amount-t.fee END),0)/1000)||''
         FROM transactions t JOIN profiles p ON p.id=t.profile_id WHERE p.label='Home' AND t.excluded=0",
    )
    .remove(0)
    .parse()
    .unwrap()
}

/// Two people paid by the same payouts receive the same amounts in the same
/// transactions. That is no proof: Kassiber mentions it and changes nothing.
#[test]
fn shared_receipts_are_mentioned_and_never_joined() {
    let book = home();
    exported(&book, "Mine", &[(0, 70_000), (1, 70_000)]);
    exported(&book, "Partner", &[(0, 70_000), (1, 70_000), (3, 5_000)]);
    assert!(run(&book, &["journals", "process"])["wallets_joined"].is_null());
    assert_eq!(wallets(&book), ["Mine wasabi 2", "Partner wasabi 3"]);
    assert!(noted(&book));
}

/// A longer export of a wallet in use brings its new transactions and touches
/// nothing the owner stated or reviewed.
#[test]
fn a_join_leaves_the_wallet_in_use_as_it_is() {
    let book = home();
    exported(
        &book,
        "First",
        &[(0, 1_000_000), (1, -200_300), (3, -100_300), (5, 777)],
    );
    exported(&book, "Other", &[(4, 100_000)]);
    let price = |rate: &str, source: &str| {
        book.sql(&format!(
            "UPDATE transactions SET fiat_currency='EUR',fiat_rate={rate},fiat_rate_exact='{rate}',
             fiat_price_source='{source}' WHERE fiat_rate IS NULL"
        ))
    };
    price("90000", "manual");
    let (out, into) = (id(&book, "First", 3), id(&book, "Other", 4));
    run(
        &book,
        &["transfers", "pair", "--tx-out", &out, "--tx-in", &into],
    );
    book.sql(&format!(
        "UPDATE transactions SET note='Salary' WHERE external_id='{}';
         UPDATE transactions SET excluded=1 WHERE external_id='{}'",
        txid(0),
        txid(5)
    ));
    run(&book, &["journals", "process"]);
    let blocked = names(&report(&book)["blockers"]).join(" ");
    let stated = || {
        book.query_strings(&format!(
            "SELECT t.id||t.amount||' '||t.excluded||' '||t.note||' '||t.fiat_rate_exact||' '||t.fiat_price_source
             FROM transactions t JOIN wallets w ON w.id=t.wallet_id
             WHERE w.label='First' AND t.external_id<>'{}' ORDER BY 1",
            txid(6)
        ))
    };
    let legs = || {
        book.query_strings(
        "SELECT l.role||' '||coalesce(l.wallet_id,'-')||' '||coalesce(l.transaction_id,'-') FROM custody_component_legs l ORDER BY 1")
    };
    let before = (stated(), legs());
    exported(
        &book,
        "Second",
        &[
            (0, 1_000_000),
            (1, -200_300),
            (3, -100_300),
            (5, 777),
            (6, 9_000),
        ],
    );
    price("1", "import");
    let processed = run(&book, &["journals", "process"]);
    assert_eq!(
        processed["wallets_joined"][0]["joined"], "Second",
        "{processed}"
    );
    assert_eq!((stated(), legs()), before);
    assert_eq!(wallets(&book), ["First wasabi 4", "Other wasabi 1"]);
    assert_eq!(names(&report(&book)["blockers"]).join(" "), blocked);
}

/// What the owner did in both wallets, an amount they state differently, or
/// rows nobody can match keep them apart and whole. Their coins still count
/// once, in either order, and again when one of the wallets goes.
#[test]
fn wallets_that_cannot_join_stay_whole() {
    let line = |n: usize, way: &str, amount: &str| {
        format!(
            "2025-01-0{}T10:00:00Z,{},{way},BTC,{amount},0\n",
            n + 1,
            txid(n)
        )
    };
    let both = line(0, "inbound", "0.01") + &line(1, "outbound", "0.002");
    let no_txid = "2025-01-08T10:00:00Z,,inbound,BTC,0.0005,0\n";
    let mark = |book: &Sandbox, wallet: &str| {
        let row = id(book, wallet, 1);
        run(
            book,
            &["loans", "mark", "--txid", &row, "--as", "collateral"],
        );
    };
    let cases: [(&str, String, String, i64); 4] = [
        ("reviewed", both.clone(), both.clone(), 800_000),
        (
            "amount",
            both.clone() + &line(2, "inbound", "0.003"),
            both.clone() + &line(2, "inbound", "0.004"),
            1_100_000,
        ),
        (
            "no txid",
            both.clone() + no_txid,
            both.clone() + no_txid,
            850_000,
        ),
        (
            "batch",
            both.clone() + &line(1, "outbound", "0.001"),
            both.clone() + &line(1, "outbound", "0.001"),
            700_000,
        ),
    ];
    for (case, first, second, sats) in cases {
        let book = home();
        csv(&book, "First", &first);
        csv(&book, "Second", &second);
        if case == "reviewed" {
            mark(&book, "First");
            mark(&book, "Second");
        }
        let kept = || {
            book.query_strings(
                "SELECT w.label||' '||count(*) FROM transactions t JOIN wallets w ON w.id=t.wallet_id
                 WHERE w.label IN ('First','Second') GROUP BY w.label ORDER BY w.label",
            )
        };
        let before = kept();
        assert_eq!(held(&book), sats, "{case}: {:?}", wallets(&book));
        let refused = book.machine(&["wallets", "merge", "--wallet", "Second", "--into", "First"]);
        let why = refused.text();
        assert!(why.contains("wallet_in_review"), "{case}: {why}");
        assert_eq!(kept(), before, "{case}");
        assert!(noted(&book), "{case}");
        // Nothing moves on another run, and the copy counts once it is alone.
        assert_eq!(held(&book), sats, "{case}");
        run(
            &book,
            &["wallets", "delete", "--wallet", "First", "--cascade"],
        );
        let alone = if case == "amount" {
            sats + 100_000
        } else {
            sats
        };
        assert_eq!(held(&book), alone, "{case}: {:?}", wallets(&book));
    }
}

/// The owner worked with both the imported history and the synced keys of one
/// wallet. Balance, book and coins still state it once.
#[test]
fn a_synced_wallet_and_its_history_in_use_count_once() {
    let book = home();
    let path = book.path("segwit.txt");
    std::fs::write(&path, SEGWIT).unwrap();
    let file = path.to_str().unwrap();
    run(
        &book,
        &["wallets", "create", "--label", "Keys", "--kind", "wasabi"],
    );
    let add = [
        "wallets",
        "add-key",
        "--wallet",
        "Keys",
        "--descriptor-file",
        file,
        "--script-type",
        "p2wpkh",
    ];
    run(&book, &add);
    let derived = run(
        &book,
        &["wallets", "derive", "--wallet", "Keys", "--count", "1"],
    );
    let own = |n: usize, of: &str| derived[n][of].as_str().unwrap().to_owned();
    let script = |n: usize| own(n, "script_pubkey");
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(script(0), 1_000_000)],
        ),
        (
            vec![(0, 0, script(0), 1_000_000)],
            vec![(FOREIGN.into(), 200_000), (script(1), 799_700)],
        ),
    ]);
    let url = server.base();
    run(
        &book,
        &[
            "backends",
            "create",
            "node",
            "--kind",
            "esplora",
            "--url",
            url,
            "--chain",
            "bitcoin",
            "--network",
            "main",
        ],
    );
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "Keys",
            "--backend",
            "node",
            "--gap-limit",
            "5",
        ],
    );
    run(&book, &["wallets", "sync", "--wallet", "Keys"]);
    let history = path.with_file_name("history.json");
    let row = |n: usize, sats: i64| {
        json!({"tx": txid(n), "datetime": 1_736_000_000 + n * 86_400, "height": 878_000 + n,
            "amount": sats, "label": "", "islikelycoinjoin": false})
    };
    let coin = json!({"txid": txid(1), "index": 1, "amount": 799_700, "address": own(1, "address"),
        "anonymityScore": 1, "confirmed": true, "confirmations": 9, "keyPath": "84'/0'/0'/1/0"});
    let bundle = json!({"gethistory": [row(0, 1_000_000), row(1, -200_300)], "listcoins": [coin]});
    std::fs::write(&history, bundle.to_string()).unwrap();
    run(
        &book,
        &[
            "wallets", "create", "--label", "History", "--kind", "wasabi",
        ],
    );
    let import = ["wallets", "import-wasabi", "--wallet", "History", "--file"];
    run(&book, &[&import[..], &[history.to_str().unwrap()]].concat());
    // A price of the owner's own in both.
    book.sql(
        "UPDATE transactions SET fiat_currency='EUR',fiat_rate=90000,fiat_rate_exact='90000',fiat_price_source='manual'",
    );
    assert_eq!(held(&book), 799_700, "{:?}", wallets(&book));
    let blocked = report(&book)["blockers"].clone();
    assert!(names(&blocked).is_empty(), "{blocked}");
    let lines =
        book.daemon(&[json!({"request_id": "r", "kind": "ui.overview.snapshot", "args": {}})]);
    let overview = &serde_json::from_str::<Value>(&lines[0]).unwrap()["data"];
    let sats = |v: &Value| (v.as_f64().unwrap_or(0.0) * 1e8).round() as i64;
    let shown: i64 = overview["connections"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["kind"] != "backend")
        .map(|c| sats(&c["balance"]))
        .sum();
    assert_eq!(shown, 799_700, "{overview}");
}

// ---- One wallet in two entries the owner worked with -------------------------------------------

/// A note of the owner's own, so the entry cannot dissolve.
fn touch(book: &Sandbox, wallet: &str) {
    let row = id(book, wallet, 0);
    let note = format!("mine in {wallet}");
    let set = ["metadata", "records", "note", "set", "--transaction"];
    run(book, &[&set[..], &[&row, "--note", &note]].concat());
}
fn priced(book: &Sandbox) {
    book.sql(
        "UPDATE transactions SET fiat_currency='EUR',fiat_rate=90000,fiat_rate_exact='90000',fiat_price_source='manual',
         pricing_source_kind='manual_override',pricing_quality='exact' WHERE fiat_rate IS NULL",
    );
}
/// A wallet of one key; its first receiving and change `(script, address)`.
fn keyed(book: &Sandbox, label: &str, key: &str, kind: &str) -> Vec<(String, String)> {
    let config =
        json!({"descriptor": format!("{kind}({key}/<0;1>/*)"), "gap_limit": 5}).to_string();
    let create = ["wallets", "create", "--kind", "descriptor", "--label"];
    run(book, &[&create[..], &[label, "--config", &config]].concat());
    let derive = ["wallets", "derive", "--count", "1", "--wallet", label];
    let rows = run(book, &derive);
    let text = |n: usize, of: &str| rows[n][of].as_str().unwrap().to_owned();
    (0..2)
        .map(|n| (text(n, "script_pubkey"), text(n, "address")))
        .collect()
}
fn synced(book: &Sandbox, url: &str, wallets: &[&str]) {
    let create = ["backends", "create", "node", "--kind", "esplora", "--url"];
    let scope = ["--chain", "bitcoin", "--network", "main"];
    run(book, &[&create[..], &[url], &scope].concat());
    for wallet in wallets {
        let update = ["wallets", "update", "--backend", "node", "--wallet", wallet];
        run(book, &update);
        run(book, &["wallets", "sync", "--wallet", wallet]);
    }
}
/// `(transaction, output, sat, address)`.
type Coin<'a> = (usize, u32, i64, &'a str);
fn bundle(book: &Sandbox, label: &str, rows: &[(usize, i64)], coins: &[Coin<'_>]) {
    let rows: Vec<Value> = rows
        .iter()
        .map(|(n, sats)| {
            json!({"tx": txid(*n), "datetime": 1_736_000_000 + n * 86_400, "height": 878_000 + n,
            "amount": sats, "label": "", "islikelycoinjoin": false})
        })
        .collect();
    let coins: Vec<Value> = coins
        .iter()
        .map(|(n, index, sats, address)| {
            json!({"txid": txid(*n), "index": index, "amount": sats, "address": address,
            "anonymityScore": 1, "confirmed": true, "confirmations": 9, "keyPath": "84'/0'/0'/0/0"})
        })
        .collect();
    let path = book.path(&format!("{label}.json"));
    let body = json!({"gethistory": rows, "listcoins": coins}).to_string();
    std::fs::write(&path, body).unwrap();
    book.machine(&["wallets", "create", "--label", label, "--kind", "wasabi"]);
    let import = ["wallets", "import-wasabi", "--wallet", label, "--file"];
    run(book, &[&import[..], &[path.to_str().unwrap()]].concat());
}
/// The same sum on every run, and no run that changes the book again.
fn settles(book: &Sandbox, sats: i64, what: &str) {
    let version =
        || book.query_strings("SELECT journal_input_version||'' FROM profiles WHERE label='Home'");
    assert_eq!(held(book), sats, "{what}: {:?}", wallets(book));
    let settled = version();
    assert_eq!(held(book), sats, "{what}, again: {:?}", wallets(book));
    assert_eq!(
        version(),
        settled,
        "{what}: a run without news changed the book"
    );
}
fn two_in_use(book: &Sandbox) {
    exported(book, "First", &[(0, 1_000_000), (1, -200_300)]);
    exported(book, "Second", &[(0, 1_000_000), (1, -200_300)]);
    priced(book);
    touch(book, "First");
    touch(book, "Second");
}

/// Only a listed coin proves these are one wallet. The list gives way to the
/// keys, and the proof stays.
#[test]
fn the_proof_outlives_the_coin_list() {
    let book = home();
    let own = keyed(&book, "Keys", SEGWIT, "wpkh");
    let paid = |n: u32, sats: i64| {
        (
            vec![(99, n, FOREIGN.into(), sats + 1_000)],
            vec![(own[0].0.clone(), sats)],
        )
    };
    let server = server(vec![paid(0, 1_000_000), paid(1, 500_000)]);
    synced(&book, server.base(), &["Keys"]);
    let import = || {
        let address = own[0].1.as_str();
        let coins = [(0, 0, 1_000_000, address), (1, 0, 500_000, address)];
        bundle(&book, "History", &[(0, 1_000_000), (1, 500_000)], &coins);
    };
    import();
    priced(&book);
    touch(&book, "Keys");
    touch(&book, "History");
    settles(&book, 1_500_000, "both");
    import();
    settles(&book, 1_500_000, "read again");
    assert!(noted(&book));
}

#[test]
fn an_archived_entry_still_counts_once() {
    for wallet in ["First", "Second"] {
        let book = home();
        two_in_use(&book);
        settles(&book, 799_700, "both");
        let archive = ["wallets", "update", "--config", "{\"deprecated\":true}"];
        run(&book, &[&archive[..], &["--wallet", wallet]].concat());
        settles(&book, 799_700, wallet);
    }
}

/// Leaving out a transaction means the transaction, whichever copy counts.
#[test]
fn an_exclusion_holds_for_both_entries() {
    for wallet in ["First", "Second"] {
        let book = home();
        two_in_use(&book);
        // Before the first run nobody has decided which copy counts.
        if wallet == "First" {
            settles(&book, 799_700, "both");
        }
        let row = id(&book, wallet, 0);
        run(
            &book,
            &[
                "metadata",
                "exclude",
                "--transaction",
                &row,
                "--reason",
                "spam",
            ],
        );
        settles(&book, -200_300, wallet);
        run(&book, &["metadata", "include", "--transaction", &row]);
        settles(&book, 799_700, wallet);
    }
}

/// The keys speak for the wallet. What the owner stated on the history's copy
/// holds there too; a contradiction waits for the owner.
#[test]
fn the_owners_facts_follow_the_counted_copy() {
    let book = home();
    let own = keyed(&book, "Keys", SEGWIT, "wpkh");
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(own[0].0.clone(), 1_000_000)],
        ),
        (
            vec![(0, 0, own[0].0.clone(), 1_000_000)],
            vec![(FOREIGN.into(), 200_000), (own[1].0.clone(), 799_700)],
        ),
    ]);
    exported(&book, "History", &[(0, 1_000_000), (1, -200_300)]);
    priced(&book);
    let kind = |wallet: &str, kind: &str| {
        let set = ["metadata", "records", "kind", "set", "--transaction"];
        run(
            &book,
            &[&set[..], &[&id(&book, wallet, 0), "--kind", kind]].concat(),
        );
    };
    kind("History", "income");
    settles(&book, 799_700, "history alone");
    synced(&book, server.base(), &["Keys"]);
    touch(&book, "Keys");
    settles(&book, 799_700, "both");
    let counted = || {
        book.query_strings(
            "SELECT DISTINCT w.label||' '||j.entry_type FROM journal_entries j
             JOIN wallets w ON w.id=j.wallet_id ORDER BY 1",
        )
    };
    // Receipt, income and spend meet in one entry, at the owner's price.
    assert_eq!(
        counted(),
        ["Keys acquisition", "Keys disposal", "Keys income"]
    );
    let blockers = report(&book)["blockers"].clone();
    assert!(names(&blockers).is_empty(), "{blockers}");
    // The history shows it like an edit of the owner's own, with both values.
    assert_eq!(
        book.query_strings(
            "SELECT f.field||' '||f.before_value||' '||f.after_value FROM transaction_edit_fields f
             JOIN transaction_edit_events e ON e.id=f.event_id
             WHERE e.reason LIKE 'Auto-resolved: stated on%' AND f.field='kind'"
        ),
        ["kind null \"income\""]
    );
    // A correction where it was stated follows, too.
    kind("History", "deposit");
    settles(&book, 799_700, "corrected");
    assert!(!counted().contains(&"Keys income".to_owned()));
    kind("History", "income");
    settles(&book, 799_700, "back");
    // The owner's later word on the counted copy stands.
    kind("Keys", "deposit");
    settles(&book, 799_700, "changed");
    assert!(!counted().contains(&"Keys income".to_owned()));
}

/// A file that calls a receipt income says something the other entry does not
/// know. It holds whether the two become one entry or count once.
#[test]
fn what_a_file_calls_a_receipt_is_kept() {
    let file = |book: &Sandbox, label: &str, kind: &str| {
        let path = book.path(&format!("{label}.csv"));
        let body = format!(
            "date,txid,direction,asset,amount,fee,kind\n\
             2025-01-04T14:13:20Z,{},inbound,BTC,0.01,0,{kind}\n\
             2025-01-05T14:13:20Z,{},outbound,BTC,0.002003,0,withdrawal\n",
            txid(0),
            txid(1)
        );
        std::fs::write(&path, body).unwrap();
        run(
            book,
            &["wallets", "create", "--label", label, "--kind", "custom"],
        );
        let import = ["wallets", "import-csv", "--wallet", label, "--file"];
        run(book, &[&import[..], &[path.to_str().unwrap()]].concat());
        book.sql(
            "UPDATE transactions SET fiat_currency='EUR',fiat_rate=90000,fiat_rate_exact='90000',
             fiat_price_source='import' WHERE fiat_rate IS NULL",
        );
    };
    let entries = |book: &Sandbox| {
        book.query_strings(
            "SELECT DISTINCT w.label||' '||j.entry_type FROM journal_entries j
             JOIN wallets w ON w.id=j.wallet_id ORDER BY 1",
        )
    };
    let all = ["First acquisition", "First disposal", "First income"];
    for in_use in [false, true] {
        let book = home();
        exported(&book, "First", &[(0, 1_000_000), (1, -200_300)]);
        file(&book, "Ledger", "Income");
        if in_use {
            touch(&book, "First");
            touch(&book, "Ledger");
        }
        settles(&book, 799_700, "both");
        assert_eq!(wallets(&book).len(), 1 + usize::from(in_use));
        assert_eq!(entries(&book), all, "in use: {in_use}");
        if in_use {
            // It can be undone like any edit, and stays undone.
            let event = book.query_strings(
                "SELECT e.id FROM transaction_edit_events e JOIN transaction_edit_fields f
                 ON f.event_id=e.id WHERE f.field='kind' AND f.after_value='\"income\"'",
            );
            let row = id(&book, "First", 0);
            run(
                &book,
                &[
                    "metadata",
                    "records",
                    "history",
                    "revert",
                    "--transaction",
                    &row,
                    "--event",
                    &event[0],
                ],
            );
            settles(&book, 799_700, "undone");
            assert!(!entries(&book).contains(&"First income".to_owned()));
        }
        let blockers = report(&book)["blockers"].clone();
        assert!(names(&blockers).is_empty(), "{blockers}");
    }
    // Two that say it apart beside an entry that says nothing do not outvote
    // each other, on no run.
    for in_use in [false, true] {
        let book = home();
        exported(&book, "First", &[(0, 1_000_000), (1, -200_300)]);
        file(&book, "Ledger", "income");
        file(&book, "Other", "gift");
        if in_use {
            for wallet in ["First", "Ledger", "Other"] {
                touch(&book, wallet);
            }
        }
        for run in ["first run", "second run"] {
            settles(&book, 799_700, run);
            // The entry that says nothing takes up one of them, not both.
            assert_eq!(wallets(&book).len(), 2 + usize::from(in_use));
            let blockers = report(&book)["blockers"].clone();
            let blockers = names(&blockers);
            assert!(blockers.contains(&"wallet_twice_conflict"), "{run}");
        }
    }
    // Two files that say it apart stay two entries and wait for the owner.
    let book = home();
    file(&book, "First", "income");
    file(&book, "Second", "gift");
    settles(&book, 799_700, "apart");
    assert_eq!(wallets(&book).len(), 2);
    let blockers = report(&book)["blockers"].clone();
    assert!(
        names(&blockers).contains(&"wallet_twice_conflict"),
        "{blockers}"
    );
}

/// A file may state a send with its fee inside the amount. What left the
/// wallet decides whether it is the observed one.
#[test]
fn a_fee_inside_the_amount_is_not_counted_twice() {
    let book = home();
    let own = keyed(&book, "Keys", SEGWIT, "wpkh");
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(own[0].0.clone(), 1_000_000)],
        ),
        (
            vec![(0, 0, own[0].0.clone(), 1_000_000)],
            vec![(FOREIGN.into(), 200_000), (own[1].0.clone(), 799_700)],
        ),
    ]);
    synced(&book, server.base(), &["Keys"]);
    let path = book.path("sends.csv");
    let import = |amount: &str, fee: &str| {
        let body = format!(
            "date,txid,direction,asset,amount,fee\n2025-01-05T14:13:20Z,{},outbound,BTC,{amount},{fee}\n",
            txid(1)
        );
        std::fs::write(&path, body).unwrap();
        let file = path.to_str().unwrap();
        book.machine(&[
            "wallets",
            "import-csv",
            "--wallet",
            "Keys",
            "--file",
            file,
            "--amount-includes-fee",
            "true",
        ])
    };
    // 200,100 sat left the wallet here, not 200,300.
    let other = import("0.002001", "0.000002");
    assert_ne!(other.code, 0, "{}", other.text());
    let same = import("0.002003", "0.000003");
    assert_eq!(same.code, 0, "{}", same.text());
    assert_eq!(wallets(&book), ["Keys descriptor 2"]);
    assert_eq!(held(&book), 799_700);
}

#[test]
fn duplicate_wallets_must_agree_on_loan_interest() {
    for second in ["0", "1000", "2000"] {
        let book = home();
        two_in_use(&book);
        for (wallet, interest) in [("First", "1000"), ("Second", second)] {
            run(
                &book,
                &[
                    "loans",
                    "mark",
                    "--txid",
                    &id(&book, wallet, 1),
                    "--as",
                    "principal-repaid",
                    "--interest-msat",
                    interest,
                ],
            );
        }
        run(&book, &["journals", "process"]);
        let blockers = report(&book)["blockers"].clone();
        assert_eq!(
            names(&blockers).contains(&"wallet_twice_conflict"),
            second != "1000",
            "{second} {blockers}"
        );
    }
}

#[test]
fn contradicting_facts_wait_for_the_owner() {
    let book = home();
    two_in_use(&book);
    for (wallet, kind) in [("First", "income"), ("Second", "deposit")] {
        let set = ["metadata", "records", "kind", "set", "--transaction"];
        run(
            &book,
            &[&set[..], &[&id(&book, wallet, 0), "--kind", kind]].concat(),
        );
    }
    settles(&book, 799_700, "both");
    let blockers = report(&book)["blockers"].clone();
    assert!(
        names(&blockers).contains(&"wallet_twice_conflict"),
        "{blockers}"
    );
}

/// Wasabi states one change for a round between two accounts that are wallets
/// of their own here. New ones become one wallet; ones in use count once.
#[test]
fn a_history_and_its_two_accounts_are_one_wallet() {
    for in_use in [false, true] {
        let book = home();
        let segwit = keyed(&book, "Segwit", SEGWIT, "wpkh");
        let taproot = keyed(&book, "Taproot", TAPROOT, "tr");
        let (own, change) = (&segwit[0].0, &segwit[1].0);
        let server = server(vec![
            (
                vec![(99, 0, FOREIGN.into(), 1_001_000)],
                vec![(own.clone(), 1_000_000)],
            ),
            (
                vec![(0, 0, own.clone(), 1_000_000)],
                vec![(taproot[0].0.clone(), 999_500)],
            ),
            (
                vec![(99, 3, FOREIGN.into(), 301_000)],
                vec![(own.clone(), 300_000)],
            ),
            (
                vec![(2, 0, own.clone(), 300_000)],
                vec![(FOREIGN.into(), 100_000), (change.clone(), 199_700)],
            ),
        ]);
        synced(&book, server.base(), &["Segwit", "Taproot"]);
        if in_use {
            priced(&book);
            touch(&book, "Segwit");
            settles(&book, 1_199_200, "accounts");
        }
        let all = [(0, 1_000_000), (1, -500), (2, 300_000), (3, -100_300)];
        bundle(&book, "Wasabi", &all, &[]);
        priced(&book);
        settles(&book, 1_199_200, "with the history");
        let entries = wallets(&book).len();
        assert_eq!(entries, if in_use { 3 } else { 1 }, "{:?}", wallets(&book));
        let blockers = report(&book)["blockers"].clone();
        assert!(names(&blockers).is_empty(), "{in_use}: {blockers}");
    }
}

/// One file names a payment only by its time and amount, the other by its id.
#[test]
fn a_payment_without_an_id_is_the_one_with_it() {
    let book = home();
    let line = |day: usize, id: &str, way: &str, amount: &str| {
        format!("2025-01-0{day}T10:00:00Z,{id},{way},BTC,{amount},0\n")
    };
    let both = line(1, &txid(0), "inbound", "0.01") + &line(2, &txid(1), "outbound", "0.002");
    csv(
        &book,
        "File",
        &(both.clone() + &line(3, "", "inbound", "0.0005")),
    );
    csv(
        &book,
        "Full",
        &(both + &line(3, &txid(2), "inbound", "0.0005")),
    );
    settles(&book, 850_000, "both");
}

/// An entry the owner sorted into its own account, or whose source the other
/// one cannot take, stays. It never stops the processing.
#[test]
fn what_cannot_move_stays_an_entry() {
    let rows = [(0, 1_000_000), (1, -200_300)];
    let book = home();
    let account = ["accounts", "create", "--code", "biz", "--label", "Business"];
    run(
        &book,
        &[&account[..], &["--type", "asset", "--asset", "BTC"]].concat(),
    );
    exported(&book, "First", &rows);
    let create = ["wallets", "create", "--kind", "wasabi", "--account", "biz"];
    run(&book, &[&create[..], &["--label", "Second"]].concat());
    exported(&book, "Second", &rows);
    // The other way round nothing is lost: the plain entry moves.
    settles(&book, 799_700, "accounts");
    assert_eq!(wallets(&book), ["Second wasabi 2"]);

    let book = home();
    let line = |day: usize, way: &str, amount: &str| {
        let id = txid(day - 1);
        format!("2025-01-0{day}T10:00:00Z,{id},{way},BTC,{amount},0\n")
    };
    let path = book.path("x.csv");
    let body = line(1, "inbound", "0.01") + &line(2, "outbound", "0.002003");
    std::fs::write(
        &path,
        format!("date,txid,direction,asset,amount,fee\n{body}"),
    )
    .unwrap();
    let file = path.to_str().unwrap();
    let config = json!({ "xpub": SEGWIT }).to_string();
    let create = ["wallets", "create", "--kind", "xpub", "--label", "Bare"];
    let source = ["--source-file", file, "--source-format", "csv"];
    run(
        &book,
        &[&create[..], &["--config", &config], &source].concat(),
    );
    run(
        &book,
        &["wallets", "import-csv", "--wallet", "Bare", "--file", file],
    );
    exported(&book, "File", &rows);
    settles(&book, 799_700, "a key without its type");
}

/// Another own wallet that one in two entries pays stays a wallet of its own,
/// also once an earlier run has left the copies out.
#[test]
fn an_own_wallet_paid_from_two_entries_stays_apart() {
    let book = home();
    let own = keyed(&book, "Keys", SEGWIT, "wpkh");
    let savings = keyed(&book, "Savings", TAPROOT, "tr");
    let server = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 1_001_000)],
            vec![(own[0].0.clone(), 1_000_000)],
        ),
        (
            vec![(0, 0, own[0].0.clone(), 1_000_000)],
            vec![(savings[0].0.clone(), 200_000), (own[1].0.clone(), 799_700)],
        ),
    ]);
    synced(&book, server.base(), &["Keys", "Savings"]);
    bundle(&book, "History", &[(0, 1_000_000), (1, -200_300)], &[]);
    priced(&book);
    for wallet in ["Keys", "History"] {
        touch(&book, wallet);
    }
    settles(&book, 999_700, "paid");
    let list = wallets(&book);
    assert_eq!(list.len(), 3, "{list:?}");
    assert!(
        list.contains(&"Savings descriptor 1".to_owned()),
        "{list:?}"
    );
    settles(&book, 999_700, "and later");
}

/// One payout to three own wallets can add up. That proves nothing.
#[test]
fn a_payout_that_adds_up_joins_nothing() {
    let book = home();
    let a = keyed(&book, "Cold A", SEGWIT, "wpkh");
    let b = keyed(&book, "Cold B", TAPROOT, "tr");
    let server = server(vec![(
        vec![(99, 0, FOREIGN.into(), 1_001_000)],
        vec![
            (FOREIGN.into(), 500_000),
            (a[0].0.clone(), 250_000),
            (b[0].0.clone(), 250_000),
        ],
    )]);
    synced(&book, server.base(), &["Cold A", "Cold B"]);
    bundle(&book, "Wasabi", &[(0, 500_000), (1, 30_000)], &[]);
    settles(&book, 1_030_000, "paid at once");
    assert_eq!(wallets(&book).len(), 3);
}

/// The price a file stated moves with its rows, and a key nobody can read
/// keeps an entry apart without stopping the book.
#[test]
fn a_join_keeps_file_prices_and_survives_a_damaged_key() {
    let book = home();
    exported(&book, "History", &[(0, 1_000_000), (1, -200_300)]);
    let line = |day: usize, way: &str, amount: &str| {
        let id = txid(day - 1);
        format!("2025-01-0{day}T10:00:00Z,{id},{way},BTC,{amount},0,EUR,90000\n")
    };
    let path = book.path("priced.csv");
    let head = "date,txid,direction,asset,amount,fee,fiat_currency,fiat_rate\n";
    let body = line(1, "inbound", "0.01") + &line(2, "outbound", "0.002003");
    std::fs::write(&path, head.to_owned() + &body).unwrap();
    let create = ["wallets", "create", "--kind", "custom", "--label", "Priced"];
    run(&book, &create);
    let import = ["wallets", "import-csv", "--wallet", "Priced", "--file"];
    run(&book, &[&import[..], &[path.to_str().unwrap()]].concat());
    settles(&book, 799_700, "joined");
    assert_eq!(wallets(&book), ["History wasabi 2"]);
    let rates = book.query_strings(
        "SELECT DISTINCT fiat_rate_exact FROM transactions WHERE fiat_rate_exact IS NOT NULL",
    );
    assert_eq!(rates, ["90000"]);

    keyed(&book, "Damaged", SEGWIT, "wpkh");
    exported(&book, "Again", &[(0, 1_000_000), (1, -200_300)]);
    book.sql(
        "UPDATE transactions SET wallet_id=(SELECT id FROM wallets WHERE label='Damaged')
           WHERE wallet_id=(SELECT id FROM wallets WHERE label='Again');
         UPDATE wallets SET config_json=replace(config_json,'xpub6','xpub7') WHERE label='Damaged'",
    );
    assert_eq!(held(&book), 799_700, "{:?}", wallets(&book));
}

/// Three entries in use: what one states reaches the counted row and stays,
/// whatever the third leaves blank. Two spellings of a price are one price.
#[test]
fn a_blank_third_entry_clears_nothing() {
    let book = home();
    let rows = [(0, 1_000_000), (1, -200_300)];
    for wallet in ["First", "Second", "Third"] {
        exported(&book, wallet, &rows);
    }
    priced(&book);
    book.sql("UPDATE transactions SET fiat_rate_exact='90000.00' WHERE wallet_id=(SELECT id FROM wallets WHERE label='Third')");
    for wallet in ["First", "Second", "Third"] {
        touch(&book, wallet);
    }
    let row = id(&book, "Second", 0);
    let set = ["metadata", "records", "kind", "set", "--transaction", &row];
    run(&book, &[&set[..], &["--kind", "income"]].concat());
    for run_ in ["first", "second"] {
        settles(&book, 799_700, run_);
        let income = book
            .query_strings("SELECT count(*)||'' FROM journal_entries WHERE entry_type='income'");
        assert_eq!(income, ["1"], "{run_}");
    }
    let blockers = report(&book)["blockers"].clone();
    assert!(names(&blockers).is_empty(), "{blockers}");
}

/// Undoing a later import takes back what that run created, not the rows the
/// wallet had before.
#[test]
fn undoing_a_joined_import_keeps_the_older_rows() {
    let book = home();
    let both = format!(
        "2025-01-04T14:13:20Z,{},inbound,BTC,0.01,0\n2025-01-05T14:13:20Z,{},outbound,BTC,0.002,0\n",
        txid(0),
        txid(1)
    );
    csv(&book, "First", &both);
    touch(&book, "First");
    let more = format!("2025-01-06T14:13:20Z,{},inbound,BTC,0.003,0\n", txid(2));
    csv(&book, "Second", &(both + &more));
    settles(&book, 1_100_000, "joined");
    assert_eq!(wallets(&book), ["First custom 3"]);
    let batch = book
        .query_strings("SELECT id FROM import_batches ORDER BY imported_at DESC,rowid DESC")
        .remove(0);
    let plan = run(&book, &["imports", "rollback", "--batch", &batch]);
    let digest = plan["plan_digest"].as_str().unwrap();
    let confirm = ["--confirm", "--plan-digest", digest];
    run(
        &book,
        &[&["imports", "rollback", "--batch", &batch][..], &confirm].concat(),
    );
    settles(&book, 800_000, "undone");
    let note = book.query_strings("SELECT note FROM transactions WHERE note LIKE 'mine%'");
    assert_eq!(note, ["mine in First"]);
}

fn file_coins(book: &Sandbox, label: &str, changes: &[i64], coins: Vec<Value>, round: bool) {
    let history: Vec<_> = changes
        .iter()
        .enumerate()
        .map(|(n, amount)| {
            json!({
                "tx":txid(n),"datetime":1_736_000_000 + n*86_400,"height":878_000+n,
                "amount":amount,"islikelycoinjoin":round && n>0
            })
        })
        .collect();
    let path = book.path("rounds.json");
    std::fs::write(
        &path,
        json!({"gethistory":history,"listcoins":coins}).to_string(),
    )
    .unwrap();
    run(
        book,
        &[
            "wallets",
            "import-wasabi",
            "--wallet",
            label,
            "--file",
            path.to_str().unwrap(),
        ],
    );
    priced(book);
}
fn file_coin(n: usize, sats: i64, address: &str, spent: Option<usize>) -> Value {
    json!({"txid":txid(n),"index":0,"amount":sats,"address":address,"confirmed":true,"confirmations":9,"spentBy":spent.map(txid)})
}

#[test]
fn wasabi_coin_refresh_retires_omitted_outputs_and_reports_invalidation() {
    let book = home();
    let keys = keyed(&book, "Wasabi", SEGWIT, "wpkh");
    book.sql("UPDATE wallets SET config_json=json_set(config_json,'$.chain','btc','$.network',' Main ') WHERE label='Wasabi'");
    file_coins(
        &book,
        "Wasabi",
        &[10000],
        vec![file_coin(0, 10000, &keys[0].1, None)],
        false,
    );
    run(&book, &["journals", "process"]);
    let path = book.path("coins.json");
    std::fs::write(&path, r#"{"listcoins":[]}"#).unwrap();
    let result = run(
        &book,
        &[
            "wallets",
            "import-wasabi",
            "--wallet",
            "Wasabi",
            "--file",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(result["wasabi_coins_marked_spent"], 1);
    assert_eq!(result["journal_invalidated"], true);
    assert_eq!(book.query_strings("SELECT count(*)||'' FROM wallet_utxos WHERE backend_kind='wasabi_bundle' AND spent_at IS NULL"), ["0"]);
    assert_eq!(
        book.query_strings(
            "SELECT (last_processed_at IS NULL)||'' FROM profiles WHERE label='Home'"
        ),
        ["1"]
    );
}

#[test]
fn wasabi_superseded_inventory_does_not_veto_either_side_of_a_chain_transfer() {
    for observed in ["Sender", "Recipient"] {
        let book = home();
        let a = keyed(&book, "Sender", SEGWIT, "wpkh");
        let b = keyed(&book, "Recipient", TAPROOT, "tr");
        file_coins(
            &book,
            "Sender",
            &[10100, -10100],
            vec![file_coin(0, 10100, &a[0].1, Some(1))],
            false,
        );
        bundle(&book, "Recipient", &[(1, 10000)], &[(1, 0, 10000, &b[0].1)]);
        // Both outputs have been spent on chain. The observer publishes no
        // active coins, leaving its earlier file row in the database.
        let node = server(vec![
            (
                vec![(99, 0, FOREIGN.into(), 11000)],
                vec![(a[0].0.clone(), 10100)],
            ),
            (
                vec![(0, 0, a[0].0.clone(), 10100)],
                vec![(b[0].0.clone(), 10000)],
            ),
            (
                vec![(1, 0, b[0].0.clone(), 10000)],
                vec![(FOREIGN.into(), 9900)],
            ),
        ]);
        synced(&book, node.base(), &[observed]);
        priced(&book);
        let retired = book.query_strings(
            "SELECT w.label FROM wallet_utxos u JOIN wallets w ON u.wallet_id=w.id
             JOIN wallet_utxo_refreshes r ON r.wallet_id=w.id
             WHERE u.backend_kind='wasabi_bundle' AND r.backend_kind!='wasabi_bundle'",
        );
        assert_eq!(retired, [observed]);
        let verified = || {
            run(&book, &["journals", "process"]);
            book.query_strings(
                "SELECT state FROM journal_custody_decisions WHERE state='internal_verified'",
            )
        };
        assert_eq!(verified(), ["internal_verified"], "{observed}");
        book.sql("UPDATE wallet_utxos SET amount=amount+1000 WHERE wallet_id IN (SELECT wallet_id FROM wallet_utxo_refreshes WHERE backend_kind='wasabi_bundle')");
        assert!(verified().is_empty());
        assert!(book
            .query_strings("SELECT reason FROM journal_quarantines")
            .contains(&"recorded_transfer_authority_conflict".to_owned()));
        // A missing refresh is not proof that another source took over.
        book.sql("UPDATE wallet_utxos SET amount=amount-1000 WHERE wallet_id IN (SELECT wallet_id FROM wallet_utxo_refreshes WHERE backend_kind='wasabi_bundle');
                  DELETE FROM wallet_utxo_refreshes WHERE backend_kind='wasabi_bundle'");
        assert!(verified().is_empty());
        // A changed scan drops its refresh. Its superseded file coins
        // must not turn back into live (or unexplained) evidence.
        run(
            &book,
            &[
                "wallets",
                "update",
                "--wallet",
                observed,
                "--gap-limit",
                "8",
            ],
        );
        assert!(book.query_strings(&format!(
            "SELECT u.id FROM wallet_utxos u JOIN wallets w ON w.id=u.wallet_id WHERE w.label='{observed}'"
        )).is_empty());
    }
}

#[test]
fn unkeyed_wasabi_coin_import_reopens_a_competing_wallets_round() {
    let book = home();
    let keys = keyed(&book, "Keys", SEGWIT, "wpkh");
    run(
        &book,
        &["wallets", "create", "--kind", "wasabi", "--label", "File"],
    );
    file_coins(
        &book,
        "Keys",
        &[10000, 0],
        vec![
            file_coin(0, 10000, &keys[0].1, Some(1)),
            file_coin(1, 10000, &keys[1].1, None),
        ],
        true,
    );
    let rebuild = || {
        run(&book, &["journals", "process"]);
        book.query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')")
    };
    assert!(rebuild().is_empty());
    let version = || {
        book.query_strings("SELECT journal_input_version||'' FROM profiles WHERE label='Home'")[0]
            .parse::<i64>()
            .unwrap()
    };
    let initial = version();
    let path = book.path("competing.json");
    // A shared address could join the two wallets. Use an independent
    // outpoint claiming to be another input of the same round instead.
    let import = |spent: Option<usize>| {
        std::fs::write(
            &path,
            json!({"listcoins":[file_coin(2, 500, LEDGER, spent)]}).to_string(),
        )
        .unwrap();
        run(
            &book,
            &[
                "wallets",
                "import-wasabi",
                "--wallet",
                "File",
                "--file",
                path.to_str().unwrap(),
            ],
        )["journal_invalidated"]
            .clone()
    };
    let changed = import(Some(1));
    let stale = book
        .query_strings("SELECT (last_processed_at IS NULL)||'' FROM profiles WHERE label='Home'");
    let reasons = rebuild();
    assert!(
        reasons.contains(&"privacy_hop_unresolved".to_owned()),
        "{reasons:?}"
    );
    assert_eq!(changed, true);
    assert_eq!(stale, ["1"]);
    assert_eq!(version(), initial + 1);
    assert_eq!(import(Some(1)), false);
    assert_eq!(version(), initial + 1);
    assert_eq!(import(None), true);
    assert_eq!(version(), initial + 2);
    assert!(rebuild().is_empty());
}

#[test]
fn offline_wasabi_same_second_omissions_cannot_confirm_a_remix() {
    let book = home();
    let keys = keyed(&book, "Wasabi", SEGWIT, "wpkh");
    let coins = vec![
        file_coin(0, 10000, &keys[0].1, Some(1)),
        file_coin(1, 10000, &keys[1].1, None),
    ];
    let unresolved = || {
        run(&book, &["journals", "process"]);
        book.query_strings("SELECT reason FROM journal_quarantines")
            .contains(&"privacy_hop_unresolved".to_owned())
    };
    file_coins(&book, "Wasabi", &[10000, 0], coins.clone(), true);
    assert!(!unresolved());
    file_coins(&book, "Wasabi", &[], vec![], false);
    // Reproduce a whole-second collision in an existing book regardless
    // of how long the CLI processes took.
    book.sql("UPDATE wallet_utxos SET last_seen_at=(SELECT last_seen_at FROM wallet_utxo_refreshes WHERE wallet_id=wallet_utxos.wallet_id)");
    assert!(unresolved());
    file_coins(&book, "Wasabi", &[], coins, false);
    assert!(!unresolved());
}

#[test]
fn offline_wasabi_rounds_recheck_the_inventory() {
    for delta_sats in [0, -500, 500] {
        let mut book = home();
        book.set("KASSIBER_NO_EGRESS", "1");
        let keys = keyed(&book, "Wasabi", SEGWIT, "wpkh");
        file_coins(
            &book,
            "Wasabi",
            &[10000, delta_sats],
            vec![
                file_coin(0, 10000, &keys[0].1, Some(1)),
                file_coin(1, 10000 + delta_sats, &keys[1].1, None),
            ],
            true,
        );
        let holds = || {
            run(&book, &["journals", "process"]);
            book.query_strings("SELECT reason||' '||detail_json FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home') ORDER BY reason")
        };
        let result = holds();
        match delta_sats {
            0 => {
                assert!(result.is_empty(), "{result:?}");
                assert!(book.query_strings("SELECT j.id FROM journal_entries j JOIN transactions t ON t.id=j.transaction_id WHERE t.kind='coinjoin'").is_empty());
            }
            -500 => {
                assert!(
                    result.iter().any(|r| r
                        .starts_with("shared_transaction_residual_unclassified")
                        && r.contains("\"total_fee_msat\":null")
                        && r.contains("\"residual_msat\":500000")),
                    "{result:?}"
                );
            }
            _ => assert!(
                result
                    .iter()
                    .any(|r| r.contains("\"classifiable_receipt\":true")),
                "{result:?}"
            ),
        }
        if delta_sats < 0 {
            answer(
                &book,
                1,
                &format!("{}:0", txid(0)),
                &format!("{}:0", txid(1)),
            );
            assert!(holds().is_empty());
        } else if delta_sats > 0 {
            book.sql(
                "UPDATE transactions SET kind_override='income' WHERE privacy_boundary='coinjoin'",
            );
            assert!(holds().is_empty());
            assert_eq!(book.query_strings("SELECT j.entry_type FROM journal_entries j JOIN transactions t ON j.transaction_id=t.id WHERE t.privacy_boundary='coinjoin' ORDER BY j.entry_type"),["acquisition","income"]);
        }
        book.sql("UPDATE wallet_utxos SET amount=amount+1000 WHERE spent_by IS NOT NULL");
        assert!(holds()
            .iter()
            .any(|r| r.starts_with("privacy_hop_unresolved")));
        book.sql(
            "UPDATE wallet_utxos SET amount=amount-1000,address=NULL WHERE spent_by IS NOT NULL",
        );
        assert!(holds()
            .iter()
            .any(|r| r.starts_with("privacy_hop_unresolved")));
    }
}

#[test]
fn offline_wasabi_pairs_require_exact_current_legs() {
    for observed in [false, true] {
        let book = home();
        let a = keyed(&book, "A", SEGWIT, "wpkh");
        let b = keyed(&book, "B", TAPROOT, "tr");
        let debit = if observed { 10100 } else { 10000 };
        file_coins(
            &book,
            "A",
            &[debit, -debit],
            vec![file_coin(0, debit, &a[0].1, Some(1))],
            false,
        );
        if observed {
            let node = server(vec![
                (
                    vec![(99, 0, FOREIGN.into(), 11000)],
                    vec![(a[0].0.clone(), debit)],
                ),
                (
                    vec![(0, 0, a[0].0.clone(), debit)],
                    vec![(b[0].0.clone(), 10000)],
                ),
            ]);
            synced(&book, node.base(), &["B"]);
        } else {
            bundle(&book, "B", &[(1, 10000)], &[(1, 0, 10000, &b[0].1)]);
        }
        priced(&book);
        let decisions = || {
            run(&book, &["journals", "process"]);
            book.query_strings("SELECT state FROM journal_custody_decisions")
        };
        assert_eq!(
            decisions(),
            ["internal_verified"],
            "observed={observed} {:?}",
            book.query_strings("SELECT reason FROM journal_quarantines")
        );
        book.sql("UPDATE wallet_utxos SET amount=amount+1000 WHERE backend_kind='wasabi_bundle' AND spent_by IS NOT NULL");
        assert!(decisions().is_empty());
        book.sql("UPDATE wallet_utxos SET amount=amount-1000 WHERE backend_kind='wasabi_bundle' AND spent_by IS NOT NULL");
        assert_eq!(decisions(), ["internal_verified"]);
        book.sql("UPDATE transactions SET amount=amount+1000 WHERE direction='outbound'");
        assert!(decisions().is_empty());
        assert!(book
            .query_strings("SELECT reason FROM journal_quarantines")
            .contains(&"recorded_transfer_authority_conflict".to_owned()));
    }
}

#[test]
fn offline_wasabi_file_first_needs_unique_current_keys_and_both_legs() {
    let mut book = home();
    book.set("KASSIBER_NO_EGRESS", "1");
    run(
        &book,
        &["wallets", "create", "--label", "Wasabi", "--kind", "wasabi"],
    );
    let addr = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
    let coins = || {
        vec![
            file_coin(0, 10000, addr, Some(1)),
            file_coin(1, 10000, addr, None),
        ]
    };
    file_coins(&book, "Wasabi", &[10000, 0], coins(), true);
    let unresolved = || {
        run(&book, &["journals", "process"]);
        book.query_strings(
            "SELECT reason FROM journal_quarantines WHERE reason='privacy_hop_unresolved'",
        )
        .len()
    };
    assert_eq!(unresolved(), 1);
    let add = |key: &str, kind: &str| {
        let p = book.path("key.txt");
        std::fs::write(&p, key).unwrap();
        run(
            &book,
            &[
                "wallets",
                "add-key",
                "--wallet",
                "Wasabi",
                "--descriptor-file",
                p.to_str().unwrap(),
                "--script-type",
                kind,
            ],
        );
    };
    add(TAPROOT, "p2tr");
    assert_eq!(unresolved(), 1);
    add(SEGWIT, "p2wpkh");
    assert_eq!(unresolved(), 0);
    assert_eq!(
        book.query_strings(
            "SELECT count(*)||'' FROM wallet_utxos WHERE backend_kind='wasabi_bundle'"
        ),
        ["2"]
    );
    file_coins(
        &book,
        "Wasabi",
        &[10000, 0],
        vec![coins().pop().unwrap()],
        true,
    );
    assert_eq!(unresolved(), 1);
    file_coins(&book, "Wasabi", &[10000, 0], coins(), true);
    assert_eq!(unresolved(), 0);
    book.sql("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
        SELECT 'overlap',workspace_id,profile_id,'Overlap',kind,config_json,created_at FROM wallets WHERE label='Wasabi'");
    assert_eq!(unresolved(), 1);
}

#[test]
fn offline_wasabi_receipt_needs_the_complete_observed_sender_graph() {
    let book = home();
    let a = keyed(&book, "Sender", SEGWIT, "wpkh");
    let b = keyed(&book, "Recipient", TAPROOT, "tr");
    exported(&book, "Recipient", &[(1, 10000)]);
    let node = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 11000)],
            vec![(a[0].0.clone(), 10100)],
        ),
        (
            vec![(0, 0, a[0].0.clone(), 10100)],
            vec![(b[0].0.clone(), 10000)],
        ),
    ]);
    synced(&book, node.base(), &["Sender"]);
    priced(&book);
    run(&book, &["journals", "process"]);
    assert_eq!(
        book.query_strings("SELECT state FROM journal_custody_decisions"),
        ["internal_verified"]
    );
    book.sql("UPDATE transactions SET raw_json=json_remove(raw_json,'$.vin[0].prevout','$.tx.vin[0].prevout') WHERE direction='outbound' AND wallet_id IN (SELECT id FROM wallets WHERE label='Sender')");
    run(&book, &["journals", "process"]);
    assert!(book
        .query_strings("SELECT state FROM journal_custody_decisions")
        .is_empty());
    let stale = book.query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')");
    // Model an observer that provided the incomplete graph itself.
    // The graph commitment now agrees but the input is still unproven.
    let raw = book.query_strings("SELECT raw_json FROM transactions WHERE direction='outbound' AND wallet_id IN (SELECT id FROM wallets WHERE label='Sender')");
    let hash = kassiber_custody::evidence::graph_hash(&json!(raw[0]))
        .unwrap()
        .0;
    book.sql(&format!("UPDATE chain_observation_provenance SET graph_hash='{hash}' WHERE transaction_id IN (SELECT id FROM transactions WHERE direction='outbound' AND wallet_id IN (SELECT id FROM wallets WHERE label='Sender'))"));
    run(&book, &["journals", "process"]);
    assert!(book
        .query_strings("SELECT state FROM journal_custody_decisions")
        .is_empty());
    let holds = book.query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')");
    assert!(
        holds.contains(&"recorded_transfer_authority_conflict".to_owned()),
        "{holds:?} {stale:?}"
    );
    assert!(!stale.is_empty());
}

fn verify_wasabi_replay(book: &Sandbox, name: &str) {
    let path = book.path(&format!("{name}.kassiber-replay"));
    let file = path.to_str().unwrap();
    let replay = |args: &[&str]| {
        let mut command = vec!["--machine", "diagnostics", "replay-bundle"];
        command.extend_from_slice(args);
        command.extend(["--bundle-passphrase-fd", "0"]);
        let output = book.run(&command, Some(b"wasabi-replay-test-only"));
        assert_eq!(output.code, 0, "{name}: {}", output.text());
        output.json()["data"].clone()
    };
    let export = replay(&["export", "--file", file, "--confirm"]);
    assert_eq!(export["manifest"]["pseudonymization"]["faithful"], true);
    assert_eq!(replay(&["verify", file])["status"], "identical");
}

#[test]
fn offline_wasabi_inventory_has_file_provenance_and_replays() {
    let book = home();
    book.sql(
        "INSERT OR REPLACE INTO settings VALUES ('backend_bootstrap_mode','manual');
        DELETE FROM settings WHERE key IN ('default_backend','bootstrap_default_backend');",
    );
    let keys = keyed(&book, "Wasabi", SEGWIT, "wpkh");
    file_coins(
        &book,
        "Wasabi",
        &[10000, 0],
        vec![
            file_coin(0, 10000, &keys[0].1, Some(1)),
            file_coin(1, 10000, &keys[1].1, None),
        ],
        true,
    );
    // Previous versions stored the configured scope verbatim.
    book.sql("UPDATE wallet_utxo_refreshes SET chain='btc',network=' Main ' WHERE backend_kind='wasabi_bundle'");
    run(&book, &["journals", "process"]);
    assert!(book
        .query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')")
        .is_empty());
    verify_wasabi_replay(&book, "remix");
    book.sql("UPDATE wallet_utxo_refreshes SET chain='bitcoin',network='mainnet' WHERE backend_kind='wasabi_bundle'");
    let lines = book.daemon(&[json!({"request_id":"r","kind":"ui.overview.snapshot","args":{}})]);
    let overview: Value = serde_json::from_str(&lines[0]).unwrap();
    let wallet = overview["data"]["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["label"] == "Wasabi")
        .unwrap();
    assert_eq!(wallet["balanceSource"], "books");
    assert!(wallet["chainBalance"].is_null());
    let checkpoints = run(
        &book,
        &["wallets", "checkpoints", "list", "--wallet", "Wasabi"],
    );
    assert_eq!(checkpoints["checkpoints"], json!([]));
    run(
        &book,
        &[
            "wallets",
            "update",
            "--wallet",
            "Wasabi",
            "--config",
            r#"{"source_file":"other.json","source_format":"wasabi_bundle"}"#,
        ],
    );
    assert!(book
        .query_strings("SELECT id FROM wallet_utxos WHERE backend_kind='wasabi_bundle'")
        .is_empty());
    run(&book, &["journals", "process"]);
    assert!(book
        .query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')")
        .contains(&"privacy_hop_unresolved".to_owned()));
}

#[test]
fn offline_wasabi_transfers_replay_without_guessing_a_fee() {
    for debit in [10000, 10100] {
        let book = home();
        let a = keyed(&book, "A", SEGWIT, "wpkh");
        let b = keyed(&book, "B", TAPROOT, "tr");
        file_coins(
            &book,
            "A",
            &[debit, -debit],
            vec![file_coin(0, debit, &a[0].1, Some(1))],
            false,
        );
        bundle(&book, "B", &[(1, 10000)], &[(1, 0, 10000, &b[0].1)]);
        priced(&book);
        run(&book, &["journals", "process"]);
        let held = book.query_strings("SELECT reason FROM journal_quarantines WHERE profile_id IN (SELECT id FROM profiles WHERE label='Home')");
        if debit == 10000 {
            assert!(held.is_empty());
            assert_eq!(
                book.query_strings("SELECT state FROM journal_custody_decisions"),
                ["internal_verified"]
            );
        } else {
            assert_eq!(held, ["recorded_transfer_authority_conflict"; 2]);
            assert_eq!(
                book.query_strings("SELECT entry_type FROM journal_entries"),
                ["acquisition"]
            );
        }
        verify_wasabi_replay(&book, "pair");
    }
}

#[test]
fn offline_wasabi_unresolved_batches_hold_the_whole_send_in_both_directions() {
    for file_sender in [false, true] {
        for outside in [false, true] {
            let debit = if outside { 18100 } else { 15100 };
            let book = home();
            let a = keyed(&book, "Sender", SEGWIT, "wpkh");
            let b = keyed(&book, "Recipient", TAPROOT, "tr");
            let synced_wallet = if file_sender {
                bundle(&book, "Sender", &[(0, debit), (1, -debit)], &[]);
                "Recipient"
            } else {
                bundle(&book, "Recipient", &[(1, 10000)], &[(1, 0, 10000, &b[0].1)]);
                "Sender"
            };
            run(
                &book,
                &[
                    "wallets",
                    "create",
                    "--label",
                    "Ledger",
                    "--kind",
                    "address",
                    "--address",
                    LEDGER,
                    "--chain",
                    "bitcoin",
                    "--network",
                    "main",
                ],
            );
            let mut outputs = vec![(b[0].0.clone(), 10000), (LEDGER_SCRIPT.into(), 5000)];
            if outside {
                outputs.push(("0014aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(), 3000));
            }
            let node = server(vec![
                (
                    vec![(99, 0, FOREIGN.into(), debit + 500)],
                    vec![(a[0].0.clone(), debit)],
                ),
                (vec![(0, 0, a[0].0.clone(), debit)], outputs),
            ]);
            synced(&book, node.base(), &[synced_wallet, "Ledger"]);
            priced(&book);
            run(&book, &["journals", "process"]);
            assert_eq!(
                book.query_strings("SELECT entry_type||' '||quantity FROM journal_entries"),
                [format!("acquisition {}", debit * 1000)],
                "file_sender={file_sender}, outside={outside}"
            );
            assert_eq!(book.query_strings("SELECT DISTINCT w.label FROM journal_quarantines q JOIN transactions t ON t.id=q.transaction_id JOIN wallets w ON w.id=t.wallet_id WHERE w.profile_id IN (SELECT id FROM profiles WHERE label='Home') ORDER BY w.label"),["Ledger","Recipient","Sender"]);
            verify_wasabi_replay(&book, "batch");
        }
    }
}

#[test]
fn offline_wasabi_rechecks_parents_outside_history_and_forgets_replaced_policies() {
    let book = home();
    let keys = keyed(&book, "Wasabi", SEGWIT, "wpkh");
    file_coins(
        &book,
        "Wasabi",
        &[10000, 0],
        vec![
            file_coin(0, 10000, &keys[0].1, Some(1)),
            file_coin(1, 10000, &keys[1].1, None),
        ],
        true,
    );
    // The parent is an observed graph, not part of gethistory. Its script
    // must agree even if both alternatives belong to the same wallet.
    let parent = json!({"txid":txid(0),"version":2,"size":200,"weight":800,"locktime":0,"fee":1000,
        "vin":[{"txid":"ff".repeat(32),"vout":0,"prevout":{"value":11000,"scriptpubkey":FOREIGN},"sequence":1,"is_coinbase":false,"scriptsig":"","witness":[]}],
        "vout":[{"scriptpubkey":keys[0].0,"value":10000}],
        "status":{"confirmed":true,"block_height":878000,"block_hash":"00".repeat(32),"block_time":1736000000}});
    book.sql(&format!(
        "UPDATE transactions SET raw_json='{parent}' WHERE external_id='{}'",
        txid(0)
    ));
    let held = || {
        run(&book, &["journals", "process"]);
        book.query_strings(
            "SELECT reason FROM journal_quarantines WHERE reason='privacy_hop_unresolved'",
        )
    };
    assert!(held().is_empty());
    book.sql(&format!(
        "UPDATE wallet_utxos SET address='{}' WHERE txid='{}'",
        keys[1].1,
        txid(0)
    ));
    assert_eq!(held(), ["privacy_hop_unresolved"]);

    let config = json!({"descriptor":format!("tr({TAPROOT}/<0;1>/*)")}).to_string();
    run(
        &book,
        &[
            "wallets", "update", "--wallet", "Wasabi", "--config", &config,
        ],
    );
    assert!(book.query_strings("SELECT wallet_id FROM wallet_utxos WHERE backend_kind='wasabi_bundle' UNION ALL SELECT wallet_id FROM wallet_utxo_refreshes WHERE backend_kind='wasabi_bundle'").is_empty());
}

#[test]
fn offline_wasabi_file_pair_can_be_unlinked_and_restored_from_either_leg() {
    let book = home();
    let a = keyed(&book, "A", SEGWIT, "wpkh");
    let b = keyed(&book, "B", TAPROOT, "tr");
    file_coins(
        &book,
        "A",
        &[10000, -10000],
        vec![file_coin(0, 10000, &a[0].1, Some(1))],
        false,
    );
    bundle(&book, "B", &[(1, 10000)], &[(1, 0, 10000, &b[0].1)]);
    let rebuild = || {
        run(&book, &["journals", "process"]);
        book.query_strings("SELECT state FROM journal_custody_decisions")
    };
    assert_eq!(rebuild(), ["internal_verified"]);
    let ids = book.query_strings(&format!(
        "SELECT id FROM transactions WHERE external_id='{}' ORDER BY direction DESC",
        txid(1)
    ));
    assert_eq!(ids.len(), 2);
    let dismissal = run(
        &book,
        &[
            "transfers",
            "dismiss",
            "--tx-out",
            &ids[0],
            "--tx-in",
            &ids[1],
        ],
    );
    assert!(rebuild().is_empty());
    let lines = book.daemon(&[json!({"request_id":"r","kind":"ui.journals.quarantine","args":{}})]);
    let page: Value = serde_json::from_str(&lines[0]).unwrap();
    for id in &ids {
        let row = page["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["transaction_id"] == *id)
            .unwrap();
        let action = &row["actions"][0];
        assert_eq!(action["kind"], "restore_pairing");
        assert_eq!(action["dismissal_id"], dismissal["id"]);
    }
    run(
        &book,
        &[
            "transfers",
            "dismissals",
            "delete",
            "--id",
            dismissal["id"].as_str().unwrap(),
        ],
    );
    assert_eq!(rebuild(), ["internal_verified"]);
}

#[test]
fn offline_wasabi_mixed_transfer_requires_consistent_scripts_and_books_one_fee() {
    let book = home();
    let a = keyed(&book, "Sender", SEGWIT, "wpkh");
    let b = keyed(&book, "Recipient", TAPROOT, "tr");
    file_coins(
        &book,
        "Sender",
        &[10100, -10100],
        vec![file_coin(0, 10100, &a[0].1, Some(1))],
        false,
    );
    let node = server(vec![
        (
            vec![(99, 0, FOREIGN.into(), 11000)],
            vec![(a[0].0.clone(), 10100)],
        ),
        (
            vec![(0, 0, a[0].0.clone(), 10100)],
            vec![(b[0].0.clone(), 10000)],
        ),
    ]);
    synced(&book, node.base(), &["Recipient"]);
    priced(&book);
    let decisions = || {
        run(&book, &["journals", "process"]);
        book.query_strings("SELECT state FROM journal_custody_decisions")
    };
    assert_eq!(decisions(), ["internal_verified"]);
    assert_eq!(
        book.query_strings(
            "SELECT quantity||'' FROM journal_entries WHERE entry_type='transfer_fee'"
        ),
        ["-100000"]
    );
    verify_wasabi_replay(&book, "mixed");

    // A conflicting parent graph must never mask the script the observer
    // actually saw on the input. Both scripts belong to this wallet.
    let parent = json!({"txid":txid(0),"version":2,"size":200,"weight":800,"locktime":0,"fee":900,
        "vin":[{"txid":"ff".repeat(32),"vout":0,"prevout":{"value":11000,"scriptpubkey":FOREIGN},"sequence":1,"is_coinbase":false,"scriptsig":"","witness":[]}],
        "vout":[{"scriptpubkey":a[1].0,"value":10100}],
        "status":{"confirmed":true,"block_height":878000,"block_hash":"00".repeat(32),"block_time":1736000000}});
    book.sql(&format!(
        "UPDATE wallet_utxos SET address='{}' WHERE backend_kind='wasabi_bundle';
        UPDATE transactions SET raw_json=json_patch(raw_json,'{}') WHERE external_id='{}'",
        a[1].1,
        parent,
        txid(0)
    ));
    assert!(decisions().is_empty());
    book.sql(&format!(
        "UPDATE transactions SET occurred_at='2025-01-08T00:00:00Z' WHERE external_id='{}'",
        txid(0)
    ));
    assert!(decisions().is_empty());
}
