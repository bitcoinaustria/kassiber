use super::*;
use bitcoin::{
    absolute::LockTime, consensus::serialize, transaction::Version, Amount, OutPoint, ScriptBuf,
    Sequence, TxIn, TxOut, Witness,
};
use kassiber_net::{
    test_support::{FakeElectrum, FakeProvider},
    Ledger, Offline,
};

fn gate(offline: Offline) -> Gate {
    Gate::new(move || offline, Ledger::default())
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn ask(backend: &Value, args: Value) -> Result<Value> {
    run(
        backend,
        &parse(&args)?,
        &gate(Offline::Online),
        "fixture",
        deadline(),
    )
}

fn core(url: &str) -> Value {
    json!({"name":"node","kind":"bitcoinrpc","url":url,"username":"u","password":"p","network":"regtest"})
}

fn rpc(method: &str, result: Value) -> (u16, String) {
    (
        200,
        json!({"id": format!("kassiber-{method}"), "result": result, "error": null}).to_string(),
    )
}

fn rpc_error(method: &str, code: i64) -> (u16, String) {
    (
        500,
        json!({"id": format!("kassiber-{method}"), "result": null, "error": {"code": code, "message": "no"}})
            .to_string(),
    )
}

fn methods(server: &FakeProvider) -> Vec<String> {
    server
        .requests()
        .iter()
        .map(|r| {
            let body: Value = serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap();
            body["method"].as_str().unwrap().to_owned()
        })
        .collect()
}

const GENESIS_HEADER: &str = "0100000000000000000000000000000000000000000000000000000000000000\
000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c";
const GENESIS_HASH: &str = "000000000019d6689c085ae165831e934ff763ae46a2a6c172b3f1b60a8ce26f";

#[test]
fn questions_parse_strictly_and_refuse_hidden_parameters() {
    assert_eq!(parse(&json!({"question":"tip"})).unwrap(), Question::Tip);
    assert_eq!(
        parse(&json!({"question":"block","height":0,"backend":"x"})).unwrap(),
        Question::Block(BlockRef::Height(0))
    );
    assert_eq!(
        parse(&json!({"question":"tx_status","txid":GENESIS_HASH.to_uppercase()})).unwrap(),
        Question::TxStatus(GENESIS_HASH.into())
    );
    for bad in [
        json!({}),
        json!({"question":"getpeerinfo"}),
        json!({"question":"tip","method":"stop"}),
        json!({"question":"tip","params":[]}),
        json!({"question":"tip","txid":GENESIS_HASH}),
        json!({"question":"block"}),
        json!({"question":"block","height":1,"hash":GENESIS_HASH}),
        json!({"question":"block","height":-1}),
        json!({"question":"block","hash":"00"}),
        json!({"question":"tx_status","txid":"zz"}),
        json!("tip"),
    ] {
        assert_eq!(parse(&bad).unwrap_err().code, "validation", "{bad}");
    }
}

#[test]
fn btc_amounts_convert_exactly_or_not_at_all() {
    assert_eq!(btc_to_sat(&json!(0.00001)), Some(1000));
    assert_eq!(btc_to_sat(&json!(1e-8)), Some(1));
    assert_eq!(btc_to_sat(&json!(21)), Some(2_100_000_000));
    assert_eq!(btc_to_sat(&json!(0.12345678)), Some(12_345_678));
    assert_eq!(btc_to_sat(&json!(0.123456789)), None);
    assert_eq!(btc_to_sat(&json!("1")), None);
}

#[test]
fn only_bitcoin_chain_backends_answer() {
    for backend in [
        json!({"kind":"btcpay","url":"https://x"}),
        json!({"kind":"lnd","url":"https://x"}),
        json!({"kind":"electrum","chain":"liquid","url":"ssl://x:1"}),
    ] {
        assert_eq!(protocol(&backend).unwrap_err().code, "unsupported_backend");
    }
    assert_eq!(
        protocol(&json!({"kind":"mempool","url":"https://x"})).unwrap(),
        Protocol::Esplora
    );
}

#[test]
fn unsupported_questions_and_offline_mode_contact_nothing() {
    let server = FakeProvider::new("{}").unwrap();
    let esplora = json!({"name":"e","kind":"esplora","url":server.base()});
    for question in ["sync_status", "mining", "node_info"] {
        let out = ask(&esplora, json!({"question":question})).unwrap();
        assert_eq!(out["supported"], false, "{question}");
        assert!(out["reason"].is_string());
        assert!(out["answer"].is_null());
    }
    let electrum = json!({"name":"e","kind":"electrum","url":"tcp://127.0.0.1:1"});
    let out = ask(&electrum, json!({"question":"block","hash":GENESIS_HASH})).unwrap();
    assert_eq!(out["supported"], false);
    for offline in [Offline::Offline, Offline::Unavailable] {
        for backend in [core(server.base()), esplora.clone()] {
            let error = run(
                &backend,
                &Question::Tip,
                &gate(offline),
                "fixture",
                deadline(),
            )
            .unwrap_err();
            assert_ne!(error.code, "validation", "{error:?}");
        }
    }
    assert!(server.requests().is_empty());
}

#[test]
fn core_fees_convert_rates_and_name_only_fee_reads() {
    let mut replies: Vec<_> = FEE_TARGETS
        .iter()
        .map(|t| rpc("estimatesmartfee", json!({"feerate":0.00012,"blocks":t})))
        .collect();
    replies[5] = rpc(
        "estimatesmartfee",
        json!({"errors":["Insufficient data"],"blocks":0}),
    );
    replies.push(rpc("getmempoolinfo", json!({"mempoolminfee":0.00001})));
    let server = FakeProvider::replies(replies).unwrap();
    let out = ask(&core(server.base()), json!({"question":"fees"})).unwrap();
    assert_eq!(out["supported"], true);
    assert_eq!(
        out["backend"],
        json!({"name":"node","kind":"bitcoinrpc","network":"regtest"})
    );
    assert_eq!(out["note"], NOTE);
    let estimates = out["answer"]["estimates"].as_array().unwrap();
    assert_eq!(
        estimates[0],
        json!({"target_blocks":1,"sat_per_vb":12.0,"estimated_for_blocks":1})
    );
    assert!(estimates[5]["sat_per_vb"].is_null());
    assert_eq!(out["answer"]["mempool_min_sat_per_vb"], 1.0);
    let mut expected = vec!["estimatesmartfee"; 6];
    expected.push("getmempoolinfo");
    assert_eq!(methods(&server), expected);
}

#[test]
fn core_node_info_drops_the_nodes_own_addresses_and_proxies() {
    let server = FakeProvider::replies(vec![rpc(
        "getnetworkinfo",
        json!({
            "version": 280000, "subversion": "/Satoshi:28.0.0/", "protocolversion": 70016,
            "connections": 10, "connections_in": 2, "connections_out": 8, "networkactive": true,
            "networks": [{"name":"onion","reachable":true,"proxy":"127.0.0.1:9050","limited":false}],
            "relayfee": 0.00001,
            "localaddresses": [{"address":"203.0.113.7","port":8333,"score":1}],
        }),
    )])
    .unwrap();
    let out = ask(&core(server.base()), json!({"question":"node_info"})).unwrap();
    let text = out.to_string();
    assert!(
        !text.contains("203.0.113.7") && !text.contains("9050"),
        "{text}"
    );
    assert_eq!(
        out["answer"]["networks"],
        json!([{"name":"onion","reachable":true}])
    );
    assert_eq!(out["answer"]["connections"], 10);
    assert_eq!(out["answer"]["relay_fee_sat_per_vb"], 1.0);
}

#[test]
fn core_unknown_transactions_and_heights_are_not_found() {
    let server = FakeProvider::replies(vec![
        rpc_error("getrawtransaction", -5),
        rpc_error("getblockhash", -8),
    ])
    .unwrap();
    let backend = core(server.base());
    let out = ask(
        &backend,
        json!({"question":"tx_status","txid":GENESIS_HASH}),
    )
    .unwrap();
    assert_eq!(out["answer"]["found"], false);
    assert!(out["answer"]["hint"].as_str().unwrap().contains("txindex"));
    let out = ask(&backend, json!({"question":"block","height":999999})).unwrap();
    assert_eq!(out["answer"], json!({"found":false,"height":999999}));
}

#[test]
fn core_mempool_transaction_reports_its_fee() {
    let server = FakeProvider::replies(vec![
        rpc(
            "getrawtransaction",
            json!({"txid":GENESIS_HASH,"vsize":141,"weight":561}),
        ),
        rpc("getmempoolentry", json!({"fees":{"base":0.00000705}})),
    ])
    .unwrap();
    let out = ask(
        &core(server.base()),
        json!({"question":"tx_status","txid":GENESIS_HASH}),
    )
    .unwrap();
    let answer = &out["answer"];
    assert_eq!(answer["confirmed"], false);
    assert_eq!(answer["confirmations"], 0);
    assert_eq!(answer["fee_sat"], 705);
    assert_eq!(answer["vsize"], 141);
}

#[test]
fn esplora_transaction_status_counts_confirmations_from_the_tip() {
    let server = FakeProvider::replies(vec![
        (
            200,
            json!({"txid":GENESIS_HASH,"weight":561,"fee":705,
                   "status":{"confirmed":true,"block_height":100,"block_hash":GENESIS_HASH,"block_time":1231006505}})
            .to_string(),
        ),
        (200, "105".into()),
        (404, "Transaction not found".into()),
    ])
    .unwrap();
    let backend = json!({"name":"e","kind":"esplora","url":format!("{}/api", server.base())});
    let out = ask(
        &backend,
        json!({"question":"tx_status","txid":GENESIS_HASH}),
    )
    .unwrap();
    let answer = &out["answer"];
    assert_eq!(answer["confirmations"], 6);
    assert_eq!(answer["vsize"], 141);
    assert_eq!(answer["fee_sat"], 705);
    assert_eq!(answer["block_time"], "2009-01-03T18:15:05Z");
    let out = ask(
        &backend,
        json!({"question":"tx_status","txid":GENESIS_HASH}),
    )
    .unwrap();
    assert_eq!(out["answer"]["found"], false);
    let requests = server.requests();
    assert!(requests[0].starts_with(&format!("GET /api/tx/{GENESIS_HASH} ")));
    assert!(requests[1].starts_with("GET /api/blocks/tip/height "));
}

fn electrum_reply(id: u64, result: Value) -> (usize, String) {
    (
        1,
        format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":result})),
    )
}

#[test]
fn electrum_histogram_is_bounded_and_checks_the_whole_volume() {
    let rows = (1..=42)
        .rev()
        .map(|n| json!([n, 10_000]))
        .collect::<Vec<_>>();
    let mut broken = rows.clone();
    broken.push(json!([3]));
    for (input, valid) in [
        (json!(rows), true),
        (json!([[1, u64::MAX], [0, 2]]), false),
        (json!(broken), false),
        (json!([[1, 200], [2, 25]]), false),
        (json!([[-1, 50]]), false),
        (json!([[5, 0]]), false),
        (json!([["missing", 20]]), false),
        (json!({}), false),
    ] {
        let server = FakeElectrum::script(vec![
            electrum_reply(1, json!(["Fulcrum 1.11", "1.4"])),
            electrum_reply(2, input),
        ])
        .unwrap();
        let backend = json!({"name":"f","kind":"electrum","url":server.url()});
        let response = ask(&backend, json!({"question":"mempool"}));
        if valid {
            let answer = &response.unwrap()["answer"];
            assert_eq!(answer["vsize"], 420_000);
            assert_eq!(answer["fee_histogram"].as_array().unwrap().len(), 40);
        } else {
            assert!(response.is_err());
        }
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        let query: Value = serde_json::from_str(&requests[1]).unwrap();
        assert_eq!(query["method"], "mempool.get_fee_histogram");
        assert_eq!(query["params"], json!([]));
    }
}

#[test]
fn electrum_tip_decodes_the_header() {
    let server = FakeElectrum::script(vec![
        electrum_reply(1, json!(["Fulcrum 1.11", "1.4"])),
        electrum_reply(2, json!({"height":0,"hex":GENESIS_HEADER})),
    ])
    .unwrap();
    let backend = json!({"name":"f","kind":"electrum","url":server.url()});
    let out = ask(&backend, json!({"question":"tip"})).unwrap();
    assert_eq!(out["answer"]["hash"], GENESIS_HASH);
    assert_eq!(out["answer"]["height"], 0);
    assert_eq!(out["answer"]["time"], "2009-01-03T18:15:05Z");
}

#[test]
fn electrum_transaction_status_reads_one_output_history() {
    let script = ScriptBuf::from_hex("0014751e76e8199196d454941c45d1b3a323f1433bd6").unwrap();
    let tx = Transaction {
        version: Version::TWO,
        lock_time: LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint::new(GENESIS_HASH.parse().unwrap(), 0),
            script_sig: ScriptBuf::new(),
            sequence: Sequence::MAX,
            witness: Witness::new(),
        }],
        output: vec![
            TxOut {
                value: Amount::ZERO,
                script_pubkey: ScriptBuf::new_op_return([1u8; 4]),
            },
            TxOut {
                value: Amount::from_sat(1000),
                script_pubkey: script.clone(),
            },
        ],
    };
    let txid = tx.compute_txid().to_string();
    let raw: String = serialize(&tx).iter().map(|b| format!("{b:02x}")).collect();
    let server = FakeElectrum::script(vec![
        electrum_reply(1, json!(["Fulcrum 1.11", "1.4"])),
        electrum_reply(2, json!(raw)),
        electrum_reply(
            3,
            json!([{"tx_hash":"00".repeat(32),"height":3},{"tx_hash":txid,"height":0,"fee":110}]),
        ),
    ])
    .unwrap();
    let backend = json!({"name":"f","kind":"electrum","url":server.url()});
    let out = ask(&backend, json!({"question":"tx_status","txid":txid})).unwrap();
    let answer = &out["answer"];
    assert_eq!(answer["found"], true);
    assert_eq!(answer["confirmed"], false);
    assert_eq!(answer["fee_sat"], 110);
    let requests = server.requests();
    // The OP_RETURN output is skipped; its script has no history to read.
    assert!(requests[2].contains("blockchain.scripthash.get_history"));
    assert!(requests[2].contains(&crate::scan::script_hash_bytes(script.as_bytes())));
}

#[test]
fn core_fee_bump_prices_a_replacement_and_a_child_for_each_target() {
    let mut replies = vec![
        rpc(
            "getrawtransaction",
            json!({"txid":GENESIS_HASH,"vsize":200,"weight":800,
                   "vin":[{"sequence":4294967293u64}]}),
        ),
        rpc("getmempoolentry", json!({"fees":{"base":0.000004}})),
    ];
    replies.extend(FEE_TARGETS.iter().map(|t| {
        // 10 sat/vB for the next block, 1 sat/vB beyond.
        let rate = if *t == 1 { 0.0001 } else { 0.00001 };
        rpc("estimatesmartfee", json!({"feerate":rate,"blocks":t}))
    }));
    replies.push(rpc("getmempoolinfo", json!({"mempoolminfee":0.00003})));
    let server = FakeProvider::replies(replies).unwrap();
    let out = ask(
        &core(server.base()),
        json!({"question":"fee_bump","txid":GENESIS_HASH}),
    )
    .unwrap();
    assert_eq!(out["question"], "fee_bump");
    let answer = &out["answer"];
    assert_eq!(answer["fee_sat"], 400);
    assert_eq!(answer["sat_per_vb"], 2.0);
    assert_eq!(answer["signals_rbf"], true);
    assert_eq!(answer["below_mempool_min"], true);
    let next = &answer["options"][0];
    assert_eq!(next["already_enough"], false);
    // 10 sat/vB × 200 vB; the child pays for both at 10 sat/vB.
    assert_eq!(next["rbf_fee_sat"], 2000);
    assert_eq!(next["rbf_extra_sat"], 1600);
    assert_eq!(next["cpfp_child_fee_sat"], 10 * (200 + 110) - 400);
    let later = &answer["options"][1];
    // Core's 3 sat/vB mempool minimum floors the 1 sat/vB estimate: the 2 sat/vB
    // transaction is not yet relayable, and both RBF and CPFP meet 3 sat/vB.
    assert_eq!(later["sat_per_vb"], 3.0);
    assert_eq!(later["already_enough"], false);
    assert_eq!(later["rbf_fee_sat"], 600);
    assert_eq!(later["cpfp_child_fee_sat"], 3 * (200 + 110) - 400);
}

#[test]
fn core_fee_bump_marks_already_enough_only_above_estimate_and_mempool_min() {
    let mut replies = vec![
        rpc(
            "getrawtransaction",
            json!({"txid":GENESIS_HASH,"vsize":200,"weight":800,
                   "vin":[{"sequence":4294967293u64}]}),
        ),
        rpc("getmempoolentry", json!({"fees":{"base":0.00001}})),
    ];
    replies.extend(
        FEE_TARGETS
            .iter()
            .map(|t| rpc("estimatesmartfee", json!({"feerate":0.00002,"blocks":t}))),
    );
    replies.push(rpc("getmempoolinfo", json!({"mempoolminfee":0.00003})));
    let server = FakeProvider::replies(replies).unwrap();
    let out = ask(
        &core(server.base()),
        json!({"question":"fee_bump","txid":GENESIS_HASH}),
    )
    .unwrap();
    let answer = &out["answer"];
    // 1000 sat / 200 vB = 5 sat/vB >= max(2, 3).
    assert_eq!(answer["below_mempool_min"], false);
    let opt = &answer["options"][0];
    assert_eq!(opt["sat_per_vb"], 3.0);
    assert_eq!(opt["already_enough"], true);
    // Child fee still respects the 3 sat/vB mempool minimum (330 sat for 110 vB).
    assert_eq!(opt["cpfp_child_fee_sat"], 330);
}

#[test]
fn core_sync_status_reports_known_blocks() {
    let server = FakeProvider::replies(vec![rpc(
        "getblockchaininfo",
        json!({
            "chain": "main",
            "blocks": 850000,
            "headers": 850010,
            "verificationprogress": 0.9995,
            "initialblockdownload": false,
            "pruned": false,
            "size_on_disk": 600000000000u64,
            "warnings": ""
        }),
    )])
    .unwrap();
    let out = ask(&core(server.base()), json!({"question":"sync_status"})).unwrap();
    let answer = &out["answer"];
    assert_eq!(answer["blocks"], 850000);
    assert_eq!(answer["known_blocks"], 850010);
    assert!(answer.get("headers").is_none());
    assert_eq!(answer["synced"], false);
}

#[test]
fn esplora_tip_reads_height_from_tip_block_and_fails_closed_on_missing_endpoints() {
    let server = FakeProvider::replies(vec![
        (200, GENESIS_HASH.into()),
        (
            200,
            json!({"id":GENESIS_HASH,"height":850123,"timestamp":1700000000,"mediantime":1699999000})
                .to_string(),
        ),
        (404, "not found".into()),
        (404, "not found".into()),
    ])
    .unwrap();
    let backend = json!({"name":"e","kind":"esplora","url":format!("{}/api", server.base())});
    let tip = ask(&backend, json!({"question":"tip"})).unwrap();
    assert_eq!(tip["answer"]["height"], 850123);
    assert_eq!(tip["answer"]["hash"], GENESIS_HASH);
    assert!(ask(&backend, json!({"question":"fees"})).is_err());
    assert!(ask(&backend, json!({"question":"mempool"})).is_err());
    let reqs = server.requests();
    assert_eq!(reqs.len(), 4);
    assert!(reqs[0].starts_with("GET /api/blocks/tip/hash "));
    assert!(reqs[1].starts_with(&format!("GET /api/block/{GENESIS_HASH} ")));
}

#[test]
fn a_confirmed_transaction_needs_no_bump_and_asks_no_fees() {
    let server = FakeProvider::replies(vec![
        (
            200,
            json!({"txid":GENESIS_HASH,"weight":561,"fee":705,
                   "vin":[{"sequence":4294967295u64}],
                   "status":{"confirmed":true,"block_height":100}})
            .to_string(),
        ),
        (200, "105".into()),
    ])
    .unwrap();
    let backend = json!({"name":"e","kind":"esplora","url":format!("{}/api", server.base())});
    let out = ask(&backend, json!({"question":"fee_bump","txid":GENESIS_HASH})).unwrap();
    assert_eq!(out["answer"]["confirmed"], true);
    assert_eq!(out["answer"]["signals_rbf"], false);
    assert!(out["answer"]["options"].is_null());
    assert!(out["answer"]["reason"].is_string());
    assert_eq!(server.requests().len(), 2);
}
