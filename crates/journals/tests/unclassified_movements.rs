//! An exchange transfer that does not say what it was
//! (`exchange_movement_unclassified`, docs/reference/imports.md#kraken-api):
//! journals never book it by its sign, reports wait, and the owner's answer
//! releases it.
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::Connection;
use serde_json::json;

/// Bought at 30,000, then moved to the owner's Futures wallet and back while
/// the price stood at 50,000.
fn round_trip() -> Connection {
    let conn = open_book();
    insert_wallet(&conn, "k", "Kraken", "kraken", json!({}));
    for (id, at, direction, kind, subtype, price) in [
        ("buy", "2026-01-02", "inbound", "buy", "", "30000"),
        (
            "out",
            "2026-01-04",
            "outbound",
            kassiber_wallets::file_import::UNCLASSIFIED_MOVEMENT_KIND,
            "spottofutures",
            "50000",
        ),
        (
            "back",
            "2026-01-06",
            "inbound",
            kassiber_wallets::file_import::UNCLASSIFIED_MOVEMENT_KIND,
            "spotfromfutures",
            "50000",
        ),
    ] {
        insert_tx(
            &conn,
            id,
            "k",
            &format!("kraken:{id}"),
            false,
            &format!("{at}T10:00:00Z"),
            direction,
            BTC,
            0,
            kind,
            &json!({"type": "transfer", "subtype": subtype}).to_string(),
        );
        conn.execute(
            "UPDATE transactions SET fiat_currency='EUR',fiat_rate=?1,fiat_value=?1,fiat_rate_exact=?1,fiat_value_exact=?1 WHERE id=?2",
            [price, id],
        )
        .unwrap();
    }
    conn
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY 1",
    )
}
fn booked(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, entry_type, CAST(round(coalesce(gain_loss,0)) AS INTEGER) FROM journal_entries ORDER BY occurred_at, 1, 2",
    )
}

#[test]
fn an_unclassified_round_trip_books_no_gain_and_blocks_reports() {
    let conn = round_trip();
    run_journals(&conn);
    let reason = kassiber_wallets::file_import::UNCLASSIFIED_MOVEMENT_REASON;
    assert_eq!(
        held(&conn),
        [
            ("back".to_owned(), reason.to_owned(), 0),
            ("out".to_owned(), reason.to_owned(), 0)
        ]
    );
    assert_eq!(
        booked(&conn),
        [("buy".to_owned(), "acquisition".to_owned(), 0)]
    );
    assert_eq!(readiness(&conn).0, Py::Bool(false));
    // The review case offers what resolves it: a reviewed kind for the
    // receipt, a link or an exclusion for either side.
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let cases = kassiber_journals::review_workflow::execute(
        &conn,
        &scope,
        "review.cases",
        &dict(Vec::<(&str, Py)>::new()),
        "gui",
        &kassiber_transfers::SystemSources,
    )
    .unwrap();
    let cases = kassiber_pyjson::dumps(&cases, &Default::default()).unwrap();
    let cases: serde_json::Value = serde_json::from_str(&cases).unwrap();
    let offered: Vec<_> = cases["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| &case["supported_operations"])
        .collect();
    assert_eq!(
        offered,
        [
            &json!(["kind_override", "custody_component", "exclude"]),
            &json!(["custody_component", "exclude"])
        ]
    );
}

#[test]
fn the_owners_answer_releases_an_unclassified_movement() {
    let conn = round_trip();
    conn.execute_batch(
        "UPDATE transactions SET kind_override='sell' WHERE id='out';
         UPDATE transactions SET excluded=1 WHERE id='back';",
    )
    .unwrap();
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert!(booked(&conn).contains(&("out".to_owned(), "disposal".to_owned(), 20_000)));
    assert_eq!(readiness(&conn).0, Py::Bool(true));
}

#[test]
fn linking_both_sides_releases_them_as_a_move() {
    let conn = round_trip();
    let scope = kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    kassiber_transfers::execute(
        &conn,
        &scope,
        "transfers.pair",
        &dict([
            ("tx_out", s("out")),
            ("tx_in", s("back")),
            ("kind", s("manual")),
            ("policy", s("carrying-value")),
        ]),
    )
    .unwrap();
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(
        booked(&conn),
        [
            ("buy".to_owned(), "acquisition".to_owned(), 0),
            ("back".to_owned(), "transfer_in".to_owned(), 0),
            ("out".to_owned(), "transfer_out".to_owned(), 0)
        ]
    );
}
