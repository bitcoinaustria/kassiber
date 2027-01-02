//! Synthetic exports; every test holds one rule of money safety.
use super::*;

#[test]
fn matching_keeps_original_bytes_available_only_during_the_read() {
    let bytes = b"date;amount\n2026-04-04;1250\n";
    let key = with_upload(bytes, "payment.csv", |key| {
        let path = std::path::Path::new(key);
        assert!(!path.exists());
        assert_eq!(evidence::read(path, &sha256_hex(bytes))?, bytes);
        assert!(evidence::read(path, &sha256_hex(b"changed")).is_err());
        Ok(key.to_owned())
    })
    .unwrap();
    assert!(evidence::read(std::path::Path::new(&key), &sha256_hex(bytes)).is_err());
}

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
        import_table(&std::fs::read(path).unwrap(), "t.csv", &plan, &euro())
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
fn settled_labels_keep_the_full_choice_of_ledger_types() {
    let csv = "Date,Type,Amount BTC\n2025-01-02,Extra credit,0.01\n";
    let open = suggest(csv);
    let settled = answered(csv, "kinds", json!({"Extra credit":"Income"}));
    assert_eq!(booked(&settled, "type"), ["Income"]);
    assert_eq!(settled["kind_options"], open["questions"][0]["options"]);
    assert!(settled["kind_options"]
        .as_array()
        .unwrap()
        .contains(&json!("Salary")));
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
fn malformed_currency_does_not_turn_other_crypto_into_bitcoin() {
    let text =
        "Date,Type,Amount,Currency\n2025-01-01,Deposit,0.01,ETH\n2025-01-02,Deposit,0.02,?\n";
    let first = suggest(text);
    for result in [&first, &ask(text, first["plan"].clone(), &euro())] {
        assert_eq!(field(result, 3), "asset");
        assert_eq!(booked(result, "asset")[0], "ETH");
        assert_eq!(booked(result, "status"), ["ready", "error"]);
        assert_eq!(booked(result, "reason")[1], "asset");
    }
}

#[test]
fn explicit_sign_plan_works_for_incoming_only_files() {
    let text = "Date,Amount BTC\n2025-01-01,0.01\n";
    assert_eq!(questions(&suggest(text)), ["no_type"]);
    let mixed = format!("{text}2025-01-02,-0.01\n");
    let previous = answered(&mixed, "no_type", json!("sign"));
    for plan in [json!({"no_type":"sign"}), previous["plan"].clone()] {
        let result = ask(text, plan, &euro());
        assert_eq!(booked(&result, "type"), ["Deposit"]);
        assert_eq!(booked(&result, "status"), ["ready"]);
    }
}

#[test]
fn a_sign_against_the_type_fails_the_row() {
    let found = suggest("Date,Type,Amount BTC\n2025-01-02,Deposit,0.01\n2025-01-03,Withdrawal,-0.004\n2025-01-04,Deposit,-0.002\n");
    assert_eq!(booked(&found, "status"), ["ready", "ready", "error"]);
    assert_eq!(booked(&found, "reason")[2], "no_direction");
}

#[test]
fn named_totals_are_not_unit_prices_in_high_nominal_currencies() {
    let mut memory = euro();
    memory.currency = Some("JPY".into());
    let csv = "Date,Type,Amount BTC,Total JPY\n2023-01-01,Buy,0.01,60000\n";
    let preview = ask(csv, json!({}), &memory);
    for result in [&preview, &ask(csv, preview["plan"].clone(), &memory)] {
        assert_eq!(field(result, 3), "total");
        assert_eq!(booked(result, "status"), ["ready"], "{result}");
        assert_eq!(booked(result, "total"), ["60000"]);
    }
    for (heading, book) in [("Unit Price EUR", euro()), ("Price JPY", memory)] {
        let csv = format!("Date,Type,Amount BTC,{heading}\n2023-01-01,Buy,0.01,600\n");
        let preview = ask(&csv, json!({}), &book);
        assert_eq!(field(&preview, 3), "price");
        assert_eq!(booked(&preview, "total"), ["6.00"]);
    }
}

#[test]
fn named_trade_sides_keep_malformed_cash_or_crypto_in_the_preview() {
    for (kind, received, sent, valid) in [
        ("Buy", "BTC", "EUR", "0.01,600"),
        ("Sell", "EUR", "BTC", "600,0.01"),
    ] {
        for bad in ["600", "0.01", ""] {
            let cells = if bad.is_empty() {
                valid.to_owned()
            } else {
                valid.replace(bad, "bad")
            };
            let csv =
                format!("Date,Type,Received {received},Sent {sent}\n2025-01-01,{kind},{cells}\n");
            let preview = suggest(&csv);
            for result in [&preview, &ask(&csv, preview["plan"].clone(), &euro())] {
                assert_eq!(field(result, 2), "received", "{result}");
                assert_eq!(field(result, 3), "sent", "{result}");
                if bad.is_empty() {
                    assert_eq!(booked(result, "status"), ["ready"], "{result}");
                    assert_eq!(booked(result, "total"), ["600"]);
                } else {
                    assert_eq!(booked(result, "status"), ["error"], "{result}");
                }
            }
        }
    }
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
fn a_completion_time_is_not_a_flag_and_a_printed_price_keeps_its_precision() {
    for name in ["Completed", "Confirmed", "Date"] {
        let csv = format!("{name},Type,Amount BTC,Price EUR,Total EUR\n2025-01-02 10:00:00,Buy,10,33333.33,333333.33\n");
        let found = suggest(&csv);
        assert_eq!(field(&found, 0), "date", "{found}");
        assert_eq!(booked(&found, "status"), ["ready"], "{found}");
    }
}

#[test]
fn bitcoin_receipts_respect_the_stated_fee_convention() {
    let csv = "Date,Type,Amount BTC,Fee BTC\n2025-01-03,Deposit,0.01,0.001\n";
    assert_eq!(questions(&suggest(csv)), ["fee_included"]);
    for (included, expected) in [(true, "0.01"), (false, "0.009")] {
        let found = answered(csv, "amount_includes_fee", json!(included));
        assert_eq!(booked(&found, "amount"), [expected], "{found}");
    }
    let too_much = answered(
        &csv.replace("0.001", "0.05"),
        "amount_includes_fee",
        json!(false),
    );
    assert_eq!(booked(&too_much, "reason"), ["fee"]);
}

#[test]
fn price_and_total_must_agree_for_a_trade() {
    let csv = "Date,Side,Quantity BTC,Price EUR,Total EUR\n2025-01-02,buy,1,20000,2\n";
    assert_eq!(booked(&suggest(csv), "status"), ["error"]);
    assert_eq!(
        booked(&suggest(&csv.replace(",2\n", ",20000\n")), "status"),
        ["ready"]
    );
}

#[test]
fn malformed_money_and_disagreeing_currencies_survive_replay_as_errors() {
    for (headers, cells) in [
        ("Total EUR", "bad"),
        ("Price EUR", "bad"),
        ("Total EUR,Currency", "600,USD"),
        ("Total,Currency", "600 €,USD"),
    ] {
        let csv = format!("Date,Type,Amount BTC,{headers}\n2025-01-01,Buy,0.01,{cells}\n");
        let preview = suggest(&csv);
        for result in [&preview, &ask(&csv, preview["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "status"), ["error"], "{result}");
        }
    }
}

#[test]
fn conflicting_denominations_fail_for_amounts_and_fees() {
    for (columns, cells, reason) in [
        ("Amount mBTC", "100 SATS", "asset"),
        ("Amount SATS", "100 mBTC", "asset"),
        ("Amount BTC,Fee mBTC", "0.01,100 SATS", "fee"),
        ("Amount mBTC,Asset", "1,SATS", "asset"),
    ] {
        let csv = format!("Date,Type,{columns}\n2025-01-01,Deposit,{cells}\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "reason"), [reason], "{result}");
            assert_eq!(booked(result, "status"), ["error"]);
        }
    }
    let ok = suggest("Date,Type,Amount mBTC,Asset\n2025-01-01,Deposit,10 mBTC,BTC\n");
    assert_eq!(booked(&ok, "amount"), ["0.01"]);
}

#[test]
fn sided_trades_use_the_pair_and_check_all_declared_currencies() {
    for (headers, cells, ready) in [
        ("Received BTC,Sent EUR,Pair", "Buy,0.01,600,BTC/EUR", true),
        ("Received EUR,Sent BTC,Pair", "Sell,600,0.01,BTC/EUR", true),
        ("Received,Sent,Pair", "Buy,0.01,600,BTC/EUR", true),
        ("Received,Sent,Pair", "Sell,600,0.01,BTC/EUR", true),
        ("Received ETH,Sent EUR,Pair", "Buy,0.01,600,ETH/EUR", true),
        (
            "Received EUR,Sent BTC,Asset,Pair",
            "Sell,600,0.01,BTC,BTC/EUR",
            true,
        ),
        ("Received BTC,Sent EUR,Currency", "Buy,0.01,600,EUR", true),
        ("Received BTC,Sent EUR,Currency", "Buy,0.01,600,USD", false),
        ("Received EUR,Sent BTC,Currency", "Sell,600,0.01,bad", false),
        ("Received BTC,Sent EUR,Pair", "Buy,0.01,600,ETH/EUR", false),
        ("Received EUR,Sent BTC,Pair", "Sell,600,0.01,BTC/USD", false),
        (
            "Received BTC,Sent EUR,Pair,Currency",
            "Buy,0.01,600,BTC/USD,EUR",
            false,
        ),
        ("Amount BTC,Total EUR,Currency", "Buy,0.01,600,bad", false),
    ] {
        let csv = format!("Date,Type,{headers}\n2025-01-01,{cells}\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            if ready {
                assert_eq!(booked(result, "status"), ["ready"], "{csv} {result}");
                assert_eq!(booked(result, "total"), ["600"]);
                assert_eq!(booked(result, "amount"), ["0.01"]);
            } else {
                assert_eq!(booked(result, "status"), ["error"], "{csv} {result}");
            }
        }
    }
}

#[test]
fn sided_trades_wait_for_unfamiliar_type_codes() {
    for code in ["CUSTOM", "731"] {
        let csv = format!("Date,Type,Received BTC,Sent EUR\n2025-01-01,{code},0.01,600\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(field(result, 1), "type", "{result}");
            assert_eq!(questions(result), ["label"]);
            assert_eq!(result["counts"]["ready"], 0);
        }
        let resolved = answered(&csv, "kinds", json!({code: "Buy"}));
        assert_eq!(resolved["counts"]["ready"], 1, "{resolved}");
    }
}

#[test]
fn a_price_must_name_the_asset_being_traded() {
    for (asset, denominator, status) in [
        ("ETH", "BTC", "error"),
        ("ETH", "mBTC", "error"),
        ("BTC", "ETH", "error"),
        ("BTC", "LBTC", "error"),
        ("LBTC", "BTC", "error"),
        ("ETH", "ETH", "ready"),
        ("LBTC", "LBTC", "ready"),
        ("BTC", "BTC", "ready"),
    ] {
        let csv = format!(
            "Date,Type,Amount {asset},Price EUR per {denominator}\n2025-01-01,Buy,0.01,60000\n"
        );
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "status"), [status], "{csv} {result}");
        }
    }
}

#[test]
fn price_denominator_and_currency_are_independent() {
    for (header, value) in [
        ("Price per mBTC (EUR)", "60"),
        ("Price EUR per mBTC", "60"),
        ("Price (EUR/mBTC)", "60"),
        ("Price per mBTC,Currency", "60,EUR"),
    ] {
        let csv = format!("Date,Type,Amount mBTC,{header}\n2025-01-02,Buy,10,{value}\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(field(result, 3), "price", "{result}");
            assert_eq!(booked(result, "total"), ["600.00"], "{result}");
            assert_eq!(booked(result, "currency"), ["EUR"]);
        }
    }
}

#[test]
fn sale_execution_price_applies_to_the_principal() {
    for (amount, fee, included, total, status) in [
        ("0.0101", "0.0001", true, "600", "ready"),
        ("0.0101", "0.0001", true, "606", "error"),
        ("0.01", "0.0001", false, "600", "ready"),
        ("0.0101", "0.0001", false, "600", "error"),
    ] {
        let csv = format!("Date,Type,Amount BTC,Price EUR,Total EUR,Fee BTC\n2025-01-01,Sell,{amount},60000,{total},{fee}\n");
        let first = answered(&csv, "amount_includes_fee", json!(included));
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "status"), [status], "{result}");
            if status == "ready" {
                assert_eq!(booked(result, "total"), ["600"]);
            }
        }
    }
    let rate = "Date,Type,Amount BTC,Price EUR,Fee BTC\n2025-01-01,Sell,0.0101,60000,0.0001\n";
    let result = answered(rate, "amount_includes_fee", json!(true));
    assert_eq!(
        dec(&booked(&result, "total")[0]).unwrap(),
        dec("600").unwrap(),
        "{result}"
    );
}

#[test]
fn liquid_bitcoin_headers_keep_their_asset_on_replay() {
    for (name, asset) in [
        ("Liquid Bitcoin", "LBTC"),
        ("LIQUID BITCOIN", "LBTC"),
        ("Bitcoin", "BTC"),
    ] {
        let csv = format!("Date,Type,Amount ({name})\n2025-01-01,Deposit,0.01\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "status"), ["ready"]);
            assert_eq!(booked(result, "asset"), [asset]);
            assert_eq!(result["plan"]["columns"][2]["unit"], asset);
        }
    }
}

#[test]
fn identical_type_and_status_labels_have_independent_answers() {
    for word in ["", "Custom"] {
        let csv = format!("Date,Type,Amount BTC,Status\n2025-01-01,{word},0.01,{word}\n2025-01-02,Deposit,0.02,Completed\n");
        let first = suggest(&csv);
        assert_eq!(questions(&first), ["label", "label"], "{first}");
        for (one, other) in [("kinds", "statuses"), ("statuses", "kinds")] {
            let answers = json!({"kinds":{word:"Deposit"},"statuses":{word:"final"}});
            let mut partial = answered(&csv, one, answers[one].clone());
            assert_eq!(questions(&partial), ["label"], "{partial}");
            assert_eq!(booked(&partial, "status"), ["open", "ready"]);
            partial["plan"][other] = answers[other].clone();
            let done = ask(&csv, partial["plan"].clone(), &euro());
            for result in [&done, &ask(&csv, done["plan"].clone(), &euro())] {
                assert_eq!(booked(result, "status"), ["ready", "ready"], "{result}");
                assert_eq!(booked(result, "type"), ["Deposit", "Deposit"]);
                assert_eq!(result["plan"]["statuses"][word], "final");
                assert_eq!(result["plan"]["kinds"][word], "Deposit");
            }
        }
    }
}

#[test]
fn skipping_a_label_only_affects_the_answered_column() {
    let csv = "Date,Type,Amount BTC,Status\n2025-01-01,Custom,0.01,Completed\n2025-01-02,Deposit,0.02,Custom\n";
    let status = answered(csv, "statuses", json!({"Custom":"skip"}));
    assert_eq!(booked(&status, "status"), ["open", "skipped"]);
    let kind = answered(csv, "kinds", json!({"Custom":"skip"}));
    assert_eq!(booked(&kind, "status"), ["skipped", "open"]);
}

#[test]
fn empty_status_needs_an_answer_even_without_a_completed_row() {
    let csv = "Date,Type,Amount BTC,Status\n2025-01-02,Deposit,0.01,\n";
    let first = suggest(csv);
    for result in [&first, &ask(csv, first["plan"].clone(), &euro())] {
        assert_eq!(booked(result, "status"), ["open"], "{result}");
        assert_eq!(result["questions"][0]["value"], "");
    }
    let yes = answered(csv, "kinds", json!({"": "final"}));
    assert_eq!(booked(&yes, "status"), ["ready"]);
    assert_eq!(yes["plan"]["statuses"][""], "final");
    assert!(yes["plan"]["kinds"].is_null());
}

#[test]
fn many_status_questions_keep_first_seen_order_and_late_counts() {
    let mut csv = String::from("Date,Type,Amount BTC,Status\n");
    for i in 0..50_000 {
        csv.push_str(&format!("2025-01-02,Deposit,0.01,Unknown {i}\n"));
    }
    csv.push_str("2025-01-03,Deposit,0.02,Unknown 1\n");
    let preview = suggest(&csv);
    assert_eq!(preview["counts"]["open"], 50_001);
    let asked = preview["questions"].as_array().unwrap();
    assert_eq!(asked.len(), MAX_QUESTIONS);
    for (i, q) in asked.iter().enumerate() {
        assert_eq!(q["value"], format!("Unknown {i}"));
        assert_eq!(q["count"], if i == 1 { 2 } else { 1 });
    }
}

#[test]
fn sided_totals_and_execution_prices_must_agree_on_replay() {
    for (columns, cells, status) in [
        ("Total EUR", "600.00", "ready"),
        ("Total EUR", "900", "error"),
        ("Total EUR", "0", "error"),
        ("Total EUR", "bad", "error"),
        ("Total USD", "600", "error"),
        ("Price EUR", "-60000", "error"),
    ] {
        let csv =
            format!("Date,Type,Received BTC,Sent EUR,{columns}\n2025-01-01,Buy,0.01,600,{cells}\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(booked(result, "status"), [status], "{csv} {result}");
        }
    }
    let buy = "Date,Type,Received BTC,Sent EUR,Total EUR,Fee EUR\n2025-01-01,Buy,0.01,601,600,1\n";
    for (included, status) in [(true, "ready"), (false, "error")] {
        let result = answered(buy, "amount_includes_fee", json!(included));
        assert_eq!(booked(&result, "status"), [status], "{result}");
    }
    for total in ["", "600"] {
        let csv = format!(
            "Date,Type,Amount BTC,Price EUR,Total EUR\n2025-01-01,Buy,0.01,-60000,{total}\n"
        );
        assert_eq!(booked(&suggest(&csv), "status"), ["error"]);
    }
}

#[test]
fn a_refund_note_is_not_a_void_status() {
    for name in ["Note", "Description", "Counterparty", "Status"] {
        let csv = format!("Date,Type,Amount BTC,{name}\n2025-01-01,Deposit,0.01,Refund\n");
        let first = suggest(&csv);
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            let status = if name == "Status" { "skipped" } else { "ready" };
            assert_eq!(booked(result, "status"), [status], "{csv} {result}");
        }
    }
}

#[test]
fn trade_fees_need_a_unit_before_inclusion_can_settle_them() {
    for (columns, cells, coin) in [
        ("Amount BTC,Total EUR", "Buy,10,600000", "BTC"),
        ("Amount ETH,Total EUR", "Sell,10,20000", "ETH"),
        ("Received BTC,Sent EUR", "Buy,0.1,6000", "BTC"),
        ("Received EUR,Sent ETH", "Sell,6000,2", "ETH"),
        ("Received,Sent,Pair", "Buy,0.1,6000,BTC/EUR", "BTC"),
    ] {
        let csv = format!("Date,Type,{columns},Fee\n2025-01-01,{cells},0.01\n");
        let open = answered(&csv, "amount_includes_fee", json!(false));
        assert_eq!(questions(&open), ["unit"], "{open}");
        assert_eq!(booked(&open, "status"), ["open"]);
        let question = &open["questions"][0];
        let choices = question["options"].as_array().unwrap();
        for unit in ["EUR", coin] {
            assert!(choices.contains(&json!(unit)));
            let mut plan = open["plan"].clone();
            plan["columns"][question["column"].as_u64().unwrap() as usize]["unit"] = json!(unit);
            let ready = ask(&csv, plan, &euro());
            assert_eq!(booked(&ready, "status"), ["ready"], "{ready}");
            assert_eq!(booked(&ready, "fee_asset"), [unit]);
        }
    }
    let csv = "Date,Type,Received BTC,Sent EUR,Fee EUR\n2025-01-01,Buy,0.1,6000,0.01\n";
    let ready = answered(csv, "amount_includes_fee", json!(false));
    assert_eq!(booked(&ready, "total"), ["6000.01"]);
}

#[test]
fn summary_words_do_not_hide_epoch_dated_transactions() {
    let csv = "Note,Timestamp,Type,Amount BTC\nBalance adjustment,1735689600,Deposit,0.01\nTotal return,1735776000000,Deposit,0.02\nBalance,,,0.03\n";
    let found = suggest(csv);
    assert_eq!(booked(&found, "status"), ["ready", "ready", "skipped"]);
    assert_eq!(
        booked(&found, "date")[..2],
        ["2025-01-01T00:00:00Z", "2025-01-02T00:00:00Z"]
    );
}

#[test]
fn non_ascii_offsets_only_invalidate_their_own_row() {
    let csv = "Date,Type,Amount BTC\n2025-01-01 10:00+01:00,Deposit,0.01\n2025-01-01 10:00+٠١:٠٠,Deposit,0.02\n2025-01-01 10:00-0100,Deposit,0.03\n";
    let preview = suggest(csv);
    assert_eq!(booked(&preview, "status"), ["ready", "error", "ready"]);
    assert_eq!(booked(&preview, "reason")[1], "date");
}

#[test]
fn invalid_epoch_bytes_only_affect_their_own_row() {
    let result = suggest("Date,Type,Amount BTC\n2025-01-01,Deposit,0.01\n123456789€x,Deposit,0.03\n2025-01-03,Deposit,0.02\n");
    assert_eq!(booked(&result, "status"), ["ready", "error", "ready"]);
    assert_eq!(booked(&result, "reason")[1], "date");
}

#[test]
fn denomination_conversion_cannot_round_a_fraction_of_a_msat() {
    let csv = "Date,Type,Amount mBTC\n2025-01-01,Deposit,1000.000000000000000000000000000000000001\n2025-01-02,Deposit,0.0000000100000000000000000000000000\n";
    assert_eq!(booked(&suggest(csv), "status"), ["error", "ready"]);
}

#[test]
fn malformed_named_fees_remain_visible_on_replay() {
    for name in ["Fee BTC", "Fee", "Gebühr BTC", "Commission"] {
        let csv = format!("Date,Type,Amount BTC,{name}\n2025-01-01,Withdrawal,0.1,bad\n");
        let preview = suggest(&csv);
        for answer in [&preview, &ask(&csv, preview["plan"].clone(), &euro())] {
            assert_eq!(field(answer, 3), "fee", "{answer}");
            assert_eq!(booked(answer, "status"), ["error"]);
            assert_eq!(booked(answer, "reason"), ["fee"]);
        }
    }
}

#[test]
fn an_explicit_midnight_in_a_csv_is_an_instant_even_at_year_end() {
    let csv = "Date,Type,Amount BTC\n2025-01-01 00:00:00,Deposit,0.01\n2025-07-01 00:00:00,Deposit,0.02\n";
    let preview = answered(csv, "timezone", json!("Europe/Vienna"));
    assert_eq!(
        booked(&preview, "date"),
        ["2024-12-31T23:00:00Z", "2025-06-30T22:00:00Z"]
    );
    assert_eq!(
        booked(&suggest(&csv.replace(" 00:00:00", "")), "date"),
        ["2025-01-01", "2025-07-01"]
    );
}

#[test]
fn a_fee_is_counted_once() {
    assert!(
        suggest("Date,Type,Amount BTC\n2025-01-02,Deposit,0.01\n")["booked"][0]
            .get("total")
            .is_none()
    );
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
    for included in [true, false] {
        let plan = plan(included);
        let preview = ask(FEE, plan.clone(), &euro());
        assert_eq!(
            json!(booked(&preview, "total")),
            json!(values_of(FEE, &plan))
        );
        assert_eq!(preview["rows"][0]["cells"][3], "601.20");
        assert_eq!(preview["rows"][1]["cells"][3], "598.80");
    }
    // The price settles it, whatever the header says.
    let inside =
        "Date,Side,Quantity BTC,Price EUR,Total,Fee EUR\n2025-01-02,buy,0.01,60000,601.20,1.20\n";
    assert_eq!(questions(&suggest(inside)), Vec::<&str>::new());
    assert_eq!(values_of(inside, &json!({})), [json!("601.20")]);
    let outside = inside.replace("601.20", "600.00");
    assert_eq!(values_of(&outside, &json!({})), [json!("601.20")]);
    // A send's own fee is asked as well.
    assert_eq!(questions(&suggest(SEND_FEE)), ["fee_included"]);
}

#[test]
fn crypto_trades_keep_their_asset_but_swaps_and_foreign_cash_stay_out() {
    let coins = suggest("Date,Type,Coin,Amount,Total EUR\n2025-01-02,Buy,BTC,0.01,600\n2025-01-03,Buy,ETH,1000,3000\n");
    assert_eq!(booked(&coins, "status"), ["ready", "ready"]);
    assert_eq!(booked(&coins, "asset"), ["BTC", "ETH"]);
    assert_eq!(questions(&coins), Vec::<&str>::new());
    let pairs = suggest("Date,Side,Pair,Filled,Total\n2025-01-02,buy,BTC/EUR,0.01,600\n2025-01-03,buy,BTC/USDT,0.01,600\n");
    assert_eq!(booked(&pairs, "status"), ["ready", "skipped"]);
    // A price in another currency than the book's would fail the import.
    let dollars = suggest("Date,Type,BTC,Total USD\n2025-01-02,Buy,0.01,600\n");
    assert_eq!(booked(&dollars, "reason"), ["currency"]);
    assert_eq!(suggest(NO_CURRENCY)["questions"][0]["suggestion"], "EUR");
}

#[test]
fn explicit_crypto_units_survive_preview_and_plan_replay() {
    for (heading, cells, expected) in [
        ("Amount ETH", "0.12", "ETH"),
        ("ETH", "0.12", "ETH"),
        ("Amount,Asset Class,Symbol", "0.12,CRYPTO,SOL", "SOL"),
        ("Amount (NEAR)", "0.12", "NEAR"),
        ("Amount", "0.12 SOL", "SOL"),
        ("Amount", "0.12 NEAR", "NEAR"),
        ("Amount,Ticker", "0.12,near", "NEAR"),
        ("Amount,Symbol", "0.12,eth", "ETH"),
        ("Amount,Asset", "0.12,1000SHIB", "1000SHIB"),
        ("Amount", "0.12 1000SHIB", "1000SHIB"),
        ("Amount (1000SHIB)", "0.12", "1000SHIB"),
        ("Amount,Currency", "0.12,ETH", "ETH"),
    ] {
        let text = format!("Date,Type,{heading}\n2025-01-03,Deposit,{cells}\n");
        let preview = suggest(&text);
        for found in [&preview, &ask(&text, preview["plan"].clone(), &euro())] {
            assert_eq!(booked(found, "status"), ["ready"], "{text} {found}");
            assert_eq!(booked(found, "asset"), [expected], "{text} {found}");
            assert_eq!(booked(found, "amount"), ["0.12"]);
        }
    }
    let signed = suggest("Date,Amount,Ticker\n2025-01-03,0.12,ETH\n2025-01-04,-42,SOL\n");
    assert_eq!(
        booked(&signed, "direction"),
        ["inbound", "outbound"],
        "{signed}"
    );
    let cash = suggest("Date,Received Amount,Received Currency,Sent Amount,Sent Currency\n2025-01-03,2,ETH,600,EUR\n2025-01-04,500,EUR,1,SOL\n");
    assert_eq!(booked(&cash, "asset"), ["ETH", "SOL"], "{cash}");
    assert_eq!(booked(&cash, "type"), ["Buy", "Sell"]);
}

#[test]
fn crypto_tickers_cannot_disagree_or_turn_other_fees_into_coins() {
    for (heading, cells) in [
        ("Amount ETH,Ticker", "0.12,SOL"),
        ("Amount LBTC,Ticker", "0.12,BTC"),
        ("Amount BTC,Ticker", "0.12,LBTC"),
        ("Amount SATS,Ticker", "10,ETH"),
        ("Amount XAU", "0.12"),
        ("Amount,Asset Class,Symbol", "0.12,STOCK,BTC"),
        ("Amount,Pair", "0.12,ETH/BTC"),
        ("Amount,Pair", "0.12,???"),
        ("Amount,Ticker", "0.12 ETH,SOL"),
        ("Amount,Ticker", "0.12,"),
        ("Amount,Ticker", "0.12,bad code"),
        ("Amount,Ticker", "0.12,XAU"),
        ("Amount,Ticker", "0.000000000001,ETH"),
        ("Amount ETH,Fee BTC", "0.12,0.01"),
        ("Amount ETH,Fee SOL", "0.12,0.01"),
        ("Amount ETH,Fee ETH", "0.12,0.000000000001"),
        ("Amount ETH,Fee ETH", "0.12,0.12"),
        ("Amount ETH,Fee,Fee Asset", "0.12,0.01 ETH,SOL"),
    ] {
        let text = format!("Date,Type,{heading}\n2025-01-03,Deposit,{cells}\n");
        let found = suggest(&text);
        assert_ne!(booked(&found, "status"), ["ready"], "{text} {found}");
    }
    let text = "Date,Type,Amount ETH,Fee ETH\n2025-01-03,Deposit,0.12,0.00000000001\n";
    assert_eq!(questions(&suggest(text)), ["fee_included"]);
    let included = answered(text, "amount_includes_fee", json!(true));
    assert_eq!(booked(&included, "amount"), ["0.12"]);
    let fee_excluded = answered(text, "amount_includes_fee", json!(false));
    assert_eq!(
        booked(&fee_excluded, "amount"),
        ["0.11999999999"],
        "{fee_excluded}"
    );
    assert_eq!(booked(&fee_excluded, "fee_asset"), ["ETH"]);
    let excessive = answered(
        &text.replace("0.00000000001", "0.12"),
        "amount_includes_fee",
        json!(false),
    );
    assert_eq!(booked(&excessive, "reason"), ["fee"]);
    let priced = suggest("Date,Type,Amount ETH,Price EUR\n2025-01-03,Buy,100,45\n");
    assert_eq!(booked(&priced, "total"), ["4500"]);
    let ambiguous = suggest("Date,Type,Amount ETH,Total EUR,Fee\n2025-01-03,Buy,100,100,1\n");
    assert_eq!(
        ambiguous["questions"][0]["options"],
        json!(["EUR", "ETH"]),
        "{ambiguous}"
    );
}

#[test]
fn cancellation_flags_are_checked_even_when_unmapped() {
    let csv = "Date,Type,Amount BTC,Is-Canceled\n2025-01-02,Deposit,1,0\n2025-01-03,Deposit,2,1\n";
    assert_eq!(booked(&suggest(csv), "status"), ["ready", "skipped"]);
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
        let bytes = std::fs::read(path).unwrap();
        super::import_table(&bytes, "t.csv", &Plan::parse(plan).unwrap(), &euro()).unwrap()
    });
    remember(&conn, "p", &import.settled).unwrap();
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
fn a_phrase_that_repeats_words_is_refused_and_a_column_of_types_is_not() {
    let refused = |text: &str| {
        on_disk(text.as_bytes(), |path| {
            answer(path, &Plan::default(), None, &euro())
        })
        .is_err()
    };
    let column = |header: &str, words: &[&str], more: &str| {
        let rows: String = words
            .iter()
            .map(|word| format!("2025-01-02,Kauf,0.01,{word}\n"))
            .collect();
        format!("Date,Type,Amount BTC,{header}\n{rows}{more}")
    };
    // Eight different words and a valid checksum.
    let valid = [
        "abandon", "ability", "able", "about", "above", "absent", "absorb", "abstract", "abandon",
        "abandon", "abandon", "about",
    ];
    assert!(refused(&column("Info", &valid, "")));
    // Under a header, or before labels, that are on the list themselves.
    assert!(refused(&column("Phrase", &valid, "")));
    assert!(refused(&column(
        "Info",
        &valid,
        "2025-01-02,Kauf,0.01,Deposit\n"
    )));
    // Twice, one word per column, and over a block of cells.
    assert!(refused(&column("Info", &valid.repeat(2), "")));
    let across = format!(
        "Date,Type,Amount BTC{}\n2025-01-02,Kauf,0.01,{}\n",
        ",x".repeat(12),
        valid.join(",")
    );
    assert!(refused(&across));
    let block: String = valid
        .chunks(4)
        .map(|words| format!("2025-01-02,Kauf,0.01,{}\n", words.join(",")))
        .collect();
    assert!(refused(&format!("Date,Type,Amount BTC,x,x,x,x\n{block}")));
    // Without a valid checksum it is no phrase.
    let invalid = [&valid[..11], &["able"]].concat();
    assert!(!refused(&column("Info", &invalid, "")));
    // Nor is a handful of words, though each of these has a valid checksum
    // at twelve rows (`trade` at twenty-four).
    for types in [
        &["Sell"][..],
        &["Trade"],
        &["Deposit", "Spend"],
        &["Deposit", "Sell", "Spend"],
    ] {
        for rows in [12, 24] {
            let rows: String = (0..rows)
                .map(|at| format!("2025-01-02,{},0.01\n", types[at % types.len()]))
                .collect();
            let text = format!("Date,Type,Amount BTC\n{rows}");
            assert!(!refused(&text), "{types:?}");
        }
    }
    // Row types meet a checksum by chance all the time.
    let kinds = [
        "Deposit", "Sell", "Receive", "Sell", "Sell", "Deposit", "Receive",
    ];
    let types: String = (0..200)
        .map(|at| format!("2025-01-02,{},0.01\n", kinds[at * at % 7]))
        .collect();
    assert!(!refused(&format!("Date,Type,Amount BTC\n{types}")));
}

fn units(header: &str, figures: [&str; 2]) -> Json {
    suggest(&format!(
        "Date,Type,{header}\n2025-01-02 10:00,Deposit,{}\n2025-01-03 10:00,Withdrawal,{}\n",
        figures[0], figures[1]
    ))
}

#[test]
fn a_unit_in_the_header_is_converted_exactly() {
    for (header, figures, unit, amounts) in [
        (
            "Amount (mBTC)",
            ["1.5", "0.5"],
            "mBTC",
            ["0.0015", "0.0005"],
        ),
        ("Amount mBTC", ["150000", "50000"], "mBTC", ["150", "50"]),
        ("mBTC", ["1.5", "0.5"], "mBTC", ["0.0015", "0.0005"]),
        (
            "Menge (µBTC)",
            ["1500", "20"],
            "bits",
            ["0.0015", "0.00002"],
        ),
        ("Amount uBTC", ["1500", "20"], "bits", ["0.0015", "0.00002"]),
        (
            "Amount in bits",
            ["1500", "20.5"],
            "bits",
            ["0.0015", "0.0000205"],
        ),
        ("kSats", ["150", "2.5"], "kSats", ["0.0015", "0.000025"]),
        (
            "Amount (1M sats)",
            ["1.5", "0.5"],
            "1M sats",
            ["0.015", "0.005"],
        ),
        (
            "amount_msat",
            ["150000", "1"],
            "msat",
            ["0.0000015", "0.00000000001"],
        ),
        (
            "Amount (msat)",
            ["150000", "50000"],
            "msat",
            ["0.0000015", "0.0000005"],
        ),
        (
            "Betrag (Satoshi)",
            ["150000", "50000"],
            "SATS",
            ["0.0015", "0.0005"],
        ),
    ] {
        let found = units(header, figures);
        assert_eq!(found["columns"][2]["unit"], unit, "{header}");
        assert_eq!(booked(&found, "amount"), amounts, "{header}");
        // The plan carries the unit, and says the same when it comes back.
        let text = format!(
            "Date,Type,{header}\n2025-01-02 10:00,Deposit,{}\n2025-01-03 10:00,Withdrawal,{}\n",
            figures[0], figures[1]
        );
        let again = ask(&text, found["plan"].clone(), &euro());
        assert_eq!(found["booked"], again["booked"], "{header}");
    }
    // Finer than a millisatoshi is no amount the book can hold.
    let fine = units("Amount msat", ["1.5", "2"]);
    assert_eq!(booked(&fine, "reason"), ["amount", "-"]);
}

#[test]
fn a_unit_kassiber_does_not_know_is_asked_with_the_others_beside_it() {
    for header in [
        "Amount WBTC",
        "nBTC Amount",
        "Betrag in Tsd. Sats",
        "Amount (k sats)",
        "Amount MSats",
        "Sats x1000",
    ] {
        let open = units(header, ["1.5", "0.5"]);
        assert_eq!(questions(&open), ["unit"], "{header}");
        assert_eq!(open["counts"]["ready"], 0, "{header}");
        assert_eq!(open["questions"][0]["suggestion"], Json::Null, "{header}");
        let options = open["questions"][0]["options"].as_array().unwrap();
        for unit in ["BTC", "SATS", "mBTC", "bits", "kSats", "msat", "1M sats"] {
            assert!(options.contains(&json!(unit)), "{header} {unit}");
        }
    }
    let text = "Date,Type,Amount MSats\n2025-01-02,Deposit,1.5\n";
    assert_eq!(booked(&with_unit(text, 2, "1M sats"), "amount"), ["0.015"]);
    assert_eq!(booked(&with_unit(text, 2, "mBTC"), "amount"), ["0.0015"]);
}

#[test]
fn a_unit_beside_or_inside_the_cell_counts_for_its_row() {
    let found = suggest("Date,Type,Amount,Unit\n2025-01-02,Deposit,1500000,sats\n2025-01-03,Withdrawal,0.5,BTC\n2025-01-04,Deposit,7,mBTC\n2025-01-04,Deposit,7000,msat\n");
    assert_eq!(
        booked(&found, "amount"),
        ["0.015", "0.5", "0.007", "0.00000007"]
    );
    let known = "2025-01-02,Deposit,7 mBTC\n2025-01-03,Withdrawal,150 kSats\n".repeat(5);
    let cells = suggest(&format!(
        "Date,Type,Amount\n{known}2025-01-04,Deposit,2 xBTC\n"
    ));
    assert_eq!(booked(&cells, "amount")[..2], ["0.007", "0.0015"]);
    assert_eq!(booked(&cells, "status")[10], "error");
}

#[test]
fn a_fee_and_a_price_keep_their_own_unit() {
    let fee = "Date,Type,Amount BTC,Fee (mBTC)\n2025-01-03,Withdrawal,0.05,0.2\n";
    let sent = answered(fee, "amount_includes_fee", json!(false));
    assert_eq!(booked(&sent, "fee"), ["0.0002"]);
    let unknown = suggest("Date,Type,Amount BTC,Fee nBTC\n2025-01-03,Withdrawal,0.05,0.2\n");
    assert_eq!(unknown["questions"][0]["kind"], "unit");
    assert_eq!(unknown["questions"][0]["column"], 3);
    // A fee without a unit is counted like the amount.
    let same = "Date,Type,Amount mBTC,Fee\n2025-01-03,Withdrawal,50,0.2\n";
    let same = answered(same, "amount_includes_fee", json!(false));
    assert_eq!(booked(&same, "fee"), ["0.0002"]);
    // 60 EUR for a thousandth of a coin.
    let price = "Date,Type,Amount mBTC,Price EUR per mBTC\n2025-01-02,Buy,10,60\n";
    let mut plan = suggest(price)["plan"].clone();
    plan["columns"][3] = json!({"index": 3, "field": "price", "unit": "EUR"});
    assert_eq!(booked(&ask(price, plan, &euro()), "total"), ["600.00"]);
}

#[test]
fn a_row_that_is_not_final_is_never_booked_and_an_unknown_status_is_asked() {
    let file = |header: &str, states: &[&str]| -> String {
        let rows: String = states
            .iter()
            .enumerate()
            .map(|(at, state)| format!("2025-01-{:02},Deposit,0.{},{state}\n", at + 1, at + 1))
            .collect();
        format!("Date,Type,Amount BTC,{header}\n{rows}")
    };
    let not_final = [
        "In Bearbeitung",
        "Processing",
        "Pending",
        "Refunded",
        "Error",
        "Awaiting payment",
        "Reversed",
        "Expired",
        "offen",
        "Fehlgeschlagen",
        "Not completed",
        "Unconfirmed",
        "Completed (refunded)",
        "Storniert",
        "On hold",
        "Nicht ausgeführt",
    ];
    for state in not_final {
        let found = suggest(&file("Status", &["Completed", state]));
        assert_eq!(booked(&found, "status"), ["ready", "skipped"], "{state}");
    }
    for state in [
        "Completed",
        "Successfully completed",
        "Ausgeführt",
        "bestätigt",
        "Filled",
    ] {
        assert_eq!(
            suggest(&file("Order Status", &[state]))["counts"]["ready"],
            1,
            "{state}"
        );
    }
    // Anything else, a blank and a number included, waits for the user.
    for state in ["Partially filled", "Teilweise", "", "1"] {
        let text = file("Status", &["Completed", state]);
        let open = suggest(&text);
        assert_eq!(booked(&open, "status"), ["ready", "open"], "{state:?}");
        assert_eq!(open["questions"][0]["value"], state);
        assert_eq!(open["questions"][0]["options"], json!(["final", "skip"]));
        let final_ = answered(&text, "statuses", json!({state: "final"}));
        assert_eq!(final_["counts"]["ready"], 2, "{state:?}");
        let skipped = answered(&text, "statuses", json!({state: "skip"}));
        assert_eq!(skipped["counts"]["skipped"], 1, "{state:?}");
        // The plan sent back asks again.
        assert_eq!(
            ask(&text, open["plan"].clone(), &euro())["counts"]["open"],
            1
        );
    }
    // Under another name, and as a note, it still says so.
    let other = suggest(&file("Ergebnis", &["Completed", "Pending"]));
    assert_eq!(booked(&other, "status"), ["ready", "skipped"]);
    let text = file("Status", &["Completed", "Pending"]);
    let mut plan = suggest(&text)["plan"].clone();
    plan["columns"][3]["field"] = json!("note");
    assert_eq!(
        booked(&ask(&text, plan, &euro()), "status"),
        ["ready", "skipped"]
    );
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
        json!({"statuses": {"x": "Deposit"}}),
        json!({"statuses": {"X": "final", "x": "skip"}}),
        json!({"rows": 3}),
        json!([]),
    ] {
        assert_eq!(Plan::parse(&bad).unwrap_err().code, "validation", "{bad}");
    }
}

#[test]
fn an_explicit_kind_wins_over_direction_and_balances_never_price_the_trade() {
    for balance in ["balanceusd", "balanceEUR", "saldoeur", "USD_balance"] {
        let reply = suggest(&format!("txid,occurred_at,direction,amount,asset,kind,{balance},currency\na,2025-01-02,inbound,0.1,BTC,buy,999,EUR\n"));
        assert_eq!(field(&reply, 5), "type");
        assert_eq!(booked(&reply, "type"), ["Buy"]);
        assert_eq!(booked(&reply, "total"), ["-"]);
    }
}

#[test]
fn fixed_tickers_do_not_spill_into_the_next_export_or_override_a_row() {
    let csv = "Date,Type,Amount\n2025-01-03,Deposit,0.12\n";
    for code in ["eth", "USDT", "PEPE", "1000SHIB", "NEWCOIN"] {
        let answer = with_unit(csv, 2, code);
        assert_eq!(booked(&answer, "asset"), [code.to_uppercase()], "{answer}");
        assert_eq!(answer["counts"]["ready"], 1, "{answer}");
        let memory = remembering(csv, &answer["plan"]);
        assert_eq!(ask(csv, json!({}), &memory)["remembered"], false);
    }
    for (header, quantity) in [
        ("Amount,Ticker", "0.12,SOL"),
        ("Amount,Ticker", "0.12,"),
        ("Amount", "0.000000000001"),
        ("Amount SOL", "0.12"),
    ] {
        let text = format!("Date,Type,{header}\n2025-01-03,Deposit,{quantity}\n");
        let answer = with_unit(&text, 2, "ETH");
        assert_eq!(answer["counts"]["ready"], 0, "{answer}");
    }
}

#[test]
fn edited_totals_drive_trade_direction_and_fee_inclusion() {
    let corrected = |csv: &str, column: usize, value: &str| {
        let first = suggest(csv);
        let mut plan = first["plan"].clone();
        plan["corrections"] =
            json!({"digest":first["digest"],"cells":[{"row":2,"column":column,"value":value}]});
        plan
    };
    let mut plan = corrected(NO_TYPE, 2, "-600");
    plan["no_type"] = json!("sign");
    let result = ask(NO_TYPE, plan, &euro());
    assert_eq!(booked(&result, "type"), ["Buy", "Sell"]);
    let csv =
        "Date,Side,Quantity BTC,Price EUR,Total,Fee EUR\n2025-01-02,buy,0.01,60000,601.20,1.20\n";
    let plan = corrected(csv, 4, "600.00");
    assert_eq!(values_of(csv, &plan), [json!("601.20")]);
}

#[test]
fn preview_cache_reuses_only_the_same_screened_table_and_never_rewrites_it() {
    let csv="Date,Type,Amount ETH\n2025-01-03,Deposit,0.12\n2025-01-04,Deposit,bad\n2025-01-05,Deposit,0.3\n";
    on_disk(csv.as_bytes(), |path| {
        let mut cache = Cache::default();
        let first = json_of(&cache.answer(path, &Plan::default(), None, &euro()).unwrap());
        assert_eq!(first["counts"]["error"], 1, "{first}");
        let held = Arc::clone(&cache.0.as_ref().unwrap().table);
        let mut plan = first["plan"].clone();
        plan["corrections"] =
            json!({"digest":first["digest"],"cells":[{"row":3,"column":2,"value":"0,123"}]});
        let p = Plan::parse(&plan).unwrap();
        let next = json_of(&cache.answer(path, &p, None, &euro()).unwrap());
        assert!(Arc::ptr_eq(&held, &cache.0.as_ref().unwrap().table));
        assert_eq!(next["counts"]["ready"], 3, "{next}");
        assert_eq!(next["rows"][1]["cells"][2], "bad");
        assert_eq!(next["booked"][1]["amount"], "0.123");
        assert_eq!(next["plan"], plan);
        let done = import_table(csv.as_bytes(), "a.csv", &p, &euro()).unwrap();
        assert_eq!(done.rows.len(), 3);
        assert!(done.settled.key.is_none());
        let mut negative = p.clone();
        negative.edits.insert((3, 2), "-0.123".into());
        let conflict = json_of(&cache.answer(path, &negative, None, &euro()).unwrap());
        assert_eq!(conflict["booked"][1]["reason"], "no_direction");
        assert_eq!(conflict["rows"][1]["cells"][2], "bad");
        let done = import_table(csv.as_bytes(), "a.csv", &negative, &euro()).unwrap();
        assert_eq!(done.records.len(), 2);
        for (row, col) in [(1, 2), (4, 1), (3, 3), (5, 2)] {
            let mut bad = p.clone();
            bad.edits.insert((row, col), "7".into());
            assert!(cache.answer(path, &bad, None, &euro()).is_err());
        }
        for value in ["1,2.3", "1e5", "--1", "NaN", "1 SOL", ""] {
            plan["corrections"]["cells"][0]["value"] = json!(value);
            assert!(Plan::parse(&plan).is_err());
        }
        let other = csv.replace("bad", "1.5");
        std::fs::write(path, &other).unwrap();
        assert!(cache.answer(path, &p, None, &euro()).is_err());
        assert!(import_table(other.as_bytes(), "a.csv", &p, &euro()).is_err());
        let next = json_of(&cache.answer(path, &Plan::default(), None, &euro()).unwrap());
        assert_ne!(first["digest"], next["digest"]);
        assert_eq!(next["booked"][1]["amount"], "1.5");
    })
}

#[test]
fn errors_have_a_place_even_when_questions_would_fill_the_sample() {
    let csv = "Date,Type,Amount BTC\n2025-01-03,Umbuchung,1\n2025-01-04,Deposit,bad\n2025-01-05,Verwahrung,2\n";
    on_disk(csv.as_bytes(), |path| {
        let sample = |n| json_of(&answer(path, &Plan::default(), Some(n), &euro()).unwrap());
        assert_eq!(sample(1)["booked"][0]["row"], 3);
        assert_eq!(booked(&sample(2), "status"), ["open", "error"]);
    });
}

#[test]
fn chunked_preview_keeps_late_errors_and_checks_units_beyond_the_sample() {
    let csv = format!(
        "Date,Type,Amount,Ticker\n{}2025-01-04,Deposit,2,SOL\n2025-01-05,Deposit,bad,ETH\n",
        "2025-01-03,Deposit,0.12,ETH\n".repeat(4097)
    );
    let answer = suggest(&csv);
    assert_eq!(answer["counts"]["ready"], 4098);
    assert_eq!(answer["counts"]["error"], 1);
    assert_eq!(answer["booked"][SAMPLE - 1]["row"], 4100);
    assert!(answer["columns"][2]["unit"].is_null());
}

#[test]
fn multiple_charges_require_a_complete_fee_column() {
    let plan = json!({"amount_includes_fee":false});
    for second in ["Commission EUR", "Exchange Commission EUR"] {
        let csv = format!(
            "Date,Type,Amount BTC,Total EUR,Fee EUR,{second}\n2025-01-01,Buy,0.01,600,1,2\n"
        );
        let first = ask(&csv, plan.clone(), &euro());
        for result in [&first, &ask(&csv, first["plan"].clone(), &euro())] {
            assert_eq!(result["blocked"], "fee_choice", "{result}");
            assert_eq!(result["counts"]["ready"], 0);
            for index in [4, 5] {
                assert_eq!(result["columns"][index]["candidate"], true);
                assert_eq!(field(result, index), "ignore");
            }
        }
        let pending = Plan::parse(&first["plan"]).unwrap();
        assert!(import_table(csv.as_bytes(), "fees.csv", &pending, &euro()).is_err());
        let mut chosen = first["plan"].clone();
        chosen["columns"][5]["field"] = json!("fee");
        let result = ask(&csv, chosen.clone(), &euro());
        assert_eq!(booked(&result, "total"), ["602"], "{result}");
        let mut memory = remembering(&csv, &chosen);
        memory.currency = euro().currency;
        let reused = ask(&csv, json!({}), &memory);
        assert_eq!(booked(&reused, "status"), ["ready"], "{reused}");
        assert_eq!(booked(&reused, "total"), ["602"]);
        let empty = csv.replace(",1,2\n", ",1,\n");
        let mut memory = remembering(&empty, &plan);
        memory.currency = euro().currency;
        let switched = ask(&csv.replace(",1,2\n", ",,2\n"), json!({}), &memory);
        assert_eq!(booked(&switched, "total"), ["602"], "{switched}");
        for filled in [csv.clone(), csv.replace(",1,2\n", ",1,bad\n")] {
            let again = ask(&filled, json!({}), &memory);
            assert_eq!(again["blocked"], "fee_choice", "{again}");
            assert_eq!(
                ask(&filled, again["plan"].clone(), &memory)["blocked"],
                "fee_choice"
            );
        }
    }
}

#[test]
fn equally_plausible_columns_wait_for_an_explicit_choice() {
    for (header, row, role, selected) in [
        (
            "Date,Type,Amount,Change,Ticker",
            "2025-01-03,Deposit,1,2,PEPE",
            "amount",
            3,
        ),
        (
            "Date,Type,Asset,Ticker,Amount",
            "2025-01-03,Deposit,ETH,PEPE,2",
            "asset",
            3,
        ),
    ] {
        let text = format!("{header}\n{row}\n");
        let preview = suggest(&text);
        assert_eq!(preview["blocked"], format!("{role}_choice"), "{preview}");
        for index in [2, 3] {
            assert_eq!(preview["columns"][index]["candidate"], true);
        }
        let mut plan = preview["plan"].clone();
        assert_eq!(field(&preview, 2), "ignore");
        assert_eq!(field(&preview, 3), "ignore");
        assert_eq!(ask(&text, plan.clone(), &euro())["counts"]["ready"], 0);
        plan["columns"][selected]["field"] = json!(role);
        let picked = ask(&text, plan, &euro());
        assert_eq!(picked["counts"]["ready"], 1, "{picked}");
        assert_eq!(booked(&picked, "asset"), ["PEPE"]);
        assert_eq!(booked(&picked, "amount"), ["2"]);
    }
}
