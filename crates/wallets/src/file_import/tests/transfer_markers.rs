//! The provider wallet kind and the shared transfer markers importers store
//! for the exchange-transfer links (docs/reference/imports.md#exchange-wallets-and-transfer-markers).
use super::*;
use crate::file_import::markers;

const MAIN: &str = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
const REGTEST: &str = "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080";
const TWENTYONE: &str = "id,transaction_date,buy_asset,buy_amount,sell_asset,sell_amount,fee_asset,fee_amount,transaction_type,note\nout,02.01.2022,,,BTC,0.001,BTC,0.00001,withdrawal,send\n";
const STRIKE: &str = "Reference,Date & Time (UTC),Transaction Type,Amount BTC,Fee BTC,Destination,Transaction Hash\n";
const RIVER: &str =
    "Date,Sent Amount,Sent Currency,Received Amount,Received Currency,Destination,Source\n";

/// Each stored row's raw object, by external id.
fn raws(conn: &Connection) -> BTreeMap<String, Json> {
    conn.prepare("SELECT external_id, raw_json FROM transactions")
        .unwrap()
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(|row| {
            let (id, raw) = row.unwrap();
            (id, serde_json::from_str(&raw).unwrap())
        })
        .collect()
}

/// The fixture with the account a created provider wallet joins.
fn book() -> Connection {
    let conn = fixture();
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR';
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,asset,created_at) VALUES('treasury','ws','p','treasury','Treasury','asset','BTC','fixed');").unwrap();
    conn
}

fn bind(conn: &Connection, environment: &str) {
    conn.execute("INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env',?,'[]','[]','','2025-01-01')", [environment]).unwrap();
}

/// A provider's rows never land in another platform's wallet: not one named
/// with `--wallet`, not one that only carries the provider's label, and not
/// a generic wallet the owner bound to another platform. Nothing is written;
/// once the label is free the import creates the provider's wallet. A
/// wallet of no platform (an unbound `custom` import wallet) takes the rows,
/// as it always did. A file the importer cannot read refuses first, as the
/// reference did; the wallet is checked once the rows are read.
#[test]
fn provider_rows_refuse_another_platforms_wallet() {
    let conn = book();
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('labelled','ws','p','21bitcoin','kraken','{}','2025-01-01');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('bound','ws','p','Bound','custom','{\"exchange_platform_binding\":\"kraken\"}','2025-01-01');
        INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('generic','ws','p','Generic','custom','{}','2025-01-01');").unwrap();
    for wallet in ["", "21bitcoin"] {
        let error = import_into(&conn, "id,note\nx,y\n", Format::TwentyOne, wallet).unwrap_err();
        assert!(
            error
                .message
                .starts_with("21bitcoin CSV is missing required columns"),
            "{error:?}"
        );
    }
    for wallet in ["", "21bitcoin"] {
        let error = import_into(&conn, TWENTYONE, Format::TwentyOne, wallet).unwrap_err();
        assert_eq!(
            (&*error.code, &*error.message),
            (
                "wallet_kind_mismatch",
                "21bitcoin rows import into a 21bitcoin wallet; '21bitcoin' is a kraken wallet"
            )
        );
        let hint = error.hint.unwrap();
        assert!(hint.contains("wallets update --wallet <wallet> --label <new label>"));
        assert!(hint.contains("of another platform is not reused"), "{hint}");
    }
    let error = import_into(&conn, TWENTYONE, Format::TwentyOne, "Bound").unwrap_err();
    assert_eq!(
        error.message,
        "21bitcoin rows import into a 21bitcoin wallet; 'Bound' is a custom wallet bound to kraken"
    );
    // River and Binance's history are imported into a named wallet only.
    let error = import_into(
        &conn,
        &format!("{RIVER}2025-01-02,0.001,BTC,,,{MAIN},\n"),
        Format::River,
        "21bitcoin",
    )
    .unwrap_err();
    assert_eq!(
        error.message,
        "River rows import into a river wallet; '21bitcoin' is a kraken wallet"
    );
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM import_batches"), 0);
    // An unbound generic wallet takes them.
    import_into(&conn, TWENTYONE, Format::TwentyOne, "Generic").unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE wallet_id='generic'"
        ),
        1
    );
    conn.execute(
        "UPDATE wallets SET label='old 21bitcoin' WHERE id='labelled'",
        [],
    )
    .unwrap();
    let duplicate = import_into(&conn, TWENTYONE, Format::TwentyOne, "").unwrap();
    assert_eq!(
        kassiber_envelope::get(&duplicate, "already_in_book"),
        Some(&Py::from(1))
    );
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    let fresh = TWENTYONE.replace("out,02.01.2022", "other,03.01.2022");
    import_into(&conn, &fresh, Format::TwentyOne, "").unwrap();
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.kind='21bitcoin' AND w.label='21bitcoin'"), 1);
}

/// A date without a clock is marked as known only to the day, in the
/// shared step (a generic CSV into an exchange's wallet or a generic wallet
/// bound to one) and from 21bitcoin's own reader; a time of day is not, and
/// nor is a row of a wallet the exchange-transfer links never read (an
/// unbound generic wallet).
#[test]
fn a_date_without_a_clock_is_marked_day_precision() {
    let conn = book();
    let csv = "txid,date,direction,asset,amount\nday,2025-01-15,inbound,BTC,0.001\nclock,2025-01-15T10:00:00Z,inbound,BTC,0.002\n";
    import_into(&conn, csv, Format::Csv, "Source").unwrap();
    assert_eq!(raws(&conn)["day"].get(TIME_PRECISION), None);
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('stamp','ws','p','Stamp','bitstamp','{}','2025-01-01');").unwrap();
    import_into(
        &conn,
        &csv.replace("day,", "day2,").replace("clock,", "clock2,"),
        Format::Csv,
        "Stamp",
    )
    .unwrap();
    let raw = raws(&conn);
    assert_eq!(raw["day2"][TIME_PRECISION], "day");
    assert_eq!(raw["clock2"].get(TIME_PRECISION), None);
    // A generic wallet the owner bound to a platform is read as that
    // platform's, so its rows take the markers too.
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('bound','ws','p','Bound','custom','{\"exchange_platform_binding\":\"bitstamp\"}','2025-01-01');").unwrap();
    import_into(
        &conn,
        &csv.replace("day,", "day3,").replace("clock,", "clock3,"),
        Format::Csv,
        "Bound",
    )
    .unwrap();
    let raw = raws(&conn);
    assert_eq!(raw["day3"][TIME_PRECISION], "day");
    assert_eq!(raw["clock3"].get(TIME_PRECISION), None);
    import_into(
        &conn,
        &format!("{TWENTYONE}in,03.01.2022 10:11:12,BTC,0.002,,,BTC,0,deposit,receive\n"),
        Format::TwentyOne,
        "",
    )
    .unwrap();
    let raw = raws(&conn);
    assert_eq!(raw["21bitcoin:out"][TIME_PRECISION], "day");
    assert_eq!(raw["21bitcoin:in"].get(TIME_PRECISION), None);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE external_id='21bitcoin:out' AND occurred_at='2022-01-02T00:00:00Z'"), 1);
}

/// The day marker follows the time the row keeps. A re-import whose date
/// the book does not take (`corrections_ignored`) but whose other fields
/// update the row keeps the stored row's marker state: a stored time of day
/// gains no marker from a dated file, and a stored day keeps its marker
/// when the file names a clock. A re-import of the same day adds the marker
/// a row stored before it existed.
#[test]
fn a_reimport_keeping_the_stored_time_keeps_its_day_marker() {
    let conn = book();
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('stamp','ws','p','Stamp','bitstamp','{}','2025-01-01');").unwrap();
    let head = "txid,date,direction,asset,amount,description\n";
    import_into(
        &conn,
        &format!("{head}clock,2025-01-15T10:00:00Z,inbound,BTC,0.001,\nday,2025-01-15,inbound,BTC,0.002,\nold,2025-01-15,inbound,BTC,0.003,\n"),
        Format::Csv,
        "Stamp",
    )
    .unwrap();
    // A row an earlier build stored without the marker.
    conn.execute(
        "UPDATE transactions SET raw_json=json_remove(raw_json,'$._kassiber_time_precision') WHERE external_id='old'",
        [],
    )
    .unwrap();
    import_into(
        &conn,
        &format!("{head}clock,2025-01-16,inbound,BTC,0.001,later\nday,2025-01-15T10:00:00Z,inbound,BTC,0.002,later\nold,2025-01-15,inbound,BTC,0.003,later\n"),
        Format::Csv,
        "Stamp",
    )
    .unwrap();
    let raw = raws(&conn);
    assert_eq!(raw["clock"].get(TIME_PRECISION), None, "{:?}", raw["clock"]);
    assert_eq!(raw["day"][TIME_PRECISION], "day");
    assert_eq!(raw["old"][TIME_PRECISION], "day");
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE description='later' AND (external_id,occurred_at) IN (VALUES('clock','2025-01-15T10:00:00Z'),('day','2025-01-15T00:00:00Z'),('old','2025-01-15T00:00:00Z'))"
        ),
        3
    );
}

/// A dated withdrawal imported into a generic wallet before the owner bound
/// it to River gains its destination address and its day marker together on
/// one re-import of the same file: the address does not leave the day out.
#[test]
fn a_reimport_after_binding_learns_the_address_and_the_day_together() {
    let conn = book();
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('generic','ws','p','Generic','custom','{}','2025-01-01');").unwrap();
    let stored = |conn: &Connection| -> Vec<Json> {
        conn.prepare("SELECT raw_json FROM transactions")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|raw| serde_json::from_str(&raw.unwrap()).unwrap())
            .collect()
    };
    let csv = format!("{RIVER}2025-01-15,0.001,BTC,,,{MAIN},\n");
    import_into(&conn, &csv, Format::River, "Generic").unwrap();
    let raw = stored(&conn);
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].get(markers::ADDRESS), None, "{raw:?}");
    assert_eq!(raw[0].get(TIME_PRECISION), None);
    conn.execute(
        "UPDATE wallets SET config_json='{\"exchange_platform_binding\":\"river\"}' WHERE id='generic'",
        [],
    )
    .unwrap();
    import_into(&conn, &csv, Format::River, "Generic").unwrap();
    let raw = stored(&conn);
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0][markers::ADDRESS], MAIN, "{raw:?}");
    assert_eq!(raw[0][TIME_PRECISION], "day");
}

/// Strike: a withdrawal's Bitcoin address is kept; a Lightning address or
/// LNURL is Lightning and a username a Strike-internal transfer, unless a
/// transaction hash names the move. A hash on a payment to a Lightning
/// address is its payment hash, never a chain transaction id.
#[test]
fn strike_destinations_mark_address_or_rail() {
    let conn = book();
    let rows = [
        format!("chain,Mar 09 2026 10:00:00,Send,-0.001,0.00001,{MAIN},"),
        "lnaddr,Mar 09 2026 11:00:00,Send,-0.001,0,alice@example.com,".to_owned(),
        "lnurl,Mar 09 2026 11:30:00,Send,-0.001,0,LNURL1DP68GURN8GHJ7,".to_owned(),
        "invoice,Mar 09 2026 11:40:00,Receive,0.001,0,LNBC1invoice,".to_owned(),
        "user,Mar 09 2026 12:00:00,Send,-0.001,0,satoshi,".to_owned(),
        "received,Mar 09 2026 13:00:00,Receive,0.001,0,satoshi,".to_owned(),
        format!(
            "hashed,Mar 09 2026 14:00:00,Send,-0.001,0,satoshi,{}",
            "ab".repeat(32)
        ),
        format!(
            "lnhash,Mar 09 2026 15:00:00,Send,-0.001,0,alice@example.com,{}",
            "cd".repeat(32)
        ),
    ];
    import_kind(
        &conn,
        &format!("{STRIKE}{}\n", rows.join("\n")),
        Format::Strike,
    )
    .unwrap();
    let raw = raws(&conn);
    let marks = |id: &str| {
        (
            raw[id].get(markers::ADDRESS).cloned(),
            raw[id].get(markers::RAIL).cloned(),
        )
    };
    assert_eq!(marks("strike:chain"), (Some(json!(MAIN)), None));
    assert_eq!(marks("strike:lnaddr"), (None, Some(json!("lightning"))));
    assert_eq!(marks("strike:lnurl"), (None, Some(json!("lightning"))));
    assert_eq!(marks("strike:user"), (None, Some(json!("internal"))));
    assert_eq!(marks("strike:received"), (None, None));
    assert_eq!(marks(&"ab".repeat(32)), (None, None));
    assert_eq!(marks("strike:lnhash"), (None, None));
    assert_eq!(raw["strike:lnhash"]["_strike_lightning"], json!(true));
    // With no hash or payment type, only the invoice identifies the rail.
    assert_eq!(raw["strike:invoice"]["_strike_lightning"], json!(true));
    let payment_hash: String = conn
        .query_row(
            "SELECT payment_hash FROM transactions WHERE external_id = 'strike:lnhash'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(payment_hash, "cd".repeat(32));
}

/// River: an untagged one-sided row to or from a Bitcoin address is a
/// withdrawal or deposit; only the withdrawal keeps the address. Other
/// untagged rows stay `river_activity`; a Lightning address is Lightning.
#[test]
fn river_untagged_movements_and_destinations() {
    let conn = book();
    let content = format!("{RIVER}2025-01-02 10:00:00,0.001,BTC,,,{MAIN},\n2025-01-03 10:00:00,,,0.002,BTC,,{MAIN}\n2025-01-04 10:00:00,0.003,BTC,,,,\n2025-01-05 10:00:00,0.004,BTC,,,bob@example.com,\n2025-01-06 10:00:00,0.005,BTC,0.005,BTC,{MAIN},{MAIN}\n");
    import_kind(&conn, &content, Format::River).unwrap();
    let stored: Vec<(String, i64, String)> = conn
        .prepare("SELECT kind, amount, raw_json FROM transactions ORDER BY amount")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let kinds: Vec<&str> = stored.iter().map(|(kind, _, _)| kind.as_str()).collect();
    // Both BTC legs on one row are ambiguous: never a movement.
    assert_eq!(
        kinds,
        [
            "withdrawal",
            "deposit",
            "river_activity",
            "river_activity",
            "river_activity"
        ]
    );
    let raw: Vec<Json> = stored
        .iter()
        .map(|(_, _, raw)| serde_json::from_str(raw).unwrap())
        .collect();
    assert_eq!(raw[0][markers::ADDRESS], MAIN);
    assert_eq!(raw[1].get(markers::ADDRESS), None);
    assert_eq!(raw[3][markers::RAIL], "lightning");
    assert_eq!(raw[3].get(markers::ADDRESS), None);
}

/// An address is kept only when it belongs to the book's network: mainnet
/// without a binding, regtest in a regtest book.
#[test]
fn addresses_of_another_network_are_dropped() {
    let send =
        |address: &str| format!("{STRIKE}chain,Mar 09 2026 10:00:00,Send,-0.001,0,{address},\n");
    let conn = book();
    import_kind(&conn, &send(REGTEST), Format::Strike).unwrap();
    let raw = raws(&conn);
    assert_eq!(raw["strike:chain"].get(markers::ADDRESS), None);
    // Not a Bitcoin address of this network, but still a Bitcoin address:
    // never an internal transfer.
    assert_eq!(raw["strike:chain"].get(markers::RAIL), None);
    let conn = book();
    bind(&conn, "regtest");
    import_kind(&conn, &send(REGTEST), Format::Strike).unwrap();
    assert_eq!(raws(&conn)["strike:chain"][markers::ADDRESS], REGTEST);
}

/// Bitcoin.de keeps a payout's `BTC-Adresse`, not a deposit's.
#[test]
fn bitcoinde_payout_address_is_kept() {
    let conn = book();
    let content = super::bitcoinde_csv::BITCOINDE_CSV
        .replace("bc1qsyntheticpayoutaddress000000000000000", MAIN)
        .replace("bc1qsyntheticdepositaddress00000000000000", MAIN);
    import_into(&conn, &content, Format::Bitcoinde, "").unwrap();
    let kept: Vec<(String, String)> = conn
        .prepare(
            "SELECT kind, raw_json FROM transactions WHERE raw_json LIKE '%_kassiber_address%'",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].0, "withdrawal");
    let raw: Json = serde_json::from_str(&kept[0].1).unwrap();
    assert_eq!(raw[markers::ADDRESS], MAIN);
}

/// In a book without a network binding only a mainnet address counts: an
/// untagged River send to a regtest address stays `river_activity` and keeps
/// no address, so it never becomes an eligible withdrawal.
#[test]
fn river_needs_an_address_of_the_books_network() {
    let send = format!("{RIVER}2025-01-02 10:00:00,0.001,BTC,,,{REGTEST},\n");
    let conn = book();
    import_kind(&conn, &send, Format::River).unwrap();
    let (kind, raw): (String, String) = conn
        .query_row("SELECT kind, raw_json FROM transactions", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(kind, "river_activity");
    assert!(!raw.contains(markers::ADDRESS), "{raw}");
    let conn = book();
    bind(&conn, "regtest");
    import_kind(&conn, &send, Format::River).unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE kind='withdrawal'"
        ),
        1
    );
}

/// A JSON row dated by an integer (`20250115`) is known only to the day; a
/// clockless row whose raw value is not an object cannot carry the marker
/// and is refused rather than read as an exact instant.
#[test]
fn json_day_only_shapes_are_marked_or_refused() {
    let conn = book();
    conn.execute_batch("UPDATE wallets SET kind='bitstamp' WHERE label='Source'")
        .unwrap();
    let json_rows =
        r#"[{"txid":"int","date":20250115,"direction":"inbound","asset":"BTC","amount":"0.001"}]"#;
    import_into(&conn, json_rows, Format::Json, "Source").unwrap();
    assert_eq!(raws(&conn)["int"][TIME_PRECISION], "day");
    let opaque = r#"[{"txid":"opaque","date":"2025-01-16","direction":"inbound","asset":"BTC","amount":"0.002","raw_json":[1,2]}]"#;
    let error = import_into(&conn, opaque, Format::Json, "Source").unwrap_err();
    assert!(error.message.contains("date without a time"), "{error:?}");
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE external_id='opaque'"
        ),
        0
    );
}

/// An import sent to the wallet holding the Bitcoin.de account
/// (`exchange_api::account_wallet`) marks its rows for that wallet, not for
/// the platform-less wallet it named: a payout address of another network
/// than the book's is not kept.
#[test]
fn a_redirected_import_marks_rows_for_the_wallet_that_holds_the_account() {
    let conn = book();
    conn.execute_batch("INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('plain','ws','p','Plain','custom','{}','2025-01-01');").unwrap();
    let content = super::bitcoinde_csv::BITCOINDE_CSV
        .replace("bc1qsyntheticpayoutaddress000000000000000", REGTEST)
        .replace("bc1qsyntheticdepositaddress00000000000000", MAIN);
    // The statement up to the day before the payout (newest first), then
    // the one that adds the payout and its network fee.
    let lines: Vec<&str> = content.lines().collect();
    let earlier = |from: usize| format!("{}\n{}\n", lines[0], lines[from..].join("\n"));
    import_into(&conn, &earlier(5), Format::Bitcoinde, "").unwrap();
    let result = import_into(&conn, &earlier(3), Format::Bitcoinde, "Plain").unwrap();
    let merged = kassiber_envelope::get(&result, "merged_into").unwrap();
    assert_eq!(
        kassiber_envelope::get(merged, "wallet"),
        Some(&s("Bitcoin.de")),
        "{result:?}"
    );
    let (wallet, raw): (String, String) = conn
        .query_row(
            "SELECT w.label, t.raw_json FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.kind='withdrawal'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(wallet, "Bitcoin.de");
    let raw: Json = serde_json::from_str(&raw).unwrap();
    assert_eq!(raw.get(markers::ADDRESS), None, "{raw}");
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE wallet_id='plain'"
        ),
        0
    );
}
