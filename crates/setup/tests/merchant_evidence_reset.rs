//! "Wipe everything" discards the active book's opt-in merchant evidence
//! (docs/reference/coinos.md#merchant-invoices) with its links, through the
//! real reset path; "keep decisions" keeps it, like BTCPay provenance, so
//! the resync names the re-imported rows again.
mod support;
use kassiber_envelope::{dict, get};
use kassiber_pyjson::Value;
use kassiber_setup::profile_reset;
use kassiber_store::rusqlite::Connection;
use support::*;

fn scalar(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn seed_evidence(f: &Fixture) {
    let conn = f.book.connection();
    let (wid, pid): (String, String) = conn
        .query_row("SELECT workspace_id,id FROM profiles", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    kassiber_store::optional::ensure(conn, kassiber_store::optional::MERCHANT_EVIDENCE).unwrap();
    conn.execute_batch("COMMIT").unwrap();
    let sql = "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('shop','W','P','Shop','coinos','{}','2025');
INSERT INTO merchant_evidence_records(id,workspace_id,profile_id,wallet_id,source,record_type,external_id,status,occurred_at,tip_msat,received_msat,pending_msat,created_at,updated_at) VALUES('m-1','W','P','shop','coinos','invoice','inv-1','paid','2025-03-03T00:00:00Z',0,1000,0,'2025','2025');
INSERT INTO merchant_evidence_links(record_id,transaction_external_id) VALUES('m-1','coinos:pay-1');"
        .replace("'W'", &format!("'{wid}'"))
        .replace("'P'", &format!("'{pid}'"));
    conn.execute_batch(&sql).unwrap();
}

fn reset(f: &Fixture, wipe: bool) -> Value {
    let attachments = f._root.path().join("attachments");
    let args = if wipe {
        dict([("wipe_everything", Value::Bool(true))])
    } else {
        dict::<&str>([])
    };
    profile_reset::execute(f.book.connection(), &args, &attachments, &f.sources).unwrap()
}

#[test]
fn wipe_everything_discards_merchant_evidence_and_its_links() {
    let f = Fixture::seed();
    seed_evidence(&f);
    let result = reset(&f, true);
    let conn = f.book.connection();
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM merchant_evidence_records"),
        0
    );
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM merchant_evidence_links"),
        0
    );
    assert_eq!(
        get(
            get(&result, "removed").unwrap(),
            "merchant_evidence_records"
        ),
        Some(&Value::Int(1.into()))
    );
    // The wallet (a connection) stays.
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM wallets WHERE id='shop'"),
        1
    );
}

#[test]
fn keep_decisions_reset_keeps_merchant_evidence() {
    let f = Fixture::seed();
    seed_evidence(&f);
    let result = reset(&f, false);
    let conn = f.book.connection();
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM merchant_evidence_records"),
        1
    );
    assert_eq!(
        scalar(conn, "SELECT COUNT(*) FROM merchant_evidence_links"),
        1
    );
    assert!(get(
        get(&result, "removed").unwrap(),
        "merchant_evidence_records"
    )
    .is_none());
}

#[test]
fn a_book_without_merchant_tables_wipes_exactly_as_before() {
    let f = Fixture::seed();
    let result = reset(&f, true);
    assert!(get(
        get(&result, "removed").unwrap(),
        "merchant_evidence_records"
    )
    .is_none());
    assert!(!kassiber_store::optional::present(
        f.book.connection(),
        kassiber_store::optional::MERCHANT_EVIDENCE
    )
    .unwrap());
}
