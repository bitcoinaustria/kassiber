//! Keep a literal URL as an ordinary transaction attachment. Only the local
//! store sees the target. No fetch, account mutation or separate run history.
use super::{artifacts::LinkClass, coordinate, keys, Access, Artifacts, Book, Workbook};
use crate::database_error;
use crate::file_import::attachment::{digest, input_version};
use kassiber_envelope::{get, py_str, AppError};
use kassiber_store::{rusqlite::OptionalExtension, WriteLock};
use kassiber_transactions::{attachments, Scope};
use serde_json::{json, Value};
use std::path::Path;

fn invalid(message: &str) -> AppError {
    AppError::new("validation", message)
}

/// A store root is passed only by the consented apply route.
pub fn run(
    book: &Book<'_>,
    path: &str,
    args: &Value,
    access: Access,
    root: Option<&Path>,
) -> Result<Value, AppError> {
    let required = |field: &str| {
        args[field]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                invalid("Pass a link ref, sheet number, cell and exact book transaction id.")
            })
    };
    let reference = required("ref")?;
    let sheet = args["sheet"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| invalid("Pass a sheet number."))?;
    let cell = required("cell")?;
    let (row, col) = coordinate(cell).ok_or_else(|| invalid("Pass a cell such as C2."))?;
    let transaction = required("transaction")?;
    let workbook = Workbook::read(path)?;
    let found = Artifacts::extract(&workbook);
    let link = found
        .link(reference)
        .filter(|link| {
            link.sources.iter().any(|at| {
                at.sheet_index == sheet
                    && at.range.touches_rows(row, row)
                    && (at.range.first_column..=at.range.last_column).contains(&col)
            })
        })
        .ok_or_else(|| invalid("No such link at this cell."))?;
    let url = link.target();
    let host = link
        .host
        .as_deref()
        .ok_or_else(|| invalid("Missing link host."))?;
    let authority = url
        .strip_prefix("https://")
        .unwrap_or_default()
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if !matches!(link.class, LinkClass::Web | LinkClass::Document)
        || !authority
            .strip_suffix(":443")
            .unwrap_or(authority)
            .eq_ignore_ascii_case(host)
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        || url.len() > 8192
        || url.contains('\\')
        || url.chars().any(|c| kassiber_pytext::is_space(c as u32))
        || url.chars().any(char::is_control)
        || !keys::scan(url).is_empty()
    {
        return Err(invalid(
            "Select an HTTPS document or web link without credentials or wallet material.",
        ));
    }
    let mut ids = found.txids.iter().filter(|tx| {
        tx.sources
            .iter()
            .any(|at| at.sheet_index == sheet && at.range.touches_rows(row, row))
    });
    let Some(tx) = ids.next().filter(|_| ids.next().is_none()) else {
        return Err(invalid(
            "The link row must name exactly one transaction hash.",
        ));
    };
    let lock = root
        .map(|_| WriteLock::begin(book.conn, "workbook_reference"))
        .transpose()
        .map_err(database_error)?;
    let version = input_version(book.conn, book.profile_id)?;
    let (wallet, date, amount, asset, direction): (String, String, String, String, String) = book
        .conn
        .query_row(
            "SELECT w.label, t.occurred_at, CAST(t.amount AS TEXT), t.asset, t.direction
             FROM transactions t JOIN wallets w ON t.wallet_id=w.id AND w.profile_id=t.profile_id
             WHERE t.profile_id=? AND t.id=? AND t.external_id=?",
            [book.profile_id, transaction, &tx.txid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(database_error)?
        .ok_or_else(|| invalid("This book transaction does not match the hash in the link row."))?;
    let existing: Option<String> = book
        .conn
        .query_row(
            "SELECT id FROM attachments
         WHERE profile_id=? AND transaction_id=? AND attachment_type='url' AND source_url=?
         ORDER BY id LIMIT 1",
            [book.profile_id, transaction, url],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    let mut plan = json!({
        "kind": "workbook_reference_plan", "ref": reference, "sheet": sheet, "cell": cell,
        "transaction": transaction, "host": host, "wallet": wallet, "date": date,
        "amount": amount, "asset": asset, "direction": direction, "txid": tx.txid,
        "ready": true, "contacted_network": false, "journal_or_tax_change": false,
    });
    let binding = json!({
        "plan": plan, "profile": book.profile_id, "workspace": book.workspace_id,
        "sha256": workbook.sha256, "input_version": version,
    });
    let hash = digest(
        &kassiber_custody::codec::from_json(&binding)
            .map_err(|_| invalid("Invalid reference plan."))?,
    )?;
    let expected = json!({"plan_digest":hash,"expected_input_version":version,"expected_content_sha256":workbook.sha256});
    let (Some(root), Some(lock)) = (root, lock) else {
        if !access.full() {
            plan = json!({"kind":"workbook_reference_plan","ref":reference,"ready":true,"journal_or_tax_change":false,"contacted_network":false});
        }
        plan["already_attached"] = json!(existing.is_some());
        plan["plan_digest"] = json!(hash);
        plan["apply_with"] = expected;
        return Ok(plan);
    };
    if !expected
        .as_object()
        .unwrap()
        .iter()
        .all(|(field, value)| args[field] == *value)
    {
        return Err(AppError::new(
            "workbook_reference_stale",
            "The book, file or selection changed. Plan again.",
        ));
    }
    let already = existing.is_some();
    let id = if let Some(id) = existing {
        id
    } else {
        let added = attachments::execute(
            &lock,
            Some(&Scope {
                workspace_id: book.workspace_id,
                profile_id: book.profile_id,
            }),
            root,
            &attachments::Command::Add {
                transaction: transaction.to_owned(),
                file: None,
                url: Some(url.to_owned()),
                label: Some({
                    let suffix = format!(
                        " · {sheet}!{} · {}",
                        super::a1(row, col),
                        &workbook.sha256[..12]
                    );
                    let prefix: String = host.chars().take(200 - suffix.chars().count()).collect();
                    format!("{prefix}{suffix}")
                }),
                media_type: None,
            },
        )?;
        if get(&added, "transaction_id").map(py_str).as_deref() != Some(transaction) {
            return Err(invalid("The transaction could not be resolved exactly."));
        }
        get(&added, "id")
            .map(py_str)
            .ok_or_else(|| invalid("Missing attachment receipt."))?
    };
    lock.commit().map_err(database_error)?;
    Ok(
        json!({"kind":"workbook_reference_receipt","attachment_id":id,"already_attached":already,"applied":!already,"contacted_network":false,"journal_or_tax_change":false,"plan_digest":hash}),
    )
}
