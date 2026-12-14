//! Shared transactions (CoinJoin rounds, JoinMarket joins, Payjoins) judged
//! across every wallet of the book, through SQLite and journal processing
//! (docs/reference/custody-resolution.md#coinjoin-payjoin-and-intermediate-wallets).
//! Graphs are shaped like Bitcoin Core's: each wallet's row states the
//! previous outputs of its own inputs only, and outside inputs only by
//! outpoint.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_custody::evidence;
use kassiber_store::rusqlite::{params, Connection};
use kassiber_transfers::shared_answers::{self, Answer};
use serde_json::{json, Value};

const SCRIPT_A: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
const SCRIPT_B: &str = "00201863143c14c5166804bd19203356da136c985678cd4d27a1b8c6329604903262";
const TX_FUND: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const TX_MIX: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const TX_NEXT: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const PEER: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const SAT: i64 = 1000;

/// Wallets A and B (address wallets), and 1,000,000 sat an outside party
/// paid into A (`TX_FUND:0`).
fn seed() -> Connection {
    let conn = open_book();
    for (id, label, address) in [
        ("w-a", "Wallet A", ADDRESS_A),
        ("w-b", "Wallet B", ADDRESS_B),
    ] {
        insert_wallet(
            &conn,
            id,
            label,
            "address",
            json!({"chain": "bitcoin", "network": "main", "addresses": [address],
                   "last_synced_at":"2026-02-01T00:00:00Z"}),
        );
    }
    let graph = json!({
        "txid": TX_FUND,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "aa".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": FOREIGN_SCRIPT, "value": 2_000_000}}],
        "vout": [{"n": 0, "scriptpubkey": SCRIPT_A, "value": 1_000_000},
                 {"n": 1, "scriptpubkey": FOREIGN_SCRIPT, "value": 999_000}],
    })
    .to_string();
    insert_tx(
        &conn,
        "fund",
        "w-a",
        TX_FUND,
        true,
        "2026-01-02T10:00:00Z",
        "inbound",
        1_000_000 * SAT,
        0,
        "deposit",
        &graph,
    );
    stamp_attributed(
        &conn,
        "fund",
        "w-a",
        TX_FUND,
        "inbound",
        1_000_000 * SAT,
        &graph,
        "exact",
    );
    conn
}

/// The observation a wallet backend stamps, with its fee attribution.
#[allow(clippy::too_many_arguments)]
fn stamp_attributed(
    conn: &Connection,
    id: &str,
    wallet: &str,
    txid: &str,
    direction: &str,
    amount: i64,
    raw: &str,
    attribution: &str,
) {
    let row = json!({
        "wallet_id": wallet, "external_id": txid, "direction": direction, "asset": "BTC",
        "amount": amount, "fee": 0, "amount_includes_fee": false, "raw_json": raw,
    });
    conn.execute(
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES(?,'w','p',?,1,'[\"obs-1\"]','[\"bitcoinrpc\"]','bitcoin','main','test-rev',?,?,?,'2026-11-30T12:00:00Z','2026-11-30T12:00:00Z')",
        params![
            id,
            wallet,
            evidence::graph_hash(&row["raw_json"]).unwrap().0,
            evidence::observed_hash(&row).unwrap().0,
            attribution
        ],
    )
    .unwrap();
}

type ObservedInput<'a> = (&'a str, u32, Option<(&'a str, i64)>);

/// A shared transaction `txid` as one wallet's backend sees it: `inputs`
/// (outpoint, own previous output if any) and `outputs` (script, sat).
fn graph(
    txid: &str,
    inputs: &[ObservedInput<'_>],
    outputs: &[(&str, i64)],
    boundary: bool,
) -> String {
    let vin: Vec<Value> = inputs
        .iter()
        .map(|(parent, vout, prevout)| match prevout {
            Some((script, value)) => json!({"txid": parent, "vout": vout,
                "prevout": {"scriptpubkey": script, "value": value}}),
            None => json!({"txid": parent, "vout": vout}),
        })
        .collect();
    let vout: Vec<Value> = outputs
        .iter()
        .enumerate()
        .map(|(n, (script, value))| json!({"n": n, "scriptpubkey": script, "value": value}))
        .collect();
    let mut raw =
        json!({"txid": txid, "source": "bitcoinrpc_gettransaction", "vin": vin, "vout": vout});
    if boundary {
        raw["privacy_boundary"] = json!("collaborative");
        raw["component"] = json!({"fee_attribution": "implicit_wallet_delta"});
    }
    raw.to_string()
}

/// A wallet's row of a shared transaction, observed the way the adapter
/// stores it: a sender's net debit with no fee of its own behind a privacy
/// boundary, a receiver's net receipt.
#[allow(clippy::too_many_arguments)]
fn shared_row(
    conn: &Connection,
    id: &str,
    wallet: &str,
    txid: &str,
    at: &str,
    direction: &str,
    sat: i64,
    raw: &str,
    boundary: bool,
) {
    insert_tx(
        conn,
        id,
        wallet,
        txid,
        true,
        at,
        direction,
        sat * SAT,
        0,
        if direction == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        },
        raw,
    );
    if boundary {
        conn.execute(
            "UPDATE transactions SET privacy_boundary='collaborative' WHERE id=?",
            [id],
        )
        .unwrap();
    }
    let attribution = if boundary {
        "implicit_wallet_delta"
    } else {
        "exact"
    };
    stamp_attributed(
        conn,
        id,
        wallet,
        txid,
        direction,
        sat * SAT,
        raw,
        attribution,
    );
}

/// A's 1,000,000 sat and an outside participant's input go into a round
/// that pays 999,700 sat to B and 999,700 sat to the outside party; A
/// loses 300 sat. Each wallet's backend states only its own input's
/// previous output.
fn mix_between_wallets(conn: &Connection) {
    let outputs = [(SCRIPT_B, 999_700), (FOREIGN_SCRIPT, 999_700)];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &outputs,
        true,
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 0, None)],
        &outputs,
        false,
    );
    shared_row(
        conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        1_000_000,
        &sender,
        true,
    );
    shared_row(
        conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        999_700,
        &receiver,
        false,
    );
}

/// B later sends everything to an outside party.
fn spend_from_b(conn: &Connection) {
    let raw = graph(
        TX_NEXT,
        &[(TX_MIX, 0, Some((SCRIPT_B, 999_700)))],
        &[(FOREIGN_SCRIPT, 999_000)],
        false,
    );
    insert_tx(
        conn,
        "spend",
        "w-b",
        TX_NEXT,
        true,
        "2026-02-01T10:00:00Z",
        "outbound",
        999_000 * SAT,
        700 * SAT,
        "withdrawal",
        &raw,
    );
    stamp_observed(
        conn,
        "spend",
        "w-b",
        TX_NEXT,
        "outbound",
        999_000 * SAT,
        700 * SAT,
        &raw,
    );
}

fn quarantines(conn: &Connection) -> Vec<(String, String, Value)> {
    let mut stmt = conn
        .prepare("SELECT transaction_id, reason, detail_json FROM journal_quarantines ORDER BY transaction_id, reason")
        .unwrap();
    stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })
    .unwrap()
    .map(|r| {
        let (id, reason, detail) = r.unwrap();
        (id, reason, serde_json::from_str(&detail).unwrap())
    })
    .collect()
}

fn entries(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(conn, "SELECT transaction_id, entry_type, quantity FROM journal_entries ORDER BY transaction_id, entry_type, quantity")
}

fn answer(
    conn: &Connection,
    txid: &str,
    inputs: &[&str],
    outputs: &[&str],
    residual: i64,
    classification: &str,
    payment: Option<i64>,
) -> Value {
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let lock = kassiber_store::WriteLock::begin(conn, "answer").unwrap();
    let result = shared_answers::append(
        &lock,
        &scope,
        &Answer {
            txid: txid.into(),
            own_inputs: inputs.iter().map(|s| s.to_string()).collect(),
            own_outputs: outputs.iter().map(|s| s.to_string()).collect(),
            residual_msat: residual,
            classification: classification.into(),
            payment_msat: payment,
            total_fee_msat: None,
            note: None,
        },
        &kassiber_transfers::SystemSources,
    )
    .unwrap();
    lock.commit().unwrap();
    result
}

fn fund_outpoint() -> String {
    format!("{TX_FUND}:0")
}
fn mix_outpoint() -> String {
    format!("{TX_MIX}:0")
}

#[test]
fn an_own_loss_in_a_shared_transaction_is_one_question_per_transaction() {
    let conn = seed();
    mix_between_wallets(&conn);
    spend_from_b(&conn);
    run_journals(&conn);
    let held = quarantines(&conn);
    let shared: Vec<_> = held
        .iter()
        .filter(|(_, reason, _)| reason == "shared_transaction_residual_unclassified")
        .collect();
    assert_eq!(
        shared
            .iter()
            .map(|(id, _, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["mix-a", "mix-b"]
    );
    let detail = &shared[0].2;
    assert_eq!(detail["residual_msat"], 300 * SAT);
    assert_eq!(detail["own_in_msat"], 1_000_000 * SAT);
    assert_eq!(detail["own_out_msat"], 999_700 * SAT);
    // An outside input's value is unknown: no fee total, no suggestion.
    assert_eq!(detail["total_fee_msat"], Value::Null);
    assert_eq!(detail["suggested_classification"], Value::Null);
    assert_eq!(detail["own_inputs"], json!([fund_outpoint()]));
    assert_eq!(detail["own_outputs"], json!([mix_outpoint()]));
    assert_eq!(detail["group_key"], "between_wallets:w-a>w-b");
    assert_eq!(detail["wallets"], json!(["Wallet A", "Wallet B"]));
    // No other hold names the round: not the old source ambiguity.
    for (id, reason, _) in &held {
        if id.starts_with("mix-") {
            assert!(
                reason == "shared_transaction_residual_unclassified"
                    || reason == "custody_quantity_unresolved",
                "{id}: {reason}"
            );
        }
    }
    // The later spend waits on the open question.
    assert!(held.iter().any(|(id, _, _)| id == "spend"));
}

#[test]
fn a_network_fee_answer_books_the_residual_and_carries_the_rest() {
    let conn = seed();
    mix_between_wallets(&conn);
    spend_from_b(&conn);
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "network_fee",
        None,
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    let booked = entries(&conn);
    assert!(
        booked.contains(&("mix-a".into(), "transfer_out".into(), -999_700 * SAT)),
        "{booked:?}"
    );
    assert!(
        booked.contains(&("mix-b".into(), "transfer_in".into(), 999_700 * SAT)),
        "{booked:?}"
    );
    assert!(
        booked
            .iter()
            .any(|(id, kind, n)| id == "mix-a" && kind.contains("fee") && *n == -300 * SAT),
        "{booked:?}"
    );
    // B's coins carried their basis: the spend is a disposal, not held.
    assert!(
        booked
            .iter()
            .any(|(id, kind, _)| id == "spend" && kind == "disposal"),
        "{booked:?}"
    );
}

#[test]
fn a_payment_answer_books_its_amount_as_a_disposal_and_the_rest_as_fee() {
    let conn = seed();
    mix_between_wallets(&conn);
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "external_payment",
        Some(200 * SAT),
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    let booked = entries(&conn);
    assert!(
        booked
            .iter()
            .any(|(id, kind, n)| id == "mix-a" && kind.contains("fee") && *n == -100 * SAT),
        "{booked:?}"
    );
    assert!(
        booked.iter().any(|(id, kind, n)| id == "mix-a"
            && !kind.contains("fee")
            && !kind.starts_with("transfer")
            && *n == -200 * SAT),
        "{booked:?}"
    );
}

#[test]
fn an_answer_bound_to_other_outpoints_or_undone_reopens_the_question() {
    let conn = seed();
    mix_between_wallets(&conn);
    let stale = answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&format!("{TX_MIX}:1")],
        300 * SAT,
        "network_fee",
        None,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    let detail = &held
        .iter()
        .find(|(id, reason, _)| {
            id == "mix-a" && reason == "shared_transaction_residual_unclassified"
        })
        .expect("held")
        .2;
    assert_eq!(detail["stale_answer_id"], stale["id"]);
    // A current answer, then its undo: held again.
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "service_fee",
        Some(300 * SAT),
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let lock = kassiber_store::WriteLock::begin(&conn, "undo").unwrap();
    shared_answers::undo(&lock, &scope, TX_MIX, &kassiber_transfers::SystemSources).unwrap();
    lock.commit().unwrap();
    run_journals(&conn);
    assert!(quarantines(&conn).iter().any(
        |(id, reason, _)| id == "mix-a" && reason == "shared_transaction_residual_unclassified"
    ));
    assert_eq!(
        shared_answers::history(&conn, "p", TX_MIX).unwrap().len(),
        3
    );
}

#[test]
fn a_round_inside_one_wallet_is_a_fee_only_question() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[(SCRIPT_A, 999_460), (FOREIGN_SCRIPT, 999_460)],
        true,
    );
    shared_row(
        &conn,
        "round",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        540,
        &raw,
        true,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    let detail = &held
        .iter()
        .find(|(id, reason, _)| {
            id == "round" && reason == "shared_transaction_residual_unclassified"
        })
        .expect("held")
        .2;
    assert_eq!(detail["residual_msat"], 540 * SAT);
    assert_eq!(detail["group_key"], "same_wallet:w-a>w-a");
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        540 * SAT,
        "network_fee",
        None,
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
}

#[test]
fn a_free_remix_inside_one_wallet_moves_nothing() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[(SCRIPT_A, 1_000_000), (FOREIGN_SCRIPT, 1_000_000)],
        true,
    );
    shared_row(
        &conn,
        "remix",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        0,
        &raw,
        true,
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    assert!(entries(&conn).iter().all(|(id, _, _)| id != "remix"));
}

#[test]
fn a_gain_with_every_own_input_proven_is_a_receipt_the_owner_classifies() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[(SCRIPT_A, 1_000_500), (FOREIGN_SCRIPT, 999_000)],
        true,
    );
    shared_row(
        &conn,
        "maker",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        500,
        &raw,
        true,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    let (_, reason, detail) = held.iter().find(|(id, _, _)| id == "maker").expect("held");
    assert_eq!(reason, "privacy_hop_unresolved");
    assert_eq!(detail["classifiable_receipt"], true);
    conn.execute(
        "UPDATE transactions SET kind_override='income' WHERE id='maker'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    assert!(entries(&conn)
        .iter()
        .any(|(id, kind, n)| id == "maker" && kind == "income" && *n == 500 * SAT));
}

#[test]
fn an_unobserved_wallet_or_excluded_provider_row_prevents_a_false_receipt() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[(SCRIPT_A, 1_000_100), (FOREIGN_SCRIPT, 100)],
        true,
    );
    shared_row(
        &conn,
        "maker",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        100,
        &raw,
        true,
    );
    conn.execute(
        "UPDATE transactions SET kind_override='income' WHERE id='maker'",
        [],
    )
    .unwrap();
    let held = |required: &str| {
        run_journals(&conn);
        let holds = quarantines(&conn);
        assert!(
            holds.iter().any(|(id, reason, detail)| id == "maker"
                && reason == "privacy_hop_unresolved"
                && detail["required_for"] == required
                && (required != "complete_wallet_history"
                    || detail["missing_source_wallet_ids"] == json!(["w-b"]))
                && detail["classifiable_receipt"].is_null()),
            "{holds:?}"
        );
        assert!(entries(&conn).iter().all(|(id, _, _)| id != "maker"));
    };
    for synced in [None, Some("2026-01-02T00:00:00Z")] {
        conn.execute("UPDATE wallets SET config_json=json_set(config_json,'$.last_synced_at',?) WHERE id='w-b'",[synced]).unwrap();
        held("complete_wallet_history");
    }
    conn.execute("UPDATE wallets SET config_json=json_set(config_json,'$.last_synced_at','2026-01-04T00:00:00Z') WHERE id='w-b'",[]).unwrap();
    conn.execute("UPDATE wallets SET config_json=json_set(config_json,'$.birthday','2026-01-04') WHERE id='w-b'",[]).unwrap();
    held("complete_wallet_history");
    conn.execute(
        "UPDATE wallets SET config_json=json_remove(config_json,'$.birthday') WHERE id='w-b'",
        [],
    )
    .unwrap();
    conn.execute("INSERT INTO freshness_source_states(profile_id,source_key,source_type,source_label,status,updated_at) VALUES('p','onchain_wallet:w-b','onchain_wallet','B','partially_stale','fixed')",[]).unwrap();
    held("complete_wallet_history");
    conn.execute(
        "UPDATE freshness_source_states SET status='fresh',blocking_reports=1",
        [],
    )
    .unwrap();
    held("complete_wallet_history");
    conn.execute("UPDATE freshness_source_states SET blocking_reports=0", [])
        .unwrap();
    insert_wallet(
        &conn,
        "parent",
        "Samourai",
        "samourai",
        json!({"role":"parent"}),
    );
    run_journals(&conn);
    assert!(entries(&conn)
        .iter()
        .any(|(id, kind, n)| id == "maker" && kind == "income" && *n == 100 * SAT));
    insert_tx(
        &conn,
        "excluded",
        "w-b",
        "provider-payment-43",
        false,
        "2026-01-03T10:00:00Z",
        "outbound",
        200 * SAT,
        0,
        "withdrawal",
        &raw,
    );
    conn.execute("UPDATE transactions SET excluded=1 WHERE id='excluded'", [])
        .unwrap();
    held("included_chain_observations");
    conn.execute(
        "UPDATE transactions SET external_id=?1, raw_json='{}' WHERE id='excluded'",
        ["provider-payment-43"],
    )
    .unwrap();
    conn.execute(
        "UPDATE transactions SET external_id='provider-payment-43' WHERE id='maker'",
        [],
    )
    .unwrap();
    held("included_chain_observations");
}

#[test]
fn a_plain_receiving_row_beside_a_free_remix_still_needs_classification() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[
            (SCRIPT_A, 1_000_000),
            (SCRIPT_B, 500),
            (FOREIGN_SCRIPT, 999_000),
        ],
        false,
    );
    shared_row(
        &conn,
        "remix",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        0,
        &raw,
        true,
    );
    conn.execute(
        "UPDATE transactions SET privacy_boundary=NULL WHERE id='remix'",
        [],
    )
    .unwrap();
    shared_row(
        &conn,
        "plain",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        500,
        &raw,
        false,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    assert!(
        held.iter().any(|(id, reason, detail)| id == "plain"
            && reason == "privacy_hop_unresolved"
            && detail["classifiable_receipt"] == true),
        "{held:?}"
    );
    assert!(entries(&conn).iter().all(|(id, _, _)| id != "plain"));
    conn.execute(
        "UPDATE transactions SET kind_override='income' WHERE id='plain'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    assert!(entries(&conn)
        .iter()
        .any(|(id, kind, n)| id == "plain" && kind == "income" && *n == 500 * SAT));
}

#[test]
fn every_input_valued_suggests_the_mining_fee_only_up_to_it() {
    // Electrum-style graphs state every previous output: the whole fee is
    // 1,000,000 + 1,000,000 - 999,700 - 999,700 = 600 sat.
    for (peer_value, suggested) in [(1_000_000, json!("network_fee")), (999_500, Value::Null)] {
        let conn = seed();
        let outputs = [(SCRIPT_B, 999_700), (FOREIGN_SCRIPT, 999_700)];
        let inputs = [
            (TX_FUND, 0, Some((SCRIPT_A, 1_000_000))),
            (PEER, 0, Some((FOREIGN_SCRIPT, peer_value))),
        ];
        let sender = graph(TX_MIX, &inputs, &outputs, true);
        let receiver = graph(TX_MIX, &inputs, &outputs, false);
        shared_row(
            &conn,
            "mix-a",
            "w-a",
            TX_MIX,
            "2026-01-03T10:00:00Z",
            "outbound",
            1_000_000,
            &sender,
            true,
        );
        shared_row(
            &conn,
            "mix-b",
            "w-b",
            TX_MIX,
            "2026-01-03T10:00:00Z",
            "inbound",
            999_700,
            &receiver,
            false,
        );
        run_journals(&conn);
        let held = quarantines(&conn);
        let detail = &held
            .iter()
            .find(|(id, reason, _)| {
                id == "mix-a" && reason == "shared_transaction_residual_unclassified"
            })
            .expect("held")
            .2;
        assert_eq!(
            detail["total_fee_msat"],
            (peer_value + 1_000_000 - 1_999_400) * SAT
        );
        assert_eq!(
            detail["suggested_classification"], suggested,
            "{peer_value}"
        );
    }
}

#[test]
fn a_row_that_misstates_its_wallets_net_keeps_todays_hold() {
    let conn = seed();
    let outputs = [(SCRIPT_B, 999_700), (FOREIGN_SCRIPT, 999_700)];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &outputs,
        true,
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 0, None)],
        &outputs,
        false,
    );
    // Check the graph judgement independently of the journal's second
    // quantity check. Report callers also consume this judgement directly.
    let index = json!({"by_script": {
        (SCRIPT_A): [{"wallet_id":"w-a","chain":"bitcoin","network":"main"}],
        (SCRIPT_B): [{"wallet_id":"w-b","chain":"bitcoin","network":"main"}],
    }});
    let observed = |wallet: &str, direction: &str, amount: i64, raw: &str| {
        let mut row = json!({
            "id": wallet, "wallet_id":wallet, "external_id":TX_MIX, "external_id_kind":"txid",
            "wallet_kind":"address","config_json":r#"{"chain":"bitcoin","network":"main"}"#,
            "asset":"BTC", "direction":direction, "amount":amount*SAT, "fee":0,
            "privacy_boundary":"coinjoin", "raw_json":raw, "observation_authority_version":1,
            "observation_graph_hash":evidence::graph_hash(&json!(raw)).unwrap().0,
        });
        row["observation_quantity_hash"] = json!(evidence::observed_hash(&row).unwrap().0);
        row
    };
    for (debit, expected) in [(1_000_000, true), (999_000, false)] {
        let rows = [
            observed("w-a", "outbound", debit, &sender),
            observed("w-b", "inbound", 999_700, &receiver),
        ];
        let judged = kassiber_custody::onchain::shared_transactions(&rows, &index, &[]).unwrap();
        assert_eq!(judged.contains_key(TX_MIX), expected, "{debit}");
    }
    // A's row states 999,000 sat, not its net of 1,000,000.
    shared_row(
        &conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        999_000,
        &sender,
        true,
    );
    shared_row(
        &conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        999_700,
        &receiver,
        false,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    assert!(held.iter().any(|(id, _, _)| id == "mix-a"));
    assert!(held
        .iter()
        .all(|(_, reason, _)| reason != "shared_transaction_residual_unclassified"));
}

#[test]
fn conflicting_parent_keeps_hold() {
    let conn = seed();
    let outputs = [(SCRIPT_B, 999_700), (FOREIGN_SCRIPT, 999_700)];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 999_700))), (PEER, 0, None)],
        &outputs,
        true,
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 0, None)],
        &outputs,
        false,
    );
    shared_row(
        &conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        999_700,
        &sender,
        true,
    );
    shared_row(
        &conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        999_700,
        &receiver,
        false,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    for id in ["mix-a", "mix-b"] {
        assert!(
            held.iter().any(|(row, reason, detail)| row == id
                && reason == "privacy_hop_unresolved"
                && detail["required_for"] == "consistent_chain_observations"),
            "{held:?}"
        );
        assert!(!entries(&conn).iter().any(|(row, _, _)| row == id));
    }
}

fn review_shared(
    conn: &Connection,
    kind: &str,
    args: Value,
) -> Result<Value, kassiber_journals::review_workflow::Error> {
    use kassiber_custody::codec::{from_json, to_json};
    use kassiber_journals::review_workflow::execute;
    use kassiber_transfers::{Scope, SystemSources};
    execute(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        kind,
        &from_json(&args).unwrap(),
        "gui",
        &SystemSources,
    )
    .map(|v| to_json(&v))
}

#[test]
fn shared_review_binds_the_live_question_and_undo_reopens_it() {
    let conn = seed();
    mix_between_wallets(&conn);
    conn.execute(
        "UPDATE transactions SET external_id=' ' || upper(external_id) || ' ' WHERE id='mix-b'",
        [],
    )
    .unwrap();
    let review = |kind, args: Value| review_shared(&conn, kind, args);
    let cases = review("review.cases", json!({})).unwrap();
    let questions = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case.get("shared_transaction").is_some())
        .collect::<Vec<_>>();
    assert_eq!(questions.len(), 1);
    let q = &questions[0]["shared_transaction"];
    assert_eq!(q["txid"], TX_MIX);
    assert_eq!(q["residual_msat"], 300 * SAT);
    assert!(q.get("own_inputs").is_none());
    assert_eq!(
        questions[0]["supported_operations"],
        json!(["shared_residual_classification"])
    );
    let operation = json!({"type":"shared_residual_classification","txids":[TX_MIX],"classification":"service_fee","amount_msat":"200000","reason":"Confirmed service fee and miner fee"});
    let plan = |operation: Value, version: &Value| {
        review(
            "review.plan",
            json!({"expected_input_version":version,"operations":[operation]}),
        )
    };
    let mut invalid = operation.clone();
    invalid["txids"] = json!([TX_MIX, TX_NEXT]);
    assert!(plan(invalid, &cases["input_version"]).is_err());
    let artifact = plan(operation.clone(), &cases["input_version"]).unwrap();
    assert!(shared_answers::active(&conn, "p").unwrap().is_empty());
    assert_eq!(
        artifact["before"]["shared_transactions"][0]["residual_msat"],
        300 * SAT
    );
    assert_eq!(
        artifact["after"]["shared_transactions"][0]["answer"]["payment_msat"],
        200 * SAT
    );
    assert_eq!(
        artifact["after"]["shared_transactions"][0]["answer"]["network_fee_msat"],
        100 * SAT
    );
    assert!(!artifact.to_string().contains(PEER));
    let apply = |artifact: &Value, key: &str| {
        review(
            "review.apply",
            json!({"artifact":artifact,"idempotency_key":key}),
        )
    };
    // Fail after the nested shared-answer savepoint has been released.
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_receipt BEFORE INSERT ON review_workflow_receipts
         BEGIN SELECT RAISE(ABORT, 'receipt unavailable'); END;",
    )
    .unwrap();
    assert!(apply(&artifact, "service-fee").is_err());
    assert!(shared_answers::history(&conn, "p", TX_MIX)
        .unwrap()
        .is_empty());
    assert_eq!(
        review("review.cases", json!({})).unwrap()["input_version"],
        cases["input_version"]
    );
    conn.execute_batch("DROP TRIGGER fail_receipt;").unwrap();
    let receipt = apply(&artifact, "service-fee").unwrap();
    assert_eq!(receipt["transaction_ids"], json!(["mix-a", "mix-b"]));
    assert_eq!(apply(&artifact, "service-fee").unwrap(), receipt);
    assert!(apply(&artifact, "second-key").is_err());
    let answered = review("review.cases", json!({})).unwrap();
    assert_eq!(answered["shared_answers"][0]["txid"], TX_MIX);
    assert_eq!(
        answered["shared_answers"][0]["classification"],
        "service_fee"
    );
    assert!(plan(operation.clone(), &answered["input_version"]).is_err());
    let undo = json!({"type":"undo_shared_residual","txids":[TX_MIX],"reason":"Reopen answer"});
    let artifact = plan(undo, &answered["input_version"]).unwrap();
    apply(&artifact, "undo-answer").unwrap();
    let reopened = review("review.cases", json!({})).unwrap();
    assert!(reopened.get("shared_answers").is_none());
    assert!(reopened["cases"]
        .as_array()
        .unwrap()
        .iter()
        .any(|case| case["shared_transaction"]["txid"] == TX_MIX));
    assert_eq!(
        shared_answers::history(&conn, "p", TX_MIX).unwrap().len(),
        2
    );
}

#[test]
fn a_gain_beside_a_move_classifies_only_the_uncovered_receipt() {
    let conn = seed();
    // Acquisition plans bind the book's identity as well as its input version.
    conn.execute(
        "INSERT INTO settings(key,value) VALUES ('database_instance_id',?)",
        ["d".repeat(32)],
    )
    .unwrap();
    let outputs = [(SCRIPT_B, 1_000_500), (FOREIGN_SCRIPT, 999_000)];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &outputs,
        true,
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 0, None)],
        &outputs,
        false,
    );
    shared_row(
        &conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        1_000_000,
        &sender,
        true,
    );
    shared_row(
        &conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        1_000_500,
        &receiver,
        false,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    assert!(
        held.iter().any(|(id, reason, detail)| id == "mix-b"
            && reason == "privacy_hop_unresolved"
            && detail["receipt_msat"] == 500 * SAT),
        "{held:?}"
    );
    let cases = review_shared(&conn, "review.cases", json!({})).unwrap();
    let receipt = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["transaction_id"] == "mix-b")
        .unwrap();
    assert_eq!(receipt["receipt_msat"], 500 * SAT);
    assert_eq!(receipt["supported_operations"], json!(["kind_override"]));
    let artifact = review_shared(
        &conn,
        "review.plan",
        json!({
            "expected_input_version":cases["input_version"],
            "operations":[{
                "type":"kind_override", "kind":"income", "transaction_id":"mix-b",
                "reason":"The owner confirms the additional 500 sat is maker income"
            }]
        }),
    )
    .unwrap();
    review_shared(
        &conn,
        "review.apply",
        json!({"artifact":artifact,"idempotency_key":"maker-income"}),
    )
    .unwrap();
    assert_eq!(quarantines(&conn), []);
    let booked = entries(&conn);
    assert!(
        booked.contains(&("mix-b".into(), "income".into(), 500 * SAT)),
        "{booked:?}"
    );
    assert!(
        booked.contains(&("mix-b".into(), "transfer_in".into(), 1_000_000 * SAT)),
        "{booked:?}"
    );
}

#[test]
fn service_fee_and_payment_splits_cannot_exceed_the_known_network_fee() {
    use kassiber_custody::interpretation::shared_transaction::validate_split;
    assert!(validate_split("network_fee", 300, None, Some(100)).is_err());
    assert!(validate_split("network_fee", 300, Some(500), None).is_err());
    assert!(validate_split("external_loss", 300, Some(999), None).is_err());
    for kind in ["external_payment", "service_fee"] {
        assert!(validate_split(kind, 300, Some(199), Some(100)).is_err());
        assert_eq!(validate_split(kind, 300, Some(200), Some(100)), Ok(100));
        assert!(validate_split(kind, 300, Some(301), None).is_err());
        assert!(validate_split(kind, 300, None, None).is_err());
        let conn = seed();
        mix_between_wallets(&conn);
        answer(
            &conn,
            TX_MIX,
            &[&fund_outpoint()],
            &[&mix_outpoint()],
            300 * SAT,
            kind,
            Some(200 * SAT),
        );
        run_journals(&conn);
        assert_eq!(quarantines(&conn), []);
        let booked = entries(&conn);
        assert!(
            booked.contains(&("mix-a".into(), "disposal".into(), -200 * SAT)),
            "{booked:?}"
        );
        assert!(
            booked
                .iter()
                .any(|(id, k, n)| id == "mix-a" && k.contains("fee") && *n == -100 * SAT),
            "{booked:?}"
        );
    }
}

#[test]
fn an_electrum_free_remix_without_a_boundary_uses_the_observed_wallet_delta() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &[(SCRIPT_A, 1_000_000), (FOREIGN_SCRIPT, 1_000_000)],
        false,
    );
    let mut raw: Value = serde_json::from_str(&raw).unwrap();
    raw["component"] = json!({"fee_attribution":"implicit_wallet_delta"});
    raw["source"] = json!("electrum");
    shared_row(
        &conn,
        "remix",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        0,
        &raw.to_string(),
        false,
    );
    conn.execute("UPDATE transactions SET kind='fee' WHERE id='remix'", [])
        .unwrap();
    conn.execute("UPDATE chain_observation_provenance SET fee_attribution='implicit_wallet_delta',observer_kinds_json='[\"electrum\"]' WHERE transaction_id='remix'",[]).unwrap();
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    assert!(entries(&conn).iter().all(|(id, _, _)| id != "remix"));
}

#[test]
fn an_answer_resolves_a_samourai_lifecycle_mix_and_preserves_its_movement() {
    let conn = seed();
    for (wallet, section) in [("w-a", "premix"), ("w-b", "postmix")] {
        conn.execute(
            "UPDATE wallets SET config_json=json_set(config_json,'$.samourai',json(?)) WHERE id=?",
            params![
                json!({"role":"child","group_id":"family","section":section}).to_string(),
                wallet
            ],
        )
        .unwrap();
    }
    mix_between_wallets(&conn);
    run_journals(&conn);
    let held = quarantines(&conn);
    assert!(
        held.iter()
            .any(|(_, reason, _)| reason == "shared_transaction_residual_unclassified"),
        "{held:?}"
    );
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "network_fee",
        None,
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);
    let booked = entries(&conn);
    assert!(
        booked.contains(&("mix-b".into(), "transfer_in".into(), 999_700 * SAT)),
        "{booked:?}"
    );
    assert!(
        booked
            .iter()
            .any(|(id, kind, n)| id == "mix-a" && kind.contains("fee") && *n == -300 * SAT),
        "{booked:?}"
    );
}

#[test]
fn adding_a_wallet_that_owns_another_output_reopens_the_answer() {
    let conn = seed();
    conn.execute("DELETE FROM wallets WHERE id='w-b'", [])
        .unwrap();
    let outputs = [
        (SCRIPT_A, 990_000),
        (SCRIPT_B, 9_700),
        (FOREIGN_SCRIPT, 999_700),
    ];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &outputs,
        true,
    );
    shared_row(
        &conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        10_000,
        &sender,
        true,
    );
    let stale = answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        10_000 * SAT,
        "external_payment",
        Some(9_700 * SAT),
    );
    run_journals(&conn);
    assert_eq!(quarantines(&conn), []);

    insert_wallet(
        &conn,
        "w-b",
        "Wallet B",
        "address",
        json!({"chain":"bitcoin","network":"main","addresses":[ADDRESS_B]}),
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 0, None)],
        &outputs,
        false,
    );
    shared_row(
        &conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        9_700,
        &receiver,
        false,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    let (_, _, detail) = held
        .iter()
        .find(|(_, reason, _)| reason == "shared_transaction_residual_unclassified")
        .expect("ownership changed");
    assert_eq!(detail["stale_answer_id"], stale["id"]);
    assert_eq!(detail["residual_msat"], 300 * SAT);
    assert_eq!(
        detail["own_outputs"],
        json!([mix_outpoint(), format!("{TX_MIX}:1")])
    );
    assert!(!entries(&conn)
        .iter()
        .any(|(id, kind, _)| id == "mix-a" && kind == "disposal"));
}

#[test]
fn inconsistent_input_sets_never_authorize_an_answer() {
    let conn = seed();
    let outputs = [(SCRIPT_B, 999_700), (FOREIGN_SCRIPT, 999_700)];
    let sender = graph(
        TX_MIX,
        &[(TX_FUND, 0, Some((SCRIPT_A, 1_000_000))), (PEER, 0, None)],
        &outputs,
        true,
    );
    let receiver = graph(
        TX_MIX,
        &[(TX_FUND, 0, None), (PEER, 1, None)],
        &outputs,
        false,
    );
    shared_row(
        &conn,
        "mix-a",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "outbound",
        1_000_000,
        &sender,
        true,
    );
    shared_row(
        &conn,
        "mix-b",
        "w-b",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        999_700,
        &receiver,
        false,
    );
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "network_fee",
        None,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    for id in ["mix-a", "mix-b"] {
        assert!(
            held.iter().any(|(row, reason, detail)| row == id
                && reason == "privacy_hop_unresolved"
                && detail["required_for"] == "consistent_chain_observations"),
            "{held:?}"
        );
    }
}

#[test]
fn an_external_loss_answers_custody_and_preserves_the_tax_hold() {
    let conn = seed();
    mix_between_wallets(&conn);
    answer(
        &conn,
        TX_MIX,
        &[&fund_outpoint()],
        &[&mix_outpoint()],
        300 * SAT,
        "external_loss",
        None,
    );
    run_journals(&conn);
    let held = quarantines(&conn);
    assert!(
        held.iter()
            .any(|(_, reason, _)| reason == "non_sale_disposal_kind"),
        "{held:?}"
    );
    assert!(!held
        .iter()
        .any(|(_, reason, _)| reason == "shared_transaction_residual_unclassified"));
    assert!(!entries(&conn)
        .iter()
        .any(|(id, kind, _)| { id == "mix-a" && (kind == "disposal" || kind.contains("fee")) }));
}

#[test]
fn a_known_book_input_with_no_losing_row_never_becomes_income() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[
            (TX_FUND, 0, Some((SCRIPT_A, 1_000_000))),
            (PEER, 0, Some((SCRIPT_B, 200))),
        ],
        &[(SCRIPT_A, 1_000_100), (FOREIGN_SCRIPT, 100)],
        true,
    );
    shared_row(
        &conn,
        "maker",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        100,
        &raw,
        true,
    );
    conn.execute(
        "UPDATE transactions SET kind_override='income' WHERE id='maker'",
        [],
    )
    .unwrap();
    run_journals(&conn);
    assert!(quarantines(&conn).iter().any(
        |(id, _, detail)| id == "maker" && detail["required_for"] == "complete_wallet_history"
    ));
    assert!(entries(&conn).iter().all(|(id, _, _)| id != "maker"));
}

#[test]
fn only_fixed_addresses_can_rule_out_known_scripts_before_the_scan_start() {
    let conn = seed();
    let raw = graph(
        TX_MIX,
        &[
            (TX_FUND, 0, Some((SCRIPT_A, 1_000_000))),
            (PEER, 0, Some((FOREIGN_SCRIPT, 1_000_000))),
        ],
        &[(SCRIPT_A, 1_000_500), (FOREIGN_SCRIPT, 999_000)],
        true,
    );
    shared_row(
        &conn,
        "maker",
        "w-a",
        TX_MIX,
        "2026-01-03T10:00:00Z",
        "inbound",
        500,
        &raw,
        true,
    );
    conn.execute(
        "UPDATE transactions SET kind_override='income' WHERE id='maker'",
        [],
    )
    .unwrap();
    let classified = || {
        run_journals(&conn);
        entries(&conn)
            .iter()
            .any(|(id, kind, n)| id == "maker" && kind == "income" && *n == 500 * SAT)
    };
    conn.execute("UPDATE wallets SET config_json=json_set(config_json,'$.birthday','2026-01-04') WHERE id='w-b'",[]).unwrap();
    assert!(classified());
    conn.execute("UPDATE wallets SET kind='descriptor' WHERE id='w-b'", [])
        .unwrap();
    assert!(!classified());
    conn.execute("UPDATE wallets SET kind='silent-payment',config_json=json_set(json_remove(config_json,'$.birthday'),'$.sp_scan_start_height',1000) WHERE id='w-b'",[]).unwrap();
    assert!(!classified());
    conn.execute("UPDATE wallets SET config_json=json_set(config_json,'$.sp_scan_start_height',0) WHERE id='w-b'",[]).unwrap();
    assert!(classified());
}
