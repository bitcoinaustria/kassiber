//! The coins of a BTCPay store's on-chain wallet: what the server listed as
//! unspent at the last sync (docs/reference/backends.md#coins-of-a-btcpay-wallet).
//!
//! They are shown and nothing else. They live apart from `wallet_utxos`
//! (opt-in `btcpay_coins` tables), whose rows are ownership evidence for the
//! journals: a server's list must not change what a book owns or owes.
use super::Result;
use crate::publication::row::{field, first, rows};
use kassiber_chain::btcpay::{normalize, payment_methods as methods};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_pyjson::Value;
use kassiber_store::optional::{self, BTCPAY_COINS};
use kassiber_store::rusqlite::{params, Connection};

/// One unspent output, checked.
#[derive(Debug, PartialEq)]
pub(crate) struct Coin {
    txid: String,
    vout: i64,
    msat: i64,
    address: Option<String>,
    branch: Option<i64>,
    index: Option<i64>,
    confirmations: i64,
    seen_at: Option<String>,
}

/// The wallet a list belongs to and the store it came from.
pub(crate) struct Source<'a> {
    pub workspace_id: &'a str,
    pub profile_id: &'a str,
    pub wallet_id: &'a str,
    pub backend: &'a str,
    pub store_id: &'a str,
    pub method: &'a str,
}

fn store_error(error: kassiber_store::Error) -> AppError {
    AppError::new(error.code, error.message)
}

fn unreadable(what: &str) -> AppError {
    AppError::new(
        "protocol_error",
        format!("BTCPay listed a coin without a usable {what}"),
    )
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Int(n) => i64::try_from(n.clone()).ok().filter(|n| *n >= 0),
        _ => None,
    }
}

/// `<txid>:<vout>`; BTCPay writes NBitcoin's `<txid>-<vout>`.
fn outpoint(value: &Value) -> Option<(String, i64)> {
    let Value::Str(text) = value else { return None };
    let (txid, vout) = text.as_str()?.trim().rsplit_once([':', '-'])?;
    let valid = txid.len() == 64 && txid.bytes().all(|b| b.is_ascii_hexdigit());
    let vout: u32 = vout.parse().ok()?;
    valid.then(|| (txid.to_ascii_lowercase(), vout.into()))
}

/// `0/12` relative to the account: receive or change, and the index there.
fn key_path(value: &Value) -> (Option<i64>, Option<i64>) {
    let parsed = match value {
        Value::Str(text) => text.as_str().and_then(|text| {
            let (branch, index) = text.trim_start_matches("m/").split_once('/')?;
            Some((branch.parse::<u32>().ok()?, index.parse::<u32>().ok()?))
        }),
        _ => None,
    };
    parsed.map_or((None, None), |(branch, index)| {
        (Some(branch.into()), Some(index.into()))
    })
}

/// The whole list or an error: a coin Kassiber cannot read would otherwise
/// be missing without a word.
pub(crate) fn parse(list: &[Value]) -> Result<Vec<Coin>> {
    let mut coins: Vec<Coin> = Vec::with_capacity(list.len());
    let mut seen = std::collections::BTreeSet::new();
    for item in list {
        let (txid, vout) =
            outpoint(field(item, "outpoint")).ok_or_else(|| unreadable("outpoint"))?;
        if !seen.insert((txid.clone(), vout)) {
            return Err(unreadable("outpoint of its own"));
        }
        let msat = match field(item, "amount") {
            amount @ (Value::Str(_) | Value::Int(_) | Value::Float(_)) => {
                crate::checkpoints::parse_btc_msat(&py_str(amount))
            }
            _ => None,
        }
        .ok_or_else(|| unreadable("amount"))?;
        let confirmations = match field(item, "confirmations") {
            Value::Null => 0,
            value => integer(value).ok_or_else(|| unreadable("confirmation count"))?,
        };
        let (branch, index) = key_path(field(item, "keyPath"));
        let address = match field(item, "address") {
            Value::Str(text) => text.as_str().map(str::trim),
            _ => None,
        };
        coins.push(Coin {
            txid,
            vout,
            msat,
            address: address.filter(|a| !a.is_empty()).map(str::to_owned),
            branch,
            index,
            confirmations,
            // Shown as the coin's date only; an odd one is no reason to refuse.
            seen_at: match field(item, "timestamp") {
                Value::Null => None,
                value => normalize::unix_to_iso(value).ok(),
            },
        });
    }
    Ok(coins)
}

/// Why a read failed, as the class the wallet page has an answer for. The
/// server's own text is not kept.
fn failure(error: &AppError) -> &'static str {
    // A gateway's or rate limit's status is no list at all.
    let status = error
        .details
        .as_ref()
        .is_some_and(|details| get(details, "http_status").is_some());
    match error.code.as_str() {
        "auth_error" => "permission",
        "not_found" => "not_served",
        "protocol_error" if !status => "unreadable",
        _ => "unreachable",
    }
}

/// Replaces the wallet's coins with what the sync just read. A failed read
/// keeps the last list and records why. Runs in the caller's write
/// transaction; returns the sync's report.
pub(crate) fn publish(
    conn: &Connection,
    source: &Source<'_>,
    read: &Result<Vec<Coin>>,
) -> Result<Value> {
    optional::ensure(conn, BTCPAY_COINS).map_err(store_error)?;
    let now = crate::lifecycle::now(conn)?;
    // Another store's coins are not this wallet's.
    conn.execute(
        "DELETE FROM btcpay_coin_reads WHERE wallet_id=? \
         AND (backend_name<>? OR store_id<>? OR payment_method_id<>?)",
        params![
            source.wallet_id,
            source.backend,
            source.store_id,
            source.method
        ],
    )
    .map_err(crate::database_error)?;
    let failed = read.as_ref().err().map(failure);
    conn.execute(
        "INSERT INTO btcpay_coin_reads(wallet_id,workspace_id,profile_id,backend_name,store_id,\
         payment_method_id,attempted_at,read_at,failure) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) \
         ON CONFLICT(wallet_id) DO UPDATE SET attempted_at=excluded.attempted_at,\
         read_at=COALESCE(excluded.read_at,read_at),failure=excluded.failure",
        params![
            source.wallet_id,
            source.workspace_id,
            source.profile_id,
            source.backend,
            source.store_id,
            source.method,
            now,
            failed.is_none().then_some(&now),
            failed
        ],
    )
    .map_err(crate::database_error)?;
    let Ok(coins) = read else {
        return Ok(kassiber_envelope::dict([
            ("status", kassiber_envelope::s("unavailable")),
            ("reason", kassiber_envelope::s(failed.unwrap_or_default())),
        ]));
    };
    conn.execute(
        "DELETE FROM btcpay_coins WHERE wallet_id=?",
        [source.wallet_id],
    )
    .map_err(crate::database_error)?;
    let asset = methods::asset(source.method).unwrap_or_else(|| "BTC".into());
    let mut insert = conn
        .prepare(
            "INSERT INTO btcpay_coins(wallet_id,profile_id,txid,vout,asset,amount_msat,address,\
             branch_index,address_index,confirmations,seen_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        )
        .map_err(crate::database_error)?;
    for coin in coins {
        insert
            .execute(params![
                source.wallet_id,
                source.profile_id,
                coin.txid,
                coin.vout,
                asset,
                coin.msat,
                coin.address,
                coin.branch,
                coin.index,
                coin.confirmations,
                coin.seen_at
            ])
            .map_err(crate::database_error)?;
    }
    Ok(kassiber_envelope::dict([
        ("status", kassiber_envelope::s("synced")),
        ("count", Value::from(coins.len() as i64)),
    ]))
}

/// Drops the wallet's list; its source changed.
pub(crate) fn forget(conn: &Connection, wallet: &str) -> Result<()> {
    if optional::present(conn, BTCPAY_COINS).map_err(store_error)? {
        conn.execute("DELETE FROM btcpay_coin_reads WHERE wallet_id=?", [wallet])
            .map_err(crate::database_error)?;
    }
    Ok(())
}

/// The on-chain method of a wallet whose source is a store's own wallet, whose
/// coins BTCPay lists. A Bark wallet and a payment ledger hold none.
pub(crate) fn listed(config: &Value) -> Option<String> {
    let json = kassiber_pyjson::dumps(config, &Default::default()).ok()?;
    let mut config: serde_json::Value = serde_json::from_str(&json).ok()?;
    crate::freshness::sources::btcpay_onchain(&mut config)
        .then(|| methods::canonical(config["payment_method_id"].as_str().unwrap_or_default()))
}

/// The stored coins of one wallet, for [`crate::utxos`].
pub(crate) struct Stored {
    /// Rows shaped like `wallet_utxos`.
    pub rows: Vec<Value>,
    pub totals: Vec<Value>,
    pub count: i64,
    /// When the server last listed them; null before the first list.
    pub read_at: Value,
    pub failure: Option<String>,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            rows: vec![],
            totals: vec![],
            count: 0,
            read_at: Value::Null,
            failure: None,
        }
    }
}

pub(crate) fn stored(
    conn: &Connection,
    wallet: &str,
    config: &Value,
    method: &str,
    limit: i64,
    offset: i64,
) -> Result<Stored> {
    if !optional::present(conn, BTCPAY_COINS).map_err(store_error)? {
        return Ok(Stored::default());
    }
    let read = first(
        conn,
        "SELECT backend_name,store_id,payment_method_id,read_at,failure FROM btcpay_coin_reads WHERE wallet_id=?",
        [wallet],
    )?;
    let same = |read: &Value, key: &str, configured: &str| {
        py_str(field(read, key)).eq_ignore_ascii_case(configured)
    };
    let configured = |key| get(config, key).map(py_str).unwrap_or_default();
    let Some(read) = read.filter(|read| {
        same(read, "backend_name", configured("backend").trim())
            && py_str(field(read, "store_id")) == configured("store_id").trim()
            && same(read, "payment_method_id", method)
    }) else {
        return Ok(Stored::default());
    };
    let listed = rows(
        conn,
        "SELECT c.txid||':'||c.vout AS id, c.txid||':'||c.vout AS outpoint, c.txid, c.vout, c.asset, \
         c.amount_msat AS amount, CASE WHEN c.confirmations>0 THEN 'confirmed' ELSE 'mempool' END AS confirmation_status, \
         c.confirmations, NULL AS block_height, c.seen_at AS block_time, c.address, NULL AS address_label, \
         CASE c.branch_index WHEN 0 THEN 'receive' WHEN 1 THEN 'change' END AS branch_label, \
         c.branch_index, c.address_index, NULL AS anonymity_score, NULL AS spent_by, \
         NULL AS excluded_from_coinjoin, NULL AS key_state, NULL AS anon_history_json, NULL AS raw_json, \
         r.backend_name, 'btcpay' AS backend_kind, \
         CASE c.asset WHEN 'BTC' THEN 'bitcoin' ELSE 'liquid' END AS chain, '' AS network, \
         r.read_at AS first_seen_at, r.read_at AS last_seen_at, NULL AS spent_at, \
         (SELECT t.id FROM transactions t WHERE t.profile_id=c.profile_id AND t.wallet_id=c.wallet_id \
          AND t.external_id IS NOT NULL AND lower(t.external_id)=c.txid \
          ORDER BY t.occurred_at DESC, t.created_at DESC, t.id DESC LIMIT 1) AS transaction_id \
         FROM (SELECT * FROM btcpay_coins WHERE wallet_id=?1 \
               ORDER BY confirmations=0, confirmations DESC, txid, vout LIMIT ?2 OFFSET ?3) c \
         JOIN btcpay_coin_reads r ON r.wallet_id=c.wallet_id \
         ORDER BY c.confirmations=0, c.confirmations DESC, c.txid, c.vout",
        params![wallet, limit, offset],
    )?;
    let count = conn
        .query_row(
            "SELECT COUNT(*) FROM btcpay_coins WHERE wallet_id=?",
            [wallet],
            |r| r.get(0),
        )
        .map_err(crate::database_error)?;
    Ok(Stored {
        rows: listed,
        totals: rows(
            conn,
            "SELECT asset, SUM(amount_msat) AS amount_msat FROM btcpay_coins WHERE wallet_id=? \
             GROUP BY asset ORDER BY asset",
            [wallet],
        )?,
        count,
        read_at: field(&read, "read_at").clone(),
        failure: match field(&read, "failure") {
            Value::Null => None,
            reason => Some(py_str(reason)),
        },
    })
}
