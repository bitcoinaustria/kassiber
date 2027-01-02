//! Local Smart Import intake. Only stable, bounded status codes leave this layer.
//! The native parsers consume the same bytes we inspect. No wallet, attachment,
//! chat, database, OCR provider or sync backend participates in detection.
use super::history::Clock;
use super::{
    assets, btcpay, bull_wallet, coinosv3, csv, exchange_api, ledger, normalize, platform_csv,
    repeat, river, table_match, tax_platform, wasabi, workbook, Format, Record,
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
#[path = "inbox/claims.rs"]
mod claims;
#[path = "inbox/detect.rs"]
pub(super) mod detect;
#[path = "inbox/gaps.rs"]
mod gaps;
#[path = "inbox/issues.rs"]
mod issues;
#[path = "inbox/overlap.rs"]
mod overlap;
#[path = "inbox/plan.rs"]
mod plan;
pub(super) use plan::direct;
pub(super) use step::queue_for_review;
#[path = "inbox/same.rs"]
mod same;
#[path = "inbox/step.rs"]
mod step;
#[path = "inbox/target.rs"]
mod target;
#[cfg(test)]
#[path = "inbox/tests.rs"]
mod tests;
#[path = "inbox/trace.rs"]
pub mod trace;

const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_BATCH: u64 = 128 * 1024 * 1024;
pub(crate) const MAX_ENTRIES: usize = 512;
const MAX_DEPTH: usize = 8;
/// Names read from one folder before the entry limit picks the first ones.
const MAX_LISTED: usize = 65_536;
const BUDGET: Duration = Duration::from_secs(60);
/// Data rows, columns and cells of one table.
// Bounded by MAX_FILE and MAX_CELLS independently. The older 50k ceiling
// remains for workbooks and non-tabular exports.
pub(super) const MAX_ROWS: usize = 50_000;
pub(super) const CSV_ROWS: usize = 200_000;
pub(super) const MAX_COLUMNS: usize = 512;
pub(super) const MAX_CELLS: usize = 2_000_000;
/// Every row repeats the headings while a reader works on it.
pub(super) const MAX_HEADINGS: usize = 64 * 1024 * 1024;
/// Budget across files. The first file can use its own full row limit.
const MAX_KEPT: usize = 60_000;
/// Rows of title or notes an export may carry above its headings.
pub(super) const MAX_TITLE_ROWS: usize = 20;

#[derive(Default)]
struct Candidate {
    clock: Clock,
    format: &'static str,
    status: &'static str,
    reason: &'static str,
    /// Keep the stable `limit` refusal, with a specific remedy for the desktop.
    limit: Option<(&'static str, usize)>,
    rows: Option<usize>,
    /// The first row no reader understands, and why the file is held.
    issue: Option<(Option<usize>, &'static str)>,
    /// A tax tool's checked table, which its reader takes as it is.
    table: Option<Vec<Vec<String>>>,
    /// The checked table in the reader's own dialect, where the file's differs.
    text: Option<String>,
    /// The provider's reader splits the file itself the same way.
    native: bool,
    crypto: bool,
    /// What an import would read and store, where the export can be planned.
    reading: Option<Reading>,
    table_hash: Option<[u8; 32]>,
    /// The columns the user matched for a table no provider's reader knows.
    matched: Option<table_match::Settled>,
    /// A plain table, never a provider or workbook that failed its checks.
    plain_header: Option<String>,
    /// The file can be taken without the rows its reader cannot read.
    can_skip: bool,
    can_repair: bool,
    /// How many of them were left out because the user asked for that.
    unreadable: i64,
}
impl Candidate {
    fn new(format: &'static str, status: &'static str, reason: &'static str) -> Self {
        Self {
            format,
            status,
            reason,
            ..Self::default()
        }
    }

    fn blocked(reason: &'static str) -> Self {
        Self::new("unknown", "blocked", reason)
    }

    fn limited(kind: &'static str, maximum: usize) -> Self {
        Self {
            limit: Some((kind, maximum)),
            ..Self::blocked("limit")
        }
    }

    fn ask(format: &'static str, reason: &'static str) -> Self {
        Self::new(format, "needs_input", reason)
    }

    /// A recognized export that cannot be imported whole. `row` counts data
    /// rows from one.
    fn issue(format: Format, count: usize, row: Option<usize>, reason: &'static str) -> Self {
        let ask = match reason {
            issues::DECIMAL_COMMA => "map_columns",
            _ => "review_rows",
        };
        Self {
            issue: Some((row, reason)),
            ..Self::ask(format.name(), ask).with_rows(count)
        }
    }

    fn with_rows(mut self, count: usize) -> Self {
        self.rows = Some(count);
        self
    }
}

/// A held movement may repeat another row or disagree on the amount at
/// the same instant. An overlap in calendar dates alone is not evidence.
pub(super) const HOLDS: [&str; 2] = [REPEATS, OTHER_AMOUNT];
pub(super) const REPEATS: &str = "repeats";
pub(super) const OTHER_AMOUNT: &str = "other_amount";

/// Why a row waits, with the stored rows it may repeat or is like.
#[derive(Clone)]
struct Waiting {
    reason: &'static str,
    rows: Vec<same::Twin>,
}

impl Waiting {
    fn mark(
        &self,
        conn: &super::Connection,
        profile: &str,
        record: &mut Record,
        taken: &mut std::collections::BTreeSet<String>,
    ) -> Result<(), AppError> {
        record.hold = Some(self.reason);
        for row in &self.rows {
            let found = if self.reason == REPEATS {
                row.find(conn, profile, taken)?
            } else {
                row.find(conn, profile, &mut Default::default())?
            };
            record.repeats.extend(found);
        }

        Ok(())
    }

    fn new(reason: &'static str, rows: Vec<same::Twin>) -> Self {
        Self { reason, rows }
    }
}

/// Holds a row, for the reason that says most.
fn wait(held: &mut BTreeMap<usize, Waiting>, at: usize, new: Waiting) {
    let rank = |reason| HOLDS.iter().position(|known| *known == reason);
    if (held.get(&at)).is_none_or(|known| rank(new.reason) < rank(known.reason)) {
        held.insert(at, new);
    }
}

/// The tag of every row a Smart Import stored for review, whatever held it.
const REVIEW_TAG: &str = kassiber_transactions::metadata::HELD_TAG;

pub(super) use gaps::{settle_sync, tool_tags};

/// What a provider's reader is handed: the screened text, and for a tax tool
/// its checked table. Never a path.
#[derive(Clone, Copy)]
struct Input<'a> {
    text: &'a str,
    table: Option<&'a [Vec<String>]>,
}

/// One export as its provider's reader understands it.
pub(super) struct Reading {
    pub(super) rows: Vec<csv::Row>,
    /// The rows an import may store, normalized, with their position among
    /// `rows`. Bull Bitcoin's reader also returns rows it only counts.
    pub(super) records: Vec<Normal>,
    format: Format,
    /// The assets the rows were read for.
    scope: assets::Scope,
    pub(super) tally: Option<assets::Tally>,
    voided: Vec<kassiber_pyjson::PyStr>,
    /// Source rows the reader knowingly does not book, by reason.
    pub(super) left_out: BTreeMap<&'static str, i64>,
}

/// One normalized row and what its evidence says, worked out once.
pub(super) struct Normal {
    /// Its position among the read rows.
    pub(super) at: usize,
    pub(super) record: Record,
    pub(super) proof: Option<repeat::Proof>,
    pub(super) account: String,
}

impl Reading {
    fn leave_unreadable(&mut self, rows: i64) {
        if rows > 0 {
            self.left_out.insert("unreadable", rows);
        }
    }

    /// Normalizes the rows once. Everything after this works on the records.
    pub(super) fn normalized(mut self) -> Result<Self, AppError> {
        self.records = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.data[bull_wallet::MARK]["skip"].is_null())
            .map(|(at, row)| {
                let record = if matches!(self.format, Format::Csv | Format::Json) {
                    super::normalize_labeled(row, "", true)?
                } else {
                    normalize(row)?
                };
                let (proof, account) = repeat::receipt(self.format, &record.fields);
                Ok(Normal {
                    at,
                    record,
                    proof,
                    account,
                })
            })
            .collect::<Result<_, AppError>>()?;
        Ok(self)
    }
}

/// A table read by the columns the user matched. From here on it is an export
/// like any other.
fn matched(
    bytes: &[u8],
    path: &Path,
    plan: &table_match::Plan,
    memory: &table_match::Memory,
) -> Result<(Reading, usize, table_match::Settled), AppError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let found = table_match::import_table(bytes, &name, plan, memory)?;
    let scope = if found.rows.iter().any(|row| {
        row.data["asset"]
            .as_str()
            .is_some_and(|asset| assets::class(asset) == assets::Class::Crypto)
    }) {
        assets::Scope::Crypto
    } else {
        assets::Scope::Bitcoin
    };
    let reading = Reading {
        rows: found.rows,
        records: found
            .records
            .into_iter()
            .enumerate()
            .map(|(at, record)| {
                let (proof, account) = repeat::receipt(Format::Ledger, &record.fields);
                Normal {
                    at,
                    record,
                    proof,
                    account,
                }
            })
            .collect(),
        format: Format::Ledger,
        scope,
        tally: None,
        voided: vec![],
        left_out: found.left_out,
    };
    Ok((reading, found.total, found.settled))
}

/// The rows of a reading that one import stores, without the plan's repeats.
pub(super) struct Load {
    pub(super) coverage: Option<super::RunCoverage>,
    pub(super) rows: Vec<csv::Row>,
    pub(super) tally: Option<assets::Tally>,
    pub(super) voided: Vec<kassiber_pyjson::PyStr>,
    /// The normalized rows, in step with `rows`; `None` leaves that and the
    /// repeats to the import.
    pub(super) records: Option<Vec<Record>>,
}

/// Inspection, plan and import share this one mapping to the providers'
/// readers. A format without its own reader here has no batch import.
fn read(
    format: Format,
    input: Input<'_>,
    target: Option<tax_platform::Target<'_>>,
) -> Result<Reading, AppError> {
    read_with_clock(format, input, target, &Clock::default())
}

fn read_with_clock(
    format: Format,
    input: Input<'_>,
    target: Option<tax_platform::Target<'_>>,
    clock: &Clock,
) -> Result<Reading, AppError> {
    let rows = || csv::rows(input.text);
    let scope = target.map(|target| target.scope);
    let mut tally = assets::Tally::default();
    let mut voided = vec![];
    // Readers that turn one source row into at most one stored row.
    let mut single = None;
    let rows = match format {
        Format::History(source) => {
            let (rows, counted) =
                super::history::parse(source, csv::history_rows(input.text)?, target, clock)?;
            tally = counted;
            rows
        }
        Format::Blockpit | Format::CoinTracking => {
            let table = input
                .table
                .ok_or_else(|| super::preview_stale("selection"))?;
            let (rows, counted) =
                tax_platform::parse_table(platform_csv::table(table.to_vec())?, format, target)?;
            tally = counted;
            rows
        }
        Format::LedgerLive
        | Format::Binance
        | Format::Coinfinity
        | Format::Bull
        | Format::River
        | Format::Relai
        | Format::TradeRepublic
        | Format::TwentyOne => {
            let rows = match format {
                Format::TradeRepublic => super::traderepublic::rows(input.text),
                _ => rows(),
            }?;
            single = Some(rows.len());
            match format {
                Format::LedgerLive => super::ledgerlive::parse(rows, scope, &mut tally),
                Format::Binance => super::binance::parse(rows, scope, &mut tally),
                Format::Coinfinity => super::coinfinity::parse(rows, scope, &mut tally),
                Format::Bull => super::bull::parse(rows, scope, &mut tally),
                Format::River => river::parse(rows, &mut tally),
                Format::Relai => super::relai::parse(rows),
                Format::TradeRepublic => super::traderepublic::parse(rows, scope, &mut tally),
                _ => super::twentyone::parse(rows, &mut tally),
            }?
        }
        Format::Strike => super::strike::parse(rows()?, &mut tally)?,
        Format::Pocket => super::pocket::parse(rows()?, &mut tally)?,
        Format::Phoenix => super::phoenix::parse(rows()?)?,
        Format::BtcpayCsv => btcpay::rows(rows()?)?,
        Format::BullWallet => {
            let source = rows()?;
            let count = source.len();
            let rows = bull_wallet::parse_all(source)?;
            tally.leave("cancelled", (count - rows.len()) as i64);
            for row in &rows {
                match row.data[bull_wallet::MARK]["skip"].as_str() {
                    Some("self_without_fee") => tally.leave("zero", 1),
                    Some(_) => tally.leave("other", 1),
                    None => {}
                }
            }
            rows
        }
        Format::CoinosV3 => {
            let (rows, skipped) = coinosv3::read_text(input.text)?;
            tally.leave("zero", skipped.free_renewal);
            tally.leave("other", skipped.total() - skipped.free_renewal);
            rows
        }
        Format::Wasabi => wasabi::rows(&wasabi::load_text(input.text)?.records)?,
        _ => {
            let target = target.ok_or_else(|| super::preview_stale("selection"))?;
            let (rows, counted, ids) = exchange_api::load_text(format, input.text, target)?
                .ok_or_else(|| super::preview_stale("selection"))?;
            tally = counted;
            voided = ids;
            rows
        }
    };
    if let Some(count) = single {
        let known: i64 = tally.left_out().values().sum();
        tally.leave("other", count as i64 - rows.len() as i64 - known);
    }
    Ok(Reading {
        records: vec![],
        format,
        scope: scope.unwrap_or_default(),
        left_out: tally.left_out().clone(),
        tally: Some(tally),
        rows,
        voided,
    })
}

pub(super) struct SelectedFile {
    clock: Clock,
    clock_binding: Option<[u8; 32]>,
    format: Format,
    path: PathBuf,
    directly_selected: bool,
    pub(super) bytes: Vec<u8>,
    text: Option<String>,
    table: Option<Vec<Vec<String>>>,
    native: bool,
    crypto: bool,
    /// Rows left out because no reader understands them, on request.
    unreadable: i64,
    /// How the user matched its columns, and what the book knew then.
    columns: Option<(table_match::Plan, table_match::Memory)>,
    matched: Option<table_match::Settled>,
    /// Bisq's second export, once the plan paired the two.
    companion: Option<String>,
    pub(super) paired_original: Option<(PathBuf, Vec<u8>)>,
    /// Read rows, by position, that the book or an earlier file already has.
    repeats: std::collections::BTreeSet<usize>,
    /// Read rows, by position, that are stored for review.
    held: BTreeMap<usize, Waiting>,
    /// The export as it was last read, so that a request reads and normalizes
    /// a file once.
    reading: Option<Reading>,
    /// Whether the reading stays until the request ends. Beyond
    /// [`MAX_KEPT`] rows a file is read again instead of held in memory.
    keep: bool,
}

impl SelectedFile {
    /// The screened text in the dialect of the provider's reader.
    pub(super) fn text(&self) -> Result<&str, AppError> {
        match &self.text {
            Some(text) => Ok(text),
            None => csv::utf8(&self.bytes).map_err(|_| super::preview_stale("selection")),
        }
    }

    pub(super) fn companion_text(&self) -> Result<Option<&str>, AppError> {
        Ok(self.companion.as_deref())
    }

    pub(super) fn snapshot(&self) -> super::FileSnapshot {
        super::FileSnapshot {
            sha256: Some(super::sha256_hex(&self.bytes)),
            size: Some(self.bytes.len() as i64),
        }
    }

    /// The matching of its columns, for the run's record.
    pub(super) fn stored_plan(&self) -> Option<String> {
        self.matched.as_ref().map(table_match::Settled::stored)
    }

    /// Keeps the matching for the next table with these columns.
    fn remember(&self, conn: &super::Connection, profile: &str) -> Result<(), AppError> {
        match &self.matched {
            Some(settled) => table_match::remember(conn, profile, settled),
            None => Ok(()),
        }
    }

    /// Reads the export. A matched table comes back normalized.
    pub(super) fn read(
        &self,
        target: Option<tax_platform::Target<'_>>,
    ) -> Result<Reading, AppError> {
        if let Some((plan, memory)) = &self.columns {
            return Ok(matched(&self.bytes, &self.path, plan, memory)?.0);
        }
        let text = match &self.table {
            Some(_) => "",
            None => self.text()?,
        };
        let input = Input {
            text,
            table: self.table.as_deref(),
        };
        let mut reading = read_with_clock(self.format, input, target, &self.clock)?;
        reading.leave_unreadable(self.unreadable);
        Ok(reading)
    }

    /// The normalized export for one asset scope: the reading at hand, or a
    /// fresh one.
    pub(super) fn take_reading(&mut self, scope: assets::Scope) -> Result<Reading, AppError> {
        match self.reading.take() {
            Some(reading) if reading.scope == scope || !self.format.scoped() => Ok(reading),
            _ => self
                .read(Some(tax_platform::Target { scope, wallet: "" }))?
                .normalized(),
        }
    }

    /// What the import into a wallet of `target` stores.
    pub(super) fn load(&self, target: tax_platform::Target<'_>) -> Result<Load, AppError> {
        // Bull Bitcoin's wallet history is routed by what the book holds
        // before it is normalized.
        if self.format == Format::BullWallet {
            let reading = self.read(Some(target))?;
            return Ok(Load {
                coverage: None,
                rows: reading.rows,
                tally: reading.tally,
                voided: reading.voided,
                records: None,
            });
        }
        let kept = self
            .reading
            .as_ref()
            .filter(|reading| reading.scope == target.scope || !self.format.scoped());
        let fresh;
        let reading = match kept {
            Some(reading) => reading,
            None => {
                fresh = self.read(Some(target))?.normalized()?;
                &fresh
            }
        };
        let kept = |at: &usize| !self.repeats.contains(at);
        let rows = (0..).zip(&reading.rows).filter(|(at, _)| kept(at));
        let records = reading.records.iter().filter(|row| kept(&row.at));
        Ok(Load {
            coverage: (!self.repeats.is_empty()).then(|| {
                super::RunCoverage::read(
                    reading.records.iter().map(|r| &r.record),
                    super::FileSnapshot::default(),
                )
            }),
            rows: rows.map(|(_, row)| row.clone()).collect(),
            records: Some(records.map(|row| row.record.clone()).collect()),
            tally: reading.tally.clone(),
            voided: reading.voided.clone(),
        })
    }

    /// Marks the rows the plan holds. `records` are the file's rows without
    /// its repeats, in order.
    pub(super) fn hold(
        &self,
        conn: &super::Connection,
        profile: &str,
        records: &mut [Record],
    ) -> Result<(), AppError> {
        let kept = (0..).filter(|at| !self.repeats.contains(at));
        let mut taken = std::collections::BTreeSet::new();
        for (at, record) in kept.zip(records) {
            if let Some(waiting) = self.held.get(&at) {
                waiting.mark(conn, profile, record, &mut taken)?;
            }
        }
        Ok(())
    }

    pub(super) fn without_repeats(&self, rows: Vec<csv::Row>) -> Vec<csv::Row> {
        rows.into_iter()
            .enumerate()
            .filter_map(|(at, row)| (!self.repeats.contains(&at)).then_some(row))
            .collect()
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identity {
    File(String),
    Table(&'static str, [u8; 32]),
}

struct Representative {
    index: usize,
    directly_selected: bool,
    digest: String,
    copies: Vec<usize>,
    /// Whether the plan can import the file.
    plannable: bool,
    inspected: Option<(Value, overlap::Observations)>,
}

fn repeatable(directly_selected: bool, bytes: &[u8]) -> bool {
    directly_selected && !detect::has_zip_header(bytes)
}

struct Scan {
    files: Vec<Value>,
    /// The base name of each file, for the desktop's own preview only.
    names: Vec<String>,
    seen: BTreeMap<Identity, Representative>,
    overlap: overlap::Index,
    remaining: u64,
    entries: usize,
    truncated: bool,
    /// Rows of the readings held for the plan.
    kept: usize,
    deadline: Instant,
    batch: Option<BTreeMap<usize, SelectedFile>>,
    /// Files the user takes without the rows no reader understands.
    skip: std::collections::BTreeSet<usize>,
    timezones: BTreeMap<usize, String>,
    /// Tables the user matched the columns of, by file.
    columns: BTreeMap<usize, table_match::Plan>,
    memory: table_match::Memory,
    /// Why the last of them could not be read.
    refused: Option<AppError>,
    /// The file wanted for its own review, and that file once read.
    wanted: Option<usize>,
    source: Option<ReviewedSource>,
}

/// One file of the selection, read again for its own review or setup.
pub struct ReviewedSource {
    pub format: &'static str,
    pub path: PathBuf,
    pub bytes: zeroize::Zeroizing<Vec<u8>>,
}

impl ReviewedSource {
    pub fn is_statement(&self) -> bool {
        is_statement(self.format)
    }

    /// The bytes as the desktop sends a file it read itself.
    pub fn encoded(&self) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(&self.bytes[..])
    }
}

fn is_statement(format: &str) -> bool {
    matches!(format, "bank_csv" | "camt053")
}

const WALLET_EXPORT: &str = "wallet_export";

impl Scan {
    fn run(paths: &[PathBuf], batch: bool) -> Self {
        let mut scan = Self::new(batch);
        scan.read(paths);
        scan
    }

    fn new(batch: bool) -> Self {
        Self {
            files: vec![],
            names: vec![],
            seen: BTreeMap::new(),
            overlap: overlap::Index::default(),
            remaining: MAX_BATCH,
            entries: 0,
            truncated: false,
            kept: 0,
            deadline: Instant::now() + BUDGET,
            batch: batch.then(BTreeMap::new),
            skip: Default::default(),
            timezones: BTreeMap::new(),
            columns: BTreeMap::new(),
            memory: Default::default(),
            refused: None,
            wanted: None,
            source: None,
        }
    }

    fn read(&mut self, paths: &[PathBuf]) {
        let scan = &mut *self;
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
                scan.reject(path, "unsafe_path");
            }
        }
        // Number overlap references only after the actual source for each
        // validated table is known. Each table consumes the row budget once.
        for source in std::mem::take(&mut scan.seen).into_values() {
            for copy in source.copies {
                let row = &mut scan.files[copy - 1];
                row["status"] = json!("duplicate");
                row["duplicate_of"] = json!(source.index);
                row["reason"] = json!("identical");
            }
            let row = &mut scan.files[source.index - 1];
            row["digest"] = Value::String(source.digest);
            if let Some((coverage, observations)) = source.inspected {
                row["coverage"] = coverage;
                scan.overlap.include(source.index, observations);
            }
        }
    }

    fn reserve_entry(&mut self) -> bool {
        if self.entries >= MAX_ENTRIES || Instant::now() >= self.deadline {
            self.truncated = true;
            return false;
        }
        self.entries += 1;
        true
    }

    fn reject(&mut self, path: &Path, reason: &'static str) {
        self.record(Candidate::blocked(reason), path, &[], false);
    }

    fn name(&mut self, path: &Path) {
        let name = path.file_name().unwrap_or_default();
        self.names.push(name.to_string_lossy().into_owned());
    }

    fn visit(&mut self, path: &Path, depth: usize, entry: std::io::Result<ImportEntry>) {
        if Instant::now() >= self.deadline {
            self.truncated = true;
            return;
        }
        let Ok(checked) = entry else {
            return self.reject(path, "unsafe_path");
        };
        let Ok(meta) = checked.metadata() else {
            return self.reject(path, "unreadable");
        };
        if meta.is_dir() {
            if depth >= MAX_DEPTH {
                self.truncated = true;
                return self.record(Candidate::limited("depth", MAX_DEPTH), path, &[], false);
            }
            #[cfg(unix)]
            let entries = checked.children();
            #[cfg(windows)]
            let entries =
                std::fs::read_dir(path).map(|dir| dir.map(|item| item.map(|e| (e.path(), ()))));
            let Ok(entries) = entries else {
                return self.reject(path, "unreadable");
            };
            // Sort before the entry limit cuts, so a large folder always
            // yields the same files.
            let mut children = Vec::new();
            for entry in entries {
                if children.len() >= MAX_LISTED || Instant::now() >= self.deadline {
                    self.truncated = true;
                    break;
                }
                match entry {
                    Ok(file) => children.push(file),
                    Err(_) if self.reserve_entry() => self.reject(path, "unreadable"),
                    Err(_) => break,
                }
            }
            #[cfg(unix)]
            if checked.verify().is_err() {
                return self.reject(path, "unsafe_path");
            }
            children.sort_unstable();
            for (child, identity) in children {
                if !self.reserve_entry() {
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
            return self.reject(path, "unsafe_path");
        }
        if meta.len() > self.remaining.min(MAX_FILE) {
            let (kind, bytes) = if meta.len() > MAX_FILE {
                ("file_mib", MAX_FILE)
            } else {
                ("batch_mib", MAX_BATCH)
            };
            return self.record(
                Candidate::limited(kind, (bytes >> 20) as usize),
                path,
                &[],
                false,
            );
        }
        let Ok(file) = checked.reader() else {
            return self.reject(path, "unsafe_path");
        };
        use std::io::Read;
        // Allocate once, including the growth sentinel. Drop the buffer on
        // every return path, including malformed inputs and failed reads.
        let limit = meta.len();
        let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(limit as usize + 1));
        let read = file.take(limit + 1).read_to_end(&mut bytes);
        self.remaining = self.remaining.saturating_sub(bytes.len() as u64);
        if read.is_err() {
            return self.reject(path, "unreadable");
        }
        if bytes.len() as u64 > limit {
            return self.reject(path, "limit");
        }
        if bytes.len() as u64 != limit {
            return self.reject(path, "unreadable");
        }
        #[cfg(unix)]
        if checked.verify().is_err() {
            return self.reject(path, "unsafe_path");
        }
        let index = self.files.len() + 1;
        let zone = self.timezones.get(&index).map(String::as_str);
        let item = if detect::sparrow_wallet(path, &bytes) {
            Candidate::ask("sparrow_wallet", "own_wallet_file")
        } else if let Some(plan) = self.columns.get(&index) {
            match detect::matched_table(path, &bytes, plan, &self.memory, zone) {
                Ok(item) => item,
                Err(error) => {
                    self.refused = Some(error);
                    Candidate::ask(Format::Ledger.name(), "map_columns")
                }
            }
        } else if self.skip.contains(&index) {
            detect::inspect_in_zone(&bytes, true, path, zone)
        } else {
            let plain = detect::inspect_in_zone(&bytes, false, path, zone);
            let plan = table_match::Plan::default();
            let remembered = self
                .memory
                .plan(&plain.plain_header)
                .and_then(|_| detect::matched_table(path, &bytes, &plan, &self.memory, zone).ok())
                .filter(|item| {
                    item.matched.as_ref().is_some_and(|m| m.reusable) && item.rows == plain.rows
                });
            if let Some(item) = remembered {
                self.columns.insert(index, plan);
                item
            } else {
                plain
            }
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
        if let Some((at, reason)) = item.issue {
            row["detail"] = issues::detail(at, reason);
        }
        if let Some((reason, maximum)) = item.limit {
            row["detail"] = json!({"reason":reason, "maximum":maximum});
        }
        if item.can_repair {
            row["can_repair"] = json!(true);
        }
        if item.can_skip {
            row["can_skip"] = json!(true);
        }
        self.files.push(row);
        self.name(path);
        // Sparrow's own file is never opened, so nothing may ask for it.
        if !matches!(item.status, "ready" | "needs_input") || item.format == "sparrow_wallet" {
            return;
        }
        let digest = super::sha256_hex(bytes);
        if self.wanted == Some(index) {
            self.source = Some(ReviewedSource {
                format: item.format,
                path: path.to_path_buf(),
                bytes: bytes.to_vec().into(),
            });
        }
        let key = match item.table_hash {
            Some(table) => Identity::Table(item.format, table),
            None => Identity::File(digest.clone()),
        };
        use std::collections::btree_map::Entry;
        match self.seen.entry(key) {
            Entry::Occupied(mut entry) => {
                let source = entry.get_mut();
                if source.directly_selected
                    || item.matched.is_some()
                    || !repeatable(directly_selected, bytes)
                    || !source.plannable
                {
                    source.copies.push(index);
                    return;
                }
                // Identical table, possibly different transport bytes. Replace the
                // whole source with the explicitly selected delimited file.
                source.copies.push(source.index);
                if let Some(batch) = &mut self.batch {
                    batch.remove(&source.index);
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
                    plannable: item.reason == "choose_timezone",
                    inspected: None,
                };
                if let Some(reading) = &item.reading {
                    // A long parse can outlast the walk. Give the current file
                    // its own bounded comparison time without extending the walk.
                    let deadline = if item.rows.is_some_and(|n| n > MAX_ROWS) {
                        Instant::now() + BUDGET
                    } else {
                        self.deadline
                    };
                    match self
                        .overlap
                        .inspect(item.format, &reading.records, deadline)
                    {
                        Ok(inspected) => {
                            source.plannable = true;
                            source.inspected = Some(inspected);
                        }
                        Err(reason) => {
                            let row = &mut self.files[index - 1];
                            row["status"] = json!("needs_input");
                            row["reason"] = json!("review_rows");
                            row["detail"] = issues::detail(None, reason);
                            self.truncated |= reason == "limit";
                        }
                    }
                }
                if !entry.insert(source).plannable {
                    return;
                }
            }
        }
        if let Some(batch) = &mut self.batch {
            let rows = item.reading.as_ref().map_or(0, |read| read.rows.len());
            // A copied localtime file can change without changing its name.
            // Bind the resolved instants even if the reading is evicted.
            let clock_binding = item.clock.name().and_then(|_| {
                use sha2::{Digest, Sha256};
                let mut digest = Sha256::new();
                for row in &item.reading.as_ref()?.rows {
                    digest.update(row.data["occurred_at"].as_str()?.as_bytes());
                    digest.update([0]);
                }
                Some(digest.finalize().into())
            });
            let keep = self.kept == 0 || self.kept + rows <= MAX_KEPT;
            self.kept += if keep { rows } else { 0 };
            batch.insert(
                index,
                SelectedFile {
                    clock: item.clock,
                    clock_binding,
                    format: Format::from_source_format(item.format).expect("validated provider"),
                    path: path.to_path_buf(),
                    directly_selected,
                    bytes: bytes.to_vec(),
                    text: item.text,
                    table: item.table,
                    native: item.native,
                    crypto: item.crypto,
                    unreadable: item.unreadable,
                    columns: self
                        .columns
                        .get(&index)
                        .filter(|p| p.repair.is_none())
                        .map(|p| (p.clone(), self.memory.clone())),
                    matched: item.matched,
                    companion: None,
                    paired_original: None,
                    repeats: Default::default(),
                    held: Default::default(),
                    reading: item.reading.filter(|_| keep),
                    keep,
                },
            );
        }
    }
}

/// One-based ordinals refer to this intake only. Preserve selection order,
/// traversing folders in sorted order. No user-controlled text is returned.
pub fn preview(paths: &[PathBuf]) -> Value {
    inspected(paths).0
}

/// [`preview`] with each file's base name, for the desktop that chose them.
pub fn named_preview(paths: &[PathBuf]) -> Value {
    let (mut preview, names) = inspected(paths);
    for (index, name) in names.into_iter().enumerate() {
        preview["files"][index]["name"] = json!(name);
    }
    preview
}

fn inspected(paths: &[PathBuf]) -> (Value, Vec<String>) {
    let mut scan = Scan::run(paths, false);
    scan.truncated |= !scan.overlap.annotate(&mut scan.files, !scan.truncated);
    let preview = json!({"files":scan.files,"truncated":scan.truncated});
    (preview, scan.names)
}

/// Reads the selection again and hands over one file of it, if it still
/// holds the bytes the preview named.
pub(crate) fn reviewed_source(
    paths: &[PathBuf],
    index: usize,
    digest: &str,
) -> Result<ReviewedSource, AppError> {
    let mut scan = Scan::new(false);
    scan.wanted = Some(index);
    scan.read(paths);
    let current = scan.files.get(index.wrapping_sub(1));
    if current.is_none_or(|row| row["digest"] != digest) {
        return Err(super::preview_stale("selection"));
    }
    scan.source.ok_or_else(|| super::preview_stale("selection"))
}
