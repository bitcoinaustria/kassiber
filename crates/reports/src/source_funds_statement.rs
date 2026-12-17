//! Holder-reviewed claims live in the immutable case, never in the journal.
//! Only the positive projection below may reach a compact PDF or ZIP.
use super::*;
use kassiber_custody::codec::{from_json, to_json};
use serde_json::{json, Value as J};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn file(a: &Value) -> bool {
    text(a, "attachment_type") == "file"
        && matches!(value(a,"sha256"),Value::Str(v) if v.as_str().is_some_and(|s|s.len()==64 && s.bytes().all(|c|c.is_ascii_hexdigit())))
}

fn invalid(msg: &str) -> AppError {
    AppError::new("validation", msg)
}
fn fields(row: &J, keys: &[&str]) -> Result<()> {
    if !row
        .as_object()
        .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
    {
        return Err(invalid("Unsupported statement field"));
    }
    Ok(())
}
fn entries<'a>(row: &'a J, key: &str) -> Result<&'a [J]> {
    match row.get(key) {
        None => Ok(&[]),
        Some(J::Array(a)) if a.len() <= 50 => Ok(a),
        _ => Err(invalid("Expected a list of at most 50 statement entries")),
    }
}
fn string<'a>(row: &'a J, key: &str) -> Result<&'a str> {
    row[key]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 256)
        .ok_or_else(|| invalid("Missing or invalid statement value"))
}
fn choice<'a>(row: &'a J, key: &str, choices: &[&str]) -> Result<&'a str> {
    string(row, key)
        .ok()
        .filter(|v| choices.contains(v))
        .ok_or_else(|| invalid("Unsupported statement choice"))
}
fn public(row: &J) -> Result<bool> {
    permission(row, "share")
}
fn permission(row: &J, key: &str) -> Result<bool> {
    match row.get(key) {
        None => Ok(false),
        Some(J::Bool(v)) => Ok(*v),
        _ => Err(invalid("Disclosure requires a boolean")),
    }
}
pub(super) fn units(raw: &str, scale: usize) -> Option<i64> {
    let (a, b) = raw.split_once('.').unwrap_or((raw, ""));
    if raw.len() > 30
        || raw.ends_with('.')
        || a.is_empty()
        || b.len() > scale
        || !a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    format!("{a}{b:0<scale$}")
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0)
}
fn cents(row: &J) -> Result<i64> {
    units(string(row, "eur")?, 2)
        .ok_or_else(|| invalid("Enter a positive EUR amount with at most two decimal places"))
}
pub(super) fn eur(n: i64) -> String {
    format!("{}.{:02}", n / 100, n % 100)
}
const ORIGINS: &[&str] = &[
    "salary",
    "savings",
    "business",
    "gift",
    "inheritance",
    "asset_sale",
    "investment",
    "rent",
    "pension",
    "other",
    "unknown",
];
fn funding(row: &J, price: Option<&str>) -> Result<J> {
    fields(
        row,
        &[
            "source_id",
            "eur",
            "origins",
            "availability",
            "share",
            "share_quantity",
        ],
    )?;
    let total = cents(row)?;
    if let Some(price) = price {
        if eur(total).parse::<Decimal>().ok() != price.parse::<Decimal>().ok() {
            return Err(invalid(
                "Purchase amount conflicts with the recorded EUR value",
            ));
        }
    }
    let availability = choice(row, "availability", &["declared", "unavailable", "unknown"])?;
    let mut sum = 0_i64;
    let mut origins = vec![];
    for part in entries(row, "origins")? {
        fields(part, &["kind", "eur", "from"])?;
        let kind = choice(part, "kind", ORIGINS)?;
        let amount = cents(part)?;
        sum = sum
            .checked_add(amount)
            .ok_or_else(|| invalid("Funding amount too large"))?;
        let mut item = json!({"kind":kind,"eur":eur(amount)});
        if part.get("from").is_some() {
            let from = choice(part, "from", ORIGINS)?;
            if kind != "savings" || from == "savings" {
                return Err(invalid("Only savings can specify an underlying source"));
            }
            item["from"] = json!(from);
        }
        origins.push(item);
    }
    if !origins.is_empty() && sum != total {
        return Err(invalid(
            "Funding sources must add up to the full purchase price",
        ));
    }
    if availability == "unknown" && origins.iter().any(|o| o["kind"] != "unknown") {
        return Err(invalid("Unknown funding cannot assert a known source"));
    }
    Ok(json!({"eur":eur(total),"availability":availability,"origins":origins}))
}
fn wire(v: J) -> Result<Value> {
    from_json(&v).map_err(|_| invalid("Invalid statement"))
}
fn nodes(report: &Value) -> &[Value] {
    artifact_csv::list(value(value(report, "graph"), "nodes"))
}
fn purchase_price(conn: &Connection, profile: &str, node: &Value) -> Result<Option<String>> {
    if text(node, "fiat_currency") != "EUR" {
        return Ok(None);
    }
    // Round only the statement projection. The journal retains the exact price.
    let price = |raw: String| -> Result<Option<String>> {
        let value = raw.parse::<Decimal>().map_err(arithmetic)?;
        Ok(Some(
            value
                .quantize(-2, &Context::new(32, Rounding::HalfUp))
                .map_err(arithmetic)?
                .to_string(),
        ))
    };
    if let Some(id) = text(node, "source_id").strip_prefix("journal:") {
        let row = super::source_funds_report::transaction(conn, profile, id)?
            .ok_or_else(|| invalid("Missing purchase transaction"))?;
        if truthy(value(&row, "fiat_value_exact")) {
            return price(text(&row, "fiat_value_exact"));
        }
    }
    if truthy(value(node, "fiat_value")) {
        price(text(node, "fiat_value"))
    } else {
        Ok(None)
    }
}
fn day(raw: &str) -> Option<&str> {
    let d = raw.get(..10)?;
    (kassiber_pytext::iso_datetime(d)?.date() == d).then_some(d)
}
fn delta(before: &J, after: &J) -> J {
    let mut changes = vec![];
    for key in [
        "purchases",
        "sale",
        "documents",
        "txids",
        "payment_path",
        "attachments",
        "target_amount_msat",
    ] {
        if before[key] != after[key] {
            changes.push(json!({"field":key,"before":before[key],"after":after[key]}));
        }
    }
    J::Array(changes)
}
fn shared(report: &Value) -> J {
    let p = value(report, "disclosure_preview");
    let mut shared = to_json(value(p, "statement"));
    if shared.is_null() {
        shared = json!({"purchases":[],"documents":[]});
    }
    shared["txids"] = to_json(value(p, "txids"));
    shared["payment_path"] = to_json(value(p, "payment_path"));
    shared["target_amount_msat"] = json!(text(value(report, "allocations"), "target_amount_msat"));
    shared["attachments"] = json!(artifact_csv::list(value(p, "attachments"))
        .iter()
        .map(|r| text(r, "id"))
        .collect::<Vec<_>>());
    shared
}

pub(super) fn plan(
    conn: &Connection,
    profile: &Value,
    report: &mut Value,
    recipe: &Value,
    evidence: &[Value],
) -> Result<Value> {
    let profile_id = text(profile, "id");
    let target = text(value(report, "target"), "transaction_id");
    let mut purchases = BTreeMap::new();
    let mut requirements = vec![];
    let mut txs = BTreeSet::from([target.clone()]);
    for node in nodes(report) {
        if text(node, "node_type") == "transaction" {
            txs.insert(text(node, "transaction_id"));
        }
        if text(node, "source_type") != "fiat_purchase" {
            continue;
        }
        let id = text(node, "source_id");
        let price = purchase_price(conn, &profile_id, node)?;
        let date = text(node, "acquired_at");
        let date = day(&date).map(str::to_owned);
        // The EUR price is for the entire purchase, even on a partial route.
        // No client-supplied quantity or proportional allocation can stand in for it.
        let btc_msat = (text(node, "asset") == "BTC")
            .then(|| int(node, "amount_msat"))
            .filter(|n| *n > 0);
        let mut item = json!({"source_id":id,"date":date,"eur":price,"bank_matched":truthy(value(node,"bank_evidence"))});
        if let Some(msat) = btc_msat {
            item["btc_msat"] = json!(msat);
        }
        requirements.push(item);
        purchases.insert(id, (price, date, text(node, "fiat_currency"), btc_msat));
    }
    let mut result = json!({"purchases":requirements,"gaps":[],"changes":[]});
    let Some(raw) = get(recipe, "statement") else {
        result["gaps"] = J::Array(
            purchases
                .keys()
                .flat_map(|id| {
                    ["purchase", "funding", "origin"]
                        .map(|role| json!({"role":role,"source_id":id}))
                })
                .collect(),
        );
        return wire(result);
    };
    if !source_funds_disclosure::summary_only(value(report, "report_options")) {
        return Err(invalid(
            "Use the compact disclosure layout with a statement",
        ));
    }
    let d = to_json(raw);
    fields(&d, &["purchases", "sale", "documents", "previous_case"])?;
    let mut shown = vec![];
    let mut linked = BTreeSet::new();
    let mut declared = BTreeSet::new();
    let mut gaps = vec![];
    for row in entries(&d, "purchases")? {
        let id = string(row, "source_id")?;
        let (price, date, currency, btc_msat) = purchases
            .get(id)
            .ok_or_else(|| invalid("Purchase is outside this case"))?;
        if !linked.insert(id) || !matches!(currency.as_str(), "EUR" | "" | "None") {
            return Err(invalid("Duplicate purchase or non-EUR transaction"));
        }
        let mut claim = funding(row, price.as_deref())?;
        if claim["availability"] == "declared" {
            declared.insert(id);
        }
        let share = public(row)?;
        if permission(row, "share_quantity")? {
            if !share {
                return Err(invalid("A purchase quantity requires a shared purchase"));
            }
            claim["btc_msat"] =
                json!(btc_msat.ok_or_else(|| invalid("Missing BTC purchase quantity"))?);
        }
        if share {
            claim["date"] = json!(date);
            claim["reference"] = json!(purchases.keys().position(|k| k == id).unwrap() + 1);
            shown.push(claim);
        }
    }
    let mut projection = json!({"purchases":shown,"documents":[]});
    if let Some(sale) = d.get("sale") {
        fields(sale, &["date", "eur", "share"])?;
        let date = string(sale, "date")?;
        let today: String = conn
            .query_row("SELECT date('now')", [], |row| row.get(0))
            .map_err(sql_error)?;
        if day(date) != Some(date)
            || date > today.as_str()
            || text(value(report, "purpose"), "type") != "existing_transaction"
            || day(&text(value(report, "target"), "occurred_at")).is_none_or(|t| date < t)
        {
            return Err(invalid(
                "An actual sale requires a valid date on or after the target transaction",
            ));
        }
        let proceeds = cents(sale)?;
        if public(sale)? {
            projection["sale"] = json!({"date":date,"net_eur":eur(proceeds)});
        }
    }
    let mut originals = vec![];
    let mut assigned = BTreeSet::new();
    let mut hashes = BTreeMap::new();
    let mut releases = BTreeMap::new();
    let mut claims = BTreeSet::new();
    let mut summaries = vec![];
    for doc in entries(&d, "documents")? {
        fields(doc, &["attachment_id", "role", "subject", "release"])?;
        let id = string(doc, "attachment_id")?;
        let a = evidence
            .iter()
            .find(|r| text(r, "id") == id && file(r))
            .ok_or_else(|| {
                invalid("Choose a managed file from this case. Links are private references")
            })?;
        let role = choice(
            doc,
            "role",
            &["purchase", "funding", "transfer", "swap", "receipt", "sale"],
        )?;
        let subject = string(doc, "subject")?;
        let release = choice(doc, "release", &["internal", "summary", "original"])?;
        hashes.insert(id, text(a, "sha256"));
        if releases
            .insert(id, release)
            .is_some_and(|prior| prior != release)
        {
            return Err(invalid("Choose one disclosure level per file"));
        }
        let mut summary =
            json!({"role":role,"release":release,"kind":super::source_funds_inspect::kind(a)});
        match role {
            "purchase" | "funding" => {
                let index = purchases
                    .keys()
                    .position(|k| k == subject)
                    .ok_or_else(|| invalid("Select a purchase in this case"))?;
                if role == "funding" && linked.contains(subject) && !declared.contains(subject) {
                    return Err(invalid(
                        "Funding marked unavailable or unknown has an assigned document",
                    ));
                }
                summary["reference"] = json!(index + 1);
            }
            "sale" if subject == target && d.get("sale").is_some() => {}
            "receipt" if subject == target => {}
            "transfer" | "swap" if txs.contains(subject) => {}
            _ => {
                return Err(invalid(
                    "Document does not name a compatible claim in this case",
                ))
            }
        }
        if !assigned.insert((id, role, subject)) {
            return Err(invalid("Duplicate evidence assignment"));
        }
        claims.insert((role, subject));
        if release == "internal" {
            continue;
        }
        if release == "original" {
            let number = originals
                .iter()
                .position(|r: &Value| text(r, "id") == id)
                .unwrap_or(originals.len());
            if number == originals.len() {
                originals.push(dict([
                    ("id", s(id)),
                    ("attachment_type", s("file")),
                    ("label", s(format!("Document-{:02}", number + 1))),
                    ("sha256", value(a, "sha256").clone()),
                ]));
            }
            summary["number"] = json!(number + 1);
        }
        summaries.push(summary);
    }
    for id in purchases.keys() {
        for role in ["purchase", "funding"] {
            if !claims.contains(&(role, id.as_str())) {
                gaps.push(json!({"role":role,"source_id":id}));
            }
        }
        if !linked.contains(id.as_str())
            || entries(&d, "purchases")?.iter().any(|row| {
                row["source_id"] == *id
                    && row["origins"].as_array().is_none_or(|parts| {
                        parts.is_empty() || parts.iter().any(|part| part["kind"] == "unknown")
                    })
            })
        {
            gaps.push(json!({"role":"origin","source_id":id}));
        }
    }
    if d.get("sale").is_some() && !claims.contains(&("sale", target.as_str())) {
        gaps.push(json!({"role":"sale"}));
    }
    result["gaps"] = json!(gaps);
    projection["documents"] = json!(summaries);
    let mut preview = value(report, "disclosure_preview").clone();
    if !originals.is_empty() {
        let excluded = artifact_csv::list(value(&preview, "excluded"))
            .iter()
            .filter(|v| **v != s("attachments"))
            .cloned()
            .collect();
        replace(&mut preview, "excluded", Value::List(excluded));
    }
    replace(&mut preview, "attachments", Value::List(originals));
    replace(&mut preview, "statement", wire(projection)?);
    replace(report, "disclosure_preview", preview);
    replace(report, "holder_review", raw.clone());
    replace(report, "holder_digests", wire(json!(hashes))?);
    if d.get("previous_case").is_some() {
        let prior = source_funds_pdf::load_case(conn, profile, string(&d, "previous_case")?)?;
        if text(value(&prior, "target"), "transaction_id") != target
            || !source_funds_disclosure::summary_only(value(&prior, "report_options"))
        {
            return Err(invalid("Compare a compact case for this target"));
        }
        result["changes"] = delta(&shared(&prior), &shared(report));
        if let Some(previous) = get(&prior, "holder_review") {
            let mut reuse = to_json(previous);
            if let Some(fields) = reuse.as_object_mut() {
                fields.remove("previous_case");
                if let Some(J::Array(rows)) = fields.get_mut("purchases") {
                    rows.retain(|row| {
                        row["source_id"]
                            .as_str()
                            .and_then(|id| purchases.get(id))
                            .is_some_and(|(price, _, currency, _)| {
                                matches!(currency.as_str(), "EUR" | "" | "None")
                                    && funding(row, price.as_deref()).is_ok()
                            })
                    });
                }
                if text(value(report, "purpose"), "type") != "existing_transaction" {
                    fields.remove("sale");
                }
                let has_sale = fields.contains_key("sale");
                if let Some(J::Array(rows)) = fields.get_mut("documents") {
                    rows.retain(|doc| {
                        let Some(subject) = doc["subject"].as_str() else {
                            return false;
                        };
                        let compatible = match doc["role"].as_str() {
                            Some("purchase" | "funding") => purchases.contains_key(subject),
                            Some("sale") => has_sale && subject == target,
                            Some("receipt") => subject == target,
                            Some("transfer" | "swap") => txs.contains(subject),
                            _ => false,
                        };
                        compatible
                            && doc["attachment_id"].as_str().is_some_and(|id| {
                                evidence.iter().any(|a| {
                                    text(a, "id") == id
                                        && file(a)
                                        && value(a, "sha256")
                                            == value(value(&prior, "holder_digests"), id)
                                })
                            })
                    });
                    for row in rows {
                        row["release"] = json!("internal");
                    }
                }
                if let Some(J::Array(rows)) = fields.get_mut("purchases") {
                    for row in rows {
                        if let Some(fields) = row.as_object_mut() {
                            fields.remove("share_quantity");
                        }
                        row["share"] = json!(false);
                    }
                }
                if let Some(sale) = fields.get_mut("sale") {
                    sale["share"] = json!(false);
                }
            }
            result["local_reuse"] = reuse;
        }
    }
    wire(result)
}
