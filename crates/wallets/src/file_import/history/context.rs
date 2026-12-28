//! Some legacy exports identify the unit or the account of the report in
//! their base name. Only a strictly parsed unit or direction enters the
//! screened table. Never retain the path or an address in history evidence.
use super::*;
use std::path::Path;

pub(super) const CONTEXT: &str = "export context";
pub(in crate::file_import) fn prepare(
    source: Source,
    path: &Path,
    table: &mut [Vec<String>],
) -> Checked<bool> {
    let provider = source.provider();
    if let Some(normalize) = provider.normalize_unnamed {
        normalize(table.first_mut().ok_or("columns")?)?;
        return Ok(true);
    }
    let Some(prepare) = provider.prepare else {
        return Ok(false);
    };
    let name = path.file_stem().and_then(|s| s.to_str()).ok_or("asset")?;
    if table
        .first()
        .ok_or("columns")?
        .iter()
        .any(|c| river::column(c) == CONTEXT)
    {
        return Err("columns");
    }
    prepare(name, table)?;
    Ok(true)
}

pub(super) fn asset(table: &mut [Vec<String>], code: &str, allowed: &[&str]) -> Checked<()> {
    if !allowed.contains(&code) {
        return Err("asset");
    }
    for row in &mut table[1..] {
        row.push(code.to_owned());
    }
    table[0].push(CONTEXT.into());
    Ok(())
}

pub(super) fn account(table: &mut [Vec<String>], key: &str) -> Checked<()> {
    let index = |field| {
        table[0]
            .iter()
            .position(|v| river::column(v) == field)
            .ok_or("columns")
    };
    let (from, to) = (index("from")?, index("to")?);
    for row in &mut table[1..] {
        let direction = match (
            row.get(from).ok_or("columns")? == key,
            row.get(to).ok_or("columns")? == key,
        ) {
            (true, false) => "withdrawal",
            (false, true) => "deposit",
            _ => return Err("columns"),
        };
        row.push(direction.into());
    }
    table[0].push(CONTEXT.into());
    Ok(())
}

pub(super) fn account_in_name(
    name: &str,
    table: &mut [Vec<String>],
    matches: fn(&str) -> bool,
) -> Checked<()> {
    let mut keys = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| matches(s));
    let key = keys.next().ok_or("columns")?;
    if keys.next().is_some() {
        return Err("columns");
    }
    account(table, key)
}

pub(super) fn direction(value: &str) -> Checked<&'static str> {
    match value {
        "deposit" => Ok("deposit"),
        "withdrawal" => Ok("withdrawal"),
        _ => Err(KIND),
    }
}
