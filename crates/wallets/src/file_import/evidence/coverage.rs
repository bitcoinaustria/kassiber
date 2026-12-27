//! Replace a stored export only when a later import covers both its evidence
//! and its accepted transactions. Never infer this from dates or row counts.
use super::*;

type Hash = [u8; 32];

struct Table {
    preamble: Hash,
    header: Vec<String>,
    rows: Vec<Hash>,
}

impl Table {
    fn read(bytes: &[u8], format: Format) -> Option<Self> {
        let (text, _) = workbook::decoded(bytes).ok()?;
        let body = if format == Format::Bitpanda {
            exchange_api::bitpanda::export::table(&text)?
        } else {
            &text
        };
        let mut preamble = Sha256::new();
        preamble.update(&text.as_bytes()[..text.len() - body.len()]);
        let delimiter = platform_csv::sniffed_delimiter(body).unwrap_or(',');
        let mut header = None;
        let mut rows = Vec::new();
        // Keep spaces, empty fields and all unused columns. A physical line
        // inside a quoted field is not a separate record.
        platform_csv::visit_inbox(body, 256, Some(delimiter), |row| {
            // The reader emits a spacer for the LF in CRLF. A quoted
            // empty field still has a column and remains part of the data.
            if row.is_empty() {
                return Ok(());
            }
            if header.is_none() && row.len() == 1 {
                preamble.update((row[0].len() as u64).to_le_bytes());
                preamble.update(row[0].as_bytes());
            } else if header.is_none() {
                header = Some(row);
            } else {
                if rows.len() >= 500_000 {
                    return Err(unavailable());
                }
                let mut digest = Sha256::new();
                for value in row {
                    digest.update((value.len() as u64).to_le_bytes());
                    digest.update(value.as_bytes());
                }
                rows.push(digest.finalize().into());
            }
            Ok(())
        })
        .ok()?;
        let header = header?;
        if rows.is_empty() {
            return None;
        }
        rows.sort_unstable();
        Some(Self {
            preamble: preamble.finalize().into(),
            header,
            rows,
        })
    }

    fn covers(&self, old: &Self) -> bool {
        // Sorted multisets: each occurrence needs its own matching record.
        let mut available = self.rows.iter();
        self.preamble == old.preamble
            && self.header == old.header
            && self.rows.len() >= old.rows.len()
            && old.rows.iter().all(|wanted| available.any(|r| r == wanted))
    }
}

enum Contents {
    Csv(Table),
    Reports(BTreeMap<String, Table>),
    Workbook(Vec<workbook::Sheet>, BTreeMap<String, Hash>),
}

impl Contents {
    fn read(bytes: &[u8], format: Format) -> Option<Self> {
        if !bytes.starts_with(b"PK\x03\x04") {
            return Table::read(bytes, format).map(Self::Csv);
        }
        let entries = ledger::xlsx::unpack(bytes.to_vec()).ok()?;
        if format == Format::Bitfinex
            && entries
                .keys()
                .all(|k| k.to_ascii_lowercase().ends_with(".csv"))
        {
            let reports = entries
                .into_iter()
                .map(|(name, bytes)| Some((name, Table::read(&bytes, format)?)))
                .collect::<Option<_>>()?;
            return Some(Self::Reports(reports));
        }
        // Adding a row can renumber the shared strings of *other* sheets.
        // Compare resolved cells in every sheet, including hidden ones. Keep
        // other package parts (styles, comments, relationships, etc.) exact.
        let parts = entries
            .iter()
            .filter(|(name, _)| {
                !(name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml")
                    || *name == "xl/sharedStrings.xml")
            })
            .map(|(name, bytes)| (name.clone(), Sha256::digest(bytes).into()))
            .collect();
        let (sheets, unread) = workbook::spreadsheet_parts(entries).ok()?;
        if sheets.is_empty()
            || unread.iter().any(|part| part.what != "formatting")
            || sheets
                .iter()
                .any(|s| !s.plain_grid || !s.not_read.is_empty())
        {
            return None;
        }
        Some(Self::Workbook(sheets, parts))
    }

    fn covers(&self, old: &Self) -> bool {
        match (self, old) {
            (Self::Csv(new), Self::Csv(old)) => new.covers(old),
            (Self::Reports(new), Self::Reports(old)) => old
                .iter()
                .all(|(name, table)| new.get(name).is_some_and(|new| new.covers(table))),
            (Self::Workbook(new, parts), Self::Workbook(old, prior)) => {
                parts == prior
                    && new.len() == old.len()
                    && old.iter().zip(new).all(|(a, b)| {
                        a.name == b.name
                            && a.state == b.state
                            && a.kind == b.kind
                            && a.comments == b.comments
                            && a.hyperlinks == b.hyperlinks
                            && a.merged == b.merged
                            && a.hidden_rows == b.hidden_rows
                            && a.hidden_data_rows == b.hidden_data_rows
                            && a.rows.iter().all(|(n, row)| b.rows.get(n) == Some(row))
                    })
            }
            _ => false,
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Source {
    hash: String,
    name: String,
}

fn sources(conn: &Connection, profile: &str, batch: &str) -> Result<Vec<Source>, AppError> {
    let mut query = conn
        .prepare_cached(
            "SELECT sha256, filename FROM import_sources
         WHERE profile_id=? AND batch_id=? ORDER BY sha256",
        )
        .map_err(database_error)?;
    let rows = query
        .query_map(params![profile, batch], |r| {
            Ok(Source {
                hash: r.get(0)?,
                name: r.get(1)?,
            })
        })
        .map_err(database_error)?;
    rows.collect::<Result<_, _>>().map_err(database_error)
}

fn load(
    conn: &Connection,
    profile: &str,
    files: &[Source],
    format: Format,
    remaining: &mut usize,
) -> Result<Option<Vec<Contents>>, AppError> {
    let mut query = conn.prepare_cached(
        "SELECT content FROM import_originals WHERE profile_id=? AND sha256=? AND length(content)<=?",
    ).map_err(database_error)?;
    let mut parsed = Vec::new();
    for file in files {
        let mut rows = query
            .query(params![profile, file.hash, *remaining as i64])
            .map_err(database_error)?;
        let Some(row) = rows.next().map_err(database_error)? else {
            return Ok(None);
        };
        let bytes = row
            .get_ref(0)
            .map_err(database_error)?
            .as_blob()
            .map_err(|_| unavailable())?;
        *remaining -= bytes.len();
        if sha256_hex(bytes) != file.hash {
            return Ok(None);
        }
        let Some(contents) = Contents::read(bytes, format) else {
            return Ok(None);
        };
        parsed.push(contents);
    }
    Ok(Some(parsed))
}

// Bisq pairs are one unit. Each file needs a distinct, unambiguous successor.
fn covering_files(old: &[Contents], new: &[Contents]) -> Option<Vec<usize>> {
    let mut assigned = Vec::new();
    for prior in old {
        let mut found = new
            .iter()
            .enumerate()
            .filter(|(_, file)| file.covers(prior));
        let (i, _) = found.next()?;
        if found.next().is_some() || assigned.contains(&i) {
            return None;
        }
        assigned.push(i);
    }
    Some(assigned)
}

// A skipped correction is not an accepted match. Restored legacy files
// can have only insertion membership. Price matches also bind the source row.
fn covers_links(conn: &Connection, old: &str, new: &str) -> Result<bool, AppError> {
    conn.query_row(
        "SELECT NOT EXISTS (
            SELECT 1 FROM import_evidence_links l WHERE l.batch_id=?1
            AND NOT EXISTS (SELECT 1 FROM import_evidence_links m WHERE m.batch_id=?2
                AND m.transaction_id=l.transaction_id AND m.row_sha256 IS l.row_sha256)
         ) AND NOT EXISTS (
            SELECT 1 FROM import_batch_transactions t WHERE t.batch_id=?1
            AND NOT EXISTS (SELECT 1 FROM import_evidence_links m WHERE m.batch_id=?2
                AND m.transaction_id=t.transaction_id)
         )",
        params![old, new],
        |r| r.get(0),
    )
    .map_err(database_error)
}

// Leave each run's digest, file name, coverage and rollback membership
// untouched. Smart Import traces these writes for Undo.
fn replace(
    conn: &Connection,
    profile: &str,
    batch: &str,
    old: &[Source],
    new: &[Source],
    indices: &[usize],
) -> Result<(), AppError> {
    for (old, &i) in old.iter().zip(indices) {
        let new = &new[i];
        if new.hash == old.hash {
            continue;
        }
        conn.execute(
            "UPDATE import_sources SET sha256=?, filename=?
             WHERE profile_id=? AND batch_id=? AND sha256=?",
            params![new.hash, new.name, profile, batch, old.hash],
        )
        .map_err(database_error)?;
        conn.execute(
            "DELETE FROM import_originals WHERE profile_id=?1 AND sha256=?2
             AND NOT EXISTS (SELECT 1 FROM import_sources WHERE profile_id=?1 AND sha256=?2)",
            params![profile, old.hash],
        )
        .map_err(database_error)?;
    }
    Ok(())
}

pub(super) fn consolidate(
    conn: &Connection,
    profile: &str,
    batch: &str,
    format: Format,
) -> Result<(), AppError> {
    let current = sources(conn, profile, batch)?;
    if current.is_empty() {
        return Ok(());
    }
    let mut query=conn.prepare_cached(
        "SELECT b.id FROM import_batches b JOIN import_batches n ON n.id=?2 AND n.profile_id=?1
         WHERE b.profile_id=?1 AND b.id<>n.id AND b.wallet_id IS n.wallet_id
           AND b.source_format=n.source_format AND b.column_map_json IS n.column_map_json
           AND EXISTS (SELECT 1 FROM import_sources s WHERE s.batch_id=b.id
                       AND NOT EXISTS (SELECT 1 FROM import_sources t WHERE t.batch_id=n.id AND t.sha256=s.sha256))
         ORDER BY b.import_sequence DESC,b.imported_at DESC,b.rowid DESC",
    ).map_err(database_error)?;
    // Multiple monthly runs can already point at the same full file.
    // Read each distinct group once and bound total work for older books.
    let mut groups = BTreeMap::new();
    let mut rows = query
        .query(params![profile, batch])
        .map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let id: String = row.get(0).map_err(database_error)?;
        let files = sources(conn, profile, &id)?;
        if files.len() != current.len()
            || (matches!(format, Format::History(s) if s.uses_filename())
                && files[0].name != current[0].name)
        {
            continue;
        }
        let rank = groups.len();
        groups
            .entry(files)
            .or_insert_with(|| (rank, Vec::new()))
            .1
            .push(id);
    }
    if groups.is_empty() {
        return Ok(());
    }
    let mut remaining = SNAPSHOT_HASH_LIMIT as usize;
    let Some(incoming) = load(conn, profile, &current, format, &mut remaining)? else {
        return Ok(());
    };
    // More than one overlapping export may cover the incoming subset.
    // Prefer the most recently imported one, even under the byte limit.
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_unstable_by_key(|(_, (rank, _))| *rank);
    let mut covered = Vec::new();
    for (files, (_, runs)) in &groups {
        let Some(previous) = load(conn, profile, files, format, &mut remaining)? else {
            continue;
        };
        if let Some(indices) = covering_files(&previous, &incoming) {
            for id in runs {
                if covers_links(conn, id, batch)? {
                    covered.push((id, files, indices.clone()));
                }
            }
        } else if let Some(indices) = covering_files(&incoming, &previous) {
            // Dropping January again after the full year must not bring
            // the redundant copy back. Never downgrade the larger export.
            for id in runs {
                if covers_links(conn, batch, id)? {
                    return replace(conn, profile, batch, &current, files, &indices);
                }
            }
        }
    }
    for (id, files, indices) in covered {
        replace(conn, profile, id, files, &current, &indices)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
