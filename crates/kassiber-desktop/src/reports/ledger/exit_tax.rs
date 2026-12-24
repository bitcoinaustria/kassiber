//! Exit tax: the Wegzugsbesteuerung "what if I left now" estimate, laid out as its sibling
//! report pages (Reports, Journals). The header holds the question's inputs, the departure day
//! (the shared calendar, `crate::ui::date_picker`) and the destination class (a segmented
//! choice), which pick the `ui.reports.exit_tax_preview` read. The answer follows as stat tiles
//! (the estimated tax, the gain it is levied on, what stays out, when it is collected), a notice
//! naming what keeps it incomplete, a bar of where the market value sits (tax-free, basis, gain,
//! tax; one orange/emerald scheme shared with the regime tags and tile glyphs), the
//! deemed-disposal lots and wallet holdings, and a side column with the Steuerberater handoff (PDF with an optional copy, XLSX with Save As), the
//! basis it rests on (country, method, departure zone, collection rule, prices) and the core's
//! assumptions. The screen does no tax math. Its copy lives under `overview:exitTax`,
//! including translations of known assumptions and the review gate.

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use rune::{Color, Cx, El, FileDialogOptions, KeyEvent, Tx, col, el, row, text};
use serde_json::{Value, json};

use super::common::{self as c, Col, sens, tnum};
use crate::app::{App, Load, Reply, ToastTone};
use crate::i18n::{Lang, lang, t, tc, tr};
use crate::icons as I;
use crate::reports::report::print;
use crate::theme::Tk;
use crate::txdetail::widgets::{self as w, Size, Variant};
use crate::ui::date_picker;
use crate::ui::table::EDGE;
use crate::ui::{ic, surface};

/// The destination classes the preview takes, with their short (segment) and full label keys.
const DESTINATIONS: [(&str, &str, &str); 2] = [
    (
        "eu_eea",
        "overview:exitTax.destination.euEeaShort",
        "overview:exitTax.destination.euEea",
    ),
    (
        "third_country",
        "overview:exitTax.destination.thirdCountryShort",
        "overview:exitTax.destination.thirdCountry",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tone {
    Success,
    Error,
}

/// `ExitTaxExportStatus`.
#[derive(Clone, Debug)]
pub struct ExportStatus {
    pub(crate) pdf: Option<print::Receipt>,
    pub tone: Tone,
    pub message: String,
    pub path: Option<String>,
    /// `toastopen`: Show in Finder for the file the message names (beside the card's Open).
    pub actions: Vec<crate::toastopen::ToastAction>,
}

pub struct ExitUi {
    /// The picked departure day (`yyyy-mm-dd`); empty = the core's current civil day.
    pub date: String,
    pub destination: String,
    /// Preview reads by their args (`JSON`), as the query cache keys them.
    pub cache: HashMap<String, Load<Value>>,
    /// Keys whose cached answer is stale (re-read, still shown meanwhile).
    stale: Vec<String>,
    /// Preview requests in flight, in send order (the daemon answers in order). None: asked
    /// before a book switch, dropped when it answers.
    queue: VecDeque<Option<String>>,
    /// The departure day's calendar while it is open.
    pub picker: Option<date_picker::PickerState>,
    /// The what-if BTC price (a decimal string in the book's currency) the preview values every
    /// BTC and Liquid BTC holding at; None = market quotes. Exports never carry it.
    pub assumed: Option<String>,
    /// The custom what-if price as typed.
    pub price: rune::TextEdit,
    /// The typed price could not be read.
    pub price_invalid: bool,
    /// `ui.rates.latest`, asked from the missing-price notice, in flight.
    fetching: bool,
    basis_open: bool,
    include_pdf_identifiers: bool,
    hidden_by_preview: bool,
    export_privacy: bool,
    proof: bool,
    pub active_export: Option<&'static str>,
    pub status: Option<ExportStatus>,
    /// A written export waiting for its Save As dialog: (format, managed path).
    pending_save: Option<(&'static str, String)>,
}

impl Default for ExitUi {
    fn default() -> Self {
        ExitUi {
            date: String::new(),
            destination: "eu_eea".into(),
            cache: HashMap::new(),
            stale: vec![],
            queue: VecDeque::new(),
            picker: None,
            assumed: None,
            price: rune::TextEdit::new(""),
            price_invalid: false,
            fetching: false,
            basis_open: false,
            include_pdf_identifiers: false,
            hidden_by_preview: false,
            export_privacy: true,
            proof: false,
            active_export: None,
            status: None,
            pending_save: None,
        }
    }
}

impl ExitUi {
    /// Leaving `/exit-tax`: the departure day, destination, what-if price, calendar and the
    /// export strip start over. The preview cache, a running export and a price fetch stay.
    pub fn leave(&mut self) {
        let k = std::mem::take(self);
        *self = ExitUi {
            cache: k.cache,
            stale: k.stale,
            queue: k.queue,
            active_export: k.active_export,
            export_privacy: k.export_privacy,
            pending_save: k.pending_save,
            fetching: k.fetching,
            ..ExitUi::default()
        };
    }

    /// Another book: everything starts over, but the previews still out keep their place, so
    /// their answers are not cached as the new book's (the args do not name the book).
    pub fn switch_book(&mut self) {
        let queue = self.queue.iter().map(|_| None).collect();
        *self = ExitUi {
            queue,
            ..ExitUi::default()
        };
    }

    /// A refresh: what is shown stays up while it is re-read, and previews already out answer
    /// for the book before the refresh, so their answers are dropped and asked again.
    pub fn invalidate(&mut self) {
        self.queue.iter_mut().for_each(|k| *k = None);
        self.cache.retain(|_, v| matches!(v, Load::Ready(_)));
        self.stale = self.cache.keys().cloned().collect();
    }

    fn today_key(&self) -> String {
        json!({"destination": self.destination}).to_string()
    }

    /// The preview at market quotes for the chosen day and destination.
    fn market_key(&self) -> String {
        if self.date.is_empty() {
            self.today_key()
        } else {
            json!({"departure_date": self.date, "destination": self.destination}).to_string()
        }
    }

    /// The preview the page shows: [`Self::market_key`], with the what-if price when one is set.
    fn preview_key(&self) -> String {
        match &self.assumed {
            None => self.market_key(),
            Some(price) => {
                let mut args: Value = serde_json::from_str(&self.market_key()).unwrap_or(json!({}));
                args["assumed_btc_price"] = json!(price);
                args.to_string()
            }
        }
    }

    /// The market BTC price on the chosen day, from the market-quote preview (the what-if
    /// presets are shares of it); None while unread or unpriced.
    fn market_price(&self) -> Option<f64> {
        let r = self.cache.get(&self.market_key()).and_then(Load::ready)?;
        r["fmvSource"].as_array()?.iter().find_map(|q| {
            let bitcoin = q["asset"].as_str().is_some_and(is_bitcoin);
            let quoted = !matches!(q["source"].as_str(), Some("missing" | "assumed"));
            q["rate"].as_f64().filter(|_| bitcoin && quoted)
        })
    }

    fn report(&self) -> Option<&Value> {
        self.cache.get(&self.preview_key()).and_then(Load::ready)
    }
}

/// Whether the core values `asset` as Bitcoin, at the what-if price: on-chain and Liquid BTC
/// (`kassiber_store::assets::is_bitcoin`), narrower than custody's exchange spellings.
fn is_bitcoin(asset: &str) -> bool {
    matches!(
        asset.trim().to_ascii_uppercase().as_str(),
        "BTC" | "LBTC" | "L-BTC"
    )
}

// ---- Loading ------------------------------------------------------------------------------

fn want(app: &mut App, key: String) -> bool {
    let ui = &mut app.reports.ledger.exit;
    let fresh = !ui.cache.contains_key(&key);
    let stale = ui.stale.contains(&key);
    if (!fresh && !stale) || ui.queue.iter().flatten().any(|k| *k == key) {
        return false;
    }
    ui.stale.retain(|k| k != &key);
    if fresh {
        ui.cache.insert(key.clone(), Load::Loading);
    }
    ui.queue.push_back(Some(key.clone()));
    let args: Value = serde_json::from_str(&key).unwrap_or(Value::Null);
    app.send(
        "ui.reports.exit_tax_preview",
        args,
        "reports.ledger.exit.preview",
    );
    true
}

fn step(app: &mut App) -> bool {
    let today = app.reports.ledger.exit.today_key();
    let market = app.reports.ledger.exit.market_key();
    let preview = app.reports.ledger.exit.preview_key();
    // The market preview stays read under a what-if price: its quote sizes the presets.
    want(app, today) | want(app, market) | want(app, preview)
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let changed = step(app);
    if let Some((fmt, path)) = app.reports.ledger.exit.pending_save.take() {
        ask_save(app, fmt, path, tx);
    }
    changed
}

pub fn prime(app: &mut App) {
    step(app);
    crate::reports::pump_until(app, |a| a.reports.ledger.exit.queue.is_empty());
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "reports.ledger.exit.preview" => {
            let ui = &mut app.reports.ledger.exit;
            let Some(Some(key)) = ui.queue.pop_front() else {
                return;
            };
            let load = match &r.error {
                Some(e) => Load::Failed(e.clone()),
                None if r.data.is_object() => Load::Ready(r.data.clone()),
                // Empty: the view says "Unknown error." in the reader's language.
                None => Load::Failed(String::new()),
            };
            // A failed re-read replaces the shown estimate: a liability the book no longer
            // produces must not stay up as current.
            ui.cache.insert(key, load);
            // The daemon may rebuild journals before this estimate. Refresh
            // stale shell reads without changing the report's book generation
            // or assuming that a successful estimate makes the book current.
            if r.error.is_none()
                && r.data["status"]["needsJournals"] == false
                && ui.queue.is_empty()
                && (app
                    .badges
                    .as_ref()
                    .is_some_and(|b| b.journals_needs_processing)
                    || app.snapshot().is_some_and(|s| s.needs_journals()))
            {
                app.send("ui.overview.snapshot", Value::Null, "app.overview");
                app.send("ui.review.badges", Value::Null, "app.badges");
            }
        }
        "reports.ledger.exit.rates" => {
            app.reports.ledger.exit.fetching = false;
            app.busy.rate_refresh = false;
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("chrome:notifications.feedback.btcPriceFailed"),
                    Some(e.clone()),
                    Some("exit-tax-rate-fetch"),
                ),
                None => {
                    // The fresh quote reprices every estimate: re-read them.
                    app.reports.ledger.exit.invalidate();
                    app.refresh_reads();
                }
            }
        }
        "reports.ledger.exit.export" => {
            let ui = &mut app.reports.ledger.exit;
            let fmt = ui.active_export.unwrap_or("pdf");
            match &r.error {
                Some(e) => {
                    ui.active_export = None;
                    app.toast(
                        ToastTone::Error,
                        &t("overview:exitTax.exportFailed"),
                        Some(e.clone()).filter(|s| !s.is_empty()),
                        Some("exit-tax-export"),
                    );
                    app.reports.ledger.exit.status = Some(ExportStatus {
                        pdf: None,
                        tone: Tone::Error,
                        message: if e.is_empty() {
                            t("overview:exitTax.exportFailed")
                        } else {
                            e.clone()
                        },
                        path: None,
                        actions: vec![],
                    });
                }
                None => {
                    let path = r.data["file"].as_str().unwrap_or("").to_owned();
                    if path.is_empty() || fmt == "pdf" {
                        let warning =
                            (r.data["missing_rates"] == true).then_some("reports:print.exitRate");
                        saved(app, fmt, path, Ok(None), warning);
                    } else {
                        // `saveExportedFileAs`: the desktop asks where to keep a copy.
                        app.reports.ledger.exit.pending_save = Some((fmt, path));
                    }
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn hide_pdf_identifiers(app: &mut App) {
    app.reports.ledger.exit.include_pdf_identifiers = false;
    app.reports.ledger.exit.hidden_by_preview = true;
}

pub(crate) fn options(app: &App, fmt: &str) -> Value {
    let ui = &app.reports.ledger.exit;
    let mut args = json!({"departure_date":resolved_date(ui),"destination":ui.destination});
    if fmt == "pdf" {
        args["privacy_mode"] = json!(!ui.include_pdf_identifiers);
    }
    args
}
fn export(app: &mut App, fmt: &'static str) {
    send_export(app, fmt, options(app, fmt));
}

pub(crate) fn send_export(app: &mut App, fmt: &'static str, mut args: Value) {
    if app.reports.ledger.exit.active_export.is_some() {
        return;
    }
    let ui = &mut app.reports.ledger.exit;
    ui.status = None;
    ui.active_export = Some(fmt);
    crate::verify_qr::request(&mut args, &mut ui.proof);
    ui.export_privacy = args["privacy_mode"] == true;
    let kind = if fmt == "pdf" {
        "ui.reports.export_exit_tax_pdf"
    } else {
        "ui.reports.export_exit_tax_xlsx"
    };
    if app.send(kind, args, "reports.ledger.exit.export").is_none() {
        app.reports.ledger.exit.active_export = None;
    }
}

/// The Save As for a written export (`save_exported_file_as`): the source must pass the managed
/// export checks Reports use (`validated_report_export_target`) before the native Save dialog
/// opens; the chosen copy is written outside the managed folder.
fn ask_save(app: &mut App, fmt: &'static str, path: String, tx: &mut Tx) {
    let source = match crate::reports::report::managed(app, Path::new(&path)) {
        Ok(p) => p,
        Err(e) => return saved(app, fmt, path, Err(e), None),
    };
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
    options = match source
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("pdf") => options.filter("PDF", &["pdf"]),
        Some("xlsx") => options.filter(t("transactions:dashboard.export.formats.xlsx"), &["xlsx"]),
        Some("csv") => options.filter("CSV", &["csv"]),
        _ => options,
    };
    tx.save_file(options, move |a: &mut App, result, _tx| {
        let answer = match result {
            // Checked again at copy time: the folder may have changed while the dialog was up.
            Ok(Some(dest)) => {
                crate::reports::report::save_copy(a, Path::new(&path), &dest).map(Some)
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e.to_string()),
        };
        saved(a, fmt, path, answer, None);
    });
}

/// `openExportedFile` (`open_exported_file`): only a managed export of the open book opens,
/// with the system's default app; a refusal or failure shows as the Reports one does.
fn open_export(app: &mut App, path: &str) {
    crate::reports::report::open_export(app, path);
}

/// The export's outcome once the Save As answered (`None` = cancelled: the managed file stays).
fn saved(
    app: &mut App,
    fmt: &str,
    export_path: String,
    answer: Result<Option<String>, String>,
    warning: Option<&'static str>,
) {
    let pdf = if fmt == "pdf" && matches!(&answer, Ok(None)) {
        print::Receipt::report(
            app,
            &export_path,
            "reports:print.exit",
            app.reports.ledger.exit.export_privacy,
            print::Contents::Other,
            warning,
        )
    } else {
        None
    };
    app.reports.ledger.exit.active_export = None;
    app.reports.ledger.exit.status = Some(match answer {
        Ok(saved) => {
            let saved = saved.unwrap_or_else(|| export_path.clone());
            let kept = saved == export_path;
            let mut actions = crate::toastopen::for_path(&saved, kept);
            let (tone, title) = if warning.is_some() {
                (
                    ToastTone::Warning,
                    "chrome:notifications.result.reportExported.notesTitle",
                )
            } else {
                (
                    ToastTone::Success,
                    "chrome:notifications.result.reportExported.title",
                )
            };
            app.toast_with(
                tone,
                &t(title),
                Some(match crate::toastopen::share_note(&actions, &saved, true) {
                    Some(note) => format!("{}\n{note}", basename(&saved)),
                    None => basename(&saved).to_owned(),
                }),
                Some("exit-tax-export"),
                actions.clone(),
            );
            actions.retain(|a| a.id != "open");
            ExportStatus {
                pdf,
                tone: Tone::Success,
                message: tr(
                    "overview:exitTax.handoff.saved",
                    &[("format", &fmt.to_uppercase()), ("file", basename(&saved))],
                ),
                path: Some(export_path).filter(|p| !p.is_empty()),
                actions,
            }
        }
        Err(message) => {
            app.toast(
                ToastTone::Error,
                &t("chrome:notifications.feedback.reportSaveFailed"),
                Some(message.clone()),
                Some("exit-tax-export"),
            );
            ExportStatus {
                pdf: None,
                tone: Tone::Error,
                message,
                path: Some(export_path),
                actions: vec![],
            }
        }
    });
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path)
}

fn resolved_date(ui: &ExitUi) -> String {
    if !ui.date.is_empty() {
        return ui.date.clone();
    }
    ui.report()
        .and_then(|r| r["departureDate"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// Whether the shown departure day is the core's current day (the day a fetched latest quote
/// prices).
fn departs_today(ui: &ExitUi) -> bool {
    let today = ui
        .cache
        .get(&ui.today_key())
        .and_then(Load::ready)
        .and_then(|r| r["departureDate"].as_str());
    ui.date.is_empty() || today == Some(ui.date.as_str())
}

/// `ui.rates.latest` from the missing-price notice: a network read of the current BTC quote,
/// only from this click (the daemon refuses it offline or without the live-rate opt-in). It
/// shares Overview's guards and busy flag, so the two never fetch at once or mid-sync.
fn fetch_price(app: &mut App) {
    if !can_fetch(app) {
        return;
    }
    let args = match app
        .snapshot()
        .and_then(|s| s.market_rate.as_ref())
        .and_then(|m| m.pair.clone())
    {
        Some(p) => json!({ "pair": p }),
        None => json!({}),
    };
    if app
        .send("ui.rates.latest", args, "reports.ledger.exit.rates")
        .is_some()
    {
        app.reports.ledger.exit.fetching = true;
        app.busy.rate_refresh = true;
    }
}

fn can_fetch(app: &App) -> bool {
    !(app.reports.ledger.exit.fetching
        || app.busy.rate_refresh
        || app.busy.syncing
        || app.busy.processing)
}

/// The what-if presets: (key, share of the market price).
const PRESETS: [(&str, f64); 4] = [
    ("down25", 0.75),
    ("up25", 1.25),
    ("up50", 1.5),
    ("double", 2.0),
];

/// A preset's price: its share of the market price, to a whole thousand (a hundred below ten
/// thousand), so the figures read as round planning numbers.
fn preset_price(market: f64, share: f64) -> String {
    let p = market * share;
    let step = if p >= 10_000.0 { 1_000.0 } else { 100.0 };
    format!("{:.0}", ((p / step).round() * step).max(step))
}

/// Sets (or clears) the what-if price; the next poll reads its preview.
fn set_assumed(app: &mut App, price: Option<String>) {
    let ui = &mut app.reports.ledger.exit;
    ui.assumed = price;
    ui.price_invalid = false;
}

/// The typed price on Enter: applied when it reads as an amount, else flagged.
fn apply_typed(app: &mut App) {
    let typed = app.reports.ledger.exit.price.text.clone();
    if typed.trim().is_empty() {
        set_assumed(app, None);
        return;
    }
    match parse_price(&typed) {
        Some(p) => set_assumed(app, Some(p)),
        None => app.reports.ledger.exit.price_invalid = true,
    }
}

/// A typed amount as the core's decimal string: currency signs, spaces and apostrophes go; a
/// final `.` or `,` with one or two digits after it is the decimal mark, every other one groups
/// thousands (`150.000`, `150,000`, `150'000,50`). None unless it is a positive amount with at
/// most twelve whole digits.
pub(crate) fn parse_price(raw: &str) -> Option<String> {
    let s: String = raw
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '€' | '$' | '£' | '\'' | '’'))
        .collect();
    let (whole, frac) = match s.rfind(['.', ',']) {
        Some(i) if (1..=2).contains(&(s.len() - i - 1)) => (&s[..i], Some(&s[i + 1..])),
        _ => (s.as_str(), None),
    };
    let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
    // Thousands groups: a lead of one to three digits, then groups of exactly three.
    let groups: Vec<&str> = whole.split(['.', ',']).collect();
    let grouped =
        groups.len() == 1 || (groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3));
    if !grouped || !groups.iter().all(|g| digits(g)) || frac.is_some_and(|f| !digits(f)) {
        return None;
    }
    let whole = groups.concat();
    let whole = whole.trim_start_matches('0');
    if whole.len() > 12 {
        return None;
    }
    let frac = frac
        .map(|f| f.trim_end_matches('0'))
        .filter(|f| !f.is_empty());
    if whole.is_empty() && frac.is_none() {
        return None;
    }
    let whole = if whole.is_empty() { "0" } else { whole };
    Some(match frac {
        Some(f) => format!("{whole}.{f}"),
        None => whole.to_owned(),
    })
}

pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if matches!(ev.key, rune::Key::Escape) && app.reports.ledger.exit.picker.is_some() {
        app.reports.ledger.exit.picker = None;
        return true;
    }
    false
}

// ---- Calendar -----------------------------------------------------------------------------

/// `parseISO`: (year, month 0–11, day); today (UTC) when it doesn't parse.
pub(crate) fn parse_iso(v: &str) -> (i32, u32, u32) {
    let b = v.as_bytes();
    if b.len() >= 10
        && b[4] == b'-'
        && b[7] == b'-'
        && let (Ok(y), Ok(m), Ok(d)) = (
            v[0..4].parse::<i32>(),
            v[5..7].parse::<u32>(),
            v[8..10].parse::<u32>(),
        )
        && (1..=12).contains(&m)
    {
        return (y, m - 1, d);
    }
    let days = (crate::format::now_secs() / 86_400.0).floor() as i64;
    let (y, m, d) = civil(days);
    (y, m - 1, d)
}

/// Days since 1970-01-01 → (year, month 1–12, day) (Hinnant's `civil_from_days`).
fn civil(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m, d)
}

/// (year, month 1–12, day) → days since 1970-01-01.
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub(crate) fn days_in_month(y: i32, m0: u32) -> u32 {
    let (ny, nm) = if m0 == 11 { (y + 1, 1) } else { (y, m0 + 2) };
    (days_from_civil(ny, nm, 1) - days_from_civil(y, m0 + 1, 1)) as u32
}

/// Monday-first weekday of the month's first day (0 = Monday).
pub(crate) fn first_weekday(y: i32, m0: u32) -> u32 {
    // 1970-01-01 was a Thursday (Monday-first index 3).
    ((days_from_civil(y, m0 + 1, 1) + 3).rem_euclid(7)) as u32
}

/// The calendar's month names and Monday-first weekday initials (`Intl` in the web's UI
/// locale: en-US, de-AT with `Jänner`).
pub(crate) fn months(l: Lang) -> [&'static str; 12] {
    *crate::format::long_months_in(l)
}

/// The short month names `formatDisplay` uses (en-US `Dec`, de-AT `Dez.`).
pub(crate) fn months_short(l: Lang) -> [&'static str; 12] {
    *crate::format::short_months_in(l)
}

pub(crate) fn weekdays(l: Lang) -> [&'static str; 7] {
    if l.is_german() {
        ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    }
}

/// `formatDisplay`: `Intl.DateTimeFormat(uiLocale, {day: "2-digit", month: "short", year:
/// "numeric"})`, en-US `Nov 15, 2026`, de-AT `15. Nov. 2026`.
pub fn format_display(v: &str, l: Lang) -> String {
    if v.is_empty() {
        return t("overview:exitTax.pickDate");
    }
    let (y, m, d) = parse_iso(v);
    if l.is_german() {
        format!("{d:02}. {} {y}", months_short(l)[m as usize])
    } else {
        format!("{} {d:02}, {y}", months_short(l)[m as usize])
    }
}

// ---- View ---------------------------------------------------------------------------------

/// Where the departure date's calendar keeps its open state (`crate::ui::date_picker`).
const PICKER: date_picker::Access = date_picker::Access {
    get: |a| a.reports.ledger.exit.picker.as_ref(),
    get_mut: |a| &mut a.reports.ledger.exit.picker,
};

fn pick_date(app: &mut App, day: String) {
    app.reports.ledger.exit.date = day;
}

/// Money in the book's currency; `—` when unpriced.
fn money(v: &Value, ccy: &str) -> String {
    match v.as_f64() {
        Some(x) => crate::format::fiat(x, ccy),
        None => "—".into(),
    }
}

/// A what-if price as the page names it: whole amounts without cents (`€ 150.000`).
fn price_label(price: f64, ccy: &str) -> String {
    if price.fract() == 0.0 {
        crate::format::fiat_whole(price, ccy)
    } else {
        crate::format::fiat(price, ccy)
    }
}

/// An exact BTC quantity from integer sats (`₿ 1.23456789`).
fn btc(sats: &Value) -> String {
    let Some(s) = sats.as_i64() else {
        return "—".into();
    };
    let sign = if s < 0 { "\u{2212} " } else { "" };
    let a = s.unsigned_abs();
    format!("{sign}₿ {}.{:08}", a / 100_000_000, a % 100_000_000)
}

/// A tax rate (a fraction) with one decimal in the UI language: en `27.5%`, de-AT `27,5 %`.
fn percent(rate: f64) -> String {
    let v = format!("{:.1}", rate * 100.0);
    match lang() {
        Lang::En => format!("{v}%"),
        Lang::DeCh => format!("{v} %"),
        Lang::De | Lang::DeDe => format!("{} %", v.replace('.', ",")),
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The page's two regime colours, shared by the split bar, the regime tags and the tile glyphs:
/// bitcoin orange for what the tax touches (a deeper orange for the tax itself), emerald for
/// what stays out of it. Colour marks data only (`docs/buttons.md`), never a control.
pub(crate) struct Inks {
    free: Color,
    pub free_text: Color,
    basis: Color,
    gain: Color,
    pub gain_text: Color,
    tax: Color,
}

pub(crate) fn inks(tk: &Tk) -> Inks {
    let hex = |dark: &str, light: &str| {
        rune::color::hex(if tk.dark { dark } else { light }).unwrap_or(tk.fg)
    };
    Inks {
        free: tk.good.solid,
        free_text: tk.good.text,
        basis: tk.muted_fg.alpha(0.4),
        gain: tk.chart_btc,
        gain_text: hex("#fdba74", "#c2410c"),
        tax: hex("#c2410c", "#9a3412"),
    }
}

/// What the answer says about itself: what keeps it from being complete, and the rules it used.
struct Facts {
    ccy: String,
    is_at: bool,
    deferred: bool,
    needs_journals: bool,
    quarantines: usize,
    missing_fmv: Vec<String>,
}

impl Facts {
    fn of(r: &Value) -> Facts {
        let status = &r["status"];
        Facts {
            ccy: r["fiatCurrency"].as_str().unwrap_or("EUR").to_owned(),
            is_at: r["jurisdictionCode"].as_str() == Some("AT"),
            deferred: r["totals"]["collectionTiming"].as_str() == Some("deferred"),
            needs_journals: status["needsJournals"].as_bool().unwrap_or(false),
            quarantines: status["quarantines"].as_u64().unwrap_or(0) as usize,
            missing_fmv: strings(&status["missingFmvAssets"]),
        }
    }

    /// The shown answer's facts, with readiness from the market-quote preview: a what-if answer
    /// prices BTC at the assumed figure, so it never misses a BTC quote, yet the notice, the
    /// "Provisional" tiles and the handoff's draft warning speak for the export, which uses
    /// market quotes.
    fn of_page(ui: &ExitUi, r: &Value) -> Facts {
        let mut f = Facts::of(r);
        if ui.assumed.is_some()
            && let Some(m) = ui.cache.get(&ui.market_key()).and_then(Load::ready)
        {
            f.missing_fmv = strings(&m["status"]["missingFmvAssets"]);
        }
        f
    }

    fn incomplete(&self) -> bool {
        self.needs_journals || self.quarantines > 0 || !self.missing_fmv.is_empty()
    }
}

/// The page header after the sibling report pages (Reports, Journals): the title bar names the
/// page, so the header holds the question's two inputs as toolbar controls, the departure day as
/// a menu button over the shared calendar and the destination as a segmented choice, then an
/// "Estimate" tag that says what the page is on hover, and a running export's status.
fn header(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.reports.ledger.exit;
    let resolved = resolved_date(ui);
    let shown = format_display(&resolved, lang());
    let date_label = t("overview:exitTax.departureDate");
    let timezone = ui
        .report()
        .and_then(|r| r["departureTimezone"].as_str())
        .map(|tz| tr("overview:exitTaxDepartureTimezone", &[("timezone", tz)]));
    let open = ui.picker.is_some();
    let current = resolved.clone();
    let mut date = crate::ui::button::trigger(tk, "et-date", Some(&I::CALENDAR_DAYS), &shown, true)
        .label(tr(
            "overview:exitTax.departureDateValue",
            &[("date", &shown)],
        ))
        .expanded(open)
        .on_press(move |a: &mut App| date_picker::toggle_open(a, PICKER, "et-date", &current));
    date = date.description(timezone.unwrap_or_else(|| date_label.clone()));
    date_picker::mount(
        app,
        tk,
        layer,
        PICKER,
        "et-date",
        &date_label,
        &resolved,
        false,
        pick_date,
    );
    let destination = crate::ui::segmented(
        tk,
        DESTINATIONS
            .iter()
            .map(|(v, short, long)| {
                let v = *v;
                crate::ui::segment(
                    tk,
                    &format!("et-destination-{v}"),
                    t(short),
                    ui.destination == v,
                )
                .help(t(long))
                .on_press(move |a: &mut App| a.reports.ledger.exit.destination = v.into())
            })
            .collect(),
    )
    .key("et-destination")
    .label(t("overview:exitTax.destination.label"));
    let mut left = row()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .center_y()
        .flex_wrap()
        .child(date)
        .child(destination)
        .child(
            crate::ui::tag(
                tk,
                tk.muted_fg,
                Some(&I::INFO),
                t("overview:exitTax.estimate"),
            )
            .key("et-estimate")
            .help(t("overview:exitTax.description")),
        );
    if let Some(price) = ui.assumed.as_deref().and_then(|p| p.parse::<f64>().ok()) {
        let ccy = ui
            .report()
            .and_then(|r| r["fiatCurrency"].as_str())
            .unwrap_or("EUR");
        left = left.child(
            crate::ui::tag(
                tk,
                inks(tk).gain_text,
                Some(&I::FLASK_CONICAL),
                tr(
                    "overview:exitTax.whatIf.tag",
                    &[("price", &price_label(price, ccy))],
                ),
            )
            .key("et-whatif-tag")
            .help(t("overview:exitTax.whatIf.tagHelp")),
        );
    }
    if ui.active_export.is_some() {
        left = left.child(c::inline_status(tk, t("reports:page.exporting")));
    }
    c::page_header(tk, left, None)
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.reports.ledger.exit;
    let page = c::shell(tk).key("et-page").child(header(app, tk, layer));
    match ui.cache.get(&ui.preview_key()) {
        Some(Load::Ready(r)) => page.child(body(app, cx, tk, r, layer)),
        Some(Load::Failed(e)) => page.child(c::centered(
            tk,
            "et-failed",
            &I::TRIANGLE_ALERT,
            tk.warn.solid,
            t("overview:exitTax.loadFailed"),
            if e.is_empty() {
                t("overview:exitTax.unknownError")
            } else {
                e.clone()
            },
            Some(
                w::button(
                    tk,
                    "et-retry",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::REFRESH_CW),
                    &t("overview:exitTax.retry"),
                    true,
                )
                .on_press(retry),
            ),
            c::free_h(app, tk),
        )),
        _ => page.child(skeleton(tk)),
    }
}

/// Asks the failed estimate again (the next poll sends it).
fn retry(app: &mut App) {
    let ui = &mut app.reports.ledger.exit;
    let key = ui.preview_key();
    ui.cache.remove(&key);
}

/// The first read: the tiles and the two columns as bars.
fn skeleton(tk: &Tk) -> El {
    let bar = |w: f32, h: f32| c::bone(tk, tk.r(w), tk.r(h));
    let tile = || {
        col()
            .w(0.0)
            .grow(1.0)
            .padding(tk.card_pad())
            .gap(tk.r(0.625))
            .child(bar(6.0, 0.75))
            .child(bar(8.0, 1.5))
            .child(bar(5.0, 0.625))
    };
    let card = |rows: usize| {
        let mut c = surface(tk)
            .w_full()
            .padding(tk.card_pad())
            .gap(tk.r(0.75))
            .child(bar(10.0, 1.0));
        for _ in 0..rows {
            c = c.child(
                el().w_full()
                    .h(tk.r(0.875))
                    .radius(tk.r(0.375))
                    .fill(tk.muted.alpha(0.7)),
            );
        }
        c
    };
    col()
        .key("et-loading")
        .w_full()
        .gap(tk.card_gap())
        .busy(true)
        .label(t("overview:exitTax.loading"))
        .child(
            surface(tk)
                .w_full()
                .child(row().w_full().child(tile()).child(tile()).child(tile())),
        )
        .child(card(4))
        .child(card(2))
}

fn body(app: &App, cx: &Cx<App>, tk: &Tk, r: &Value, layer: &mut Vec<El>) -> El {
    let f = Facts::of_page(&app.reports.ledger.exit, r);
    let mut out = col().w_full().gap(tk.card_gap());
    out = out.child(metrics(app, cx, tk, r, &f));
    if f.incomplete() {
        out = out.child(readiness(app, tk, &f));
    }
    if let Some(s) = split(app, tk, r, &f) {
        out = out.child(s);
    }
    let mut main = col()
        .min_w(0.0)
        .gap(tk.card_gap())
        .child(lots(app, cx, tk, r, &f));
    if r["walletHoldings"]
        .as_array()
        .is_some_and(|a| !a.is_empty())
    {
        main = main.child(holdings(app, cx, tk, r, &f));
    }
    let open = app.reports.ledger.exit.basis_open;
    let toggle =
        crate::reports::report::disclosure(tk, "et-basis", open, t("overview:exitTax.basis.title"))
            .on_press(|a: &mut App| {
                let ui = &mut a.reports.ledger.exit;
                ui.basis_open = !ui.basis_open;
            });
    let mut side = handoff(app, tk, &f, layer).child(toggle);
    if open {
        side = side.child(basis(app, tk, r, &f)).child(assumptions(tk, r));
    }
    out = if c::page_w(app, cx, tk) >= tk.r(64.0) {
        out.child(
            row()
                .w_full()
                .gap(tk.card_gap())
                .items_start()
                .child(main.w(0.0).grow(1.0))
                .child(side.w(tk.r(22.0)).min_w(tk.r(22.0))),
        )
    } else {
        out.child(main.w_full()).child(side.w_full())
    };
    if open && f.is_at {
        out = out.child(
            text(t("overview:exitTax.historicalNote"))
                .key("et-history")
                .font(tk.txs(400.0).lh(tk.r(1.125)))
                .color(tk.muted_fg)
                .role("note")
                .wrap()
                .max_w(tk.r(48.0))
                .w_full(),
        );
    }
    out
}

/// The answer as the stat tiles every report page leads with: the estimated tax, the gain it is
/// levied on, what stays out of it, and when it is collected. The figures an incomplete answer
/// can still move say "Provisional", as on Reports.
fn metrics(app: &App, cx: &Cx<App>, tk: &Tk, r: &Value, f: &Facts) -> El {
    use crate::overview::grid::stat::{Stat, row_of};
    let totals = &r["totals"];
    let ink = inks(tk);
    let m = |v: &Value| money(v, &f.ccy);
    // A what-if answer says so on every figure the price moves.
    let what_if = r["assumedBtcPrice"].as_f64().map(|p| {
        tr(
            "overview:exitTax.whatIf.atPrice",
            &[("price", &price_label(p, &f.ccy))],
        )
    });
    // The tiles describe the figures they show: a what-if answer prices BTC itself, so only
    // its own gaps make it provisional (a missing market quote stays in the readiness notice).
    let shown_incomplete = Facts::of(r).incomplete();
    let provisional = |s: Stat, quiet: String| {
        if shown_incomplete {
            s.line_with(
                t("overview:exitTax.metrics.provisional"),
                Some(tk.warn.solid),
                false,
            )
            .help(t("overview:exitTax.metrics.provisionalHelp"))
        } else if let Some(w) = &what_if {
            s.line_with(w.clone(), Some(ink.gain_text), false)
                .help(t("overview:exitTax.whatIf.tagHelp"))
        } else {
            s.line(quiet)
        }
    };
    let rate = totals["estimatedTaxRate"].as_f64().map(percent);
    let tax_line = match &rate {
        Some(rate) => tr("overview:exitTax.metrics.taxRate", &[("rate", rate)]),
        None => t("overview:exitTax.metrics.taxNoRate"),
    };
    let tax = provisional(
        Stat::new(
            "et-metric-tax",
            &I::LANDMARK,
            t("overview:exitTax.headline.title"),
            m(&totals["estimatedTax"]),
        )
        .glyph_ink(ink.tax)
        .sensitive(true),
        tax_line,
    );
    let gain = provisional(
        Stat::new(
            "et-metric-gain",
            &I::TRENDING_UP,
            t(if f.is_at {
                "overview:exitTax.headline.neuGain"
            } else {
                "overview:exitTax.headline.taxableGain"
            }),
            m(&totals["neuGain"]),
        )
        .glyph_ink(ink.gain)
        .sensitive(true),
        crate::reports::report::model::method_short(r["method"].as_str().unwrap_or("")),
    );
    let excluded = Stat::new(
        "et-metric-excluded",
        &I::COINS,
        t(if f.is_at {
            "overview:exitTax.headline.altExcluded"
        } else {
            "overview:exitTax.headline.excludedHoldings"
        }),
        m(&totals["altMarketValue"]),
    )
    .glyph_ink(ink.free)
    .sensitive(true);
    let excluded = match &what_if {
        Some(w) => excluded.line_with(w.clone(), Some(ink.gain_text), false),
        None => excluded.line(t("overview:exitTax.metrics.atMarketValue")),
    };
    let (glyph, value, line, help) = if f.deferred {
        (
            &I::HOURGLASS,
            "overview:exitTax.timing.deferredShort",
            "overview:exitTax.timing.deferredLine",
            "overview:exitTax.timing.deferredBody",
        )
    } else {
        (
            &I::CALENDAR_CLOCK,
            "overview:exitTax.timing.dueShort",
            "overview:exitTax.timing.dueLine",
            "overview:exitTax.timing.dueBody",
        )
    };
    let timing = Stat::new(
        "et-metric-timing",
        glyph,
        t("overview:exitTax.metrics.collection"),
        t(value),
    )
    .line(t(line))
    .help(t(help));
    row_of(
        app,
        cx,
        tk,
        "et-metrics",
        t("overview:exitTax.metrics.label"),
        vec![tax, gain, excluded, timing],
    )
}

/// Where the market value at departure sits, after Key Exposure's coins bar: one bar split into
/// what stays tax-free (emerald), the Neubestand's cost basis (neutral) and its gain (orange),
/// the estimated tax a deeper band at the gain's end, and a legend with each amount. The bar
/// only shows the daemon's totals side by side; the legend states them as given. `None` while a
/// total is unpriced (nothing to draw shares of). The bar is a share, so it goes when shares are
/// hidden; the legend's amounts blur when amounts are.
fn split_chart(app: &App, tk: &Tk, r: &Value, f: &Facts) -> Option<El> {
    let totals = &r["totals"];
    // A regime with no coins has a null market value when the book holds none of it.
    let part = |value: &str, sats: &str| match totals[value].as_f64() {
        Some(v) => Some(v.max(0.0)),
        None => (totals[sats].as_i64() == Some(0)).then_some(0.0),
    };
    let alt = part("altMarketValue", "altQuantitySats")?;
    let neu = part("neuMarketValue", "neuQuantitySats")?;
    if alt + neu <= 0.0 {
        return None;
    }
    let gain = totals["neuGain"].as_f64().unwrap_or(0.0).clamp(0.0, neu);
    let tax = totals["estimatedTax"]
        .as_f64()
        .unwrap_or(0.0)
        .clamp(0.0, gain);
    let ink = inks(tk);
    let hidden = app.prefs.hide_sensitive();
    let h = tk.r(0.75);
    let seg = |grow: f64, fill: Color| {
        el().w(0.0)
            .grow(grow as f32)
            .min_w(tk.r(0.25))
            .h(h)
            .fill(fill)
    };
    let mut bar = row()
        .key("et-split-bar")
        .w_full()
        .h(h)
        .gap(2.0)
        .clip_rounded(h / 2.0)
        .a11y_hidden();
    if alt > 0.0 {
        bar = bar.child(seg(alt, ink.free));
    }
    if neu - gain > 0.0 {
        bar = bar.child(seg(neu - gain, ink.basis));
    }
    if gain > 0.0 {
        // The tax sits inside the gain it is levied on, flush against it.
        let mut g = row().w(0.0).grow(gain as f32).min_w(tk.r(0.25)).h(h);
        if gain - tax > 0.0 {
            g = g.child(seg(gain - tax, ink.gain).min_w(0.0));
        }
        if tax > 0.0 {
            g = g.child(seg(tax, ink.tax).min_w(tk.r(0.25)));
        }
        bar = bar.child(g);
    }
    let entry = |key: &str, swatch: Color, label: String, amount: &Value, note: Option<String>| {
        let mut e = col()
            .key(format!("et-split-{key}"))
            .w(0.0)
            .grow(1.0)
            .min_w(tk.r(10.0))
            .gap(tk.r(0.25))
            .role("listitem")
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(
                        el().size(tk.r(0.625), tk.r(0.625))
                            .min_w(tk.r(0.625))
                            .radius(tk.r(0.1875))
                            .fill(swatch)
                            .a11y_hidden(),
                    )
                    .child(
                        text(label)
                            .font(tk.txs(500.0))
                            .color(tk.muted_fg)
                            .single_line()
                            .truncate()
                            .min_w(0.0),
                    ),
            )
            .child(
                sens(
                    money(amount, &f.ccy),
                    crate::overview::grid::frame::figure(tk, 1.125),
                    tk.fg,
                    hidden,
                )
                .single_line(),
            );
        if let Some(n) = note {
            e = e.child(
                text(n)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .single_line()
                    .truncate()
                    .min_w(0.0),
            );
        }
        e
    };
    let mut legend = row()
        .key("et-split-legend")
        .w_full()
        .flex_wrap()
        .gap(tk.r(1.0))
        .role("list");
    if alt > 0.0 || f.is_at {
        legend = legend.child(entry(
            "free",
            ink.free,
            t(if f.is_at {
                "overview:exitTax.lots.altTaxFree"
            } else {
                "overview:exitTax.headline.excludedHoldings"
            }),
            &totals["altMarketValue"],
            None,
        ));
    }
    if neu > 0.0 {
        legend = legend
            .child(entry(
                "basis",
                ink.basis,
                t("overview:exitTax.columns.costBasis"),
                &totals["neuCostBasis"],
                None,
            ))
            .child(entry(
                "gain",
                ink.gain,
                t(if f.is_at {
                    "overview:exitTax.headline.neuGain"
                } else {
                    "overview:exitTax.headline.taxableGain"
                }),
                &totals["neuGain"],
                None,
            ));
    }
    if tax > 0.0 {
        legend = legend.child(entry(
            "tax",
            ink.tax,
            t("overview:exitTax.headline.title"),
            &totals["estimatedTax"],
            Some(t("overview:exitTax.split.taxNote")),
        ));
    }
    let mut inner = col()
        .w_full()
        .px(tk.r(EDGE))
        .pt(tk.r(0.25))
        .pb(tk.r(1.0))
        .gap(tk.r(1.0));
    if !app.prefs.hide_shares() {
        inner = inner.child(bar);
    }
    Some(inner.child(legend))
}

/// The market value card: the split (while every total is priced) over the what-if row, which
/// stays even when a price is missing, as one way to see an estimate anyway. None for a book
/// with nothing held at departure.
fn split(app: &App, tk: &Tk, r: &Value, f: &Facts) -> Option<El> {
    let held = r["lots"].as_array().is_some_and(|l| !l.is_empty());
    if !held {
        return None;
    }
    let Some(chart) = split_chart(app, tk, r, f) else {
        return Some(what_if(app, tk, f).border(0., tk.border));
    };
    Some(
        card(tk, "et-split", t("overview:exitTax.split.title"), None)
            .child(chart)
            .child(what_if(app, tk, f)),
    )
}

/// The what-if price: "Market" or a share of the market price as a segmented choice, or a typed
/// price (Enter applies it), under a rule. While one is set, a line says what it changes and that
/// exports keep market prices.
fn what_if(app: &App, tk: &Tk, f: &Facts) -> El {
    let ui = &app.reports.ledger.exit;
    let ink = inks(tk);
    let market = ui.market_price();
    let price_of = |p: &str| p.parse::<f64>().map(|x| price_label(x, &f.ccy));
    let mut segs = vec![
        crate::ui::segment(
            tk,
            "et-whatif-market",
            t("overview:exitTax.whatIf.market"),
            ui.assumed.is_none(),
        )
        .help(match market {
            Some(m) => crate::format::fiat(m, &f.ccy),
            None => t("overview:exitTax.whatIf.marketHelp"),
        })
        .on_press(|a: &mut App| {
            a.reports.ledger.exit.price = rune::TextEdit::new("");
            set_assumed(a, None)
        }),
    ];
    if let Some(m) = market {
        for (key, share) in PRESETS {
            let price = preset_price(m, share);
            let on = ui.assumed.as_deref() == Some(price.as_str());
            let help = price_of(&price).unwrap_or_default();
            segs.push(
                crate::ui::segment(
                    tk,
                    &format!("et-whatif-{key}"),
                    t(&format!("overview:exitTax.whatIf.preset.{key}")),
                    on,
                )
                .help(help)
                .on_press(move |a: &mut App| {
                    a.reports.ledger.exit.price = rune::TextEdit::new("");
                    set_assumed(a, Some(price.clone()))
                }),
            );
        }
    }
    let label = t("overview:exitTax.whatIf.custom");
    let input = rune::text_input(&ui.price, tk.tsm(400.0))
        .key("et-whatif-input")
        .single_line()
        .px(tk.r(0.75))
        .color(tk.fg)
        .caret(tk.fg, tk.primary.alpha(0.3))
        .placeholder(t("overview:exitTax.whatIf.placeholder"), tk.muted_fg)
        .label(label.clone())
        .on_edit(rune::edit_access(|a: &mut App| {
            &mut a.reports.ledger.exit.price
        }))
        .on_input_change(|a: &mut App, _| a.reports.ledger.exit.price_invalid = false)
        .on_submit(|a: &mut App, _| apply_typed(a))
        .grow(1.0)
        .min_w(0.0);
    let h = tk.r(1.75);
    let mut field = row()
        .key("et-whatif-field")
        .w(tk.r(10.0))
        .min_w(tk.r(8.0))
        .h(h)
        .center_y()
        .radius(tk.r(0.375))
        .border(
            1.0,
            if ui.price_invalid {
                tk.destructive
            } else {
                tk.input
            },
        )
        .border_layout()
        .help(t("overview:exitTax.whatIf.customHelp"))
        .child(input);
    if tk.dark {
        field = field.fill(tk.input.alpha(tk.input.a * 0.3));
    }
    let controls = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .center_y()
        .flex_wrap()
        .child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(ic(&I::FLASK_CONICAL, tk.r(0.875), ink.gain).a11y_hidden())
                .child(
                    text(t("overview:exitTax.whatIf.label"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .single_line(),
                ),
        )
        .child(
            crate::ui::segmented(tk, segs)
                .key("et-whatif-presets")
                .label(t("overview:exitTax.whatIf.label")),
        )
        .child(field);
    let mut out = col()
        .key("et-whatif")
        .w_full()
        .px(tk.r(EDGE))
        .py(tk.r(0.75))
        .gap(tk.r(0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .role("group")
        .label(t("overview:exitTax.whatIf.label"))
        .child(controls);
    let note = if ui.price_invalid {
        Some((t("overview:exitTax.whatIf.invalid"), tk.destructive))
    } else {
        ui.assumed
            .as_deref()
            .and_then(|p| price_of(p).ok())
            .map(|p| {
                (
                    tr("overview:exitTax.whatIf.active", &[("price", &p)]),
                    tk.muted_fg,
                )
            })
    };
    if let Some((note, color)) = note {
        out = out.child(
            text(note)
                .key("et-whatif-note")
                .font(tk.txs(400.0))
                .color(color)
                .role("status")
                .wrap()
                .w_full(),
        );
    }
    out
}

/// What keeps the estimate from being complete, as Reports' coverage notice: the amber glyph,
/// the title over what it means, then one line per cause with its one action.
fn readiness(app: &App, tk: &Tk, f: &Facts) -> El {
    let link = |key: &str, label: String, to: &'static str| {
        w::button(tk, key, Variant::Outline, Size::Xs, None, &label, true)
            .role("link")
            .on_press(move |a: &mut App| a.navigate(to))
    };
    let line = |key: &str, body: String, action: Option<El>| {
        let mut r = row()
            .key(key.to_owned())
            .w_full()
            .min_w(0.)
            .gap(tk.r(0.625))
            .center_y()
            .role("listitem")
            .child(ic(&I::TRIANGLE_ALERT, tk.r(0.875), tk.warn.solid).a11y_hidden())
            .child(
                text(body)
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .wrap()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
            );
        if let Some(action) = action {
            r = r.child(action);
        }
        r
    };
    let mut list = col().w_full().gap(tk.r(0.5)).role("list");
    if f.needs_journals {
        list = list.child(line(
            "et-ready-journals",
            t("overview:exitTaxReadiness.journals"),
            Some(link(
                "et-ready-journals-open",
                t("overview:exitTaxReadiness.openJournals"),
                "/journals",
            )),
        ));
    }
    if f.quarantines > 0 {
        list = list.child(line(
            "et-ready-quarantines",
            tc("overview:exitTaxReadiness.quarantined", f.quarantines, &[]),
            Some(link(
                "et-ready-quarantines-open",
                t("overview:exitTaxReadiness.openReview"),
                "/review",
            )),
        ));
    }
    if !f.missing_fmv.is_empty() {
        let ui = &app.reports.ledger.exit;
        // Today's BTC quote is one fetch away; an earlier day's, or another asset's, needs the
        // price history.
        let btc_missing = f.missing_fmv.iter().any(|a| is_bitcoin(a));
        let action = if btc_missing && departs_today(ui) {
            let busy = ui.fetching;
            crate::ui::button::button_busy(
                tk,
                "et-ready-fmv-fetch",
                Variant::Outline,
                Size::Xs,
                busy,
                Some(&I::REFRESH_CW),
                &t("overview:exitTaxReadiness.fetchPrice"),
                can_fetch(app),
            )
            .help(t("overview:exitTaxReadiness.fetchPriceHelp"))
            .on_press(fetch_price)
        } else {
            link(
                "et-ready-fmv-market",
                t("overview:exitTaxReadiness.openMarketData"),
                "/settings#market",
            )
        };
        list = list.child(line(
            "et-ready-fmv",
            tr(
                "overview:exitTaxReadiness.prices",
                &[("assets", &f.missing_fmv.join(", "))],
            ),
            Some(action),
        ));
    }
    col()
        .key("et-readiness")
        .w_full()
        .role("status")
        .label(t("overview:exitTaxReadiness.title"))
        .child(list)
}

/// A card of the page: `kb-surface overflow-hidden`, a region named `title` under its head.
fn card(tk: &Tk, key: &str, title: String, desc: Option<String>) -> El {
    surface(tk)
        .key(key.to_owned())
        .w_full()
        .min_w(0.0)
        .clip_rounded(tk.r(0.75))
        .role("region")
        .label(title.clone())
        .child(c::card_head(tk, title, desc, None))
}

/// A cell of the exit-tax tables: plain or blurred text, a wallet name, or a tag.
enum Cell {
    Text(String, rune::TextStyle, Color),
    /// A wallet name: it sizes its column only up to `NAME_MAX` rem and keeps both ends when
    /// cut, so a long name leaves the amounts beside it in view.
    Name(String, rune::TextStyle, Color),
    Sens(String, rune::TextStyle, Color),
    /// A tag: its label, ink and glyph.
    Tag(String, Color, &'static rune::Icon),
    /// An asset led by its rail logo (`crate::ui::table::rail_of`); an asset with none keeps
    /// the slot empty so the names line up.
    Asset(String, rune::TextStyle, Color),
}

impl Cell {
    fn width(&self, tk: &Tk) -> f32 {
        match self {
            Cell::Text(s, st, _) | Cell::Sens(s, st, _) => c::tw(s, *st),
            Cell::Name(s, st, _) => c::tw(s, *st).min(tk.r(NAME_MAX)),
            Cell::Tag(s, ..) => c::tw(s, tk.txs(500.0)) + tk.r(1.0),
            Cell::Asset(s, st, _) => {
                c::tw(s, *st) + tk.r(crate::ui::table::LEAD + crate::ui::table::LEAD_GAP)
            }
        }
    }
    fn el(self, app: &App, cx: &Cx<App>, tk: &Tk, hidden: bool) -> El {
        match self {
            Cell::Text(s, st, col) => text(s).font(st).color(col).single_line(),
            Cell::Name(s, st, col) => text(s.clone())
                .font(st)
                .color(col)
                .truncate_middle()
                .w_full()
                .min_w(0.0)
                .help_when_truncated(s),
            Cell::Sens(s, st, col) => sens(s, st, col, hidden).single_line(),
            Cell::Tag(s, ink, glyph) => crate::ui::tag(tk, ink, Some(glyph), s),
            Cell::Asset(s, st, col) => {
                use crate::ui::table::{LEAD, LEAD_GAP, rail_of};
                let slot = row()
                    .size(tk.r(LEAD), tk.r(LEAD))
                    .min_w(tk.r(LEAD))
                    .center();
                let slot = match rail_of(&s) {
                    Some(rail) => slot.child(crate::logos::rail(app, cx, tk, rail, &s)),
                    None => slot.a11y_hidden(),
                };
                row()
                    .gap(tk.r(LEAD_GAP))
                    .center_y()
                    .child(slot)
                    .child(text(s).font(st).color(col).single_line())
            }
        }
    }
}

/// A row that opens a route: (route, its accessible label).
type Link = (String, String);

/// The widest a [`Cell::Name`] sizes its column, in rem; wider space still goes to it when the
/// table has room.
const NAME_MAX: f32 = 16.0;

/// A table that runs to its card's edges (the table kit's rules, `crate::ui::table`): the first
/// and last cell inset by `EDGE`, columns at their widest cell and the card's spare width shared
/// among them; below their widest cells it scrolls sideways. `heads` are (label, right-aligned).
fn table(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    key: &str,
    label: String,
    heads: &[(String, bool)],
    body: Vec<(Vec<Cell>, Option<Link>)>,
) -> El {
    use crate::ui::table::{HEAD_H, PX, PY};
    let hidden = app.prefs.hide_sensitive();
    let n = heads.len();
    let pad = |i: usize| {
        (if i == 0 { tk.r(EDGE) } else { tk.r(PX) })
            + (if i + 1 == n { tk.r(EDGE) } else { tk.r(PX) })
    };
    let mut content: Vec<f32> = heads.iter().map(|(h, _)| c::tw(h, tk.tsm(500.0))).collect();
    for (r, _) in &body {
        for (i, cell) in r.iter().enumerate() {
            content[i] = content[i].max(cell.width(tk));
        }
    }
    let padded: Vec<f32> = content
        .iter()
        .enumerate()
        .map(|(i, w)| w + pad(i))
        .collect();
    let cols: Vec<Col> = heads
        .iter()
        .map(|(_, right)| if *right { c::cr(0.0) } else { c::c(0.0) })
        .collect();
    let (table_w, overflow) = crate::ui::table::fit(
        c::avail(cx, key, c::page_w(app, cx, tk)) - 2.0,
        padded.iter().sum(),
    );
    let widths = c::column_widths(&cols, &padded, table_w);
    let cell = |i: usize, content: El| {
        let b = row()
            .w(widths[i])
            .min_w(widths[i])
            .center_y()
            .pl(if i == 0 { tk.r(EDGE) } else { tk.r(PX) })
            .pr(if i + 1 == n { tk.r(EDGE) } else { tk.r(PX) })
            .child(content);
        if heads[i].1 { b.justify_end() } else { b }
    };
    let head = crate::ui::table::head(tk).children(
        heads
            .iter()
            .enumerate()
            .map(|(i, (h, _))| cell(i, crate::ui::table::th_text(tk, h.clone())).h(tk.r(HEAD_H))),
    );
    let rows = body.len();
    let rows: Vec<El> = body
        .into_iter()
        .enumerate()
        .map(|(k, (r, link))| {
            let mut tr = crate::ui::table::tr(tk, k + 1 == rows).key(format!("{key}-{k}"));
            // A row that opens something is a link: pointer, focus, Enter or a click.
            if let Some((route, label)) = link {
                tr = crate::ui::table::interactive(tr, tk, false)
                    .role("link")
                    .label(label.clone())
                    .help(label)
                    .focusable(true)
                    .on_press(move |a: &mut App| a.navigate(&route));
            }
            tr.children(r.into_iter().enumerate().map(|(i, x)| {
                cell(i, x.el(app, cx, tk, hidden))
                    .py(tk.r(PY))
                    .min_h(tk.r(2.25))
            }))
        })
        .collect();
    crate::ui::table::hscroll_if(
        key,
        label,
        overflow,
        col().w(table_w).child(head).children(rows),
    )
}

fn lots(app: &App, cx: &Cx<App>, tk: &Tk, r: &Value, f: &Facts) -> El {
    let num = |s: String| Cell::Sens(s, tnum(tk.tsm(400.0)), tk.fg);
    let ink = inks(tk);
    let links: Vec<Option<Link>> = r["lots"]
        .as_array()
        .map(|lots| {
            lots.iter()
                .map(|lot| lot_link(r, lot["regime"].as_str() == Some("neu"), f.is_at))
                .collect()
        })
        .unwrap_or_default();
    let body = r["lots"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|lot| {
            let neu = lot["regime"].as_str() == Some("neu");
            let regime = match (neu, f.is_at) {
                (true, at) => Cell::Tag(
                    t(if at {
                        "overview:exitTax.lots.neuTaxable"
                    } else {
                        "overview:exitTax.lots.taxable"
                    }),
                    ink.gain_text,
                    &I::TRENDING_UP,
                ),
                (false, at) => Cell::Tag(
                    t(if at {
                        "overview:exitTax.lots.altTaxFree"
                    } else {
                        "overview:exitTax.lots.taxFree"
                    }),
                    ink.free_text,
                    &I::CIRCLE_CHECK,
                ),
            };
            let kz = lot["kennzahl"]
                .as_i64()
                .map(|k| k.to_string())
                .unwrap_or_else(|| "—".into());
            let mut cells = vec![
                Cell::Asset(
                    lot["asset"].as_str().unwrap_or("").to_owned(),
                    tk.tsm(500.0),
                    tk.fg,
                ),
                regime,
                num(btc(&lot["quantitySats"])),
                num(if neu {
                    money(&lot["costBasis"], &f.ccy)
                } else {
                    "—".into()
                }),
                num(money(&lot["marketValue"], &f.ccy)),
                if neu {
                    Cell::Sens(money(&lot["gain"], &f.ccy), tnum(tk.tsm(500.0)), tk.fg)
                } else {
                    Cell::Text(
                        t("overview:exitTax.lots.excluded"),
                        tk.tsm(400.0),
                        tk.muted_fg,
                    )
                },
            ];
            if f.is_at {
                cells.push(Cell::Text(kz, tnum(tk.tsm(400.0)), tk.muted_fg));
            }
            cells
        })
        .collect::<Vec<Vec<Cell>>>();
    let body: Vec<_> = body.into_iter().zip(links).collect();
    let mut heads = vec![
        (t("overview:exitTax.columns.asset"), false),
        (t("overview:exitTax.columns.regime"), false),
        (t("overview:exitTax.columns.quantity"), true),
        (t("overview:exitTax.columns.costBasis"), true),
        (t("overview:exitTax.columns.marketValue"), true),
        (t("overview:exitTax.columns.gain"), true),
    ];
    if f.is_at {
        heads.push((t("overview:exitTax.columns.kennzahl"), true));
    }
    let title = t("overview:exitTax.lots.title");
    card(
        tk,
        "et-lots-card",
        title.clone(),
        Some(t("overview:exitTax.lots.description")),
    )
    .child(table(app, cx, tk, "et-lots", title, &heads, body))
}

/// The incoming transactions a lot was bought in: Transactions over every incoming row of the
/// regime's acquisition window in the departure zone (for an Austrian book Altbestand up to
/// 28 February 2021, Neubestand from 1 March 2021; otherwise everything up to departure),
/// through the departure day. A lot pools an asset, so the list is the window's acquisitions,
/// every asset among them. None when the window cannot be formed.
fn lot_link(r: &Value, neu: bool, is_at: bool) -> Option<(String, String)> {
    const GENESIS: &str = "2009-01-03T00:00:00Z";
    let zone = r["departureTimezone"].as_str().unwrap_or("UTC");
    let departure = r["departureDate"].as_str()?;
    let (since, until) = match (is_at, neu) {
        (true, false) => (
            GENESIS.to_owned(),
            crate::tax_calendar::days_window(zone, "2021-02-28", "2021-02-28")?.1,
        ),
        (true, true) => crate::tax_calendar::days_window(zone, "2021-03-01", departure)?,
        (false, _) => (
            GENESIS.to_owned(),
            crate::tax_calendar::days_window(zone, departure, departure)?.1,
        ),
    };
    if since > until {
        return None;
    }
    let enc = |v: &str| v.replace(':', "%3A").replace('/', "%2F");
    let route = format!(
        "/transactions?period=all&flow=incoming&since={}&until={}&zone={}",
        enc(&since),
        enc(&until),
        enc(zone)
    );
    // Transactions cannot narrow to one asset, so the label names the window, not the lot.
    let label = t(match (is_at, neu) {
        (true, false) => "overview:exitTax.lots.openAlt",
        (true, true) => "overview:exitTax.lots.openNeu",
        _ => "overview:exitTax.lots.openAll",
    });
    Some((route, label))
}

fn holdings(app: &App, cx: &Cx<App>, tk: &Tk, r: &Value, f: &Facts) -> El {
    let body = r["walletHoldings"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|h| {
            vec![
                Cell::Name(
                    h["wallet"].as_str().unwrap_or("").to_owned(),
                    tk.tsm(500.0),
                    tk.fg,
                ),
                Cell::Asset(
                    h["asset"].as_str().unwrap_or("").to_owned(),
                    tk.tsm(400.0),
                    tk.muted_fg,
                ),
                Cell::Sens(btc(&h["quantitySats"]), tnum(tk.tsm(400.0)), tk.fg),
                Cell::Sens(money(&h["marketValue"], &f.ccy), tnum(tk.tsm(400.0)), tk.fg),
            ]
        })
        .map(|cells| (cells, None))
        .collect();
    let heads = [
        (t("overview:exitTax.columns.wallet"), false),
        (t("overview:exitTax.columns.asset"), false),
        (t("overview:exitTax.columns.quantity"), true),
        (t("overview:exitTax.columns.marketValue"), true),
    ];
    let title = t("overview:exitTax.holdings.title");
    card(
        tk,
        "et-holdings-card",
        title.clone(),
        Some(t("overview:exitTax.holdings.description")),
    )
    .child(table(app, cx, tk, "et-holdings", title, &heads, body))
}

/// Keep the receipt below its own export controls.
fn handoff(app: &App, tk: &Tk, facts: &Facts, layer: &mut Vec<El>) -> El {
    let incomplete = facts.incomplete();
    let what_if = app.reports.ledger.exit.assumed.is_some();
    let ui = &app.reports.ledger.exit;
    let busy = ui.active_export;
    let mut card = card(tk, "et-handoff", t("overview:exitTax.handoff.title"), None);
    if let Some(st) = &ui.status
        && st.pdf.is_none()
    {
        card = card.child(export_status(tk, st));
    }
    let note = |key: &str, glyph: &'static rune::Icon, ink: Color, body: String| {
        row()
            .key(key.to_owned())
            .w_full()
            .px(tk.r(EDGE))
            .pb(tk.r(0.75))
            .gap(tk.r(0.375))
            .items_start()
            .child(ic(glyph, tk.r(0.875), ink).mt(tk.r(0.0625)).a11y_hidden())
            .child(
                text(body)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .grow(1.0)
                    .w(0.0)
                    .min_w(0.0),
            )
    };
    if what_if {
        card = card.child(note(
            "et-handoff-market",
            &I::FLASK_CONICAL,
            inks(tk).gain,
            t("overview:exitTax.whatIf.exportsUseMarket"),
        ));
    }
    if incomplete {
        card = card.child(note(
            "et-draft",
            &I::TRIANGLE_ALERT,
            tk.warn.solid,
            t("overview:exitTaxReadiness.exportDraft"),
        ));
    }
    let privacy = t("overview:exitTax.handoff.pdfPrivacy");
    let background = if ui.include_pdf_identifiers {
        tk.warn.bg
    } else {
        Color::TRANSPARENT
    };
    card = card.child(
        row()
            .w_full()
            .px(tk.r(EDGE))
            .py(tk.r(0.625))
            .fill(background)
            .gap(tk.r(0.75))
            .center_y()
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .child(text(privacy.clone()).font(tk.txs(500.)).color(tk.fg).wrap())
                    .children(
                        (ui.hidden_by_preview && !ui.include_pdf_identifiers).then(|| {
                            text(t("reports:print.hiddenByPreview"))
                                .font(tk.txs(500.))
                                .color(tk.fg)
                                .wrap()
                        }),
                    )
                    .children(ui.include_pdf_identifiers.then(|| {
                        text(t("reports:print.privacyExit"))
                            .font(tk.txs(500.))
                            .color(tk.warn.text)
                            .wrap()
                    })),
            )
            .child(
                print::report_switch(tk, "et-pdf-private", ui.include_pdf_identifiers, &privacy)
                    .description(if ui.include_pdf_identifiers {
                        t("reports:print.privacyExit")
                    } else {
                        t("reports:print.hidden")
                    })
                    .disabled(busy.is_some())
                    .on_press(|a: &mut App| {
                        let ui = &mut a.reports.ledger.exit;
                        ui.hidden_by_preview = false;
                        ui.include_pdf_identifiers = !ui.include_pdf_identifiers;
                    }),
            ),
    );
    let mut file = |fmt: &'static str, title: String, detail: String, name: String| {
        let b = crate::ui::button::icon_button(
            tk,
            format!("et-export-{fmt}"),
            Variant::Ghost,
            tk.r(2.),
            if busy == Some(fmt) {
                &I::HOURGLASS
            } else {
                &I::DOWNLOAD
            },
            tk.r(1.),
            name,
        )
        .disabled(busy.is_some())
        .on_press(move |a: &mut App| export(a, fmt));
        let b = if fmt == "pdf" && !app.prefs.hide_sensitive() {
            crate::reports::report::print::actions(
                tk,
                "et-export-pdf",
                print::DirectSave {
                    enabled: busy.is_none(),
                    loading: busy == Some(fmt),
                    just_saved: print::just_saved(app, "reports:print.exit"),
                    draft: facts.quarantines > 0 || !facts.missing_fmv.is_empty(),
                },
                crate::reports::report::print::open_exit,
                |a| export(a, "pdf"),
            )
        } else {
            b
        };
        let glyph = if fmt == "pdf" {
            &I::FILE_TEXT
        } else {
            &I::FILE_SPREADSHEET
        };
        let entry = row()
            .key(format!("et-file-{fmt}"))
            .w_full()
            .px(tk.r(EDGE))
            .py(tk.r(0.5))
            .gap(tk.r(0.75))
            .center_y()
            .role("listitem")
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout()
            .child(ic(glyph, tk.r(1.125), tk.muted_fg).a11y_hidden())
            .child(
                text(title)
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .grow(1.)
                    .min_w(0.)
                    .wrap()
                    .help(detail),
            )
            .child(b);
        if fmt == "pdf"
            && let Some(pdf) = print::current_receipt(app)
        {
            return print::file_entry(app, tk, pdf, layer, "et", &[], entry);
        }
        entry
    };
    card.children(if busy.is_none() {
        crate::verify_qr::choice(app, tk, "et-proof", app.reports.ledger.exit.proof, |a| {
            a.reports.ledger.exit.proof = !a.reports.ledger.exit.proof;
        })
        .map(|row| row.px(tk.r(EDGE)).py(tk.r(0.5)))
    } else {
        None
    })
    .child(
        col()
            .w_full()
            .role("list")
            .child(file(
                "pdf",
                t("overview:exitTax.handoff.pdfTitle"),
                t("overview:exitTax.handoff.pdfDetail"),
                t("overview:exitTax.handoff.exportPdf"),
            ))
            .child(file(
                "xlsx",
                t("overview:exitTax.handoff.xlsxTitle"),
                t("overview:exitTax.handoff.xlsxDetail"),
                t("overview:exitTax.handoff.exportXlsx"),
            )),
    )
}

/// The last export's outcome, as Reports' Files strip: a tinted band with the message, the
/// managed file's Open and the reveal link, dismissible.
fn export_status(tk: &Tk, st: &ExportStatus) -> El {
    let ok = st.tone == Tone::Success;
    let (fill, ink, glyph) = if ok {
        (tk.good.solid.alpha(0.1), tk.good.text, &I::CIRCLE_CHECK)
    } else {
        (
            tk.destructive.alpha(0.1),
            tk.destructive,
            &I::TRIANGLE_ALERT,
        )
    };
    let mut body = col().grow(1.0).w(0.0).min_w(0.0).child(
        text(st.message.clone())
            .font(tk.tsm(400.0))
            .color(ink)
            .wrap_anywhere()
            .w_full(),
    );
    if ok && !st.actions.is_empty() {
        body = body.child(
            crate::toastopen::links(tk, &st.actions, |a| format!("et-export-{}", a.id))
                .mt(tk.r(0.375)),
        );
    }
    let mut strip = row()
        .key("et-export-status")
        .w_full()
        .px(tk.r(EDGE))
        .py(tk.r(0.625))
        .mb(tk.r(0.75))
        .gap(tk.r(0.75))
        .items_start()
        .fill(fill)
        .border_sides([1.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .role(if ok { "status" } else { "alert" })
        .child(ic(glyph, tk.r(1.0), ink).mt(tk.r(0.125)))
        .child(body);
    if let (true, Some(path)) = (ok, st.path.clone()) {
        strip = strip.child(
            w::button(
                tk,
                "et-export-open",
                Variant::Outline,
                Size::Xs,
                Some(&I::EXTERNAL_LINK),
                &t("common:actions.open"),
                true,
            )
            .on_press(move |a: &mut App| open_export(a, &path)),
        );
    }
    strip.child(crate::shell::transient::dismiss(
        tk,
        "et-export-status-dismiss",
        ink,
        |a: &mut App| a.reports.ledger.exit.status = None,
    ))
}

/// What the estimate rests on, as Reports' Rules card: the country and method, the departure
/// day in its zone, the destination and when the tax is collected, and each price it used.
fn basis(app: &App, tk: &Tk, r: &Value, f: &Facts) -> El {
    let ui = &app.reports.ledger.exit;
    let resolved = resolved_date(ui);
    let label_w = tk.r(7.5);
    let fact = |key: String, label: String, value: El| {
        row()
            .key(key)
            .w_full()
            .gap(tk.r(0.75))
            .items_start()
            .child(
                text(label)
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .w(label_w)
                    .min_w(label_w),
            )
            .child(value.grow(1.0).w(0.0).min_w(0.0))
    };
    let plain = |s: String| text(s).font(tk.tsm(400.0)).color(tk.fg).wrap();
    let with_sub = |main: El, sub: String, ink: Color| {
        col()
            .gap(tk.r(0.125))
            .child(main)
            .child(text(sub).font(tk.txs(400.0)).color(ink).wrap().w_full())
    };
    let destination = DESTINATIONS
        .iter()
        .find(|(v, ..)| *v == ui.destination)
        .map(|(_, _, long)| t(long))
        .unwrap_or_default();
    let (timing_title, timing_body) = if f.deferred {
        (
            "overview:exitTax.timing.deferredTitle",
            "overview:exitTax.timing.deferredBody",
        )
    } else {
        (
            "overview:exitTax.timing.dueTitle",
            "overview:exitTax.timing.dueBody",
        )
    };
    let mut dl = col()
        .w_full()
        .px(tk.r(EDGE))
        .pt(tk.r(0.25))
        .pb(tk.r(1.0))
        .gap(tk.r(0.5))
        .child(fact(
            "et-basis-region".into(),
            t("reports:rules.region"),
            plain(t(if f.is_at {
                "reports:rules.austria"
            } else {
                "reports:rules.generic"
            })),
        ))
        .child(fact(
            "et-basis-method".into(),
            t("overview:exitTax.headline.method"),
            plain(crate::reports::report::model::method_label(
                r["method"].as_str().unwrap_or(""),
            )),
        ))
        .child(fact(
            "et-basis-departure".into(),
            t("overview:exitTax.departureDate"),
            with_sub(
                plain(format_display(&resolved, lang())),
                r["departureTimezone"].as_str().unwrap_or("").to_owned(),
                tk.muted_fg,
            ),
        ))
        .child(fact(
            "et-basis-destination".into(),
            t("overview:exitTax.destination.label"),
            plain(destination),
        ))
        .child(fact(
            "et-basis-collection".into(),
            t("overview:exitTax.metrics.collection"),
            with_sub(plain(t(timing_title)), t(timing_body), tk.muted_fg),
        ));
    for (i, q) in r["fmvSource"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let source = q["source"].as_str().unwrap_or("missing");
        let missing = source == "missing";
        let assumed = source == "assumed";
        let as_of = q["asOf"]
            .as_str()
            .and_then(utc_timestamp)
            .map(|ts| {
                // `2025-11-10T12:04:00Z` → `Nov 10, 2025 · 12:04 UTC`.
                let (day, time) = ts.split_once('T').unwrap_or((&ts, ""));
                tr(
                    "overview:exitTaxFmv.asOfUtc",
                    &[
                        ("date", &format_display(day, lang())),
                        ("time", time.get(0..5).unwrap_or("")),
                    ],
                )
            })
            .unwrap_or_else(|| t("overview:exitTaxFmv.unavailable"));
        let source_label = t(&format!("overview:exitTaxFmv.source.{source}"));
        let main = if missing {
            crate::ui::tag(
                tk,
                tk.warn.solid,
                Some(&I::TRIANGLE_ALERT),
                source_label.clone(),
            )
        } else {
            text(money(&q["rate"], &f.ccy))
                .font(tnum(tk.tsm(400.0)))
                .color(tk.fg)
                .single_line()
        };
        let sub = if assumed {
            t("overview:exitTaxFmv.assumed")
        } else if missing {
            as_of
        } else {
            tr(
                "overview:exitTaxFmv.sourceAsOf",
                &[("source", &source_label), ("asOf", &as_of)],
            )
        };
        dl = dl.child(fact(
            format!("et-basis-fmv-{i}"),
            tr(
                "overview:exitTaxFmv.price",
                &[("asset", q["asset"].as_str().unwrap_or(""))],
            ),
            with_sub(main, sub, tk.muted_fg),
        ));
    }
    dl
}

// The daemon keeps its English contract. Only translate exact, known
// messages so a new or revised warning stays visible in full.
static EXIT_NOTES: std::sync::LazyLock<serde_json::Map<String, Value>> =
    std::sync::LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../reports/src/exit_tax_metadata.json"
        )))
        .expect("exit tax notes")
    });

fn exit_note(raw: &str) -> String {
    EXIT_NOTES
        .iter()
        .find(|(_, value)| value.as_str() == Some(raw))
        .map(|(key, _)| format!("overview:exitTax.assumptions.{key}"))
        .filter(|key| crate::i18n::has(key))
        .map(|key| t(&key))
        .unwrap_or_else(|| raw.to_owned())
}

fn assumptions(tk: &Tk, r: &Value) -> El {
    let mut list = col()
        .w_full()
        .px(tk.r(EDGE))
        .pt(tk.r(0.25))
        .pb(tk.r(1.0))
        .gap(tk.r(0.375))
        .role("list");
    for n in strings(&r["assumptions"]) {
        list = list.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .items_start()
                .role("listitem")
                .child(
                    row()
                        .h(tk.r(1.0))
                        .center_y()
                        .a11y_hidden()
                        .child(el().size(4.0, 4.0).radius(2.0).fill(tk.muted_fg.alpha(0.7))),
                )
                .child(
                    text(exit_note(&n))
                        .font(tk.txs(400.0).lh(tk.r(1.0)))
                        .color(tk.muted_fg)
                        .wrap()
                        .w(0.0)
                        .grow(1.0),
                ),
        );
    }
    let mut card = col()
        .w_full()
        .key("et-assumptions")
        .child(
            text(t("overview:exitTax.assumptions.title"))
                .px(tk.r(EDGE))
                .pb(tk.r(0.5))
                .font(tk.tsm(500.))
                .color(tk.fg),
        )
        .child(list);
    if let Some(gate) = r["reviewGate"].as_str().filter(|s| !s.is_empty()) {
        card = card.child(
            row()
                .key("et-review-gate")
                .w_full()
                .px(tk.r(EDGE))
                .py(tk.r(0.75))
                .gap(tk.r(0.5))
                .items_start()
                .fill(tk.muted.alpha(0.3))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(
                    ic(&I::SHIELD_CHECK, tk.r(0.875), tk.muted_fg)
                        .mt(tk.r(0.0625))
                        .a11y_hidden(),
                )
                .child(
                    text(exit_note(gate))
                        .font(tk.txs(400.0).lh(tk.r(1.0)))
                        .color(tk.muted_fg)
                        .wrap()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0),
                ),
        );
    }
    card
}

/// `formatUtcTimestamp`: an ISO instant with a `Z` or `±hh:mm` offset, re-expressed in UTC,
/// keeping its fractional seconds (`2024-12-31T12:34:56.123456+01:00` → `…11:34:56.123456Z`).
pub fn utc_timestamp(v: &str) -> Option<String> {
    let (body, offset) = if let Some(b) = v.strip_suffix('Z') {
        (b, 0i64)
    } else {
        let (b, off) = v.split_at(v.len().checked_sub(6)?);
        let sign = match off.as_bytes().first()? {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        let (h, m) = off[1..].split_once(':')?;
        (
            b,
            sign * (h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?),
        )
    };
    let (main, frac) = match body.split_once('.') {
        Some((m, f)) if !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()) => {
            (m, format!(".{f}"))
        }
        Some(_) => return None,
        None => (body, String::new()),
    };
    let (date, time) = main.split_once('T')?;
    let (y, m, d) = (
        date.get(0..4)?.parse::<i32>().ok()?,
        date.get(5..7)?.parse::<u32>().ok()?,
        date.get(8..10)?.parse::<u32>().ok()?,
    );
    let mut parts = time.split(':');
    let (hh, mm) = (
        parts.next()?.parse::<i64>().ok()?,
        parts.next()?.parse::<i64>().ok()?,
    );
    let ss = parts
        .next()
        .map(|s| s.parse::<i64>())
        .transpose()
        .ok()?
        .unwrap_or(0);
    let total = days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss - offset * 60;
    let (day, sec) = (total.div_euclid(86_400), total.rem_euclid(86_400));
    let (y, m, d) = civil(day);
    // `toISOString()` always prints milliseconds; `.000` gives way to the original fraction.
    let frac = if frac.is_empty() { String::new() } else { frac };
    Some(format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{frac}Z",
        sec / 3600,
        sec / 60 % 60,
        sec % 60
    ))
}

// ---- Scenes -------------------------------------------------------------------------------

pub fn scene_set_date(app: &mut App, day: &str) {
    app.reports.ledger.exit.date = day.into();
    prime(app);
}

/// Scene setup: a what-if BTC price.
pub fn scene_set_assumed(app: &mut App, price: &str) {
    set_assumed(app, Some(price.to_owned()));
    prime(app);
}

pub fn scene_set_destination(app: &mut App, dest: &str) {
    app.reports.ledger.exit.destination = dest.into();
    prime(app);
}

pub fn scene_open_picker(app: &mut App) {
    let current = resolved_date(&app.reports.ledger.exit);
    date_picker::toggle_open(app, PICKER, "et-date", &current);
}

/// Writes the PDF handoff into the book's exports folder and settles as if the Save As was
/// cancelled (the managed file stays, as the web reports it).
pub fn scene_exported(app: &mut App) {
    export(app, "pdf");
    crate::reports::pump_until(app, |a| {
        a.reports.ledger.exit.pending_save.is_some()
            || a.reports.ledger.exit.active_export.is_none()
    });
    if let Some((fmt, path)) = app.reports.ledger.exit.pending_save.take() {
        saved(app, fmt, path, Ok(None), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assumptions_translate_known_messages_and_preserve_unrecognized_ones() {
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            crate::i18n::set_lang(lang);
            for raw in EXIT_NOTES.values() {
                let shown = exit_note(raw.as_str().unwrap());
                assert!(!shown.starts_with("EXIT") && !shown.contains("kassiber rates"));
            }
            assert_eq!(exit_note("new caution"), "new caution");
        }
    }

    #[test]
    fn typed_prices_read_in_either_notation() {
        for (raw, want) in [
            ("150000", Some("150000")),
            ("150.000", Some("150000")),
            ("150,000", Some("150000")),
            ("€ 150'000,50", Some("150000.5")),
            ("98500.50", Some("98500.5")),
            ("98.500,25", Some("98500.25")),
            ("0.5", Some("0.5")),
            ("007", Some("7")),
            ("0", None),
            ("0,00", None),
            ("-5", None),
            ("abc", None),
            ("1.2.3", None),
            ("1234567890123", None),
            ("", None),
        ] {
            assert_eq!(parse_price(raw).as_deref(), want, "{raw}");
        }
    }

    #[test]
    fn a_what_if_price_keys_its_own_preview() {
        let mut ui = ExitUi {
            date: "2025-11-10".into(),
            ..ExitUi::default()
        };
        let market = ui.preview_key();
        assert_eq!(market, ui.market_key());
        ui.assumed = Some("150000".into());
        let what_if: Value = serde_json::from_str(&ui.preview_key()).unwrap();
        assert_eq!(what_if["assumed_btc_price"], json!("150000"));
        assert_eq!(what_if["departure_date"], json!("2025-11-10"));
        assert_eq!(ui.market_key(), market);
        // Leaving the page drops the what-if price with the other inputs.
        ui.basis_open = true;
        ui.leave();
        assert!(!ui.basis_open);
        assert!(ui.assumed.is_none());
    }

    #[test]
    fn exit_pdf_masks_identifiers_by_default_on_each_visit() {
        let mut app = crate::app::tests::quiet_app();
        export(&mut app, "pdf");
        assert_eq!(app.sent.last().unwrap().1["privacy_mode"], true);
        app.reports.ledger.exit.active_export = None;
        app.reports.ledger.exit.include_pdf_identifiers = true;
        export(&mut app, "pdf");
        assert_eq!(app.sent.last().unwrap().1["privacy_mode"], false);
        assert!(app.reports.ledger.exit.include_pdf_identifiers);
        hide_pdf_identifiers(&mut app);
        assert_eq!(options(&app, "pdf")["privacy_mode"], true);
        app.reports.ledger.exit.include_pdf_identifiers = true;
        app.reports.ledger.exit.leave();
        assert!(!app.reports.ledger.exit.include_pdf_identifiers);
        app.reports.ledger.exit.active_export = None;
        export(&mut app, "xlsx");
        assert!(app.sent.last().unwrap().1.get("privacy_mode").is_none());
    }

    /// Mounting the page and setting a what-if price read the local preview only; the rate
    /// fetch goes out from the button alone, once, and never during a sync.
    #[test]
    fn only_the_fetch_button_asks_for_a_rate() {
        let rates = |app: &App| {
            app.sent
                .iter()
                .filter(|(k, _)| k == "ui.rates.latest")
                .count()
        };
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/exit-tax".into());
        crate::reports::ledger::poll(&mut app, &mut Tx::default());
        assert!(
            app.sent
                .iter()
                .any(|(k, _)| k == "ui.reports.exit_tax_preview"),
            "{:?}",
            app.sent
        );
        app.reports.ledger.exit.date = "2025-11-10".into();
        set_assumed(&mut app, Some("150000".into()));
        crate::reports::ledger::poll(&mut app, &mut Tx::default());
        assert!(
            app.sent
                .iter()
                .any(|(k, a)| k == "ui.reports.exit_tax_preview"
                    && a["assumed_btc_price"] == json!("150000")),
            "{:?}",
            app.sent
        );
        assert_eq!(rates(&app), 0);
        app.busy.syncing = true;
        fetch_price(&mut app);
        assert_eq!(rates(&app), 0);
        app.busy.syncing = false;
        fetch_price(&mut app);
        fetch_price(&mut app);
        assert_eq!(rates(&app), 1);
        assert!(app.busy.rate_refresh);
    }

    #[test]
    fn maintained_preview_rechecks_stale_shell_status_locally() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/exit-tax".into());
        app.badges = Some(crate::model::Badges {
            journals_needs_processing: true,
            ..Default::default()
        });
        let generation = app.book_generation;
        for needs in [true, false] {
            let ui = &mut app.reports.ledger.exit;
            ui.queue.push_back(Some(ui.today_key()));
            on_reply(
                &mut app,
                "reports.ledger.exit.preview",
                &Reply {
                    kind: "ui.reports.exit_tax_preview".into(),
                    data: json!({"status":{"needsJournals":needs}}),
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
            assert_eq!(app.sent.is_empty(), needs);
        }
        assert_eq!(
            app.sent,
            [
                ("ui.overview.snapshot".into(), Value::Null),
                ("ui.review.badges".into(), Value::Null),
            ]
        );
        assert_eq!(app.book_generation, generation);
        assert!(app.badges.as_ref().unwrap().journals_needs_processing);
    }

    /// A what-if answer has no missing BTC quote, but readiness speaks for the export, which
    /// uses market quotes: the market preview's missing price still shows.
    #[test]
    fn readiness_follows_market_quotes_under_a_what_if_price() {
        let mut ui = ExitUi {
            date: "2025-11-10".into(),
            ..ExitUi::default()
        };
        let unpriced = json!({"status": {"missingFmvAssets": ["BTC"]}});
        ui.cache
            .insert(ui.market_key(), Load::Ready(unpriced.clone()));
        assert!(Facts::of_page(&ui, &unpriced).incomplete());
        ui.assumed = Some("150000".into());
        let what_if = json!({"status": {"missingFmvAssets": []}, "assumedBtcPrice": 150000});
        let f = Facts::of_page(&ui, &what_if);
        assert_eq!(f.missing_fmv, vec!["BTC".to_owned()]);
        assert!(f.incomplete());
        // Without a what-if price the shown answer is the market one.
        ui.assumed = None;
        assert!(!Facts::of_page(&ui, &what_if).incomplete());
    }

    /// Another book opens (outside a session start) while the old book's estimate is being
    /// read, and the page asks the same of the new one: the old estimate is not cached as the
    /// new book's, and the new one lands.
    #[test]
    fn a_book_switch_drops_the_old_books_preview() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/exit-tax".into());
        let reply = |data: Value| Reply {
            kind: "ui.reports.exit_tax_preview".into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            reply(json!({ "activeProfileId": "b" })),
        );
        app.reports.ledger.book = Some("a".into());
        let today = app.reports.ledger.exit.today_key();
        app.reports.ledger.exit.queue.push_back(Some(today.clone()));
        crate::reports::ledger::poll(&mut app, &mut Tx::default());
        on_reply(
            &mut app,
            "reports.ledger.exit.preview",
            &reply(json!({ "book": "a" })),
        );
        assert!(matches!(
            app.reports.ledger.exit.cache.get(&today),
            Some(Load::Loading)
        ));
        on_reply(
            &mut app,
            "reports.ledger.exit.preview",
            &reply(json!({ "book": "b" })),
        );
        match app.reports.ledger.exit.cache.get(&today) {
            Some(Load::Ready(v)) => assert_eq!(v["book"], "b"),
            _ => panic!("the new book's estimate lands"),
        }
    }

    /// A book refresh while the first estimate is out: that answer predates the refresh, so it
    /// is not cached, and the estimate is asked again and lands.
    #[test]
    fn a_refresh_drops_the_estimate_asked_before_it() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/exit-tax".into());
        let reply = |data: Value| Reply {
            kind: "ui.reports.exit_tax_preview".into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        crate::reports::ledger::poll(&mut app, &mut Tx::default());
        let today = app.reports.ledger.exit.today_key();
        assert_eq!(app.reports.ledger.exit.queue.len(), 1);
        app.book_generation += 1;
        crate::reports::ledger::poll(&mut app, &mut Tx::default());
        assert_eq!(app.reports.ledger.exit.queue.len(), 2, "asked again");
        on_reply(
            &mut app,
            "reports.ledger.exit.preview",
            &reply(json!({ "n": "before" })),
        );
        assert!(matches!(
            app.reports.ledger.exit.cache.get(&today),
            Some(Load::Loading)
        ));
        on_reply(
            &mut app,
            "reports.ledger.exit.preview",
            &reply(json!({ "n": "after" })),
        );
        match app.reports.ledger.exit.cache.get(&today) {
            Some(Load::Ready(v)) => assert_eq!(v["n"], "after"),
            _ => panic!("the refreshed estimate lands"),
        }
    }
}
