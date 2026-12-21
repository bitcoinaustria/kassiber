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
#[path = "inbox/reader.rs"]
mod reader;
pub use reader::{serve_wallet_reader, WORKER_FLAG};
#[path = "inbox/overlap.rs"]
mod overlap;
#[path = "inbox/target.rs"]
mod target;
pub(crate) use target::Destination;
#[cfg(test)]
#[path = "inbox/tests.rs"]
mod tests;

const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_BATCH: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;
const MAX_DEPTH: usize = 8;
const BUDGET: Duration = Duration::from_secs(30);

struct Candidate {
    format: &'static str,
    status: &'static str,
    reason: &'static str,
    rows: Option<usize>,
    tax_table: Option<Vec<Vec<String>>>,
    parsed: Vec<csv::Row>,
    public: Option<String>,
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
            public: None,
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

pub(crate) enum Selection {
    Public(String),
    File(SelectedFile),
}

pub(crate) struct SelectedFile {
    pub format: String,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    tax_table: Option<Vec<Vec<String>>>,
    checked: Vec<target::Checked>,
    crypto: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    File(String),
    Public(String),
    Table(&'static str, [u8; 32]),
}

struct Scan<'a> {
    files: Vec<Value>,
    seen: BTreeMap<Identity, usize>,
    overlap: overlap::Index,
    remaining: u64,
    entries: usize,
    truncated: bool,
    deadline: Instant,
    review: Option<(usize, &'a str)>,
    selected: Option<Selection>,
    batch: Option<BTreeMap<usize, SelectedFile>>,
}

impl<'a> Scan<'a> {
    fn run(paths: &[PathBuf], review: Option<(usize, &'a str)>, batch: bool) -> Self {
        let mut scan = Self {
            files: vec![],
            seen: BTreeMap::new(),
            overlap: overlap::Index::default(),
            remaining: MAX_BATCH,
            entries: 0,
            truncated: false,
            deadline: Instant::now() + BUDGET,
            review,
            selected: None,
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
        let Ok(meta) = fs::symlink_metadata(path) else {
            return self.reject("unreadable");
        };
        if meta.is_symlink() {
            return self.reject("unsafe_path");
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            // Junctions and other reparse points must not extend a chosen tree.
            if meta.file_attributes() & 0x400 != 0 {
                return self.reject("unsafe_path");
            }
        }
        // Even intermediate links would let a child point outside the tree.
        // Recheck identity after opening, before reading any selected bytes.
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
        let Ok(file) = kassiber_paths::open_regular_nofollow(path) else {
            return self.reject("unreadable");
        };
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
        let item = if bytes.starts_with(b"H:2,")
            && bytes[..bytes.len().min(256)]
                .windows(10)
                .any(|s| s == b"blockSize:")
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.ends_with(".mv.db"))
        {
            // MVStore is also used by other software. This hint can only
            // open an empty public export form, never the selected database.
            Candidate::ask("sparrow_wallet", "check_sparrow")
        } else {
            detect::classify(&bytes)
        };
        self.record(item, path, &bytes);
    }

    fn record(&mut self, item: Candidate, path: &Path, bytes: &[u8]) {
        let index = self.files.len() + 1;
        let mut row =
            json!({"index":index,"format":item.format,"status":item.status,"reason":item.reason});
        if let Some(n) = item.rows {
            row["rows"] = json!(n);
        }
        if matches!(item.status, "ready" | "needs_input") {
            // Only the canonical watch-only policy participates in selection
            // and deduplication. Never copy a descriptor file into a handoff.
            let hash = match &item.public {
                Some(public) => super::sha256_hex(format!("descriptor-v1:{public}").as_bytes()),
                None => super::sha256_hex(bytes),
            };
            let key = match item.table_hash {
                Some(table) => Identity::Table(item.format, table),
                None if item.public.is_some() => Identity::Public(hash.clone()),
                None => Identity::File(hash.clone()),
            };
            if let Some(first) = self.seen.get(&key) {
                row["status"] = json!("duplicate");
                row["duplicate_of"] = json!(first);
                row["reason"] = if item.public.is_some() {
                    json!("same_descriptor")
                } else {
                    json!("identical")
                };
            } else {
                self.seen.insert(key, index);
                let selected = self.review == Some((index, hash.as_str()))
                    || (self.batch.is_some() && item.status == "ready");
                let mut checked = Vec::new();
                if item.status == "ready" {
                    let Some(coverage) = self.overlap.include(
                        index,
                        item.format,
                        &item.parsed,
                        self.deadline,
                        selected.then_some(&mut checked),
                    ) else {
                        row["status"] = json!("needs_input");
                        row["reason"] = json!("review_rows");
                        if self.overlap.limited(self.deadline) {
                            self.truncated = true;
                        }
                        self.files.push(row);
                        return;
                    };
                    row["coverage"] = coverage;
                }
                if let Some(public) = item.public {
                    // A plain export replaced by a mixed file needs a fresh
                    // review, even if its public policy happens to match.
                    let hash = if item.reason == "public_only" {
                        super::sha256_hex(format!("public-only-v1:{public}").as_bytes())
                    } else {
                        hash
                    };
                    if self.review == Some((index, hash.as_str())) {
                        self.selected = Some(Selection::Public(public));
                    }
                    row["digest"] = json!(hash);
                } else if item.status == "ready" || matches!(item.format, "bank_csv" | "camt053") {
                    if selected {
                        let file = SelectedFile {
                            format: item.format.to_string(),
                            path: path.to_path_buf(),
                            bytes: bytes.to_vec(),
                            tax_table: item.tax_table,
                            checked,
                            crypto: item.reason == "crypto_history",
                        };
                        if let Some(batch) = &mut self.batch {
                            batch.insert(index, file);
                        } else {
                            self.selected = Some(Selection::File(file));
                        }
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
    let mut scan = Scan::run(paths, None, false);
    scan.truncated |= !scan.overlap.annotate(&mut scan.files, !scan.truncated);
    json!({"files":scan.files,"truncated":scan.truncated})
}

/// Recover a validated export or a statement for payment preview. The
/// digest identifies bytes, never permission to apply them. The caller must
/// still bind a reviewed operation to the book, wallet and current inputs.
pub fn reviewed_selection(
    paths: &[PathBuf],
    index: usize,
    digest: &str,
) -> Result<(String, PathBuf, Vec<u8>), AppError> {
    match selection(paths, index, digest)? {
        Selection::File(file) => Ok((file.format, file.path, file.bytes)),
        Selection::Public(_) => Err(super::preview_stale("selection")),
    }
}

pub(crate) fn selection(
    paths: &[PathBuf],
    index: usize,
    digest: &str,
) -> Result<Selection, AppError> {
    Scan::run(paths, Some((index, digest)), false)
        .selected
        .ok_or_else(|| super::preview_stale("selection"))
}

/// Only explicitly reviewed CSV readers can supply a file to desktop setup.
/// A new exchange registration alone cannot grant file handoff.
pub(crate) fn supports_handoff(format: Format) -> bool {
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

/// Only the native file chooser passes this token. It selects the bounded
/// reader at every step, including wallet creation and the subsequent import.
const PREFIX: &str = "inbox-v1.";

pub fn is_inbox_token(token: &str) -> bool {
    token.starts_with(PREFIX)
}

pub(crate) fn token(profile: &str, format: Format, bytes: &[u8]) -> String {
    format!(
        "{PREFIX}{}.{}",
        super::sha256_hex(bytes),
        super::bytes_preview_token(profile, format, bytes)
    )
}

/// In-memory only. The final parser consumes this buffer, never a second
/// open of a path that could have been replaced after inspection.
pub struct Reviewed {
    tax_table: Option<Vec<Vec<String>>>,
    crypto: bool,
    bytes: Vec<u8>,
    format: Format,
    profile: String,
    file: String,
}

impl Reviewed {
    pub fn capture(
        profile: &str,
        format: Format,
        file: &str,
        expected: &str,
    ) -> Result<Self, AppError> {
        let stale = || super::preview_stale("selection");
        let (digest, _) = expected
            .strip_prefix(PREFIX)
            .and_then(|s| s.split_once('.'))
            .ok_or_else(stale)?;
        let path = PathBuf::from(file);
        if !path.is_absolute()
            || !kassiber_paths::core_storage::local_path(&path)
            || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
        {
            return Err(stale());
        }
        let Selection::File(selected) = selection(std::slice::from_ref(&path), 1, digest)? else {
            return Err(stale());
        };
        let bytes = selected.bytes;
        if path != selected.path
            || selected.format != format.name()
            || token(profile, format, &bytes) != expected
        {
            return Err(stale());
        }
        Ok(Self {
            tax_table: selected.tax_table,
            crypto: selected.crypto,
            bytes,
            format,
            profile: profile.to_owned(),
            file: file.to_owned(),
        })
    }

    pub(super) fn check_scope(&self, scope: assets::Scope) -> Result<(), AppError> {
        if self.crypto && scope != assets::Scope::Crypto {
            return Err(super::preview_stale("selection"));
        }
        Ok(())
    }

    pub(super) fn check(&self, request: &super::Request) -> Result<(), AppError> {
        if self.format != request.format
            || self.profile != request.profile_id
            || self.file != request.file
        {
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

    pub fn preview(&self, label: &str) -> Result<super::Py, AppError> {
        super::asset_preview(self.format, |scope| {
            self.load(tax_platform::Target {
                scope,
                wallet: label,
            })
        })
    }
}
