//! Synthetic exports; every test holds one rule of money safety.
use super::*;

fn euro() -> Memory {
    let mut memory = Memory::default();
    memory.currency = Some("EUR".into());
    memory
}
fn on_disk<T>(bytes: &[u8], run: impl FnOnce(&str) -> T) -> T {
    let temp = document::files::Temp::new("table-match-test").unwrap();
    let path = temp.path().join("table.csv");
    std::fs::write(&path, bytes).unwrap();
    run(&path.to_string_lossy())
}
fn json_of(value: &Py) -> Json {
    serde_json::from_str(&kassiber_pyjson::dumps(value, &Default::default()).unwrap()).unwrap()
}
fn ask(text: &str, plan: Json, memory: &Memory) -> Json {
    let plan = Plan::parse(&plan).unwrap();
    on_disk(text.as_bytes(), |path| {
        json_of(&answer(path, &plan, None, memory).unwrap())
    })
}
fn suggest(text: &str) -> Json {
    ask(text, json!({}), &euro())
}
/// The suggested plan with one answer in it.
fn answered(text: &str, key: &str, value: Json) -> Json {
    let mut plan = suggest(text)["plan"].clone();
    plan[key] = value;
    ask(text, plan, &euro())
}
/// `suggested plan` with the unit of one column stated.
fn with_unit(text: &str, column: usize, unit: &str) -> Json {
    let mut plan = suggest(text)["plan"].clone();
    plan["columns"][column]["unit"] = json!(unit);
    ask(text, plan, &euro())
}
fn questions(answer: &Json) -> Vec<&str> {
    answer["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["kind"].as_str().unwrap())
        .collect()
}
fn booked(answer: &Json, key: &str) -> Vec<String> {
    answer["booked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row[key].as_str().unwrap_or("-").to_owned())
        .collect()
}
fn field(answer: &Json, column: usize) -> &str {
    answer["columns"][column]["field"].as_str().unwrap()
}
/// What the import stores as the row's value in money.
fn values_of(text: &str, plan: &Json) -> Vec<Json> {
    let plan = Plan::parse(plan).unwrap();
    on_disk(text.as_bytes(), |path| {
        load(path, &plan, &euro())
            .unwrap()
            .rows
            .iter()
            .map(|row| row.data["fiat_value"].clone())
            .collect()
    })
}

const THOUSANDS: &str = "Date,Type,BTC,Total EUR\n2025-01-02,Buy,0.01,1.820\n";
const DAY_FIRST: &str =
    "Date,Type,Amount,Currency\n03/04/2025,Deposit,0.01,BTC\n05/06/2025,Withdrawal,-0.01,BTC\n";
const SATS: &str =
    "Date,Type,Coin,Change\n2025-01-02,Deposit,BTC,1000000\n2025-01-03,Withdraw,BTC,-500000\n";
const TRANSFER: &str = "Zeitpunkt;Vorgang;Stück;Kurswert EUR\n03.04.2025;Ankauf;0,01;600,00\n02.06.2025;Umbuchung;0,0025;\n";
const NO_TYPE: &str = "Date,Amount BTC,Value EUR\n2025-01-02,0.01,600\n2025-01-03,-0.004,250\n";
const FEE: &str = "Date,Type,Amount BTC,Total EUR,Fee EUR\n2025-01-02,Buy,0.01,601.20,1.20\n2025-01-03,Sell,0.01,598.80,1.20\n";
const SEND_FEE: &str = "Date,Type,Amount BTC,Fee BTC\n2025-01-03,Withdrawal,0.005,0.00001\n";
const NO_CURRENCY: &str = "Date,Type,Amount BTC,Total\n2025-01-02,Buy,0.01,600\n";

#[test]
fn a_dot_before_three_digits_is_asked_unless_the_file_settles_it() {
    let open = suggest(THOUSANDS);
    // 0.01 BTC proves the dot for its own column only.
    assert_eq!(questions(&open), ["decimal"]);
    assert_eq!(open["questions"][0]["suggestion"], ",");
    assert_eq!(open["counts"]["ready"], 0);
    assert_eq!(
        booked(&answered(THOUSANDS, "decimal", json!(",")), "total"),
        ["1820"]
    );
    assert_eq!(
        booked(&answered(THOUSANDS, "decimal", json!(".")), "total"),
        ["1.820"]
    );
    // Where another column uses the comma for decimals, the dot is a thousand.
    let settled = suggest("Datum;Typ;BTC;Total EUR\n2025-01-02;Kauf;0,01;1.820\n");
    assert_eq!(questions(&settled), Vec::<&str>::new());
    assert_eq!(booked(&settled, "total"), ["1820"]);
    // The column's own cells settle it too.
    let own =
        suggest("Date,Type,BTC,Total EUR\n2025-01-02,Buy,0.01,1.820\n2025-01-03,Buy,0.01,2.5\n");
    assert_eq!(booked(&own, "total"), ["1.820", "2.5"]);
}

#[test]
fn day_and_month_are_asked_unless_one_day_settles_them() {
    let open = suggest(DAY_FIRST);
    assert_eq!(questions(&open), ["date_order"]);
    assert_eq!(open["questions"][0]["options"], json!(["dmy", "mdy"]));
    assert_eq!(open["counts"]["open"], 2);
    assert_eq!(
        booked(&answered(DAY_FIRST, "date_order", json!("mdy")), "date"),
        ["2025-03-04", "2025-05-06"]
    );
    let settled = suggest(&DAY_FIRST.replace("05/06", "25/06"));
    assert_eq!(booked(&settled, "date"), ["2025-04-03", "2025-06-25"]);
    // A proof beats a wrong answer.
    let proven = ask(
        &DAY_FIRST.replace("05/06", "25/06"),
        json!({"date_order": "mdy"}),
        &euro(),
    );
    assert_eq!(booked(&proven, "date"), ["2025-04-03", "2025-06-25"]);
}

#[test]
fn a_million_coins_are_never_booked_without_an_answer() {
    let open = suggest(SATS);
    assert_eq!(questions(&open), ["unit"]);
    assert_eq!(open["questions"][0]["suggestion"], "SATS");
    assert_eq!(open["questions"][0]["column"], 3);
    assert_eq!(open["counts"]["ready"], 0);
    assert_eq!(
        booked(&with_unit(SATS, 3, "SATS"), "amount"),
        ["0.01", "0.005"]
    );
    // A header that says sats over fractions of one is doubted as well.
    let coins = suggest("Date,Type,Sats\n2025-01-02,Deposit,0.01\n");
    assert_eq!(questions(&coins), ["unit"]);
    assert_eq!(coins["questions"][0]["suggestion"], "BTC");
}

#[test]
fn a_transfer_is_never_read_as_a_sale() {
    let open = suggest(TRANSFER);
    assert_eq!(booked(&open, "status"), ["ready", "open"]);
    assert_eq!(open["questions"][0]["value"], "Umbuchung");
    let sent = answered(TRANSFER, "kinds", json!({"umbuchung": "Withdrawal"}));
    assert_eq!(booked(&sent, "type"), ["Buy", "Withdrawal"]);
    let skipped = answered(TRANSFER, "kinds", json!({"Umbuchung": "skip"}));
    assert_eq!(skipped["counts"]["skipped"], 1);
    // A sign gives a transfer its direction, and nothing more.
    let signed = suggest(
        "Datum,Art,Betrag BTC\n2025-01-02,Überweisung,0.01\n2025-01-03,Überweisung,-0.004\n",
    );
    assert_eq!(booked(&signed, "type"), ["Deposit", "Withdrawal"]);
    // No type column: a value in money makes no trade of a transfer, money
    // that went the other way does.
    assert_eq!(questions(&suggest(NO_TYPE)), ["no_type"]);
    let by_sign = answered(NO_TYPE, "no_type", json!("sign"));
    assert_eq!(booked(&by_sign, "type"), ["Deposit", "Withdrawal"]);
    let traded = NO_TYPE.replace(",600", ",-600");
    let traded = answered(&traded, "no_type", json!("sign"));
    assert_eq!(booked(&traded, "type"), ["Buy", "Sell"]);
}

#[test]
fn a_sign_against_the_type_fails_the_row() {
    let found = suggest("Date,Type,Amount BTC\n2025-01-02,Deposit,0.01\n2025-01-03,Withdrawal,-0.004\n2025-01-04,Deposit,-0.002\n");
    assert_eq!(booked(&found, "status"), ["ready", "ready", "error"]);
    assert_eq!(booked(&found, "reason")[2], "no_direction");
}

#[test]
fn what_was_paid_is_no_price_per_coin() {
    let paid = suggest(
        "Datum,Typ,Menge,Preis EUR\n2025-01-02,Kauf,0.01,600.00\n2025-01-03,Verkauf,0.005,350.00\n",
    );
    assert_eq!(field(&paid, 3), "total");
    assert_eq!(booked(&paid, "total"), ["600.00", "350.00"]);
    let price = suggest("Datum,Typ,Menge,Preis EUR\n2025-01-02,Kauf,0.01,60000.00\n");
    assert_eq!(field(&price, 3), "price");
    assert_eq!(booked(&price, "total"), ["600.0000"]);
}

#[test]
fn a_fee_is_counted_once() {
    // Nothing says whether 601.20 holds the fee.
    let open = suggest(FEE);
    assert_eq!(questions(&open), ["fee_included"]);
    let plan =
        |included: bool| answered(FEE, "amount_includes_fee", json!(included))["plan"].clone();
    assert_eq!(
        values_of(FEE, &plan(true)),
        [json!("601.20"), json!("598.80")]
    );
    assert_eq!(
        values_of(FEE, &plan(false)),
        [json!("602.40"), json!("597.60")]
    );
    // The price settles it, whatever the header says.
    let inside =
        "Date,Side,Quantity BTC,Price EUR,Total,Fee\n2025-01-02,buy,0.01,60000,601.20,1.20\n";
    assert_eq!(questions(&suggest(inside)), Vec::<&str>::new());
    assert_eq!(values_of(inside, &json!({})), [json!("601.20")]);
    let outside = inside.replace("601.20", "600.00");
    assert_eq!(values_of(&outside, &json!({})), [json!("601.20")]);
    // A send's own fee is asked as well.
    assert_eq!(questions(&suggest(SEND_FEE)), ["fee_included"]);
}

#[test]
fn other_coins_and_currencies_stay_out_without_a_question() {
    let coins = suggest("Date,Type,Coin,Amount,Total EUR\n2025-01-02,Buy,BTC,0.01,600\n2025-01-03,Buy,ETH,1000,3000\n2025-01-04,Stake,ETH,2,\n");
    assert_eq!(booked(&coins, "status"), ["ready", "skipped", "skipped"]);
    assert_eq!(booked(&coins, "reason")[1], "unsupported_asset");
    assert_eq!(questions(&coins), Vec::<&str>::new());
    let pairs = suggest("Date,Side,Pair,Filled,Total\n2025-01-02,buy,BTC/EUR,0.01,600\n2025-01-03,buy,BTC/USDT,0.01,600\n");
    assert_eq!(booked(&pairs, "status"), ["ready", "skipped"]);
    // A price in another currency than the book's would fail the import.
    let dollars = suggest("Date,Type,BTC,Total USD\n2025-01-02,Buy,0.01,600\n");
    assert_eq!(booked(&dollars, "reason"), ["currency"]);
    assert_eq!(suggest(NO_CURRENCY)["questions"][0]["suggestion"], "EUR");
}

#[test]
fn void_rows_and_closing_lines_are_not_booked() {
    let found = suggest("Date,Type,Amount BTC,Total EUR,Status\n2025-01-02,Buy,0.01,600,Completed\n2025-01-03,Buy,0.02,1200,Cancelled\nTotal,,0.03,1800,\n");
    assert_eq!(booked(&found, "status"), ["ready", "skipped", "skipped"]);
}

#[test]
fn both_sides_of_a_movement_say_what_it_was() {
    let found = suggest("Date,Received Amount,Received Currency,Sent Amount,Sent Currency\n2025-01-02,0.01,BTC,600,EUR\n2025-01-03,350,EUR,0.005,BTC\n2025-01-04,0.02,BTC,,\n2025-01-05,,,0.01,BTC\n2025-01-06,1.5,ETH,0.05,BTC\n");
    assert_eq!(
        booked(&found, "type"),
        ["Buy", "Sell", "Deposit", "Withdrawal", "-"]
    );
    assert_eq!(booked(&found, "reason")[4], "unsupported_asset");
}

#[test]
fn sending_the_plan_back_never_answers_a_question() {
    for text in [
        THOUSANDS,
        DAY_FIRST,
        SATS,
        TRANSFER,
        NO_TYPE,
        FEE,
        SEND_FEE,
        NO_CURRENCY,
    ] {
        let first = suggest(text);
        assert_ne!(first["counts"]["open"], 0, "{text}");
        let again = ask(text, first["plan"].clone(), &euro());
        assert_eq!(first["questions"], again["questions"], "{text}");
        assert_eq!(first["booked"], again["booked"], "{text}");
        assert_eq!(first["plan"], again["plan"], "{text}");
    }
}

/// A book that remembers what an import of `text` under `plan` settled.
fn remembering(text: &str, plan: &Json) -> Memory {
    let conn = crate::file_import::tests::fixture();
    let import = on_disk(text.as_bytes(), |path| {
        load(path, &Plan::parse(plan).unwrap(), &euro()).unwrap()
    });
    remember(&conn, "p", &import).unwrap();
    Memory::of(&conn, "p").unwrap()
}

#[test]
fn a_remembered_matching_asks_nothing_until_the_file_contradicts_it() {
    let plan = with_unit(SATS, 3, "SATS")["plan"].clone();
    let memory = remembering(SATS, &plan);
    let again = ask(SATS, json!({}), &memory);
    assert_eq!(again["remembered"], true);
    assert_eq!(again["counts"]["ready"], 2);
    // The same columns with fractions of a coin: sats cannot be right.
    let coins = SATS.replace("1000000", "0.01").replace("500000", "0.005");
    let doubted = ask(&coins, json!({}), &memory);
    assert_eq!(questions(&doubted), ["unit"]);
    // Sending that plan back must not settle it either.
    let back = ask(&coins, doubted["plan"].clone(), &memory);
    assert_eq!(questions(&back), ["unit"]);
}

#[test]
fn a_fee_column_that_was_empty_is_seen_once_it_fills() {
    let empty = "Date,Type,Amount BTC,Fee BTC\n2025-01-02,Deposit,0.01,\n";
    let memory = remembering(empty, &suggest(empty)["plan"]);
    let filled = ask(SEND_FEE, json!({}), &memory);
    assert_eq!(field(&filled, 3), "fee");
    assert_eq!(questions(&filled), ["fee_included"]);
}

#[test]
fn a_local_clock_is_read_in_the_stated_zone_and_a_day_stays_a_day() {
    let text = "Date,Type,Amount BTC\n2025-07-01 10:00,Deposit,0.01\n2025-01-01 10:00,Deposit,0.02\n2025-01-02,Deposit,0.03\n2025-01-03T10:00:00Z,Deposit,0.04\n";
    let found = answered(text, "timezone", json!("Europe/Vienna"));
    assert_eq!(
        booked(&found, "date"),
        [
            "2025-07-01T08:00:00Z",
            "2025-01-01T09:00:00Z",
            "2025-01-02",
            "2025-01-03T10:00:00Z"
        ]
    );
}

#[test]
fn an_old_encoding_a_title_and_unnamed_columns_still_open() {
    let text = "Kontoauszug;Max\nDatum;Art;Menge BTC;Betrag in €;\n03.04.2025;Kauf;0,01;600,00;x\n";
    let latin: Vec<u8> = text
        .chars()
        .map(|c| if c == '€' { 0x80 } else { c as u8 })
        .collect();
    let found = on_disk(&latin, |path| {
        json_of(&answer(path, &Plan::default(), None, &euro()).unwrap())
    });
    assert_eq!(found["header_row"], 2);
    assert_eq!(found["columns"][3]["unit"], "EUR");
    assert_eq!(found["columns"][4]["header"], "");
    assert_eq!(found["counts"]["ready"], 1);
    let bare = suggest("2025-01-02,Buy,0.01,BTC,600\n2025-01-03,Sell,0.005,BTC,350\n");
    assert_eq!(bare["header_row"], 0);
    assert_eq!(bare["counts"]["ready"], 2);
}

#[test]
fn every_kind_of_open_row_is_shown_however_late_it_comes() {
    let mut text = String::from("Date,Type,Amount BTC\n");
    for _ in 0..80 {
        text += "2025-01-02,Deposit,0.01\n";
    }
    text += "2025-01-02,Umbuchung,0.01\n2025-01-02,Verwahrung,0.01\n2025-01-02,Verwahrung,0.02\n";
    let plan = Plan::default();
    let found = on_disk(text.as_bytes(), |path| {
        json_of(&answer(path, &plan, Some(10), &euro()).unwrap())
    });
    let shown: Vec<_> = found["booked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["row"].as_u64().unwrap())
        .collect();
    assert_eq!(shown, [2, 3, 4, 5, 6, 7, 8, 9, 82, 83]);
    assert_eq!(found["questions"][1]["count"], 2);
}

#[test]
fn key_material_is_refused() {
    let words =
        "abandon ability able about above absent absorb abstract absurd abuse access accident";
    let text = format!("Date,Type,Amount BTC,Note\n2025-01-02,Deposit,0.01,{words}\n");
    let refused = |text: &str| {
        let error = on_disk(text.as_bytes(), |path| {
            answer(path, &Plan::default(), None, &euro())
        });
        assert_eq!(error.unwrap_err().code, "workbook_contains_wallet_material");
    };
    refused(&text);
    // One word per row, beside a column of row types that repeats.
    let mut spread = String::from("Date,Type,Amount BTC,Note\n");
    for word in words.split(' ') {
        spread += &format!("2025-01-02,Deposit,0.01,{word}\n");
    }
    refused(&spread);
    // The column of types alone is none: `deposit` is on the word list.
    let types = "2025-01-02,Deposit,0.01\n2025-01-02,Sell,0.01\n".repeat(20);
    let open = suggest(&format!("Date,Type,Amount BTC\n{types}"));
    assert_eq!(open["counts"]["ready"], 40);
}

#[test]
fn a_plan_keeps_one_column_per_field_and_refuses_what_it_does_not_know() {
    let plan = Plan::parse(&json!({"columns": [
        {"index": 1, "field": "amount", "unit": "BTC"},
        {"index": 2, "field": "amount", "unit": "SATS"},
    ]}))
    .unwrap();
    assert_eq!(plan.to_json()["columns"][0]["field"], "ignore");
    for bad in [
        json!({"columns": [{"index": 0, "field": "amount", "unit": "EUR"}]}),
        json!({"columns": [{"index": 0, "field": "total", "unit": "BTC"}]}),
        json!({"kinds": {"x": "Nonsense"}}),
        json!({"rows": 3}),
        json!([]),
    ] {
        assert_eq!(Plan::parse(&bad).unwrap_err().code, "validation", "{bad}");
    }
}
