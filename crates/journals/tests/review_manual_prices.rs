//! Owner-entered consideration is the value of the coins traded.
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

fn sale(includes_fee: bool) -> Connection {
    let c = open_book();
    insert_wallet(&c, "btc", "Test", "custom", json!({}));
    insert_tx(
        &c,
        "receipt",
        "btc",
        "a",
        false,
        "2025-03-03T11:00:00Z",
        "inbound",
        2_000_000_000,
        0,
        "buy",
        "{}",
    );
    insert_tx(
        &c,
        "sale",
        "btc",
        "b",
        false,
        "2025-06-03T11:04:00Z",
        "outbound",
        1_000_000_000,
        10_000_000,
        "sell",
        "{}",
    );
    c.execute(
        "UPDATE transactions SET amount_includes_fee=?1, amount=amount+fee*?1,
        fiat_rate=NULL, fiat_rate_exact=NULL, fiat_value=NULL, fiat_value_exact=NULL,
        fiat_price_source=NULL WHERE id='sale'",
        [includes_fee],
    )
    .unwrap();
    c
}

fn assert_sale(c: &Connection) {
    let (price, value, proceeds, basis, gain) = c
        .query_row(
            "SELECT t.fiat_rate_exact, t.fiat_value_exact, j.proceeds_exact, j.cost_basis_exact,
         j.gain_loss_exact FROM journal_entries j JOIN transactions t ON t.id=j.transaction_id
         WHERE t.id='sale' AND j.entry_type='disposal'",
            [],
            |r| {
                let dec = |i: usize| r.get::<_, String>(i).unwrap().parse::<Decimal>().unwrap();
                Ok((dec(0), dec(1), dec(2), dec(3), dec(4)))
            },
        )
        .unwrap();
    assert_eq!(price, Decimal::from(65_000));
    assert_eq!(value, Decimal::from(650));
    assert_eq!(proceeds, Decimal::from(650));
    assert_eq!(basis, Decimal::from(505));
    assert_eq!(gain, Decimal::from(145));
}

#[test]
fn principal_and_rate_agree_through_preview_and_commit_with_either_fee_convention() {
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    for inclusive in [false, true] {
        for (field, amount) in [("fiat_value", "650.00"), ("fiat_rate", "65000")] {
            let c = sale(inclusive);
            let operations = from_json(&json!([{"type":"price_override", "transaction_id":"sale",
                (field):amount,"reason":"Sale payment"}]))
            .unwrap();
            let artifact = plan(&c, &scope, &operations, &0.into(), NOW, &SystemSources).unwrap();
            let after = &to_json(&artifact)["after"];
            assert_eq!(after["quarantine_count"], 0);
            assert_eq!(after["tax"]["years"][0]["realized_gain_loss"], "145.00");
            apply(
                &c,
                &scope,
                Apply {
                    artifact: &artifact,
                    idempotency_key: &s("review-fee-sale"),
                    authored_source: "user",
                    commit: true,
                },
                NOW,
                &SystemSources,
            )
            .unwrap();
            assert_sale(&c);
        }
    }
}

#[test]
fn direct_cli_price_resolution_uses_the_same_principal() {
    let c = sale(true);
    run_journals(&c);
    cli::resolve(
        &c,
        cli::Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &cli::Resolution {
            action: cli::Action::PriceOverride,
            transaction: "sale",
            fiat_rate: None,
            fiat_value: Some(&s("650")),
            source: "cli",
            reason: "Sale payment",
        },
    )
    .unwrap();
    run_journals(&c);
    assert_sale(&c);
}
