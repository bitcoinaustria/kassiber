//! A business's customer payments and refunds, from the transaction's type to
//! the reports (docs/reference/tax.md#customer-payments-and-refunds).

#![cfg(feature = "test-harness")]

mod support;

use kassiber_pyjson::Value;
use support::{kind_of, list, path, text, Desk};

/// `sale` and `early` brought 100 EUR each. `same` pays the same sats back when
/// they are worth 120 EUR, which undoes the sale without a gain; `late` pays half of `early` back a year later. The
/// store recorded `sale` and `same` with their invoice.
const BOOK: &str = r#"
DELETE FROM transactions;
DELETE FROM wallets WHERE id!='cold';
UPDATE wallets SET kind='custom', config_json='{}';
UPDATE profiles SET tax_country='at', fiat_currency='EUR', gains_algorithm='MOVING_AVERAGE_AT' WHERE id='p';
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,fee,
  occurred_at,confirmed_at,created_at,kind,fiat_currency,fiat_rate,fiat_value,fiat_rate_exact,fiat_value_exact,
  pricing_source_kind,pricing_quality) VALUES
 ('sale','w','p','cold','sale','sale','BTC','inbound',100000000,0,'2025-02-01T10:00:00Z','2025-02-01T10:00:00Z','2025','deposit','EUR',100000,100,'100000','100','manual_override','exact'),
 ('same','w','p','cold','same','same','BTC','outbound',100000000,0,'2025-03-01T10:00:00Z','2025-03-01T10:00:00Z','2025','withdrawal','EUR',120000,120,'120000','120','manual_override','exact'),
 ('early','w','p','cold','early','early','BTC','inbound',100000000,0,'2025-04-01T10:00:00Z','2025-04-01T10:00:00Z','2025','deposit','EUR',100000,100,'100000','100','manual_override','exact'),
 ('late','w','p','cold','late','late','BTC','outbound',50000000,0,'2026-01-10T10:00:00Z','2026-01-10T10:00:00Z','2026','withdrawal','EUR',100000,50,'100000','50','manual_override','exact');
INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,backend_name,store_id,record_type,stable_key,
  invoice_id,order_id,status,asset,amount,txid,origin_kind,fiat_currency,fiat_value_exact,created_at,updated_at) VALUES
 ('paid','w','p','shop','s1','payment','paid','INV1','A-7','Settled','BTC',100000000,'sale','ecommerce','EUR','100','2025','2025'),
 ('back','w','p','shop','s1','payout','back','INV1',NULL,'Completed','BTC',100000000,'same','refund','EUR','120','2025','2025');
"#;

fn desk() -> Desk {
    let mut desk = Desk::new("customer_refunds");
    desk.journal_env();
    desk.change(BOOK);
    desk
}

fn ok(desk: &Desk, kind: &str, args: &str) -> Value {
    let response = desk.ask(kind, args);
    assert_eq!(kind_of(&response), kind, "{response:?}");
    path(&response, &["data"]).unwrap().clone()
}

fn update(desk: &Desk, args: &str) -> Value {
    ok(desk, "ui.transactions.metadata.update", args)
}

fn refused(desk: &Desk, args: &str) {
    let response = desk.ask("ui.transactions.metadata.update", args);
    let code = path(&response, &["error", "code"]).and_then(text);
    assert_eq!(code, Some("validation"), "{response:?}");
}

/// Received, refunded and net revenue, KZ 172 and KZ 174 of a processed year.
fn year(desk: &Desk, year: i64) -> (Option<[f64; 3]>, f64, f64) {
    ok(desk, "ui.journals.process", "{}");
    let report = ok(
        desk,
        "ui.reports.capital_gains",
        &format!(r#"{{"year": {year}}}"#),
    );
    let number = |value: Option<&Value>| match value {
        Some(Value::Float(n)) => *n,
        Some(Value::Int(n)) => n.to_string().parse().unwrap(),
        other => panic!("{other:?}"),
    };
    let field = |code: &str| {
        list(&report, &["kennzahlRows"])
            .iter()
            .find(|row| path(row, &["code"]).and_then(text) == Some(code))
            .map_or(0., |row| number(path(row, &["amount"])))
    };
    let revenue = path(&report, &["customers"]).map(|found| {
        ["receivedEur", "refundedEur", "netEur"].map(|key| number(path(found, &[key])))
    });
    (revenue, field("172"), field("174"))
}

/// The payments a refund pays back, or what refunded a payment.
fn context(desk: &Desk, id: &str, side: &str) -> Vec<(String, bool)> {
    let found = ok(
        desk,
        "ui.transactions.commercial_context",
        &format!(r#"{{"transaction": "{id}", "refund_query": ""}}"#),
    );
    let Some(refund) = path(&found, &["refund"]) else {
        return vec![];
    };
    list(refund, &[side])
        .iter()
        .map(|row| {
            (
                path(row, &["id"]).and_then(text).unwrap().to_owned(),
                path(row, &["counted"]) == Some(&Value::Bool(true)),
            )
        })
        .collect()
}

#[test]
fn a_customer_payment_is_revenue_and_a_refund_takes_it_back() {
    let desk = desk();
    desk.change("DELETE FROM btcpay_provenance_records");
    for sale in ["sale", "early"] {
        update(
            &desk,
            &format!(r#"{{"transaction": "{sale}", "kind": "customer_payment"}}"#),
        );
    }
    // No § 27b income. The coins are bought at what the customer paid.
    let (revenue, kz172, _) = year(&desk, 2025);
    assert_eq!((revenue, kz172), (Some([200., 0., 200.]), 0.));

    update(
        &desk,
        r#"{"transaction": "same", "kind": "refund", "refund_of": "sale"}"#,
    );
    update(
        &desk,
        r#"{"transaction": "late", "kind": "refund", "refund_of": "early"}"#,
    );
    // The same sats went back, so the sale is undone at its own value: no
    // revenue and no gain are left of it, and the other one keeps its 100.
    assert_eq!(year(&desk, 2025), (Some([200., 100., 100.]), 0., 0.));
    // The journal check recomputes the undone sale the same way.
    let check = ok(&desk, "ui.journals.verify", "{}");
    assert_eq!(
        path(&check, &["status"]).and_then(text),
        Some("identical"),
        "{check:?}"
    );
    // A refund counts in its own year and leaves the filed one alone.
    assert_eq!(year(&desk, 2026), (Some([0., 50., -50.]), 0., 0.));
    assert_eq!(context(&desk, "same", "sales"), [("sale".to_owned(), true)]);
    assert_eq!(
        context(&desk, "sale", "refunds"),
        [("same".to_owned(), true)]
    );
    // The export tells the accountant where the revenue went.
    let report = format!(
        "{:?}",
        desk.setup_cli(&["reports", "austrian-e1kv", "--year", "2025"])
    );
    assert!(report.contains("AT-CUSTOMER-PAYMENTS"), "{report}");
    assert!(
        report.contains("EUR 200.00 and refunds of EUR 100.00"),
        "{report}"
    );
    // So does the list of every payment and refund, BTCPay or not.
    let listed: Vec<_> = list(&desk.setup_cli(&["reports", "commercial-subledger"]), &[])
        .iter()
        .map(|row| {
            ["external_id", "commercial_kind", "refund_of"]
                .map(|key| path(row, &[key]).and_then(text).unwrap().to_owned())
        })
        .collect();
    assert_eq!(
        listed,
        [
            ["sale", "income", ""],
            ["same", "refund", "sale"],
            ["early", "income", ""],
            ["late", "refund", "early"],
        ]
    );
}

#[test]
fn a_refund_of_an_unbooked_payment_takes_nothing_back_until_it_is_booked() {
    let desk = desk();
    desk.change("DELETE FROM btcpay_provenance_records");
    update(
        &desk,
        r#"{"transaction": "same", "kind": "refund", "refund_of": "sale"}"#,
    );
    assert_eq!(year(&desk, 2025).0, Some([0., 0., 0.]));
    assert_eq!(
        context(&desk, "same", "sales"),
        [("sale".to_owned(), false)]
    );
    update(
        &desk,
        r#"{"transaction": "sale", "kind": "customer_payment"}"#,
    );
    assert_eq!(year(&desk, 2025).0, Some([100., 100., 0.]));
}

#[test]
fn the_choice_is_checked_audited_and_undone() {
    let desk = desk();
    desk.change("DELETE FROM btcpay_provenance_records");
    // Only what left can refund, and only what arrived can be refunded.
    refused(&desk, r#"{"transaction": "sale", "kind": "refund"}"#);
    refused(
        &desk,
        r#"{"transaction": "same", "kind": "customer_payment"}"#,
    );
    refused(&desk, r#"{"transaction": "sale", "refund_of": "early"}"#);
    refused(&desk, r#"{"transaction": "same", "refund_of": "late"}"#);
    // The same amount before the same value; nothing that came later.
    let options = context(&desk, "late", "options")
        .into_iter()
        .map(|(id, _)| id);
    assert_eq!(options.collect::<Vec<_>>(), ["early", "sale"]);

    desk.setup_cli(&[
        "metadata",
        "records",
        "kind",
        "set",
        "--transaction",
        "late",
        "--kind",
        "refund",
        "--refund-of",
        "sale",
    ]);
    let edit = update(&desk, r#"{"transaction": "late", "refund_of": "early"}"#);
    assert_eq!(
        context(&desk, "late", "sales"),
        [("early".to_owned(), false)]
    );
    let event = path(&edit, &["history_event_id"]).and_then(text).unwrap();
    ok(
        &desk,
        "ui.transactions.history.revert",
        &format!(r#"{{"transaction": "late", "event": "{event}"}}"#),
    );
    assert_eq!(
        context(&desk, "late", "sales"),
        [("sale".to_owned(), false)]
    );
    update(&desk, r#"{"transaction": "late", "refund_of": null}"#);
    assert!(context(&desk, "late", "sales").is_empty());
}

#[test]
fn btcpay_names_the_refunded_payment_by_its_invoice() {
    let desk = desk();
    let found = ok(&desk, "ui.btcpay.provenance.suggest", "{}");
    assert_eq!(list(&found, &["suggestions"]).len(), 2);
    assert_eq!(
        context(&desk, "same", "sales"),
        [("sale".to_owned(), false)]
    );
    for (tx, kind) in [("sale", "income"), ("same", "refund")] {
        let link: String = desk
            .connection()
            .query_row(
                "SELECT id FROM commercial_links WHERE transaction_id=?",
                [tx],
                |r| r.get(0),
            )
            .unwrap();
        ok(
            &desk,
            "ui.btcpay.provenance.review",
            &format!(r#"{{"link": "{link}", "state": "reviewed", "commercial_kind": "{kind}"}}"#),
        );
    }
    assert_eq!(year(&desk, 2025), (Some([100., 100., 0.]), 0., 0.));
    assert_eq!(context(&desk, "same", "sales"), [("sale".to_owned(), true)]);

    // An earlier build stored the sale as § 27b income. Opening the book
    // corrects it and asks for new journals.
    let stored = |sql: &str| -> Option<String> {
        desk.connection().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    assert!(stored("SELECT last_processed_at FROM profiles WHERE id='p'").is_some());
    desk.change("UPDATE transactions SET kind='income' WHERE id='sale'");
    let kind = stored("SELECT kind FROM transactions WHERE id='sale'");
    assert_eq!(kind.as_deref(), Some("customer_payment"));
    assert!(stored("SELECT last_processed_at FROM profiles WHERE id='p'").is_none());
}

/// The transactions of a book of its own: id, direction, sats, day and value.
fn rows(desk: &Desk, rows: &[(&str, &str, i64, &str, f64)]) {
    desk.change("DELETE FROM btcpay_provenance_records; DELETE FROM transactions");
    for (id, direction, sats, day, value) in rows {
        let rate = value / *sats as f64 * 1e8;
        desk.change(&format!(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,
               amount,fee,occurred_at,confirmed_at,created_at,kind,fiat_currency,fiat_rate,fiat_value,fiat_value_exact,
               pricing_source_kind,pricing_quality)
             VALUES('{id}','w','p','cold','{id}','{id}','BTC','{direction}',{},0,'{day}T10:00:00Z','{day}T10:00:00Z',
               '2025','x','EUR',{rate},{value},'{value}','manual_override','exact')",
            sats * 1000
        ));
    }
}

fn refund(desk: &Desk, id: &str, sale: &str) {
    update(
        desk,
        &format!(r#"{{"transaction": "{id}", "kind": "refund", "refund_of": "{sale}"}}"#),
    );
}

#[test]
fn a_fee_inside_a_refund_is_not_part_of_what_went_back() {
    let desk = desk();
    desk.change(
        "DELETE FROM btcpay_provenance_records;
         UPDATE transactions SET amount=90000000 WHERE id='early';
         UPDATE transactions SET amount=101000000,fee=1000000,amount_includes_fee=1 WHERE id='late';",
    );
    // `sale` brought exactly what went back, so it stands before a later payment.
    let options = context(&desk, "late", "options")
        .into_iter()
        .map(|(id, _)| id);
    assert_eq!(options.collect::<Vec<_>>(), ["sale", "early"]);
    refund(&desk, "late", "sale");
    let listed = desk.setup_cli(&["reports", "commercial-subledger"]);
    let late = &list(&listed, &[])[0];
    let amounts = ["amount_msat", "fee_msat"].map(|key| path(late, &[key]).cloned());
    assert_eq!(
        amounts,
        [100_000_000, 1_000_000].map(|n: i64| Some(Value::Int(n.into())))
    );
}

#[test]
fn undoing_a_sale_leaves_the_older_coins_as_they_were() {
    let desk = desk();
    rows(
        &desk,
        &[
            ("old", "inbound", 100_000, "2025-01-01", 50.),
            ("sale", "inbound", 100_000, "2025-02-01", 100.),
            ("back", "outbound", 100_000, "2025-03-01", 120.),
            ("sold", "outbound", 100_000, "2025-04-01", 130.),
        ],
    );
    update(
        &desk,
        r#"{"transaction": "sale", "kind": "customer_payment"}"#,
    );
    refund(&desk, "back", "sale");
    // The average of 75 EUR would gain 25 on the refund. Without the sale only
    // the old coins are left, bought for 50 and sold for 130.
    assert_eq!(year(&desk, 2025), (Some([100., 100., 0.]), 0., 80.));
}

#[test]
fn a_sale_is_undone_once_and_only_for_the_sats_it_brought() {
    let desk = desk();
    rows(
        &desk,
        &[
            ("old", "inbound", 900_000, "2025-01-01", 900.),
            ("sale", "inbound", 100_000, "2025-02-01", 100.),
            ("part", "outbound", 60_000, "2025-03-01", 72.),
            ("rest", "outbound", 40_000, "2025-03-02", 48.),
            ("more", "outbound", 10_000, "2025-03-03", 12.),
        ],
    );
    update(
        &desk,
        r#"{"transaction": "sale", "kind": "customer_payment"}"#,
    );
    for id in ["part", "rest", "more"] {
        refund(&desk, id, "sale");
    }
    // 60 and 40 undo the sale. The last one pays more back than came in: a
    // payment at its day's value, with its gain.
    assert_eq!(year(&desk, 2025), (Some([100., 112., -12.]), 0., 2.));
}

#[test]
fn coins_already_sold_at_the_average_keep_the_total_right() {
    let desk = desk();
    rows(
        &desk,
        &[
            ("free", "inbound", 100_000, "2025-01-01", 1.),
            ("sale", "inbound", 100_000, "2025-02-01", 99.),
            ("sold", "outbound", 100_000, "2025-03-01", 100.),
            ("back", "outbound", 100_000, "2025-04-01", 100.),
        ],
    );
    update(
        &desk,
        r#"{"transaction": "sale", "kind": "customer_payment"}"#,
    );
    refund(&desk, "back", "sale");
    // 100 EUR in cost, 100 for the sold coins and 99 for the undone sale: 99
    // in all, 50 with the sale at the average and the other 49 now.
    assert_eq!(year(&desk, 2025), (Some([99., 99., 0.]), 0., 99.));
}
