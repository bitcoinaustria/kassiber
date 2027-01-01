use super::super::tests::{chat_state, sheet, text, txid, written, xlsx, BOLT11, PAYMENT_HASH};
use super::super::tests::{relationships, segwit};
use super::*;
use kassiber_ai::executor::{
    execute_read_only, model_copy, Book as AiBook, Maintenance, ParsedCall, ReadHost, Runtime,
};
use kassiber_ai::redact::floor_blanked_keys;
use kassiber_ai::ToolError;
use kassiber_envelope::s;

const MASTER: &str = "xpub661MyMwAqRbcFtXgS5sYJABqqG9YLmC4Q1Rdap9gSE8NqtwybGhePY2gZ29ESFjqJoCu1Rupje8YtGqsefD265TMg7usUDFdp6W1EGMcet8";
/// `wpkh(MASTER/0/*)`: its first receive address and first two scripts.
const COLD_ADDRESS: &str = "bc1qp5wfcq48h6d63wyy9qz0awtpfqwwv4sma86mhz";
const COLD_SCRIPT: [&str; 2] = [
    "00140d1c9c02a7be9ba8b8842804feb961481ce6561b",
    "00141a4c3d16409dddc499160230dc84a1182b2ab38e",
];

struct Named {
    sale: String,
    payout: String,
    absent: String,
    stranger: String,
}
fn named() -> Named {
    Named {
        sale: txid("sale"),
        payout: txid("payout"),
        absent: txid("not in the book"),
        stranger: segwit(9),
    }
}

/// One stored transaction: id, profile, wallet, external id, time,
/// direction, amount and fee in msat, kind, raw graph and payment hash.
type Stored<'a> = (
    &'a str,
    &'a str,
    &'a str,
    Option<&'a str>,
    &'a str,
    &'a str,
    i64,
    i64,
    &'a str,
    &'a str,
    Option<&'a str>,
);

/// A stored chain graph: inputs by the script they spend, outputs by script.
fn graph(txid: &str, inputs: &[&str], outputs: &[&str]) -> String {
    json!({
        "txid": txid,
        "vin": inputs.iter().map(|script| json!({"txid": "9".repeat(64), "vout": 0, "prevout": {"scriptpubkey": script}})).collect::<Vec<_>>(),
        "vout": outputs.iter().map(|script| json!({"scriptpubkey": script, "value": 1})).collect::<Vec<_>>(),
    })
    .to_string()
}

/// A book with a descriptor wallet and a file wallet; a quarantined receipt,
/// a transfer between the two under one txid, a Lightning payment, dated
/// rows without an id, a custody issue, and another book's row.
fn book() -> Connection {
    let n = named();
    let conn = Connection::open_in_memory().unwrap();
    let creation: Json =
        serde_json::from_str(include_str!("../../../../../store/fixtures/creation.json")).unwrap();
    for sql in creation["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025'),('other','w','Other','EUR','at','2025');",
    )
    .unwrap();
    let descriptor = json!({ "descriptor": format!("wpkh({MASTER}/0/*)") }).to_string();
    for (id, profile, label, kind, config) in [
        ("cold", "p", "Cold", "descriptor", descriptor.as_str()),
        ("hot", "p", "Hot", "custom", "{}"),
        ("theirs", "other", "Elsewhere", "custom", "{}"),
    ] {
        conn.execute(
            "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES(?,'w',?,?,?,?,'2025')",
            [id, profile, label, kind, config],
        )
        .unwrap();
    }
    let external = format!("0014{}", "ee".repeat(20));
    let sale = graph(&n.sale, &[&external], &[COLD_SCRIPT[0]]);
    let payout = graph(&n.payout, &[COLD_SCRIPT[0]], &[COLD_SCRIPT[1]]);
    #[rustfmt::skip]
    let rows: [Stored<'_>; 9] = [
        ("t-sale", "p", "cold", Some(&n.sale), "2023-02-15T09:00:00Z", "inbound", 1_500_000_000, 0, "deposit", &sale, None),
        ("t-pay-out", "p", "cold", Some(&n.payout), "2023-02-20T10:00:00Z", "outbound", 50_000_000_000, 141_000, "withdrawal", &payout, None),
        ("t-pay-in", "p", "hot", Some(&n.payout), "2023-02-20T10:00:00Z", "inbound", 50_000_000_000, 0, "deposit", "{}", None),
        ("t-ln", "p", "hot", None, "2023-03-07T12:00:00Z", "outbound", 1_000_000, 0, "withdrawal", "{}", Some(PAYMENT_HASH)),
        ("t-rent", "p", "hot", None, "2023-03-03T23:30:00Z", "outbound", 80_000_000, 0, "withdrawal", "{}", None),
        ("t-twice-a", "p", "hot", None, "2023-03-04T01:00:00Z", "outbound", 200_000_000, 0, "withdrawal", "{}", None),
        ("t-twice-b", "p", "hot", None, "2023-03-04T02:00:00Z", "inbound", 200_000_000, 0, "deposit", "{}", None),
        ("t-held", "p", "hot", None, "2023-04-01T00:00:00Z", "inbound", 7_000, 0, "deposit", "{}", None),
        // Another book's row under the same txid is not this book's.
        ("t-theirs", "other", "theirs", Some(&n.sale), "2023-02-15T09:00:00Z", "inbound", 1_500_000_000, 0, "deposit", "{}", None),
    ];
    for (id, profile, wallet, external, at, direction, amount, fee, kind, raw, hash) in rows {
        conn.execute(
            "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,excluded,kind,raw_json,payment_hash,created_at)
             VALUES(?1,'w',?2,?3,?4,?1,?5,?6,'BTC',?7,?8,0,0,?9,?10,?11,'2025')",
            kassiber_store::rusqlite::params![id, profile, wallet, external, at, direction, amount, fee, kind, raw, hash],
        )
        .unwrap();
    }
    conn.execute_batch(
        r#"INSERT INTO journal_quarantines(transaction_id,workspace_id,profile_id,reason,detail_json,created_at) VALUES
             ('t-sale','w','p','privacy_hop_unresolved','{"classifiable_receipt": true, "blocker_code": "collaborative_receipt"}','2025'),
             ('t-held','w','p','privacy_hop_unresolved','{}','2025');
           INSERT INTO journal_quantity_issues(issue_id,workspace_id,profile_id,issue_type,state,asset,amount_msat,occurred_at,transaction_ids_json,reason,detail_json,created_at) VALUES
             ('issue-1','w','p','custody_gap','custody_suspense','BTC',123000,'2023-02-20','["t-pay-out","t-gone"]','custody_gap_review_required','{}','2025'),
             ('issue-2','w','p','custody_gap','custody_suspense','BTC',5,'2023-05-01','["t-held"]','custody_gap_review_required','{}','2025');"#,
    )
    .unwrap();
    conn
}

/// An evidence workbook: a table of dated notes with amounts in BTC, a link
/// to one transaction, two bare transaction ids, two addresses, an invoice,
/// and rows that carry no identifier.
fn workbook_bytes() -> Vec<u8> {
    let n = named();
    let row = |at: usize, cells: &[(&str, &str)]| {
        (
            at,
            cells
                .iter()
                .map(|(column, value)| text(&format!("{column}{at}"), value))
                .collect::<Vec<_>>(),
        )
    };
    let notes = sheet(
        &[
            row(
                1,
                &[
                    ("A", "Datum"),
                    ("B", "Text"),
                    ("C", "Betrag (BTC)"),
                    ("D", "Tx"),
                    ("E", "Adresse"),
                ],
            ),
            row(
                2,
                &[
                    ("A", "15.02.2023"),
                    ("B", "Verkauf laut Kunde"),
                    ("C", "0,015"),
                    ("D", "link"),
                    ("E", COLD_ADDRESS),
                ],
            ),
            row(
                3,
                &[
                    ("A", "2023-02-20"),
                    ("B", "Umbuchung"),
                    ("C", "0,5"),
                    ("D", &n.payout),
                    ("E", &n.stranger),
                ],
            ),
            row(
                4,
                &[
                    ("A", "01.03.2023"),
                    ("B", "Unbekannt"),
                    ("C", "0,1"),
                    ("D", &n.absent),
                ],
            ),
            row(5, &[("A", "03.03.2023"), ("B", "Miete"), ("C", "0,0008")]),
            row(6, &[("A", "04.03.2023"), ("B", "Doppelt"), ("C", "0,002")]),
            row(7, &[("A", "05.03.2023"), ("B", "Fehlt"), ("C", "0,003")]),
            // Reads as 1.234 BTC or as 1234 BTC: not a figure to match on.
            row(
                8,
                &[("A", "06.03.2023"), ("B", "Mehrdeutig"), ("C", "1.234")],
            ),
            row(
                9,
                &[
                    ("A", "07.03.2023"),
                    ("B", "Lightning"),
                    ("C", "0,00001"),
                    ("D", BOLT11),
                ],
            ),
            row(10, &[("A", "08.03.2023"), ("B", "Euro"), ("C", "12,50 €")]),
            row(
                11,
                &[("A", "3/4/2023"), ("B", "Datum unklar"), ("C", "0,0008")],
            ),
        ],
        r#"<hyperlinks><hyperlink ref="D2" r:id="rId1"/></hyperlinks>"#,
    );
    xlsx(
        &[("Belege", "", notes)],
        &[(
            "xl/worksheets/_rels/sheet1.xml.rels",
            relationships(&[(
                "rId1",
                "hyperlink",
                &format!("https://mempool.space/tx/{}?utm=secretquery", n.sale),
                true,
            )]),
        )],
    )
}

fn matched(conn: &Connection, path: &str, args: Json, access: Access) -> Json {
    let workbook = Workbook::read(path).unwrap();
    match_of(
        conn,
        "p",
        &workbook,
        &Artifacts::extract(&workbook),
        &args,
        access,
    )
    .unwrap()
}

fn ids(rows: &Json) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["transaction_id"].as_str().unwrap())
        .collect()
}

#[test]
fn ranged_link_is_visible_and_requires_a_match_on_the_selected_row() {
    let notes = sheet(
        &[(3, vec![text("A3", &named().sale)])],
        r#"<hyperlinks><hyperlink ref="B2:B10" r:id="rId1"/></hyperlinks>"#,
    );
    let bytes = xlsx(
        &[("Notes", "", notes)],
        &[(
            "xl/worksheets/_rels/sheet1.xml.rels",
            relationships(&[(
                "rId1",
                "hyperlink",
                "https://example.org:443/invoice.pdf",
                true,
            )]),
        )],
    );
    let (_temp, path) = written("links.xlsx", &bytes);
    let window = view::inspect(&path, &json!({"sheet":1,"start_row":3}), Access::Full).unwrap();
    assert_eq!(window["links"][0]["cell"], "B2:B10");
    let target = super::super::Book {
        conn: &book(),
        workspace_id: "w",
        profile_id: "p",
    };
    let plan = |cell: &str| {
        super::super::reference::run(
            &target,
            &path,
            &json!({"ref":"L1","sheet":1,"cell":cell,"transaction":"t-sale"}),
            Access::Full,
            None,
        )
    };
    assert!(plan("B3").is_ok());
    assert!(plan("B4").is_err());
    assert!(plan("C3").is_err());
}

#[test]
fn a_txid_is_matched_to_the_books_rows_with_their_review_state() {
    let (conn, n) = (book(), named());
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let before = conn.total_changes();
    let out = matched(&conn, &path, json!({}), Access::Full);
    assert_eq!(conn.total_changes(), before, "a match writes nothing");
    assert_eq!(out["kind"], "workbook_match");
    assert_eq!(out["verified_on_chain"], false);
    assert_eq!(
        out["summary"]["txids"],
        json!({
            "in_file": 3, "matched_against_book": 3, "in_book": 2, "not_in_book": 1,
            "with_several_rows": 1,
            "by_classification": [
                {"classification": "inbound_receipt", "count": 1},
                {"classification": "self_transfer", "count": 1},
                {"classification": "unknown", "count": 1},
            ],
        })
    );
    assert_eq!(out["summary"]["transactions_named"], 4);
    let txids = out["txids"].as_array().unwrap();
    assert_eq!(txids.len(), 3);
    // The link's transaction: one row, quarantined, an inbound receipt.
    let sale = &txids[0];
    assert_eq!(sale["txid"], n.sale.as_str());
    assert_eq!(sale["matched_on"], "external_id");
    assert_eq!(sale["in_book"], true);
    assert_eq!(
        sale["transactions"],
        json!([{
            "transaction_id": "t-sale", "wallet": "Cold", "wallet_id": "cold",
            "occurred_at": "2023-02-15T09:00:00Z", "direction": "inbound", "asset": "BTC",
            "amount_msat": 1_500_000_000_i64, "fee_msat": 0, "kind": "deposit",
            "excluded": false, "review_state": "quarantined",
            "quarantine_reason": "privacy_hop_unresolved",
            "quarantine_blocker": "collaborative_receipt",
            "custody_issues": [],
        }])
    );
    assert_eq!(sale["identify"]["classification"], "inbound_receipt");
    assert_eq!(sale["identify"]["wallets"], json!(["Cold"]));
    // Where the file names it: the link on D2, by reference and host.
    assert_eq!(sale["sources"][0]["cell"], "D2");
    assert_eq!(sale["sources"][0]["sheet"], "Belege");
    assert_eq!(sale["sources"][0]["via"], "link_target");
    assert_eq!(sale["sources"][0]["link"], "L1");
    assert_eq!(sale["sources"][0]["host"], "mempool.space");
    // One txid, two rows: both wallets' sides of the transfer.
    let payout = &txids[1];
    assert_eq!(payout["transactions_total"], 2);
    let mut rows = ids(&payout["transactions"]);
    rows.sort_unstable();
    assert_eq!(rows, ["t-pay-in", "t-pay-out"]);
    assert_eq!(payout["identify"]["classification"], "self_transfer");
    let out_row = payout["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["transaction_id"] == "t-pay-out")
        .unwrap();
    assert_eq!(out_row["review_state"], "custody_issue");
    assert_eq!(out_row["fee_msat"], 141_000);
    assert_eq!(
        out_row["custody_issues"],
        json!([{"issue_id": "issue-1", "state": "custody_suspense", "reason": "custody_gap_review_required"}])
    );
    // A txid the book does not hold is said to be absent, not guessed at.
    let absent = &txids[2];
    assert_eq!(absent["txid"], n.absent.as_str());
    assert_eq!(absent["in_book"], false);
    assert_eq!(absent["transactions"], json!([]));
    assert_eq!(absent["identify"]["status"], "unknown");
    // Another book's row under the same txid never appears.
    assert!(!out.to_string().contains("t-theirs"));
    assert!(!out.to_string().contains("Elsewhere"));
}

#[test]
fn the_same_script_on_a_different_network_is_neither_owned_nor_key_evidence() {
    let script = COLD_ADDRESS
        .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
        .unwrap()
        .assume_checked()
        .script_pubkey();
    let test = bitcoin::Address::from_script(&script, bitcoin::Network::Testnet).unwrap();
    let csv = format!("Key,Address\n{MASTER},{test}\n");
    let (_temp, path) = written("network.csv", csv.as_bytes());
    let out = matched(&book(), &path, json!({"scan_to_index":1}), Access::Full);
    assert_eq!(out["addresses"][0]["identify"]["status"], "external");
    assert!(out["addresses"][0].get("derived_by_file_key").is_none());
}

#[test]
fn an_address_is_owned_only_where_identify_finds_it() {
    let (conn, n) = (book(), named());
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let out = matched(
        &conn,
        &path,
        json!({"types": ["addresses", "invoices"]}),
        Access::Full,
    );
    assert_eq!(out["types"], json!(["addresses", "invoices"]));
    assert!(out.get("txids").is_none() && out.get("candidates").is_none());
    assert_eq!(
        out["summary"]["addresses"],
        json!({
            "in_file": 2, "matched_against_book": 2, "ownership_ambiguous": 0,
            "not_owned_derived_by_file_key": 0,
            "by_status": [{"status": "external", "count": 1}, {"status": "owned", "count": 1}],
        })
    );
    let addresses = out["addresses"].as_array().unwrap();
    assert_eq!(addresses[0]["address"], COLD_ADDRESS);
    assert_eq!(addresses[0]["matched_on"], "wallet_scripts");
    assert_eq!(addresses[0]["identify"]["status"], "owned");
    assert_eq!(addresses[0]["identify"]["wallets"], json!(["Cold"]));
    assert_eq!(addresses[0]["sources"][0]["cell"], "E2");
    // Written in the same column of the same file, and not the user's.
    assert_eq!(addresses[1]["address"], n.stranger.as_str());
    assert_eq!(addresses[1]["identify"]["status"], "external");
    assert!(addresses[1]["identify"].get("wallets").is_none());
    // No derivation geometry leaves the matcher.
    let written = out.to_string();
    for withheld in ["derivation", "address_index", "branch", "xpub", MASTER] {
        assert!(!written.contains(withheld), "{withheld}");
    }
    // The invoice is matched by its payment hash, and says so.
    let invoice = &out["invoices"][0];
    assert_eq!(invoice["payment_hash"], PAYMENT_HASH);
    assert_eq!(invoice["matched_on"], "payment_hash");
    assert_eq!(invoice["in_book"], true);
    assert_eq!(ids(&invoice["transactions"]), ["t-ln"]);
    assert_eq!(invoice["identify"]["classification"], "outbound_payment");
    assert_eq!(invoice["sources"][0]["cell"], "D9");
    assert!(!written.contains(BOLT11));
    assert_eq!(
        out["summary"]["invoices"],
        json!({"in_file": 1, "matched_against_book": 1, "in_book": 1, "not_in_book": 0})
    );
}

#[test]
fn a_quarantine_beyond_the_display_limit_is_still_counted() {
    let conn = book();
    for n in 0..MAX_ROWS {
        conn.execute("INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,excluded,kind,raw_json,created_at)
            VALUES(?1,'w','p','hot',?2,?1,'2024-01-01','inbound','BTC',1,0,0,0,'deposit','{}','2025')",
            [format!("later-{n}"), named().sale]).unwrap();
    }
    let (_temp, path) = written("sale.csv", named().sale.as_bytes());
    let out = matched(&conn, &path, json!({"scan_to_index":1}), Access::Full);
    assert_eq!(out["txids"][0]["transactions_truncated"], true);
    assert_eq!(out["review"]["quarantined"]["named_by_file"], 1);
    assert_eq!(out["summary"]["transactions_named"], MAX_ROWS + 1);
    conn.execute(
        "UPDATE journal_quarantines SET reason=? WHERE transaction_id='t-sale'",
        ["q".repeat(view::MAX_OUTPUT_BYTES)],
    )
    .unwrap();
    let out = matched(&conn, &path, json!({"scan_to_index":1}), Access::Full);
    assert!(out.to_string().len() <= view::MAX_OUTPUT_BYTES);
    assert_eq!(out["review"]["quarantined"]["by_reason_truncated"], true);
    assert_eq!(out["returned"], 1);
}

#[test]
fn the_review_work_the_file_names_is_counted_against_the_books() {
    let conn = book();
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let out = matched(&conn, &path, json!({"limit": 1}), Access::Full);
    // "This workbook names 1 of the 2 rows held for that reason."
    assert_eq!(
        out["review"],
        json!({
            "as_of": "last_journal_run",
            "quarantined": {
                "in_book": 2, "named_by_file": 1,
                "by_reason": [{
                    "reason": "privacy_hop_unresolved", "in_book": 2, "named_by_file": 1,
                    "named_transaction_ids": ["t-sale"],
                }],
            },
            "custody_issues": {
                "in_book": 2, "named_by_file": 1,
                "issues": [{
                    "issue_id": "issue-1", "issue_type": "custody_gap",
                    "state": "custody_suspense", "reason": "custody_gap_review_required",
                    "asset": "BTC", "amount_msat": 123_000, "transactions": 2,
                    "named_by_file": 1, "named_transaction_ids": ["t-pay-out"],
                }],
            },
        })
    );
    // The page is one entry; the summary and review cover the whole file.
    assert_eq!(out["returned"], 1);
    assert_eq!(out["truncated"], true);
    assert_eq!(out["next_offset"], 1);
    assert_eq!(out["txids"].as_array().unwrap().len(), 1);
    let rest = matched(
        &conn,
        &path,
        json!({"offset": 1, "limit": 500}),
        Access::Full,
    );
    assert_eq!(rest["truncated"], false);
    assert_eq!(rest["next_offset"], Json::Null);
    // 3 txids, 2 addresses, 1 invoice and 1 candidate, less the first.
    assert_eq!(rest["returned"], 6);
    assert_eq!(rest["summary"], out["summary"]);
    let refused = match_of(
        &conn,
        "p",
        &Workbook::read(&path).unwrap(),
        &Artifacts::default(),
        &json!({"types": ["links"]}),
        Access::Full,
    )
    .unwrap_err();
    assert_eq!(refused.code, "validation");
}

#[test]
fn a_dated_amount_without_an_identifier_is_a_candidate_and_never_a_match() {
    for invalid in [
        "2023-03-03 or 2023-03-04",
        "31.02.2023",
        "3.3.2023 or later",
    ] {
        assert_eq!(day(&Cell::text(invalid)), None);
    }
    assert_eq!(
        day(&Cell::text("2023-03-03 12:34:56")).as_deref(),
        Some("2023-03-03")
    );
    let conn = book();
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let out = matched(&conn, &path, json!({"types": "candidates"}), Access::Full);
    // Rows 5 to 7 carry one date and one exact BTC amount and no identifier.
    // Row 8's figure reads two ways, row 10 is euros, row 11's date is
    // slashed, and rows 2 to 4 and 9 name something.
    assert_eq!(
        out["summary"]["candidates"],
        json!({
            "rows_with_a_date_and_an_amount": 3, "with_one_transaction": 1,
            "with_none": 1, "with_several": 1,
        })
    );
    let candidates = out["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    let rent = &candidates[0];
    assert_eq!(rent["is_match"], false);
    assert_eq!(
        rent["basis"],
        "same_utc_day_and_exact_amount_one_transaction"
    );
    assert_eq!(rent["date"], "2023-03-03");
    assert_eq!(rent["date_cell"], "A5");
    assert_eq!(rent["amount_msat"], 80_000_000);
    assert_eq!(rent["amount_unit"], "btc");
    assert_eq!(rent["transaction"]["transaction_id"], "t-rent");
    assert_eq!(rent["sources"][0]["cell"], "C5");
    assert_eq!(rent["sources"][0]["label"], "Betrag (BTC)");
    // A candidate names no review work: only an id or a payment hash does.
    assert_eq!(out["summary"]["transactions_named"], 4);
    assert!(!out["review"].to_string().contains("t-rent"));
    conn.execute(
        "UPDATE transactions SET occurred_at=? WHERE id='t-rent'",
        [kassiber_envelope::occurred_at::UNKNOWN],
    )
    .unwrap();
    let (_temp, path) = written("dates.csv", b"Date,Amount BTC\n1970-01-01,0.0008\n");
    let out = matched(&conn, &path, json!({"types":"candidates"}), Access::Full);
    assert_eq!(out["summary"]["candidates"]["with_none"], 1);
}

#[test]
fn a_figure_converts_only_when_it_reads_one_way_and_states_its_unit() {
    let cell = |kind, written: &str, format: Option<&str>| Cell {
        kind,
        text: written.to_owned(),
        iso: None,
        formula: None,
        shared_formula: None,
        number_format: format.map(str::to_owned),
    };
    let text = |written: &str| cell(CellKind::Text, written, None);
    for (written, label, expected) in [
        ("--1 BTC", None, None),
        ("(+1) BTC", None, None),
        ("−1 BTC", None, Some((100_000_000_000, "btc"))),
        ("1₿2", None, None),
        ("₿12 BTC", None, None),
        ("₿12", None, Some((1_200_000_000_000, "btc"))),
        ("0,015 BTC", None, Some((1_500_000_000, "btc"))),
        ("0.015", Some("Amount (BTC)"), Some((1_500_000_000, "btc"))),
        ("-0,5", Some("Betrag BTC"), Some((50_000_000_000, "btc"))),
        ("(0,5)", Some("Betrag BTC"), Some((50_000_000_000, "btc"))),
        ("1.234,5 BTC", None, Some((123_450_000_000_000, "btc"))),
        ("1,234.5 BTC", None, Some((123_450_000_000_000, "btc"))),
        ("1500 sats", None, Some((1_500_000, "sat"))),
        ("21 sat", Some("Betrag (BTC)"), Some((21_000, "sat"))),
        ("1500", Some("msat"), Some((1_500, "msat"))),
        ("0,00000000001 BTC", None, Some((1, "btc"))),
        // Finer than a millisatoshi, ambiguous, without a unit, or not Bitcoin.
        ("0,000000000001 BTC", None, None),
        ("0,5 sat", Some("sat"), Some((500, "sat"))),
        ("0,0005 sat", None, None),
        ("1.234 BTC", None, None),
        ("1,234 BTC", None, None),
        ("0,015", None, None),
        ("0,015", Some("Betrag"), None),
        ("12,50 €", Some("Betrag (BTC)"), None),
        ("0,015", Some("BTC in EUR"), None),
        ("0 BTC", None, None),
        ("BTC", None, None),
        ("1e-3 BTC", None, None),
    ] {
        assert_eq!(amount_msat(&text(written), label), expected, "{written}");
    }
    // A stored number is its text; a unit comes from its format or its label.
    let number = |written: &str, format| cell(CellKind::Number, written, format);
    assert_eq!(
        amount_msat(&number("0.015", None), Some("BTC")),
        Some((1_500_000_000, "btc"))
    );
    assert_eq!(
        amount_msat(&number("1.234", Some("0.00000000 \"BTC\"")), None),
        Some((123_400_000_000, "btc"))
    );
    for (number_text, expected) in [
        ("1.5E-3", Some((150_000_000, "btc"))),
        ("1E-05", Some((1_000_000, "btc"))),
        ("1E-12", None),
        ("1E+999", None),
        ("--1", None),
    ] {
        assert_eq!(
            amount_msat(&number(number_text, None), Some("BTC")),
            expected
        );
    }
    assert_eq!(
        amount_msat(&number("0.30000000000000004", None), Some("BTC")),
        None
    );
    assert_eq!(
        amount_msat(&number("12.5", Some("#,##0.00 \"€\"")), Some("BTC")),
        None
    );
    for (written, expected) in [
        ("2023-02-15", Some("2023-02-15")),
        ("2023-02-15T10:00:00", Some("2023-02-15")),
        ("15.02.2023", Some("2023-02-15")),
        ("5. 2. 2023 10:15", Some("2023-02-05")),
        ("15.02.23", None),
        ("3/4/2023", None),
        ("2023-13-01", None),
        ("Februar 2023", None),
    ] {
        assert_eq!(day(&text(written)).as_deref(), expected, "{written}");
    }
    let mut dated = cell(CellKind::Date, "44927", None);
    dated.iso = Some("2023-01-01T00:00:00".into());
    assert_eq!(day(&dated).as_deref(), Some("2023-01-01"));
    dated.iso = Some("2023-01-01T00:30:00+01:00".into());
    assert_eq!(day(&dated).as_deref(), Some("2022-12-31"));
}

#[test]
fn a_restricted_reader_gets_counts_and_no_identifier() {
    let (conn, n) = (book(), named());
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let full = matched(&conn, &path, json!({}), Access::Full);
    let out = matched(&conn, &path, json!({}), Access::Restricted);
    assert_eq!(out["access"], "restricted");
    assert_eq!(out["summary"], full["summary"]);
    assert_eq!(
        out["review"],
        json!({
            "as_of": "last_journal_run",
            "quarantined": {"in_book": 2, "named_by_file": 1},
            "custody_issues": {"in_book": 2, "named_by_file": 1},
        })
    );
    for list in [
        "txids",
        "addresses",
        "invoices",
        "candidates",
        "types",
        "next_offset",
    ] {
        assert!(out.get(list).is_none(), "{list}");
    }
    let written = out.to_string();
    for withheld in [
        n.sale.as_str(),
        n.payout.as_str(),
        n.absent.as_str(),
        n.stranger.as_str(),
        COLD_ADDRESS,
        PAYMENT_HASH,
        "t-sale",
        "t-pay",
        "t-rent",
        "issue-1",
        "Cold",
        "Hot",
        "Belege",
        "Verkauf",
        "mempool",
        "sha256",
    ] {
        assert!(!written.contains(withheld), "{withheld}");
    }
}

/// A host that reads and matches as the daemon's does, against this book.
struct Host {
    conn: Connection,
}
impl AiBook for Host {
    fn database_in_scope(&mut self, _: &str) -> std::result::Result<bool, ToolError> {
        Ok(true)
    }
    fn context(&mut self) -> std::result::Result<(Py, Py), ToolError> {
        Ok((s("w"), s("p")))
    }
    fn maintain_for_read(&mut self, _: bool) -> std::result::Result<Maintenance, ToolError> {
        unreachable!("a workbook read refreshes nothing")
    }
    fn read(&mut self, kind: &str, _: &Py, _: &'static str) -> std::result::Result<Py, ToolError> {
        unreachable!("{kind} is not read here")
    }
    fn workbook(
        &mut self,
        view: kassiber_ai::workbook::View,
        source_file: &str,
        arguments: &Py,
        full_access: bool,
    ) -> std::result::Result<Py, ToolError> {
        use kassiber_ai::workbook::View as Asked;
        let access = if full_access {
            Access::Full
        } else {
            Access::Restricted
        };
        Ok(match view {
            Asked::Calculation => view_file(View::Calculation, source_file, arguments, access)?,
            Asked::Inspect => view_file(View::Inspect, source_file, arguments, access)?,
            Asked::Artifacts => view_file(View::Artifacts, source_file, arguments, access)?,
            Asked::Match | Asked::Keys => match_file(
                &self.conn,
                &Request {
                    profile_id: "p",
                    source_file,
                    arguments,
                    access,
                    against: if view == Asked::Keys {
                        Against::Keys
                    } else {
                        Against::Match
                    },
                },
            )?,
        })
    }
}
impl ReadHost for Host {
    fn on_request_loop(
        &mut self,
        work: &mut dyn FnMut(&mut dyn AiBook) -> std::result::Result<Py, ToolError>,
    ) -> std::result::Result<Py, ToolError> {
        work(self)
    }
}

/// One tool call as a chat turn runs it; the model's copy of its result.
fn called(host: &mut Host, path: &str, full_access: bool, tool: &str, arguments: Json) -> Json {
    let mut state = chat_state(path, "spreadsheet", full_access);
    let mut runtime = Runtime {
        data_root: "/unused",
        state: &mut state,
    };
    let call = ParsedCall::new(
        "call_1",
        tool,
        kassiber_custody::codec::from_json(&arguments).unwrap(),
    );
    let result = execute_read_only(&call, &mut runtime, host, false);
    // No key the model must read is one the secret floor blanks.
    assert_eq!(floor_blanked_keys(&result), Vec::<String>::new(), "{tool}");
    let copy = model_copy(&result);
    for withheld in [
        "<redacted",
        "://",
        "secretquery",
        "utm=",
        path,
        "Mustermann",
    ] {
        assert!(!copy.contains(withheld), "{tool}: {withheld} in {copy}");
    }
    serde_json::from_str(&copy).unwrap()
}

#[test]
fn the_three_tools_reach_the_model_whole_at_both_access_levels() {
    let n = named();
    let (_temp, path) = written("belege.xlsx", &workbook_bytes());
    let mut host = Host { conn: book() };
    for full_access in [true, false] {
        let access = if full_access { "full" } else { "restricted" };
        let mut read = |name, args| {
            let copy = called(&mut host, &path, full_access, name, args);
            assert_eq!(copy["ok"], true, "{copy}");
            copy["envelope"]["data"].clone()
        };
        let manifest = read("ui_chat_files_inspect", json!({}));
        assert_eq!(manifest["kind"], "workbook_manifest");
        assert_eq!(manifest["access"], access);
        assert_eq!(manifest["file_id"], "file-1");
        assert_eq!(
            manifest["found"],
            json!({"txids": 3, "addresses": 2, "invoices": 1, "blocks": 0, "links": 1, "invalid": 0, "keys": 0, "signing_material": 0})
        );
        let window = read(
            "ui_chat_files_inspect",
            json!({"file": "file-1", "sheet": 1, "max_rows": 3}),
        );
        assert_eq!(window["kind"], "workbook_rows");
        assert_eq!(window["returned"], 3);
        assert_eq!(window["next_start_row"], 4);
        let listed = read(
            "ui_chat_files_artifacts",
            json!({"types": ["txids", "links"]}),
        );
        assert_eq!(listed["kind"], "workbook_artifacts");
        assert_eq!(listed["counts"]["txids"], 3);
        let matched = read("ui_chat_files_match", json!({}));
        assert_eq!(matched["kind"], "workbook_match");
        assert_eq!(matched["summary"]["txids"]["in_book"], 2);
        assert_eq!(matched["review"]["quarantined"]["named_by_file"], 1);
        let seen = [&manifest, &window, &listed, &matched]
            .map(|view| view.to_string())
            .join("\n");
        // What a restricted provider must not read, a full one does.
        for value in [
            n.sale.as_str(),
            n.stranger.as_str(),
            COLD_ADDRESS,
            "t-sale",
            "Verkauf laut Kunde",
            "Belege",
            "mempool.space",
        ] {
            assert_eq!(seen.contains(value), full_access, "{access}: {value}");
        }
        if full_access {
            assert_eq!(window["rows"][1]["cells"]["C"]["text"], "0,015");
            assert_eq!(listed["links"][0]["ref"], "L1");
            assert_eq!(listed["links"][0]["class"], "explorer_tx");
            assert_eq!(
                matched["txids"][0]["transactions"][0]["transaction_id"],
                "t-sale"
            );
        }
    }
    // A sheet that is not there, and an argument the schema does not have.
    for (tool, arguments, reason) in [
        ("ui_chat_files_inspect", json!({"sheet": 9}), "validation"),
        (
            "ui_chat_files_match",
            json!({"path": "/etc/passwd"}),
            "validation",
        ),
        (
            "ui_chat_files_artifacts",
            json!({"file": "file-2"}),
            "ai_attachment_missing",
        ),
    ] {
        let refused = called(&mut host, &path, true, tool, arguments);
        assert_eq!(refused["ok"], false, "{tool}");
        assert_eq!(refused["reason"], reason, "{tool}");
    }
}
