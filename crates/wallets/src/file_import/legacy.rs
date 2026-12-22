//! Inspect run membership and pre-run observations separately. A repeated txid
//! is neither evidence of a bad import nor a reason to merge two rows.
use super::*;

enum Scope<'a> {
    Batch(&'a str),
    Wallet(&'a str),
}

fn checked_csv(format: Format) -> bool {
    matches!(
        format,
        Format::Csv
            | Format::Phoenix
            | Format::BtcpayCsv
            | Format::River
            | Format::Bull
            | Format::BullWallet
            | Format::Pocket
            | Format::TwentyOne
    )
}

/// A repeated export cannot undo a prior exclusion. Report the match
/// alongside other retained decisions without blocking unrelated rows.
pub(super) fn excluded_notice(format: Option<&str>, row: &Fields) -> Option<Py> {
    (truthy(row.get("excluded"))
        && format
            .and_then(Format::from_source_format)
            .is_some_and(checked_csv)
        && serde_json::from_str::<Json>(&string(row, "raw_json")).is_ok_and(|raw| {
            raw.as_object()
                .is_some_and(|obj| obj.keys().any(|key| key.starts_with('\u{feff}')))
        }))
    .then(|| changed::entry(row, "excluded", "true".into(), "false".into()))
}

/// Count active candidates without projecting any user-supplied key or
/// value. A JSON string can contain a literal or escaped U+FEFF.
fn candidates(
    conn: &Connection,
    profile: &str,
    format: Format,
    scope: Scope<'_>,
) -> Result<Option<(String, i64)>, AppError> {
    let predicate = match format {
        format if checked_csv(format) => {
            "(instr(t.raw_json, char(65279)) OR instr(t.raw_json, '\\u'))
             AND EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(t.raw_json)
                THEN t.raw_json ELSE '{}' END) j WHERE substr(j.key,1,1)=char(65279)
                AND (?2<>'csv' OR lower(trim(substr(j.key,2),' '||char(34))) IN
                    ('txid','id','external_id_kind','date','timestamp','occurred_at','confirmed_at',
                     'direction','asset','amount','fee','amount_includes_fee','fiat_value','fiat_rate',
                     'fiat_currency','payment_hash','swap_refund_funding_txid','swap_refund_funding_vout','raw_json')))"
        }
        Format::Binance => {
            "t.occurred_at < '2009-01-03' AND EXISTS (SELECT 1 FROM json_each(
             CASE WHEN json_valid(t.raw_json) THEN t.raw_json ELSE '{}' END) j
             WHERE lower(trim(j.key))='divtime')"
        }
        _ => return Ok(None),
    };
    // Older books can predate run membership entirely. With no source
    // format on the row, fail closed for the same family of damaged keys.
    if let Scope::Wallet(wallet) = scope {
        let sql = format!(
            "SELECT count(*) FROM transactions t
             WHERE t.profile_id=?1 AND t.wallet_id=?3 AND t.excluded=0
             AND {predicate} AND NOT EXISTS (SELECT 1 FROM import_batch_transactions bt
                 WHERE bt.transaction_id=t.id)"
        );
        let rows: i64 = conn
            .query_row(&sql, params![profile, format.name(), wallet], |r| r.get(0))
            .map_err(database_error)?;
        if rows > 0 {
            return Err(AppError::new("conflict", "Older transactions without an import run may have a misread column or timestamp.")
                .with_details(dict([("rows", Py::from(rows))]))
                .with_hint("Compare the original export with each affected transaction. Exclude only incorrect bookings. A repeated import cannot undo an exclusion."));
        }
    }
    // Let SQLite look up a listed run directly by primary key.
    let (column, reference) = match scope {
        Scope::Batch(id) => ("b.id", id),
        Scope::Wallet(id) => ("b.wallet_id", id),
    };
    let sql = format!(
        "SELECT b.id, count(*) FROM import_batches b
        JOIN import_batch_transactions bt ON bt.batch_id=b.id
        JOIN transactions t ON t.id=bt.transaction_id AND t.profile_id=b.profile_id
            AND t.wallet_id=b.wallet_id
        WHERE b.profile_id=?1 AND b.source_format=?2 AND t.excluded=0
            AND {column}=?3
            AND {predicate}
        GROUP BY b.id ORDER BY b.imported_at DESC, b.id DESC LIMIT 1"
    );
    conn.query_row(&sql, params![profile, format.name(), reference], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
    .map_err(database_error)
}

/// The same warning is shown with a run and its rollback plan.
pub fn review(
    conn: &Connection,
    profile: &str,
    format: &str,
    batch: &str,
) -> Result<Option<Py>, AppError> {
    let Some(format) = Format::from_source_format(format) else {
        return Ok(None);
    };
    Ok(
        candidates(conn, profile, format, Scope::Batch(batch))?.map(|(_, rows)| {
            dict([
                (
                    "reason",
                    s(if format == Format::Binance {
                        "dividend_time"
                    } else {
                        "csv_bom"
                    }),
                ),
                ("rows", Py::from(rows)),
            ])
        }),
    )
}

/// Under the import's write lock, before matching or enriching anything.
/// A lost id, asset or direction can escape normal changed-row matching.
pub(super) fn guard(
    conn: &kassiber_store::WriteLock<'_>,
    request: &Request,
    wallet: &str,
) -> Result<(), AppError> {
    if let Some((batch, rows)) = candidates(
        conn,
        &request.profile_id,
        request.format,
        Scope::Wallet(wallet),
    )? {
        return Err(AppError::new("conflict", "An earlier import may have misread a column or timestamp.")
            .with_details(dict([("import_batch_id", s(batch)), ("rows", Py::from(rows))]))
            .with_hint("Compare the original export with the book. Preview all removals with imports rollback --batch <id> before deciding whether to undo that run. Re-importing now could duplicate transactions."));
    }
    Ok(())
}
