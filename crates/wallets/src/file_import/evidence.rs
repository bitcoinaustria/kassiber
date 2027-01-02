//! Exact originals, separate from observations, rollback membership and disclosures.
use super::*;
use kassiber_store::{evidence::encrypted, optional};
use std::io::Read;
use std::path::Path;
mod coverage;
pub(super) mod preview;

pub(super) fn unavailable() -> AppError {
    AppError::new(
        "evidence_unavailable",
        "The original file is unavailable or does not match this import.",
    )
}
fn store_error(e: kassiber_store::Error) -> AppError {
    AppError::new(e.code, e.message)
}
pub(super) fn read(path: &Path, expected: &str) -> Result<Vec<u8>, AppError> {
    let file = kassiber_paths::upload::open_regular_nofollow(path).map_err(|_| unavailable())?;
    let mut bytes = Vec::new();
    file.take(SNAPSHOT_HASH_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unavailable())?;
    if bytes.len() as u64 > SNAPSHOT_HASH_LIMIT || sha256_hex(&bytes) != expected {
        return Err(unavailable());
    }
    Ok(bytes)
}
// Normalized records redact bearer tokens. Keeping their raw input would
// undo that protection, including when a token was in a discarded column.
fn safe_original(bytes: &[u8]) -> bool {
    fn clean(bytes: &[u8]) -> bool {
        if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
            return workbook::decoded(bytes)
                .is_ok_and(|(text, _)| ecash::without_tokens(&text).is_none());
        }
        !bytes.windows(5).any(|s| s == b"cashu")
            || ecash::without_tokens(&String::from_utf8_lossy(bytes)).is_none()
    }
    if !clean(bytes) {
        return false;
    }
    if bytes.starts_with(b"PK\x03\x04") {
        let Ok(entries) = ledger::xlsx::unpack(bytes.to_vec()) else {
            return false;
        };
        if !entries.values().all(|body| clean(body)) {
            return false;
        }
        // Bitfinex accepts a Reports archive of up to sixteen CSVs.
        if entries.len() <= 16
            && entries
                .keys()
                .all(|name| name.to_ascii_lowercase().ends_with(".csv"))
        {
            return entries.values().all(|body| {
                csv::utf8(body).is_ok_and(|text| !inbox::detect::signing_material(text))
            });
        }
        drop(entries);
        return workbook::Workbook::spreadsheet_bytes(bytes.to_vec(), ".xlsx".into()).is_ok_and(
            |book| {
                // XML escapes and rich text can split a token in the raw
                // archive. Check the same decoded cells that a preview sees.
                !workbook::Artifacts::extract(&book).holds_signing_material(&book, |text| {
                    inbox::detect::signing_material(text) || ecash::without_tokens(text).is_some()
                })
            },
        );
    }
    workbook::decoded(bytes).is_ok_and(|(text, _)| !inbox::detect::signing_material(&text))
}

fn save(
    conn: &Connection,
    profile: &str,
    batch: &str,
    name: &str,
    bytes: &[u8],
) -> Result<(), AppError> {
    if !encrypted(conn).map_err(database_error)? || conn.is_autocommit() {
        return Err(unavailable());
    }
    optional::ensure(conn, optional::IMPORT_EVIDENCE).map_err(store_error)?;
    let hash = sha256_hex(bytes);
    let inserted = conn.execute("INSERT INTO import_originals(profile_id,sha256,content) VALUES(?,?,?) ON CONFLICT(profile_id,sha256) DO NOTHING",params![profile,hash,bytes]).map_err(database_error)?;
    if inserted != 0 {
        kassiber_store::evidence::check_backup_size(conn).map_err(store_error)?;
    }
    conn.execute(
        "INSERT OR IGNORE INTO import_sources(profile_id,batch_id,sha256,filename) VALUES(?,?,?,?)",
        params![profile, batch, hash, name],
    )
    .map_err(database_error)?;
    Ok(())
}

pub(super) fn archive(
    conn: &Connection,
    request: &Request,
    input: ParsedFile<'_>,
    batch: &str,
    expected: Option<&str>,
    selected: &[Option<Selected>],
) -> Result<(), AppError> {
    if !encrypted(conn).map_err(database_error)?
        || matches!(
            request.format,
            Format::Json | Format::BtcpayJson | Format::Wasabi | Format::Document
        )
    {
        return Ok(());
    }
    let Some(hash) = expected else { return Ok(()) };
    let profile = &request.profile_id;
    let filename = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    let name = filename(Path::new(&request.file));
    let captured;
    let (main, pair) = match input {
        ParsedFile::Screened(file) => (
            &file.bytes[..],
            file.paired_original
                .as_ref()
                .map(|(p, b)| (p.as_path(), &b[..])),
        ),
        ParsedFile::Path(_, paired) => {
            captured = read(Path::new(&request.file), hash)?;
            (
                &captured[..],
                paired
                    .zip(request.companion.as_deref())
                    .map(|(bytes, path)| (Path::new(path), bytes)),
            )
        }
    };
    if !safe_original(main) || pair.is_some_and(|(_, bytes)| !safe_original(bytes)) {
        return Ok(());
    }
    save(conn, profile, batch, &name, main)?;
    if let Some((path, bytes)) = pair {
        save(conn, profile, batch, &filename(path), bytes)?;
    }
    let mut link=conn.prepare_cached("INSERT OR IGNORE INTO import_evidence_links(profile_id,batch_id,transaction_id) SELECT ?1,?2,id FROM transactions WHERE profile_id=?1 AND id=?3").map_err(database_error)?;
    for item in selected.iter().flatten().filter(|s| !s.kept) {
        link.execute(params![profile, batch, item.id])
            .map_err(database_error)?;
    }
    // Paired trades can be held pending a wallet match. Their two exports
    // are still evidence. Price-only runs bind their links separately below.
    if !selected.is_empty() || request.format == Format::Bisq {
        coverage::consolidate(conn, profile, batch, request.format)?;
    }
    Ok(())
}

// A price-only match keeps the payment's own raw_json. Bind the row
// that supplied the price separately, without duplicating personal fields.
pub(super) struct MatchedPayment {
    id: String,
    digest: Option<String>,
    pub(super) changed: bool,
}
fn row_digest<'a>(fields: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let values = fields
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect::<std::collections::BTreeMap<_, _>>();
    sha256_hex(json!(values).to_string().as_bytes())
}
impl MatchedPayment {
    pub(super) fn new(id: String, record: &Record, changed: bool) -> Self {
        let raw: Json =
            serde_json::from_str(&string(&record.fields, "raw_json")).unwrap_or_default();
        let digest = raw.as_object().map(|values| {
            row_digest(
                values
                    .iter()
                    .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?))),
            )
        });
        Self {
            id,
            digest,
            changed,
        }
    }
}

// A profile-wide price match did not create its transaction. Keep a
// source link, never a membership that could delete the original payment.
pub(super) fn archive_enrichment(
    conn: &Connection,
    request: &Request,
    input: ParsedFile<'_>,
    selected: &[MatchedPayment],
    ids: &mut Ids<'_>,
) -> Result<(), AppError> {
    if selected.is_empty() || !encrypted(conn).map_err(database_error)? {
        return Ok(());
    }
    let snapshot = match input {
        ParsedFile::Path(before, _) => parsed_snapshot(&request.file, before)?,
        ParsedFile::Screened(file) => file.snapshot(),
    };
    let Some(hash) = snapshot.sha256 else {
        return Ok(());
    };
    let batch = ids.next(conn)?;
    let updated = selected.iter().filter(|p| p.changed).count() as i64;
    let skipped = selected.len() as i64 - updated;
    conn.execute("INSERT INTO import_batches(id,workspace_id,profile_id,source_format,source_filename,imported_at,rows_inserted,rows_updated,rows_skipped,file_sha256,file_size)
        SELECT ?,workspace_id,id,?,?,?,0,?,?,?,? FROM profiles WHERE id=?",params![batch,request.format.name(),Path::new(&request.file).file_name().unwrap_or_default().to_string_lossy(),ids.time(conn)?,updated,skipped,hash,snapshot.size,request.profile_id]).map_err(database_error)?;
    archive(conn, request, input, &batch, Some(&hash), &[])?;
    if optional::present(conn, optional::IMPORT_EVIDENCE).map_err(store_error)? {
        let mut link=conn.prepare_cached("INSERT INTO import_evidence_links(profile_id,batch_id,transaction_id,row_sha256)
           SELECT ?1,?2,?3,?4 WHERE EXISTS (SELECT 1 FROM import_sources WHERE profile_id=?1 AND batch_id=?2)
           ON CONFLICT(batch_id,transaction_id) DO UPDATE SET row_sha256=NULL").map_err(database_error)?;
        for p in selected {
            link.execute(params![request.profile_id, batch, p.id, p.digest])
                .map_err(database_error)?;
        }
        coverage::consolidate(conn, &request.profile_id, &batch, request.format)?;
    }
    Ok(())
}

fn originals(conn: &Connection, profile: &str, tx: &str) -> Result<Vec<Json>, AppError> {
    let has = optional::present(conn, optional::IMPORT_EVIDENCE).map_err(store_error)?;
    let sources = if has {
        "SELECT batch_id,sha256,filename FROM import_sources WHERE profile_id=?1"
    } else {
        "SELECT NULL AS batch_id,NULL AS sha256,NULL AS filename WHERE 0"
    };
    let extra = if has {
        "UNION SELECT batch_id FROM import_evidence_links WHERE profile_id=?1 AND transaction_id=?2"
    } else {
        ""
    };
    let sql=format!("SELECT b.id,b.source_format,coalesce(s.filename,b.source_filename),b.imported_at,coalesce(s.sha256,b.file_sha256),s.sha256 IS NOT NULL
       FROM import_batches b LEFT JOIN ({sources}) s ON s.batch_id=b.id
       WHERE b.profile_id=?1 AND b.id IN (SELECT batch_id FROM import_batch_transactions WHERE transaction_id=?2 {extra})
       AND length(b.file_sha256)=64 AND b.source_filename<>'' ORDER BY (s.sha256 IS NOT NULL) DESC,b.import_sequence DESC,b.imported_at DESC,b.rowid DESC,s.sha256");
    let mut stmt = conn.prepare(&sql).map_err(database_error)?;
    let mut seen = std::collections::BTreeSet::new();
    let mut result = Vec::new();
    let mut rows = stmt.query(params![profile, tx]).map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let hash: String = row.get(4).map_err(database_error)?;
        let format: String = row.get(1).map_err(database_error)?;
        if !seen.insert(hash.clone())
            || matches!(
                Format::from_source_format(&format),
                None | Some(Format::Json | Format::BtcpayJson | Format::Wasabi | Format::Document)
            )
        {
            continue;
        }
        result.push(
            json!({"batch":row.get::<_,String>(0).map_err(database_error)?,
            "format":format,"name":row.get::<_,String>(2).map_err(database_error)?,
            "date":row.get::<_,String>(3).map_err(database_error)?,"sha256":hash,
            "saved":row.get::<_,bool>(5).map_err(database_error)?}),
        );
    }
    Ok(result)
}

fn export(path: &str, bytes: &[u8]) -> Result<Json, AppError> {
    if !Path::new(path).is_absolute() {
        return Err(unavailable());
    }
    kassiber_store::new_export::write_new(Path::new(path), bytes)
        .map_err(|_| AppError::new("evidence_export", "Choose a new file in a writable folder."))?;
    Ok(json!({"saved":true}))
}

/// Direct imports belong to one wallet. A price-only run has no wallet
/// and needs a live evidence link to a payment in the requested wallet.
/// Neither case confers any authority to roll back a payment.
fn wallet_sources(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    batch: Option<&str>,
) -> Result<Vec<Json>, AppError> {
    if !encrypted(conn).map_err(database_error)?
        || !optional::present(conn, optional::IMPORT_EVIDENCE).map_err(store_error)?
    {
        return Ok(vec![]);
    }
    let mut statement = conn
        .prepare(
            "WITH direct AS (
            SELECT id,profile_id,source_format,imported_at,0 AS prices FROM import_batches
            WHERE profile_id=?1 AND wallet_id=?2 AND (?3 IS NULL OR id=?3)
            ORDER BY imported_at DESC,id DESC LIMIT 200
         ), linked AS (
            SELECT b.id,b.profile_id,b.source_format,b.imported_at,1 AS prices FROM import_batches b
            WHERE b.profile_id=?1 AND b.wallet_id IS NULL AND (?3 IS NULL OR b.id=?3)
            AND EXISTS (
                SELECT 1 FROM import_evidence_links l
                JOIN transactions t ON t.id=l.transaction_id AND t.profile_id=l.profile_id
                WHERE l.profile_id=b.profile_id AND l.batch_id=b.id AND t.wallet_id=?2
            )
            ORDER BY b.imported_at DESC,b.id DESC LIMIT 200
         ), runs AS (SELECT * FROM direct UNION ALL SELECT * FROM linked)
         SELECT b.id,b.source_format,s.filename,s.sha256,b.prices,b.imported_at FROM runs b
         JOIN import_sources s ON s.batch_id=b.id AND s.profile_id=b.profile_id
         JOIN wallets w ON w.id=?2 AND w.profile_id=b.profile_id
         ORDER BY b.imported_at DESC,b.id DESC,s.filename,s.sha256",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map(params![profile, wallet, batch], |r| {
            Ok(json!({
                "batch":r.get::<_,String>(0)?, "format":r.get::<_,String>(1)?,
                "name":r.get::<_,String>(2)?, "sha256":r.get::<_,String>(3)?,
                "prices":r.get::<_,bool>(4)?, "date":r.get::<_,String>(5)?
            }))
        })
        .map_err(database_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(database_error)
}

fn verified_bytes(conn: &Connection, profile: &str, hash: &str) -> Result<Vec<u8>, AppError> {
    let bytes: Vec<u8> = conn
        .query_row(
            "SELECT content FROM import_originals WHERE profile_id=? AND sha256=?",
            [profile, hash],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?
        .ok_or_else(unavailable)?;
    if sha256_hex(&bytes) != hash {
        return Err(unavailable());
    }
    Ok(bytes)
}

// Only enrich an already authorized source for a preview. Neither the file
// list nor the caller supplies the coordinates of a matched worksheet.
fn preview_item(
    conn: &Connection,
    profile: &str,
    item: &Json,
    bytes: &[u8],
) -> Result<Json, AppError> {
    let mut item = item.clone();
    if item["format"] == Format::Ledger.name() && bytes.starts_with(b"PK\x03\x04") {
        let batch = item["batch"].as_str().ok_or_else(unavailable)?;
        let mapping: Option<String> = conn
            .query_row(
                "SELECT column_map_json FROM import_batches WHERE profile_id=? AND id=?",
                [profile, batch],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        if let Some(mapping) = mapping {
            let stored: Json = serde_json::from_str(&mapping).map_err(|_| unavailable())?;
            if let Some(sheet) = stored["table_match"].get("sheet") {
                item["sheet"] = sheet.clone();
                item["header_row"] = stored["table_match"]["header_row"].clone();
            }
        }
    }
    Ok(item)
}

/// Private native desktop only. Re-resolve the wallet, transaction or document
/// in the active profile for every page, export and recovery.
pub fn execute(
    conn: &Connection,
    profile: &str,
    kind: &str,
    args: &Json,
) -> Result<Json, AppError> {
    let arg = |k: &str| {
        args[k]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(unavailable)
    };
    if args.get("wallet").is_some() {
        if args.get("transaction").is_some()
            || args.get("attachment").is_some()
            || args.get("document").is_some()
        {
            return Err(unavailable());
        }
        let wallet = arg("wallet")?;
        if kind == "ui.attachments.import_sources" {
            let sources = wallet_sources(conn, profile, wallet, None)?;
            return Ok(json!({"sources":sources}));
        }
        if kind != "ui.attachments.preview_original" {
            return Err(unavailable());
        }
        let hash = arg("sha256")?;
        let batch = arg("batch")?;
        let sources = wallet_sources(conn, profile, wallet, Some(batch))?;
        let item = sources
            .iter()
            .find(|f| f["batch"] == batch && f["sha256"] == hash)
            .ok_or_else(unavailable)?;
        let bytes = verified_bytes(conn, profile, hash)?;
        let item = preview_item(conn, profile, item, &bytes)?;
        return preview::wallet_page(&bytes, &item, args);
    }
    if kind == "ui.attachments.export_evidence" && args["attachment"].is_string() {
        let id = arg("attachment")?;
        let belongs: bool = match (args.get("transaction"), args.get("document")) {
            (Some(_), None) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM attachments a JOIN transactions t
                 ON t.id=a.transaction_id AND t.profile_id=a.profile_id
                 WHERE a.profile_id=? AND a.transaction_id=? AND a.id=?)",
                [profile, arg("transaction")?, id],
                |r| r.get(0),
            ),
            (None, Some(_)) => conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM external_document_attachments l
                 JOIN external_documents d ON d.id=l.document_id
                 JOIN attachments a ON a.id=l.attachment_id AND a.profile_id=d.profile_id
                 WHERE d.profile_id=? AND d.id=? AND a.id=? AND a.transaction_id IS NULL)",
                [profile, arg("document")?, id],
                |r| r.get(0),
            ),
            _ => return Err(unavailable()),
        }
        .map_err(database_error)?;
        if !belongs || !encrypted(conn).map_err(database_error)? {
            return Err(unavailable());
        }
        let bytes = kassiber_store::evidence::attachment(conn, profile, id)
            .map_err(store_error)?
            .ok_or_else(unavailable)?;
        return export(arg("path")?, &bytes);
    }
    let tx = arg("transaction")?;
    let facts=conn.query_row("SELECT coalesce(raw_json,''),coalesce(external_id,''),coalesce(pricing_external_ref,'') FROM transactions WHERE profile_id=? AND id=?",[profile,tx],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional().map_err(database_error)?.ok_or_else(unavailable)?;
    let storing = encrypted(conn).map_err(database_error)?;
    let sources = originals(conn, profile, tx)?;
    if kind == "ui.attachments.import_sources" {
        return Ok(json!({"sources":sources,"encrypted":storing}));
    }
    let hash = arg("sha256")?;
    let item = sources
        .iter()
        .find(|f| f["sha256"] == hash && f["batch"] == args["batch"])
        .ok_or_else(unavailable)?;
    let name = item["name"].as_str().ok_or_else(unavailable)?;
    let batch = arg("batch")?;
    if kind == "ui.attachments.restore_original" && storing && item["saved"] == false {
        let bytes = read(Path::new(arg("path")?), hash)?;
        if !safe_original(&bytes) {
            return Err(unavailable());
        }
        let lock = kassiber_store::write_transaction(conn).map_err(database_error)?;
        if !originals(&lock, profile, tx)?.contains(item) {
            return Err(unavailable());
        }
        save(&lock, profile, batch, name, &bytes)?;
        lock.commit().map_err(database_error)?;
        return Ok(json!({"saved":true}));
    }
    if !storing || item["saved"] != true {
        return Err(unavailable());
    }
    let bytes = verified_bytes(conn, profile, hash)?;
    match kind {
        "ui.attachments.export_evidence" => export(arg("path")?, &bytes),
        "ui.attachments.preview_original" => {
            let row_hash:Option<String>=conn.query_row("SELECT row_sha256 FROM import_evidence_links WHERE profile_id=? AND batch_id=? AND transaction_id=?",[profile,batch,tx],|r|r.get(0)).optional().map_err(database_error)?.flatten();
            let item = preview_item(conn, profile, item, &bytes)?;
            preview::show(&bytes, &item, &facts, args, row_hash.as_deref())
        }
        _ => Err(unavailable()),
    }
}
