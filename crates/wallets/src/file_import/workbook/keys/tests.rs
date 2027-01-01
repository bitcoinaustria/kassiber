//! Keys a workbook names, against a book, and the wallets they become.
//!
//! Every key here is a published test vector or derived from one without
//! hardening: BIP32 test vector 1's master key, BIP84's account key of the
//! "abandon … about" mnemonic, and non-hardened children of the first.
use super::super::tests::{segwit, sheet, text, written, xlsx};
use super::super::{key_wallets, matching, view, Book};
use super::*;

/// BIP32 test vector 1, chain m.
const MASTER: &str = "xpub661MyMwAqRbcFtXgS5sYJABqqG9YLmC4Q1Rdap9gSE8NqtwybGhePY2gZ29ESFjqJoCu1Rupje8YtGqsefD265TMg7usUDFdp6W1EGMcet8";
const MASTER_SIGNING: &str = "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4stbPy6cq3jPPqjiChkVvvNKmPGJxWUtg6LnF5kejMRNNU3TGtRBeJgk33yuGBxrMPHi";
/// `wpkh(MASTER/0/*)`, index 0.
const MASTER_P2WPKH: &str = "bc1qp5wfcq48h6d63wyy9qz0awtpfqwwv4sma86mhz";
/// BIP84's account 0 of "abandon abandon … about" and its first receive
/// address.
const ZPUB: &str = "zpub6rFR7y4Q2AijBEqTUquhVz398htDFrtymD9xYYfG1m4wAcvPhXNfE3EfH1r1ADqtfSdVCToUG868RvUUkgDKf31mGDtKsAYz2oz2AGutZYs";
const ZPUB_FIRST: &str = "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu";
const WORDS: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

/// A non-hardened child of [`MASTER`].
fn child(index: u32) -> String {
    let secp = bitcoin::secp256k1::Secp256k1::verification_only();
    bitcoin::bip32::Xpub::from_str(MASTER)
        .unwrap()
        .derive_pub(
            &secp,
            &[bitcoin::bip32::ChildNumber::from_normal_idx(index).unwrap()],
        )
        .unwrap()
        .to_string()
}

/// A 2-of-3 with origins and its checksum.
fn multisig() -> String {
    let body = format!(
        "wsh(sortedmulti(2,[aabbccdd/48h/0h/0h/2h]{}/0/*,[aabbccdd/48h/0h/1h/2h]{}/0/*,[aabbccdd/48h/0h/2h/2h]{}/0/*))",
        child(1),
        child(2),
        child(3)
    );
    let sum = miniscript::descriptor::checksum::desc_checksum(&body).unwrap();
    format!("{body}#{sum}")
}

fn first_address(descriptor: &str) -> String {
    let plan = descriptors::load(&json!({"descriptor": descriptor}))
        .ok()
        .flatten()
        .unwrap();
    plan.derive(Some(0), 0, 1).ok().unwrap()[0]["address"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// A WIF key for the test network, of the secret 0x01…01.
fn test_wif() -> String {
    bitcoin::PrivateKey::new(
        bitcoin::secp256k1::SecretKey::from_slice(&[1; 32]).unwrap(),
        bitcoin::Network::Testnet,
    )
    .to_wif()
}

/// Everything that must never reach a result.
fn secrets() -> Vec<String> {
    let mut out = vec![
        MASTER.to_owned(),
        ZPUB.to_owned(),
        MASTER_SIGNING.to_owned(),
        test_wif(),
        "abandon abandon abandon".to_owned(),
        child(1),
        child(2),
        child(3),
    ];
    // A stretch of each key's middle, wherever a key might be cut.
    for key in out.clone() {
        if key.len() > 60 {
            out.push(key[30..60].to_owned());
        }
    }
    out
}

fn assert_clean(what: &str, value: &Json) {
    let text = value.to_string();
    for secret in secrets() {
        assert!(!text.contains(&secret), "{what} shows {secret}: {text}");
    }
}

fn row(at: usize, cells: &[(&str, &str)]) -> (usize, Vec<String>) {
    (
        at,
        cells
            .iter()
            .map(|(column, value)| text(&format!("{column}{at}"), value))
            .collect(),
    )
}

/// The stress sheet: keys in cells and free text, an address each key
/// derives, a stranger, signing material in three shapes.
fn workbook_bytes() -> Vec<u8> {
    let multi = multisig();
    let multi_address = first_address(&multi);
    let wif = test_wif();
    let note = format!("Zahlung von Max, ca. 0,05 an {multi_address}");
    let backup = format!("Backup {MASTER_SIGNING} nicht verlieren");
    let wif_note = format!("alt: {wif}");
    let words_note = format!("Wörter: {WORDS}");
    let stranger = segwit(9);
    let first = sheet(
        &[
            row(1, &[("A", "Wallets und Zahlungen 2019")]),
            row(3, &[("A", "Cold storage"), ("B", MASTER)]),
            row(4, &[("A", "Spending"), ("B", ZPUB)]),
            row(5, &[("A", "Tresor"), ("B", &multi)]),
            row(6, &[("A", &backup)]),
            row(7, &[("A", "Adresse"), ("B", MASTER_P2WPKH)]),
            row(8, &[("A", "Adresse"), ("B", ZPUB_FIRST)]),
            row(9, &[("A", &note)]),
            row(10, &[("A", "Unbekannt"), ("B", &stranger)]),
            row(11, &[("A", &wif_note)]),
            row(12, &[("A", &words_note)]),
        ],
        "",
    );
    let columns = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"];
    let words: Vec<&str> = WORDS.split(' ').collect();
    let cells: Vec<(&str, &str)> = columns.iter().copied().zip(words).collect();
    let second = sheet(&[row(2, &cells)], "");
    xlsx(&[("2019", "", first), ("Backup", "", second)], &[])
}

const BOOK_DESCRIPTOR: &str = "wpkh(ZPUB/0/*)";

fn book(binding: Option<&str>) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let creation: Json =
        serde_json::from_str(include_str!("../../../../../store/fixtures/creation.json")).unwrap();
    for sql in creation["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('w','Main','2025');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Book','EUR','at','2025');
         INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('treasury','w','p','treasury','Treasury','asset','2025');",
    )
    .unwrap();
    let descriptor = json!({"descriptor": BOOK_DESCRIPTOR.replace("ZPUB", ZPUB)}).to_string();
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('spending','w','p','Spending','descriptor',?,'2025')",
        [descriptor],
    )
    .unwrap();
    if let Some(environment) = binding {
        conn.execute(
            "INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,acknowledgements_json,inventory_digest,created_at) VALUES('p','env',?,'[]','[]','d','2025')",
            [environment],
        )
        .unwrap();
    }
    conn
}

struct Fixture {
    conn: Connection,
    _temp: crate::file_import::document::files::Temp,
    path: String,
}
impl Fixture {
    fn new(binding: Option<&str>) -> Self {
        let (temp, path) = written("wallets 2019.xlsx", &workbook_bytes());
        Self {
            conn: book(binding),
            _temp: temp,
            path,
        }
    }
    fn read(&self) -> (Workbook, Artifacts) {
        let workbook = Workbook::read(&self.path).unwrap();
        let found = Artifacts::extract(&workbook);
        (workbook, found)
    }
    fn keys(&self, args: Json, access: Access) -> Json {
        let (workbook, found) = self.read();
        let out = keys_of(&self.conn, "p", &workbook, &found, &args, access).unwrap();
        assert_clean("keys", &out);
        out
    }
    fn book(&self) -> Book<'_> {
        Book {
            conn: &self.conn,
            workspace_id: "w",
            profile_id: "p",
        }
    }
    fn plan(&self, args: Json) -> Json {
        let out = key_wallets::plan(&self.book(), &self.path, &args, Access::Full).unwrap();
        assert_clean("plan", &out);
        out
    }
    fn apply(&self, args: Json, plan: &Json) -> std::result::Result<Json, AppError> {
        let mut args = args;
        for (key, value) in plan["apply_with"].as_object().unwrap() {
            args[key] = value.clone();
        }
        key_wallets::apply(&self.book(), &self.path, &args, Access::Full)
    }
    fn wallets(&self) -> Vec<String> {
        identify::rows(
            &self.conn,
            "SELECT label FROM wallets WHERE profile_id = ? ORDER BY label",
            &["p"],
        )
        .unwrap()
        .iter()
        .map(|row| py_str(&row[0]))
        .collect()
    }
}

fn key<'a>(out: &'a Json, reference: &str) -> &'a Json {
    out["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|key| key["ref"] == reference)
        .unwrap_or_else(|| panic!("no {reference} in {out}"))
}

#[test]
fn the_reader_finds_keys_and_descriptors_and_counts_signing_material() {
    let f = Fixture::new(None);
    let (_, found) = f.read();
    let refs: Vec<(&str, &str)> = found
        .keys
        .iter()
        .map(|key| (key.reference.as_str(), key.form.as_str()))
        .collect();
    assert_eq!(
        refs,
        [
            ("K1", "extended_key"),
            ("K2", "extended_key"),
            ("K3", "descriptor"),
        ]
    );
    let (master, zpub, multi) = (&found.keys[0], &found.keys[1], &found.keys[2]);
    assert!(master.script_type_open() && master.usable());
    assert_eq!(master.network, Some("main"));
    assert_eq!(zpub.script_types, ["p2wpkh"]);
    assert_eq!(multi.script_types, ["p2wsh"]);
    assert_eq!(
        multi.multisig,
        Some(Multisig {
            threshold: 2,
            keys: 3,
            sorted: true
        })
    );
    assert!(multi.has_origin && multi.usable());
    assert_eq!(multi.checksum, Checksum::Valid);
    assert_eq!(multi.origins[0].fingerprint, "aabbccdd");
    assert_eq!(multi.origins[0].path, "m/48h/0h/0h/2h");
    // Only the fingerprint is shown: the path stays with the rest of the
    // derivation geometry.
    assert_eq!(origins_json(multi), json!([{"fingerprint": "aabbccdd"}]));
    // The signing material: an xprv, a test-network WIF key, a word list in
    // one cell and one written a word per cell.
    let mut kinds: Vec<&str> = found.signing.iter().map(|find| find.kind).collect();
    kinds.sort_unstable();
    assert_eq!(
        kinds,
        [
            "bip39_word_list",
            "bip39_word_list",
            "extended_signing_key",
            "wif_signing_key"
        ]
    );
    // Keys are not read as anything else.
    assert!(found.invalid.is_empty(), "{:?}", found.invalid);
    assert_eq!(found.addresses.len(), 4);
}

#[test]
fn a_mistyped_key_or_descriptor_is_named_but_cannot_be_added() {
    let wif = bitcoin::PrivateKey::new_uncompressed(
        bitcoin::secp256k1::SecretKey::from_slice(&[1; 32]).unwrap(),
        bitcoin::Network::Bitcoin,
    )
    .to_wif();
    let adjacent = format!("{MASTER}/{wif}");
    assert!(matches!(
        scan(&adjacent)[1].what,
        What::Signing("wif_signing_key")
    ));
    assert_eq!(masked(&format!("{MASTER}/2/*")), "[redacted-extended-key]");
    let valid = multisig();
    let (body, checksum) = valid.split_once('#').unwrap();
    assert!(!masked(&format!("{body}#{WORDS}")).contains("abandon"));
    for suffix in ["#", "#qpz", "#IIIIIIII", &format!("#{checksum}x")] {
        let hits = scan(&format!("{body}{suffix}"));
        let What::Key(key) = &hits[0].what else {
            panic!("expected a descriptor")
        };
        assert_eq!(key.checksum, Checksum::Invalid);
        assert_eq!(key.problem, Some("checksum_invalid"));
    }
    assert!(
        matches!(&scan(body)[0].what, What::Key(k) if k.usable() && k.checksum == Checksum::Absent)
    );
    let mut cut = multisig();
    let last = cut.pop().unwrap();
    cut.push(if last == 'q' { 'p' } else { 'q' });
    let mut typo = ZPUB.to_owned();
    typo.replace_range(40..41, if &ZPUB[40..41] == "a" { "b" } else { "a" });
    let hits = scan(&format!("{cut} and {typo} and Zpub-ish"));
    let problems: Vec<Option<&str>> = hits
        .iter()
        .map(|hit| match &hit.what {
            What::Key(key) => key.problem,
            What::Signing(kind) => Some(*kind),
            What::LiquidDescriptor => panic!("unexpected Liquid descriptor"),
        })
        .collect();
    assert_eq!(
        problems,
        [Some("checksum_invalid"), Some("checksum_invalid")]
    );
}

#[test]
fn preview_uses_the_books_regtest_network() {
    let tpub = standard(&extended(MASTER).unwrap().1, false);
    let (_temp, path) = written("keys.csv", format!("key\n{tpub}\n").as_bytes());
    let f = Fixture {
        conn: book(Some("regtest")),
        _temp,
        path,
    };
    let out = f.keys(json!({"scan_to_index": 1}), Access::Full);
    let preview = key(&out, "K1")["first_receive_addresses"]
        .as_array()
        .unwrap();
    let receive = preview
        .iter()
        .find(|p| p["script_type"] == "p2wpkh")
        .unwrap();
    assert!(receive["address"].as_str().unwrap().starts_with("bcrt1"));
}

#[test]
fn keys_are_compared_with_the_books_wallets_and_explain_the_files_addresses() {
    let f = Fixture::new(None);
    let out = f.keys(json!({}), Access::Full);
    assert_eq!(out["kind"], "workbook_keys");
    assert_eq!(out["contacted_network"], false);
    assert_eq!(
        out["summary"]["keys"],
        json!({"in_file": 3, "usable": 3, "not_usable": 0, "in_book": 1, "partial": 0, "not_in_book": 2})
    );
    assert_eq!(
        out["summary"]["addresses"],
        json!({
            "in_file": 4,
            "owned_by_book_wallets": 1,
            "derived_by_file_key_not_in_book": 2,
            "derived_by_known_key_without_wallet_match": 0,
            "unexplained": 1,
            "other_chain_not_checked": 0,
        })
    );
    assert_eq!(out["summary"]["signing_material"]["found"], 4);
    assert!(out["signing_material_warning"].is_string());
    // The bare xpub: not in the book, derives one file address as p2wpkh.
    let master = key(&out, "K1");
    assert_eq!(master["book"]["status"], "not_in_book");
    assert_eq!(master["script_type_stated"], false);
    assert_eq!(
        master["derives"]["by_script_type"],
        json!([{"script_type": "p2wpkh", "file_addresses": 1}])
    );
    assert_eq!(master["derives"]["addresses"][0]["address"], MASTER_P2WPKH);
    assert_eq!(
        master["derives"]["addresses"][0]["matched_book_wallet"],
        false
    );
    assert_eq!(
        master["derives"]["addresses"][0]["found_at"][0]["cell"],
        "B7"
    );
    assert_eq!(
        master["first_receive_addresses"],
        json!([{"script_type": "p2wpkh", "address": MASTER_P2WPKH}])
    );
    assert_eq!(master["sources"][0]["cell"], "B3");
    assert_eq!(master["sources"][0]["sheet"], "2019");
    // The zpub: the book's wallet watches the same key as p2wpkh.
    let zpub = key(&out, "K2");
    assert_eq!(zpub["derives"]["addresses"][0]["matched_book_wallet"], true);
    assert_eq!(zpub["book"]["status"], "in_book");
    assert_eq!(
        zpub["book"]["wallets"],
        json!([{"wallet": "Spending", "wallet_id": "spending", "relation": "same_keys", "policy": "current"}])
    );
    assert_eq!(
        zpub["first_receive_addresses"],
        json!([{"script_type": "p2wpkh", "address": ZPUB_FIRST}])
    );
    // The multisig: its first receive address is in a free-text note.
    let multi = key(&out, "K3");
    assert_eq!(multi["book"]["status"], "not_in_book");
    assert_eq!(
        multi["multisig"],
        json!({"threshold": 2, "keys": 3, "sorted": true})
    );
    assert_eq!(multi["checksum"], "valid");
    assert_eq!(multi["derives"]["file_addresses"], 1);
    assert_eq!(
        multi["derives"]["addresses"][0]["found_at"][0]["cell"],
        "A9"
    );
    assert_eq!(multi["origins"][0]["fingerprint"], "aabbccdd");
    // Restricted: shapes and states, no place, wallet, address or origin.
    let restricted = f.keys(json!({}), Access::Restricted);
    assert_eq!(restricted["summary"], out["summary"]);
    let shown = restricted.to_string();
    for withheld in [
        "Spending",
        "\"2019\"",
        "B3",
        MASTER_P2WPKH,
        "aabbccdd",
        "\"sources\"",
    ] {
        assert!(!shown.contains(withheld), "{withheld} in {shown}");
    }
    assert_eq!(key(&restricted, "K2")["book"]["status"], "in_book");
    // `refs` narrows, an unknown ref is refused.
    let one = f.keys(json!({"refs": ["K3"]}), Access::Full);
    assert_eq!(one["returned"], 1);
    let (workbook, found) = f.read();
    assert!(keys_of(
        &f.conn,
        "p",
        &workbook,
        &found,
        &json!({"refs": ["K9"]}),
        Access::Full
    )
    .is_err());
}

#[test]
fn date_cells_cannot_bypass_masking_in_rows_or_artifact_context() {
    let cells = vec![
        text("A1", MASTER_P2WPKH),
        format!(r#"<c r="B1" t="d"><v>{WORDS}</v></c>"#),
        r#"<c r="C1" t="d"><v>2024-02-29T12:34:56Z</v></c>"#.into(),
    ];
    let bytes = xlsx(&[("Dates", "", sheet(&[(1, cells)], ""))], &[]);
    let (_temp, path) = written("dates.xlsx", &bytes);
    let rows = view::inspect(&path, &json!({"sheet": 1}), Access::Full).unwrap();
    let artifacts = view::artifacts(&path, &json!({}), Access::Full).unwrap();
    let context = &artifacts["addresses"][0]["sources"][0]["context"];
    assert_clean("rows", &rows);
    assert_clean("context", &artifacts);
    assert!(rows["rows"][0]["cells"]["B"].get("iso").is_none());
    assert!(context[0].get("iso").is_none());
    assert_eq!(context[1]["iso"], "2024-02-29T12:34:56");
}

#[test]
fn liquid_blinding_material_never_becomes_a_workbook_txid_or_wallet() {
    let blind = "ab".repeat(32);
    let txid = "34".repeat(32);
    let descriptor = format!("ct(slip77({blind}),elwpkh({MASTER}/<0;1>/*))");
    let csv = format!("Note,Txid\n\"{descriptor}\",{txid}\n");
    let (_temp, path) = written("liquid.csv", csv.as_bytes());
    let workbook = Workbook::read(&path).unwrap();
    let found = Artifacts::extract(&workbook);
    assert_eq!(found.txids.len(), 1);
    assert_eq!(found.txids[0].txid, txid);
    assert!(found.keys.is_empty());
    assert!(found.contains_wallet_material(&workbook) && sensitive_delimited(&path).unwrap());
    for data in [
        view::inspect_of(&workbook, &found, &json!({"sheet":1}), Access::Full).unwrap(),
        view::artifacts_of(&workbook, &found, &json!({}), Access::Full).unwrap(),
        matching::match_of(
            &book(None),
            "p",
            &workbook,
            &found,
            &json!({}),
            Access::Full,
        )
        .unwrap(),
    ] {
        let text = data.to_string();
        assert!(!text.contains(&blind) && !text.contains(MASTER));
    }
    for text in [
        descriptor,
        format!("blinded(slip77({blind}),wpkh({MASTER}))"),
        format!("SLIP77 ( {blind} )"),
        format!("ct(slip77({blind}"),
    ] {
        assert_eq!(masked(&text), "[redacted-descriptor]");
    }
}

#[test]
fn no_view_of_the_file_shows_a_key_or_signing_material() {
    let f = Fixture::new(None);
    let (workbook, mut found) = f.read();
    let mut shown = vec![
        view::inspect_of(&workbook, &found, &json!({}), Access::Full).unwrap(),
        view::artifacts_of(&workbook, &found, &json!({}), Access::Full).unwrap(),
        matching::match_of(&f.conn, "p", &workbook, &found, &json!({}), Access::Full).unwrap(),
    ];
    for sheet in [1, 2] {
        shown.push(
            view::inspect_of(&workbook, &found, &json!({"sheet": sheet}), Access::Full).unwrap(),
        );
    }
    for (at, value) in shown.iter().enumerate() {
        assert_clean(&format!("view {at}"), value);
    }
    let manifest = &shown[0];
    assert_eq!(manifest["found"]["keys"], 3);
    assert_eq!(manifest["found"]["signing_material"], 4);
    // A word list written a word per cell is withheld cell by cell.
    let words = shown[4]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["row"] == 2 && row.get("cells").is_some())
        .map(|row| row["cells"].clone())
        .unwrap();
    assert_eq!(words["A"]["text"], WORD_WITHHELD, "{words}");
    // The cells that held keys say what was there.
    let rows = shown[3]["rows"].to_string();
    assert!(rows.contains("[redacted-extended-key]"), "{rows}");
    assert!(rows.contains("[redacted-private-key]"), "{rows}");
    found.signing.resize(2000, found.signing[0].clone());
    let out = keys_of(&f.conn, "p", &workbook, &found, &json!({}), Access::Full).unwrap();
    assert_eq!(out["summary"]["signing_material"]["found"], 2000);
    assert_eq!(out["signing_material_truncated"], true);
    assert!(out.to_string().len() <= view::MAX_OUTPUT_BYTES);
}

#[test]
fn the_match_names_the_file_key_that_derives_an_address_the_book_does_not_own() {
    let f = Fixture::new(None);
    let (workbook, found) = f.read();
    let out = matching::match_of(
        &f.conn,
        "p",
        &workbook,
        &found,
        &json!({"types": ["addresses"]}),
        Access::Full,
    )
    .unwrap();
    let by_address = |address: &str| -> Json {
        out["addresses"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["address"] == address)
            .cloned()
            .unwrap()
    };
    assert_eq!(by_address(MASTER_P2WPKH)["derived_by_file_key"], "K1");
    assert_eq!(by_address(MASTER_P2WPKH)["derived_script_type"], "p2wpkh");
    // No derivation geometry leaves the matcher.
    let written = out.to_string();
    for withheld in ["derivation", "address_index", "branch", "m/48h"] {
        assert!(!written.contains(withheld), "{withheld}");
    }
    // Owned by the book: no file key needed.
    assert_eq!(by_address(ZPUB_FIRST)["identify"]["status"], "owned");
    assert!(by_address(ZPUB_FIRST).get("derived_by_file_key").is_none());
    assert!(by_address(&segwit(9)).get("derived_by_file_key").is_none());
    assert_eq!(
        out["summary"]["addresses"]["not_owned_derived_by_file_key"],
        2
    );
}

#[test]
fn a_missing_wallet_is_planned_added_and_then_in_the_book() {
    let f = Fixture::new(None);
    let before = f.conn.total_changes();
    // K2 is already watched; K1 and K3 are not.
    let blocked = f.plan(json!({"wallets": [{"key": "K2"}]}));
    assert_eq!(blocked["ready"], false);
    let blocker = &blocked["wallets"][0]["blockers"][0];
    assert_eq!(blocker["code"], "already_in_book");
    assert_eq!(blocker["wallet"], "Spending");
    let selection = json!({"wallets": [{"key": "K1"}, {"key": "K3", "label": "Tresor 2-of-3"}]});
    let plan = f.plan(selection.clone());
    assert_eq!(f.conn.total_changes(), before, "a plan writes nothing");
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(plan["counts"]["wallets_to_add"], 2);
    assert_eq!(plan["effects"]["contacted_network"], false);
    assert_eq!(plan["reversible"], false);
    let master = &plan["wallets"][0];
    assert_eq!(master["label"], "Wallet 2019 B3");
    assert_eq!(master["script_types"], json!(["p2wpkh"]));
    assert_eq!(master["script_types_basis"], "derived_file_addresses");
    assert_eq!(master["network"], "main");
    assert_eq!(master["found_at"]["cell"], "B3");
    assert_eq!(
        master["first_receive_addresses"],
        json!([{"script_type": "p2wpkh", "address": MASTER_P2WPKH}])
    );
    let multi = &plan["wallets"][1];
    assert_eq!(multi["multisig"]["threshold"], 2);
    assert_eq!(multi["origins"][0]["fingerprint"], "aabbccdd");
    // Not for another plan than the one the book recomputes.
    let mut other = plan.clone();
    other["apply_with"]["plan_digest"] = json!("0".repeat(64));
    let stale = f.apply(selection.clone(), &other).unwrap_err();
    assert_eq!(stale.code, "chat_file_wallets_plan_stale");
    assert_eq!(f.wallets(), ["Spending"]);
    // Applied: two watch-only wallets, nothing synced.
    let receipt = f.apply(selection.clone(), &plan).unwrap();
    assert_clean("receipt", &receipt);
    assert_eq!(receipt["applied"], true, "{receipt}");
    assert_eq!(receipt["synced"], false);
    assert_eq!(receipt["wallets"][0]["wallet"], "Wallet 2019 B3");
    assert_eq!(f.wallets(), ["Spending", "Tresor 2-of-3", "Wallet 2019 B3"]);
    let config: String = f
        .conn
        .query_row(
            "SELECT config_json FROM wallets WHERE label = 'Wallet 2019 B3'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let config: Json = serde_json::from_str(&config).unwrap();
    assert_eq!(config["xpub"], MASTER);
    assert_eq!(config["script_types"], json!(["p2wpkh"]));
    // Applied again: nothing more.
    let mut changed = selection.clone();
    changed["wallets"][0]["account"] = json!("treasury");
    assert!(f.apply(changed, &plan).is_err());
    assert!(f.apply(selection.clone(), &other).is_err());
    let again = f.apply(selection.clone(), &plan).unwrap();
    assert_eq!(again["already_covered"], true, "{again}");
    assert_eq!(again["applied"], false);
    assert!(again.get("wallets").is_none());
    // A replacement with identical settings has no provenance from this plan.
    f.conn
        .execute(
            "UPDATE wallets SET id='replacement' WHERE label='Wallet 2019 B3'",
            [],
        )
        .unwrap();
    assert_eq!(f.apply(selection, &plan).unwrap(), again);
    assert_eq!(f.wallets().len(), 3);
    // Every key of the file is now in the book, and the addresses they
    // derive are the book's own.
    let out = f.keys(json!({}), Access::Full);
    assert_eq!(out["summary"]["keys"]["in_book"], 3, "{out}");
    assert_eq!(out["summary"]["addresses"]["owned_by_book_wallets"], 3);
    assert_eq!(out["summary"]["addresses"]["unexplained"], 1);
}

#[test]
fn approval_binds_the_resolved_account_even_if_a_code_shadows_its_label() {
    let f = Fixture::new(None);
    let add = |code: &str, label: &str| {
        f.conn.execute(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES(?1,'w','p',?1,?2,'asset','2025')",
        [code, label]).unwrap()
    };
    add("reserve", "Savings");
    let selection =
        json!({"wallets": [{"key":"K1","account":"Savings","script_types":["p2wpkh"]}]});
    let plan = f.plan(selection.clone());
    assert_eq!(
        plan["wallets"][0]["resolved_account"],
        json!({"code":"reserve","label":"Savings"})
    );
    add("reserve2", "Savings");
    assert_eq!(
        f.plan(selection.clone())["wallets"][0]["blockers"][0]["code"],
        "ambiguous_account"
    );
    add("savings", "Other");
    assert_eq!(
        f.plan(selection.clone())["wallets"][0]["resolved_account"]["label"],
        "Other"
    );
    assert_eq!(
        f.apply(selection, &plan).unwrap_err().code,
        "chat_file_wallets_plan_stale"
    );
    assert_eq!(f.wallets(), ["Spending"]);
}

#[test]
fn the_plan_refuses_what_cannot_be_added() {
    // A mainnet key in a regtest book.
    let f = Fixture::new(Some("regtest"));
    let plan = f.plan(json!({"wallets": [{"key": "K1"}]}));
    assert_eq!(plan["ready"], false);
    assert_eq!(plan["wallets"][0]["blockers"][0]["code"], "other_network");
    // No such key; a script type the zpub contradicts; the same wallet twice.
    let f = Fixture::new(None);
    let plan = f.plan(json!({"wallets": [
        {"key": "K9"},
        {"key": "K3", "script_types": ["p2tr"]},
        {"key": "K1", "script_types": ["p2tr"], "label": "A"},
        {"key": "K1", "script_types": ["p2tr"], "label": "B"},
    ]}));
    let codes: Vec<Vec<&str>> = plan["wallets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|wallet| {
            wallet["blockers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b["code"].as_str().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        codes,
        [
            vec!["no_such_key"],
            vec!["script_type_conflict"],
            vec![],
            vec!["same_wallet_twice"],
        ]
    );
    // A label the book already has.
    let plan = f.plan(json!({"wallets": [{"key": "K1", "label": "Spending"}]}));
    assert_eq!(plan["wallets"][0]["blockers"][0]["code"], "label_taken");
    // Unknown arguments, and signing material, have no ref to name.
    assert!(key_wallets::plan(
        &f.book(),
        &f.path,
        &json!({"wallets": [{"key": "K1", "descriptor": "x"}]}),
        Access::Full
    )
    .is_err());
    let (_, found) = f.read();
    assert!(found.key("K4").is_none());
    // A blocked plan writes nothing.
    let blocked = f.plan(json!({"wallets": [{"key": "K2"}]}));
    let refused = f.apply(json!({"wallets": [{"key": "K2"}]}), &blocked);
    assert_eq!(refused.unwrap_err().code, "chat_file_wallets_plan_blocked");
    assert_eq!(f.wallets(), ["Spending"]);
}

#[test]
fn a_bare_xpub_without_evidence_needs_its_script_types() {
    let f = Fixture::new(None);
    // A child of the master key derives none of the file's addresses.
    let only = sheet(&[row(1, &[("A", &child(7))])], "");
    let (_temp, path) = written("lonely.xlsx", &xlsx(&[("Keys", "", only)], &[]));
    let plan = key_wallets::plan(
        &f.book(),
        &path,
        &json!({"wallets": [{"key": "K1"}]}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(
        plan["wallets"][0]["blockers"][0]["code"],
        "script_types_needed"
    );
    let plan = key_wallets::plan(
        &f.book(),
        &path,
        &json!({"wallets": [{"key": "K1", "script_types": ["p2wpkh", "p2tr"]}]}),
        Access::Full,
    )
    .unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(
        plan["wallets"][0]["first_receive_addresses"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_restricted_plan_withholds_places_labels_and_addresses() {
    let f = Fixture::new(None);
    let selection = json!({"wallets": [{"key": "K1"}]});
    let full = f.plan(selection.clone());
    let restricted = key_wallets::plan(&f.book(), &f.path, &selection, Access::Restricted).unwrap();
    assert_eq!(restricted["plan_digest"], full["plan_digest"]);
    let shown = restricted.to_string();
    let blocked = key_wallets::plan(
        &f.book(),
        &f.path,
        &json!({"wallets":[{"key":"K2"}]}),
        Access::Restricted,
    )
    .unwrap();
    assert_eq!(
        blocked["wallets"][0]["blockers"][0]["wallet_id"],
        "<withheld>"
    );
    assert_eq!(full["wallets"][0]["resolved_account"]["code"], "treasury");
    for withheld in [
        "\"2019\"",
        "B3",
        MASTER_P2WPKH,
        "Wallet 2019",
        "treasury",
        "Treasury",
    ] {
        assert!(!shown.contains(withheld), "{withheld} in {shown}");
    }
}

#[test]
fn copies_and_ledger_previews_refuse_keys_even_outside_the_selected_table() {
    use crate::file_import::{analysis, attachment};
    for secret in [WORDS, MASTER, MASTER_SIGNING, &test_wif()] {
        let bytes = xlsx(
            &[
                (
                    "Export",
                    "",
                    sheet(&[row(1, &[("A", "Date"), ("B", "Amount")])], ""),
                ),
                ("Backup", "hidden", sheet(&[row(1, &[("A", secret)])], "")),
            ],
            &[],
        );
        let (_temp, path) = written("data.xlsx", &bytes);
        let refusal =
            attachment::with_checked_table::<()>(&path, |_| panic!("copy reached")).unwrap_err();
        assert_eq!(refusal.code, "workbook_contains_wallet_material");
        assert_eq!(
            analysis::analyze(&path, None, 2).unwrap_err().code,
            refusal.code
        );
    }
}

#[test]
fn word_lists_in_grids_and_split_cells_stay_local() {
    let words: Vec<_> = WORDS.split_whitespace().collect();
    for (width, group) in [(4, 1), (2, 6), (1, 3)] {
        let csv = words
            .chunks(group)
            .map(|w| w.join(" "))
            .collect::<Vec<_>>()
            .chunks(width)
            .map(|row| row.join(","))
            .collect::<Vec<_>>()
            .join("\n");
        let (_temp, path) = written("records.csv", csv.as_bytes());
        let workbook = Workbook::read(&path).unwrap();
        let found = Artifacts::extract(&workbook);
        assert!(found.contains_wallet_material(&workbook));
        assert!(view::calculation(&path, &json!({"sheet":1}), Access::Full).is_err());
        for args in [json!({}), json!({"sheet":1})] {
            let data = view::inspect_of(&workbook, &found, &args, Access::Full).unwrap();
            assert!(!data.to_string().contains("abandon"));
        }
        assert!(
            crate::file_import::attachment::with_checked_table::<()>(&path, |_| panic!(
                "copy reached"
            ))
            .is_err()
        );
    }
}

#[test]
fn crossing_word_lists_are_both_masked_and_block_copying() {
    let csv = format!(
        "{}\n{}",
        WORDS.replace(' ', ","),
        "abandon,,,,,,,,,,,\n".repeat(11)
    );
    let (_temp, path) = written("data.csv", csv.as_bytes());
    let workbook = Workbook::read(&path).unwrap();
    let found = Artifacts::extract(&workbook);
    assert!(found.masked_cell(1, 12, 1) && found.masked_cell(1, 1, 12));
    let rows = view::inspect_of(&workbook, &found, &json!({"sheet":1}), Access::Full).unwrap();
    assert!(!rows.to_string().contains("abandon"));
    assert!(
        crate::file_import::attachment::with_checked_table::<()>(&path, |_| panic!("copy reached"))
            .is_err()
    );
}

#[test]
fn a_known_key_does_not_make_another_script_owned() {
    let f = Fixture::new(None);
    let args = json!({"wallets":[{"key":"K1","script_types":["p2tr"]}]});
    f.apply(args.clone(), &f.plan(args)).unwrap();
    let out = f.keys(json!({"scan_to_index": 1}), Access::Full);
    let master = key(&out, "K1");
    assert_eq!(master["book"]["status"], "in_book");
    let address = &master["derives"]["addresses"][0];
    assert_eq!(address["address"], MASTER_P2WPKH);
    assert_eq!(address["matched_book_wallet"], false);
    assert_eq!(
        out["summary"]["addresses"]["derived_by_known_key_without_wallet_match"],
        1
    );
}

#[test]
fn adding_a_second_script_cannot_silently_duplicate_the_first() {
    let f = Fixture::new(None);
    let add = json!({"wallets":[{"key":"K1","script_types":["p2wpkh"],"label":"Original"}]});
    let plan = f.plan(add.clone());
    f.apply(add, &plan).unwrap();
    let overlap = json!({"wallets":[{"key":"K1","script_types":["p2tr","p2wpkh"],"label":"More"}]});
    let plan = f.plan(overlap.clone());
    assert_eq!(plan["ready"], false);
    assert_eq!(
        plan["wallets"][0]["blockers"][0]["code"],
        "overlapping_wallet"
    );
    let before = f.wallets();
    assert!(f.apply(overlap, &plan).is_err());
    assert_eq!(f.wallets(), before);
}

#[test]
fn wallet_plans_compare_derivation_branches_with_the_book_and_each_other() {
    let watched = |key: &str| branches(&json!({"descriptor": format!("wpkh({key})")}));
    let multi = |a: &str, b: &str| {
        branches(
            &json!({"descriptor":format!("wsh(sortedmulti(2,{MASTER}/0/{a},{}/0/{b}))",standard_text(ZPUB))}),
        )
    };
    let ranged = multi("*", "*");
    assert!(intersect(&ranged, &multi("5", "5")));
    assert!(!intersect(&ranged, &multi("5", "7")));
    assert!(!intersect(&multi("5", "7"), &ranged));
    let offset = |index| {
        branches(&json!({"descriptor":
        format!("wsh(sortedmulti(2,{MASTER}/2/*,{MASTER}/2/{index}))")}))
    };
    assert!(intersect(&offset(7), &offset(9)));
    assert!(!intersect(&offset(7), &multi("*", "9")));
    let parent = watched(&format!("{MASTER}/0/*"));
    let child_branch = watched(&format!("{}/*", child(0)));
    assert!(!child_branch.is_empty() && child_branch.is_subset(&parent));
    assert!(!intersect(&parent, &watched(&format!("{}/*", child(2)))));
    // Spending watches /0/* and synthesized /1/* under the zpub encoding.
    let xpub = standard_text(ZPUB);
    let mut rows = ["2/*", "3/*", "1/*", "<1;2>/*", "0/123"]
        .iter()
        .enumerate()
        .map(|(i, path)| row(i + 1, &[("A", &format!("wpkh([aabbccdd]{xpub}/{path})"))]))
        .collect::<Vec<_>>();
    rows.push(row(6, &[("A", &format!("{MASTER}/2/*")), ("B", MASTER)]));
    let sheet = sheet(&rows, "");
    let (_temp, path) = written("paths.xlsx", &xlsx(&[("Paths", "", sheet)], &[]));
    let f = Fixture {
        conn: book(None),
        _temp,
        path,
    };
    let out = f.keys(json!({"scan_to_index": 1}), Access::Full);
    assert_eq!(key(&out, "K1")["book"]["status"], "partial");
    assert_eq!(key(&out, "K3")["book"]["status"], "in_book");
    assert_eq!(key(&out, "K6")["usable"], false);
    assert_eq!(key(&out, "K7")["usable"], true);
    let suffix = f.plan(json!({"wallets": [{"key":"K6","script_types":["p2wpkh"]}]}));
    assert_eq!(suffix["ready"], false);
    assert_eq!(
        suffix["wallets"][0]["blockers"][0]["code"],
        "derivation_requires_descriptor"
    );
    let blocked = f.plan(json!({"wallets": [{"key":"K3"}, {"key":"K4"}, {"key":"K5"}]}));
    assert_eq!(
        blocked["wallets"][0]["blockers"][0]["code"],
        "already_in_book"
    );
    for i in [1, 2] {
        assert_eq!(
            blocked["wallets"][i]["blockers"][0]["code"],
            "overlapping_wallet"
        );
    }
    let selection = json!({"wallets": [{"key":"K1"}, {"key":"K2"}]});
    let plan = f.plan(selection.clone());
    assert_eq!(plan["ready"], true, "{plan}");
    f.apply(selection.clone(), &plan).unwrap();
    let replay = f.plan(selection);
    assert_eq!(
        replay["wallets"][0]["blockers"][0]["code"],
        "already_in_book"
    );
}

#[test]
fn fixed_keys_cannot_duplicate_a_watched_script_or_another_selection() {
    let derived = |root: &str, path: &str| {
        bitcoin::bip32::Xpub::from_str(root)
            .unwrap()
            .derive_pub(
                &bitcoin::secp256k1::Secp256k1::verification_only(),
                &bitcoin::bip32::DerivationPath::from_str(path).unwrap(),
            )
            .unwrap()
    };
    let watched = derived(&standard_text(ZPUB), "m/0/7").public_key;
    let child = derived(MASTER, "m/0/123");
    let csv = format!(
        "wpkh({watched})\nwpkh({MASTER}/0/123)\nwpkh({child})\nwpkh({MASTER}/0/*)\nwpkh({})\nwpkh({MASTER}/<3;3>/1)\n",
        child.public_key
    );
    let (_temp, path) = written("keys.csv", csv.as_bytes());
    let f = Fixture {
        conn: book(None),
        _temp,
        path,
    };
    let plan = f.plan(json!({"wallets":[{"key":"K1"},{"key":"K2"},{"key":"K3"}]}));
    assert_eq!(
        plan["wallets"][0]["blockers"][0]["code"], "overlapping_wallet",
        "{plan}"
    );
    assert_eq!(plan["wallets"][1]["status"], "ready");
    let single = f.plan(json!({"wallets":[{"key":"K6"}]}));
    assert_eq!(single["ready"], true, "{single}");
    assert_eq!(
        plan["wallets"][2]["blockers"][0]["code"],
        "same_wallet_twice"
    );
    let selection = json!({"wallets":[{"key":"K2"}]});
    f.apply(selection.clone(), &f.plan(selection)).unwrap();
    for key in ["K3", "K4", "K5"] {
        let plan = f.plan(json!({"wallets":[{"key":key}]}));
        assert_eq!(
            plan["wallets"][0]["blockers"][0]["code"], "overlapping_wallet",
            "{plan}"
        );
    }
}

#[test]
fn wallet_inference_spends_its_budget_on_selected_keys() {
    let fixed = (0..20)
        .map(|i| format!("wpkh({MASTER}/0/{i})\n"))
        .collect::<String>();
    let (_temp, path) = written("fixed.csv", fixed.as_bytes());
    let found = Artifacts::extract(&Workbook::read(&path).unwrap());
    assert_eq!(found.keys.len(), 20);
    assert!(derive(&found, 20_000, None).skipped.is_empty());
    let mut keys = (1..100).map(child).collect::<Vec<_>>();
    keys.extend([MASTER.to_owned(), MASTER_P2WPKH.to_owned()]);
    let (_temp, path) = written("many.csv", keys.join("\n").as_bytes());
    let f = Fixture {
        conn: book(None),
        _temp,
        path,
    };
    let plan = f.plan(json!({"wallets":[{"key":"K100"}]}));
    assert_eq!(plan["wallets"][0]["script_types"], json!(["p2wpkh"]));
    assert_eq!(plan["ready"], true);
    f.conn
        .execute(
            "UPDATE wallets SET kind='addresses', config_json=?",
            [json!({"addresses":[MASTER_P2WPKH.to_uppercase()]}).to_string()],
        )
        .unwrap();
    let plan = f.plan(json!({"wallets":[{"key":"K100"}]}));
    assert_eq!(
        plan["wallets"][0]["blockers"][0]["code"], "overlapping_wallet",
        "{plan}"
    );
}

#[test]
fn delimited_screen_retains_cross_window_phrases_and_bounded_scans() {
    let csv = format!("{}{}", "123\n".repeat(10), WORDS.replace(' ', "\n"));
    let (_temp, path) = written("words.csv", csv.as_bytes());
    assert!(sensitive_delimited(&path).unwrap());
    let broken = format!("{}wpkh({MASTER}/0/*)", "wpkh(".repeat(20_000));
    assert_eq!(scan(&broken).len(), 1);
    let (_temp, path) = written("wide.csv", ",".repeat(super::super::MAX_COLUMN).as_bytes());
    assert!(Workbook::read(&path).is_err());
}

#[test]
fn overlapping_scripts_in_one_plan_are_blocked_despite_different_order() {
    let f = Fixture::new(None);
    let plan = f.plan(json!({"wallets":[
        {"key":"K1","script_types":["p2tr","p2wpkh"],"label":"One"},
        {"key":"K1","script_types":["p2wpkh","p2tr"],"label":"Two"}
    ]}));
    assert_eq!(plan["ready"], false);
    assert_eq!(
        plan["wallets"][1]["blockers"][0]["code"],
        "same_wallet_twice"
    );
}
