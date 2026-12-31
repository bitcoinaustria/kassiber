//! Synthetic Signet history. Only public descriptors, transaction bytes
//! and compact test signatures are in this fixture. No wallet secrets.
use super::*;
use kassiber_net::test_support::FakeElectrum;
use kassiber_store::rusqlite::params;
use kassiber_verify::{
    chain::double_sha,
    proof::{hash, hex},
};

const DAY: &str = "2026-12-29";

fn story() -> Value {
    serde_json::from_str(include_str!("history.json")).unwrap()
}

/// One transaction per synthetic block. The test chain, unlike Bitcoin
/// mainnet, is supplied by the test and never carries an approved root.
fn server(story: &Value) -> FakeElectrum {
    let genesis = story["genesis"].as_str().unwrap();
    let mut header: Vec<u8> = (0..genesis.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&genesis[n..n + 2], 16).unwrap())
        .collect();
    let mut headers = vec![genesis.to_owned()];
    let times = [
        1_420_070_400u32,
        1_514_764_800,
        1_609_459_200,
        1_735_689_600,
    ];
    for (n, tx) in story["transactions"].as_array().unwrap().iter().enumerate() {
        let prev = double_sha(&header);
        let mut id = hash(tx["id"].as_str().unwrap()).unwrap();
        id.reverse();
        header[4..36].copy_from_slice(&prev);
        header[36..68].copy_from_slice(&id);
        header[68..72].copy_from_slice(&times[n].to_le_bytes());
        headers.push(hex(&header));
    }
    let mut replies = vec![json!(["Fulcrum", "1.4"]), json!(genesis)];
    for n in (1..headers.len()).rev() {
        replies.push(json!(headers[n]));
        replies.push(json!({"pos":0,"merkle":[]}));
        if n == headers.len() - 1 {
            replies.push(json!({"hex":headers.concat()}));
            replies.push(json!({"hex":""}));
        }
    }
    FakeElectrum::script(
        replies
            .into_iter()
            .enumerate()
            .map(|(i, result)| (1, format!("{}\n", json!({"id":i+1, "result":result}))))
            .collect(),
    )
    .unwrap()
}

fn setup(book: &Sandbox, story: &Value, url: &str) -> String {
    book.sql("INSERT INTO workspaces(id,label,created_at) VALUES('w','Test workspace','2025');
        INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at,journal_input_version,last_processed_input_version)
          VALUES('p','w','Book','GBP','gb','2025',4,4);
        INSERT INTO settings(key,value) VALUES('context_workspace','w'),('context_profile','p');
        INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
          VALUES('a','w','p','treasury','Treasury','asset','2025');
        INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at)
          VALUES('p','network','signet','{}','{}','test','2025')");
    book.with_book(true, |conn| {
        conn.execute(r#"INSERT INTO backends(name,kind,chain,network,url,config_json,created_at,updated_at)
            VALUES('home','electrum','bitcoin','signet',?1,'{"infrastructure_owner":"self"}','2025','2025')"#, [url]).unwrap();
        for (n, label) in ["First wallet", "Retired wallet", "Shared vault"].iter().enumerate() {
            let descriptor = story["descriptors"][n].as_str().unwrap();
            let config = json!({"descriptor":descriptor, "change_descriptor":descriptor.replace("/0/*", "/1/*"),
                "network":"signet", "chain":"bitcoin", "backend":"home", "last_synced_at":"2025", "deprecated":n == 1});
            let id = format!("w{n}");
            conn.execute("INSERT INTO wallets(id,workspace_id,profile_id,account_id,label,kind,config_json,created_at)
                VALUES(?1,'w','p','a',?2,'descriptor',?3,'2025')", params![id,label,config.to_string()]).unwrap();
            conn.execute("INSERT INTO wallet_utxo_refreshes(wallet_id,workspace_id,profile_id,backend_name,backend_kind,chain,network,last_seen_at)
                VALUES(?1,'w','p','home','electrum','bitcoin','signet','2025')", [&id]).unwrap();
        }
        for (n, id) in ["origin","move","to-vault","deposit"].iter().enumerate() {
            let tx = &story["transactions"][n];
            let raw = json!({"raw_hex":tx["raw"], "status":{"block_height":n+1}});
            let amount = 10_300_000_000i64 - 100_000_000 * n as i64;
            let date = format!("{}-01-01T00:00:00Z", [2015,2018,2021,2025][n]);
            let (dir,kind) = if n == 0 {("inbound","deposit")} else {("outbound","withdrawal")};
            conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,raw_json,created_at,kind,review_status,fiat_currency,fiat_rate)
                VALUES(?1,'w','p',?2,?3,'txid',?1,?4,?4,?5,'BTC',?6,0,?7,?4,?8,'completed','EUR',25000)",
                params![id,format!("w{}",n.saturating_sub(1)), tx["id"].as_str().unwrap(),date,dir,amount,raw.to_string(),kind]).unwrap();
        }
    });
    let run = |args: &[&str]| {
        let reply = book.machine(args);
        assert_eq!(reply.code, 0, "{}", reply.text());
        reply.json()["data"].clone()
    };
    let source = run(&[
        "source-funds",
        "sources",
        "create",
        "--type",
        "fiat_purchase",
        "--label",
        "Exchange receipt",
        "--asset",
        "BTC",
        "--amount",
        "0.1",
        "--description",
        "Bitcoin purchase",
    ]);
    run(&[
        "source-funds",
        "links",
        "create",
        "--from-source",
        source["id"].as_str().unwrap(),
        "--to-transaction",
        "deposit",
        "--type",
        "manual_source",
        "--state",
        "reviewed",
        "--confidence",
        "strong",
        "--method",
        "manual",
        "--allocation-amount",
        "0.1",
        "--allocation-policy",
        "explicit",
        "--explanation",
        "Purchased and moved to cold storage",
    ]);
    let saved = run(&[
        "reports",
        "source-funds",
        "--target-transaction",
        "deposit",
        "--reveal-mode",
        "minimal",
        "--omit-section",
        "identifying_details",
        "--save-case",
    ]);
    assert_eq!(
        saved["case"]["status"], "exportable",
        "{}",
        saved["explain_gates"]
    );
    saved["case"]["id"].as_str().unwrap().to_owned()
}

fn options<'a>(case: &'a str, pdf: &'a str) -> [&'a str; 10] {
    [
        "reports",
        "export-source-funds-pdf",
        "--case",
        case,
        "--file",
        pdf,
        "--proof",
        "--wallet-history",
        "--signed-on",
        DAY,
    ]
}

#[test]
fn wallet_history_review_and_invalid_input_stay_local() {
    let mut book = sandbox("empty");
    // The local checks must finish before starting a prover. Supply an inert
    // file so that the availability guard also runs in builds without one.
    let inert = book.path("unused-prover");
    std::fs::write(&inert, []).unwrap();
    book.set("KASSIBER_PROOF_BIN", inert.to_str().unwrap());
    let sample = story();
    let case = setup(&book, &sample, "tcp://127.0.0.1:1");
    let mut desk = Live::start(&book);
    desk.write(
        &json!({"kind":"ui.source_funds.signers", "request_id":"review",
        "args":{"case":case,"expected_scope":report_scope(&book)}}),
    );
    let reply = response(&mut desk);
    let history = &reply["data"]["history"];
    assert_eq!(
        history["wallets"].as_array().map(Vec::len),
        Some(3),
        "{reply}"
    );
    assert_eq!(reply["data"]["wallets"], json!([]));
    assert_eq!(history["unknown"], false);
    assert_eq!(history["stated"], false);
    assert!(!reply.to_string().contains("tpub"));
    // The desktop must be able to reopen the rejected field without echoing
    // the entered signature or discarding a good one from another key.
    let signed = entries(history, &sample);
    desk.write(
        &json!({"kind":"ui.source_funds.export_pdf", "request_id":"invalid",
        "args":{"case":case,"expected_scope":report_scope(&book), "proof":true,
            "wallet_history":true, "signed_on":DAY, "signatures":[signed[1],"w0=wrong"]}}),
    );
    let rejected = response(&mut desk);
    assert_eq!(
        rejected["error"]["code"], "proof_signature_invalid",
        "{rejected}"
    );
    assert_eq!(rejected["error"]["details"]["key_id"], "w0");
    assert!(!rejected.to_string().contains("wrong"));
    assert!(!rejected
        .to_string()
        .contains(signed[1].split_once('=').unwrap().1));
    assert!(!book.path("exports/reports").exists());
    drop(desk);
    let pdf = book.path("unpublished.pdf");
    let args = options(&case, pdf.to_str().unwrap());
    let ask = book.machine(&args).json();
    assert_eq!(ask["error"]["code"], "proof_signature_missing", "{ask}");
    let form = &ask["error"]["details"];
    assert_eq!(form["message"], sample["message"]);
    assert_eq!(form["wallets"], history["wallets"]);
    let bad = book
        .machine(&[&args[..], &["--signature", "w0=wrong"]].concat())
        .json();
    assert_eq!(bad["error"]["code"], "proof_signature_invalid", "{bad}");
    assert_eq!(bad["error"]["details"]["key_id"], "w0");
    assert!(!bad.to_string().contains("w0=wrong"));
    // The row of the saved review may have been corrected in the meantime.
    // Refuse to prove a different deposit (even one with the same amount).
    for edit in [
        "amount=amount+1000",
        "fee=1000",
        "asset='ETH'",
        "direction='inbound'",
        "excluded=1",
        "external_id=lower(hex(zeroblob(32)))",
    ] {
        book.sql(&format!(
            "UPDATE transactions SET {edit} WHERE id='deposit'"
        ));
        let refused = book.machine(&args).json();
        assert_eq!(
            refused["error"]["code"], "source_funds_snapshot_outdated",
            "{edit}: {refused}"
        );
        book.with_book(true, |conn| {
            conn.execute(
                "UPDATE transactions SET amount=10000000000, fee=0, asset='BTC',
                    direction='outbound', excluded=0, external_id=?1 WHERE id='deposit'",
                [sample["transactions"][3]["id"].as_str().unwrap()],
            )
            .unwrap();
        });
    }
    let restored = book.machine(&args).json();
    assert_eq!(restored["error"]["code"], "proof_signature_missing");
    assert!(!pdf.exists());
}

fn entries(form: &Value, sample: &Value) -> Vec<String> {
    let wallets = form["wallets"]
        .as_array()
        .unwrap_or_else(|| panic!("{form}"));
    sample["signatures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| {
            let key = wallets
                .iter()
                .flat_map(|w| w["keys"].as_array().unwrap())
                .find(|k| k["address"] == pair["address"])
                .unwrap();
            format!(
                "{}={}",
                key["key_id"].as_str().unwrap(),
                pair["signature"].as_str().unwrap()
            )
        })
        .collect()
}

#[test]
fn wallet_history_export_is_optional_and_cannot_start_during_offline_mode() {
    let mut book = sandbox("empty");
    let sample = story();
    let case = setup(&book, &sample, "tcp://127.0.0.1:1");
    let pdf = book.path("offline.pdf");
    let args = options(&case, pdf.to_str().unwrap());
    let refused = book
        .machine(&[&args[..6], &["--wallet-history"]].concat())
        .json();
    assert_eq!(refused["error"]["code"], "validation", "{refused}");
    let inert = book.path("unused-prover");
    std::fs::write(&inert, []).unwrap();
    book.set("KASSIBER_PROOF_BIN", inert.to_str().unwrap());
    book.set("KASSIBER_NO_EGRESS", "1");
    let refused = book.machine(&args[..8]).json();
    assert_eq!(
        refused["error"]["code"], "network_egress_disabled",
        "{refused}"
    );
    assert!(!pdf.exists());
}

#[test]
fn desktop_can_use_matches_alone_or_one_cosigner_below_threshold() {
    let sample = story();
    for partial in [false, true] {
        let mut book = sandbox("empty");
        if !prover(&mut book) {
            return;
        }
        book.set("KASSIBER_RUST_TEST_REPORT_TIME", format!("{DAY}T09:00:00Z"));
        let home = server(&sample);
        let case = setup(&book, &sample, home.url());
        let mut args = json!({"expected_scope":report_scope(&book), "case":case,"proof":true,"wallet_history":true});
        if partial {
            let form = book.machine(&options(&case, "unused.pdf")).json();
            let entries = entries(&form["error"]["details"], &sample);
            args["signed_on"] = json!(DAY);
            args["signatures"] = json!([entries[1]]);
        }
        assert!(home.requests().is_empty());
        book.set("KASSIBER_TEST_NO_EGRESS", "1");
        let mut desk = Live::start(&book);
        desk.write(
            &json!({"kind":"ui.source_funds.export_pdf", "request_id":"export","args":args}),
        );
        let reply = response(&mut desk);
        let name = reply["data"]["filename"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"));
        let file = std::fs::read(book.path("exports/reports").join(name)).unwrap();
        let checked = open(&book, &[], &file);
        assert_eq!(checked["claim"]["kind"], "continuity", "{checked}");
        assert_eq!(checked["claim"].get("on").is_some(), partial);
        assert_eq!(
            checked["result"]["wallet_evidence"],
            json!({"signed":false,"derived_only":true,
            "partial_multisig":partial,"unmatched":false,"endpoints_signed":false})
        );
        assert_eq!(
            checked["result"]["assessment"][0]["facts"],
            json!(["transactions_and_deposit"])
        );
        assert_eq!(home.requests().len(), 12);
        if let Some(dir) = std::env::var_os("KASSIBER_PROOF_SAMPLE") {
            let name = if partial {
                "wallet-partial.pdf"
            } else {
                "wallet-matches.pdf"
            };
            std::fs::write(PathBuf::from(dir).join(name), &file).unwrap();
        }
    }
}

#[test]
fn wallet_history_proof_reopens_with_signed_ends_and_a_retired_wallet() {
    let mut book = sandbox("empty");
    if !prover(&mut book) {
        return;
    }
    book.set("KASSIBER_RUST_TEST_REPORT_TIME", format!("{DAY}T09:00:00Z"));
    let sample = story();
    let home = server(&sample);
    let case = setup(&book, &sample, home.url());
    let pdf = book.path("history.pdf");
    let args = options(&case, pdf.to_str().unwrap());
    let form = book.machine(&args).json();
    let entries = entries(&form["error"]["details"], &sample);
    assert!(home.requests().is_empty());
    book.set("KASSIBER_TEST_NO_EGRESS", "1");
    let mut export = args.to_vec();
    for entry in &entries {
        export.extend(["--signature", entry]);
    }
    let made = book.machine(&export);
    assert_eq!(made.code, 0, "{} {:?}", made.text(), home.requests());
    assert_eq!(home.requests().len(), 12);
    let mut file = std::fs::read(&pdf).unwrap();
    let checked = open(&book, &[], &file);
    assert_eq!(checked["claim"]["kind"], "continuity", "{checked}");
    assert_eq!(checked["claim"]["vout"], 1);
    assert_eq!(checked["result"]["sats"], 10_000_000);
    assert_eq!(
        checked["result"]["assessment"][0]["facts"],
        json!(["transactions_and_deposit", "endpoint_signatures"])
    );
    assert_eq!(
        checked["result"]["wallet_evidence"],
        json!({"signed":true,"derived_only":true,
        "partial_multisig":false,"unmatched":false,"endpoints_signed":true})
    );
    let private = ["tpub", "First wallet", "Retired wallet", "Shared vault"]
        .into_iter()
        .chain(
            sample["transactions"].as_array().unwrap()[..3]
                .iter()
                .map(|t| t["id"].as_str().unwrap()),
        )
        .chain(
            sample["signatures"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|p| {
                    [
                        p["address"].as_str().unwrap(),
                        p["signature"].as_str().unwrap(),
                    ]
                }),
        );
    for secret in private {
        assert!(!file.windows(secret.len()).any(|s| s == secret.as_bytes()));
        assert!(!checked.to_string().contains(secret));
    }
    if let Some(dir) = std::env::var_os("KASSIBER_PROOF_SAMPLE") {
        std::fs::write(PathBuf::from(dir).join("wallet-history.pdf"), &file).unwrap();
    }
    let middle = file.len() / 2;
    file[middle] ^= 1;
    assert_eq!(open(&book, &[], &file)["invalid"], true);
}
