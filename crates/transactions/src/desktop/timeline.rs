//! Timeline projection of the filtered transaction list. Calendar reads do
//! not render transactions. A viewport renders one representative per cell,
//! and a drilldown renders just a requested slice of that wallet and period.
use super::*;
use sha2::{Digest, Sha256};

/// Use the same exact UTC instant as since/until. Convert whole seconds
/// only after flooring positive year-one microseconds, so pre-epoch values
/// and fractions just before midnight cannot round into the following day.
/// The SQL expression and width are internal constants in both callers.
pub(super) fn utc_slot(conn: &Connection, stamp: &str, width: usize) -> Result<String> {
    time::install_timestamp_us(conn)?;
    let epoch = time::instant("1970-01-01").unwrap() / 1_000_000;
    Ok(format!(
        "CASE WHEN {stamp} IS NULL OR {stamp}/1000000-{epoch} BETWEEN 0 AND 59
        THEN '?' ELSE substr(date({stamp}/1000000-{epoch},'unixepoch'),1,{width}) END"
    ))
}

pub(super) struct Query<'a> {
    pub options: &'a Value,
    pub filters: Value,
    pub conditions: String,
    pub bind: Vec<SqlValue>,
    pub current: bool,
    /// SQL for an unexplained payment, or `0` when the caller did not ask.
    pub question: &'static str,
    /// SQL for an exchange payout that arrived nowhere, or `0`.
    pub missing: &'static str,
    /// Likely moves between own wallets.
    pub matches: Vec<questions::Move>,
    /// Name every wallet of the selection in the overview.
    pub wallets: bool,
    pub limit: i64,
    pub cursor: Option<String>,
}

// Only reasons that identify missing history without further evidence.
// Mirror Review's row-only classification, never infer gaps from idle dates.
const GAP: &str = "CASE WHEN t.excluded=0 AND jq.reason IN (
    'ownership_transfer_source_missing','ownership_transfer_destination_missing_ref',
    'channel_open_unresolved','channel_close_unresolved','missing_cost_basis','insufficient_lots'
) THEN 1 ELSE 0 END";

fn snapshot(
    conn: &Connection,
    scope: &Scope<'_>,
    query: &Query<'_>,
    scale: &str,
    detours: &[String],
) -> Result<String> {
    let state = rows(
        conn,
        "SELECT journal_input_version,last_processed_at,last_processed_input_version,
        (SELECT COUNT(*) FROM transactions WHERE profile_id=p.id) AS observations
        FROM profiles p WHERE id=? AND workspace_id=?",
        [scope.profile_id, scope.workspace_id],
    )?;
    let Some(state) = state.first() else {
        return Err(invalid("Missing timeline profile"));
    };
    let mut binding = vec![
        query.filters.clone(),
        state.clone(),
        Value::Bool(query.current),
        s(scale),
    ];
    if !detours.is_empty() {
        binding.push(s(detours.join(",")));
    }
    let binding = Value::List(binding);
    Ok(Sha256::digest(py_str(&binding).as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn integer(options: &Value, name: &str) -> Result<Option<i64>> {
    match get(options, name) {
        None => Ok(None),
        Some(Value::Int(n)) if *n >= 0.into() => i64::try_from(n.clone())
            .map(Some)
            .map_err(|_| invalid("Invalid timeline offset")),
        _ => Err(invalid("Invalid timeline offset")),
    }
}

pub(super) fn read(conn: &Connection, scope: &Scope<'_>, mut q: Query<'_>) -> Result<Value> {
    let opts = q.options;
    if !matches!(opts, Value::Dict(_)) {
        return Err(invalid("timeline must be an object"));
    }
    unknown(
        opts,
        "timeline",
        &[
            "scale",
            "slots",
            "snapshot",
            "wallet",
            "offset",
            "detours",
            "collateral",
        ],
    )?;
    let scale = optional(opts, "scale")?.unwrap_or_else(|| "month".to_owned());
    let width = match scale.as_str() {
        "year" => 4,
        "month" => 7,
        "day" => 10,
        _ => return Err(invalid("timeline scale must be year, month or day")),
    };
    let slots = strings(opts, "slots", 20)?;
    let wallet = optional(opts, "wallet")?;
    let collateral = flag(opts, &["collateral"])?;
    if collateral && (slots.is_empty() || wallet.is_some()) {
        return Err(invalid("Collateral requires a timeline window"));
    }
    let offset = integer(opts, "offset")?;
    // Payments the caller knows to have come back over an unknown wallet. They
    // also count as missing, as far as the filters select them.
    let detours = strings(opts, "detours", 500)?;
    let version = snapshot(conn, scope, &q, &scale, &detours)?;
    let expected = optional(opts, "snapshot")?;
    if expected.as_ref().is_some_and(|v| *v != version) {
        return Err(AppError::new(
            "stale_timeline",
            "The transaction selection changed. Reload the timeline.",
        ));
    }
    if (!slots.is_empty() && expected.is_none())
        || (wallet.is_some() && slots.len() != 1)
        || (offset.is_some() && (wallet.is_none() || q.cursor.is_some()))
    {
        return Err(invalid(
            "Timeline windows require a snapshot. A wallet slice requires exactly one slot.",
        ));
    }
    for key in &slots {
        if key == "?" {
            continue;
        }
        let date = match width {
            4 => format!("{key}-01-01"),
            7 => format!("{key}-01"),
            _ => key.to_owned(),
        };
        if key.len() != width || time::instant(&date).is_none() {
            return Err(invalid("Invalid timeline slot"));
        }
    }
    let mut binding = dict([
        ("snapshot", s(version.as_str())),
        ("slots", Value::List(slots.iter().cloned().map(s).collect())),
        ("wallet", wallet.as_deref().map(s).unwrap_or(Value::Null)),
    ]);
    if collateral {
        set(&mut binding, "collateral", Value::Bool(true));
    }
    let cursor = cursor::decode(q.cursor.as_deref(), &binding, &["offset"], true)?;
    let start = if let Some(c) = cursor {
        integer(&c, "offset")?.ok_or_else(cursor_error)?
    } else {
        offset.unwrap_or(0)
    };
    let slot = utc_slot(conn, "stamp", width)?;
    // Most profiles have no reviewed movements. In that case the timestamp
    // index can narrow the read before computing any calendar keys.
    let grouped = q.current && conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM journal_custody_decisions WHERE profile_id=?1)
            OR EXISTS(SELECT 1 FROM journal_custody_economic_relations
                WHERE profile_id=?1 AND relation_kind='conversion' AND target_transaction_id IS NOT NULL)",
        [scope.profile_id], |r| r.get::<_,bool>(0),
    ).map_err(crate::sql::error)?;
    if !grouped
        && !slots.is_empty()
        && !slots.iter().any(|slot| slot == "?")
        && !conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM transactions WHERE profile_id=?
            AND occurred_at NOT GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]*')",
                [scope.profile_id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(crate::sql::error)?
    {
        // Offsets are strictly less than a day. Widen the indexed range by
        // one local day at each end. Compact and week dates skip this shortcut.
        let first = slots.iter().min().unwrap();
        let last = slots.iter().max().unwrap();
        let (suffix, unit) = match width {
            4 => ("-01-01", "year"),
            7 => ("-01", "month"),
            _ => ("", "day"),
        };
        q.conditions.push_str(&format!(
            " AND t.occurred_at>=date(?,'-1 day')
            AND t.occurred_at<coalesce(date(?,'+1 {unit}','+1 day'),'~')"
        ));
        q.bind.extend([
            SqlValue::Text(format!("{first}{suffix}")),
            SqlValue::Text(format!("{last}{suffix}")),
        ]);
    }
    let wallets = if q.wallets && slots.is_empty() {
        let sql = format!(
            "SELECT DISTINCT w.label AS wallet {FROM} WHERE {} ORDER BY wallet",
            q.conditions
        );
        let found = rows(conn, &sql, params_from_iter(q.bind.iter()))?;
        Some(Value::List(
            found.iter().map(|r| val(r, "wallet")).collect(),
        ))
    } else {
        None
    };
    let (status, question, missing) = (sql::STATUS, q.question, q.missing);
    let conditions = &q.conditions;
    // A match is one question. It is counted where the payment left.
    let ids = |list: Vec<Value>| crate::metadata::json(&Value::List(list)).map(SqlValue::Text);
    let sent = ids(q.matches.iter().map(|m| s(m.out.as_str())).collect())?;
    let parts = q.matches.iter().flat_map(|m| &m.inputs);
    let received = ids(parts.map(|id| s(id.as_str())).collect())?;
    let detours = ids(detours.into_iter().map(s).collect())?;
    q.bind.splice(0..0, [detours, sent, received]);
    let base = format!(
        "SELECT *,{slot} AS slot,(asks AND NOT sent AND NOT received AND NOT unarrived AND item_key LIKE 'tx:%') AS question,
            (asks AND (unarrived OR detoured) AND NOT sent AND item_key LIKE 'tx:%') AS missing,
            (asks AND sent) AS matched FROM (
        SELECT t.id, kassiber_timestamp_us(t.occurred_at) AS stamp, t.created_at AS created, w.label AS wallet,
        {GAP} AS gap, ({status})='review' AS review, (1 IN ({question},{missing})) AS asks, {missing} AS unarrived,
        t.id IN (SELECT value FROM json_each(?)) AS detoured,
        t.id IN (SELECT value FROM json_each(?)) AS sent, t.id IN (SELECT value FROM json_each(?)) AS received, {} AS item_key
        {FROM} WHERE {conditions})",
        group(grouped)
    );
    // Group before restricting the viewport. A pair straddling New Year
    // must not change its representative as the user pans past the boundary.
    let mut sql = if grouped {
        format!("WITH matched AS ({base}), ranked AS (
            SELECT *,ROW_NUMBER() OVER (PARTITION BY item_key ORDER BY gap DESC,review DESC,stamp DESC,created DESC,id DESC) AS pick
            FROM matched), items AS (SELECT * FROM ranked WHERE pick=1)")
    } else {
        format!("WITH items AS ({base})")
    };
    if slots.is_empty() {
        sql.push_str(
            " SELECT slot,COUNT(*) AS count,SUM(gap) AS gaps,SUM(review) AS reviews,SUM(question) AS questions,SUM(matched) AS matches,SUM(missing) AS missing
            FROM items GROUP BY slot ORDER BY slot='?',slot",
        );
    } else {
        let keys = vec!["?"; slots.len()].join(",");
        q.bind.extend(slots.iter().cloned().map(SqlValue::Text));
        sql.push_str(&format!(
            ", visible AS (SELECT * FROM items WHERE slot IN ({keys}))"
        ));
        // Expand only reviewed wallet legs, once per distinct lane. Global
        // counts above always count the underlying movement once.
        if grouped {
            sql.push_str(
                ", legs AS (
                SELECT v.*,COALESCE(wo.label,v.wallet) AS source,wi.label AS dest FROM visible v
                LEFT JOIN journal_custody_projection_relations r ON
                  r.profile_id=? AND r.id=substr(v.item_key,instr(v.item_key,':')+1)
                  AND ((v.item_key LIKE 'decision:%' AND r.relation_kind='move')
                    OR (v.item_key LIKE 'relation:%' AND r.relation_kind='conversion'))
                LEFT JOIN transactions o ON o.id=r.out_transaction_id
                LEFT JOIN transactions i ON i.id=r.in_transaction_id
                LEFT JOIN wallets wo ON wo.id=o.wallet_id
                LEFT JOIN wallets wi ON wi.id=i.wallet_id),
                lanes AS (SELECT *,source AS lane,1 AS principal FROM legs
                    UNION ALL SELECT *,dest AS lane,0 AS principal FROM legs WHERE source<>dest)",
            );
            q.bind.push(SqlValue::Text(scope.profile_id.into()));
        } else {
            sql.push_str(", lanes AS (SELECT *,wallet AS lane,1 AS principal FROM visible)");
        }
        if let Some(name) = &wallet {
            sql.push_str(", numbered AS (
                SELECT *,ROW_NUMBER() OVER (ORDER BY stamp,id)-1 AS pos FROM lanes WHERE lane=?)
                SELECT id,slot,lane,pos,
                MIN(CASE WHEN gap AND principal THEN pos END) OVER following_events AS nextGap,
                MIN(CASE WHEN review AND principal THEN pos END) OVER following_events AS nextReview,
                MIN(CASE WHEN question THEN pos END) OVER following_events AS nextQuestion,
                MIN(CASE WHEN matched THEN pos END) OVER following_events AS nextMatch,
                MIN(CASE WHEN missing THEN pos END) OVER following_events AS nextMissing
                FROM numbered WINDOW following_events AS (ORDER BY pos ROWS BETWEEN 1 FOLLOWING AND UNBOUNDED FOLLOWING) ORDER BY pos");
            q.bind.push(SqlValue::Text(name.clone()));
        } else {
            sql.push_str(", numbered AS (
                SELECT *,ROW_NUMBER() OVER (PARTITION BY slot,lane ORDER BY stamp,id)-1 AS pos FROM lanes),
                cells AS (
                SELECT slot,lane,COUNT(*) AS count,MAX(review) AS review,
                    MIN(CASE WHEN gap THEN pos END) AS firstGap,
                    MIN(CASE WHEN gap AND principal THEN pos END) AS jumpGap,
                    MIN(CASE WHEN review AND principal THEN pos END) AS jumpReview,
                    MIN(CASE WHEN question THEN pos END) AS firstQuestion,
                    MIN(CASE WHEN matched THEN pos END) AS firstMatch,
                    MIN(CASE WHEN missing THEN pos END) AS firstMissing");
            // Only ids in the filtered window. The representative may be an
            // unrelated transaction, even in a cell with several pledges.
            if collateral {
                sql.push_str(
                    ", json_group_array(id) FILTER (WHERE principal AND id IN (
                    SELECT transaction_id FROM loan_legs WHERE profile_id=? AND deleted_at IS NULL
                    AND role IN ('collateral_lock','collateral_release'))) AS collateral",
                );
                q.bind.push(SqlValue::Text(scope.profile_id.into()));
            }
            sql.push_str(
                "
                FROM numbered GROUP BY slot,lane)
                SELECT c.*,n.id FROM cells c JOIN numbered n ON n.lane=c.lane AND n.slot=c.slot
                    AND n.pos=COALESCE(c.firstGap,c.firstMissing,0) ORDER BY c.slot,c.lane",
            );
        }
    }
    sql.push_str(" LIMIT ? OFFSET ?");
    q.bind
        .extend([SqlValue::Integer(q.limit + 1), SqlValue::Integer(start)]);
    let mut result = rows(conn, &sql, params_from_iter(q.bind))?;
    let more = result.len() > q.limit as usize;
    result.truncate(q.limit as usize);
    if collateral {
        for cell in &mut result {
            let ids = kassiber_pytext::loads(text(cell, "collateral"))
                .map_err(|_| invalid("Invalid timeline collateral"))?;
            set(cell, "collateral", ids);
        }
    }
    let next = if more {
        let n = start.checked_add(q.limit).ok_or_else(cursor_error)?;
        cursor::encode(
            &dict([("offset", Value::Int(n.into()))]),
            &binding,
            &["offset"],
        )?
    } else {
        Value::Null
    };
    let txs = if slots.is_empty() || result.is_empty() {
        vec![]
    } else {
        let ids: BTreeSet<_> = result.iter().map(|row| text(row, "id")).collect();
        let terms = vec!["?"; ids.len()].join(",");
        let raw=rows(conn,&format!("SELECT {COLUMNS},{} AS payment_method,{} AS question,{} AS missing {FROM} WHERE t.profile_id=? AND t.id IN ({terms})",sql::PAYMENT,question,missing),
            params_from_iter(std::iter::once(scope.profile_id).chain(ids)))?;
        let pairs = render::pairs(conn, &raw, q.current)?;
        let mut shown = raw
            .iter()
            .map(|row| render::questioned(conn, row, pairs.get(text(row, "id"))))
            .collect::<Result<Vec<_>>>()?;
        questions::attach(conn, scope, &q.matches, &mut shown)?;
        shown
    };
    let field = if slots.is_empty() {
        "buckets"
    } else if wallet.is_some() {
        "events"
    } else {
        "cells"
    };
    let mut data = dict([
        ("snapshot", s(version)),
        ("scale", s(scale)),
        (field, Value::List(result)),
        ("txs", Value::List(txs)),
        ("hasMore", Value::Bool(more)),
        ("nextCursor", next),
    ]);
    if let Some(wallets) = wallets {
        set(&mut data, "wallets", wallets);
    }
    Ok(data)
}
