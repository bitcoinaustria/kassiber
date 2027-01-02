//! Relai's orders price payments the book has (docs/exchanges/relai.md);
//! Trade Republic's crypto rows are a ledger of their own
//! (docs/exchanges/traderepublic.md). All rows are synthetic.
use super::*;

const RELAI: &str = "Date,Transaction Type,BTC Amount,BTC Price,Currency Pair,Fiat Amount (excl. fees),Fiat Currency,Fee,Fee Currency,Destination,Operation ID,Counterparty\n";
const BUY: &str = "2025-01-02T09:00:00Z,Buy,0.002,50000.00,BTC/EUR,100.00,EUR,0.90,EUR,bc1qsynthetic,order-1,Relai Switzerland\n";
const TR: &str = "datetime,date,account_type,category,type,asset_class,name,symbol,shares,price,amount,fee,tax,currency,original_amount,original_currency,fx_rate,description,transaction_id,counterparty_name,counterparty_iban,payment_reference,mcc_code\n";

fn euros() -> Connection {
    let conn = fixture();
    conn.execute("UPDATE profiles SET fiat_currency='EUR' WHERE id='p'", [])
        .unwrap();
    conn
}

fn count(result: &Py, key: &str) -> i64 {
    match kassiber_envelope::get(result, key) {
        Some(Py::Int(n)) => i64::try_from(n.clone()).unwrap(),
        other => panic!("{key}: {other:?}"),
    }
}

/// The orders against the whole book, as `--mode relevant` does.
fn relevant(conn: &Connection, content: &str) -> Result<Py, AppError> {
    let rows = relai::parse(csv::rows(content)?)?;
    let request = Request {
        profile_id: "p".into(),
        wallet: String::new(),
        file: "relai.csv".into(),
        format: Format::Relai,
        mode: None,
        companion: None,
        timezone: None,
        changed_rows: None,
        amount_includes_fee: None,
    };
    exchange::enrich(conn, &request, &rows)
}

/// A Trade Republic row: day, category, type, class, symbol, shares, price,
/// amount, fee, tax and id.
fn tr(cells: [&str; 11]) -> String {
    let [at, category, kind, class, symbol, shares, price, amount, fee, tax, id] = cells;
    format!("{at},{},DEFAULT,{category},{kind},{class},Name,{symbol},{shares},{price},{amount},{fee},{tax},EUR,,,,Note,{id},,,,\n", &at[..10])
}

fn bought() -> String {
    tr([
        "2025-01-02T10:11:12.830Z",
        "TRADING",
        "BUY",
        "CRYPTO",
        "BTC",
        "0.0020000000",
        "50000.00",
        "-100.00",
        "-1.00",
        "",
        "b",
    ])
}

#[test]
fn relai_prices_the_payment_and_adds_none() {
    let conn = euros();
    // Paid out a day later.
    import(&conn, "date,txid,amount\n2025-01-03,observed,0.002\n").unwrap();
    let content = format!("{RELAI}{BUY}");
    let result = relevant(&conn, &content).unwrap();
    assert_eq!(count(&result, "matched"), 1);
    assert_eq!(count(&result, "relai_rows"), 1);
    let priced = "SELECT count(*) FROM transactions WHERE external_id='observed' AND amount=200000000 AND fee=0 AND CAST(fiat_value_exact AS REAL)=100.9 AND fiat_rate_exact IS NULL AND pricing_provider='Relai'";
    assert_eq!(scalar(&conn, priced), 1);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    assert_eq!(count(&relevant(&conn, &content).unwrap(), "matched"), 1);
    assert_eq!(scalar(&conn, priced), 1);
    // Another amount is another payment.
    let other = content
        .replace("0.002,", "0.0021,")
        .replace("100.00,EUR", "105.00,EUR");
    assert_eq!(
        count(&relevant(&conn, &other).unwrap(), "skipped_unmatched"),
        1
    );
}

#[test]
fn relai_reads_a_sale_net_of_its_fee_and_refuses_what_it_does_not_know() {
    let sale =
        "2025-02-02T09:00:00Z,Sell,0.002,50000.00,BTC/CHF,100.00,CHF,1.00,CHF,CH00,order-2,Relai\n";
    let rows = relai::parse(csv::rows(&format!("{RELAI}{sale}")).unwrap()).unwrap();
    let row = &rows[0].data;
    assert_eq!(row["direction"], "outbound");
    assert_eq!(row["kind"], "sell");
    assert_eq!(row["fiat_currency"], "CHF");
    assert_eq!(row["fiat_value"], "99.00");
    for (from, to, says) in [
        ("Buy", "Gift", "unsupported Transaction Type 'Gift'"),
        ("0.002,", "\"0,002\",", "not a plain decimal"),
        ("0.90,EUR", "0.00001,BTC", "fee in bitcoin"),
        ("0.90,EUR", "0.90,CHF", "fee in CHF, not in EUR"),
        ("0.002,", "0,", "no bitcoin amount"),
        ("50000.00", "50.00", "disagrees with BTC Price"),
        ("50000.00", "-50000.00", "no positive price"),
        ("order-1", "", "no Operation ID"),
    ] {
        let content = format!("{RELAI}{}", BUY.replacen(from, to, 1));
        let error = relai::parse(csv::rows(&content).unwrap()).unwrap_err();
        assert!(error.message.contains(says), "{to}: {}", error.message);
        assert!(error.message.contains("row 1"));
    }
}

#[test]
fn trade_republic_books_only_crypto_rows_in_scope() {
    let conn = euros();
    let content = [
        TR.to_owned(),
        bought(),
        tr([
            "2025-01-03T10:00:00Z",
            "TRADING",
            "SELL",
            "CRYPTO",
            "BTC",
            "-0.0005",
            "60000.00",
            "30.00",
            "-1.00",
            "-0.25",
            "s",
        ]),
        tr([
            "2025-01-04T10:00:00Z",
            "DELIVERY",
            "FREE_DELIVERY",
            "CRYPTO",
            "BTC",
            "-0.0010",
            "",
            "",
            "",
            "",
            "w",
        ]),
        tr([
            "2025-01-05T10:00:00Z",
            "DELIVERY",
            "FREE_RECEIPT",
            "CRYPTO",
            "BTC",
            "0.0001",
            "",
            "",
            "",
            "",
            "d",
        ]),
        // None of these is bitcoin, whatever their type.
        tr([
            "2025-01-06T10:00:00Z",
            "TRADING",
            "BUY",
            "CRYPTO",
            "ETH",
            "1",
            "3000",
            "-3000.00",
            "",
            "",
            "e",
        ]),
        tr([
            "2025-01-07T10:00:00Z",
            "CASH",
            "CARD_TRANSACTION",
            "",
            "",
            "",
            "",
            "-5.00",
            "",
            "",
            "c",
        ]),
        tr([
            "2025-01-08T10:00:00Z",
            "TRADING",
            "BUY",
            "FUND",
            "XF000BTC0017",
            "1",
            "10",
            "-10.00",
            "",
            "",
            "f",
        ]),
        tr([
            "2025-01-09T10:00:00Z",
            "NEW",
            "THING",
            "STOCK",
            "BTC",
            "1",
            "10",
            "-10.00",
            "",
            "",
            "n",
        ]),
    ]
    .concat();
    let result = import_kind(&conn, &content, Format::TradeRepublic).unwrap();
    assert_eq!(count(&result, "imported"), 4);
    assert_eq!(count(&result, "traderepublic_rows"), 4);
    let row = |id: &str, rest: &str| {
        let sql = format!("SELECT count(*) FROM transactions WHERE external_id='traderepublic:{id}' AND excluded=0 AND fee=0 AND {rest}");
        assert_eq!(scalar(&conn, &sql), 1, "{id}");
    };
    // The fee belongs to the cost, and lowers the proceeds; a tax does not.
    row("b", "kind='buy' AND amount=200000000 AND CAST(fiat_value_exact AS REAL)=101 AND fiat_rate_exact IS NULL AND occurred_at='2025-01-02T10:11:12Z'");
    row("s", "kind='sell' AND direction='outbound' AND amount=50000000 AND CAST(fiat_value_exact AS REAL)=29 AND fiat_rate_exact IS NULL");
    row("w", "kind='withdrawal' AND direction='outbound' AND amount=100000000 AND fiat_value_exact IS NULL");
    row(
        "d",
        "kind='deposit' AND direction='inbound' AND amount=10000000 AND fiat_value_exact IS NULL",
    );
    let again = import_kind(&conn, &content, Format::TradeRepublic).unwrap();
    assert_eq!(count(&again, "imported"), 0);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 4);

    assets::Scope::Crypto.store(&conn, "p", "wallet").unwrap();
    let result = import_kind(&conn, &content, Format::TradeRepublic).unwrap();
    assert_eq!(count(&result, "imported"), 1);
    row(
        "e",
        "asset='ETH' AND amount=100000000000 AND pricing_pair='ETH-EUR'",
    );
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 5);
    assert_eq!(
        count(
            &import_kind(&conn, &content, Format::TradeRepublic).unwrap(),
            "imported"
        ),
        0
    );
}

#[test]
fn trade_republic_checks_the_crypto_symbol_and_precise_quantity_before_preview() {
    let parse = |text: &str| {
        traderepublic::parse(
            traderepublic::rows(&format!("{TR}{text}")).unwrap(),
            Some(assets::Scope::Crypto),
            &mut Default::default(),
        )
    };
    let sale = tr([
        "2025-01-03T10:00:00Z",
        "TRADING",
        "SELL",
        "CRYPTO",
        "sol",
        "-10",
        "15",
        "150.00",
        "-1",
        "",
        "s",
    ]);
    let rows = parse(&sale).unwrap();
    assert_eq!(rows[0].data["asset"], "SOL");
    assert_eq!(rows[0].data["pricing_pair"], "SOL-EUR");
    assert_eq!(rows[0].data["fiat_value"], "149.00");
    for invalid in [
        sale.replace(",sol,", ",XAU,"),
        sale.replace(",sol,", ",,"),
        sale.replace(",EUR,", ",USDT,"),
        sale.replace("-10,", "-10.000000000001,"),
        sale.replace("150.00", "150.05"),
    ] {
        assert!(parse(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn trade_republic_dialects_are_the_same_rows() {
    let plain = format!("{TR}{}", bought());
    let quoted: String = plain
        .lines()
        .map(|line| {
            let cells: Vec<_> = line.split(',').map(|c| format!("\"{c}\"")).collect();
            cells.join(",") + "\n"
        })
        .collect();
    // This revision names a value date and no merchant code.
    let semicolons = plain
        .replace(",counterparty_name", ",value_date,counterparty_name")
        .replace(",mcc_code", "")
        .replace(',', ";");
    for content in [&quoted, &semicolons] {
        let conn = euros();
        import_kind(&conn, &plain, Format::TradeRepublic).unwrap();
        let result = import_kind(&conn, content, Format::TradeRepublic).unwrap();
        assert_eq!(count(&result, "imported"), 0, "{content}");
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 1);
    }
}

#[test]
fn trade_republic_marks_a_booking_known_only_to_the_day() {
    let conn = euros();
    let old = bought().replace("T10:11:12.830Z", "T00:00:00.000000Z");
    import_kind(&conn, &format!("{TR}{old}"), Format::TradeRepublic).unwrap();
    let marked =
        "SELECT count(*) FROM transactions WHERE raw_json LIKE '%_kassiber_time_precision%'";
    assert_eq!(scalar(&conn, marked), 1);
    let conn = euros();
    import_kind(&conn, &format!("{TR}{}", bought()), Format::TradeRepublic).unwrap();
    assert_eq!(scalar(&conn, marked), 0);
}

#[test]
fn trade_republic_stops_at_a_bitcoin_row_it_cannot_read() {
    for (from, to, says) in [
        (
            "TRADING,BUY",
            "TRADING,SWAP",
            "unsupported type 'TRADING SWAP'",
        ),
        ("TRADING,BUY", "DELIVERY,MIGRATION", "unsupported type"),
        ("0.0020000000", "-0.0020000000", "sign does not fit"),
        ("0.0020000000", "\"0,002\"", "not a plain decimal"),
        // A revision that put the fee inside the amount.
        ("-100.00", "-101.00", "not shares times price"),
        ("-100.00", "-100.02", "not shares times price"),
        ("-100.00", "100.00", "amount whose sign does not fit"),
        ("50000.00", "-50000.00", "no positive price"),
        ("-1.00,,EUR", "1.00,,EUR", "a fee that pays"),
        ("-1.00,,EUR", "-1.00,-0.30,EUR", "tax on a purchase"),
        (",Note,b,", ",Note,,", "no transaction_id"),
    ] {
        let conn = euros();
        let content = format!("{TR}{}", bought().replacen(from, to, 1));
        let error = import_kind(&conn, &content, Format::TradeRepublic).unwrap_err();
        assert!(error.message.contains(says), "{to}: {}", error.message);
        assert!(error.message.contains("line 2"));
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    }
    // A child's account is another taxpayer.
    let conn = euros();
    let child = bought()
        .replace(",DEFAULT,", ",JUNIOR,")
        .replace(",b,", ",j,");
    let content = format!("{TR}{}{child}", bought());
    let error = import_kind(&conn, &content, Format::TradeRepublic).unwrap_err();
    assert!(
        error.message.contains("another account"),
        "{}",
        error.message
    );
}
