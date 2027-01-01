//! Questions about individual wallet observations use the CLI's principal,
//! independent of the desktop's signed amount and grouped transfer display.
use super::*;
use crate::sql::error;
use kassiber_pydecimal::RowAmounts;

pub(super) fn version(conn: &Connection, scope: &Scope<'_>) -> Result<Value> {
    conn.query_row(
        "SELECT journal_input_version FROM profiles WHERE id=?",
        [scope.profile_id],
        |r| r.get::<_, i64>(0),
    )
    .map(Value::from)
    .map_err(error)
}

fn units(msat: i128) -> Value {
    // All supported crypto assets are stored at 10^-11 of an asset unit.
    let magnitude = msat.unsigned_abs();
    let scale = 100_000_000_000u128;
    let sign = if msat < 0 { "-" } else { "" };
    let decimal = format!("{sign}{}.{:011}", magnitude / scale, magnitude % scale);
    s(decimal.trim_end_matches('0').trim_end_matches('.'))
}

pub(super) fn annotate(payload: &mut Value, row: &Value) {
    // Machine reads keep the stored instant. Explicitly flag the sync
    // placeholder so a ranked answer cannot treat it as a 1970 payment.
    let at = text(row, "occurred_at");
    if kassiber_envelope::occurred_at::is_unknown(at) || time::instant(at).is_none() {
        set(payload, "timeUnknown", Value::Bool(true));
    }
    let amounts = RowAmounts::from_row(
        text(row, "direction"),
        i128::from(num(row, "amount")),
        i128::from(num(row, "fee")),
        truthy(&val(row, "amount_includes_fee")),
    );
    set(payload, "direction", val(row, "direction"));
    set(payload, "occurredAt", val(row, "occurred_at"));
    set(
        payload,
        "principalMsat",
        Value::Int(amounts.principal.into()),
    );
    set(payload, "principal", units(amounts.principal));
    set(payload, "feeMsat", Value::Int(amounts.fee.into()));
}

pub(super) fn extremes(conn: &Connection, scope: &Scope<'_>, args: &Value) -> Result<Value> {
    unknown(
        args,
        Projection::Extremes.kind(),
        &[
            "limit",
            "direction",
            "asset",
            "wallet",
            "since",
            "until",
            "flow",
            "kind",
            "which",
        ],
    )?;
    let limit = limit(args, 3, 20)?;
    let which = optional(args, "which")?.unwrap_or_else(|| "both".into());
    if !matches!(which.as_str(), "largest" | "smallest" | "both") {
        return Err(invalid("which must be largest, smallest or both"));
    }
    let mut base = args.clone();
    if let Value::Dict(fields) = &mut base {
        fields.retain(|(key, _)| *key != Key::from("which"));
    }
    set(&mut base, "limit", Value::Int(limit.into()));
    set(&mut base, "view", s("observations"));
    set(&mut base, "sort", s("amount"));
    let mut output = dict::<&str>([]);
    for (side, order) in [("largest", "desc"), ("smallest", "asc")] {
        if which != "both" && which != side {
            continue;
        }
        set(&mut base, "order", s(order));
        let page = page(conn, scope, Projection::List.kind(), &base)?;
        set(&mut output, side, val(&page, "txs"));
        set(&mut output, &format!("{side}Tied"), val(&page, "firstTied"));
        for field in ["total", "inputVersion", "journalsCurrent"] {
            set(&mut output, field, val(&page, field));
        }
        let source = val(&page, "filters");
        let mut filters = dict(
            [
                "limit",
                "direction",
                "asset",
                "wallet",
                "since",
                "until",
                "flow",
                "kind",
                "sort",
                "view",
            ]
            .map(|key| (key, val(&source, key))),
        );
        set(&mut filters, "scope", s("all_time_before_limit"));
        set(&mut output, "filters", filters);
    }
    Ok(output)
}

#[derive(Default)]
struct Totals {
    rows: i64,
    excluded: i64,
    principal: i128,
    fee: i128,
    delta: i128,
}

/// Summarize the entire filter, before pagination. Keep excluded observations
/// visible in counts and separate assets and directions. These are raw flows,
/// never a substitute for accounting, ownership or report readiness.
pub(crate) fn aggregate(
    conn: &Connection,
    view: &str,
    args: &Value,
    conditions: &str,
    bind: &[SqlValue],
    current: Option<bool>,
) -> Result<Value> {
    let mut output = dict::<&str>([]);
    if let Some(current) = current {
        set(&mut output, "journalsCurrent", Value::Bool(current));
    }
    set(&mut output, "view", s(view));
    if view == "count" {
        let n: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) {FROM} WHERE {conditions}"),
                params_from_iter(bind),
                |r| r.get(0),
            )
            .map_err(error)?;
        set(&mut output, "total", Value::from(n));
        return Ok(output);
    }
    let group_by = optional(args, "group_by")?.unwrap_or_default();
    let bucket = match group_by.as_str() {
        "" => "''".to_owned(),
        "year" => timeline::utc_slot(conn, "kassiber_timestamp_us(t.occurred_at)", 4)?,
        "month" => timeline::utc_slot(conn, "kassiber_timestamp_us(t.occurred_at)", 7)?,
        "wallet" => "w.label".to_owned(),
        _ => return Err(invalid("group_by must be wallet, year or month")),
    };
    let wallet_id = if group_by == "wallet" { "w.id" } else { "''" };
    let mut query = conn
        .prepare(&format!(
            "SELECT {bucket},upper(t.asset),t.direction,t.amount,COALESCE(t.fee,0),
         COALESCE(t.amount_includes_fee,0),t.excluded,{wallet_id} {FROM} WHERE {conditions}"
        ))
        .map_err(error)?;
    let mut rows = query.query(params_from_iter(bind)).map_err(error)?;
    // SQLite SUM can overflow i64 on a large turnover. Stream bounded groups
    // and use the domain decomposition and integer accumulators throughout.
    let mut groups = BTreeMap::<(String, String, String, String), Totals>::new();
    let mut total = 0i64;
    while let Some(row) = rows.next().map_err(error)? {
        let direction: String = row.get(2).map_err(error)?;
        let amounts = RowAmounts::from_row(
            &direction,
            i128::from(row.get::<_, i64>(3).map_err(error)?),
            i128::from(row.get::<_, i64>(4).map_err(error)?),
            row.get(5).map_err(error)?,
        );
        let key = (
            row.get(0).map_err(error)?,
            row.get(7).map_err(error)?,
            row.get(1).map_err(error)?,
            direction,
        );
        let group = groups.entry(key).or_default();
        group.rows += 1;
        group.excluded += i64::from(row.get::<_, bool>(6).map_err(error)?);
        group.principal += amounts.principal;
        group.fee += amounts.fee;
        group.delta += amounts.wallet_delta;
        total += 1;
        if groups.len() > 200 {
            return Err(invalid(
                "More than 200 groups. Narrow the date, wallet or asset filter.",
            ));
        }
    }
    let items = groups
        .into_iter()
        .map(|((bucket, wallet_id, asset, direction), group)| {
            let mut item = dict([
                ("asset", s(asset)),
                ("direction", s(direction)),
                ("count", Value::from(group.rows)),
                ("excluded", Value::from(group.excluded)),
                ("principal", units(group.principal)),
                ("fee", units(group.fee)),
                ("walletDelta", units(group.delta)),
            ]);
            if !group_by.is_empty() {
                set(&mut item, &group_by, s(bucket));
            }
            if !wallet_id.is_empty() {
                set(&mut item, "walletId", s(wallet_id));
            }
            item
        })
        .collect();
    set(&mut output, "total", Value::from(total));
    set(&mut output, "groups", Value::List(items));
    set(&mut output,"basis",s("Observed rows including exclusions and both legs of internal movements. Decimal amounts in each asset. No tax or ownership inference."));
    Ok(output)
}

/// Only the exact unique observation shown in the approval can be edited.
/// Re-read the filter under the lock as journal freshness can change even
/// without an input revision change. Never follow a changed rank to a new ID.
pub(crate) fn check_rank(
    lock: &kassiber_store::WriteLock<'_>,
    scope: &Scope<'_>,
    selection: &Value,
    target: &str,
) -> Result<()> {
    let stale = || {
        AppError::new(
            "stale_plan",
            "This transaction is no longer the unique selected result. Read the ranking again.",
        )
    };
    let mut args = val(selection, "query");
    if !matches!(args, Value::Dict(_))
        || get(&args, "cursor").is_some()
        || !matches!(text(&args, "order"), "asc" | "desc")
        || version(lock, scope)? != val(selection, "inputVersion")
        || text(selection, "id") != target
    {
        return Err(stale());
    }
    set(&mut args, "view", s("observations"));
    set(&mut args, "sort", s("amount"));
    set(&mut args, "limit", Value::from(1));
    let page = page(lock, scope, Projection::List.kind(), &args)?;
    let Some(Value::List(rows)) = get(&page, "txs") else {
        return Err(stale());
    };
    let row = rows.first().ok_or_else(stale)?;
    if get(&page, "firstTied") != Some(&Value::Bool(false))
        || get(selection, "chosenByDate") == Some(&Value::Bool(true))
            && get(&page, "total") != Some(&Value::from(1))
        || [
            "id",
            "principal",
            "asset",
            "occurredAt",
            "direction",
            "account",
        ]
        .iter()
        .any(|k| get(row, k).is_none() || get(row, k) != get(selection, k))
    {
        return Err(stale());
    }
    Ok(())
}
