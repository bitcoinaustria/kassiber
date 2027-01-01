//! The shared report design (`docs/reference/report-design.md`): one
//! document of typed sections, rendered as PDF, XLSX and a CSV bundle with
//! the same sections, columns, labels and number formats.
//!
//! Builders turn a finished report model into a [`Document`]; nothing here
//! computes a tax, journal or custody figure. Every value keeps its exact
//! decimal text, so PDF display rounding, XLSX numbers and CSV strings all
//! derive from the same value.
use super::*;
use sha2::{Digest, Sha256};

mod austrian;
mod ch;
mod check_page;
pub(crate) use check_page::export_pdf;
pub(super) mod confirmation;
pub mod countries;
mod cross_check;
mod de;
mod es;
mod exit;
mod full;
mod gb;
mod ie;
mod jp;
mod locale;
pub mod replay;
mod source_funds;
mod strings;
mod strings_es;
mod strings_ja;
mod summary;
mod us;
mod wealth;
mod year_handoff;
pub use austrian::austrian;
pub use cross_check::cross_check;
pub use exit::exit_tax;
pub use full::full;
pub use locale::Lang;
pub use source_funds::source_funds;
pub use source_funds::{flow::Flow, journey::Sankey, line::Line};
pub(crate) use summary::{pdf_document as summary_document, prepare as prepare_summary};
pub use summary::{summary, summary_model};
pub use wealth::wealth;
pub(super) use year_handoff::annual_paper;
pub use year_handoff::year_handoff;

/// The CSV bundle's schema identifier, versioned with the layout.
pub const CSV_SCHEMA: &str = "kassiber.report/1";

/// The exporting backend's product version, independent of the desktop
/// and the journal input version. Neither build label is a signature.
pub fn build_version() -> Option<&'static str> {
    // Frozen export recordings pin file sizes and digests from an unstamped build.
    #[cfg(feature = "test-harness")]
    if std::env::var("KASSIBER_RUST_TEST_UNSTAMPED_REPORTS").as_deref() == Ok("1") {
        return None;
    }
    Some(kassiber_store::version::current())
}

/// The same short source revision the desktop shows beside its version.
pub fn build_commit() -> Option<&'static str> {
    build_version()?;
    let short = env!("KASSIBER_SHORT_COMMIT");
    (short != "unknown").then_some(short)
}

/// Identify the generating build without changing book data or evidence hashes.
pub fn stamp_build(metadata: &mut Value) {
    if let Some(version) = build_version() {
        kassiber_envelope::set(metadata, "kassiber_version", s(version));
    }
    if let Some(commit) = build_commit() {
        kassiber_envelope::set(metadata, "kassiber_commit", s(commit));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    /// ISO date (`2025-03-15`) or month (`2025-03`).
    Date(String),
    /// A fiat amount, exact.
    Fiat(Decimal),
    /// A BTC-denominated amount, exact.
    Btc(Decimal),
    /// An amount with more digits than a satoshi: a proportional allocation,
    /// or a quantity of another asset (`sats: false`).
    Fraction {
        amount: Decimal,
        sats: bool,
    },
    /// Integer millisatoshi beside a BTC amount.
    Msat(kassiber_pyjson::BigInt),
    Count(i64),
    /// A percentage (12.3 means 12.3 %).
    Percent(Decimal),
    /// A live spreadsheet check: `expression` names the row's other columns
    /// as `{key}`; PDF and CSV show the computed value `cached`.
    Formula {
        expression: String,
        cached: Box<Cell>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// Identifiers, set in the mono face.
    Code,
    Date,
    Fiat,
    Btc,
    Msat,
    Count,
    Percent,
}

impl Kind {
    fn right(self) -> bool {
        matches!(
            self,
            Kind::Fiat | Kind::Btc | Kind::Msat | Kind::Count | Kind::Percent
        )
    }
    /// Only identifiers use the mono face; amounts use DM Sans's tabular
    /// figures.
    fn mono(self) -> bool {
        matches!(self, Kind::Code)
    }
}

#[derive(Clone, Debug)]
pub struct Column {
    /// The CSV header and XLSX key: stable snake_case.
    pub key: &'static str,
    pub label: String,
    pub kind: Kind,
    /// Relative PDF width.
    pub width: f64,
    /// A mostly-zero column: zero shows as `–` in the PDF so the few
    /// non-zero values stand out. XLSX and CSV keep the zero.
    pub sparse: bool,
}

impl Column {
    pub fn new(key: &'static str, label: impl Into<String>, kind: Kind, width: f64) -> Column {
        Column {
            key,
            label: label.into(),
            kind,
            width,
            sparse: false,
        }
    }
    pub fn sparse(self) -> Column {
        Column {
            sparse: true,
            ..self
        }
    }
}

#[derive(Clone, Debug)]
pub struct Table {
    /// Sheet and CSV file name.
    pub id: &'static str,
    /// A caption above the table; empty for none.
    pub title: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Cell>>,
    pub total: Option<Vec<Cell>>,
    pub note: String,
}

impl Table {
    /// The columns on paper: every column but the msat companions.
    fn shown(&self) -> Vec<usize> {
        (0..self.columns.len())
            .filter(|i| self.columns[*i].kind != Kind::Msat)
            .collect()
    }
    /// A row as the PDF prints it.
    pub fn display_row(&self, cells: &[Cell], lang: Lang) -> Vec<String> {
        self.shown()
            .into_iter()
            .map(|i| {
                if self.columns[i].sparse && cells[i].is_zero() {
                    "\u{2013}".to_owned()
                } else {
                    cells[i].display(lang)
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Fact {
    pub key: &'static str,
    pub label: String,
    pub value: Cell,
    /// Rendered text when it is not just the value (for example a list).
    pub display: Option<String>,
    pub accent: bool,
}

#[derive(Clone, Debug)]
pub struct Kpi {
    pub key: &'static str,
    pub label: String,
    pub value: Cell,
    pub detail: String,
    pub accent: bool,
}

/// A legend entry: its label and how the series is drawn.
#[derive(Clone, Debug)]
pub struct Legend {
    pub label: String,
    /// `line`, `dashed`, `thin`, `filled` or `hollow`.
    pub mark: &'static str,
    pub tone: &'static str,
}

/// A chart in unit coordinates (x and y in 0..1, y up).
#[derive(Clone, Debug, Default)]
pub struct Chart {
    pub title: String,
    pub height: f64,
    pub y_labels: Vec<(f64, String)>,
    pub y2_labels: Vec<(f64, String)>,
    pub x_labels: Vec<(f64, String)>,
    pub series: Vec<Series>,
    pub legend: Vec<Legend>,
}

#[derive(Clone, Debug)]
pub enum Series {
    Line {
        points: Vec<(f64, f64)>,
        weight: f64,
        dashed: bool,
        tone: &'static str,
    },
    /// Bars as `(x0, x1, y0, y1)`.
    Bars {
        bars: Vec<(f64, f64, f64, f64)>,
        hollow: bool,
        tone: &'static str,
    },
}

#[derive(Clone, Debug)]
pub enum Block {
    Facts(Vec<Fact>),
    Kpis(Vec<Kpi>),
    Table(Table),
    Chart(Chart),
    Sankey(Sankey),
    Flow(Flow),
    Line(Line),
    Note { text: String, accent: bool },
}

#[derive(Clone, Debug)]
pub struct Section {
    pub id: &'static str,
    pub title: String,
    pub lead: String,
    pub page_break: bool,
    /// Wide tables: the section gets landscape pages of its own.
    pub landscape: bool,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug)]
pub struct Document {
    /// Report kind, for the manifest (`summary`, …).
    pub kind: &'static str,
    pub title: String,
    pub kicker: String,
    pub book: String,
    pub period: String,
    pub period_start: String,
    pub period_end: String,
    pub generated_at: String,
    /// The journal input version; `None` when the report has none.
    pub input_version: Option<i64>,
    pub fiat: String,
    pub country: String,
    pub lang: Lang,
    /// Diagonal page watermark (for example `DRAFT` / `ENTWURF`); `None` for
    /// final reports so their PDF bytes stay untouched.
    pub watermark: Option<String>,
    /// Minimal-disclosure export mode: replaces individual wallet labels with
    /// generic custody classes (e.g. `Eigenverwahrung` / `Self-custody`) and
    /// omits transaction IDs and hardware/observer metadata.
    pub privacy_mode: bool,
    pub sections: Vec<Section>,
}

impl Document {
    /// Mark a finished document as a draft: diagonal watermark on every PDF
    /// page, draft notice on the XLSX summary sheet and CSV manifest, and an
    /// accented explanation at the top of the first section.
    pub fn apply_draft(&mut self, reasons: &[String]) {
        let lang = self.lang;
        self.watermark = Some(lang.t("doc.watermark.draft").into());
        let note = if reasons.is_empty() {
            lang.t("draft.notice").to_owned()
        } else {
            format!("{} {}", lang.t("draft.notice"), reasons.join(" "))
        };
        if let Some(first) = self.sections.first_mut() {
            first.blocks.insert(
                0,
                Block::Note {
                    text: note,
                    accent: true,
                },
            );
        }
    }
    /// Apply minimal-disclosure redaction across every section and table:
    /// removes transaction identifiers and technical wallet/observer columns,
    /// drops raw wallet-inventory tables, replaces specific wallet labels with
    /// custody categories (`Eigenverwahrung` / `Handelsplattform`), and records
    /// the disclosure mode in Scope and the CSV manifest.
    pub fn apply_privacy_mode(&mut self) {
        self.apply_privacy_mode_for(&std::collections::BTreeMap::new());
    }

    pub fn apply_privacy_mode_for(
        &mut self,
        custody_by_label: &std::collections::BTreeMap<String, &'static str>,
    ) {
        let explain_custody = self.kind == "summary" && !self.privacy_mode;
        self.privacy_mode = true;
        let lang = self.lang;
        // Workspace and profile labels are private too. The book caption
        // is reused in page headers, workbook properties and CSV manifests.
        self.book = lang.t("privacy.compact").into();
        let self_custody = lang.t("privacy.self_custody");
        let platform = lang.t("privacy.platform");
        let custody_col = lang.t("privacy.col.custody");
        let total_label = lang.t("doc.total");

        let label_for = |raw: &str| -> &'static str {
            if raw == platform || custody_by_label.get(raw) == Some(&"platform") {
                platform
            } else {
                self_custody
            }
        };

        // If `period` carries a wallet label (e.g. single-wallet full report),
        // redact it to its custody class so headers/subtitles never leak names.
        if let Some(kind) = custody_by_label.get(&self.period) {
            self.period = if *kind == "platform" {
                platform.into()
            } else {
                self_custody.into()
            };
        }

        // Derive the scope custody summary from the book's actual wallet kinds.
        let has_self = custody_by_label.values().any(|k| *k != "platform");
        let has_platform = custody_by_label.values().any(|k| *k == "platform");
        let scope_custody: String = match (has_self, has_platform) {
            (false, false) if self.kind == "wealth" => lang.t("scope.all_wallets").into(),
            (false, true) => platform.into(),
            (true, true) => format!("{self_custody}, {platform}"),
            _ => self_custody.into(),
        };

        const STRIP_COLS: &[&str] = &[
            "reference",
            "references",
            "attachments",
            "tags",
            "exclusion_reason",
            "transaction",
            "transaction_id",
            "transaction_ref",
            "transactions",
            "other_leg_transaction_id",
            "pair_ref",
            "journal_entry_id",
            "external_id",
            "txid",
            "hash",
            "tx_hash",
            "timing_notes",
            "description",
            "note",
            "memo",
            "counterparty",
            "event",
            "wallet_kind",
            "scope",
            "backend",
            "gap_limit",
            "chain",
            "network",
            "last_synced_at",
        ];

        for section in &mut self.sections {
            // Summary rows keep their individual amounts and basis method.
            // Only the wallet label changes, even for matching custody types.
            if explain_custody && section.id == "holdings" {
                section.lead = format!("{} {}", lang.t("holdings.custody"), section.lead);
            }
            section.blocks.retain_mut(|block| match block {
                Block::Table(table) => {
                    if table.id == "wallets" {
                        return false;
                    }
                    if matches!(table.id, "wallet_holdings" | "holdings_by_wallet")
                        && !table.title.is_empty()
                    {
                        table.title = lang.t("wealth.custody.title").into();
                    }
                    let keep: Vec<usize> = table
                        .columns
                        .iter()
                        .enumerate()
                        .filter(|(_, c)| {
                            !STRIP_COLS.contains(&c.key)
                                && !(table.id == "holdings_by_wallet" && c.key == "account")
                        })
                        .map(|(i, _)| i)
                        .collect();
                    let new_cols: Vec<Column> = keep
                        .iter()
                        .map(|&i| {
                            let mut c = table.columns[i].clone();
                            if matches!(c.key, "wallet" | "venues") {
                                c.label = custody_col.into();
                            }
                            c
                        })
                        .collect();
                    let redact_cell = |key: &str, cell: &Cell, is_total: bool| -> Cell {
                        // An account can span different custody types. Its name
                        // cannot identify the custodian, even if a wallet has
                        // the same name.
                        if key == "account" && !is_total {
                            Cell::Text(lang.t("privacy.hidden").into())
                        } else if matches!(key, "wallet" | "other_wallet") {
                            match cell {
                                Cell::Text(s) if !s.is_empty() => {
                                    if (is_total && s == total_label)
                                        || s == self_custody
                                        || s == platform
                                    {
                                        cell.clone()
                                    } else {
                                        Cell::Text(label_for(s).into())
                                    }
                                }
                                _ => cell.clone(),
                            }
                        } else if key == "venues" {
                            match cell {
                                Cell::Text(s) if !s.is_empty() => {
                                    let mut mapped = Vec::new();
                                    for part in
                                        s.split(',').map(str::trim).filter(|p| !p.is_empty())
                                    {
                                        let m = label_for(part);
                                        if !mapped.contains(&m) {
                                            mapped.push(m);
                                        }
                                    }
                                    Cell::Text(mapped.join(", "))
                                }
                                _ => cell.clone(),
                            }
                        } else {
                            cell.clone()
                        }
                    };
                    let new_rows: Vec<Vec<Cell>> = table
                        .rows
                        .iter()
                        .map(|row| {
                            keep.iter()
                                .map(|&i| redact_cell(table.columns[i].key, &row[i], false))
                                .collect()
                        })
                        .collect();
                    let new_total = table.total.as_ref().map(|tot| {
                        keep.iter()
                            .map(|&i| redact_cell(table.columns[i].key, &tot[i], true))
                            .collect()
                    });
                    table.columns = new_cols;
                    table.rows = new_rows;
                    table.total = new_total;
                    true
                }
                Block::Facts(facts) => {
                    facts.retain(|f| f.key != "book");
                    for f in facts.iter_mut() {
                        if matches!(f.key, "wallets" | "wallets_used" | "wallet_scope") {
                            let already_redacted = matches!(
                                &f.value,
                                Cell::Text(s)
                                    if s == self_custody
                                        || s == platform
                                        || s == &format!("{self_custody}, {platform}")
                                        || s == &format!("{platform}, {self_custody}")
                            );
                            if !already_redacted {
                                f.value = Cell::Text(scope_custody.clone());
                                f.display = Some(scope_custody.clone());
                            }
                        }
                    }
                    if section.id == "scope" && !facts.iter().any(|f| f.key == "disclosure") {
                        let minimal = lang.t("privacy.minimal_label");
                        facts.push(Fact {
                            display: Some(minimal.into()),
                            ..fact(
                                "disclosure",
                                lang.t("privacy.disclosure"),
                                Cell::Text("minimal".into()),
                            )
                        });
                    }
                    true
                }
                _ => true,
            });
        }
        self.sections.retain(|s| !s.blocks.is_empty());
    }
    /// The country preview notice for the XLSX summary and CSV summary and manifest.
    pub fn preview_notice(&self) -> Option<&'static str> {
        self.lang.preview_notice(&self.country)
    }
    /// The note that the figures are provisional because a source does not
    /// reach the period end (`source_coverage`). The PDF and XLSX show it with
    /// the scope, before any figure; the CSV summary and manifest carry it.
    pub fn coverage_notice(&self) -> Option<&str> {
        let opening = self.lang.t("coverage.provisional").split('{').next()?;
        self.sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Note { text, accent: true } if text.starts_with(opening) => {
                    Some(text.as_str())
                }
                _ => None,
            })
    }
    fn rows(&self) -> usize {
        let blocks = self.sections.iter().flat_map(|s| &s.blocks);
        blocks
            .map(|b| match b {
                Block::Table(t) => t.rows.len(),
                _ => 0,
            })
            .sum()
    }
    /// The note that the report's own period is still running. The PDF and
    /// XLSX show it with the scope; the CSV summary and manifest carry it.
    fn period_notice(&self) -> Option<&str> {
        let year = self.lang.t("at.open_year").split('{').next()?;
        let period = self.lang.t("scope.future_end");
        self.sections
            .iter()
            .flat_map(|s| &s.blocks)
            .find_map(|b| match b {
                Block::Note { text, accent: true } if text == period || text.starts_with(year) => {
                    Some(text.as_str())
                }
                _ => None,
            })
    }
    /// One general note per document, whatever its format. A statement on the
    /// source of funds explains itself.
    fn disclaimer(&self) -> Option<&'static str> {
        (!matches!(
            self.kind,
            "source_funds" | "transaction_confirmation" | "analysis"
        ))
        .then(|| self.lang.t("doc.disclaimer"))
    }
    /// The input version as the footer prints it; unknown is `—`.
    fn version_text(&self) -> String {
        self.input_version
            .map(|v| v.to_string())
            .unwrap_or_else(|| "\u{2014}".into())
    }
}

// ---------------------------------------------------------------- formatting

impl Cell {
    /// PDF text in the report's language. The same rounding rule applies to
    /// every format's display; `Empty` (unknown or not applicable) is `—`.
    pub fn display(&self, lang: Lang) -> String {
        match self {
            Cell::Empty => "\u{2014}".into(),
            Cell::Text(t) => t.clone(),
            Cell::Date(t) if t.len() == 7 => lang.month(t),
            Cell::Date(t) => lang.date(t),
            Cell::Fiat(d) => lang.number(d, 2),
            Cell::Btc(d) => lang.number(d, 8),
            Cell::Fraction { amount, sats } => {
                let places = plain(amount)
                    .split_once('.')
                    .map_or(0, |(_, f)| f.trim_end_matches('0').len() as u32);
                lang.number(amount, places.max(if *sats { 0 } else { 8 }))
            }
            Cell::Msat(n) => n
                .to_string()
                .parse::<i128>()
                .map(|v| lang.integer(v))
                .unwrap_or_else(|_| n.to_string()),
            Cell::Count(n) => lang.integer((*n).into()),
            Cell::Percent(d) => lang.percent(d),
            Cell::Formula { cached, .. } => cached.display(lang),
        }
    }
    /// A zero amount; sparse columns show it as `–`.
    fn is_zero(&self) -> bool {
        match self {
            Cell::Fiat(d) | Cell::Btc(d) | Cell::Fraction { amount: d, .. } | Cell::Percent(d) => {
                d.is_zero()
            }
            Cell::Count(n) => *n == 0,
            Cell::Msat(n) => n.to_string() == "0",
            Cell::Formula { cached, .. } => cached.is_zero(),
            _ => false,
        }
    }
    /// CSV text: exact, plain, machine-readable.
    pub fn csv(&self) -> String {
        match self {
            Cell::Empty => String::new(),
            Cell::Text(t) | Cell::Date(t) => t.clone(),
            Cell::Fiat(d) | Cell::Percent(d) => plain(d),
            Cell::Btc(d)
            | Cell::Fraction {
                amount: d,
                sats: false,
            } => btc_text(d),
            Cell::Fraction {
                amount: d,
                sats: true,
            } => plain(d),
            Cell::Msat(n) => n.to_string(),
            Cell::Count(n) => n.to_string(),
            Cell::Formula { cached, .. } => cached.csv(),
        }
    }
}

/// Whether a book's pool scope identifies lots per wallet, so its wallet
/// cost basis is the basis of the lots each wallet holds: `wallet`, and
/// `global_then_wallet` (the United States' pool, per wallet from 2025).
pub(crate) fn per_wallet_scope(scope: &str) -> bool {
    matches!(scope, "wallet" | "global_then_wallet")
}

/// Whether the stored `tax_country` (compared exactly) follows Austria's
/// rules: its country layer (E 1kv Kennzahlen, regimes, review gate).
pub(crate) fn austrian_rules(country: &str) -> bool {
    kassiber_tax_countries::lookup(country)
        .is_some_and(|entry| entry.rules == kassiber_tax_countries::Rules::Austria)
}

/// A decimal without exponent or grouping.
pub fn plain(d: &Decimal) -> String {
    d.to_fixed_string().unwrap_or_else(|_| d.to_canonical())
}

/// A BTC amount as CSV text: eight decimal places (`0.05000000`), more only
/// for the sub-satoshi digits an exact amount carries (`0.00000000001` is one
/// msat); the value is never rounded.
pub fn btc_text(d: &Decimal) -> String {
    let text = plain(d);
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = fraction.trim_end_matches('0');
    format!("{whole}.{fraction:0<8}")
}

/// The exact decimal behind a Python float (its shortest `repr`).
pub fn from_float(v: &Value) -> Decimal {
    let text = match v {
        Value::Float(f) => kassiber_pyjson::float_repr(*f),
        Value::Int(n) => n.to_string(),
        Value::Null => return Decimal::zero(),
        other => py_str(other),
    };
    text.parse().unwrap_or_else(|_| Decimal::zero())
}

/// Integer msat of an exact BTC amount, when it is whole.
pub fn msat_of(btc: &Decimal) -> Cell {
    let scaled = btc
        .mul(&Decimal::from(100_000_000_000_i64), &DECIMAL)
        .ok()
        .and_then(|d| {
            d.to_fixed_places(0, Rounding::HalfEven)
                .ok()
                .map(|t| (d, t))
        });
    match scaled {
        Some((exact, text))
            if exact == text.parse::<Decimal>().unwrap_or_else(|_| Decimal::zero()) =>
        {
            kassiber_pytext::parse_int(&text)
                .map(Cell::Msat)
                .unwrap_or(Cell::Empty)
        }
        _ => Cell::Empty,
    }
}

// ----------------------------------------------------------------- charts

/// A chart axis on round values: its bounds and labelled ticks.
pub struct Axis {
    pub low: f64,
    pub high: f64,
    pub ticks: Vec<(f64, String)>,
}

impl Axis {
    /// The axis over `values` and zero, about `target` steps of 1, 2, 2.5
    /// or 5 times a power of ten. `compact` writes thousands and millions
    /// short (`20k`, `1.5M`; `20 Tsd.`, `1,5 Mio.`).
    pub fn new(values: &[f64], target: usize, lang: Lang, compact: bool) -> Axis {
        let finite = values.iter().copied().filter(|v| v.is_finite());
        let low = finite.clone().fold(0.0, f64::min);
        let high = finite.fold(0.0, f64::max);
        let span = if high > low { high - low } else { 1.0 };
        let raw = span / target.max(1) as f64;
        let magnitude = 10f64.powf(raw.log10().floor());
        let step = [1.0, 2.0, 2.5, 5.0, 10.0]
            .into_iter()
            .map(|m| m * magnitude)
            .find(|s| *s >= raw * (1.0 - 1e-9))
            .unwrap_or(10.0 * magnitude);
        // The tolerance keeps a bound that is already a whole step from
        // gaining an empty step.
        let first = (low / step + 1e-9).floor() as i64;
        let last = ((if high > low { high } else { low + 1.0 }) / step - 1e-9).ceil() as i64;
        let (axis_low, axis_high) = (first as f64 * step, last as f64 * step);
        let biggest = axis_low.abs().max(axis_high.abs());
        let (scale, unit) = match (compact, lang) {
            (true, _) if biggest >= 1e6 => (
                1e6,
                match lang {
                    _ if lang.german() => "\u{a0}Mio.",
                    Lang::Es => "\u{a0}mill.",
                    _ => "M",
                },
            ),
            (true, _) if biggest >= 1e3 => (
                1e3,
                match lang {
                    _ if lang.german() => "\u{a0}Tsd.",
                    Lang::Es => "\u{a0}mil",
                    _ => "k",
                },
            ),
            _ => (1.0, ""),
        };
        let places = (0..4u32)
            .find(|p| {
                let shifted = step / scale * 10f64.powi(*p as i32);
                (shifted - shifted.round()).abs() < 1e-6
            })
            .unwrap_or(4);
        let ticks = (first..=last)
            .map(|i| {
                let v = i as f64 * step;
                let text = format!("{:.*}", places as usize, v / scale);
                let d: Decimal = text.parse().unwrap_or_else(|_| Decimal::zero());
                let label = if d.is_zero() {
                    "0".to_owned()
                } else {
                    format!("{}{unit}", lang.number(&d, places))
                };
                ((v - axis_low) / (axis_high - axis_low), label)
            })
            .collect();
        Axis {
            low: axis_low,
            high: axis_high,
            ticks,
        }
    }
    /// A value's position on the axis, 0..1.
    pub fn at(&self, v: f64) -> f64 {
        (v - self.low) / (self.high - self.low)
    }
}

/// A `&'static str` for a key read from data (sheet metadata, statuses).
/// The keys are a small fixed set, so interning them is bounded.
fn intern(key: String) -> &'static str {
    static KEYS: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    let mut keys = KEYS.lock().unwrap();
    if let Some(found) = keys.iter().find(|k| **k == key) {
        return found;
    }
    let interned: &'static str = Box::leak(key.into_boxed_str());
    keys.push(interned);
    interned
}

// --------------------------------------------------------------- builders
//
// Shared by every report builder: cells from model values (`None` is
// `Empty`, never zero), columns, facts and the balance chart.

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    artifact_csv::list(value(v, key))
}
fn fiat(v: &Value, key: &str) -> Cell {
    match value(v, key) {
        Value::Null => Cell::Empty,
        raw => Cell::Fiat(from_float(raw)),
    }
}
fn btc(v: &Value, key: &str) -> Cell {
    match value(v, key) {
        Value::Null => Cell::Empty,
        raw => Cell::Btc(from_float(raw)),
    }
}
fn exact_fiat(row: &Value, key: &str) -> Cell {
    match value(row, key) {
        Value::Str(raw) => raw
            .as_str()
            .and_then(|raw| raw.parse::<Decimal>().ok())
            .map(Cell::Fiat)
            .unwrap_or(Cell::Empty),
        _ => Cell::Empty,
    }
}
fn exact_btc(row: &Value, key: &str) -> Cell {
    match exact_fiat(row, key) {
        Cell::Fiat(d) => Cell::Btc(d),
        other => other,
    }
}
fn exact_quantity(row: &Value) -> Cell {
    exact_btc(row, "quantity")
}
fn plain_table(
    id: &'static str,
    title: String,
    columns: Vec<Column>,
    rows: Vec<Vec<Cell>>,
) -> Block {
    Block::Table(Table {
        id,
        title,
        columns,
        rows,
        total: None,
        note: String::new(),
    })
}
fn accent_note(text: impl Into<String>, accent: bool) -> Block {
    Block::Note {
        text: text.into(),
        accent,
    }
}
fn msat(cell: &Cell) -> Cell {
    match cell {
        Cell::Btc(d) => msat_of(d),
        _ => Cell::Empty,
    }
}
/// In the per-asset tables the companion integer column is Bitcoin only.
/// Amounts of other assets keep the digits below a satoshi.
fn asset_pair(row: &Value, cell: Cell) -> [Cell; 2] {
    if kassiber_store::assets::is_bitcoin(&text(row, "asset")) {
        let units = msat(&cell);
        [cell, units]
    } else if let Cell::Btc(amount) = cell {
        [
            Cell::Fraction {
                amount,
                sats: false,
            },
            Cell::Empty,
        ]
    } else {
        [cell, Cell::Empty]
    }
}
fn txt(v: &Value, key: &str) -> Cell {
    match value(v, key) {
        Value::Null => Cell::Empty,
        raw => Cell::Text(py_str(raw)),
    }
}
fn day(v: &Value, key: &str) -> Cell {
    match value(v, key) {
        Value::Null => Cell::Empty,
        raw => Cell::Date(py_str(raw).chars().take(10).collect()),
    }
}
fn count(v: &Value, key: &str) -> Cell {
    match value(v, key) {
        Value::Int(n) => Cell::Count(i64::try_from(n.clone()).unwrap_or(0)),
        _ => Cell::Empty,
    }
}
fn col(key: &'static str, label: impl Into<String>, kind: Kind, width: f64) -> Column {
    Column::new(key, label, kind, width)
}
/// Say that figures are provisional where the reader meets them first. The
/// sources table stays with the open issues.
fn open_with_coverage(sections: &mut [Section]) {
    let Some(at) = sections.iter().position(|s| s.id == "issues") else {
        return;
    };
    let blocks = &mut sections[at].blocks;
    let Some(table) = blocks
        .iter()
        .position(|b| matches!(b, Block::Table(t) if t.id == "source_coverage"))
    else {
        return;
    };
    let note = blocks.remove(table - 1);
    if let Some(scope) = sections.iter_mut().find(|s| s.id == "scope") {
        scope.blocks.push(note);
    }
}

/// Sources that do not reach the report period's end (Rust only;
/// docs/reference/desktop.md#sources-live-sync-and-file-snapshots): a note
/// that the figures are provisional and a table of the sources and what
/// brings each current. Nothing when every source is current, so reports
/// of covered books are unchanged. The export still proceeds.
fn source_coverage(lang: Lang, model: &Value) -> Vec<Block> {
    let coverage = value(model, "source_coverage");
    let sources = list(coverage, "sources");
    if sources.is_empty() {
        return vec![];
    }
    let named = |prefix: &str, row: &Value, key: &str| {
        let raw = text(row, key);
        lang.get(&format!("{prefix}.{raw}"))
            .map(str::to_owned)
            .unwrap_or(raw)
    };
    vec![
        Block::Note {
            text: lang.tf(
                "coverage.provisional",
                &[
                    ("count", &lang.integer(sources.len() as i128)),
                    ("date", &lang.date(&text(coverage, "period_end"))),
                ],
            ),
            accent: true,
        },
        Block::Table(Table {
            id: "source_coverage",
            title: lang.t("coverage.title").into(),
            columns: vec![
                col("wallet", lang.t("col.wallet"), Kind::Text, 2.0),
                col("state", lang.t("coverage.col.state"), Kind::Text, 1.4),
                col(
                    "covered_through",
                    lang.t("coverage.col.covered_through"),
                    Kind::Date,
                    1.2,
                ),
                col("action", lang.t("coverage.col.action"), Kind::Text, 2.2),
            ],
            rows: sources
                .iter()
                .map(|row| {
                    vec![
                        txt(row, "wallet"),
                        Cell::Text(named("coverage.state", row, "freshness_state")),
                        match text(row, "covered_through") {
                            day if day.is_empty() => Cell::Empty,
                            day => Cell::Date(day),
                        },
                        Cell::Text(named("coverage.action", row, "action")),
                    ]
                })
                .collect(),
            total: None,
            note: String::new(),
        }),
    ]
}

fn fact(key: &'static str, label: &str, value: Cell) -> Fact {
    Fact {
        key,
        label: label.into(),
        value,
        display: None,
        accent: false,
    }
}
fn method_name(lang: Lang, algorithm: &str) -> String {
    lang.get(&format!("method.{algorithm}"))
        .map(str::to_owned)
        .unwrap_or_else(|| algorithm.to_owned())
}
fn status_name(lang: Lang, status: &str) -> String {
    lang.get(&format!("status.{status}"))
        .map(str::to_owned)
        .unwrap_or_else(|| status.replace('_', " "))
}

/// At most about eight month labels; the last month is always labelled and
/// replaces a regular label too close to it.
fn month_labels(lang: Lang, months: &[String]) -> Vec<(f64, String)> {
    let total = months.len();
    let step = total.div_ceil(8).max(1);
    months
        .iter()
        .enumerate()
        .filter(|(i, _)| (i % step == 0 && *i + step < total) || *i + 1 == total)
        .map(|(i, m)| ((i as f64 + 0.5) / total as f64, lang.month_short(m)))
        .collect()
}
fn float(row: &Value, key: &str) -> f64 {
    from_float(value(row, key))
        .to_canonical()
        .parse()
        .unwrap_or(0.0)
}

/// Market value (solid, red), cost basis (dashed) and, when the quantity is
/// one asset's, the quantity on a second axis, by month.
fn balance_chart(
    lang: Lang,
    title: &str,
    months: &[String],
    market: &[f64],
    basis: &[f64],
    quantity: Option<&[f64]>,
    currency: &str,
) -> Chart {
    let axis = Axis::new(&[market, basis].concat(), 4, lang, true);
    let total = months.len();
    let x = |i: usize| (i as f64 + 0.5) / total as f64;
    let line = |values: &[f64], axis: &Axis| {
        values
            .iter()
            .enumerate()
            .map(|(i, v)| (x(i), axis.at(*v)))
            .collect()
    };
    let fiat = [("fiat", currency)];
    let mut series = Vec::new();
    let mut legend = vec![
        Legend {
            label: lang.tf("legend.market_value", &fiat),
            mark: "line",
            tone: "accent",
        },
        Legend {
            label: lang.tf("legend.cost_basis", &fiat),
            mark: "dashed",
            tone: "ink",
        },
    ];
    let mut y2_labels = Vec::new();
    if let Some(quantity) = quantity {
        let qaxis = Axis::new(quantity, 4, lang, false);
        series.push(Series::Line {
            points: line(quantity, &qaxis),
            weight: 0.6,
            dashed: false,
            tone: "muted",
        });
        legend.push(Legend {
            label: lang.t("legend.quantity").into(),
            mark: "thin",
            tone: "muted",
        });
        y2_labels = qaxis.ticks;
    }
    series.push(Series::Line {
        points: line(basis, &axis),
        weight: 0.8,
        dashed: true,
        tone: "ink",
    });
    series.push(Series::Line {
        points: line(market, &axis),
        weight: 1.4,
        dashed: false,
        tone: "accent",
    });
    Chart {
        title: title.into(),
        height: 120.0,
        x_labels: month_labels(lang, months),
        series,
        legend,
        y_labels: axis.ticks,
        y2_labels,
    }
}

// ------------------------------------------------------------------- PDF

fn s(text: impl Into<String>) -> Value {
    kassiber_envelope::s(text.into())
}
fn n(v: f64) -> Value {
    Value::Float(v)
}
fn obj<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    Value::Dict(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

// Count identical coverage rows and empty wallets only after redaction.
// Do not merge nonzero holdings or alter the machine-readable tables.
fn paper_rows(table: &Table, lang: Lang, private: bool) -> Vec<Value> {
    let count_sources = private && table.id == "source_coverage";
    let count_empty = private && matches!(table.id, "holdings_period_end" | "holdings_now");
    if !count_sources && !count_empty {
        return table
            .rows
            .iter()
            .map(|row| Value::List(table.display_row(row, lang).into_iter().map(s).collect()))
            .collect();
    }
    let mut groups = std::collections::BTreeMap::new();
    let mut rows: Vec<(Vec<String>, usize)> = Vec::new();
    for row in &table.rows {
        let displayed = table.display_row(row, lang);
        if count_sources
            || (count_empty
                && row
                    .iter()
                    .skip(1)
                    .all(|c| c.is_zero() || matches!(c, Cell::Text(text) if text.is_empty())))
        {
            let index = *groups.entry(displayed.clone()).or_insert(rows.len());
            if let Some((_, count)) = rows.get_mut(index) {
                *count += 1;
                continue;
            }
        }
        rows.push((displayed, 1));
    }
    rows.into_iter()
        .map(|(mut cells, count)| {
            if count > 1 {
                cells[0].push_str(&format!(" × {count}"));
            }
            Value::List(cells.into_iter().map(s).collect())
        })
        .collect()
}

fn pdf_block(block: &Block, doc: &Document) -> Value {
    let lang = doc.lang;
    match block {
        // One typeface per key/value block: values are DM Sans throughout.
        Block::Facts(rows) => obj([
            ("t", s("facts")),
            (
                "rows",
                Value::List(
                    rows.iter()
                        .map(|f| {
                            obj([
                                ("label", s(f.label.as_str())),
                                (
                                    "value",
                                    s(f.display.clone().unwrap_or_else(|| f.value.display(lang))),
                                ),
                                (
                                    "tone",
                                    s(if f.accent {
                                        "accent"
                                    } else if matches!(f.key, "purchase_total" | "wallet_debit") {
                                        "total"
                                    } else {
                                        "ink"
                                    }),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]),
        Block::Kpis(items) => obj([
            ("t", s("kpis")),
            (
                "items",
                Value::List(
                    items
                        .iter()
                        .map(|k| {
                            let headline = (doc.kind == "austrian_e1kv")
                                .then(|| austrian::pdf_headline(k, lang))
                                .flatten();
                            let (label, amount, detail) = headline.unwrap_or_else(|| {
                                (k.label.as_str(), k.value.display(lang), k.detail.clone())
                            });
                            obj([
                                ("label", s(label)),
                                ("value", s(amount)),
                                ("detail", s(detail)),
                                ("tone", s(if k.accent { "accent" } else { "ink" })),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]),
        Block::Table(t) => {
            let shown = t.shown();
            let row = |cells: &Vec<Cell>| {
                Value::List(t.display_row(cells, lang).into_iter().map(s).collect())
            };
            obj([
                ("t", s("table")),
                ("id", s(t.id)),
                ("title", s(t.title.as_str())),
                (
                    "columns",
                    Value::List(
                        shown
                            .iter()
                            .map(|i| {
                                let c = &t.columns[*i];
                                obj([
                                    ("key", s(c.key)),
                                    ("label", s(c.label.as_str())),
                                    ("align", s(if c.kind.right() { "right" } else { "left" })),
                                    ("mono", Value::Bool(c.kind.mono())),
                                    ("width", n(c.width)),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("rows", Value::List(paper_rows(t, lang, doc.privacy_mode))),
                ("total", t.total.as_ref().map(row).unwrap_or(Value::Null)),
                ("note", s(t.note.as_str())),
            ])
        }
        Block::Chart(c) => {
            let ticks = |v: &Vec<(f64, String)>| {
                Value::List(
                    v.iter()
                        .map(|(at, t)| obj([("pos", n(*at)), ("text", s(t.as_str()))]))
                        .collect(),
                )
            };
            obj([
                ("t", s("chart")),
                ("title", s(c.title.as_str())),
                ("height", n(c.height)),
                ("y_labels", ticks(&c.y_labels)),
                ("y2_labels", ticks(&c.y2_labels)),
                ("x_labels", ticks(&c.x_labels)),
                (
                    "series",
                    Value::List(
                        c.series
                            .iter()
                            .map(|series| match series {
                                Series::Line {
                                    points,
                                    weight,
                                    dashed,
                                    tone,
                                } => obj([
                                    ("kind", s("line")),
                                    (
                                        "points",
                                        Value::List(
                                            points
                                                .iter()
                                                .map(|(x, y)| Value::List(vec![n(*x), n(*y)]))
                                                .collect(),
                                        ),
                                    ),
                                    ("weight", n(*weight)),
                                    ("dashed", Value::Bool(*dashed)),
                                    ("tone", s(*tone)),
                                ]),
                                Series::Bars { bars, hollow, tone } => obj([
                                    ("kind", s("bars")),
                                    (
                                        "bars",
                                        Value::List(
                                            bars.iter()
                                                .map(|(a, b, c, d)| {
                                                    Value::List(vec![n(*a), n(*b), n(*c), n(*d)])
                                                })
                                                .collect(),
                                        ),
                                    ),
                                    ("hollow", Value::Bool(*hollow)),
                                    ("tone", s(*tone)),
                                ]),
                            })
                            .collect(),
                    ),
                ),
                (
                    "legend",
                    Value::List(
                        c.legend
                            .iter()
                            .map(|l| {
                                obj([
                                    ("label", s(l.label.as_str())),
                                    ("mark", s(l.mark)),
                                    ("tone", s(l.tone)),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        }
        Block::Sankey(map) => map.data(),
        Block::Flow(flow) => flow.data(),
        Block::Line(line) => line.data(),
        Block::Note { text, accent } => obj([
            ("t", s("note")),
            ("text", s(text.as_str())),
            ("tone", s(if *accent { "accent" } else { "muted" })),
        ]),
    }
}

/// Reports above this many table rows run past a handful of pages.
const INDEX_FROM_ROWS: usize = 120;

fn pdf_data(doc: &Document, stamp: kassiber_pdf::engine::Stamp) -> Value {
    let lang = doc.lang;
    // The tax profile selects the language, but is not part of a holder's disclosure.
    let mut keywords = vec![s("kassiber"), s(doc.kind)];
    let statement = matches!(doc.kind, "source_funds" | "transaction_confirmation");
    if !statement {
        keywords.push(s(doc.country.as_str()));
    }
    let mut meta = obj([
        ("title", s(doc.title.as_str())),
        ("kicker", s(doc.kicker.as_str())),
        (
            "running_title",
            s(if statement {
                doc.title.clone()
            } else {
                format!("Kassiber  ·  {}", doc.title)
            }),
        ),
        ("book", s(doc.book.as_str())),
        ("period", s(doc.period.as_str())),
        (
            "footer",
            s({
                let generated = lang.tf(
                    "doc.generated",
                    &[("at", &lang.date_time(&doc.generated_at))],
                );
                // A report without a journal version names none.
                match doc.input_version {
                    Some(v) => format!(
                        "{generated}  ·  {}",
                        lang.tf("doc.input_version", &[("version", &v.to_string())])
                    ),
                    None => generated,
                }
            }),
        ),
        ("page_format", s(lang.t("doc.page"))),
        // A few pages need no table of contents.
        (
            "index",
            Value::Bool(!statement && doc.rows() > INDEX_FROM_ROWS),
        ),
        ("lang", s(lang.code())),
        ("keywords", Value::List(keywords)),
        (
            "date",
            Value::List(
                [
                    i64::from(stamp.year),
                    stamp.month.into(),
                    stamp.day.into(),
                    stamp.hour.into(),
                    stamp.minute.into(),
                    stamp.second.into(),
                ]
                .into_iter()
                .map(|v| Value::Int(v.into()))
                .collect(),
            ),
        ),
    ]);
    stamp_build(&mut meta);
    if statement {
        kassiber_envelope::set(
            &mut meta,
            "software_credit",
            s(lang.t("sof.software_credit")),
        );
        if doc.privacy_mode || doc.kind == "transaction_confirmation" {
            kassiber_envelope::set(&mut meta, "compact_statement", Value::Bool(true));
        }
    }
    if let Some(disclaimer) = doc.disclaimer() {
        kassiber_envelope::set(&mut meta, "disclaimer", s(disclaimer));
    }
    if let Some(watermark) = &doc.watermark {
        kassiber_envelope::set(&mut meta, "watermark", s(watermark.as_str()));
    }
    obj([
        ("meta", meta),
        (
            "sections",
            Value::List(
                doc.sections
                    .iter()
                    .map(|section| {
                        obj([
                            ("id", s(section.id)),
                            ("title", s(section.title.as_str())),
                            ("lead", s(section.lead.as_str())),
                            ("page_break", Value::Bool(section.page_break)),
                            ("landscape", Value::Bool(section.landscape)),
                            (
                                "blocks",
                                Value::List(
                                    section.blocks.iter().map(|b| pdf_block(b, doc)).collect(),
                                ),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// The PDF and its page count.
pub fn pdf(doc: &Document) -> Result<(Vec<u8>, usize)> {
    let rendered = rendered_pdf(doc)?;
    Ok((rendered.bytes, rendered.pages.len()))
}

/// The rendered PDF with its page geometry and any text past a page edge.
pub fn rendered_pdf(doc: &Document) -> Result<kassiber_pdf::engine::Rendered> {
    kassiber_pdf::engine::render(print_document(doc)?)
        .map_err(|e| AppError::new("internal_error", format!("PDF rendering failed: {e}")))
}

fn print_document(doc: &Document) -> Result<kassiber_pdf::engine::Document<'static>> {
    let stamp = kassiber_pdf::engine::Stamp::parse(&doc.generated_at)
        .ok_or_else(|| AppError::new("internal_error", "invalid report timestamp"))?;
    Ok(kassiber_pdf::engine::Document {
        template: kassiber_pdf::engine::REPORT,
        data: pdf_data(doc, stamp),
        files: if matches!(doc.kind, "source_funds" | "transaction_confirmation") {
            source_funds::artwork()
        } else {
            Vec::new()
        },
        created: stamp,
    })
}

/// The estimate can be incomplete even after strict export admission.
pub(super) fn exit_pdf_draft(report: &Value) -> bool {
    missing_rates(report) || int(value(report, "status"), "quarantines") > 0
}

pub(super) fn missing_rates(report: &Value) -> bool {
    truthy(value(report, "missingFmvAssets"))
        || truthy(value(value(report, "status"), "missingFmvAssets"))
}

pub(super) fn preview(doc: &Document, page: usize, model: &Value) -> Result<Value> {
    let missing_rates = missing_rates(value(model, "report"));
    // A provisional report can still be exported without a draft watermark.
    let period_open = match doc.kind {
        "summary" => summary::period_still_open(value(model, "summary")),
        "austrian_e1kv" => austrian::year_still_open(model),
        _ => false,
    };
    let incomplete = doc.coverage_notice().is_some();
    let input = check_page::preview_document(doc)?;
    let (count, sheets) = kassiber_pdf::engine::preview(input, page).map_err(|_| {
        AppError::new(
            "report_preview_failed",
            "Could not render the selected report",
        )
    })?;
    Ok(dict([
        ("pages", Value::Int(count.into())),
        ("language", s(doc.lang.code())),
        ("draft", Value::Bool(doc.watermark.is_some())),
        ("provisional", Value::Bool(incomplete || period_open)),
        ("period_open", Value::Bool(period_open)),
        ("incomplete_coverage", Value::Bool(incomplete)),
        ("missing_rates", Value::Bool(missing_rates)),
        (
            "sheets",
            Value::List(
                sheets
                    .into_iter()
                    .map(|(n, svg)| dict([("page", Value::Int(n.into())), ("svg", s(svg))]))
                    .collect(),
            ),
        ),
    ]))
}

// ------------------------------------------------------------------ XLSX

use kassiber_pdf::palette;
use kassiber_xlsx::{Cell as XCell, Operation, Sheet, Style};

pub(crate) fn render_workbook(doc: &kassiber_xlsx::Document) -> Result<Vec<u8>> {
    kassiber_xlsx::render_report(doc, palette::ORANGE, build_version(), build_commit())
        .map_err(|e| AppError::new("internal_error", e.to_string()))
}

fn styles(lang: Lang, with_fractions: bool) -> Vec<Style> {
    let (date, month) = match lang {
        Lang::En => ("yyyy-mm-dd", "yyyy-mm"),
        Lang::De | Lang::DeDe | Lang::DeCh => ("dd.mm.yyyy", "mm.yyyy"),
        Lang::Es => ("dd/mm/yyyy", "mm/yyyy"),
        Lang::Ja => ("yyyy/mm/dd", "yyyy/mm"),
    };
    let make = |format: Option<&str>, bold: bool, bottom: bool, color: Option<&str>| Style {
        bold,
        font_color: color.map(str::to_owned),
        num_format: format.map(str::to_owned),
        bottom: u8::from(bottom),
        valign: Some("vcenter".into()),
        font_size: Some(10.),
        text_wrap: format.is_none(),
        ..Default::default()
    };
    let mut formats = vec![
        make(None, false, false, None),
        make(None, true, false, Some(palette::PRINT_INK)),
        make(None, true, false, Some(palette::PRINT_INK)),
        make(Some("#,##0.00"), false, false, None),
        make(Some("#,##0.00000000"), false, false, None),
        make(Some("#,##0"), false, false, None),
        make(Some("0.0\"%\""), false, false, None),
        make(Some(date), false, false, None),
        make(None, false, false, Some(palette::PRINT_MUTED)),
        make(Some("#,##0.00"), true, false, Some(palette::PRINT_INK)),
        make(
            Some("#,##0.00000000"),
            true,
            false,
            Some(palette::PRINT_INK),
        ),
        make(Some(month), false, false, None),
        make(None, true, false, Some(palette::PRINT_INK)),
    ];
    if with_fractions {
        formats.push(make(Some("#,##0.00000000###"), false, false, None));
        formats.push(make(Some("#,##0.###"), false, false, None));
    }
    formats[TITLE].font_size = Some(17.);
    formats[HEADER].bg_color = Some(palette::PRINT_HEADER.into());
    for i in [FIAT_TOTAL, BTC_TOTAL, TEXT_TOTAL] {
        formats[i].bg_color = Some(palette::PRINT_TOTAL.into());
    }
    formats
}
const TEXT: usize = 0;
const HEADER: usize = 1;
const TITLE: usize = 2;
const FIAT: usize = 3;
const BTC: usize = 4;
const COUNT: usize = 5;
const PERCENT: usize = 6;
const DATE: usize = 7;
const MUTED: usize = 8;
const FIAT_TOTAL: usize = 9;
const BTC_TOTAL: usize = 10;
const MONTH: usize = 11;
const TEXT_TOTAL: usize = 12;
const FRACTION_BTC: usize = 13;
const FRACTION_SATS: usize = 14;

fn number(d: &Decimal) -> f64 {
    d.to_canonical().parse().unwrap_or(0.0)
}

/// Days since 1899-12-30 for an ISO date or month.
fn excel_date(text: &str) -> Option<f64> {
    let iso = if text.len() == 7 {
        format!("{text}-01")
    } else {
        text.get(..10)?.to_owned()
    };
    let day = kassiber_rates::time::parse(&iso)?;
    let base = kassiber_rates::time::parse("1899-12-30")?;
    Some(((day - base) / 86_400_000_000) as f64)
}

/// `A1` notation of a zero-based column and row.
fn address(col: usize, row: usize) -> String {
    let mut index = col + 1;
    let mut name = String::new();
    while index > 0 {
        name.insert(0, (b'A' + ((index - 1) % 26) as u8) as char);
        index = (index - 1) / 26;
    }
    format!("{name}{}", row + 1)
}

fn xlsx_cell(cell: &Cell, total: bool) -> (XCell, usize) {
    match cell {
        Cell::Empty => (XCell::Blank, if total { TEXT_TOTAL } else { TEXT }),
        Cell::Text(t) => (
            XCell::String(t.clone()),
            if total { TEXT_TOTAL } else { TEXT },
        ),
        Cell::Date(t) => match excel_date(t) {
            Some(serial) => (
                XCell::Number(serial),
                if t.len() == 7 { MONTH } else { DATE },
            ),
            None => (XCell::String(t.clone()), TEXT),
        },
        Cell::Fiat(d) => (
            XCell::Number(number(d)),
            if total { FIAT_TOTAL } else { FIAT },
        ),
        Cell::Btc(d) => (
            XCell::Number(number(d)),
            if total { BTC_TOTAL } else { BTC },
        ),
        Cell::Fraction { amount, sats } => (
            XCell::Number(number(amount)),
            if *sats { FRACTION_SATS } else { FRACTION_BTC },
        ),
        // Above 2^53 a double cannot hold the integer; keep the exact text.
        Cell::Msat(v) => match i64::try_from(v.clone()) {
            Ok(i) if i.unsigned_abs() < (1 << 53) => (XCell::Number(i as f64), COUNT),
            _ => (XCell::String(v.to_string()), TEXT),
        },
        Cell::Count(i) => (XCell::Number(*i as f64), COUNT),
        Cell::Percent(d) => (XCell::Number(number(d)), PERCENT),
        // Formulas are written with their sheet context in `table_sheet`.
        Cell::Formula { cached, .. } => xlsx_cell(cached, total),
    }
}

fn width(kind: Kind) -> f64 {
    match kind {
        Kind::Text => 22.0,
        Kind::Code => 18.0,
        Kind::Date => 12.0,
        Kind::Fiat => 15.0,
        Kind::Btc => 15.0,
        Kind::Msat => 23.0,
        Kind::Count => 10.0,
        Kind::Percent => 9.0,
    }
}

fn sheet_name(id: &str) -> String {
    id.chars().take(31).collect()
}

const LABEL_WIDTH: f64 = 44.;
const VALUE_WIDTH: f64 = 56.;

// Excel sizes columns in digits of the default font. Allow two for a
// full-width glyph and reserve space for word boundaries when wrapping.
fn text_width(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '、'..='ヿ' | '一'..='鿿' | '！'..='～' => 2,
            _ => 1,
        })
        .sum()
}

fn text_height(text: &str, width: f64) -> f64 {
    let capacity = (width * 0.85) as usize;
    let lines: usize = text
        .split('\n')
        .map(|line| text_width(line).div_ceil(capacity.max(1)).max(1))
        .sum();
    (5. + 14. * lines as f64).min(409.)
}

fn cell_height(value: &XCell, width: f64) -> f64 {
    match value {
        XCell::String(text) => text_height(text, width),
        _ => 19.,
    }
}

fn summary_band(ops: &mut Vec<Operation>, row: u32, text: String, style: usize) {
    // Merged ranges cannot rely on AutoFit in Excel.
    let width = LABEL_WIDTH + VALUE_WIDTH;
    let height = if style == TITLE {
        text_height(&text, width / 2.) * 1.8
    } else {
        text_height(&text, width).max(24.)
    };
    ops.push(Operation::Row {
        row,
        height: height.min(409.),
    });
    ops.push(Operation::Merge {
        first_row: row,
        last_row: row,
        first_col: 0,
        last_col: 1,
        text,
        style,
    });
}

/// The workbook: a Summary sheet of facts, then one sheet per table.
pub fn xlsx(doc: &Document) -> Result<Vec<u8>> {
    render_workbook(&xlsx_document(doc))
}

/// The workbook before rendering, for exports that append sheets of their
/// own (the full report's verification appendix).
pub fn xlsx_document(doc: &Document) -> kassiber_xlsx::Document {
    let mut summary = vec![
        Operation::Column {
            first: 0,
            last: 0,
            width: LABEL_WIDTH,
        },
        Operation::Column {
            first: 1,
            last: 1,
            width: VALUE_WIDTH,
        },
    ];
    summary_band(&mut summary, 0, doc.title.clone(), TITLE);
    summary_band(
        &mut summary,
        1,
        format!("{}  ·  {}", doc.book, doc.period),
        MUTED,
    );
    let mut row = 2u32;
    if let Some(notice) = doc.preview_notice() {
        summary_band(&mut summary, row, notice.into(), MUTED);
        row += 1;
    }
    if doc.watermark.is_some() {
        summary_band(
            &mut summary,
            row,
            doc.lang.t("draft.notice").into(),
            TEXT_TOTAL,
        );
        row += 1;
    }
    if let Some(disclaimer) = doc.disclaimer() {
        summary_band(&mut summary, row, disclaimer.into(), MUTED);
        row += 1;
    }
    row = (row + 1).max(3);
    enum SummaryRow<'a> {
        Pair(&'a str, &'a Cell, Option<&'a str>),
        Note(&'a str),
    }
    let mut sheets = Vec::new();
    for section in &doc.sections {
        let mut facts = Vec::new();
        for block in &section.blocks {
            match block {
                Block::Facts(rows) => facts.extend(
                    rows.iter()
                        .map(|f| SummaryRow::Pair(&f.label, &f.value, f.display.as_deref())),
                ),
                Block::Kpis(items) => facts.extend(
                    items
                        .iter()
                        .map(|k| SummaryRow::Pair(&k.label, &k.value, None)),
                ),
                Block::Table(table) => sheets.push(table_sheet(table)),
                Block::Note { text, .. } => facts.push(SummaryRow::Note(text)),
                Block::Chart(_) | Block::Sankey(_) | Block::Flow(_) | Block::Line(_) => (),
            }
        }
        if facts.is_empty() {
            continue;
        }
        summary_band(&mut summary, row, section.title.clone(), HEADER);
        row += 1;
        for fact in facts {
            let (label, value, display) = match fact {
                SummaryRow::Note(text) => {
                    summary_band(&mut summary, row, text.into(), TEXT);
                    row += 1;
                    continue;
                }
                SummaryRow::Pair(label, value, display) => (label, value, display),
            };
            let label_height = text_height(label, LABEL_WIDTH + 6.);
            summary.push(Operation::Cell {
                row,
                col: 0,
                value: XCell::String(label.into()),
                style: MUTED,
            });
            let (cell, style) = match display {
                Some(text) => (XCell::String(text.into()), TEXT),
                None => xlsx_cell(value, false),
            };
            let height = label_height.max(cell_height(&cell, VALUE_WIDTH));
            summary.push(Operation::Row { row, height });
            summary.push(Operation::Cell {
                row,
                col: 1,
                value: cell,
                style,
            });
            row += 1;
        }
        row += 1;
    }
    // The formats for longer amounts exist only where a table needs them.
    let long_amounts = doc
        .sections
        .iter()
        .flat_map(|section| &section.blocks)
        .any(|block| match block {
            Block::Table(table) => table
                .rows
                .iter()
                .flatten()
                .any(|cell| matches!(cell, Cell::Fraction { .. })),
            _ => false,
        });
    let mut all = vec![Sheet {
        name: "summary".into(),
        operations: summary,
    }];
    all.extend(sheets);
    kassiber_xlsx::Document {
        title: doc.title.clone(),
        subject: format!("{} · {}", doc.book, doc.period),
        author: "Kassiber".into(),
        comments: doc
            .lang
            .tf("doc.input_version", &[("version", &doc.version_text())]),
        created: doc.generated_at.clone(),
        formats: styles(doc.lang, doc.kind == "source_funds" || long_amounts),
        sheets: all,
        names: vec![],
    }
}

fn table_sheet(table: &Table) -> Sheet {
    let mut ops = Vec::new();
    let mut widths = Vec::new();
    let mut header_height = 26_f64;
    for (col, column) in table.columns.iter().enumerate() {
        let heading = (text_width(&column.label) as f64 + 5.).min(26.);
        let content = table
            .rows
            .iter()
            .chain(&table.total)
            .filter_map(|row| match row.get(col)? {
                Cell::Text(text) => Some(text_width(text) + 2),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .min(42);
        let width = width(column.kind).max(heading).max(content as f64);
        widths.push(width);
        header_height = header_height.max(text_height(&column.label, width - 4.));
        let col = col as u16;
        ops.push(Operation::Column {
            first: col,
            last: col,
            width,
        });
        ops.push(Operation::Cell {
            row: 0,
            col,
            value: XCell::String(column.label.clone()),
            style: HEADER,
        });
    }
    ops.push(Operation::Row {
        row: 0,
        height: header_height,
    });
    if widths.iter().sum::<f64>() > 96. {
        ops.push(Operation::Landscape);
    }
    for (r, cells) in table.rows.iter().enumerate() {
        let mut height = 19_f64;
        for (col, cell) in cells.iter().enumerate() {
            let (value, style) = match cell {
                Cell::Formula { expression, cached } => {
                    // Columns are named by key; the row is this sheet row.
                    let mut formula = expression.clone();
                    for (j, column) in table.columns.iter().enumerate() {
                        formula =
                            formula.replace(&format!("{{{}}}", column.key), &address(j, r + 1));
                    }
                    let (result, style) = xlsx_cell(cached, false);
                    let result = match result {
                        XCell::Number(n) => kassiber_pyjson::float_repr(n),
                        XCell::String(t) => t,
                        _ => String::new(),
                    };
                    (
                        XCell::Formula {
                            expression: formula,
                            result,
                        },
                        style,
                    )
                }
                _ => xlsx_cell(cell, false),
            };
            height = height.max(cell_height(&value, widths.get(col).copied().unwrap_or(22.)));
            ops.push(Operation::Cell {
                row: r as u32 + 1,
                col: col as u16,
                value,
                style,
            });
        }
        ops.push(Operation::Row {
            row: r as u32 + 1,
            height,
        });
    }
    if let Some(total) = &table.total {
        let r = table.rows.len() as u32 + 1;
        ops.push(Operation::Row {
            row: r,
            height: 25.,
        });
        for (col, cell) in total.iter().enumerate() {
            let (value, style) = xlsx_cell(cell, true);
            ops.push(Operation::Cell {
                row: r,
                col: col as u16,
                value,
                style,
            });
        }
    }
    ops.push(Operation::Freeze { row: 1, col: 0 });
    if !table.rows.is_empty() {
        ops.push(Operation::Autofilter {
            first_row: 0,
            first_col: 0,
            last_row: table.rows.len() as u32,
            last_col: table.columns.len() as u16 - 1,
        });
    }
    Sheet {
        name: sheet_name(table.id),
        operations: ops,
    }
}

// ------------------------------------------------------------------- CSV

fn csv_field(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

/// One CSV file: a header of keys, then rows of machine text.
pub fn csv_table(header: &[&str], rows: impl Iterator<Item = Vec<String>>) -> Vec<u8> {
    let mut out = header
        .iter()
        .map(|h| csv_field(h))
        .collect::<Vec<_>>()
        .join(",");
    out.push('\n');
    for row in rows {
        out.push_str(
            &row.iter()
                .map(|c| csv_field(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out.into_bytes()
}

/// The CSV bundle: `summary.csv` for facts, one file per table, then
/// `manifest.json` describing and hashing them. CSV is a machine format in
/// every language: snake_case keys, plain decimals, ISO dates, no labels.
pub fn csv(doc: &Document) -> Result<Vec<(String, Vec<u8>)>> {
    let mut facts = Vec::new();
    if let Some(notice) = doc.preview_notice() {
        facts.push(("preview", "notice", Cell::Text(notice.into())));
    }
    if let Some(notice) = doc.coverage_notice() {
        facts.push(("source_coverage", "notice", Cell::Text(notice.into())));
    }
    if let Some(notice) = doc.period_notice() {
        facts.push(("period", "notice", Cell::Text(notice.into())));
    }
    if let Some(disclaimer) = doc.disclaimer() {
        facts.push(("report", "disclaimer", Cell::Text(disclaimer.into())));
    }
    if doc.watermark.is_some() {
        facts.push(("draft", "status", Cell::Text("draft".into())));
    }
    if doc.privacy_mode {
        facts.push(("privacy", "disclosure", Cell::Text("minimal".into())));
    }
    let mut files: Vec<(String, Vec<u8>, Vec<&str>, usize)> = Vec::new();
    for section in &doc.sections {
        for block in &section.blocks {
            match block {
                Block::Note { text, accent: true } if doc.kind == "year_handoff" => {
                    facts.push((section.id, "notice", Cell::Text(text.clone())));
                }
                Block::Facts(rows) => {
                    facts.extend(rows.iter().map(|f| (section.id, f.key, f.value.clone())))
                }
                Block::Kpis(items) => {
                    facts.extend(items.iter().map(|k| (section.id, k.key, k.value.clone())))
                }
                Block::Table(table) => {
                    let header: Vec<&str> = table.columns.iter().map(|c| c.key).collect();
                    let bytes = csv_table(
                        &header,
                        table.rows.iter().map(|r| r.iter().map(Cell::csv).collect()),
                    );
                    files.push((format!("{}.csv", table.id), bytes, header, table.rows.len()));
                }
                _ => (),
            }
        }
    }
    let unit = |c: &Cell| match c {
        Cell::Fiat(_) => doc.fiat.clone(),
        Cell::Btc(_) | Cell::Fraction { sats: false, .. } => "BTC".into(),
        Cell::Fraction { sats: true, .. } => "sats".into(),
        Cell::Msat(_) => "msat".into(),
        Cell::Percent(_) => "percent".into(),
        _ => String::new(),
    };
    let summary_header = ["section", "key", "value", "unit"];
    let summary = csv_table(
        &summary_header,
        facts.iter().map(|(section, key, value)| {
            vec![
                section.to_string(),
                key.to_string(),
                value.csv(),
                unit(value),
            ]
        }),
    );
    files.insert(
        0,
        (
            "summary.csv".into(),
            summary,
            summary_header.to_vec(),
            facts.len(),
        ),
    );
    let listing = Value::List(
        files
            .iter()
            .map(|(name, bytes, header, rows)| {
                obj([
                    ("name", s(name.as_str())),
                    (
                        "columns",
                        Value::List(header.iter().map(|h| s(*h)).collect()),
                    ),
                    ("rows", Value::Int((*rows).into())),
                    ("sha256", s(format!("{:x}", Sha256::digest(bytes)))),
                ])
            })
            .collect(),
    );
    let mut manifest = obj([
        ("schema", s(CSV_SCHEMA)),
        ("report", s(doc.kind)),
        ("book", s(doc.book.as_str())),
        (
            "period",
            obj([
                ("start", s(doc.period_start.as_str())),
                ("end", s(doc.period_end.as_str())),
            ]),
        ),
        ("fiat_currency", s(doc.fiat.as_str())),
        ("country", s(doc.country.as_str())),
        ("generated_at", s(doc.generated_at.as_str())),
        (
            "journal_input_version",
            doc.input_version
                .map(|v| Value::Int(v.into()))
                .unwrap_or(Value::Null),
        ),
        ("files", listing),
    ]);
    stamp_build(&mut manifest);
    if let Some(notice) = doc.preview_notice() {
        kassiber_envelope::set(&mut manifest, "preview_notice", s(notice));
    }
    if let Some(notice) = doc.coverage_notice() {
        kassiber_envelope::set(&mut manifest, "source_coverage_notice", s(notice));
    }
    if let Some(notice) = doc.period_notice() {
        kassiber_envelope::set(&mut manifest, "period_notice", s(notice));
    }
    if doc.watermark.is_some() {
        kassiber_envelope::set(&mut manifest, "draft", Value::Bool(true));
    }
    if doc.privacy_mode {
        kassiber_envelope::set(&mut manifest, "privacy_mode", Value::Bool(true));
    }
    let mut text = kassiber_pyjson::dumps(
        &manifest,
        &kassiber_pyjson::Options {
            ensure_ascii: false,
            indent: Some(kassiber_pyjson::Indent::Spaces(2)),
            ..Default::default()
        },
    )
    .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    text.push('\n');
    let mut out: Vec<(String, Vec<u8>)> = files
        .into_iter()
        .map(|(name, bytes, _, _)| (name, bytes))
        .collect();
    out.push(("manifest.json".into(), text.into_bytes()));
    Ok(out)
}

/// The CSV bundle as one ZIP, for single-file CSV destinations.
pub fn csv_zip(doc: &Document) -> Result<Vec<u8>> {
    kassiber_xlsx::archive(&csv(doc)?).map_err(|e| AppError::new("internal_error", e.to_string()))
}
