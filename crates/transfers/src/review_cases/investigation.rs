//! Questions about current review roots. Neither a group nor its fingerprint
//! grants authority. The planner validates the selected cases separately.
use super::{freshness, validation, Rows};
use crate::{review_operations::digest, sql, text, value};
use kassiber_envelope::{dict, get, s, AppError};
use kassiber_pyjson::{BigInt, Key, Value};
use kassiber_store::rusqlite::Connection;
use std::collections::BTreeMap;

const FILTERS: [&str; 5] = ["asset", "direction", "reason", "from_date", "through_date"];

pub(super) fn validate(query: &Value) -> sql::Result<()> {
    let bad = || validation("Invalid investigation filter or date range");
    let Value::Dict(fields) = query else {
        return Err(bad());
    };
    for (key, field) in fields {
        let (Key::Str(key), Value::Str(field)) = (key, field) else {
            return Err(bad());
        };
        let key = key.as_str().ok_or_else(bad)?;
        let field = field.as_str().ok_or_else(bad)?;
        if (!FILTERS.contains(&key) && key != "finding_id")
            || field.is_empty()
            || field.len() > 128
            || !match key {
                "direction" => matches!(field, "inbound" | "outbound"),
                "from_date" | "through_date" => {
                    kassiber_pytext::iso_datetime(field).is_some_and(|dt| dt.date() == field)
                }
                "finding_id" => kassiber_store::valid_hex(field, 64),
                _ => field
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            }
        {
            return Err(bad());
        }
    }
    if get(query, "through_date").is_some()
        && text(query, "from_date") > text(query, "through_date")
    {
        return Err(bad());
    }
    Ok(())
}

#[derive(Ord, PartialOrd, PartialEq, Eq)]
struct Group {
    wallet: String,
    asset: String,
    direction: String,
    reason: String,
}

struct Member<'a> {
    id: &'a str,
    date: String,
    amount: &'a BigInt,
    fee: &'a BigInt,
}

impl Member<'_> {
    fn evidence(&self) -> Value {
        dict([
            ("case_id", s(format!("quarantine:{}", self.id))),
            ("transaction_id", s(self.id)),
            ("date", s(self.date.as_str())),
            ("amount_msat", s(self.amount.to_string())),
            ("fee_msat", s(self.fee.to_string())),
        ])
    }
}

fn stale() -> AppError {
    AppError::new(
        "review_cursor_stale",
        "Investigation scope, filters or evidence changed. Restart from the first page.",
    )
}

fn page(
    scope: &str,
    cursor: Option<&Value>,
    limit: usize,
    total: usize,
) -> sql::Result<(std::ops::Range<usize>, Value)> {
    let token = |offset: usize| -> sql::Result<Value> {
        let hash = digest(&Value::List(vec![s(scope), offset.into()]))?;
        Ok(s(format!("{offset}.{hash}")))
    };
    let start = match cursor {
        None => 0,
        Some(Value::Str(raw)) => {
            let offset = raw
                .as_str()
                .and_then(|v| v.split_once('.'))
                .and_then(|(n, _)| n.parse::<usize>().ok())
                .ok_or_else(stale)?;
            if offset == 0 || offset >= total || Some(&token(offset)?) != cursor {
                return Err(stale());
            }
            offset
        }
        _ => return Err(stale()),
    };
    let end = (start + limit).min(total);
    Ok((
        start..end,
        if end < total {
            token(end)?
        } else {
            Value::Null
        },
    ))
}

pub(super) fn inspect(
    conn: &Connection,
    profile: &Value,
    query: &Value,
    paging: Option<(Option<&Value>, usize)>,
    held: &Rows,
    waiting: &BTreeMap<String, String>,
) -> sql::Result<Value> {
    let mut groups = BTreeMap::<Group, Vec<Member>>::new();
    let from = text(query, "from_date");
    let through = text(query, "through_date");
    let mut evidence = Vec::new();
    for (id, row) in held {
        if waiting.contains_key(id) {
            continue;
        }
        let date = kassiber_pytext::iso_datetime(&text(row, "occurred_at"))
            .ok_or_else(|| validation("Review case has an invalid date"))?
            .date();
        if ["asset", "direction", "reason"]
            .iter()
            .any(|key| get(query, key).is_some_and(|v| Some(v) != get(row, key)))
            || date < from
            || (!through.is_empty() && date > through)
        {
            continue;
        }
        let (Some(Value::Int(amount)), Some(Value::Int(fee))) =
            (get(row, "amount"), get(row, "fee"))
        else {
            return Err(validation("Review case has inexact amounts"));
        };
        let key = Group {
            wallet: text(row, "wallet_id"),
            asset: text(row, "asset"),
            direction: text(row, "direction"),
            reason: text(row, "reason"),
        };
        evidence.push(row.clone());
        groups.entry(key).or_default().push(Member {
            id,
            date,
            amount,
            fee,
        });
    }
    let instance: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key='database_instance_id'",
            [],
            |row| row.get(0),
        )
        .map_err(sql::error)?;
    let filters = dict(
        FILTERS
            .iter()
            .filter_map(|&k| get(query, k).map(|v| (k, v.clone()))),
    );
    let matched = evidence.len();
    let version = value(profile, "journal_input_version");
    // Include live membership as well as the input version. Time-dependent
    // decisions can expire without a write. Never return the database identity.
    let snapshot = digest(&Value::List(vec![
        s("investigation-v1"),
        s(instance),
        value(profile, "workspace_id"),
        value(profile, "id"),
        version.clone(),
        filters,
        Value::List(evidence),
    ]))?;
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, members)| std::cmp::Reverse(members.len()));
    let finding = |index: usize| digest(&Value::List(vec![s(snapshot.as_str()), index.into()]));
    let selected = if let Some(id) = get(query, "finding_id") {
        let mut selected = None;
        for index in 0..groups.len() {
            if s(finding(index)?) == *id {
                selected = Some(index);
                break;
            }
        }
        Some(selected.ok_or_else(stale)?)
    } else {
        None
    };
    let Some((cursor, limit)) = paging else {
        let index = selected.ok_or_else(stale)?;
        return Ok(Value::List(
            groups[index].1.iter().map(|member| s(member.id)).collect(),
        ));
    };
    let scope = digest(&Value::List(vec![
        s(snapshot.as_str()),
        value(query, "finding_id"),
    ]))?;
    let total = selected.map_or(groups.len(), |index| groups[index].1.len());
    let (range, next) = page(&scope, cursor, limit, total)?;
    let mut cases = Vec::new();
    let mut findings = Vec::new();
    for index in selected.map_or_else(|| range.clone(), |i| i..i + 1) {
        let (group, members) = &groups[index];
        if selected.is_some() {
            cases.extend(members[range.clone()].iter().map(Member::evidence));
        }
        let dates = || members.iter().map(|m| m.date.as_str());
        let amount: BigInt = members.iter().map(|m| m.amount).sum();
        let fee: BigInt = members.iter().map(|m| m.fee).sum();
        findings.push(dict([
            ("finding_id", s(finding(index)?)),
            ("status", s("unresolved")),
            ("wallet_id", s(group.wallet.as_str())),
            ("reason", s(group.reason.as_str())),
            ("asset", s(group.asset.as_str())),
            ("direction", s(group.direction.as_str())),
            ("first_date", s(dates().min().expect("nonempty group"))),
            ("last_date", s(dates().max().expect("nonempty group"))),
            ("case_count", members.len().into()),
            ("amount_msat", s(amount.to_string())),
            ("fee_msat", s(fee.to_string())),
        ]));
    }
    let limitations = "Observed amounts of unresolved review roots only. Groups may include duplicates or unrelated events. Verify each case before asking a shared question. No ownership, basis or tax decision.";
    Ok(dict([
        ("schema_version", 1.into()),
        ("workspace_id", value(profile, "workspace_id")),
        ("profile_id", value(profile, "id")),
        ("input_version", version),
        ("freshness", freshness(conn, profile)?),
        ("investigation", query.clone()),
        ("findings", Value::List(findings)),
        ("cases", Value::List(cases)),
        (
            "coverage",
            dict([
                ("review_roots", (held.len() - waiting.len()).into()),
                ("waiting_excluded", waiting.len().into()),
                ("matching_roots", matched.into()),
                ("matching_groups", groups.len().into()),
                (
                    "page_unit",
                    s(if selected.is_some() {
                        "cases"
                    } else {
                        "findings"
                    }),
                ),
                ("returned", range.len().into()),
                ("remaining", (total - range.end).into()),
            ]),
        ),
        ("next_cursor", next),
        ("limitations", s(limitations)),
    ]))
}
