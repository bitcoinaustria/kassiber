//! Coinos invoices as merchant evidence (`GET /invoices`): stored apart
//! from the rows, linked to the payments that paid them, never with a
//! secret, invoice string or zap request (docs/reference/coinos.md).
use super::coinos_api::{fake_with, id, payments, record, sample, shown, targets, REGTEST};
use super::*;
use kassiber_transactions::merchant_evidence::{self, Filter};
use serde_json::Value as J;

const REGTEST_INVOICES: &str =
    include_str!("../../../../../../docs/exchanges/samples/coinos/invoices.json");

/// What an invoice carries that must never be stored.
const SECRET: &str = "whsec-sentinel-0001";
const WEBHOOK: &str = "https://hooks.example/coinos-webhook-sentinel";
const PREIMAGE: &str = "7a1100000000000000000000000000000000000000000000000000000000f00d";
const BOLT11: &str = "lnbcrt21u1pninvoicesentinel";
const INVOICE_HASH: &str = "7b2200000000000000000000000000000000000000000000000000000000cafe";
const REQUEST: &str = "request-sentinel-0002";
const OWNER: &str = "0wner-uid-5entinel";
const AID: &str = "5f0c3a2e-8d1b-4c6e-9a7f-2b4d6e8f0a1c";

/// An invoice as `/invoices` lists it, with `extra` fields.
fn invoice(n: u32, kind: &str, amount: i64, received: i64, extra: J) -> J {
    let mut row = json!({
        "id": id(n), "aid": AID, "uid": OWNER, "type": kind, "amount": amount,
        "tip": null, "received": received, "pending": 0, "items": [],
        "created": 1_733_300_000_000_i64 + i64::from(n), "rate": 95000.5, "currency": "EUR",
        "secret": SECRET, "webhook": WEBHOOK, "request_id": REQUEST,
        "hash": BOLT11, "text": BOLT11, "paymentHash": INVOICE_HASH,
        "user": {"username": "merchant-sentinel"}, "own": true,
    });
    for (key, value) in extra.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

/// Invoices of every status; 91 and 93 were paid by payments 1 and 3.
fn invoices() -> Vec<J> {
    vec![
        invoice(
            91,
            "lightning",
            2000,
            2100,
            json!({"tip": 100, "preimage": PREIMAGE, "memo": "Table 7",
                "items": [{"id": "latte", "name": "Latte", "price": 3.5, "quantity": 2, "image": "latte.png"}]}),
        ),
        invoice(
            93,
            "bitcoin",
            50_000,
            50_000,
            json!({"memo": "{\"kind\":9734,\"pubkey\":\"zapper-sentinel\"}"}),
        ),
        invoice(95, "lightning", 0, 0, json!({"memo": "any amount"})),
        invoice(
            96,
            "internal",
            10_000,
            4000,
            json!({"rate": 100000, "currency": "USD"}),
        ),
        invoice(
            97,
            "liquid",
            20_000,
            0,
            json!({"pending": 20_000, "rate": null}),
        ),
    ]
}

fn sync(payments: Vec<J>, invoices: Vec<J>) -> (loopback::Fake, loopback::Run) {
    let fake = fake_with(payments, invoices, 401);
    let run = run(&backend("coinos", &fake.url), "coinos", "", true, online());
    (fake, run)
}

fn list(conn: &Connection, filter: Filter<'_>) -> Vec<Py> {
    match merchant_evidence::list(conn, "p", filter).unwrap() {
        Py::List(records) => records,
        other => panic!("{other:?}"),
    }
}

fn by_id(records: &[Py], n: &str) -> Py {
    records
        .iter()
        .find(|r| at(r, "external_id") == &s(n))
        .unwrap_or_else(|| panic!("no invoice {n}"))
        .clone()
}

fn dump(value: &Py) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap()
}

fn tables_present(conn: &Connection) -> bool {
    kassiber_store::optional::present(conn, kassiber_store::optional::MERCHANT_EVIDENCE).unwrap()
}

#[test]
fn coinos_stores_its_invoices_as_evidence_linked_to_their_payments() {
    let (fake, run) = sync(payments(), invoices());
    let result = run.result.unwrap();
    assert_eq!(targets(&fake), ["/payments", "/invoices"]);
    assert_eq!(
        dump(at(&result, "merchant_evidence")),
        r#"{"inserted": 5, "updated": 0, "unchanged": 0}"#
    );
    // Evidence changes no row: the same 12 payments, unpriced.
    assert_eq!(count(&run.conn, "SELECT count(*) FROM transactions"), 12);
    assert_eq!(
        count(&run.conn, "SELECT count(*) FROM transactions WHERE fiat_value_exact IS NOT NULL OR pricing_source_kind IS NOT NULL"),
        0
    );
    let records = list(&run.conn, Filter::default());
    assert_eq!(records.len(), 5);
    let tipped = by_id(&records, &id(91));
    let payment_1: String = run
        .conn
        .query_row(
            "SELECT id FROM transactions WHERE external_id=?",
            [format!("coinos:{}", id(1))],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        dump(&tipped),
        dump(&kassiber_pytext::loads(&format!(
            r#"{{"id": {record_id}, "source": "coinos", "record_type": "invoice", "external_id": "{invoice}",
                "wallet_id": {wallet_id}, "wallet": {wallet}, "account_ref": "{AID}", "rail": "lightning",
                "status": "paid", "occurred_at": "2024-12-04T08:13:20Z", "amount_msat": 2000000, "tip_msat": 100000,
                "received_msat": 2100000, "pending_msat": 0,
                "fiat": {{"currency": "EUR", "amount": "1.90001", "basis": "derived", "rate": "95000.5"}},
                "memo": "Table 7", "items": [{{"name": "Latte", "price": "3.5", "quantity": 2}}],
                "transactions": [{{"external_id": "coinos:{payment}", "transaction_id": "{payment_1}"}}],
                "updated_at": {updated}}}"#,
            record_id = dump(at(&tipped, "id")),
            invoice = id(91),
            wallet_id = dump(at(&tipped, "wallet_id")),
            wallet = dump(at(&tipped, "wallet")),
            payment = id(1),
            updated = dump(at(&tipped, "updated_at")),
        ))
        .unwrap())
    );
    // A zap request is not a memo; an any-amount invoice has no price.
    let onchain = by_id(&records, &id(93));
    assert_eq!(at(&onchain, "memo"), &Py::Null);
    assert_eq!(at(&onchain, "rail"), &s("bitcoin"));
    let open = by_id(&records, &id(95));
    assert_eq!(at(&open, "status"), &s("open"));
    assert_eq!(at(&open, "amount_msat"), &Py::Null);
    assert_eq!(
        dump(at(&open, "fiat")),
        r#"{"currency": "EUR", "amount": null, "basis": null, "rate": "95000.5"}"#
    );
    assert_eq!(at(&open, "transactions"), &Py::List(vec![]));
    let partial = by_id(&records, &id(96));
    assert_eq!(at(&partial, "status"), &s("partial"));
    assert_eq!(at(at(&partial, "fiat"), "amount"), &s("10"));
    let pending = by_id(&records, &id(97));
    assert_eq!(at(&pending, "status"), &s("pending"));
    assert_eq!(at(at(&pending, "fiat"), "amount"), &Py::Null);
    // The reader finds an invoice by the transaction it names.
    let named = list(
        &run.conn,
        Filter {
            transaction_id: Some(&payment_1),
            ..Filter::default()
        },
    );
    assert_eq!(named.len(), 1);
    assert_eq!(at(&named[0], "external_id"), &s(id(91)));
}

/// Nothing an invoice must not keep reaches either table, in any column.
#[test]
fn coinos_never_stores_an_invoice_secret_webhook_preimage_or_invoice_string() {
    let (_, run) = sync(payments(), invoices());
    run.result.unwrap();
    let mut stored = String::new();
    for table in ["merchant_evidence_records", "merchant_evidence_links"] {
        let mut statement = run.conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let width = statement.column_count();
        let rows: Vec<String> = statement
            .query_map([], |r| {
                Ok((0..width)
                    .map(|i| shown(r.get_ref(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(!rows.is_empty(), "{table}");
        stored.push_str(&rows.join("\n"));
    }
    // The dump holds the stored text: the kept memo and item are in it.
    assert!(stored.contains("Table 7") && stored.contains("Latte"));
    for secret in [
        SECRET,
        WEBHOOK,
        "hooks.example",
        PREIMAGE,
        BOLT11,
        INVOICE_HASH,
        REQUEST,
        OWNER,
        "merchant-sentinel",
        "zapper-sentinel",
        "latte.png",
        "\"id\"",
    ] {
        assert!(!stored.contains(secret), "{secret} was stored");
    }
}

#[test]
fn a_second_sync_keeps_unchanged_invoices_and_updates_changed_ones() {
    let fake = fake_with(payments(), invoices(), 401);
    let first = run(&backend("coinos", &fake.url), "coinos", "", true, online());
    first.result.unwrap();
    let before: Vec<(String, String)> = {
        let mut statement = first
            .conn
            .prepare("SELECT id, updated_at FROM merchant_evidence_records ORDER BY id")
            .unwrap();
        statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let again = loopback::sync(
        &first.conn,
        &backend("coinos", &fake.url),
        "coinos",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(
        dump(at(&again, "merchant_evidence")),
        r#"{"inserted": 0, "updated": 0, "unchanged": 5}"#
    );
    // The partial invoice was paid in full, by a payment not yet confirmed.
    let mut later = invoices();
    later[3]["received"] = json!(10_000);
    let fake = fake_with(payments(), later, 401);
    let third = loopback::sync(
        &first.conn,
        &backend("coinos", &fake.url),
        "coinos",
        "",
        true,
        online(),
    )
    .unwrap();
    assert_eq!(
        dump(at(&third, "merchant_evidence")),
        r#"{"inserted": 0, "updated": 1, "unchanged": 4}"#
    );
    let records = list(&first.conn, Filter::default());
    assert_eq!(at(&by_id(&records, &id(96)), "status"), &s("paid"));
    // Every record keeps its id; the links are not duplicated.
    let ids: Vec<String> = before.iter().map(|(id, _)| id.clone()).collect();
    let mut after: Vec<String> = records
        .iter()
        .map(|r| kassiber_envelope::py_str(at(r, "id")))
        .collect();
    after.sort();
    assert_eq!(after, ids);
    assert_eq!(
        count(&first.conn, "SELECT count(*) FROM merchant_evidence_links"),
        2
    );
}

/// The regtest recording: each of the account's 11 invoices links to the
/// payment that paid it; the fiat invoice's price is derived from its rate.
#[test]
fn the_regtest_invoices_link_to_their_payments() {
    let recorded: Vec<J> = serde_json::from_str(REGTEST_INVOICES).unwrap();
    let (_, run) = sync(sample(REGTEST), recorded.clone());
    run.result.unwrap();
    let records = list(&run.conn, Filter::default());
    assert_eq!(records.len(), 11);
    for record in &records {
        let links = match at(record, "transactions") {
            Py::List(links) => links.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(links.len(), 1, "{}", dump(record));
        assert_ne!(at(&links[0], "transaction_id"), &Py::Null);
        assert_eq!(at(record, "status"), &s("paid"));
    }
    // 5 EUR at 92,000 EUR/BTC became 5,435 sats, which are 5.0002 EUR.
    let fiat = by_id(&records, "a182a3d1-752a-488e-8f9d-848cf251b660");
    assert_eq!(
        dump(at(&fiat, "fiat")),
        r#"{"currency": "EUR", "amount": "5.0002", "basis": "derived", "rate": "92000"}"#
    );
    assert_eq!(
        dump(at(
            &by_id(&records, "447dfb31-72c0-4ef7-b9a9-7147d61e614b"),
            "items"
        )),
        r#"[{"name": "Espresso", "price": "2.5", "quantity": 2}, {"name": "Croissant", "price": "3", "quantity": 1}]"#
    );
    let any = by_id(&records, "22a9b1a6-0c15-4468-bd6d-5eead22dcebc");
    assert_eq!(
        (at(&any, "amount_msat"), at(&any, "received_msat")),
        (&Py::Null, &Py::from(7_777_000))
    );
    let tipped = by_id(&records, "cc5a7920-f7c4-4b9a-a47e-c0378241ac2f");
    assert_eq!(
        (at(&tipped, "tip_msat"), at(&tipped, "received_msat")),
        (&Py::from(2_000_000), &Py::from(22_000_000))
    );
    // No preimage, invoice string or payment hash the recording holds.
    let stored: String = run
        .conn
        .query_row(
            "SELECT group_concat(external_id||'|'||COALESCE(memo,'')||'|'||items_json||'|'||COALESCE(account_ref,''), '\n') FROM merchant_evidence_records",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for invoice in &recorded {
        for key in ["preimage", "text", "hash", "paymentHash"] {
            if let Some(value) = invoice[key].as_str() {
                assert!(!stored.contains(value), "{key} {value} was stored");
            }
        }
    }
}

/// A malformed or unknown invoice refuses the whole sync, naming it; no
/// row and no merchant table is written. Refused consent or an offline
/// gate make no request at all.
#[test]
fn malformed_invoices_refuse_the_sync_and_store_nothing() {
    let cases: Vec<(J, &str)> = vec![
        (invoice(98, "zap", 1000, 0, json!({})), "type 'zap'"),
        (
            invoice(98, "Lightning!", 1000, 0, json!({})),
            "type 'unknown'",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"amount": 12.5})),
            "whole sats",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"received": null})),
            "whole sats",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"tip": -1})),
            "whole sats",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"created": null})),
            "creation time",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"currency": "euro"})),
            "currency",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"rate": 0})),
            "rate",
        ),
        (
            invoice(98, "lightning", 1000, 0, json!({"items": "latte"})),
            "items",
        ),
        (
            invoice(
                98,
                "lightning",
                1000,
                0,
                json!({"items": [{"name": "Latte", "price": 3}]}),
            ),
            "item",
        ),
        (
            invoice(
                98,
                "lightning",
                1000,
                0,
                json!({"items": [{"name": "Latte", "price": -3, "quantity": 1}]}),
            ),
            "item",
        ),
    ];
    for (bad, said) in cases {
        let mut listed = invoices();
        listed.push(bad);
        let (_, outcome) = sync(payments(), listed);
        let error = outcome.result.unwrap_err();
        assert_eq!(error.code, "validation", "{said}");
        assert!(error.message.contains(&id(98)), "{said}: {}", error.message);
        assert!(error.message.contains(said), "{said}: {}", error.message);
        assert_eq!(count(&outcome.conn, "SELECT count(*) FROM transactions"), 0);
        assert!(!tables_present(&outcome.conn));
    }
    // Answers that are not an invoice list.
    let mut twice = invoices();
    let mut changed = twice[0].clone();
    changed["received"] = json!(0);
    twice.push(changed);
    for listed in [vec![json!({"id": "not a uuid!"})], twice] {
        let (_, outcome) = sync(payments(), listed);
        assert_eq!(outcome.result.unwrap_err().code, "protocol_error");
        assert!(!tables_present(&outcome.conn));
    }
    // The same invoice listed twice is one invoice.
    let mut repeated = invoices();
    repeated.push(repeated[0].clone());
    let (_, outcome) = sync(payments(), repeated);
    outcome.result.unwrap();
    assert_eq!(
        count(
            &outcome.conn,
            "SELECT count(*) FROM merchant_evidence_records"
        ),
        5
    );
    // No consent, or offline: no request, no table.
    let fake = fake_with(payments(), invoices(), 401);
    let refused = run(&backend("coinos", &fake.url), "coinos", "", false, online());
    assert_eq!(refused.result.unwrap_err().code, "interaction_required");
    let offline = Arc::new(AtomicBool::new(true));
    let blocked = run(&backend("coinos", &fake.url), "coinos", "", true, offline);
    assert_eq!(blocked.result.unwrap_err().code, "network_egress_disabled");
    assert!(fake.seen.lock().unwrap().is_empty());
    assert!(!tables_present(&refused.conn) && !tables_present(&blocked.conn));
}

/// A sync with no invoice creates no merchant table.
#[test]
fn an_account_without_invoices_gets_no_merchant_table() {
    let (_, run) = sync(
        vec![record(1, "reconcile", 5, 1_733_400_000_000, json!({}))],
        vec![],
    );
    let result = run.result.unwrap();
    assert_eq!(
        dump(at(&result, "merchant_evidence")),
        r#"{"inserted": 0, "updated": 0, "unchanged": 0}"#
    );
    assert!(!tables_present(&run.conn));
    assert_eq!(list(&run.conn, Filter::default()), Vec::<Py>::new());
}
