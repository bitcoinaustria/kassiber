//! Local Smart Import intake. Only stable, bounded status codes leave this layer.
//! The native parsers consume the same bytes we inspect. No wallet, attachment,
//! chat, database, OCR provider or sync backend participates in detection.
use super::{
    assets, csv, exchange_api, ledger, platform_csv, river, tax_platform, workbook, Format,
};
use kassiber_envelope::AppError;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[path = "inbox/batch.rs"]
pub mod batch;
#[path = "inbox/detect.rs"]
mod detect;
#[path = "inbox/overlap.rs"]
mod overlap;
#[path = "inbox/target.rs"]
mod target;
#[cfg(test)]
#[path = "inbox/tests.rs"]
mod tests;

const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_BATCH: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_ENTRIES: usize = 512;
const MAX_DEPTH: usize = 8;
const BUDGET: Duration = Duration::from_secs(30);

struct Candidate {
    format: &'static str,
    status: &'static str,
    reason: &'static str,
    rows: Option<usize>,
    tax_table: Option<Vec<Vec<String>>>,
    parsed: Vec<csv::Row>,
    table_hash: Option<[u8; 32]>,
}
impl Candidate {
    fn new(format: &'static str, status: &'static str, reason: &'static str) -> Self {
        Self {
            format,
            status,
            reason,
            rows: None,
            tax_table: None,
            parsed: Vec::new(),
            table_hash: None,
        }
    }

    fn blocked(reason: &'static str) -> Self {
        Self::new("unknown", "blocked", reason)
    }

    fn ask(format: &'static str, reason: &'static str) -> Self {
        Self::new(format, "needs_input", reason)
    }

    fn with_rows(mut self, count: usize) -> Self {
        self.rows = Some(count);
        self
    }
}

pub(super) struct SelectedFile {
    format: Format,
    path: PathBuf,
    directly_selected: bool,
    bytes: Vec<u8>,
    tax_table: Option<Vec<Vec<String>>>,
    parsed: Vec<csv::Row>,
    crypto: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    File(String),
    Table(&'static str, [u8; 32]),
}

struct Scan {
    files: Vec<Value>,
    seen: BTreeMap<Identity, usize>,
    overlap: overlap::Index,
    remaining: u64,
    entries: usize,
    truncated: bool,
    deadline: Instant,
    batch: Option<BTreeMap<usize, SelectedFile>>,
}

impl Scan {
    fn run(paths: &[PathBuf], batch: bool) -> Self {
        let mut scan = Self {
            files: vec![],
            seen: BTreeMap::new(),
            overlap: overlap::Index::default(),
            remaining: MAX_BATCH,
            entries: 0,
            truncated: false,
            deadline: Instant::now() + BUDGET,
            batch: batch.then(BTreeMap::new),
        };
        for path in paths {
            if !scan.reserve_entry() {
                break;
            }
            // Reject UNC paths and traversal before asking the OS about them.
            let absolute = if path.is_absolute() {
                Some(path.clone())
            } else {
                std::env::current_dir().ok().map(|d| d.join(path))
            };
            if let Some(root) = absolute.filter(|p| {
                !path.as_os_str().is_empty() && kassiber_paths::core_storage::local_path(p)
            }) {
                scan.visit(&root, 0);
            } else {
                scan.reject("unsafe_path");
            }
        }
        scan
    }

    fn reserve_entry(&mut self) -> bool {
        if self.entries >= MAX_ENTRIES || Instant::now() >= self.deadline {
            self.truncated = true;
            return false;
        }
        self.entries += 1;
        true
    }

    fn reject(&mut self, reason: &'static str) {
        let index = self.files.len() + 1;
        self.files
            .push(json!({"index":index,"format":"unknown","status":"blocked","reason":reason}));
    }

    fn visit(&mut self, path: &Path, depth: usize) {
        use std::fs;
        if Instant::now() >= self.deadline {
            self.truncated = true;
            return;
        }
        if !kassiber_paths::core_storage::local_path(path) {
            return self.reject("unsafe_path");
        }
        #[cfg(windows)]
        let Ok(checked) = kassiber_paths::windows::ImportEntry::inspect(path) else {
            return self.reject("unsafe_path");
        };
        #[cfg(windows)]
        let metadata = checked.metadata();
        #[cfg(not(windows))]
        let metadata = fs::symlink_metadata(path);
        let Ok(meta) = metadata else {
            return self.reject("unreadable");
        };
        if meta.is_symlink() {
            return self.reject("unsafe_path");
        }
        // Windows already resolved every component from its no-follow handle.
        // Elsewhere reject intermediate links and recheck after opening.
        #[cfg(not(windows))]
        if kassiber_paths::canonicalize(path).as_deref().ok() != Some(path) {
            return self.reject("unsafe_path");
        }
        if meta.is_dir() {
            if depth >= MAX_DEPTH {
                self.truncated = true;
                return self.reject("limit");
            }
            let Ok(entries) = fs::read_dir(path) else {
                return self.reject("unreadable");
            };
            let mut children = Vec::new();
            for entry in entries {
                if !self.reserve_entry() {
                    break;
                }
                match entry {
                    Ok(file) => children.push(file.path()),
                    Err(_) => self.reject("unreadable"),
                }
            }
            children.sort_unstable();
            for child in children {
                self.visit(&child, depth + 1);
            }
            return;
        }
        if !meta.is_file() {
            return self.reject("unsafe_path");
        }
        if meta.len() > self.remaining.min(MAX_FILE) {
            return self.reject("limit");
        }
        #[cfg(windows)]
        let Ok(file) = checked.reader() else {
            return self.reject("unsafe_path");
        };
        #[cfg(not(windows))]
        let Ok(file) = kassiber_paths::open_regular_nofollow(path) else {
            return self.reject("unreadable");
        };
        #[cfg(not(windows))]
        if kassiber_paths::canonicalize(path).as_deref().ok() != Some(path) {
            return self.reject("unsafe_path");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !file
                .metadata()
                .is_ok_and(|opened| opened.dev() == meta.dev() && opened.ino() == meta.ino())
            {
                return self.reject("unsafe_path");
            }
        }
        use std::io::Read;
        // Allocate once, including the growth sentinel. Drop the buffer on
        // every return path, including malformed inputs and failed reads.
        let limit = meta.len();
        let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(limit as usize + 1));
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        self.remaining = self.remaining.saturating_sub(bytes.len() as u64);
        if read.is_err() {
            return self.reject("unreadable");
        }
        if bytes.len() as u64 > limit {
            return self.reject("limit");
        }
        if bytes.len() as u64 != limit {
            return self.reject("unreadable");
        }
        let item = detect::classify(&bytes);
        self.record(item, path, &bytes, depth == 0);
    }

    fn record(&mut self, item: Candidate, path: &Path, bytes: &[u8], directly_selected: bool) {
        let index = self.files.len() + 1;
        let mut row =
            json!({"index":index,"format":item.format,"status":item.status,"reason":item.reason});
        if let Some(n) = item.rows {
            row["rows"] = json!(n);
        }
        if matches!(item.status, "ready" | "needs_input") {
            let hash = super::sha256_hex(bytes);
            let key = match item.table_hash {
                Some(table) => Identity::Table(item.format, table),
                None => Identity::File(hash.clone()),
            };
            if let Some(first) = self.seen.get(&key) {
                row["status"] = json!("duplicate");
                row["duplicate_of"] = json!(first);
                row["reason"] = json!("identical");
            } else {
                self.seen.insert(key, index);
                if item.status == "ready" {
                    let Some(coverage) =
                        self.overlap
                            .include(index, item.format, &item.parsed, self.deadline)
                    else {
                        row["status"] = json!("needs_input");
                        row["reason"] = json!("review_rows");
                        if self.overlap.limited(self.deadline) {
                            self.truncated = true;
                        }
                        self.files.push(row);
                        return;
                    };
                    row["coverage"] = coverage;
                    if let Some(batch) = &mut self.batch {
                        let format =
                            Format::from_source_format(item.format).expect("validated provider");
                        batch.insert(
                            index,
                            SelectedFile {
                                format,
                                path: path.to_path_buf(),
                                directly_selected,
                                bytes: bytes.to_vec(),
                                tax_table: item.tax_table,
                                parsed: item.parsed,
                                crypto: item.reason == "crypto_history",
                            },
                        );
                    }
                    row["digest"] = json!(hash);
                }
            }
        }
        self.files.push(row);
    }
}

/// One-based ordinals refer to this intake only. Preserve selection order,
/// traversing folders in sorted order. No user-controlled text is returned.
pub fn preview(paths: &[PathBuf]) -> Value {
    let mut scan = Scan::run(paths, false);
    scan.truncated |= !scan.overlap.annotate(&mut scan.files, !scan.truncated);
    json!({"files":scan.files,"truncated":scan.truncated})
}

/// Registering an exchange alone cannot make its reader eligible for a batch.
fn supports_handoff(format: Format) -> bool {
    matches!(
        format,
        Format::BinanceHistory
            | Format::Bitcoinde
            | Format::Bitfinex
            | Format::Bitstamp
            | Format::Bitvavo
            | Format::LedgerLive
            | Format::CoinTracking
            | Format::Blockpit
    )
}

/// Preview and apply share the exact same provider mapping. A sniffed
/// table is only reusable by the two readers that use that dialect.
fn screened_rows(
    format: Format,
    text: &str,
    records: Option<&[Vec<String>]>,
    target: tax_platform::Target<'_>,
) -> Result<(Vec<csv::Row>, assets::Tally), AppError> {
    if !supports_handoff(format) {
        return Err(super::preview_stale("selection"));
    }
    match format {
        Format::Blockpit | Format::CoinTracking => {
            let rows = records
                .ok_or_else(|| super::preview_stale("selection"))?
                .to_vec();
            tax_platform::parse_table(platform_csv::table(rows), format, Some(target))
        }
        Format::LedgerLive => {
            let mut tally = assets::Tally::default();
            let rows = super::ledgerlive::parse(csv::rows(text)?, Some(target.scope), &mut tally)?;
            Ok((rows, tally))
        }
        _ => exchange_api::screened_csv(format, text, target),
    }
}

impl SelectedFile {
    pub(super) fn check_scope(&self, scope: assets::Scope) -> Result<(), AppError> {
        if self.crypto && scope != assets::Scope::Crypto {
            return Err(super::preview_stale("selection"));
        }
        Ok(())
    }

    pub(super) fn snapshot(&self) -> super::FileSnapshot {
        super::FileSnapshot {
            sha256: Some(super::sha256_hex(&self.bytes)),
            size: Some(self.bytes.len() as i64),
        }
    }

    pub(super) fn load(
        &self,
        target: tax_platform::Target<'_>,
    ) -> Result<(Vec<csv::Row>, Option<assets::Tally>), AppError> {
        let text = if self.tax_table.is_some() {
            ""
        } else {
            let text =
                std::str::from_utf8(&self.bytes).map_err(|_| super::preview_stale("selection"))?;
            text.strip_prefix('\u{feff}').unwrap_or(text)
        };
        let (rows, tally) = screened_rows(self.format, text, self.tax_table.as_deref(), target)?;
        Ok((rows, Some(tally)))
    }
}
