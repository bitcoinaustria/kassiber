//! coinos v3's history export (docs/reference/coinosv3.md): Spending rows
//! book as movements, Savings rows are left to a descriptor wallet, the
//! bolt11 and any address that is not on chain never reach a stored row, and
//! everything the app could not have written refuses the whole file.
use super::*;

const SAMPLE: &str =
    include_str!("../../../../../docs/exchanges/samples/coinosv3/coinos-history-2026-01-15.csv");
const HEADER: &str = "Date (UTC),Account,Type,Rail,Amount (sats),Fee (sats),Net (sats),Net (EUR at the time),Status,Transaction / payment hash,To,Invoice,Note\r\n";
const TXID: &str = "e268b9b4aec632f82850c83b8e7be0c25e7506564bcee6cc80dd5d39afd59540";
const VTXO: &str = "5d33e1134a2f51720b81ee226431ada9300b5fbd1ba44ebb8e05f0b7f254536d:0";
/// The sample's ln-receive invoice, whose payment hash the Ref column omits.
const LN_IN_HASH: &str = "e398f724bb3795367021e758d1a23c617cadd1048cf5f69fc66cc09d1f232f94";
const LN_OUT_HASH: &str = "50927c899f9516110c6f070a074c411c8b3bb26d47d31b8aae0f9c2bab3aebf7";

fn book() -> Connection {
    let conn = fixture();
    conn.execute("UPDATE wallets SET kind='coinosv3' WHERE id='wallet'", [])
        .unwrap();
    conn
}

fn run(conn: &Connection, content: &str) -> Result<Py, AppError> {
    import_with(conn, content, Format::CoinosV3, "Source", None)
}

fn file(rows: &[&str]) -> String {
    format!("{HEADER}{}\r\n", rows.join("\r\n"))
}

fn get(result: &Py, key: &str) -> String {
    kassiber_pyjson::dumps(
        kassiber_envelope::get(result, key).unwrap_or(&Py::Null),
        &kassiber_pyjson::Options::new().sort_keys(true),
    )
    .unwrap()
}

type Stored = (String, String, String, i64, i64, Option<String>, i64);

/// (external id, direction, kind, amount msat, fee msat, payment hash, excluded).
fn stored(conn: &Connection) -> Vec<Stored> {
    let mut statement = conn
        .prepare("SELECT external_id,direction,kind,amount,fee,payment_hash,excluded FROM transactions WHERE wallet_id='wallet' ORDER BY occurred_at,external_id")
        .unwrap();
    statement
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn raw(conn: &Connection, external: &str) -> Json {
    let text: String = conn
        .query_row(
            "SELECT raw_json FROM transactions WHERE external_id=?",
            [external],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn row(
    id: &str,
    direction: &str,
    kind: &str,
    sats: i64,
    fee: i64,
    hash: Option<&str>,
    excluded: i64,
) -> Stored {
    (
        id.into(),
        direction.into(),
        kind.into(),
        sats * 1000,
        fee * 1000,
        hash.map(str::to_owned),
        excluded,
    )
}

#[test]
fn coinosv3_sample_books_every_spending_type_and_leaves_savings_out() {
    let conn = book();
    let result = run(&conn, SAMPLE).unwrap();
    assert_eq!(get(&result, "imported"), "11");
    // Savings: a receive, the board's funding, the offboard's and the
    // exit's receipts and an unconfirmed receive; pending: a Lightning send.
    assert_eq!(get(&result, "skipped"), "6");
    assert_eq!(
        get(&result, "coinosv3_skipped"),
        r#"{"pending": 1, "savings": 5}"#
    );
    assert_eq!(get(&result, "coinosv3_held"), "1");
    assert!(get(&result, "next_step").contains("zpub as a descriptor wallet"));
    assert_eq!(
        stored(&conn),
        vec![
            row(&format!("coinosv3:board:{TXID}"), "inbound", "deposit", 99_500, 0, None, 0),
            row(&format!("coinosv3:receive:{VTXO}"), "inbound", "receive", 5_000, 0, None, 0),
            row("coinosv3:receive:2026-01-07T12:30:00Z:3000", "inbound", "receive", 3_000, 0, None, 0),
            row("coinosv3:receive:5cd44c95961b5b5dc0a2cd1b30d5471fdae6f35ab0960948e7f4db01d4f2ef65:1", "inbound", "receive", 2_100, 0, None, 0),
            row(&format!("coinosv3:ln-receive:{LN_IN_HASH}"), "inbound", "receive", 2_100, 0, Some(LN_IN_HASH), 0),
            row("coinosv3:send:576e8bc3a70d854a51c9d0152772be02321c701f541fdd7a875ea440ecbadacd:0", "outbound", "send", 1_500, 0, None, 0),
            row(&format!("coinosv3:ln-send:{LN_OUT_HASH}"), "outbound", "send", 1_000, 4, Some(LN_OUT_HASH), 0),
            row("coinosv3:refresh:dd54a6b008336169bcf52968d81ee11e7bef9e5bf184ef83eabe003620b97642:2026-01-10T10:00:00Z:12:0", "outbound", "fee", 0, 12, None, 0),
            row("coinosv3:offboard:732991d33620ad1c475e394ec183356a9d4a1b5326aa153ba9b4780140ec6318", "outbound", "withdrawal", 20_000, 250, None, 0),
            row("coinosv3:exit:4787030abdfc26837cb78bdea0ae554e016c079bcd088c1322de2510484b9b60", "outbound", "withdrawal", 10_000, 400, None, 0),
            row("coinosv3:spent-elsewhere:81ebed6136e7d6990ae66621dfc1a74282efc463c95b5317ef4383087b79e066:2", "outbound", "send", 700, 0, None, 1),
        ]
    );
    // On-chain moves name their transaction where custody reads a txid; a
    // renewal's round transaction and an Ark coin never do.
    assert_eq!(raw(&conn, &format!("coinosv3:board:{TXID}"))["txid"], TXID);
    let refresh = raw(
        &conn,
        "coinosv3:refresh:dd54a6b008336169bcf52968d81ee11e7bef9e5bf184ef83eabe003620b97642:2026-01-10T10:00:00Z:12:0",
    );
    assert!(refresh.get("txid").is_none());
    assert!(raw(&conn, &format!("coinosv3:receive:{VTXO}"))
        .get("txid")
        .is_none());
    // Only an on-chain `To` survives.
    let offboard = raw(
        &conn,
        "coinosv3:offboard:732991d33620ad1c475e394ec183356a9d4a1b5326aa153ba9b4780140ec6318",
    );
    assert_eq!(
        offboard["address"],
        "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4"
    );
    let send = raw(
        &conn,
        "coinosv3:send:576e8bc3a70d854a51c9d0152772be02321c701f541fdd7a875ea440ecbadacd:0",
    );
    assert!(send.get("address").is_none());
    let tags: String = conn
        .query_row(
            "SELECT group_concat(g.code, ',' ORDER BY g.code) FROM transaction_tags t JOIN tags g ON g.id=t.tag_id JOIN transactions x ON x.id=t.transaction_id WHERE x.external_id LIKE 'coinosv3:spent-elsewhere:%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tags, "coinosv3-review,coinosv3-spent-elsewhere");
    // The import run records the format custody trusts for the hash.
    assert_eq!(
        scalar(&conn, "SELECT count(*) FROM import_batch_transactions m JOIN import_batches b ON b.id=m.batch_id WHERE b.source_format='coinosv3_csv'"),
        11
    );
}

#[test]
fn coinosv3_invoice_and_off_chain_addresses_never_reach_a_stored_row() {
    const LNURL: &str = "LNURL1DP68GURN8GHJ7UM9WFMXJCM99E3K7MF0V9CXJ0M385EKVCENXC6R2C35XVUKXEFCV5MKVV34X5EKZD3EV56NYD3HXQURZEPEXEJXXEPNXSCRVWFNV9NXZCN9XQ6XYEFHVGCXXCMYXYMNSERXFQ5FNS";
    const NPUB: &str = "npub1sg6plzptd64u62a878hep2kev88swjh3tw00gjsfl8f237lmu63q0uf63m";
    const NAME: &str = "satoshi@coinos.io";
    let hash = |c: &str| c.repeat(64);
    // `To` and `Note` naming an LNURL, a Lightning address and an npub.
    let extra = [
        format!("2026-01-14 11:00:00,Spending,ln-send,lightning,-200,1,-201,-0.18,complete,{},{LNURL},,{NPUB}", hash("a")),
        format!("2026-01-14 12:00:00,Spending,ln-send,lightning,-150,0,-150,-0.13,complete,{},{NAME},,{}", hash("b"), LNURL.to_lowercase()),
        format!("2026-01-14 13:00:00,Spending,send,ark,-100,0,-100,-0.09,complete,{}:3,{NPUB},,{NAME}", hash("c")),
    ];
    let conn = book();
    let result = run(&conn, &format!("{SAMPLE}{}\r\n", extra.join("\r\n"))).unwrap();
    assert_eq!(get(&result, "imported"), "14");
    let mut statement = conn.prepare("SELECT * FROM transactions").unwrap();
    let columns = statement.column_count();
    let cells: Vec<String> = statement
        .query_map([], |r| {
            Ok((0..columns)
                .map(|i| match r.get_ref(i).unwrap() {
                    kassiber_store::rusqlite::types::ValueRef::Text(t) => {
                        String::from_utf8_lossy(t).into_owned()
                    }
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join("|"))
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let all = cells.join("\n").to_lowercase();
    for needle in [
        "lnbc",
        "ark1q",
        "payment details",
        "89.55",
        "180.00",
        "lnurl1",
        "npub1",
        "@coinos.io",
    ] {
        assert!(!all.contains(needle), "{needle} reached a stored row");
    }
}

#[test]
fn coinosv3_reimporting_the_export_or_a_newer_one_adds_only_new_rows() {
    let conn = book();
    run(&conn, SAMPLE).unwrap();
    let again = run(&conn, SAMPLE).unwrap();
    assert_eq!(get(&again, "imported"), "0");
    assert_eq!(stored(&conn).len(), 11);
    // A later export: the pending payment completed, everything else alike.
    let newer = SAMPLE.replace("-300,0,-300,,pending", "-300,0,-300,,complete");
    let result = run(&conn, &newer).unwrap();
    assert_eq!(get(&result, "imported"), "1");
    assert_eq!(stored(&conn).len(), 12);
}

#[test]
fn coinosv3_reads_every_language_the_app_labels_its_balances_in() {
    let conn = book();
    let rows = [
        format!("2026-01-07 12:00:00,Ausgaben,receive,ark,5000,0,5000,,complete,{VTXO},,,"),
        format!(
            "2026-01-06 10:00:00,Einsparungen,send,onchain,-100000,300,-100300,,complete,{TXID},,,"
        ),
        format!("2026-01-06 10:00:00,ログイン,board,onchain,99500,0,99500,,complete,{TXID},,,"),
    ];
    let result = run(
        &conn,
        &file(&rows.iter().map(String::as_str).collect::<Vec<_>>()),
    )
    .unwrap();
    assert_eq!(get(&result, "imported"), "2");
    assert_eq!(get(&result, "coinosv3_skipped"), r#"{"savings": 1}"#);
}

#[test]
fn coinosv3_refuses_rows_the_app_cannot_have_written() {
    let receive =
        format!("2026-01-07 12:00:00,Spending,receive,ark,5000,0,5000,,complete,{VTXO},,,");
    let cases: Vec<(String, &str)> = vec![
        (receive.replace("Spending", "Wallet"), "neither Savings nor Spending"),
        (receive.replace("Spending", "Savings"), "does not fit"),
        (format!("2026-01-06 10:00:00,Spending,send,onchain,-1000,1,-1001,,complete,{TXID},,,"), "does not fit"),
        (receive.replace("receive,ark", "gift,ark"), "unknown Spending type 'gift'"),
        (receive.replace("receive,ark", "receive,onchain"), "does not fit"),
        (receive.replace("receive,ark", "board,ark"), "a board row on rail 'ark'"),
        (receive.replace("5000,0,5000", "5000,0,4999"), "do not add up"),
        (receive.replace("5000,0,5000", "5000,1,5000"), "do not add up"),
        (receive.replace("5000,0,5000", "-5000,0,-5000"), "do not add up"),
        (format!("2026-01-09 10:00:00,Spending,send,ark,-1500,10,-1500,,complete,{VTXO},,,"), "do not add up"),
        (format!("2026-01-10 10:00:00,Spending,refresh,ark,-5,12,-17,,complete,{TXID},,,"), "do not add up"),
        (receive.replace("5000,0,5000", "5000.5,0,5000.5"), "not a whole number"),
        (receive.replace("5000,0,5000", "5e3,0,5000"), "not a whole number"),
        (receive.replace("5000,0,5000", "0,0,0"), "moves nothing"),
        (receive.replace("complete", "settled"), "unknown status 'settled'"),
        (receive.replace("2026-01-07 12:00:00", "2026-01-07T12:00:00Z"), "not YYYY-MM-DD HH:MM:SS"),
        (receive.replace(VTXO, TXID), "names no Ark coin"),
        (format!("2026-01-06 10:00:00,Spending,board,onchain,99500,0,99500,,complete,{VTXO},,,"), "names no transaction id"),
        ("2026-01-06 10:00:00,Spending,offboard,onchain,-100,1,-101,,complete,,,,".to_string(), "names no transaction id"),
        (format!("2026-01-09 11:00:00,Spending,ln-send,lightning,-1000,4,-1004,,complete,{LN_IN_HASH},,{},", invoice_of(LN_OUT_HASH)), "names a payment hash its invoice does not"),
        (format!("{receive},extra"), "more cells than the header"),
    ];
    for (line, expected) in cases {
        let conn = book();
        let error = run(&conn, &file(&[&line])).unwrap_err();
        assert!(
            error.message.contains(expected),
            "{line}: {}",
            error.message
        );
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM transactions"),
            0,
            "{line}"
        );
    }
}

fn invoice_of(hash: &str) -> String {
    let line = SAMPLE
        .lines()
        .find(|l| l.contains(",ln-send,") && l.contains(hash))
        .unwrap();
    line.split(',').nth(11).unwrap().to_owned()
}

#[test]
fn coinosv3_refuses_another_header_and_another_wallet_kind() {
    let conn = book();
    let error = run(&conn, &SAMPLE.replace("Net (EUR at the time)", "Net (EUR)")).unwrap_err();
    assert!(
        error.message.contains("header does not match"),
        "{}",
        error.message
    );
    let error = run(&conn, &SAMPLE.replace(",Note\r\n", "\r\n")).unwrap_err();
    assert!(
        error.message.contains("header does not match"),
        "{}",
        error.message
    );
    // Any currency the app may name.
    assert!(run(
        &conn,
        &SAMPLE.replace("Net (EUR at the time)", "Net (CHF at the time)")
    )
    .is_ok());
    let conn = fixture();
    conn.execute("UPDATE wallets SET kind='descriptor' WHERE id='wallet'", [])
        .unwrap();
    let error = run(&conn, SAMPLE).unwrap_err();
    assert_eq!(error.code, WALLET_KIND_MISMATCH, "{}", error.message);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
}

#[test]
fn coinosv3_one_movement_twice_is_one_row_and_two_that_disagree_refuse() {
    let receive =
        format!("2026-01-07 12:00:00,Spending,receive,ark,5000,0,5000,,complete,{VTXO},,,");
    let conn = book();
    let result = run(&conn, &file(&[&receive, &receive])).unwrap();
    assert_eq!(get(&result, "imported"), "1");
    assert_eq!(get(&result, "coinosv3_skipped"), r#"{"duplicate": 1}"#);
    let other = receive.replace("5000,0,5000", "6000,0,6000");
    let error = run(&book(), &file(&[&receive, &other])).unwrap_err();
    assert!(
        error.message.contains("row 2: repeats"),
        "{}",
        error.message
    );
    // Two receives without a reference cannot be told apart.
    let folded = "2026-01-07 12:30:00,Spending,receive,ark,3000,0,3000,,complete,,,,";
    let error = run(&book(), &file(&[folded, folded])).unwrap_err();
    assert!(error.message.contains("repeats"), "{}", error.message);
}

#[test]
fn coinosv3_a_free_renewal_and_pending_rows_book_nothing() {
    let conn = book();
    let rows = [
        format!("2026-01-10 10:00:00,Spending,refresh,ark,0,0,0,,complete,{TXID},,,"),
        format!("2026-01-07 12:00:00,Spending,receive,ark,5000,0,5000,,pending,{VTXO},,,"),
    ];
    let result = run(
        &conn,
        &file(&rows.iter().map(String::as_str).collect::<Vec<_>>()),
    )
    .unwrap();
    assert_eq!(get(&result, "imported"), "0");
    assert_eq!(
        get(&result, "coinosv3_skipped"),
        r#"{"free_renewal": 1, "pending": 1}"#
    );
    assert_eq!(get(&result, "next_step"), "null");
}

/// docs/reference/coinosv3.md#setting-it-up: the Savings zpub wrapped for the
/// CLI derives the addresses the desktop's pasted zpub does.
#[test]
fn coinosv3_savings_zpub_wrapped_in_wpkh_derives_the_pasted_zpubs_addresses() {
    let zpub = "zpub6qvRHJQEqEKSCfb8Lwh1ypCMGoHySB6cixgR91DjtA4Pp6boXFanP2rJE3tU38514x5u8tJEcZRynDpcyM14ETFTucDzwb3Ga4FL36cDWPY";
    let wrapped = crate::descriptors::load(&serde_json::json!({
        "descriptor": format!("wpkh({zpub}/0/*)"),
        "change_descriptor": format!("wpkh({zpub}/1/*)"),
    }))
    .ok()
    .flatten()
    .unwrap();
    let pasted = crate::material::normalize(zpub, &serde_json::json!({}))
        .ok()
        .unwrap();
    let pasted = crate::descriptors::load(&pasted).ok().flatten().unwrap();
    for branch in [0, 1] {
        assert_eq!(
            wrapped.derive(Some(branch), 0, 3).ok().unwrap(),
            pasted.derive(Some(branch), 0, 3).ok().unwrap()
        );
    }
}

const ROUND: &str = "dd54a6b008336169bcf52968d81ee11e7bef9e5bf184ef83eabe003620b97642";

/// One Ark round can hold several paid renewals (the app schedules one per
/// coin), each a row naming the same round transaction: none is merged,
/// none refuses the file, and the same or a newer export adds only the
/// renewals it newly lists.
#[test]
fn coinosv3_paid_renewals_of_one_round_stay_apart() {
    let renewal = |at: &str, fee: i64| {
        format!("{at},Spending,refresh,ark,0,{fee},-{fee},,complete,{ROUND},,,")
    };
    let a = renewal("2026-01-10 10:00:00", 12);
    let other_fee = renewal("2026-01-10 10:00:00", 15);
    let other_time = renewal("2026-01-10 10:00:01", 12);
    let rows = [
        a.as_str(),
        a.as_str(),
        other_fee.as_str(),
        other_time.as_str(),
    ];
    let conn = book();
    let result = run(&conn, &file(&rows)).unwrap();
    assert_eq!(get(&result, "imported"), "4");
    assert_eq!(get(&result, "coinosv3_skipped"), "null");
    let id = |at: &str, fee: i64, n: usize| format!("coinosv3:refresh:{ROUND}:{at}:{fee}:{n}");
    assert_eq!(
        stored(&conn),
        vec![
            row(
                &id("2026-01-10T10:00:00Z", 12, 0),
                "outbound",
                "fee",
                0,
                12,
                None,
                0
            ),
            row(
                &id("2026-01-10T10:00:00Z", 12, 1),
                "outbound",
                "fee",
                0,
                12,
                None,
                0
            ),
            row(
                &id("2026-01-10T10:00:00Z", 15, 0),
                "outbound",
                "fee",
                0,
                15,
                None,
                0
            ),
            row(
                &id("2026-01-10T10:00:01Z", 12, 0),
                "outbound",
                "fee",
                0,
                12,
                None,
                0
            ),
        ]
    );
    // The same export again, in another order: nothing new.
    let reordered = [
        other_time.as_str(),
        a.as_str(),
        other_fee.as_str(),
        a.as_str(),
    ];
    let again = run(&conn, &file(&reordered)).unwrap();
    assert_eq!(get(&again, "imported"), "0");
    // A newer export that lists a third renewal alike adds it alone.
    let newer = [
        a.as_str(),
        a.as_str(),
        a.as_str(),
        other_fee.as_str(),
        other_time.as_str(),
    ];
    let result = run(&conn, &file(&newer)).unwrap();
    assert_eq!(get(&result, "imported"), "1");
    assert_eq!(stored(&conn).len(), 5);
    assert_eq!(
        scalar(
            &conn,
            "SELECT sum(fee) FROM transactions WHERE wallet_id='wallet'"
        ),
        (12 * 4 + 15) * 1000
    );
}

/// A newer export lists, instead of an earlier export's Ark receive, the
/// Lightning receipt the app folded that coin into: the receipt is stored
/// held for review, naming the receive; nothing is merged or deleted.
#[test]
fn coinosv3_a_folded_lightning_receipt_is_held_as_a_possible_duplicate() {
    const COIN: &str = "7ced38bf942e2687e683214dd8e776382c2d31be57f1654eb1984c2e34236a7e:4";
    let hash = "d".repeat(64);
    let before = format!("2026-01-16 09:00:00,Spending,send,ark,-100,0,-100,,complete,{VTXO},,,");
    let receive =
        format!("2026-01-16 10:00:00,Spending,receive,ark,4000,0,4000,,complete,{COIN},,,");
    let folded = format!(
        "2026-01-16 10:04:00,Spending,ln-receive,lightning,4000,0,4000,,complete,{hash},,,"
    );
    let after = "2026-01-17 09:00:00,Spending,receive,ark,1000,0,1000,,complete,,,,";
    let conn = book();
    run(&conn, &file(&[&before, &receive])).unwrap();
    let result = run(&conn, &file(&[&before, &folded, after])).unwrap();
    assert_eq!(get(&result, "imported"), "2");
    assert_eq!(get(&result, "coinosv3_held"), "1");
    assert_eq!(get(&result, "coinosv3_possible_duplicates"), "1");
    assert!(get(&result, "warnings").contains("coinosv3-possible-duplicate"));
    let ln = format!("coinosv3:ln-receive:{hash}");
    let receive_id = format!("coinosv3:receive:{COIN}");
    let held: (i64, String) = conn
        .query_row(
            "SELECT excluded, description FROM transactions WHERE external_id=?",
            [&ln],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(held.0, 1);
    assert!(held.1.contains(&receive_id), "{}", held.1);
    // The receive stays as it was.
    assert_eq!(
        scalar(
            &conn,
            &format!("SELECT excluded FROM transactions WHERE external_id='{receive_id}'")
        ),
        0
    );
    let tags: String = conn
        .query_row(
            "SELECT group_concat(code, ',') FROM (SELECT g.code FROM transaction_tags t JOIN tags g ON g.id=t.tag_id JOIN transactions x ON x.id=t.transaction_id WHERE x.external_id=? ORDER BY g.code)",
            [&ln],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tags, "coinosv3-possible-duplicate,coinosv3-review");
    // The same newer export again changes nothing.
    let again = run(&conn, &file(&[&before, &folded, after])).unwrap();
    assert_eq!(get(&again, "imported"), "0");
    assert_eq!(get(&again, "unchanged"), "3");
    assert_eq!(get(&again, "updated_records"), "[]");
    assert_eq!(get(&again, "corrections_ignored"), "null");
    assert_eq!(get(&again, "coinosv3_possible_duplicates"), "null");
    assert_eq!(stored(&conn).len(), 4);

    // Not a possible duplicate: a receive the file still lists, one of
    // another amount, or one before the file's first row.
    for (first, second) in [
        (
            vec![receive.as_str()],
            vec![receive.as_str(), folded.as_str()],
        ),
        (
            vec![receive.as_str()],
            vec![
                before.as_str(),
                &folded.replace("4000,0,4000", "4001,0,4001"),
            ],
        ),
        (vec![receive.as_str()], vec![&folded, after]),
    ] {
        let conn = book();
        run(&conn, &file(&first)).unwrap();
        let result = run(&conn, &file(&second)).unwrap();
        assert_eq!(get(&result, "coinosv3_held"), "null", "{second:?}");
        assert_eq!(
            scalar(&conn, "SELECT count(*) FROM transactions WHERE excluded=1"),
            0,
            "{second:?}"
        );
    }
}

/// A BOLT11 for `hrp` naming `hash`, with a zero signature: what
/// `decode_invoice` reads.
fn invoice(hrp: &str, hash: &str) -> String {
    const CHARSET: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    fn polymod(values: &[u8]) -> u32 {
        const GEN: [u32; 5] = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
        let mut chk = 1u32;
        for v in values {
            let top = chk >> 25;
            chk = ((chk & 0x1ffffff) << 5) ^ u32::from(*v);
            for (i, g) in GEN.iter().enumerate() {
                if (top >> i) & 1 == 1 {
                    chk ^= g;
                }
            }
        }
        chk
    }
    let bytes: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&hash[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let mut hash_words = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in bytes {
        acc = (acc << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            hash_words.push(((acc >> bits) & 31) as u8);
        }
    }
    hash_words.push(((acc << (5 - bits)) & 31) as u8);
    let mut data = vec![0u8; 7];
    data.extend([1, 1, 20]);
    data.extend(hash_words);
    data.extend([0u8; 104]);
    let mut checked: Vec<u8> = hrp.bytes().map(|c| c >> 5).collect();
    checked.push(0);
    checked.extend(hrp.bytes().map(|c| c & 31));
    checked.extend(&data);
    checked.extend([0u8; 6]);
    let sum = polymod(&checked) ^ 1;
    data.extend((0..6).map(|i| ((sum >> (5 * (5 - i))) & 31) as u8));
    format!(
        "{hrp}1{}",
        data.iter()
            .map(|w| CHARSET[*w as usize] as char)
            .collect::<String>()
    )
}

fn bind(conn: &Connection, environment: &str) {
    conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env',?,'[]','[]','','2025-01-01')", [environment]).unwrap();
}

/// An invoice or on-chain address of another network than the book's
/// refuses the file, naming the row; the book's own network imports.
#[test]
fn coinosv3_refuses_an_invoice_or_address_of_another_network() {
    let hash = "e".repeat(64);
    assert_eq!(
        crate::identify::decode_invoice(&invoice("lntbs10u", &hash))
            .map(|i| (i.payment_hash, i.network)),
        Some((hash.clone(), "signet"))
    );
    let ln = |hrp: &str| {
        format!(
            "2026-01-09 11:00:00,Spending,ln-send,lightning,-1000,4,-1004,,complete,{hash},,{},",
            invoice(hrp, &hash)
        )
    };
    let offboard = |to: &str| {
        format!("2026-01-11 10:00:00,Spending,offboard,onchain,-20000,250,-20250,,complete,{TXID},{to},,")
    };
    let receive =
        format!("2026-01-07 12:00:00,Spending,receive,ark,5000,0,5000,,complete,{VTXO},,,");
    let testnet = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
    let regtest = "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080";
    let mainnet = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    // A book without a binding is mainnet.
    for (line, what) in [
        (
            ln("lntbs10u"),
            "names a signet invoice, but the book is main",
        ),
        (
            ln("lnbcrt10u"),
            "names a regtest invoice, but the book is main",
        ),
        (
            offboard(testnet),
            "pays an address of another network, but the book is main",
        ),
    ] {
        let conn = book();
        let error = run(&conn, &file(&[&receive, &line])).unwrap_err();
        assert_eq!(error.code, "book_network_mismatch", "{}", error.message);
        assert!(error.message.contains("row 2:"), "{}", error.message);
        assert!(error.message.contains(what), "{}", error.message);
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    }
    let conn = book();
    assert!(run(&conn, &file(&[&ln("lnbc10u"), &offboard(mainnet)])).is_ok());
    // A regtest book takes its own invoices and addresses only.
    let conn = book();
    bind(&conn, "regtest");
    let error = run(&conn, &file(&[&ln("lnbc10u")])).unwrap_err();
    assert!(
        error
            .message
            .contains("names a main invoice, but the book is regtest"),
        "{}",
        error.message
    );
    let error = run(&conn, &file(&[&offboard(mainnet)])).unwrap_err();
    assert!(
        error.message.contains("row 1: offboard pays an address"),
        "{}",
        error.message
    );
    let result = run(&conn, &file(&[&ln("lnbcrt10u"), &offboard(regtest)])).unwrap();
    assert_eq!(get(&result, "imported"), "2");
    assert_eq!(
        raw(&conn, &format!("coinosv3:offboard:{TXID}"))["address"],
        regtest
    );
}

/// Every stored row carries the importer's reserved mark (custody's proof
/// that a board came from this import); a generic file cannot supply it.
#[test]
fn coinosv3_rows_carry_the_import_mark_a_generic_file_cannot() {
    let conn = book();
    run(&conn, SAMPLE).unwrap();
    assert_eq!(
        raw(&conn, &format!("coinosv3:board:{TXID}"))["_kassiber_coinosv3"],
        "coinosv3_csv"
    );
    assert_eq!(
        scalar(&conn, "SELECT count(*) FROM transactions WHERE raw_json NOT LIKE '%\"_kassiber_coinosv3\": \"coinosv3_csv\"%'"),
        0
    );
    let conn = book();
    let generic = format!(
        "id,occurred_at,direction,asset,amount,fee,kind,raw_json\r\ngeneric-board,2026-01-06T10:20:00Z,inbound,BTC,0.000995,0,deposit,\"{{\"\"_kassiber_coinosv3\"\": \"\"coinosv3_csv\"\", \"\"type\"\": \"\"board\"\", \"\"txid\"\": \"\"{TXID}\"\"}}\"\r\n"
    );
    import_with(&conn, &generic, Format::Csv, "Source", None).unwrap();
    let stored = raw(&conn, "generic-board");
    assert_eq!(stored["type"], "board");
    assert!(stored.get("_kassiber_coinosv3").is_none(), "{stored}");
}

/// The desktop's Coinos setup plan reads the export as the import would,
/// writes nothing, and names the on-chain rows a descriptor wallet could
/// explain (docs/reference/coinos.md#desktop-setup).
#[test]
fn coinosv3_plan_counts_the_import_and_names_its_onchain_rows() {
    let conn = book();
    let file =
        std::env::temp_dir().join(format!("kassiber-coinosv3-plan-{}.csv", std::process::id()));
    std::fs::write(&file, SAMPLE).unwrap();
    let path = file.to_string_lossy().into_owned();
    let plan = crate::file_import::coinosv3_plan(&conn, "p", &path).unwrap();
    assert_eq!((plan.rows, plan.held, plan.savings), (11, 1, 5));
    assert_eq!(
        get(&dict([("s", plan.skipped.clone())]), "s"),
        r#"{"pending": 1, "savings": 5}"#
    );
    let txids: Vec<(&str, &str)> = plan
        .chain
        .iter()
        .map(|[txid, direction, ..]| (&txid[..8], direction.as_str()))
        .collect();
    assert_eq!(
        txids,
        [
            ("e268b9b4", "inbound"),
            ("732991d3", "outbound"),
            ("4787030a", "outbound")
        ]
    );
    assert_eq!(plan.chain[0][3], "0.000995");
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    // The book's network is checked as the import checks it.
    bind(&conn, "regtest");
    let error = crate::file_import::coinosv3_plan(&conn, "p", &path)
        .err()
        .unwrap();
    assert_eq!(error.code, "book_network_mismatch");
    std::fs::remove_file(&file).unwrap();
}
