//! The projection schema stays complete: every column the loader hands the
//! journal pipeline is classified (dropped columns are named too), and the
//! platform values the exchange rules compare are kept as written. These
//! fail, they never pass silently, when the loader or the engine changes.
#![recursion_limit = "256"]

use kassiber_replay::projection::{section, unclassified};
use kassiber_store::{Book, OpenOptions};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Columns the loader reads that the projection deliberately drops: named
/// here so a new column cannot slip by unclassified.
const DROPPED: &[(&str, &str)] = &[
    ("profile", "ownership_review_counts_json"),
    ("migration_issues", "details_json"),
];

/// Database tables whose every column reaches a snapshot section through
/// `SELECT *` (or an explicit column list that may grow).
const TABLES: &[(&str, &str)] = &[
    ("profile", "profiles"),
    ("transactions", "transactions"),
    ("anchors", "transactions"),
    ("components.header", "custody_components"),
    ("revision_headers", "custody_components"),
    ("components.legs", "custody_component_legs"),
    ("components.allocations", "custody_component_allocations"),
    (
        "components.economic_terms",
        "custody_component_economic_terms",
    ),
    (
        "components.commitments",
        "custody_component_evidence_commitments",
    ),
    ("gap_reviews", "custody_gap_reviews"),
    ("pair_dismissals", "transaction_pair_dismissals"),
    ("migration_issues", "custody_authored_migration_issues"),
    ("book_network.binding", "book_network_bindings"),
];

fn classified(section_name: &str, column: &str) -> bool {
    section(section_name).is_some_and(|schema| schema.iter().any(|(name, _)| *name == column))
        || DROPPED.contains(&(section_name, column))
}

#[test]
fn every_schema_column_of_the_loaded_tables_is_classified() {
    let schema: Value =
        serde_json::from_str(include_str!("../../store/fixtures/current-schema.json")).unwrap();
    let mut columns: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for object in schema["objects"].as_array().unwrap() {
        if object[0] != "table" {
            continue;
        }
        let sql = object[3].as_str().unwrap();
        let body = &sql[sql.find('(').unwrap() + 1..];
        let names = body
            .lines()
            .map(str::trim)
            .filter_map(|line| line.split_whitespace().next())
            .filter(|word| {
                word.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                    && !["unique", "primary", "check", "foreign", "constraint"].contains(word)
            })
            .map(str::to_owned)
            .collect();
        columns.insert(object[1].as_str().unwrap().to_owned(), names);
    }
    let mut missing = Vec::new();
    for (section_name, table) in TABLES {
        for column in &columns[*table] {
            if !classified(section_name, column) {
                missing.push(format!("{section_name}.{column}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "unclassified loaded columns: {missing:?}"
    );
}

/// Load a frozen book's snapshot as the pipeline gets it.
fn snapshot(name: &str) -> Value {
    let root =
        std::env::temp_dir().join(format!("kassiber-coverage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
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
        conn.execute_batch("COMMIT").unwrap();
    }
    let book = Book::open_migrating(&root, OpenOptions::default(), true).unwrap();
    let source =
        kassiber_journals::reproduce::bundle_source(book.connection(), None, None).unwrap();
    let value = serde_json::to_value(&source.snapshot).unwrap();
    drop(book);
    std::fs::remove_dir_all(root).unwrap();
    value
}

#[test]
fn every_field_the_loader_emits_is_classified() {
    let mut missing = BTreeSet::new();
    let mut check = |name: &str, rows: &Value| {
        let rows: Vec<&Value> = match rows {
            Value::Array(rows) => rows.iter().collect(),
            Value::Object(_) => vec![rows],
            _ => vec![],
        };
        let schema = section(name).unwrap_or_else(|| panic!("unclassified section {name}"));
        for row in rows {
            // Recursively, into raw_json, evidence payloads and configuration.
            for path in unclassified(schema, row) {
                let top = path.trim_start_matches('.');
                if !DROPPED.contains(&(name, top)) {
                    missing.insert(format!("{name}{path}"));
                }
            }
        }
    };
    for book in [
        "paired-fee-processed",
        "paired-short-processed",
        "plain-blocked-processed",
        "gaps-10-processed",
        "plain-unchanged",
        "identify-onboarding",
        "legacy-pair-fee-c0a015de",
    ] {
        let snapshot = snapshot(book);
        for (name, value) in snapshot.as_object().unwrap() {
            match name.as_str() {
                "schema_version" | "operation" | "as_of" | "owned_index" | "ownership_warnings" => {
                }
                "anchors" => {
                    for row in value.as_object().unwrap().values() {
                        check("anchors", row);
                    }
                }
                "components" => {
                    for component in value.as_array().unwrap() {
                        for (part, rows) in component.as_object().unwrap() {
                            check(&format!("components.{part}"), rows);
                        }
                    }
                }
                "gap_worklist" => check("gap_worklist.rows", &value["rows"]),
                "book_network" => {
                    for (part, rows) in value.as_object().into_iter().flatten() {
                        check(&format!("book_network.{part}"), rows);
                    }
                }
                other => {
                    assert!(section(other).is_some(), "unclassified section {other}");
                    check(other, value);
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "unclassified loaded fields: {missing:?}"
    );
}

/// The documents the custody interpreters read, with every field they
/// interpret, optional branches included: the graph and confirmation
/// parsers (`custody/src/graph.rs`, `custody/src/confirmation.rs`), the
/// network gate (`custody/src/gates/network.rs`), the Lightning channel
/// interpreter (`custody/src/interpretation/channels.rs`), the reviewed
/// residual reader (`custody/src/quantity/reviewed.rs`) and the loader's
/// configuration facts (`custody/src/snapshot.rs` `validate_loaded`). A
/// field missing from the projection fails here even when no frozen book
/// carries it.
#[test]
fn every_field_the_interpreters_read_in_documents_is_classified() {
    let txid = "4a5e1e4baab89f3a32518a88c31bc87f618f76673e2cc77ab2127b7afdeda33b";
    let raw = serde_json::json!({
        "txid": txid, "hash": txid, "tx_hash": txid, "transaction_hash": txid,
        "chain": "bitcoin", "network": "main", "asset": "BTC", "asset_id": txid,
        "fee": 1, "hex": "00", "raw_hex": "00", "direction": "inbound",
        "_kassiber_verified_chain_observation": true, "custody_native_fee_normalized": true,
        "observer_owned_scripts": ["0014"],
        "status": {"confirmed": true, "block_height": 1, "block_time": 1},
        "history": {"height": 1},
        "_kassiber_electrum_graph": {"kind": "bitcoin_electrum", "version": 2},
        "vin": [{"txid": txid, "vout": 0, "prevout": {"scriptpubkey": "0014", "scriptpubkey_address": "bc1q", "value": 1}}],
        "vout": [{"n": 0, "index": 0, "scriptpubkey": "0014", "script_pubkey": "0014", "address": "bc1q", "value": 1, "value_sats": 1}],
        "inputs": [{"outpoint": format!("{txid}:0"), "script": "0014", "amount": 1}],
        "outputs": [{"script": "0014", "amount_msat": 1}],
        "tx": {"txid": txid},
        "channel_id": "c", "funding_txid": txid, "closing_txid": txid, "sweep_txid": txid,
        "funding_outpoint": format!("{txid}:0"), "outpoint": format!("{txid}:0"),
        "amount_msat": 1, "fee_msat": 1, "funding_amount_msat": 1, "close_balance_msat": 1,
        "payment_hash": txid, "tag": "open",
        "ownership_graph": {"txid": txid, "vin": [{"txid": txid, "vout": 0}], "vout": [{"n": 0, "scriptpubkey": "0014", "value": 1}]},
        "component": {"asset_id": txid, "asset": "LBTC"},
        "_kassiber_provenance": {"import_source": "lnd_adapter"},
        "channel_close_local_sweeps": [{"sweep_txid": txid, "outpoint": format!("{txid}:0")}],
    })
    .to_string();
    let config = serde_json::json!({
        "chain": "bitcoin", "network": "main", "bitcoin_network": "main", "chain_network": "main",
        "chain_instance_id": txid,
        "samourai": {"role": "postmix", "group_id": "g", "section": "postmix"},
    })
    .to_string();
    let evidence = serde_json::json!({
        "review_id": "r", "term_kind": "transaction_pair",
        "residual_classification": {"classification": "retained_custody"},
    })
    .to_string();
    for (name, row) in [
        (
            "transactions",
            serde_json::json!({"raw_json": raw, "config_json": config, "wallet_config_json": config}),
        ),
        (
            "channel_records",
            serde_json::json!({"raw_json": raw, "config_json": config}),
        ),
        ("wallets", serde_json::json!({"config_json": config})),
        (
            "components.header",
            serde_json::json!({"evidence_json": evidence}),
        ),
    ] {
        let missing = unclassified(section(name).unwrap(), &row);
        assert!(missing.is_empty(), "{name}: unclassified {missing:?}");
    }
}

/// Every custodial platform kind the exchange links know survives the
/// projection, so a bundle links (and vetoes) exchange rows as the book did.
#[test]
fn every_exchange_platform_kind_is_a_kept_wallet_kind() {
    let missing: Vec<&str> = kassiber_custody::interpretation::platforms::KINDS
        .into_iter()
        .filter(|kind| !kassiber_replay::projection::WALLET_KINDS.contains(kind))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// A wallet's platform binding crosses in its canonical form only (the
/// loader drops anything else), and that form is kept as written, so a
/// bundle binds the same wallets the book did.
#[test]
fn every_canonical_platform_binding_is_kept_as_written() {
    use kassiber_custody::interpretation::platforms::{BINDING, KINDS};
    for section in ["wallets", "transactions"] {
        for path in [["config_json", BINDING], ["wallet_config_json", BINDING]] {
            if kassiber_replay::projection::class_of(section, &path).is_none() {
                continue;
            }
            for kind in KINDS {
                assert!(
                    kassiber_replay::projection::kept(section, &path, kind),
                    "{section} {path:?} {kind}"
                );
            }
            assert!(!kassiber_replay::projection::kept(
                section, &path, " Kraken "
            ));
        }
        assert!(
            kassiber_replay::projection::class_of(section, &["config_json", BINDING]).is_some()
                || kassiber_replay::projection::class_of(section, &["wallet_config_json", BINDING])
                    .is_some(),
            "{section}"
        );
    }
}

/// The values custody's exchange rules compare raw platform fields against
/// survive as written under every spelling custody's own fold reads
/// (`platforms::fold`), and River's columns under every spelling of the key
/// (`platforms::river_column`). The literal-key scan above cannot see these:
/// their keys are camel case, hyphenated or read through a fold.
#[test]
fn every_platform_value_the_exchange_rules_compare_is_kept_as_written() {
    use kassiber_custody::interpretation::platforms;
    use kassiber_replay::projection::{class_of, kept};
    let raw = |key: &str, value: &str| kept("transactions", &["raw_json", key], value);
    for rail in kassiber_custody::evidence::BINANCE_BITCOIN_RAILS {
        for spelling in [rail.to_owned(), rail.to_lowercase(), format!(" {rail} ")] {
            assert!(raw("network", &spelling), "{spelling:?}");
        }
    }
    for network in [
        "main", " Main", "", "testnet", "signet", "regtest", "liquidv1",
    ] {
        assert!(raw("network", network), "{network:?}");
    }
    for chain in ["bitcoin", "BTC", " onchain", "lbtc", "ln", ""] {
        assert!(raw("chain", chain), "{chain:?}");
    }
    for kind in platforms::BITSTAMP_INTERNAL_TYPES {
        assert!(
            raw("type", kind) && raw("type", &format!(" {kind} ")),
            "{kind}"
        );
    }
    assert!(raw("type", " Send ") || raw("type", "send"));
    assert!(raw("transferType", "0") && raw("transferType", " 0 "));
    assert!(!raw("transferType", "1"));
    for rail in ["bitcoin", " Bitcoin ", "lightning", "internal", ""] {
        assert!(raw("normalized_network", rail), "{rail:?}");
    }
    assert!(raw("_kassiber_time_precision", "day") && raw("_kassiber_time_precision", " Day"));
    for kind in platforms::MOVEMENT_KINDS {
        for spelling in [kind.to_owned(), kind.to_uppercase()] {
            assert!(kept("transactions", &["kind"], &spelling), "{spelling:?}");
        }
    }
    assert!(class_of("transactions", &["raw_json", "txId"]).is_some());
    for column in platforms::RIVER_COLUMNS {
        let title = format!("{}{}", column[..1].to_uppercase(), &column[1..]);
        for key in [
            column.to_owned(),
            column.to_uppercase(),
            title,
            format!(" {column} "),
        ] {
            assert!(
                class_of("transactions", &["raw_json", &key]).is_some(),
                "{key:?}"
            );
        }
    }
    assert!(raw(" METHOD ", "Lightning") && raw("source", "Boltz"));
}
