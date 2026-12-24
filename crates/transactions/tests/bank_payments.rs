//! Comparing bank payments with Bitcoin movements
//! (docs/reference/bank-statements.md#compare-a-payment). The movement kinds
//! are the ones the importers and node syncs store.
use kassiber_envelope::{get, py_str};
use kassiber_pyjson::Value;
use kassiber_store::{optional, rusqlite::Connection, Book};
use kassiber_transactions::{
    bank_statements::{execute, matching, store, Command, P2P_STATEMENT},
    kinds::unclassified,
    Scope,
};
use std::path::Path;

const SCOPE: Scope<'static> = Scope {
    workspace_id: "w",
    profile_id: "p",
};
const PAID: &str = r#"{"amount":"-1000","currency":"EUR","booking_date":"2025-03-03"}"#;

/// A book with one market price, 47,000 EUR an hour before the movements.
fn book(movements: &[(&str, &str, i64)]) -> (tempfile::TempDir, Book) {
    let dir = tempfile::tempdir().unwrap();
    let book = Book::create(&dir.path().join("data"), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,created_at) VALUES('p','w','Main','EUR','2025');
         INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('own','w','p','Own','custom','2025');
         INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity)
         VALUES('BTC-EUR','2025-03-03T09:00:00Z',47001,'47000','manual','2025','minute');",
    )
    .unwrap();
    for (id, kind, amount) in movements {
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,asset,direction,amount,fee,amount_includes_fee,occurred_at,kind,created_at)
             VALUES(?1,'w','p','own',?1,'BTC',iif(?3<0,'outbound','inbound'),abs(?3),0,0,'2025-03-03T10:00:00Z',?2,'2025')",
            (id, kind, amount),
        )
        .unwrap();
    }
    (dir, book)
}

fn ask(conn: &Connection, payments: &str, days: u8) -> Result<Value, String> {
    let args =
        kassiber_pytext::loads(&format!(r#"{{"payments":[{payments}],"days":{days}}}"#)).unwrap();
    Command::from_args("ui.source_funds.bank_lines.p2p", &args)
        .and_then(|command| execute(conn, &SCOPE, Path::new("unused"), &command))
        .map_err(|e| e.code)
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    match get(value, key) {
        Some(Value::List(items)) => items.clone(),
        other => panic!("{key}: {other:?}"),
    }
}

fn text(value: &Value, key: &str) -> String {
    py_str(get(value, key).unwrap())
}

/// `candidates/rivals`, or the reason why the payment was not compared.
fn rows(answer: &Value) -> Vec<String> {
    list(answer, "rows")
        .iter()
        .map(|row| match text(row, "reason").as_str() {
            "None" => format!("{}/{}", text(row, "candidates"), text(row, "rivals")),
            reason => reason.to_owned(),
        })
        .collect()
}

fn reasons(conn: &Connection, id: &str) -> String {
    let answer = ask(conn, PAID, 3).unwrap();
    let row = &list(&answer, "rows")[0];
    let movement = list(row, "movements")
        .into_iter()
        .find(|m| text(m, "transaction_id") == id)
        .unwrap();
    list(&movement, "reasons")
        .iter()
        .map(py_str)
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn receipts_and_payments_of_every_wallet_kind_count_until_someone_says_what_they_were() {
    for kind in [
        "",
        "deposit",
        "receive",
        "transfer",
        "unknown",
        "lnd_invoice",
        "cln_invoice",
        "lightning_received",
    ] {
        assert!(unclassified(true, kind), "{kind}");
    }
    for kind in [
        "",
        "withdrawal",
        "send",
        "lnd_pay",
        "cln_pay",
        "lightning_sent",
    ] {
        assert!(unclassified(false, kind), "{kind}");
    }
    for kind in ["buy", "income", "routing_income", "mining"] {
        assert!(!unclassified(true, kind), "{kind}");
    }
    for kind in ["sell", "spend", "gift", "lost"] {
        assert!(!unclassified(false, kind), "{kind}");
    }
    let (_dir, book) = book(&[
        ("lnd", "lnd_invoice", 2_000_000_000),
        ("cln", "cln_invoice", 2_000_000_000),
        ("phoenix", "lightning_received", 2_000_000_000),
        ("bought", "buy", 2_000_000_000),
        ("lnd-out", "lnd_pay", -2_000_000_000),
        ("cln-out", "cln_pay", -2_000_000_000),
        ("phoenix-out", "lightning_sent", -2_000_000_000),
        ("sold", "sell", -2_000_000_000),
    ]);
    let conn = book.connection();
    let sold = PAID.replace("-1000", "1000");
    assert_eq!(rows(&ask(conn, PAID, 0).unwrap()), ["3/0"]);
    assert_eq!(rows(&ask(conn, &sold, 0).unwrap()), ["3/0"]);
    assert_eq!(reasons(conn, "bought"), "classified");
}

#[test]
fn the_price_uses_the_amount_without_the_network_fee_and_the_market_before_it() {
    let (_dir, book) = book(&[
        ("sale", "withdrawal", -2_000_001_000),
        ("typo", "withdrawal", -200_000_000),
    ]);
    let conn = book.connection();
    conn.execute_batch(
        "UPDATE transactions SET fee=1000,amount_includes_fee=1 WHERE id='sale';
         INSERT INTO rates_cache(pair,timestamp,rate,rate_exact,source,fetched_at,granularity)
         VALUES('BTC-EUR','2025-03-03T10:00:01Z',60000,'60000','manual','2025','minute')",
    )
    .unwrap();
    let paid = PAID.replace("-1000", "1000");
    let movement = |id: &str| {
        let row = list(&ask(conn, &paid, 3).unwrap(), "rows").remove(0);
        list(&row, "movements")
            .into_iter()
            .find(|m| text(m, "transaction_id") == id)
            .unwrap()
    };
    let sale = movement("sale");
    for (key, want) in [
        ("wallet", "Own"),
        ("occurred_at", "2025-03-03T10:00:00Z"),
        ("principal_msat", "2000000000"),
        ("fee_msat", "1000"),
        ("rate", "50000.00"),
        ("premium_percent", "6.38"),
    ] {
        assert_eq!(text(&sale, key), want, "{key}");
    }
    let market = get(&sale, "market").unwrap();
    assert_eq!(
        (text(market, "rate"), text(market, "source")),
        ("47000".into(), "manual".into())
    );
    // Ten times the market price is a misplaced decimal point, no premium.
    assert_eq!(list(&movement("typo"), "reasons").len(), 1);
    // A wallet that reports the debit without splitting its fee.
    conn.execute_batch(
        r#"UPDATE transactions SET fee=0,amount_includes_fee=0,raw_json='{"_kassiber_fee_included":true}' WHERE id='sale'"#,
    )
    .unwrap();
    let unknown = movement("sale");
    assert_eq!(text(&unknown, "rate"), "None");
    assert_eq!(py_str(&list(&unknown, "reasons")[0]), "unknown_amount");
    // Without a market price the movement stays, and its premium is unknown.
    conn.execute_batch("DELETE FROM rates_cache; UPDATE transactions SET raw_json='{}'")
        .unwrap();
    let unpriced = movement("sale");
    assert_eq!(list(&unpriced, "reasons").len(), 0);
    assert_eq!(text(&unpriced, "premium_percent"), "None");
}

#[test]
fn a_movement_another_record_explains_stays_out_and_says_why() {
    let (_dir, book) = book(&[("receipt", "deposit", 2_000_000_000)]);
    let conn = book.connection();
    optional::ensure(conn, optional::PROVIDER_TRADE_HOLDS).unwrap();
    assert_eq!(reasons(conn, "receipt"), "");
    for (change, undo, reason) in [
        // Active but with legs that still disagree: no membership, no decision.
        (
            "INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at) VALUES('c','c','w','p',1,'transfer','active','2025');
             INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,anchor_transaction_id,created_at)
             VALUES('l','c','w','p',0,'destination','bitcoin','BTC','asset','BTC',1,'receipt','2025')",
            "UPDATE custody_components SET state='superseded'",
            "linked",
        ),
        (
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,external_id,asset,direction,amount,occurred_at,created_at)
             VALUES('other','w','p','own','other','same','BTC','outbound',2000000000,'2025-03-03T10:00:00Z','2025');
             UPDATE transactions SET external_id='same'",
            "DELETE FROM transactions WHERE id='other'",
            "repeated",
        ),
        (
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,payment_hash,asset,direction,amount,occurred_at,created_at)
             VALUES('other','w','p','own','other','hash','BTC','outbound',2000000000,'2025-03-03T10:00:00Z','2025');
             UPDATE transactions SET payment_hash='hash'",
            "DELETE FROM transactions WHERE id='other'",
            "repeated",
        ),
        // A fee bump can still replace it.
        (
            r#"UPDATE transactions SET raw_json='{"tx":{"status":{"confirmed":false}}}'"#,
            r#"UPDATE transactions SET raw_json='{"tx":{"status":{"confirmed":true}}}'"#,
            "unconfirmed",
        ),
        (
            r#"UPDATE transactions SET external_id='PAYOUT';
             INSERT INTO provider_trade_holds(id,workspace_id,profile_id,provider,trade_id,trade_status,reason,state,txids_json,created_at,updated_at)
             VALUES('h','w','p','bisq','trade','Mediated','not_completed','held','["payout"]','2025','2025')"#,
            "UPDATE transactions SET external_id=NULL",
            "escrow",
        ),
        (
            "UPDATE transactions SET fiat_value_exact='900',pricing_source_kind='generic_import'",
            "UPDATE transactions SET pricing_source_kind=NULL",
            // Nobody knows where this price came from.
            "priced",
        ),
        ("SELECT 1", "UPDATE transactions SET fiat_value_exact=NULL", "priced"),
        (
            "UPDATE transactions SET kind_override='income'",
            "UPDATE transactions SET kind_override=NULL",
            "classified",
        ),
        (
            "UPDATE wallets SET kind='kraken'",
            "UPDATE wallets SET kind='custom'",
            "platform",
        ),
    ] {
        let read = |sql: &str| conn.execute_batch(sql).unwrap();
        read(change);
        assert_eq!(reasons(conn, "receipt"), reason, "{change}");
        read(undo);
    }
    for source in ["fmv_provider", "manual_rate_cache", "manual_override"] {
        conn.execute(
            "UPDATE transactions SET fiat_value_exact='940',pricing_source_kind=?",
            [source],
        )
        .unwrap();
        assert_eq!(reasons(conn, "receipt"), "", "{source}");
    }
}

#[test]
fn payments_that_could_be_mixed_up_name_each_other() {
    let (_dir, book) = book(&[
        ("one", "deposit", 2_000_000_000),
        ("later", "deposit", 1_000_000_000),
    ]);
    let conn = book.connection();
    conn.execute_batch(
        "UPDATE transactions SET occurred_at='2025-03-20T10:00:00Z' WHERE id='later'",
    )
    .unwrap();
    let same_day_later = PAID.replace("03-03", "03-05");
    let other_amount = PAID.replace("-1000", "-990");
    let elsewhere = PAID.replace("03-03", "03-20");
    // Equal payments two days apart, and one of another amount that could
    // also have paid for the only receipt.
    let answer = ask(
        conn,
        &[PAID, &same_day_later, &other_amount, &elsewhere].join(","),
        3,
    )
    .unwrap();
    assert_eq!(rows(&answer), ["1/2", "1/2", "1/2", "1/0"]);
    // A longer list shows only what fits.
    assert_eq!(list(&list(&answer, "rows")[3], "movements").len(), 1);
}

#[test]
fn stored_lines_are_compared_once_and_count_as_rivals_of_a_typed_payment() {
    let (dir, book) = book(&[("receipt", "deposit", 2_000_000_000)]);
    let conn = book.connection();
    let file = dir.path().join("statement.csv");
    std::fs::write(
        &file,
        "Buchungsdatum;Empfänger;Verwendungszweck;Bankreferenz;Betrag;Währung
03.03.2025;PRIVATE Person;PRIVATE text;A;-1.000,00;EUR
04.03.2025;PRIVATE Person;PRIVATE text;B;-1.000,00;EUR
",
    )
    .unwrap();
    let import = kassiber_pytext::loads(&format!(
        r#"{{"file_path":{},"account":"Giro"}}"#,
        kassiber_pyjson::dumps(
            &Value::from(file.to_str().unwrap()),
            &kassiber_pyjson::Options::default()
        )
        .unwrap()
    ))
    .unwrap();
    let command = Command::from_args("ui.documents.import_statement", &import).unwrap();
    execute(conn, &SCOPE, &dir.path().join("attachments"), &command).unwrap();
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM bank_statement_lines ORDER BY booking_date")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let line = |i: usize| format!(r#"{{"line_id":"{}"}}"#, ids[i]);
    assert_eq!(rows(&ask(conn, PAID, 3).unwrap()), ["1/2"]);
    let both = ask(conn, &format!("{},{}", line(0), line(1)), 3).unwrap();
    assert_eq!(rows(&both), ["1/1", "1/1"]);
    // One wants the same receipt, two others look the same: three rivals.
    let other_amount = PAID.replace("-1000", "-990");
    let mixed = ask(conn, &format!("{PAID},{other_amount}"), 3).unwrap();
    assert_eq!(rows(&mixed), ["1/3", "1/1"]);
    assert!(!format!("{both:?}").contains("PRIVATE"));

    let first = std::slice::from_ref(&ids[0]);
    matching::reject(conn, &SCOPE, first, &["receipt".into()]).unwrap();
    assert_eq!(rows(&ask(conn, &line(0), 3).unwrap()), ["0/1"]);
    // An accepted line stays used after its purchase left the book.
    conn.execute_batch(
        "UPDATE bank_statement_line_decisions SET state='accepted',transaction_id='gone'",
    )
    .unwrap();
    assert_eq!(rows(&ask(conn, &line(0), 3).unwrap()), ["payment_used"]);
    assert_eq!(
        ask(conn, r#"{"line_id":"missing"}"#, 3),
        Err("not_found".into())
    );
    assert!(store::tables_present(conn).unwrap());
}

#[test]
fn a_payment_that_cannot_be_compared_says_why_without_stopping_the_others() {
    let many: Vec<_> = (0..201).map(|i| format!("t{i}")).collect();
    let movements: Vec<_> = many
        .iter()
        .map(|id| (id.as_str(), "deposit", 2_000_000_000))
        .collect();
    let (_dir, book) = book(&movements);
    let conn = book.connection();
    let dollars = PAID.replace("EUR", "USD");
    let quiet = PAID.replace("03-03", "05-03");
    let answer = ask(conn, &[PAID, &dollars, &quiet].join(","), 3).unwrap();
    assert_eq!(
        rows(&answer),
        ["too_many_movements", "other_currency", "0/0"]
    );
    for refused in [
        PAID.replace("-1000", "0"),
        PAID.replace("-1000", "1e3"),
        PAID.replace("03-03", "02-29"),
        PAID.replace("EUR", "BTC"),
        PAID.replace('{', r#"{"line_id":"x","#),
        String::new(),
        vec![PAID; 251].join(","),
    ] {
        assert_eq!(
            ask(conn, &refused, 3),
            Err("validation".into()),
            "{refused:.60}"
        );
    }
    assert_eq!(ask(conn, PAID, 32), Err("validation".into()));
    // The largest payment for the smallest amount still formats.
    conn.execute_batch("DELETE FROM transactions WHERE id<>'t0'; UPDATE transactions SET amount=1")
        .unwrap();
    let huge = PAID.replace("-1000", "-999999999999999.99");
    assert_eq!(rows(&ask(conn, &huge, 3).unwrap()), ["0/0"]);
}

/// The desktop's answer for a statement file, or for the saved lines.
fn statement(conn: &Connection, file: Option<&Path>, offset: usize) -> Value {
    let args = kassiber_envelope::dict([
        (
            "file_path",
            file.map_or(Value::Null, |f| Value::from(f.to_str().unwrap())),
        ),
        ("offset", offset.into()),
    ]);
    let command = Command::from_args(P2P_STATEMENT, &args).unwrap();
    execute(conn, &SCOPE, Path::new("unused"), &command).unwrap()
}

/// `counterparty rivals alone` of every listed payment.
fn listed(answer: &Value) -> Vec<String> {
    list(answer, "rows")
        .iter()
        .map(|row| {
            let trade = &list(row, "movements")[0];
            let trade = get(get(trade, "operation").unwrap(), "trade").unwrap();
            [
                text(row, "counterparty_name"),
                text(row, "rivals"),
                text(trade, "alone"),
            ]
            .join(" ")
        })
        .collect()
}

const HEAD: &str = "Buchungsdatum;Empfänger;Verwendungszweck;Bankreferenz;Betrag;Währung\n";

#[test]
fn a_statement_file_lists_only_payments_a_movement_fits_and_saves_nothing() {
    let (dir, book) = book(&[("receipt", "deposit", 2_000_000_000)]);
    let conn = book.connection();
    let file = dir.path().join("statement.csv");
    let write = |lines: &str| std::fs::write(&file, format!("{HEAD}{lines}")).unwrap();
    // No account is asked for. Rent has the right date but no such price, and
    // a line in another currency is only counted.
    write(
        "03.03.2025;Alice;Trade;A;-1.000,00;EUR
03.03.2025;Landlord;Rent;B;-90,00;EUR
03.03.2025;Shop;Dollars;C;-1.000,00;USD
01.05.2025;Bob;Later;D;-1.000,00;EUR
",
    );
    let alone = statement(conn, Some(&file), 0);
    assert_eq!(listed(&alone), ["Alice 0 False"]);
    assert_eq!(text(&alone, "total"), "4");
    assert_eq!(text(&alone, "next_offset"), "None");
    let skipped = get(&alone, "skipped").unwrap();
    assert_eq!(text(skipped, "other_currency"), "1");
    assert!(!store::tables_present(conn).unwrap());
    // The counterparty is for the owner's screen only.
    let for_ai = kassiber_transactions::bank_statements::ai_projection(&alone);
    assert!(!format!("{for_ai:?}").contains("Alice"));
    // Another payment of the same money, or one that wants the same receipt.
    write(
        "03.03.2025;Alice;Trade;A;-1.000,00;EUR
04.03.2025;Carol;Trade;B;-1.000,00;EUR
03.03.2025;Dave;Trade;C;-990,00;EUR
",
    );
    let rivals = statement(conn, Some(&file), 0);
    assert_eq!(
        listed(&rivals),
        ["Carol 2 True", "Alice 2 True", "Dave 2 True"]
    );
}

#[test]
fn a_file_line_that_was_imported_before_is_the_same_payment() {
    let (dir, book) = book(&[("receipt", "deposit", 2_000_000_000)]);
    let conn = book.connection();
    let file = dir.path().join("statement.csv");
    std::fs::write(
        &file,
        format!("{HEAD}03.03.2025;Alice;Trade;A;-1.000,00;EUR\n"),
    )
    .unwrap();
    let import = kassiber_envelope::dict([
        ("file_path", Value::from(file.to_str().unwrap())),
        ("account", "Giro".into()),
    ]);
    let command = Command::from_args("ui.documents.import_statement", &import).unwrap();
    execute(conn, &SCOPE, &dir.path().join("attachments"), &command).unwrap();
    for source in [Some(file.as_path()), None] {
        assert_eq!(
            listed(&statement(conn, source, 0)),
            ["Alice 0 False"],
            "{source:?}"
        );
    }
    let id: String = conn
        .query_row("SELECT id FROM bank_statement_lines", [], |r| r.get(0))
        .unwrap();
    matching::reject(conn, &SCOPE, &[id], &["receipt".into()]).unwrap();
    assert!(listed(&statement(conn, Some(&file), 0)).is_empty());
}

#[test]
fn equal_lines_of_two_accounts_are_told_apart_only_by_a_file_that_names_its_account() {
    let (dir, book) = book(&[("receipt", "deposit", 2_000_000_000)]);
    let conn = book.connection();
    let file = dir.path().join("statement.xml");
    // The name contains an account number.
    let write = |account: &str| {
        let own = match account {
            "" => String::new(),
            iban => format!("<Acct><Id><IBAN>{iban}</IBAN></Id></Acct>"),
        };
        let line = r#"<Ntry><Amt Ccy="EUR">1000.00</Amt><CdtDbtInd>DBIT</CdtDbtInd><Sts>BOOK</Sts><BookgDt><Dt>2025-03-03</Dt></BookgDt><NtryDtls><TxDtls><RltdPties><Cdtr><Nm>Alice AT611904300234573201</Nm></Cdtr></RltdPties></TxDtls></NtryDtls></Ntry>"#;
        let name = "urn:iso:std:iso:20022:tech:xsd:camt.053.001.02";
        std::fs::write(&file, format!(r#"<Document xmlns="{name}"><BkToCstmrStmt><Stmt>{own}{line}</Stmt></BkToCstmrStmt></Document>"#)).unwrap();
    };
    let accounts = ["AT611904300234573201", "DE89370400440532013000"];
    for account in accounts {
        write(account);
        let import = kassiber_envelope::dict([("file_path", Value::from(file.to_str().unwrap()))]);
        let command = Command::from_args("ui.documents.import_statement", &import).unwrap();
        execute(conn, &SCOPE, &dir.path().join("attachments"), &command).unwrap();
    }
    let line = |answer: &Value| text(get(&list(answer, "rows")[0], "payment").unwrap(), "line_id");
    for account in accounts {
        write(account);
        let sql = "SELECT id FROM bank_statement_lines WHERE account_id=?";
        let id: String = conn.query_row(sql, [account], |r| r.get(0)).unwrap();
        assert_eq!(line(&statement(conn, Some(&file), 0)), id);
    }
    write("");
    let open = statement(conn, Some(&file), 0);
    assert_eq!(line(&open), "None");
    assert!(!format!("{open:?}").contains(accounts[0]));
}

#[test]
fn a_long_statement_goes_on_after_a_page_and_knows_rivals_of_the_next_one() {
    let ids: Vec<_> = (0..60).map(|i| format!("t{i}")).collect();
    let movements: Vec<_> = ids
        .iter()
        .map(|id| (id.as_str(), "deposit", 2_000_000_000))
        .collect();
    let (dir, book) = book(&movements);
    let conn = book.connection();
    // One receipt every ten days, and one payment for each.
    conn.execute_batch(
        "UPDATE transactions SET occurred_at=strftime('%Y-%m-%dT10:00:00Z','2025-03-03','-'||(10*substr(id,2))||' days')",
    )
    .unwrap();
    let day = |i: i64| -> String {
        conn.query_row(
            "SELECT strftime('%d.%m.%Y','2025-03-03','-'||?||' days')",
            [i],
            |r| r.get(0),
        )
        .unwrap()
    };
    let mut lines: String = (0..60)
        .map(|i| format!("{};P{i};Trade;R{i};-1.000,00;EUR\n", day(10 * i)))
        .collect();
    // Two days before the last payment of the first page.
    lines += &format!("{};Twin;Trade;T;-1.000,00;EUR\n", day(492));
    let file = dir.path().join("statement.csv");
    std::fs::write(&file, format!("{HEAD}{lines}")).unwrap();
    let first = statement(conn, Some(&file), 0);
    assert_eq!(list(&first, "rows").len(), 50);
    assert_eq!(listed(&first)[49], "P49 1 True");
    assert_eq!(text(&first, "next_offset"), "50");
    let second = statement(conn, Some(&file), 50);
    assert_eq!(listed(&second)[..2], ["Twin 1 True", "P50 0 False"]);
    assert_eq!(list(&second, "rows").len(), 11);
    assert_eq!(text(&second, "next_offset"), "None");
}
