use kassiber_envelope::{dict, get, s, set};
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
        if group == "extremes" {
            // The archive ranks signed *display* amounts. Keep checking both
            // ends of that column with its original rows and filters. Check
            // the new observation ranking against the CLI separately below.
            let filters = get(&expected, "filters").unwrap();
            let scope = Scope {
                workspace_id: "w",
                profile_id: "p",
            };
            for (key, order) in [("largest", "desc"), ("smallest", "asc")] {
                let mut args = get(&case, "args").unwrap().clone();
                set(&mut args, "sort", s("amount"));
                set(&mut args, "order", s(order));
                set(&mut args, "limit", get(filters, "limit").unwrap().clone());
                let signed = execute(conn, &scope, "ui.transactions.list", Some(&args)).unwrap();
                assert_eq!(get(&signed, "txs"), get(&expected, key));
            }
            if get(filters, "wallet") == Some(&s("Cold")) {
                // This fixture contains both Cold and cold. The legacy list
                // shows both. The observation APIs require a unique wallet.
                let error = get(&actual, "error").unwrap();
                assert_eq!(get(error, "code"), Some(&s("validation")));
                assert_eq!(
                    get(error, "message"),
                    Some(&s("Wallet label 'Cold' is ambiguous"))
                );
            } else {
                for key in [
                    "limit",
                    "direction",
                    "asset",
                    "wallet",
                    "since",
                    "sort",
                    "scope",
                ] {
                    assert_eq!(
                        get(get(&actual, "filters").unwrap(), key),
                        get(filters, key)
                    );
                }
            }
            conn.execute_batch("ROLLBACK TO vector; RELEASE vector")
                .unwrap();
            continue;
        }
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
fn field_search_applies_before_ranking_totals_and_pagination() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    conn.execute_batch(
        "UPDATE transactions SET description='MÖBEL Invoice 2%' WHERE id IN ('c','g','foreign');
         UPDATE transactions SET note='MÖBEL Invoice 2%' WHERE id='a';
         UPDATE transactions SET counterparty='MÖBEL Invoice 2%' WHERE id='b';",
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let search = |args: &Value| execute(conn, &scope, "ui.transactions.search", Some(args));
    let mut args = dict([
        ("query", s("invoice möbel 2%")),
        ("query_field", s("description")),
        ("limit", Value::from(1)),
        ("view", s("observations")),
        ("sort", s("amount")),
    ]);
    let page = search(&args).unwrap();
    assert_eq!(get(&page, "total"), Some(&Value::from(2)));
    assert_eq!(get(&page, "firstTied"), Some(&Value::Bool(true)));
    assert_eq!(
        get(get(&page, "filters").unwrap(), "queryField"),
        Some(&s("description"))
    );
    let cursor = get(&page, "nextCursor").unwrap().clone();
    assert_ne!(cursor, Value::Null);
    let mut next = args.clone();
    set(&mut next, "cursor", cursor);
    assert!(search(&next).is_ok());
    set(&mut next, "query_field", s("note"));
    assert!(search(&next).is_err());
    set(&mut args, "view", s("summary"));
    let totals = search(&args).unwrap();
    assert_eq!(
        get(&records(&totals, "groups")[0], "principal"),
        Some(&s("0.00000200002"))
    );
    set(&mut args, "view", s("count"));
    set(&mut args, "query", s("3%"));
    assert_eq!(get(&search(&args).unwrap(), "total"), Some(&Value::from(0)));
    set(&mut args, "view", s("observations"));
    set(&mut args, "query", s("Invoice"));
    for (field, id) in [("note", "a"), ("counterparty", "b")] {
        set(&mut args, "query_field", s(field));
        let result = search(&args).unwrap();
        assert_eq!(get(&result, "total"), Some(&Value::from(1)));
        assert_eq!(get(&records(&result, "txs")[0], "id"), Some(&s(id)));
        // A rank guard replays the same query through the list projection.
        let replay = execute(conn, &scope, "ui.transactions.list", Some(&args)).unwrap();
        assert_eq!(get(&replay, "txs"), get(&result, "txs"));
    }
    for query in ["", " ", &"x".repeat(161)] {
        set(&mut args, "query", s(query));
        assert!(search(&args).is_err());
    }
    set(&mut args, "query", s("Invoice"));
    set(&mut args, "query_field", s("id"));
    assert!(search(&args).is_err());
    let missing = dict([("query_field", s("note"))]);
    assert!(execute(conn, &scope, "ui.transactions.list", Some(&missing)).is_err());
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
fn principal_rank_matches_cli_before_limit_including_ties_and_fee_only_rows() {
    use kassiber_transactions::listing;
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    for (amount, tied) in [(9007199254740996_i64, false), (9007199254740995, true)] {
        conn.execute(
            "UPDATE transactions SET amount=?, fee=1000, amount_includes_fee=1 WHERE id='c'",
            [amount + 1000],
        )
        .unwrap();
        conn.execute(
            "UPDATE transactions SET amount=9007199254740995 WHERE id='g'",
            [],
        )
        .unwrap();
        for direction in [None, Some("outbound"), Some("inbound")] {
            for limit in [1_i64, 3, 7] {
                let mut args = dict([("limit", Value::from(limit))]);
                if let Some(dir) = direction {
                    set(&mut args, "direction", s(dir));
                }
                let result =
                    execute(conn, &scope, "ui.transactions.extremes", Some(&args)).unwrap();
                for (key, order) in [("largest", "desc"), ("smallest", "asc")] {
                    let cli = listing::list(
                        conn,
                        &scope,
                        &listing::Options {
                            limit: Some(limit),
                            direction: direction.map(String::from),
                            sort: Some("amount".into()),
                            order: Some(order.into()),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                    let txs = records(&result, key);
                    assert_eq!(txs.len(), records(&cli, "records").len());
                    for (row, reference) in txs.iter().zip(records(&cli, "records")) {
                        assert_eq!(get(row, "id"), get(reference, "id"));
                        assert_eq!(get(row, "principalMsat"), get(reference, "amount_msat"));
                    }
                }
                if direction == Some("outbound") {
                    assert_eq!(get(&result, "largestTied"), Some(&Value::Bool(tied)));
                    assert_eq!(
                        get(&records(&result, "smallest")[0], "principal"),
                        Some(&s("0"))
                    );
                    assert_eq!(
                        get(&records(&result, "largest")[0], "principal"),
                        Some(&s(if tied {
                            "90071.99254740995"
                        } else {
                            "90071.99254740996"
                        }))
                    );
                }
            }
        }
    }
}

#[test]
fn observation_views_distinguish_no_book_from_an_empty_book() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "",
    };
    for kind in ["ui.transactions.list", "ui.transactions.search"] {
        let page = execute(conn, &scope, kind, None).unwrap();
        assert_eq!(get(&page, "txs"), Some(&Value::List(vec![])));
        for view in ["count", "summary", "observations"] {
            let args = dict([("view", s(view))]);
            let err = execute(conn, &scope, kind, Some(&args)).unwrap_err();
            assert_eq!(err.code, "validation");
        }
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
         VALUES('p','w','Empty','EUR','at','2025');",
    )
    .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let args = dict([("view", s("count"))]);
    let count = execute(conn, &scope, "ui.transactions.list", Some(&args)).unwrap();
    assert_eq!(get(&count, "total"), Some(&Value::from(0)));
}

#[test]
fn observation_views_count_all_filtered_legs_and_never_sum_different_assets() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let mut args = dict([
        ("limit", Value::from(1)),
        ("view", s("count")),
        ("direction", s("outbound")),
    ]);
    let read = |args: &Value| execute(conn, &scope, "ui.transactions.list", Some(args)).unwrap();
    let count = read(&args);
    assert_eq!(get(&count, "total"), Some(&Value::from(3)));
    assert_eq!(get(&count, "txs"), None);
    set(&mut args, "view", s("summary"));
    let summary = read(&args);
    let groups = records(&summary, "groups");
    assert_eq!(groups.len(), 2);
    assert_eq!(get(&groups[0], "principal"), Some(&s("0.00000200002")));
    assert_eq!(get(&groups[0], "walletDelta"), Some(&s("-0.00000200006")));
    let cli = kassiber_transactions::listing::list(
        conn,
        &scope,
        &kassiber_transactions::listing::Options {
            view: Some("summary".into()),
            limit: Some(1),
            direction: Some("outbound".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(get(&cli, "groups"), get(&summary, "groups"));
    assert_eq!(get(&cli, "total"), get(&count, "total"));
    assert!(get(&cli, "records").is_none());
    set(&mut args, "group_by", s("wallet"));
    assert_eq!(records(&read(&args), "groups").len(), 3);
    conn.execute(
        "UPDATE profiles SET last_processed_at='2025',
         last_processed_tx_count=(SELECT count(*) FROM transactions WHERE profile_id='p' AND excluded=0),
         journal_input_version=2,last_processed_input_version=2 WHERE id='p'",
        [],
    ).unwrap();
    conn.execute(
        "UPDATE profiles SET journal_semantics_version=? WHERE id='p'",
        [kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION],
    )
    .unwrap();
    set(&mut args, "flow", s("payments"));
    assert_eq!(get(&read(&args), "total"), Some(&Value::from(2)));
    set(&mut args, "kind", s("withdrawal"));
    assert_eq!(get(&read(&args), "total"), Some(&Value::from(1)));
    set(&mut args, "group_by", s("year"));
    assert_eq!(
        get(&records(&read(&args), "groups")[0], "year"),
        Some(&s("2025"))
    );
    // The following date edit invalidates journal classifications.
    set(&mut args, "flow", Value::Null);
    conn.execute(
        "UPDATE transactions SET occurred_at='1970-01-01T00:00:00Z' WHERE direction='outbound'",
        [],
    )
    .unwrap();
    assert_eq!(
        get(&records(&read(&args), "groups")[0], "year"),
        Some(&s("?"))
    );
    let ranked = execute(
        conn,
        &scope,
        "ui.transactions.extremes",
        Some(&dict([("direction", s("outbound"))])),
    )
    .unwrap();
    let first = &records(&ranked, "largest")[0];
    assert_eq!(get(first, "timeUnknown"), Some(&Value::Bool(true)));
    assert_eq!(get(first, "occurredAt"), Some(&s("1970-01-01T00:00:00Z")));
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
fn desktop_resolve_names_the_priced_quantity_only_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let id: String = conn
        .query_row("SELECT min(id) FROM transactions", [], |r| r.get(0))
        .unwrap();
    let priced = |ask: bool, key: &str| {
        let mut args = vec![("query", s(id.as_str()))];
        if ask {
            args.push(("include_priced_amount", Value::Bool(true)));
        }
        let scope = Scope {
            workspace_id: "w",
            profile_id: "p",
        };
        let args = kassiber_envelope::dict(args);
        let reply = execute(conn, &scope, "ui.transactions.resolve", Some(&args)).unwrap();
        get(get(&reply, "transaction").unwrap(), key).cloned()
    };
    for (amount, fee, included, sat) in [
        (1_010_000, 10_000, 1, 1_000),
        (1_000_000, 10_000, 0, 1_000),
        (1_010_000, 0, 1, 1_010),
        (0, 10_000, 0, 10),
    ] {
        conn.execute(
            "UPDATE transactions SET direction='outbound',amount=?,fee=?,amount_includes_fee=? WHERE id=?",
            kassiber_store::rusqlite::params![amount, fee, included, id],
        )
        .unwrap();
        assert_eq!(
            priced(true, "pricedAmountSat"),
            Some(Value::Int(sat.into()))
        );
        assert_eq!(priced(false, "pricedAmountSat"), None);
        let payment = if included == 1 { amount - fee } else { amount };
        assert_eq!(priced(true, "paymentMsat"), Some(s(payment.to_string())));
        assert_eq!(priced(false, "paymentMsat"), None);
    }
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

fn dashboard(conn: &kassiber_store::rusqlite::Connection) -> Value {
    suggested(conn, &[])
}

fn suggested(conn: &kassiber_store::rusqlite::Connection, candidates: &[Value]) -> Value {
    let display = |key: &str| Ok(kassiber_pytext::zone::Zone::utc(key));
    let book_zone = |_: Option<&str>| {
        Ok::<_, kassiber_envelope::AppError>(kassiber_pytext::zone::Zone::utc("UTC"))
    };
    desktop::dashboard(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &kassiber_envelope::dict([("period", s("all"))]),
        candidates,
        &desktop::Zones {
            display: &display,
            book: &book_zone,
        },
    )
    .unwrap()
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
fn stale_journals_cannot_turn_a_reviewed_move_into_the_largest_payment() {
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let rank = |args: &Value| execute(conn, &scope, "ui.transactions.extremes", Some(args));
    let raw = dict([("which", s("largest")), ("limit", Value::from(1))]);
    let mut payments = raw.clone();
    set(&mut payments, "flow", s("payments"));
    assert!(records(&rank(&payments).unwrap(), "largest").is_empty());
    conn.execute(
        "UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'",
        [],
    )
    .unwrap();
    assert_eq!(rank(&payments).unwrap_err().code, "journals_stale");
    assert_eq!(records(&rank(&raw).unwrap(), "largest").len(), 1);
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
    let snapshot = dashboard(conn);
    let swaps = get(get(&snapshot, "summary").unwrap(), "swaps").unwrap();
    assert_eq!(get(swaps, "count"), Some(&Value::Int(1.into())));
    // 0.05 BTC at the BTC leg's 60,000, not 1 ETH's units.
    assert_eq!(get(swaps, "btc"), Some(&Value::Float(0.05)));
    assert_eq!(get(swaps, "eur"), Some(&Value::Float(3000.0)));
    // The same swap shown by its ETH leg moved the same bitcoin, and a plain
    // receipt of another coin is no bitcoin at all.
    conn.execute_batch(
        "UPDATE transactions SET occurred_at='2024-01-01T00:00:00Z' WHERE id='b';
         UPDATE transactions SET occurred_at='2025-01-01T00:00:00Z' WHERE id='g';",
    )
    .unwrap();
    let shown = dashboard(conn);
    let swaps = get(get(&shown, "summary").unwrap(), "swaps").unwrap();
    assert_eq!(get(swaps, "btc"), Some(&Value::Float(0.05)));
    conn.execute_batch("DELETE FROM journal_custody_economic_relations")
        .unwrap();
    let alone = dashboard(conn);
    let summary = get(&alone, "summary").unwrap();
    let total: f64 = ["incoming", "outgoing"]
        .iter()
        .map(|key| match get(get(summary, key).unwrap(), "btc") {
            Some(Value::Float(n)) => *n,
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(total, 0.05, "{summary:?}");
    // Liquid bitcoin is bitcoin, however the book spells it.
    conn.execute_batch("UPDATE transactions SET asset='L-BTC' WHERE id='b'")
        .unwrap();
    let liquid = dashboard(conn);
    assert_eq!(
        get(&liquid, "summary").unwrap(),
        summary,
        "the same totals for L-BTC"
    );
    // A swap Kassiber only suggests counts its bitcoin side as well.
    let candidate = |input: &str, output: &str| {
        kassiber_envelope::dict([
            ("in_id", s(input)),
            ("out_id", s(output)),
            ("candidate_type", s("swap")),
        ])
    };
    conn.execute_batch(
        "UPDATE transactions SET asset='BTC',amount=5000000000 WHERE id='g';
         UPDATE transactions SET asset='ETH',amount=100000000000 WHERE id='b';",
    )
    .unwrap();
    let view = suggested(conn, &[candidate("b", "g")]);
    let swaps = get(get(&view, "summary").unwrap(), "swaps").unwrap();
    assert_eq!(get(swaps, "count"), Some(&Value::Int(1.into())));
    assert_eq!(get(swaps, "btc"), Some(&Value::Float(0.05)));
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
        if scale != "day" {
            let summary = timeline_read(
                conn,
                &dict([
                    ("view", s("summary")),
                    ("group_by", s(scale)),
                    ("since", s("2027-01-01")),
                ]),
            )
            .unwrap();
            let groups = records(&summary, "groups");
            assert_eq!(groups.len(), 1);
            assert_eq!(get(&groups[0], scale), Some(&s(slot)));
            assert_eq!(get(&groups[0], "count"), Some(&Value::from(5)));
        }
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
    conn.execute_batch(
        "INSERT INTO loan_legs(id,workspace_id,profile_id,transaction_id,role,created_at)
        VALUES ('test-return','w','p','row-999','collateral_release','2026')",
    )
    .unwrap();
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
    assert!(get(&records(&window, "cells")[1], "collateral").is_none());
    let mut marked = options.clone();
    set(&mut marked, "collateral", Value::Bool(true));
    set(&mut args, "timeline", marked);
    let marked = timeline_read(conn, &args).unwrap();
    assert_eq!(get(&marked, "txs"), get(&window, "txs"));
    let cell = &records(&marked, "cells")[1];
    assert_ne!(get(cell, "id"), Some(&s("row-999")));
    assert_eq!(records(cell, "collateral"), &[s("row-999")]);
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

#[test]
fn questions_are_unexplained_payments_and_an_answer_keeps_the_last_links() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    conn.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind) VALUES
        ('open-in','w','p','cold','q1','BTC','inbound',5000,0,'2026-05-01T10:00:00Z','2026','deposit'),
        ('open-out','w','p','cold','q2','BTC','outbound',4000,1,'2026-05-02T10:00:00Z','2026','withdrawal'),
        ('fee','w','p','cold','q3','BTC','outbound',0,9,'2026-05-03T10:00:00Z','2026','withdrawal'),
        ('invoice','w','p','cold','q4','BTC','inbound',5000,0,'2026-05-04T10:00:00Z','2026','lnd_invoice'),
        ('noted','w','p','cold','q5','BTC','inbound',5000,0,'2026-05-05T10:00:00Z','2026','deposit'),
        ('named','w','p','cold','q6','BTC','inbound',5000,0,'2026-05-06T10:00:00Z','2026','deposit'),
        ('tagged','w','p','cold','q7','BTC','inbound',5000,0,'2026-05-07T10:00:00Z','2026','deposit'),
        ('booked','w','p','cold','q8','BTC','inbound',5000,0,'2026-05-08T10:00:00Z','2026','deposit'),
        ('dropped','w','p','cold','q9','BTC','inbound',5000,0,'2026-05-09T10:00:00Z','2026','deposit'),
        ('held','w','p','cold','q10','BTC','inbound',5000,0,'2026-05-10T10:00:00Z','2026','deposit'),
        ('synced','w','p','cold','q11','BTC','inbound',5000,0,'2026-05-11T10:00:00Z','2026','deposit');
      UPDATE transactions SET note='rent' WHERE id='noted';
      UPDATE transactions SET counterparty='Shop' WHERE id='named';
      UPDATE transactions SET kind_override='income' WHERE id='booked';
      UPDATE transactions SET excluded=1 WHERE id='dropped';
      UPDATE transactions SET description='Synced from electrum' WHERE id='synced';
      INSERT INTO tags(id,workspace_id,profile_id,code,label,created_at) VALUES('q-tag','w','p','qt','Trip','2026');
      INSERT INTO transaction_tags(transaction_id,tag_id) VALUES('tagged','q-tag');
      INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,created_at) VALUES('held','w','p','missing_price','2026');
      UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    let base = dict([("since", s("2026-01-01")), ("questions", Value::Bool(true))]);
    let asked = |list: &Value| {
        let mut ids = records(list, "txs")
            .iter()
            .filter(|row| get(row, "question") == Some(&Value::Bool(true)))
            .map(py_id)
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    let pairs = |list: &Value| {
        records(list, "txs")
            .iter()
            .filter(|row| get(row, "pair").is_some())
            .count()
    };
    let list = timeline_read(conn, &base).unwrap();
    assert_eq!(asked(&list), ["open-in", "open-out", "synced"]);
    // The ordinary list keeps its recorded shape.
    let plain = timeline_read(conn, &dict([("since", s("2026-01-01"))])).unwrap();
    assert!(asked(&plain).is_empty());

    let everything = dict([("questions", Value::Bool(true))]);
    let linked = pairs(&timeline_read(conn, &everything).unwrap());
    assert!(linked > 0);
    // A real run stamps its entries; a real answer clears the run's own marks.
    conn.execute_batch("INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,occurred_at,entry_type,asset,quantity,created_at) VALUES('je','w','p','b','ln','2025-02-01','acquisition','BTC',1,'2026-06-01')").unwrap();
    kassiber_transactions::metadata::execute(
        conn,
        &Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &kassiber_transactions::metadata::Command::Update(Box::new(
            kassiber_transactions::metadata::GroupedUpdate {
                transaction: "open-in".into(),
                source: "gui".into(),
                kind: Some(s("buy")),
                ..Default::default()
            },
        )),
    )
    .unwrap();
    // A reviewed answer stamps its own edit in the second of the run.
    conn.execute_batch("INSERT INTO transaction_edit_events(id,workspace_id,profile_id,transaction_id,source,changed_at) VALUES('same','w','p','booked','gui','2026-06-01')").unwrap();
    let edited = timeline_read(conn, &everything).unwrap();
    assert_eq!(asked(&edited), ["open-out", "synced"]);
    assert_eq!(pairs(&edited), linked);
    assert_eq!(
        pairs(&timeline_read(conn, &dict([("limit", Value::Int(100.into()))])).unwrap()),
        0
    );

    let mut args = base.clone();
    set(&mut args, "timeline", dict([("scale", s("year"))]));
    let summary = timeline_read(conn, &args).unwrap();
    let bucket = &records(&summary, "buckets")[0];
    assert_eq!(get(bucket, "questions"), Some(&Value::Int(2.into())));
    let opts = dict([
        ("scale", s("year")),
        ("slots", Value::List(vec![s("2026")])),
        ("snapshot", get(&summary, "snapshot").unwrap().clone()),
        ("wallet", s("Cold")),
    ]);
    set(&mut args, "timeline", opts);
    let slice = timeline_read(conn, &args).unwrap();
    assert_eq!(asked(&slice), ["open-out", "synced"]);
    let events = records(&slice, "events");
    let at = |id: &str| events.iter().position(|e| py_id(e) == id).unwrap();
    assert_eq!(
        get(&events[at("open-out")], "nextQuestion"),
        Some(&Value::Int((at("synced") as i64).into()))
    );

    // A run that changed nothing keeps the old date of its entries. Edits it
    // included must neither hide later ones nor excuse a removed link.
    let again = |after: i64| {
        conn.execute_batch(&format!(
            "UPDATE profiles SET last_processed_input_version=journal_input_version WHERE id='p';
            UPDATE profiles SET journal_input_version=journal_input_version+{after} WHERE id='p'"
        ))
        .unwrap();
        !asked(&timeline_read(conn, &everything).unwrap()).is_empty()
    };
    assert!(!again(1) && !again(2));
    assert!(again(0));
    let edit = |id: &str, change: kassiber_transactions::metadata::GroupedUpdate| {
        kassiber_transactions::metadata::execute(
            conn,
            &Scope {
                workspace_id: "w",
                profile_id: "p",
            },
            &kassiber_transactions::metadata::Command::Update(Box::new(
                kassiber_transactions::metadata::GroupedUpdate {
                    transaction: id.into(),
                    source: "gui".into(),
                    ..change
                },
            )),
        )
        .unwrap();
    };
    let noted = |text: &str| kassiber_transactions::metadata::GroupedUpdate {
        note: Some(s(text)),
        ..Default::default()
    };
    let kind = |kind: &str| kassiber_transactions::metadata::GroupedUpdate {
        kind: Some(s(kind)),
        ..Default::default()
    };
    let asks = || !asked(&timeline_read(conn, &everything).unwrap()).is_empty();
    edit("open-in", noted("first"));
    edit("open-in", noted("second"));
    assert!(asks());
    // A linked payment can keep its link with a note, but not as a sale.
    edit("g", noted("moved"));
    assert!(asks());
    edit("g", kind("sell"));
    assert!(!asks());
    assert!(again(0));
    // Leaving a payment out can take the other end of a link with it.
    let excluded = kassiber_transactions::metadata::GroupedUpdate {
        excluded: Some(Value::Bool(true)),
        ..Default::default()
    };
    edit("open-in", excluded);
    assert!(!asks());
    assert!(again(0));
    // After an upgrade the stored links follow other rules until the next run.
    let version = kassiber_store::semantics::JOURNAL_CALCULATION_SEMANTICS_VERSION;
    let built = |by: i64| {
        conn.execute_batch(&format!("UPDATE profiles SET required_journal_semantics_version={version},journal_semantics_version={by} WHERE id='p'")).unwrap();
        !asked(&timeline_read(conn, &everything).unwrap()).is_empty()
    };
    assert!(!built(version - 1) && built(version) && built(0));

    // New observations make the stored links incomplete: ask nothing.
    conn.execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p';
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,occurred_at,created_at,kind)
        VALUES('new','w','p','cold','q12','BTC','inbound',5000,'2026-06-02','2026-06-02','deposit')").unwrap();
    assert!(asked(&timeline_read(conn, &base).unwrap()).is_empty());
}

fn py_id(row: &Value) -> String {
    kassiber_envelope::py_str(get(row, "id").unwrap())
}

/// The other side of a row's match. Parts are joined in the order they arrived.
fn partner(row: &Value) -> Option<String> {
    let whole = get(row, "match")?;
    let sent = py_id(get(whole, "sent").unwrap());
    let received: Vec<_> = records(whole, "received").iter().map(py_id).collect();
    let id = py_id(row);
    assert!(sent == id || received.contains(&id));
    Some(if sent == id { received.join("+") } else { sent })
}

#[test]
fn a_match_needs_one_plausible_counterpart_on_both_sides() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    // Amounts in msat. Each case has its own month.
    conn.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind) VALUES
        ('sent','w','p','cold','m1','BTC','outbound',3400000000,10000000,'2026-01-12T16:45:00Z','2026','withdrawal'),
        ('got','w','p','ln','m2','BTC','inbound',3400000000,0,'2026-01-12T18:05:00+01:00','2026','deposit'),
        ('twice','w','p','cold','m3','BTC','outbound',500000000,0,'2026-02-01T10:00:00Z','2026','withdrawal'),
        ('one','w','p','ln','m4','BTC','inbound',500000000,0,'2026-02-01T11:00:00Z','2026','deposit'),
        ('two','w','p','exchange','m5','BTC','inbound',500000000,0,'2026-02-01T12:00:00Z','2026','deposit'),
        ('same','w','p','cold','m6','BTC','outbound',600000000,0,'2026-03-01T10:00:00Z','2026','withdrawal'),
        ('same-in','w','p','cold','m7','BTC','inbound',600000000,0,'2026-03-01T11:00:00Z','2026','deposit'),
        ('late','w','p','cold','m8','BTC','outbound',700000000,0,'2026-04-01T10:00:00Z','2026','withdrawal'),
        ('late-in','w','p','ln','m9','BTC','inbound',700000000,0,'2026-05-01T10:00:01Z','2026','deposit'),
        ('short','w','p','cold','m10','BTC','outbound',900000000,0,'2026-05-01T10:00:00Z','2026','withdrawal'),
        ('short-in','w','p','ln','m11','BTC','inbound',890000000,0,'2026-05-01T11:00:00Z','2026','deposit'),
        ('more','w','p','cold','m12','BTC','outbound',100000000,0,'2026-06-01T10:00:00Z','2026','withdrawal'),
        ('more-in','w','p','ln','m13','BTC','inbound',100000001,0,'2026-06-01T11:00:00Z','2026','deposit'),
        ('undated','w','p','cold','m14','BTC','outbound',110000000,0,'1970-01-01T00:00:00Z','2026','withdrawal'),
        ('undated-in','w','p','ln','m15','BTC','inbound',110000000,0,'1970-01-01T00:00:00Z','2026','deposit');
      UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    let base = dict([("questions", Value::Bool(true))]);
    let matched = |args: &Value| {
        records(&timeline_read(conn, args).unwrap(), "txs")
            .iter()
            .filter_map(|row| Some((py_id(row), partner(row)?)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let expected = [("got", "sent"), ("sent", "got")]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .into();
    assert_eq!(matched(&base), expected);
    // The other payment can lie outside the filter. So can a competing one.
    let mut narrow = base.clone();
    set(&mut narrow, "wallet", s("Cold"));
    assert_eq!(matched(&narrow).len(), 1);
    let mut args = base.clone();
    set(&mut args, "timeline", dict([("scale", s("month"))]));
    let summary = timeline_read(conn, &args).unwrap();
    let january = records(&summary, "buckets")
        .iter()
        .find(|b| get(b, "slot") == Some(&s("2026-01")))
        .unwrap();
    assert_eq!(get(january, "matches"), Some(&Value::Int(1.into())));
    assert_eq!(get(january, "questions"), Some(&Value::Int(0.into())));

    // Declining it once is enough, and both payments ask on their own again.
    conn.execute_batch("INSERT INTO journal_entries(id,workspace_id,profile_id,transaction_id,wallet_id,occurred_at,entry_type,asset,quantity,created_at) VALUES('je','w','p','b','ln','2025-02-01','acquisition','BTC',1,'2026-07-01');
        INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,created_at) VALUES('no','w','p','sent','got','2026-07-02');
        UPDATE profiles SET last_processed_at=NULL,last_processed_tx_count=0,journal_input_version=journal_input_version+1 WHERE id='p';").unwrap();
    assert!(matched(&base).is_empty());
    let list = timeline_read(conn, &base).unwrap();
    let asks = |id: &str| {
        records(&list, "txs")
            .iter()
            .any(|row| py_id(row) == id && get(row, "question") == Some(&Value::Bool(true)))
    };
    assert!(asks("sent") && asks("got"));
}

#[test]
fn a_late_arrival_is_matched_more_strictly_and_never_against_a_timely_one() {
    use kassiber_envelope::dict;
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    // Sats sent, its fee and sats received, and the hours in between.
    let cases = [
        // The recorded fee is known, so it is no difference, however large.
        ("fee", 100_000, 5_000, 100_000, 1, Some(false)),
        ("net", 100_000, 5_000, 95_000, 1, None),
        ("gross", 100_000, 5_000, 105_000, 1, Some(false)),
        ("above", 100_000, 5_000, 105_001, 1, None),
        ("early", 201_000, 0, 201_000, -2, Some(false)),
        ("tooearly", 202_000, 0, 202_000, -3, None),
        ("days", 303_000, 0, 303_000, 72, Some(false)),
        ("late", 404_000, 9_000, 404_000, 73, Some(true)),
        ("month", 505_000, 0, 505_000, 720, Some(true)),
        ("lost", 606_000, 0, 606_000, 721, None),
        // A late one may miss 1% and 2,500 sats at most.
        ("share", 50_000, 0, 49_500, 100, Some(true)),
        ("overshare", 60_000, 0, 59_399, 100, None),
        ("floor", 9_000_000, 0, 8_997_500, 100, Some(true)),
        ("overfloor", 8_000_000, 0, 7_997_499, 100, None),
    ];
    let add = |id: &str, wallet: &str, way: &str, sats: i64, fee: i64, hour: i64| {
        let kind = if way == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        };
        conn.execute_batch(&format!("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind)
            VALUES('{id}','w','p','{wallet}','{id}','BTC','{way}',{sats}*1000,{fee}*1000,strftime('%Y-%m-%dT%H:%M:%SZ','2010-01-01','{hour} hours'),'2026','{kind}')")).unwrap();
    };
    for (n, (id, sent, fee, got, hours, _)) in cases.iter().enumerate() {
        let start = n as i64 * 2_000;
        add(id, "cold", "outbound", *sent, *fee, start);
        add(&format!("{id}-in"), "ln", "inbound", *got, 0, start + hours);
    }
    // Two equal moves ten days apart: each arrival belongs to its own send.
    // The third send never arrived and must not claim the next one's receipt.
    for (n, id) in ["one", "two", "three", "four"].iter().enumerate() {
        let start = 100_000 + n as i64 * 240;
        add(id, "cold", "outbound", 700_000, 0, start);
        if *id != "three" {
            add(&format!("{id}-in"), "ln", "inbound", 700_000, 0, start + 1);
        }
    }
    // The same amount every other day still finds its own arrival.
    for n in 0..3 {
        add(
            &format!("dca{n}"),
            "exchange",
            "outbound",
            900_000,
            0,
            300_000 + n * 48,
        );
        add(
            &format!("dca{n}-in"),
            "ln",
            "inbound",
            900_000,
            0,
            300_003 + n * 48,
        );
    }
    // Two late arrivals fit, so neither is suggested.
    add("both", "cold", "outbound", 800_000, 0, 200_000);
    add("both-in", "ln", "inbound", 800_000, 0, 200_100);
    add("both-too", "exchange", "inbound", 800_000, 0, 200_200);
    conn.execute_batch("UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    let args = dict([
        ("questions", Value::Bool(true)),
        ("limit", Value::Int(500.into())),
    ]);
    let list = timeline_read(conn, &args).unwrap();
    let found: std::collections::BTreeMap<_, _> = records(&list, "txs")
        .iter()
        .filter_map(|row| {
            let whole = get(row, "match")?;
            // The fee is no loss, whether it was recorded or not.
            let lost = match partner(row)?.trim_end_matches("-in") {
                "share" => 500,
                "floor" => 2_500,
                _ if py_id(row).starts_with("share") => 500,
                _ if py_id(row).starts_with("floor") => 2_500,
                _ => 0,
            };
            assert_eq!(
                get(whole, "missingSat"),
                Some(&Value::Int(lost.into())),
                "{}",
                py_id(row)
            );
            let late = get(whole, "late") == Some(&Value::Bool(true));
            Some((py_id(row), (partner(row)?, late)))
        })
        .collect();
    let mut expected = std::collections::BTreeMap::new();
    let timely = ["one", "two", "four", "dca0", "dca1", "dca2"].map(|id| (id, false));
    let single = cases.iter().filter_map(|c| Some((c.0, c.5?)));
    for (id, late) in single.chain(timely) {
        let arrival = format!("{id}-in");
        expected.insert(id.to_owned(), (arrival.clone(), late));
        expected.insert(arrival, (id.to_owned(), late));
    }
    assert_eq!(found, expected);
}

#[test]
fn a_send_that_arrived_in_parts_is_one_match_when_they_add_up_exactly() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    // Each case has its own time: what was sent, the fee, whether the amount
    // includes it, the parts with the hours they took, and how many of them
    // make the match. The first one leaves in January 2010.
    type Case<'a> = (&'a str, i64, i64, bool, &'a [(i64, i64)], usize);
    let cases: [Case; 13] = [
        ("two", 500_000, 900, false, &[(300_000, 2), (200_000, 5)], 2),
        (
            "three",
            600_000,
            0,
            false,
            &[(100_000, 1), (150_000, 2), (350_000, 72)],
            3,
        ),
        // The parts of a gross amount add up to what is left after the fee.
        (
            "gross",
            501_000,
            1_000,
            true,
            &[(300_000, 1), (200_000, 2)],
            2,
        ),
        (
            "wrongnet",
            501_000,
            1_000,
            false,
            &[(300_000, 1), (200_000, 2)],
            0,
        ),
        // A sum can be close by chance.
        ("near", 500_000, 0, false, &[(300_000, 1), (199_999, 2)], 0),
        ("slow", 500_000, 0, false, &[(300_000, 1), (200_000, 73)], 0),
        (
            "before",
            500_000,
            0,
            false,
            &[(300_000, -3), (200_000, 1)],
            0,
        ),
        (
            "four",
            700_000,
            0,
            false,
            &[(100_000, 1), (110_000, 2), (120_000, 3), (370_000, 4)],
            0,
        ),
        // Two ways to add up, sharing a part or not.
        (
            "equal",
            400_000,
            0,
            false,
            &[(200_000, 1), (200_000, 2), (200_000, 3)],
            0,
        ),
        (
            "ways",
            500_000,
            0,
            false,
            &[(300_000, 1), (200_000, 2), (440_000, 3), (60_000, 4)],
            0,
        ),
        // An unrelated arrival does no harm. A whole one is the better match.
        (
            "beside",
            500_000,
            0,
            false,
            &[(300_000, 1), (200_000, 2), (77_000, 3)],
            2,
        ),
        (
            "whole",
            500_000,
            0,
            false,
            &[(500_000, 4), (300_000, 1), (200_000, 2)],
            1,
        ),
        ("same", 500_000, 0, false, &[(300_000, 1), (200_000, 2)], 0),
    ];
    let add = |id: &str, wallet: &str, way: &str, sats: i64, fee: i64, gross: bool, hour: i64| {
        let kind = if way == "inbound" {
            "deposit"
        } else {
            "withdrawal"
        };
        conn.execute_batch(&format!("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,amount_includes_fee,occurred_at,created_at,kind)
            VALUES('{id}','w','p','{wallet}','{id}','BTC','{way}',{sats}*1000,{fee}*1000,{gross},strftime('%Y-%m-%dT%H:%M:%SZ','2010-01-01','{hour} hours'),'2026','{kind}')")).unwrap();
    };
    let mut expected = std::collections::BTreeMap::new();
    for (n, (id, sent, fee, gross, parts, fit)) in cases.iter().enumerate() {
        let start = n as i64 * 2_000;
        add(id, "cold", "outbound", *sent, *fee, *gross, start);
        for (k, (sats, hours)) in parts.iter().enumerate() {
            // Parts can arrive in different wallets, but never where they left.
            let wallet = match (*id, k) {
                ("same", 0) => "cold",
                (_, 1) => "exchange",
                _ => "ln",
            };
            add(
                &format!("{id}{k}"),
                wallet,
                "inbound",
                *sats,
                0,
                false,
                start + hours,
            );
        }
        if *fit > 0 {
            let ids: Vec<_> = (0..*fit).map(|k| format!("{id}{k}")).collect();
            expected.insert(id.to_string(), ids.join("+"));
            expected.extend(ids.into_iter().map(|part| (part, id.to_string())));
        }
    }
    // Two sends that could both have used one arrival.
    let start = 100_000;
    add("rival-a", "cold", "outbound", 500_000, 0, false, start);
    add("rival-b", "cold", "outbound", 520_000, 0, false, start);
    for (id, sats) in [("r1", 300_000), ("r2", 200_000), ("r3", 220_000)] {
        add(id, "ln", "inbound", sats, 0, false, start + 1);
    }
    // Two arrivals fit the second send, so it is unsure and gets no match. It
    // could also have used a part of the first one.
    let start = 120_000;
    add("torn-a", "cold", "outbound", 500_000, 0, false, start);
    add("torn-b", "cold", "outbound", 520_000, 0, false, start);
    let arrivals = [300_000, 200_000, 220_000, 520_000, 520_000];
    for (n, sats) in arrivals.into_iter().enumerate() {
        add(&format!("t{n}"), "ln", "inbound", sats, 0, false, start + 1);
    }
    // Many small arrivals always add up to something.
    let start = 110_000;
    add("busy", "cold", "outbound", 500_000, 0, false, start);
    add("quiet", "cold", "outbound", 9_000, 0, false, start);
    for n in 0..70 {
        let sats = if n < 2 { 4_500 } else { 10_000 + n * 7 };
        add(&format!("b{n}"), "ln", "inbound", sats, 0, false, start + 1);
    }
    let count = |conn: &kassiber_store::rusqlite::Connection| {
        conn.execute_batch("UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    };
    count(conn);
    let args = dict([
        ("questions", Value::Bool(true)),
        ("limit", Value::Int(500.into())),
    ]);
    let found = || {
        let list = timeline_read(conn, &args).unwrap();
        records(&list, "txs")
            .iter()
            .filter_map(|row| Some((py_id(row), partner(row)?)))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(found(), expected);
    // One move is one question, counted where it left.
    let mut month = args.clone();
    set(&mut month, "timeline", dict([("scale", s("month"))]));
    let summary = timeline_read(conn, &month).unwrap();
    let january = records(&summary, "buckets")
        .iter()
        .find(|b| get(b, "slot") == Some(&s("2010-01")))
        .unwrap();
    assert_eq!(get(january, "matches"), Some(&Value::Int(1.into())));
    assert_eq!(get(january, "questions"), Some(&Value::Int(0.into())));
    // A part the owner declined cannot come back in another sum.
    conn.execute_batch("INSERT INTO transaction_pair_dismissals(id,workspace_id,profile_id,out_transaction_id,in_transaction_id,created_at) VALUES('no','w','p','two','two1','2026-07-02');").unwrap();
    assert!(!found().contains_key("two"));
}

#[test]
fn a_linked_payment_is_neither_a_match_nor_a_counterpart() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    // `near` is linked and would fit by itself. `far` is linked although its
    // arrival took two days, and `stray` would fit only that arrival.
    conn.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind) VALUES
        ('near','w','p','cold','l1','BTC','outbound',300000000,1000,'2026-01-10T10:00:00Z','2026','withdrawal'),
        ('near-in','w','p','ln','l2','BTC','inbound',300000000,0,'2026-01-10T10:00:00Z','2026','deposit'),
        ('far','w','p','cold','l3','BTC','outbound',800000000,1000,'2026-02-01T10:00:00Z','2026','withdrawal'),
        ('far-in','w','p','ln','l4','BTC','inbound',800000000,0,'2026-02-03T10:00:00Z','2026','deposit'),
        ('stray','w','p','cold','l5','BTC','outbound',800000000,0,'2026-02-03T09:00:00Z','2026','withdrawal');
      UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    for (id, out, input) in [("c", "near", "near-in"), ("d", "far", "far-in")] {
        conn.execute("INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,occurred_at,created_at)
            SELECT ?1,workspace_id,profile_id,?2,?3,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,occurred_at,created_at FROM journal_custody_decisions WHERE source_transaction_id='g'",
            [&id.repeat(64), out, input]).unwrap();
    }
    let mut args = dict([("questions", Value::Bool(true)), ("wallet", s("Cold"))]);
    let list = timeline_read(conn, &args).unwrap();
    assert!(records(&list, "txs")
        .iter()
        .all(|row| get(row, "match").is_none()));
    set(&mut args, "timeline", dict([("scale", s("year"))]));
    let summary = timeline_read(conn, &args).unwrap();
    // The overview names every wallet of the filter, for rows that stay put.
    let named = Value::List(vec![s("Cold")]);
    assert_eq!(get(&summary, "wallets"), Some(&named));
    let year = records(&summary, "buckets").last().unwrap();
    for (key, n) in [("matches", 0), ("questions", 1)] {
        assert_eq!(get(year, key), Some(&Value::Int(n.into())), "{key}");
    }
}

#[test]
fn matching_a_large_book_stays_quick() {
    use kassiber_envelope::dict;
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    // Half of them have a commercial link, as in a shop's book.
    conn.execute_batch("PRAGMA foreign_keys=OFF;
      WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<40000)
        INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind)
        SELECT 'n'||i,'w','p',CASE i%2 WHEN 0 THEN 'ln' ELSE 'cold' END,'n'||i,'BTC',CASE i%2 WHEN 0 THEN 'inbound' ELSE 'outbound' END,
          (((i+1)/2)%30+1)*100000000,0,strftime('%Y-%m-%dT%H:%M:%SZ',1600000000+i*3000,'unixepoch'),'2026',CASE i%2 WHEN 0 THEN 'deposit' ELSE 'withdrawal' END FROM seq;
      WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<20000)
        INSERT INTO commercial_links(id,workspace_id,profile_id,document_id,transaction_id,link_type,state,created_at,updated_at)
        SELECT 'c'||i,'w','p','doc','n'||i,'payment','reviewed','2026','2026' FROM seq;
      UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    let started = std::time::Instant::now();
    let summary = timeline_read(
        conn,
        &dict([
            ("questions", Value::Bool(true)),
            ("timeline", dict([("scale", s("year"))])),
        ]),
    )
    .unwrap();
    let elapsed = started.elapsed();
    let total: i64 = records(&summary, "buckets")
        .iter()
        .map(|b| {
            kassiber_envelope::py_str(get(b, "matches").unwrap())
                .parse::<i64>()
                .unwrap()
        })
        .sum();
    assert!((9_000..=10_000).contains(&total), "{total}");
    println!("matched {total} pairs in {elapsed:?}");
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
}

#[test]
fn an_exchange_payout_without_an_arrival_is_missing_not_just_unexplained() {
    use kassiber_envelope::{dict, set};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    reviewed_move(conn);
    conn.execute_batch("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,created_at,kind,description) VALUES
        ('gone','w','p','exchange','p1','BTC','outbound',500000000,0,'2026-01-10T10:00:00Z','2026','withdrawal','Kraken withdrawal'),
        ('landed','w','p','exchange','p2','BTC','outbound',700000000,0,'2026-02-10T10:00:00Z','2026','withdrawal','Kraken withdrawal'),
        ('arrival','w','p','cold','p3','BTC','inbound',700000000,0,'2026-02-10T11:00:00Z','2026','deposit',''),
        ('sold','w','p','exchange','p4','BTC','outbound',100000000,0,'2026-03-10T10:00:00Z','2026','sell',''),
        ('told','w','p','exchange','p5','BTC','outbound',100000000,0,'2026-04-10T10:00:00Z','2026','withdrawal',''),
        ('wallet','w','p','cold','p6','BTC','outbound',100000000,0,'2026-05-10T10:00:00Z','2026','withdrawal',''),
        ('old','w','p','exchange','p7','BTC','outbound',100000000,0,'2026-06-10T10:00:00Z','2026','withdrawal',''),
        ('older','w','p','cold','p8','BTC','outbound',100000000,0,'2026-07-10T10:00:00Z','2026','withdrawal','');
      UPDATE transactions SET note='Gift to a friend' WHERE id='told';
      UPDATE transactions SET at_regime_override='alt' WHERE id IN ('old','older');
      UPDATE profiles SET last_processed_tx_count=(SELECT COUNT(*) FROM transactions WHERE profile_id='p' AND excluded=0) WHERE id='p';").unwrap();
    let base = dict([("questions", Value::Bool(true))]);
    let list = timeline_read(conn, &base).unwrap();
    let flagged = |key: &str| {
        let mut ids: Vec<_> = records(&list, "txs")
            .iter()
            .filter(|row| get(row, key).is_some())
            .map(py_id)
            .collect();
        ids.sort();
        ids
    };
    // A matching arrival settles it, even past the importer's text.
    assert_eq!(flagged("match"), ["arrival", "landed"]);
    assert_eq!(flagged("missing"), ["gone", "landed"]);
    let mut args = base.clone();
    set(&mut args, "timeline", dict([("scale", s("year"))]));
    let summary = timeline_read(conn, &args).unwrap();
    let year = &records(&summary, "buckets")[1];
    for (key, n) in [("missing", 1), ("matches", 1), ("questions", 1)] {
        assert_eq!(get(year, key), Some(&Value::Int(n.into())), "{key}");
    }
    // Payments known to have come back are gaps too, while they still ask and
    // only where the filters select them.
    let known = Value::List(["wallet", "sold", "older"].map(s).into());
    let mut opts = dict([("scale", s("year")), ("detours", known)]);
    for (since, n) in [("2026-01-01", 2), ("2026-06-01", 0)] {
        let mut args = base.clone();
        set(&mut args, "since", s(since));
        set(&mut args, "timeline", opts.clone());
        let summary = timeline_read(conn, &args).unwrap();
        let year = &records(&summary, "buckets")[0];
        assert_eq!(get(year, "missing"), Some(&Value::Int(n.into())), "{since}");
        if n > 0 {
            assert_eq!(get(year, "questions"), Some(&Value::Int(1.into())));
            set(
                &mut opts,
                "snapshot",
                get(&summary, "snapshot").unwrap().clone(),
            );
            set(&mut opts, "slots", Value::List(vec![s("2026")]));
            set(&mut args, "timeline", opts.clone());
            let window = timeline_read(conn, &args).unwrap();
            let found = records(&window, "cells")
                .iter()
                .filter(|c| !matches!(get(c, "firstMissing"), None | Some(Value::Null)))
                .map(py_id)
                .collect::<Vec<_>>();
            assert_eq!(found, ["wallet", "gone"]);
            opts = dict([
                ("scale", s("year")),
                ("detours", get(&opts, "detours").unwrap().clone()),
            ]);
        }
    }
    let ids = ["gone", "sold", "wallet", "g", "old", "older"]
        .map(str::to_owned)
        .into();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let asking = desktop::asking(conn, &scope, &ids).unwrap();
    assert_eq!(asking["gone"], "missing");
    assert_eq!(asking["wallet"], "question");
    // A tax regime the owner chose is an answer too.
    let answered = ["old", "older"].map(|id| asking.get(id));
    assert_eq!(answered, [None, None], "{asking:?}");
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

fn largest_outbound(conn: &kassiber_store::rusqlite::Connection, scope: &Scope<'_>) -> Value {
    let criteria = dict([
        ("direction", s("outbound")),
        ("asset", s("BTC")),
        ("limit", Value::from(1)),
    ]);
    let rank = execute(conn, scope, "ui.transactions.extremes", Some(&criteria)).unwrap();
    let mut selection = records(&rank, "largest")[0].clone();
    let mut query = criteria.clone();
    set(&mut query, "order", s("desc"));
    set(&mut selection, "query", query);
    set(
        &mut selection,
        "inputVersion",
        get(&rank, "inputVersion").unwrap().clone(),
    );
    selection
}

#[test]
fn ranked_edit_rechecks_ties_revision_and_target_inside_the_write_lock() {
    use kassiber_transactions::metadata::{self, Command, GroupedUpdate};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    let pick = || largest_outbound(conn, &scope);
    let save = |selection: Value, id: &str| {
        metadata::execute(
            conn,
            &scope,
            &Command::RankedUpdate {
                update: Box::new(GroupedUpdate {
                    source: "ai_tool".into(),
                    transaction: id.into(),
                    note: Some(s("Equipment 42")),
                    ..Default::default()
                }),
                selection,
            },
        )
    };
    assert_eq!(save(pick(), "c").unwrap_err().code, "stale_plan");
    conn.execute("UPDATE transactions SET amount=2117324000 WHERE id='c'", [])
        .unwrap();
    let selected = pick();
    assert_eq!(save(selected.clone(), "g").unwrap_err().code, "stale_plan");
    conn.execute("UPDATE transactions SET amount=2117324001 WHERE id='g'", [])
        .unwrap();
    assert_eq!(save(selected.clone(), "c").unwrap_err().code, "stale_plan");
    conn.execute("UPDATE transactions SET amount=210001000 WHERE id='g'", [])
        .unwrap();
    conn.execute(
        "UPDATE profiles SET journal_input_version=journal_input_version+1 WHERE id='p'",
        [],
    )
    .unwrap();
    assert_eq!(save(selected, "c").unwrap_err().code, "stale_plan");
    let edits = || {
        conn.query_row("SELECT COUNT(*) FROM transaction_edit_events", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(edits(), 0);
    let result = save(pick(), "c").unwrap();
    assert_eq!(get(&result, "transaction_id"), Some(&s("c")));
    assert_eq!(get(&result, "note"), Some(&s("Equipment 42")));
    assert_eq!(edits(), 1);
    assert!(conn.is_autocommit());
}

#[test]
fn ranked_exclusion_swaps_held_and_original_rows_atomically() {
    use kassiber_transactions::metadata::{self, Command, GroupedUpdate};
    let tmp = tempfile::tempdir().unwrap();
    let book = Book::create(tmp.path(), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/desktop.sql"))
        .unwrap();
    let scope = Scope {
        workspace_id: "w",
        profile_id: "p",
    };
    conn.execute_batch(
        r#"UPDATE transactions SET amount=2117324000, excluded=1, review_status='review'
           WHERE id='c';
           INSERT INTO settings(key,value) VALUES('import.holds.profile.p','{"c":["g"]}');"#,
    )
    .unwrap();
    let save = |selection, excluded, keep_other| {
        metadata::execute(
            conn,
            &scope,
            &Command::RankedUpdate {
                update: Box::new(GroupedUpdate {
                    source: "ai_tool".into(),
                    transaction: "c".into(),
                    excluded: Some(Value::Bool(excluded)),
                    keep_other,
                    ..Default::default()
                }),
                selection,
            },
        )
    };
    let flags = || {
        conn.query_row(
            "SELECT c.excluded, g.excluded FROM transactions c, transactions g
             WHERE c.id='c' AND g.id='g'",
            [],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
        )
        .unwrap()
    };
    let pick = || largest_outbound(conn, &scope);
    let selected = pick();
    let included = save(selected.clone(), false, false).unwrap();
    assert_eq!(get(&included, "set_aside"), Some(&s("g")));
    assert_eq!(flags(), (false, true));
    assert_eq!(save(selected, true, false).unwrap_err().code, "stale_plan");
    assert_eq!(save(pick(), true, true).unwrap_err().code, "validation");
    assert_eq!(flags(), (false, true));
    let excluded = save(pick(), true, false).unwrap();
    assert_eq!(get(&excluded, "counts_again"), Some(&s("g")));
    assert_eq!(flags(), (true, false));
    assert!(conn.is_autocommit());
}
