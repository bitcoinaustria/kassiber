//! Bitpanda's transaction history CSV through the exchange contract
//! (docs/reference/bitpanda.md#csv-export). Synthetic rows; the layout
//! follows real exports.
use super::*;

/// The lines above the header, naming the owner.
const OWNER: &str =
    "Disclaimer: All data is without guarantee, errors and changes are reserved.;;;;;;;;;;;;;;;;;\r
PRIVATE PERSON, 1990-01-02;;;;;;;;;;;;;;;;;\r
private@example.org;;;;;;;;;;;;;;;;;\r
Account opened at: 2019-01-01T00:00:00+01:00;;;;;;;;;;;;;;;;;\r
Venue: Bitpanda;;;;;;;;;;;;;;;;;\r\n";
const HEADER: &str = "Transaction ID;Timestamp;Transaction Type;In/Out;Amount Fiat;Fiat;Amount Asset;Asset;Asset market price;Asset market price currency;Asset class;Product ID;Fee;Fee asset;Fee percent;Spread;Spread Currency;Tax Fiat";

const DEPOSIT: &str = "F01;2024-01-02T10:00:00+01:00;deposit;incoming;1000.00;EUR;-;EUR;-;-;Fiat;-;2.00000000;EUR;-;-;-;0.00";
const BUY: &str = "T02;2024-01-02T10:05:00+01:00;buy;outgoing;400.00;EUR;0.01000000;BTC;40000.00;EUR;Cryptocurrency;1;-;-;-;-;-;0.00";
const BUY_ETH: &str = "T03;2024-01-02T10:06:00+01:00;buy;outgoing;500.00;EUR;0.25000000;ETH;2000.00;EUR;Cryptocurrency;5;-;-;-;-;-;0.00";
const SWAP: [&str; 2] = [
    "T04;2024-02-01T09:00:00+01:00;sell;incoming;250.00;EUR;0.12500000;ETH;2000.00;EUR;Cryptocurrency;5;-;-;-;-;-;0.00",
    "T05;2024-02-01T09:00:01+01:00;buy;outgoing;250.00;EUR;0.00500000;BTC;50000.00;EUR;Cryptocurrency;1;-;-;-;-;-;0.00",
];
const REWARD: &str = "06;2024-03-01T10:00:00+01:00;reward;incoming;0.60;EUR;0.00001000;BTC;60000.00;EUR;Cryptocurrency;1;-;-;-;-;-";
const TRANSFER: &str = "07;2024-03-02T10:00:00+01:00;transfer;incoming;60.00;EUR;0.00100000;BTC;60000.00;EUR;Cryptocurrency;1;-;-;-;-;-;-";
const STAKE: [&str; 2] = [
    "08;2024-03-03T10:00:00+01:00;transfer(stake);incoming;200.00;EUR;0.10000000;ETH;2000.00;EUR;Cryptocurrency;5;-;-;-;-;-;-",
    "09;2024-03-03T10:00:01+01:00;transfer;outgoing;200.00;EUR;0.10000000;ETH;2000.00;EUR;Cryptocurrency;5;-;-;-;-;-;-",
];
const SELL: &str = "T10;2024-07-01T10:00:00+02:00;sell;incoming;120.00;EUR;0.00200000;BTC;60000.00;EUR;Cryptocurrency;1;-;-;-;-;-;0.00";
const WITHDRAWAL: &str = "C11;2024-07-02T10:00:00+02:00;withdrawal;outgoing;0;EUR;0.01395000;BTC;0.00;-;Cryptocurrency;1;0.00006000;BTC;-;-;-;-";
const RECEIVED: &str = "C12;2024-07-03T10:00:00+02:00;deposit;incoming;60.00;EUR;0.00100000;BTC;60000.00;EUR;Cryptocurrency;1;0.00000000;BTC;-;-;-;-";
const GOLD: &str = "T13;2024-07-04T10:00:00+02:00;buy;outgoing;70.00;EUR;1.00000000;XAU;70.00;EUR;Metal;28;-;-;-;-;-;0.00";

fn csv(rows: &[&str]) -> String {
    format!("{OWNER}{HEADER}\r\n{}\r\n", rows.join("\r\n"))
}

fn history() -> String {
    let mut rows = vec![DEPOSIT, BUY, BUY_ETH];
    rows.extend(SWAP);
    rows.extend([REWARD, TRANSFER]);
    rows.extend(STAKE);
    rows.extend([SELL, WITHDRAWAL, RECEIVED, GOLD]);
    csv(&rows)
}

/// A book whose `Source` wallet is Bitpanda's, in `scope`.
fn book(scope: &str) -> Connection {
    let conn = fixture();
    provider_source(&conn, Format::Bitpanda);
    conn.execute_batch("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'")
        .unwrap();
    assets::Scope::parse(scope)
        .unwrap()
        .store(&conn, "p", "wallet")
        .unwrap();
    conn
}

fn load(conn: &Connection, content: &str) -> Result<Py, AppError> {
    import_into(conn, content, Format::Bitpanda, "Source")
}

fn stored(conn: &Connection) -> Vec<String> {
    conn.prepare("SELECT external_id||' '||asset||' '||direction||' '||kind||' '||amount||' fee='||fee||' '||COALESCE(fiat_currency||' '||CAST(fiat_value_exact AS TEXT),'unpriced')||' '||occurred_at FROM transactions ORDER BY occurred_at, external_id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn field(result: &Py, key: &str) -> String {
    kassiber_pyjson::dumps(
        kassiber_envelope::get(result, key).unwrap_or(&Py::Null),
        &Default::default(),
    )
    .unwrap()
}

const BUY_ROW: &str =
    "bitpanda:csv:T02 BTC inbound buy 1000000000 fee=0 EUR 400.00 2024-01-02T09:05:00Z";
const BTC_ROWS: [&str; 5] = [
    "bitpanda:csv:06 BTC inbound income 1000000 fee=0 EUR 0.6000000000 2024-03-01T09:00:00Z",
    "bitpanda:csv:07 BTC inbound unclassified_movement 100000000 fee=0 EUR 60.0000000000 2024-03-02T09:00:00Z",
    "bitpanda:csv:T10 BTC outbound sell 200000000 fee=0 EUR 120.00 2024-07-01T08:00:00Z",
    "bitpanda:csv:C11 BTC outbound withdrawal 1395000000 fee=6000000 unpriced 2024-07-02T08:00:00Z",
    "bitpanda:csv:C12 BTC inbound deposit 100000000 fee=0 EUR 60.0000000000 2024-07-03T08:00:00Z",
];

#[test]
fn bitpanda_csv_books_every_row_type_and_pairs_a_swap() {
    let conn = book("crypto");
    let result = load(&conn, &history()).unwrap();
    let mut expected = vec![
        BUY_ROW,
        "bitpanda:csv:T03 ETH inbound buy 25000000000 fee=0 EUR 500.00 2024-01-02T09:06:00Z",
        "bitpanda:csv:T04 ETH outbound swap 12500000000 fee=0 EUR 250.00 2024-02-01T08:00:00Z",
        "bitpanda:csv:T05 BTC inbound swap 500000000 fee=0 EUR 250.00 2024-02-01T08:00:01Z",
    ];
    expected.extend(BTC_ROWS);
    assert_eq!(stored(&conn), expected);
    assert_eq!(field(&result, "swap_pairs"), "1");
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws",
        profile_id: "p",
    };
    let pairs = kassiber_transfers::transaction_pairs(&conn, &scope).unwrap();
    assert_eq!(pairs.len(), 1);
    assert!(field(&result, "assets").contains(r#""excluded": {"XAU": 1}"#));
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE pricing_method='bitpanda_csv' AND pricing_quality='exact' AND pricing_provider='Bitpanda'"), 5);
    // The owner's name and address above the header are stored nowhere.
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions WHERE raw_json LIKE '%PRIVATE%' OR raw_json LIKE '%example.org%'"), 0);
    // The same export again, or with commas and quotes, adds nothing.
    let quoted = history()
        .lines()
        .map(|line| {
            let cells: Vec<String> = line.split(';').map(|c| format!("\"{c}\"")).collect();
            cells.join(",")
        })
        .collect::<Vec<_>>()
        .join("\n");
    for again in [history(), format!("\u{feff}{quoted}")] {
        assert_eq!(field(&load(&conn, &again).unwrap(), "imported"), "0");
    }
    assert_eq!(stored(&conn), expected);
}

#[test]
fn bitpanda_csv_uses_movement_quotes_only_as_market_samples() {
    let conn = book("crypto");
    let stable = "S1;2024-01-02T10:00:00+01:00;deposit;incoming;90.00;EUR;100;USDC;0.90;EUR;Cryptocurrency;7;-;-;-;-;-;-";
    let reward = "S2;2024-01-03T10:00:00+01:00;reward;incoming;0.00;EUR;0.001;SOL;1.23;EUR;Cryptocurrency;8;-;-;-;-;-;-";
    let only_total = RECEIVED.replace("60000.00;EUR", "-;-");
    let with_fee = WITHDRAWAL.replace("0.00;-;", "60000.00;EUR;");
    load(&conn, &csv(&[stable, reward, &only_total, &with_fee])).unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE pricing_source_kind='fmv_provider'
        AND pricing_quality='provider_sample' AND pricing_provider='Bitpanda'
        AND pricing_method='bitpanda_csv_market' AND pricing_timestamp=occurred_at
        AND pricing_pair=asset||'-EUR' AND fiat_currency='EUR'"
        ),
        4
    );
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE
        (asset='USDC' AND fiat_rate_exact='0.90' AND fiat_value=90)
        OR (asset='SOL' AND fiat_value_exact='0.00123')
        OR (kind='deposit' AND asset='BTC' AND fiat_rate=60000 AND fiat_value_exact='60.00')
        OR (kind='withdrawal' AND fee=6000000 AND fiat_value=837)"
        ),
        4
    );
}

#[test]
fn bitpanda_csv_does_not_guess_a_missing_or_conflicting_quote() {
    let conn = book("crypto");
    let rows = [
        RECEIVED.replace("EUR", "USD"),
        RECEIVED.replace("60.00;EUR", "62.00;EUR"),
        RECEIVED
            .replace("60.00;EUR", "-;-")
            .replace("60000.00", "-1"),
        RECEIVED
            .replace("60.00;EUR", "-;-")
            .replace("60000.00", "0"),
        RECEIVED
            .replace("60.00;EUR", "-;-")
            .replace("60000.00", "10000000000000000000"),
    ];
    let rows: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| row.replace("C12;", &format!("C{i};")))
        .collect();
    load(
        &conn,
        &csv(&rows.iter().map(String::as_str).collect::<Vec<_>>()),
    )
    .unwrap();
    assert_eq!(
        scalar(
            &conn,
            "SELECT count(*) FROM transactions WHERE fiat_rate IS NULL
        AND fiat_value IS NULL AND pricing_source_kind IS NULL"
        ),
        5
    );
}

#[test]
fn bitpanda_csv_reads_bitcoin_the_same_in_a_bitcoin_wallet() {
    let conn = book("bitcoin");
    // A type Kassiber does not map in another coin only counts.
    let other = "X1;2024-08-01T10:00:00+02:00;airdrop;incoming;1.00;EUR;?;ADA;1.00;EUR;Cryptocurrency;22;-;-;-;-;-;-";
    let rows = history().replace(&format!("{}\r\n", SWAP.join("\r\n")), "") + other + "\r\n";
    let result = load(&conn, &rows).unwrap();
    let mut expected = vec![BUY_ROW];
    expected.extend(BTC_ROWS);
    assert_eq!(stored(&conn), expected);
    assert!(field(&result, "assets").contains(r#""skipped": {"ADA": 1, "ETH": 3}"#));

    let error = load(&book("bitcoin"), &csv(&SWAP)).unwrap_err();
    assert!(
        error.message.contains("is a swap of ETH for BTC"),
        "{}",
        error.message
    );
    assert!(error.hint.unwrap().contains(r#"{"asset_scope": "crypto"}"#));
}

#[test]
fn bitpanda_csv_pairs_swaps_only_when_their_cash_matches() {
    let row = |id: &str, second: u32, kind: &str, cash: &str, asset: &str| {
        let way = if kind == "buy" {
            "outgoing"
        } else {
            "incoming"
        };
        format!("{id};2024-02-01T09:00:0{second}+01:00;{kind};{way};{cash};EUR;1.00000000;{asset};1.00;EUR;Cryptocurrency;1;-;-;-;-;-;0.00")
    };
    let load_rows = |rows: &[String]| {
        let conn = book("crypto");
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        load(&conn, &csv(&rows)).map(|result| (field(&result, "swap_pairs"), stored(&conn)))
    };
    // Two swaps in one second, the newest row first.
    let (pairs, rows) = load_rows(&[
        row("d", 0, "buy", "20.00", "SOL"),
        row("c", 0, "sell", "20.00", "ADA"),
        row("b", 0, "buy", "10.00", "BTC"),
        row("a", 0, "sell", "10.00", "ETH"),
    ])
    .unwrap();
    assert_eq!((pairs.as_str(), rows.len()), ("2", 4));
    // Three seconds apart they are two trades.
    let (pairs, rows) = load_rows(&[
        row("a", 0, "sell", "10.00", "ETH"),
        row("b", 3, "buy", "10.00", "BTC"),
    ])
    .unwrap();
    assert_eq!(pairs, "0");
    assert!(rows[0].contains(" sell ") && rows[1].contains(" buy "));
    // Another amount, or two buys that fit, leave it open.
    for others in [
        vec![row("b", 0, "buy", "9.99", "BTC")],
        vec![
            row("b", 0, "buy", "10.00", "BTC"),
            row("c", 1, "buy", "10.00", "SOL"),
        ],
    ] {
        let mut rows = vec![row("a", 0, "sell", "10.00", "ETH")];
        rows.extend(others);
        let error = load_rows(&rows).unwrap_err();
        assert!(
            error.message.contains("whether they are one swap"),
            "{}",
            error.message
        );
    }
    // Cash Plus is a fund, not a coin: selling into it is a sale for cash.
    let (pairs, rows) = load_rows(&[
        row("a", 0, "sell", "10.00", "BTC"),
        row("b", 0, "buy", "10.00", "BCPEUR"),
    ])
    .unwrap();
    assert_eq!((pairs.as_str(), rows.len()), ("0", 1));
    assert!(rows[0].contains(" sell ") && rows[0].contains("EUR 10"));
}

#[test]
fn bitpanda_csv_holds_a_plain_transfer_it_cannot_explain() {
    // Without its stake row the outgoing leg is a transfer of unknown nature.
    let conn = book("crypto");
    load(&conn, &csv(&[STAKE[1]])).unwrap();
    assert_eq!(
        stored(&conn),
        ["bitpanda:csv:09 ETH outbound unclassified_movement 10000000000 fee=0 EUR 200.0000000000 2024-03-03T09:00:01Z"]
    );
    assert_eq!(unclassified::quarantines(&conn, "p").unwrap().len(), 1);
    // Another amount is not the stake row's other side.
    let conn = book("crypto");
    let other = STAKE[1].replace("0.10000000", "0.10000001");
    load(&conn, &csv(&[STAKE[0], &other])).unwrap();
    assert_eq!(stored(&conn).len(), 1);
}

#[test]
fn bitpanda_csv_refuses_what_it_cannot_read_by_name() {
    let changed = |row: &str, from: &str, to: &str| {
        assert!(row.contains(from), "{row}");
        row.replacen(from, to, 1)
    };
    for (row, reason) in [
        (
            changed(BUY, ";1;-;-;-;", ";1;5.96;EUR;1.49;"),
            "charges a fee of 5.96 EUR",
        ),
        (changed(BUY, ";buy;", ";sell;"), "contradicts its type"),
        (changed(BUY, "400.00", "-"), "has no cash amount"),
        (changed(BUY, "400.00", "400,00"), "has no cash amount"),
        (
            changed(BUY, "0.01000000", "0.010000000001"),
            "not an exact positive amount",
        ),
        (
            changed(BUY, "0.01000000", "0"),
            "not an exact positive amount",
        ),
        (
            changed(WITHDRAWAL, "0.00006000;BTC", "-;-"),
            "does not state its fee",
        ),
        (
            changed(WITHDRAWAL, "0.00006000;BTC", "1.00;BEST"),
            "does not state its fee",
        ),
        (
            changed(WITHDRAWAL, "0.00006000", "0.000060000001"),
            "finer than 1 msat",
        ),
        (
            changed(WITHDRAWAL, "outgoing", "incoming"),
            "contradicts its type",
        ),
        (
            changed(RECEIVED, "0.00000000;BTC", "0.00000100;BTC"),
            "charges a fee of",
        ),
        (
            changed(REWARD, ";reward;", ";airdrop;"),
            "has a type Kassiber does not map",
        ),
        (
            changed(TRANSFER, "incoming", "sideways"),
            "contradicts its type",
        ),
        (changed(BUY, "+01:00", ""), "Timestamp without a readable"),
        (changed(BUY, "Cryptocurrency", "-"), "no Asset class"),
        (changed(BUY, "T02", "-"), "without a Transaction ID"),
        (
            format!("{BUY}\r\n{}", changed(BUY, "400.00", "401.00")),
            "repeats an ID",
        ),
        (format!("{BUY};extra"), "does not have the header's columns"),
        (
            "T02;2024-01-02T10:05:00+01:00;buy;outgoing;400.00;EUR;0.01;BTC;1;EUR;Cryptocurrency"
                .into(),
            "does not have the header's columns",
        ),
    ] {
        let conn = book("bitcoin");
        let error = load(&conn, &csv(&[&row])).unwrap_err();
        assert_eq!(error.code, "validation", "{row}");
        assert!(error.message.contains(reason), "{row}: {}", error.message);
        assert!(stored(&conn).is_empty());
    }
    for (content, reason) in [
        (
            "ID,Type,In/Out,Amount Fiat,Fee,Fiat,Amount Asset,Asset,Status,Created at\n".to_owned(),
            "not Bitpanda's transaction history",
        ),
        (
            csv(&[BUY]).replace(";Asset class;", ";Class;"),
            "missing required columns: Asset class",
        ),
    ] {
        let error = load(&book("bitcoin"), &content).unwrap_err();
        assert!(error.message.contains(reason), "{}", error.message);
    }
}

#[test]
fn bitpanda_csv_refuses_a_sale_with_withheld_tax() {
    let taxed = format!("{}12.34", SELL.strip_suffix("0.00").unwrap());
    let error = load(&book("bitcoin"), &csv(&[&taxed])).unwrap_err();
    assert!(
        error.message.contains("withholds tax (12.34)"),
        "{}",
        error.message
    );
}

#[test]
fn bitpanda_csv_never_joins_an_api_history() {
    let conn = book("bitcoin");
    conn.execute(
        "UPDATE wallets SET config_json='{\"backend\":\"bp\"}' WHERE id='wallet'",
        [],
    )
    .unwrap();
    let error = load(&conn, &csv(&[BUY])).unwrap_err();
    assert!(
        error.message.contains("syncs the Bitpanda API"),
        "{}",
        error.message
    );
    // Rows an API sync stored block the export without the backend too.
    let conn = book("bitcoin");
    load(&conn, &csv(&[BUY])).unwrap();
    conn.execute(
        "UPDATE transactions SET external_id='bitpanda:00000000-0000-0000-0000-000000000001'",
        [],
    )
    .unwrap();
    let error = load(&conn, &csv(&[SELL])).unwrap_err();
    assert!(
        error.message.contains("another Bitpanda source"),
        "{}",
        error.message
    );
}
