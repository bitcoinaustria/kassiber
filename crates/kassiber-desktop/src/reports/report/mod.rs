//! Reports (`/reports`): routes/Reports.tsx and components/reports/**.
//!
//! - `model`: the report read, its breakdown, readiness and formatting (reportModel.ts);
//! - `view`: the header, metric strip, breakdown and rules cards;
//! - `files`: the Files panel and the export's status;
//! - `extra`: the capital-gain explanation
//!   (`/reports?result=<reference>`);
//! - `widgets`: selects, info notes, checkboxes and links shared by the above.
//!
//! Reads on mount (all local): `ui.reports.capital_gains {year?}`, `ui.report.blockers` (the
//! core's report-readiness barrier, read the same maintained way), `ui.wallets.list`,
//! `ui.source_funds.cases.list`; completeness comes from the shell's `ui.overview.snapshot`.
//! Exports run only from a press and write into the book's `exports/reports` folder. PDF exports
//! offer a separate copy action. Other formats prompt for a copy immediately.

pub(crate) mod blockers;
pub(super) mod country;
pub(crate) use country::disclosure;
pub mod extra;
pub(in crate::reports) mod files;
pub mod model;
pub(crate) mod print;
mod view;
mod widgets;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

use rune::{Cx, El, FileDialogOptions, KeyEvent, Tx};
use serde_json::{Value, json};

use crate::app::{App, Load, Reply, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;

/// Which Reports popup is open (one at a time).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popup {
    Year,
    ExportYear,
    AuditScope,
    AuditCase,
    /// The wealth statement's cutoff-date calendar popover.
    WealthDate,
    /// The wealth statement's wallet checklist menu.
    WealthWallets,
    /// The summary's wallet checklist menu.
    SummaryWallets,
    /// An `InfoNote`, by its key.
    Note(String),
}

/// `ReportExportFormatId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    Pdf,
    Xlsx,
    Csv,
    YearHandoff,
    WealthPdf,
    WealthXlsx,
    WealthCsv,
    SummaryPdf,
    AuditPackage,
}

/// Which view the wealth cutoff calendar popover shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalView {
    #[default]
    Days,
    Months,
    Years,
}

#[derive(Clone, Debug)]
pub struct WealthOpts {
    /// Selected cutoff day (`yyyy-mm-dd`). An empty field uses year end capped at today.
    pub as_of: String,
    /// Calendar month currently shown in the cutoff-date popover: (year, month 0–11).
    pub month: (i32, u32),
    /// Active view inside the cutoff-date calendar popover (days, months, or 12-year grid).
    pub cal_view: CalView,
    /// Include Altbestand / Neubestand regime classification (Austrian books).
    pub include_regime: bool,
    /// Include cost basis, cutoff market value, lower-of-cost-or-market, and unrealized P&L.
    pub include_valuation: bool,
    /// Include the per-wallet breakdown table.
    pub include_wallets: bool,
    /// Selected wallet IDs (when multiple wallets exist).
    pub wallets: Vec<String>,
}

impl Default for WealthOpts {
    fn default() -> Self {
        WealthOpts {
            as_of: String::new(),
            month: (2025, 11),
            cal_view: CalView::Days,
            include_regime: true,
            include_valuation: true,
            include_wallets: true,
            wallets: vec![],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Audit {
    pub case_scope: bool,
    pub case_id: String,
    /// copiedAttachments, urlReferences, journalState, reviewState, editHistory.
    pub include: [bool; 5],
}

impl Default for Audit {
    fn default() -> Self {
        Audit {
            case_scope: false,
            case_id: String::new(),
            include: [true, true, true, true, false],
        }
    }
}

/// The audit package's parts (translation keys), in `Audit::include` order.
pub const AUDIT_PARTS: [&str; 5] = [
    "reports:files.audit.part.copiedAttachments",
    "reports:files.audit.part.urlReferences",
    "reports:files.audit.part.journalState",
    "reports:files.audit.part.reviewState",
    "reports:files.audit.part.editHistory",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Success,
    Warning,
    Error,
}

/// `QuarantineExportBlock`.
#[derive(Clone, Debug, Default)]
pub struct Quarantine {
    pub count: usize,
    /// How many of them need an answer; the others only wait on one of these.
    pub causes: usize,
    /// The causes come first.
    pub rows: Vec<Value>,
}

#[derive(Clone, Debug)]
pub enum Recovery {
    Sources(Vec<String>),
    Review,
}
fn recovery(error: &Value) -> Option<(&'static str, Recovery)> {
    let details = &error["details"];
    match error["code"].as_str()? {
        "report_freshness_blocked" => {
            let labels = details["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["source_label"].as_str())
                .take(20)
                .map(str::to_owned)
                .collect();
            let key = if details["blockers"].is_array() {
                "reports:files.error.scan"
            } else {
                "reports:files.error.refresh"
            };
            Some((key, Recovery::Sources(labels)))
        }
        "custody_quantity_unresolved" | "custody_component_incomplete" => {
            Some(("reports:files.error.custody", Recovery::Review))
        }
        _ => None,
    }
}

impl Quarantine {
    /// The transactions a refused export or preview names.
    pub fn refused(error: &Value) -> Option<Quarantine> {
        matches!(
            error["code"].as_str(),
            Some(
                "transaction_export_quarantined"
                    | "year_handoff_quarantined"
                    | "report_quarantined"
            )
        )
        .then(|| {
            let details = &error["details"];
            let rows = details["transactions"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let number = |key: &str| details[key].as_u64().map(|n| n as usize);
            let count = number("count").unwrap_or(rows.len());
            Quarantine {
                count,
                causes: number("cause_count").unwrap_or(count).min(count),
                rows,
            }
        })
    }

    /// The transactions that need an answer, as far as the refusal names them.
    pub fn named(&self) -> &[Value] {
        &self.rows[..self.causes.min(self.rows.len())]
    }

    pub fn title(&self) -> String {
        let named = self.named();
        let prices = named.len() == self.causes
            && named
                .iter()
                .all(|row| row["reason"].as_str() == Some("missing_spot_price"));
        crate::i18n::tc(
            if prices && self.causes > 0 {
                "transactions:dashboard.export.blocked.prices"
            } else {
                "transactions:dashboard.export.blocked.title"
            },
            self.causes,
            &[],
        )
    }

    pub fn body(&self) -> String {
        match self.count - self.causes {
            0 => t("transactions:dashboard.export.blocked.body"),
            waiting => crate::i18n::tc(
                "transactions:dashboard.export.blocked.waiting",
                waiting,
                &[],
            ),
        }
    }
}

/// The draft offered beside a refused report: the same format and scope as what was refused,
/// whatever was exported or previewed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draft {
    pub fmt: Fmt,
    /// All years, not the annual form.
    pub full: bool,
    /// Today's holdings as the refused preview had them; the form's choice otherwise.
    pub cover: Option<bool>,
}

impl Draft {
    /// [`request`] builds a draft over this scope.
    fn select(self, app: &mut App) {
        app.reports.report.export_full_report = self.full;
    }

    fn apply(self, args: &mut Value) {
        if let Some(cover) = self.cover
            && args.get("include_snapshot").is_some()
        {
            args["include_snapshot"] = json!(cover);
        }
    }
}

/// `ReportExportStatus`: the last export's outcome, kept beside the files.
#[derive(Clone, Debug)]
pub struct Status {
    pub(crate) pdf: Option<print::Receipt>,
    pub year: i32,
    pub tone: StatusTone,
    pub message: String,
    pub notes: Vec<String>,
    pub path: Option<String>,
    pub open_path: Option<String>,
    pub recovery: Option<Recovery>,
    pub quarantine: Option<Quarantine>,
    /// When a report export is blocked by readiness/quarantine checks, the format that can be
    /// re-run as a watermarked draft (`draft: true`).
    pub can_export_draft: Option<Draft>,
    /// `toastopen`: Show in Finder for the managed file (beside the strip's Open), or Open +
    /// Show in Finder for a saved copy; empty for errors and unknown paths.
    pub actions: Vec<crate::toastopen::ToastAction>,
}

#[derive(Clone, Debug)]
pub struct WalletChoice {
    pub id: String,
    pub label: String,
    pub chain: String,
}

/// A written export waiting for its Save As answer.
#[derive(Clone, Debug)]
pub struct Written {
    pub fmt: Fmt,
    pub year: i32,
    pub path: String,
    pub payload: Value,
}

#[derive(Default)]
pub struct Ui {
    /// `?year=`; None follows the daemon's default year.
    pub year: Option<i32>,
    pub route_seen: String,
    journal_entry_started: bool,
    journal_wait: JournalWait,
    /// Capital-gains reads by year (0 = the daemon's default).
    pub reports: HashMap<i32, Load<Value>>,
    pub show_journal_breakdown: bool,
    pub show_rules: bool,
    /// Years whose cached read is stale and must be fetched again (kept on screen meanwhile).
    pub stale: Vec<i32>,
    /// The years of the reads in flight, in send order. None: asked before a book switch,
    /// dropped when it answers.
    pub queue: VecDeque<Option<i32>>,
    pub wallets: Option<Vec<WalletChoice>>,
    pub wallets_requested: bool,
    wallet_filter: rune::TextEdit,
    wallet_draft: Vec<String>,
    /// A successful read stays cached across visits. A failure only blocks its own visit.
    wallet_request: Option<(u64, crate::app::Ticket)>,
    wallet_error: bool,
    /// `ui.report.blockers`: the core's readiness verdict, kept on screen while it is read
    /// again after a book refresh.
    pub blockers: Load<Value>,
    pub blockers_requested: bool,
    pub cases: Vec<(String, String)>,
    pub cases_requested: bool,
    pub popup: Option<Popup>,
    /// Selected format while the export dialog is open.
    pub dialog: Option<Fmt>,
    pub no_cover: bool,
    /// Current holdings in the Austrian PDF, which covers the tax year alone.
    pub austrian_holdings: bool,
    /// Opt in per visit to sharing book and wallet labels and transaction IDs.
    pub include_identifiers: bool,
    pub hidden_by_preview: bool,
    pub summary_wallets: Vec<String>,
    pub wealth: WealthOpts,
    pub audit: Audit,
    pub active: Option<Fmt>,
    pub export_is_draft: bool,
    pub proving: bool,
    full_report: bool,
    // Preserve the submitted scope after dismissing the format dialog.
    export_full_report: bool,
    /// A Kassiber Proof for the next save.
    include_proof: bool,
    export_privacy: bool,
    export_contents: print::Contents,
    /// The year the running export belongs to (fixed at its start).
    pub export_year: i32,
    /// Row press location and expiry for guarding the newly opened dialog.
    dialog_press: Option<(f32, f32, f64)>,
    pub status: Option<Status>,
    /// A source-of-funds confirmation handed back explicitly for this visit.
    /// The payment is independent of the selected tax year.
    funds_pdf: Option<print::Receipt>,
    pub pending_save: Option<Written>,
    pub book: Option<String>,
    /// Match replies to the book or reference requested, even across a book switch.
    pub asked: Asked,
    /// Bumped each time the page is left (`leave`): an export started on an earlier visit
    /// finishes without a strip, as the web's `setExportStatus` on an unmounted view does.
    pub visit: u64,
    /// The visit the running export was started on.
    pub export_visit: u64,
    /// `/reports?result=…`: (reference JSON, explanation read).
    pub explain: Option<(String, Load<Value>)>,
    /// `App::book_generation` the shown explanation was read in.
    pub explain_generation: u64,
    /// Open `<details>` nodes of the explanation.
    pub explain_open: Vec<String>,
    /// A select's trigger to focus again once the page shows it (key, with its ring): picking a
    /// year reloads the report, and the trigger is gone while it loads.
    pub refocus: Option<(String, bool)>,
    /// Source coverage for the report period's end (`useSourcesBehind`): the period, its read and the
    /// book refresh cycle it follows.
    pub coverage: Option<(String, Load<Value>, u64)>,
}

impl Ui {
    fn update_wallets(&mut self, choices: Vec<WalletChoice>) {
        // Only the first successful load selects all. An empty intersection
        // is intentional and stays empty until the user picks a wallet.
        for selected in [&mut self.summary_wallets, &mut self.wealth.wallets] {
            if self.wallets.is_none() {
                *selected = choices.iter().map(|w| w.id.clone()).collect();
            } else {
                selected.retain(|id| choices.iter().any(|w| &w.id == id));
            }
        }
        self.wallet_draft
            .retain(|id| choices.iter().any(|w| &w.id == id));
        self.wallets = Some(choices);
    }

    fn valid_selection(&self, fmt: Fmt) -> bool {
        let ids = match fmt {
            Fmt::SummaryPdf => &self.summary_wallets,
            Fmt::WealthPdf | Fmt::WealthCsv | Fmt::WealthXlsx => &self.wealth.wallets,
            _ => return true,
        };
        !self.wallet_error
            && self.wallet_request.is_none()
            && self.wallets.as_ref().is_some_and(|all| {
                !ids.is_empty() && ids.iter().all(|id| all.iter().any(|w| w.id == *id))
            })
    }

    /// Leaving `/reports` unmounts `ReportOverview`: what it keeps in `useState` (the export's
    /// status strip, the export dialog, summary and audit choices, open
    /// menus) starts over on the next visit. The reads (React Query's cache) and
    /// a running export stay: its Save As and notification follow the promise, and its busy
    /// state keeps a second export from starting meanwhile (the web loses `activeExport` here).
    pub fn leave(&mut self) {
        self.visit += 1;
        if self.wallet_error {
            self.wallets_requested = false;
        }
        self.show_journal_breakdown = false;
        self.show_rules = false;
        self.popup = None;
        self.dialog = None;
        self.status = None;
        self.funds_pdf = None;
        self.dialog_press = None;
        self.wallet_filter = rune::TextEdit::new("");
        self.wallet_draft.clear();
        self.no_cover = false;
        self.austrian_holdings = false;
        self.include_identifiers = false;
        self.include_proof = false;
        self.full_report = false;
        self.hidden_by_preview = false;
        self.audit = Audit::default();
        // `summaryWalletIds` starts empty and its effect selects every wallet.
        self.summary_wallets = self
            .wallets
            .as_ref()
            .map(|w| w.iter().map(|c| c.id.clone()).collect())
            .unwrap_or_default();
        self.wealth = WealthOpts {
            wallets: self.summary_wallets.clone(),
            ..WealthOpts::default()
        };
        self.explain_open.clear();
        self.route_seen.clear();
        self.journal_entry_started = false;
        self.journal_wait = JournalWait::Idle;
    }

    pub(crate) fn defer_journal_entry(&mut self) {
        self.journal_entry_started = false;
    }

    /// The running export belongs to this visit of the page (its outcome may show).
    fn same_visit(&self) -> bool {
        self.visit == self.export_visit
    }

    fn key(&self) -> i32 {
        self.year.unwrap_or(0)
    }

    /// The read for the selected year.
    pub fn current(&self) -> Option<&Load<Value>> {
        self.reports.get(&self.key())
    }
}

pub fn owns(path: &str) -> bool {
    path == "/reports"
}

// ---- Loading --------------------------------------------------------------------------------

fn send_report(app: &mut App, key: i32) {
    let args = if key == 0 {
        Value::Null
    } else {
        json!({"year": key})
    };
    app.reports.report.queue.push_back(Some(key));
    app.send("ui.reports.capital_gains", args, "reports.report.cg");
}

/// The reads the page makes on mount and after the route changes. No egress.
fn step(app: &mut App) -> bool {
    if app.route.path() != "/reports" {
        return false;
    }
    let mut changed = super::books::settings::sale::dismiss_stale(app);
    // A book switch drops the per-book state (a running export keeps its outcome).
    let book = app
        .read("ui.profiles.snapshot")
        .and_then(|p| p.get("activeProfileId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if book.is_some() && app.reports.report.book.is_some() && book != app.reports.report.book {
        super::compare::clear(app);
        let ui = std::mem::take(&mut app.reports.report);
        app.reports.report = Ui {
            active: ui.active,
            export_year: ui.export_year,
            pending_save: ui.pending_save,
            visit: ui.visit,
            export_visit: ui.export_visit,
            asked: ui.asked,
            queue: ui.queue.iter().map(|_| None).collect(),
            ..Ui::default()
        };
        changed = true;
    }
    if book.is_some() {
        app.reports.report.book = book;
    }
    // A route change can precede both the profile snapshot and an idle writer.
    // Retry on later polls before starting any report or explanation reads.
    if !app.reports.report.journal_entry_started {
        if !app.check_report_journals() {
            return changed;
        }
        app.reports.report.journal_entry_started = true;
        changed = true;
    }
    if app.journals_updating() {
        return changed;
    }
    if app.route.0 != app.reports.report.route_seen {
        let route = app.route.0.clone();
        let ui = &mut app.reports.report;
        ui.route_seen = route.clone();
        ui.year = model::year_from_route(&route);
        match model::result_param(&route) {
            Some(r) if ui.explain.as_ref().map(|(k, _)| k) != Some(&r) => {
                ui.explain_open = vec!["cost".into()];
                ask_explain(app, r);
            }
            Some(_) => {}
            None => ui.explain = None,
        }
        changed = true;
    }
    // A book refresh since the explanation was read: read it again (the core re-checks its
    // reference against the current inputs) instead of showing the old figures.
    if let Some((r, _)) = &app.reports.report.explain
        && app.reports.report.explain_generation != app.book_generation
    {
        let r = r.clone();
        ask_explain(app, r);
        changed = true;
    }
    if app.reports.report.explain.is_some() {
        return changed;
    }
    let key = app.reports.report.key();
    if let std::collections::hash_map::Entry::Vacant(e) = app.reports.report.reports.entry(key) {
        e.insert(Load::Loading);
        send_report(app, key);
        changed = true;
    } else if let Some(i) = app.reports.report.stale.iter().position(|&y| y == key) {
        app.reports.report.stale.remove(i);
        send_report(app, key);
    }
    if !app.reports.report.blockers_requested {
        let ui = &mut app.reports.report;
        ui.blockers_requested = true;
        if matches!(ui.blockers, Load::Idle | Load::Failed(_)) {
            ui.blockers = Load::Loading;
        }
        ui.asked.blockers.push_back(ui.book.clone());
        app.send("ui.report.blockers", Value::Null, "reports.report.blockers");
        changed = true;
    }
    if !app.reports.report.wallets_requested {
        let ticket = app.send_ticket("ui.wallets.list", Value::Null, "reports.report.wallets");
        let ui = &mut app.reports.report;
        ui.wallets_requested = true;
        ui.wallet_error = false;
        ui.wallet_request = Some((ui.visit, ticket));
    }
    if !app.reports.report.cases_requested {
        app.reports.report.cases_requested = true;
        app.send(
            "ui.source_funds.cases.list",
            Value::Null,
            "reports.report.cases",
        );
    }
    changed
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    // The Save As for a finished export runs even after leaving Reports, as the web's promise does.
    if let Some(w) = app.reports.report.pending_save.take() {
        ask_save(w, tx);
        changed = true;
    }
    if let Some((_, _, until)) = app.reports.report.dialog_press {
        if app.clock >= until {
            app.reports.report.dialog_press = None;
            changed = true;
        } else {
            tx.wake_after(std::time::Duration::from_secs_f64(
                (until - app.clock).max(0.05),
            ));
        }
    }
    // Radix Select hands focus back to its trigger after a pick: once the page is back.
    if app
        .reports
        .report
        .current()
        .is_some_and(|l| matches!(l, Load::Ready(_) | Load::Failed(_)))
        && let Some((key, ring)) = app.reports.report.refocus.take()
    {
        tx.focus(key, ring);
        changed = true;
    }
    changed |= coverage_step(app) | step(app);
    let waiting = owns(app.route.path()) && waiting_for_journals(app);
    let wait = &mut app.reports.report.journal_wait;
    changed |= wait.update(waiting, app.clock);
    if let JournalWait::Pending(until) = *wait {
        tx.wake_after(std::time::Duration::from_secs_f64(until - app.clock));
    }
    changed
}

/// `reportPeriodEnd`: the year's last day, or today while the year runs.
pub fn report_period_end(year: i32, now_secs: f64) -> String {
    let end = format!("{year}-12-31");
    let today = crate::format::Day::from_epoch_days((now_secs / 86_400.0).floor() as i64).iso();
    if end < today { end } else { today }
}

/// The year on screen's period end (`reportPeriodEnd`).
pub fn coverage_period(app: &App) -> Option<String> {
    let ui = &app.reports.report;
    let year = ui.year.or_else(|| {
        ui.current()
            .and_then(Load::ready)
            .and_then(|v| v["year"].as_i64())
            .map(|y| y as i32)
    })?;
    Some(report_period_end(year, crate::format::now_secs()))
}

/// Reads which sources do not reach the period end (local; never syncs), again after each book
/// refresh cycle.
fn coverage_step(app: &mut App) -> bool {
    if app.route.path() != "/reports" {
        return false;
    }
    let Some(period) = coverage_period(app) else {
        return false;
    };
    let generation = app.book_generation;
    let same = matches!(&app.reports.report.coverage, Some((p, _, _)) if *p == period);
    if same && matches!(&app.reports.report.coverage, Some((_, _, g)) if *g == generation) {
        return false;
    }
    let keep = match app.reports.report.coverage.take() {
        Some((_, l @ Load::Ready(_), _)) if same => l,
        _ => Load::Loading,
    };
    app.reports.report.coverage = Some((period.clone(), keep, generation));
    app.send(
        "ui.sources.coverage",
        json!({"period_end": period}),
        "reports.report.coverage",
    );
    true
}

const JOURNAL_WAIT_SECS: u64 = 40;

// Only the presentation times out. A write may still commit, so keep its
// ticket and the readiness barrier until the normal reply path finishes.
#[derive(Default, PartialEq, Clone, Copy)]
enum JournalWait {
    #[default]
    Idle,
    Pending(f64),
    TimedOut,
}

impl JournalWait {
    fn update(&mut self, waiting: bool, now: f64) -> bool {
        let next = match *self {
            _ if !waiting => Self::Idle,
            Self::Idle => Self::Pending(now + JOURNAL_WAIT_SECS as f64),
            Self::Pending(until) if now >= until => Self::TimedOut,
            _ => return false,
        };
        let changed = next != *self;
        *self = next;
        changed
    }
}

fn waiting_for_journals(app: &App) -> bool {
    app.journals_updating()
        || (app.route.path() == "/reports" && !app.reports.report.journal_entry_started)
}

pub fn prime(app: &mut App) {
    // Share the two former 20-second waits. The final maintenance reply can
    // itself start the first report reads, so always step before checking idle.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(JOURNAL_WAIT_SECS);
    loop {
        step(app);
        if (!waiting_for_journals(app) && app.pending.is_empty())
            || std::time::Instant::now() >= deadline
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.pump();
    }
}

/// The shell re-reads the overview after every sync, journal run and book switch; the web
/// invalidates every daemon query then, so the cached reports go stale (kept while refetching).
pub fn on_any_reply(app: &mut App, tag: &str, _r: &Reply) {
    if tag == "app.overview" {
        let ui = &mut app.reports.report;
        ui.stale = ui.reports.keys().copied().collect();
        ui.cases_requested = false;
        ui.wallets_requested = false;
        ui.blockers_requested = false;
    }
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "reports.report.coverage" => {
            let period = r.data["period_end"].as_str().map(str::to_owned);
            let shown = crate::wallets::coverage::report_shown(app, &r.data);
            if let Some((p, load, _)) = app.reports.report.coverage.as_mut()
                && (r.error.is_some() || period.as_deref() == Some(p.as_str()))
            {
                *load = match &r.error {
                    Some(e) => Load::Failed(e.clone()),
                    None => Load::Ready(shown),
                };
            }
        }
        "reports.report.cg" => {
            let ui = &mut app.reports.report;
            let Some(Some(key)) = ui.queue.pop_front() else {
                return;
            };
            let next = match (&r.error, r.data.is_object()) {
                (Some(_), _) if let Some((key, _)) = recovery(&r.error_detail) => {
                    Load::Failed(t(key))
                }
                (Some(e), _) => Load::Failed(e.clone()),
                (None, true) => Load::Ready(r.data.clone()),
                (None, false) => Load::Failed(t("reports:page.noData")),
            };
            // A failed refetch replaces the shown read: figures the book no longer produces must
            // not stay up as current (the next book refresh reads the year again).
            ui.reports.insert(key, next);
        }
        "reports.report.blockers" => {
            let ui = &mut app.reports.report;
            let asked = ui.asked.blockers.pop_front();
            // Only the current book's answer, and only the last one asked.
            if asked.as_ref() != Some(&ui.book) || !ui.asked.blockers.is_empty() {
                return;
            }
            ui.blockers = match (&r.error, r.data.is_object()) {
                (Some(e), _) => Load::Failed(e.clone()),
                (None, true) => Load::Ready(r.data.clone()),
                (None, false) => Load::Failed(t("reports:page.noData")),
            };
        }
        "reports.report.wallets" => {
            let Some(visit) = app
                .reports
                .report
                .wallet_request
                .as_ref()
                .and_then(|(visit, ticket)| ticket.answers(app).then_some(*visit))
            else {
                return;
            };
            let ui = &mut app.reports.report;
            ui.wallet_request = None;
            ui.wallet_error = r.error.is_some() || !r.data["wallets"].is_array();
            if ui.wallet_error {
                if visit != ui.visit {
                    ui.wallets_requested = false;
                }
                return;
            }
            let choices: Vec<WalletChoice> = r.data["wallets"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|w| {
                            let label = w["label"].as_str().unwrap_or("").to_owned();
                            let id = w["id"]
                                .as_str()
                                .map(str::to_owned)
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| label.clone());
                            (!id.is_empty()).then(|| WalletChoice {
                                id,
                                label,
                                chain: w["chain"].as_str().unwrap_or("").to_owned(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            ui.update_wallets(choices);
        }
        "reports.report.cases" if r.error.is_none() => {
            let ui = &mut app.reports.report;
            ui.cases = r.data["cases"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|c| {
                            let id = c["id"].as_str()?.to_owned();
                            let label = [&c["label"], &c["target_external_id"]]
                                .iter()
                                .find_map(|v| v.as_str().filter(|s| !s.is_empty()))
                                .unwrap_or(&id)
                                .to_owned();
                            Some((id, label))
                        })
                        .collect()
                })
                .unwrap_or_default();
            fill_case(ui);
        }
        "reports.report.export" => on_export(app, r),
        "reports.report.explain" => {
            let asked = app.reports.report.asked.explain.pop_front();
            let generation = app.reports.report.explain_generation;
            // Only the answer for the reference shown, read in the current generation.
            if let Some((_, load)) = app.reports.report.explain.as_mut().filter(|(k, _)| {
                asked
                    .as_ref()
                    .is_some_and(|(a, g)| a == k && *g == generation)
            }) {
                *load = match &r.error {
                    Some(e) => Load::Failed(e.clone()),
                    None => Load::Ready(r.data.clone()),
                };
            }
        }
        _ => {}
    }
}

#[derive(Default)]
pub struct Asked {
    /// Explanation reference and book generation in send order.
    pub explain: VecDeque<(String, u64)>,
    /// The book each `ui.report.blockers` read was asked for.
    pub blockers: VecDeque<Option<String>>,
}

/// Reads the explanation of reference `r` for the current book generation.
fn ask_explain(app: &mut App, r: String) {
    let generation = app.book_generation;
    let ui = &mut app.reports.report;
    ui.explain = Some((r.clone(), Load::Loading));
    ui.explain_generation = generation;
    let reference: Value = serde_json::from_str(&r).unwrap_or(Value::Null);
    ui.asked.explain.push_back((r, generation));
    app.send(
        "ui.reports.explain_capital_gain",
        json!({"reference": reference}),
        "reports.report.explain",
    );
}

/// The audit package's case scope takes the first saved case when none is chosen.
fn fill_case(ui: &mut Ui) {
    if ui.audit.case_scope
        && ui.audit.case_id.is_empty()
        && let Some((id, _)) = ui.cases.first()
    {
        ui.audit.case_id = id.clone();
    }
}

pub fn set_case_scope(app: &mut App, on: bool) {
    app.reports.report.audit.case_scope = on;
    fill_case(&mut app.reports.report);
}

// ---- Year -----------------------------------------------------------------------------------

/// `handleYearChange`: writes `?year=` in place (`history.replaceState`) and loads that year.
pub fn set_year(app: &mut App, year: i32) {
    app.reports.report.popup = None;
    app.reports.report.year = Some(year);
    app.route.0 = format!("/reports?year={year}");
    app.reports.report.route_seen = app.route.0.clone();
}

// ---- Export ---------------------------------------------------------------------------------

/// The year the page shows: the selection, else the report's.
pub fn effective_year(app: &App) -> Option<i32> {
    shown_year(&app.reports.report)
}

fn shown_year(ui: &Ui) -> Option<i32> {
    ui.year.or_else(|| {
        ui.current()
            .and_then(Load::ready)
            .and_then(|d| d["year"].as_i64())
            .map(|y| y as i32)
    })
}

/// Navigate to `/reports` with the wealth statement dialog open.
pub fn open_wealth(app: &mut App) {
    app.navigate("/reports");
    app.reports.report.dialog = Some(Fmt::WealthPdf);
}

/// The wealth statement's cutoff date (`yyyy-mm-dd`): the user's pick, else year end, capped at today.
pub fn resolved_wealth_date(ui: &Ui, year: i32) -> String {
    if ui.wealth.as_of.is_empty() {
        format!("{year:04}-12-31").min(today_iso())
    } else {
        ui.wealth.as_of.clone()
    }
}

/// Today's UTC civil date (`yyyy-mm-dd`).
pub fn today_iso() -> String {
    let (y, m, d) = crate::reports::ledger::exit_tax::parse_iso("");
    format!("{y:04}-{:02}-{d:02}", m + 1)
}

/// `handleExport`: the daemon writes the file into the book's exports folder.
pub fn export(app: &mut App, fmt: Fmt) {
    export_with_draft(app, fmt, None);
}

/// Re-run a blocked report export explicitly as a watermarked draft (`draft: true`).
pub fn export_draft(app: &mut App, draft: Draft) {
    draft.select(app);
    export_with_draft(app, draft.fmt, Some(draft));
}

fn export_with_draft(app: &mut App, fmt: Fmt, draft: Option<Draft>) {
    if waiting_for_journals(app)
        || app.reports.report.active.is_some()
        || !app.reports.report.valid_selection(fmt)
    {
        return;
    }
    let Some(year) = effective_year(app) else {
        return;
    };
    let (kind, mut args) = form_request(app, fmt, year, draft.is_some());
    if let Some(draft) = draft {
        draft.apply(&mut args);
    }
    send_export(app, fmt, year, draft.is_some(), kind, args);
}

// Both the inline preview and the file dialog reach this point only on save.
fn apply_proof_options(ui: &mut Ui, kind: &str, draft: bool, args: &mut Value) {
    if std::mem::take(&mut ui.include_proof) && can_prove(ui, kind, draft) {
        args["proof"] = json!(true);
    }
}

/// A proof covers the final full report of a book without open issues, or
/// Austria's tax form as a PDF, which has fields for crypto assets since 2022.
fn can_prove(ui: &Ui, kind: &str, draft: bool) -> bool {
    let form = kind == "ui.reports.export_austrian_e1kv_pdf"
        && shown_year(ui).is_some_and(|year| year >= 2022);
    !draft
        && (supports_totals(kind) || form)
        && ui
            .blockers
            .ready()
            .is_some_and(|s| s["proof"] == true && s["ready"] == true)
}

fn supports_totals(kind: &str) -> bool {
    matches!(
        kind,
        "ui.reports.export_pdf" | "ui.reports.export_xlsx" | "ui.reports.export_csv"
    )
}

fn form_request(app: &App, fmt: Fmt, year: i32, draft: bool) -> (&'static str, Value) {
    let austrian = app
        .reports
        .report
        .current()
        .and_then(Load::ready)
        .is_some_and(|d| {
            model::region(d["jurisdictionCode"].as_str().unwrap_or("")) == model::Region::At
        });
    request(&app.reports.report, fmt, year, austrian, draft)
}

fn send_export(
    app: &mut App,
    fmt: Fmt,
    year: i32,
    draft: bool,
    kind: &'static str,
    mut args: Value,
) {
    let ui = &mut app.reports.report;
    apply_proof_options(ui, kind, draft, &mut args);
    ui.status = None;
    ui.funds_pdf = None;
    ui.dialog_press = None;
    ui.dialog = None;
    ui.active = Some(fmt);
    ui.export_is_draft = draft;
    ui.export_full_report = supports_totals(kind);
    ui.proving = args["proof"] == true;
    ui.export_privacy = args["privacy_mode"] == true;
    ui.export_contents = print::Contents::sent(&args);
    ui.export_year = year;
    ui.export_visit = ui.visit;
    if app.send(kind, args, "reports.report.export").is_none() {
        app.reports.report.active = None;
        app.reports.report.export_is_draft = false;
    }
}

/// The export request for `fmt` over the page's `year`. Year-based exports send the year
/// itself; the core cuts it with the book's tax calendar, as the page's own report does.
fn request(ui: &Ui, fmt: Fmt, year: i32, austrian: bool, draft: bool) -> (&'static str, Value) {
    let full = if draft {
        ui.export_full_report
    } else {
        ui.full_report
    };
    let (kind, mut args) = match fmt {
        Fmt::WealthPdf | Fmt::WealthXlsx | Fmt::WealthCsv => {
            let mut a = json!({
                "as_of": resolved_wealth_date(ui, year),
                "include_regime": austrian && ui.wealth.include_regime,
                "include_valuation": ui.wealth.include_valuation,
                "include_wallets": ui.wealth.include_wallets,
            });
            a["wallets"] = json!(ui.wealth.wallets);
            let kind = match fmt {
                Fmt::WealthPdf => "ui.reports.export_wealth_pdf",
                Fmt::WealthXlsx => "ui.reports.export_wealth_xlsx",
                Fmt::WealthCsv => "ui.reports.export_wealth_csv",
                _ => unreachable!(),
            };
            (kind, a)
        }
        Fmt::SummaryPdf => {
            let a = json!({
                "year": year,
                "include_snapshot": !ui.no_cover,
                "wallets":ui.summary_wallets,
            });
            ("ui.reports.export_summary_pdf", a)
        }
        Fmt::AuditPackage => {
            let i = ui.audit.include;
            let mut a = json!({
                "include_copied_attachments": i[0],
                "include_url_references": i[1],
                "include_journal_state": i[2],
                "include_review_state": i[3],
                "include_edit_history": i[4],
            });
            if ui.audit.case_scope && !ui.audit.case_id.is_empty() {
                a["source_funds_case"] = json!(ui.audit.case_id);
            }
            ("ui.reports.export_audit_package", a)
        }
        Fmt::YearHandoff => ("ui.reports.export_year_handoff", json!({"year": year})),
        Fmt::Csv if austrian && !full => {
            ("ui.reports.export_austrian_e1kv_csv", json!({"year": year}))
        }
        Fmt::Xlsx if austrian && !full => (
            "ui.reports.export_austrian_e1kv_xlsx",
            json!({"year": year}),
        ),
        Fmt::Pdf if austrian && !full => (
            "ui.reports.export_austrian_e1kv_pdf",
            json!({"year": year, "include_snapshot": ui.austrian_holdings}),
        ),
        Fmt::Csv => ("ui.reports.export_csv", json!({})),
        Fmt::Xlsx => ("ui.reports.export_xlsx", json!({})),
        Fmt::Pdf => ("ui.reports.export_pdf", json!({})),
    };
    if draft && fmt != Fmt::AuditPackage {
        args["draft"] = json!(true);
    }
    if !ui.include_identifiers && fmt != Fmt::AuditPackage {
        args["privacy_mode"] = json!(true);
    }
    (kind, args)
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
        .to_owned()
}

/// `{count} <unit>` in the UI language (`reports:files.written.<unit>`).
fn plural(n: usize, unit: &str) -> String {
    tc(&format!("reports:files.written.{unit}"), n, &[])
}

/// What a written export holds, as the notification says it.
fn detail(p: &Value) -> String {
    let f = p["format"].as_str().unwrap_or("");
    let n = |k: &str| p[k].as_u64().unwrap_or(0) as usize;
    let len = |k: &str| p[k].as_array().map(Vec::len).unwrap_or(0);
    if p["scope"].as_str() == Some("audit_package") {
        format!(
            "{} · {} · {}",
            plural(n("transaction_count"), "transactions"),
            plural(n("evidence_file_count"), "files"),
            plural(n("url_reference_count"), "links")
        )
    } else if f == "pdf" && n("pages") > 0 {
        plural(n("pages"), "pages")
    } else if f == "xlsx" && len("sheets") > 0 {
        plural(len("sheets"), "sheets")
    } else if f == "csv" && len("files") > 0 {
        plural(len("files"), "files")
    } else if (f == "xlsx" || f == "csv") && p["rows"].is_u64() {
        plural(n("rows"), "rows")
    } else {
        t("reports:files.written.fallback")
    }
}

fn on_export(app: &mut App, r: &Reply) {
    let Some(fmt) = app.reports.report.active else {
        return;
    };
    let year = app.reports.report.export_year;
    if let Some(message) = &r.error {
        let e = &r.error_detail;
        let code = e["code"].as_str().unwrap_or("");
        let quarantine = Quarantine::refused(e);
        let title = t(if quarantine.is_some() {
            "chrome:notifications.feedback.reportExportBlocked"
        } else {
            "chrome:notifications.feedback.reportExportFailed"
        });
        let recovery = recovery(e);
        let message = if let Some((key, _)) = &recovery {
            t(key)
        } else if message.is_empty() {
            t("chrome:notifications.feedback.reportExportFailed")
        } else {
            message.clone()
        };
        let lower = message.to_ascii_lowercase();
        let can_export_draft = (!app.reports.report.proving
            && !app.reports.report.export_is_draft
            && fmt != Fmt::AuditPackage
            && !matches!(fmt, Fmt::WealthPdf | Fmt::WealthXlsx | Fmt::WealthCsv)
            && (matches!(
                code,
                "report_freshness_blocked"
                    | "year_handoff_quarantined"
                    | "transaction_export_quarantined"
                    | "report_quarantined"
                    | "custody_quantity_unresolved"
                    | "custody_component_incomplete"
            ) || lower.contains("fresh journals")
                || lower.contains("quarantined")))
        .then_some(Draft {
            fmt,
            full: app.reports.report.export_full_report,
            cover: None,
        });
        let ui = &mut app.reports.report;
        ui.active = None;
        ui.export_is_draft = false;
        if ui.same_visit() {
            ui.status = Some(Status {
                pdf: None,
                year,
                tone: StatusTone::Error,
                message: message.clone(),
                notes: vec![],
                path: None,
                open_path: None,
                recovery: recovery.map(|(_, action)| action),
                quarantine,
                can_export_draft,
                actions: vec![],
            });
        }
        app.toast(
            ToastTone::Error,
            &title,
            Some(message),
            Some("report-export-error"),
        );
        return;
    }
    let path = r.data["file"]
        .as_str()
        .or_else(|| r.data["dir"].as_str())
        .unwrap_or("")
        .to_owned();
    let w = Written {
        fmt,
        year,
        path: path.clone(),
        payload: r.data.clone(),
    };
    if path.is_empty() || matches!(fmt, Fmt::Pdf | Fmt::WealthPdf | Fmt::SummaryPdf) {
        finish(app, w, Ok(None));
    } else {
        // `saveExportedFileAs`: the desktop asks where to keep a copy (the next poll has a `Tx`).
        app.reports.report.pending_save = Some(w);
    }
}

/// The Save As for a written export: a native Save dialog named after the managed file.
fn ask_save(w: Written, tx: &mut Tx) {
    let source = PathBuf::from(&w.path);
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    let mut options = FileDialogOptions {
        title: t("reports:files.saveDialogTitle"),
        file_name: Some(name),
        ..Default::default()
    };
    if source.is_file() {
        options = match source
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("pdf") => options.filter("PDF", &["pdf"]),
            Some("xlsx") => {
                options.filter(t("transactions:dashboard.export.formats.xlsx"), &["xlsx"])
            }
            Some("csv") => options.filter("CSV", &["csv"]),
            // The full report's CSV export: its tables in one ZIP.
            Some("zip") => options.filter("ZIP", &["zip"]),
            _ => options,
        };
    }
    tx.save_file(options, move |a: &mut App, result, _tx| {
        let answer = match result {
            Ok(Some(dest)) => save_copy(a, &source, &dest).map(Some),
            Ok(None) => Ok(None),
            Err(e) => Err(e.to_string()),
        };
        finish(a, w.clone(), answer);
    });
}

/// `state_root_for_data_root`: the book's root above its `data` folder.
fn state_root(app: &App) -> Option<PathBuf> {
    let data = app.data_root()?;
    Some(
        if data.file_name().and_then(|n| n.to_str()) == Some("data") {
            data.parent().map(Path::to_path_buf).unwrap_or(data)
        } else {
            data
        },
    )
}

/// A managed-export error in the UI language, with the OS error appended where it has one.
fn err(key: &str, e: impl std::fmt::Display) -> String {
    tr(
        &format!("reports:files.error.{key}"),
        &[("error", &e.to_string())],
    )
}

/// `validated_report_export_target`: an absolute path directly in the book's
/// `exports/reports` folder, naming a PDF/XLSX/CSV file, an Austrian CSV bundle folder or an
/// audit package folder (Reports and the exit-tax handoff share it).
pub(crate) fn managed(app: &App, path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(t("reports:files.error.notAbsolute"));
    }
    let root = state_root(app).ok_or_else(|| t("reports:files.error.noManagedFolder"))?;
    let managed = std::fs::canonicalize(root.join("exports").join("reports"))
        .map_err(|e| err("noManagedFolderDetail", e))?;
    let canonical = std::fs::canonicalize(path).map_err(|e| err("notFound", e))?;
    if canonical.parent() != Some(managed.as_path()) {
        return Err(t("reports:files.error.otherProject"));
    }
    let meta = canonical.metadata().map_err(|e| err("inspect", e))?;
    if !supported_target(&canonical, meta.is_file(), meta.is_dir()) {
        return Err(t("reports:files.error.unsupported"));
    }
    Ok(canonical)
}

/// `is_supported_report_export_target`: a `.pdf`/`.xlsx`/`.csv`/`.zip` file, or a folder named as an
/// Austrian CSV bundle or an audit package.
fn supported_target(path: &Path, is_file: bool, is_dir: bool) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if is_file {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        return matches!(ext.as_deref(), Some("pdf" | "xlsx" | "csv" | "zip"));
    }
    is_dir
        && ((name.starts_with("kassiber-austrian-e1kv-") && name.contains("-csv-"))
            || name.starts_with("kassiber-audit-package-"))
}

fn copy_dir(src: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists()
        && dest
            .read_dir()
            .map_err(|e| err("inspectDestination", e))?
            .next()
            .is_some()
    {
        return Err(t("reports:files.error.destinationNotEmpty"));
    }
    std::fs::create_dir_all(dest).map_err(|e| err("createDestination", e))?;
    for entry in std::fs::read_dir(src).map_err(|e| err("readSource", e))? {
        let entry = entry.map_err(|e| err("readEntry", e))?;
        let to = dest.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to).map_err(|e| err("saveEntry", e))?;
        }
    }
    Ok(())
}

/// A date or a revision in a name is not an explicit export format.
fn has_report_extension(dest: &Path) -> bool {
    dest.extension().is_some_and(|ext| {
        ["pdf", "csv", "xlsx", "zip"]
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

/// `save_exported_file_as`: copies the managed export to a destination outside the managed
/// folder (a file keeps a `.pdf`/`.xlsx`/`.csv`/`.zip` name; a bundle folder copies whole). The
/// export's check code goes beside the copy.
pub(crate) fn save_copy(app: &mut App, source: &Path, dest: &Path) -> Result<String, String> {
    let source = managed(app, source)?;
    let parent = dest
        .parent()
        .ok_or_else(|| t("reports:files.error.noParent"))?;
    std::fs::create_dir_all(parent).map_err(|e| err("createParent", e))?;
    let parent = std::fs::canonicalize(parent).map_err(|e| err("inspectParent", e))?;
    if source.parent().is_some_and(|m| parent.starts_with(m)) {
        return Err(t("reports:files.error.insideManaged"));
    }
    let completed;
    let dest = if source.is_file() && !has_report_extension(dest) {
        completed = dest.with_added_extension(source.extension().unwrap_or_default());
        // The native dialog did not ask about overwriting this different name.
        use crate::new_export::{SaveError, publish_new};
        match publish_new(
            &completed,
            |file| {
                let mut input = std::fs::File::open(&source)?;
                std::io::copy(&mut input, file).map(|_| ())
            },
            |dir| {
                #[cfg(unix)]
                std::fs::File::open(dir)?.sync_all()?;
                #[cfg(not(unix))]
                let _ = dir;
                Ok(())
            },
        ) {
            Ok(()) => {}
            Err(SaveError::DirectorySync) => {
                // Publication succeeded. Carry the check code just as for a confirmed write.
                app.toast(
                    ToastTone::Warning,
                    &t("reports:files.error.sync"),
                    None,
                    None,
                );
            }
            Err(SaveError::NotSaved(std::io::ErrorKind::AlreadyExists)) => {
                return Err(t("reports:files.error.exists"));
            }
            Err(SaveError::NotSaved(kind)) => return Err(err("save", std::io::Error::from(kind))),
        }
        completed.as_path()
    } else if source.is_file() {
        let ext = dest
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if ext.as_deref()
            != source
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
        {
            return Err(t("reports:files.error.extension"));
        }
        std::fs::copy(&source, dest).map_err(|e| err("save", e))?;
        dest
    } else {
        copy_dir(&source, dest)?;
        dest
    };
    crate::verify_qr::carry(app, &source, dest);
    Ok(dest.to_string_lossy().into_owned())
}

/// The export's outcome once the Save As answered (`Ok(None)`: cancelled, the managed file stays).
pub fn finish(app: &mut App, w: Written, answer: Result<Option<String>, String>) {
    let p = &w.payload;
    let filename = p["filename"]
        .as_str()
        .map(str::to_owned)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| basename(&w.path));
    let filename = if filename.is_empty() {
        "report".to_owned()
    } else {
        filename
    };
    let saved = match answer {
        Ok(saved) => saved.unwrap_or_else(|| w.path.clone()),
        Err(message) => {
            let ui = &mut app.reports.report;
            ui.active = None;
            ui.export_is_draft = false;
            if ui.same_visit() {
                ui.status = Some(Status {
                    pdf: None,
                    year: w.year,
                    tone: StatusTone::Error,
                    message: message.clone(),
                    notes: vec![],
                    path: Some(w.path.clone()),
                    open_path: Some(w.path.clone()),
                    recovery: None,
                    quarantine: None,
                    can_export_draft: None,
                    actions: vec![],
                });
            }
            app.toast(
                ToastTone::Error,
                &t("chrome:notifications.feedback.reportSaveFailed"),
                Some(message),
                Some("report-export-error"),
            );
            return;
        }
    };
    let mut warnings: Vec<String> = p["warnings"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if let Some(reasons) = p["draft_reasons"].as_array() {
        for r in reasons {
            if let Some(s) = r.as_str()
                && !warnings.iter().any(|w| w == s)
            {
                warnings.push(s.to_owned());
            }
        }
    }
    let is_draft = p["is_draft"].as_bool() == Some(true) || p["draft"].as_bool() == Some(true);
    let flagged = p["reconciled"].as_bool() == Some(false) || is_draft || !warnings.is_empty();
    let kept = saved == w.path;
    let pdf = if kept && matches!(w.fmt, Fmt::Pdf | Fmt::SummaryPdf | Fmt::WealthPdf) {
        let title = match w.fmt {
            Fmt::SummaryPdf => "reports:files.summary.title",
            Fmt::WealthPdf => "reports:files.wealth.title",
            _ => "reports:files.tax.title",
        };
        print::Receipt::report(
            app,
            &saved,
            title,
            app.reports.report.export_privacy,
            app.reports.report.export_contents,
            if w.fmt == Fmt::WealthPdf && p["missing_rates"] == true {
                Some("reports:print.savedMissingRates")
            } else if is_draft {
                Some("reports:print.savedDraft")
            } else {
                flagged.then_some("chrome:notifications.result.reportExported.notesTitle")
            },
        )
    } else {
        None
    };
    let ui = &mut app.reports.report;
    ui.active = None;
    ui.export_is_draft = false;
    let shown = ui.same_visit();
    if shown && (kept || flagged) {
        ui.status = Some(Status {
            pdf,
            year: w.year,
            tone: if flagged {
                StatusTone::Warning
            } else {
                StatusTone::Success
            },
            message: tr(
                if flagged {
                    "reports:files.savedWithNotes"
                } else {
                    "reports:files.saved"
                },
                &[("file", &filename)],
            ),
            notes: if flagged { warnings.clone() } else { vec![] },
            path: Some(saved.clone()).filter(|s| !s.is_empty()),
            open_path: kept.then(|| w.path.clone()).filter(|s| !s.is_empty()),
            recovery: None,
            quarantine: None,
            can_export_draft: None,
            actions: if kept {
                crate::toastopen::for_path(&w.path, true)
                    .into_iter()
                    .filter(|a| a.id != "open")
                    .collect()
            } else {
                crate::toastopen::for_path(&saved, false)
            },
        });
    }
    // `recordReportExported`: a Recent entry that opens Reports, and the toast.
    let file = {
        let b = basename(&saved);
        if b.is_empty() { filename.clone() } else { b }
    };
    let title = t(if flagged {
        "chrome:notifications.result.reportExported.notesTitle"
    } else {
        "chrome:notifications.result.reportExported.title"
    });
    let at = app.clock;
    app.shell.note(
        &title,
        Some(format!("{file} · {}", detail(p))),
        if flagged {
            ToastTone::Warning
        } else {
            ToastTone::Info
        },
        at,
    );
    // `toastopen`: Open / Show in Finder for the file just written (the managed one when the
    // Save As was cancelled).
    let tone = if flagged {
        ToastTone::Warning
    } else {
        ToastTone::Success
    };
    crate::toastopen::saved_toast(
        app,
        tone,
        &title,
        Some(file),
        Some("report-export"),
        &saved,
        kept,
    );
}

/// `handleOpenExport`: opens a managed export with the system's default app; only a failure
/// says so.
pub fn open_export(app: &mut App, path: &str) {
    // `toastopen`: the managed checks, then the shared runner (never spawns in tooling runs; a
    // failed open shows `reportOpenFailed`).
    crate::toastopen::open_managed(app, path);
}

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if app.reports.books.form.sale.is_some() {
        return super::books::on_key(app, ev, tx);
    }
    if matches!(ev.key, rune::Key::Escape) && app.reports.report.popup.is_some() {
        app.reports.report.popup = None;
        return true;
    }
    false
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    if waiting_for_journals(app) {
        if app.reports.report.journal_wait == JournalWait::TimedOut {
            return view::unavailable(tk, &t("journals:processing.reportTimeout"));
        }
        return super::ledger::common::inline_status(tk, t("journals:processing.phase.fallback"))
            .padding(tk.page_pad());
    }
    if app.reports.report.explain.is_some() {
        return extra::explanation_page(app, tk);
    }
    if let Some(page) = super::books::settings::optimisation::page(app, cx, tk, layer) {
        return page;
    }
    let body = view::page(app, cx, tk, layer);
    if app.reports.books.form.sale.is_some() {
        super::books::settings::mount(app, tk, layer);
    }
    body
}

// ---- Scenes ---------------------------------------------------------------------------------

fn open(a: &mut App, route: &str) {
    a.navigate(route);
    prime(a);
}

/// Runs an export headless and answers the Save As with "cancel" (the managed file stays).
fn scene_export(a: &mut App, fmt: Fmt) {
    open(a, "/reports");
    if waiting_for_journals(a) {
        eprintln!("report export scene timed out waiting for journal readiness");
        return;
    }
    export(a, fmt);
    if a.reports.report.active.is_none() {
        eprintln!("report export scene could not dispatch an export");
        return;
    }
    super::pump_until(a, |a| {
        a.reports.report.active.is_none() || a.reports.report.pending_save.is_some()
    });
    if let Some(w) = a.reports.report.pending_save.take() {
        finish(a, w, Ok(None));
    }
}

/// SYNTHETIC: rewrites the loaded read in place (the demo books are all generic and clean), so
/// the Austrian and not-ready layouts can be looked at without touching the book.
fn scene_patch(a: &mut App, f: impl FnOnce(&mut Value)) {
    open(a, "/reports");
    let key = a.reports.report.key();
    if let Some(Load::Ready(d)) = a.reports.report.reports.get_mut(&key) {
        f(d);
    }
}

fn scene_austrian(a: &mut App) {
    scene_patch(a, |d| {
        let gain = d["totals"]["gainLossEur"].as_f64().unwrap_or(0.0);
        d["jurisdictionCode"] = json!("AT");
        d["method"] = json!("moving_average_at");
        d["e1kvApplies"] = json!(true);
        d["kennzahlRows"] = json!([
            {"code": "172", "label": "Foreign ongoing crypto income", "form": "E 1kv", "amount": 0.0, "rowCount": 0},
            {"code": "174", "label": "Foreign realized crypto gains", "form": "E 1kv", "amount": gain, "rowCount": 74},
            {"code": "176", "label": "Foreign realized crypto losses", "form": "E 1kv", "amount": 0.0, "rowCount": 0},
            {"code": "801", "label": "Altbestand speculation gains", "form": "E 1", "amount": 0.0, "rowCount": 0},
        ]);
        d["indicativeTax"] = json!({
            "rate": "0.275",
            "estimatedTaxEurCents": (gain * 27.5).round(),
            "progressiveRateAmountsEurCents": {},
            "notes": [crate::i18n::t_in("reports:rules.estimate", crate::i18n::Lang::En)],
        });
    });
}

/// A quarantine-blocked export, as the daemon reports one (the demo book has none).
fn scene_blocked(a: &mut App) {
    open(a, "/reports");
    let year = effective_year(a).unwrap_or(2025);
    a.reports.report.status = Some(Status {
        pdf: None,
        year,
        tone: StatusTone::Error,
        message: "Year handoff blocked: 2 transactions are quarantined.".into(),
        notes: vec![],
        path: None,
        open_path: None,
        actions: vec![],
        can_export_draft: Some(Draft {
            fmt: Fmt::YearHandoff,
            full: false,
            cover: None,
        }),
        recovery: None,
        quarantine: Some(Quarantine {
            count: 2,
            causes: 2,
            rows: vec![
                json!({"transaction_id": "5f0db9cd8a1b2c3d4e5f60718293a4b5c6d7e8f9", "wallet": "Spending", "occurred_at": "2025-03-02T10:00:00Z", "reason": "missing_spot_price"}),
                json!({"transaction_id": "ef6b457e9a8b7c6d5e4f30211203f4e5d6c7b8a9", "wallet": "Treasury", "occurred_at": "2025-04-11T08:15:00Z", "reason": "ownership_transfer_source_missing"}),
            ],
        }),
    });
}

pub const SCENES: &[super::Scene] = &[
    // SYNTHETIC (see `scene_patch`): an Austrian E 1kv year.
    ("reports-reports-at", scene_austrian),
    // SYNTHETIC: customer payments, a refund, and one whose payment is no customer payment.
    ("reports-reports-customers", |a| {
        scene_austrian(a);
        scene_patch(a, |d| {
            d["customers"] = json!({
                "receivedEur": 18_420.5, "refundedEur": 312.4, "netEur": 18_108.1,
                "payments": {"count": 214, "transactionIds": null},
                "refunds": {"count": 3, "transactionIds": ["a", "b", "c"]},
                "withoutRevenue": {"count": 1, "transactionIds": ["d"]},
            });
        });
    }),
    ("reports-reports-at-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
    }),
    // SYNTHETIC: journals stale and two rows held, so the readiness tile and "Provisional" show.
    ("reports-reports-not-ready", |a| {
        scene_patch(a, |d| {
            d["status"]["needsJournals"] = json!(true);
            d["status"]["quarantines"] = json!(2);
        })
    }),
    ("reports-reports-formats", |a| {
        open(a, "/reports");
        a.reports.report.dialog = Some(Fmt::Pdf);
    }),
    ("reports-reports", |a| open(a, "/reports")),
    ("reports-proof-report", |a| {
        open(a, "/reports");
        super::compare::scene(a, json!({"kind": "report"}), json!({}));
    }),
    ("reports-proof-form", |a| {
        open(a, "/reports");
        super::compare::scene(a, json!({"kind": "report", "year": 2025}), json!({}));
    }),
    ("reports-proof-funds", |a| {
        open(a, "/reports");
        super::compare::scene(
            a,
            json!({"kind": "funds", "deposit": "5a".repeat(32), "chain": {"network": "mainnet"}}),
            json!({"sats": 1_000_000_000_u64, "transactions": 12, "origins": 2, "stated": 1, "open": 0, "since": 2019}),
        );
    }),
    ("reports-pdf-tax", |a| {
        open(a, "/reports");
        print::prime(a, Fmt::Pdf);
    }),
    ("reports-pdf-summary", |a| {
        open(a, "/reports");
        print::prime(a, Fmt::SummaryPdf);
    }),
    ("reports-pdf-wealth", |a| {
        open(a, "/reports");
        print::prime(a, Fmt::WealthPdf);
    }),
    ("reports-reports-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open(a, "/reports");
    }),
    ("reports-reports-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, "/reports");
    }),
    ("reports-reports-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        open(a, "/reports");
    }),
    ("reports-reports-2022", |a| open(a, "/reports?year=2022")),
    ("reports-reports-year", |a| {
        open(a, "/reports");
        a.reports.report.popup = Some(Popup::Year);
    }),
    ("reports-reports-summary", |a| {
        open(a, "/reports");
        a.reports.report.dialog = Some(Fmt::SummaryPdf);
    }),
    ("reports-wealth-options", |a| {
        open(a, "/reports");
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.wealth.as_of = "2025-12-31".into();
    }),
    // SYNTHETIC: Austrian book in German with the point-in-time wealth statement open
    // and minimal-disclosure mode enabled.
    ("reports-wealth-at-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        a.reports.report.include_identifiers = false;
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.wealth.as_of = "2025-12-31".into();
    }),
    // SYNTHETIC: the same with the cutoff-date calendar dropdown open on December 2025.
    ("reports-wealth-cal-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        a.reports.report.include_identifiers = false;
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.wealth.as_of = "2025-12-31".into();
        a.reports.report.wealth.month = (2025, 11);
        a.reports.report.popup = Some(Popup::WealthDate);
    }),
    // SYNTHETIC: the calendar's month grid.
    ("reports-wealth-cal-months-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.wealth.as_of = "2025-12-31".into();
        a.reports.report.wealth.month = (2025, 11);
        a.reports.report.wealth.cal_view = CalView::Months;
        a.reports.report.popup = Some(Popup::WealthDate);
    }),
    // SYNTHETIC: the calendar's 12-year grid (scales across 10+ years in one click).
    ("reports-wealth-cal-years-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        a.reports.report.include_identifiers = false;
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.wealth.as_of = "2025-12-31".into();
        a.reports.report.wealth.month = (2025, 11);
        a.reports.report.wealth.cal_view = CalView::Years;
        a.reports.report.popup = Some(Popup::WealthDate);
    }),
    // SYNTHETIC: the wealth statement's wallet checklist open.
    ("reports-wealth-wallets-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        a.reports.report.dialog = Some(Fmt::WealthPdf);
        a.reports.report.popup = Some(Popup::WealthWallets);
    }),
    ("reports-reports-audit", |a| {
        open(a, "/reports");
        a.reports.report.dialog = Some(Fmt::AuditPackage);
    }),
    ("reports-reports-audit-scope", |a| {
        open(a, "/reports");
        a.reports.report.dialog = Some(Fmt::AuditPackage);
        a.reports.report.popup = Some(Popup::AuditScope);
    }),
    ("reports-reports-narrow", |a| open(a, "/reports")),
    // Writes the bookkeeping handoff into the book's exports folder (disposable book only).
    ("reports-reports-exported", |a| {
        scene_export(a, Fmt::YearHandoff)
    }),
    // SYNTHETIC: a quarantine-blocked export, as the daemon reports one (the demo book has none).
    ("reports-reports-blocked", scene_blocked),
    ("reports-sources-blocked", |a| {
        scene_blocked(a);
        if let Some(s) = a.reports.report.status.as_mut() {
            s.message = t("reports:files.error.refresh");
            s.recovery = Some(Recovery::Sources(vec!["Cold Storage".into()]));
            s.quarantine = None;
        }
    }),
    // SYNTHETIC (as above) with amounts hidden: the quarantined ids blur and show no hover.
    ("reports-reports-blocked-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        scene_blocked(a);
    }),
    // SYNTHETIC: Austrian book in German with a blocked export and "Als Entwurf exportieren".
    ("reports-draft-blocked-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_austrian(a);
        let year = effective_year(a).unwrap_or(2025);
        a.reports.report.status = Some(Status {
            pdf: None,
            year,
            tone: StatusTone::Error,
            message: "Year handoff blocked: 2 transactions are quarantined.".into(),
            notes: vec![],
            path: None,
            open_path: None,
            actions: vec![],
            can_export_draft: Some(Draft {
                fmt: Fmt::YearHandoff,
                full: false,
                cover: None,
            }),
            recovery: None,
            quarantine: Some(Quarantine {
                count: 2,
                causes: 2,
                rows: vec![
                    json!({"transaction_id": "5f0db9cd8a1b2c3d4e5f60718293a4b5c6d7e8f9", "wallet": "Spending", "occurred_at": "2025-03-02T10:00:00Z", "reason": "missing_spot_price"}),
                    json!({"transaction_id": "ef6b457e9a8b7c6d5e4f30211203f4e5d6c7b8a9", "wallet": "Treasury", "occurred_at": "2025-04-11T08:15:00Z", "reason": "ownership_transfer_source_missing"}),
                ],
            }),
        });
    }),
    // The capital-gain explanation for the current year's first lot.
    ("reports-reports-explain", |a| {
        open(a, "/reports");
        let reference = a
            .reports
            .report
            .current()
            .and_then(Load::ready)
            .and_then(|d| d["lots"].get(0))
            .map(|l| l["explanationReference"].clone());
        if let Some(r) = reference {
            open(
                a,
                &format!("/reports?result={}", model::encode(&r.to_string())),
            );
        }
    }),
];

#[cfg(test)]
mod transient_tests {
    use super::*;

    #[test]
    fn report_details_are_collapsed_on_a_new_visit() {
        let mut ui = Ui::default();
        assert!(!ui.show_rules && !ui.show_journal_breakdown);
        ui.show_rules = true;
        ui.show_journal_breakdown = true;
        ui.leave();
        assert!(!ui.show_rules && !ui.show_journal_breakdown);
    }

    /// A refresh that fails after a good read shows the failure, not the old figures as current.
    #[test]
    fn a_failed_refresh_replaces_the_shown_report() {
        let mut app = crate::app::tests::quiet_app();
        app.reports
            .report
            .reports
            .insert(2025, Load::Ready(json!({ "year": 2025 })));
        app.reports.report.queue.push_back(Some(2025));
        let failed = Reply {
            kind: "ui.reports.capital_gains".into(),
            data: Value::Null,
            error: Some("journals are stale".into()),
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "reports.report.cg", &failed);
        assert!(matches!(
            app.reports.report.reports.get(&2025),
            Some(Load::Failed(_))
        ));
    }

    fn finish_entry(app: &mut App, profile: &str) {
        use crate::app::tests::{answer, drop_answers, inject};
        let kind = "ui.profiles.snapshot";
        let id = inject(app, kind, "app.profiles");
        answer(
            app,
            &id,
            kind,
            json!({"activeProfileId":profile,"activeWorkspaceId":"w"}),
        );
        app.pump();
        app.busy.syncing = true;
        step(app);
        assert!(waiting_for_journals(app));
        assert!(app.reports.report.reports.is_empty());
        app.busy.syncing = false;
        step(app);
        drop_answers(app);
        let kind = "ui.workspace.health";
        let interrupted = app
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        app.busy.syncing = true;
        answer(app, &interrupted, kind, Value::Null);
        app.pump();
        step(app);
        assert!(waiting_for_journals(app));
        assert!(app.reports.report.reports.is_empty());
        app.busy.syncing = false;
        step(app);
        drop_answers(app);
        let id = app
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        answer(
            app,
            &id,
            kind,
            json!({"workspace":{"id":"w"},"profile":{"id":profile},"journals":{"needs_processing":false}}),
        );
        app.pump();
        step(app);
        assert!(!waiting_for_journals(app));
    }

    #[test]
    fn slow_journals_show_a_timeout_without_releasing_stale_figures() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/reports".into());
        app.busy.processing = true;
        let mut wait = JournalWait::default();
        assert!(wait.update(waiting_for_journals(&app), 10.0));
        assert!(!wait.update(true, 49.9));
        assert!(wait.update(true, 50.0));
        assert!(wait == JournalWait::TimedOut);
        assert!(!wait.update(true, 90.0));
        app.reports.report.journal_wait = wait;
        step(&mut app);
        assert!(waiting_for_journals(&app));
        assert!(app.reports.report.reports.is_empty());
        app.busy.processing = false;
        finish_entry(&mut app, "p");
        assert!(wait.update(waiting_for_journals(&app), 91.0));
        assert!(wait == JournalWait::Idle);
        assert!(app.reports.report.current().is_some());
        app.reports.report.leave();
        assert!(app.reports.report.journal_wait == JournalWait::Idle);
    }

    #[test]
    fn priming_drives_report_reads_after_the_last_health_reply() {
        use crate::app::tests::{answer, drop_answers, inject};
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/reports?year=2025".into());
        let kind = "ui.profiles.snapshot";
        let id = inject(&mut app, kind, "app.profiles");
        answer(
            &mut app,
            &id,
            kind,
            json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
        );
        app.pump();
        step(&mut app);
        drop_answers(&mut app);
        let kind = "ui.workspace.health";
        let id = app
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        answer(
            &mut app,
            &id,
            kind,
            json!({"workspace":{"id":"w"},"profile":{"id":"p"},"journals":{"needs_processing":false}}),
        );
        prime(&mut app);
        assert_eq!(app.reports.report.year, Some(2025));
        assert!(
            app.sent
                .iter()
                .any(|(k, _)| k == "ui.reports.capital_gains")
        );
        assert!(app.pending.is_empty());
    }

    /// Another book opens (outside a session start) while the old book's year is being read,
    /// and the page reads the same year of the new one: the old figures never show as the new
    /// book's, and the new read lands.
    #[test]
    fn a_book_switch_drops_the_old_books_report() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/reports".into());
        let reply = |data: Value| Reply {
            kind: "ui.reports.capital_gains".into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            reply(json!({ "activeProfileId": "b" })),
        );
        app.reports.report.book = Some("a".into());
        app.reports.report.queue.push_back(Some(0));
        step(&mut app);
        assert!(waiting_for_journals(&app));
        finish_entry(&mut app, "b");
        on_reply(
            &mut app,
            "reports.report.cg",
            &reply(json!({ "book": "a" })),
        );
        assert!(matches!(
            app.reports.report.reports.get(&0),
            Some(Load::Loading)
        ));
        on_reply(
            &mut app,
            "reports.report.cg",
            &reply(json!({ "book": "b" })),
        );
        match app.reports.report.reports.get(&0) {
            Some(Load::Ready(v)) => assert_eq!(v["book"], "b"),
            _ => panic!("the new book's report lands"),
        }
    }

    /// The core's readiness verdict is read with the report and again after a book refresh;
    /// an answer asked for another book does not land.
    #[test]
    fn the_core_readiness_is_read_per_book() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/reports".into());
        app.reports.report.book = Some("a".into());
        step(&mut app);
        assert!(waiting_for_journals(&app));
        finish_entry(&mut app, "a");
        assert!(matches!(app.reports.report.blockers, Load::Loading));
        assert_eq!(app.reports.report.asked.blockers.len(), 1);
        let reply = |data: Value| Reply {
            kind: "ui.report.blockers".into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reports.report.book = Some("b".into());
        on_reply(
            &mut app,
            "reports.report.blockers",
            &reply(json!({"ready": true, "blockers": []})),
        );
        assert!(matches!(app.reports.report.blockers, Load::Loading));
        app.reports
            .report
            .asked
            .blockers
            .push_back(Some("b".into()));
        on_reply(
            &mut app,
            "reports.report.blockers",
            &reply(json!({"ready": false, "blockers": [{"title": "t"}]})),
        );
        match &app.reports.report.blockers {
            Load::Ready(v) => assert_eq!(v["ready"], false),
            _ => panic!("the current book's answer lands"),
        }
        on_any_reply(&mut app, "app.overview", &reply(Value::Null));
        assert!(
            !app.reports.report.blockers_requested,
            "a refresh reads it again"
        );
    }

    #[test]
    fn wealth_defaults_to_elapsed_dates_and_respects_the_calendar_pick() {
        let mut ui = Ui::default();
        assert_eq!(resolved_wealth_date(&ui, 2001), "2001-12-31");
        assert_eq!(resolved_wealth_date(&ui, 9999), today_iso());
        ui.wealth.as_of = "2100-05-01".into();
        assert_eq!(resolved_wealth_date(&ui, 2001), "2100-05-01");
    }

    #[test]
    fn revisit_retries_a_failed_wallet_read_before_allowing_exports() {
        let mut ui = Ui {
            wallets_requested: true,
            wallet_error: true,
            ..Ui::default()
        };
        ui.leave();
        assert!(!ui.wallets_requested);
        assert!(!ui.valid_selection(Fmt::SummaryPdf));
        assert!(!ui.valid_selection(Fmt::WealthPdf));
    }

    #[test]
    fn late_wallet_failure_retries_once_on_the_next_visit() {
        use crate::app::tests::{answer, answer_error, drop_answers, quiet_app};
        for success in [false, true] {
            let mut app = quiet_app();
            app.route = crate::app::Route("/reports".into());
            app.reports.report.journal_entry_started = true;
            step(&mut app);
            drop_answers(&mut app);
            let kind = "ui.wallets.list";
            let id = app
                .pending
                .iter()
                .find(|(_, (_, k, _))| k == kind)
                .unwrap()
                .0
                .clone();
            app.reports.report.leave();
            app.route = crate::app::Route("/overview".into());
            if success {
                answer(&mut app, &id, kind, json!({"wallets":[{"id":"a"}]}));
            } else {
                answer_error(&mut app, &id, json!({"code":"busy","message":"Busy"}));
            }
            app.pump();
            app.route = crate::app::Route("/reports".into());
            app.reports.report.journal_entry_started = true;
            step(&mut app);
            // The quiet transport fails any retry. Later polls must not keep trying.
            app.pump();
            step(&mut app);
            assert_eq!(
                app.sent.iter().filter(|(k, _)| k == kind).count(),
                if success { 1 } else { 2 }
            );
            for fmt in [Fmt::SummaryPdf, Fmt::WealthPdf] {
                assert_eq!(app.reports.report.valid_selection(fmt), success);
            }
        }
    }

    #[test]
    fn losing_wallets_cannot_silently_widen_either_export() {
        let mut ui = Ui::default();
        let wallet = |id: &str| WalletChoice {
            id: id.into(),
            label: id.into(),
            chain: String::new(),
        };
        ui.update_wallets(vec![wallet("a"), wallet("b")]);
        ui.summary_wallets = vec!["a".into()];
        ui.wealth.wallets = vec!["b".into()];
        ui.update_wallets(vec![wallet("b")]);
        assert!(!ui.valid_selection(Fmt::SummaryPdf));
        assert!(ui.valid_selection(Fmt::WealthPdf));
        assert_eq!(
            request(&ui, Fmt::WealthPdf, 2025, true, false).1["wallets"],
            json!(["b"])
        );
        ui.update_wallets(vec![]);
        ui.update_wallets(vec![wallet("c"), wallet("a")]);
        for fmt in [
            Fmt::SummaryPdf,
            Fmt::WealthPdf,
            Fmt::WealthXlsx,
            Fmt::WealthCsv,
        ] {
            assert!(!ui.valid_selection(fmt));
        }
        ui.summary_wallets.push("c".into());
        assert!(ui.valid_selection(Fmt::SummaryPdf));
        assert!(!ui.valid_selection(Fmt::WealthPdf));
    }

    #[test]
    fn all_years_requires_an_explicit_scope_change_for_annual_forms() {
        let mut ui = Ui::default();
        for fmt in [Fmt::Pdf, Fmt::Csv, Fmt::Xlsx] {
            let (kind, args) = request(&ui, fmt, 2025, true, false);
            assert!(!supports_totals(kind));
            assert_eq!(args["year"], 2025);
            ui.full_report = true;
            let (kind, args) = request(&ui, fmt, 2025, true, false);
            assert!(supports_totals(kind));
            assert!(args.get("year").is_none());
            assert_eq!(args["privacy_mode"], true);
            ui.export_full_report = supports_totals(kind);
            ui.full_report = false;
            let (retry, draft) = request(&ui, fmt, 2025, true, true);
            assert_eq!(retry, kind);
            assert_eq!(draft["draft"], true);
            assert!(draft.get("year").is_none());
            // Another refusal's draft keeps its own scope.
            let mut app = crate::app::tests::quiet_app();
            for full in [true, false] {
                app.reports.report.export_full_report = !full;
                Draft {
                    fmt,
                    full,
                    cover: None,
                }
                .select(&mut app);
                let (kind, _) = request(&app.reports.report, fmt, 2025, true, true);
                assert_eq!(supports_totals(kind), full);
            }
            ui.leave();
            assert!(!ui.full_report);
        }
    }

    /// Chosen for one save, and only where the totals can be proven. Hidden names do not matter.
    #[test]
    fn a_proof_is_opt_in_for_one_final_full_report() {
        for (ready, available) in [(true, true), (false, true), (true, false)] {
            let mut ui = Ui {
                blockers: Load::Ready(json!({"ready":ready, "proof":available})),
                year: Some(2025),
                ..Default::default()
            };
            let form = "ui.reports.export_austrian_e1kv_pdf";
            assert_eq!(can_prove(&ui, form, false), ready && available);
            ui.year = Some(2021);
            assert!(!can_prove(&ui, form, false));
            ui.year = Some(2025);
            for fmt in [
                Fmt::Pdf,
                Fmt::Xlsx,
                Fmt::Csv,
                Fmt::SummaryPdf,
                Fmt::YearHandoff,
            ] {
                for (draft, austrian, chosen) in [
                    (false, false, true),
                    (false, false, false),
                    (true, false, true),
                    (false, true, true),
                ] {
                    ui.include_proof = chosen;
                    let (kind, mut args) = request(&ui, fmt, 2025, austrian, draft);
                    apply_proof_options(&mut ui, kind, draft, &mut args);
                    let full = match fmt {
                        Fmt::Pdf => true,
                        Fmt::Xlsx | Fmt::Csv => !austrian,
                        _ => false,
                    };
                    let proven = ready && available && chosen && full && !draft;
                    assert_eq!(args["proof"] == true, proven);
                    assert!(!ui.include_proof);
                }
            }
        }
    }

    #[test]
    fn the_summary_export_sends_the_pages_tax_year_not_utc_bounds() {
        let mut ui = Ui::default();
        assert_eq!(
            request(&ui, Fmt::SummaryPdf, 2024, false, false).1["privacy_mode"],
            true
        );
        ui.include_identifiers = true;
        let (kind, args) = request(&ui, Fmt::SummaryPdf, 2024, false, false);
        assert_eq!(kind, "ui.reports.export_summary_pdf");
        assert_eq!(
            args,
            json!({"year": 2024, "include_snapshot": true, "wallets":[]})
        );
        // A wallet pick and the cover choice ride along; still no hand-built range.
        ui.wallets = Some(vec![
            WalletChoice {
                id: "a".into(),
                label: "A".into(),
                chain: "bitcoin".into(),
            },
            WalletChoice {
                id: "b".into(),
                label: "B".into(),
                chain: "bitcoin".into(),
            },
        ]);
        ui.summary_wallets = vec!["b".into()];
        ui.no_cover = true;
        let (_, args) = request(&ui, Fmt::SummaryPdf, 2025, true, false);
        assert_eq!(
            args,
            json!({"year": 2025, "include_snapshot": false, "wallets": ["b"]})
        );
        // Draft retry forwards `draft: true`.
        let (kind, args) = request(&ui, Fmt::YearHandoff, 2025, true, true);
        assert_eq!(kind, "ui.reports.export_year_handoff");
        assert_eq!(args, json!({"year": 2025, "draft": true}));
        // Wealth statement forwards as_of, include_regime, include_valuation and wallet subset.
        ui.wealth.as_of = "2025-12-31".into();
        ui.wealth.wallets = vec!["b".into()];
        let (kind, args) = request(&ui, Fmt::WealthPdf, 2025, true, false);
        assert_eq!(kind, "ui.reports.export_wealth_pdf");
        assert_eq!(
            args,
            json!({
                "as_of": "2025-12-31",
                "include_regime": true,
                "include_valuation": true,
                "include_wallets": true,
                "wallets": ["b"]
            })
        );
        // Minimal-disclosure toggle forwards `privacy_mode: true` to report exports (not audit package).
        ui.include_identifiers = false;
        let (kind, args) = request(&ui, Fmt::Pdf, 2025, true, false);
        assert_eq!(kind, "ui.reports.export_austrian_e1kv_pdf");
        assert_eq!(
            args,
            json!({"year": 2025, "include_snapshot": false, "privacy_mode": true})
        );
        ui.austrian_holdings = true;
        let (_, args) = request(&ui, Fmt::Pdf, 2025, true, false);
        assert_eq!(args["include_snapshot"], true);
        // The other formats and the full report have no such choice.
        for (fmt, austrian) in [(Fmt::Xlsx, true), (Fmt::Csv, true), (Fmt::Pdf, false)] {
            let (_, args) = request(&ui, fmt, 2025, austrian, false);
            assert!(args.get("include_snapshot").is_none());
        }
        let (kind, args) = request(&ui, Fmt::YearHandoff, 2025, true, false);
        assert_eq!(kind, "ui.reports.export_year_handoff");
        assert_eq!(args, json!({"year": 2025, "privacy_mode": true}));
        let (_, args) = request(&ui, Fmt::WealthPdf, 2025, true, false);
        assert_eq!(args["privacy_mode"], json!(true));
        let (_, args) = request(&ui, Fmt::AuditPackage, 2025, true, false);
        assert!(args.get("privacy_mode").is_none());
    }
}

#[cfg(test)]
mod export_target_tests {
    /// A full report's CSV export is one ZIP of its tables: it can be opened and saved.
    #[test]
    fn blocked_export_uses_only_local_copy_and_source_labels() {
        let data = serde_json::json!({"code":"report_freshness_blocked","message":"untrusted","details":{"sources":[{"source_label":"Wallet A","last_error_code":"secret"}]}});
        let (key, action) = super::recovery(&data).unwrap();
        assert_eq!(key, "reports:files.error.refresh");
        assert!(matches!(action,super::Recovery::Sources(labels) if labels==["Wallet A"]));
        assert!(matches!(
            super::recovery(&serde_json::json!({"code":"custody_quantity_unresolved"})),
            Some((_, super::Recovery::Review))
        ));
    }
    #[test]
    fn a_report_zip_is_a_supported_target() {
        let p = std::path::Path::new("/x/kassiber-report-2026.zip");
        assert!(super::supported_target(p, true, false));
        assert!(!super::supported_target(
            std::path::Path::new("/x/a.sh"),
            true,
            false
        ));
    }
}
