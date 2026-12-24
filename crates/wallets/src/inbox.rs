//! Local Smart Import intake. Only stable, bounded status codes leave this layer.
//! The native parsers consume the same bytes we inspect. No wallet, attachment,
//! chat, database, OCR provider or sync backend participates in detection.
use super::{
    assets, csv, exchange_api, ledger, platform_csv, river, tax_platform, workbook, Format,
};
use kassiber_envelope::AppError;
#[cfg(unix)]
use kassiber_paths::unix_import::ImportEntry;
#[cfg(windows)]
use kassiber_paths::windows::ImportEntry;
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
    /// The only thing a wallet file hands over: its canonical public policy.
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

pub(super) struct SelectedFile {
    format: Format,
    path: PathBuf,
    directly_selected: bool,
    bytes: Vec<u8>,
    tax_table: Option<Vec<Vec<String>>>,
    checked: Vec<target::Checked>,
    crypto: bool,
}

/// A source that opens its own review instead of joining the import plan.
pub(crate) enum Handoff {
    Public(String),
    Statement {
        format: &'static str,
        bytes: Vec<u8>,
    },
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    File(String),
    Public(String),
    Table(&'static str, [u8; 32]),
}

struct Representative {
    index: usize,
    directly_selected: bool,
    digest: String,
    copies: Vec<usize>,
    inspected: Option<(Value, overlap::Observations)>,
}

fn repeatable(directly_selected: bool, bytes: &[u8]) -> bool {
    directly_selected && !detect::has_zip_header(bytes)
}

struct Scan {
    files: Vec<Value>,
    seen: BTreeMap<Identity, Representative>,
    overlap: overlap::Index,
    remaining: u64,
    entries: usize,
    truncated: bool,
    deadline: Instant,
    review: Option<(usize, String)>,
    handoff: Option<Handoff>,
    batch: Option<BTreeMap<usize, SelectedFile>>,
}

impl Scan {
    fn run(paths: &[PathBuf], batch: bool) -> Self {
        Self::reviewing(paths, None, batch)
    }

    fn reviewing(paths: &[PathBuf], review: Option<(usize, String)>, batch: bool) -> Self {
        let mut scan = Self {
            files: vec![],
            seen: BTreeMap::new(),
            overlap: overlap::Index::default(),
            remaining: MAX_BATCH,
            entries: 0,
            truncated: false,
            deadline: Instant::now() + BUDGET,
            review,
            handoff: None,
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
                scan.visit(&root, 0, ImportEntry::inspect(&root));
            } else {
                scan.reject("unsafe_path");
            }
        }
        // Number overlap references only after the actual source for each
        // validated table is known. Each table consumes the row budget once.
        for (key, source) in std::mem::take(&mut scan.seen) {
            let reason = match key {
                Identity::Public(_) => "same_descriptor",
                _ => "identical",
            };
            for copy in source.copies {
                let row = &mut scan.files[copy - 1];
                row["status"] = json!("duplicate");
                row["duplicate_of"] = json!(source.index);
                row["reason"] = json!(reason);
            }
            if let Some((coverage, observations)) = source.inspected {
                let row = &mut scan.files[source.index - 1];
                row["digest"] = Value::String(source.digest);
                row["coverage"] = coverage;
                scan.overlap.include(source.index, observations);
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

    fn visit(&mut self, path: &Path, depth: usize, entry: std::io::Result<ImportEntry>) {
        if Instant::now() >= self.deadline {
            self.truncated = true;
            return;
        }
        let Ok(checked) = entry else {
            return self.reject("unsafe_path");
        };
        let Ok(meta) = checked.metadata() else {
            return self.reject("unreadable");
        };
        if meta.is_dir() {
            if depth >= MAX_DEPTH {
                self.truncated = true;
                return self.reject("limit");
            }
            #[cfg(unix)]
            let entries = checked.children();
            #[cfg(windows)]
            let entries =
                std::fs::read_dir(path).map(|dir| dir.map(|item| item.map(|e| (e.path(), ()))));
            let Ok(entries) = entries else {
                return self.reject("unreadable");
            };
            let mut children = Vec::new();
            for entry in entries {
                if !self.reserve_entry() {
                    break;
                }
                match entry {
                    Ok(file) => children.push(file),
                    Err(_) => self.reject("unreadable"),
                }
            }
            #[cfg(unix)]
            if checked.verify().is_err() {
                return self.reject("unsafe_path");
            }
            children.sort_unstable();
            for (child, identity) in children {
                if Instant::now() >= self.deadline {
                    self.truncated = true;
                    break;
                }
                #[cfg(unix)]
                let entry = checked.child(&child, identity);
                #[cfg(windows)]
                let entry = {
                    let () = identity;
                    ImportEntry::inspect(&child)
                };
                self.visit(&child, depth + 1, entry);
            }
            return;
        }
        if !meta.is_file() {
            return self.reject("unsafe_path");
        }
        if meta.len() > self.remaining.min(MAX_FILE) {
            return self.reject("limit");
        }
        let Ok(file) = checked.reader() else {
            return self.reject("unsafe_path");
        };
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
        #[cfg(unix)]
        if checked.verify().is_err() {
            return self.reject("unsafe_path");
        }
        let item = if detect::possible_sparrow_database(path, &bytes) {
            Candidate::ask("sparrow_wallet", "check_sparrow")
        } else {
            detect::classify(&bytes)
        };
        self.record(item, path, &bytes, depth == 0);
    }

    fn record(&mut self, item: Candidate, path: &Path, bytes: &[u8], directly_selected: bool) {
        let index = self.files.len() + 1;
        let mut row =
            json!({"index":index,"format":item.format,"status":item.status,"reason":item.reason});
        if let Some(n) = item.rows {
            row["rows"] = json!(n);
        }
        self.files.push(row);
        if !matches!(item.status, "ready" | "needs_input") {
            return;
        }
        let digest = super::sha256_hex(bytes);
        let key = match (&item.public, item.table_hash) {
            // Never tell a wallet's exports apart by anything but the policy.
            (Some(public), _) => Identity::Public(public.clone()),
            (None, Some(table)) => Identity::Table(item.format, table),
            (None, None) => Identity::File(digest.clone()),
        };
        // A plain export replaced by a mixed file needs a fresh review, even
        // if its public policy happens to match.
        let review = match &item.public {
            Some(public) if item.reason == "public_only" => {
                Some(format!("public-only-v1:{public}"))
            }
            Some(public) => Some(format!("descriptor-v1:{public}")),
            None => None,
        }
        .map(|policy| super::sha256_hex(policy.as_bytes()))
        .or_else(|| matches!(item.format, "bank_csv" | "camt053").then(|| digest.clone()));
        use std::collections::btree_map::Entry;
        let mut checked = Vec::new();
        match self.seen.entry(key) {
            Entry::Occupied(mut entry) => {
                let source = entry.get_mut();
                if source.directly_selected
                    || !repeatable(directly_selected, bytes)
                    || source.inspected.is_none()
                    || item.status != "ready"
                {
                    source.copies.push(index);
                    return;
                }
                // Identical table, possibly different transport bytes. Replace the
                // whole source with the explicitly selected delimited file.
                source.copies.push(source.index);
                if let Some(previous) = self.batch.as_mut().and_then(|b| b.remove(&source.index)) {
                    // Same validated table. Retain its normalized receipts
                    // while binding the newly selected path and bytes.
                    checked = previous.checked;
                }
                source.index = index;
                source.directly_selected = true;
                source.digest = digest;
            }
            Entry::Vacant(entry) => {
                let mut source = Representative {
                    index,
                    directly_selected,
                    digest,
                    copies: vec![],
                    inspected: None,
                };
                if item.status == "ready" {
                    source.inspected = self.overlap.inspect(
                        item.format,
                        &item.parsed,
                        self.deadline,
                        self.batch.is_some().then_some(&mut checked),
                    );
                    if source.inspected.is_none() {
                        let row = &mut self.files[index - 1];
                        row["status"] = json!("needs_input");
                        row["reason"] = json!("review_rows");
                        self.truncated |= self.overlap.limited(self.deadline);
                    }
                }
                if entry.insert(source).inspected.is_none() {
                    let Some(review) = review else { return };
                    self.files[index - 1]["digest"] = json!(review);
                    if self.review == Some((index, review)) {
                        self.handoff = Some(match item.public {
                            Some(public) => Handoff::Public(public),
                            None => Handoff::Statement {
                                format: item.format,
                                bytes: bytes.to_vec(),
                            },
                        });
                    }
                    return;
                }
            }
        }
        if let Some(batch) = &mut self.batch {
            let format = Format::from_source_format(item.format).expect("validated provider");
            batch.insert(
                index,
                SelectedFile {
                    format,
                    path: path.to_path_buf(),
                    directly_selected,
                    bytes: bytes.to_vec(),
                    tax_table: item.tax_table,
                    checked,
                    crypto: item.reason == "crypto_history",
                },
            );
        }
    }
}

/// One-based ordinals refer to this intake only. Preserve selection order,
/// traversing folders in sorted order. No user-controlled text is returned.
pub fn preview(paths: &[PathBuf]) -> Value {
    let mut scan = Scan::run(paths, false);
    scan.truncated |= !scan.overlap.annotate(&mut scan.files, !scan.truncated);
    json!({"files":scan.files,"truncated":scan.truncated})
}

/// Read the selection again and hand over the reviewed statement or public
/// policy. The digest identifies content, never permission to save it.
pub(crate) fn handoff(paths: &[PathBuf], index: usize, digest: &str) -> Result<Handoff, AppError> {
    Scan::reviewing(paths, Some((index, digest.to_owned())), false)
        .handoff
        .ok_or_else(|| super::preview_stale("selection"))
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
            tax_platform::parse_table(platform_csv::table(rows)?, format, Some(target))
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
            csv::utf8(&self.bytes).map_err(|_| super::preview_stale("selection"))?
        };
        let (rows, tally) = screened_rows(self.format, text, self.tax_table.as_deref(), target)?;
        Ok((rows, Some(tally)))
    }
}
