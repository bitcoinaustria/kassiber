use kassiber_envelope::{get, s};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::params, Book};
use kassiber_transactions::{
    loans::{execute, Command},
    Scope,
};

fn scope() -> Scope<'static> {
    Scope {
        workspace_id: "w1",
        profile_id: "p1",
    }
}

fn book() -> (tempfile::TempDir, Book) {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    book.connection().execute_batch("INSERT INTO workspaces(id,label,created_at) VALUES('w1','Main','2025-01-01T00:00:00Z'); INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p1','w1','Book','EUR','at','2025-01-01T00:00:00Z'); INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('wal1','w1','p1','onchain','descriptor','2025-01-01T00:00:00Z');").unwrap();
    for (id, direction, when) in [
        ("tx1", "outbound", "2025-06-01T00:00:00Z"),
        ("tx2", "inbound", "2025-09-01T00:00:00Z"),
        ("tx3", "outbound", "2025-10-01T00:00:00Z"),
    ] {
        book.connection().execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,created_at) VALUES(?,'w1','p1','wal1',?,'BTC',?,100000000001,0,?,'deposit','2025-01-01T00:00:00Z')", params![id, format!("fp-{id}"),direction,when]).unwrap();
    }
    (tmp, book)
}

fn mark(book: &Book, tx: &str, role: &str, loan_id: Option<&str>) -> Value {
    execute(
        book.connection(),
        &scope(),
        &Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: tx.into(),
            mark_as: role.into(),
            note: Value::Null,
            loan_id: loan_id.map(str::to_owned),
        },
    )
    .unwrap()
}

fn list(book: &Book, key: &str) -> Vec<Value> {
    let result = execute(
        book.connection(),
        &scope(),
        &Command::List {
            include_roles: false,
        },
    )
    .unwrap();
    match get(&result, key).unwrap() {
        Value::List(rows) => rows.clone(),
        _ => panic!(),
    }
}

#[test]
fn all_roles_require_the_exact_direction_and_refuse_channel_roles() {
    let (_tmp, book) = book();
    for (role, valid_tx, invalid_tx) in [
        ("collateral", "tx1", "tx2"),
        ("returned", "tx2", "tx1"),
        ("principal-received", "tx2", "tx1"),
        ("principal-repaid", "tx1", "tx2"),
        ("interest-paid", "tx1", "tx2"),
    ] {
        mark(&book, valid_tx, role, None);
        let before = list(&book, "marks");
        let error = execute(
            book.connection(),
            &scope(),
            &Command::Mark {
                expected_payment_msat: None,
                interest_msat: None,
                txid: invalid_tx.into(),
                mark_as: role.into(),
                note: Value::Null,
                loan_id: None,
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "validation");
        assert_eq!(list(&book, "marks"), before);
    }
    for role in ["liquidation", "channel_open", "channel_close"] {
        assert_eq!(
            execute(
                book.connection(),
                &scope(),
                &Command::Mark {
                    expected_payment_msat: None,
                    interest_msat: None,
                    txid: "tx1".into(),
                    mark_as: role.into(),
                    note: Value::Null,
                    loan_id: None
                }
            )
            .unwrap_err()
            .code,
            "validation"
        );
    }
}

#[test]
fn remark_retires_history_preserves_loan_and_observation_and_invalidates() {
    let (_tmp, book) = book();
    let first = mark(&book, "tx1", "collateral", Some("loan-a"));
    let second = mark(&book, "tx1", "principal-repaid", None);
    assert_ne!(get(&first, "id"), get(&second, "id"));
    assert_eq!(get(&second, "loan_id"), Some(&s("loan-a")));
    assert_eq!(list(&book, "marks").len(), 1);
    let counts: (i64,i64,i64,String,i64) = book.connection().query_row("SELECT (SELECT COUNT(*) FROM loan_legs),(SELECT COUNT(*) FROM loan_legs WHERE deleted_at IS NOT NULL),journal_input_version,(SELECT kind FROM transactions WHERE id='tx1'),(SELECT amount FROM transactions WHERE id='tx1') FROM profiles WHERE id='p1'",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap();
    assert_eq!(counts, (2, 1, 2, "deposit".into(), 100000000001));
}

#[test]
fn unknown_and_cross_profile_transactions_fail_without_marks() {
    let (_tmp, book) = book();
    for tx in ["absent", ""] {
        assert_eq!(
            execute(
                book.connection(),
                &scope(),
                &Command::Mark {
                    expected_payment_msat: None,
                    interest_msat: None,
                    txid: tx.into(),
                    mark_as: "collateral".into(),
                    note: Value::Null,
                    loan_id: None
                }
            )
            .unwrap_err()
            .code,
            "not_found"
        );
    }
    let other = Scope {
        workspace_id: "w1",
        profile_id: "other",
    };
    assert_eq!(
        execute(
            book.connection(),
            &other,
            &Command::Mark {
                expected_payment_msat: None,
                interest_msat: None,
                txid: "tx1".into(),
                mark_as: "collateral".into(),
                note: Value::Null,
                loan_id: None
            }
        )
        .unwrap_err()
        .code,
        "not_found"
    );
    assert!(list(&book, "marks").is_empty());
}

#[test]
fn linking_preserves_request_order_and_requires_two_distinct_active_marks() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "principal-repaid", Some("loan-a"));
    mark(&book, "tx2", "principal-received", Some("loan-b"));
    let linked = execute(
        book.connection(),
        &scope(),
        &Command::Link {
            txids: vec!["tx2".into(), "tx1".into(), "tx2".into()],
            loan_id: None,
        },
    )
    .unwrap();
    assert_eq!(get(&linked, "loan_id"), Some(&s("loan-b")));
    assert_eq!(
        get(&linked, "transaction_ids"),
        Some(&Value::List(vec![s("tx2"), s("tx1")]))
    );
    for txids in [vec!["tx1".into(), "tx1".into()], vec![]] {
        assert_eq!(
            execute(
                book.connection(),
                &scope(),
                &Command::Link {
                    txids,
                    loan_id: None
                }
            )
            .unwrap_err()
            .code,
            "validation"
        );
    }
    let before = list(&book, "marks");
    assert_eq!(
        execute(
            book.connection(),
            &scope(),
            &Command::Link {
                txids: vec!["tx1".into(), "tx3".into()],
                loan_id: Some("new".into())
            }
        )
        .unwrap_err()
        .code,
        "not_found"
    );
    assert_eq!(list(&book, "marks"), before);
    execute(
        book.connection(),
        &scope(),
        &Command::Link {
            txids: vec!["tx1".into(), "tx2".into()],
            loan_id: Some(" explicit ".into()),
        },
    )
    .unwrap();
    assert!(list(&book, "marks")
        .iter()
        .all(|m| get(m, "loan_id") == Some(&s("explicit"))));
}

#[test]
fn unmark_retires_and_missing_mark_is_not_found() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "collateral", None);
    let result = execute(
        book.connection(),
        &scope(),
        &Command::Unmark { txid: "tx1".into() },
    )
    .unwrap();
    assert_eq!(get(&result, "unmarked"), Some(&s("tx1")));
    assert!(list(&book, "marks").is_empty());
    assert_eq!(
        execute(
            book.connection(),
            &scope(),
            &Command::Unmark { txid: "tx1".into() }
        )
        .unwrap_err()
        .code,
        "not_found"
    );
    assert_eq!(
        book.connection()
            .query_row(
                "SELECT COUNT(*) FROM loan_legs WHERE deleted_at IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
}

#[test]
fn open_locks_require_matching_loan_and_asset_and_ignore_principal() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx3", "collateral", None);
    assert_eq!(list(&book, "open_locks").len(), 2);
    mark(&book, "tx2", "principal-received", Some("a"));
    assert_eq!(list(&book, "open_locks").len(), 2);
    mark(&book, "tx2", "returned", Some("a"));
    let remaining = list(&book, "open_locks");
    assert_eq!(remaining.len(), 1);
    assert_eq!(get(&remaining[0], "transaction_id"), Some(&s("tx3")));
    book.connection()
        .execute("UPDATE transactions SET asset='L-BTC' WHERE id='tx2'", [])
        .unwrap();
    assert_eq!(list(&book, "open_locks").len(), 2);
}

#[test]
fn failed_invalidation_rolls_back_mark_and_retirement() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "collateral", None);
    let before = list(&book, "marks");
    book.connection().execute_batch("CREATE TRIGGER refuse_invalidate BEFORE UPDATE ON profiles BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
    assert!(execute(
        book.connection(),
        &scope(),
        &Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: "tx1".into(),
            mark_as: "principal-repaid".into(),
            note: Value::Null,
            loan_id: None
        }
    )
    .is_err());
    assert_eq!(list(&book, "marks"), before);
}

#[test]
fn unlinked_receipts_and_early_or_excess_returns_do_not_clear_a_lock() {
    use kassiber_transactions::loans::needs_review;
    let (_tmp, book) = book();
    let db = book.connection();
    mark(&book, "tx1", "collateral", None);
    mark(&book, "tx2", "returned", None);
    assert_eq!(list(&book, "open_locks").len(), 1);
    assert!(needs_review(db, "p1").unwrap());
    mark(&book, "tx3", "collateral", Some("early"));
    mark(&book, "tx2", "returned", Some("early"));
    assert!(needs_review(db, "p1").unwrap());
    assert_eq!(list(&book, "open_locks").len(), 2);
    mark(&book, "tx1", "collateral", Some("other"));
    execute(db, &scope(), &Command::Unmark { txid: "tx2".into() }).unwrap();
    mark(&book, "tx2", "returned", Some("other"));
    assert!(!needs_review(db, "p1").unwrap());
    db.execute(
        "UPDATE transactions SET fee=1, amount_includes_fee=1 WHERE id='tx1'",
        [],
    )
    .unwrap();
    assert!(needs_review(db, "p1").unwrap());
    assert_eq!(list(&book, "open_locks").len(), 2);
    db.execute("UPDATE transactions SET amount=amount-2 WHERE id='tx2'", [])
        .unwrap();
    let rows = list(&book, "open_locks");
    let lock = rows
        .iter()
        .find(|row| get(row, "transaction_id") == Some(&s("tx1")))
        .unwrap();
    assert_eq!(get(lock, "group_remaining_msat"), Some(&s("1")));
    assert!(needs_review(db, "p1").unwrap());
}

#[test]
fn a_shared_external_id_cannot_guess_the_intended_wallet_row() {
    let (_tmp, book) = book();
    book.connection()
        .execute("UPDATE transactions SET external_id='shared'", [])
        .unwrap();
    let result = execute(
        book.connection(),
        &scope(),
        &Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: "shared".into(),
            mark_as: "collateral".into(),
            note: Value::Null,
            loan_id: None,
        },
    );
    assert_eq!(result.unwrap_err().code, "ambiguous_reference");
    assert!(list(&book, "marks").is_empty());
}

#[test]
fn link_and_remark_cannot_take_collateral_from_another_loan() {
    let (_tmp, book) = book();
    let db = book.connection();
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx3", "collateral", Some("b"));
    mark(&book, "tx2", "returned", None);
    let before = list(&book, "marks");
    for command in [
        Command::Link {
            txids: vec!["tx3".into(), "tx2".into(), "tx1".into()],
            loan_id: None,
        },
        Command::Link {
            txids: vec!["tx1".into(), "tx2".into()],
            loan_id: Some("b".into()),
        },
        Command::Mark {
            expected_payment_msat: None,
            interest_msat: None,
            txid: "tx1".into(),
            mark_as: "collateral".into(),
            loan_id: Some("b".into()),
            note: Value::Null,
        },
    ] {
        assert_eq!(
            execute(db, &scope(), &command).unwrap_err().code,
            "loan_review_required"
        );
        assert_eq!(list(&book, "marks"), before);
    }
    execute(
        db,
        &scope(),
        &Command::Link {
            txids: vec!["tx2".into(), "tx1".into()],
            loan_id: None,
        },
    )
    .unwrap();
    assert_eq!(list(&book, "open_locks").len(), 1);
}

#[test]
fn outstanding_filter_counts_before_paging_and_binds_the_cursor() {
    use kassiber_transactions::desktop;
    let (_tmp, book) = book();
    let db = book.connection();
    let page = |open, cursor, fees| {
        let args = kassiber_envelope::dict([
            ("openCollateral", Value::Bool(open)),
            ("limit", Value::from(1)),
            ("cursor", cursor),
            ("withFees", Value::Bool(fees)),
        ]);
        desktop::execute(
            db,
            &scope(),
            desktop::Projection::from_kind("ui.transactions.list").unwrap(),
            Some(&args),
            &|_, _| unreachable!(),
        )
    };
    assert_eq!(
        get(&page(true, Value::Null, false).unwrap(), "total"),
        Some(&Value::from(0))
    );
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx3", "collateral", Some("b"));
    let first = page(true, Value::Null, false).unwrap();
    assert_eq!(get(&first, "total"), Some(&Value::from(2)));
    let cursor = get(&first, "nextCursor").unwrap().clone();
    assert_ne!(cursor, Value::Null);
    let next = page(true, cursor.clone(), false).unwrap();
    assert_eq!(get(&next, "hasMore"), Some(&Value::Bool(false)));
    assert!(page(false, cursor, false).is_err());
    assert_eq!(
        get(&page(true, Value::Null, true).unwrap(), "total"),
        Some(&Value::from(0))
    );
    mark(&book, "tx2", "returned", Some("a"));
    let open = page(true, Value::Null, false).unwrap();
    assert_eq!(get(&open, "total"), Some(&Value::from(1)));
    let Some(Value::List(rows)) = get(&open, "txs") else {
        panic!()
    };
    assert_eq!(get(&rows[0], "id"), Some(&s("tx3")));
}

fn groups(book: &Book) -> Vec<Value> {
    let v = kassiber_transactions::loans::overview(book.connection(), scope().profile_id).unwrap();
    let Some(Value::List(groups)) = get(&v, "groups") else {
        panic!()
    };
    groups.clone()
}

#[test]
fn overview_keeps_topups_together_and_names_private() {
    let (_tmp, book) = book();
    let conn = book.connection();
    conn.execute_batch(
        "UPDATE transactions SET fee=12,amount_includes_fee=1 WHERE id='tx1';
        INSERT INTO settings(key,value) VALUES('loan.name.'||hex('p1')||'.'||hex('a'),'Private');",
    )
    .unwrap();
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx2", "principal-received", Some("a"));
    mark(&book, "tx3", "collateral", Some("a"));
    let overview = groups(&book);
    assert_eq!(overview.len(), 1);
    let g = &overview[0];
    assert_eq!(get(g, "name"), Some(&s("Private")));
    assert_eq!(get(g, "payments"), Some(&Value::from(2)));
    let Some(Value::List(history)) = get(g, "history") else {
        panic!()
    };
    assert_eq!(history.len(), 2);
    assert_eq!(get(&history[0], "kind"), Some(&s("initial")));
    assert_eq!(get(&history[1], "kind"), Some(&s("topup")));
    assert_eq!(get(&history[1], "transaction"), Some(&s("tx3")));
    assert_eq!(get(g, "transaction"), Some(&s("tx1")));
    assert_eq!(get(g, "status"), Some(&s("open")));
    assert_eq!(get(g, "remaining_msat"), Some(&s("199999999990")));
    for include_roles in [false, true] {
        let v = execute(conn, &scope(), &Command::List { include_roles }).unwrap();
        assert!(get(&v, "groups").is_none());
        assert!(!format!("{v:?}").contains("Private"));
    }
}

#[test]
fn malformed_topup_preserves_dates_and_blocks_the_balance() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx3", "collateral", Some("a"));
    book.connection()
        .execute_batch("UPDATE transactions SET amount=0 WHERE id='tx3'")
        .unwrap();
    let rows = groups(&book);
    let g = &rows[0];
    assert_eq!(get(g, "remaining_msat"), Some(&Value::Null));
    assert_eq!(get(g, "transaction"), Some(&s("tx3")));
    let Some(Value::List(history)) = get(g, "history") else {
        panic!()
    };
    assert_eq!(get(&history[0], "transaction"), Some(&s("tx1")));
    assert_eq!(get(&history[1], "kind"), Some(&s("topup")));
}

#[test]
fn overview_distinguishes_returned_partial_and_invalid_pledges() {
    let (_tmp, book) = book();
    let conn = book.connection();
    mark(&book, "tx1", "collateral", Some("a"));
    mark(&book, "tx2", "returned", Some("a"));
    mark(&book, "tx3", "collateral", None);
    let rows = groups(&book);
    assert_eq!(rows.len(), 2);
    assert_eq!(get(&rows[0], "transaction"), Some(&s("tx3")));
    assert_eq!(get(&rows[1], "status"), Some(&s("returned")));
    assert_eq!(get(&rows[1], "remaining_msat"), Some(&s("0")));
    conn.execute_batch("UPDATE transactions SET amount=amount-1 WHERE id='tx2'")
        .unwrap();
    let rows = groups(&book);
    assert_eq!(get(&rows[0], "status"), Some(&s("review")));
    assert_eq!(get(&rows[0], "transaction"), Some(&s("tx2")));
    let Some(Value::List(history)) = get(&rows[0], "history") else {
        panic!()
    };
    assert_eq!(get(&history[0], "kind"), Some(&s("initial")));
    assert_eq!(get(&history[1], "kind"), Some(&s("return")));
    assert_eq!(get(&rows[0], "remaining_msat"), Some(&s("1")));
    conn.execute_batch(
        "UPDATE transactions SET amount=amount+1,occurred_at='2024-01-01T00:00:00Z' WHERE id='tx2'",
    )
    .unwrap();
    let rows = groups(&book);
    assert_eq!(get(&rows[0], "status"), Some(&s("review")));
    assert_eq!(get(&rows[0], "remaining_msat"), Some(&Value::Null));
}

#[test]
fn unlinked_return_cannot_close_a_matching_pledge() {
    let (_tmp, book) = book();
    mark(&book, "tx1", "collateral", None);
    mark(&book, "tx2", "returned", None);
    mark(&book, "tx3", "collateral", None);
    let rows = groups(&book);
    assert_eq!(rows.len(), 3);
    assert_eq!(get(&rows[0], "transaction"), Some(&s("tx2")));
    assert_eq!(get(&rows[0], "status"), Some(&s("review")));
    assert!(rows[1..]
        .iter()
        .all(|r| get(r, "status") == Some(&s("open"))));
}

#[test]
fn interest_requires_a_live_bitcoin_payment_with_separate_fee() {
    let (_tmp, book) = book();
    let db = book.connection();
    for edit in [
        "UPDATE transactions SET asset='LBTC' WHERE id='tx1'",
        "UPDATE transactions SET excluded=1 WHERE id='tx1'",
        "UPDATE transactions SET review_status='failed' WHERE id='tx1'",
        "UPDATE transactions SET kind='channel_open' WHERE id='tx1'",
        "UPDATE transactions SET amount_includes_fee=1,fee=0 WHERE id='tx1'",
        "UPDATE transactions SET amount_includes_fee=1,fee=amount WHERE id='tx1'",
        "INSERT INTO transaction_pairs(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,created_at)
         VALUES ('transfer','w1','p1','tx1','tx2','2025-09-01T00:00:00Z')",
    ] {
        db.execute_batch(&format!("SAVEPOINT edit; {edit}")).unwrap();
        let error = execute(
            db,
            &scope(),
            &Command::Mark {
                txid: "tx1".into(),
                mark_as: "interest-paid".into(),
                expected_payment_msat: None,
                interest_msat: None,
                loan_id: None,
                note: Value::Null,
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "validation", "{edit}");
        assert!(list(&book, "marks").is_empty());
        db.execute_batch("ROLLBACK TO edit; RELEASE edit").unwrap();
    }
}

#[test]
fn interest_belongs_to_one_mark_revision_and_excludes_the_network_fee() {
    let (_tmp, book) = book();
    let db = book.connection();
    db.execute_batch("UPDATE transactions SET fee=50,amount_includes_fee=1 WHERE id='tx1'")
        .unwrap();
    let repayment = |id: &str, role: &str, interest: &str| {
        execute(
            db,
            &scope(),
            &Command::Mark {
                txid: id.into(),
                mark_as: role.into(),
                expected_payment_msat: None,
                interest_msat: Some(interest.into()),
                loan_id: None,
                note: Value::Null,
            },
        )
    };
    let stale = execute(
        db,
        &scope(),
        &Command::Mark {
            txid: "tx1".into(),
            mark_as: "principal-repaid".into(),
            expected_payment_msat: Some("99999999950".into()),
            interest_msat: Some("99999999950".into()),
            loan_id: None,
            note: Value::Null,
        },
    )
    .unwrap_err();
    assert_eq!(stale.code, "stale_context");
    let group = kassiber_store::optional::LOAN_REPAYMENTS;
    for (id, role, n) in [
        ("tx1", "principal-repaid", "-1"),
        ("tx1", "principal-repaid", "1.1"),
        ("tx1", "principal-repaid", ""),
        ("tx1", "principal-repaid", "+1"),
        ("tx1", "principal-repaid", "99999999952"),
        ("tx1", "principal-repaid", "9223372036854775808"),
        ("tx1", "collateral", "1"),
        ("tx1", "interest-paid", "1"),
        ("tx2", "principal-repaid", "1"),
        ("tx2", "principal-received", "1"),
    ] {
        assert_eq!(repayment(id, role, n).unwrap_err().code, "validation");
    }
    assert!(list(&book, "marks").is_empty());
    assert!(!kassiber_store::optional::present(db, group).unwrap());
    let saved = repayment("tx1", "principal-repaid", "1").unwrap();
    assert_eq!(get(&saved, "interest_msat"), Some(&s("1")));
    assert_eq!(get(&saved, "principal_msat"), Some(&s("99999999950")));
    assert!(kassiber_store::optional::present(db, group).unwrap());
    let read = list(&book, "marks").pop().unwrap();
    assert_eq!(get(&read, "interest_msat"), Some(&s("1")));
    assert_eq!(get(&read, "principal_msat"), Some(&s("99999999950")));
    let summary = || {
        let payload = kassiber_transactions::loans::overview(db, scope().profile_id).unwrap();
        let Some(Value::List(marks)) = get(&payload, "marks") else {
            panic!()
        };
        assert_eq!(marks.len(), 1);
        assert!(get(&marks[0], "interest_msat").is_none());
        get(&marks[0], "has_interest").cloned()
    };
    assert_eq!(summary(), Some(Value::Bool(true)));
    let full = repayment("tx1", "principal-repaid", "99999999951").unwrap();
    assert_eq!(get(&full, "role"), Some(&s("loan_interest_paid")));
    assert_eq!(get(&full, "principal_msat"), Some(&s("0")));
    db.execute_batch("CREATE TRIGGER reject_interest BEFORE INSERT ON loan_repayments BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
    assert!(repayment("tx1", "principal-repaid", "100").is_err());
    assert_eq!(
        get(&list(&book, "marks")[0], "principal_msat"),
        Some(&s("0"))
    );
    mark(&book, "tx1", "principal-repaid", None);
    assert!(get(&list(&book, "marks")[0], "interest_msat").is_none());
    assert_eq!(summary(), None);
    assert_eq!(
        db.query_row("SELECT count(*) FROM loan_repayments", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}
