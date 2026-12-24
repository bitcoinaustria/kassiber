//! The Transactions screen (ui-tauri/src/routes/Transactions.tsx + components/transactions/dashboard).
//!
//! `model` holds rows, filters, periods and the server args; `workbench` the period nav, metric
//! tiles and flow chart; `table` the table card (toolbar, filters, chips, rows, footer, row menu);
//! `export` the export dialog. State lives in `TxUi`; loads start from `poll`, which also reads
//! the URL-style params carried in `app.route` (`/transactions?period=…&tx=…`).

mod export;
mod menu;
pub mod model;
mod style;
pub(crate) use style::{amount_color, flow_tile};
mod table;
mod timeline;
mod workbench;

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use rune::{Cx, El, KeyEvent, Tx, col, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply, ToastTone};
use crate::i18n::t;
use crate::theme::Tk;
use crate::ui::surface;
use model::*;

/// Which transactions popup is open (one at a time).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popup {
    Year,
    Filters,
    FiltersSub(&'static str),
    StatusHeader,
    NetworkHeader,
    RowMenu(String),
    ExportFormat,
    ExportPeriod,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum ListState {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(String),
}

/// What the workbench and the period nav read from `ui.transactions.dashboard`.
#[derive(Clone, Debug, Default)]
pub struct Dash {
    pub years: Vec<BookYear>,
    pub earliest: String,
    pub latest: String,
    pub timezone: String,
    pub auto: Option<Period>,
    pub summary: Value,
    pub buckets: Vec<Value>,
    pub bucket_size: String,
    pub swap_candidate_total: Option<f64>,
}

pub struct TxUi {
    timeline: timeline::Timeline,
    answers: timeline::answer::Answers,
    tails: timeline::tail::Tails,
    pub period: Period,
    pub filters: Filters,
    pub rows: Vec<Row>,
    /// Indices into `rows` after the client filter and sort.
    pub filtered: Vec<usize>,
    pub total: usize,
    pub next_cursor: Option<String>,
    pub has_more: bool,
    pub list: ListState,
    pub refreshing: bool,
    pub loading_more: bool,
    more_failed: bool,
    /// The args (JSON) of the rows on screen; a change starts a fresh load.
    pub list_key: String,
    /// The args the rows on screen answered.
    shown_key: String,
    /// In-flight list requests in send order: (args key, is a next-page load). None: asked
    /// before a book switch, dropped when it answers.
    pub queue: VecDeque<(Option<String>, bool)>,
    pub dash: Option<Dash>,
    pub dash_key: String,
    pub dash_queue: VecDeque<Option<String>>,
    pub dash_failed: bool,
    pub candidates: Candidates,
    /// transaction id → loan role.
    pub loans: HashMap<String, String>,
    pub loans_requested: bool,
    /// `App::book_generation` of the loan read: a book refresh (a loan marked in the detail
    /// panel) reads the loan roles again.
    pub loans_generation: u64,
    pub popup: Option<Popup>,
    pub expanded: bool,
    pub chart_count: bool,
    pub chart_external: bool,
    pub hover_bar: Option<(String, Segment)>,
    pub route_seen: String,
    pub confirm_exclude: Option<(String, rune::TextEdit, Value)>,
    pub export: export::ExportUi,
    /// Ids a book refresh brought in, highlighted until `highlight_until`.
    pub highlighted: HashSet<String>,
    pub highlight_until: f64,
    pub seen_tx_count: Option<f64>,
    pub book: Option<String>,
    /// UI CPU of the last refilter/sort (µs), for the pilot's measurements.
    pub last_refilter_us: u128,
    /// Scroll the table back to the top on the next poll (filter or sort changed).
    pub scroll_top: bool,
    row_ids: HashSet<String>,
    /// Wallet legs depend on the loaded pages, independent of the selected filter.
    wallet_labels: std::cell::OnceCell<Vec<String>>,
    /// Changes whenever the list may no longer have its previous prefix.
    pub(crate) order_version: u64,
    visible_end: Option<usize>,
    filtered_with: Option<(Filters, bool, Candidates)>,
    /// Identity of the replacement page. Appends leave existing row content alone.
    pub generation: u64,
}

impl Default for TxUi {
    fn default() -> Self {
        TxUi {
            timeline: Default::default(),
            answers: Default::default(),
            tails: Default::default(),
            period: Period::Auto,
            filters: Filters::default(),
            rows: vec![],
            filtered: vec![],
            total: 0,
            next_cursor: None,
            has_more: false,
            list: ListState::Idle,
            refreshing: false,
            loading_more: false,
            more_failed: false,
            list_key: String::new(),
            shown_key: String::new(),
            queue: VecDeque::new(),
            dash: None,
            dash_key: String::new(),
            dash_queue: VecDeque::new(),
            dash_failed: false,
            candidates: Candidates::default(),
            loans: HashMap::new(),
            loans_requested: false,
            loans_generation: 0,
            popup: None,
            expanded: false,
            chart_count: false,
            chart_external: false,
            hover_bar: None,
            route_seen: String::new(),
            confirm_exclude: None,
            export: Default::default(),
            highlighted: HashSet::new(),
            highlight_until: 0.0,
            seen_tx_count: None,
            book: None,
            last_refilter_us: 0,
            scroll_top: false,
            row_ids: HashSet::new(),
            wallet_labels: Default::default(),
            order_version: 0,
            visible_end: None,
            filtered_with: None,
            generation: 0,
        }
    }
}

// Versions must not repeat when another book opens with the same row IDs.
fn next_version() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl TxUi {
    fn empty_period(&self) -> bool {
        self.list == ListState::Ready
            && !self.refreshing
            && !self.has_more
            && self.rows.is_empty()
            && self.filters.active_count() == 0
            && self.dash.as_ref().is_some_and(|d| d.buckets.is_empty())
            && !self.dash_failed
    }

    /// Auto shows all history on the timeline and the dashboard's suggested period in the table.
    pub fn resolved(&self) -> Period {
        match self.period {
            Period::Auto if self.timeline.open => Period::Range(Range::All),
            Period::Auto => self
                .dash
                .as_ref()
                .and_then(|d| d.auto)
                .unwrap_or(Period::Range(Range::Y1)),
            p => p,
        }
    }

    pub fn years(&self) -> &[BookYear] {
        self.dash
            .as_ref()
            .map(|d| d.years.as_slice())
            .unwrap_or(&[])
    }

    /// Re-runs the client filter and sort over the loaded rows.
    pub fn refilter(&mut self, fiat: bool) {
        self.filtered.clear();
        self.order_version = next_version();
        self.filtered_with = Some((self.filters.clone(), fiat, self.candidates.clone()));
        self.append_from(0, fiat);
    }

    fn append_from(&mut self, start: usize, fiat: bool) {
        let started = Instant::now();
        let sorted = self.filtered.len();
        let matches = row_filter(&self.filters, &self.candidates);
        self.filtered
            .extend((start..self.rows.len()).filter(|&i| matches(&self.rows[i])));
        if start == 0 || self.filtered.len() != sorted {
            self.timeline.invalidate();
        }
        if sort_indices(
            &self.rows,
            &mut self.filtered,
            sorted,
            self.filters.sort,
            fiat,
            &self.candidates,
        ) {
            self.order_version = next_version();
        }
        self.last_refilter_us = started.elapsed().as_micros();
    }

    pub(crate) fn invalidate_wallet_labels(&mut self) {
        self.wallet_labels.take();
    }

    /// Detaches large transaction storage for off-thread retirement on reload / book switch.
    pub(crate) fn take_heavy(&mut self) -> (usize, impl Send + use<>) {
        let timeline = std::mem::take(&mut self.timeline);
        let count = self.rows.len();
        let rows = std::mem::take(&mut self.rows);
        let row_ids = std::mem::take(&mut self.row_ids);
        let filtered = std::mem::take(&mut self.filtered);
        (count, (rows, row_ids, filtered, timeline))
    }

    /// Filter options of the Wallet submenu: the distinct legs of loaded rows' wallets.
    pub fn wallet_options(&self) -> Vec<String> {
        let mut v = self
            .wallet_labels
            .get_or_init(|| {
                let mut seen = HashSet::new();
                let mut labels: Vec<_> = self
                    .rows
                    .iter()
                    .flat_map(Row::wallet_legs)
                    .flatten()
                    .filter(|label| seen.insert(*label))
                    .map(str::to_owned)
                    .collect();
                labels.sort_by_cached_key(|label| label.to_lowercase());
                labels
            })
            .clone();
        if let Some(k) = self.filters.leg_wallet()
            && !v.iter().any(|x| x == k)
        {
            let lower = k.to_lowercase();
            let i = v.partition_point(|label| label.to_lowercase() <= lower);
            v.insert(i, k.to_owned());
        }
        v
    }
}

pub fn fiat_mode(app: &App) -> bool {
    app.prefs.currency == crate::app::Currency::Fiat
}

/// Applies a filter change: refilter, sync the URL, close popups.
pub fn changed(app: &mut App) {
    let fiat = fiat_mode(app);
    app.txs.refilter(fiat);
    app.txs.popup = None;
    app.txs.scroll_top = true;
    write_url(app);
}

// ---- URL ----------------------------------------------------------------------------------

fn query_params(route: &str) -> Vec<(String, String)> {
    let q = route.split_once('?').map(|(_, q)| q).unwrap_or("");
    let q = q.split('#').next().unwrap_or("");
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                Ok(v) => {
                    out.push(v);
                    i += 2;
                }
                Err(_) => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b',' => {
                (c as char).to_string()
            }
            _ => format!("%{c:02X}"),
        })
        .collect()
}

/// Reads the route's params into the filter state (the `TransactionsDashboard` URL codec). An
/// absent param keeps the period and sort (they are remembered); other filters follow the URL.
fn apply_route(app: &mut App) {
    let route = app.route.0.clone();
    app.txs.route_seen = route.clone();
    let p = query_params(&route);
    let get = |k: &str| {
        p.iter()
            .find(|(x, _)| x == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.trim().is_empty())
    };
    if let Some(per) = get("period").and_then(|v| Period::parse(&v)) {
        app.txs.period = per;
    }
    let sort = app.txs.filters.sort;
    let mut f = Filters {
        quick: get("quick").and_then(|v| Quick::parse(&v)),
        ..Filters::default()
    };
    if let Some(w) = get("wallet") {
        f.breakdown = Some(Breakdown {
            network: false,
            key: w.trim().to_owned(),
            leg: true,
        });
    } else if let Some(n) = get("network") {
        f.breakdown = Some(Breakdown {
            network: true,
            key: n,
            leg: false,
        });
    }
    if let Some(ids) = get("txids") {
        let mut v: Vec<String> = Vec::new();
        for id in ids.split(',').map(str::trim).filter(|x| !x.is_empty()) {
            if !v.iter().any(|x| x == id) && v.len() < 128 {
                v.push(id.to_owned());
            }
        }
        f.txids = v;
    }
    f.range = DateRange::parse(get("since"), get("until"), get("zone"));
    f.status = get("status").and_then(|v| Status::ALL.into_iter().find(|s| s.param() == v));
    f.flow = get("flow").and_then(|v| Flow::parse(&v));
    f.payment = get("payment").filter(|v| PAYMENTS.contains(&v.as_str()));
    f.with_fees = get("fees").is_some_and(|v| matches!(v.as_str(), "with-fees" | "true" | "1"));
    f.sort = match (get("sort").as_deref(), get("order").as_deref()) {
        (Some(k @ ("date" | "amount")), Some(o @ ("asc" | "desc"))) => Some((
            if k == "date" {
                SortKey::Date
            } else {
                SortKey::Amount
            },
            if o == "asc" { Dir::Asc } else { Dir::Desc },
        )),
        _ => sort,
    };
    app.txs.filters = f;
    let fiat = fiat_mode(app);
    app.txs.refilter(fiat);
    let tx_param = get("tx")
        .or_else(|| get("transaction"))
        .or_else(|| get("transactionId"));
    // Normalise the route (legacy keys dropped, period always written) without re-reading it.
    write_url(app);
    if let Some(id) = tx_param {
        let tab = get("tab")
            .filter(|t| ["details", "classify", "pricing", "tax", "linked"].contains(&t.as_str()))
            .unwrap_or_else(|| "details".into());
        set_detail_param(app, Some(&id), &tab);
        crate::txdetail::open(app, &id, &tab);
    }
}

fn build_route(q: &[(String, String)]) -> String {
    let s = q
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    format!("/transactions?{s}")
}

/// Writes the filter state back into `app.route` in place (`history.replaceState`), keeping
/// the detail params.
pub fn write_url(app: &mut App) {
    let keep: Vec<(String, String)> = query_params(&app.route.0)
        .into_iter()
        .filter(|(k, _)| ["tx", "tab", "qrow"].contains(&k.as_str()))
        .collect();
    let ui = &app.txs;
    let f = &ui.filters;
    let mut q: Vec<(String, String)> = vec![("period".into(), ui.period.param())];
    if let Some(x) = f.quick {
        q.push(("quick".into(), x.param().into()));
    }
    if let Some(b) = &f.breakdown {
        q.push((
            if b.network { "network" } else { "wallet" }.into(),
            b.key.clone(),
        ));
    }
    if !f.txids.is_empty() {
        q.push(("txids".into(), f.txids.join(",")));
    }
    if let Some(r) = &f.range {
        q.push(("since".into(), r.window.since.clone()));
        q.push(("until".into(), r.window.until.clone()));
        if let Some(z) = &r.zone {
            q.push(("zone".into(), z.clone()));
        }
    }
    if let Some(s) = f.status {
        q.push(("status".into(), s.param().into()));
    }
    if let Some(fl) = f.flow {
        q.push(("flow".into(), fl.param().into()));
    }
    if let Some(p) = &f.payment {
        q.push(("payment".into(), p.clone()));
    }
    if f.with_fees {
        q.push(("fees".into(), "with-fees".into()));
    }
    if let Some((k, d)) = f.sort {
        q.push((
            "sort".into(),
            if k == SortKey::Date { "date" } else { "amount" }.into(),
        ));
        q.push(("order".into(), d.param().into()));
    }
    q.extend(keep);
    app.route.0 = build_route(&q);
    app.txs.route_seen = app.route.0.clone();
}

/// Sets or clears the detail params (`updateTransactionDetailParams`).
pub fn set_detail_param(app: &mut App, id: Option<&str>, tab: &str) {
    let mut q: Vec<(String, String)> = query_params(&app.route.0)
        .into_iter()
        .filter(|(k, _)| {
            !["tx", "transaction", "transactionId", "tab", "qrow"].contains(&k.as_str())
        })
        .collect();
    if let Some(id) = id {
        q.push(("tx".into(), id.to_owned()));
        if tab != "details" {
            q.push(("tab".into(), tab.to_owned()));
        }
    }
    app.route.0 = build_route(&q);
    app.txs.route_seen = app.route.0.clone();
}

/// Opens the detail panel on a row (`openTransactionDetail`).
pub fn open_detail(app: &mut App, id: &str, tab: &str) {
    app.txs.popup = None;
    set_detail_param(app, Some(id), tab);
    crate::txdetail::open(app, id, tab);
    // "Save & next" walks the table's current order.
    let ids: Vec<String> = app
        .txs
        .filtered
        .iter()
        .map(|&i| app.txs.rows[i].id.clone())
        .collect();
    crate::txdetail::set_nav_list(app, ids);
}

// ---- Loading ------------------------------------------------------------------------------

fn dash_args(ui: &TxUi) -> Value {
    let resolved = ui.resolved();
    let mut m = serde_json::Map::new();
    let period = match resolved {
        // The daemon knows calendar ranges by their window; `since`/`until` below carry it.
        Period::Year(_) | Period::Range(crate::transactions::model::Range::Ytd) => {
            "1year".to_owned()
        }
        p => p.param(),
    };
    m.insert("period".into(), json!(period));
    if let Some(w) = period_window(resolved, ui.years()) {
        m.insert("since".into(), json!(w.since));
        m.insert("until".into(), json!(w.until));
    }
    m.insert("resolveAuto".into(), json!(ui.period == Period::Auto));
    m.insert("timezone".into(), json!("UTC"));
    if let Some(w) = ui.filters.leg_wallet() {
        m.insert("wallet".into(), json!(w));
    }
    Value::Object(m)
}

/// Leaving `/transactions` (`crate::shell::on_leave`): `TransactionsDashboard` unmounts, so its
/// `useState`s start over next visit: the expanded table, the chart's metric and mode, open
/// menus and prompts, and the export dialog's choices (format, period, wallets). Filters live
/// in the URL, the sort in `kb.ui`, the reads in React Query's cache: kept. A running export
/// keeps its dialog until it answers.
pub fn on_leave(app: &mut App) {
    timeline::answer::leave(app);
    let ui = &mut app.txs;
    ui.timeline = Default::default();
    ui.popup = None;
    ui.confirm_exclude = None;
    ui.expanded = false;
    ui.visible_end = None;
    ui.chart_count = false;
    ui.chart_external = false;
    ui.hover_bar = None;
    if !ui.export.busy {
        let e = std::mem::take(&mut ui.export);
        ui.export = export::ExportUi {
            queue: e.queue,
            wallets: e.wallets,
            viewer_tz: e.viewer_tz,
            pending_save: e.pending_save,
            ..Default::default()
        };
    }
}

/// Starts whatever the screen needs. Called every frame while Transactions is shown.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.route.path() != "/transactions" {
        return app.txs.timeline.fold.clear();
    }
    if app.txs.scroll_top {
        app.txs.scroll_top = false;
        tx.scroll_to_instant("txs-scroll", 0.0, 0.0);
    }
    let changed = step(app);
    let prefetched = timeline::poll(app);
    let paths = timeline::paths::poll(app);
    let answers = timeline::answer::poll(app, tx) | timeline::tail::poll(app);
    let folded = if app.txs.timeline.open
        && !app.txs.answers.showing()
        && !app.txs.expanded
        && !app.prefs.hide_sensitive()
        && !app.locked
        && !app.txs.refreshing
    {
        app.txs
            .timeline
            .fold
            .poll(tx, app.shell.marks.reduced_motion())
    } else {
        app.txs.timeline.fold.clear()
    };
    export::poll(app, tx) || changed || prefetched || paths || answers || folded
}

/// Headless runs render on a virtual clock: load the screen's reads before frame 0 (scenes).
/// With `all_pages`, follows the cursor to the last page.
pub fn prime(app: &mut App, all_pages: bool) {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    // A book without an identity redirects to Welcome. No list can arrive
    // once the screen is gone, including after a lock during the wait.
    while app.route.path() == "/transactions" {
        step(app);
        if app.txs.timeline.open && !all_pages {
            timeline::poll(app);
            timeline::paths::poll(app);
        }
        if all_pages && app.txs.queue.is_empty() && app.txs.has_more {
            load_more(app);
        }
        let idle =
            app.txs.queue.is_empty() && app.txs.dash_queue.is_empty() && app.pending.is_empty();
        if (idle && (!all_pages || !app.txs.has_more) && !app.txs.list_key.is_empty())
            || Instant::now() > deadline
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.pump();
    }
}

/// The work of `poll` that needs no `Tx`.
fn step(app: &mut App) -> bool {
    if app.route.path() != "/transactions" {
        return false;
    }
    let mut changed = false;
    // A book switch resets the screen's per-book state (the sort is remembered globally).
    let book = app
        .read("ui.profiles.snapshot")
        .and_then(|p| p.get("activeProfileId"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    if book.is_some() && app.txs.book.is_some() && book != app.txs.book {
        let sort = app.txs.filters.sort;
        let old = std::mem::take(&mut app.txs);
        app.txs = TxUi {
            filters: Filters {
                sort,
                ..Filters::default()
            },
            // Reads still out keep their place, so their answers are dropped rather than taken
            // as the new book's (the args do not name the book).
            queue: old
                .queue
                .into_iter()
                .map(|(_, more)| (None, more))
                .collect(),
            dash_queue: old.dash_queue.iter().map(|_| None).collect(),
            ..TxUi::default()
        };
        changed = true;
    }
    if book.is_some() {
        app.txs.book = book;
    }
    if app.route.0 != app.txs.route_seen {
        apply_route(app);
        changed = true;
    }
    if !app.txs.loans_requested || app.txs.loans_generation != app.book_generation {
        app.txs.loans_requested = true;
        app.txs.loans_generation = app.book_generation;
        app.send("ui.loans.list", Value::Null, "txs.loans");
    }
    // A book refresh that changed the transaction count reloads, highlighting the new rows.
    let count = app
        .snapshot()
        .and_then(|s| s.status.as_ref())
        .and_then(|s| s.transaction_count);
    if count.is_some()
        && app.txs.seen_tx_count.is_some()
        && count != app.txs.seen_tx_count
        && !app.txs.rows.is_empty()
    {
        app.txs.list_key.clear();
        app.txs.dash_key.clear();
        app.txs.highlight_until = -1.0; // armed: the next fresh page marks its new ids
    }
    if count.is_some() {
        app.txs.seen_tx_count = count;
    }
    if !app.txs.highlighted.is_empty()
        && app.txs.highlight_until > 0.0
        && app.clock > app.txs.highlight_until
    {
        app.txs.highlighted.clear();
        changed = true;
    }
    let dash = dash_args(&app.txs).to_string();
    if dash != app.txs.dash_key {
        app.txs.dash_key = dash.clone();
        app.txs.dash_queue.push_back(Some(dash.clone()));
        app.send(
            "ui.transactions.dashboard",
            serde_json::from_str(&dash).unwrap_or(Value::Null),
            "txs.dash",
        );
    }
    // `auto` waits for the daemon's resolution before the first list load.
    let waiting_auto = app.txs.period == Period::Auto
        && !app.txs.timeline.open
        && app.txs.dash.is_none()
        && !app.txs.dash_failed;
    if !waiting_auto {
        let fiat = fiat_mode(app);
        let ui = &app.txs;
        let mut args = list_args(&ui.filters, ui.resolved(), ui.years(), fiat, &ui.candidates);
        if ui.timeline.open {
            args["questions"] = json!(true);
        }
        let args = args.to_string();
        if args != app.txs.list_key {
            app.txs.list_key = args.clone();
            app.txs.queue.push_back((Some(args.clone()), false));
            app.txs.refreshing = !app.txs.rows.is_empty();
            app.txs.loading_more = false;
            if app.txs.rows.is_empty() {
                app.txs.list = ListState::Loading;
            }
            app.send(
                "ui.transactions.list",
                serde_json::from_str(&args).unwrap_or(Value::Null),
                "txs.list",
            );
            changed = true;
        }
    }
    changed
}

/// Loads the next page (infinite scroll).
pub fn load_more(app: &mut App) {
    let ui = &app.txs;
    if !ui.has_more
        || ui.loading_more
        || ui.refreshing
        || app.busy.syncing
        || timeline::showing_single_row(ui)
    {
        return;
    }
    let Some(cursor) = ui.next_cursor.clone() else {
        return;
    };
    let mut args: Value = serde_json::from_str(&ui.list_key).unwrap_or(json!({}));
    args["cursor"] = json!(cursor);
    // Cursor identity depends on filters and sort, not the batch size.
    if ui.timeline.open && !ui.expanded {
        args["limit"] = json!(500);
    }
    let key = ui.list_key.clone();
    app.txs.loading_more = true;
    app.txs.queue.push_back((Some(key), true));
    app.send("ui.transactions.list", args, "txs.list");
}

/// Re-reads after a mutation (the web invalidates every daemon query).
pub fn refresh_all(app: &mut App) {
    app.txs.list_key.clear();
    app.txs.dash_key.clear();
    app.txs.loans_requested = false;
    app.refresh_reads();
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "txs.list" => on_list(app, r),
        "txs.timeline" => timeline::reply(app, r),
        "txs.timeline.paths" => timeline::paths::reply(app, r),
        other if other.starts_with(timeline::tail::TAG) => timeline::tail::reply(app, other, r),
        other if other.starts_with(timeline::answer::TAG) => timeline::answer::reply(app, other, r),
        "txs.dash" => on_dash(app, r),
        "txs.loans" if r.error.is_none() => {
            app.txs.loans = r.data["marks"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|m| {
                            Some((
                                m["transaction_id"].as_str()?.to_owned(),
                                m["role"].as_str().unwrap_or("collateral_lock").to_owned(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
        "txs.loan_mark" | "txs.loan_unmark" => {
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("transactions:notification.loanMarkFailed.title"),
                    Some(e.clone()),
                    Some("loan-mark"),
                ),
                None if tag == "txs.loan_mark" => app.toast(
                    ToastTone::Success,
                    &t("transactions:notification.loanMarked.title"),
                    Some(t("transactions:notification.loanMarked.body")),
                    Some("loan-mark"),
                ),
                None => app.toast(
                    ToastTone::Success,
                    &t("transactions:notification.loanUnmarked.title"),
                    Some(t("transactions:notification.loanUnmarked.body")),
                    Some("loan-mark"),
                ),
            }
            refresh_all(app);
        }
        "txs.exclude" => {
            match crate::txdetail::exclusion::error_text(r) {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("common:state.somethingWentWrong"),
                    Some(e),
                    Some("tx-exclude"),
                ),
                None => {
                    crate::txdetail::exclusion::notify(app, &r.data);
                    reload_if_open(app, &r.data);
                }
            }
            refresh_all(app);
        }
        "txs.undo_exclude" => {
            if let Some(e) = &r.error {
                let message = if r.error_detail["code"] == "conflict" {
                    t("transactions:notification.editRevertFailed.exclusionChanged")
                } else {
                    e.clone()
                };
                app.toast(
                    ToastTone::Error,
                    &t("transactions:notification.editRevertFailed.title"),
                    Some(message),
                    Some("tx-undo-exclude-error"),
                );
            } else {
                reload_if_open(app, &r.data["transaction"]);
            }
            refresh_all(app);
        }
        other if other.starts_with("txs.export") => export::on_reply(app, other, r),
        _ => {}
    }
}

/// Refresh just the affected detail immediately, without waiting for the
/// whole book refresh. The panel rebases unrelated edits onto the reply.
fn reload_if_open(app: &mut App, record: &Value) {
    if let Some(id) = record["transaction_id"].as_str()
        && app.detail.open.as_ref().and_then(|o| o.id()) == Some(id)
    {
        crate::txdetail::reload(app);
    }
}

fn on_dash(app: &mut App, r: &Reply) {
    let key = app.txs.dash_queue.pop_front().flatten();
    if key.as_ref() != Some(&app.txs.dash_key) {
        return;
    }
    if r.error.is_some() {
        app.txs.dash_failed = true;
        return;
    }
    let d = &r.data;
    let h = &d["history"];
    let years = h["years"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|y| BookYear {
                    year: y["year"].as_i64().unwrap_or(0) as i32,
                    count: y["count"].as_u64().unwrap_or(0) as usize,
                    since: y["since"].as_str().unwrap_or("").to_owned(),
                    until: y["until"].as_str().unwrap_or("").to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    let auto = h["autoPeriod"]
        .as_str()
        .and_then(Period::parse)
        .or_else(|| app.txs.dash.as_ref().and_then(|x| x.auto));
    app.txs.candidates = Candidates::from_dashboard(
        d["candidates"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
    );
    app.txs.dash = Some(Dash {
        years,
        earliest: h["earliest"].as_str().unwrap_or("").to_owned(),
        latest: h["latest"].as_str().unwrap_or("").to_owned(),
        timezone: h["accountingTimezone"].as_str().unwrap_or("UTC").to_owned(),
        auto,
        summary: d["summary"].clone(),
        buckets: d["buckets"].as_array().cloned().unwrap_or_default(),
        bucket_size: d["bucketSize"].as_str().unwrap_or("month").to_owned(),
        swap_candidate_total: d["swapCandidateTotal"].as_f64(),
    });
    app.txs.dash_failed = false;
    let fiat = fiat_mode(app);
    app.txs.refilter(fiat);
}

fn on_list(app: &mut App, r: &Reply) {
    let (key, more) = app.txs.queue.pop_front().unwrap_or_default();
    if key.as_ref() != Some(&app.txs.list_key) {
        return; // a superseded filter's answer
    }
    if more {
        app.txs.loading_more = false;
    } else {
        app.txs.refreshing = false;
    }
    if let Some(e) = &r.error {
        app.txs.more_failed = more;
        if !more || app.txs.rows.is_empty() {
            // A failed replacement leaves the old rows in memory. They cannot
            // describe the newly selected period or supply its next cursor.
            app.txs.list = ListState::Failed(e.clone());
            app.txs.has_more = false;
            app.txs.next_cursor = None;
        }
        if !app.txs.rows.is_empty() {
            app.toast(
                ToastTone::Error,
                &t("transactions:route.unavailable.title"),
                Some(e.clone()),
                Some("txs-list"),
            );
        }
        return;
    }
    let d = &r.data;
    let new_rows: Vec<Row> = d["txs"]
        .as_array()
        .map(|a| a.iter().map(Row::parse).collect())
        .unwrap_or_default();
    let fiat = fiat_mode(app);
    let ui = &mut app.txs;
    let previous_len = ui.filtered.len();
    let was_empty_loader = previous_len == 0 && ui.has_more;
    if more {
        let selected = if ui.timeline.open && !ui.expanded {
            ui.timeline.selected_event()
        } else {
            None
        };
        let start = ui.rows.len();
        ui.rows.extend(
            new_rows
                .into_iter()
                .filter(|r| ui.row_ids.insert(r.id.clone())),
        );
        if ui.rows.len() > start {
            ui.invalidate_wallet_labels();
        }
        // A dashboard change already refilters every row. A currency, candidate, or filter
        // change during the fetch must also re-evaluate the earlier pages before sorting.
        if ui.filtered_with.as_ref().is_some_and(|(f, mode, cand)| {
            *f == ui.filters && *mode == fiat && *cand == ui.candidates
        }) {
            ui.append_from(start, fiat);
        } else {
            ui.refilter(fiat);
        }
        if let Some(row) = selected {
            timeline::Timeline::restore_event(ui, row);
        }
        if was_empty_loader && !ui.filtered.is_empty() {
            ui.order_version = next_version();
        }
    } else {
        ui.invalidate_wallet_labels();
        if ui.highlight_until < 0.0 {
            let fresh: HashSet<String> = new_rows
                .iter()
                .filter(|r| !ui.row_ids.contains(r.id.as_str()))
                .map(|r| r.id.clone())
                .collect();
            ui.highlighted = fresh;
            ui.highlight_until = app.clock + 6.0;
        }
        ui.row_ids = new_rows.iter().map(|r| r.id.clone()).collect();
        ui.rows = new_rows;
        ui.generation = next_version();
        ui.shown_key = ui.list_key.clone();
        ui.refilter(fiat);
    }
    ui.total = d["total"]
        .as_u64()
        .or_else(|| d["count"].as_u64())
        .unwrap_or(ui.rows.len() as u64) as usize;
    let previous_cursor = ui.next_cursor.take();
    ui.next_cursor = d["nextCursor"].as_str().map(str::to_owned);
    ui.has_more = d["hasMore"].as_bool().unwrap_or(false) && ui.next_cursor.is_some();
    ui.more_failed = more && ui.has_more && ui.next_cursor == previous_cursor;
    ui.list = ListState::Ready;
    // Rune need not report the same range twice. The empty loader also occupies one row.
    if ui.has_more
        && (!ui.timeline.open || ui.expanded)
        && (previous_len == ui.filtered.len() || was_empty_loader && ui.filtered.len() == 1)
        && ui.visible_end.is_some_and(|end| end + 8 >= previous_len)
        && (!more || ui.next_cursor != previous_cursor)
        && app.route.path() == "/transactions"
    {
        load_more(app);
    }
}

pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if app.route.path() != "/transactions" || !matches!(ev.key, rune::Key::Escape) {
        return false;
    }
    if app.txs.popup.is_some() {
        app.txs.popup = None;
        return true;
    }
    if app.txs.confirm_exclude.is_some() {
        app.txs.confirm_exclude = None;
        return true;
    }
    if app.txs.export.open && !app.txs.export.busy {
        app.txs.export.open = false;
        return true;
    }
    if app.txs.answers.close() || app.txs.tails.close() || app.txs.timeline.fold.clear() {
        return true;
    }
    if app.txs.expanded {
        app.txs.expanded = false;
        timeline::restore_filter(app);
        return true;
    }
    false
}

fn view_actions(app: &App, tk: &Tk) -> Option<El> {
    if app.route.path() != "/transactions"
        || app.locked
        || app.switching()
        || app.txs.expanded
        || crate::txdetail::view::page_hidden(app)
    {
        return None;
    }
    let export = crate::ui::icon_button(
        tk,
        "txs-export",
        &crate::icons::DOWNLOAD,
        &t("transactions:dashboard.export.label"),
    );
    Some(
        row()
            .center_y()
            .gap(tk.r(0.125))
            .child(timeline::toggle(app, tk))
            .child(if app.txs.export.busy {
                export.disabled(true).focusable(false).opacity(0.4)
            } else {
                export.on_press(export::open)
            }),
    )
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.txs;
    let page = col()
        .key("txs-page")
        .w_full()
        .px(tk.page_pad())
        .pb(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background);
    // Keep an open export dialog mounted across list state changes.
    if ui.export.open {
        export::dialog(app, tk, layer);
    }
    if crate::wallets::add::showing(app) {
        crate::overview::add_connection::dialog(app, cx, tk, layer);
    }
    // "My own wallet" on the timeline links here, without leaving the date.
    if crate::custody::link::is_open(app) {
        crate::custody::link::dialog(app, cx, tk, layer);
    }
    let timeline = ui.timeline.open && !ui.expanded;
    if !timeline
        && let ListState::Failed(msg) = &ui.list
        && !ui.refreshing
    {
        return page
            .pt(tk.page_pad())
            .children(view_actions(app, tk).map(|actions| actions.w_full().justify_end()))
            .child(
                surface(tk)
                    .w_full()
                    .padding(tk.r(0.75))
                    .gap(tk.r(0.25))
                    .role("alert")
                    .label(t("transactions:route.unavailable.title"))
                    .child(
                        text(t("transactions:route.unavailable.title"))
                            .font(tk.tsm(600.0))
                            .color(tk.fg),
                    )
                    .child(
                        text(if msg.is_empty() {
                            t("transactions:route.unavailable.body")
                        } else {
                            msg.clone()
                        })
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap_anywhere()
                        .w_full(),
                    )
                    .child(
                        crate::ui::button::button(
                            tk,
                            "txs-list-retry",
                            crate::ui::button::Variant::Outline,
                            crate::ui::button::Size::Sm,
                            None,
                            &t("common:actions.retry"),
                            true,
                        )
                        .on_press(|a: &mut App| a.txs.list_key.clear()),
                    ),
            );
    }
    let first_load = ui.rows.is_empty()
        && ui.dash.is_none()
        && matches!(ui.list, ListState::Idle | ListState::Loading);
    let mut page = if timeline {
        page.pt(tk.page_pad())
    } else {
        page.child(workbench::period_nav(app, tk, layer))
    };
    if first_load && !timeline {
        let bar = |w: f32, h: f32| row().w(w).h(h).radius(tk.r(0.375)).fill(tk.muted);
        return page.child(
            surface(tk)
                .w_full()
                .padding(tk.r(0.75))
                .gap(tk.r(0.5))
                .label(t("common:state.loading"))
                .child(bar(tk.r(11.0), tk.r(1.25)))
                .children((0..8).map(|_| bar(0.0, tk.r(2.5)).w_full())),
        );
    }
    if timeline {
        page = page.child(timeline::view(app, tk, layer));
    } else if !ui.expanded && ui.empty_period() {
        page = page.child(
            col()
                .key("txs-empty-period")
                .w_full()
                .center()
                .min_h(crate::ui::feedback::free_height(
                    app,
                    tk,
                    tk.r(2.) + tk.section_gap(),
                ))
                .role("status")
                .child(
                    text(t("transactions:period.emptyRange"))
                        .color(tk.muted_fg)
                        .font(tk.tsm(400.))
                        .wrap()
                        .align(rune::Align::Center),
                ),
        );
    } else {
        if !ui.expanded {
            page = page.child(workbench::view(app, cx, tk, layer));
        }
        page = page.child(table::view(app, cx, tk, layer));
    }
    if ui.confirm_exclude.is_some() {
        table::confirm_dialog(app, tk, layer);
    }
    page
}

/// Headless scenes: the export dialog with its first preview loaded.
pub fn open_export_primed(app: &mut App) {
    export::prime(app);
}

/// The export dialog's headless scenes (registered in main.rs's scene list).
pub const EXPORT_SCENES: &[crate::app::Scene] = export::SCENES;

#[cfg(test)]
mod switch_tests {
    use super::*;
    use crate::app::Route;

    fn reply(data: Value) -> Reply {
        Reply {
            kind: "ui.transactions.list".into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        }
    }

    #[test]
    fn changing_row_layout_drops_old_measurements_for_offscreen_transactions() {
        let extent = |from: f32, to: f32, visit_middle: bool| {
            let size = (from, 900.);
            let spec = rune::AppSpec::new(
                "transactions",
                size,
                crate::app::tests::quiet_app,
                crate::view,
            );
            let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.onboarding.identity = Some(Default::default());
                crate::assistant::hide_panel(a);
                a.route = Route("/transactions".into());
                a.txs.dash = Some(Default::default());
                a.txs.expanded = true;
                let rows = (0..200)
                    .map(|i| {
                        json!({
                            "id": format!("row-{i}"), "date": "2026-01-02",
                            "account": "Long-term cold storage for family savings",
                            "amountSat": 123456789, "conf": 0
                        })
                    })
                    .collect();
                page(a, false, Value::Array(rows));
            });
            let settle = |rt: &mut rune::Runtime<App>| {
                for _ in 0..5 {
                    rt.frame(1. / 60.);
                }
            };
            settle(&mut rt);
            assert_eq!(rt.find("txs-head-status").is_some(), from == 1450.);
            if visit_middle {
                rt.update(|_, tx| tx.scroll_to_instant("txs-scroll", 0., 8500.));
                settle(&mut rt);
                assert!(rt.state.txs.visible_end.unwrap() > 50);
                rt.update(|_, tx| tx.scroll_to_instant("txs-scroll", 0., 0.));
                settle(&mut rt);
            }
            rt.set_viewport((to, 900.), 1.);
            settle(&mut rt);
            assert_eq!(rt.find("txs-head-status").is_some(), to == 1450.);
            let height = rt
                .elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("txs-rows"))
                .unwrap()
                .rect[3];
            assert!(height > 10000., "{height}");
            height
        };
        // The narrow pair stays stacked with the same status/amount layout,
        // but the wallet and date need a second line at the smaller width.
        for (from, to) in [(560., 465.), (465., 560.), (1450., 560.), (560., 1450.)] {
            assert_eq!(
                extent(from, to, false),
                extent(from, to, true),
                "{from} to {to}"
            );
        }
    }

    #[test]
    fn chat_reflows_metrics_and_columns_without_changing_the_window() {
        let size = (1600., 1050.);
        let spec = rune::AppSpec::new(
            "transactions",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.prefs.ai_features = true;
            a.prefs.lang = crate::i18n::Lang::En;
            crate::assistant::hide_panel(a);
            a.route = Route("/transactions".into());
            page(
                a,
                false,
                json!([{"id":"a","date":"2026-01-02","account":"Cold storage"}]),
            );
            a.txs.dash_queue.push_back(Some(a.txs.dash_key.clone()));
            on_dash(
                a,
                &reply(json!({
                    "summary": {
                        "incoming": {"count": 1, "btc": 1234.12345678},
                        "pending": 1,
                        "failed": 2
                    },
                    "swapCandidateTotal": 0
                })),
            );
        });
        for open in [false, true, false] {
            if crate::assistant::panel_shown(&rt.state) != open {
                rt.click("sh-side-panel");
            }
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let rect = |k: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap_or_else(|| panic!("missing {k}"))
                    .rect
            };
            let [x, y, w, _] = rect("txs-tile-incoming");
            let [rx, ry, rw, _] = rect("txs-tile-review");
            let [left, _, width, _] = rect("txs-tiles");
            assert!(
                els.iter()
                    .any(|e| e.text.as_deref() == Some("1 pending · 2 failed"))
            );
            assert_eq!(open, ry > y);
            assert!((rw - w).abs() < 1.);
            assert_eq!(crate::assistant::panel_shown(&rt.state), open);
            assert!((x - left).abs() < 1. && (rx + rw - left - width).abs() < 1.);
            assert_eq!(rt.find("txs-head-network").is_none(), open);
            assert!(rt.find("txs-head-status").is_some());
        }
    }

    #[test]
    fn transaction_columns_follow_chat_expansion_and_text_scale() {
        let size = (1600., 1050.);
        let spec = rune::AppSpec::new(
            "transactions",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.prefs.ai_features = true;
            crate::assistant::hide_panel(a);
            a.route = Route("/transactions".into());
            a.txs.dash = Some(Default::default());
            page(
                a,
                false,
                json!([{"id":"a","date":"2026-01-02","account":"Cold storage",
                "amountSat":123456789, "conf":0}]),
            );
        });
        let mut original = None;
        for open in [false, true, false] {
            if crate::assistant::panel_shown(&rt.state) != open {
                rt.click("sh-side-panel");
            }
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            assert_eq!(crate::assistant::panel_shown(&rt.state), open);
            assert_eq!(rt.find("txs-head-network").is_none(), open);
            assert!(rt.find("txs-head-status").is_some());
            let width = rt
                .elements()
                .iter()
                .find(|e| e.key.as_deref() == Some("txs-rows"))
                .unwrap()
                .rect[2];
            if open {
                assert!(width < original.unwrap());
            } else {
                assert_eq!(*original.get_or_insert(width), width);
            }
        }
        for (popup, width) in [(Popup::NetworkHeader, 1030.), (Popup::StatusHeader, 620.)] {
            rt.update(|a, _| a.txs.popup = Some(popup));
            rt.frame(1. / 60.);
            assert!(rt.state.txs.popup.is_some());
            rt.set_viewport((width, size.1), 1.);
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            assert!(rt.state.txs.popup.is_none());
            rt.set_viewport(size, 1.);
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
        }
        // Switching to a larger font at the same width must also drop optional columns.
        rt.update(|a, _| {
            a.prefs.lang = crate::i18n::Lang::De;
            a.prefs.scale = 1.2;
        });
        for _ in 0..5 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("txs-head-network").is_none());

        // Expand reclaims the dock and the card insets. Restore brings the dock back.
        rt.set_viewport((1040., 1050.), 1.);
        rt.update(|a, _| crate::assistant::open_panel(a));
        for expanded in [false, true, false] {
            if rt.state.txs.expanded != expanded {
                // At the larger scale the dashboard can fill the window above the table.
                rt.update(|_, tx| tx.scroll_into_view("txs-expand"));
                rt.frame(1. / 60.);
                rt.settle_all();
                rt.frame(1. / 60.);
                rt.click("txs-expand");
            }
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
            assert_eq!(rt.state.txs.expanded, expanded);
            let els = rt.elements();
            let rect = |k: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap_or_else(|| panic!("missing {k}"))
                    .rect
            };
            let [x, _, w, _] = rect("txs-scroll");
            let [left, _, width, _] = rect("txs-rows");
            if expanded {
                assert!(rt.find("asst-dock").is_none());
                assert_eq!(rect("transactions-table")[2], w);
            } else {
                assert!(x + w <= rect("asst-dock")[0] + 1.);
            }
            assert_eq!((width - w).abs() < 1., expanded);
            for k in [
                "txs-amt-a",
                "txs-rowmenu-a",
                "txs-status-a",
                "txs-sort-amount",
                "txs-sort-date",
            ] {
                let [cx, _, cw, ch] = rect(k);
                assert!(
                    cw > 0. && ch > 0. && cx >= left - 1. && cx + cw <= left + width + 1.,
                    "{k} outside row in expanded={expanded}"
                );
            }
            if !expanded {
                assert!(rect("txs-amt-a")[1] > rect("txs-rowmenu-a")[1]);
            }
            assert!(rt.find("txs-filters").is_some());
            assert_eq!(rt.find("txs-head-status").is_some(), expanded);
        }
    }

    #[test]
    fn filter_actions_stay_together_in_both_table_views() {
        let size = (1440., 1000.);
        let spec = rune::AppSpec::new(
            "transactions",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity::default());
            crate::assistant::hide_panel(a);
            a.route = Route("/transactions".into());
            page(a, false, json!([{"id":"a","date":"2024-06-11"}]));
            a.txs.dash_queue.push_back(Some(a.txs.dash_key.clone()));
            on_dash(
                a,
                &reply(json!({"history":{"years":[{"year":2024,"count":1}]}})),
            );
            a.txs.filters.chart = Some(ChartSel {
                bucket_key: Some("2024-Q2".into()),
                bucket_label: "Q2 24".into(),
                segment: None,
                external: false,
            });
        });
        for expanded in [false, true] {
            for multiple in [false, true] {
                rt.update(|a, _| {
                    a.txs.expanded = expanded;
                    a.txs.filters.with_fees = multiple;
                });
                for _ in 0..4 {
                    rt.frame(1. / 60.);
                }
                let (_, y) = rt.find("txs-filters").unwrap();
                for key in ["txs-chip-chart", "txs-expand"] {
                    let (_, cy) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
                    assert!((cy - y).abs() < 1., "{key} is on another line");
                }
                assert_eq!(rt.find("txs-clear-all").is_some(), multiple);
                assert!(rt.find("txs-year-trigger").is_some());
            }
        }
        rt.click("txs-year-trigger");
        rt.frame(1. / 60.);
        rt.click("txs-year-2024");
        assert_eq!(rt.state.txs.period, Period::Year(2024));
    }

    #[test]
    fn wallet_options_follow_appends_and_replacement_pages() {
        let mut app = crate::app::tests::quiet_app();
        let mut page = |more, rows: Value| {
            app.txs
                .queue
                .push_back((Some(app.txs.list_key.clone()), more));
            on_list(&mut app, &reply(json!({"txs": rows})));
            app.txs.wallet_options()
        };
        assert_eq!(
            page(false, json!([{"id":"a","account":"Vault"}])),
            ["Vault"]
        );
        assert_eq!(
            page(
                true,
                json!([{"id":"b","account":"daily"},{"id":"c","account":"Vault"}])
            ),
            ["daily", "Vault"]
        );
        assert_eq!(
            page(false, json!([{"id":"a","account":"Renamed"}])),
            ["Renamed"]
        );
    }

    fn page(app: &mut App, more: bool, rows: Value) {
        app.txs
            .queue
            .push_back((Some(app.txs.list_key.clone()), more));
        on_list(app, &reply(json!({"txs": rows})));
    }

    #[test]
    fn appending_overlapping_pages_matches_a_full_filter_and_stable_sort() {
        let mut app = crate::app::tests::quiet_app();
        page(
            &mut app,
            false,
            json!([{"id":"a","date":"2026-01-02"},{"id":"b","date":"2026-01-01"}]),
        );
        let initial = (app.txs.generation, app.txs.order_version);
        page(
            &mut app,
            true,
            json!([{"id":"b"},{"id":"c","date":"2026-01-01"}]),
        );
        assert_eq!(app.txs.filtered, [0, 1, 2]);
        assert_eq!(initial, (app.txs.generation, app.txs.order_version));
        app.txs.filters.sort = Some((SortKey::Date, Dir::Asc));
        let fiat = fiat_mode(&app);
        app.txs.refilter(fiat);
        page(
            &mut app,
            true,
            json!([{"id":"c"},{"id":"d","date":"2026-01-01"},{"id":"e"}]),
        );
        assert_eq!(app.txs.filtered, [1, 2, 3, 0, 4]);
        let incremental = app.txs.filtered.clone();
        app.txs.refilter(fiat);
        assert_eq!(incremental, app.txs.filtered);
        app.txs.filters.txids = vec!["d".into(), "f".into()];
        page(&mut app, true, json!([{"id":"f"}]));
        assert_eq!(app.txs.filtered, [3, 5]);
        app.txs.highlight_until = -1.;
        page(&mut app, false, json!([{"id":"a"},{"id":"new"}]));
        assert_ne!(initial.0, app.txs.generation);
        assert_eq!(app.txs.highlighted, HashSet::from(["new".to_owned()]));
        page(&mut app, true, json!([{"id":"d"}]));
        assert_eq!(app.txs.filtered, [2]);
    }

    #[test]
    fn unchanged_visible_rows_keep_paging_only_while_the_cursor_advances() {
        let mut app = crate::app::tests::quiet_app();
        app.route = Route("/transactions".into());
        app.txs.list_key = "{}".into();
        app.txs.filters.txids = vec!["a".into()];
        app.txs.queue.push_back((Some("{}".into()), false));
        on_list(&mut app, &reply(json!({"txs":[{"id":"a"}]})));
        app.txs.visible_end = Some(1);
        app.txs.queue.push_back((Some("{}".into()), false));
        on_list(
            &mut app,
            &reply(json!({"txs":[{"id":"a"}],"hasMore":true,"nextCursor":"p2"})),
        );
        assert!(app.txs.loading_more);
        let hidden = reply(json!({"txs":[{"id":"b"}],"hasMore":true,"nextCursor":"p3"}));
        on_list(&mut app, &hidden);
        assert!(app.txs.loading_more);
        assert_eq!(app.txs.filtered, [0]);
        on_list(&mut app, &hidden);
        assert!(!app.txs.loading_more);
    }

    /// Another book opens (outside a session start) while the old book's reads are out, and
    /// the screen asks the same of the new one: the old answers are dropped, the new ones land.
    #[test]
    fn a_book_switch_drops_the_old_books_reads() {
        let mut app = crate::app::tests::quiet_app();
        app.route = Route("/transactions".into());
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            reply(json!({ "activeProfileId": "b" })),
        );
        app.txs.book = Some("a".into());
        app.txs.loans_requested = true;
        let dash = dash_args(&app.txs).to_string();
        app.txs.dash_queue.push_back(Some(dash));
        app.txs.queue.push_back((Some("{}".into()), false));
        step(&mut app);
        assert_eq!(app.txs.book.as_deref(), Some("b"));
        on_reply(&mut app, "txs.dash", &reply(json!({ "summary": "a" })));
        assert!(app.txs.dash.is_none(), "the old book's dashboard");
        on_reply(&mut app, "txs.dash", &reply(json!({ "summary": "b" })));
        assert_eq!(app.txs.dash.as_ref().unwrap().summary, json!("b"));
        // The list goes out once the period is resolved.
        step(&mut app);
        on_reply(
            &mut app,
            "txs.list",
            &reply(json!({ "txs": [{ "id": "a1" }] })),
        );
        assert!(app.txs.rows.is_empty(), "the old book's rows");
        on_reply(
            &mut app,
            "txs.list",
            &reply(json!({ "txs": [{ "id": "b1" }] })),
        );
        assert_eq!(app.txs.rows.len(), 1);
        assert_eq!(app.txs.rows[0].id, "b1");
    }

    #[test]
    fn sorted_appends_rekey_only_when_an_earlier_row_moves() {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.currency = crate::app::Currency::Fiat;
        app.txs.filters.sort = Some((SortKey::Date, Dir::Asc));
        page(&mut app, false, json!([{"id":"a","date":"2026-01-01"}]));
        let initial = app.txs.order_version;
        page(
            &mut app,
            true,
            json!([{"id":"a"},{"id":"b","date":"2026-01-01"},{"id":"u"}]),
        );
        assert_eq!(app.txs.order_version, initial);
        assert_eq!(app.txs.filtered, [0, 1, 2]);
        page(&mut app, true, json!([{"id":"c","date":"2026-01-02"}]));
        assert_ne!(app.txs.order_version, initial);
        assert_eq!(app.txs.filtered, [0, 1, 3, 2]);

        app.txs.filters.sort = Some((SortKey::Amount, Dir::Desc));
        page(
            &mut app,
            false,
            json!([{"id":"a","eur":500.0},{"id":"b","eur":200.0,"fiatCurrency":"USD"}]),
        );
        let initial = app.txs.order_version;
        page(&mut app, true, json!([{"id":"u"},{"id":"c","eur":200.0}]));
        assert_eq!(app.txs.order_version, initial);
        assert_eq!(app.txs.filtered, [0, 1, 3, 2]);
        page(&mut app, true, json!([{"id":"d","eur":300.0}]));
        assert_ne!(app.txs.order_version, initial);
        assert_eq!(app.txs.filtered, [0, 4, 1, 3, 2]);
    }

    #[test]
    fn mid_fetch_currency_filter_and_candidate_changes_refilter_all_pages() {
        let mut app = crate::app::tests::quiet_app();
        app.prefs.currency = crate::app::Currency::Btc;
        app.txs.filters.sort = Some((SortKey::Amount, Dir::Desc));
        page(
            &mut app,
            false,
            json!([
                {"id":"a","amountSat":100_000_000,"eur":100.0},
                {"id":"b","amountSat":50_000_000,"eur":900.0}
            ]),
        );
        assert_eq!(app.txs.filtered, [0, 1]);
        // Currency switches to Fiat mid-fetch (without refilter yet): on_list must re-sort earlier pages.
        app.prefs.currency = crate::app::Currency::Fiat;
        let v_before = app.txs.order_version;
        page(
            &mut app,
            true,
            json!([{"id":"c","amountSat":10_000_000,"eur":500.0}]),
        );
        assert_ne!(app.txs.order_version, v_before);
        assert_eq!(app.txs.filtered, [1, 2, 0]);

        // Candidates change mid-fetch (flipping row "a" from Incoming to Outgoing/Transfer):
        app.txs.candidates = Candidates::from_dashboard(&[json!({
            "in_id":"a",
            "out_id":"z",
            "candidate_type":"transfer"
        })]);
        app.txs.filters.flow = Some(Flow::Transfer);
        let v_cand = app.txs.order_version;
        page(&mut app, true, json!([{"id":"d","amountSat":10_000}]));
        assert_ne!(app.txs.order_version, v_cand);
        assert_eq!(app.txs.filtered, [0]);
    }

    #[test]
    fn replacing_the_loader_with_one_match_keeps_paging() {
        let size = (1200.0, 700.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "txs-empty-loader",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.navigate("/transactions");
            a.txs.dash = Some(Default::default());
            a.txs.expanded = true;
            a.txs.list_key = "{}".into();
            a.txs.filters.status = Some(Status::Pending);
            a.txs.filters.sort = Some((SortKey::Date, Dir::Asc));
            a.txs.queue.push_back((Some("{}".into()), false));
        });
        let mut version = 0;
        for (i, id) in ["c1", "c2", "p1", "p2"].into_iter().enumerate() {
            // Only the first request is seeded. Each subsequent page must be requested by the UI.
            assert_eq!(rt.state.txs.queue.len(), 1);
            rt.update(|a, _| {
                on_list(
                    a,
                    &reply(json!({
                        "txs":[{"id":id,"date":"2026-01-01","conf":u8::from(i < 2)}],
                        "hasMore":i < 3, "nextCursor":format!("page-{}",i+2)
                    })),
                )
            });
            for _ in 0..3 {
                rt.frame(1.0 / 60.0);
            }
            assert_eq!(rt.state.txs.loading_more, i < 3);
            assert_eq!(rt.find("p1").is_some(), i >= 2);
            assert_eq!(rt.find("txs-loader").is_some(), i < 3);
            if i == 2 {
                assert_ne!(rt.state.txs.order_version, version);
            } else if i > 0 {
                assert_eq!(rt.state.txs.order_version, version);
            }
            version = rt.state.txs.order_version;
        }
        assert!(rt.find("p1").is_some() && rt.find("p2").is_some());
    }
}
