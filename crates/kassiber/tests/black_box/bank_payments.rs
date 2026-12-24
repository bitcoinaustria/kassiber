//! Booking a compared bank payment through a review, end to end: what it does
//! to the tax figures, and that one payment never prices two trades
//! (docs/reference/bank-statements.md#book-a-trade).
use crate::support::Sandbox;
use serde_json::{json, Value};

const BOOK: &str = "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025');
INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('t','w','p','treasury','Treasury','asset','2025');
INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');";

fn scope() -> Value {
    json!({"workspace_id": "w", "profile_id": "p"})
}

fn wallet(book: &Sandbox, label: &str) {
    let made = book
        .machine(&["wallets", "create", "--label", label, "--kind", "custom"])
        .json();
    assert!(made["data"].is_object(), "{made}");
}

fn csv(book: &Sandbox, wallet: &str, rows: &[&str], fee_inside: bool) {
    let file = book.path("import.csv");
    let head = "txid,occurred_at,confirmed_at,direction,asset,amount,fee,kind";
    std::fs::write(&file, format!("{head}\n{}\n", rows.join("\n"))).unwrap();
    let file = file.to_str().unwrap();
    let done = book
        .machine(&[
            "wallets",
            "import-csv",
            "--wallet",
            wallet,
            "--file",
            file,
            "--amount-includes-fee",
            if fee_inside { "true" } else { "false" },
        ])
        .json();
    assert!(done["data"].is_object(), "{done}");
}

/// A book with a wallet of plain receipts and sends, as an import writes them.
fn book(rows: &[&str]) -> Sandbox {
    book_with(rows, false)
}

fn book_with(rows: &[&str], fee_inside: bool) -> Sandbox {
    let book = Sandbox::book(BOOK);
    wallet(&book, "Own");
    csv(&book, "Own", rows, fee_inside);
    book
}

const RECEIPT: &str = "aa01,2025-03-03T10:00:00Z,2025-03-03T10:20:00Z,inbound,BTC,0.02,0,";
const NEAR: &str = "aa02,2025-03-03T18:00:00Z,2025-03-03T18:20:00Z,inbound,BTC,0.0202,0,";
const SALE: &str = "cc01,2025-06-01T10:00:00Z,2025-06-01T10:30:00Z,outbound,BTC,0.01,0.0001,";

fn tx(book: &Sandbox, external: &str) -> String {
    book.query_strings(&format!(
        "SELECT id FROM transactions WHERE external_id='{external}'"
    ))
    .remove(0)
}

fn daemon(book: &Sandbox, kind: &str, mut args: Value) -> Value {
    if !kind.ends_with(".p2p") {
        args["expected_scope"] = scope();
    }
    let lines = book.daemon(&[json!({"request_id": "r", "kind": kind, "args": args})]);
    serde_json::from_str(&lines[0]).unwrap()
}

fn paid(amount: &str, day: &str) -> Value {
    json!({"amount": amount, "currency": "EUR", "booking_date": day})
}

fn compare(book: &Sandbox, payments: &[Value]) -> Value {
    let answer = daemon(
        book,
        "ui.source_funds.bank_lines.p2p",
        json!({"payments": payments}),
    );
    assert!(answer["data"]["rows"].is_array(), "{answer}");
    answer["data"].clone()
}

/// The operation that books row `row` to the movement with this reference.
fn operation(book: &Sandbox, compared: &Value, row: usize, external: &str) -> Value {
    let id = tx(book, external);
    let movements = compared["rows"][row]["movements"].as_array().unwrap();
    let movement = movements
        .iter()
        .find(|m| m["transaction_id"] == json!(id))
        .unwrap_or_else(|| panic!("{external}: {compared}"));
    movement["operation"].clone()
}

fn plan(book: &Sandbox, operations: &[Value]) -> Value {
    let version = book
        .query_strings("SELECT CAST(journal_input_version AS TEXT) FROM profiles")
        .remove(0);
    let version: u64 = version.parse().unwrap();
    daemon(
        book,
        "ui.review.plan",
        json!({"operations": operations, "expected_input_version": version}),
    )
}

fn apply(book: &Sandbox, plan: &Value) -> Value {
    let key = plan["data"]["digest"].clone();
    daemon(
        book,
        "ui.review.apply",
        json!({"artifact": plan["data"], "idempotency_key": key}),
    )
}

/// Compare one payment and book it to this movement. The edit's event ID.
#[track_caller]
fn trade(book: &Sandbox, payment: Value, external: &str) -> String {
    let compared = compare(book, &[payment]);
    let done = apply(
        book,
        &plan(book, &[operation(book, &compared, 0, external)]),
    );
    let event = &done["data"]["operations"][0]["result"]["history_event_id"];
    assert!(event.is_string(), "{done}");
    event.as_str().unwrap().to_owned()
}

/// The answer of an undo of one edit, or of one field in it.
fn revert(book: &Sandbox, external: &str, event: &str, field: Option<&str>) -> Value {
    let id = tx(book, external);
    let mut args = vec!["metadata", "records", "history", "revert"];
    args.extend(["--transaction", &id, "--event", event]);
    args.extend(field.iter().flat_map(|field| ["--field", field]));
    book.machine(&args).json()
}

/// The event ID of an undo that worked.
#[track_caller]
fn undo(book: &Sandbox, external: &str, event: &str) -> String {
    let done = revert(book, external, event, None);
    assert_eq!(done["data"]["updated"], true, "{done}");
    done["data"]["history_event_id"].as_str().unwrap().into()
}

/// `reason candidates rivals` of one payment.
fn seen(book: &Sandbox, payment: &Value) -> String {
    let row = &compare(book, std::slice::from_ref(payment))["rows"][0];
    let reason = row["reason"].as_str().unwrap_or("open");
    format!("{reason} {} {}", row["candidates"], row["rivals"])
}

fn code(answer: &Value) -> &str {
    answer["error"]["code"].as_str().unwrap_or("none")
}

fn import(book: &Sandbox, lines: &[(&str, &str, &str)]) -> Vec<Value> {
    let file = book.path("statement.csv");
    let rows: Vec<_> = lines
        .iter()
        .map(|(day, amount, reference)| {
            format!("{day}.2025;PRIVATE Person;PRIVATE text;{reference};{amount};EUR")
        })
        .collect();
    let head = "Buchungsdatum;Empfänger;Verwendungszweck;Bankreferenz;Betrag;Währung";
    std::fs::write(&file, format!("{head}\n{}\n", rows.join("\n"))).unwrap();
    let file = file.to_str().unwrap();
    let done = book
        .machine(&[
            "documents",
            "import-statement",
            "--file",
            file,
            "--account",
            "Giro",
        ])
        .json();
    assert_eq!(done["data"]["lines_new"], lines.len(), "{done}");
    book.query_strings("SELECT id FROM bank_statement_lines ORDER BY line_index")
        .iter()
        .map(|id| json!({"line_id": id}))
        .collect()
}

#[test]
fn a_booked_purchase_and_sale_set_basis_and_proceeds_without_the_network_fee() {
    // The fee beside the amount, and the fee inside a debit of 0.0101 BTC.
    let debit = SALE.replace("BTC,0.01,", "BTC,0.0101,");
    for (sale, fee_inside) in [(SALE, false), (debit.as_str(), true)] {
        let book = book_with(&[RECEIPT, sale], fee_inside);
        let bought = compare(&book, &[paid("-1000", "2025-03-03")]);
        let sold = compare(&book, &[paid("700", "2025-06-01")]);
        let operations = [
            operation(&book, &bought, 0, "aa01"),
            operation(&book, &sold, 0, "cc01"),
        ];
        let preview = plan(&book, &operations);
        assert_eq!(
            preview["data"]["after"]["tax"]["years"][0]["realized_gain_loss"], "195.00",
            "{preview}"
        );
        assert!(book
            .query_strings("SELECT id FROM transactions WHERE kind_override IS NOT NULL")
            .is_empty());
        let done = apply(&book, &preview);
        assert_eq!(done["data"]["status"], "verified", "{done}");
        // 700 EUR for 0.01 BTC. The 0.0001 BTC fee leaves with its own cost.
        assert_eq!(
            book.query_strings(
                "SELECT printf('%.2f %.2f %.2f',j.proceeds,j.cost_basis,j.gain_loss)
                 FROM journal_entries j WHERE j.entry_type='disposal'"
            ),
            ["700.00 505.00 195.00"]
        );
        assert_eq!(
            book.query_strings(
                "SELECT kind_override||' '||fiat_value_exact||' '||CAST(fiat_rate_exact AS REAL)
                 FROM transactions ORDER BY occurred_at"
            ),
            ["buy 1000.00 50000.0", "sell 700.00 70000.0"]
        );
        // Matches lists both and counts them in the yearly premium.
        let matches = daemon(&book, "ui.transfers.list", json!({"economics": true}));
        let annual = matches["data"]["annual"].as_array().unwrap();
        assert_eq!(annual.len(), 2, "{matches}");
        assert!(annual.iter().all(|group| group["provider"] == "P2P"));
        let payments: Vec<_> = matches["data"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["payment"].clone())
            .collect();
        assert_eq!(payments, [json!("700"), json!("1000")]);
    }
}

#[test]
fn a_statement_picked_in_the_desktop_is_read_and_its_trade_booked_without_an_import() {
    let book = book(&[RECEIPT]);
    let file = book.path("picked.csv");
    std::fs::write(
        &file,
        "Buchungsdatum;Empfänger;Betrag;Währung\n03.03.2025;Alice;-1.000,00;EUR\n",
    )
    .unwrap();
    let kind = "ui.source_funds.bank_lines.p2p_statement";
    let read = || daemon(&book, kind, json!({"file_path": file}))["data"].clone();
    let listed = read();
    assert_eq!(listed["rows"][0]["counterparty_name"], "Alice", "{listed}");
    let operation = operation(&book, &listed, 0, "aa01");
    apply(&book, &plan(&book, &[operation]));
    assert_eq!(
        book.query_strings("SELECT kind_override||' '||fiat_value_exact FROM transactions"),
        ["buy 1000.00"]
    );
    assert_eq!(read()["rows"], json!([]));
    let tables = "SELECT name FROM sqlite_master WHERE name LIKE 'bank_statement%'";
    assert!(book.query_strings(tables).is_empty());
}

#[test]
fn a_booked_payment_leaves_its_file_and_an_equal_one_stays() {
    let book = book(&[RECEIPT, NEAR]);
    let file = book.path("picked.csv");
    let head = "Buchungsdatum;Empfänger;Betrag;Währung";
    let line = "03.03.2025;Alice;-1.000,00;EUR";
    let kind = "ui.source_funds.bank_lines.p2p_statement";
    let read = || daemon(&book, kind, json!({"file_path": file}))["data"].clone();
    std::fs::write(&file, format!("{head}\n{line}\n")).unwrap();
    let one = read();
    assert_eq!(one["rows"][0]["candidates"], 2);
    let booked = plan(&book, &[operation(&book, &one, 0, "aa01")]);
    assert_eq!(apply(&book, &booked)["data"]["status"], "verified");
    assert_eq!(read()["rows"], json!([]));
    // Two equal payments: one of them is the booked one.
    std::fs::write(&file, format!("{head}\n{line}\n{line}\n")).unwrap();
    let two = read();
    assert_eq!(
        (&two["total"], two["rows"].as_array().unwrap().len()),
        (&json!(1), 1)
    );
    let other = operation(&book, &two, 0, "aa02");
    assert_eq!(other["trade"]["alone"], true);
    // Imported later, the file and the saved lines still know that.
    let args = [
        "documents",
        "import-statement",
        "--file",
        file.to_str().unwrap(),
    ];
    book.machine(&[&args[..], &["--account", "Giro"]].concat());
    assert_eq!(
        book.query_strings("SELECT id FROM bank_statement_lines")
            .len(),
        2
    );
    for source in [json!({"file_path": file}), json!({})] {
        let left = daemon(&book, kind, source)["data"].clone();
        assert_eq!(left["total"], 1, "{left}");
        let other = operation(&book, &left, 0, "aa02");
        assert_eq!(other["trade"]["alone"], true);
    }
}

#[test]
fn one_payment_never_prices_two_trades() {
    let book = book(&[RECEIPT, NEAR]);
    let event = trade(&book, paid("-1000", "2025-03-03"), "aa01");
    // The bank dates the same payment one day later.
    let lines = import(
        &book,
        &[("04.03", "-1.000,00", "A"), ("05.03", "-990,00", "B")],
    );
    let compared = compare(&book, &lines);
    let row = &compared["rows"][0];
    // The booked payment, and the other line that wants the same receipt.
    assert_eq!((&row["candidates"], &row["rivals"]), (&json!(1), &json!(2)));
    let second = operation(&book, &compared, 0, "aa02");
    assert_eq!(second["trade"]["alone"], true);
    // Together with anything else it is refused, and nothing is written.
    let other = operation(&book, &compared, 1, "aa02");
    let refused = plan(&book, &[other, second.clone()]);
    assert_eq!(code(&refused), "validation", "{refused}");
    // Claiming that nothing speaks against it does not help either.
    let mut claimed = second;
    claimed["trade"]["alone"] = json!(false);
    assert_eq!(code(&plan(&book, &[claimed])), "review_case_changed");
    assert_eq!(
        book.query_strings("SELECT external_id FROM transactions WHERE kind_override='buy'"),
        ["aa01"]
    );
    undo(&book, "aa01", &event);
    let free = compare(&book, &lines[..1]);
    assert_eq!(free["rows"][0]["rivals"], 0);
    assert_eq!(free["rows"][0]["candidates"], 2);
}

#[test]
fn a_booked_line_is_still_that_payment_after_its_statement_was_imported_again() {
    let book = book(&[RECEIPT, NEAR]);
    let statement = [("04.03", "-1.000,00", "A")];
    let line = import(&book, &statement).remove(0);
    trade(&book, line.clone(), "aa01");
    assert_eq!(seen(&book, &line), "payment_used 0 0");
    let imports = book.query_strings("SELECT id FROM bank_statement_imports");
    let rollback = ["documents", "rollback-statement", "--import", &imports[0]];
    let gone = book.machine(&[&rollback[..], &["--confirm"]].concat());
    assert!(gone.json()["data"].is_object());
    let again = import(&book, &statement).remove(0);
    assert_ne!(line, again);
    assert_eq!(seen(&book, &again), "payment_used 0 0");
}

#[test]
fn a_booked_payment_uses_up_one_of_two_equal_lines_that_are_imported_later() {
    let book = book(&[RECEIPT, NEAR]);
    let payment = paid("-1000", "2025-03-03");
    trade(&book, payment.clone(), "aa01");
    let statement = [("03.03", "-1.000,00", "A"), ("03.03", "-1.000,00", "B")];
    let lines = import(&book, &statement);
    let mut both: Vec<_> = lines.iter().map(|line| seen(&book, line)).collect();
    both.sort();
    // The other one is still open, to be confirmed alone.
    assert_eq!(both, ["open 1 1", "payment_used 0 1"]);
    // Typed again, it is the booked one or the other line, each counted once.
    assert_eq!(seen(&book, &payment), "open 1 2");
}

#[test]
fn undoing_one_field_of_a_booked_price_undoes_the_price_and_frees_the_payment() {
    let book = book(&[RECEIPT, NEAR]);
    let line = import(&book, &[("03.03", "-1.000,00", "A")]).remove(0);
    let prices = "SELECT CAST(count(coalesce(fiat_value,fiat_rate,fiat_value_exact,fiat_rate_exact,pricing_method,pricing_external_ref)) AS TEXT) FROM transactions";
    for payment in [line, paid("-1000", "2025-03-05")] {
        let free = seen(&book, &payment);
        for field in [
            "fiat_value",
            "fiat_rate",
            "pricing_method",
            "pricing_external_ref",
        ] {
            let event = trade(&book, payment.clone(), "aa01");
            assert_ne!(seen(&book, &payment), free);
            // The kind is no part of the price.
            for (undone, left) in [("kind", "1"), (field, "0")] {
                let done = revert(&book, "aa01", &event, Some(undone));
                assert_eq!(done["data"]["updated"], true, "{field}: {done}");
                assert_eq!(book.query_strings(prices), [left], "{field}");
            }
            assert_eq!(seen(&book, &payment), free, "{field}");
        }
    }
}

#[test]
fn an_undone_booking_comes_back_only_while_its_payment_is_free() {
    let book = book(&[RECEIPT, NEAR]);
    let payment = paid("-1000", "2025-03-03");
    let event = trade(&book, payment.clone(), "aa01");
    let undone = undo(&book, "aa01", &event);
    let back = undo(&book, "aa01", &undone);
    assert_eq!(seen(&book, &payment), "open 1 1");
    undo(&book, "aa01", &back);
    trade(&book, payment, "aa02");
    for field in [None, Some("fiat_value")] {
        let refused = revert(&book, "aa01", &undone, field);
        assert_eq!(code(&refused), "conflict", "{refused}");
    }
    assert_eq!(
        book.query_strings(
            "SELECT external_id FROM transactions WHERE pricing_method='p2p_payment'"
        ),
        ["aa02"]
    );
}

#[test]
fn a_payment_booked_over_another_is_undone_as_a_whole() {
    let book = book(&[RECEIPT, NEAR]);
    let (first, second) = (paid("-1000", "2025-03-03"), paid("-990", "2025-03-03"));
    let price = "SELECT fiat_value_exact||' '||pricing_external_ref FROM transactions WHERE external_id='aa01'";
    let event = trade(&book, first.clone(), "aa01");
    revert(&book, "aa01", &event, Some("kind"));
    let over = trade(&book, second.clone(), "aa01");
    assert_eq!(
        book.query_strings(price),
        ["990.00 Bank payment 2025-03-03 -990.00 EUR"]
    );
    // The first payment is free by now, and one field brings all of it back.
    let done = revert(&book, "aa01", &over, Some("fiat_value"));
    assert_eq!(done["data"]["updated"], true, "{done}");
    assert_eq!(
        book.query_strings(price),
        ["1000.00 Bank payment 2025-03-03 -1000.00 EUR"]
    );
    // Booked elsewhere, it does not come back.
    let again = done["data"]["history_event_id"].as_str().unwrap();
    undo(&book, "aa01", again);
    trade(&book, first, "aa02");
    for field in [None, Some("fiat_value")] {
        let refused = revert(&book, "aa01", &over, field);
        assert_eq!(code(&refused), "conflict", "{refused}");
    }
}

#[test]
fn a_doubtful_trade_is_shown_again_when_its_doubts_changed() {
    let other = "aa03,2025-03-02T10:00:00Z,2025-03-02T10:00:00Z,inbound,BTC,0.0201,0,";
    let book = book(&[RECEIPT, NEAR, other]);
    let compared = compare(&book, &[paid("-1000", "2025-03-04")]);
    let old = operation(&book, &compared, 0, "aa02");
    assert_eq!(old["trade"]["candidates"], 3);
    trade(&book, paid("-1000", "2025-03-03"), "aa01");
    assert_eq!(code(&plan(&book, &[old])), "review_case_changed");
}

#[test]
fn a_booking_that_moved_to_another_copy_of_the_wallet_still_uses_the_payment() {
    // Copies are recognized by real transaction IDs.
    let id = |n: usize| format!("{n:064x}");
    let receipt = |n: usize| {
        format!(
            "{},2025-01-0{n}T10:00:00Z,2025-01-0{n}T10:20:00Z,inbound,BTC,0.0{n},0,buy",
            id(n)
        )
    };
    let mut rows: Vec<_> = (1..=5).map(receipt).collect();
    let sale = id(9);
    let sent = SALE.replace("cc01", &sale);
    let book = book(&[&rows[0], &rows[1], &rows[2], &sent]);
    let payment = paid("700", "2025-06-01");
    trade(&book, payment.clone(), &sale);
    // The other copy knows more and counts the fee inside the amount.
    rows.push(sent.replace(",0.01,", ",0.0101,"));
    wallet(&book, "Copy");
    let rows: Vec<_> = rows.iter().map(String::as_str).collect();
    csv(&book, "Copy", &rows, true);
    let copy = "SELECT t.id FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE w.label='Copy' AND t.direction='outbound'";
    let noted = daemon(
        &book,
        "ui.transactions.metadata.update",
        json!({"transaction": book.query_strings(copy).remove(0), "note": "mine"}),
    );
    assert!(noted["data"].is_object(), "{noted}");
    book.machine(&["journals", "process"]).json();
    book.machine(&["wallets", "delete", "--wallet", "Own", "--cascade"])
        .json();
    // The rate moved over, the total did not: the amounts differ by the fee.
    let left = "SELECT coalesce(pricing_method,'none')||' '||coalesce(fiat_value_exact,'no total') FROM transactions WHERE direction='outbound'";
    assert_eq!(book.query_strings(left), ["p2p_payment no total"]);
    assert_eq!(seen(&book, &payment), "open 0 1");
}

#[test]
fn two_equal_payments_on_one_day_are_two_payments() {
    let shop = "bb01,2025-03-03T19:00:00Z,2025-03-03T19:00:00Z,inbound,BTC,0.021,0,buy";
    let book = book(&[RECEIPT, NEAR, shop]);
    let lines = import(
        &book,
        &[
            ("03.03", "-1.000,00", "A"),
            ("03.03", "-1.000,00", "B"),
            ("03.03", "-1.000,00", "C"),
        ],
    );
    trade(&book, lines[0].clone(), "aa01");
    // The first line is settled, the second still has its own receipt.
    let compared = compare(&book, &lines);
    assert_eq!(compared["rows"][0]["reason"], "payment_used");
    assert_eq!(compared["rows"][1]["candidates"], 1);
    trade(&book, lines[1].clone(), "aa02");
    // The third paid an exchange, which the bank evidence matcher still takes.
    book.sql("UPDATE transactions SET fiat_currency='EUR',fiat_value_exact='1000' WHERE external_id='bb01'");
    let accepted = book
        .machine(&[
            "source-funds",
            "bank-lines",
            "accept",
            "--line",
            lines[2]["line_id"].as_str().unwrap(),
            "--transaction",
            &tx(&book, "bb01"),
        ])
        .json();
    assert_eq!(accepted["data"]["state"], "accepted", "{accepted}");
}

#[test]
fn a_booking_survives_its_confirmation_and_frees_the_payment_when_it_ends() {
    let pending = "cc01,2025-06-01T10:00:00Z,,outbound,BTC,0.01,0.0001,";
    let book = book(&[pending]);
    let payment = || paid("700", "2025-06-01");
    let event = trade(&book, payment(), "cc01");
    csv(&book, "Own", &[SALE], false);
    let price = "SELECT coalesce(confirmed_at,'')||' '||coalesce(fiat_value_exact,'') FROM transactions WHERE external_id='cc01'";
    assert_eq!(book.query_strings(price), ["2025-06-01T10:30:00Z 700.00"]);
    let taken = |book: &Sandbox| {
        let compared = compare(book, &[payment()]);
        (
            compared["rows"][0]["candidates"].clone(),
            compared["rows"][0]["rivals"].clone(),
        )
    };
    assert_eq!(taken(&book), (json!(0), json!(1)));
    // Linking the sale to another own wallet later does not lock the undo.
    wallet(&book, "Other");
    csv(
        &book,
        "Other",
        &["cc02,2025-06-01T10:40:00Z,2025-06-01T10:50:00Z,inbound,BTC,0.01,0,"],
        false,
    );
    let (out, into) = (tx(&book, "cc01"), tx(&book, "cc02"));
    let pair = book
        .machine(&["transfers", "pair", "--tx-out", &out, "--tx-in", &into])
        .json();
    assert!(pair["data"]["id"].is_string(), "{pair}");
    undo(&book, "cc01", &event);
    assert_eq!(book.query_strings(price), ["2025-06-01T10:30:00Z "]);
    book.machine(&[
        "transfers",
        "unpair",
        "--pair-id",
        pair["data"]["id"].as_str().unwrap(),
    ])
    .json();
    assert_eq!(taken(&book), (json!(1), json!(0)));
    // A price typed over the booking, and a deleted wallet, free it as well.
    trade(&book, payment(), "cc01");
    let typed = daemon(
        &book,
        "ui.transactions.metadata.update",
        json!({"transaction": out, "pricing_source_kind": "manual_override", "fiat_rate": "71000", "fiat_currency": "EUR"}),
    );
    assert!(typed["data"]["history_event_id"].is_string(), "{typed}");
    assert_eq!(taken(&book).1, json!(0));
    book.sql("UPDATE transactions SET kind_override=NULL WHERE external_id='cc01'");
    trade(&book, payment(), "cc01");
    book.machine(&["wallets", "delete", "--wallet", "Own", "--cascade"])
        .json();
    wallet(&book, "Own");
    csv(&book, "Own", &[SALE], false);
    assert_eq!(taken(&book), (json!(1), json!(0)));
}

#[test]
fn an_approved_trade_is_checked_again_before_it_is_booked() {
    let book = book(&[RECEIPT, SALE]);
    let payment = [paid("-1000", "2025-03-03")];
    let fresh = || operation(&book, &compare(&book, &payment), 0, "aa01");
    for change in [
        "UPDATE transactions SET amount=amount+1 WHERE external_id='aa01'",
        "UPDATE transactions SET fiat_value_exact='900',pricing_source_kind='generic_import' WHERE external_id='aa01'",
        "UPDATE transactions SET fiat_value_exact=NULL,pricing_source_kind=NULL,kind_override='income' WHERE external_id='aa01'",
    ] {
        let approved = plan(&book, &[fresh()]);
        assert!(approved["data"]["digest"].is_string(), "{approved}");
        book.sql(change);
        let late = apply(&book, &approved);
        assert_ne!(late["data"]["status"], "verified", "{change}");
        assert!(book
            .query_strings("SELECT id FROM transactions WHERE pricing_method='p2p_payment'")
            .is_empty());
        book.sql("UPDATE transactions SET kind_override=NULL,fiat_value_exact=NULL,pricing_source_kind=NULL");
    }
    // A price the owner typed is named and replaced alone.
    book.sql("UPDATE transactions SET fiat_value_exact='940',fiat_currency='EUR',pricing_source_kind='manual_override' WHERE external_id='aa01'");
    let replacing = fresh();
    assert_eq!(replacing["trade"]["replaces"]["value"], "940");
    let sold = operation(
        &book,
        &compare(&book, &[paid("700", "2025-06-01")]),
        0,
        "cc01",
    );
    assert_eq!(code(&plan(&book, &[replacing.clone(), sold])), "validation");
    book.sql("UPDATE transactions SET fiat_value_exact='941' WHERE external_id='aa01'");
    assert_eq!(code(&plan(&book, &[replacing])), "review_case_changed");
    let approved = plan(&book, &[fresh()]);
    assert_eq!(apply(&book, &approved)["data"]["status"], "verified");
    for bad in [
        json!({"type": "p2p_trade", "transaction_id": "x"}),
        json!({"type": "p2p_trade", "transaction_id": "x", "trade": {}, "reason": "y"}),
        json!({"type": "p2p_trade", "transaction_id": "x", "trade": {}}),
    ] {
        assert_eq!(code(&plan(&book, &[bad])), "validation");
    }
}

#[test]
fn the_assistant_books_only_with_full_access_and_consent_and_sees_no_bank_text() {
    let book = book(&[RECEIPT]);
    let line = import(&book, &[("03.03", "-1.000,00", "A")]).remove(0);
    let ask = |name: &str, args: Value, full: bool, consent: bool| {
        let answer = daemon(
            &book,
            "test.ai_tool",
            json!({"name": name, "arguments": args, "call_id": "c", "state": {
                "consented_call_ids": if consent { json!(["c"]) } else { json!([]) },
                "scope_workspace_id": "w", "scope_profile_id": "p", "provider_kind": "remote",
                "provider_full_access": full, "read_maintenance": "disabled", "auto_sync_attempted": true
            }}),
        );
        let output = answer["data"]["output"]
            .as_str()
            .unwrap_or_else(|| panic!("{answer}"));
        assert!(!output.contains("PRIVATE"), "{output}");
        serde_json::from_str::<Value>(output).unwrap()
    };
    let compared = ask(
        "ui_source_funds_bank_lines_p2p",
        json!({"payments": [line]}),
        false,
        false,
    );
    let data = &compared["envelope"]["data"];
    let operation = &data["rows"][0]["movements"][0]["operation"];
    let args = json!({"operations": [operation], "expected_input_version": data["input_version"]});
    let restricted = ask("ui_review_plan", args.clone(), false, false);
    assert_eq!(
        restricted["reason"], "agent_access_restricted",
        "{restricted}"
    );
    let planned = ask("ui_review_plan", args, true, false);
    assert_eq!(planned["ok"], true, "{planned}");
    let args = json!({"artifact": planned["envelope"]["data"], "idempotency_key": "k"});
    assert_ne!(
        ask("ui_review_apply", args.clone(), true, false)["ok"],
        true
    );
    let booked = "SELECT id FROM transactions WHERE kind_override='buy'";
    assert!(book.query_strings(booked).is_empty());
    let saved = ask("ui_review_apply", args, true, true);
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(book.query_strings(booked).len(), 1);
}
