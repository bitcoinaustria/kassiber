//! Page Bitcoin activity by native transaction identity. Each contributing
//! observation retains its own detail link. No transfer or ownership inference.
use super::*;
use kassiber_custody::components::review::boundary_amounts;
use kassiber_store::rusqlite::Row;

const PAGE: i64 = 25;

// Collapse observations before paging. A missing or untrusted external ID
// cannot link observations across wallets. Bound the join to at most one
// representative row per account and transaction, even for broken imports.
const QUERY: &str = "
WITH observations AS MATERIALIZED (
    SELECT t.id,t.wallet_id,t.occurred_at,
        CASE WHEN t.external_id_kind='txid' AND length(t.external_id)=64 AND length(CAST(t.external_id AS BLOB))=64
             AND t.external_id NOT GLOB '*[^a-fA-F0-9]*'
             THEN 't:'||lower(t.external_id) ELSE 'o:'||t.id END AS identity
    FROM transactions t JOIN bitcoin_account_memberships m ON m.wallet_id=t.wallet_id AND m.profile_id=t.profile_id
    WHERE m.profile_id=?1 AND m.group_id=?2 AND t.workspace_id=?3 AND t.excluded=0 AND t.asset='BTC'
), page AS (
    SELECT identity,MAX(occurred_at) AS time,COUNT(*) OVER() AS total FROM observations
    GROUP BY identity ORDER BY time DESC,identity DESC LIMIT ?4 OFFSET ?5
), legs AS (
    SELECT p.identity,p.time,p.total,o.wallet_id,MIN(o.id) AS id,COUNT(*) AS n
    FROM page p JOIN observations o ON o.identity=p.identity
    GROUP BY p.identity,o.wallet_id
)
SELECT l.identity,l.time,l.total,l.wallet_id,l.id,l.n,t.direction,t.amount,t.fee,t.amount_includes_fee
FROM legs l JOIN transactions t ON t.id=l.id ORDER BY l.time DESC,l.identity DESC,l.wallet_id";

#[derive(Default)]
struct Activity {
    key: String,
    time: String,
    legs: Vec<Value>,
    delta: Option<i64>,
    outbound: bool,
}

impl Activity {
    fn push(&mut self, row: &Row<'_>) -> Result<()> {
        let wallet: String = row.get(3).map_err(database_error)?;
        let id: String = row.get(4).map_err(database_error)?;
        let count: i64 = row.get(5).map_err(database_error)?;
        let direction: String = row.get(6).map_err(database_error)?;
        let amount: i64 = row.get(7).map_err(database_error)?;
        let fee: i64 = row.get(8).map_err(database_error)?;
        let includes: i64 = row.get(9).map_err(database_error)?;
        let outbound = direction == "outbound";
        let amounts = boundary_amounts(&json!({"amount":amount,"fee":fee,"amount_includes_fee":includes,"direction":direction})).ok();
        let delta = amounts
            .as_ref()
            .and_then(|v| v["wallet_movement_msat"].as_i64())
            .filter(|n| {
                (0..=max_msat()).contains(n)
                    && count == 1
                    && matches!(direction.as_str(), "outbound" | "inbound")
                    && matches!(includes, 0 | 1)
                    && (0..=max_msat()).contains(&fee)
                    && (0..=max_msat()).contains(&amount)
                    && fee % 1000 == 0
                    && amount % 1000 == 0
                    && (!outbound || includes == 0 || fee <= amount)
            })
            .map(|v| if outbound { -v } else { v });
        // More than one debit can carry the full network fee. There is no
        // safe aggregate then. The individual records remain inspectable.
        if self.outbound && outbound {
            self.delta = None;
        }
        self.outbound |= outbound;
        self.delta = self
            .delta
            .and_then(|n| n.checked_add(delta?))
            .filter(|n| (-max_msat()..=max_msat()).contains(n));
        // Never deep-link an arbitrary matching row if an import repeated
        // this txid within one account. Let the user inspect every match.
        self.legs
            .push(json!({"wallet":wallet,"id":(count==1).then_some(id),
            "count":count,"delta_msat":delta}));
        Ok(())
    }
    fn finish(self) -> Value {
        json!({"txid":self.key.strip_prefix("t:"),"time":self.time,"observations":self.legs,"delta_msat":self.delta})
    }
}

// Bind even page zero to the membership and journal inputs displayed in
// the list. A concurrent edit must not put another group's rows under it.
pub(super) fn version(catalog: &Catalog, members: &[&Account]) -> String {
    let link = &catalog.links[&members[0].id];
    digest(&json!([
        catalog.workspace,
        catalog.profile,
        link.group,
        link.revision,
        catalog.version,
        members.iter().map(|a| &a.id).collect::<Vec<_>>()
    ]))
}

pub(super) fn page(conn: &Connection, catalog: &Catalog, args: &Value) -> Result<Value> {
    let group = group_id(args)?.ok_or_else(bad)?;
    let members = catalog.members(group)?;
    let version = version(catalog, &members);
    if args["version"] != version || members.iter().any(|a| a.info.is_none()) {
        return Err(changed());
    }
    let page = args["page"]
        .as_i64()
        .filter(|n| (0..=i64::from(u32::MAX)).contains(n))
        .ok_or_else(bad)?;
    let mut statement = conn.prepare(QUERY).map_err(database_error)?;
    let mut rows = statement
        .query(params![
            catalog.profile,
            group,
            catalog.workspace,
            PAGE,
            page * PAGE
        ])
        .map_err(database_error)?;
    let mut result = Vec::new();
    let mut total = 0i64;
    let mut current = Activity::default();
    while let Some(row) = rows.next().map_err(database_error)? {
        let key: String = row.get(0).map_err(database_error)?;
        if current.key != key {
            if !current.legs.is_empty() {
                result.push(current.finish());
            }
            total = row.get(2).map_err(database_error)?;
            current = Activity {
                key,
                time: row.get(1).map_err(database_error)?,
                delta: Some(0),
                ..Default::default()
            };
        }
        current.push(row)?;
    }
    if !current.legs.is_empty() {
        result.push(current.finish());
    }
    if result.is_empty() && page != 0 {
        return Err(changed());
    }
    Ok(
        json!({"group":group,"page":page,"version":version,"total":total,"more":(page+1)*PAGE<total,"entries":result}),
    )
}
