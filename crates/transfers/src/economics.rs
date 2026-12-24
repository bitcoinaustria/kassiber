//! Read-only economic comparisons. No authoring, no price requests and no
//! synthesized tax inputs. Every page includes the same whole-book comparison.
mod fees;
mod links;
mod missing;
mod prices;
mod routes;
mod trades;
use super::{dict, get, records, rows, AppError, Connection, Result, Scope, Value};
use crate::sql::error;
use bitcoin_hashes::{sha256, Hash};
use kassiber_custody::{codec, components::review};
use kassiber_pydecimal::{finite_price, Decimal};
use kassiber_store::rusqlite::params;
use kassiber_transactions::bank_statements;
use prices::{fixed, instant, number, units, Cache};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};

fn field<'a>(row: &'a Json, key: &str) -> &'a str {
    row[key].as_str().unwrap_or_default()
}
fn parameter(args: &Value, key: &str, default: usize, max: usize) -> Result<usize> {
    let n = match get(args, key) {
        None | Some(Value::Null) => return Ok(default),
        Some(Value::Int(n)) => n.to_string().parse::<usize>().ok(),
        _ => None,
    };
    n.filter(|n| *n <= max && (key != "limit" || *n > 0))
        .ok_or_else(|| AppError::new("validation", format!("Invalid economics {key}")))
}
pub(super) fn list(conn: &Connection, scope: &Scope<'_>, args: &Value) -> Result<Value> {
    let limit = parameter(args, "limit", 50, 250)?;
    let offset = parameter(args, "offset", 0, usize::MAX)?;
    let paths_only = matches!(get(args, "timeline_paths"), Some(Value::Bool(true)));
    let grouped = match get(args, "group_routes") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        _ => {
            return Err(AppError::new(
                "validation",
                "Invalid economics group_routes",
            ))
        }
    };
    let index = get(args, "annual_index")
        .filter(|v| !matches!(v, Value::Null))
        .map(|_| parameter(args, "annual_index", 0, usize::MAX))
        .transpose()?;
    if !conn.is_autocommit() {
        return read(conn, scope, offset, limit, index, grouped, paths_only);
    }
    let tx = conn.unchecked_transaction().map_err(error)?;
    let result = read(&tx, scope, offset, limit, index, grouped, paths_only);
    kassiber_store::debug_assert_no_write(&tx, true, "transfer economics");
    tx.rollback().map_err(error)?;
    result
}
fn history(conn: &Connection, scope: &Scope<'_>) -> Result<(BTreeMap<String, Json>, Json)> {
    let request = bank_statements::p2p::Request::from_cli(&dict([("history", Value::Bool(true))]))?;
    let result = bank_statements::execute(
        conn,
        &kassiber_transactions::Scope {
            workspace_id: scope.workspace_id,
            profile_id: scope.profile_id,
        },
        std::path::Path::new(""),
        &bank_statements::Command::P2p(request),
    )?;
    let Some(Value::List(trades)) = get(&result, "trades") else {
        return Err(AppError::new("internal_error", "Missing trade history"));
    };
    let inactive = codec::to_json(&super::value(&result, "inactive_count"));
    Ok((
        trades
            .iter()
            .map(|t| {
                let trade = codec::to_json(t);
                (field(&trade, "transaction_id").to_owned(), trade)
            })
            .collect(),
        inactive,
    ))
}

fn quote_currency(s: &str) -> bool {
    kassiber_transactions::FIAT_CODES.contains(&s)
}
fn symbol(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 16
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
}
/// Coinos Spending, or a BTCPay store wallet of the Bark plugin under any ID its payment
/// method has had.
const ARK_WALLET: &str =
    "(lower(w.kind)='coinosv3' OR lower(w.kind)='custom' AND json_valid(w.config_json)
    AND json_extract(w.config_json,'$.sync_source')='btcpay'
    AND replace(upper(coalesce(json_extract(w.config_json,'$.payment_method_id'),'')),'_','-')
        IN ('BTC-ARK','BARK','BARK-CHAIN'))";
fn provider(row: &Json) -> &'static str {
    for name in ["pricing_provider", "wallet_kind"] {
        match field(row, name).to_ascii_lowercase().as_str() {
            "kraken" => return "Kraken",
            "coinbase" | "coinbase advanced" => return "Coinbase",
            "binance" => return "Binance",
            "bitstamp" => return "Bitstamp",
            "bitfinex" => return "Bitfinex",
            "21bitcoin" => return "21bitcoin",
            "strike" => return "Strike",
            "coinfinity" => return "Coinfinity",
            "pocket" | "pocket bitcoin" => return "Pocket Bitcoin",
            "river" => return "River",
            "bull bitcoin" => return "Bull Bitcoin",
            "bisq" => return "Bisq",
            "relai" => return "Relai",
            "bitpanda" => return "Bitpanda",
            "boltz" => return "Boltz",
            "bitaroo" => return "Bitaroo",
            _ => {}
        }
    }
    "other"
}
struct Observation {
    id: String,
    asset: String,
    at: String,
    wallet: String,
    rail: String,
    network: Option<String>,
    /// The wallet holds its bitcoin on Ark. `rail` stays the chain it settles on.
    ark: bool,
    inbound: bool,
    boundary: bool,
    provider: &'static str,
    principal: i64,
    fee: i64,
    movement: i64,
}
impl Observation {
    fn new(row: &Json) -> Option<Self> {
        let amounts = review::boundary_amounts(row).ok()?;
        let asset = field(row, "asset");
        let principal = amounts["principal_msat"].as_i64()?;
        let fee = amounts["fee_msat"].as_i64()?;
        if !symbol(asset) || principal <= 0 || fee < 0 {
            return None;
        }
        let at = field(row, "occurred_at");
        let (rail, _, network) = if asset == "L-BTC" {
            // Scope uses the canonical Liquid ticker. Keep the observed spelling on the leg.
            let mut scoped = row.clone();
            scoped["asset"] = json!("LBTC");
            review::protocol_scope(&scoped)
        } else if kassiber_store::assets::is_bitcoin(asset) {
            review::protocol_scope(row)
        } else {
            ("external".to_owned(), None, Some(String::new()))
        };
        Some(Self {
            id: field(row, "id").into(),
            asset: asset.into(),
            wallet: field(row, "wallet_id").into(),
            at: if at != "1970-01-01T00:00:00Z" && instant(at).is_some() {
                at.into()
            } else {
                String::new()
            },
            rail,
            network,
            ark: asset == "BTC" && row["ark"] == 1,
            inbound: row["direction"] == "inbound",
            boundary: row["boundary"] == 1
                || !matches!(field(row, "direction"), "inbound" | "outbound"),
            provider: provider(row),
            principal,
            fee,
            movement: amounts["wallet_movement_msat"].as_i64()?,
        })
    }
    fn leg(&self, n: i64) -> Json {
        let mut leg = json!({"asset":self.asset,"amount":fixed(&units(n)),"msat":n.to_string(),"rail":self.rail,"transaction_id":self.id});
        // Names the wallet's network for display. Matching and the event kind use `rail`.
        if self.ark {
            leg["layer"] = json!("ark");
        }
        leg
    }
    fn fee(&self) -> Option<Json> {
        (self.fee > 0)
            .then(|| json!({"kind":"observed","asset":self.asset,"msat":self.fee.to_string(),"amount":fixed(&units(self.fee))}))
    }
}

struct Event {
    boundary: bool,
    body: Json,
    premium: Option<Decimal>,
}
impl Event {
    fn new(body: Json) -> Self {
        Self {
            body,
            premium: None,
            boundary: false,
        }
    }
}
fn read(
    conn: &Connection,
    scope: &Scope<'_>,
    offset: usize,
    limit: usize,
    index: Option<usize>,
    grouped: bool,
    paths_only: bool,
) -> Result<Value> {
    let semantics = kassiber_store::semantics::current_sql("p");
    let (version, currency, fresh, processed, processed_version) = conn.query_row(
        &format!("SELECT journal_input_version, upper(fiat_currency),
            coalesce(length(last_processed_at)>0,0) AND journal_input_version=last_processed_input_version
            AND last_processed_tx_count=(SELECT count(*) FROM transactions WHERE profile_id=p.id AND excluded=0)
            AND {semantics}, last_processed_at, last_processed_input_version
            FROM profiles p WHERE id=?1 AND workspace_id=?2"),
        params![scope.profile_id, scope.workspace_id],
        |r| Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, bool>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, Option<i64>>(4)?,
        )),
    ).map_err(error)?;
    // The timeline can skip the entire history read when the local graph
    // exceeds its budget. The ordinary economics page still needs its trades.
    let preflight = if paths_only {
        let Some(bytes) = missing::search_bytes(conn, scope)? else {
            return codec::from_json(&json!({"input_version":version,"limited":true,"paths":[]}))
                .map_err(|_| AppError::new("internal_error", "Invalid path projection"));
        };
        Some(bytes)
    } else {
        None
    };
    if !paths_only && !quote_currency(&currency) {
        return Err(AppError::new("validation", "Invalid book currency"));
    }
    // P2P payments never enter the local path search.
    let (history, inactive) = if paths_only {
        Default::default()
    } else {
        history(conn, scope)?
    };
    let escrow = bank_statements::p2p::escrow_ids(conn, scope.profile_id)?;
    let links = links::load(conn, scope, fresh)?;
    let linked = links
        .iter()
        .flat_map(|r| {
            [
                field(r, "out_transaction_id"),
                field(r, "in_transaction_id"),
            ]
        })
        .collect::<BTreeSet<_>>();
    let mut observations = BTreeMap::new();
    let mut events = Vec::new();
    let mut cache = Cache::default();
    let mut skipped = 0usize;
    let mut unlinked = BTreeSet::new();
    // Keep private import payloads local to the source adapters. No wallet configuration,
    // free-form labels, statement lines or raw evidence are projected.
    let txs=rows(conn,
        &format!("SELECT t.id,t.wallet_id,upper(t.asset) AS asset,t.direction,t.amount,t.fee,t.amount_includes_fee,
                lower(t.external_id) AS external_id,
                (length(t.external_id)=64 OR instr(t.raw_json,'txid')>0) AS has_reference,
                (coalesce(t.privacy_boundary,'')<>'' OR lower(w.kind)='bisq' OR {}
                  OR length(cast(coalesce(t.raw_json,'') AS BLOB))>262144
                  OR coalesce(t.payment_hash,'') IN (SELECT payment_hash FROM transactions
                    WHERE profile_id=?1 AND excluded=0 AND payment_hash<>''
                    GROUP BY payment_hash HAVING count(*)>1)) AS boundary,
                CASE WHEN json_valid(w.config_json) THEN json_extract(w.config_json,'$.chain') END AS chain,
                CASE WHEN json_valid(w.config_json) THEN json_extract(w.config_json,'$.network') END AS network,
                {ARK_WALLET} AS ark,
                t.occurred_at,w.kind AS wallet_kind,t.pricing_method,t.pricing_provider,t.pricing_source_kind,
                upper(t.fiat_currency) AS fiat_currency,t.fiat_value_exact,t.fiat_rate_exact,
                lower(trim(coalesce(nullif(t.kind_override,''),t.kind,''))) AS kind,
                CASE WHEN length(cast(t.raw_json AS BLOB))<=262144 THEN
                    CASE WHEN t.pricing_source_kind='exchange_execution' THEN t.raw_json
                        WHEN upper(t.asset) IN ('BTC','LBTC','L-BTC') AND json_valid(t.raw_json) THEN
                        json_object('chain',json_extract(t.raw_json,'$.chain'),'network',json_extract(t.raw_json,'$.network'))
                    END END AS raw_json,
                m.component_id
         FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         LEFT JOIN custody_component_transaction_memberships m ON m.transaction_id=t.id AND m.profile_id=t.profile_id
         WHERE t.profile_id=?1 AND t.workspace_id=?2 AND t.excluded=0 ORDER BY t.occurred_at DESC,t.id",crate::gap_candidates::STRUCTURED),
         params![scope.profile_id,scope.workspace_id])?;
    for tx in txs {
        let row = codec::to_json(&tx);
        let id = field(&row, "id");
        let is_link = linked.contains(id);
        let trade = history.get(id);
        let other = !is_link
            && trade.is_none()
            && (!matches!(field(&row, "kind"), "buy" | "sell")
                || !row["component_id"].is_null()
                || row["pricing_method"] == "p2p_payment");
        let Some(mut obs) = Observation::new(&row) else {
            skipped += usize::from(!other && !is_link);
            continue;
        };
        obs.boundary |= escrow.contains(field(&row, "external_id"));
        if other
            && !obs.boundary
            && obs.asset == "BTC"
            && obs.rail == "bitcoin"
            && row["component_id"].is_null()
            && row["pricing_method"] != "p2p_payment"
            && row["has_reference"] == 1
            && !obs.at.is_empty()
            && matches!(
                field(&row, "kind"),
                "" | "unknown" | "send" | "receive" | "withdrawal" | "deposit" | "transfer"
            )
        {
            unlinked.insert(id.to_owned());
        }
        if !paths_only && !is_link && !other {
            if let Some(event) = trades::trade(conn, &mut cache, &currency, &obs, &row, &tx, trade)?
            {
                events.push(event)
            } else {
                skipped += 1
            }
        }
        observations.insert(id.to_owned(), obs);
    }
    if !paths_only {
        for link in &links {
            if let Some(event) = links::event(conn, &mut cache, &currency, &observations, link)? {
                events.push(event);
            } else {
                skipped += 1
            }
        }
    }
    let coverage = missing::discover(
        conn,
        scope,
        &observations,
        &unlinked,
        &escrow,
        &mut events,
        preflight,
    )?;
    if paths_only {
        let sent = |e: &Event| field(&e.body["out"], "transaction_id").to_owned();
        let asking = kassiber_transactions::desktop::asking(
            conn,
            &kassiber_transactions::Scope {
                workspace_id: scope.workspace_id,
                profile_id: scope.profile_id,
            },
            &events.iter().map(sent).collect(),
        )?;
        let paths: Vec<_> = events
            .iter()
            .map(|event| {
                let e = &event.body;
                json!({"out_id":e["out"]["transaction_id"],"in_id":e["in"]["transaction_id"],
                "hops":e["hops"],"competing":e["competing"],"gap_id":e["gap_id"],
                "difference_msat":e["difference_msat"],
                "out_at":e["occurred_at"],"in_at":e["received_at"],
                "asks":asking.get(&sent(event))})
            })
            .collect();
        return codec::from_json(
            &json!({"input_version":version,"limited":coverage["limited"],
            "paths":paths}),
        )
        .map_err(|_| AppError::new("internal_error", "Invalid path projection"));
    }
    events.sort_by_cached_key(|e| {
        (
            std::cmp::Reverse(instant(field(&e.body, "occurred_at"))),
            field(&e.body, "id").to_owned(),
        )
    });
    let graph = routes::Graph::build(&events, &observations);
    if fresh {
        trades::journal(conn, scope, &currency, &mut events)?;
    }
    let mut annual = prices::Annual::default();
    for event in &events {
        if matches!(field(&event.body, "kind"), "buy" | "sell") {
            annual.add(&event.body, event.premium.clone());
        }
    }
    let annual = annual.finish();
    // Annual drilldowns list precisely the trades counted in that group.
    let grouped = grouped && index.is_none();
    let mut selected: Vec<_> = if grouped {
        graph.rows()
    } else {
        (0..events.len()).collect()
    };
    if let Some(i) = index {
        let group = annual.get(i).ok_or_else(|| {
            AppError::new("validation", "Unknown annual group")
                .with_details(super::dict([("unknown_annual_group", Value::Bool(true))]))
        })?;
        selected.retain(|&i| {
            let e = &events[i];
            ["provider", "kind", "asset", "currency"]
                .iter()
                .all(|&k| e.body[k] == group[k])
                && field(&e.body, "occurred_at").get(..4) == group["year"].as_str()
        });
    }
    let total = selected.len();
    let (page, routes) = graph.page(
        &events,
        selected.into_iter().skip(offset).take(limit),
        grouped,
    );
    let next = offset.saturating_add(page.len());
    // Publishing journals can change links and booked costs without changing
    // the inputs or chain index. The publication timestamp advances even on a
    // same-input rebuild. Keep one identity across offsets and annual groups.
    let binding = json!([
        scope.workspace_id,
        scope.profile_id,
        version,
        coverage["graph_revision"],
        fresh,
        processed,
        processed_version
    ]);
    // A foreign quote can change without invalidating this book's journals.
    // Use all events, including both swap legs, regardless of the requested page or group.
    let mut digest = sha256::Hash::engine();
    serde_json::to_writer(&mut digest, &binding).expect("JSON snapshot binding");
    for event in &events {
        let body = &event.body;
        let quotes = (&body["benchmark"], &body["in_benchmark"]);
        if !quotes.0.is_null() || !quotes.1.is_null() {
            serde_json::to_writer(&mut digest, &(&body["id"], quotes))
                .expect("JSON benchmark binding");
        }
    }
    let snapshot = sha256::Hash::from_engine(digest).to_string();
    codec::from_json(&json!({"input_version":version,"snapshot":snapshot,"currency":currency,"journal_current":fresh,
        "events":page,"routes":routes,"wallet_search":coverage,"annual":annual,"total":total,"skipped":skipped,"inactive_count":inactive,"next_offset":(next<total).then_some(next)}))
        .map_err(|_|AppError::new("internal_error","Invalid economic projection"))
}
