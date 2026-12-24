//! A SQLite book for exchange movement tests: wallets, rows priced at
//! 50,000 EUR/BTC, observations stamped as the wallet's own backend would,
//! and journal processing.
#![allow(dead_code)]
use kassiber_custody::evidence;
use kassiber_envelope::{dict, s};
use kassiber_journals::{
    process::{self, Prebuild, Repairs},
    Refusal,
};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::{params, Connection};
use serde_json::{json, Value};

pub const ADDRESS_A: &str = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4";
pub const ADDRESS_B: &str = "bc1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3qccfmv3";
pub const FOREIGN_SCRIPT: &str = "0014ffffffffffffffffffffffffffffffffffffffff";
pub const INPUT_SCRIPT: &str = "0014eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
pub const BTC: i64 = 100_000_000_000;

pub struct TestPrebuild(pub Value);

impl Prebuild for TestPrebuild {
    fn resolve(&mut self, _: &Connection) -> Result<Value, Refusal> {
        Ok(self.0.clone())
    }
    fn repair(&mut self, _: &Connection, _: &mut Value) -> Result<Repairs, Refusal> {
        Ok(Repairs::default())
    }
    fn price(&mut self, _: &Connection, _: &Value) -> Result<usize, Refusal> {
        Ok(0)
    }
}

pub fn open_book() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let manifest: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/current-schema.json")).unwrap();
    for kind in ["table", "index", "view", "trigger"] {
        for object in manifest["objects"].as_array().unwrap() {
            if object[0].as_str() == Some(kind) {
                conn.execute_batch(object[3].as_str().unwrap()).unwrap();
            }
        }
    }
    seed_scope(&conn);
    conn
}

/// Workspace `w`, profile `p`, both selected.
pub fn seed_scope(conn: &Connection) {
    conn.execute_batch(
        "INSERT OR IGNORE INTO chain_index_clock(id, revision) VALUES(1, 0);
         INSERT INTO workspaces(id,label,created_at) VALUES('w','Home','2026-01-01T00:00:00Z');
         INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,created_at) VALUES('p','w','Main','EUR','generic','2026-01-01T00:00:00Z');",
    )
    .unwrap();
    kassiber_setup::context::execute(
        conn,
        "context.set",
        &dict([("workspace", s("w")), ("profile", s("p"))]),
    )
    .unwrap();
}

pub fn insert_wallet(conn: &Connection, id: &str, label: &str, kind: &str, config: Value) {
    conn.execute(
        "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES(?,'w','p',?,?,?,'2026-01-01T00:00:00Z')",
        params![id, label, kind, config.to_string()],
    )
    .unwrap();
}

/// A row priced at 50,000 EUR/BTC; `txid` names the transaction typed.
#[allow(clippy::too_many_arguments)]
pub fn insert_tx(
    conn: &Connection,
    id: &str,
    wallet_id: &str,
    external_id: &str,
    txid: bool,
    occurred_at: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    kind: &str,
    raw_json: &str,
) {
    let rate = 50_000.0;
    let value = amount_msat as f64 / BTC as f64 * rate;
    conn.execute(
        "INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,external_id_kind,fingerprint,occurred_at,confirmed_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,fiat_price_source,fiat_rate_exact,fiat_value_exact,kind,raw_json,created_at) VALUES(?,'w','p',?,?,?,?,?,?,?,'BTC',?,?,0,'EUR',?,?,'manual',?,?,?,?,'2026-01-01T00:00:00Z')",
        params![
            id,
            wallet_id,
            external_id,
            txid.then_some("txid"),
            format!("fp-{id}"),
            occurred_at,
            occurred_at,
            direction,
            amount_msat,
            fee_msat,
            rate,
            value,
            format!("{rate}"),
            format!("{value:.8}"),
            kind,
            raw_json,
        ],
    )
    .unwrap();
}

/// The wallet's own backend observed the receipt.
pub fn stamp(
    conn: &Connection,
    id: &str,
    wallet_id: &str,
    txid: &str,
    amount_msat: i64,
    raw: &str,
) {
    stamp_observed(conn, id, wallet_id, txid, "inbound", amount_msat, 0, raw);
}

/// The wallet's own backend observed the row: a receipt, or a send with
/// its network fee.
#[allow(clippy::too_many_arguments)]
pub fn stamp_observed(
    conn: &Connection,
    id: &str,
    wallet_id: &str,
    txid: &str,
    direction: &str,
    amount_msat: i64,
    fee_msat: i64,
    raw: &str,
) {
    let row = json!({
        "wallet_id": wallet_id, "external_id": txid, "direction": direction, "asset": "BTC",
        "amount": amount_msat, "fee": fee_msat, "amount_includes_fee": false, "raw_json": raw,
    });
    let graph_hash = evidence::graph_hash(&row["raw_json"]).unwrap().0;
    let quantity_hash = evidence::observed_hash(&row).unwrap().0;
    conn.execute(
        "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES(?,'w','p',?,1,'[\"obs-1\"]','[\"esplora\"]','bitcoin','main','test-rev',?,?,'exact','2026-11-30T12:00:00Z','2026-11-30T12:00:00Z')",
        params![id, wallet_id, graph_hash, quantity_hash],
    )
    .unwrap();
}

pub fn run_journals(conn: &Connection) {
    run_journals_as(conn, "generic", "FIFO");
}

pub fn run_journals_as(conn: &Connection, country: &str, method: &str) {
    let mut prebuild = TestPrebuild(json!({
        "id": "p", "workspace_id": "w", "label": "Main", "fiat_currency": "EUR",
        "tax_country": country, "tax_long_term_days": 365, "gains_algorithm": method,
        "require_coarse_review": 0, "bitcoin_rail_carrying_value": 1,
        "cost_basis_pool_scope": "global", "journal_input_version": 1,
    }));
    let mut seq = 0u64;
    let mut next_id = || {
        seq += 1;
        Ok(format!("id-{seq:06}"))
    };
    process::process(
        conn,
        &mut prebuild,
        "2026-11-30T12:15:31Z",
        &mut next_id,
        &mut |_| {},
        &mut (),
    )
    .unwrap();
}

pub fn rows(conn: &Connection, sql: &str) -> Vec<(String, String, i64)> {
    let mut stmt = conn.prepare(sql).unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// BTC text in msat.
pub fn msat(btc: &str) -> i64 {
    let (whole, frac) = btc.split_once('.').unwrap_or((btc, ""));
    let frac = format!("{frac:0<11}");
    whole.parse::<i64>().unwrap() * BTC + frac.parse::<i64>().unwrap()
}

/// A book directory under the test's temp dir, removed when dropped.
pub struct Scratch(std::path::PathBuf);

impl Scratch {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "kassiber-exchange-txid-{tag}-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Report readiness of the selected book, and its journals' status.
pub fn readiness(conn: &Connection) -> (Py, Py) {
    let (context, active) = kassiber_workspace::readiness::scope(conn, None).unwrap();
    let health = kassiber_workspace::readiness::health(conn, &context, active.as_ref()).unwrap();
    let coverage = kassiber_journals::report_blockers::rates_coverage(
        conn,
        &dict([("limit", Py::Int(10.into()))]),
    )
    .unwrap();
    let journals = kassiber_envelope::get(&health, "journals")
        .and_then(|j| kassiber_envelope::get(j, "status"))
        .cloned()
        .unwrap();
    let snapshot = kassiber_journals::report_blockers::snapshot(conn, health, coverage).unwrap();
    let ready = kassiber_envelope::get(&snapshot, "ready").cloned().unwrap();
    (ready, journals)
}
