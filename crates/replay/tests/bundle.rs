//! Replay bundles of frozen processed books: round trip, tampering, the
//! secret floor, and that export writes nothing but the bundle.
use kassiber_journals::service::ReplayGuard;
use kassiber_store::{rusqlite::Connection, Book, OpenOptions};
use serde_json::Value;
use std::path::{Path, PathBuf};

const PASSPHRASE: &str = "replay-test-passphrase";
const TXID: &str = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";
const ADDRESS: &str = "bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq";
const XPUB: &str = "xpub6CUGRUonZSQ4TWtTMmzXdrXDtypWKiKrhko4egpiMZbpiaQL2jkwSB1icqYh2cfDfVxdx4df189oLKnC5fSwqPfgyP3hooxujYzAu3fDVmz";
const BLINDING: &str = "1111111111111111111111111111111111111111111111111111111111111abc";
const SCAN: &str = "2222222222222222222222222222222222222222222222222222222222222def";

fn root(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "kassiber-replay-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    root
}

/// A fresh book holding a frozen book's rows, with `extra` applied while
/// triggers are off, then processed so its journals are current.
fn book(name: &str, extra: &str) -> (PathBuf, Book) {
    let root = root(name);
    drop(Book::create(&root, None).unwrap());
    let rows = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kassiber/tests/data/books")
            .join(format!("{name}.sql")),
    )
    .unwrap();
    {
        let book = Book::open_migrating(&root, OpenOptions::default(), true).unwrap();
        let conn = book.connection();
        conn.set_db_config(
            kassiber_store::rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
            false,
        )
        .unwrap();
        conn.execute_batch("PRAGMA foreign_keys=OFF; BEGIN")
            .unwrap();
        let names: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_stat%'")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for name in names {
            conn.execute_batch(&format!("DELETE FROM \"{name}\""))
                .unwrap();
        }
        conn.execute_batch(&rows).unwrap();
        conn.execute_batch(extra).unwrap();
        conn.execute_batch("COMMIT").unwrap();
    }
    let book = Book::open_migrating(&root, OpenOptions::default(), true).unwrap();
    kassiber_journals::service::process(book.connection(), None, None, &mut |_| {})
        .unwrap()
        .after_reply()
        .unwrap();
    (root, book)
}

/// The fixture's private material: wallet configuration secrets, a backend
/// with credentials, chain identifiers, labels and notes.
fn secrets() -> String {
    format!(
        "UPDATE wallets SET label='Alice Cold Storage', config_json='{{\"descriptor\":\"wpkh([d34db33f/84h/0h/0h]{XPUB}/0/*)\",\"blinding_key\":\"slip77({BLINDING})\",\"silent_payments_scan_key\":\"{SCAN}\",\"backend_url\":\"https://electrum.example.org:50002\"}}' WHERE id='wallet';
         UPDATE transactions SET external_id='{TXID}:1', note='Rent for flat 4B', description='Payment to Bob Builder', counterparty='Carol Example GmbH', raw_json='{{\"txid\": \"{TXID}\", \"address\": \"{ADDRESS}\", \"label\": \"Alice savings\"}}' WHERE id='a';
         INSERT INTO backends(name,kind,url,auth_header,token,notes,created_at,updated_at) VALUES('private-node','electrum','ssl://node.example.org:50002','Basic c2VjcmV0','backend-token-secret','home node','2024','2024');"
    )
}

fn export(conn: &Connection) -> kassiber_replay::Export {
    kassiber_replay::export(
        conn,
        None,
        None,
        PASSPHRASE,
        "2026-11-12T00:00:00+00:00",
        "0.0.0-test",
        &kassiber_transfers::SystemSources,
    )
    .unwrap()
}

fn open(sealed: &[u8]) -> Value {
    serde_json::from_slice(&kassiber_backup::open_with_passphrase(sealed, PASSPHRASE).unwrap())
        .unwrap()
}

/// Reseal `document` with a manifest matching its (edited) parts.
fn reseal(mut document: Value) -> Vec<u8> {
    for part in ["inputs", "outputs"] {
        let text = document["parts"][part].as_str().unwrap().to_owned();
        document["manifest"]["parts"][part] = serde_json::json!({
            "sha256": kassiber_replay::pseudonym::sha256_hex(text.as_bytes()),
            "bytes": text.len(),
        });
    }
    kassiber_backup::seal_with_passphrase(&serde_json::to_vec(&document).unwrap(), PASSPHRASE)
        .unwrap()
}

#[test]
fn an_exported_bundle_verifies_identical_and_holds_no_private_material() {
    let (root, book) = book("paired-fee-processed", &secrets());
    let conn = book.connection();
    let guard = ReplayGuard::capture(conn);
    let files_before = files(&root);
    let exported = export(conn);
    assert!(guard.unchanged(conn), "export wrote to the book");
    assert_eq!(files(&root), files_before, "export wrote a file");
    let manifest = &exported.manifest;
    assert_eq!(manifest["format"], "kassiber.replay-bundle");
    assert_eq!(
        manifest["local_check"]["status"], "identical",
        "{manifest:#}"
    );
    assert_eq!(
        manifest["pseudonymization"]["faithful"], true,
        "{manifest:#}"
    );
    assert!(manifest["counts"]["journal_entries"].as_u64().unwrap() > 0);

    let plaintext = String::from_utf8(
        kassiber_backup::open_with_passphrase(&exported.sealed, PASSPHRASE).unwrap(),
    )
    .unwrap();
    for secret in [
        XPUB,
        &XPUB[4..20],
        "d34db33f",
        "wpkh(",
        "slip77",
        BLINDING,
        SCAN,
        "electrum.example.org",
        "node.example.org",
        "backend-token-secret",
        "c2VjcmV0",
        "private-node",
        "home node",
        TXID,
        ADDRESS,
        "Alice",
        "Bob Builder",
        "Carol",
        "Rent for flat",
        "Treasury",
    ] {
        assert!(!plaintext.contains(secret), "the bundle holds {secret:?}");
    }
    // The ciphertext holds none of it either, nor any plaintext structure.
    assert!(!String::from_utf8_lossy(&exported.sealed).contains("kassiber.replay-bundle"));

    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 20).unwrap();
    assert_eq!(report["status"], "identical", "{report:#}");
    assert_eq!(report["deterministic"], true);
    assert_eq!(report["differing"], 0);
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

fn files(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if !path.to_string_lossy().ends_with("-shm") {
                out.push((path.clone(), entry.metadata().unwrap().len()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn tampered_outputs_and_mutated_inputs_give_precise_diffs_and_corruption_is_refused() {
    let (root, book) = book("paired-fee-processed", "");
    let exported = export(book.connection());
    let document = open(&exported.sealed);

    // A recorded output changed after export.
    let mut tampered = document.clone();
    let mut outputs: Value =
        serde_json::from_str(tampered["parts"]["outputs"].as_str().unwrap()).unwrap();
    let entries = outputs["tables"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|t| t["table"] == "journal_entries")
        .unwrap();
    let row = &mut entries["rows"][0];
    let key = row["key"].as_str().unwrap().to_owned();
    row["columns"]["fiat_value"] = Value::from("999999.99");
    tampered["parts"]["outputs"] = Value::from(serde_json::to_string(&outputs).unwrap());
    let report = kassiber_replay::verify(&reseal(tampered), PASSPHRASE, 5).unwrap();
    assert_eq!(report["status"], "different", "{report:#}");
    assert_eq!(report["differing"], 1);
    let difference = &report["differences"][0];
    assert_eq!(difference["table"], "journal_entries");
    assert_eq!(difference["key"], key.as_str());
    assert_eq!(difference["columns"][0]["column"], "fiat_value");
    assert_eq!(difference["columns"][0]["stored"], "999999.99");

    // An input changed after export: a transaction's amount.
    let mut mutated = document.clone();
    let mut inputs: Value =
        serde_json::from_str(mutated["parts"]["inputs"].as_str().unwrap()).unwrap();
    let transaction = &mut inputs["transactions"][0];
    let amount = transaction["amount"].as_i64().unwrap();
    transaction["amount"] = Value::from(amount + 1_000_000);
    mutated["parts"]["inputs"] = Value::from(serde_json::to_string(&inputs).unwrap());
    let report = kassiber_replay::verify(&reseal(mutated), PASSPHRASE, 5).unwrap();
    assert_eq!(report["status"], "different", "{report:#}");
    assert!(report["differing"].as_u64().unwrap() > 0);

    // A part edited without its manifest digest is corruption, not a diff.
    let mut corrupted = document.clone();
    corrupted["parts"]["outputs"] = Value::from("{\"tables\": []}");
    let sealed =
        kassiber_backup::seal_with_passphrase(&serde_json::to_vec(&corrupted).unwrap(), PASSPHRASE)
            .unwrap();
    let error = kassiber_replay::verify(&sealed, PASSPHRASE, 5).unwrap_err();
    assert_eq!(error.code, "replay_bundle_corrupt");

    // Inputs missing a field the pipeline indexes are corruption, not a
    // crash (checksums updated, so only the content is wrong).
    for field in ["id", "fiat_currency"] {
        let mut malformed = document.clone();
        let mut inputs: Value =
            serde_json::from_str(malformed["parts"]["inputs"].as_str().unwrap()).unwrap();
        inputs["profile"].as_object_mut().unwrap().remove(field);
        malformed["parts"]["inputs"] = Value::from(serde_json::to_string(&inputs).unwrap());
        match kassiber_replay::verify(&reseal(malformed), PASSPHRASE, 5) {
            Err(error) => assert_eq!(error.code, "replay_bundle_corrupt", "{field}"),
            Ok(report) => assert_eq!(report["status"], "refused", "{field}: {report:#}"),
        }
    }

    let error = kassiber_replay::verify(&exported.sealed, "wrong-passphrase", 5).unwrap_err();
    assert_eq!(error.code, "age_decrypt_failed");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn export_refuses_stale_journals_and_short_passphrases() {
    let (root, book) = book("plain-unchanged", "");
    let conn = book.connection();
    let short = kassiber_replay::export(
        conn,
        None,
        None,
        "short",
        "now",
        "0",
        &kassiber_transfers::SystemSources,
    )
    .err()
    .unwrap();
    assert_eq!(short.code, "invalid_passphrase");
    conn.execute_batch("UPDATE profiles SET journal_input_version=journal_input_version+1")
        .unwrap();
    let stale = kassiber_replay::export(
        conn,
        None,
        None,
        PASSPHRASE,
        "now",
        "0",
        &kassiber_transfers::SystemSources,
    )
    .err()
    .unwrap();
    assert_eq!(stale.code, "journals_stale");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn write_new_never_overwrites_and_is_owner_only() {
    let dir = root("write");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("bundle.kassiber-replay");
    kassiber_replay::write_new(&path, b"sealed").unwrap();
    assert_eq!(
        kassiber_replay::write_new(&path, b"other")
            .unwrap_err()
            .code,
        "file_exists"
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"sealed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Pseudonymization keeps the books' numbers: reviewed custody components
/// stay bound and every compared output agrees with the book's own run.
#[test]
fn pseudonymized_runs_reproduce_the_books_own_outputs() {
    for name in [
        "paired-short-processed",
        "plain-blocked-processed",
        "gaps-10-processed",
    ] {
        let (root, book) = book(name, "");
        let exported = export(book.connection());
        let manifest = &exported.manifest;
        assert_eq!(
            manifest["pseudonymization"]["faithful"], true,
            "{name}: {manifest:#}"
        );
        assert_eq!(manifest["local_check"]["status"], "identical", "{name}");
        assert_eq!(
            manifest["stored_check"]["status"], "identical",
            "{name}: {manifest:#}"
        );
        let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 3).unwrap();
        assert_eq!(report["status"], "identical", "{name}: {report:#}");
        drop(book);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// A distinct, letter-bearing 64-hex value per alias.
fn hex(i: u8) -> String {
    format!("c0ffee{i:02x}").repeat(8)
}

/// Review blockers 1–3 and 5: every txid/address/outpoint alias, credentials
/// in embedded documents, authored prose and labels never reach the bundle,
/// while the engine's exact residual markers keep their meaning.
#[test]
fn aliases_credentials_and_authored_text_never_reach_the_bundle() {
    let aliases = [
        "txid",
        "transaction_hash",
        "tx_hash",
        "hash",
        "funding_txid",
        "closing_txid",
        "sweep_txid",
        "payment_hash",
        "preimage",
        "script_pubkey",
    ];
    let mut raw = serde_json::Map::new();
    for (i, alias) in aliases.iter().enumerate() {
        raw.insert((*alias).into(), Value::from(hex(i as u8)));
    }
    raw.insert("outpoint".into(), Value::from(format!("{}:1", hex(20))));
    raw.insert("address".into(), Value::from(ADDRESS));
    raw.insert("password".into(), Value::from("correct-horse"));
    raw.insert("api_key".into(), Value::from("secret_123"));
    raw.insert("memo".into(), Value::from("alice_birthday_gift"));
    let raw = Value::Object(raw).to_string().replace('\'', "''");
    let seed = format!(
        "UPDATE wallets SET label='alice_cold_storage' WHERE id='wallet';
         UPDATE transactions SET raw_json='{raw}', external_id='{}:4', payment_hash='{}', swap_refund_funding_txid='{}', note='rent_for_alice', description='Payment to Bob Builder', counterparty='Carol Example GmbH' WHERE id='a';
         UPDATE custody_components SET change_reason='Alice changed her mind', notes='Bob paid in cash';",
        hex(30),
        hex(31),
        hex(32)
    );
    let (root, book) = book("paired-fee-processed", &seed);
    let exported = export(book.connection());
    let plaintext = String::from_utf8(
        kassiber_backup::open_with_passphrase(&exported.sealed, PASSPHRASE).unwrap(),
    )
    .unwrap();
    let mut secrets: Vec<String> = (0..33u8).map(hex).collect();
    secrets.extend(
        [
            ADDRESS,
            "correct-horse",
            "secret_123",
            "alice_birthday_gift",
            "alice_cold_storage",
            "rent_for_alice",
            "Bob Builder",
            "Carol",
            "Alice changed",
            "Bob paid",
        ]
        .map(str::to_owned),
    );
    for secret in &secrets {
        assert!(
            !plaintext.contains(secret.as_str()),
            "the bundle holds {secret:?}"
        );
    }
    assert_eq!(exported.manifest["pseudonymization"]["faithful"], true);
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap();
    assert_eq!(report["status"], "identical", "{report:#}");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// Review finding 4: a wrong stored figure, the thing the user reports, must
/// travel in the bundle; verify shows it next to the reproduction.
#[test]
fn the_stored_discrepancy_travels_in_the_bundle() {
    let (root, book) = book("paired-fee-processed", "");
    let conn = book.connection();
    let (transaction, wallet): (String, String) = conn
        .query_row(
            "SELECT transaction_id,wallet_id FROM journal_entries WHERE cost_basis_exact IS NOT NULL ORDER BY id LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    conn.execute(
        "UPDATE journal_entries SET cost_basis_exact='99999.99' WHERE transaction_id=? AND wallet_id=? AND cost_basis_exact IS NOT NULL",
        [&transaction, &wallet],
    )
    .unwrap();
    let exported = export(conn);
    assert_eq!(exported.manifest["local_check"]["status"], "different");
    assert_eq!(exported.manifest["stored_check"]["status"], "different");
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap();
    // The bundle reproduces its own computation…
    assert_eq!(report["status"], "identical", "{report:#}");
    // …and shows the stored figure the user saw differing from it.
    let stored = &report["stored"];
    assert_eq!(stored["status"], "different", "{report:#}");
    let difference = &stored["differences"][0];
    assert_eq!(difference["table"], "journal_entries");
    // Identifiers travel as keyed pseudonyms, never as the book's ids.
    assert!(
        difference["transaction_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("id-") && id != transaction),
        "{report:#}"
    );
    assert_eq!(difference["columns"][0]["column"], "cost_basis_exact");
    assert_eq!(difference["columns"][0]["stored"], "99999.99");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// Second review: authored and outside values under fields the pipeline
/// names, unknown codec tags, UUID-shaped and mixed external ids, authored
/// account codes and the word `private` in notes never reach the bundle.
#[test]
fn reviewer_sentinels_never_reach_the_bundle() {
    let txid = hex(40);
    let raw = serde_json::json!({
        "credentials": "SENTINEL_CRED",
        "username": "SENTINEL_USER",
        "in_counterparty": "SENTINEL_IN_CP",
        "out_description": "SENTINEL_OUT_DESC",
        "value": "AT611904300234573201",
        "source_url": "node.private.example:50002",
        "$anything": "SENTINEL_TAG",
        "txid": format!("SENTINEL-ALICE-{txid}"),
    })
    .to_string()
    .replace('\'', "''");
    let seed = format!(
        "INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at) VALUES('acct-x','w','p','SENTINEL_ALICE_ACCOUNT','SENTINEL_ACCOUNT_LABEL','asset','2020');
         UPDATE wallets SET account_id='acct-x' WHERE id='wallet';
         UPDATE transactions SET raw_json='{raw}', external_id='5e471e1a-0000-4000-8000-a11ce0000001' WHERE id='a';
         UPDATE transactions SET external_id='SENTINEL-BOB-{txid}' WHERE id='b';
         UPDATE custody_component_legs SET notes='private' WHERE notes IS NULL;
         UPDATE custody_components SET notes='private';"
    );
    let (root, book) = book("paired-fee-processed", &seed);
    let exported = export(book.connection());
    let plaintext = String::from_utf8(
        kassiber_backup::open_with_passphrase(&exported.sealed, PASSPHRASE).unwrap(),
    )
    .unwrap();
    for secret in [
        "SENTINEL",
        "AT611904300234573201",
        "node.private",
        "credentials\\\"",
        "username\\\"",
        "in_counterparty",
        "out_description",
        "source_url",
        "$anything",
        "5e471e1a",
        txid.as_str(),
        "\"private\"",
        "\\\"private\\\"",
    ] {
        assert!(!plaintext.contains(secret), "the bundle holds {secret:?}");
    }
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap();
    assert_eq!(report["status"], "identical", "{report:#}");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// Second review, D: reports read the REAL monetary columns too. A stored
/// REAL cost basis that disagrees with its exact text travels as a
/// difference.
#[test]
fn a_tampered_real_cost_basis_travels_as_a_stored_difference() {
    let (root, book) = book("paired-fee-processed", "");
    let conn = book.connection();
    let (id, transaction): (String, String) = conn
        .query_row(
            "SELECT id,transaction_id FROM journal_entries WHERE cost_basis IS NOT NULL ORDER BY id LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    conn.execute(
        "UPDATE journal_entries SET cost_basis=cost_basis+1000 WHERE id=?",
        [&id],
    )
    .unwrap();
    let exported = export(conn);
    assert_eq!(exported.manifest["local_check"]["status"], "different");
    assert_eq!(
        exported.manifest["stored_check"]["status"], "different",
        "{:#}",
        exported.manifest
    );
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap();
    let difference = &report["stored"]["differences"][0];
    assert!(
        difference["transaction_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("id-") && id != transaction),
        "{report:#}"
    );
    assert_eq!(difference["columns"][0]["column"], "cost_basis");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// Third review: values that only looked safe (an id-shaped host, an `ln`
/// prefix, uniform hex, an IPv6 address in a time field) never reach the
/// bundle; every kept value is generated from a parsed type.
#[test]
fn generated_values_only_never_copied_book_bytes() {
    let seed = "UPDATE wallets SET config_json='{\"chain\":\"bitcoin\",\"samourai\":{\"role\":\"postmix\",\"group_id\":\"alice.private.example\",\"section\":\"postmix\"}}' WHERE id='wallet';
         UPDATE transactions SET external_id='lnalicesentinelqqqqqqqqqqqqqqqqqqqqqq' WHERE id='a';
         UPDATE transactions SET external_id='aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE id='b';
         UPDATE transactions SET confirmed_at='2001:db8::1' WHERE id='a';
         UPDATE profiles SET require_coarse_review='password=SENTINEL_CREDENTIAL private-sentinel.example:50002 AliceSentinel', bitcoin_rail_carrying_value='SENTINEL_RAIL';";
    let (root, book) = book("paired-fee-processed", seed);
    // Processing stamps its own time; a damaged stamp must not travel either.
    // Written past the profile triggers, which would mark the journals stale.
    let conn = book.connection();
    conn.set_db_config(
        kassiber_store::rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        false,
    )
    .unwrap();
    conn.execute_batch("UPDATE profiles SET last_processed_at='2026-11-12T00:00:00Z SENTINEL_AT'")
        .unwrap();
    conn.set_db_config(
        kassiber_store::rusqlite::config::DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER,
        true,
    )
    .unwrap();
    let exported = export(book.connection());
    // The sealed document (manifest included) and the manifest the caller
    // prints.
    let plaintext = String::from_utf8(
        kassiber_backup::open_with_passphrase(&exported.sealed, PASSPHRASE).unwrap(),
    )
    .unwrap()
        + &exported.manifest.to_string();
    for secret in [
        "SENTINEL",
        "private-sentinel",
        "AliceSentinel",
        "password=",
        "alice.private.example",
        "lnalice",
        "alicesentinel",
        &"a".repeat(64),
        "2001:db8::1",
        "db8::",
    ] {
        assert!(!plaintext.contains(secret), "the bundle holds {secret:?}");
    }
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// Third review, 1: stored output cells go through a closed schema too. A
/// stored calculation with an unknown field or a REAL column holding text
/// refuses the export, naming no value.
#[test]
fn unsafe_stored_output_cells_refuse_the_export_without_values() {
    for (column, value) in [
        (
            "calculation_json",
            "{\"schema_version\": 1, \"engine\": \"kassiber_tax\", \"method\": \"fifo\", \"fragments\": [], \"password\": \"SENTINEL_PW\", \"backend\": \"node.private.example\"}",
        ),
        ("cost_basis", "SENTINEL_REAL"),
    ] {
        let (root, book) = book("paired-fee-processed", "");
        let conn = book.connection();
        let id: String = conn
            .query_row("SELECT id FROM journal_entries WHERE cost_basis IS NOT NULL ORDER BY id LIMIT 1", [], |r| r.get(0))
            .unwrap();
        conn.execute(
            &format!("UPDATE journal_entries SET {column}=?, calculation_compact=NULL WHERE id=?"),
            [value, &id],
        )
        .unwrap();
        let error = kassiber_replay::export(
            conn,
            None,
            None,
            PASSPHRASE,
            "2026-11-14T00:00:00+00:00",
            "0.0.0-test",
            &kassiber_transfers::SystemSources,
        )
        .err()
        .unwrap_or_else(|| panic!("{column}: the export accepted an unsafe stored cell"));
        assert_eq!(error.code, "replay_bundle_unsafe_stored", "{column}: {error:?}");
        let text = format!("{error:?}");
        for secret in ["SENTINEL", "node.private"] {
            assert!(!text.contains(secret), "{column}: {text}");
        }
        drop(book);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Fourth review, 3 and 4: a processed book of every registered country,
/// with the registry's default method, pool scope and currency, exports
/// a bundle that reproduces the book (the export's recomputation is the
/// one `journals process` runs) and verifies identical.
#[test]
fn every_registered_country_default_exports_and_reproduces() {
    kassiber_backup::with_test_work_factor(10, || {
        for country in kassiber_tax_countries::COUNTRIES {
            let fiat = match country.fiat {
                kassiber_tax_countries::Fiat::Fixed(code) => code,
                kassiber_tax_countries::Fiat::Profile => "EUR",
            };
            let seed = format!(
                "UPDATE profiles SET tax_country='{}', gains_algorithm='{}', cost_basis_pool_scope='{}', fiat_currency='{fiat}';",
                country.code, country.default_method, country.default_pool_scope
            );
            let (root, book) = book("paired-fee-processed", &seed);
            let exported = kassiber_replay::export(
                book.connection(),
                None,
                None,
                PASSPHRASE,
                "2026-11-14T00:00:00+00:00",
                "0.0.0-test",
                &kassiber_transfers::SystemSources,
            )
            .unwrap_or_else(|error| panic!("{}: {error:?}", country.code));
            let manifest = &exported.manifest;
            assert_eq!(manifest["tax"]["country"], country.code, "{manifest}");
            assert_eq!(
                manifest["tax"]["gains_algorithm"], country.default_method,
                "{manifest}"
            );
            assert_eq!(
                manifest["stored_check"]["status"], "identical",
                "{}: the bundle's recomputation is not the book's: {manifest}",
                country.code
            );
            let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap();
            assert_eq!(report["status"], "identical", "{}: {report}", country.code);
            drop(book);
            std::fs::remove_dir_all(root).unwrap();
        }
    });
}

/// Fifth review: a `status` held in `raw_json` text keeps both shapes. An
/// explicitly unconfirmed transaction (Esplora's object) still exports
/// faithfully, and a recognized provider status stays itself.
#[test]
fn raw_json_status_survives_as_object_and_as_text() {
    let seed = format!("UPDATE transactions SET external_id='{TXID}', raw_json=json_object('txid', '{TXID}', 'status', json('{{\"confirmed\": false}}')) WHERE id='a';
         UPDATE transactions SET raw_json='{{\"status\": \"transaction.refunded\"}}' WHERE id='b';");
    let (root, book) = book("paired-fee-processed", &seed);
    let exported = kassiber_replay::export(
        book.connection(),
        None,
        None,
        PASSPHRASE,
        "2026-11-14T00:00:00+00:00",
        "0.0.0-test",
        &kassiber_transfers::SystemSources,
    )
    .unwrap_or_else(|error| panic!("an unconfirmed transaction refused the export: {error:?}"));
    assert_eq!(exported.manifest["stored_check"]["status"], "identical");
    let document = open(&exported.sealed);
    let inputs: Value =
        serde_json::from_str(document["parts"]["inputs"].as_str().unwrap()).unwrap();
    let raws: Vec<Value> = inputs["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["raw_json"].as_str())
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect();
    assert!(
        raws.iter()
            .any(|raw| raw["status"] == serde_json::json!({"confirmed": false})),
        "{raws:?}"
    );
    assert!(
        raws.iter()
            .any(|raw| raw["status"] == "transaction.refunded"),
        "{raws:?}"
    );
    assert_eq!(
        kassiber_replay::verify(&exported.sealed, PASSPHRASE, 5).unwrap()["status"],
        "identical"
    );
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// One promotion-eligible custody gap (a Samourai wallet's send and its
/// later return): the run holds both legs for review.
const ELIGIBLE_GAP: &str = "DELETE FROM transactions WHERE id IN ('return-001','return-002'); UPDATE transactions SET amount=599000000000 WHERE id='return-000'; UPDATE wallets SET kind='samourai' WHERE id='wallet-a'; UPDATE transactions SET privacy_boundary=NULL WHERE id='source'; DELETE FROM wallets WHERE id IN ('destination-1','destination-2'); UPDATE wallets SET label='Destination' WHERE id='destination-0';";

fn quarantine_reasons(conn: &Connection) -> Vec<String> {
    conn.prepare(
        "SELECT reason || ':' || detail_json FROM journal_quarantines ORDER BY transaction_id",
    )
    .unwrap()
    .query_map([], |row| row.get(0))
    .unwrap()
    .collect::<Result<_, _>>()
    .unwrap()
}

/// A dismissed gap candidate stays dismissed in the projected run: the
/// review is rebound to the candidate the pseudonymized ids derive, so the
/// bundle reproduces the book (no hold the book's own run suppressed).
#[test]
fn a_dismissed_gap_candidate_stays_dismissed_in_the_bundle() {
    use kassiber_pyjson::Value as Py;
    let (root, book) = book("gaps-10-processed", ELIGIBLE_GAP);
    let conn = book.connection();
    assert!(
        quarantine_reasons(conn)
            .iter()
            .any(|r| r.contains("custody_gap_review_required")),
        "the fixture holds a gap for review"
    );
    let scope = kassiber_transfers::Scope {
        workspace_id: "ws-1",
        profile_id: "profile-1",
    };
    let listed = kassiber_transfers::execute(
        conn,
        &scope,
        "transfers.gaps.list",
        &kassiber_envelope::dict::<&str>([]),
    )
    .unwrap();
    let gaps = match kassiber_envelope::get(&listed, "gaps") {
        Some(Py::List(items)) => items.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(gaps.len(), 1, "{listed:?}");
    let gap_id = kassiber_envelope::get(&gaps[0], "gap_id").unwrap().clone();
    let version: i64 = conn
        .query_row(
            "SELECT journal_input_version FROM profiles WHERE id='profile-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    kassiber_transfers::execute(
        conn,
        &scope,
        "transfers.gaps.apply",
        &kassiber_envelope::dict([
            ("action", kassiber_envelope::s("dismiss")),
            ("gap_id", gap_id),
            ("reason", kassiber_envelope::s("not a custody gap")),
            ("expected_input_version", Py::Int(version.into())),
        ]),
    )
    .unwrap();
    kassiber_journals::service::process(conn, None, None, &mut |_| {})
        .unwrap()
        .after_reply()
        .unwrap();
    assert!(
        !quarantine_reasons(conn)
            .iter()
            .any(|r| r.contains("custody_gap_review_required")),
        "the dismissal suppresses the hold in the book"
    );
    let exported = kassiber_replay::export(
        conn,
        None,
        None,
        PASSPHRASE,
        "2026-11-12T00:00:00+00:00",
        "0.0.0-test",
        &kassiber_transfers::SystemSources,
    )
    .unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(exported.manifest["pseudonymization"]["faithful"], true);
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 3).unwrap();
    assert_eq!(report["status"], "identical", "{report:#}");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// The engine breaks ties between equal-time rows by id (the Austrian
/// regime tracker depletes Alt/Neu availability in that order), so the
/// projected ids keep the original ids' relative order: a random key must
/// never reorder same-time disposals and change the books' figures.
#[test]
fn projected_ids_keep_the_original_order() {
    let (root, book) = book("paired-short-processed", "");
    let conn = book.connection();
    let originals: Vec<(String, String)> = conn
        .prepare("SELECT id, direction || ':' || amount || ':' || substr(occurred_at,1,10) FROM transactions")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(originals.len() >= 7);
    for _ in 0..3 {
        let exported = export(conn);
        let document = open(&exported.sealed);
        let inputs: Value =
            serde_json::from_str(document["parts"]["inputs"].as_str().unwrap()).unwrap();
        let projected: Vec<(String, String)> = inputs["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let occurred = row["occurred_at"].as_str().unwrap();
                (
                    row["id"].as_str().unwrap().to_owned(),
                    format!(
                        "{}:{}:{}",
                        row["direction"].as_str().unwrap(),
                        row["amount"],
                        &occurred[..10]
                    ),
                )
            })
            .collect();
        let id_of = |key: &str| {
            let found: Vec<&String> = projected
                .iter()
                .filter(|(_, k)| k == key)
                .map(|(id, _)| id)
                .collect();
            assert_eq!(found.len(), 1, "{key}: {projected:?}");
            found[0].clone()
        };
        let mut by_original = originals.clone();
        by_original.sort();
        let order: Vec<String> = by_original.iter().map(|(_, key)| id_of(key)).collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted, "projected ids reorder the originals");
    }
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// A Bitstamp Lightning withdrawal whose hash a generic file reported, and
/// the BTCPay payment ledger's payment naming the same hash (bound to the
/// sync's stored record): the link survives pseudonymization, so the
/// projected book books the same transfer.
const LIGHTNING_PAIR: &str = "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
    ('w-x','w','p','Exchange','bitstamp','{}','2020'),
    ('w-pay','w','p','Shop','custom','{\"sync_source\": \"btcpay\", \"store_id\": \"shop\", \"source_mode\": \"payments\", \"payment_method_ids\": [\"BTC-LN\"]}','2020');
INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,payment_hash,payment_hash_source,created_at) VALUES
    ('x-buy','w','p','w-x','bitstamp:buy','fp-x-buy','2024-03-01T10:00:00Z','2024-03-01T10:00:00Z','inbound','BTC',1000000000,0,0,'EUR',50000,500,'manual','50000','500','buy','{}',NULL,NULL,'2020'),
    ('x-out','w','p','w-x','bitstamp:out','fp-x-out','2024-03-02T10:00:00Z','2024-03-02T10:00:00Z','outbound','BTC',500000000,0,0,'EUR',50000,250,'manual','50000','250','withdrawal','{}','ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12','generic_ledger','2020'),
    ('pay-in','w','p','w-pay','btcpay:shop:pay','fp-pay-in','2024-03-02T10:00:01Z','2024-03-02T10:00:01Z','inbound','BTC',500000000,0,0,'EUR',50000,250,'manual','50000','250','deposit','{\"record_type\": \"payment\", \"source\": \"btcpay_payment_ledger\", \"stable_key\": \"btcpay:shop:pay\", \"store_id\": \"shop\"}','ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12','btcpay','2020');
INSERT INTO btcpay_provenance_records(id,workspace_id,profile_id,store_id,record_type,stable_key,payment_hash,created_at,updated_at) VALUES('rec-pay','w','p','shop','payment','btcpay:shop:pay','ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12','2020','2020');
INSERT INTO import_batches(id,workspace_id,profile_id,wallet_id,source_format,imported_at) VALUES('b-x','w','p','w-x','generic_ledger','2020');
INSERT INTO import_batch_transactions(batch_id,transaction_id) VALUES('b-x','x-buy'),('b-x','x-out');";

#[test]
fn a_payment_hash_link_reproduces_in_the_bundle() {
    let (root, book) = book("plain-blocked-processed", LIGHTNING_PAIR);
    let conn = book.connection();
    let links: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM journal_custody_decisions WHERE reason = 'exchange_lightning_hash' AND source_transaction_id = 'x-out' AND target_transaction_id = 'pay-in'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(links, 1);
    let exported = export(conn);
    let manifest = &exported.manifest;
    assert_eq!(
        manifest["pseudonymization"]["faithful"], true,
        "{manifest:#}"
    );
    assert_eq!(
        manifest["local_check"]["status"], "identical",
        "{manifest:#}"
    );
    let report = kassiber_replay::verify(&exported.sealed, PASSPHRASE, 3).unwrap();
    assert_eq!(report["status"], "identical", "{report:#}");
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// One row in the frozen books' column layout, priced at 50,000 EUR/BTC.
#[allow(clippy::too_many_arguments)]
fn coinbase_row(
    id: &str,
    wallet: &str,
    external: (&str, bool),
    at: &str,
    direction: &str,
    amount: i64,
    fee: i64,
    kind: &str,
    raw: &str,
) -> String {
    let value = amount as f64 / 100_000_000_000.0 * 50_000.0;
    format!(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at) VALUES('{id}','w','p','{wallet}','{}',{},'fp-{id}','{at}','{at}','{direction}','BTC',{amount},{fee},0,'EUR',50000.0,{value},'manual','50000','{value:.8}','{kind}','{}','2026-01-01T00:00:00Z');",
        external.0,
        if external.1 { "'txid'" } else { "NULL" },
        raw.replace('\'', "''"),
    )
}

/// A Coinbase wallet that bought 1 BTC, a send of 0.5 BTC (its network fee
/// apart, no hash) that the owner's address wallet received 30 minutes
/// later, and a send to another Coinbase user. The book links the first by
/// amount and time and books the second as a disposal; the pseudonymized
/// run must read both the same way, so the bundle reproduces the book.
#[test]
fn a_linked_and_an_internal_coinbase_send_reproduce_in_the_bundle() {
    const RECEIPT: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
    const OWNED: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
    const ADDRESS: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    let btc = 100_000_000_000_i64;
    let receipt = serde_json::json!({
        "txid": RECEIPT,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": RECEIPT.chars().rev().collect::<String>(), "vout": 0,
                 "prevout": {"scriptpubkey": "0014eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": OWNED, "value": btc / 2 / 1_000},
            {"scriptpubkey": "0014ffffffffffffffffffffffffffffffffffffffff", "value": 1_000_000},
        ]
    })
    .to_string();
    let observed = serde_json::json!({
        "wallet_id": "wallet-a", "external_id": RECEIPT, "direction": "inbound", "asset": "BTC",
        "amount": btc / 2, "fee": 0, "amount_includes_fee": false, "raw_json": receipt,
    });
    let graph_hash = kassiber_custody::evidence::graph_hash(&observed["raw_json"])
        .unwrap()
        .0;
    let quantity_hash = kassiber_custody::evidence::observed_hash(&observed)
        .unwrap()
        .0;
    let linked = r#"{"id": "s-1", "type": "send", "status": "completed", "network": {"status": "confirmed", "name": "bitcoin", "transaction_fee": {"amount": "0.0001", "currency": "BTC"}}, "to": {"resource": "bitcoin_address"}}"#;
    let internal = r#"{"id": "s-2", "type": "send", "status": "completed", "network": {"status": "off_blockchain", "name": "bitcoin"}, "to": {"id": "u", "resource": "user"}, "normalized_network": "internal"}"#;
    let mut extra = String::from(
        "DELETE FROM transactions; DELETE FROM wallets; DELETE FROM chain_observation_provenance;
         DELETE FROM journal_entries; DELETE FROM journal_quantity_postings; DELETE FROM journal_quantity_balances;
         DELETE FROM journal_tax_summary; DELETE FROM journal_wallet_holdings; DELETE FROM journal_account_holdings;
         DELETE FROM journal_custody_gap_inputs; DELETE FROM chain_index_dirty;",
    );
    extra.push_str(&format!(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
           ('wallet-cb','w','p','Coinbase','coinbase','{{\"chain\": \"bitcoin\", \"network\": \"main\"}}','2020'),
           ('wallet-a','w','p','Wallet A','address','{{\"chain\": \"bitcoin\", \"network\": \"main\", \"addresses\": [\"{ADDRESS}\"]}}','2020');"
    ));
    for row in [
        coinbase_row(
            "cb-buy",
            "wallet-cb",
            ("coinbase:buy", false),
            "2026-01-02T10:00:00Z",
            "inbound",
            btc,
            0,
            "buy",
            "{}",
        ),
        coinbase_row(
            "cb-send",
            "wallet-cb",
            ("coinbase:s-1", false),
            "2026-02-01T10:00:00Z",
            "outbound",
            btc / 2,
            btc / 10_000,
            "withdrawal",
            linked,
        ),
        coinbase_row(
            "cb-user",
            "wallet-cb",
            ("coinbase:s-2", false),
            "2026-02-02T10:00:00Z",
            "outbound",
            btc / 10,
            0,
            "withdrawal",
            internal,
        ),
        coinbase_row(
            "in-a",
            "wallet-a",
            (RECEIPT, true),
            "2026-02-01T10:30:00Z",
            "inbound",
            btc / 2,
            0,
            "deposit",
            &receipt,
        ),
    ] {
        extra.push_str(&row);
    }
    extra.push_str(&format!(
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('in-a','w','p','wallet-a',1,'[\"obs-1\"]','[\"esplora\"]','bitcoin','main','test-rev','{graph_hash}','{quantity_hash}','exact','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z');"
    ));
    let (root, book) = book("plain-unchanged", &extra);
    let conn = book.connection();
    let links: Vec<(String, String)> = conn
        .prepare("SELECT source_transaction_id, target_transaction_id FROM journal_custody_decisions WHERE reason='exchange_amount_time_unique'")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(links, [("cb-send".to_owned(), "in-a".to_owned())]);
    assert!(
        quarantine_reasons(conn).is_empty(),
        "{:?}",
        quarantine_reasons(conn)
    );
    let disposed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM journal_entries WHERE transaction_id='cb-user' AND entry_type='disposal'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(disposed, 1);
    let exported = export(conn);
    assert_eq!(exported.manifest["local_check"]["status"], "identical");
    assert_eq!(
        exported.manifest["stored_check"]["status"], "identical",
        "{:#}",
        exported.manifest
    );
    // The projected rows keep what custody reads of Coinbase's objects.
    let document = open(&exported.sealed);
    let inputs: Value =
        serde_json::from_str(document["parts"]["inputs"].as_str().unwrap()).unwrap();
    let raws: Vec<Value> = inputs["transactions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["raw_json"].as_str())
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect();
    assert!(
        raws.iter().any(|raw| raw["network"]["name"] == "bitcoin"
            && raw["network"]["status"] == "confirmed"
            && raw["network"]["transaction_fee"]["amount"] == "0.0001"
            && raw["type"] == "send"
            && raw["status"] == "completed"),
        "{raws:?}"
    );
    assert!(
        raws.iter()
            .any(|raw| raw["network"]["status"] == "off_blockchain"
                && raw["to"]["resource"] == "user"
                && raw["normalized_network"] == "internal"),
        "{raws:?}"
    );
    assert_eq!(
        kassiber_replay::verify(&exported.sealed, PASSPHRASE, 3).unwrap()["status"],
        "identical"
    );
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}

/// A Bitstamp withdrawal without a txid naming `named` as its address, and
/// wallet A's observed receipt of exactly its amount 30 minutes later, paid
/// to `ADDRESS`: SQL to add to a frozen book.
fn exchange_rows(named: &str) -> String {
    let platform = if named.is_empty() {
        serde_json::json!({"type": "1"})
    } else {
        serde_json::json!({"type": "1", "_kassiber_address": named})
    };
    platform_rows("bitstamp", &platform)
}

/// The receipt's txid in [`platform_rows`].
const RECEIPT_TXID: &str = "e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7";

/// A withdrawal without a typed txid from a wallet of platform `kind` whose
/// raw object is `platform`, and wallet A's observed receipt of exactly its
/// amount 30 minutes later, paid to `ADDRESS`: SQL to add to a frozen book.
fn platform_rows(kind: &str, platform: &Value) -> String {
    let platform = platform.to_string().replace('\'', "''");
    let script = kassiber_custody::interpretation::destination::resolve(ADDRESS)
        .unwrap()
        .script;
    let txid = RECEIPT_TXID;
    let raw = serde_json::json!({
        "txid": txid,
        "status": {"confirmed": true, "block_height": 840000},
        "vin": [{"txid": "e8".repeat(32), "vout": 0,
                 "prevout": {"scriptpubkey": "0014eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", "value": 90_000_000}}],
        "vout": [
            {"scriptpubkey": script, "value": 50_000_000},
            {"scriptpubkey": "0014ffffffffffffffffffffffffffffffffffffffff", "value": 39_000_000},
        ]
    })
    .to_string();
    let row = serde_json::json!({
        "wallet_id": "w-a", "external_id": txid, "direction": "inbound", "asset": "BTC",
        "amount": 50_000_000_000_i64, "fee": 0, "amount_includes_fee": false, "raw_json": raw,
    });
    let graph = kassiber_custody::evidence::graph_hash(&row["raw_json"])
        .unwrap()
        .0;
    let quantity = kassiber_custody::evidence::observed_hash(&row).unwrap().0;
    let columns = "id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at";
    format!(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES
           ('w-x','w','p','Platform','{kind}','{{\"chain\": \"bitcoin\", \"network\": \"main\"}}','2020'),
           ('w-a','w','p','Wallet A','address','{{\"chain\": \"bitcoin\", \"network\": \"main\", \"addresses\": [\"{ADDRESS}\"]}}','2020');
         INSERT INTO transactions({columns}) VALUES
           ('x-buy','w','p','w-x','x:buy',NULL,'fp-x-buy','2026-01-02T10:00:00Z','2026-01-02T10:00:00Z','inbound','BTC',100100000000,0,0,'EUR',50000.0,50050.0,'manual','50000','50050.00000000','buy','{{\"type\": \"2\"}}','2020'),
           ('x-out','w','p','w-x','x:out',NULL,'fp-x-out','2026-02-01T10:00:00Z','2026-02-01T10:00:00Z','outbound','BTC',50000000000,10000000,0,'EUR',50000.0,25000.0,'manual','50000','25000.00000000','withdrawal','{platform}','2020'),
           ('a-in','w','p','w-a','{txid}','txid','fp-a-in','2026-02-01T10:30:00Z','2026-02-01T10:30:00Z','inbound','BTC',50000000000,0,0,'EUR',50000.0,25000.0,'manual','50000','25000.00000000','deposit','{raw}','2020');
         INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('a-in','w','p','w-a',1,'[\"obs-1\"]','[\"esplora\"]','bitcoin','main','test-rev','{graph}','{quantity}','exact','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z');
         UPDATE profiles SET journal_input_version = journal_input_version + 1;"
    )
}

/// The named-address veto decides on the projected bundle exactly as on the
/// book: a marker naming the receipt's address links (the address and the
/// output script map to one pseudonym), one naming another address does
/// not, and both bundles reproduce the book's own outputs.
#[test]
fn a_named_address_decides_alike_in_the_bundle() {
    let other = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    for (named, links) in [
        ("", true),
        (ADDRESS, true),
        (other, false),
        ("not an address", false),
    ] {
        let (root, book) = book("plain-unchanged", &exchange_rows(named));
        let linked: i64 = book
            .connection()
            .query_row(
                "SELECT COUNT(*) FROM journal_custody_decisions WHERE reason = 'exchange_amount_time_unique'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked == 1, links, "{named}");
        let exported = kassiber_replay::export(
            book.connection(),
            None,
            None,
            PASSPHRASE,
            "2026-11-12T00:00:00+00:00",
            "0.0.0-test",
            &kassiber_transfers::SystemSources,
        )
        .unwrap_or_else(|error| panic!("{named}: {error:?}"));
        let manifest = &exported.manifest;
        assert_eq!(
            manifest["pseudonymization"]["faithful"], true,
            "{named}: {manifest:#}"
        );
        assert_eq!(manifest["stored_check"]["status"], "identical", "{named}");
        let document = open(&exported.sealed);
        let inputs = document["parts"]["inputs"].as_str().unwrap();
        assert!(
            !inputs.contains(ADDRESS) && !inputs.contains(other),
            "{named}"
        );
        if named == ADDRESS {
            assert!(inputs.contains("kassiber-script:main:"), "{named}");
        }
        drop(book);
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// The values custody's exchange rules compare raw platform fields against
/// survive the projection as written, River's columns under any spelling,
/// so a projected bundle links (or refuses) each withdrawal exactly as the
/// book did and the export stays faithful: Binance's rails, `transferType`
/// and `txId`, Bitstamp's internal types, River's rail and address columns.
#[test]
fn platform_rails_and_columns_decide_alike_in_the_bundle() {
    let other = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    let cases = [
        ("bitstamp", serde_json::json!({"type": "1"}), true),
        ("bitstamp", serde_json::json!({"type": "14"}), false),
        ("bitstamp", serde_json::json!({"type": " 35 "}), false),
        ("binance", serde_json::json!({"network": "BTC"}), true),
        ("binance", serde_json::json!({"network": "SEGWITBTC"}), true),
        (
            "binance",
            serde_json::json!({"network": "LIGHTNING"}),
            false,
        ),
        (
            "binance",
            serde_json::json!({"network": "BTC", "transferType": 0}),
            true,
        ),
        (
            "binance",
            serde_json::json!({"network": "BTC", "transferType": " 0"}),
            true,
        ),
        (
            "binance",
            serde_json::json!({"network": "BTC", "transferType": 1}),
            false,
        ),
        (
            "binance",
            serde_json::json!({"network": "BTC", "transferType": "1"}),
            false,
        ),
        (
            "binance",
            serde_json::json!({"network": "BTC", "txId": RECEIPT_TXID, "txid": RECEIPT_TXID}),
            true,
        ),
        ("river", serde_json::json!({" METHOD ": "Lightning"}), false),
        ("river", serde_json::json!({"method": "Bitcoin"}), true),
        ("river", serde_json::json!({"DESTINATION": other}), false),
        ("river", serde_json::json!({"destination": ADDRESS}), true),
    ];
    kassiber_backup::with_test_work_factor(10, || {
        for (kind, platform, links) in cases {
            let case = format!("{kind} {platform}");
            let (root, book) = book("plain-unchanged", &platform_rows(kind, &platform));
            let linked: i64 = book
                .connection()
                .query_row(
                    "SELECT COUNT(*) FROM journal_custody_decisions WHERE source_transaction_id = 'x-out' AND reason IN ('exchange_amount_time_unique', 'exchange_txid_exact')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                linked == 1,
                links,
                "{case}: {:?}",
                quarantine_reasons(book.connection())
            );
            let exported = export(book.connection());
            let manifest = &exported.manifest;
            assert_eq!(
                manifest["pseudonymization"]["faithful"], true,
                "{case}: {manifest:#}"
            );
            assert_eq!(manifest["stored_check"]["status"], "identical", "{case}");
            assert_eq!(
                kassiber_replay::verify(&exported.sealed, PASSPHRASE, 3).unwrap()["status"],
                "identical",
                "{case}"
            );
            let document = open(&exported.sealed);
            let inputs = document["parts"]["inputs"].as_str().unwrap();
            assert!(
                !inputs.contains(ADDRESS) && !inputs.contains(other),
                "{case}"
            );
            drop(book);
            std::fs::remove_dir_all(root).unwrap();
        }
    });
}

/// Both sides of a residual review must reproduce without disclosing
/// outpoints or the owner's answer note.
#[test]
fn shared_transaction_and_answer_reproduce_in_the_bundle() {
    use kassiber_transfers::shared_answers::{self, Answer};
    const OWNED: &str = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
    const ADDRESS: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
    let parent = "fa".repeat(32);
    let peer = "eb".repeat(32);
    let raw = serde_json::json!({
        "txid": TXID, "privacy_boundary":"collaborative", "component":{"fee_attribution":"implicit_wallet_delta"},
        "vin":[{"txid":parent,"vout":0,"prevout":{"scriptpubkey":OWNED,"value":1_000_000}}, {"txid":peer,"vout":1}],
        "vout":[{"n":0,"scriptpubkey":OWNED,"value":999_700},{"n":1,"scriptpubkey":"0014ffffffffffffffffffffffffffffffffffffffff","value":999_700}]
    }).to_string();
    let observation = serde_json::json!({
        "wallet_id":"wallet","external_id":TXID,"direction":"outbound","asset":"BTC",
        "amount":300_000,"fee":0,"amount_includes_fee":false,"raw_json":raw,
    });
    let graph_hash = kassiber_custody::evidence::graph_hash(&observation["raw_json"])
        .unwrap()
        .0;
    let quantity_hash = kassiber_custody::evidence::observed_hash(&observation)
        .unwrap()
        .0;
    let mut extra=format!("DELETE FROM transactions;
        UPDATE wallets SET kind='address',config_json='{{\"chain\":\"bitcoin\",\"network\":\"main\",\"addresses\":[\"{ADDRESS}\"]}}' WHERE id='wallet';");
    extra.push_str(&coinbase_row(
        "buy",
        "wallet",
        ("buy-book", false),
        "2026-01-02T10:00:00Z",
        "inbound",
        1_000_000_000,
        0,
        "buy",
        "{}",
    ));
    extra.push_str(&coinbase_row(
        "mix",
        "wallet",
        (TXID, true),
        "2026-01-03T10:00:00Z",
        "outbound",
        300_000,
        0,
        "withdrawal",
        &raw,
    ));
    extra.push_str(&format!("UPDATE transactions SET privacy_boundary='collaborative' WHERE id='mix';
        INSERT INTO chain_observation_provenance VALUES('mix','w','p','wallet',1,'[\"obs-1\"]','[\"bitcoinrpc\"]','bitcoin','main','test-rev','{graph_hash}','{quantity_hash}','implicit_wallet_delta','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z');"));
    let (root, book) = book("plain-unchanged", &extra);
    let conn = book.connection();
    let holds = quarantine_reasons(conn);
    assert!(
        holds
            .iter()
            .any(|reason| reason.starts_with("shared_transaction_residual_unclassified:")),
        "{holds:?}"
    );
    let check = || {
        let bundle = export(conn);
        assert_eq!(
            bundle.manifest["stored_check"]["status"], "identical",
            "{:#}",
            bundle.manifest
        );
        let document = open(&bundle.sealed).to_string();
        for secret in [TXID, &parent, &peer, "Private answer note"] {
            assert!(!document.contains(secret));
        }
        assert_eq!(
            kassiber_replay::verify(&bundle.sealed, PASSPHRASE, 3).unwrap()["status"],
            "identical"
        );
    };
    check();
    let lock = kassiber_store::WriteLock::begin(conn, "answer").unwrap();
    shared_answers::append(
        &lock,
        &kassiber_transfers::Scope {
            workspace_id: "w",
            profile_id: "p",
        },
        &Answer {
            txid: TXID.into(),
            own_inputs: vec![format!("{parent}:0")],
            own_outputs: vec![format!("{TXID}:0")],
            residual_msat: 300_000,
            classification: "service_fee".into(),
            total_fee_msat: None,
            payment_msat: Some(200_000),
            note: Some("Private answer note".into()),
        },
        &kassiber_transfers::SystemSources,
    )
    .unwrap();
    lock.commit().unwrap();
    kassiber_journals::service::process(conn, None, None, &mut |_| {})
        .unwrap()
        .after_reply()
        .unwrap();
    assert!(
        quarantine_reasons(conn).is_empty(),
        "{:?}",
        quarantine_reasons(conn)
    );
    check();
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
}
