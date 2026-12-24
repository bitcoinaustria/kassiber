//! What an owner types as a sale's proceeds is what the tax engine books.
#[path = "support/exchange_book.rs"]
mod book;
use book::{insert_tx, insert_wallet, open_book, run_journals};
use kassiber_custody::codec::{from_json, to_json};
use kassiber_envelope::s;
use kassiber_journals::{
    cli,
    review_workflow::{apply, plan, Apply},
};
use kassiber_pydecimal::Decimal;
use kassiber_store::rusqlite::Connection;
use kassiber_transfers::{Scope, SystemSources};
use serde_json::json;

const NOW: &str = "2026-11-30T00:00:00Z";
/// 0.0100 BTC sold and 0.0001 BTC paid to the network, in msat.
const SOLD: i64 = 1_000_000_000;
const FEE: i64 = 10_000_000;

/// 0.02 BTC bought at EUR 50,000, then an unpriced debit.
fn sale(amount: i64, fee: i64, includes_fee: bool) -> Connection {
    let c = open_book();
    insert_wallet(&c, "btc", "Test", "custom", json!({}));
    for (id, at, direction, amount, fee, kind) in [
        (
            "receipt",
            "2025-03-03T11:00:00Z",
            "inbound",
            2_000_000_000,
            0,
            "buy",
        ),
        (
            "sale",
            "2025-06-03T11:04:00Z",
            "outbound",
            amount,
            fee,
            "sell",
        ),
    ] {
        insert_tx(
            &c, id, "btc", id, false, at, direction, amount, fee, kind, "{}",
        );
    }
    c.execute(
        "UPDATE transactions SET amount_includes_fee=?, fiat_rate=NULL, fiat_rate_exact=NULL,
         fiat_value=NULL, fiat_value_exact=NULL, fiat_price_source=NULL WHERE id='sale'",
        [includes_fee],
    )
    .unwrap();
    c
}

fn price_in_review(c: &Connection, field: &str, figure: &str) {
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let operations = from_json(&json!([{"type": "price_override", "transaction_id": "sale",
        (field): figure, "reason": "Sale payment"}]))
    .unwrap();
    let artifact = plan(c, &scope, &operations, &0.into(), NOW, &SystemSources).unwrap();
    assert_eq!(to_json(&artifact)["after"]["quarantine_count"], 0);
    let request = Apply {
        artifact: &artifact,
        idempotency_key: &s("sale"),
        authored_source: "user",
        commit: true,
    };
    apply(c, &scope, request, NOW, &SystemSources).unwrap();
}

/// Proceeds and gain of the sale, in cents.
fn booked(c: &Connection) -> (i64, i64) {
    c.query_row(
        "SELECT CAST(round(proceeds*100) AS INTEGER), CAST(round(gain_loss*100) AS INTEGER)
         FROM journal_entries WHERE transaction_id='sale' AND entry_type='disposal'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

#[test]
fn typed_proceeds_and_rate_book_the_same_sale_under_either_fee_convention() {
    for (amount, includes_fee) in [(SOLD, false), (SOLD + FEE, true)] {
        for (field, figure) in [("fiat_value", "650"), ("fiat_rate", "65000")] {
            let c = sale(amount, FEE, includes_fee);
            price_in_review(&c, field, figure);
            assert_eq!(booked(&c), (650_00, 145_00), "{field} {includes_fee}");
            let stored: (String, String) = c
                .query_row(
                    "SELECT fiat_rate_exact, fiat_value_exact FROM transactions WHERE id='sale'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            let decimal = |text: &str| text.parse::<Decimal>().unwrap();
            assert_eq!(decimal(&stored.0), Decimal::from(65_000));
            assert_eq!(decimal(&stored.1), Decimal::from(650));
        }
    }
}

/// The debit states that it includes a fee, not how much (a BTCPay CSV send). The engine sells
/// the whole debit, so the proceeds spread over all of it.
#[test]
fn a_debit_with_an_unknown_fee_is_priced_as_a_whole() {
    for (field, figure, expected) in [
        ("fiat_value", "650", (650_00, 145_00)),
        ("fiat_rate", "65000", (656_50, 151_50)),
    ] {
        let c = sale(SOLD + FEE, 0, true);
        price_in_review(&c, field, figure);
        assert_eq!(booked(&c), expected, "{field}");
    }
}

#[test]
fn the_cli_price_override_prices_the_same_quantity() {
    // A debit that only pays a fee has nothing else to price.
    for (amount, fee, figure) in [(SOLD + FEE, FEE, "650"), (0, FEE, "6.5")] {
        let c = sale(amount, fee, amount > 0);
        run_journals(&c);
        let scope = cli::Scope {
            workspace_id: "w",
            profile_id: "p",
        };
        let request = cli::Resolution {
            action: cli::Action::PriceOverride,
            transaction: "sale",
            fiat_rate: None,
            fiat_value: Some(&s(figure)),
            source: "cli",
            reason: "Sale payment",
        };
        cli::resolve(&c, scope, &request).unwrap();
        run_journals(&c);
        let (rate, held): (f64, i64) = c
            .query_row(
                "SELECT fiat_rate, (SELECT count(*) FROM journal_quarantines)
                 FROM transactions WHERE id='sale'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((rate, held), (65_000., 0), "{figure}");
        if amount > 0 {
            assert_eq!(booked(&c), (650_00, 145_00));
        }
    }
}
