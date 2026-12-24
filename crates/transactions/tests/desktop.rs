use kassiber_envelope::{get, s};
use kassiber_pyjson::{Key, Value};
use kassiber_store::Book;
use kassiber_transactions::{desktop, Scope};

fn vectors(group: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let Value::List(cases) =
        kassiber_pytext::loads(include_str!("data/desktop-vectors.json")).unwrap()
    else {
        panic!("cases")
    };
    let utc_year: String = conn
        .query_row("SELECT strftime('%Y','now')", [], |row| row.get(0))
        .unwrap();
    let mut count = 0;
    for case in cases {
        if get(&case, "group") != Some(&s(group)) {
            continue;
        }
        count += 1;
        conn.execute_batch("SAVEPOINT vector").unwrap();
        let string = |key| match get(&case, key).unwrap() {
            Value::Str(t) => t.as_str().unwrap(),
            _ => panic!("string"),
        };
        conn.execute_batch(string("setup")).unwrap();
        // These frozen read scenarios use 10 for journals that are current.
        conn.execute(
            "UPDATE profiles SET journal_semantics_version=? WHERE journal_semantics_version=10",
            [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
        )
        .unwrap();
        let actual = execute(
            conn,
            &Scope {
                workspace_id: "w",
                profile_id: "p",
            },
            string("kind"),
            get(&case, "args"),
        );
        let actual = match actual {
            Ok(value) => value,
            Err(error) => error.envelope(None),
        };
        let mut expected = get(&case, "expected").unwrap().clone();
        if let Value::Dict(pairs) = &mut expected {
            if let Some((_, value)) = pairs.iter_mut().find(|(key, _)| *key == Key::from("year")) {
                if *value == s("$utc_year") {
                    *value = Value::Int(utc_year.parse::<i64>().unwrap().into());
                }
            }
        }
        assert_eq!(
            actual,
            expected,
            "{group} {} {:?}",
            string("kind"),
            get(&case, "args")
        );
        conn.execute_batch("ROLLBACK TO vector; RELEASE vector")
            .unwrap();
    }
    assert!(count > 0, "missing vector group {group}");
}

#[test]
fn palette_terms_match_across_fields_before_count_and_limit() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    // A newer payment from the same wallet must not crowd out the tagged one.
    conn.execute(
        "UPDATE transactions SET occurred_at='2025-03-01T00:00:00Z' WHERE id='g'",
        [],
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let list = |query: &str, all_terms: bool, cursor: Value| {
        let args = kassiber_envelope::dict([
            ("query", s(query)),
            ("match_all_terms", Value::Bool(all_terms)),
            ("limit", Value::Int(1.into())),
            ("cursor", cursor),
        ]);
        execute(conn, &scope, "ui.transactions.list", Some(&args))
    };
    let query = "Cold  LAST merchant first 2025-02";
    let page = list(query, true, Value::Null).unwrap();
    assert_eq!(get(&page, "total"), Some(&Value::Int(1.into())));
    let Some(Value::List(txs)) = get(&page, "txs") else {
        panic!("missing rows")
    };
    assert_eq!(get(&txs[0], "id"), Some(&s("a")));
    for (q, mode) in [
        (query, false),
        ("Cold last 2025-03", true),
        ("Cold %", true),
    ] {
        let page = list(q, mode, Value::Null).unwrap();
        assert_eq!(get(&page, "total"), Some(&Value::Int(0.into())));
    }
    let page = list("Cold", true, Value::Null).unwrap();
    let cursor = get(&page, "nextCursor").unwrap().clone();
    assert_ne!(cursor, Value::Null);
    assert!(list("Cold", true, cursor.clone()).is_ok());
    assert!(list("Cold", false, cursor).is_err());
    assert!(list(&"a".repeat(161), true, Value::Null).is_err());
}

#[test]
fn palette_matches_unicode_in_notes_and_tags_like_the_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute(
        "UPDATE transactions SET note='MÖBEL Rechnung' WHERE id='a'",
        [],
    )
    .unwrap();
    conn.execute("UPDATE tags SET label='BÜRO' WHERE id='z'", [])
        .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    for (query, expected) in [
        ("MÖBEL Rechnung", 1),
        ("büro möbel Cold", 1),
        ("Möbel BÜRO absent", 0),
        ("mobel", 0),
    ] {
        let args =
            kassiber_envelope::dict([("query", s(query)), ("match_all_terms", Value::Bool(true))]);
        let page = execute(conn, &scope, "ui.transactions.list", Some(&args)).unwrap();
        assert_eq!(
            get(&page, "total"),
            Some(&Value::Int(expected.into())),
            "{query}"
        );
        let mut calendar_args = args;
        kassiber_envelope::set(
            &mut calendar_args,
            "timeline",
            kassiber_envelope::dict([("scale", s("day"))]),
        );
        let calendar = timeline_read(conn, &calendar_args).unwrap();
        assert_eq!(
            records(&calendar, "buckets").len(),
            expected as usize,
            "{query}"
        );
    }
}

#[test]
fn desktop_filters_preserve_wallet_population_query_ids_and_exact_instants() {
    vectors("filters");
}
#[test]
fn desktop_flow_payment_network_fee_quick_and_status_filters_match_python() {
    vectors("flows");
}
#[test]
fn desktop_pages_preserve_all_orders_nulls_totals_and_bound_cursors() {
    vectors("pages");
}
#[test]
fn desktop_extremes_apply_filters_before_both_amount_limits() {
    vectors("extremes");
}
#[test]
fn desktop_pairs_preserve_group_totals_queue_scope_and_pending_cursor_pairs() {
    vectors("pairs");
}
#[test]
fn desktop_freshness_requires_processed_count_version_and_timestamp() {
    vectors("freshness");
}

#[test]
fn desktop_moves_use_stored_decisions_and_journal_fallback_without_inventing_fees() {
    vectors("moves");
}

#[test]
fn desktop_resolve_preserves_alias_precedence_focused_principal_and_queue_status() {
    vectors("resolve");
}

#[test]
fn desktop_relative_periods_use_midnight_and_alias_precedence() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    for (period, days) in [
        ("30-days", 29),
        ("3months", 92),
        ("6months", 183),
        ("1year", 365),
        ("4years", 365 * 4),
        ("4y", 365 * 4),
        ("5years", 365 * 5),
        ("10years", 365 * 10),
        ("15years", 365 * 15),
    ] {
        let page = execute(
            conn,
            &Scope {
                workspace_id: "w",
                profile_id: "p",
            },
            "ui.transactions.list",
            Some(&kassiber_envelope::dict([("period", s(period))])),
        )
        .unwrap();
        let expected: String = conn
            .query_row(
                "SELECT strftime('%Y-%m-%dT00:00:00Z','now',?)",
                [format!("-{days} days")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            get(get(&page, "filters").unwrap(), "since"),
            Some(&s(expected)),
            "{period}"
        );
    }
    let page = execute(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        "ui.transactions.list",
        Some(&kassiber_envelope::dict([
            ("since", s("2025-01-01")),
            ("start", Value::List(vec![])),
            ("until", s("2025-02-01")),
            ("end", Value::Bool(false)),
        ])),
    )
    .unwrap();
    assert_eq!(
        get(get(&page, "filters").unwrap(), "since"),
        Some(&s("2025-01-01T00:00:00Z"))
    );
}

fn execute(
    conn: &kassiber_store::rusqlite::Connection,
    scope: &Scope<'_>,
    kind: &str,
    args: Option<&Value>,
) -> Result<Value, kassiber_envelope::AppError> {
    desktop::execute(
        conn,
        scope,
        desktop::Projection::from_kind(kind).unwrap(),
        args,
        &|_, _| {
            Ok(kassiber_envelope::dict([
                ("reviewPairId", Value::Null),
                ("pairFingerprint", Value::Null),
            ]))
        },
    )
}

/// A reviewed same-asset move of 600,000 sat whose send paid a 420 sat
/// network fee, alone in the book so every total is the pair's.
fn reviewed_move(conn: &kassiber_store::rusqlite::Connection) {
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch(
        "DELETE FROM transaction_tags; DELETE FROM journal_quarantines;
         DELETE FROM transactions WHERE id NOT IN ('g','b');
         UPDATE transactions SET amount=600000000,fee=420000,fiat_rate=2 WHERE id='g';
         UPDATE transactions SET amount=600000000,fee=0 WHERE id='b';
         INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,occurred_at,created_at) VALUES('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','w','p','g','b','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,600000000,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,600000000,'main','main','onchain','onchain','BTC','BTC','internal_reviewed','eligible','test','2025','2025');
         UPDATE profiles SET last_processed_at='2025',last_processed_tx_count=2,journal_input_version=2,last_processed_input_version=2 WHERE id='p';",
    )
    .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_semantics_version=? WHERE id='p'",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
}

#[test]
fn monthly_volume_uses_exact_external_movements_and_extremes_use_absolute_amounts() {
    use kassiber_envelope::dict;
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch(
        "UPDATE transactions SET amount=9007199254740996 WHERE id='c';
        UPDATE transactions SET amount=0 WHERE id='g';
        UPDATE transactions SET asset='L-BTC' WHERE id='b';
        UPDATE transactions SET asset='USDT',amount=9007199254740997 WHERE id='e'",
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let data = desktop::dashboard(
        conn,
        &scope,
        &dict([("period", s("all")), ("monthlyBitcoin", Value::Bool(true))]),
        &[],
        &desktop::Zones {
            display: &|key| Ok(kassiber_pytext::zone::Zone::utc(key)),
            book: &|_| Ok(kassiber_pytext::zone::Zone::utc("UTC")),
        },
    )
    .unwrap();
    assert_eq!(get(&data, "bucketSize"), Some(&s("month")));
    let peak = get(get(&data, "summary").unwrap(), "peakMonth").unwrap();
    assert_eq!(get(peak, "month"), Some(&s("2025-02")));
    assert_eq!(
        get(peak, "volume_msat"),
        Some(&Value::Int(18014398509581992_i64.into()))
    );
    let data = execute(
        conn,
        &scope,
        "ui.transactions.extremes",
        Some(&dict([
            ("byMagnitude", Value::Bool(true)),
            ("limit", 1.into()),
        ])),
    )
    .unwrap();
    for (field, id, amount) in [("largest", "c", 9007199254740996_i64), ("smallest", "g", 3)] {
        let Some(Value::List(rows)) = get(&data, field) else {
            panic!()
        };
        assert_eq!(get(&rows[0], "id"), Some(&s(id)));
        assert_eq!(
            get(&rows[0], "movementMsat"),
            Some(&Value::Int(amount.into()))
        );
    }
}

#[test]
fn dashboard_separates_mempool_waits_without_clearing_review_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch("UPDATE journal_quarantines SET reason='pending_onchain_confirmation' WHERE transaction_id='c';
        UPDATE transactions SET confirmed_at=NULL,review_status=NULL WHERE id='c'").unwrap();
    let display = |key: &str| Ok(kassiber_pytext::zone::Zone::utc(key));
    let book_zone = |_: Option<&str>| {
        Ok::<_, kassiber_envelope::AppError>(kassiber_pytext::zone::Zone::utc("UTC"))
    };
    let dashboard = || {
        desktop::dashboard(
            conn,
            &Scope {
                workspace_id: "w",
                profile_id: "p",
            },
            &kassiber_envelope::dict([("period", s("all"))]),
            &[],
            &desktop::Zones {
                display: &display,
                book: &book_zone,
            },
        )
        .unwrap()
    };
    let first = dashboard();
    let before = get(&first, "summary").unwrap();
    assert_eq!(get(before, "awaitingConfirmation"), Some(&1.into()));
    conn.execute_batch("UPDATE transactions SET review_status='review' WHERE id='c'")
        .unwrap();
    let second = dashboard();
    let after = get(&second, "summary").unwrap();
    assert!(get(after, "awaitingConfirmation").is_none());
    assert_eq!(get(before, "review"), get(after, "review"));
}

#[test]
fn dashboard_transfer_volume_counts_the_amount_a_pair_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    let display = |key: &str| Ok(kassiber_pytext::zone::Zone::utc(key));
    let book_zone = |_: Option<&str>| {
        Ok::<_, kassiber_envelope::AppError>(kassiber_pytext::zone::Zone::utc("UTC"))
    };
    let snapshot = desktop::dashboard(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &kassiber_envelope::dict([("period", s("all"))]),
        &[],
        &desktop::Zones {
            display: &display,
            book: &book_zone,
        },
    )
    .unwrap();
    let summary = get(&snapshot, "summary").unwrap();
    let transfers = get(summary, "transfers").unwrap();
    assert_eq!(get(transfers, "count"), Some(&Value::Int(1.into())));
    // 600,000 sat moved, priced at the pair's display rate (the out leg's 2).
    assert_eq!(get(transfers, "btc"), Some(&Value::Float(0.006)));
    assert_eq!(get(transfers, "eur"), Some(&Value::Float(0.012)));
    for segment in ["incoming", "outgoing", "swaps"] {
        let stats = get(summary, segment).unwrap();
        assert_eq!(
            get(stats, "count"),
            Some(&Value::Int(0.into())),
            "{segment}"
        );
        assert_eq!(get(stats, "btc"), Some(&Value::Float(0.0)), "{segment}");
    }
    let Some(Value::List(buckets)) = get(&snapshot, "buckets") else {
        panic!("buckets")
    };
    let charted: f64 = buckets
        .iter()
        .map(|bucket| {
            match get(
                get(get(bucket, "stats").unwrap(), "transfers").unwrap(),
                "btc",
            ) {
                Some(Value::Float(n)) => *n,
                other => panic!("btc {other:?}"),
            }
        })
        .sum();
    assert_eq!(
        charted, 0.006,
        "the chart's transfer bars match the summary"
    );
}

#[test]
fn dashboard_transfer_volume_counts_every_receipt_of_a_split_send() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    // A send of 1,000,000 sat from Cold, 600,000 to Lightning and 400,000 to
    // Custom, each part a reviewed move of its own.
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch(
        "DELETE FROM transaction_tags; DELETE FROM journal_quarantines;
         DELETE FROM transactions WHERE id NOT IN ('g','b','e');
         UPDATE transactions SET amount=1000000000,fee=0,fiat_rate=2 WHERE id='g';
         UPDATE transactions SET amount=600000000,fee=0 WHERE id='b';
         UPDATE transactions SET amount=400000000,fee=0,occurred_at='2025-02-01T00:00:01Z' WHERE id='e';
         INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,occurred_at,created_at) VALUES
           ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','w','p','g','b','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,600000000,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',0,600000000,'main','main','onchain','onchain','BTC','BTC','internal_reviewed','eligible','test','2025','2025'),
           ('cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc','w','p','g','e','aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',600000000,1000000000,'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd',0,400000000,'main','main','onchain','onchain','BTC','BTC','internal_reviewed','eligible','test','2025','2025');
         UPDATE profiles SET last_processed_at='2025',last_processed_tx_count=3,journal_input_version=2,last_processed_input_version=2 WHERE id='p';",
    )
    .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_semantics_version=? WHERE id='p'",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
    let display = |key: &str| Ok(kassiber_pytext::zone::Zone::utc(key));
    let book_zone = |_: Option<&str>| {
        Ok::<_, kassiber_envelope::AppError>(kassiber_pytext::zone::Zone::utc("UTC"))
    };
    let transfers = |args: Value| {
        let snapshot = desktop::dashboard(
            conn,
            &Scope {
                workspace_id: "w",
                profile_id: "p",
            },
            &args,
            &[],
            &desktop::Zones {
                display: &display,
                book: &book_zone,
            },
        )
        .unwrap();
        get(get(&snapshot, "summary").unwrap(), "transfers")
            .unwrap()
            .clone()
    };
    // The whole book: one row per pair, both parts counted once.
    let all = transfers(kassiber_envelope::dict([("period", s("all"))]));
    assert_eq!(get(&all, "count"), Some(&Value::Int(2.into())));
    assert_eq!(get(&all, "btc"), Some(&Value::Float(0.01)));
    // Only the sending wallet: its one row still carries both parts.
    let sender = transfers(kassiber_envelope::dict([
        ("period", s("all")),
        ("wallet", s("Cold")),
    ]));
    assert_eq!(get(&sender, "count"), Some(&Value::Int(1.into())));
    assert_eq!(get(&sender, "btc"), Some(&Value::Float(0.01)));
    assert_eq!(get(&sender, "eur"), Some(&Value::Float(0.02)));
    // Only one receiving wallet: just its part.
    let receiver = transfers(kassiber_envelope::dict([
        ("period", s("all")),
        ("wallet", s("Lightning")),
    ]));
    assert_eq!(get(&receiver, "btc"), Some(&Value::Float(0.006)));
}

#[test]
fn lineage_rows_carry_prices_and_the_send_fee_only_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let item = |args: Value| {
        let snapshot = execute(conn, &scope, "ui.custody.lineage.snapshot", Some(&args)).unwrap();
        let Some(Value::List(items)) = get(&snapshot, "items") else {
            panic!("items")
        };
        items[0].clone()
    };
    // The assistant and the recorded sessions read the plain shape.
    let plain = item(kassiber_envelope::dict::<&str>([]));
    for key in ["fiat_currency", "fiat_value", "fee_msat", "fee_fiat_value"] {
        assert!(get(&plain, key).is_none(), "{key}");
    }
    // The desktop asks for the move's price and its send's network fee.
    let priced = item(kassiber_envelope::dict([("priced", Value::Bool(true))]));
    assert_eq!(get(&priced, "fee_msat"), Some(&s("420000")));
    // 420 sat and 600,000 sat at the send's price of 2 a coin.
    assert_eq!(
        get(&priced, "fee_fiat_value"),
        Some(&Value::Float(4.2e-6 * 2.0))
    );
    assert_eq!(get(&priced, "fiat_value"), Some(&Value::Float(0.006 * 2.0)));
    assert_eq!(
        execute(
            conn,
            &scope,
            "ui.custody.lineage.snapshot",
            Some(&kassiber_envelope::dict([("priced", s("yes"))]))
        )
        .unwrap_err()
        .code,
        "validation"
    );
}

/// A reviewed ETH -> BTC swap with both legs in the period renders as one
/// row from its last leg (the BTC receipt), sized by that leg's own quantity
/// and rate, never by the ETH leg's units.
#[test]
fn dashboard_cross_asset_swap_renders_the_shown_legs_quantity() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch(
        "DELETE FROM transaction_tags; DELETE FROM journal_quarantines;
         DELETE FROM transactions WHERE id NOT IN ('g','b');
         UPDATE transactions SET asset='ETH',amount=100000000000,fee=0,fiat_rate=3000 WHERE id='g';
         UPDATE transactions SET amount=5000000000,fee=0,fiat_rate=60000 WHERE id='b';
         INSERT INTO journal_custody_economic_relations(relation_id,workspace_id,profile_id,relation_kind,source_transaction_id,target_transaction_id,source_asset,target_asset,source_amount_msat,target_amount_msat,basis_state,occurred_at,created_at) VALUES('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','w','p','conversion','g','b','ETH','BTC',100000000000,5000000000,'eligible','2025','2025');
         UPDATE profiles SET last_processed_at='2025',last_processed_tx_count=2,journal_input_version=2,last_processed_input_version=2 WHERE id='p';",
    )
    .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_semantics_version=? WHERE id='p'",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
    let display = |key: &str| Ok(kassiber_pytext::zone::Zone::utc(key));
    let book_zone = |_: Option<&str>| {
        Ok::<_, kassiber_envelope::AppError>(kassiber_pytext::zone::Zone::utc("UTC"))
    };
    let snapshot = desktop::dashboard(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &kassiber_envelope::dict([("period", s("all"))]),
        &[],
        &desktop::Zones {
            display: &display,
            book: &book_zone,
        },
    )
    .unwrap();
    let swaps = get(get(&snapshot, "summary").unwrap(), "swaps").unwrap();
    assert_eq!(get(swaps, "count"), Some(&Value::Int(1.into())));
    // 0.05 BTC at the BTC leg's 60,000, not 1 ETH's units.
    assert_eq!(get(swaps, "btc"), Some(&Value::Float(0.05)));
    assert_eq!(get(swaps, "eur"), Some(&Value::Float(3000.0)));
}

fn timeline_read(
    conn: &kassiber_store::rusqlite::Connection,
    args: &Value,
) -> Result<Value, kassiber_envelope::AppError> {
    let before = (conn.total_changes(), conn.is_autocommit());
    let result = execute(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        "ui.transactions.list",
        Some(args),
    );
    assert_eq!((conn.total_changes(), conn.is_autocommit()), before);
    result
}

fn records<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    let Some(Value::List(list)) = get(v, k) else {
        panic!("missing {k}")
    };
    list
}

#[test]
fn timeline_windows_and_positions_use_full_utc_instants_even_across_years() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,occurred_at,created_at)
      VALUES ('z-first','w','p','ln','first','BTC','inbound',1000,'2026-12-31T23:00:01-01:00','2027'),
      ('y-tie','w','p','ln','tie','BTC','inbound',1000,'2027-01-01T00:00:01Z','2027'),
      ('b-later','w','p','ln','later','BTC','inbound',1000,'2027-01-01T00:00:01.000001Z','2027'),
      ('a-last','w','p','ln','last','BTC','inbound',1000,'2027-01-01T00:00:59Z','2027'),
      ('end','w','p','ln','end','BTC','inbound',1000,'2027-01-02T00:59:59.999999+01:00','2027');").unwrap();
    for (scale, slot) in [
        ("year", "2027"),
        ("month", "2027-01"),
        ("day", "2027-01-01"),
    ] {
        let mut opts = dict([("scale", s(scale))]);
        let mut args = dict([("timeline", opts.clone()), ("since", s("2027-01-01"))]);
        let overview = timeline_read(conn, &args).unwrap();
        let buckets = records(&overview, "buckets");
        assert_eq!(buckets.len(), 1);
        assert_eq!(get(&buckets[0], "slot"), Some(&s(slot)));
        assert_eq!(get(&buckets[0], "count"), Some(&Value::Int(5.into())));
        set(
            &mut opts,
            "snapshot",
            get(&overview, "snapshot").unwrap().clone(),
        );
        set(&mut opts, "slots", Value::List(vec![s(slot)]));
        set(&mut args, "timeline", opts.clone());
        let window = timeline_read(conn, &args).unwrap();
        assert_eq!(get(&records(&window, "cells")[0], "id"), Some(&s("y-tie")));
        set(&mut opts, "wallet", s("Lightning"));
        set(&mut args, "timeline", opts);
        let slice = timeline_read(conn, &args).unwrap();
        let ids = records(&slice, "events")
            .iter()
            .map(|row| get(row, "id").unwrap().clone())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["y-tie", "z-first", "b-later", "a-last", "end"].map(s));
        let first = records(&slice, "txs")
            .iter()
            .find(|r| get(r, "id") == Some(&s("z-first")))
            .unwrap();
        assert_eq!(get(first, "timelineAt"), Some(&s("2027-01-01T00:00:01Z")));
    }
}

#[test]
fn timeline_aggregates_all_filtered_dates_and_loads_only_requested_rows() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch("UPDATE transactions SET occurred_at='1970-01-01T00:00:00Z' WHERE id='a';
        UPDATE transactions SET occurred_at='2013-04-04T00:00:00Z' WHERE id='g';
        UPDATE journal_quarantines SET reason='missing_cost_basis' WHERE transaction_id='c';
        WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<10000)
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,occurred_at,created_at)
        SELECT 'row-'||i,'w','p','ln','finger-'||i,'BTC','inbound',1000,'2026-03-01T09:00:00Z','2026' FROM seq;").unwrap();
    let mut args = dict([("timeline", dict([("scale", s("year"))]))]);
    let summary = timeline_read(conn, &args).unwrap();
    assert!(records(&summary, "txs").is_empty());
    let buckets = records(&summary, "buckets");
    assert_eq!(buckets.len(), 4);
    assert_eq!(get(&buckets[0], "slot"), Some(&s("2013")));
    assert_eq!(get(&buckets[1], "gaps"), Some(&Value::Int(1.into())));
    assert_eq!(get(&buckets[2], "count"), Some(&Value::Int(10000.into())));
    assert_eq!(get(&buckets[3], "slot"), Some(&s("?")));
    let version = get(&summary, "snapshot").unwrap().clone();
    let mut options = dict([
        ("scale", s("year")),
        ("snapshot", version),
        ("slots", Value::List(vec![s("2013"), s("2026")])),
    ]);
    set(&mut args, "timeline", options.clone());
    let window = timeline_read(conn, &args).unwrap();
    assert_eq!(records(&window, "txs").len(), 2);
    assert_eq!(
        get(&records(&window, "cells")[1], "count"),
        Some(&Value::Int(10000.into()))
    );
    set(&mut options, "slots", Value::List(vec![s("2026")]));
    set(&mut options, "wallet", s("Lightning"));
    set(&mut options, "offset", Value::Int(9995.into()));
    set(&mut args, "timeline", options);
    let slice = timeline_read(conn, &args).unwrap();
    assert_eq!(records(&slice, "txs").len(), 5);
    assert_eq!(
        get(&records(&slice, "events")[0], "pos"),
        Some(&Value::Int(9995.into()))
    );
    set(&mut args, "wallet", s("Exchange"));
    assert!(timeline_read(conn, &args).is_err());
    set(&mut args, "timeline", dict([("scale", s("month"))]));
    let filtered = timeline_read(conn, &args).unwrap();
    assert_eq!(records(&filtered, "buckets").len(), 1);
    assert_eq!(
        get(&records(&filtered, "buckets")[0], "count"),
        Some(&Value::Int(1.into()))
    );
    conn.execute_batch("UPDATE transactions SET excluded=1 WHERE id='c'")
        .unwrap();
    assert_eq!(
        get(
            &records(&timeline_read(conn, &args).unwrap(), "buckets")[0],
            "gaps"
        ),
        Some(&Value::Int(0.into()))
    );
}

#[test]
fn timeline_counts_a_reviewed_move_once_across_periods_and_binds_its_cursor() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    let mut args = dict([
        ("timeline", dict([("scale", s("month"))])),
        ("limit", Value::Int(1.into())),
    ]);
    let summary = timeline_read(conn, &args).unwrap();
    assert_eq!(get(&summary, "hasMore"), Some(&Value::Bool(false)));
    let slot = get(&records(&summary, "buckets")[0], "slot")
        .unwrap()
        .clone();
    let opts = dict([
        ("scale", s("month")),
        ("slots", Value::List(vec![slot])),
        ("snapshot", get(&summary, "snapshot").unwrap().clone()),
    ]);
    set(&mut args, "timeline", opts);
    let first = timeline_read(conn, &args).unwrap();
    assert_eq!(get(&first, "hasMore"), Some(&Value::Bool(true)));
    set(
        &mut args,
        "cursor",
        get(&first, "nextCursor").unwrap().clone(),
    );
    let second = timeline_read(conn, &args).unwrap();
    assert_ne!(
        get(&records(&first, "cells")[0], "lane"),
        get(&records(&second, "cells")[0], "lane")
    );
    assert_eq!(
        get(&records(&first, "txs")[0], "id"),
        get(&records(&second, "txs")[0], "id")
    );
    conn.execute_batch("UPDATE profiles SET journal_input_version=3 WHERE id='p'")
        .unwrap();
    assert!(timeline_read(conn, &args).is_err());
}

#[test]
fn timeline_validates_window_bounds_even_inside_a_callers_read_transaction() {
    use kassiber_envelope::dict;
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let tx = conn.unchecked_transaction().unwrap();
    let query = |options| timeline_read(&tx, &dict([("timeline", options)]));
    let overview = query(dict([("scale", s("month"))])).unwrap();
    let snapshot = get(&overview, "snapshot").unwrap();
    let slot = get(&records(&overview, "buckets")[0], "slot").unwrap();
    for opts in [
        dict([("slots", Value::List(vec![slot.clone()]))]),
        dict([
            ("snapshot", snapshot.clone()),
            ("slots", Value::List(vec![s("2024-13")])),
        ]),
        dict([
            ("snapshot", snapshot.clone()),
            (
                "slots",
                Value::List((1..=21).map(|year| s(format!("20{year:02}-01"))).collect()),
            ),
        ]),
        dict([("wallet", s("Exchange"))]),
        dict([("offset", Value::Int(1.into()))]),
        dict([("scale", s("hour"))]),
        dict([("raw", Value::Bool(true))]),
    ] {
        assert_eq!(query(opts).unwrap_err().code, "validation");
    }
    tx.rollback().unwrap();
}

#[test]
fn a_coinos_spending_row_is_listed_under_the_rail_it_used() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(
        r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','W','2025');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','P','2025');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
            VALUES('wal','w','p','Spending','coinosv3','{}','2025');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,raw_json,created_at) VALUES
            ('a','w','p','wal','a','2025-01-03T00:00:00Z','inbound','BTC',1000,0,'{"source":"coinosv3_csv","rail":"ark"}','2025'),
            ('l','w','p','wal','l','2025-01-02T00:00:00Z','inbound','BTC',1000,0,'{"source":"coinosv3_csv","rail":"lightning"}','2025'),
            ('o','w','p','wal','o','2025-01-01T00:00:00Z','inbound','BTC',1000,0,'{"source":"coinosv3_csv","rail":"onchain"}','2025');"#,
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    for (method, id) in [("Ark", "a"), ("Lightning", "l"), ("On-chain", "o")] {
        let args = kassiber_envelope::dict([("payment_method", s(method))]);
        let page = execute(conn, &scope, "ui.transactions.list", Some(&args)).unwrap();
        let Some(Value::List(txs)) = get(&page, "txs") else {
            panic!("missing rows")
        };
        assert_eq!(txs.len(), 1, "{method}");
        assert_eq!(get(&txs[0], "id"), Some(&s(id)));
        assert_eq!(get(&txs[0], "paymentMethod"), Some(&s(method)));
    }
}

/// Core Lightning stores a channel id or the paid node's key as the
/// counterparty and a payment's state as its description: neither names
/// anyone, what the invoice was for does.
#[test]
fn a_core_lightning_row_is_titled_by_its_invoice_and_never_by_a_key() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    let (channel, node) = ("a1".repeat(32), format!("03{}", "b2".repeat(32)));
    conn.execute_batch(&format!(
        r#"INSERT INTO workspaces(id,label,created_at) VALUES('w','W','2025');
        INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','P','2025');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
            VALUES('wal','w','p','Node','coreln','{{}}','2025');
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,description,counterparty,raw_json,created_at) VALUES
            ('1','w','p','wal','1','2025-01-05T00:00:00Z','inbound','BTC',1000,0,'cln_invoice','Lunch, table 4','{channel}','{{}}','2025'),
            ('2','w','p','wal','2','2025-01-04T00:00:00Z','inbound','BTC',1000,0,'cln_invoice','paid','{channel}','{{}}','2025'),
            ('3','w','p','wal','3','2025-01-03T00:00:00Z','outbound','BTC',1000,0,'cln_pay','complete','{node}','{{}}','2025'),
            ('4','w','p','wal','4','2025-01-02T00:00:00Z','outbound','BTC',1000,0,'cln_pay','complete','Bakery','{{}}','2025'),
            ('5','w','p','wal','5','2025-01-01T00:00:00Z','inbound','BTC',1000,0,'deposit','complete','{channel}','{{}}','2025');"#
    ))
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let page = execute(conn, &scope, "ui.transactions.list", None).unwrap();
    let Some(Value::List(txs)) = get(&page, "txs") else {
        panic!("missing rows")
    };
    let titles: Vec<_> = txs.iter().map(|tx| get(tx, "counter").cloned()).collect();
    let expected = [
        "Lunch, table 4",
        "Core Lightning invoice",
        "Core Lightning payment",
        "Bakery",
        channel.as_str(),
    ];
    assert_eq!(titles, expected.map(|title| Some(s(title))));
}
