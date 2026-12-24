//! Bank statements: one test per rule of docs/reference/bank-statements.md.
//! Synthetic names, IBANs (published example check digits) and amounts only.
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::Value;
use kassiber_store::{rusqlite::Connection, Book};
use kassiber_transactions::{
    bank_statements::{
        ai_project_bank_evidence, ai_projection, mask_ibans,
        matching::{self, Buy, Decisions, Line, Outcome},
        parse,
        store::{self, ImportRequest, LineFilter},
        Format, Money, ParseOptions, ParsedStatement,
    },
    Scope,
};
use std::{fs, path::Path};

fn scope() -> Scope<'static> {
    Scope {
        workspace_id: "w",
        profile_id: "p",
    }
}

fn book() -> (tempfile::TempDir, Book) {
    let dir = tempfile::tempdir().unwrap();
    let book = Book::create(&dir.path().join("data"), None).unwrap();
    book.connection().execute_batch("INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025'); INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at) VALUES('p','w','Main','EUR','2025'); INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('kraken','w','p','Kraken','kraken','2025'); INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,occurred_at,kind,fiat_currency,fiat_value_exact,created_at) VALUES('buy1','w','p','kraken','f1','BTC','inbound',2000000000,0,'2025-03-05T10:00:00Z','buy','EUR','1000.00','2025'),('buy2','w','p','kraken','f2','BTC','inbound',1000000000,0,'2025-03-20T10:00:00Z','buy','EUR',NULL,'2025');").unwrap();
    (dir, book)
}

fn text(v: &Value, key: &str) -> String {
    match get(v, key) {
        Some(Value::Str(t)) => t.as_str().unwrap().to_owned(),
        other => panic!("{key}: {other:?} in {v:?}"),
    }
}

fn int(v: &Value, key: &str) -> i64 {
    match get(v, key) {
        Some(Value::Int(n)) => i64::try_from(n.clone()).unwrap(),
        other => panic!("{key}: {other:?}"),
    }
}

fn list(v: &Value) -> &[Value] {
    match v {
        Value::List(v) => v,
        _ => panic!("{v:?}"),
    }
}

fn count(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn giro() -> ParseOptions {
    ParseOptions {
        account: Some("Test giro".into()),
        ..ParseOptions::default()
    }
}

fn mapped(map: Value) -> ParseOptions {
    ParseOptions {
        column_map: Some(map),
        ..giro()
    }
}

fn read(text: &str, options: &ParseOptions) -> ParsedStatement {
    parse(text.as_bytes(), options).unwrap_or_else(|e| panic!("{}", e.message))
}

fn refused(text: &str, options: &ParseOptions) -> String {
    parse(text.as_bytes(), options).unwrap_err().message
}

fn amounts(parsed: &ParsedStatement) -> Vec<String> {
    parsed.lines.iter().map(|l| l.amount.canonical()).collect()
}

const CAMT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.02"><BkToCstmrStmt><Stmt><Id>STMT-2025-03</Id>
 <Acct><Id><IBAN>AT61 1904 3002 3457 3201</IBAN></Id><Ccy>EUR</Ccy><Svcr><FinInstnId><BIC>EXAMATWWXXX</BIC><Nm>Example Bank</Nm></FinInstnId></Svcr></Acct>
 <Ntry><Amt Ccy="EUR">1000.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>2025-03-03</Dt></BookgDt><ValDt><Dt>2025-03-04</Dt></ValDt><AcctSvcrRef>REF-0001</AcctSvcrRef>
  <NtryDtls><TxDtls><Refs><EndToEndId>E2E-77</EndToEndId></Refs><RltdPties><Cdtr><Nm>Bitpanda GmbH</Nm></Cdtr><CdtrAcct><Id><IBAN>DE89370400440532013000</IBAN></Id></CdtrAcct></RltdPties>
  <RmtInf><Ustrd>Deposit ABC123</Ustrd><Ustrd>customer 42</Ustrd></RmtInf></TxDtls></NtryDtls></Ntry>
 <Ntry><Amt Ccy="EUR">2500.5</Amt><CdtDbtInd>CRDT</CdtDbtInd><Sts><Cd>BOOK</Cd></Sts><BookgDt><DtTm>2025-03-05T09:00:00+01:00</DtTm></BookgDt>
  <NtryDtls><TxDtls><Refs><EndToEndId>NOTPROVIDED</EndToEndId></Refs><RltdPties><Dbtr><Pty><Nm>Example Employer AG</Nm></Pty></Dbtr></RltdPties>
  <RmtInf><Strd><CdtrRefInf><Ref>RF18539007547034</Ref></CdtrRefInf></Strd></RmtInf></TxDtls></NtryDtls></Ntry>
 <Ntry><Amt Ccy="EUR">5.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts>PDNG</Sts><BookgDt><Dt>2025-03-06</Dt></BookgDt></Ntry>
 <Ntry><Amt Ccy="EUR">6.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Prtry>PDNG</Prtry></Sts><BookgDt><Dt>2025-03-06</Dt></BookgDt></Ntry>
 <Ntry><Amt Ccy="EUR">7.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts><Prtry>BOOK</Prtry></Sts><BookgDt><Dt>2025-03-07</Dt></BookgDt></Ntry>
</Stmt></BkToCstmrStmt></Document>"#;

#[test]
fn camt_reads_entries_parties_and_references_and_skips_pending() {
    let parsed = read(CAMT, &ParseOptions::default());
    assert_eq!(parsed.format, Some(Format::Camt053));
    assert_eq!(parsed.account.as_deref(), Some("AT611904300234573201"));
    assert_eq!(
        (parsed.bank_name.as_deref(), parsed.bank_bic.as_deref()),
        (Some("Example Bank"), Some("EXAMATWWXXX"))
    );
    assert_eq!(amounts(&parsed), ["-1000.00", "2500.50"]);
    let out = &parsed.lines[0];
    assert_eq!(
        (out.booking_date.as_str(), out.value_date.as_deref()),
        ("2025-03-03", Some("2025-03-04"))
    );
    assert_eq!(out.counterparty_name.as_deref(), Some("Bitpanda GmbH"));
    assert_eq!(
        out.counterparty_iban.as_deref(),
        Some("DE89370400440532013000")
    );
    assert_eq!(
        out.remittance.as_deref(),
        Some("Deposit ABC123 customer 42")
    );
    assert_eq!(
        (out.bank_reference.as_deref(), out.end_to_end_id.as_deref()),
        (Some("REF-0001"), Some("E2E-77"))
    );
    let incoming = &parsed.lines[1];
    assert_eq!(incoming.booking_date, "2025-03-05");
    assert_eq!(
        incoming.counterparty_name.as_deref(),
        Some("Example Employer AG")
    );
    assert_eq!(incoming.remittance.as_deref(), Some("RF18539007547034"));
    assert_eq!(incoming.end_to_end_id, None);
    assert_eq!(
        parsed.skipped,
        vec![
            (3, "entry status PDNG is not booked".to_owned()),
            (4, "entry status PDNG is not booked".to_owned()),
            (5, "entry status is not booked".to_owned())
        ]
    );
}

#[test]
fn a_camt_batch_entry_is_one_line_never_split() {
    let batch = r#"<Document xmlns="urn:iso:std:iso:20022:tech:xsd:camt.053.001.04"><BkToCstmrStmt><Stmt>
        <Ntry><Amt Ccy="EUR">300.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><BookgDt><Dt>2025-02-01</Dt></BookgDt><AcctSvcrRef>BATCH-9</AcctSvcrRef><NtryDtls>
         <TxDtls><Amt Ccy="EUR">100.00</Amt><RltdPties><Cdtr><Nm>Kraken</Nm></Cdtr></RltdPties><RmtInf><Ustrd>one</Ustrd></RmtInf></TxDtls>
         <TxDtls><Amt Ccy="EUR">200.00</Amt><RltdPties><Cdtr><Nm>Bitstamp</Nm></Cdtr></RltdPties><RmtInf><Ustrd>two</Ustrd></RmtInf></TxDtls>
        </NtryDtls></Ntry></Stmt></BkToCstmrStmt></Document>"#;
    let parsed = read(batch, &giro());
    assert_eq!(amounts(&parsed), ["-300.00"]);
    let line = &parsed.lines[0];
    assert_eq!(
        (
            line.counterparty_name.as_deref(),
            line.remittance.as_deref()
        ),
        (None, Some("one two"))
    );
    assert_eq!(line.bank_reference.as_deref(), Some("BATCH-9"));
}

#[test]
fn camt_refuses_other_messages_dtds_and_malformed_entries_without_quoting() {
    let doc = |ns: &str| {
        format!(
            r#"<Document xmlns="{ns}"><BkToCstmrStmt><Stmt><Ntry/></Stmt></BkToCstmrStmt></Document>"#
        )
    };
    for ns in [
        "urn:iso:std:iso:20022:tech:xsd:camt.052.001.02",
        "urn:iso:std:iso:20022:tech:xsd:camt.053.001.09",
        "urn:x:AT611904300234573201",
    ] {
        let message = refused(&doc(ns), &ParseOptions::default());
        assert!(
            message.contains("camt.053.001.02 to .08") && !message.contains(ns),
            "{message}"
        );
    }
    let dtd = r#"<?xml version="1.0"?><!DOCTYPE Document [<!ENTITY x "y">]><Document/>"#;
    assert!(refused(dtd, &ParseOptions::default()).contains("not readable XML"));
    assert!(refused(
        &CAMT.replace("<CdtDbtInd>DBIT</CdtDbtInd><Sts>BOOK", "<Sts>BOOK"),
        &ParseOptions::default()
    )
    .contains("CdtDbtInd"));
    let float = refused(&CAMT.replace("1000.00", "1e3"), &ParseOptions::default());
    assert!(
        float.contains("not a plain decimal") && !float.contains("1e3"),
        "{float}"
    );
}

#[test]
fn mt940_is_refused_by_name() {
    let mt940 = ":20:STARTUMS\n:25:AT611904300234573201\n:60F:C241230EUR0,00\n:61:2412311231DR1000,00NTRFNONREF\n-";
    let error = parse(mt940.as_bytes(), &giro()).unwrap_err();
    assert_eq!(
        get(error.details.as_ref().unwrap(), "reason"),
        Some(&s("bank_statement_mt940"))
    );
    let chosen = Format::choose(Some("mt940")).unwrap_err();
    assert_eq!(
        get(chosen.details.as_ref().unwrap(), "reason"),
        Some(&s("bank_statement_mt940"))
    );
}

fn latin1(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect()
}

#[test]
fn csv_finds_the_header_below_a_preamble_in_latin1_with_comma_decimals() {
    let text = "Kontoinhaber;Example Person\n\nBuchungsdatum;Valuta;Empfänger;IBAN;Verwendungszweck;Betrag;Währung\n\
03.03.2025;04.03.2025;Bitpanda GmbH;AT61 1904 3002 3457 3201;Einzahlung;-1.000,00;EUR\n\
05.03.2025;05.03.2025;\"Müller; Example\";;Gehalt;2.500,50;EUR\n;;;;Neuer Kontostand;1.500,50;EUR\n";
    let parsed = parse(&latin1(text), &giro()).unwrap();
    assert_eq!(amounts(&parsed), ["-1000.00", "2500.50"]);
    assert_eq!(
        parsed.lines[0].counterparty_iban.as_deref(),
        Some("AT611904300234573201")
    );
    assert_eq!(
        parsed.lines[1].counterparty_name.as_deref(),
        Some("Müller; Example")
    );
    assert_eq!((parsed.lines[0].position, parsed.skipped.len()), (4, 1));
}

/// The options a table row names: the stated account plus one setting.
fn options(name: &str) -> ParseOptions {
    let currency = |c: &str| ParseOptions {
        currency: Some(c.into()),
        ..giro()
    };
    let amount_column = |amount: Value| {
        mapped(dict([
            ("booking_date", s("Date")),
            ("amount", amount),
            ("currency", s("Currency")),
        ]))
    };
    match name {
        "eur" | "usd" | "eth" => currency(&name.to_uppercase()),
        "comma" => mapped(dict([("decimal", s(","))])),
        "mdy" => mapped(dict([("date_format", s("MM/DD/YYYY"))])),
        "third" => amount_column(Value::Int(3.into())),
        "by name" => amount_column(s("Amount")),
        "custom" => mapped(dict([
            ("booking_date", s("Tag")),
            ("amount", s("Wert")),
            ("counterparty", s("Gegenseite")),
            ("remittance", Value::List(vec![s("Zweck 1"), s("Zweck 2")])),
            ("currency", s("Waehrungseinheit")),
        ])),
        "missing" => mapped(dict([("booking_date", s("Tag")), ("amount", s("Missing"))])),
        "unknown" => mapped(dict([("wert", s("Wert"))])),
        "nobody" => ParseOptions::default(),
        _ => giro(),
    }
}

const CUSTOM: &str = "Info\nTag;Wert;Gegenseite;Zweck 1;Zweck 2;Waehrungseinheit\n03.03.2025;-1.000,00;Relai AG;Kauf;BTC;EUR\n";

#[test]
fn csv_reads_every_supported_layout_exactly() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, &[&str], &str)] = &[
        ("Booking date,Debit,Credit\n2025-03-03,\"1,000.00\",\n2025-03-07,,12.5\n", "eur", &["-1000.00", "12.50"], "EUR"),
        ("Buchungstag;Umsatz;Soll/Haben;WKZ\n01.02.2025;100,00;S;EUR\n02.02.2025;5,00;H;EUR\n03.02.2025;7,25-;;EUR\n", "giro", &["-100.00", "5.00", "-7.25"], "EUR"),
        ("Datum;Betrag;Währung\n01.02.2025;1.000;EUR\n", "comma", &["1000.00"], "EUR"),
        ("Datum;Betrag;Währung\n01.02.2025;1.000;EUR\n02.02.2025;2,50;EUR\n", "giro", &["1000.00", "2.50"], "EUR"),
        ("Date;Amount;Amount;Currency\n2025-01-01;-1,00;-2,00;EUR\n", "third", &["-2.00"], "EUR"),
        ("Date;Amount;Currency\n2025-01-01;-1.234.567,89;EUR\n2025-01-02;12,50;EUR\n", "giro", &["-1234567.89", "12.50"], "EUR"),
        ("Date,Amount,Currency\n2025-01-01,\"1,234,567.89\",EUR\n", "giro", &["1234567.89"], "EUR"),
        ("Date,Amount (CHF),Payee\n2025-01-02,-50.00,River\n", "giro", &["-50.00"], "CHF"),
        ("Datum;Betrag\n02.01.2025;-50,00 EUR\n", "giro", &["-50.00"], "EUR"),
        (CUSTOM, "custom", &["-1000.00"], "EUR"),
    ];
    for (text, option, expected, currency) in cases {
        let parsed = read(text, &options(option));
        assert_eq!(
            (amounts(&parsed), parsed.lines[0].currency.as_str()),
            (
                expected.iter().map(|a| a.to_string()).collect::<Vec<_>>(),
                *currency
            ),
            "{text}"
        );
    }
    let custom = &read(CUSTOM, &options("custom")).lines[0];
    assert_eq!(
        (
            custom.counterparty_name.as_deref(),
            custom.remittance.as_deref()
        ),
        (Some("Relai AG"), Some("Kauf BTC"))
    );
    let dates = "Date,Amount,Currency\n03/04/2025,-10.00,EUR\n25/06/2025,-11.00,EUR\n";
    assert_eq!(
        read(dates, &giro()).lines[0].booking_date,
        "2025-04-03",
        "a day above 12 decides the order"
    );
    let us = "Date,Amount,Currency\n03/04/2025,-10.00,EUR\n05/06/2025,-11.00,EUR\n";
    assert_eq!(
        read(us, &options("mdy")).lines[0].booking_date,
        "2025-03-04"
    );
}

#[test]
fn csv_refuses_what_it_cannot_read_by_name() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, &str)] = &[
        ("Datum;Betrag;Währung\n01.02.2025;1.000;EUR\n", "giro", "thousands separator or a decimal mark"),
        ("Date,Amount,Currency\n03/04/2025,-10.00,EUR\n05/06/2025,-11.00,EUR\n", "giro", "day-first or month-first"),
        ("Date,Amount,Currency\n2025-01-01,1.00,EUR\n2025-02-30,1.00,EUR\n", "giro", "invalid dates"),
        ("Date,Debit,Credit,Currency\n2025-01-01,1.00,2.00,EUR\n", "giro", "both debit and credit carry"),
        ("Date;Amount;Amount;Currency\n2025-01-01;-1,00;-2,00;EUR\n", "giro", "Several columns could be amount: columns 2, 3"),
        ("Datum;Betrag;Umsatz;Währung\n01.01.2025;-1,00;-2,00;EUR\n", "giro", "columns 2, 3"),
        ("Date;Amount;Amount;Currency\n2025-01-01;-1,00;-2,00;EUR\n", "by name", "appears 2 times"),
        (CUSTOM, "missing", "every column the map names"),
        (CUSTOM, "unknown", "Unknown column-map field"),
        ("Foo;Bar\n1;2\n", "giro", "not recognized as a bank statement"),
        ("Date;Amount;Currency\n2025-01-01;-100.00 USD;EUR\n", "giro", "currency column says EUR but the amount says USD"),
        ("Date;Amount (CHF);Currency\n2025-01-01;-1.00;EUR\n", "giro", "the amount header says CHF"),
        ("Date;Amount;Currency\n2025-01-01;-1.00;EUR\n", "usd", "the --currency says USD"),
        ("Date;Amount\n2025-01-01;-1.00\n", "giro", "does not state a currency"),
        ("Date;Amount;Currency\n2025-01-01;-1.00;EUR\n2025-01-02;-1.00;USDT\n", "giro", "Row 3: the currency is not a supported fiat currency"),
        ("Date;Amount\n2025-01-01;-1.00 BTC\n", "giro", "Row 2: the currency is not"),
        ("Date;Amount (XBT)\n2025-01-01;-1.00\n", "giro", "The amount header: the currency is not"),
        ("Date;Amount\n2025-01-01;-1.00\n", "eth", "--currency: the currency (ETH)"),
        ("Date,Amount,Currency\n2025-01-01,\"-1,2,3\",EUR\n", "giro", "not an amount"),
        ("Date,Amount,Currency\n2025-01-01,\"1234,567.00\",EUR\n", "giro", "not an amount"),
        ("Date,Amount,Currency\n2025-01-01,€100.00,EUR\n", "giro", "not an amount"),
        ("Date,Amount,Currency\n2025-01-01,\"1 234,50\",EUR\n", "giro", "not an amount"),
        ("Date,Amount,Currency\n2025-01-01,(100.00),EUR\n", "giro", "not an amount"),
        ("Date;Amount;Currency\n2025-01-01;-1.00;EUR\n", "nobody", "does not name the account"),
        ("Date;Amount;Currency;Description\n2025-01-01;10;EUR;\"unfinished\n2025-01-02;20;EUR;second\n", "giro", "quoted field is never closed"),
        ("Date;Amount;Currency\n2025-01-01;\"10\"0;EUR\n", "giro", "Row 2 has text after a closing quote"),
        ("Date,Amount (EUR),Description\n2025-01-01,1,234.56,Payment\n", "giro", "Row 2 has more values than the header"),
        ("Date;Amount;Currency\n2025-01-01;-1,00;EUR\n2025-01-02;-2,00;EUR;x\n", "giro", "Row 3 has more values than the header"),
        ("Date;Amount;Currency\n2025-01-01;10;EUR\n2025-0x-02;20;EUR\n", "giro", "Row 3, column 1 (booking_date): the cell is not a valid date"),
    ];
    for (text, option, expected) in cases {
        let message = refused(text, &options(option));
        assert!(message.contains(expected), "{text}\n{message}");
    }
    let other = ParseOptions {
        account: Some("DE89370400440532013000".into()),
        ..ParseOptions::default()
    };
    assert!(refused(CAMT, &other).contains("different account"));
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain("Date;Amount\n".encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let error = parse(&utf16, &ParseOptions::default()).unwrap_err();
    assert!(error.message.contains("UTF-16"), "{}", error.message);
    let btc = CAMT.replace(r#"<Amt Ccy="EUR">1000.00"#, r#"<Amt Ccy="BTC">1000.00"#);
    let error = parse(btc.as_bytes(), &ParseOptions::default()).unwrap_err();
    assert!(
        error.message.contains("Entry 1: the currency is not"),
        "{}",
        error.message
    );
    assert_eq!(
        get(error.details.as_ref().unwrap(), "reason"),
        Some(&s("bank_statement_currency"))
    );
}

#[test]
fn refusals_never_quote_the_file() {
    let secret = "AT611904300234573201";
    for (text, options) in [
        (
            format!("Date;Amount;Currency\n2025-01-01;{secret};EUR\n"),
            giro(),
        ),
        (
            format!("Date;Amount;Currency;Soll/Haben\n2025-01-01;-1.00;EUR;{secret}\n"),
            giro(),
        ),
        (CAMT.replace("1000.00", secret), ParseOptions::default()),
    ] {
        let error = parse(text.as_bytes(), &options).unwrap_err();
        let shown = format!("{} {:?} {:?}", error.message, error.hint, error.details);
        assert!(!shown.contains("1904300234"), "{shown}");
    }
}

#[test]
fn free_text_shows_every_valid_iban_masked_and_nothing_else() {
    assert_eq!(
        mask_ibans("from AT61 1904 3002 3457 3201 for 100,00"),
        "from AT** **** **** **** 3201 for 100,00"
    );
    assert_eq!(
        mask_ibans("DE89370400440532013000/x"),
        "DE** **** **** **** **30 00/x"
    );
    assert_eq!(
        mask_ibans("AT611904300234573202 order AB12 3456"),
        "AT611904300234573202 order AB12 3456",
        "bad check digits and short codes stay"
    );
}

#[test]
fn the_assistant_sees_masked_ibans_and_exchange_names_only() {
    let line = |name: &str| {
        dict([
            ("amount", s("-1000.00")),
            ("counterparty_name", s(name)),
            ("counterparty_iban_masked", s("AT** **** **** **** 3201")),
            ("bank_reference", s("SENTINEL-REF")),
            ("remittance", s("SENTINEL remittance")),
        ])
    };
    let report = dict([
        (
            "bank_evidence",
            Value::List(vec![line("Sentinel Holder GmbH"), line("Payward Ltd")]),
        ),
        ("remittance", s("not bank evidence")),
    ]);
    let lines = dict([
        ("lines", Value::List(vec![line("Payward Ltd")])),
        ("preview", s("y")),
    ]);
    for projected in [
        format!("{:?}", ai_project_bank_evidence(&report)),
        format!("{:?}", ai_projection(&lines)),
    ] {
        for gone in [
            "Sentinel Holder",
            "SENTINEL-REF",
            "SENTINEL remittance",
            "Payward Ltd",
            "preview",
        ] {
            assert!(!projected.contains(gone), "{gone}: {projected}");
        }
        assert!(
            projected.contains("Kraken") && projected.contains("AT** **** **** **** 3201"),
            "{projected}"
        );
    }
    assert!(format!("{:?}", ai_project_bank_evidence(&report)).contains("not bank evidence"));
}

#[test]
fn money_is_exact_decimal_text() {
    let m = |v: &str| Money::parse(v).unwrap();
    assert_eq!(
        (
            m("2500.5").canonical(),
            m("-0.000100").canonical(),
            m("7").canonical()
        ),
        ("2500.50".into(), "-0.0001".into(), "7.00".into())
    );
    assert!(m("1.50") == m("1.5") && m("-2") < m("1"));
    assert_eq!(
        m("50000").times(m("0.00500000000")).unwrap().canonical(),
        "250.00"
    );
    // Past 18 digits the product rounds once, on the whole remainder: a
    // digit-by-digit carry would make this 0.010000000000000001.
    assert_eq!(
        m("1.000000000000000049")
            .times(m("0.01"))
            .unwrap()
            .canonical(),
        "0.01"
    );
    assert_eq!(
        m("-1.000000000000000050").times(m("0.01")).unwrap(),
        m("-0.010000000000000001")
    );
    for bad in ["1e3", "1,5", " 1", "", "-", "1.2.3"] {
        assert!(Money::parse(bad).is_none(), "{bad}");
    }
}

// Storage.

fn import_file(
    conn: &Connection,
    root: &Path,
    file: &Path,
    options: ParseOptions,
    dry_run: bool,
) -> kassiber_transactions::bank_statements::Result<Value> {
    let request = ImportRequest {
        file: file.to_string_lossy().into_owned(),
        options,
        label: None,
        dry_run,
    };
    store::import_statement(conn, &scope(), root, &request)
}

fn own() -> ParseOptions {
    ParseOptions {
        account: Some("AT611904300234573201".into()),
        ..ParseOptions::default()
    }
}

fn csv_ref(lines: &[&str]) -> String {
    let mut out =
        String::from("Buchungsdatum;Empfänger;IBAN;Verwendungszweck;Bankreferenz;Betrag;Währung\n");
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out
}

const MARCH: &str =
    "03.03.2025;Payward Ltd;AT61 1904 3002 3457 3201;Kraken deposit;REF-MARCH;-1.000,00;EUR";
const SALARY: &str = "05.03.2025;Example Employer AG;;Gehalt;REF-SALARY;2.500,00;EUR";
const APRIL: &str = "02.04.2025;Example Shop;;Einkauf;REF-APRIL;-20,00;EUR";

#[test]
fn imports_dedupe_by_reference_and_roll_back_exactly_what_they_added() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let first = dir.path().join("statement_AT611904300234573201.csv");
    fs::write(&first, csv_ref(&[MARCH, SALARY])).unwrap();
    let preview = import_file(conn, &root, &first, own(), true).unwrap();
    assert_eq!(
        (
            int(&preview, "lines_new"),
            store::tables_present(conn).unwrap()
        ),
        (2, false),
        "a dry run creates no tables"
    );
    let imported = import_file(conn, &root, &first, own(), false).unwrap();
    assert_eq!(
        text(get(&imported, "document").unwrap(), "document_type"),
        "statement"
    );
    let import_id = text(get(&imported, "import").unwrap(), "id");
    let again = import_file(conn, &root, &first, own(), false).unwrap();
    assert_eq!(
        (
            get(&again, "already_imported"),
            int(&again, "lines_existing")
        ),
        (Some(&Value::Bool(true)), 2)
    );
    let second = dir.path().join("april.csv");
    fs::write(&second, csv_ref(&[SALARY, APRIL])).unwrap();
    let overlap = import_file(conn, &root, &second, own(), false).unwrap();
    assert_eq!(
        (int(&overlap, "lines_new"), int(&overlap, "lines_existing")),
        (1, 1)
    );
    // The same bytes for another own account are another statement.
    let other = ParseOptions {
        account: Some("DE89370400440532013000".into()),
        ..ParseOptions::default()
    };
    assert_eq!(
        int(
            &import_file(conn, &root, &first, other, false).unwrap(),
            "lines_new"
        ),
        2
    );
    // No full counterparty IBAN, no IBAN hash and no original file name is stored.
    let dump: String = conn.query_row("SELECT group_concat(coalesce(counterparty_iban_masked,'')||coalesce(remittance,''),'|') FROM bank_statement_lines", [], |r| r.get(0)).unwrap();
    let names: String = conn
        .query_row(
            "SELECT group_concat(original_filename||label,'|') FROM attachments",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        !dump.contains("1904300234")
            && !dump.contains("1904 3002")
            && !names.contains("1904300234"),
        "{dump} {names}"
    );
    let lines = store::list_lines(
        conn,
        &scope(),
        &LineFilter {
            direction: "out".into(),
            document: None,
            limit: 0,
        },
    )
    .unwrap();
    assert_eq!(list(&lines).len(), 3);
    // Rollback plans first, then deletes its lines, document and file.
    let stored: String = conn.query_row("SELECT a.stored_relpath FROM attachments a JOIN bank_statement_imports i ON i.attachment_id=a.id WHERE i.id=?", [&import_id], |r| r.get(0)).unwrap();
    assert_eq!(
        int(
            &store::rollback(conn, &scope(), &root, &import_id, false).unwrap(),
            "lines_to_delete"
        ),
        2
    );
    store::rollback(conn, &scope(), &root, &import_id, true).unwrap();
    assert_eq!(count(conn, "SELECT COUNT(*) FROM bank_statement_lines"), 3);
    assert!(!root.join(stored).exists());
    assert_eq!(
        store::rollback(conn, &scope(), &root, &import_id, true)
            .unwrap_err()
            .code,
        "not_found"
    );
}

/// After a keep-decisions reset, a resync that gives a transaction id back with changed facts
/// keeps its reservation: bank decisions from before it are withheld (no evidence, no decision
/// shown) until the line is reviewed again.
#[test]
fn decisions_wait_for_review_when_a_reset_brings_their_transaction_back_changed() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let file = dir.path().join("march.csv");
    fs::write(&file, csv_ref(&[MARCH])).unwrap();
    import_file(conn, &root, &file, own(), false).unwrap();
    conn.execute_batch("INSERT INTO source_funds_sources(id,workspace_id,profile_id,source_type,label,asset,created_at,updated_at) VALUES('src','w','p','fiat_purchase','Kraken buy','BTC','2025','2025'); INSERT INTO bank_statement_line_decisions(line_id,transaction_id,profile_id,state,source_id,created_at,updated_at) SELECT id,'buy1','p','accepted','src','2025-04-01T00:00:00Z','2025-04-01T00:00:00Z' FROM bank_statement_lines").unwrap();
    let out = || LineFilter {
        direction: "out".into(),
        document: None,
        limit: 0,
    };
    let decided = |conn: &Connection| {
        let lines = store::list_lines(conn, &scope(), &out()).unwrap();
        let decisions = get(&list(&lines)[0], "decisions").unwrap();
        list(decisions).len()
    };
    assert_eq!(store::accepted_lines(conn, "src").unwrap().len(), 1);
    assert_eq!(decided(conn), 1);
    // The reset's reservation for buy1, left 'changed' by the resync.
    conn.execute_batch("INSERT INTO book_reset_transactions(transaction_id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,state,changed_fields_json,created_at) VALUES('buy1','w','p','kraken','f0','2025-03-05T10:00:00Z','inbound','BTC',1000000000,0,0,'changed','[\"amount\"]','2025-05-01T00:00:00Z')").unwrap();
    assert!(store::accepted_lines(conn, "src").unwrap().is_empty());
    assert_eq!(decided(conn), 0);
    // Withheld evidence does not free the payment for another P2P trade.
    let line: String = conn
        .query_row("SELECT id FROM bank_statement_lines", [], |r| r.get(0))
        .unwrap();
    for selection in [
        dict([("line_id", s(line.as_str()))]),
        dict([
            ("amount", s("-1000")),
            ("currency", s("EUR")),
            ("booking_date", s("2025-03-03")),
        ]),
    ] {
        let preview = p2p(conn, selection).unwrap();
        assert_eq!(get(&preview, "stale_support"), Some(&Value::Bool(true)));
        assert_eq!(get(&preview, "payment_used"), Some(&Value::Bool(true)));
        assert_eq!(int(&preview, "candidate_count"), 0);
    }
    // A review after the reset counts again.
    conn.execute(
        "UPDATE bank_statement_line_decisions SET updated_at='2025-05-02T00:00:00Z'",
        [],
    )
    .unwrap();
    assert_eq!(store::accepted_lines(conn, "src").unwrap().len(), 1);
    assert_eq!(decided(conn), 1);
    let reviewed = p2p(conn, dict([("line_id", s(line.as_str()))])).unwrap();
    assert_eq!(get(&reviewed, "stale_support"), Some(&Value::Bool(false)));
    assert_eq!(get(&reviewed, "payment_used"), Some(&Value::Bool(true)));
}

/// A booking that carries the bank's reference is one line whether it comes
/// twice in one file or in two files; two versions of it in one file are
/// refused. Equal lines without a reference stay separate bookings.
#[test]
fn a_referenced_booking_repeated_in_one_file_is_one_line() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let twice = dir.path().join("twice.csv");
    fs::write(&twice, csv_ref(&[MARCH, MARCH, SALARY])).unwrap();
    let imported = import_file(conn, &root, &twice, own(), false).unwrap();
    assert_eq!(
        (
            int(&imported, "lines_new"),
            int(&imported, "lines_existing")
        ),
        (2, 1)
    );
    assert_eq!(count(conn, "SELECT COUNT(*) FROM bank_statement_lines"), 2);
    let versions = dir.path().join("versions.csv");
    fs::write(
        &versions,
        csv_ref(&[APRIL, &APRIL.replace("Einkauf", "Retoure")]),
    )
    .unwrap();
    let error = import_file(conn, &root, &versions, own(), false).unwrap_err();
    let details = error.details.as_ref().unwrap();
    assert_eq!(
        (text(details, "reason"), text(details, "field")),
        (
            "bank_statement_line_conflict".into(),
            "remittance text".into()
        )
    );
    assert_eq!(count(conn, "SELECT COUNT(*) FROM bank_statement_lines"), 2);
    // Two equal reference-free lines are two bookings.
    let plain = dir.path().join("plain.csv");
    fs::write(
        &plain,
        "Buchungsdatum;Empfänger;Verwendungszweck;Betrag;Währung\n07.03.2025;Cafe;x;-3,00;EUR\n07.03.2025;Cafe;x;-3,00;EUR\n",
    )
    .unwrap();
    let imported = import_file(conn, &root, &plain, own(), false).unwrap();
    assert_eq!(int(&imported, "lines_new"), 2);
}

#[test]
fn lines_kassiber_cannot_place_are_refused_by_name() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let plain = |name: &str, body: &str| {
        let file = dir.path().join(name);
        fs::write(
            &file,
            format!("Buchungsdatum;Empfänger;Verwendungszweck;Betrag;Währung\n{body}"),
        )
        .unwrap();
        file
    };
    let reason = |e: kassiber_envelope::AppError| text(e.details.as_ref().unwrap(), "reason");
    import_file(
        conn,
        &root,
        &plain("a.csv", "03.03.2025;Shop;x;-10,00;EUR\n"),
        own(),
        false,
    )
    .unwrap();
    // The same transfer without a bank reference, in another file: refused.
    let same = plain(
        "b.csv",
        "03.03.2025;Shop;x;-10,00;EUR\n04.03.2025;Shop;y;-1,00;EUR\n",
    );
    assert_eq!(
        reason(import_file(conn, &root, &same, own(), false).unwrap_err()),
        "bank_statement_line_ambiguous"
    );
    // Same account, date, amount and (no) reference but other details: refused.
    let differs = plain("c.csv", "03.03.2025;Shop;z;-10,00;EUR\n");
    let error = import_file(conn, &root, &differs, own(), false).unwrap_err();
    assert_eq!(
        (
            reason(error.clone()),
            text(error.details.as_ref().unwrap(), "field")
        ),
        (
            "bank_statement_line_conflict".into(),
            "remittance text".into()
        )
    );
    // The same bytes read with another column map: refused naming the import.
    let remapped = ParseOptions {
        column_map: Some(dict([
            ("booking_date", s("Buchungsdatum")),
            ("amount", s("Betrag")),
            ("currency", s("Währung")),
        ])),
        ..own()
    };
    assert_eq!(
        reason(
            import_file(
                conn,
                &root,
                &plain("a.csv", "03.03.2025;Shop;x;-10,00;EUR\n"),
                remapped,
                false
            )
            .unwrap_err()
        ),
        "bank_statement_reparsed"
    );
    assert_eq!(
        count(conn, "SELECT COUNT(*) FROM bank_statement_imports"),
        1
    );
    assert_eq!(
        count(conn, "SELECT COUNT(*) FROM attachments"),
        1,
        "refused imports leave nothing behind"
    );
}

#[test]
fn accepted_evidence_blocks_rollback() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let file = dir.path().join("s.csv");
    fs::write(&file, csv_ref(&[MARCH])).unwrap();
    let import_id = text(
        get(
            &import_file(conn, &root, &file, own(), false).unwrap(),
            "import",
        )
        .unwrap(),
        "id",
    );
    conn.execute_batch("INSERT INTO bank_statement_line_decisions(line_id,transaction_id,profile_id,state,created_at,updated_at) SELECT id,'gone','p','accepted','2025','2025' FROM bank_statement_lines").unwrap();
    assert_eq!(
        store::rollback(conn, &scope(), &root, &import_id, true)
            .unwrap_err()
            .code,
        "conflict"
    );
    let line: String = conn
        .query_row("SELECT id FROM bank_statement_lines", [], |r| r.get(0))
        .unwrap();
    // A decision whose purchase is gone can still be rejected, which frees the import.
    matching::reject(conn, &scope(), &[line], &["gone".into()]).unwrap();
    store::rollback(conn, &scope(), &root, &import_id, true).unwrap();
}

// Matching.

fn line(id: &str, date: &str, amount: &str) -> Line {
    Line {
        id: id.into(),
        booking_date: date.into(),
        amount: Money::parse(amount).unwrap(),
        currency: "EUR".into(),
        exchange: None,
    }
}

fn buy(id: &str, at: &str, value: &str) -> Buy {
    Buy {
        id: id.into(),
        occurred_at: at.into(),
        amount_msat: 1,
        currency: "EUR".into(),
        value: Money::parse(value).unwrap(),
        exchange: Some("kraken"),
        wallet_label: "Kraken".into(),
    }
}

fn outcomes(lines: &[Line], buys: &[Buy], decisions: &Decisions) -> Vec<(String, String, String)> {
    let mut found: Vec<_> = matching::suggest(lines, buys, decisions)
        .into_iter()
        .map(|o| match o {
            Outcome::Pair { line, buy, .. } => ("pair".into(), line, buy),
            Outcome::Unmatched { id, reason, .. } => (reason.into(), id, String::new()),
        })
        .collect();
    found.sort();
    found
}

fn row(kind: &str, a: &str, b: &str) -> (String, String, String) {
    (kind.into(), a.into(), b.into())
}

#[test]
fn only_an_exact_unique_pair_in_the_window_is_suggested() {
    let buys = [buy("B", "2025-03-11T10:00:00Z", "100.00")];
    let fits = |l: Line| outcomes(&[l], &buys, &Decisions::default());
    assert_eq!(
        fits(line("L", "2025-03-01", "100")),
        [row("pair", "L", "B")],
        "10 days before"
    );
    assert_eq!(
        fits(line("L", "2025-03-12", "100.00")),
        [row("pair", "L", "B")],
        "1 day after"
    );
    for (date, amount) in [
        ("2025-02-28", "100.00"),
        ("2025-03-13", "100.00"),
        ("2025-03-10", "100.01"),
        ("2025-03-10", "102.00"),
        ("2025-03-10", "99.99"),
    ] {
        assert_eq!(
            fits(line("L", date, amount)),
            [row("no_exact_amount", "B", "")],
            "{date} {amount}"
        );
    }
    let chf = Line {
        currency: "CHF".into(),
        ..line("L", "2025-03-10", "100.00")
    };
    assert_eq!(fits(chf), [row("no_exact_amount", "B", "")]);
    let Outcome::Pair { reasons, .. } = &matching::suggest(
        &[Line {
            exchange: Some("kraken"),
            ..line("L", "2025-03-09", "100")
        }],
        &buys,
        &Decisions::default(),
    )[0] else {
        panic!()
    };
    assert_eq!(
        reasons,
        &[
            "same currency EUR",
            "bank amount equals the purchase value 100.00",
            "booked 2 days before the purchase",
            "counterparty or reference names Kraken",
            "matches the purchase's Kraken wallet"
        ]
    );
}

#[test]
fn two_candidates_or_a_split_are_left_unmatched_by_name() {
    let none = Decisions::default();
    let two_lines = outcomes(
        &[
            line("L1", "2025-03-10", "70"),
            line("L2", "2025-03-11", "70"),
        ],
        &[buy("B", "2025-03-11T10:00:00Z", "70")],
        &none,
    );
    assert_eq!(two_lines, [row("ambiguous", "B", "")]);
    let two_buys = outcomes(
        &[line("L", "2025-03-10", "70")],
        &[
            buy("B1", "2025-03-11T10:00:00Z", "70"),
            buy("B2", "2025-03-11T11:00:00Z", "70"),
        ],
        &none,
    );
    assert_eq!(
        two_buys,
        [
            row("ambiguous", "B1", ""),
            row("ambiguous", "B2", ""),
            row("ambiguous", "L", "")
        ]
    );
    let split = outcomes(
        &[line("L", "2025-03-10", "100")],
        &[
            buy("B1", "2025-03-11T10:00:00Z", "60"),
            buy("B2", "2025-03-11T11:00:00Z", "40"),
        ],
        &none,
    );
    assert_eq!(
        split,
        [
            row("no_exact_amount", "B1", ""),
            row("no_exact_amount", "B2", "")
        ]
    );
}

#[test]
fn decisions_remove_decided_lines_purchases_and_rejected_pairs() {
    let lines = [
        line("L1", "2025-03-10", "70"),
        line("L2", "2025-03-10", "80"),
    ];
    let buys = [
        buy("B1", "2025-03-11T10:00:00Z", "70"),
        buy("B2", "2025-03-11T10:00:00Z", "80"),
    ];
    let mut decided = Decisions::default();
    decided.accepted_lines.insert("L1".into());
    decided.accepted_buys.insert("B1".into());
    decided.rejected.insert(("L2".into(), "B2".into()));
    assert_eq!(
        outcomes(&lines, &buys, &decided),
        [row("no_exact_amount", "B2", "")]
    );
}

#[test]
fn the_book_lists_purchases_without_an_exact_value_and_refuses_unknown_ones() {
    let (dir, book) = book();
    let conn = book.connection();
    let file = dir.path().join("s.csv");
    fs::write(&file, csv_ref(&[MARCH, SALARY])).unwrap();
    import_file(conn, &dir.path().join("attachments"), &file, own(), false).unwrap();
    let found = matching::suggest_for_book(conn, &scope(), None).unwrap();
    let suggestion = &list(get(&found, "suggestions").unwrap())[0];
    assert_eq!(
        get(suggestion, "transaction_ids"),
        Some(&Value::List(vec![s("buy1")]))
    );
    assert_eq!(
        get(&found, "purchases_without_exact_fiat_value"),
        Some(&Value::List(vec![s("buy2")]))
    );
    assert_eq!(
        matching::suggest_for_book(conn, &scope(), Some("nope"))
            .unwrap_err()
            .code,
        "not_found"
    );
}

/// A decision a keep-decisions reset withholds (its transaction came back changed) no longer
/// hides the line from suggestions: the pair is offered for review again.
#[test]
fn a_reset_withheld_decision_is_suggested_again() {
    let (dir, book) = book();
    let conn = book.connection();
    let file = dir.path().join("s.csv");
    fs::write(&file, csv_ref(&[MARCH])).unwrap();
    import_file(conn, &dir.path().join("attachments"), &file, own(), false).unwrap();
    let suggested = |conn: &Connection| {
        let found = matching::suggest_for_book(conn, &scope(), None).unwrap();
        list(get(&found, "suggestions").unwrap()).len()
    };
    assert_eq!(suggested(conn), 1);
    conn.execute_batch("INSERT INTO bank_statement_line_decisions(line_id,transaction_id,profile_id,state,created_at,updated_at) SELECT id,'buy1','p','accepted','2025-04-01T00:00:00Z','2025-04-01T00:00:00Z' FROM bank_statement_lines").unwrap();
    assert_eq!(suggested(conn), 0);
    conn.execute_batch("INSERT INTO book_reset_transactions(transaction_id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,state,changed_fields_json,created_at) VALUES('buy1','w','p','kraken','f0','2025-03-05T10:00:00Z','inbound','BTC',1000000000,0,0,'changed','[\"amount\"]','2025-05-01T00:00:00Z')").unwrap();
    assert_eq!(suggested(conn), 1);
}

/// A map of column numbers can't tell a header from a data row: a comma file
/// whose descriptions hold semicolons would split on ';', take the first
/// transaction as the header and read a description suffix as an amount.
/// Refused instead of guessed; the same map reads an unambiguous file.
#[test]
fn a_positional_map_refuses_an_ambiguous_delimiter() {
    let options = ParseOptions {
        currency: Some("EUR".into()),
        ..mapped(kassiber_pytext::loads(r#"{"booking_date":1,"amount":2}"#).unwrap())
    };
    let comma = "Date,Amount,Description\n2025-01-01 12:00,10,payment;reference\n2025-01-02 12:00,20,payment;100\n";
    assert!(
        refused(comma, &options).contains("delimiter is ambiguous"),
        "{}",
        refused(comma, &options)
    );
    let plain =
        "Date,Amount,Description\n2025-01-01 12:00,10,payment\n2025-01-02 12:00,20,payment\n";
    assert_eq!(amounts(&read(plain, &options)), ["10.00", "20.00"]);
}

fn p2p(conn: &Connection, args: Value) -> kassiber_transactions::bank_statements::Result<Value> {
    use kassiber_transactions::bank_statements::{execute, Command};
    let cmd = Command::from_args("ui.source_funds.bank_lines.p2p", &args)?;
    execute(conn, &scope(), Path::new("unused"), &cmd)
}

#[test]
fn p2p_estimate_without_a_payment_preserves_unknowns_and_exclusions() {
    let (_dir, book) = book();
    let conn = book.connection();
    let args = || {
        dict([
            ("estimate", s("buy")),
            ("currency", s("EUR")),
            ("booking_date", s("2025-03-08")),
        ])
    };
    let first = |data: &Value| list(get(data, "movements").unwrap())[0].clone();
    conn.execute_batch(
        "INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity)
        VALUES('BTC-EUR','2025-03-05T09:00:00Z',47001,'47000','manual','2025','minute')",
    )
    .unwrap();
    let excluded = first(&p2p(conn, args()).unwrap());
    assert_eq!(get(&excluded, "estimated_market_value"), Some(&Value::Null));
    conn.execute_batch("UPDATE wallets SET kind='custom'; UPDATE transactions SET kind='deposit',fiat_value_exact=NULL,amount_includes_fee=0").unwrap();
    let result = p2p(conn, args()).unwrap();
    assert_eq!(int(&result, "candidate_count"), 1);
    for k in [
        "payment",
        "competing_payments",
        "payment_used",
        "stale_support",
    ] {
        assert_eq!(get(&result, k), Some(&Value::Null));
    }
    let projected = ai_projection(&result);
    assert_eq!(text(&first(&projected), "estimated_market_value"), "940.00");
    assert_eq!(get(&first(&projected), "implied_rate"), Some(&Value::Null));
    conn.execute_batch("UPDATE rates_cache SET timestamp='2025-03-05T10:01:00Z'")
        .unwrap();
    let unpriced = first(&p2p(conn, args()).unwrap());
    assert_eq!(get(&unpriced, "candidate"), Some(&Value::Bool(true)));
    assert_eq!(get(&unpriced, "estimated_market_value"), Some(&Value::Null));
    assert!(list(get(&unpriced, "reasons").unwrap()).contains(&s("no_benchmark")));
    for (field, v) in [
        ("estimate", "unknown"),
        ("amount", "-900"),
        ("line_id", "line"),
        ("booking_date", "2025-02-29"),
    ] {
        let mut bad = args();
        kassiber_envelope::set(&mut bad, field, s(v));
        assert_eq!(p2p(conn, bad).unwrap_err().code, "validation");
    }
}

#[test]
fn p2p_rechecks_changed_support_and_never_resurrects_a_payment() {
    let (dir, book) = book();
    let conn = book.connection();
    let root = dir.path().join("attachments");
    let file = dir.path().join("s.csv");
    fs::write(&file, csv_ref(&[MARCH])).unwrap();
    let imported = import_file(conn, &root, &file, own(), false).unwrap();
    let import = text(get(&imported, "import").unwrap(), "id");
    let line: String = conn
        .query_row("SELECT id FROM bank_statement_lines", [], |r| r.get(0))
        .unwrap();
    let compare = || p2p(conn, dict([("line_id", s(line.as_str()))]));
    let preview = compare().unwrap();
    let row = &list(get(&preview, "movements").unwrap())[0];
    assert!(list(get(row, "reasons").unwrap()).contains(&s("platform")));
    assert!(!format!("{preview:?}").contains("Payward"));
    conn.execute_batch("UPDATE wallets SET kind='custom'; UPDATE transactions SET kind='deposit',fiat_value_exact=NULL WHERE id='buy1'").unwrap();
    assert_eq!(int(&compare().unwrap(), "candidate_count"), 1);
    conn.execute_batch("INSERT INTO bank_statement_line_decisions(line_id,transaction_id,profile_id,state,created_at,updated_at) SELECT id,'buy1','p','rejected','2025','2025' FROM bank_statement_lines").unwrap();
    let rejected = compare().unwrap();
    let row = &list(get(&rejected, "movements").unwrap())[0];
    assert!(list(get(row, "reasons").unwrap()).contains(&s("rejected")));
    assert_eq!(get(row, "implied_rate"), Some(&Value::Null));
    conn.execute_batch(
        "UPDATE bank_statement_line_decisions SET state='accepted', transaction_id='gone'",
    )
    .unwrap();
    assert_eq!(
        get(&compare().unwrap(), "payment_used"),
        Some(&Value::Bool(true))
    );
    matching::reject(
        conn,
        &scope(),
        std::slice::from_ref(&line),
        &["gone".to_owned()],
    )
    .unwrap();
    store::rollback(conn, &scope(), &root, &import, true).unwrap();
    assert_eq!(compare().unwrap_err().code, "not_found");
    import_file(conn, &root, &file, own(), false).unwrap();
    assert_eq!(compare().unwrap_err().code, "not_found");
    assert_eq!(count(conn, "SELECT count(*) FROM transactions"), 2);
}

#[test]
fn p2p_keeps_a_movement_with_an_open_custody_review_out() {
    let (_dir, book) = book();
    let conn = book.connection();
    conn.execute_batch("UPDATE wallets SET kind='custom'; UPDATE transactions SET kind='deposit',fiat_value_exact=NULL WHERE id='buy1'").unwrap();
    let compare = || {
        p2p(
            conn,
            dict([
                ("estimate", s("buy")),
                ("currency", s("EUR")),
                ("booking_date", s("2025-03-05")),
            ]),
        )
        .unwrap()
    };
    assert_eq!(int(&compare(), "candidate_count"), 1);
    // An authored component can be active without an effective membership
    // or a journal decision, for example while its legs still disagree.
    conn.execute_batch(
        "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at)
         VALUES('c','c','w','p',1,'transfer','active','2025');
         INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,anchor_transaction_id,created_at)
         VALUES('l','c','w','p',0,'destination','bitcoin','BTC','asset','BTC',1,'buy1','2025')",
    )
    .unwrap();
    let result = compare();
    assert_eq!(int(&result, "candidate_count"), 0);
    let row = &list(get(&result, "movements").unwrap())[0];
    assert!(list(get(row, "reasons").unwrap()).contains(&s("custody_link")));
    conn.execute_batch("UPDATE custody_components SET state='superseded'")
        .unwrap();
    assert_eq!(int(&compare(), "candidate_count"), 1);
}

#[test]
fn p2p_stops_at_escrow_holds_and_linked_round_trips() {
    let (_dir, book) = book();
    let conn = book.connection();
    conn.execute_batch("UPDATE wallets SET kind='custom'; UPDATE transactions SET kind='deposit',external_id='payout',fiat_value_exact=NULL WHERE id='buy1'").unwrap();
    let args = || {
        dict([
            ("amount", s("-1000")),
            ("currency", s("EUR")),
            ("booking_date", s("2025-03-05")),
        ])
    };
    let reasons = || {
        let result = p2p(conn, args()).unwrap();
        let row = &list(get(&result, "movements").unwrap())[0];
        list(get(row, "reasons").unwrap()).to_vec()
    };
    kassiber_store::optional::ensure(conn, kassiber_store::optional::PROVIDER_TRADE_HOLDS).unwrap();
    conn.execute_batch(r#"INSERT INTO provider_trade_holds(id,workspace_id,profile_id,provider,trade_id,trade_status,reason,state,txids_json,created_at,updated_at)
      VALUES('h','w','p','bisq','trade','Mediated','not_completed','held','["payout"]','2025','2025')"#).unwrap();
    assert!(reasons().contains(&s("bisq_escrow")));
    conn.execute_batch("UPDATE transactions SET external_id='other',payment_hash='same'; UPDATE transactions SET direction='outbound' WHERE id='buy2'").unwrap();
    assert!(reasons().contains(&s("possible_own_transfer")));
    assert!(reasons().contains(&s("repeated_payment_hash")));
    conn.execute_batch("UPDATE transactions SET direction='inbound' WHERE id='buy2'")
        .unwrap();
    assert!(reasons().contains(&s("shared_or_private")));
    for (field, val) in [
        ("days", Value::Int(32.into())),
        ("days", Value::Float(1.0)),
        ("line_id", s("line")),
        ("file_path", s("private")),
    ] {
        let mut bad = args();
        kassiber_envelope::set(&mut bad, field, val);
        assert_eq!(p2p(conn, bad).unwrap_err().code, "validation");
    }
}
