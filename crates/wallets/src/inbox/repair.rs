//! File-bound numeric fixes for a recognized export.
use super::*;

/// A repair always uses the same provider and its complete table, including
/// the other side of a trade. Never pass a failed provider row to the ledger.
pub(in crate::file_import) fn repair_preview(
    bytes: &[u8],
    path: &Path,
    plan: &table_match::Plan,
) -> Result<Value, AppError> {
    repaired(bytes, path, plan, true, None).map(|(_, preview)| preview)
}

pub(super) fn repaired(
    bytes: &[u8],
    path: &Path,
    plan: &table_match::Plan,
    preview: bool,
    zone: Option<&str>,
) -> Result<(Candidate, Value), AppError> {
    let stale = || crate::file_import::preview_stale("corrections");
    let digest = crate::file_import::sha256_hex(bytes);
    plan.check_digest(&digest)?;
    let chosen = plan.timezone.as_deref();
    if zone.zip(chosen).is_some_and(|(a, b)| a != b) {
        return Err(stale());
    }
    let zone = zone.or(chosen);
    let original = inspect_in_zone(bytes, false, path, zone);
    if !original.can_repair {
        return Err(stale());
    }
    let text = csv::utf8(bytes).map_err(|_| stale())?;
    let body = bitpanda::table(text).unwrap_or(text);
    let mut at = text[..text.len() - body.len()].lines().count();
    let mut records = vec![];
    let mut numbers = vec![];
    platform_csv::visit_inbox(body, None, |row| {
        at += 1;
        if row.iter().any(|v| !v.trim().is_empty()) {
            numbers.push(at);
            records.push(row);
        }
        Ok(())
    })?;
    let provider_header = |row: &Vec<String>| matches!(recognize(&names(row)), Recognized::Provider(f) if f.name() == original.format);
    let start = records
        .iter()
        .take(MAX_TITLE_ROWS)
        .position(provider_header)
        .ok_or_else(stale)?;
    records.drain(..start);
    numbers.drain(..start);
    let header = records[0].clone();
    let allowed = |i: usize| header.get(i).is_some_and(|h| issues::decimal_header(h));
    for (&(row, column), value) in &plan.edits {
        let i = numbers.binary_search(&row).map_err(|_| stale())?;
        if i == 0 || !allowed(column) || records[i].len() != header.len() {
            return Err(stale());
        }
        records[i][column] = value.replace(',', ".");
    }
    let mut result = table(None, records, false, path, zone);
    if result.format != original.format {
        return Err(stale());
    }
    result.native = false;
    if !preview {
        return Ok((result, Value::Null));
    }
    let failed = result.issue.and_then(|(at, _)| at);
    let focus = failed
        .or_else(|| original.issue.and_then(|(at, _)| at))
        .ok_or_else(stale)?;
    let focus_row = *numbers.get(focus).ok_or_else(stale)?;
    let mut sample = vec![];
    let mut booked = vec![];
    // Only keep the five original rows shown. Re-read from the same
    // screened bytes, so normalized provider records never replace them.
    let window = &numbers[focus.saturating_sub(2).max(1)..numbers.len().min(focus + 3)];
    at = text[..text.len() - body.len()].lines().count();
    platform_csv::visit_inbox(body, None, |cells| {
        at += 1;
        if window.contains(&at) {
            sample.push(json!({"row":at,"cells":cells}));
            let status = if failed.is_some() && at == focus_row {
                "error"
            } else {
                "context"
            };
            booked.push(json!({"row":at,"status":status}));
        }
        Ok(())
    })?;
    let columns: Vec<_> = header
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let field = if allowed(i) { "amount" } else { "note" };
            json!({"index":i,"header":name,"field":field,"fields":[],"units":[]})
        })
        .collect();
    let ready = result.reading.as_ref().map_or(0, |r| r.records.len());
    let answer = json!({"digest":digest,"file":{"name":path.file_name().unwrap_or_default().to_string_lossy()},
        "plan":plan.to_json(),"rows":sample,"booked":booked,"questions":[],"columns":columns,
        "counts":{"rows":numbers.len()-1,"error":usize::from(ready==0),"ready":ready},
        "repair_row":focus_row,"repair_reason":result.issue.map(|(_,reason)|reason)});
    Ok((result, answer))
}
