use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::Value;
use kassiber_reports::lightning;
use kassiber_store::{
    rusqlite::{params, types::ValueRef, Connection},
    Book,
};

fn v<'a>(value: &'a Value, key: &str) -> &'a Value {
    get(value, key).unwrap()
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    match v(value, key) {
        Value::Str(s) => s.as_str().unwrap(),
        _ => panic!("expected fixture text: {key}"),
    }
}
fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(v) => v,
        _ => panic!("expected fixture list"),
    }
}
fn wire(value: &Value) -> String {
    kassiber_pyjson::dumps(value, &Default::default()).unwrap() + "\n"
}
fn error(error: AppError) -> Value {
    dict([
        ("code", s(error.code)),
        ("message", s(error.message)),
        ("hint", error.hint.map(s).unwrap_or(Value::Null)),
        ("details", error.details.unwrap_or(Value::Null)),
        ("retryable", Value::Bool(error.retryable)),
    ])
}
/// `balance_checkpoints` is newer than these frozen dumps
/// (docs/reference/balance-checkpoints.md): left out only while it holds no
/// row, so a step that writes one still shows.
fn newer_and_empty(conn: &Connection, table: &str) -> bool {
    table == "balance_checkpoints"
        && conn
            .query_row(
                "SELECT NOT EXISTS(SELECT 1 FROM balance_checkpoints)",
                [],
                |r| r.get(0),
            )
            .unwrap_or(true)
}

/// Compare every typed value, including empty tables and SQL NULLs, without
/// rerunning compatibility code or normalizing identities after a read/write.
fn tables(conn: &Connection) -> Value {
    let names: Vec<String> = conn.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(names, kassiber_store::table_names());
    dict(
        names
            .iter()
            .filter(|name| !newer_and_empty(conn, name))
            .map(|name| {
                let mut statement = conn.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
                let width = statement.column_count();
                let mut records: Vec<_> = statement
                    .query_map([], |r| {
                        Ok(Value::List(
                            (0..width)
                                .map(|i| match r.get_ref(i).unwrap() {
                                    ValueRef::Null => Value::Null,
                                    ValueRef::Integer(n) => Value::Int(n.into()),
                                    ValueRef::Real(n) => Value::Float(n),
                                    ValueRef::Text(t) => s(std::str::from_utf8(t).unwrap()),
                                    ValueRef::Blob(_) => panic!("unexpected fixture blob"),
                                })
                                .collect(),
                        ))
                    })
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                records.sort_by_key(wire);
                (name.as_str(), Value::List(records))
            }),
    )
}

#[test]
fn lightning_connection_vectors_pin_scope_ambiguity_config_and_all_tables() {
    let corpus = kassiber_pytext::loads(include_str!("data/lightning.json")).unwrap();
    let cases = list(v(&corpus, "connections"));
    assert!(cases.len() >= 30);
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    // Replay the historical whole-row inserts and snapshots in their original schema.
    book.connection()
        .execute_batch("ALTER TABLE profiles DROP COLUMN disposal_order")
        .unwrap();
    let conn = book.connection();
    for case in cases {
        let name = text(case, "name");
        conn.execute_batch("SAVEPOINT lightning_fixture").unwrap();
        conn.execute_batch(include_str!("data/book.sql")).unwrap();
        conn.execute_batch(text(&corpus, "seed")).unwrap();
        conn.execute_batch(text(case, "sql")).unwrap();
        let before = wire(&tables(conn));
        assert_eq!(before, text(case, "tables_wire"), "{name}");
        let args = kassiber_pytext::loads(text(case, "args_wire")).unwrap();
        let actual = match lightning::resolve_connection(conn, &args) {
            Ok(c) => dict([(
                "ok",
                dict([
                    ("id", c.id),
                    ("label", c.label),
                    ("kind", s(c.kind)),
                    ("profile_id", c.profile_id),
                    (
                        "backend_name",
                        c.backend_name.map(Value::Str).unwrap_or(Value::Null),
                    ),
                ]),
            )]),
            Err(e) => dict([("error", error(e))]),
        };
        assert_eq!(wire(&actual), text(case, "expected_wire"), "{name}");
        assert_eq!(wire(&tables(conn)), before, "{name}");
        conn.execute_batch("ROLLBACK TO lightning_fixture; RELEASE lightning_fixture")
            .unwrap();
    }
}

const DAY: i64 = 86_400;
/// 2026-01-01T00:00:00Z.
const JAN: i64 = 1_767_225_600;

fn at(day: i64) -> String {
    kassiber_rates::time::epoch(JAN + day * DAY).unwrap()
}

/// A book with one LND node, `node`, and a hardware wallet.
fn node_book() -> (tempfile::TempDir, Book) {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    book.connection()
        .execute_batch(
            "INSERT INTO workspaces(id,label,created_at) VALUES('w','Home','2026-01-01T00:00:00Z');
             INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at)
               VALUES('p','w','Main','EUR','generic','2026-01-01T00:00:00Z');
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
               VALUES('node','w','p','Node','lnd','{}','2026-01-01T00:00:00Z'),
                     ('cold','w','p','Cold','descriptor','{}','2026-01-01T00:00:00Z');",
        )
        .unwrap();
    kassiber_setup::context::execute(
        book.connection(),
        "context.set",
        &dict([("workspace", s("w")), ("profile", s("p"))]),
    )
    .unwrap();
    (root, book)
}

/// One stored row: `id` is the channel (or its short id for a day of fees).
#[allow(clippy::too_many_arguments)]
fn stored(
    conn: &Connection,
    backend: &str,
    kind: &str,
    tag: &str,
    id: &str,
    day: Option<i64>,
    amount: i64,
    fee: i64,
) {
    let (state, days) = (kind == "channel_state", kind.ends_with("_day"));
    conn.execute(
        "INSERT INTO lightning_node_records(id,workspace_id,profile_id,wallet_id,backend_name,record_type,external_id,
           occurred_at,account,channel_id,amount_msat,fee_msat,tag,status,txid,raw_json,first_seen_at,updated_at)
         VALUES(?1,'w','p','node',?2,?3,?1,?4,?5,?6,?7,?8,?9,?10,?11,?12,'x','x')",
        params![
            format!("{backend}:{kind}:{tag}:{id}:{day:?}"),
            backend,
            kind,
            day.map_or("1970-01-01T00:00:00Z".into(), at),
            (state || days).then(|| if state { format!("short-{id}") } else { id.to_owned() }),
            (!days && !id.is_empty()).then_some(id),
            amount,
            fee.max(0),
            tag,
            if fee < 0 { "unknown" } else if state && tag == "remote" { "closed" } else { "open" },
            (kind == "channel_cost").then(|| format!("tx-{id}")),
            if state { r#"{"peer":"ACINQ"}"# } else { "{}" },
        ],
    )
    .unwrap();
}

fn ledger(conn: &Connection, wallet: &str, id: &str, kind: &str, day: i64, amount: i64, fee: i64) {
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
         VALUES(?1,'w','p',?2,?1,?1,?3,?4,'BTC',?5,?6,?7,'{}','x')",
        params![
            id,
            wallet,
            at(day),
            if amount < 0 { "outbound" } else { "inbound" },
            amount.abs(),
            fee,
            kind
        ],
    )
    .unwrap();
}

/// 100 days of a node: `a` opened on day 0 with 10,000,000 sat, `b` by the
/// peer, `c` from the hardware wallet on day 50 with 5,000,000 sat.
fn sample(conn: &Connection) {
    let row = |kind: &str, tag: &str, id: &str, day, amount, fee| {
        stored(conn, "lnd", kind, tag, id, day, amount, fee)
    };
    row("channel_state", "local", "a", Some(0), 10_000_000_000, 0);
    row("channel_state", "remote", "b", None, 4_000_000_000, 0);
    row("channel_state", "local", "c", None, 5_000_000_000, 0);
    row("channel_funds", "open", "a", Some(0), 10_000_000_000, 0);
    row("channel_funds", "open", "c", Some(50), 5_000_000_000, 0);
    row("channel_cost", "open", "a", Some(0), 0, 2_000_000);
    row("forward_day", "", "short-a", Some(10), 1, 1_500);
    row("forward_day", "", "short-a", Some(60), 1, 40_000_500);
    row("forward_day", "", "gone", Some(60), 1, 7_000);
    row("rebalance_day", "", "short-a", Some(60), 1, 1_000_000);
    ledger(conn, "node", "own", "lnd_pay", 60, -1, 1_300_000);
    ledger(conn, "node", "self", "lnd_invoice", 60, 1, 0);
}

fn run(conn: &Connection, extra: &[(&str, &str)]) -> Value {
    let mut args = vec![("connection", s("Node"))];
    args.extend(extra.iter().map(|(k, v)| (*k, s(*v))));
    kassiber_reports::execute(conn, "ui.reports.lightning_profitability", &dict(args)).unwrap()
}
fn msat(value: &Value, key: &str) -> i64 {
    match v(value, key) {
        Value::Int(n) => i64::try_from(n.clone()).unwrap(),
        other => panic!("{key}: {other:?}"),
    }
}
/// What the node says it holds on day 100: everything `sample` put in, less
/// the fees its own payments cost.
const HELD: i64 = 15_000_000_000 - 1_300_000;

#[test]
fn a_node_result_is_fees_earned_less_what_the_channels_cost() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    // The hardware wallet funded `c`: the node has no record of that fee, the
    // book does.
    stored(conn, "lnd", "channel_cost", "open", "c", None, 0, -1);
    ledger(
        conn,
        "cold",
        "tx-c",
        "withdrawal",
        50,
        -5_000_000_000,
        500_000,
    );
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    // An import of the same transaction the owner excluded adds nothing.
    ledger(conn, "node", "again", "withdrawal", 50, -1, 700_000);
    conn.execute(
        "UPDATE transactions SET external_id='tx-c', excluded=1 WHERE id='again'",
        [],
    )
    .unwrap();
    // The backend the node was on before keeps its rows; they are not added.
    stored(
        conn,
        "old",
        "forward_day",
        "",
        "short-a",
        Some(10),
        1,
        999_000,
    );
    stored(conn, "old", "node_funds", "", "", Some(20), 1, 0);

    let report = run(conn, &[]);
    let summary = v(&report, "summary");
    let figures = [
        "routingIncomeMsat",
        "rebalanceFeesMsat",
        "onchainFeesMsat",
        "resultMsat",
        "paymentFeesMsat",
        "unknownOnchainFees",
    ]
    .map(|key| msat(summary, key));
    assert_eq!(
        figures,
        [40_009_000, 1_000_000, 2_500_000, 36_509_000, 300_000, 0]
    );
    // 10,000,000 sat for 50 days, 15,000,000 for 10, then 1,300 sat less for 40.
    assert_eq!(msat(summary, "averageFundsMsat"), 12_499_480_000);
    assert_eq!(text(summary, "yearlyRatePercent"), "1.07");
    let results: Vec<_> = list(v(&report, "channels"))
        .iter()
        .map(|c| (text(c, "id"), text(c, "openedBy"), msat(c, "resultMsat")))
        .collect();
    assert_eq!(
        results,
        [
            ("a", "you", 37_002_000),
            ("c", "you", -500_000),
            ("b", "peer", 0)
        ]
    );
    // A forward over a channel the node no longer lists is said so.
    assert_eq!(msat(v(&report, "unattributed"), "resultMsat"), 7_000);

    // 101 days in weeks from Monday, the first one before the first record.
    let series = v(&report, "series");
    assert_eq!(text(series, "step"), "week");
    let weeks: Vec<_> = list(v(series, "rows"))
        .iter()
        .map(|row| (&text(row, "start")[..10], msat(row, "resultMsat")))
        .collect();
    assert_eq!((weeks.len(), weeks[0]), (15, ("2025-12-29", -2_000_000)));
    assert_eq!(
        weeks.iter().filter(|(_, n)| *n != 0).collect::<Vec<_>>(),
        [
            &("2025-12-29", -2_000_000),
            &("2026-01-05", 1_500),
            &("2026-02-16", -500_000),
            &("2026-03-02", 39_007_500),
        ]
    );

    // Both days count, whole: only the opening of `c` falls into this range.
    let report = run(conn, &[("start", "2026-02-20"), ("end", "2026-03-01")]);
    let summary = v(&report, "summary");
    assert_eq!(msat(summary, "resultMsat"), -500_000);
    assert_eq!(msat(summary, "averageFundsMsat"), 15_000_000_000);
    assert_eq!(text(v(&report, "series"), "step"), "day");
    assert_eq!(list(v(v(&report, "series"), "rows")).len(), 10);
    // Ten days say nothing about a year.
    assert_eq!(*v(summary, "yearlyRatePercent"), Value::Null);
}

/// One transaction of the hardware wallet opened a channel of this node and
/// one of another node in the book: each bears half of its fee.
#[test]
fn nodes_funded_together_share_the_fee() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "channel_cost", "open", "c", None, 0, -1);
    conn.execute_batch(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
           VALUES('other','w','p','Other','lnd','{}','2026-01-01T00:00:00Z');
         INSERT INTO lightning_node_records(id,workspace_id,profile_id,wallet_id,backend_name,record_type,external_id,
             occurred_at,channel_id,amount_msat,fee_msat,tag,status,txid,raw_json,first_seen_at,updated_at)
           VALUES('d','w','p','other','lnd','channel_cost','d','1970-01-01T00:00:00Z','d',0,0,'open','unknown','tx-c','{}','x','x');",
    )
    .unwrap();
    ledger(
        conn,
        "cold",
        "tx-c",
        "withdrawal",
        50,
        -5_000_000_000,
        500_000,
    );
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    let report = run(conn, &[]);
    // 2,000 sat for `a`, which the node opened itself, and half of 500 sat.
    assert_eq!(msat(v(&report, "summary"), "onchainFeesMsat"), 2_250_000);

    // A second wallet that saw the same transaction adds no second fee, and
    // makes it unknown once the two disagree.
    conn.execute_batch(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,kind,raw_json,created_at)
         SELECT 'again',workspace_id,profile_id,'other',external_id,'again',occurred_at,direction,asset,amount,fee,kind,raw_json,created_at
         FROM transactions WHERE id='tx-c'",
    )
    .unwrap();
    let costs = |conn: &Connection| {
        let report = run(conn, &[]);
        ["onchainFeesMsat", "unknownOnchainFees"].map(|key| msat(v(&report, "summary"), key))
    };
    assert_eq!(costs(conn), [2_250_000, 0]);
    conn.execute("UPDATE transactions SET fee=fee+1 WHERE id='again'", [])
        .unwrap();
    assert_eq!(costs(conn), [2_000_000, 1]);
}

#[test]
fn a_missing_fee_or_balance_is_missing_and_never_assumed() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "channel_cost", "open", "c", None, 0, -1);
    stored(
        conn,
        "lnd",
        "node_funds",
        "",
        "",
        Some(100),
        HELD + 4_000,
        0,
    );
    let report = run(conn, &[]);
    let summary = v(&report, "summary");
    assert_eq!(msat(summary, "unknownOnchainFees"), 1);
    assert_eq!(msat(summary, "resultMsat"), 37_009_000);
    // Funds agree within the satoshi LND rounds each channel to; a rate over
    // an incomplete result would still be wrong.
    assert_eq!(msat(summary, "averageFundsMsat"), 12_499_480_000);
    assert_eq!(*v(summary, "yearlyRatePercent"), Value::Null);
    // A balance the rows do not reproduce means history is missing.
    conn.execute(
        "UPDATE lightning_node_records SET amount_msat=amount_msat+1 WHERE record_type='node_funds'",
        [],
    )
    .unwrap();
    let report = run(conn, &[]);
    assert_eq!(*v(v(&report, "summary"), "averageFundsMsat"), Value::Null);
}

/// What the node could move at its last sync: a channel whose peer was away
/// counts as open but moves nothing, and one the node says nothing about
/// leaves the totals unknown.
#[test]
fn the_current_balances_are_the_latest_syncs_own() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    let say = |id: &str, raw: &str| {
        let changed = conn
            .execute(
                "UPDATE lightning_node_records SET raw_json=?2
                 WHERE record_type=?1 OR (record_type='channel_state' AND channel_id=?1)",
                params![id, raw],
            )
            .unwrap();
        assert_eq!(changed, 1);
    };
    say("a", r#"{"active": true, "receive": 3000, "send": 7000}"#);
    let now = |key: &str| v(v(&run(conn, &[]), "now"), key).clone();
    assert_eq!(now("sendMsat"), Value::Null);
    say("c", r#"{"active": false, "receive": 50, "send": 60}"#);
    say("node_funds", r#"{"onchain": 9000}"#);
    let figures = [
        "sendMsat",
        "receiveMsat",
        "onchainMsat",
        "inChannelsMsat",
        "openChannels",
        "connectedChannels",
    ]
    .map(now);
    assert_eq!(figures, [7000, 3000, 9000, HELD, 2, 1].map(Value::from));
}

/// LND lists a closing channel neither as open nor as closed until its close is
/// settled, Core Lightning says that it is closing: it is no longer usable, and
/// not gone either.
#[test]
fn a_channel_is_closing_when_the_last_sync_says_so_or_no_longer_lists_it() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    let raw = r#"{"active": true, "peer": "ACINQ", "receive": 3000, "send": 7000}"#;
    conn.execute(
        "UPDATE lightning_node_records SET raw_json=?1, updated_at=CASE WHEN channel_id='a' THEN 'before' ELSE updated_at END
         WHERE record_type='channel_state'",
        [raw],
    )
    .unwrap();
    let report = run(conn, &[]);
    let shown: Vec<_> = list(v(&report, "channels"))
        .iter()
        .map(|c| (text(c, "id"), text(c, "state"), v(c, "sendMsat").clone()))
        .collect();
    assert_eq!(
        shown,
        [
            ("a", "closing", Value::Null),
            ("c", "open", Value::from(7000)),
            ("b", "closed", Value::Null),
        ]
    );
    let now = v(&report, "now");
    assert_eq!(
        (msat(now, "openChannels"), msat(now, "sendMsat")),
        (1, 7000)
    );

    conn.execute(
        "UPDATE lightning_node_records SET status='closing' WHERE record_type='channel_state' AND channel_id='c'",
        [],
    )
    .unwrap();
    let report = run(conn, &[]);
    assert_eq!(text(&list(v(&report, "channels"))[1], "state"), "closing");
    assert_eq!(msat(v(&report, "now"), "openChannels"), 0);
}

/// The book knows nothing of days after the last sync, and says so instead
/// of a zero; the node's balances are still told.
#[test]
fn a_range_after_the_last_sync_has_no_result() {
    let (root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    // Day 100 is 2026-04-11.
    let report = run(conn, &[("start", "2026-04-12")]);
    for key in ["summary", "series", "period"] {
        assert_eq!(*v(&report, key), Value::Null, "{key}");
    }
    assert_eq!(msat(v(&report, "now"), "inChannelsMsat"), HELD);
    let file = root.path().join("later.csv");
    let args = dict([
        ("connection", s("Node")),
        ("start", s("2026-04-12")),
        ("file", s(file.to_str().unwrap())),
    ]);
    let refused =
        kassiber_reports::execute(conn, "reports.export-lightning-profitability-csv", &args)
            .unwrap_err();
    assert_eq!(refused.code, "lightning_result_unavailable");
    assert!(refused.message.contains("2026-04-11"), "{refused:?}");
    // The last day of a range is the last one included.
    let report = run(conn, &[("start", "2026-01-05"), ("end", "2026-02-01")]);
    let period = v(&report, "period");
    assert_eq!(text(period, "end"), "2026-02-01T23:59:59Z");
    // Routing days a later, incomplete sync added wait for the next complete one.
    // So do the fees of the payments it added.
    stored(conn, "lnd", "forward_day", "", "short-a", Some(101), 1, 900);
    ledger(conn, "node", "late", "lnd_pay", 101, -1, 70_000);
    let summary = v(&run(conn, &[]), "summary").clone();
    let figures = ["routingIncomeMsat", "paymentFeesMsat"].map(|key| msat(&summary, key));
    assert_eq!(figures, [40_009_000, 300_000]);

    // The day of a sync on the stroke of midnight is in the chart, as it is in the sum.
    stored(conn, "lnd", "forward_day", "", "short-a", Some(100), 1, 800);
    let report = run(conn, &[("start", "2026-04-09")]);
    let days: Vec<_> = list(v(v(&report, "series"), "rows"))
        .iter()
        .map(|row| msat(row, "routingIncomeMsat"))
        .collect();
    assert_eq!(days, [0, 0, 800]);
    assert_eq!(msat(v(&report, "summary"), "routingIncomeMsat"), 800);
}

/// A fee without a date was paid before a sync first saw it: later ranges
/// cannot contain it.
#[test]
fn an_undated_fee_counts_until_the_sync_that_found_it() {
    let (_root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "channel_cost", "close", "a", None, 0, -1);
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    conn.execute(
        "UPDATE lightning_node_records SET first_seen_at=?1 WHERE status='unknown'",
        [at(40)],
    )
    .unwrap();
    let missing = |start: &str| {
        let report = run(conn, &[("start", start)]);
        msat(v(&report, "summary"), "unknownOnchainFees")
    };
    // Day 40 is 2026-02-10.
    assert_eq!((missing("2026-02-10"), missing("2026-02-11")), (1, 0));
    assert_eq!(msat(v(&run(conn, &[]), "summary"), "unknownOnchainFees"), 1);
}

/// Steps follow the calendar and cover the whole range, empty ones included.
#[test]
fn long_ranges_are_told_in_months_and_quarters() {
    let (_root, book) = node_book();
    let conn = book.connection();
    let row = |kind: &str, id: &str, day, fee| stored(conn, "lnd", kind, "", id, Some(day), 1, fee);
    row("forward_day", "x", 31, 5_000);
    row("node_funds", "", 400, 0);
    let steps = |report: &Value| -> (String, Vec<(String, i64)>) {
        let series = v(report, "series");
        let rows = list(v(series, "rows"))
            .iter()
            .map(|r| {
                (
                    text(r, "start")[..10].to_owned(),
                    msat(r, "routingIncomeMsat"),
                )
            })
            .collect();
        (text(series, "step").to_owned(), rows)
    };
    let (step, rows) = steps(&run(conn, &[]));
    assert_eq!((step.as_str(), rows.len()), ("month", 13));
    assert_eq!(rows[0], ("2026-02-01".into(), 5_000));
    assert_eq!(rows[12], ("2027-02-01".into(), 0));
    conn.execute(
        "UPDATE lightning_node_records SET occurred_at='2030-01-02T00:00:00Z' WHERE record_type='node_funds'",
        [],
    )
    .unwrap();
    let (step, rows) = steps(&run(conn, &[]));
    assert_eq!((step.as_str(), rows.len()), ("quarter", 17));
    assert_eq!(rows[0], ("2026-01-01".into(), 5_000));
}

#[test]
fn a_node_without_a_sync_has_no_result_and_bad_ranges_refuse() {
    let (root, book) = node_book();
    let conn = book.connection();
    let report = run(conn, &[]);
    assert_eq!(*v(&report, "summary"), Value::Null);
    assert!(list(v(&report, "channels")).is_empty());
    let refused = |command: &str, extra: &[(&str, &str)]| {
        let mut args = vec![("connection", s("Node"))];
        args.extend(extra.iter().map(|(k, v)| (*k, s(*v))));
        kassiber_reports::execute(conn, command, &dict(args))
            .unwrap_err()
            .code
    };
    let file = root.path().join("result.csv");
    let file = file.to_str().unwrap();
    assert_eq!(
        refused(
            "reports.export-lightning-profitability-csv",
            &[("file", file)]
        ),
        "lightning_result_unavailable"
    );
    assert!(!std::path::Path::new(file).exists());
    for range in [
        [("start", "2026-1-1"), ("end", "2026-02-01")],
        [("start", "2026-02-02"), ("end", "2026-02-01")],
        [("start", "2026-02-30"), ("end", "2026-03-01")],
    ] {
        assert_eq!(
            refused("reports.lightning-profitability", &range),
            "validation"
        );
    }
}

#[test]
fn the_csv_has_one_line_per_channel_and_names_no_peer() {
    let (root, book) = node_book();
    let conn = book.connection();
    sample(conn);
    stored(conn, "lnd", "node_funds", "", "", Some(100), HELD, 0);
    let file = root.path().join("missing/result.csv");
    let args = dict([
        ("connection", s("Node")),
        ("file", s(file.to_str().unwrap())),
    ]);
    let done = kassiber_reports::execute(conn, "reports.export-lightning-profitability-csv", &args)
        .unwrap();
    assert_eq!(msat(&done, "rows"), 5);
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        [
            "channel,opened_by,opened_at,closed,capacity_sat,routing_income_sat,rebalance_fees_sat,onchain_fees_sat,result_sat,unknown_onchain_fees",
            "short-a,you,2026-01-01T00:00:00Z,no,10000000,40002.000,1000.000,2000.000,37002.000,0",
            "short-c,you,,no,5000000,0.000,0.000,0.000,0.000,0",
            "short-b,peer,,yes,4000000,0.000,0.000,0.000,0.000,0",
            "unattributed,,,,,7.000,0.000,0.000,7.000,0",
            "total,,,,,40009.000,1000.000,2000.000,37009.000,0",
            "",
        ]
        .join("\r\n")
    );
}
