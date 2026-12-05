#![cfg(feature = "test-harness")]
//! A channel close the Lightning wallet's CSV states without its fee: the
//! owner books the sweep's shortfall as network fees through the review
//! plan, at pair time (`pair` with `residual`) or afterwards on the held pair
//! (`classify_pair_residual`), each bound to the book and, afterwards, to the
//! pair as the owner saw it.
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_journals::review_workflow::{self, Error};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::Connection, Book};
use kassiber_transfers::{Scope, Sources};
use std::sync::atomic::{AtomicI64, Ordering};

const CLOCK: &str = "2026-10-31T12:00:00Z";
const FEES: i64 = 63_967_000 - 63_608_000;

struct Draws(AtomicI64);
impl Sources for Draws {
    fn uuid(&self, _: &Connection) -> Result<String, AppError> {
        let n = self.0.fetch_add(1, Ordering::Relaxed);
        Ok(format!("aaaaaaaa-aaaa-4aaa-8aaa-{n:012x}"))
    }
    fn now(&self, _: &Connection) -> Result<String, AppError> {
        Ok(CLOCK.into())
    }
}
fn draws() -> Draws {
    Draws(AtomicI64::new(1))
}

fn scope() -> Scope<'static> {
    Scope {
        workspace_id: "w",
        profile_id: "p",
    }
}

/// Breez (Lightning) funded with 63,968 sat; its close row debits 63,967 sat
/// with no fee and Sparrow receives 63,608 sat nine days later.
fn book() -> (tempfile::TempDir, Book) {
    let dir = tempfile::tempdir().unwrap();
    let book = Book::create(dir.path(), None).unwrap();
    book.connection()
        .execute_batch(
            r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025-01-01T00:00:00Z');
             INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','generic','2025-01-01T00:00:00Z');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('breez','w','p','Breez','custom','{"chain":"lightning","network":"main"}','2025-01-01T00:00:00Z');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('sparrow','w','p','Sparrow','address','{"chain":"bitcoin","network":"main","addresses":["bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"]}','2025-01-01T00:00:00Z');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,fiat_currency,fiat_rate,fiat_value_exact,raw_json,created_at)
               VALUES('fund','w','p','breez','fp-fund','breez:receive','BTC','inbound',63968000,0,0,'2025-01-10T00:00:00Z','deposit','EUR','50000','31.984','{}','2025-01-01T00:00:00Z');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,fiat_currency,fiat_rate,fiat_value_exact,raw_json,created_at)
               VALUES('close','w','p','breez','fp-close','breez:close','BTC','outbound',63967000,0,0,'2025-03-01T00:00:00Z','withdrawal','EUR','60000','38.3802','{}','2025-01-01T00:00:00Z');
             INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id_kind,external_id,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,fiat_currency,fiat_rate,fiat_value_exact,raw_json,created_at)
               VALUES('sweep','w','p','sparrow','fp-sweep','txid','e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5','BTC','inbound',63608000,0,0,'2025-03-10T00:00:00Z','deposit','EUR','61000','38.80088','{}','2025-01-01T00:00:00Z');"#,
        )
        .unwrap();
    (dir, book)
}

fn input_version(conn: &Connection) -> Value {
    conn.query_row(
        "SELECT journal_input_version FROM profiles WHERE id='p'",
        [],
        |row| row.get::<_, i64>(0),
    )
    .unwrap()
    .into()
}

fn run(conn: &Connection, operation: &str, args: Value) -> Result<Value, Error> {
    review_workflow::execute(conn, &scope(), operation, &args, "user", &draws())
}

fn plan_and_apply(conn: &Connection, operations: Value, key: &str) -> Result<Value, Error> {
    let artifact = run(
        conn,
        "review.plan",
        dict([
            ("operations", operations),
            ("expected_input_version", input_version(conn)),
        ]),
    )?;
    run(
        conn,
        "review.apply",
        dict([("artifact", artifact), ("idempotency_key", s(key))]),
    )
}

fn refusal(result: Result<Value, Error>) -> AppError {
    match result {
        Err(Error::Service(error)) => error,
        Err(Error::Build(error)) => panic!("build failed: {}", error.message),
        Ok(value) => panic!("expected a refusal, got {value:?}"),
    }
}

fn held(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT transaction_id FROM journal_quarantines WHERE profile_id='p' ORDER BY 1")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// The active component's attested fee legs: (amount, rail, authored source).
fn attested(conn: &Connection) -> Vec<(i64, String, String)> {
    conn.prepare(
        "SELECT leg.amount_msat, leg.rail, component.authored_source
         FROM custody_component_legs leg JOIN custody_components component ON component.id=leg.component_id
         WHERE component.profile_id='p' AND component.state='active'
           AND leg.role='fee' AND leg.notes='reviewed_residual:network_fee'",
    )
    .unwrap()
    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// `after.attested_fees` of a plan: (operation index, fee msat).
fn attested_preview(artifact: &Value) -> Vec<(i64, i64)> {
    let Some(Value::List(fees)) =
        get(&get(artifact, "after").cloned().unwrap(), "attested_fees").cloned()
    else {
        return vec![];
    };
    fees.iter()
        .map(|fee| {
            let int = |key: &str| match get(fee, key) {
                Some(Value::Int(n)) => i64::try_from(n.clone()).unwrap(),
                other => panic!("{key}: {other:?}"),
            };
            (int("operation"), int("network_fee_msat"))
        })
        .collect()
}

fn pair_operation(residual: Option<&str>) -> Value {
    let mut operation = dict([
        ("type", s("pair")),
        ("out_transaction_id", s("close")),
        ("in_transaction_id", s("sweep")),
        ("policy", s("carrying-value")),
        ("reason", s("Breez channel close swept to Sparrow")),
    ]);
    if let Some(residual) = residual {
        kassiber_envelope::set(&mut operation, "residual", s(residual));
    }
    operation
}

#[test]
fn a_pair_review_books_the_close_shortfall_as_an_attested_network_fee() {
    let (_dir, book) = book();
    let conn = book.connection();
    // The preview names the exact fee the owner attests, before consent.
    let artifact = run(
        conn,
        "review.plan",
        dict([
            (
                "operations",
                Value::List(vec![pair_operation(Some("network_fee"))]),
            ),
            ("expected_input_version", input_version(conn)),
        ]),
    )
    .unwrap_or_else(|_| panic!("plan refused"));
    assert_eq!(attested_preview(&artifact), vec![(0, FEES)]);
    plan_and_apply(
        conn,
        Value::List(vec![pair_operation(Some("network_fee"))]),
        "close-at-pair-time",
    )
    .unwrap_or_else(|_| panic!("apply refused"));
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert_eq!(
        attested(conn),
        vec![(FEES, "lightning".into(), "user".into())]
    );
}

#[test]
fn a_held_pair_is_classified_afterwards_bound_to_its_fingerprint() {
    let (_dir, book) = book();
    let conn = book.connection();
    plan_and_apply(
        conn,
        Value::List(vec![pair_operation(None)]),
        "close-paired",
    )
    .unwrap_or_else(|_| panic!("pair refused"));
    assert_eq!(held(conn), vec!["close".to_owned()]);
    let cases = run(conn, "review.cases", dict([("limit", 50.into())])).unwrap();
    let Some(Value::List(cases)) = get(&cases, "cases") else {
        panic!("cases")
    };
    let pair = cases
        .iter()
        .find_map(|case| get(case, "pair").cloned())
        .expect("a pair suspense case");
    let classify = |fingerprint: Value, residual: &str| {
        Value::List(vec![dict([
            ("type", s("classify_pair_residual")),
            ("pair_id", get(&pair, "pair_id").cloned().unwrap()),
            ("expected_fingerprint", fingerprint),
            ("residual", s(residual)),
            ("reason", s("Channel close and sweep fees")),
        ])])
    };
    let fingerprint = get(&pair, "pair_fingerprint").cloned().unwrap();

    let error = refusal(plan_and_apply(
        conn,
        classify(s("stale"), "network_fee"),
        "stale",
    ));
    assert_eq!(error.code, "review_case_changed", "{error:?}");
    let error = refusal(plan_and_apply(
        conn,
        classify(fingerprint.clone(), "retained_custody"),
        "unsupported",
    ));
    assert_eq!(error.code, "validation", "{error:?}");
    assert!(attested(conn).is_empty());

    let artifact = run(
        conn,
        "review.plan",
        dict([
            ("operations", classify(fingerprint.clone(), "network_fee")),
            ("expected_input_version", input_version(conn)),
        ]),
    )
    .unwrap_or_else(|_| panic!("plan refused"));
    assert_eq!(attested_preview(&artifact), vec![(0, FEES)]);
    plan_and_apply(
        conn,
        classify(fingerprint.clone(), "network_fee"),
        "classified",
    )
    .unwrap_or_else(|_| panic!("classification refused"));
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert_eq!(
        attested(conn),
        vec![(FEES, "lightning".into(), "user".into())]
    );
    // The pair changed: the same confirmation no longer matches it.
    let error = refusal(plan_and_apply(
        conn,
        classify(fingerprint, "network_fee"),
        "again",
    ));
    assert_eq!(error.code, "review_case_changed", "{error:?}");
}

#[test]
fn a_pair_that_holds_no_suspense_is_not_classified() {
    let (_dir, book) = book();
    let conn = book.connection();
    // The close row states its fee: the pair is exact and holds nothing.
    conn.execute_batch("UPDATE transactions SET amount=63608000, fee=359000 WHERE id='close'")
        .unwrap();
    plan_and_apply(conn, Value::List(vec![pair_operation(None)]), "exact")
        .unwrap_or_else(|_| panic!("pair refused"));
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    let pair = kassiber_transfers::review_cases::current_pairs(conn, &scope())
        .unwrap()
        .remove(0);
    let fingerprint = kassiber_transfers::review_cases::pair_fingerprint(conn, &pair).unwrap();
    let error = refusal(plan_and_apply(
        conn,
        Value::List(vec![dict([
            ("type", s("classify_pair_residual")),
            ("pair_id", get(&pair, "id").cloned().unwrap()),
            ("expected_fingerprint", s(fingerprint)),
            ("residual", s("network_fee")),
            ("reason", s("Channel close and sweep fees")),
        ])]),
        "no-suspense",
    ));
    assert_eq!(error.code, "review_case_changed", "{error:?}");
}

#[test]
fn review_operations_take_the_residual_only_where_it_applies() {
    use kassiber_transfers::review_operations::normalize;
    let mut bogus = pair_operation(Some("retained_custody"));
    assert_eq!(
        normalize(&Value::List(vec![bogus.clone()]))
            .unwrap_err()
            .code,
        "validation"
    );
    kassiber_envelope::set(&mut bogus, "type", s("dismiss_pair"));
    kassiber_envelope::set(&mut bogus, "residual", s("network_fee"));
    assert!(normalize(&Value::List(vec![bogus])).is_err());
    assert!(normalize(&Value::List(vec![pair_operation(Some("network_fee"))])).is_ok());
    let classify = |residual: &str| {
        Value::List(vec![dict([
            ("type", s("classify_pair_residual")),
            ("pair_id", s("p1")),
            ("expected_fingerprint", s("f1")),
            ("residual", s(residual)),
            ("reason", s("fees")),
        ])])
    };
    assert!(normalize(&classify("network_fee")).is_ok());
    assert!(normalize(&classify("suspense_continuation")).is_err());
}

fn channel_close(fee: Option<i64>) -> Value {
    let mut operation = dict([
        ("type", s("channel_close")),
        ("out_transaction_id", s("close")),
        ("in_transaction_id", s("sweep")),
        ("reason", s("Breez channel close swept to Sparrow")),
    ]);
    if let Some(fee) = fee {
        kassiber_envelope::set(&mut operation, "close_fee_msat", fee.into());
    }
    operation
}

/// `channel_close` composes the pair and its attested fee in one plan.
#[test]
fn a_channel_close_intent_pairs_and_books_its_fee_in_one_plan() {
    for (key, fee) in [("intent", None), ("intent-stated", Some(FEES))] {
        let (_dir, book) = book();
        let conn = book.connection();
        let artifact = run(
            conn,
            "review.plan",
            dict([
                ("operations", Value::List(vec![channel_close(fee)])),
                ("expected_input_version", input_version(conn)),
            ]),
        )
        .unwrap_or_else(|_| panic!("plan refused"));
        assert_eq!(attested_preview(&artifact), vec![(0, FEES)]);
        plan_and_apply(conn, Value::List(vec![channel_close(fee)]), key)
            .unwrap_or_else(|_| panic!("channel close refused"));
        assert!(held(conn).is_empty(), "{:?}", held(conn));
        assert_eq!(
            attested(conn),
            vec![(FEES, "lightning".into(), "user".into())]
        );
    }
}

/// A close whose receipt is the whole principal books no fee, and its
/// preview names none.
#[test]
fn an_exact_channel_close_books_no_fee() {
    let (_dir, book) = book();
    let conn = book.connection();
    conn.execute_batch("UPDATE transactions SET amount=63608000 WHERE id='close'")
        .unwrap();
    let artifact = run(
        conn,
        "review.plan",
        dict([
            ("operations", Value::List(vec![channel_close(None)])),
            ("expected_input_version", input_version(conn)),
        ]),
    )
    .unwrap_or_else(|_| panic!("plan refused"));
    let Some(Value::List(fees)) =
        get(&get(&artifact, "after").cloned().unwrap(), "attested_fees").cloned()
    else {
        panic!("the close is listed")
    };
    assert_eq!(get(&fees[0], "network_fee_msat"), Some(&Value::Null));
    plan_and_apply(conn, Value::List(vec![channel_close(None)]), "exact")
        .unwrap_or_else(|_| panic!("exact close refused"));
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert!(attested(conn).is_empty());
}

#[test]
fn a_channel_close_intent_refuses_rows_that_do_not_fit() {
    let mut huge = channel_close(None);
    kassiber_envelope::set(
        &mut huge,
        "close_fee_msat",
        Value::Int("1".repeat(60).parse().unwrap()),
    );
    let cases: [(&str, &str, Value); 18] = [
        // A stated fee that is not the difference.
        (
            "",
            "channel_close_conservation",
            channel_close(Some(FEES - 1)),
        ),
        // The receipt and the close swapped.
        ("", "channel_close_direction", {
            let mut op = channel_close(None);
            kassiber_envelope::set(&mut op, "out_transaction_id", s("sweep"));
            kassiber_envelope::set(&mut op, "in_transaction_id", s("close"));
            op
        }),
        (
            "UPDATE transactions SET occurred_at='2025-02-01T00:00:00Z' WHERE id='sweep'",
            "channel_close_chronology",
            channel_close(None),
        ),
        (
            r#"UPDATE wallets SET config_json='{"chain":"bitcoin","network":"main"}' WHERE id='breez'"#,
            "channel_close_rail",
            channel_close(None),
        ),
        (
            r#"UPDATE wallets SET config_json='{"chain":"liquid","network":"liquidv1"}' WHERE id='sparrow';
               UPDATE transactions SET asset='LBTC' WHERE id='sweep'"#,
            "channel_close_asset",
            channel_close(None),
        ),
        (
            "UPDATE transactions SET amount=63967001 WHERE id='sweep'",
            "channel_close_conservation",
            channel_close(None),
        ),
        // A stated fee beyond any machine integer is refused, not a panic.
        ("", "channel_close_conservation", huge),
        // An exchange credit is the platform's ledger, not an owned sweep,
        // even with a txid.
        (
            r#"UPDATE wallets SET kind='kraken' WHERE id='sparrow'"#,
            "channel_close_rail",
            channel_close(None),
        ),
        // An exchange wallet's credit stays the exchange's even when a chain
        // backend observed it.
        (
            "UPDATE wallets SET kind='kraken' WHERE id='sparrow';
             INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at)
             VALUES('sweep','w','p','sparrow',1,'[\"obs-1\"]','[\"esplora\"]','bitcoin','main','test-rev','0000000000000000000000000000000000000000000000000000000000000000','1111111111111111111111111111111111111111111111111111111111111111','exact','2025-03-10T00:00:00Z','2025-03-10T00:00:00Z');",
            "channel_close_rail",
            channel_close(None),
        ),
        // A tax-import container's deposit is no owned sweep, even with a txid.
        (
            "UPDATE wallets SET kind='blockpit' WHERE id='sparrow'",
            "channel_close_rail",
            channel_close(None),
        ),
        // A generic import (a Strike CSV in a custom wallet) the owner's own
        // backend never observed proves no sweep either.
        (
            "UPDATE wallets SET kind='custom' WHERE id='sparrow'",
            "channel_close_rail",
            channel_close(None),
        ),
        // A settled Lightning payment closed no channel.
        (
            "UPDATE transactions SET payment_hash='aa', kind='lnd_pay' WHERE id='close'",
            "channel_close_payment",
            channel_close(None),
        ),
        (
            "UPDATE transactions SET kind='lnd_pay' WHERE id='close'",
            "channel_close_payment",
            channel_close(None),
        ),
        // Only bitcoin closes a Lightning channel.
        (
            r#"UPDATE wallets SET config_json='{"chain":"liquid","network":"liquidv1"}' WHERE id IN ('sparrow','breez');
               UPDATE transactions SET asset='LBTC' WHERE id IN ('sweep','close','fund')"#,
            "channel_close_asset",
            channel_close(None),
        ),
        // A credit without a txid has no on-chain evidence.
        (
            "UPDATE transactions SET external_id='sparrow:credit', external_id_kind=NULL WHERE id='sweep'",
            "channel_close_rail",
            channel_close(None),
        ),
        // An undated close (the epoch placeholder) orders nothing.
        (
            "UPDATE transactions SET occurred_at='1970-01-01T00:00:00Z' WHERE id='close'",
            "channel_close_chronology",
            channel_close(None),
        ),
        // A receipt between the principal and the debit with its observed fee.
        (
            "UPDATE transactions SET amount=63000000, fee=967000 WHERE id='close'; UPDATE transactions SET amount=63500000 WHERE id='sweep'",
            "channel_close_conservation",
            channel_close(None),
        ),
        // A leg another pair already uses (an exact close books no fee and
        // would otherwise re-slice it).
        (
            "UPDATE transactions SET amount=63608000 WHERE id='close'",
            "channel_close_shared_leg",
            channel_close(None),
        ),
    ];
    for (setup, code, operation) in cases {
        let (_dir, book) = book();
        let conn = book.connection();
        if !setup.is_empty() {
            conn.execute_batch(setup).unwrap();
        }
        if code == "channel_close_shared_leg" {
            // An earlier review takes the closing row with another receipt.
            conn.execute_batch(
                "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,fiat_currency,fiat_rate,fiat_value_exact,raw_json,created_at)
                 VALUES('other','w','p','sparrow','fp-other','a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7','BTC','inbound',1000000,0,0,'2025-03-02T00:00:00Z','deposit','EUR','60000','0.6','{}','2025-01-01T00:00:00Z');",
            )
            .unwrap();
            kassiber_transfers::execute(
                conn,
                &scope(),
                "transfers.pair",
                &dict([
                    ("tx_out", s("close")),
                    ("tx_in", s("other")),
                    ("policy", s("carrying-value")),
                ]),
            )
            .unwrap();
        }
        let error = refusal(plan_and_apply(conn, Value::List(vec![operation]), code));
        assert_eq!(error.code, code, "{error:?}");
        assert!(error.hint.is_some(), "{error:?}");
        assert!(attested(conn).is_empty());
    }
    let mut negative = channel_close(None);
    kassiber_envelope::set(&mut negative, "close_fee_msat", (-1).into());
    assert!(
        kassiber_transfers::review_operations::normalize(&Value::List(vec![negative])).is_err()
    );
}

/// What the assistant sends back after consent: the plan's artifact,
/// unchanged, must pass the published `ui.review.apply` schema (and the
/// planned-artifact checks), then apply.
fn assistant_round_trip(conn: &Connection, operations: Value, key: &str) {
    let plan = kassiber_ai::get_tool("ui.review.plan").unwrap();
    let plan_args = dict([
        ("operations", operations.clone()),
        ("expected_input_version", input_version(conn)),
    ]);
    kassiber_ai::validate::validate_arguments(plan, &plan_args)
        .unwrap_or_else(|e| panic!("plan arguments: {e:?}"));
    let artifact = run(conn, "review.plan", plan_args).unwrap_or_else(|_| panic!("plan refused"));
    kassiber_ai::review::check_planned_artifact(&artifact).unwrap();
    let apply = kassiber_ai::get_tool("ui.review.apply").unwrap();
    let apply_args = dict([
        ("artifact", kassiber_envelope::json_ready(artifact.clone())),
        ("idempotency_key", s(key)),
    ]);
    kassiber_ai::validate::validate_arguments(apply, &apply_args)
        .unwrap_or_else(|e| panic!("apply arguments: {e:?}"));
    run(conn, "review.apply", apply_args).unwrap_or_else(|_| panic!("apply refused"));
}

#[test]
fn the_assistant_applies_a_plan_with_an_attested_fee_unchanged() {
    let (_dir, book) = book();
    let conn = book.connection();
    assistant_round_trip(
        conn,
        Value::List(vec![pair_operation(Some("network_fee"))]),
        "assistant-close",
    );
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert_eq!(
        attested(conn),
        vec![(FEES, "lightning".into(), "user".into())]
    );
}

/// An exact close books no fee but still takes both rows whole: a later pair
/// in the same batch cannot re-slice its send.
#[test]
fn a_later_pair_cannot_split_an_exact_close() {
    let (_dir, book) = book();
    let conn = book.connection();
    conn.execute_batch(
        "UPDATE transactions SET amount=63608000 WHERE id='close';
         INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id_kind,external_id,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,fiat_currency,fiat_rate,fiat_value_exact,raw_json,created_at)
         VALUES('other','w','p','sparrow','fp-other','txid','a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7','BTC','inbound',1000000,0,0,'2025-03-02T00:00:00Z','deposit','EUR','60000','0.6','{}','2025-01-01T00:00:00Z');",
    )
    .unwrap();
    let later = dict([
        ("type", s("pair")),
        ("out_transaction_id", s("close")),
        ("in_transaction_id", s("other")),
        ("policy", s("carrying-value")),
        ("reason", s("Same send, another receipt")),
    ]);
    let error = refusal(plan_and_apply(
        conn,
        Value::List(vec![channel_close(None), later]),
        "split",
    ));
    assert_eq!(error.code, "conflict", "{error:?}");
}

/// The assistant applies a channel-close plan unchanged, with a fee and
/// without one.
#[test]
fn the_assistant_applies_channel_close_plans_unchanged() {
    let (_dir, first) = book();
    let conn = first.connection();
    assistant_round_trip(
        conn,
        Value::List(vec![channel_close(Some(FEES))]),
        "ai-close",
    );
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert_eq!(
        attested(conn),
        vec![(FEES, "lightning".into(), "user".into())]
    );
    let (_dir2, exact) = book();
    let conn = exact.connection();
    conn.execute_batch("UPDATE transactions SET amount=63608000 WHERE id='close'")
        .unwrap();
    assistant_round_trip(conn, Value::List(vec![channel_close(None)]), "ai-exact");
    assert!(held(conn).is_empty(), "{:?}", held(conn));
    assert!(attested(conn).is_empty());
}
