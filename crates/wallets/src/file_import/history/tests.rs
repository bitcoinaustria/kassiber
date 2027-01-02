#[path = "../../../../../tests/fixtures/history_samples.rs"]
mod history_samples;

use super::*;

fn read(source: Source, text: &str) -> Result<Vec<csv::Row>, AppError> {
    let target = tax_platform::Target {
        scope: assets::Scope::Crypto,
        wallet: "Test",
    };
    parse(source, csv::rows(text)?, Some(target), &Clock::default()).map(|(r, _)| r)
}

fn sample(filename: &str) -> &'static str {
    history_samples::SAMPLES
        .iter()
        .find(|s| s.filename == filename)
        .unwrap()
        .csv
}

#[test]
fn funding_requires_the_providers_completion_and_direction_evidence() {
    let cex = "DateUTC,Amount,Symbol,Balance,Type,Pair,FeeSymbol,FeeAmount,Comment\n2024-01-03,1,BTC,1,deposit,,,,";
    for comment in ["Confirmed with 6 confirmations", "Deposit: Completed"] {
        let valid = format!("{cex}{comment}");
        assert_eq!(
            read(Source::Cex, &valid).unwrap()[0].data["kind"],
            "deposit"
        );
        assert!(read(Source::Cex, &valid.replace("BTC,1,", "BTC,pending,")).is_err());
    }
    for comment in ["", "Unconfirmed", "Not completed", "Pending"] {
        assert!(read(Source::Cex, &format!("{cex}{comment}")).is_err());
    }
    let hit = sample("hitbtc-deposit.csv");
    for ty in ["Deposit", "Withdraw"] {
        let row = hit.replace("Deposit", ty);
        assert!(read(Source::HitBtc, &row).is_ok());
        assert!(read(Source::HitBtc, &row.replace("example-hash", " ")).is_err());
    }
    let system = "00000000-0000-0000-0000-000000000000";
    let deposit = sample("gravity-deposit.csv");
    let withdrawal = deposit
        .replace(&format!("{system},b"), &format!("b,{system}"))
        .replace("deposit", "withdrawal");
    for row in [deposit, &withdrawal] {
        assert!(read(Source::Gravity, row).is_ok());
        assert!(read(Source::Gravity, &row.replace(system, "a")).is_err());
    }
    let bybit = sample("bybit-deposit.csv");
    assert!(read(
        Source::Bybit,
        &bybit.replace(
            "Transfer,2,Deposit",
            "Deposit,2,Transfer to Derivatives Account"
        )
    )
    .is_err());
    let withdrawal = bybit.replace("1,Transfer,2,Deposit", "-1,Transfer,2,Withdrawal");
    assert_eq!(
        read(Source::Bybit, &withdrawal).unwrap()[0].data["kind"],
        "withdrawal"
    );
}

#[test]
fn prime_rewards_and_refunds_are_not_ordinary_deposits() {
    let row = sample("coinbaseprime-deposit.csv")
        .replace("activity type,", "activity type,activity title,");
    let parse = |title: &str| {
        read(
            Source::CoinbasePrime,
            &row.replace("Deposit,", &format!("Deposit,{title},")),
        )
    };
    assert_eq!(parse("Staking Reward").unwrap()[0].data["kind"], "staking");
    assert_eq!(parse("Transfer").unwrap()[0].data["kind"], "deposit");
    assert!(parse("Fee Refund").is_err());
}

#[test]
fn prime_withdrawals_distinguish_expenses_from_transfers() {
    let row = sample("coinbaseprime-deposit.csv")
        .replace("activity type,", "activity type,activity title,");
    for (title, kind) in [
        ("Invoice Payment", "spend"),
        ("Fee Adjustment", "spend"),
        ("Transfer", "withdrawal"),
        ("Repayment", "withdrawal"),
        ("", "withdrawal"),
    ] {
        let file = row.replace("Deposit,", &format!("Withdrawal,{title},"));
        let rows = read(Source::CoinbasePrime, &file).unwrap();
        assert_eq!(rows[0].data["kind"], kind, "{title}");
        assert_eq!(rows[0].data["direction"], "outbound");
    }
}

#[test]
fn sfox_independent_rounding_preserves_the_execution_and_fee() {
    // The published sFOX Orders Report rounds its XLM sale total independently.
    let header = sample("sfox-buy.csv").lines().next().unwrap();
    let parse = |total: &str| {
        read(Source::Sfox, &format!("{header},UnitPrice\nexample,Tue Jan 24 2023 01:47:06 GMT+0000 (Coordinated Universal Time),Sell,xlmusd,150.56406,xlm,usd,14.11887974,0.02823776,{total},0.09377324\n"))
    };
    let exact = parse("14.09064198").unwrap();
    assert_eq!(exact[0].data["fiat_value"], "14.09064198");
    for total in ["14.09064197", "14.09064199", "14.090641981"] {
        assert_eq!(parse(total).unwrap()[0].data, exact[0].data);
    }
    for total in ["14.09064196", "14.090641970", "14.09", "-14.09064197"] {
        assert!(parse(total).is_err(), "{total}");
    }
    let buy = sample("sfox-buy.csv").replace("20001", "20001.00000001");
    assert_eq!(
        read(Source::Sfox, &buy).unwrap()[0].data["fiat_value"],
        "20001"
    );
    let tiny = buy.replace("20000,1,20001.00000001", "0.00000002,0.00000001,0.00000004");
    assert!(read(Source::Sfox, &tiny).is_err());
}

#[test]
fn directed_spot_orders_reject_a_negative_quantity_on_either_side() {
    for (source, file, base, quote) in [
        (
            Source::Coinfloor,
            "coinfloor-buy.csv",
            ",1,",
            ",20000,1,Buy",
        ),
        (Source::Liquid, "liquid-sell.csv", ",1,", ",20000\n"),
        (Source::Kinesis, "kinesis-buy.csv", ",1,", "\"20,000.00\""),
        (Source::Sfox, "sfox-buy.csv", ",1,", ",20000,"),
        (Source::QTrade, "qtrade-sell.csv", ",1,", ",20000,"),
        (Source::Paxful, "paxful-buy.csv", ",1,", "€20,000.00"),
    ] {
        let valid = sample(file);
        assert!(read(source, valid).is_ok(), "{file}");
        for field in [base, quote] {
            let mut negative = field.to_owned();
            negative.insert(field.find(|c: char| c.is_ascii_digit()).unwrap(), '-');
            let bad = valid.replacen(field, &negative, 1);
            assert_ne!(bad, valid, "{file}");
            assert!(read(source, &bad).is_err(), "{bad}");
        }
    }
    let withdrawal = sample("paxful-buy.csv")
        .replace("Cryptocurrency purchased", "Sent out")
        .replace("EUR,1,BTC", "EUR,-1,BTC");
    assert_eq!(
        read(Source::Paxful, &withdrawal).unwrap()[0].data["kind"],
        "withdrawal"
    );
}

#[test]
fn rebates_are_not_charges_and_limit_orders_check_the_correct_net() {
    let hotbit = sample("hotbit-buy.csv");
    assert!(read(Source::Hotbit, &hotbit.replace(",1 EUR,", ",+0.0005 BTC,")).is_err());
    for (side, good, bad) in [
        ("buy_limit", "20001", "19999"),
        ("sell_limit", "19999", "20001"),
    ] {
        let row = sample("cryptsy-buy.csv").replace("Buy", side);
        assert_eq!(
            read(Source::Cryptsy, &row.replace("20001", good)).unwrap()[0].data["fiat_value"],
            good
        );
        assert!(read(Source::Cryptsy, &row.replace("20001", bad)).is_err());
    }
}

#[test]
fn cryptsy_honors_explicit_times_before_using_new_york() {
    for (suffix, expected) in [
        (" UTC", "2024-01-03T10:00:00Z"),
        ("+02:00", "2024-01-03T08:00:00Z"),
        ("", "2024-01-03T15:00:00Z"),
    ] {
        let trade = format!("{}{suffix}\n", sample("cryptsy-buy.csv").trim_end());
        let rows = read(Source::Cryptsy, &trade).unwrap();
        assert_eq!(rows[0].data["occurred_at"], expected);
    }
}

#[test]
fn native_clocks_preserve_instants_and_reject_ambiguous_wall_times() {
    let order = sample("sfox-buy.csv");
    for (offset, expected) in [
        ("+0000", "2024-01-03T01:44:00Z"),
        ("+0230", "2024-01-02T23:14:00Z"),
        ("-0800", "2024-01-03T09:44:00Z"),
    ] {
        assert_eq!(
            read(Source::Sfox, &order.replace("+0000", offset)).unwrap()[0].data["occurred_at"],
            expected
        );
    }
    assert!(read(Source::Sfox, &order.replace("+0000", "+0060")).is_err());
    let white = sample("whitebit-deposit.csv");
    assert_eq!(
        read(Source::WhiteBit, white).unwrap()[0].data["occurred_at"],
        "2024-01-03T10:01:00Z"
    );
    let easy = |stamp: &str| {
        read(
            Source::EasyCrypto,
            &sample("easycrypto-buy.csv").replace("2024-01-03", stamp),
        )
    };
    for (stamp, expected) in [
        ("2024-01-03 12:00:00", "2024-01-02T23:00:00Z"),
        ("2024-07-03T12:00:00", "2024-07-03T00:00:00Z"),
        ("2024-01-03T12:00:00+01:00", "2024-01-03T11:00:00Z"),
    ] {
        assert_eq!(easy(stamp).unwrap()[0].data["occurred_at"], expected);
    }
    assert!(easy("2024-04-07 02:30:00").is_err());
    assert!(easy("2024-09-29 02:30:00").is_err());
}

#[test]
fn formatted_amounts_require_matching_units_and_unambiguous_grouping() {
    let paxful = sample("paxful-buy.csv");
    let aud = paxful.replace('€', "A$").replace("EUR", "AUD");
    assert!(read(Source::Paxful, &aud).is_ok());
    assert!(read(Source::Paxful, &aud.replace("AUD", "USD")).is_err());
    let kinesis = "DateTime,Transactions_ID,Currency_Pair,Transaction_Type,Amount,Amount_Currency,Trade_Price_Currency,Total,Fee,Fee_Currency,Trade_Price\n2024-01-03,a,BTC/EUR,buy,\"1,000.00\",BTC,EUR,\"2,000,000.00\",\"1,000.00\",EUR,\"2,000.00\"";
    let rows = read(Source::Kinesis, kinesis).unwrap();
    assert_eq!(rows[0].data["amount"], "1000.00");
    assert!(read(Source::Kinesis, &kinesis.replace("2,000.00", "3,000.00")).is_err());
    for bad in ["0,01", "1,234", "2,00,000.00"] {
        assert!(read(Source::Paxful, &paxful.replace("20,000.00", bad)).is_err());
    }
    let lbank = sample("lbank-deposit.csv");
    assert!(read(Source::LBank, &lbank.replace("1btc", "1.00000000btc")).is_ok());
    for bad in ["1eth", "2btc", "-1btc"] {
        assert!(read(Source::LBank, &lbank.replace("1btc", bad)).is_err());
    }
}

#[test]
fn gemini_output_indices_distinguish_deposits_and_preserve_duplicate_checks() {
    let header = "Date,Time (UTC),Type,Symbol,Specification,Liquidity Indicator,Trade ID,Tx Hash,Deposit Tx Output,BTC Amount BTC\n";
    let row = |output: &str| format!("2024-01-03,10:00:00,Credit,BTC,,,,hash,{output},1\n");
    let pair = |i: &str, j: &str| read(Source::Gemini, &format!("{header}{}{}", row(i), row(j)));
    assert_eq!(pair("0", "1").unwrap().len(), 2);
    assert!(pair("1", "01").is_err());
    assert!(pair("", "").is_err());
    assert!(pair("", "0").is_err());
    assert!(pair("1", "").is_err());
    for invalid in ["-1", "1.5", "bad", "4294967296"] {
        assert!(pair("0", invalid).is_err(), "{invalid}");
    }
    let bare = read(Source::Gemini, &format!("{header}{}", row(""))).unwrap();
    assert_eq!(bare[0].data["pricing_external_ref"], "hash");
}

#[test]
fn fatstx_rejects_negative_incoming_legs() {
    for detail in [",,0,Receive", "USDC,-2,0,Trade Coin"] {
        let csv = format!("burnDate,inSymbol,inAmount,outSymbol,outAmount,xactnFee,xactnType,xactnId\n2024-01-03,STX,1,{detail},example\n");
        assert!(read(Source::FatStx, &csv).is_ok(), "{csv}");
        assert!(read(Source::FatStx, &csv.replace("STX,1,", "STX,-1,")).is_err());
    }
}

#[test]
fn qtrade_rejects_negative_quantities_even_when_the_price_matches() {
    let header = "Creation Date,Type,Market Currency,Base Currency,Trade ID,Market Amount,Base Amount,Base Fee,Price";
    for side in ["buy_limit", "sell_limit"] {
        let parse = |market: &str, base: &str| {
            read(
                Source::QTrade,
                &format!("{header}\n2024-01-03,{side},BTC,EUR,example,{market},{base},1,20000\n"),
            )
        };
        assert!(parse("1", "20000").is_ok());
        assert!(parse("-1", "20000").is_err());
        assert!(parse("1", "-20000").is_err());
    }
}

#[test]
fn poloniex_requires_a_completed_withdrawal_reference() {
    let header = "Date,Currency,Amount,Fee Deducted,Amount - Fee,Address,Status";
    let row = |status: &str| format!("2024-01-03,BTC,1.01,0.01,1,,{status}");
    let parse = |rows: &str| read(Source::Poloniex, &format!("{header}\n{rows}\n"));
    let first = row("Complete:  AbC123 ");
    assert_eq!(
        parse(&first).unwrap()[0].data["pricing_external_ref"],
        "AbC123"
    );
    assert!(parse(&format!("{first}\n{}", row("COMPLETE:AbC123"))).is_err());
    for invalid in [
        "PENDING: AbC123",
        "INCOMPLETE: AbC123",
        "COMPLETE",
        "COMPLETE: ",
        "COMPLETE: -",
        "COMPLETE: no hash",
    ] {
        assert!(parse(&row(invalid)).is_err(), "{invalid}");
    }
}

#[test]
fn nexo_incoming_output_must_agree_with_the_receipt_direction() {
    let parse = |kind: &str, input: &str, output: &str| {
        let csv = format!("Transaction,Type,Input Currency,Input Amount,Output Currency,Output Amount,Fee,Fee Currency,Details,Date / Time (UTC)\nexample,{kind},ETH,{input},ETH,{output},,,approved,2024-01-03");
        read(Source::Nexo, &csv)
    };
    for kind in [
        "Interest",
        "Fixed Term Interest",
        "Airdrop",
        "Bonus",
        "Top Up Crypto",
        "Deposit",
    ] {
        assert!(parse(kind, "1", "1.00").is_ok(), "{kind}");
        assert!(parse(kind, "1", "-1").is_err(), "{kind}");
    }
    for output in ["", "-"] {
        assert!(parse("Interest", "1", output).is_ok());
    }
    assert!(parse("Withdrawal", "-1", "-1").is_ok());
    assert!(parse("Withdrawal", "-1", "-2").is_err());
}

#[test]
fn history_sign_checks_precede_magnitude_conversion() {
    let buy="Date,Transaction ID,Transaction Type,Currency,Amount,Fee,Net Amount,Asset Type,Asset Amount,Status\n2024-01-03 12:00:00 EST,example,Bitcoin Buy,USD,-$20000,$1,-$20001,BTC,-1,COMPLETE\n";
    assert!(read(Source::CashApp, buy).is_err());
    let sale = buy
        .replace("Buy", "Sell")
        .replace("-$20000", "$20000")
        .replace("-$20001", "$19999");
    assert!(read(Source::CashApp, &sale).is_ok());
    let revolut =
        "Symbol,Type,Quantity,Price,Value,Fees,Date\nBTC,Buy,1,€20000,€20000,-€1,2024-01-03\n";
    assert!(read(Source::Revolut, revolut).is_err());
    let deposit="Local time,Time in UTC,Type,Currency,Gross amount,Fee,Net amount,Note\n2024-01-03,2024-01-03,Deposit,BTC,1,0.01,0.99,\n";
    assert!(read(Source::SwissBorg, deposit).is_ok());
    assert!(read(Source::SwissBorg, &deposit.replace("0.99", "-0.99")).is_err());
}

#[test]
fn cashapp_fees_and_coincorner_receipt_totals_preserve_their_signs() {
    let buy="Date,Transaction ID,Transaction Type,Currency,Amount,Fee,Net Amount,Asset Type,Asset Amount,Status\n2024-01-03 12:00:00 EST,example,Bitcoin Buy,USD,-$20000,$1,-$20001,BTC,1,COMPLETE\n";
    let sell = buy
        .replace("Buy", "Sell")
        .replace("-$20000", "$20000")
        .replace("-$20001", "$19999")
        .replace("BTC,1", "BTC,-1");
    for row in [buy, &sell] {
        assert!(read(Source::CashApp, row).is_ok());
        for fee in ["-$1", "$-1", "-1"] {
            assert!(read(Source::CashApp, &row.replace("$1,", &format!("{fee},"))).is_err());
        }
    }
    let receipt="Date & Time,Type,Tx ID,Gross,Gross Currency,Fee,Fee Currency,Net,Net Currency,Balance Currency\n2024-01-03,Receive,example,1,BTC,0.01,BTC,0.99,BTC,BTC";
    assert!(read(Source::CoinCorner, receipt).is_ok());
    assert!(read(Source::CoinCorner, &receipt.replace("0.99", "-0.99")).is_err());
}

#[test]
fn explicit_ids_are_unique_per_account_and_stable_in_partial_exports() {
    let header =
        "Filled Time,Order ID,Symbol,Side,Filled Amount,Filled Volume,Fee,Fee Currency,Tax";
    let first = "2024-01-03 12:00:00,A,BTC-EUR,SELL,1,2000,0.01,EUR,0";
    let second = "2024-01-03 12:01:00,B,BTC-EUR,SELL,2,4000,0.02,EUR,0";
    let parse = |rows: &str| read(Source::KuCoin, &format!("{header}\n{rows}\n"));
    let both = parse(&format!("{first}\n{second}")).unwrap();
    assert_eq!(both[1].data["txid"], parse(second).unwrap()[0].data["txid"]);
    assert_ne!(both[0].data["txid"], both[1].data["txid"]);
    let repeated = second.replace(",B,", ",A,");
    assert!(parse(&format!("{first}\n{repeated}")).is_err());
}

#[test]
fn every_signature_has_a_working_example() {
    let mut missing = signatures().collect::<Vec<_>>();
    for sample in history_samples::SAMPLES {
        let expected = sample.filename;
        let export = sample.csv;
        let source = by_name(&format!("history_{}", sample.source)).unwrap();
        let names = csv::rows(export).unwrap()[0]
            .headers
            .iter()
            .map(|name| river::column(name))
            .collect::<BTreeSet<_>>();
        let sig = signatures()
            .filter(|(_, cols)| cols.iter().all(|&c| names.contains(c)))
            .filter(|(format, _)| accepts(*format, &names))
            .collect::<Vec<_>>();
        assert_eq!(sig.len(), 1, "{expected} {sig:?}");
        assert_eq!(sig[0].0, Format::History(source));
        missing.retain(|s| *s != sig[0]);
        let mut table = vec![];
        super::super::platform_csv::visit_inbox(export, Some(','), |row| {
            table.push(row);
            Ok(())
        })
        .unwrap();
        prepare(source, std::path::Path::new(sample.filename), &mut table).unwrap();
        let (_, input) = super::super::platform_csv::table(table).unwrap();
        let target = tax_platform::Target {
            scope: assets::Scope::Crypto,
            wallet: "Test",
        };
        let (rows, _) = parse(source, input, Some(target), &Clock::default())
            .unwrap_or_else(|e| panic!("{expected} {e:?}"));
        assert_eq!(rows.len(), 1, "{expected}");
        let page = super::super::evidence::preview::show(
            export.as_bytes(),
            &json!({"format":Format::History(source).name(),"name":expected}),
            &(
                rows[0].data["raw_json"].as_str().unwrap().to_owned(),
                String::new(),
                String::new(),
            ),
            &Json::Null,
            None,
        )
        .unwrap_or_else(|e| panic!("{expected} {e:?}"));
        assert_eq!(page["matched"], 1, "{expected}");
        assert_eq!(rows[0].data["kind"], sample.kind, "{expected}");
        assert_eq!(rows[0].data["asset"], sample.asset, "{expected}");
    }
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn local_history_times_preserve_offsets_for_source_matching_and_reject_dst_conflicts() {
    let export = |stamp: &str| {
        format!("time,status,address,amount,fee,txid\n{stamp},OUT,example,-1 BTC,0.001 BTC,hash\n")
    };
    let parse_at = |stamp: &str, name: &str| {
        parse(
            Source::Volt,
            csv::rows(&export(stamp)).unwrap(),
            Some(tax_platform::Target {
                scope: assets::Scope::Crypto,
                wallet: "Test",
            }),
            &Clock::new(Some(name)),
        )
        .map(|(rows, _)| rows[0].data.clone())
    };
    for stamp in ["2024-03-31 02:30:00", "2024-10-27 02:30:00"] {
        assert_eq!(parse_at(stamp, "Europe/Vienna").unwrap_err().code, ZONE);
        assert!(parse_at(stamp, "UTC").is_ok());
    }
    assert_eq!(
        parse_at("2024-02-31 10:00:00", "Unknown/Zone")
            .unwrap_err()
            .code,
        "validation"
    );
    for stamp in [
        "2024-07-03",
        "2024-07-03 12:00:00 UTC",
        "2024-07-03T10:00:00Z",
        "2024-07-03T12:00:00+02:00",
    ] {
        assert!(parse_at(stamp, "Unknown/Zone").is_ok(), "{stamp}");
    }
    let stamp = "2024-07-03 12:00:00";
    let row = parse_at(stamp, "Europe/Vienna").unwrap();
    let facts: Json = serde_json::from_str(row["raw_json"].as_str().unwrap()).unwrap();
    assert_eq!(facts[OFFSET], 7200);
    let lines = export(stamp)
        .lines()
        .map(|line| line.split(',').map(str::to_owned).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    assert!(same_event(Source::Volt, &lines[0], &lines[1], &facts));
    let mut different = lines[1].clone();
    different[0] = "2024-07-03 10:00:00".to_owned();
    assert!(!same_event(Source::Volt, &lines[0], &different, &facts));
}

#[test]
fn swap_references_and_leg_ids_follow_the_account_across_reordered_exports() {
    let header = "Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp";
    let row = |venue: &str| format!("Trade,1,ETH,2000,USDC,0.01,BNB,{venue},2024-01-03T10:00:00Z");
    let ids = |a, b| {
        let file = format!("{header}\n{}\n{}\n", row(a), row(b));
        let rows = read(Source::BittyTax, &file).unwrap();
        assert_eq!(rows.len(), 6);
        rows.as_chunks::<3>()
            .0
            .iter()
            .map(|legs| {
                let key = &legs[0].data["swap_ref"];
                assert!(key.is_string());
                assert_eq!(key, &legs[1].data["swap_ref"]);
                let mut ids = vec![key.clone()];
                ids.extend(legs.iter().map(|leg| leg.data["txid"].clone()));
                ids
            })
            .collect::<Vec<_>>()
    };
    let forward = ids("A", "B");
    let reverse = ids("B", "A");
    assert_eq!(forward[0], reverse[1]);
    assert_eq!(forward[1], reverse[0]);
    assert!(forward[0]
        .iter()
        .all(|id| id.is_string() && !forward[1].contains(id)));
}

#[test]
fn blockchair_scopes_batch_references_only_to_the_reported_account() {
    let header = "Tx number,Effect,Ticker,Amount fiat (USD),Asset rate (USD),Date,Transaction hash,Affected address/xpub";
    let parse = |rows: &str| read(Source::Blockchair, &format!("{header}\n{rows}\n"));
    let first = "1,1,BTC,20000,20000,2024-01-03,batch,private-A";
    let second = first.replace("private-A", "private-B");
    let both = parse(&format!("{first}\n{second}")).unwrap();
    assert_eq!(both.len(), 2);
    assert_ne!(both[0].data["txid"], both[1].data["txid"]);
    for (row, single) in both.iter().zip([first, second.as_str()]) {
        assert_eq!(row.data["txid"], parse(single).unwrap()[0].data["txid"]);
        assert_eq!(row.data["counterparty"], "Blockchair");
        assert!(!row.data.to_string().contains("private-"));
    }
    let facts: Json = serde_json::from_str(both[0].data["raw_json"].as_str().unwrap()).unwrap();
    let cells = |s: &str| s.split(',').map(str::to_owned).collect::<Vec<_>>();
    let matches = |s| same_event(Source::Blockchair, &cells(header), &cells(s), &facts);
    assert!(matches(first));
    assert!(!matches(&second));
    assert!(parse(&format!("{first}\n{first}")).is_err());
    assert!(parse(&first.replace("private-A", " ")).is_err());
}

#[test]
fn helium_batch_rewards_keep_private_payees_distinct() {
    let header = "block,date,type,transaction_hash,hnt_amount,hnt_fee,usd_oracle_price,payer,payee";
    let parse = |rows: &str| read(Source::Helium, &format!("{header}\n{rows}\n"));
    let first = "1,2024-01-03,rewards_v1,batch,1,0,2,,private-A";
    let second = first.replace("private-A", "private-B");
    let both = parse(&format!("{first}\n{second}")).unwrap();
    assert_ne!(both[0].data["txid"], both[1].data["txid"]);
    for (row, single) in both.iter().zip([first, second.as_str()]) {
        assert_eq!(row.data["txid"], parse(single).unwrap()[0].data["txid"]);
        assert_eq!(row.data["counterparty"], "Helium");
        assert!(!row.data.to_string().contains("private-"));
    }
    let facts: Json = serde_json::from_str(both[0].data["raw_json"].as_str().unwrap()).unwrap();
    let cells = |s: &str| s.split(',').map(str::to_owned).collect::<Vec<_>>();
    assert!(same_event(
        Source::Helium,
        &cells(header),
        &cells(first),
        &facts
    ));
    assert!(!same_event(
        Source::Helium,
        &cells(header),
        &cells(&second),
        &facts
    ));
    assert!(parse(&format!("{first}\n{first}")).is_err());
    let blank = first.replace("private-A", "");
    assert!(parse(&blank).is_ok());
    assert!(parse(&format!("{blank}\n{first}")).is_err());
    assert!(parse(&format!("{first}\n{blank}")).is_err());
}

#[test]
fn staketax_batch_references_are_scoped_to_the_reporting_address() {
    let header = "timestamp,tx_type,received_amount,received_currency,sent_amount,sent_currency,fee,fee_currency,exchange,wallet_address,txid";
    let parse = |rows: &str| read(Source::StakeTax, &format!("{header}\n{rows}\n"));
    let first = "2024-01-03,TRANSFER,1,ATOM,,,,,Wallet,private-A,batch";
    let second = first.replace("private-A", "private-B");
    let both = parse(&format!("{first}\n{second}")).unwrap();
    assert_eq!(both.len(), 2);
    assert_ne!(both[0].data["txid"], both[1].data["txid"]);
    for row in &both {
        assert_eq!(row.data["counterparty"], "StakeTax");
        assert!(!row.data.to_string().contains("private-"));
    }
    assert!(parse(&format!("{first}\n{first}")).is_err());
    assert!(parse(&first.replace("private-A", "")).is_err());
}

#[test]
fn cointracker_references_belong_to_the_wallet_on_the_reported_side() {
    let header = "Date,Type,Transaction ID,Received Quantity,Received Currency,Sent Quantity,Sent Currency,Fee Amount,Fee Currency,Received Wallet,Sent Wallet";
    for row in [
        "2024-01-03,RECEIVE,batch,1,BTC,,,,,private-A,",
        "2024-01-03,SEND,batch,,,1,BTC,,,,private-A",
        "2024-01-03,TRADE,batch,1,BTC,20000,EUR,,,private-A,private-A",
    ] {
        let parse = |rows: &str| read(Source::CoinTracker, &format!("{header}\n{rows}\n"));
        let other = row.replace("private-A", "private-B");
        let both = parse(&format!("{row}\n{other}")).unwrap();
        assert_eq!(both.len(), 2);
        assert_ne!(both[0].data["txid"], both[1].data["txid"]);
        assert_eq!(both[0].data["counterparty"], "CoinTracker");
        assert!(!both[0].data.to_string().contains("private-A"));
        assert!(parse(&format!("{row}\n{row}")).is_err());
        assert!(parse(&row.replace("private-A", "")).is_err());
    }
    let ambiguous = "2024-01-03,TRADE,ref,1,BTC,20000,EUR,,,A,B";
    assert!(read(Source::CoinTracker, &format!("{header}\n{ambiguous}\n")).is_err());
}

#[test]
fn reported_wallets_scope_history_without_exposing_their_names() {
    let standard = "Date,Type,Sending Wallet,Receiving Wallet,Sent Amount,Sent Currency,Received Amount,Received Currency,Fee Amount,Fee Currency\n2024-01-03,trade,private-A,private-A,2000,USDC,1,ETH,0.01,BNB\n";
    let bulk = "Date (UTC),Type,From Wallet ID,To Wallet ID,From Amount,From Currency,To Amount,To Currency,Fee Amount,Fee Currency,Deleted\n2024-01-03,trade,private-A,private-A,2000,USDC,1,ETH,0.01,BNB,false\n";
    let coinomi = "AccountName,Value,Symbol,Fees,InternalTransfer,TransactionID,Time(ISO8601-UTC)\nprivate-A,-1.01,BTC,0.01,false,ref,2024-01-03T10:00:00Z\n";
    for (source, csv) in [
        (Source::Koinly, standard),
        (Source::Koinly, bulk),
        (Source::Coinomi, coinomi),
    ] {
        let first = read(source, csv).unwrap();
        let second = read(source, &csv.replace("private-A", "private-B")).unwrap();
        assert_eq!(first.len(), if source == Source::Koinly { 3 } else { 1 });
        for (a, b) in first.iter().zip(&second) {
            assert_ne!(a.data["txid"], b.data["txid"]);
            assert!(!a.data.to_string().contains("private-A"));
            assert_eq!(a.data["counterparty"], source.label());
        }
        assert!(read(source, &csv.replace("private-A", "")).is_err());
        if source == Source::Koinly {
            assert!(read(source, &csv.replacen("private-A", "private-B", 1)).is_err());
        }
    }
}

#[test]
fn exact_amounts_and_conflicting_rows() {
    let parse = |row: &str| {
        read(Source::BittyTax,&format!("Type,Buy Quantity,Buy Asset,Sell Quantity,Sell Asset,Fee Quantity,Fee Asset,Wallet,Timestamp\n{row},Wallet,2024-01-03T10:00:00Z\n"))
    };
    let rows = parse("Staking-Reward,0.00000000001,ETH,,,,").unwrap();
    let excel = parse("Staking-Reward,1E-11,ETH,,,,").unwrap();
    assert_eq!(rows[0].data, excel[0].data);
    assert_eq!(rows.len(), 1);
    for row in [
        "Deposit,9.999999999999999E-12,ETH,,,,",
        "Deposit,0.000000000001,BTC,,,,",
        "Deposit,0.000000000001,ETH,,,,",
        "Deposit,-1,BTC,,,,",
        "Trade,1,BTC,,,,",
        "Trade,1,BTC,15,EUR,1,",
        "Trade,1,BTC,15,EUR,-1,EUR",
        "Withdrawal,1,BTC,,,,",
        "Loan,1,BTC,,,,",
        "Margin-Gain,1,BTC,,,,",
        "Trade,1,BTC,2,BTC,,",
    ] {
        assert!(parse(row).is_err(), "{row}");
    }
}

#[test]
fn fees_are_charged_once_and_untrusted_fields_stay_out_of_evidence() {
    let coinomi="AccountName,Value,Symbol,Fees,InternalTransfer,TransactionID,Time(ISO8601-UTC),_kassiber_file_row\nprivate,-1.01,BTC,0.01,false,ref,2024-01-03T11:00:00+01:00,forged\n";
    let rows = read(Source::Coinomi, coinomi).unwrap();
    let data = &rows[0].data;
    assert_eq!(data["amount"], "1.00");
    assert_eq!(data["fee"], "0.01");
    assert_eq!(data["occurred_at"], "2024-01-03T10:00:00Z");
    assert!(!data.to_string().contains("private"));
    assert!(!data.to_string().contains("forged"));
    let bad = coinomi.replace("-1.01", "-0.01");
    assert!(read(Source::Coinomi, &bad).is_err());
    let sale="date_time_utc,transaction_type,asset,quantity_transacted,counter_asset,counter_amount,fee_asset,fee_amount,transaction_id,transaction_hash\n2024-01-03,SELL,EUR,20000,BTC,1.001,BTC,0.001,id,\n";
    let rows = read(Source::Blockchain, sale).unwrap();
    assert_eq!(rows[0].data["kind"], "sell");
    assert_eq!(rows[0].data["amount"], "1.000");
    assert_eq!(rows[0].data["fee"], "0.001");
}

#[test]
fn inclusive_totals_ignore_spot_prices_and_require_consistent_charges() {
    let text="ID,Timestamp,Transaction Type,Asset,Quantity Transacted,Price Currency,Price at Transaction,Subtotal,Total (inclusive of fees and/or spread),Fees and/or Spread,Notes\nexample,2024-01-03 02:00:00 UTC,Buy,BTC,1,EUR,€123,€20000,€20001,€1,private-note\n";
    let rows = read(Source::Coinbase, text).unwrap();
    assert_eq!(rows[0].data["fiat_value"], "20001");
    assert_eq!(rows[0].data["fiat_rate"], Json::Null);
    for bad in [
        text.replace("€20001", "€19999"),
        text.replace("€20001", "€25000"),
        text.replace("€20001", "$20001"),
        text.replace(",1,EUR", ",-1,EUR"),
        format!("{text}{}\n", text.lines().nth(1).unwrap()),
    ] {
        assert!(read(Source::Coinbase, &bad).is_err());
    }
}

#[test]
fn legacy_trezor_totals_must_agree_with_the_direction_before_fee_calculation() {
    let csv = include_str!("../../../../../docs/exchanges/samples/trezor/history_BTC.csv");
    let parse = |kind: &str, total: &str| {
        let mut table = Vec::new();
        super::super::platform_csv::visit_inbox(csv, Some(','), |row| {
            table.push(row);
            Ok(())
        })
        .unwrap();
        table[1][4] = kind.into();
        table[1][6] = total.into();
        prepare(
            Source::Trezor,
            std::path::Path::new("history_BTC.csv"),
            &mut table,
        )
        .unwrap();
        let (_, rows) = super::super::platform_csv::table(table).unwrap();
        let target = tax_platform::Target {
            scope: assets::Scope::Crypto,
            wallet: "Test",
        };
        parse(Source::Trezor, rows, Some(target), &Clock::default()).map(|(rows, _)| rows)
    };
    let incoming = parse("IN", "1").unwrap();
    assert_eq!(incoming[0].data["direction"], "inbound");
    let outgoing = parse("OUT", "-1.001").unwrap();
    assert_eq!(outgoing[0].data["direction"], "outbound");
    assert_eq!(outgoing[0].data["fee"], "0.001");
    assert!(parse("IN", "-1").is_err());
    assert!(parse("OUT", "1.001").is_err());
}

#[test]
fn ambiguous_filenames_and_colliding_context_are_never_authority() {
    for (source, file, head, body) in [
        (
            Source::Trezor,
            "history.csv",
            "Date,Time",
            "2024-01-03,10:00:00",
        ),
        (Source::Electrum, "wallet_mBTC.csv", "value", "1"),
        (
            Source::Electrum,
            "wallet_BTC.csv",
            "value,Export Context",
            "1,ETH",
        ),
        (Source::Subscan, "wallet.csv", "From,To", "a,b"),
        (
            Source::ChangeTip,
            "changetip_user=alice.csv",
            "From,To",
            "alice,alice",
        ),
        (
            Source::ChangeTip,
            "changetip_user=alice.csv",
            "From,To",
            "alice2,bob",
        ),
        (
            Source::Deribit,
            "transaction_log-123-GBP-rewards.csv",
            "change",
            "1",
        ),
    ] {
        let mut table = vec![head, body]
            .into_iter()
            .map(|line| line.split(',').map(str::to_owned).collect())
            .collect::<Vec<_>>();
        assert!(prepare(source, std::path::Path::new(file), &mut table).is_err());
    }
}

#[test]
fn every_history_refuses_unsettled_rows_even_with_all_required_columns() {
    for sample in history_samples::SAMPLES {
        let expected = sample.filename;
        let export = sample.csv;
        let source = by_name(&format!("history_{}", sample.source)).unwrap();
        let mut table = vec![];
        super::super::platform_csv::visit_inbox(export, Some(','), |row| {
            table.push(row);
            Ok(())
        })
        .unwrap();
        prepare(source, std::path::Path::new(sample.filename), &mut table).unwrap();
        let check = |data| {
            let (_, rows) = super::super::platform_csv::table(data).unwrap();
            parse(
                source,
                rows,
                Some(tax_platform::Target {
                    scope: assets::Scope::Crypto,
                    wallet: "Test",
                }),
                &Clock::default(),
            )
        };
        assert!(check(table.clone()).is_ok(), "{expected}");
        for (i, key) in table[0].iter().enumerate() {
            // Gate.io calls the asset ticker "Type". Its action is in action_desc.
            if source == Source::GateIo && river::column(key) == "type" {
                continue;
            }
            if matches!(
                river::column(key).as_str(),
                "action_desc"
                    | "tx type"
                    | "ordertype"
                    | "status"
                    | "state"
                    | "final status"
                    | "confirmed"
                    | "success"
                    | "type"
                    | "transaction type"
                    | "side"
                    | "transaction kind"
                    | "tx_type"
                    | "txtype"
                    | "activity type"
                    | "action"
                    | "order type"
                    | "transfer_type"
                    | "transaction_type"
            ) {
                let mut bad = table.clone();
                bad[1][i] = "CANCELLED".to_owned();
                assert!(check(bad).is_err(), "{expected} {key}");
            }
        }
        for (key, value) in [
            ("Transaction Status", "PENDING"),
            ("Order_Status", "reversed"),
            ("Is-canceled", "1"),
        ] {
            let mut bad = table.clone();
            bad[0].push(key.into());
            bad[1].push(value.into());
            assert!(check(bad).is_err(), "{expected} {key}");
        }
    }
}

#[test]
fn kucoin_order_summaries_are_unique_but_one_order_can_have_several_fills() {
    let summary = include_str!("../../../../../docs/exchanges/samples/kucoin/kucoin-sell.csv");
    let row = summary.lines().nth(1).unwrap();
    let append = |next: &str| read(Source::KuCoin, &format!("{}\n{next}\n", summary.trim_end()));
    assert!(append(row).is_err());
    assert!(append(&row.replace(",20000,", ",21000,")).is_err());
    assert!(append(&row.replace(",example,", ",,")).is_err());
    let rows = append(&row.replace(",example,", ",other,")).unwrap();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].data["txid"], rows[1].data["txid"]);
    let updated = read(Source::KuCoin, &summary.replace(",20000,", ",21000,")).unwrap();
    assert_eq!(rows[0].data["txid"], updated[0].data["txid"]);
    assert_eq!(rows[0].data["pricing_external_ref"], "example");

    let fills = "tradeCreatedAt,orderId,symbol,side,price,size,funds,fee,liquidity,feeCurrency,orderType,id\n\
        2024-01-03,example,BTC-EUR,buy,20000,1,20000,1,taker,EUR,market,first\n\
        2024-01-03,example,BTC-EUR,buy,20000,1,20000,1,taker,EUR,market,second\n";
    assert_eq!(read(Source::KuCoin, fills).unwrap().len(), 2);
    assert!(read(Source::KuCoin, &fills.replace("second", "first")).is_err());
}

#[test]
fn contradictory_trade_evidence_and_rounding_limits() {
    let kucoin = |price: &str, funds: &str, unit: &str| {
        read(Source::KuCoin, &format!("tradeCreatedAt,orderId,symbol,side,price,size,funds,fee,liquidity,feeCurrency,orderType\n2024-01-03,example,BTC-{unit},buy,{price},1,{funds},0,taker,{unit},market"))
    };
    for (price, funds, unit) in [
        ("20000", "2", "EUR"),
        ("-2", "2", "EUR"),
        ("", "2", "EUR"),
        ("0", "0.001", "EUR"),
        ("0.005", "0.001", "EUR"),
        ("20000", "20000.011", "EUR"),
        ("0.002", "0.0021", "ETH"),
    ] {
        assert!(kucoin(price, funds, unit).is_err(), "{price} {funds}");
    }
    assert!(kucoin("20000.008", "20000", "EUR").is_ok());
    let sale = "trade id,product,side,created at,size,size unit,price,fee,total,price/fee/total unit\nid,BTC-EUR,SELL,2024-01-03,0.5,BTC,20000,2,9998,EUR";
    assert!(read(Source::CoinbasePro, sale).is_ok());
    assert!(read(Source::CoinbasePro, &sale.replace("9998", "10002")).is_err());
}

#[test]
fn gross_receipts_and_wallet_network_fees_have_different_owners() {
    for (source, csv, expected_amount) in [
        (Source::SwissBorg, "Local time,Time in UTC,Type,Currency,Gross amount,Fee,Net amount,Note\n2024-01-03,2024-01-03,Deposit,BTC,1,0.01,0.99,", "0.99"),
        (Source::CoinCorner, "Date & Time,Type,Tx ID,Gross,Gross Currency,Fee,Fee Currency,Net,Net Currency,Balance Currency\n2024-01-03,Receive,example,1,BTC,0.01,BTC,0.99,BTC,BTC", "0.99"),
        (Source::Okx, "Time,Type,Amount,Before Balance,After Balance,Fee,Symbol\n2024-01-03,Deposit,1,0,0.99,0.01,BTC", "0.99"),
        (Source::FatStx, "burnDate,inSymbol,inAmount,outSymbol,outAmount,xactnFee,xactnType,xactnId\n2024-01-03,STX,1,,,0.01,Receive,example", "1"),
        (Source::Coinomi, "AccountName,Value,Symbol,Fees,InternalTransfer,TransactionID,Time(ISO8601-UTC)\nWallet,1,BTC,0.01,false,example,2024-01-03T10:00:00Z", "1"),
        (Source::TrezorSuite, "Timestamp,Type,Transaction ID,Fee,Fee unit,Amount,Amount unit,Other\n1704240000,RECV,example,0.01,BTC,1,BTC,", "1"),
        (Source::Volt, "time,status,address,amount,fee,txid\n2024-01-03T10:00:00Z,received,example,1 BTC,0.01 BTC,hash", "1"),
    ] {
        let rows = read(source, csv).unwrap();
        assert_eq!(rows[0].data["amount"], expected_amount, "{source:?}");
        assert_eq!(rows[0].data["fee"], "0", "{source:?}");
        if expected_amount == "0.99" {
            assert!(read(source, &csv.replace("0.99","500")).is_err());
        }
    }
}

#[test]
fn deribit_change_is_the_net_balance_movement() {
    let export = "ID,UserSeq,Date,Instrument,Type,Cash Flow,Funding,Fee Charged,Change,Equity,Export Context\nexample,1,2024-01-03,,deposit,1,0,0.01,0.99,0.99,BTC";
    let rows = read(Source::Deribit, export).unwrap();
    assert_eq!(rows[0].data["amount"], "0.99");
    assert_eq!(rows[0].data["fee"], "0");
    assert!(read(Source::Deribit, &export.replace("deposit,1", "deposit,2")).is_err());
    let sale = export
        .replace("deposit,1", "withdrawal,-1")
        .replace("0.01,0.99", "0.01,-1.01");
    let rows = read(Source::Deribit, &sale).unwrap();
    assert_eq!(rows[0].data["amount"], "1.00");
    assert_eq!(rows[0].data["fee"], "0.01");
}

#[test]
fn independent_evidence_must_match() {
    for (source, csv, from, to) in [
        (Source::Okx,"Time,Type,Amount,Before Balance,After Balance,Fee,Symbol\n2024-01-03,Withdrawal,1,10,8.9,0.1,BTC","8.9","9"),
        (Source::DefiTaxes,"timestamp,chain,transaction hash,classification,source is me,destination is me,amount transfered,token symbol,token ID,tax treatment\n1704240000,ethereum,example,receive,False,True,1,ETH,,transfer","receive","send"),
        (Source::Nexo,"Transaction,Type,Input Currency,Input Amount,Output Currency,Output Amount,Fee,Fee Currency,Details,Date / Time (UTC)\nexample,Interest,ETH,1,ETH,1,,,approved / interest,2024-01-03","approved","processing"),
        (Source::CashApp,"Date,Transaction ID,Transaction Type,Currency,Amount,Fee,Net Amount,Asset Type,Asset Amount,Status,Asset Price\n2024-01-03 12:00:00 EST,example,Bitcoin Buy,USD,-$2,$1,-$3,BTC,1,COMPLETE,$2","COMPLETE,$2","COMPLETE,$20000"),
        (Source::Poloniex,"Date,Market,Category,Type,Amount,Total,Order Number,Base Total Less Fee,Quote Total Less Fee,Fee Currency,Fee Total\n2024-01-03,BTC/EUR,Exchange,Buy,1,20000,example,1,19999,EUR,1","19999","5"),
        (Source::QTrade,"Creation Date,Type,Market Currency,Base Currency,Trade ID,Market Amount,Base Amount,Base Fee,Price\n2024-01-03,sell_limit,BTC,EUR,example,1,20000,1,20000",",1,20000,1,",",1,2,1,"),
    ] {
        assert!(read(source, csv).is_ok(), "{source:?}");
        assert!(read(source, &csv.replace(from,to)).is_err(), "{source:?}");
    }
}

#[test]
fn context_reports_require_their_filename_but_named_columns_do_not() {
    for source in [
        Source::Electrum,
        Source::Trezor,
        Source::Aptoscan,
        Source::Subscan,
        Source::ChangeTip,
        Source::Deribit,
    ] {
        let mut table = vec![vec!["from".to_owned(), "to".to_owned()]];
        assert_eq!(
            prepare(source, std::path::Path::new(""), &mut table),
            Err("asset"),
            "{source:?}"
        );
    }
    let mut table = vec![["#", "", "time", "amount", "available"]
        .map(str::to_owned)
        .to_vec()];
    assert_eq!(
        prepare(Source::Wirex, std::path::Path::new(""), &mut table),
        Ok(true)
    );
    assert_eq!(table[0][1], "transfer direction");
}

#[test]
fn explicit_zerion_and_circle_quantities_cannot_reverse_direction() {
    let income = include_str!("../../../../../docs/exchanges/samples/zerion/zerion-income.csv");
    let switch = include_str!("../../../../../docs/exchanges/samples/circle/circle-buy.csv");
    let trade = income.replace(
        "receive,Confirmed,Income,1,ETH,,",
        "trade,Confirmed,Trade,1,ETH,20000,EUR",
    );
    let fork = switch.replace("switch_currency,a,b,20000,EUR,", "fork,a,b,,,");
    for (source, csv, amount) in [
        (Source::Zerion, income, "1,ETH"),
        (Source::Zerion, trade.as_str(), "1,ETH"),
        (Source::Zerion, trade.as_str(), "20000,EUR"),
        (Source::Circle, switch, "1,BTC"),
        (Source::Circle, switch, "20000,EUR"),
        (Source::Circle, fork.as_str(), "1,BTC"),
    ] {
        assert_eq!(read(source, csv).unwrap().len(), 1);
        let invalid = csv.replace(amount, &format!("-{amount}"));
        let error = read(source, &invalid).unwrap_err();
        assert!(error.message.contains(AMOUNT), "{error:?}");
    }
}

#[test]
fn bnktothefuture_requires_an_empty_or_zero_outflow() {
    let sample = include_str!(
        "../../../../../docs/exchanges/samples/bnktothefuture/bnktothefuture-income.csv"
    );
    for kind in ["Reward", "Deposit"] {
        let row = sample.trim_end().replace("Reward", kind);
        let parse = |out: &str| read(Source::BnkToTheFuture, &format!("{row}{out}\n"));
        let expected = parse("").unwrap();
        assert_eq!(expected.len(), 1);
        for out in ["0", "0.00", "0.00000000", "-0.00", "0E-11"] {
            assert_eq!(parse(out).unwrap()[0].data, expected[0].data);
        }
        for out in ["0.00000000001", "-1", "bad", "+"] {
            let error = parse(out).unwrap_err();
            assert!(error.message.contains(AMOUNT), "{error:?}");
        }
    }
}

#[test]
fn uphold_movements_compare_exact_quantities_across_decimal_scales() {
    let parse = |destination: &str, origin: &str, kind: &str| {
        read(Source::Uphold, &format!(
            "Date,Destination Amount,Destination Currency,Fee Amount,Fee Currency,Id,Origin Amount,Origin Currency,Status,Type\n2024-01-03,{destination},BTC,,,example,{origin},BTC,completed,{kind}\n"
        ))
    };
    for (label, kind) in [("in", "deposit"), ("out", "withdrawal")] {
        let rows = parse("1.0", "1", label).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].data["kind"], kind);
        assert!(parse("1", "1.00000000001", label).is_err());
    }
}

#[test]
fn cryptocom_requires_payment_evidence_independent_of_native_valuation() {
    let parse = |legs: &str, action: &str| {
        read(Source::CryptoCom, &format!(
            "Timestamp (UTC),Currency,Amount,To Currency,To Amount,Native Currency,Native Amount,Transaction Kind\n2024-01-03,{legs},EUR,18500,{action}\n"
        ))
    };
    for action in [
        "crypto_purchase",
        "viban_purchase",
        "recurring_buy_order",
        "trading.crypto_purchase.google_pay",
    ] {
        for legs in [
            "BTC,1,,",
            "USD,20000,BTC,1",
            "BTC,-1,USD,20000",
            "USD,-20000,,",
        ] {
            assert!(parse(legs, action).is_err(), "{action} {legs}");
        }
        let rows = parse("USD,-20000,BTC,1", action).unwrap();
        assert_eq!(rows[0].data["kind"], "buy");
        assert_eq!(rows[0].data["fiat_currency"], "USD");
        assert_eq!(rows[0].data["fiat_value"], "20000");
    }
    let deposit = parse("BTC,1,,", "crypto_deposit").unwrap();
    assert!(deposit[0].data["fiat_value"].is_null());
}

#[test]
fn binance_us_spot_legs_must_agree_with_the_side() {
    let parse = |action: &str, base: &str, quote: &str| {
        read(Source::BinanceUS, &format!(
            "Time,Category,Operation,Transaction ID,Primary Asset,Realized Amount For Primary Asset,Base Asset,Realized Amount For Base Asset,Quote Asset,Realized Amount For Quote Asset,Fee Asset,Realized Amount For Fee Asset\n2024-01-03,Spot Trading,{action},ref,,,BTC,{base},EUR,{quote},,\n"
        ))
    };
    for (action, base, quote) in [("buy", "1", "-20000"), ("sell", "-1", "20000")] {
        let rows = parse(action, base, quote).unwrap();
        assert_eq!(rows[0].data["kind"], action);
        assert_eq!(rows[0].data["fiat_value"], "20000");
        for (b, q) in [
            ("1", "20000"),
            ("-1", "-20000"),
            ("1", "-20000"),
            ("-1", "20000"),
            ("0", "20000"),
        ] {
            if (b, q) != (base, quote) {
                assert!(parse(action, b, q).is_err(), "{action} {b} {q}");
            }
        }
    }
}
