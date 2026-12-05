//! A Lightning channel closed to the owner's own on-chain wallet: the
//! Lightning wallet's CSV row states no txid and no fee, and the sweep
//! arrives days later short by the close and sweep fees. The owner attests
//! that shortfall as network fees (`transfers pair --residual network_fee`)
//! and it books exactly as an observed transfer fee of the self-transfer
//! (docs/reference/custody-components.md#a-channel-close-to-your-own-wallet).
#[path = "support/exchange_book.rs"]
mod book;

use book::*;
use kassiber_envelope::{dict, s};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::json;

const SWEEP_TXID: &str = "e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5";
/// What the channel held: the close debit plus one unrelated sat.
const FUNDED: i64 = 63_968_000;
const CLOSED: i64 = 63_967_000;
const SWEPT: i64 = 63_608_000;
const FEES: i64 = CLOSED - SWEPT;

#[allow(clippy::too_many_arguments)]
fn tx(
    conn: &Connection,
    id: &str,
    wallet: &str,
    external_id: &str,
    txid: bool,
    at: &str,
    direction: &str,
    amount: i64,
    fee: i64,
    rate: i64,
) {
    let value = amount as f64 / BTC as f64 * rate as f64;
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at) VALUES(?,'w','p',?,?,?,?,?,?,?,'BTC',?,?,0,'EUR',?,?,'manual',?,?,?,'{}','2026-01-01T00:00:00Z')",
        params![
            id,
            wallet,
            external_id,
            txid.then_some("txid"),
            format!("fp-{id}"),
            at,
            at,
            direction,
            amount,
            fee,
            rate as f64,
            value,
            rate.to_string(),
            format!("{value:.8}"),
            if direction == "inbound" { "deposit" } else { "withdrawal" },
        ],
    )
    .unwrap();
}

/// Breez (Lightning, CSV) funded at 50,000 EUR/BTC; its channel close row
/// at 60,000 states `close_fee` (0 for the CSV) beside `close_amount`, and
/// Sparrow receives the sweep nine days later.
fn book(close_amount: i64, close_fee: i64) -> Connection {
    let conn = open_book();
    insert_wallet(
        &conn,
        "w-breez",
        "Breez",
        "custom",
        json!({"chain": "lightning", "network": "main"}),
    );
    insert_wallet(
        &conn,
        "w-sparrow",
        "Sparrow",
        "custom",
        json!({"chain": "bitcoin", "network": "main"}),
    );
    tx(
        &conn,
        "breez-in",
        "w-breez",
        "breez:receive",
        false,
        "2026-01-10T10:00:00Z",
        "inbound",
        FUNDED,
        0,
        50_000,
    );
    tx(
        &conn,
        "breez-close",
        "w-breez",
        "breez:close",
        false,
        "2026-03-01T10:00:00Z",
        "outbound",
        close_amount,
        close_fee,
        60_000,
    );
    tx(
        &conn,
        "sparrow-in",
        "w-sparrow",
        SWEEP_TXID,
        true,
        "2026-03-10T10:00:00Z",
        "inbound",
        SWEPT,
        0,
        61_000,
    );
    // Sparrow later sells the whole sweep.
    tx(
        &conn,
        "sparrow-sale",
        "w-sparrow",
        "sparrow:sale",
        false,
        "2026-04-01T10:00:00Z",
        "outbound",
        SWEPT,
        0,
        70_000,
    );
    conn
}

fn scope() -> kassiber_transfers::Scope<'static> {
    kassiber_transfers::Scope {
        workspace_id: "w",
        profile_id: "p",
    }
}

fn pair(conn: &Connection, extra: &[(&str, Py)]) -> Result<Py, kassiber_envelope::AppError> {
    let mut args = dict([
        ("tx_out", s("breez-close")),
        ("tx_in", s("sparrow-in")),
        ("policy", s("carrying-value")),
    ]);
    for (key, value) in extra {
        kassiber_envelope::set(&mut args, key, value.clone());
    }
    kassiber_transfers::execute(conn, &scope(), "transfers.pair", &args)
}

fn held(conn: &Connection) -> Vec<(String, String, i64)> {
    rows(
        conn,
        "SELECT transaction_id, reason, 0 FROM journal_quarantines ORDER BY transaction_id",
    )
}

/// The same-asset transfers of the transfer audit: (sent, received, fee) msat.
fn audit(conn: &Connection) -> Vec<(i64, i64, i64)> {
    let audit = kassiber_journals::cli::transfer_audit(
        conn,
        kassiber_journals::cli::Scope {
            workspace_id: "w",
            profile_id: "p",
        },
    )
    .unwrap();
    let Some(Py::List(rows)) = kassiber_envelope::get(&audit, "same_asset_transfers").cloned()
    else {
        panic!("transfers")
    };
    let int = |row: &Py, key: &str| match kassiber_envelope::get(row, key) {
        Some(Py::Int(n)) => i64::try_from(n.clone()).unwrap(),
        other => panic!("{key}: {other:?}"),
    };
    rows.iter()
        .map(|row| {
            (
                int(row, "sent_msat"),
                int(row, "received_msat"),
                int(row, "fee_msat"),
            )
        })
        .collect()
}

/// The cost basis the later sale of the whole sweep from Sparrow carries.
fn sale_basis(conn: &Connection) -> String {
    conn.query_row(
        "SELECT cost_basis_exact FROM journal_entries WHERE transaction_id='sparrow-sale' AND entry_type='disposal'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

/// Every journal entry's economic content, in order, with the close row's
/// identity left out so the two books compare.
fn entries(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT transaction_id, wallet_id, entry_type, quantity, cost_basis_exact, proceeds_exact, gain_loss_exact, fiat_value_exact FROM journal_entries ORDER BY occurred_at, transaction_id, entry_type, quantity",
        )
        .unwrap();
    stmt.query_map([], |r| {
        Ok(format!(
            "{}|{}|{}|{}|{:?}|{:?}|{:?}|{:?}",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, Option<String>>(7)?,
        ))
    })
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

fn balance(conn: &Connection, wallet: &str) -> i64 {
    conn.query_row(
        // A transfer's debit entry includes its fee; the fee entry itemizes it.
        "SELECT COALESCE(SUM(quantity),0) FROM journal_entries WHERE wallet_id=? AND entry_type!='transfer_fee'",
        [wallet],
        |r| r.get(0),
    )
    .unwrap()
}

#[test]
fn an_attested_close_fee_books_like_an_observed_transfer_fee() {
    // The CSV row: no txid, no fee; the shortfall is attested.
    let attested = book(CLOSED, 0);
    let created = pair(
        &attested,
        &[
            ("residual", s("network_fee")),
            ("notes", s("Channel close and sweep fees")),
        ],
    )
    .unwrap();
    assert_eq!(
        kassiber_envelope::get(&created, "swap_fee_kind"),
        Some(&s("owner_attested_network_fee"))
    );
    assert_eq!(
        kassiber_envelope::get(&created, "swap_fee_msat"),
        Some(&Py::Int(FEES.into()))
    );
    run_journals(&attested);
    assert!(held(&attested).is_empty(), "{:?}", held(&attested));

    // The same move had the Lightning wallet stated the fee itself.
    let observed = book(SWEPT, FEES);
    pair(&observed, &[]).unwrap();
    run_journals(&observed);
    assert!(held(&observed).is_empty(), "{:?}", held(&observed));

    // The transfer audit (`journals transfers list`) reads the same move:
    // the complete debit sent, the sweep received, the fee in between.
    assert_eq!(audit(&attested), audit(&observed));
    assert_eq!(audit(&attested), vec![(CLOSED, SWEPT, FEES)]);
    let (a, o) = (entries(&attested), entries(&observed));
    assert!(!a.is_empty());
    assert_eq!(a, o, "attested:\n{a:#?}\nobserved:\n{o:#?}");
    // Breez keeps only its unrelated sat; Sparrow received the whole sweep
    // at the Breez basis (50,000 EUR/BTC), not at its market value, and sold
    // all of it.
    assert_eq!(balance(&attested, "w-breez"), FUNDED - CLOSED);
    assert!(a.contains(&format!(
        "sparrow-in|w-sparrow|transfer_in|{SWEPT}|None|None|None|Some(\"0\")"
    )));
    assert_eq!(balance(&attested, "w-sparrow"), 0);
    assert_eq!(sale_basis(&attested), "31.80400000");
}

#[test]
fn without_the_attestation_the_shortfall_stays_a_held_suspense() {
    let conn = book(CLOSED, 0);
    pair(&conn, &[]).unwrap();
    run_journals(&conn);
    assert!(
        held(&conn)
            .iter()
            .any(|(id, _, _)| id == "breez-close" || id == "sparrow-in"),
        "{:?}",
        held(&conn)
    );
}

#[test]
fn an_attested_fee_needs_a_reason_and_a_shortfall() {
    let conn = book(CLOSED, 0);
    let error = pair(&conn, &[("residual", s("network_fee"))]).unwrap_err();
    assert_eq!(error.code, "pair_residual_reason_required", "{error:?}");
    let error = pair(&conn, &[("residual", s("network_fee")), ("notes", s("  "))]).unwrap_err();
    assert_eq!(error.code, "pair_residual_reason_required", "{error:?}");
    let error = pair(
        &conn,
        &[("residual", s("retained_custody")), ("notes", s("x"))],
    )
    .unwrap_err();
    assert_eq!(error.code, "validation", "{error:?}");

    // A receipt that already covers the debit leaves nothing to attest.
    let exact = book(SWEPT, FEES);
    let error = pair(
        &exact,
        &[("residual", s("network_fee")), ("notes", s("fees"))],
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_missing", "{error:?}");

    // Never on a taxable pair.
    let error = pair(
        &conn,
        &[
            ("residual", s("network_fee")),
            ("notes", s("fees")),
            ("policy", s("taxable")),
        ],
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_unsupported", "{error:?}");
    // Never from an import: an attested fee is the owner's statement.
    let error = pair(
        &conn,
        &[
            ("residual", s("network_fee")),
            ("notes", s("fees")),
            ("authored_source", s("import")),
        ],
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_owner_only", "{error:?}");
    let error = kassiber_transfers::pair_provider_swap(
        &conn,
        &scope(),
        &dict([
            ("tx_out", s("breez-close")),
            ("tx_in", s("sparrow-in")),
            ("pair_source", s("provider")),
            ("policy", s("carrying-value")),
            ("residual", s("network_fee")),
            ("notes", s("fees")),
        ]),
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_owner_only", "{error:?}");
    let count: i64 = conn
        .query_row("SELECT count(*) FROM custody_components", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn a_held_pair_is_classified_afterwards_through_update() {
    let conn = book(CLOSED, 0);
    let created = pair(&conn, &[("notes", s("Breez channel close"))]).unwrap();
    let id = kassiber_envelope::get(&created, "id").cloned().unwrap();
    run_journals(&conn);
    assert!(!held(&conn).is_empty());
    let update = |extra: &[(&str, Py)]| {
        let mut args = dict([("pair_id", id.clone())]);
        for (key, value) in extra {
            kassiber_envelope::set(&mut args, key, value.clone());
        }
        kassiber_transfers::execute(&conn, &scope(), "transfers.update", &args)
    };
    // The pair's old note is not the reason for this attestation.
    let error = update(&[("residual", s("network_fee"))]).unwrap_err();
    assert_eq!(error.code, "pair_residual_reason_required", "{error:?}");
    let revised = update(&[
        ("residual", s("network_fee")),
        ("notes", s("Channel close and sweep fees")),
    ])
    .unwrap();
    assert_eq!(
        kassiber_envelope::get(&revised, "swap_fee_msat"),
        Some(&Py::Int(FEES.into()))
    );
    run_journals(&conn);
    assert!(held(&conn).is_empty(), "{:?}", held(&conn));
    assert_eq!(balance(&conn, "w-breez"), FUNDED - CLOSED);
    // The attested pair keeps its shape: unpair it to change it.
    let error = update(&[("notes", s("edited"))]).unwrap_err();
    assert_eq!(error.code, "validation", "{error:?}");
}

/// A pair that carries only part of its receipt (another pair on the same
/// send took the rest, then was unpaired) cannot turn principal that went
/// elsewhere into a fee: an attestation needs the whole receipt.
#[test]
fn a_partial_receipt_never_becomes_a_fee() {
    let conn = book(CLOSED, 0);
    tx(
        &conn,
        "sparrow-a",
        "w-sparrow",
        "f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6f6",
        true,
        "2026-03-05T10:00:00Z",
        "inbound",
        30_000_000,
        0,
        61_000,
    );
    let first = kassiber_transfers::execute(
        &conn,
        &scope(),
        "transfers.pair",
        &dict([
            ("tx_out", s("breez-close")),
            ("tx_in", s("sparrow-a")),
            ("policy", s("carrying-value")),
        ]),
    )
    .unwrap();
    let survivor = pair(&conn, &[]).unwrap();
    kassiber_transfers::execute(
        &conn,
        &scope(),
        "transfers.unpair",
        &dict([(
            "pair_id",
            kassiber_envelope::get(&first, "id").cloned().unwrap(),
        )]),
    )
    .unwrap();
    let error = kassiber_transfers::execute(
        &conn,
        &scope(),
        "transfers.update",
        &dict([
            (
                "pair_id",
                kassiber_envelope::get(&survivor, "id").cloned().unwrap(),
            ),
            ("residual", s("network_fee")),
            ("notes", s("Channel close and sweep fees")),
        ]),
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_partial_receipt", "{error:?}");
}

/// The transfer list counts a booked fee as linked: nothing is left to link,
/// and the pair takes no further pairs.
#[test]
fn the_transfer_list_does_not_offer_an_attested_fee_for_linking() {
    let conn = book(CLOSED, 0);
    pair(
        &conn,
        &[
            ("residual", s("network_fee")),
            ("notes", s("Channel close and sweep fees")),
        ],
    )
    .unwrap();
    let listed = kassiber_transfers::execute(
        &conn,
        &scope(),
        "transfers.list-priced",
        &dict([] as [(&str, Py); 0]),
    )
    .unwrap();
    let Py::List(rows) = listed else {
        panic!("list")
    };
    assert_eq!(rows.len(), 1);
    let out = kassiber_envelope::get(&rows[0], "out").unwrap();
    assert_eq!(
        kassiber_envelope::get(out, "unlinked_msat"),
        Some(&Py::Int(0.into()))
    );
    assert_eq!(
        kassiber_envelope::get(&rows[0], "shares_legs"),
        Some(&Py::Bool(false))
    );
}

/// The desktop's consent card reads the exact fee a pair would attest.
#[test]
fn pair_options_name_the_attestable_network_fee() {
    let conn = book(CLOSED, 0);
    let options = kassiber_transfers::execute(
        &conn,
        &scope(),
        "transfers.pair-options",
        &dict([("tx_out", s("breez-close")), ("tx_in", s("sparrow-in"))]),
    )
    .unwrap();
    assert_eq!(
        kassiber_envelope::get(&options, "attestable_network_fee_msat"),
        Some(&Py::Int(FEES.into()))
    );
    let exact = book(SWEPT, FEES);
    let options = kassiber_transfers::execute(
        &exact,
        &scope(),
        "transfers.pair-options",
        &dict([("tx_out", s("breez-close")), ("tx_in", s("sparrow-in"))]),
    )
    .unwrap();
    assert_eq!(
        kassiber_envelope::get(&options, "attestable_network_fee_msat"),
        Some(&Py::Null)
    );
}

/// Only the owner attests: storage trims the source, so a padded `import` or
/// a `migration` is no owner either. Two assets get the documented refusal.
#[test]
fn padded_import_migration_and_two_assets_are_refused() {
    for source in [" import ", "migration", "MIGRATION"] {
        let conn = book(CLOSED, 0);
        let error = pair(
            &conn,
            &[
                ("residual", s("network_fee")),
                ("notes", s("fees")),
                ("authored_source", s(source)),
            ],
        )
        .unwrap_err();
        assert_eq!(
            error.code, "pair_residual_owner_only",
            "{source}: {error:?}"
        );
    }
    let conn = book(CLOSED, 0);
    conn.execute_batch("UPDATE transactions SET asset='LBTC' WHERE id='sparrow-in'")
        .unwrap();
    let error = pair(
        &conn,
        &[("residual", s("network_fee")), ("notes", s("fees"))],
    )
    .unwrap_err();
    assert_eq!(error.code, "pair_residual_unsupported", "{error:?}");
}

/// A restore (Undo) is bound to the fee the owner attested: a corrected
/// observation since then is refused, never attested as another fee.
#[test]
fn a_restored_attestation_is_bound_to_its_fee() {
    let conn = book(CLOSED, 0);
    let restore = |fee: i64| {
        pair(
            &conn,
            &[
                ("residual", s("network_fee")),
                ("notes", s("Channel close and sweep fees")),
                ("expected_network_fee_msat", Py::Int(fee.into())),
            ],
        )
    };
    let error = restore(FEES - 1_000).unwrap_err();
    assert_eq!(error.code, "pair_residual_changed", "{error:?}");
    restore(FEES).unwrap();
    // Without residual the bound means nothing and is refused.
    let other = book(CLOSED, 0);
    let error = pair(
        &other,
        &[("expected_network_fee_msat", Py::Int(FEES.into()))],
    )
    .unwrap_err();
    assert_eq!(error.code, "validation", "{error:?}");
}
