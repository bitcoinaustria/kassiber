//! routes/Connections.tsx: the Wallets list — `WalletsDashboardHeader` (Add wallet),
//! `WalletsMetricGrid`, and the card with `WalletsFilters` (Status / Kind, optional store options,
//! active-filter chips) over `WalletsTable` (sortable, rows open the detail).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use rune::{Color, Cx, El, Key, KeyEvent, Tx, col, el, row, text};
use rune_kit::Placement;
use serde_json::Value;

use super::common::asset_badge_at;
use super::conn::{Conn, cached_all, kind_category_label, snapshot};
use super::coverage;
use super::detail::rate_missing;
use super::{bulk, groups};
use crate::app::{App, Currency, Reply};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::oneline::{Cut, revealed};
use crate::ui::popup::{self, TriggerExt};
use crate::ui::{ic, reveal::Reveal, sensitive, surface};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Label,
    Kind,
    Transactions,
    /// Coverage, problems first (`coverageSortRank`).
    Coverage,
    TaxFree,
    Balance,
}

impl SortKey {
    /// `defaultSortDir`: the first click starts in the most useful direction.
    fn default_asc(self) -> bool {
        matches!(self, SortKey::Label | SortKey::Kind | SortKey::Coverage)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Sort,
    Filters,
    FiltersSub(&'static str),
}

pub struct State {
    /// `kindFilter`: a category label, or None for all.
    pub kind: Option<String>,
    /// `statusFilter`.
    pub status: Option<&'static str>,
    /// The remembered sort (`useRememberedTableSort("wallets")`, default kind ascending).
    pub sort: Option<(SortKey, bool)>,
    pub popup: Option<Popup>,
    /// Coverage for the route's period (`ui.sources.coverage {period_end}`): the period it was read
    /// for and where that read stands.
    period_coverage: Option<(String, PeriodCoverage)>,
    /// The book refresh cycle that read follows (`App::book_generation`).
    pub period_generation: u64,
    /// BTCPay store groups (`ui.sources.groups`); the list stays flat until they answer.
    groups: Option<Value>,
    pub group_by_store: bool,
    pub query: rune::TextEdit,
    last_query: String,
    pub archive_open: bool,
    pub archived_only: bool,
    pub bulk: bulk::State,
    pub server: String,
    /// The book refresh cycle the groups read follows.
    pub groups_generation: Option<u64>,
    /// Cached links can still be displayed after a failed read, but cannot drive a store action.
    pub groups_failed: bool,
    /// The pending groups read (`App::send_ticket`): a read a newer cycle re-sent, or one sent
    /// before a book reset, answers nobody.
    pub groups_ticket: Option<crate::app::Ticket>,
    /// Store groups the user folded (`Group::key`).
    pub collapsed: std::collections::BTreeSet<String>,
    /// The right-click menu on a wallet row or a store header.
    pub row_menu: Option<super::store_link::Menu>,
    /// The open "Add to store…" dialog.
    pub attach: Option<super::store_link::Form>,
    /// A store's open "Payment methods…" or "Remove store…" dialog.
    pub store_dialog: Option<super::store_methods::Dialog>,
    /// Cached filtered/sorted display rows and measured balance column width.
    cache: RefCell<ListCache>,
}

/// A chosen period's coverage read. Until it answers (or when it fails) rows show no coverage:
/// today's never stands in for the period (Codex 4660314511).
#[derive(Clone, Debug, PartialEq)]
pub enum PeriodCoverage {
    /// Reading; the report of the previous read for the same period while it refreshes.
    Loading(Option<Value>),
    Ready(Value),
    Failed,
}

impl Default for State {
    fn default() -> Self {
        State {
            kind: None,
            status: None,
            sort: Some((SortKey::Kind, true)),
            popup: None,
            period_coverage: None,
            period_generation: 0,
            groups: None,
            group_by_store: false,
            query: Default::default(),
            last_query: String::new(),
            archive_open: false,
            archived_only: false,
            bulk: Default::default(),
            server: String::new(),
            groups_generation: None,
            groups_failed: false,
            groups_ticket: None,
            collapsed: Default::default(),
            row_menu: None,
            attach: None,
            store_dialog: None,
            cache: Default::default(),
        }
    }
}

impl State {
    pub(super) fn invalidate_accounts(&mut self) {
        self.cache.get_mut().entry = None;
    }

    fn active_sort(&self, tax_col: bool) -> Option<(SortKey, bool)> {
        self.sort
            .filter(|(key, _)| tax_col || *key != SortKey::TaxFree)
    }

    pub(super) fn groups(&self) -> Option<&Value> {
        self.groups.as_ref()
    }

    pub(crate) fn groups_mut(&mut self) -> &mut Option<Value> {
        self.cache.get_mut().entry = None;
        &mut self.groups
    }

    pub(crate) fn period_coverage_mut(&mut self) -> &mut Option<(String, PeriodCoverage)> {
        self.cache.get_mut().entry = None;
        &mut self.period_coverage
    }
}

const STATUSES: [&str; 5] = ["synced", "syncing", "idle", "behind", "error"];

/// `kindFilterOptions`: the distinct kind categories in declaration order, then "Liquid".
pub fn kind_options() -> Vec<&'static str> {
    const KINDS: [&str; 27] = [
        "xpub",
        "address",
        "descriptor",
        "silent-payment",
        "samourai",
        "core-ln",
        "lnd",
        "nwc",
        "cashu",
        "btcpay",
        "kraken",
        "bitstamp",
        "coinbase",
        "bitpanda",
        "bitvavo",
        "bitfinex",
        "bitcoinde",
        "coinos",
        "river",
        "bullbitcoin",
        "coinfinity",
        "strike",
        "phoenix",
        "custom",
        "csv",
        "bip329",
        "backend",
    ];
    let mut v: Vec<&'static str> = Vec::new();
    for k in KINDS {
        let c = kind_category_label(k);
        if !v.contains(&c) {
            v.push(c);
        }
    }
    if !v.contains(&"Liquid") {
        v.push("Liquid");
    }
    v
}

/// A BTC balance in the book's currency at its market rate, as the wallet detail hero values it
/// (`wallets::detail::fiat`), so the list and the detail never disagree on unit or rate.
fn fiat_value(app: &App, btc: f64) -> String {
    let (cur, rate) = crate::wallets::detail::fiat(app);
    crate::format::fiat(btc * rate, &cur)
}

/// `formatBtc` (wallets/format.ts): eight decimals.
pub fn format_btc8(v: f64) -> String {
    format!("{v:.8}")
}

/// A share with `places` decimals in the UI language's notation (de-AT: decimal comma).
fn decimal(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    match crate::i18n::lang() {
        crate::i18n::Lang::En | crate::i18n::Lang::DeCh => s,
        crate::i18n::Lang::De | crate::i18n::Lang::DeDe => s.replace('.', ","),
    }
}

/// `formatBtc(value, {precision})` from lib/currency: `₿ 0.123`.
fn display_btc(v: f64, precision: usize) -> String {
    format!("₿ {:.*}", precision, v)
}

fn fold_char(c: char) -> char {
    let l = c.to_lowercase().next().unwrap_or(c);
    match l {
        'ä' | 'á' | 'à' | 'â' => 'a',
        'ö' | 'ó' | 'ò' | 'ô' => 'o',
        'ü' | 'ú' | 'ù' | 'û' => 'u',
        'é' | 'è' | 'ê' => 'e',
        'ß' => 's',
        x => x,
    }
}

#[derive(Debug, Eq)]
struct CollationChunk {
    is_num: bool,
    text: String,
}

impl PartialEq for CollationChunk {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Ord for CollationChunk {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if self.is_num && other.is_num {
            let nx = self.text.trim_start_matches('0');
            let ny = other.text.trim_start_matches('0');
            nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny))
        } else {
            // Punctuation and spaces sort before letters and digits, as ICU's do.
            self.text
                .chars()
                .map(|c| (c.is_alphanumeric(), c))
                .cmp(other.text.chars().map(|c| (c.is_alphanumeric(), c)))
        }
    }
}

impl PartialOrd for CollationChunk {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Fold case and accents once per row. Compare digit runs numerically.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CollationKey(Vec<CollationChunk>);

impl CollationKey {
    fn new(s: &str) -> Self {
        let mut out: Vec<CollationChunk> = Vec::new();
        for ch in s.chars() {
            let is_num = ch.is_ascii_digit();
            let c = fold_char(ch);
            match out.last_mut() {
                Some(last) if last.is_num == is_num => last.text.push(c),
                _ => out.push(CollationChunk {
                    is_num,
                    text: c.to_string(),
                }),
            }
        }
        Self(out)
    }
}

/// Cache the expensive text keys only for the selected column. Keep equal rows in
/// daemon order in both directions, including labels like "Wallet 1" and "Wallet 01".
fn sort_indices(
    conns: &[Conn],
    indices: &mut [usize],
    key: SortKey,
    asc: bool,
    tax_free: &HashSet<&str>,
) {
    fn cached<K: Ord>(indices: &mut [usize], asc: bool, key: impl Fn(usize) -> K) {
        if asc {
            indices.sort_by_cached_key(|&i| key(i));
        } else {
            indices.sort_by_cached_key(|&i| std::cmp::Reverse(key(i)));
        }
    }

    let label = |i: usize| CollationKey::new(&conns[i].label);
    match key {
        SortKey::Label => cached(indices, asc, label),
        SortKey::Kind => cached(indices, asc, |i| {
            let c = &conns[i];
            (
                c.category_sort_rank(),
                CollationKey::new(c.category_label()),
                CollationKey::new(&c.type_label()),
                label(i),
            )
        }),
        SortKey::Coverage => cached(indices, asc, |i| {
            let coverage = conns[i].coverage.as_ref();
            (
                coverage::sort_rank(coverage),
                coverage
                    .and_then(|v| v["covered_through"].as_str())
                    .unwrap_or(""),
                label(i),
            )
        }),
        SortKey::TaxFree => cached(indices, asc, |i| {
            (tax_free.contains(conns[i].id.as_str()), label(i))
        }),
        SortKey::Transactions | SortKey::Balance => {
            let value = |i: usize| {
                if key == SortKey::Balance {
                    conns[i].balance
                } else {
                    conns[i].transaction_count.unwrap_or_default()
                }
            };
            indices.sort_by(|&a, &b| {
                let order = value(a)
                    .partial_cmp(&value(b))
                    .unwrap_or(std::cmp::Ordering::Equal);
                if asc { order } else { order.reverse() }
            });
        }
    }
}

/// The snapshot's `taxFreeBalance` status (`taxFreeStatusKey`).
fn tax_free_status(tfb: &Value) -> &str {
    if let Some(s) = tfb.get("status").and_then(Value::as_str) {
        return s;
    }
    if tfb.get("needsJournals").and_then(Value::as_bool) == Some(true) {
        return "needs_journals";
    }
    if tfb
        .get("quarantines")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        > 0.0
    {
        return "quarantines";
    }
    "current"
}

fn tax_free(app: &App) -> Option<&Value> {
    snapshot(app)
        .and_then(|s| s.get("taxFreeBalance"))
        .filter(|v| v.is_object())
}

/// The snapshot identifies wallets but only quantifies the whole book.
pub(super) fn has_legacy_holdings(app: &App, id: &str) -> bool {
    !app.locked
        && !app.prefs.hide_sensitive()
        && tax_free(app).is_some_and(|v| {
            v["status"] == "current"
                && v["wallets"].as_array().is_some_and(|rows| {
                    rows.iter()
                        .any(|r| r["walletId"] == id && r["hasTaxFreeBalance"] == true)
                })
        })
}

/// Wallet ids with a tax-free balance, when the tax-free column shows (`taxFreeBalanceIsCurrent`).
fn tax_free_ids(app: &App) -> Option<HashSet<&str>> {
    let tfb = tax_free(app)?;
    if tax_free_status(tfb) != "current" {
        return None;
    }
    Some(
        tfb.get("wallets")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|w| w.get("hasTaxFreeBalance").and_then(Value::as_bool) == Some(true))
                    .filter_map(|w| w.get("walletId").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// `walletOverviewTotalBtc`: the summary's total, else the sum of balances.
fn total_btc(app: &App, conns: &[Conn]) -> f64 {
    snapshot(app)
        .and_then(|s| s.pointer("/balanceSummary/totalBtc"))
        .and_then(Value::as_f64)
        .unwrap_or_else(|| conns.iter().map(|c| c.balance).sum())
}

/// Follow the displayed order, including active filters and collapsed stores.
fn open_first_result(app: &mut App, tx: &mut Tx) {
    if app.locked
        || app.route.path() != "/connections"
        || super::account_groups::route(app).is_some()
        || app.wallets.list.query.text.trim().is_empty()
    {
        return;
    }
    let list = prepare_list(app);
    let query = app.wallets.list.query.text.trim().to_lowercase();
    for row in &list.display_rows {
        if let DisplayRow::Accounts { id, collapsed, .. } = row
            && (*collapsed
                || super::account_groups::groups(app).iter().any(|g| {
                    g.group == *id
                        && super::tree::matches_terms(&[g.label.to_lowercase()], &[], &query)
                }))
        {
            super::account_groups::open(app, id);
            tx.scroll_to_instant("app-main", 0., 0.);
            return;
        }
        if let DisplayRow::Wallet {
            conn_idx, member, ..
        } = row
        {
            let store = member.map(|(i, _)| list.all_groups[i].key.as_str());
            super::tree::open_row(app, &list.conns[*conn_idx].id, store);
            tx.scroll_to_instant("app-main", 0., 0.);
            break;
        }
    }
}

pub(super) fn in_archive(c: &Conn) -> bool {
    c.deprecated
        && c.balance == 0.0
        && !matches!(c.status.as_str(), "error" | "syncing")
        // A retired wallet is expected to fall behind after its last sync.
        // Needs action and period filters still surface the original coverage.
        && (!coverage::needs_action(c.coverage.as_ref())
            || c.coverage.as_ref().is_some_and(|v| {
                coverage::state(v) == "behind"
                    && matches!(
                        v["reason"].as_str(),
                        Some("file_ends_before_period_end" | "synced_before_period_end")
                    )
            }))
}

/// Above this row count, the Wallets table builds only visible rows via `El::virtual_rows`.
const VIRTUAL_THRESHOLD: usize = 48;

#[derive(Clone, PartialEq, Eq)]
struct ListKey {
    accounts: Option<u64>,
    overview_rev: u64,
    backends_rev: u64,
    frozen: bool,
    route_search: coverage::Search,
    kind: Option<String>,
    status: Option<&'static str>,
    archived_only: bool,
    server: String,
    query: String,
    sort: Option<(SortKey, bool)>,
    group_by_store: bool,
    collapsed: BTreeSet<String>,
    archive_open: bool,
    lang: crate::i18n::Lang,
}

impl ListKey {
    fn from_app(app: &App) -> Self {
        let st = &app.wallets.list;
        Self {
            accounts: super::account_groups::cache_key(app),
            overview_rev: app.reads.revision("ui.overview.snapshot"),
            backends_rev: app.reads.revision("ui.backends.settings.list"),
            frozen: coverage::frozen(app),
            route_search: search(app),
            kind: st.kind.clone(),
            status: st.status,
            archived_only: st.archived_only,
            server: st.server.clone(),
            query: st.query.text.trim().to_owned(),
            sort: st.sort,
            group_by_store: st.group_by_store,
            collapsed: st.collapsed.clone(),
            archive_open: st.archive_open,
            lang: crate::i18n::lang(),
        }
    }

    fn matches(&self, app: &App) -> bool {
        let st = &app.wallets.list;
        self.accounts == super::account_groups::cache_key(app)
            && self.overview_rev == app.reads.revision("ui.overview.snapshot")
            && self.backends_rev == app.reads.revision("ui.backends.settings.list")
            && self.frozen == coverage::frozen(app)
            && self.kind == st.kind
            && self.status == st.status
            && self.archived_only == st.archived_only
            && self.server == st.server
            && self.query == st.query.text.trim()
            && self.sort == st.sort
            && self.group_by_store == st.group_by_store
            && self.archive_open == st.archive_open
            && self.lang == crate::i18n::lang()
            && self.route_search == search(app)
            && self.collapsed == st.collapsed
    }
}

#[derive(Clone)]
enum DisplayRow {
    Accounts {
        id: String,
        shown: usize,
        collapsed: bool,
    },
    GroupHeader {
        group_idx: usize,
        members_empty: bool,
        shared_balance: bool,
        sum: f64,
        collapsed: bool,
    },
    RecordsLine {
        group_idx: usize,
    },
    OthersHeader,
    Wallet {
        conn_idx: usize,
        member: Option<(usize, usize)>,
        links: Vec<usize>,
        last: bool,
    },
    ArchiveToggle {
        count: usize,
        open: bool,
    },
}

impl DisplayRow {
    fn key(&self, conns: &[Conn], groups: &[groups::Group]) -> String {
        match self {
            DisplayRow::Accounts { id, .. } => format!("wallets-account-{id}"),
            DisplayRow::GroupHeader { group_idx, .. } => {
                format!("wallets-vgroup-{}", groups[*group_idx].key)
            }
            DisplayRow::Wallet {
                member: Some((group_idx, _)),
                conn_idx,
                ..
            } => format!(
                "wallets-row-{}-{}",
                groups[*group_idx].key, conns[*conn_idx].id
            ),
            DisplayRow::RecordsLine { group_idx } => {
                format!("wallets-records-{}", groups[*group_idx].key)
            }
            DisplayRow::OthersHeader => "wallets-others".to_owned(),
            DisplayRow::Wallet { conn_idx, .. } => {
                format!("wallets-row-{}", conns[*conn_idx].id)
            }
            DisplayRow::ArchiveToggle { .. } => "wallets-archive".to_owned(),
        }
    }
}

type BalanceWidthKey = (Currency, String, u64, bool, crate::i18n::Lang, u32);

struct PreparedList {
    version: u64,
    base_conns: Rc<Vec<Conn>>,
    conns: Rc<Vec<Conn>>,
    total: f64,
    needs_count: usize,
    has_archive: bool,
    shown_indices: Vec<usize>,
    wallet_count: usize,
    all_groups: Vec<groups::Group>,
    tax_col: bool,
    tax_ids: HashSet<String>,
    overlap: bool,
    empty_msg_key: Option<&'static str>,
    display_rows: Vec<DisplayRow>,
    balance_width_cache: RefCell<Option<(BalanceWidthKey, f32)>>,
}

impl PreparedList {
    fn balance_width(&self, app: &App, tk: &Tk) -> f32 {
        let (cur, rate) = crate::wallets::detail::fiat(app);
        let key = (
            app.prefs.currency,
            cur,
            rate.to_bits(),
            rate_missing(app),
            crate::i18n::lang(),
            tk.rem.to_bits(),
        );
        let mut slot = self.balance_width_cache.borrow_mut();
        if let Some((cached_key, width)) = slot.as_ref()
            && *cached_key == key
        {
            return *width;
        }
        let measure = |s: &str, style| rune::text::measure(s, &[], style, None).0;
        let line_width = |(top, bottom): (String, String), weight| {
            measure(&top, tk.tsm(weight).features("'tnum' 1"))
                .max(measure(&bottom, tk.txs(400.0).features("'tnum' 1")))
        };
        let width = self
            .shown_indices
            .iter()
            .map(|&idx| line_width(balance_lines(app, &self.conns[idx]), 500.))
            .chain(self.display_rows.iter().filter_map(|row| match row {
                DisplayRow::GroupHeader {
                    sum,
                    members_empty: false,
                    shared_balance: false,
                    ..
                } => Some(line_width(amount_lines(app, *sum), 600.)),
                _ => None,
            }))
            .fold(0.0, f32::max);
        *slot = Some((key, width));
        #[cfg(test)]
        {
            app.wallets.list.cache.borrow_mut().balance_measures += 1;
        }
        width
    }
}

#[derive(Default)]
struct ListCache {
    next_version: u64,
    entry: Option<(ListKey, Rc<PreparedList>)>,
    #[cfg(test)]
    balance_measures: usize,
}

fn prepare_list(app: &App) -> Rc<PreparedList> {
    if let Some((key, prepared)) = app.wallets.list.cache.borrow().entry.as_ref()
        && key.matches(app)
    {
        return Rc::clone(prepared);
    }

    let base_conns = cached_all(app);
    let total = total_btc(app, &base_conns);
    let route_search = search(app);
    let conns = if route_search.period.is_some() {
        let mut cloned = (*base_conns).clone();
        apply_period_coverage(app, &mut cloned);
        Rc::new(cloned)
    } else {
        Rc::clone(&base_conns)
    };
    let needs_count = conns
        .iter()
        .filter(|c| coverage::needs_action(c.coverage.as_ref()))
        .count();
    let has_archive = conns.iter().any(|c| c.deprecated);

    let st = &app.wallets.list;
    let all_groups = st.groups.as_ref().map(groups::parse).unwrap_or_default();
    let query = st.query.text.trim().to_lowercase();
    let searching = !query.is_empty();
    let accounts = super::account_groups::groups(app);
    let parents: HashMap<_, _> = accounts
        .iter()
        .flat_map(|g| g.accounts.iter().map(move |c| (c.wallet.as_str(), g)))
        .collect();
    let filtering = st.kind.is_some()
        || st.status.is_some()
        || st.archived_only
        || route_search.needs_action
        || route_search.period.is_some();

    let mut shown_indices: Vec<usize> = conns
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            (!st.archived_only || c.deprecated)
                && st.kind.as_deref().is_none_or(|k| c.category_label() == k)
                && st.status.is_none_or(|s| c.status == s)
                && (!route_search.needs_action || coverage::needs_action(c.coverage.as_ref()))
        })
        .map(|(i, _)| i)
        .collect();

    // Match each store and wallet together. A shared wallet can match under
    // one store without making its other memberships appear in either view.
    let candidates: HashMap<_, _> = if searching && !all_groups.is_empty() {
        shown_indices
            .iter()
            .map(|&idx| (conns[idx].id.as_str(), &conns[idx]))
            .collect()
    } else {
        HashMap::new()
    };
    let mut links: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    let mut visible_groups = Vec::new();
    for (gi, g) in all_groups
        .iter()
        .enumerate()
        .filter(|(_, g)| st.server.is_empty() || g.backend == st.server)
    {
        // Records-only methods belong to the store, including when it also
        // has wallet links. Keep those terms local to this membership.
        let fields: Vec<_> = if searching {
            g.search_fields(app)
                .into_iter()
                .chain(
                    g.records_only
                        .iter()
                        .map(|m| groups::method_label(m).to_lowercase()),
                )
                .collect()
        } else {
            Vec::new()
        };
        let hit = !searching || super::tree::matches_terms(&fields, &[], &query);
        let mut visible = hit;
        for (mi, m) in g.wallets.iter().enumerate() {
            if hit
                || candidates
                    .get(m.wallet_id.as_str())
                    .is_some_and(|c| super::tree::matches(c, &fields, &query))
            {
                links.entry(&m.wallet_id).or_default().push((gi, mi));
                visible = true;
            }
        }
        if visible {
            visible_groups.push((gi, g, hit));
        }
    }
    if searching || !st.server.is_empty() {
        shown_indices.retain(|&idx| {
            let c = &conns[idx];
            links.contains_key(c.id.as_str())
                || (st.server.is_empty()
                    && match parents.get(c.id.as_str()) {
                        Some(g) => super::tree::matches(c, &[g.label.to_lowercase()], &query),
                        None => super::tree::matches(c, &[], &query),
                    })
        });
    }

    let tax_ids_ref = tax_free_ids(app);
    let tax_col = tax_ids_ref.is_some();
    let tax_ids_set = tax_ids_ref.unwrap_or_default();
    if let Some((key, asc)) = st.active_sort(tax_col) {
        sort_indices(&conns, &mut shown_indices, key, asc, &tax_ids_set);
    }
    let tax_ids: HashSet<String> = tax_ids_set.into_iter().map(str::to_owned).collect();

    let mut active_indices = shown_indices.clone();
    let mut archive_indices = Vec::new();
    if !filtering
        && !searching
        && st.server.is_empty()
        && active_indices.iter().any(|&idx| in_archive(&conns[idx]))
    {
        (archive_indices, active_indices) = active_indices
            .into_iter()
            .partition(|&idx| in_archive(&conns[idx]));
    }

    let empty_msg_key = if active_indices.is_empty()
        && archive_indices.is_empty()
        && (filtering
            || !visible_groups
                .iter()
                .any(|(_, g, hit)| !g.records_only.is_empty() && *hit))
    {
        Some(if !filtering && !searching && st.server.is_empty() {
            "connections:table.emptyNoWallets"
        } else {
            "connections:table.emptyFiltered"
        })
    } else {
        None
    };

    let overlap = snapshot(app)
        .and_then(|s| s.pointer("/balanceSummary/duplicateOutpointAdjustmentBtc"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        > 0.0;

    let by_wallet = !st.group_by_store;

    let mut display_rows = Vec::new();
    let mut grouped: BTreeSet<&str> = BTreeSet::new();
    let mut any_group = false;
    for &(gi, g, hit) in &visible_groups {
        if by_wallet && !g.wallets.is_empty() {
            continue;
        }
        let members: Vec<(usize, usize)> = active_indices
            .iter()
            .filter_map(|&ci| {
                links
                    .get(conns[ci].id.as_str())?
                    .iter()
                    .find_map(|&(group, mi)| (group == gi).then_some((ci, mi)))
            })
            .collect();
        if members.is_empty() && (filtering || g.records_only.is_empty() || !hit) {
            continue;
        }
        any_group = true;
        grouped.extend(members.iter().map(|&(ci, _)| conns[ci].id.as_str()));
        let collapsed = st.collapsed.contains(&g.key);
        let sum: f64 = members.iter().map(|&(ci, _)| conns[ci].balance).sum();
        display_rows.push(DisplayRow::GroupHeader {
            group_idx: gi,
            members_empty: members.is_empty(),
            shared_balance: g.wallets.iter().any(|m| m.store_count > 1),
            sum,
            collapsed,
        });
        if collapsed {
            continue;
        }
        for (ci, mi) in members {
            display_rows.push(DisplayRow::Wallet {
                member: Some((gi, mi)),
                links: Vec::new(),
                last: false,
                conn_idx: ci,
            });
        }
        if !g.records_only.is_empty() && !filtering {
            display_rows.push(DisplayRow::RecordsLine { group_idx: gi });
        }
    }
    let mut wallet = |conn_idx: usize, last| DisplayRow::Wallet {
        conn_idx,
        member: None,
        links: links
            .remove(conns[conn_idx].id.as_str())
            .unwrap_or_default()
            .into_iter()
            .map(|(gi, _)| gi)
            .collect(),
        last,
    };
    // Only the table count folds accounts into their parent. Each real
    // wallet still participates once in totals, filters and bulk actions.
    let mut wallet_count = shown_indices.len();
    let mut by_parent: HashMap<&str, Vec<usize>> = HashMap::new();
    if st.server.is_empty() && !accounts.is_empty() {
        for &idx in &active_indices {
            let id = conns[idx].id.as_str();
            if let Some(parent) = parents.get(id)
                && !grouped.contains(id)
            {
                by_parent.entry(&parent.group).or_default().push(idx);
            }
        }
        for g in accounts {
            let Some(members) = by_parent.get(g.group.as_str()) else {
                continue;
            };
            wallet_count -= members.len() - 1;
            let collapsed = st.collapsed.contains(&format!("account:{}", g.group));
            display_rows.push(DisplayRow::Accounts {
                id: g.group.clone(),
                shown: members.len(),
                collapsed,
            });
            for &idx in members {
                grouped.insert(conns[idx].id.as_str());
                if !collapsed {
                    display_rows.push(wallet(idx, false));
                }
            }
        }
    }
    let rest: Vec<usize> = active_indices
        .into_iter()
        .filter(|&ci| !grouped.contains(conns[ci].id.as_str()))
        .collect();
    if any_group && !rest.is_empty() {
        display_rows.push(DisplayRow::OthersHeader);
    }
    let n = rest.len();
    display_rows.extend(
        rest.into_iter()
            .enumerate()
            .map(|(i, ci)| wallet(ci, i + 1 == n)),
    );
    if !archive_indices.is_empty() {
        display_rows.push(DisplayRow::ArchiveToggle {
            count: archive_indices.len(),
            open: st.archive_open,
        });
        if st.archive_open {
            display_rows.extend(archive_indices.into_iter().map(|ci| wallet(ci, false)));
        }
    }

    let mut cache = app.wallets.list.cache.borrow_mut();
    cache.next_version = cache.next_version.wrapping_add(1).max(1);
    let prepared = Rc::new(PreparedList {
        version: cache.next_version,
        base_conns,
        conns,
        total,
        needs_count,
        has_archive,
        shown_indices,
        wallet_count,
        all_groups,
        tax_col,
        tax_ids,
        overlap,
        empty_msg_key,
        display_rows,
        balance_width_cache: RefCell::new(None),
    });
    cache.entry = Some((ListKey::from_app(app), Rc::clone(&prepared)));
    prepared
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let page = col()
        .key("wallets-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background);
    let Some(_) = snapshot(app) else {
        return page.child(skeleton(tk).key("wallets-loading"));
    };
    let prepared = prepare_list(app);
    // The summary always describes today. Only the table and filters follow the period.
    // The page measures itself after the sidebar and any dock take their space.
    let width = cx
        .layout_size("wallets-page")
        .map(|[w, _]| w)
        .filter(|w| *w > 0.)
        .unwrap_or(app.shell.window_w)
        - 2. * tk.page_pad();
    let expanded = app.shell.table_expanded;
    let summary = (!expanded).then(|| {
        metrics(
            app,
            cx,
            tk,
            &prepared.base_conns,
            prepared.total,
            width.max(0.),
        )
    });
    // Its editor stays mounted while the table covers the summary.
    let accounts = super::account_groups::panel(app, tk, layer, &prepared.base_conns);
    let filter_header = filters(app, tk, layer, width, &prepared);
    super::detail::mount_list_dialog(app, tk, layer);
    bulk::mount(app, tk, layer);
    super::store_link::mount_menu(app, tk, layer);
    super::store_link::mount_dialog(app, cx, tk, layer);
    super::store_methods::mount(app, tk, layer);
    page.children((!expanded).then(|| header(app, tk)))
        .children(summary)
        .children(accounts.filter(|_| !expanded))
        .children(period_failure(app, tk))
        .child(
            crate::ui::table::frame(tk, expanded)
                .key("wallets-table-surface")
                .w_full()
                .child(filter_header)
                .child(table(app, cx, tk, &prepared, layer)),
        )
}

/// The sync line on the header's left (an owner request; the web's header holds only `Add wallet`):
/// "Syncing…" while a refresh runs, else the newest successful sync across the sources, with the
/// exact time on hover, and the failed-source count when any failed.
pub fn sync_line(app: &App, tk: &Tk) -> Option<El> {
    let mut r = row()
        .key("wallets-sync-line")
        .gap(tk.r(0.5))
        .center_y()
        .min_w(0.0)
        .role("status");
    if app.busy.syncing {
        return Some(
            r.child(
                text(t("chrome:shell.freshness.syncing"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    let sources = app
        .read("ui.freshness.status")
        .and_then(|f| f["sources"].as_array().map(Vec::as_slice))
        .unwrap_or_default();
    let latest = sources
        .iter()
        .filter_map(|x| x["last_success_at"].as_str())
        .filter(|s| !s.is_empty())
        .max()
        .map(str::to_owned);
    let failed = sources.iter().filter(|x| x["status"] == "failed").count();
    if latest.is_none() && failed == 0 {
        return None;
    }
    if let Some(at) = latest {
        let when = crate::overview::l10n::relative(&at, crate::format::now_secs())
            .unwrap_or_else(|| crate::format::short_date(Some(&at)));
        r = r.child(
            text(tr("overview:holdings.lastSyncedAt", &[("date", &when)]))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .truncate()
                .help(tr(
                    "overview:holdings.lastSyncedAt",
                    &[("date", &crate::format::short_date(Some(&at)))],
                )),
        );
    }
    if failed > 0 {
        r = r.child(crate::ui::dot(tk.r(0.375), tk.alert.solid)).child(
            text(t("chrome:shell.freshness.failed"))
                .font(tk.tsm(500.0))
                .color(tk.alert.solid),
        );
    }
    Some(r)
}

/// Keep the sync line visible when the two wallet actions wrap.
fn header(app: &App, tk: &Tk) -> El {
    use crate::ui::button::{Size, Variant, button};
    row()
        .w_full()
        .justify_between()
        .center_y()
        .gap(tk.r(1.0))
        .flex_wrap()
        .child(sync_line(app, tk).unwrap_or_else(rune::el))
        .child(
            row()
                .center_y()
                .gap(tk.r(0.5))
                .flex_wrap()
                .child(
                    button(
                        tk,
                        "wallets-smart-import",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::FILE_UP),
                        &t("connections:inbox.title"),
                        true,
                    )
                    .on_press(|a: &mut App| a.navigate("/imports")),
                )
                .child(
                    button(
                        tk,
                        "wallets-add",
                        Variant::Default,
                        Size::Sm,
                        Some(&I::PLUS),
                        &t("common:actions.add"),
                        true,
                    )
                    .on_press(|a: &mut App| super::add::open(a, None)),
                ),
        )
}

/// Both amounts switch the same preference, so each balance is one tab stop.
fn currency_toggle(
    app: &App,
    tk: &Tk,
    key: String,
    top: String,
    bottom: String,
    weight: f32,
) -> El {
    let hidden = app.prefs.hide_sensitive();
    currency_button(
        app,
        tk,
        col().items_end(),
        key,
        &format!("{top} · {bottom}"),
    )
    .child(sensitive(
        top,
        tk.tsm(weight).features("'tnum' 1"),
        tk.fg,
        hidden,
    ))
    .child(
        sensitive(
            bottom,
            tk.txs(400.).features("'tnum' 1"),
            tk.muted_fg,
            hidden,
        )
        .group_color(tk.fg),
    )
}

fn currency_button(app: &App, tk: &Tk, base: El, key: String, amount: &str) -> El {
    let hint = t(if app.prefs.currency == Currency::Btc {
        "chrome:currencyToggleText.showFiat"
    } else {
        "chrome:currencyToggleText.showBitcoin"
    });
    let hidden = app.prefs.hide_sensitive();
    base.key(key)
        .radius(tk.r(0.125))
        .role("button")
        .label(if hidden {
            crate::ui::hidden_amount()
        } else {
            amount.to_owned()
        })
        .help(hint)
        .focusable(true)
        .on_press(|a: &mut App| {
            a.prefs.currency = if a.prefs.currency == Currency::Btc {
                Currency::Fiat
            } else {
                Currency::Btc
            };
        })
}

/// The balance and its trend share the row with the book facts when both cards fit.
fn metrics(app: &App, cx: &Cx<App>, tk: &Tk, conns: &[Conn], total: f64, width: f32) -> El {
    use crate::overview::grid::stat::{Stat, row_of};
    let fiat_mode = app.prefs.currency == Currency::Fiat;
    let missing = rate_missing(app);
    let fiat_unavailable = fiat_mode && missing;
    let hidden = app.prefs.hide_sensitive();
    let bs = snapshot(app)
        .and_then(|s| s.get("balanceSummary"))
        .filter(|v| v.is_object());
    let bs_q = bs
        .and_then(|b| b.get("quarantines"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let balance_detail = if fiat_unavailable {
        t("connections:metrics.balanceNoMarketRate")
    } else if bs
        .and_then(|b| b.get("needsJournals"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        t("connections:metrics.balanceNeedsJournals")
    } else if bs_q > 0.0 {
        tc("connections:metrics.balanceQuarantines", bs_q as usize, &[])
    } else {
        match bs
            .and_then(|b| b.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("mixed")
        {
            "chain" => t("connections:metrics.balanceChain"),
            "books" => t("connections:metrics.balanceBooks"),
            "transactions" => t("connections:metrics.balanceTransactions"),
            _ => t("connections:metrics.balanceMixed"),
        }
    };
    let total_tx: f64 = conns
        .iter()
        .map(|c| c.transaction_count.unwrap_or(0.0))
        .sum();
    let errors = conns.iter().filter(|c| c.status == "error").count();
    let snap_syncing = conns.iter().filter(|c| c.status == "syncing").count();
    let syncing = if app.busy.syncing {
        conns.len()
    } else {
        snap_syncing
    };
    // Coverage, not "has transactions": a source counts once it is current for today
    // (docs/reference/desktop.md#sources-live-sync-and-file-snapshots).
    let current = conns
        .iter()
        .filter(|c| {
            c.coverage
                .as_ref()
                .is_some_and(|v| coverage::state(v) == "current")
        })
        .count();
    let needs_action = conns
        .iter()
        .filter(|c| coverage::needs_action(c.coverage.as_ref()))
        .count();
    let up_detail = if syncing > 0 {
        tc("connections:coverage.metric.refreshingNow", syncing, &[])
    } else if needs_action == 0 {
        t("connections:coverage.metric.allCurrent")
    } else {
        tc("connections:coverage.metric.needsAction", needs_action, &[])
    };
    let balance_text = if fiat_unavailable {
        "—".to_owned()
    } else if fiat_mode {
        fiat_value(app, total)
    } else {
        format!("₿ {}", format_btc8(total))
    };
    let wide = width >= tk.r(46.);
    let main_w = if wide {
        width - tk.card_gap() - (width * 0.38).clamp(tk.r(20.), tk.r(30.))
    } else {
        width
    };
    let counterpart = if fiat_mode {
        Some(format!("₿ {}", format_btc8(total)))
    } else {
        (!missing).then(|| fiat_value(app, total))
    };
    let label = match &counterpart {
        Some(other) => format!("{balance_text} · {other}"),
        None => balance_text.clone(),
    };
    let button = currency_button(
        app,
        tk,
        row(),
        "wallets-metric-balance-toggle".to_owned(),
        &label,
    )
    .gaps(tk.r(0.65), tk.r(0.15))
    .flex_wrap()
    .center_y()
    .min_w(0.);
    let other = counterpart.map(|value| {
        sensitive(
            value,
            tk.tbase(500.).features("'tnum' 1"),
            tk.muted_fg,
            hidden,
        )
        .single_line()
    });
    let detail = text(balance_detail)
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .wrap();
    let title = t("connections:metrics.walletBalance");
    let fg = tk.fg;
    let shown = if hidden {
        crate::theme::MASK.to_owned()
    } else {
        balance_text.clone()
    };
    let balance = Stat::custom(
        "wallets-metric-balance",
        &I::BITCOIN,
        title.clone(),
        &shown,
        move |style| {
            col()
                .w_full()
                .min_w(0.)
                .child(
                    button
                        .child(sensitive(balance_text, style, fg, hidden).single_line())
                        .children(other),
                )
                .child(detail)
        },
    )
    .spark(
        app.snapshot()
            .map(|s| s.balance_series.clone())
            .unwrap_or_default(),
        rune::color::hex("#f7931a").unwrap_or(tk.fg),
    );
    let balance = row_of(app, cx, tk, "wallets-metrics", title, vec![balance]);
    let fact = |key: &'static str,
                glyph,
                label: String,
                value: String,
                detail: String,
                tone: Option<Color>,
                amount: bool| {
        let mask = hidden && amount;
        let info = col()
            .min_w(0.)
            .grow(1.)
            .child(text(label.clone()).font(tk.tsm(500.)).color(tk.fg).wrap())
            .child(sensitive(detail, tk.txs(400.), tone.unwrap_or(tk.muted_fg), mask).wrap());
        let value = sensitive(
            value,
            tk.tbase(600.).features("'tnum' 1"),
            tone.unwrap_or(tk.fg),
            mask,
        );
        row()
            .key(key)
            .w_full()
            .role("group")
            .label(label)
            .center_y()
            .gap(tk.r(0.7))
            .px(tk.r(0.6))
            .py(tk.r(0.5))
            .radius(tk.r(0.5))
            .child(ic(glyph, tk.r(1.), tone.unwrap_or(tk.muted_fg)))
            .child(info)
            .child(if amount {
                value.single_line()
            } else {
                value.wrap().max_w(tk.r(10.))
            })
    };
    let link = |row: El, label: String, route: &'static str| {
        row.role("link")
            .label(label)
            .focusable(true)
            .focus_ring(2., 2., tk.ring)
            .hover(tk.accent)
            .on_press(move |a: &mut App| a.navigate(route))
    };
    let mut stats = Vec::new();
    if let Some(tfb) = tax_free(app) {
        let status = tax_free_status(tfb);
        let current = status == "current";
        let q = tfb
            .get("quarantines")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let sats = |k: &str| tfb.get(k).and_then(Value::as_f64).unwrap_or(0.0) / 100_000_000.0;
        let tone = match status {
            "quarantines" => Some(tk.alert.solid),
            "needs_journals" => Some(tk.warn.solid),
            _ => None,
        };
        let value = if current {
            display_btc(sats("taxFreeQuantitySats"), 3)
        } else if status == "needs_journals" {
            t("connections:metrics.taxFreeNeedsJournals")
        } else {
            tc("connections:metrics.taxFreeQuarantines", q as usize, &[])
        };
        let detail = if current {
            tr(
                "connections:metrics.taxFreeTaxable",
                &[("taxable", &display_btc(sats("taxableQuantitySats"), 3))],
            )
        } else if status == "quarantines" {
            t("connections:metrics.taxFreeBlockedQuarantines")
        } else {
            t("connections:metrics.taxFreeBlockedJournals")
        };
        stats.push(fact(
            "wallets-metric-taxfree",
            &I::RECEIPT,
            t("connections:metrics.taxFreeBalance"),
            value,
            detail,
            tone,
            current,
        ));
    }
    stats.push(link(
        fact(
            "wallets-metric-transactions",
            &I::LIST,
            t("connections:metrics.totalTransactions"),
            crate::format::count(total_tx as usize),
            t("connections:metrics.totalTransactionsDetail"),
            None,
            false,
        ),
        t("connections:metrics.openTransactions"),
        "/transactions",
    ));
    if syncing > 0 || needs_action > 0 {
        stats.push(fact(
            "wallets-metric-uptodate",
            &I::REFRESH_CW,
            t("connections:coverage.metric.label"),
            format!(
                "{} / {}",
                crate::format::count(current),
                crate::format::count(conns.len())
            ),
            up_detail,
            Some(tk.warn.solid),
            false,
        ));
    }
    if errors > 0 {
        stats.push(link(
            fact(
                "wallets-metric-attention",
                &I::SHIELD_ALERT,
                t("connections:metrics.needsAttention"),
                crate::format::count(errors),
                t("connections:metrics.needsAttentionFailed"),
                Some(tk.alert.solid),
                false,
            ),
            t("connections:metrics.openReview"),
            "/transactions?quick=review_queue",
        ));
    }
    let mut facts = surface(tk).padding(tk.r(0.45)).min_w(0.).justify_center();
    for (i, stat) in stats.into_iter().enumerate() {
        if i > 0 {
            facts = facts.child(el().w_full().h(1.).fill(tk.border));
        }
        facts = facts.child(stat);
    }
    let container = if wide { row().items_stretch() } else { col() };
    container
        .key("wallets-summary")
        .w_full()
        .gap(tk.card_gap())
        .role("region")
        .label(t("connections:metrics.walletBalance"))
        .child(if wide {
            balance.w(main_w)
        } else {
            balance.w_full()
        })
        .child(if wide {
            facts.w(0.).grow(1.)
        } else {
            facts.w_full()
        })
}

// ---- Coverage ----------------------------------------------------------------------------

/// The route's coverage filter and period (`parseConnectionsSearch`).
pub fn search(app: &App) -> coverage::Search {
    coverage::parse_search(app.route.0.split_once('?').map(|(_, q)| q).unwrap_or(""))
}

/// The coverage a row shows: with a chosen period, that period's (`ui.sources.coverage`) once
/// read, and nothing while it loads or after it failed; else today's.
fn apply_period_coverage(app: &App, conns: &mut [Conn]) {
    let Some(period) = search(app).period else {
        return;
    };
    let mut sources = HashMap::new();
    if let Some((read_for, PeriodCoverage::Ready(report) | PeriodCoverage::Loading(Some(report)))) =
        app.wallets.list.period_coverage.as_ref()
        && *read_for == period
        && let Some(rows) = report["sources"].as_array()
    {
        for row in rows {
            if let Some(id) = row["wallet_id"].as_str() {
                sources.entry(id).or_insert(row);
            }
        }
    }
    for c in conns {
        c.coverage = sources.get(c.id.as_str()).copied().cloned();
    }
}

/// The period's failed read, as an alert with a retry above the table.
fn period_failure(app: &App, tk: &Tk) -> Option<El> {
    let period = search(app).period?;
    let (read_for, PeriodCoverage::Failed) = app.wallets.list.period_coverage.as_ref()? else {
        return None;
    };
    (*read_for == period).then(|| {
        row()
            .key("wallets-period-coverage-failed")
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .flex_wrap()
            .child(
                text(tr(
                    "connections:coverage.periodLoadError",
                    &[("period", &period)],
                ))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
            )
            .child(
                crate::ui::button::button(
                    tk,
                    "wallets-period-coverage-retry",
                    crate::ui::button::Variant::Outline,
                    crate::ui::button::Size::Sm,
                    None,
                    &t("connections:coverage.retry"),
                    true,
                )
                .on_press(retry_period),
            )
    })
}

/// Drop a failed period read so the next poll asks again.
fn retry_period(a: &mut App) {
    *a.wallets.list.period_coverage_mut() = None;
}

/// `CoverageCell`: the state glyph in its tone, then the one-line summary.
fn coverage_cell(app: &App, tk: &Tk, c: &Conn) -> El {
    let Some(cov) = c.coverage.as_ref() else {
        return text("—").font(tk.tsm(400.0)).color(tk.muted_fg);
    };
    let period = search(app).period;
    let (glyph, ink) = coverage_glyph(tk, coverage::tone(cov));
    let line = coverage::summary(cov, period.as_deref(), crate::format::now_secs());
    // File coverage includes the full date. Wrap it inside this cell even
    // when the composition and tax columns are both present.
    row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.375))
        .center_y()
        .child(text(glyph).font(tk.txs(400.0)).color(ink).a11y_hidden())
        .child(
            text(line)
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .min_w(0.0)
                .shrink()
                .wrap(),
        )
}

/// The tone's glyph and ink (`coverageToneClassName`).
pub fn coverage_glyph(tk: &Tk, tone: coverage::Tone) -> (&'static str, Color) {
    let h = |s: &str| rune::color::hex(s).expect("hex");
    match tone {
        coverage::Tone::Ok => ("●", if tk.dark { h("#34d399") } else { h("#059669") }),
        coverage::Tone::Warning => ("▲", if tk.dark { h("#fbbf24") } else { h("#d97706") }),
        coverage::Tone::Error => ("✕", if tk.dark { h("#f87171") } else { h("#dc2626") }),
        coverage::Tone::Muted => ("○", tk.muted_fg),
    }
}

/// The list with or without the needs-action filter, in place (`replace: true`): turning it on
/// keeps the period, turning it off clears both.
fn set_needs_action(a: &mut App, on: bool) {
    let period = search(a).period;
    let to = coverage::search_route(on, period.as_deref());
    if a.route.path() == "/connections" {
        a.route = crate::app::Route(to);
    } else {
        a.navigate(&to);
    }
}

// ---- Filters ---------------------------------------------------------------------------------

fn close_popup(a: &mut App) {
    a.wallets.list.popup = None;
}

/// `WalletsFilters`: the heading, its count, the Filters menu and the active chips.
fn filters(app: &App, tk: &Tk, layer: &mut Vec<El>, width: f32, prepared: &PreparedList) -> El {
    let count = prepared.wallet_count;
    let groups = &prepared.all_groups;
    let needs_count = prepared.needs_count;
    let has_archive = prepared.has_archive;
    let st = &app.wallets.list;
    let active = st.status.is_some() as usize
        + st.kind.is_some() as usize
        + usize::from(!st.server.is_empty())
        + usize::from(st.archived_only);
    let sm = width >= tk.r(40.);
    let menu_label = t("connections:filters.menu");
    let open = matches!(st.popup, Some(Popup::Filters | Popup::FiltersSub(_)));
    use crate::ui::button::{Size, Variant};
    // The label gives way to an icon on narrow pages.
    let trigger = if sm {
        crate::ui::button::button(
            tk,
            "wallets-filters",
            Variant::Outline,
            Size::Sm,
            Some(&I::SLIDERS_HORIZONTAL),
            &menu_label,
            true,
        )
    } else {
        crate::ui::button::icon_button(
            tk,
            "wallets-filters",
            Variant::Outline,
            tk.r(2.0),
            &I::SLIDERS_HORIZONTAL,
            tk.r(0.875),
            menu_label.clone(),
        )
    }
    .menu_trigger(open, move |a: &mut App| {
        a.wallets.list.popup = if open { None } else { Some(Popup::Filters) }
    });
    // "Needs action": only sources behind, failed or never imported (for the route's period).
    let cov = search(app);
    let needs_label = match cov.period.as_deref() {
        Some(p) => tr(
            "connections:coverage.filter.needsActionFor",
            &[("period", &coverage::period_label(p))],
        ),
        None => t("connections:coverage.filter.needsAction"),
    };
    let on = cov.needs_action;
    // A filter toggle beside the Filters trigger (`ui::chip`, the soft fill while on) with its
    // count.
    let needs_button = crate::ui::chip(tk, "wallets-needs-action", &needs_label, on)
        .gap(tk.r(0.375))
        .on_press(move |a: &mut App| set_needs_action(a, !on))
        .child(
            text(crate::format::count(needs_count))
                .font(tk.txs(500.0).features("'tnum' 1"))
                .color(tk.muted_fg),
        );
    // Keep filters and actions on the same line as the title when they fit.
    let mut head = row()
        .w_full()
        .flex_wrap()
        .px(if sm { tk.card_pad() } else { tk.r(0.75) })
        .py(tk.r(if sm { 0.875 } else { 0.75 }))
        .gap(tk.r(0.5))
        .center_y()
        .child(
            text(tc("connections:filters.entries", count, &[]))
                .font(if sm { tk.tbase(500.) } else { tk.tsm(500.) })
                .color(tk.fg)
                .role("heading")
                .level(2),
        );
    if open {
        filters_menu(app, tk, layer, groups, has_archive);
    }
    if active > 0 {
        let chip =
            |key: &str, label: String, aria: String| crate::ui::filter_chip(tk, key, &label, aria);
        if let Some(s) = st.status {
            let name = t(&format!("chrome:connectionStatus.{s}"));
            head = head.child(
                chip(
                    "wallets-chip-status",
                    name.clone(),
                    tr("connections:filters.clearStatus", &[("status", &name)]),
                )
                .on_press(|a: &mut App| a.wallets.list.status = None),
            );
        }
        if let Some(k) = &st.kind {
            head = head.child(
                chip(
                    "wallets-chip-kind",
                    super::conn::category_display(k),
                    tr(
                        "connections:filters.clearKind",
                        &[("kind", &super::conn::category_display(k))],
                    ),
                )
                .on_press(|a: &mut App| a.wallets.list.kind = None),
            );
        }
        if !st.server.is_empty() {
            head = head.child(
                chip(
                    "wallets-chip-server",
                    st.server.clone(),
                    tr(
                        "connections:groups.clearServer",
                        &[("server", &groups::server_label(app, &st.server))],
                    ),
                )
                .on_press(|a: &mut App| a.wallets.list.server.clear()),
            );
        }
        if st.archived_only {
            head = head.child(
                chip(
                    "wallets-chip-archive",
                    t("connections:detail.deprecatedBadge"),
                    t("connections:manage.clearArchive"),
                )
                .on_press(|a: &mut App| a.wallets.list.archived_only = false),
            );
        }
        if active > 1 || cov.needs_action {
            head = head.child(
                crate::ui::button::button(
                    tk,
                    "wallets-chip-clear",
                    Variant::Link,
                    Size::Xs,
                    None,
                    &t("connections:filters.clearAll"),
                    true,
                )
                .on_press(|a: &mut App| {
                    a.wallets.list.status = None;
                    a.wallets.list.kind = None;
                    a.wallets.list.server.clear();
                    a.wallets.list.archived_only = false;
                    let s = search(a);
                    if s.needs_action || s.period.is_some() {
                        set_needs_action(a, false);
                    }
                }),
            );
        }
    }
    let query_label = t(if groups.is_empty() {
        "connections:manage.searchWallets"
    } else {
        "connections:manage.search"
    });
    let mut field = crate::ui::fields::search_frame(tk)
        .min_w(tk.r(7.5))
        .grow(1.0)
        .max_w(tk.r(18.0))
        .child(
            rune::text_input(&st.query, tk.tsm(500.0))
                .key("wallets-search")
                .single_line()
                .label(query_label.clone())
                .placeholder(query_label, tk.sidebar_muted_fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .grow(1.0)
                .min_w(0.0)
                .on_edit(|a: &mut App| &mut a.wallets.list.query)
                .on_submit(open_first_result),
        );
    if !st.query.text.is_empty() {
        field = field.child(
            crate::ui::button::icon_button(
                tk,
                "wallets-search-clear",
                Variant::Ghost,
                tk.r(1.25),
                &I::X,
                tk.r(0.875),
                t("connections:manage.clearSearch"),
            )
            .on_press(|a: &mut App| a.wallets.list.query = Default::default()),
        );
    }
    if app.shell.table_expanded {
        head = head.children(sync_line(app, tk));
    }
    head = head.child(el().grow(1.0)).child(field);
    if needs_count > 0 || on {
        head = head.child(needs_button);
    }
    head = head.child(trigger);
    if !groups.is_empty() {
        let mut views = row()
            .key("wallets-grouping")
            .center_y()
            .padding(tk.r(0.125))
            .radius(tk.r(0.5))
            .fill(tk.muted);
        for (key, stores, label) in [
            ("wallets-by-wallet", false, t("connections:manage.wallets")),
            (
                "wallets-group-by-store",
                true,
                t("connections:manage.stores"),
            ),
        ] {
            let selected = stores == st.group_by_store;
            views = views.child(
                crate::ui::button::button(
                    tk,
                    key,
                    if selected {
                        Variant::Outline
                    } else {
                        Variant::Ghost
                    },
                    Size::Xs,
                    None,
                    &label,
                    true,
                )
                .role("radio")
                .checked(selected)
                .help(t(if stores {
                    "connections:groups.groupByStore"
                } else {
                    "connections:groups.ungroup"
                }))
                .on_press(move |a: &mut App| a.wallets.list.group_by_store = stores),
            );
        }
        head = head.child(views.role("radiogroup").label(t("connections:manage.view")));
        if st.group_by_store {
            head = head.child(groups::fold_stores(app, tk, groups));
        }
    }
    if app.shell.table_expanded {
        head = head.px(0.).pt(0.).pb(tk.r(0.5));
    }
    head.child(crate::ui::table::expand_button(app, tk, "wallets-expand"))
}

type Pick = Rc<dyn Fn(&mut App)>;

/// The same Filters menu for every book. Only offer store options when relevant.
fn filters_menu(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    groups: &[groups::Group],
    has_archive: bool,
) {
    let st = &app.wallets.list;
    let open_sub = match st.popup {
        Some(Popup::FiltersSub(s)) => Some(s),
        _ => None,
    };
    let row_h = tk.r(0.375) * 2.0 + tk.r(1.25);
    let pad = tk.r(0.25) + 1.0;
    let width = 220.0;
    let inner = width - 2.0 * pad;
    let base = |key: String, label: &str| {
        row()
            .key(key)
            .w_full()
            .h(row_h)
            .gap(tk.r(0.5))
            .center_y()
            .radius(tk.r(0.25))
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .label(label.to_owned())
            .focusable(true)
    };
    let radio = |key: String, label: String, checked: bool, on: Pick| {
        let mut r = base(key, &label)
            .pl(tk.r(2.0))
            .pr(tk.r(0.5))
            .role("menuitemradio")
            .checked(checked)
            .on_press(move |a: &mut App| {
                on(a);
                close_popup(a);
            });
        if checked {
            r = r.child(
                row()
                    .absolute(tk.r(0.5), (row_h - tk.r(0.875)) / 2.0)
                    .size(tk.r(0.875), tk.r(0.875))
                    .center()
                    .child(crate::ui::dot(tk.r(0.5), tk.fg)),
            );
        }
        r.child(text(label).font(tk.tsm(400.0)).color(tk.fg).truncate())
    };
    let sub_trigger = |name: &'static str, label: String, dot: bool| {
        let open = open_sub == Some(name);
        let mut r = base(format!("wallets-filter-sub-{name}"), &label)
            .px(tk.r(0.5))
            .role("menuitem")
            .fill(if open { tk.accent } else { Color::TRANSPARENT })
            .child(text(label).font(tk.tsm(400.0)).color(tk.fg));
        if dot {
            r = r.child(crate::ui::dot(tk.r(0.375), tk.primary).ml(tk.r(0.25)));
        }
        // The sub content's first row sits level with this row (its padding and border above).
        let r = r
            .child(el().grow(1.0))
            .child(ic(&I::CHEVRON_RIGHT, tk.r(1.0), tk.fg))
            .child(popup::sub_anchor(
                &format!("wallets-filter-sub-{name}"),
                -pad,
            ));
        popup::sub_trigger(
            r,
            open,
            format!("wallets-filter-{name}-0"),
            move |a: &mut App| a.wallets.list.popup = Some(Popup::FiltersSub(name)),
        )
    };
    let sub_panel = |name: &'static str, w: f32, items: Vec<(El, String, String, bool)>| {
        let mut p = popup::Popup::sub(
            popup::Kind::Menu,
            "wallets-filters",
            format!("wallets-filter-sub-{name}"),
            close_popup,
            |a: &mut App| a.wallets.list.popup = Some(Popup::Filters),
        );
        for (el, key, label, checked) in items {
            p.item(el, key, label, true, checked);
        }
        // The menu hugs the window's right edge, so Radix flips the sub content to its left,
        // 3 pt over the menu's edge; its own layer, fitted to the window.
        let mut out = Vec::new();
        p.mount_sub(
            tk,
            &mut out,
            col().w(w - 2.0 * pad).label(name.to_owned()),
            |b| {
                menu_surface(tk, col().child(b))
                    .w(w)
                    .key(format!("wallets-filter-{name}-content"))
            },
            rune::Side::Left,
            pad - 3.0,
        );
        out
    };
    let mut p = popup::Popup::menu("wallets-filters", close_popup).list_key("wallets-filters-list");
    p.add(
        row().w_full().h(row_h).px(tk.r(0.5)).center_y().child(
            text(t("connections:filters.menu"))
                .font(tk.tsm(500.0))
                .color(tk.fg),
        ),
    );
    p.add(
        el().h(1.0)
            .mx(-tk.r(0.25))
            .my(tk.r(0.25))
            .w(inner + tk.r(0.5))
            .fill(tk.border),
    );
    p.item(
        sub_trigger(
            "status",
            t("connections:filters.status"),
            st.status.is_some(),
        ),
        "wallets-filter-sub-status",
        t("connections:filters.status"),
        true,
        false,
    );
    p.item(
        sub_trigger("kind", t("connections:filters.kind"), st.kind.is_some()),
        "wallets-filter-sub-kind",
        t("connections:filters.kind"),
        true,
        false,
    );
    let servers: std::collections::BTreeSet<_> =
        groups.iter().map(|g| g.backend.as_str()).collect();
    if servers.len() > 1 {
        let label = t("connections:groups.server");
        p.item(
            sub_trigger("server", label.clone(), !st.server.is_empty()),
            "wallets-filter-sub-server",
            label,
            true,
            false,
        );
    }
    if st.archived_only || has_archive {
        let key = "wallets-archive-only";
        let label = t("connections:manage.archivedOnly");
        let mut item = base(key.into(), &label)
            .px(tk.r(0.5))
            .role("menuitemcheckbox")
            .checked(st.archived_only)
            .child(
                text(label.clone())
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .truncate(),
            )
            .on_press(|a: &mut App| {
                a.wallets.list.archived_only = !a.wallets.list.archived_only;
                close_popup(a);
            });
        if st.archived_only {
            item = item
                .child(el().grow(1.0))
                .child(ic(&I::CHECK, tk.r(1.0), tk.fg));
        }
        p.item(item, key, label, true, false);
    }
    let mut subs = vec![];
    if open_sub == Some("server") && servers.len() > 1 {
        let items = std::iter::once("")
            .chain(servers)
            .enumerate()
            .map(|(i, server)| {
                let key = format!("wallets-filter-server-{i}");
                let label = if server.is_empty() {
                    t("connections:groups.allServers")
                } else {
                    groups::server_label(app, server)
                };
                let checked = server == st.server;
                let name = server.to_owned();
                let item = radio(
                    key.clone(),
                    label.clone(),
                    checked,
                    Rc::new(move |a| a.wallets.list.server.clone_from(&name)),
                )
                .help(label.clone());
                (item, key, label, checked)
            })
            .collect();
        subs.extend(sub_panel("server", 320.0, items));
    }
    if open_sub == Some("status") {
        let all = t("connections:filters.allStatuses");
        let mut items = vec![(
            radio(
                "wallets-filter-status-0".into(),
                all.clone(),
                st.status.is_none(),
                Rc::new(|a: &mut App| a.wallets.list.status = None),
            ),
            "wallets-filter-status-0".to_owned(),
            all,
            st.status.is_none(),
        )];
        for (i, s) in STATUSES.iter().enumerate() {
            let s: &'static str = s;
            let (k, l) = (
                format!("wallets-filter-status-{}", i + 1),
                t(&format!("chrome:connectionStatus.{s}")),
            );
            items.push((
                radio(
                    k.clone(),
                    l.clone(),
                    st.status == Some(s),
                    Rc::new(move |a: &mut App| a.wallets.list.status = Some(s)),
                ),
                k,
                l,
                st.status == Some(s),
            ));
        }
        subs.extend(sub_panel("status", 180.0, items));
    }
    if open_sub == Some("kind") {
        let all = t("connections:filters.allKinds");
        let mut items = vec![(
            radio(
                "wallets-filter-kind-0".into(),
                all.clone(),
                st.kind.is_none(),
                Rc::new(|a: &mut App| a.wallets.list.kind = None),
            ),
            "wallets-filter-kind-0".to_owned(),
            all,
            st.kind.is_none(),
        )];
        for (i, k) in kind_options().into_iter().enumerate() {
            let key = format!("wallets-filter-kind-{}", i + 1);
            let label = super::conn::category_display(k);
            items.push((
                radio(
                    key.clone(),
                    label.clone(),
                    st.kind.as_deref() == Some(k),
                    Rc::new(move |a: &mut App| a.wallets.list.kind = Some(k.to_owned())),
                ),
                key,
                label,
                st.kind.as_deref() == Some(k),
            ));
        }
        subs.extend(sub_panel("kind", 200.0, items));
    }
    let list = col().w_full().label(t("connections:filters.menu"));
    p.mount(
        tk,
        layer,
        list,
        |l| {
            menu_surface(tk, col().w(inner).min_h(0.0).child(l))
                .w(width)
                .key("wallets-filters-menu")
        },
        Placement::BottomEnd,
        4.0,
    );
    // An open submenu: its own layer above the menu, beside its trigger.
    layer.extend(subs);
}

fn menu_surface(tk: &Tk, content: El) -> El {
    crate::ui::popup::padded_frame(tk, content)
}

// ---- Table -----------------------------------------------------------------------------------

fn on_sort(a: &mut App, key: SortKey) {
    let cur = a.wallets.list.sort;
    a.wallets.list.sort = Some(match cur {
        Some((k, asc)) if k == key => (key, !asc),
        _ => (key, key.default_asc()),
    });
}

fn sort_button(app: &App, tk: &Tk, label: &str, key: SortKey, right: bool, short: bool) -> El {
    let sort = app.wallets.list.sort;
    let state = sort.filter(|(k, _)| *k == key).map(|(_, asc)| asc);
    // The table kit's sortable header label (the same glyphs and hover as every table).
    let compact =
        (key == SortKey::Transactions && short).then(|| t("connections:table.columns.txShort"));
    crate::ui::table::sort_label(
        tk,
        format!("wallets-sort-{key:?}"),
        compact.as_deref().unwrap_or(label),
        label.to_owned(),
        state,
        right,
    )
    .on_press(move |a: &mut App| on_sort(a, key))
}

/// `SortableHead`: the label button (`text-xs sm:text-sm font-medium text-muted-foreground`)
/// with the sort glyph (shown when active).
fn sort_head(
    app: &App,
    tk: &Tk,
    label: &str,
    key: SortKey,
    right: bool,
    w: f32,
    px: (f32, f32),
) -> El {
    let b = sort_button(app, tk, label, key, right, w < tk.r(7.));
    // The compact menu can close after a resize. Its return target is the
    // first sortable header when the full columns have come back.
    let b = if key == SortKey::Label {
        b.key("wallets-sort")
    } else {
        b
    };
    let cell = row()
        .key(format!("wallets-head-{key:?}"))
        .w(w)
        .h(tk.r(crate::ui::table::HEAD_H) - 1.0)
        .pl(px.0)
        .pr(px.1)
        .center_y()
        .min_w(0.0)
        .child(b);
    if right { cell.justify_end() } else { cell }
}

/// Reserve space for the actual headers and amounts. Give names the remaining
/// space, keeping the decorative share bars short even on a wide screen.
fn columns(tk: &Tk, table_w: f32, tax_col: bool, lg: bool, balance_w: f32) -> Vec<f32> {
    let compact = !lg && table_w < tk.r(56.);
    let mut pct: Vec<f32> = if compact && tax_col {
        vec![29., 11., 9., 21., 0., 13., 17.]
    } else if compact {
        vec![35., 13., 10., 23., 0., 19.]
    } else if tax_col {
        vec![33.0, 8.0, 7.0, 17.0, 17.0, 6.0, 12.0]
    } else {
        vec![35.0, 10.0, 8.0, 18.0, 17.0, 12.0]
    };
    if !lg {
        pct[4] = 0.0;
    }
    let sum: f32 = pct.iter().sum();
    let mut w: Vec<f32> = pct.iter().map(|p| table_w * p / sum).collect();
    let mut labels: Vec<(String, bool)> = vec![
        (t("connections:filters.kind"), true),
        (
            t(if compact {
                "connections:table.columns.txShort"
            } else {
                "connections:table.columns.transactions"
            }),
            true,
        ),
        (t("connections:coverage.column"), true),
        (t("connections:table.columns.composition"), false),
    ];
    if tax_col {
        labels.push((t("connections:table.columns.taxFree"), true));
    }
    labels.push((t("connections:table.columns.balance"), true));
    for (i, (label, sortable)) in labels.iter().enumerate() {
        let k = i + 1;
        if w[k] <= 0.0 {
            continue;
        }
        let glyph = if *sortable {
            tk.r(0.875) + tk.r(0.25) + tk.r(0.75)
        } else {
            0.0
        };
        let mut need = rune::text::measure(label, &[], tk.tsm(500.0), None).0
            + glyph
            + 2.0 * tk.r(crate::ui::table::PX)
            + 1.0;
        if k == w.len() - 1 {
            // The Balance cell's padding (`px-2`) around its widest amount.
            need = need.max(balance_w + 2.0 * tk.r(0.5) + 1.0);
        }
        w[k] = w[k].max(need);
    }
    w[0] =
        (table_w - w[1..].iter().sum::<f32>()).max(if compact { tk.r(10.5) } else { tk.r(16.25) });
    w
}

/// The two lines of a wallet row's Balance cell, top first: the chosen currency above the
/// other one, or a backend's status above its wallet count or kind.
fn balance_lines(app: &App, c: &Conn) -> (String, String) {
    if c.is_backend() {
        let top = t(if c.is_default_backend {
            "connections:table.backendDefault"
        } else {
            "connections:table.backendConfigured"
        });
        let bottom = if !c.wallet_refs.is_empty() {
            tc("connections:table.wallets", c.wallet_refs.len(), &[])
        } else {
            c.backend_kind.clone().unwrap_or_default()
        };
        return (top, bottom);
    }
    amount_lines(app, c.balance)
}

fn amount_lines(app: &App, btc: f64) -> (String, String) {
    let fiat = if rate_missing(app) {
        "—".to_owned()
    } else {
        fiat_value(app, btc)
    };
    let btc = format!("₿ {}", format_btc8(btc));
    if app.prefs.currency == Currency::Fiat {
        (fiat, btc)
    } else {
        (btc, fiat)
    }
}

/// The table's width: `avail`, or the sum of its columns when that is more. Longer (German)
/// headers can take more than the Connection column can give up before it reaches its 260 pt
/// floor; the table then widens to its columns (and scrolls) rather than leaving the last ones
/// past its rows' borders and hover. The sum is not rounded up: columns that fit `avail` give
/// back `avail` give or take float noise, inside the scroll helper's 0.5 pt tolerance.
fn fitted_width(avail: f32, w: &[f32]) -> f32 {
    avail.max(w.iter().sum::<f32>())
}

#[allow(clippy::too_many_arguments)]
fn build_display_row(
    app: &App,
    scale: f32,
    tk: &Tk,
    prepared: &PreparedList,
    row_spec: &DisplayRow,
    w: &[f32],
    lg: bool,
    table_w: f32,
    bal_w: f32,
    set_key: bool,
) -> El {
    let conns = &prepared.conns;
    let store_groups = &prepared.all_groups;
    match row_spec {
        DisplayRow::Accounts {
            id,
            shown,
            collapsed,
        } => super::account_groups::header(app, tk, id, *shown, *collapsed),
        DisplayRow::GroupHeader {
            group_idx,
            members_empty,
            shared_balance,
            sum,
            collapsed,
        } => {
            let g = &store_groups[*group_idx];
            groups::header_at(
                app,
                scale,
                tk,
                g,
                *collapsed,
                w.len() == 2,
                table_w,
                bal_w,
                if *members_empty && !g.wallets.is_empty() {
                    text(t("connections:groups.walletsHidden"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                } else if *shared_balance {
                    text(t("connections:groups.sharedBalance"))
                        .font(tk.txs(500.0))
                        .color(tk.muted_fg)
                        .help(t("connections:groups.sharedHelp"))
                } else if *members_empty {
                    text(t("connections:storeMethods.recordsOnly"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                } else {
                    group_balance(app, tk, &g.key, *sum)
                },
            )
        }
        DisplayRow::RecordsLine { group_idx } => {
            groups::records_line(app, scale, tk, &store_groups[*group_idx], table_w, false)
        }
        DisplayRow::OthersHeader => groups::others_header(tk, table_w),
        DisplayRow::Wallet {
            conn_idx,
            member,
            links,
            last,
        } => {
            let c = &conns[*conn_idx];
            let link_refs: Vec<&groups::Group> =
                links.iter().map(|&gi| &store_groups[gi]).collect();
            wallet_row_at(
                app,
                scale,
                tk,
                c,
                w,
                lg,
                prepared.tax_col,
                prepared.tax_ids.contains(c.id.as_str()),
                prepared.total,
                prepared.overlap,
                member.map(|(gi, mi)| {
                    let g = &store_groups[gi];
                    (g.key.as_str(), &g.wallets[mi])
                }),
                &link_refs,
                *last,
                set_key,
            )
        }
        DisplayRow::ArchiveToggle { count, open } => {
            let label = tc("connections:manage.archive", *count, &[]);
            let mut r = row()
                .w_full()
                .h(tk.r(2.625))
                .px(tk.r(0.5))
                .center_y()
                .gap(tk.r(0.625))
                .role("button")
                .label(label.clone())
                .focusable(true)
                .hover(tk.muted)
                .child(ic(
                    if *open {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    },
                    tk.r(1.0),
                    tk.muted_fg,
                ))
                .child(ic(&I::FILE_ARCHIVE, tk.r(1.0), tk.muted_fg))
                .child(text(label).font(tk.tsm(500.0)).color(tk.muted_fg))
                .on_press(|a: &mut App, tx: &mut Tx| {
                    a.wallets.list.archive_open = !a.wallets.list.archive_open;
                    // Rebuilding this row inside the virtual list can take
                    // another layout pass after the scroll request.
                    tx.scroll_into_view("wallets-archive");
                    if tx.focus_visible() {
                        tx.focus_when_shown("wallets-archive", true);
                    }
                });
            if set_key {
                r = r.key("wallets-archive");
            }
            r
        }
    }
}

fn compact_sort(app: &App, tk: &Tk, tax_col: bool, layer: &mut Vec<El>) -> El {
    use crate::ui::kit_menu::{self, Entry, Item};
    let options = [
        (SortKey::Label, "connections:table.columns.connection"),
        (SortKey::Kind, "connections:filters.kind"),
        (
            SortKey::Transactions,
            "connections:table.columns.transactions",
        ),
        (SortKey::Coverage, "connections:coverage.column"),
        (SortKey::TaxFree, "connections:table.columns.taxFree"),
        (SortKey::Balance, "connections:table.columns.balance"),
    ];
    let current = app.wallets.list.active_sort(tax_col);
    let open = app.wallets.list.popup == Some(Popup::Sort);
    if open {
        let entries = options
            .into_iter()
            .filter(|(k, _)| tax_col || *k != SortKey::TaxFree)
            .map(|(key, label)| {
                let item = Item::new(t(label)).checked(current.is_some_and(|(k, _)| k == key));
                Entry::Item(item.on_select(move |a| {
                    on_sort(a, key);
                    close_popup(a);
                }))
            })
            .collect();
        kit_menu::mount(
            tk,
            layer,
            "wallets-sort-menu",
            "wallets-sort",
            Placement::BottomStart,
            4.,
            tk.r(13.),
            entries,
            Rc::new(close_popup),
        );
    }
    let label = t("common:actions.sort");
    let mut bar = row()
        .key("wallets-compact-sort")
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .px(tk.r(0.5))
        .py(tk.r(0.25));
    bar = bar.child(
        crate::ui::button::button(
            tk,
            "wallets-sort",
            crate::ui::button::Variant::Ghost,
            crate::ui::button::Size::Xs,
            Some(&I::CHEVRON_DOWN),
            &label,
            true,
        )
        .menu_trigger(open, move |a: &mut App| {
            a.wallets.list.popup = (!open).then_some(Popup::Sort)
        }),
    );
    if let Some((key, _)) = current
        && let Some((_, name)) = options.iter().find(|(k, _)| *k == key)
    {
        bar = bar.child(sort_button(app, tk, &t(name), key, false, false));
    }
    bar
}

fn table(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    prepared: &Rc<PreparedList>,
    layer: &mut Vec<El>,
) -> El {
    let tax_col = prepared.tax_col;
    let balance_width = prepared.balance_width(app, tk);
    // Use the available card width, including with a docked assistant.
    let card_w = cx
        .layout_size("wallets-table-wrap")
        .map(|[w, _]| w)
        .filter(|w| *w > 0.)
        .unwrap_or_else(|| crate::shell::content_width(app, cx, tk));
    let sm = card_w >= tk.r(40.);
    let pad_x = if app.shell.table_expanded {
        0.
    } else if sm {
        tk.card_pad()
    } else {
        tk.r(0.75)
    };
    let actions_w = tk.r(super::store_link::MORE_REM);
    let available = (card_w - 2.0 * pad_x - actions_w).max(0.);
    let mut w = columns(tk, available, tax_col, true, balance_width);
    // Drop the optional composition bars before pushing amounts off screen.
    let lg = app.wallets.list.popup != Some(Popup::Sort)
        && available >= tk.r(64.0)
        && w.iter().sum::<f32>() <= available + 0.5;
    if !lg {
        w = columns(tk, available, tax_col, false, balance_width);
    }
    // When even the compact columns no longer fit, keep names and
    // balances side by side and flow the remaining facts under the name.
    let stacked =
        w.iter().sum::<f32>() > available + 0.5 || app.wallets.list.popup == Some(Popup::Sort);
    if stacked {
        // Stacked rows show `compact_sort` instead of column headers, so the
        // balance column only needs room for its values and cell padding. Keep
        // the name floor at 7.5 rem so wide balances and wider Linux/Windows
        // fonts still fit at 440 pt without horizontal overflow, while ultra-
        // narrow widths (360 pt) still scroll horizontally.
        let balance = (balance_width + 2.0 * tk.r(0.5) + 1.0).max(tk.r(5.0));
        w = vec![(available - balance).max(tk.r(7.5)), balance];
    }
    let table_w = fitted_width(available, &w) + actions_w;
    let overflow = table_w > (card_w - 2.0 * pad_x) + 0.5;
    let mut head = row()
        .w(table_w)
        .fill(tk.muted.alpha(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout();
    if stacked {
        head = head.child(compact_sort(app, tk, tax_col, layer));
    } else {
        let mut i = 0;
        let mut next = || {
            let x = w[i];
            i += 1;
            x
        };
        head = head.child(sort_head(
            app,
            tk,
            &t("connections:table.columns.connection"),
            SortKey::Label,
            false,
            next(),
            (tk.r(0.5), tk.r(1.5)),
        ));
        head = head.child(sort_head(
            app,
            tk,
            &t("connections:filters.kind"),
            SortKey::Kind,
            false,
            next(),
            (tk.r(0.5), tk.r(0.5)),
        ));
        head = head.child(sort_head(
            app,
            tk,
            &t("connections:table.columns.transactions"),
            SortKey::Transactions,
            true,
            next(),
            (tk.r(0.5), tk.r(0.5)),
        ));
        head = head.child(sort_head(
            app,
            tk,
            &t("connections:coverage.column"),
            SortKey::Coverage,
            false,
            next(),
            (tk.r(0.5), tk.r(0.5)),
        ));
        let comp_w = next();
        if lg {
            head = head.child(
                row()
                    .key("wallets-head-composition")
                    .w(comp_w)
                    .h(tk.r(2.5) - 1.0)
                    .px(tk.r(0.5))
                    .center_y()
                    .justify_end()
                    .child(crate::ui::table::th_text(
                        tk,
                        t("connections:table.columns.composition"),
                    )),
            );
        }
        if tax_col {
            head = head.child(sort_head(
                app,
                tk,
                &t("connections:table.columns.taxFree"),
                SortKey::TaxFree,
                true,
                next(),
                (tk.r(0.5), tk.r(0.5)),
            ));
        }
        head = head.child(sort_head(
            app,
            tk,
            &t("connections:table.columns.balance"),
            SortKey::Balance,
            true,
            next(),
            (tk.r(0.5), tk.r(0.5)),
        ));
    }
    let bal_w = w[w.len() - 1];
    let scale = cx.env().scale;
    let virtualize =
        prepared.empty_msg_key.is_none() && prepared.display_rows.len() > VIRTUAL_THRESHOLD;
    let body = if let Some(msg_key) = prepared.empty_msg_key {
        let msg = t(msg_key);
        col()
            .w(table_w)
            .child(crate::ui::table::empty_text(tk, &msg))
    } else if virtualize {
        let p_keys = Rc::clone(prepared);
        let p_rows = Rc::clone(prepared);
        let theme = tk.clone();
        let col_w = w.clone();
        let row_count = prepared.display_rows.len();
        let version = prepared.version;
        col()
            .key("wallets-rows")
            .w(table_w)
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                row_count,
                tk.r(3.75),
                move |_: &App, idx| {
                    p_keys.display_rows[idx]
                        .key(&p_keys.conns, &p_keys.all_groups)
                        .into()
                },
                move |a: &App, idx| {
                    build_display_row(
                        a,
                        scale,
                        &theme,
                        &p_rows,
                        &p_rows.display_rows[idx],
                        &col_w,
                        lg,
                        table_w,
                        bal_w,
                        false,
                    )
                },
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.5, 0.25)
    } else {
        let mut body = col().key("wallets-rows").w(table_w);
        for row_spec in prepared.display_rows.iter() {
            body = body.child(build_display_row(
                app, scale, tk, prepared, row_spec, &w, lg, table_w, bal_w, true,
            ));
        }
        body
    };
    let table = col().w(table_w).child(head).child(body);
    // Keep a bounded scroll area for the taller stacked rows. Only the
    // smallest viewports still need to pan horizontally.
    let label = t("connections:filters.heading");
    let table = if virtualize && !overflow && !stacked {
        crate::nav::swipe_area(
            col()
                .key("wallets-table-scroll")
                .w_full()
                .min_w(0.0)
                .role("region")
                .label(label)
                .child(table),
        )
    } else if virtualize {
        let win_h = if app.shell.window_h > 0.0 {
            app.shell.window_h
        } else {
            900.0
        };
        crate::ui::table::region(
            col()
                .w_full()
                .min_w(0.0)
                .max_h((win_h - tk.r(10.0)).max(tk.r(24.0)))
                .scroll_xy()
                .child(table),
            "wallets-table-scroll",
            label,
            overflow,
            true,
        )
    } else {
        crate::ui::table::hscroll("wallets-table-scroll", label, table_w, table)
    };
    if app.shell.table_expanded {
        return col().key("wallets-table-wrap").w_full().child(table);
    }
    col()
        .key("wallets-table-wrap")
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(
            col()
                .w_full()
                .px(pad_x)
                .pt(tk.r(0.75))
                .pb(tk.r(if sm { 1.0 } else { 0.75 }))
                .child(table),
        )
}

#[allow(clippy::too_many_arguments)]
fn wallet_row_at(
    app: &App,
    scale: f32,
    tk: &Tk,
    c: &Conn,
    w: &[f32],
    lg: bool,
    tax_col: bool,
    has_tax_free: bool,
    total: f64,
    overlap: bool,
    member: Option<(&str, &groups::Member)>,
    links: &[&groups::Group],
    last: bool,
    set_key: bool,
) -> El {
    let hidden = app.prefs.hide_sensitive();
    let hide_shares = app.prefs.hide_shares();
    let backend = c.is_backend();
    // The coloured mark repeats the account's colour on its group's page.
    let account = if member.is_none() {
        super::account_groups::member(app, &c.id).map(|(_, account)| account)
    } else {
        None
    };
    let pct = if total > 0.0 {
        c.balance / total * 100.0
    } else {
        0.0
    };
    let mut meta: Vec<String> = Vec::new();
    if account.is_some()
        && let Some(d) = super::account_groups::details(app, &c.id)
    {
        meta.extend(d.index().map(|n| format!("#{n}")));
        meta.extend(d.policy());
    }
    // A backend's endpoint gets its own line, cut in the middle (host and port stay); the
    // rest of the metadata carries counts, which wrap rather than cut.
    let endpoint = c.endpoint.clone().filter(|_| backend);
    if backend {
        if c.is_default_backend {
            meta.push(t("connections:table.meta.defaultBackend"));
        }
        meta.push(t("connections:table.meta.firstPartyInfra"));
    }
    if let Some(a) = c.addresses {
        meta.push(tc("connections:table.meta.addresses", a as usize, &[]));
    }
    if let Some(ch) = c.channels {
        meta.push(tc("connections:table.meta.channels", ch as usize, &[]));
    }
    if let Some(g) = c.gap {
        meta.push(tr(
            "connections:table.meta.gapLimit",
            &[("gap", &g.to_string())],
        ));
    }
    if c.deprecated {
        meta.push(t("connections:table.meta.deprecated"));
    }
    let comp_title = if backend {
        t("connections:table.share.firstParty")
    } else if hidden {
        t("connections:table.share.hidden")
    } else if overlap {
        t("connections:table.balanceOverlap")
    } else if pct < 0.1 {
        tr(
            "connections:table.share.below",
            &[("percent", &decimal(0.1, 1))],
        )
    } else {
        tr(
            "connections:table.share.ofTotal",
            &[("percent", &decimal(pct, if pct < 10.0 { 1 } else { 0 }))],
        )
    };
    let mut i = 0;
    let mut next = || {
        let x = w[i];
        i += 1;
        x
    };
    // Names that differ only at the end ("Cold Storage", "Cold Storage 2024") stay told
    // apart: the cut keeps both ends.
    let name = revealed(c.label.clone(), Cut::Middle)
        .font(tk.tsm(500.0))
        .color(tk.fg)
        .group_color(tk.sky.text);
    // A wallet whose latest reported balance differs from the book is marked beside its name.
    let name = if crate::wallets::checks::differs(app, &c.id) {
        row()
            .min_w(0.0)
            .gap(tk.r(0.375))
            .center_y()
            .child(name.min_w(0.0))
            .child(crate::wallets::checks::mark(tk))
    } else {
        name
    };
    let mut name_col = col().min_w(0.0).shrink().grow(1.0).child(name);
    if let Some(e) = endpoint {
        name_col = name_col.child(
            revealed(e, Cut::Middle)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .mt(tk.r(0.25)),
        );
    }
    let category = super::conn::category_display(c.category_label());
    let stacked = w.len() == 2;
    if stacked {
        meta.insert(0, category.clone());
        if let Some((_, m)) = member {
            let extra = groups::additional_methods(m, &category);
            if !extra.is_empty() {
                meta.push(extra);
            }
        }
        if !backend {
            meta.push(tc(
                "transactions:workbench.meta.txCount",
                c.transaction_count.unwrap_or_default() as usize,
                &[],
            ));
        }
        if c.coverage.is_some() {
            name_col = name_col.child(coverage_cell(app, tk, c));
        }
        if tax_col && !backend {
            name_col = name_col.child(sensitive(
                format!(
                    "{} · {}",
                    t("connections:table.columns.taxFree"),
                    t(if has_tax_free {
                        "common:answer.yes"
                    } else {
                        "common:answer.no"
                    })
                ),
                tk.txs(400.),
                tk.muted_fg,
                hidden,
            ));
        }
    }
    if let Some((_, m)) = member {
        name_col = name_col.child(groups::member_line(tk, m, meta));
    } else if !meta.is_empty() {
        name_col = name_col.child(
            text(meta.join(" · "))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .mt(tk.r(0.125)),
        );
    }
    if !links.is_empty() {
        name_col = name_col.child(groups::paired_line(tk, &c.id, links));
    }
    let name_row = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(tk.r(if account.is_some() {
            0.5
        } else {
            groups::BADGE_GAP
        }))
        .center_y()
        .child(if let Some(acc) = account {
            let marker = if !hidden && (acc.stale || acc.balance_msat.is_none()) {
                ic(&I::CIRCLE_ALERT, tk.r(0.92), tk.warn.text)
            } else {
                crate::ui::dot(
                    tk.r(0.55),
                    super::account_groups::account_color(app, tk, &c.id),
                )
            };
            row().size(tk.r(1.95), tk.r(1.95)).center().child(marker)
        } else {
            asset_badge_at(app, scale, tk, c, None, false, member.map(|(_, m)| m))
        })
        .child(name_col);
    // `<td class="p-2 align-middle">`: the cell's own vertical-align beats the row's `align-top`.
    let cell = |w: f32, pl: f32, pr: f32| row().w(w).pl(pl).pr(pr).py(tk.r(0.5)).center_y();
    // A wallet two stores share shows under both: the store keeps its rows' keys apart.
    let key = match member {
        Some((group, _)) => format!("{group}-{}", c.id),
        None => c.id.clone(),
    };
    let mut r = row()
        .reveal_group()
        .w_full()
        .items_stretch()
        .hover(tk.muted.alpha(0.35))
        .role("button")
        .label(c.label.clone())
        .focusable(true);
    if set_key {
        r = r.key(format!("wallets-row-{key}"));
    }
    if !last {
        r = r
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout();
    }
    let id = c.id.clone();
    let store = member.map(|(key, _)| key.to_owned());
    r = r.on_press(move |a: &mut App| super::tree::open_row(a, &id, store.as_deref()));
    let id = c.id.clone();
    r = r.on_secondary_press(move |a: &mut App, p: rune::PointerPress, _: &mut Tx| {
        a.wallets.list.row_menu = Some(super::store_link::Menu {
            target: super::store_link::Target::Wallet(id.clone()),
            at: super::store_link::Anchor::Pointer(p.x, p.y),
        });
    });
    let lead = tk.r(if account.is_some() {
        2.25
    } else if member.is_some() {
        groups::MEMBER_INDENT
    } else {
        0.5
    });
    r = r.child(cell(next(), lead, tk.r(0.5)).child(name_row));
    if !stacked {
        // Kind: a muted label.
        // The tag gives way in a narrow Kind column ("Infrastructure" at 1100 pt): it cuts and
        // shows its whole label on hover.
        let mut kind = col()
            .min_w(0.0)
            .shrink()
            .gap(tk.r(0.125))
            .child(crate::ui::tag(tk, tk.muted_fg, None, &category));
        if let Some((_, m)) = member {
            let extra = groups::additional_methods(m, &category);
            if !extra.is_empty() {
                kind = kind.child(crate::ui::table::cell_text(
                    extra,
                    tk.txs(400.0),
                    tk.muted_fg,
                ));
            }
        }
        r = r.child(
            cell(next(), tk.r(0.5), tk.r(0.5))
                .key(format!("wallets-kind-{key}"))
                .child(kind),
        );
        r = r.child(
            cell(next(), tk.r(0.5), tk.r(0.5))
                .key(format!("wallets-count-{key}"))
                .justify_end()
                .child(if backend {
                    crate::ui::table::dash(tk)
                } else {
                    text(crate::format::count(
                        c.transaction_count.unwrap_or(0.0) as usize
                    ))
                    .font(tk.tsm(500.0).features("'tnum' 1"))
                    .color(tk.fg)
                }),
        );
        r = r.child(
            cell(next(), tk.r(0.5), tk.r(0.5))
                .key(format!("wallets-coverage-{key}"))
                .child(coverage_cell(app, tk, c)),
        );
        let comp_w = next();
        if lg {
            // A real source is an endpoint (cut in the middle); the fallback is a label (cut at
            // the end).
            let (source, how) = match c.sync_source.clone() {
                Some(s) => (s, Cut::Middle),
                None => (t("connections:table.backendEndpoint"), Cut::End),
            };
            let content = if backend {
                crate::ui::oneline::line(source.clone(), how)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
            } else {
                let inner = comp_w - 2.0 * tk.r(0.5);
                // Reserve the same length of track for every wallet. Never turn
                // an overlapping balance or an unavailable total into a share.
                let show_share = !hidden && !overlap && total > 0. && inner >= tk.r(7.);
                let track_w = if show_share { inner - tk.r(3.5) } else { inner };
                let mut bar = row()
                    .w(track_w)
                    .h(tk.r(0.5))
                    .radius(tk.r(0.25))
                    .fill(tk.muted)
                    .clip_rounded(tk.r(0.25));
                if !hide_shares {
                    bar = bar.child(
                        el().w(track_w * (pct.max(1.5) / 100.0).min(1.0) as f32)
                            .h_full()
                            .radius(tk.r(0.25))
                            .fill(if account.is_some() {
                                super::account_groups::account_color(app, tk, &c.id)
                            } else {
                                tk.primary
                            }),
                    );
                }
                if show_share && (0.0..=100.0).contains(&pct) {
                    let share = if pct > 0. && pct < 0.1 {
                        format!("<{}%", decimal(0.1, 1))
                    } else {
                        format!("{}%", decimal(pct, if pct < 10. { 1 } else { 0 }))
                    };
                    row()
                        .w(inner)
                        .center_y()
                        .justify_between()
                        .child(bar)
                        .child(
                            text(share)
                                .font(tk.txs(500.).features("'tnum' 1"))
                                .color(tk.fg)
                                .single_line()
                                .on_reveal(),
                        )
                } else {
                    bar
                }
            };
            // The cell is `align-top`; the 0.5 rem bar sits at the top of its line box. A
            // backend's hover shows its whole sync source above what the cell means.
            let tip = if backend {
                row().help(source).help_row(comp_title)
            } else {
                row().help(comp_title)
            };
            r = r.child(
                cell(comp_w, tk.r(0.5), tk.r(0.5))
                    .key(format!("wallets-share-{key}"))
                    .child(tip.shrink().child(content)),
            );
        }
        if tax_col {
            r = r.child(
                cell(next(), tk.r(0.5), tk.r(0.5))
                    .key(format!("wallets-tax-{key}"))
                    .justify_end()
                    .child(if backend {
                        text("—").font(tk.tsm(400.0)).color(tk.muted_fg)
                    } else {
                        sensitive(
                            t(if has_tax_free {
                                "common:answer.yes"
                            } else {
                                "common:answer.no"
                            }),
                            tk.tsm(500.0),
                            if has_tax_free { tk.fg } else { tk.muted_fg },
                            hidden,
                        )
                    }),
            );
        }
    }
    let (top, bottom) = balance_lines(app, c);
    let bal = if backend {
        col()
            .items_end()
            .child(
                text(top)
                    .font(tk.tsm(500.0).features("'tnum' 1"))
                    .color(tk.fg),
            )
            .child(
                text(bottom)
                    .font(tk.txs(400.0).features("'tnum' 1"))
                    .color(tk.muted_fg),
            )
    } else {
        currency_toggle(app, tk, format!("wallets-bal-{key}"), top, bottom, 500.)
    };
    r.child(cell(next(), tk.r(0.5), tk.r(0.5)).justify_end().child(bal))
        .child(row().center_y().child(super::store_link::more(
            app,
            tk,
            format!("wallets-more-{key}"),
            super::store_link::Target::Wallet(c.id.clone()),
            &c.label,
        )))
}

/// A store's summed balance, in the rows' two-line form (the user's currency on top).
fn group_balance(app: &App, tk: &Tk, key: &str, btc: f64) -> El {
    let (top, bottom) = amount_lines(app, btc);
    currency_toggle(
        app,
        tk,
        format!("wallets-group-bal-{key}"),
        top,
        bottom,
        600.,
    )
}

/// `ScreenSkeleton titleWidth="w-32" metricCount={3}`.
pub fn skeleton(tk: &Tk) -> El {
    let bar = |w: f32, h: f32| {
        row()
            .w(w)
            .h(h)
            .radius(tk.r(0.375))
            .fill(tk.muted.alpha(0.7))
    };
    let mut metrics = row().w_full().flex_wrap().gap(tk.card_gap());
    for _ in 0..3 {
        metrics = metrics.child(
            surface(tk)
                .grow(1.0)
                .padding(tk.r(1.0))
                .gap(tk.r(0.5))
                .child(bar(tk.r(5.0), tk.r(0.75)))
                .child(bar(tk.r(7.0), tk.r(1.5))),
        );
    }
    let mut list = surface(tk).w_full().padding(tk.r(1.0)).gap(tk.r(0.75));
    for _ in 0..8 {
        list = list.child(bar(0., tk.r(1.)).w_full().max_w(tk.r(40.)));
    }
    col()
        .w_full()
        .gap(tk.section_gap())
        .busy(true)
        .child(bar(tk.r(8.0), tk.r(1.5)))
        .child(metrics)
        .child(list)
}

/// A chosen period (`?period=`) reads its own coverage (a local read; today's rides with the
/// overview), again after each book refresh cycle.
pub fn poll(app: &mut App, _tx: &mut Tx) -> bool {
    let listing = app.route.path() == "/connections" && super::account_groups::route(app).is_none();
    if app.locked || (!listing && !super::tree::visible(app)) {
        return false;
    }
    let mut sent = false;
    sent |= poll_groups(app);
    if !listing {
        return sent;
    }
    let list = &mut app.wallets.list;
    if list.last_query != list.query.text {
        list.last_query.clone_from(&list.query.text);
        if !list.last_query.trim().is_empty() {
            list.collapsed.clear();
        }
        sent = true;
    }
    let Some(period) = search(app).period else {
        return sent;
    };
    let st = &app.wallets.list;
    let same = st
        .period_coverage
        .as_ref()
        .is_some_and(|(p, _)| *p == period);
    if same && st.period_generation == app.book_generation {
        return sent;
    }
    let keep = match st.period_coverage.as_ref() {
        Some((_, PeriodCoverage::Ready(report) | PeriodCoverage::Loading(Some(report))))
            if same =>
        {
            Some(report.clone())
        }
        _ => None,
    };
    *app.wallets.list.period_coverage_mut() = Some((period.clone(), PeriodCoverage::Loading(keep)));
    app.wallets.list.period_generation = app.book_generation;
    app.send(
        "ui.sources.coverage",
        serde_json::json!({"period_end": period}),
        "wallets.list.coverage",
    );
    true
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if tag == "wallets.list.groups" {
        let current = (app.wallets.list.groups_ticket.as_ref()).is_some_and(|t| t.answers(app));
        if !current {
            return;
        }
        app.wallets.list.groups_ticket = None;
        // The list keeps its previous groups on failure. Navigation falls back to actual connections.
        app.wallets.list.groups_failed = r.error.is_some();
        if r.error.is_none() {
            let list = &mut app.wallets.list;
            let groups = groups::parse(&r.data);
            if groups::backend_count(&r.data) < 2
                || !groups.iter().any(|g| g.backend == list.server)
            {
                list.server.clear();
            }
            if groups.is_empty() {
                list.group_by_store = false;
            }
            *list.groups_mut() = Some(r.data.clone());
        }
        return;
    }
    if tag != "wallets.list.coverage" {
        return;
    }
    let period = r.data["period_end"].as_str().map(str::to_owned);
    let shown = coverage::report_shown(app, &r.data);
    if let Some((p, state)) = app.wallets.list.period_coverage.as_mut()
        && (r.error.is_some() || period.as_deref().is_none_or(|x| x == p))
    {
        *state = match r.error {
            Some(_) => PeriodCoverage::Failed,
            None => PeriodCoverage::Ready(shown),
        };
        app.wallets.list.cache.get_mut().entry = None;
    }
}

/// Escape closes the Filters menu (the submenu first, as Radix does).
pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if app.route.path() != "/connections" || super::account_groups::route(app).is_some() {
        return false;
    }
    if matches!(ev.key, Key::Escape) {
        if bulk::escape(app) {
            return true;
        }
        if app.wallets.list.row_menu.take().is_some() {
            return true;
        }
        if app.wallets.list.attach.is_some() {
            super::store_link::close_form(app);
            return true;
        }
        if app.wallets.list.store_dialog.is_some() {
            super::store_methods::close(app);
            return true;
        }
        match app.wallets.list.popup {
            Some(Popup::FiltersSub(_)) => {
                app.wallets.list.popup = Some(Popup::Filters);
                return true;
            }
            Some(Popup::Filters | Popup::Sort) => {
                app.wallets.list.popup = None;
                return true;
            }
            None => {}
        }
        if !app.shell.table_expanded && !app.wallets.list.query.text.is_empty() {
            app.wallets.list.query = Default::default();
            return true;
        }
    }
    false
}

pub(super) fn poll_groups(app: &mut App) -> bool {
    if app.wallets.list.groups_generation == Some(app.book_generation) {
        return false;
    }
    app.wallets.list.groups_generation = Some(app.book_generation);
    let ticket = app.send_ticket("ui.sources.groups", Value::Null, "wallets.list.groups");
    app.wallets.list.groups_ticket = Some(ticket);
    true
}

pub fn prime(_app: &mut App) {}

/// SYNTHETIC: one source failed and one still syncing (the snapshot read, never the book), so
/// the stat row shows its signal-only tiles.
fn scene_attention(a: &mut App) {
    if let Some(r) = a.reads.get_mut("ui.overview.snapshot") {
        for (i, c) in r.data["connections"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            match i {
                1 => c["status"] = "error".into(),
                2 => c["status"] = "syncing".into(),
                _ => {}
            }
        }
    }
    super::scene_route(a, "/connections");
}

/// SYNTHETIC: many BTCPay stores on two servers (the read and the snapshot rows are made up, the
/// book is untouched): every rail, a wallet two stores share, invoice-only methods, a store
/// setup could not name, one folded store, and wallets no store pays into.
fn scene_stores(a: &mut App) {
    a.wallets.list.group_by_store = true;
    super::scene_route(a, "/connections");
    super::common::settle(a);
    let kind = "ui.overview.snapshot";
    if !a.reads.contains_key(kind) {
        a.reads
            .insert(kind.into(), crate::scene_reply(serde_json::json!({}), None));
    }
    let snap = a.reads.get_mut(kind).unwrap();
    let template = snap.data["connections"]
        .as_array()
        .and_then(|c| c.first())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let conn = |id: &str, label: &str, kind: &str, chain: &str, btc: f64, txs: u32| {
        let mut c = template.clone();
        c["id"] = id.into();
        c["label"] = label.into();
        c["kind"] = kind.into();
        c["chain"] = chain.into();
        c["balance"] = btc.into();
        c["transactionCount"] = txs.into();
        c["status"] = "synced".into();
        for k in [
            "asset",
            "paymentMethodId",
            "sourceFormat",
            "syncMode",
            "syncSource",
            "addresses",
            "gap",
            "coverage",
        ] {
            c[k] = Value::Null;
        }
        c
    };
    snap.data["connections"] = serde_json::json!([
        conn("ms", "Cafe multisig", "descriptor", "bitcoin", 1.284, 312),
        conn("lnd", "Cafe LND node", "lnd", "bitcoin", 0.0412, 1840),
        conn("liq", "Cafe Liquid", "custom", "liquid", 0.0675, 96),
        conn("ark", "Webshop Bark", "custom", "bitcoin", 0.0158, 233),
        conn(
            "ln-web",
            "Webshop Lightning",
            "custom",
            "bitcoin",
            0.0094,
            410
        ),
        conn(
            "ln-ev",
            "Tickets Lightning",
            "custom",
            "bitcoin",
            0.0221,
            1288
        ),
        conn("don", "Donations wallet", "custom", "bitcoin", 0.0315, 57),
        conn("cold", "Cold storage", "descriptor", "bitcoin", 2.5, 14),
        conn("krk", "Kraken", "kraken", "bitcoin", 0.12, 88),
    ]);
    snap.data["balanceSummary"]["totalBtc"] = 4.0915.into();
    snap.data["balanceSummary"]["duplicateOutpointAdjustmentBtc"] = 0.0.into();
    let m = |id: &str, s: &str| serde_json::json!({"id": id, "settlement": s});
    let w = |id: &str, role: &str, methods: Value, stores: u32| serde_json::json!({"wallet_id": id, "role": role, "payment_methods": methods, "store_count": stores});
    a.reads.insert(
        "ui.backends.settings.list".into(),
        crate::scene_reply(
            serde_json::json!({"backends":[
                {"kind":"btcpay","name":"shop-btcpay","url":"https://pay.roastery.example"},
                {"kind":"btcpay","name":"events-btcpay","url":"https://tickets.events.example"}
            ]}),
            None,
        ),
    );
    *a.wallets.list.groups_mut() = Some(serde_json::json!({
        "summary": {"groups": 4, "backends": 2, "wallets": 7},
        "groups": [
            {"key": "btcpay:shop:cafe", "backend": "shop-btcpay", "store_id": "cafe", "label": "Café Wien",
             "record_sync":{"last_success_at":"2026-12-10T12:23:00Z","failed":false,"invoices_seen":310,"payouts_seen":14},
             "wallets": [
                 w("ms", "mapped", serde_json::json!([m("BTC-CHAIN", "btc_onchain")]), 2),
                 w("liq", "wallet_source", serde_json::json!([m("LBTC-CHAIN", "liquid_onchain")]), 1),
                 w("lnd", "mapped", serde_json::json!([m("BTC-LN", "lightning"), m("BTC-LNURL", "lnurl")]), 1)],
             "records_only": [m("BTC-BOLTZ", "plugin")]},
            {"key": "btcpay:events:tix", "backend": "events-btcpay", "store_id": "tix", "label": "Event tickets",
             "wallets": [w("ln-ev", "payment_ledger", serde_json::json!([m("BTC-LN", "lightning"), m("BTC-LNURL", "lnurl")]), 1)],
             "records_only": []},
            {"key": "btcpay:shop:web", "backend": "shop-btcpay", "store_id": "web", "label": "Webshop",
             "wallets": [
                 w("ms", "mapped", serde_json::json!([m("BTC-CHAIN", "btc_onchain")]), 2),
                 w("ln-web", "payment_ledger", serde_json::json!([m("BTC-LN", "lightning")]), 1),
                 w("ark", "wallet_source", serde_json::json!([m("BTC-ARK", "bark")]), 1)],
             "records_only": []},
            {"key": "btcpay:shop:7wKQ8Dhnyq", "backend": "shop-btcpay", "store_id": "7wKQ8DhnyqvfPHdY", "label": null,
             "wallets": [w("don", "wallet_source", serde_json::json!([m("BTC-CHAIN", "btc_onchain")]), 1)],
             "records_only": []}
        ]
    }));
    // The synthetic snapshot supersedes the read started when the list opened.
    a.wallets.list.groups_ticket = None;
    a.wallets.list.groups_failed = false;
    a.wallets.list.groups_generation = Some(a.book_generation);
    a.wallets.list.collapsed.insert("btcpay:events:tix".into());
}

/// How the synthetic store's Lightning reaches the books.
#[derive(Clone, Copy, PartialEq)]
enum StoreLn {
    /// A BTCPay payment ledger books it.
    Ledger,
    /// The user's node is outside the store; the store keeps Lightning as invoice records.
    Unlinked,
    /// The user's node is linked to the store.
    Linked,
}

/// SYNTHETIC: one BTCPay store paying into an on-chain multisig and, over Lightning, a payment
/// ledger, the user's own node outside the store, or that node linked to it. The read and the
/// snapshot rows are made up; the book is untouched.
fn scene_store_lightning(a: &mut App, mode: StoreLn) {
    a.wallets.list.group_by_store = true;
    let linked = mode != StoreLn::Ledger;
    super::scene_route(a, "/connections");
    super::common::settle(a);
    let Some(snap) = a.reads.get_mut("ui.overview.snapshot") else {
        return;
    };
    let template = snap.data["connections"]
        .as_array()
        .and_then(|c| c.first())
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let conn = |id: &str, label: &str, kind: &str, btc: f64, txs: u32| {
        let mut c = template.clone();
        c["id"] = id.into();
        c["label"] = label.into();
        c["kind"] = kind.into();
        c["chain"] = "bitcoin".into();
        c["balance"] = btc.into();
        c["transactionCount"] = txs.into();
        c["status"] = "synced".into();
        for k in [
            "asset",
            "paymentMethodId",
            "sourceFormat",
            "syncMode",
            "syncSource",
            "addresses",
            "gap",
            "coverage",
        ] {
            c[k] = Value::Null;
        }
        c
    };
    let mut ln = if linked {
        conn("ln", "Zitadelle LND", "lnd", 0.0213, 486)
    } else {
        conn("ln", "Zitadelle Lightning", "custom", 0.0213, 486)
    };
    if !linked {
        ln["syncSource"] = "btcpay".into();
        ln["paymentMethodId"] = "BTC-LN".into();
    }
    snap.data["connections"] = serde_json::json!([
        conn("ms", "Onchain-Multi", "descriptor", 0.4120, 58),
        ln,
        conn("cold", "Cold storage", "descriptor", 2.5, 14),
    ]);
    snap.data["balanceSummary"]["totalBtc"] = 2.9333.into();
    snap.data["balanceSummary"]["duplicateOutpointAdjustmentBtc"] = 0.0.into();
    let m = |id: &str, s: &str| serde_json::json!({"id": id, "settlement": s});
    let ln_methods = serde_json::json!([m("BTC-LN", "lightning"), m("BTC-LNURL", "lnurl")]);
    let mut wallets = vec![
        serde_json::json!({"wallet_id": "ms", "role": "mapped", "payment_methods": [m("BTC-CHAIN", "btc_onchain")], "store_count": 1}),
    ];
    let mut records_only = serde_json::json!([]);
    match mode {
        StoreLn::Ledger => wallets.push(serde_json::json!({"wallet_id": "ln", "role": "payment_ledger", "payment_methods": ln_methods, "store_count": 1})),
        StoreLn::Linked => wallets.push(serde_json::json!({"wallet_id": "ln", "role": "mapped", "payment_methods": ln_methods, "store_count": 1})),
        StoreLn::Unlinked => records_only = ln_methods,
    }
    *a.wallets.list.groups_mut() = Some(serde_json::json!({
        "summary": {"groups": 1, "backends": 1, "wallets": wallets.len()},
        "groups": [
            {"key": "btcpay:zit:AcFRxUTS", "backend": "zitadelle", "store_id": "AcFRxUTSq3vXbE", "label": "Zitadelle",
             "wallets": wallets,
             "records_only": records_only}
        ]
    }));
    a.wallets.list.groups_ticket = None;
    a.wallets.list.groups_failed = false;
    a.wallets.list.groups_generation = Some(a.book_generation);
}

pub const SCENES: &[crate::app::Scene] = &[
    #[cfg(feature = "tooling")]
    ("wallets-setup-bitbox", |a| {
        super::pro::scene_hardware(a, super::usb::Device::BitBox, false)
    }),
    #[cfg(feature = "tooling")]
    ("wallets-setup-bitbox-review", |a| {
        super::pro::scene_hardware(a, super::usb::Device::BitBox, true)
    }),
    #[cfg(feature = "tooling")]
    ("wallets-setup-trezor", |a| {
        super::pro::scene_hardware(a, super::usb::Device::Trezor, false)
    }),
    #[cfg(feature = "tooling")]
    ("wallets-setup-trezor-review", |a| {
        super::pro::scene_hardware(a, super::usb::Device::Trezor, true)
    }),
    ("wallets-pro-connect", super::pro::scene_connect),
    ("wallets-pro-device", super::pro::scene_device),
    ("wallets-pro-airgap", super::pro::scene_air),
    ("wallets-pro", super::pro::scene),
    ("wallets-pro-keys", super::pro::scene_keys),
    ("wallets-setup-review", super::pro::scene_review),
    ("wallets-pro-usb", super::pro::scene_usb),
    #[cfg(feature = "tooling")]
    ("wallets-pro-found", super::pro::scene_found),
    #[cfg(feature = "tooling")]
    ("wallets-pro-wait", super::pro::scene_wait),
    #[cfg(feature = "tooling")]
    ("wallets-pro-binds", super::pro::scene_binds),
    #[cfg(feature = "tooling")]
    ("wallets-pro-menu", super::pro::scene_menu),
    ("wallets-list-stores", scene_stores),
    ("wallets-list-paired", |a| {
        scene_stores(a);
        a.wallets.list.group_by_store = false;
    }),
    ("wallets-list-store-filters", |a| {
        scene_stores(a);
        a.wallets.list.group_by_store = false;
        a.wallets.list.popup = Some(Popup::FiltersSub("server"));
    }),
    ("wallets-list-records", |a| {
        scene_stores(a);
        super::store_methods::open(
            a,
            super::store_methods::Kind::Methods,
            "btcpay:shop:cafe".into(),
        );
    }),
    ("wallets-list-store-ledger", |a| {
        scene_store_lightning(a, StoreLn::Ledger)
    }),
    ("wallets-list-store-unlinked", |a| {
        scene_store_lightning(a, StoreLn::Unlinked)
    }),
    ("wallets-list-store-linked", |a| {
        scene_store_lightning(a, StoreLn::Linked)
    }),
    // The right-click menus and "Add to store…" on the unlinked store.
    ("wallets-list-store-row-menu", |a| {
        scene_store_lightning(a, StoreLn::Unlinked);
        a.wallets.list.row_menu = Some(super::store_link::Menu {
            target: super::store_link::Target::Wallet("ln".into()),
            at: super::store_link::Anchor::Pointer(520.0, 600.0),
        });
    }),
    ("wallets-list-store-row-menu-wallet", |a| {
        scene_store_lightning(a, StoreLn::Unlinked);
        a.wallets.list.row_menu = Some(super::store_link::Menu {
            target: super::store_link::Target::Wallet("ms".into()),
            at: super::store_link::Anchor::Pointer(520.0, 335.0),
        });
    }),
    ("wallets-list-store-header-menu", |a| {
        scene_store_lightning(a, StoreLn::Unlinked);
        a.wallets.list.row_menu = Some(super::store_link::Menu {
            target: super::store_link::Target::Store("btcpay:zit:AcFRxUTS".into()),
            at: super::store_link::Anchor::Pointer(520.0, 420.0),
        });
    }),
    ("wallets-list-store-add-dialog", |a| {
        scene_store_lightning(a, StoreLn::Unlinked);
        super::store_link::open(a, Some("ln".into()), None);
    }),
    ("wallets-list-store-add-dialog-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_store_lightning(a, StoreLn::Unlinked);
        super::store_link::open(a, Some("ln".into()), None);
    }),
    ("wallets-list-store-methods", |a| {
        scene_store_lightning(a, StoreLn::Ledger);
        super::store_methods::open(
            a,
            super::store_methods::Kind::Methods,
            "btcpay:zit:AcFRxUTS".into(),
        );
    }),
    ("wallets-list-store-methods-linked", |a| {
        scene_store_lightning(a, StoreLn::Linked);
        super::store_methods::open(
            a,
            super::store_methods::Kind::Methods,
            "btcpay:zit:AcFRxUTS".into(),
        );
    }),
    ("wallets-list-store-methods-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_store_lightning(a, StoreLn::Unlinked);
        super::store_methods::open(
            a,
            super::store_methods::Kind::Methods,
            "btcpay:zit:AcFRxUTS".into(),
        );
    }),
    ("wallets-list-store-remove", |a| {
        scene_store_lightning(a, StoreLn::Ledger);
        super::store_methods::open(
            a,
            super::store_methods::Kind::Remove,
            "btcpay:zit:AcFRxUTS".into(),
        );
    }),
    ("wallets-list-store-add-wallet-dialog", |a| {
        scene_store_lightning(a, StoreLn::Unlinked);
        super::store_link::open(a, None, Some("btcpay:zit:AcFRxUTS".into()));
    }),
    ("wallets-list-stores-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_stores(a);
    }),
    ("wallets-list-stores-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        scene_stores(a);
    }),
    ("wallets-list", |a| super::scene_route(a, "/connections")),
    ("wallets-list-attention", scene_attention),
    // The needs-action filter for a period (the `sources.behind` row's target).
    ("wallets-list-needs-action", |a| {
        super::scene_route(a, "/connections?coverage=needs_action&period=2025-12-31")
    }),
    ("wallets-list-attention-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        scene_attention(a);
    }),
    ("wallets-list-hide-all", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAll;
        super::scene_route(a, "/connections");
    }),
    ("wallets-list-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        super::scene_route(a, "/connections");
    }),
    ("wallets-list-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        super::scene_route(a, "/connections");
    }),
    ("wallets-list-fiat", |a| {
        a.prefs.currency = Currency::Fiat;
        super::scene_route(a, "/connections");
    }),
    ("wallets-list-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        super::scene_route(a, "/connections");
    }),
    ("wallets-list-filters", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.popup = Some(Popup::Filters);
    }),
    ("wallets-list-filters-status", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.popup = Some(Popup::FiltersSub("status"));
    }),
    ("wallets-list-filters-kind", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.popup = Some(Popup::FiltersSub("kind"));
    }),
    ("wallets-list-filtered", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.kind = Some("Liquid".into());
    }),
    ("wallets-list-empty-filter", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.status = Some("error");
    }),
    // Worst-case names, backend URLs and file names (`super::scene_long_values`): every
    // one cuts inside its column instead of running into the next.
    ("wallets-list-long", |a| {
        super::scene_route(a, "/connections");
        super::scene_long_values(a);
        scene_long_backend(a);
    }),
    ("wallets-list-long-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        super::scene_route(a, "/connections");
        super::scene_long_values(a);
        scene_long_backend(a);
    }),
    // A 10,000 BTC balance in either currency must keep the entire amount visible.
    ("wallets-list-long-balance", |a| {
        super::scene_route(a, "/connections");
        super::scene_large_balance(a, None);
    }),
    ("wallets-list-long-balance-fiat-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        a.prefs.currency = crate::app::Currency::Fiat;
        super::scene_route(a, "/connections");
        super::scene_large_balance(a, None);
    }),
    ("wallets-list-sorted", |a| {
        super::scene_route(a, "/connections");
        a.wallets.list.sort = Some((SortKey::Balance, false));
    }),
];

/// Whether `scene` is one of the long-value list scenes, which only mean something on the
/// wallets list itself (`super::scene_page`).
#[cfg(test)]
pub fn scene_is_long(scene: &str) -> bool {
    scene.starts_with("wallets-list-long")
}

/// Adds a backend row with a long endpoint and sync source to the loaded snapshot (scene
/// helper): the render book has no backend rows, and their endpoint line and sync-source cell
/// are where a long URL runs out of its column.
fn scene_long_backend(app: &mut App) {
    let Some(rows) = app
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data.get_mut("connections"))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    rows.push(serde_json::json!({
        "id": "scene-long-backend",
        "label": "Home node — Fulcrum on the basement server behind the office VPN",
        "kind": "backend",
        "role": "backend",
        "backendKind": "electrum",
        "isDefaultBackend": true,
        "balance": 0.0,
        "syncSource": "ssl://fulcrum.a-very-long-self-hosted-hostname.home.example.internal:50002",
        "endpoint": "ssl://electrum.a-very-long-self-hosted-hostname.home.example.internal:50002",
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set_rows(app: &mut App, rows: Value) {
        app.reads.insert(
            "ui.overview.snapshot".into(),
            crate::scene_reply(serde_json::json!({"connections": rows}), None),
        );
    }

    fn conn(label: &str, kind: &str, chain: &str) -> Conn {
        Conn {
            label: label.into(),
            kind: kind.into(),
            chain: Some(chain.into()),
            id: label.into(),
            ..Default::default()
        }
    }

    #[test]
    fn local_search_includes_the_group_but_keeps_real_wallets_for_totals() {
        let mut a = crate::app::tests::quiet_app();
        super::super::account_groups::grouped_book(&mut a);
        let all = prepare_list(&a);
        assert_eq!(all.wallet_count, 2);
        assert_eq!(all.shown_indices.len(), 3);
        a.wallets.list.collapsed.insert("account:g".into());
        let folded = prepare_list(&a);
        assert_eq!(folded.display_rows.len(), 2);
        assert_eq!(all.shown_indices, folded.shown_indices);
        a.wallets.list.collapsed.clear();
        a.wallets.list.query = rune::TextEdit::new("family savings");
        let filtered = prepare_list(&a);
        assert_eq!(filtered.shown_indices.len(), 1);
        assert_eq!(filtered.conns[filtered.shown_indices[0]].id, "b");
        assert!(matches!(
            filtered.display_rows.first(),
            Some(DisplayRow::Accounts { shown: 1, .. })
        ));
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(prepare_list(&a).display_rows.is_empty());
    }

    #[test]
    fn archived_wallets_with_balance_or_errors_are_visible_and_search_finds_empty_ones() {
        let mut a = crate::app::tests::quiet_app();
        let mut empty = conn("Old savings", "descriptor", "bitcoin");
        empty.deprecated = true;
        let mut funded = conn("Vault", "descriptor", "bitcoin");
        funded.deprecated = true;
        funded.balance = 0.01;
        let failed = Conn {
            status: "error".into(),
            ..empty.clone()
        };
        assert!(!in_archive(&failed));
        assert!(in_archive(&empty));
        assert!(!in_archive(&funded));
        for (reason, hidden) in [
            ("attestation_leaves_gap", false),
            ("synced_before_period_end", true),
            ("file_ends_before_period_end", true),
        ] {
            let c = Conn {
                coverage: Some(
                    serde_json::json!({"needs_action":true,"freshness_state":"behind","reason":reason}),
                ),
                ..empty.clone()
            };
            assert_eq!(in_archive(&c), hidden);
        }
        set_rows(
            &mut a,
            serde_json::json!([
                {"id":"old","label":"Old savings","kind":"descriptor","deprecated":true},
                {"id":"vault","label":"Vault","kind":"descriptor","deprecated":true,"balance":0.01},
                {"id":"daily","label":"Daily","kind":"address"}
            ]),
        );
        a.wallets.list.archived_only = true;
        assert_eq!(prepare_list(&a).shown_indices.len(), 2);
        a.wallets.list.archived_only = false;
        a.wallets.list.query = rune::TextEdit::new("OLD");
        let list = prepare_list(&a);
        assert_eq!(list.shown_indices.len(), 1);
        assert_eq!(list.conns[list.shown_indices[0]].id, "old");
    }

    #[test]
    fn records_only_search_combines_terms_within_one_store() {
        let mut app = crate::app::tests::quiet_app();
        set_rows(&mut app, serde_json::json!([]));
        *app.wallets.list.groups_mut() = Some(serde_json::json!({"groups":[
            {"key":"shop","store_id":"merchant-42","label":"Online","records_only":[
                {"id":"BTC-LN","settlement":"lightning"}
            ]},
            {"key":"cafe","store_id":"cafe","records_only":[{"id":"Voucher"}]}
        ]}));
        for grouped in [false, true] {
            app.wallets.list.group_by_store = grouped;
            app.wallets.list.query = rune::TextEdit::new("merchant-42 LIGHTNING");
            let list = prepare_list(&app);
            assert!(list.empty_msg_key.is_none());
            assert!(matches!(
                list.display_rows.as_slice(),
                [
                    DisplayRow::GroupHeader { group_idx: 0, .. },
                    DisplayRow::RecordsLine { group_idx: 0 },
                ]
            ));
            app.wallets.list.query = rune::TextEdit::new("merchant-42 voucher");
            assert!(prepare_list(&app).display_rows.is_empty());
        }
    }

    #[test]
    fn store_method_terms_find_only_the_matching_link_of_a_shared_wallet() {
        let mut app = crate::app::tests::quiet_app();
        set_rows(
            &mut app,
            serde_json::json!([{"id":"cold","label":"Cold","kind":"address"}]),
        );
        *app.wallets.list.groups_mut() = Some(serde_json::json!({"groups":[
            {"key":"shop","store_id":"merchant-42","label":"Online","wallets":[{"wallet_id":"cold"}],
             "records_only":[{"id":"BTC-LN","settlement":"lightning"}]},
            {"key":"cafe","label":"Cafe","wallets":[{"wallet_id":"cold"}],
             "records_only":[{"id":"Voucher"}]}
        ]}));
        for grouped in [false, true] {
            app.wallets.list.group_by_store = grouped;
            app.wallets.list.query = rune::TextEdit::new("LIGHTNING merchant-42");
            let list = prepare_list(&app);
            assert_eq!(list.shown_indices.len(), 1);
            if grouped {
                assert!(matches!(
                    list.display_rows.as_slice(),
                    [
                        DisplayRow::GroupHeader { group_idx: 0, .. },
                        DisplayRow::Wallet {
                            member: Some((0, _)),
                            ..
                        },
                        DisplayRow::RecordsLine { group_idx: 0 },
                    ]
                ));
            } else {
                assert!(matches!(list.display_rows.as_slice(),
                    [DisplayRow::Wallet { links, .. }] if links == &[0]));
            }
            app.wallets.list.query = rune::TextEdit::new("cold merchant-42 lightning");
            assert_eq!(prepare_list(&app).shown_indices.len(), 1);
            app.wallets.list.query = rune::TextEdit::new("merchant-42 voucher");
            assert!(prepare_list(&app).display_rows.is_empty());
        }
    }

    #[test]
    fn store_and_wallet_terms_select_only_the_matching_membership() {
        for grouped in [true, false] {
            let mut app = crate::app::tests::quiet_app();
            app.locked = false;
            app.onboarding.identity = Some(Default::default());
            app.route = crate::app::Route("/connections".into());
            set_rows(
                &mut app,
                serde_json::json!([
                    {"id":"cold","label":"Cold","kind":"address"},
                    {"id":"other","label":"Other","kind":"descriptor"}
                ]),
            );
            app.reads.insert(
                "ui.backends.settings.list".into(),
                crate::scene_reply(serde_json::json!({"backends":[
                    {"kind":"btcpay","name":"west","url":"https://shop.example.test/private-path"}
                ]}), None),
            );
            let st = &mut app.wallets.list;
            st.group_by_store = grouped;
            *st.groups_mut() = Some(serde_json::json!({"groups":[
                {"key":"cafe","backend":"east","label":"Cafe","wallets":[{"wallet_id":"cold"}]},
                {"key":"shop","backend":"west","label":"Online","store_id":"merchant-42","wallets":[
                    {"wallet_id":"cold"},{"wallet_id":"other"}
                ]}
            ]}));
            for query in ["merchant-42 cafe", "private-path cold"] {
                app.wallets.list.query = rune::TextEdit::new(query);
                assert!(prepare_list(&app).shown_indices.is_empty(), "{query}");
            }
            for query in [
                "ONLINE address",
                "merchant-42 address",
                "shop.example.test cold",
            ] {
                app.wallets.list.query = rune::TextEdit::new(query);
                app.wallets.list.server = "east".into();
                assert!(prepare_list(&app).shown_indices.is_empty());
                app.wallets.list.server.clear();
                let list = prepare_list(&app);
                assert_eq!(list.shown_indices.len(), 1, "{query}");
                let row = list.display_rows.last().unwrap();
                if grouped {
                    assert_eq!(list.display_rows.len(), 2);
                    assert_eq!(
                        row.key(&list.conns, &list.all_groups),
                        "wallets-row-shop-cold"
                    );
                    app.wallets.list.collapsed.insert("shop".into());
                    open_first_result(&mut app, &mut Tx::default());
                    assert_eq!(app.route.path(), "/connections");
                    app.wallets.list.collapsed.clear();
                } else {
                    let DisplayRow::Wallet { links, .. } = row else {
                        panic!("expected a wallet row");
                    };
                    assert_eq!(links.as_slice(), &[1]);
                }
            }
            open_first_result(&mut app, &mut Tx::default());
            assert_eq!(app.route.path(), "/connections/cold");
        }
    }

    #[test]
    fn store_search_respects_shared_rows_and_server_scope() {
        let mut app = crate::app::tests::quiet_app();
        set_rows(
            &mut app,
            serde_json::json!([{"id":"Shared","label":"Shared","kind":"address"}]),
        );
        let st = &mut app.wallets.list;
        st.group_by_store = true;
        *st.groups_mut() = Some(serde_json::json!({"groups":[
            {"key":"shop","backend":"west","label":"Online","wallets":[{"wallet_id":"Shared"}]},
            {"key":"cafe","backend":"east","label":"Cafe","wallets":[{"wallet_id":"Shared"}]}
        ]}));
        st.query = rune::TextEdit::new("ONLINE");
        let list = prepare_list(&app);
        let group_keys = |list: &PreparedList| {
            list.display_rows
                .iter()
                .filter_map(|row| match row {
                    DisplayRow::GroupHeader { group_idx, .. } => {
                        Some(list.all_groups[*group_idx].key.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(group_keys(&list), ["shop"]);
        assert_eq!(list.shown_indices.len(), 1);
        app.wallets.list.server = "east".into();
        assert!(prepare_list(&app).shown_indices.is_empty());
        app.wallets.list.query = rune::TextEdit::new("shared");
        app.wallets.list.server.clear();
        let list = prepare_list(&app);
        assert_eq!(list.shown_indices.len(), 1);
        assert_eq!(group_keys(&list), ["shop", "cafe"]);
    }
    /// A balance wider than its column's share widens the Balance column, whichever currency
    /// is on top, so it never runs into Composition (R3-SPEC-01).
    #[test]
    fn a_large_balance_widens_its_column() {
        // Keep both width measurements on the same fonts while other tests start windows.
        let _fonts = rune::text::with_fonts(crate::FONTS, (crate::sans_stack(), crate::MONO));
        let tk = Tk::new(false, 1.0);
        let mut app = crate::app::tests::quiet_app();
        app.overview = crate::app::Load::Ready(
            crate::model::Snapshot::parse(&serde_json::json!({
                "priceEur": 80_000.0,
                "marketRate": {"fiatCurrency": "EUR", "rate": 80_000.0},
                "fiat": {"fiatCurrency": "EUR"},
            }))
            .unwrap(),
        );
        set_rows(
            &mut app,
            serde_json::json!([
                {"id":"rich","balance":10_000.123_456_78},
                {"id":"small","balance":0.01}
            ]),
        );
        let list = prepare_list(&app);
        let measure = |s: &str, style| rune::text::measure(s, &[], style, None).0;
        for currency in [Currency::Btc, Currency::Fiat] {
            app.prefs.currency = currency;
            let (top, bottom) = balance_lines(&app, &list.conns[0]);
            let btc = if currency == Currency::Btc {
                &top
            } else {
                &bottom
            };
            assert_eq!(btc, "₿ 10000.12345678");
            let need = measure(&top, tk.tsm(500.0).features("'tnum' 1"))
                .max(measure(&bottom, tk.txs(400.0).features("'tnum' 1")));
            let balance_w = list.balance_width(&app, &tk);
            assert_eq!(
                balance_w, need,
                "{currency:?}: the widest row sizes the column"
            );
            for (tax, lg) in [(false, true), (true, true), (false, false)] {
                let w = columns(&tk, 1080.0, tax, lg, balance_w);
                let content = w[w.len() - 1] - 2.0 * tk.r(0.5);
                assert!(
                    content >= need,
                    "{currency:?} (tax {tax}, lg {lg}): {content} pt for a {need} pt balance"
                );
                // Every column keeps its width: the table is as wide as their sum.
                let table_w = fitted_width(1080.0, &w);
                assert!(table_w >= w.iter().sum::<f32>());
            }
        }
    }

    /// Balances are valued in the book's currency at its market rate, not in euros.
    #[test]
    fn balances_value_in_the_book_currency() {
        let mut app = crate::app::tests::quiet_app();
        app.overview = crate::app::Load::Ready(
            crate::model::Snapshot::parse(&serde_json::json!({
                "priceEur": 80_000.0,
                "marketRate": {"fiatCurrency": "USD", "rate": 100_000.0},
                "fiat": {"fiatCurrency": "USD"},
            }))
            .unwrap(),
        );
        assert_eq!(fiat_value(&app, 0.5), "$50,000.00");
    }

    /// Codex 4660314511: a chosen period's coverage that fails to read is a
    /// failure with a retry, never today's coverage standing in for the period.
    #[test]
    fn a_failed_period_read_never_falls_back_to_today() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/connections?period=2025-12-31".into());
        let today = serde_json::json!({"wallet_id": "w", "freshness_state": "behind"});
        set_rows(&mut app, serde_json::json!([{"id":"w","coverage":today}]));
        *app.wallets.list.period_coverage_mut() =
            Some(("2025-12-31".into(), PeriodCoverage::Loading(None)));
        let row_coverage = |app: &App| {
            let list = prepare_list(app);
            assert_eq!(list.shown_indices.len(), 1);
            list.conns[list.shown_indices[0]].coverage.clone()
        };
        assert_eq!(row_coverage(&app), None, "nothing while it loads");
        on_reply(
            &mut app,
            "wallets.list.coverage",
            &crate::app::Reply {
                kind: "ui.sources.coverage".into(),
                data: serde_json::Value::Null,
                error: Some("boom".into()),
                error_detail: serde_json::Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        assert!(matches!(
            app.wallets.list.period_coverage,
            Some((_, PeriodCoverage::Failed))
        ));
        assert_eq!(row_coverage(&app), None, "no fallback to today");
        // Retrying drops the failure so the next poll reads again.
        retry_period(&mut app);
        assert!(app.wallets.list.period_coverage.is_none());
        *app.wallets.list.period_coverage_mut() =
            Some(("2025-12-31".into(), PeriodCoverage::Loading(None)));
        assert_eq!(row_coverage(&app), None);
        let period = serde_json::json!({"wallet_id": "w", "freshness_state": "current"});
        on_reply(
            &mut app,
            "wallets.list.coverage",
            &crate::scene_reply(
                serde_json::json!({
                    "period_end":"2025-12-31", "sources": [period.clone()]
                }),
                None,
            ),
        );
        assert_eq!(row_coverage(&app), Some(period));
    }

    #[test]
    fn wallet_sort_keeps_equal_rows_stable_and_orders_each_column() {
        let mut rows = [
            conn("Wallet 10", "address", "bitcoin"),
            conn("Wallet 2", "lnd", "bitcoin"),
            conn("Äpfel 01", "descriptor", "bitcoin"),
            conn("apfel 1", "descriptor", "bitcoin"),
        ];
        for (i, c) in rows.iter_mut().enumerate() {
            c.balance = [0.1, 0.3, 0.2, 0.2][i];
            c.transaction_count = [Some(4.), None, Some(7.), Some(7.)][i];
            c.coverage = Some(serde_json::json!({
                "freshness_state": if i == 0 { "current" } else { "behind" },
                "covered_through": if i == 1 { "2025-01-01" } else { "2025-02-01" }
            }));
        }
        let tax_free = HashSet::from(["Wallet 2"]);
        for (key, ascending, descending) in [
            (SortKey::Label, [2, 3, 1, 0], [0, 1, 2, 3]),
            (SortKey::Kind, [0, 2, 3, 1], [1, 2, 3, 0]),
            (SortKey::Transactions, [1, 0, 2, 3], [2, 3, 0, 1]),
            (SortKey::Coverage, [1, 2, 3, 0], [0, 2, 3, 1]),
            (SortKey::TaxFree, [2, 3, 0, 1], [1, 0, 2, 3]),
            (SortKey::Balance, [0, 2, 3, 1], [1, 2, 3, 0]),
        ] {
            for (asc, expected) in [(true, ascending), (false, descending)] {
                let mut indices = [0, 1, 2, 3];
                sort_indices(&rows, &mut indices, key, asc, &tax_free);
                assert_eq!(indices, expected, "{key:?} asc={asc}");
            }
        }
    }

    fn wallet_view(rows: Value) -> rune::Runtime<App> {
        let size = (1280.0, 760.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallets-perf",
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
            set_rows(a, rows);
            a.route = crate::app::Route("/connections".into());
        });
        rt
    }

    #[test]
    fn both_summary_currencies_and_rows_use_only_the_book_quote() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","label":"Cold","kind":"custom","balance":0.5}
        ]));
        for (eur, usd, available) in [(80_000., 0., false), (0., 100_000., true)] {
            for mode in [Currency::Btc, Currency::Fiat] {
                rt.update(|a, _| {
                    a.prefs.currency = mode;
                    let snapshot = &mut a.reads.get_mut("ui.overview.snapshot").unwrap().data;
                    snapshot["priceEur"] = eur.into();
                    snapshot["priceUsd"] = usd.into();
                    snapshot["fiat"] = serde_json::json!({"fiatCurrency":"USD"});
                    snapshot["marketRate"] = serde_json::json!({"fiatCurrency":"USD","rate":usd});
                    a.overview =
                        crate::app::Load::Ready(crate::model::Snapshot::parse(snapshot).unwrap());
                });
                for _ in 0..4 {
                    rt.frame(1. / 60.);
                }
                let button = rt
                    .elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some("wallets-metric-balance-toggle"))
                    .unwrap();
                let label = button.label.unwrap();
                assert!(label.contains("0.50000000"), "{label}");
                assert_eq!(label.contains("$50,000.00"), available, "{label}");
                assert!(!label.contains("$0.00"), "{label}");
                let (top, bottom) = amount_lines(&rt.state, 0.5);
                let fiat = if mode == Currency::Fiat { top } else { bottom };
                assert_eq!(fiat, if available { "$50,000.00" } else { "—" });
            }
        }
    }

    #[test]
    fn a_stale_tax_free_sort_is_inactive_until_the_status_is_current_again() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"z","kind":"custom","label":"Zulu","balance":1},
            {"id":"a","kind":"custom","label":"Alpha","balance":1}
        ]));
        rt.set_viewport((680., 900.), 1.);
        rt.update(|a, _| a.wallets.list.sort = Some((SortKey::TaxFree, true)));
        for (status, current) in [
            ("current", true),
            ("needs_journals", false),
            ("current", true),
        ] {
            rt.update(|a, _| {
                let mut data = snapshot(a).unwrap().clone();
                data["taxFreeBalance"] = serde_json::json!({"status":status,"wallets":[
                    {"walletId":"z","hasTaxFreeBalance":true}
                ]});
                a.reads.insert(
                    "ui.overview.snapshot".into(),
                    crate::scene_reply(data, None),
                );
            });
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            let list = prepare_list(&rt.state);
            assert_eq!(list.tax_col, current);
            assert_eq!(rt.find("wallets-sort-TaxFree").is_some(), current);
            assert_eq!(
                list.conns[list.shown_indices[0]].id,
                if current { "a" } else { "z" }
            );
        }
    }

    #[test]
    fn sort_dismissal_after_widening_keeps_keyboard_focus_in_the_table() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","label":"Cold","kind":"custom","balance":1}
        ]));
        rt.set_viewport((560., 900.), 1.);
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        rt.update(|_, tx| tx.focus("wallets-sort", true));
        rt.frame(0.);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Default::default(),
        });
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.state.wallets.list.popup, Some(Popup::Sort));
        rt.set_viewport((1600., 900.), 1.);
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Default::default(),
        });
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("wallets-compact-sort").is_none());
        assert!(rt.find("wallets-head-Label").is_some());
        rt.update(|_, tx| assert_eq!(tx.focused(), Some("wallets-sort")));
    }

    #[test]
    fn compact_wallets_mask_both_currencies_and_tax_free_amounts() {
        use crate::app::Privacy;
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","label":"Cold storage","kind":"custom","balance":1.23456789}
        ]));
        rt.set_viewport((680., 900.), 1.);
        rt.update(|a, _| {
            let snapshot = &mut a.reads.get_mut("ui.overview.snapshot").unwrap().data;
            snapshot["priceEur"] = 80_000.into();
            snapshot["taxFreeBalance"] = serde_json::json!({
                "status":"current", "taxFreeQuantitySats": 12_300_000,
                "taxableQuantitySats": 111_156_789
            });
            a.overview = crate::app::Load::Ready(crate::model::Snapshot::parse(snapshot).unwrap());
        });
        for privacy in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
            rt.update(|a, _| a.prefs.privacy = privacy);
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            assert!(rt.find("wallets-compact-sort").is_some());
            let tree = rt.accessibility_json().to_string();
            let els = rt.elements();
            for value in [
                format_btc8(1.23456789),
                fiat_value(&rt.state, 1.23456789),
                display_btc(0.123, 3),
                display_btc(1.11156789, 3),
            ] {
                let shown = privacy == Privacy::Normal;
                assert_eq!(tree.contains(&value), shown, "{privacy:?} {value}");
                assert_eq!(
                    els.iter()
                        .any(|e| e.text.as_deref().is_some_and(|s| s.contains(&value))),
                    shown,
                    "{privacy:?} {value}"
                );
            }
        }
    }

    #[test]
    fn wallet_cards_reflow_when_chat_opens_resizes_and_closes() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","kind":"custom","label":"Cold storage","balance":1234.12345678}
        ]));
        let mut original = None;
        for dock in [0., 480., 800., 0.] {
            rt.update(|a, _| {
                a.prefs.ai_features = true;
                if dock > 0. {
                    crate::assistant::open_panel(a);
                } else {
                    crate::assistant::hide_panel(a);
                }
            });
            if dock == 800. {
                rt.update(|_, tx| tx.focus("asst-resize", true));
                rt.frame(0.);
                rt.key(rune::KeyEvent {
                    key: Key::End,
                    mods: Default::default(),
                });
            }
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let rect = |k: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap_or_else(|| panic!("missing {k}"))
                    .rect
            };
            let [x, _, w, _] = rect("wallets-summary");
            let [bx, by, bw, bh] = rect("wallets-metric-balance");
            let [fx, fy, fw, fh] = rect("wallets-metric-transactions");
            if dock == 800. {
                assert!(rt.find("wallets-compact-sort").is_some());
                let [mx, _, mw, _] = rect("wallets-bal-cold");
                assert!(mx + mw <= x + w);
                rt.click("wallets-sort");
                rt.frame(1. / 60.);
                rt.click("wallets-sort-menu-item2");
                rt.frame(1. / 60.);
                assert_eq!(
                    rt.state.wallets.list.sort,
                    Some((SortKey::Transactions, false))
                );
                rt.click("wallets-sort-Transactions");
                rt.frame(1. / 60.);
                assert_eq!(
                    rt.state.wallets.list.sort,
                    Some((SortKey::Transactions, true))
                );
            }
            if dock > 0. {
                let [dx, _, dw, _] = rect("asst-dock");
                assert!((dw - dock).abs() < 1. && x + w <= dx);
                let [ax, _, aw, _] = rect("wallets-more-cold");
                assert!(ax + aw <= x + w);
            }
            assert!(bx >= x - 1. && bx + bw <= x + w + 1.);
            assert!(fh > 20. && fx + fw <= x + w + 1.);
            if dock > 0. {
                assert!(fy >= by + bh, "facts below balance at {w}");
            } else {
                assert!(fx >= bx + bw, "facts beside balance at {w}");
                assert_eq!(*original.get_or_insert(w), w);
            }
        }
    }

    #[test]
    fn store_keeps_its_toggle_methods_and_actions_visible_at_compact_and_wide_widths_in_german() {
        let plugin = "PLUGIN".repeat(16);
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","kind":"custom","label":"Wallet","balance":9234.12345678},
            {"id":"warm","kind":"custom","label":"Wallet 2","balance":8000.0}
        ]));
        rt.update(|a, _| {
            a.prefs.lang = crate::i18n::Lang::De;
            a.wallets.list.group_by_store = true;
            *a.wallets.list.groups_mut() = Some(serde_json::json!({"groups":[{
                "key":"shop", "backend":"server", "store_id":"shop", "label":"Kaffeerösterei",
                "record_sync":{"failed":true},
                "wallets":[{"wallet_id":"warm","role":"wallet_source","payment_methods":[]},
                    {"wallet_id":"cold","role":"wallet_source",
                    "payment_methods":[{"id":"BTC","settlement":"btc_onchain"}]}],
                "records_only":[{"id":"BTC-LN","settlement":"lightning"},
                    {"id":"BTC-LNURL","settlement":"lnurl"},
                    {"id":"LBTC","settlement":"liquid_onchain"},
                    {"id":plugin,"settlement":"plugin"}]
            }]}));
            a.wallets.list.groups_generation = Some(a.book_generation);
            a.wallets.list.collapsed.insert("shop".into());
        });
        for (width, scale, compact) in [
            (440., 1., true),
            (480., 1., true),
            (680., 1.2, true),
            (1440., 1., false),
        ] {
            rt.set_viewport((width, 1200.), 1.);
            rt.update(|a, _| a.prefs.scale = scale);
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            assert_eq!(rt.find("wallets-compact-sort").is_some(), compact);
            let tk = Tk::new(false, scale);
            let group_w = rune::text::measure(
                "₿ 17234.12345678",
                &[],
                tk.tsm(600.).features("'tnum' 1"),
                None,
            )
            .0;
            assert!(prepare_list(&rt.state).balance_width(&rt.state, &tk) >= group_w);
            let els = rt.elements();
            let keyed = |key: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap_or_else(|| panic!("missing {key} at {width}"))
            };
            let [left, _, table_w, _] = keyed("wallets-table-scroll").rect;
            let toggle = keyed("wallets-group-shop");
            let [x, y, w, h] = toggle.rect;
            assert!(x >= left && x + w <= left + table_w + 0.5);
            let prefix = format!("{}/", toggle.path);
            let mut previous = None;
            for label in [
                "Kaffeerösterei".to_owned(),
                t("connections:groups.failed"),
                t("connections:groups.method.btc_onchain"),
                t("connections:groups.method.liquid_onchain"),
                t("connections:groups.method.lightning"),
                t("connections:groups.method.lnurl"),
                plugin.clone(),
            ] {
                let [lx, ly, lw, lh] = els
                    .iter()
                    .find(|e| e.path.starts_with(&prefix) && e.text.as_ref() == Some(&label))
                    .unwrap_or_else(|| panic!("missing {label} at {width}"))
                    .rect;
                assert!(
                    lw > 0.
                        && lh > 0.
                        && lx >= x
                        && lx + lw <= x + w
                        && ly >= y
                        && ly + lh <= y + h,
                    "{label} outside store toggle at {width}"
                );
                if let Some((right, bottom)) = previous {
                    assert!(lx >= right || ly >= bottom, "{label} overlaps at {width}");
                }
                previous = Some((lx + lw, ly + lh));
            }
            let [mx, my, mw, _] = keyed("wallets-methods-shop").rect;
            let [ax, _, aw, _] = keyed("wallets-more-shop").rect;
            assert!(mx >= left && ax + aw <= left + table_w + 0.5);
            if compact {
                assert!(my >= y + h);
            } else {
                assert!(mx >= x + w);
            }
            // Both amounts are one control.
            let [bx, by, bw, _] = keyed("wallets-group-bal-shop").rect;
            assert!(!compact || by >= y + h);
            assert!(bx >= mx + mw && bx + bw <= ax);
            rt.click("wallets-group-shop");
            rt.frame(1. / 60.);
            assert!(rt.find("wallets-row-shop-cold").is_some());
            rt.click("wallets-group-shop");
            rt.frame(1. / 60.);
            assert!(rt.find("wallets-row-shop-cold").is_none());
            rt.click("wallets-methods-shop");
            let list = &rt.state.wallets.list;
            assert_eq!(list.store_dialog.as_ref().unwrap().store, "shop");
            assert!(list.collapsed.contains("shop"));
            rt.update(|a, _| super::super::store_methods::close(a));
            rt.frame(1. / 60.);
            rt.click("wallets-more-shop");
            assert!(rt.state.wallets.list.row_menu.is_some());
            assert!(rt.state.wallets.list.collapsed.contains("shop"));
            rt.update(|a, _| a.wallets.list.row_menu = None);
        }
        // A 6-digit summed balance (wider on macOS than 5-digit sums on wider
        // Linux/Windows fonts) still fits at 440 pt without pushing the stacked
        // store toggle past the scroll viewport.
        rt.update(|a, _| {
            set_rows(
                a,
                serde_json::json!([
                    {"id":"cold","kind":"custom","label":"Wallet","balance":92345.12345678},
                    {"id":"warm","kind":"custom","label":"Wallet 2","balance":80000.0}
                ]),
            );
        });
        rt.set_viewport((440., 1200.), 1.);
        rt.update(|a, _| a.prefs.scale = 1.);
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        let keyed = |key: &str| {
            els.iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key} for wide balance"))
        };
        let [left, _, table_w, _] = keyed("wallets-table-scroll").rect;
        let [x, _, w, _] = keyed("wallets-group-shop").rect;
        let [mx, _, _, _] = keyed("wallets-methods-shop").rect;
        let [ax, _, aw, _] = keyed("wallets-more-shop").rect;
        assert!(x >= left && x + w <= left + table_w + 0.5);
        assert!(mx >= left && ax + aw <= left + table_w + 0.5);
    }

    #[test]
    fn store_wallets_and_invoice_records_align_their_logos_at_any_balance() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"ark","kind":"custom","label":"Ark","balance":0.001},
            {"id":"chain","kind":"custom","label":"Chain","balance":0.0}
        ]));
        rt.update(|a, _| {
            a.wallets.list.group_by_store = true;
            *a.wallets.list.groups_mut() = Some(serde_json::json!({"groups":[{
                "key":"shop", "backend":"shop", "store_id":"shop",
                "wallets":[
                    {"wallet_id":"ark","role":"wallet_source","payment_methods":[{"id":"BTC-ARK","settlement":"bark"}]},
                    {"wallet_id":"chain","role":"wallet_source","payment_methods":[{"id":"BTC-CHAIN","settlement":"btc_onchain"}]}
                ],
                "records_only":[{"id":"BTC-LN","settlement":"lightning"},{"id":"BTC-LNURL","settlement":"lnurl"}]
            }]}));
            a.wallets.list.groups_generation = Some(a.book_generation);
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let elements = rt.elements();
        let logo_x = |key: &str| {
            let row = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap();
            let prefix = format!("{}/", row.path);
            elements
                .iter()
                .find(|e| e.path.starts_with(&prefix) && e.rect[2..] == [30., 30.])
                .unwrap_or_else(|| panic!("missing 30 px logo in {key}"))
                .rect[0]
        };
        let ark = logo_x("wallets-row-shop-ark");
        assert_eq!(logo_x("wallets-row-shop-chain"), ark);
        assert_eq!(logo_x("wallets-group-records-shop"), ark);
    }

    #[test]
    fn archive_keeps_keyboard_focus_across_the_virtual_threshold() {
        let mut rt = wallet_view(
            (0..=VIRTUAL_THRESHOLD)
                .map(|i| {
                    serde_json::json!({
                        "id":format!("w-{i}"), "deprecated":i >= VIRTUAL_THRESHOLD - 1, "status":"synced"
                    })
                })
                .collect(),
        );
        rt.set_viewport((680., 760.), 1.);
        rt.frame(0.);
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("wallets-archive", true));
        rt.frame(0.);
        for open in [true, false] {
            rt.key(rune::KeyEvent {
                key: Key::Enter,
                mods: Default::default(),
            });
            for _ in 0..4 {
                rt.frame(1. / 120.);
            }
            rt.update(|_, tx| assert_eq!(tx.focused(), Some("wallets-archive")));
            assert_eq!(rt.state.wallets.list.archive_open, open);
            assert!(rt.find("wallets-archive").is_some());
            if open {
                assert!(rt.scroll_offset_f64("wallets-table-scroll").unwrap().1 > 0.);
            }
            assert_eq!(
                prepare_list(&rt.state).display_rows.len() > VIRTUAL_THRESHOLD,
                open
            );
        }
    }

    #[test]
    fn wallets_view_caches_parsing_sorting_and_virtualizes_long_lists() {
        let mut rt = wallet_view(
            (0..100)
                .map(|i| {
                    serde_json::json!({
                        "id":format!("w-{i:03}"), "label":format!("Vault {i}"), "kind":"descriptor",
                        "chain":"bitcoin", "status":"synced", "balance":0.05 * (i as f64 + 1.0)
                    })
                })
                .collect(),
        );
        rt.update(|a, _| {
            a.wallets.list.group_by_store = true;
            *a.wallets.list.groups_mut() = Some(serde_json::json!({
                "groups": [{
                    "key": "shop",
                    "backend": "btcpay-main",
                    "store_id": "store-1",
                    "label": "Coffee Shop",
                    "wallets": [{"wallet_id": "w-003", "role": "mapped", "store_count": 1, "payment_methods": [{"id": "BTC", "settlement": "btc_onchain"}]}],
                    "records_only": []
                }]
            }));
            a.wallets.list.groups_generation = Some(a.book_generation);
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }

        let counts = |a: &App| {
            let cache = a.wallets.list.cache.borrow();
            (
                a.wallets.conn_cache.borrow().parse_count,
                cache.next_version,
                cache.balance_measures,
            )
        };
        assert_eq!(counts(&rt.state), (1, 1, 1));
        rt.update(|a, _| {
            a.reads.insert(
                "ui.review.badges".into(),
                crate::scene_reply(serde_json::json!({}), None),
            );
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(counts(&rt.state), (1, 1, 1));

        // Long list virtualizes: only a bounded window of wallet rows is mounted, not all 100.
        let mounted_rows = rt
            .elements()
            .iter()
            .filter(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("wallets-row-"))
            })
            .count();
        assert!(
            mounted_rows > 0 && mounted_rows < 60,
            "expected virtualized subset of 100+ wallets, got {mounted_rows}"
        );
        // Group header stays accessible at the top of the grouped list.
        assert!(rt.find("wallets-group-shop").is_some());

        // Subsequent idle / clock-advance frames must NOT reparse connections, resort, or remeasure.
        for _ in 0..5 {
            rt.update(|a, _| a.clock += 1.0);
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(counts(&rt.state), (1, 1, 1));

        // Snapshot mutation via `reads.get_mut` invalidates connection cache and rebuilds list.
        rt.update(|a, _| {
            if let Some(r) = a.reads.get_mut("ui.overview.snapshot") {
                r.data["connections"][0]["label"] = "Vault 0 Renamed".into();
            }
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(counts(&rt.state), (2, 2, 2));
        rt.update(|a, _| a.route = crate::app::Route("/connections?period=2025-12-31".into()));
        rt.frame(1.0 / 60.0);
        assert_eq!(counts(&rt.state), (2, 3, 3));

        // Compact rows fit at 680 pt. At very small widths even the
        // name and balance need both axes. Reach the last rows in both layouts.
        for (width, overflow) in [(680., false), (360., true)] {
            rt.set_viewport((width, 760.0), 1.0);
            for _ in 0..4 {
                rt.frame(1.0 / 120.0);
            }
            let scroll = "wallets-table-scroll";
            rt.update(|_, tx| tx.scroll_to_instant(scroll, 1000.0, 10000.0));
            for _ in 0..4 {
                rt.frame(1.0 / 120.0);
            }
            let (x, y) = rt.scroll_offset_f64(scroll).unwrap();
            assert_eq!(x > 0., overflow, "table offset {x}, {y} at {width}");
            assert!(y > 0., "table offset {x}, {y} at {width}");
            assert!(rt.find("wallets-group-shop").is_none());
            assert!(rt.elements().iter().any(|e| {
                e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("wallets-row-"))
            }));
        }
    }

    #[test]
    fn kind_sort_groups_by_category_then_type_then_label() {
        let v = [
            conn("b", "descriptor", "liquid"),
            conn("Z", "address", "bitcoin"),
            conn("a", "descriptor", "bitcoin"),
        ];
        let mut order = [0, 1, 2];
        sort_indices(&v, &mut order, SortKey::Kind, true, &HashSet::new());
        let labels = order.map(|i| v[i].label.as_str());
        // On-chain before Liquid; Address list before Wallet export.
        assert_eq!(labels, ["Z", "a", "b"]);
    }

    /// A table whose columns fit its card is exactly as wide as the card, so it doesn't
    /// scroll (R1-BUG-01: rounding the column sum up made 1942 pt read as 1943).
    #[test]
    fn a_table_that_fits_does_not_scroll() {
        let tk = Tk::new(false, 1.0);
        for avail in [1080.0_f32, 1100.0, 1337.5, 1942.0, 2400.0] {
            for (tax, lg) in [(false, true), (true, true), (false, false)] {
                let w = columns(&tk, avail, tax, lg, 0.0);
                let table_w = fitted_width(avail, &w);
                let (_, overflow) = crate::ui::table::fit(avail, table_w);
                assert!(!overflow, "{avail} pt (tax {tax}, lg {lg}) -> {table_w} pt");
            }
        }
    }

    #[test]
    fn compact_wallet_table_keeps_normal_balances_in_view() {
        let _fonts = rune::text::with_fonts(crate::FONTS, (crate::sans_stack(), crate::MONO));
        let tk = Tk::new(false, 1.);
        for tax in [false, true] {
            let w = columns(&tk, 678., tax, false, 99.);
            assert!(w.iter().sum::<f32>() <= 679., "{w:?}");
            assert!(w.last().unwrap() >= &115.);
        }
    }

    #[test]
    fn expanding_wallets_preserves_search_and_restores_after_escape_or_navigation() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","kind":"custom","label":"Cold storage","balance":1.0}
        ]));
        rt.update(|a, _| {
            crate::shell::on_leave(a);
            a.wallets.list.query = rune::TextEdit::new("Cold");
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let start = rt.presented("wallets-table-wrap").unwrap().0[1];
        for exit in ["button", "escape", "assistant", "navigate", "reset"] {
            rt.click("wallets-expand");
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            rt.settle_all();
            rt.frame(1. / 60.);
            assert!(rt.state.shell.table_expanded);
            assert!(
                rt.elements()
                    .iter()
                    .all(|e| e.key.as_deref() != Some("wallets-summary"))
            );
            assert!(rt.presented("wallets-table-wrap").unwrap().0[1] < start);
            assert!(rt.find("wallets-more-cold").is_some());
            assert_eq!(rt.state.wallets.list.query.text, "Cold");
            match exit {
                "button" => rt.click("wallets-expand"),
                "escape" => rt.update(|a, tx| {
                    let esc = rune::KeyEvent {
                        key: Key::Escape,
                        mods: Default::default(),
                    };
                    a.wallets.list.popup = Some(Popup::Filters);
                    assert!(crate::on_key_app(a, &esc, tx));
                    assert!(a.shell.table_expanded);
                    assert!(crate::on_key_app(a, &esc, tx));
                }),
                "assistant" => rt.update(|a, _| {
                    assert!(crate::assistant::column_claimed(a));
                    crate::assistant::open_panel(a);
                    assert!(!crate::assistant::column_claimed(a));
                    crate::assistant::hide_panel(a);
                }),
                "navigate" => rt.update(|a, _| {
                    a.navigate("/overview");
                    assert!(!a.shell.table_expanded);
                    a.go_back();
                    a.wallets.list.query = rune::TextEdit::new("Cold");
                }),
                _ => rt.update(|a, _| a.reset_book_state()),
            };
            assert!(!rt.state.shell.table_expanded, "{exit}");
            if exit != "reset" {
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                rt.settle_all();
                rt.frame(1. / 60.);
                assert!(
                    rt.elements()
                        .iter()
                        .any(|e| e.key.as_deref() == Some("wallets-summary"))
                );
            }
        }
    }

    #[test]
    fn wallet_facts_keep_their_width_beside_balance_with_chat() {
        let mut rt = wallet_view(serde_json::json!([
            {"id":"cold","kind":"custom","label":"Cold storage","balance":13.23390378}
        ]));
        rt.set_viewport((2000., 1255.), 1.);
        rt.update(|a, _| {
            a.prefs.scale = 1.1;
            a.prefs.ai_features = true;
            crate::assistant::hide_panel(a);
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["taxFreeBalance"] =
                serde_json::json!({"taxFreeQuantitySats":952428691,"taxableQuantitySats":371396687});
        });
        rt.frame(1. / 60.);
        for open in [true, false, true] {
            rt.click("sh-side-panel");
            assert_eq!(crate::assistant::panel_shown(&rt.state), open);
            // Check the first presented frame as well as the settled layout.
            for _ in 0..2 {
                let els = rt.elements();
                let rect = |k: &str| {
                    els.iter()
                        .find(|e| e.key.as_deref() == Some(k))
                        .unwrap_or_else(|| panic!("missing {k}"))
                        .rect
                };
                let [x, _, w, _] = rect("wallets-summary");
                let [bx, _, bw, _] = rect("wallets-metric-balance");
                let [fx, fy, fw, fh] = rect("wallets-metric-taxfree");
                let [tx, ty, tw, _] = rect("wallets-metric-transactions");
                assert!(
                    fx > bx + bw && fw >= 320. && fx + fw <= x + w + 1.,
                    "summary {w}, balance {bw}, facts {fw}"
                );
                assert!(ty >= fy + fh && tx == fx && tw == fw);
                if open {
                    assert!(x + w <= rect("asst-dock")[0]);
                }
                rt.settle_all();
                rt.frame(1. / 60.);
            }
        }
    }
}
