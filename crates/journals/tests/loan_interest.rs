#[path = "support/exchange_book.rs"]
mod book;
use book::*;
use kassiber_store::rusqlite::Connection;
use kassiber_transactions::{
    loans::{execute, Command},
    Scope,
};
use serde_json::json;

const FEE: i64 = 10_000_000;
const INTEREST: i64 = BTC / 100;
const SCOPE: Scope<'static> = Scope {
    workspace_id: "w",
    profile_id: "p",
};

fn payment(inclusive: bool, principal: i64) -> Connection {
    let db = open_book();
    insert_wallet(&db, "wal", "BTC", "custom", json!({}));
    insert_tx(
        &db,
        "owned",
        "wal",
        "owned",
        false,
        "2026-03-01T00:00:00Z",
        "inbound",
        BTC,
        0,
        "buy",
        "{}",
    );
    if principal > 0 {
        insert_tx(
            &db,
            "borrowed",
            "wal",
            "borrowed",
            false,
            "2026-03-02T00:00:00Z",
            "inbound",
            principal,
            0,
            "deposit",
            "{}",
        );
        execute(
            &db,
            &SCOPE,
            &Command::Mark {
                txid: "borrowed".into(),
                mark_as: "principal-received".into(),
                expected_payment_msat: None,
                interest_msat: None,
                loan_id: None,
                note: kassiber_pyjson::Value::Null,
            },
        )
        .unwrap();
    }
    let amount = principal + INTEREST;
    insert_tx(
        &db,
        "pay",
        "wal",
        "pay",
        false,
        "2026-03-03T00:00:00Z",
        "outbound",
        amount,
        FEE,
        "withdrawal",
        "{}",
    );
    if inclusive {
        db.execute_batch(
            "UPDATE transactions SET amount=amount+fee,amount_includes_fee=1 WHERE id='pay'",
        )
        .unwrap();
    }
    db
}

fn mark(db: &Connection, role: &str, interest: Option<i64>) {
    execute(
        db,
        &SCOPE,
        &Command::Mark {
            txid: "pay".into(),
            mark_as: role.into(),
            expected_payment_msat: None,
            interest_msat: interest.map(|n| n.to_string()),
            loan_id: None,
            note: kassiber_pyjson::Value::Null,
        },
    )
    .unwrap();
}

fn entries(db: &Connection) -> Vec<(String, String, i64)> {
    rows(db, "SELECT entry_type,transaction_id,ABS(quantity) FROM journal_entries WHERE transaction_id='pay' ORDER BY entry_type,quantity")
}

#[test]
fn interest_matches_an_ordinary_spend_with_exactly_one_network_fee() {
    for country in ["generic", "at"] {
        let control = payment(false, 0);
        run_journals_as(&control, country, "FIFO");
        let expected = entries(&control);
        assert!(expected.iter().any(|e| e.0 == "disposal"), "{expected:?}");
        assert_eq!(
            expected.iter().map(|e| e.2).sum::<i64>(),
            INTEREST + FEE,
            "{expected:?}"
        );
        for (role, principal, amount) in [
            ("principal-repaid", 2 * BTC, Some(INTEREST)),
            ("interest-paid", 0, None),
        ] {
            for inclusive in [false, true] {
                let db = payment(inclusive, principal);
                mark(&db, role, amount);
                run_journals_as(&db, country, "FIFO");
                let held = rows(
                    &db,
                    "SELECT transaction_id, reason,0 FROM journal_quarantines",
                );
                assert!(held.is_empty(), "{held:?}");
                assert_eq!(
                    entries(&db),
                    expected,
                    "{role} {country} inclusive={inclusive}"
                );
                let proceeds = |conn: &Connection| {
                    conn.query_row(
                        "SELECT proceeds_exact FROM journal_entries
                     WHERE entry_type='disposal' AND transaction_id='pay'",
                        [],
                        |r| r.get::<_, String>(0),
                    )
                    .unwrap()
                };
                assert_eq!(proceeds(&db), proceeds(&control));
            }
        }
    }
}

#[test]
fn interest_requires_owned_coins_and_a_price() {
    for remove in [
        "DELETE FROM transactions WHERE id='owned'",
        "UPDATE transactions SET fiat_value=NULL,fiat_value_exact=NULL,fiat_rate=NULL,fiat_rate_exact=NULL WHERE id='pay'",
    ] {
        let db = payment(false,BTC);
        db.execute_batch(remove).unwrap();
        mark(&db,"principal-repaid",Some(INTEREST));
        run_journals(&db);
        assert!(entries(&db).is_empty());
        let held = rows(&db,"SELECT transaction_id, reason,0 FROM journal_quarantines WHERE transaction_id='pay'");
        assert!(!held.is_empty(),"{remove}");
    }
}

#[test]
fn removing_interest_restores_the_original_disposal_and_principal_only_keeps_the_fee() {
    let db = payment(false, BTC / 2);
    mark(&db, "principal-repaid", Some(INTEREST));
    run_journals(&db);
    assert!(entries(&db)
        .iter()
        .any(|e| e.0 == "disposal" && e.2 == INTEREST + FEE));
    mark(&db, "principal-repaid", None);
    run_journals(&db);
    assert_eq!(entries(&db).iter().map(|e| e.2).sum::<i64>(), FEE);
    execute(&db, &SCOPE, &Command::Unmark { txid: "pay".into() }).unwrap();
    run_journals(&db);
    assert!(entries(&db)
        .iter()
        .any(|e| e.0 == "disposal" && e.2 == INTEREST + BTC / 2 + FEE));
}

#[test]
fn an_edited_payment_cannot_reuse_a_split() {
    let db = payment(false, BTC);
    mark(&db, "principal-repaid", Some(INTEREST));
    db.execute_batch("UPDATE transactions SET amount=amount+1 WHERE id='pay'")
        .unwrap();
    let tx = db.unchecked_transaction().unwrap();
    let (_, profile) = kassiber_workspace::readiness::scope(&tx, None).unwrap();
    let snapshot = kassiber_journals::loader::load_read_snapshot(
        &tx,
        profile.unwrap(),
        "2026-11-30T12:15:31Z",
    )
    .unwrap()
    .into_custody()
    .unwrap();
    let refusal = kassiber_custody::run_loaded(&snapshot, true).err().unwrap();
    assert_eq!(refusal.code, "validation");
    assert!(refusal.message.contains("interest"));
}
