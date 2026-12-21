//! Sum each current outpoint once. An incomplete refresh, a duplicate or a
//! changed policy leaves the aggregate unknown, never a partial "total".
use super::*;
use crate::utxos;
use bitcoin::OutPoint;
use kassiber_store::rusqlite::{params_from_iter, types::Value as Sql};
use std::collections::HashSet;

struct Inventory {
    amount: i64,
    points: HashSet<OutPoint>,
    stale: bool,
}

fn inventory(
    conn: &Connection,
    catalog: &Catalog,
    backends: &Config,
    account: &Account,
) -> Result<Option<Inventory>> {
    if account.info.is_none() {
        return Ok(None);
    }
    let config = projection(&account.config);
    let mut summary = utxos::backend_summary("descriptor", &config, &backends.default_backend);
    // Sync resolves backend names case-insensitively and writes the canonical name.
    summary.name = summary.name.to_lowercase();
    let backend = backends.configured(&summary.name);
    let support = utxos::support(&config, &summary, backend)?;
    if get(&support, "supported") != Some(&Py::Bool(true)) {
        return Ok(None);
    }
    let filter = utxos::source_filter(&config, &summary, backend);
    if !filter[2].1.iter().any(|c| c == "bitcoin") || !filter[3].1.contains(&catalog.network) {
        return Ok(None);
    }
    let (clause, values) = utxos::filter_sql(&filter, "r.");
    let input = || {
        [
            Sql::Text(account.id.clone()),
            Sql::Text(catalog.profile.clone()),
            Sql::Text(catalog.workspace.clone()),
        ]
        .into_iter()
        .chain(values.iter().cloned())
    };
    let refresh = conn.query_row(&format!(
        "SELECT r.active_count,r.last_seen_at,
             coalesce(f.status!='fresh' OR f.paused!=0 OR f.blocking_reports!=0,1)
         FROM wallet_utxo_refreshes r LEFT JOIN freshness_source_states f
         ON f.profile_id=r.profile_id AND f.source_key='onchain_wallet:' || r.wallet_id
         WHERE r.wallet_id=? AND r.profile_id=? AND r.workspace_id=? AND r.observed_count>=r.active_count{clause}"),
        params_from_iter(input()), |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?))
    ).optional().map_err(database_error)?;
    let Some((expected, seen, stale)) = refresh else {
        return Ok(None);
    };
    let Ok(expected) = usize::try_from(expected) else {
        return Ok(None);
    };
    if seen.is_empty() {
        return Ok(None);
    }
    let mut statement = conn.prepare(&format!(
        "SELECT u.txid,u.vout,u.amount,u.outpoint,u.asset,u.spent_by IS NULL AND u.last_seen_at=r.last_seen_at
         FROM wallet_utxos u JOIN wallet_utxo_refreshes r
         ON r.wallet_id=u.wallet_id AND r.profile_id=u.profile_id AND r.workspace_id=u.workspace_id
             AND r.backend_name=u.backend_name AND r.backend_kind=u.backend_kind
             AND r.chain=u.chain AND r.network=u.network
         WHERE r.wallet_id=? AND r.profile_id=? AND r.workspace_id=?{clause}
             AND u.spent_at IS NULL")).map_err(database_error)?;
    let mut rows = statement
        .query(params_from_iter(input()))
        .map_err(database_error)?;
    let mut amount = 0i64;
    let mut points = HashSet::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let txid: String = row.get(0).map_err(database_error)?;
        let vout: i64 = row.get(1).map_err(database_error)?;
        let msat: i64 = row.get(2).map_err(database_error)?;
        let point: String = row.get(3).map_err(database_error)?;
        let (Ok(txid), Ok(vout)) = (txid.parse(), vout.try_into()) else {
            return Ok(None);
        };
        let key = OutPoint { txid, vout };
        if msat < 0
            || msat % 1000 != 0
            || row.get::<_, String>(4).map_err(database_error)? != "BTC"
            || !row.get::<_, bool>(5).map_err(database_error)?
            || point.parse::<OutPoint>().ok() != Some(key)
            || !points.insert(key)
        {
            return Ok(None);
        }
        let Some(next) = amount.checked_add(msat).filter(|n| *n <= max_msat()) else {
            return Ok(None);
        };
        amount = next;
    }
    Ok((points.len() == expected).then_some(Inventory {
        amount,
        points,
        stale,
    }))
}

pub(super) fn groups(conn: &Connection, catalog: &Catalog, backends: &Config) -> Result<Value> {
    let mut groups = Vec::new();
    for group in catalog.groups.keys() {
        let members = catalog.members(group)?;
        let version = activity::version(catalog, &members);
        let link = &catalog.links[&members[0].id];
        let mut points = HashSet::new();
        let mut overlap = false;
        let mut stale = false;
        let mut total = Some(0i64);
        let mut accounts = Vec::new();
        for a in members {
            let mut item = a.summary();
            let inventory = inventory(conn, catalog, backends, a)?;
            total = total
                .and_then(|n| n.checked_add(inventory.as_ref()?.amount))
                .filter(|n| *n <= max_msat());
            if let Some(i) = inventory {
                item["balance_msat"] = json!(i.amount);
                item["utxos"] = json!(i.points.len());
                item["stale"] = json!(i.stale);
                stale |= i.stale;
                // Only complete, internally consistent accounts can establish overlap.
                for point in i.points {
                    overlap |= !points.insert(point);
                }
            }
            accounts.push(item);
        }
        if overlap {
            total = None;
        }
        groups.push(json!({"group":group,"version":version,"label":link.label,"network":catalog.network,"accounts":accounts,
            "balance_msat":total,"utxos":total.map(|_| points.len()),"overlap":overlap,"stale":stale}));
    }
    Ok(json!({"groups":groups}))
}
