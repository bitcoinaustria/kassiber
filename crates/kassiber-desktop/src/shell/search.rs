//! The ⌘K palette (ShellSearch.tsx + search/appSearch.ts). An empty query shows the launcher
//! ("Go to", "Quick actions"); a typed one ranks pages, actions, settings, wallets, review
//! items and transactions from the snapshot, and a txid-like query also asks
//! `ui.transactions.resolve`. Arrows wrap, Enter runs, Escape closes.

use std::rc::Rc;

use rune::{Color, El, Icon, Key, KeyEvent, Tx, col, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

use super::sidebar::shortcut;
use super::{PAGES, Popup, go};
use crate::app::{App, Reply};
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

#[derive(Clone, Debug)]
pub enum Action {
    Nav(String),
    Refresh,
    AddWallet,
    ProcessJournals,
    Lock,
    Settings,
    FullRescan,
}

/// A palette group: the id selects `chrome:search.group.<id>` for its heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    GoTo,
    QuickActions,
    Actions,
    Pages,
    Review,
    Settings,
    Transactions,
    Wallets,
}

impl Group {
    fn heading(self) -> String {
        t(match self {
            Group::GoTo => "chrome:search.group.goTo",
            Group::QuickActions => "chrome:search.group.quickActions",
            Group::Actions => "chrome:search.group.actions",
            Group::Pages => "chrome:search.group.pages",
            Group::Review => "chrome:search.group.review",
            Group::Settings => "chrome:search.group.settings",
            Group::Transactions => "chrome:search.group.transactions",
            Group::Wallets => "chrome:search.group.wallets",
        })
    }
    /// Result order of a typed query (alphabetical by id in the web's ranking ties).
    fn rank(self) -> usize {
        match self {
            Group::GoTo | Group::QuickActions | Group::Actions => 0,
            Group::Pages => 1,
            Group::Review => 3,
            Group::Settings => 4,
            Group::Transactions => 5,
            Group::Wallets => 6,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub group: Group,
    pub label: String,
    pub detail: Option<String>,
    pub shortcut: Option<String>,
    pub icon: &'static Icon,
    pub action: Action,
}

fn item(
    group: Group,
    label: &str,
    detail: Option<String>,
    shortcut: Option<String>,
    icon: &'static Icon,
    action: Action,
) -> Item {
    Item {
        group,
        label: label.to_owned(),
        detail,
        shortcut,
        icon,
        action,
    }
}

/// `SUGGESTED_RESULT_IDS`: page titles come from `nav:book.*`, actions from `search:action.*`.
fn launcher(app: &App) -> Vec<Item> {
    let go = |key: &str, icon: &'static Icon, href: &str, sc: &str| {
        item(
            Group::GoTo,
            &t(key),
            None,
            Some(shortcut(sc, false)),
            icon,
            if href == "/settings" {
                Action::Settings
            } else {
                Action::Nav(href.into())
            },
        )
    };
    let action = |id: &str, sc: Option<String>, icon: &'static Icon, a: Action| {
        item(
            Group::QuickActions,
            &t(&format!("search:action.{id}.title")),
            None,
            sc,
            icon,
            a,
        )
    };
    let mut out = vec![
        go("nav:book.overview", &I::GAUGE, "/overview", "1"),
        go(
            "nav:book.transactions",
            &I::ARROW_LEFT_RIGHT,
            "/transactions",
            "2",
        ),
        go("nav:book.wallets", &I::WALLET, "/connections", "3"),
        go("nav:book.review", &I::SHIELD_ALERT, "/review", "8"),
        go("nav:book.reports", &I::CHART_COLUMN, "/reports", "5"),
    ];
    if app.prefs.ai_features {
        out.push(go(
            "nav:book.assistant",
            &I::MESSAGE_SQUARE_TEXT,
            "/assistant",
            "9",
        ));
    }
    out.extend([
        go("nav:book.ledger", &I::CLIPBOARD_LIST, "/journals", "7"),
        go("nav:book.settings", &I::SETTINGS, "/settings", ","),
        action(
            "sync-wallets",
            Some(shortcut("R", false)),
            &I::ARROW_LEFT_RIGHT,
            Action::Refresh,
        ),
        action(
            "add-wallet",
            Some(shortcut("A", true)),
            &I::WALLET,
            Action::AddWallet,
        ),
        action(
            "process-journals",
            Some(shortcut("J", true)),
            &I::CLIPBOARD_LIST,
            Action::ProcessJournals,
        ),
        action(
            "lock-app",
            Some(shortcut("L", false)),
            &I::LOCK_KEYHOLE,
            Action::Lock,
        ),
    ]);
    out
}

/// Search subtitles of pages (`search:page.<id>.subtitle`) by route.
fn page_subtitle(href: &str) -> Option<String> {
    let id = match href {
        "/overview" => "overview",
        "/transactions" => "transactions",
        "/connections" => "connections",
        "/books" => "books",
        "/source-of-funds" => "source-of-funds",
        "/journals" => "journals",
        "/reports" => "reports",
        "/exit-tax" => "exit-tax",
        "/review" => "quarantine",
        "/transfers" => "swaps-transfers",
        "/logs" => "logs",
        "/assistant" => "assistant",
        "/chain-analysis" => "chain-analysis",
        _ => return None,
    };
    Some(t(&format!("search:page.{id}.subtitle")))
}

pub fn looks_like_txid(q: &str) -> bool {
    let q = q.trim();
    let hex = (12..=64).contains(&q.len()) && q.chars().all(|c| c.is_ascii_hexdigit());
    let uuid = q.len() == 36
        && q.chars().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    let tx = q.strip_prefix("tx").is_some_and(|r| {
        !r.is_empty()
            && r.chars()
                .all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c))
    });
    hex || uuid || tx
}

/// How well `hay` matches every term of `q` (0 = no match); prefix matches rank higher.
fn score(hay: &str, terms: &[String]) -> u32 {
    score_lowercase(&hay.to_lowercase(), terms)
}

fn score_lowercase(h: &str, terms: &[String]) -> u32 {
    let mut total = 0;
    for t in terms {
        if h.starts_with(t.as_str()) {
            total += 3;
        } else if !h.contains(t.as_str()) {
            return 0;
        } else if h
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w.starts_with(t.as_str()))
        {
            total += 2;
        } else {
            total += 1;
        }
    }
    total
}

/// `uniqueKeywords`: the lists in order, each phrase once (trimmed, case-insensitive), blanks dropped.
fn unique(lists: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    lists
        .into_iter()
        .filter(|k| !k.trim().is_empty() && seen.insert(k.trim().to_lowercase()))
        .collect()
}

// The English alias templates appSearch.ts renders before the language's own
// (`DEFAULT_*_ALIAS_TEMPLATES`), so English phrases keep matching in German.
const PAGE_ALIASES: [&str; 5] = [
    "{{title}} page",
    "{{title}} screen",
    "{{title}} view",
    "open {{title}}",
    "go to {{title}}",
];
const LABEL_ALIASES: [&str; 7] = [
    "{{label}} wallet",
    "{{label}} connection",
    "{{label}} detail",
    "{{label}} wallet detail",
    "open {{label}}",
    "open {{label}} wallet",
    "open {{label}} detail",
];
const KIND_ALIASES: [&str; 2] = ["{{kind}} wallet", "{{kind}} connection"];
const STATUS_ALIASES: [&str; 1] = ["{{status}} wallet"];
const NETWORK_ALIASES: [&str; 1] = ["{{network}} wallet"];

/// `localizedAliasKeywords`: the English templates, then `search:aliases.<list>` in the current
/// language, with `{{var}}` filled in.
fn aliases(list: &str, templates: &[&str], var: &str, value: &str) -> Vec<String> {
    let mut out: Vec<String> = templates
        .iter()
        .map(|tpl| tpl.replace(&format!("{{{{{var}}}}}"), value))
        .collect();
    let mut i = 0;
    loop {
        let key = format!("search:aliases.{list}.{i}");
        if !crate::i18n::has(&key) {
            break;
        }
        out.push(crate::i18n::tr(&key, &[(var, value)]));
        i += 1;
    }
    unique(out)
}

/// `PAGE_RESULTS`' English title and keywords by route: the synonyms a page also answers to.
fn page_synonyms(href: &str) -> (&'static str, &'static [&'static str]) {
    match href {
        "/overview" => ("Overview", &["dashboard", "home", "balance", "portfolio"]),
        "/transactions" => (
            "Transactions",
            &["tx", "counterparty", "account", "amount", "import"],
        ),
        "/connections" => (
            "Wallets",
            &[
                "connections",
                "wallets",
                "sources",
                "exchange",
                "xpub",
                "backend",
                "sync",
            ],
        ),
        "/books" => (
            "Books",
            &[
                "book",
                "books",
                "book set",
                "bird's eye",
                "overview",
                "tax",
                "country",
            ],
        ),
        "/source-of-funds" => (
            "Source of Funds",
            &["source", "funds", "wallet", "balance", "provenance"],
        ),
        "/journals" => (
            "Ledger",
            &["journal", "process", "entries", "fees", "basis", "ledger"],
        ),
        "/reports" => ("Reports", &["csv", "pdf", "xlsx", "tax", "austria", "e1kv"]),
        "/exit-tax" => (
            "Exit Tax",
            &[
                "exit",
                "exit-tax",
                "wegzug",
                "wegzugsbesteuerung",
                "departure",
                "leaving",
                "emigration",
                "relocation",
                "deemed disposal",
            ],
        ),
        "/review" => (
            "Review",
            &[
                "review",
                "quarantine",
                "issues",
                "missing",
                "price",
                "transfer",
                "pair",
            ],
        ),
        "/egress" => (
            "Egress",
            &["egress", "network", "privacy", "telemetry", "hosts"],
        ),
        "/transfers" => (
            "Transfers",
            &[
                "swap",
                "swaps",
                "transfer",
                "transfers",
                "review",
                "pair",
                "custody",
                "components",
            ],
        ),
        "/custody-gaps" => (
            "Missing wallets",
            &[
                "custody",
                "missing wallet",
                "wallet roll",
                "whirlpool",
                "coinjoin",
            ],
        ),
        "/settings" => (
            "Settings",
            &["preferences", "backends", "providers", "privacy", "lock"],
        ),
        "/logs" => ("Logs", &["log", "logs", "error", "daemon", "download"]),
        "/assistant" => ("Assistant", &["chat", "ai", "tools"]),
        "/key-exposure" => (
            "Key exposure",
            &[
                "keyhole",
                "address reuse",
                "reuse",
                "public key",
                "pubkey",
                "quantum",
                "q-day",
                "qday",
                "taproot",
                "adresse",
                "wiederverwendung",
            ],
        ),
        "/chain-analysis" => (
            "Chain Analysis",
            &[
                "chain",
                "graph",
                "trace",
                "investigation",
                "entropy",
                "outpoint",
                "analyse",
                "herkunft",
            ],
        ),
        _ => ("", &[]),
    }
}

/// The fields a page matches on (`localizePageResult`): its title and subtitle, the English
/// title and keywords, and the page phrases ("Overview page", "open Overview", "Übersicht öffnen")
/// for both titles.
fn page_fields(href: &str, title: &str, subtitle: Option<&str>) -> Vec<String> {
    let (default_title, keywords) = page_synonyms(href);
    let mut fields = vec![title.to_owned(), subtitle.unwrap_or("").to_owned()];
    fields.extend(keywords.iter().map(|k| (*k).to_owned()));
    fields.push(default_title.to_owned());
    if !default_title.is_empty() && !default_title.eq_ignore_ascii_case(title.trim()) {
        fields.extend(aliases(
            "pagePhrases",
            &PAGE_ALIASES,
            "title",
            default_title,
        ));
    }
    fields.extend(aliases("pagePhrases", &PAGE_ALIASES, "title", title));
    unique(fields)
}

/// The fields a wallet matches on (`connectionResult`): its label, kind, status and chain
/// network, the wallet keywords, and the wallet phrases ("Cold wallet", "open Cold",
/// "descriptor wallet", "regtest wallet").
fn wallet_fields(c: &crate::model::Connection) -> Vec<String> {
    let chain_network = [c.chain.as_str(), c.network.as_deref().unwrap_or("")]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let mut fields = vec![
        c.label.clone(),
        c.kind.clone(),
        c.status.clone(),
        chain_network.clone(),
    ];
    fields.extend(aliases(
        "connectionLabelPhrases",
        &LABEL_ALIASES,
        "label",
        &c.label,
    ));
    fields.extend(aliases(
        "connectionKindPhrases",
        &KIND_ALIASES,
        "kind",
        &c.kind,
    ));
    fields.extend(aliases(
        "connectionStatusPhrases",
        &STATUS_ALIASES,
        "status",
        &c.status,
    ));
    if !chain_network.is_empty() {
        fields.extend(aliases(
            "connectionNetworkPhrases",
            &NETWORK_ALIASES,
            "network",
            &chain_network,
        ));
    }
    fields.extend(
        [
            "connection",
            "connections",
            "wallet",
            "wallets",
            "source",
            "sync",
        ]
        .map(str::to_owned),
    );
    fields.push(c.chain.clone());
    fields.push(c.network.clone().unwrap_or_default());
    unique(fields)
}

/// Cached wallet search fields and pre-formatted palette items for one snapshot and language.
/// Lives on `Snapshot`, so book resets and locks drop it immediately with the snapshot.
#[derive(Clone, Debug)]
pub(crate) struct WalletIndex {
    lang: crate::i18n::Lang,
    entries: Vec<(Vec<String>, Item)>,
}

impl WalletIndex {
    fn build(snap: &crate::model::Snapshot, lang: crate::i18n::Lang) -> Self {
        let entries = snap
            .connections
            .iter()
            .map(|c| {
                let fields = wallet_fields(c)
                    .into_iter()
                    .map(|s| s.to_lowercase())
                    .collect();
                let detail = format!("{} · {}", c.kind, crate::format::btc(c.balance, 8, false));
                let it = item(
                    Group::Wallets,
                    &c.label,
                    Some(detail),
                    None,
                    &I::WALLET,
                    Action::Nav(format!("/connections/{}", c.id)),
                );
                (fields, it)
            })
            .collect();
        Self { lang, entries }
    }
}

/// Prepared with large snapshots or on the first typed search. Keep the recent copy of a transaction
/// when it also occurs in the activity history, as it has the fuller record.
#[derive(Clone, Debug)]
pub(crate) struct TransactionIndex {
    rows: Vec<(usize, String)>,
    last: std::cell::RefCell<LastSearch>,
}

#[derive(Clone, Debug, Default)]
struct LastSearch {
    terms: Vec<String>,
    hits: Vec<(u32, usize)>,
}

impl TransactionIndex {
    pub(crate) fn new(s: &crate::model::Snapshot) -> Self {
        let mut seen = std::collections::HashSet::new();
        let rows = s
            .txs
            .iter()
            .chain(&s.activity_txs)
            .enumerate()
            .filter(|(_, tx)| seen.insert(tx.id.as_str()))
            .map(|(i, tx)| {
                let hay = format!(
                    "{} {} {} {} {} {}",
                    tx.counter, tx.account, tx.tag, tx.tx_type, tx.external_id, tx.note
                );
                (i, hay.to_lowercase())
            })
            .collect();
        Self {
            rows,
            last: Default::default(),
        }
    }

    fn best(&self, terms: &[String]) -> Vec<(u32, usize)> {
        const LIMIT: usize = 8;
        let mut last = self.last.borrow_mut();
        if last.terms == terms {
            return last.hits.clone();
        }
        let mut best = Vec::with_capacity(LIMIT);
        for (i, hay) in &self.rows {
            let score = score_lowercase(hay, terms);
            if score == 0 {
                continue;
            }
            // Insert after equal scores to preserve snapshot order. Once all eight
            // are full prefix matches no later row can displace one.
            let pos = best.partition_point(|&(n, _)| n >= score);
            if pos < LIMIT {
                best.truncate(LIMIT - 1);
                best.insert(pos, (score, *i));
                if best.len() == LIMIT && best[LIMIT - 1].0 == 3 * terms.len() as u32 {
                    break;
                }
            }
        }
        *last = LastSearch {
            terms: terms.to_vec(),
            hits: best.clone(),
        };
        best
    }
}

/// Page aliases, actions, launcher items, and bilingual settings labels are independent of the
/// query. Rebuild when language or route visibility changes. Never cache book or query data here.
pub(super) struct Palette {
    key: (crate::i18n::Lang, bool, bool),
    launcher: Rc<Vec<Item>>,
    launcher_rows: Rc<Vec<ResultRow>>,
    actions: Vec<(String, Item)>,
    entries: Vec<(Vec<String>, Item)>,
}

impl Palette {
    fn new(app: &App, key: (crate::i18n::Lang, bool, bool)) -> Self {
        let launcher_items = launcher(app);
        let launcher_rows = Rc::new(build_rows(&launcher_items));
        let launcher = Rc::new(launcher_items);

        let action_specs: [(&str, Option<String>, &'static Icon, Action); 6] = [
            (
                "sync-wallets",
                Some(shortcut("R", false)),
                &I::ARROW_LEFT_RIGHT,
                Action::Refresh,
            ),
            (
                "add-wallet",
                Some(shortcut("A", true)),
                &I::WALLET,
                Action::AddWallet,
            ),
            (
                "process-journals",
                Some(shortcut("J", true)),
                &I::CLIPBOARD_LIST,
                Action::ProcessJournals,
            ),
            (
                "lock-app",
                Some(shortcut("L", false)),
                &I::LOCK_KEYHOLE,
                Action::Lock,
            ),
            (
                "export-report",
                None,
                &I::CHART_COLUMN,
                Action::Nav("/reports".into()),
            ),
            (
                "change-passphrase",
                None,
                &I::LOCK_KEYHOLE,
                Action::Nav("/settings/security".into()),
            ),
        ];
        let mut actions = Vec::with_capacity(action_specs.len() + 1);
        for (id, sc, icon, action) in action_specs {
            let title = t(&format!("search:action.{id}.title"));
            let subtitle = t(&format!("search:action.{id}.subtitle"));
            let hay = format!("{title} {subtitle}").to_lowercase();
            actions.push((
                hay,
                item(Group::Actions, &title, Some(subtitle), sc, icon, action),
            ));
        }
        let rescan = t("chrome:shell.refreshMenu.fullRescan");
        actions.push((
            rescan.to_lowercase(),
            item(
                Group::Actions,
                &rescan,
                None,
                Some(shortcut("R", true)),
                &I::ROTATE_CCW,
                Action::FullRescan,
            ),
        ));

        let mut entries = Vec::new();
        for (href, key) in PAGES {
            let gated = (super::DEV_LOCKED.contains(href) || super::DEV_HIDDEN.contains(href))
                && !app.prefs.developer_tools;
            if gated || *href == "/diagnostics" || (*href == "/assistant" && !app.prefs.ai_features)
            {
                continue;
            }
            let title = t(key);
            let sub = page_subtitle(href);
            entries.push((
                page_fields(href, &title, sub.as_deref())
                    .into_iter()
                    .map(|s| s.to_lowercase())
                    .collect(),
                item(
                    Group::Pages,
                    &title,
                    sub,
                    None,
                    page_icon(href),
                    Action::Nav((*href).into()),
                ),
            ));
        }

        for r in crate::settings::search::results(app) {
            let field = format!("{} {} {}", r.title, r.subtitle, r.keywords).to_lowercase();
            entries.push((
                vec![field],
                item(
                    Group::Settings,
                    &r.title,
                    Some(r.subtitle),
                    None,
                    &I::SETTINGS,
                    Action::Nav(r.href),
                ),
            ));
        }
        Self {
            key,
            launcher,
            launcher_rows,
            actions,
            entries,
        }
    }
}

#[derive(Clone)]
struct CachedResults {
    version: u64,
    items: Rc<Vec<Item>>,
    rows: Rc<Vec<ResultRow>>,
}

struct ResolvedKey {
    query: String,
    id: Option<String>,
    date: String,
    confirmed: bool,
    account: String,
    tx_type: String,
}

impl ResolvedKey {
    fn from_app(app: &App, q: &str) -> Option<Self> {
        let (rq, tx) = app.shell.resolved.as_ref()?;
        if rq != q {
            return None;
        }
        Some(Self {
            query: rq.clone(),
            id: tx["id"].as_str().map(str::to_owned),
            date: tx["date"].as_str().unwrap_or("").to_owned(),
            confirmed: tx["conf"].as_f64().unwrap_or(0.0) > 0.0,
            account: tx["account"].as_str().unwrap_or("").to_owned(),
            tx_type: tx["type"].as_str().unwrap_or("").to_owned(),
        })
    }

    fn matches(cached: Option<&Self>, app: &App, q: &str) -> bool {
        let live = app.shell.resolved.as_ref().filter(|(rq, _)| rq == q);
        match (cached, live) {
            (None, None) => true,
            (Some(c), Some((rq, tx))) => {
                c.query == *rq
                    && c.id.as_deref() == tx["id"].as_str()
                    && c.date == tx["date"].as_str().unwrap_or("")
                    && c.confirmed == (tx["conf"].as_f64().unwrap_or(0.0) > 0.0)
                    && c.account == tx["account"].as_str().unwrap_or("")
                    && c.tx_type == tx["type"].as_str().unwrap_or("")
            }
            _ => false,
        }
    }
}

type BadgesKey = Option<(bool, usize, bool)>;

fn badges_key(app: &App) -> BadgesKey {
    app.badges.as_ref().map(|b| {
        (
            b.total() > 0.0,
            b.total() as usize,
            b.journals_needs_processing,
        )
    })
}

struct ResultsKey {
    query: String,
    lang: crate::i18n::Lang,
    developer_tools: bool,
    ai_features: bool,
    badges: BadgesKey,
    snap: Option<u64>,
    resolved: Option<ResolvedKey>,
}

impl ResultsKey {
    fn from_app(app: &App, q: &str, lang: crate::i18n::Lang) -> Self {
        Self {
            query: q.to_owned(),
            lang,
            developer_tools: app.prefs.developer_tools,
            ai_features: app.prefs.ai_features,
            badges: badges_key(app),
            snap: app.snapshot().map(|s| s.rev),
            resolved: ResolvedKey::from_app(app, q),
        }
    }

    fn matches(&self, app: &App, q: &str, lang: crate::i18n::Lang) -> bool {
        self.query == q
            && self.lang == lang
            && self.developer_tools == app.prefs.developer_tools
            && self.ai_features == app.prefs.ai_features
            && self.badges == badges_key(app)
            && self.snap != Some(0)
            && self.snap == app.snapshot().map(|s| s.rev)
            && ResolvedKey::matches(self.resolved.as_ref(), app, q)
    }
}

/// Cached ranked results for the current query and app state; cleared on book reset/lock.
#[derive(Default)]
pub(super) struct ResultsCache {
    next_version: u64,
    entry: Option<(ResultsKey, CachedResults)>,
    #[cfg(test)]
    results_rebuilds: usize,
    #[cfg(test)]
    wallet_index_builds: usize,
}

impl ResultsCache {
    pub(super) fn clear(&mut self) {
        self.entry = None;
    }
}

fn build_rows(items: &[Item]) -> Vec<ResultRow> {
    let mut rows = Vec::with_capacity(items.len() + 8);
    for (i, item) in items.iter().enumerate() {
        if i == 0 || items[i - 1].group != item.group {
            rows.push(ResultRow::Heading(item.group));
        }
        rows.push(ResultRow::Option(i));
    }
    rows
}

fn cached_results(app: &App) -> CachedResults {
    let q = app.shell.search.text.trim();
    let lang = crate::i18n::lang();
    if let Some((key, cached)) = app.shell.search_cache.borrow().entry.as_ref()
        && key.matches(app, q, lang)
    {
        return cached.clone();
    }

    let palette_key = (lang, app.prefs.developer_tools, app.prefs.ai_features);
    {
        let mut slot = app.shell.palette.borrow_mut();
        if slot.as_ref().is_none_or(|p| p.key != palette_key) {
            *slot = Some(Palette::new(app, palette_key));
        }
    }

    let (items, rows, built_wallets) = if q.is_empty() {
        let slot = app.shell.palette.borrow();
        let palette = slot.as_ref().unwrap();
        (
            Rc::clone(&palette.launcher),
            Rc::clone(&palette.launcher_rows),
            false,
        )
    } else {
        let terms: Vec<String> = q
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut scored: Vec<(u32, Item)> = Vec::new();
        let mut push = |s: u32, it: Item| {
            if s > 0 {
                scored.push((s, it));
            }
        };
        {
            let slot = app.shell.palette.borrow();
            let palette = slot.as_ref().unwrap();
            for (hay, entry) in &palette.actions {
                push(score_lowercase(hay, &terms), entry.clone());
            }
            for (fields, entry) in &palette.entries {
                let rank = fields
                    .iter()
                    .map(|f| score_lowercase(f, &terms))
                    .max()
                    .unwrap_or_default();
                if rank > 0 {
                    push(rank, entry.clone());
                }
            }
        }
        if let Some(b) = &app.badges {
            if b.total() > 0.0 {
                let n = b.total() as usize;
                let title = t("search:review.queue.title");
                let sub = tc("search:review.queue.subtitle", n, &[]);
                push(
                    score(&format!("{title} {sub}"), &terms),
                    item(
                        Group::Review,
                        &title,
                        Some(sub),
                        None,
                        &I::SHIELD_ALERT,
                        Action::Nav("/review".into()),
                    ),
                );
            }
            if b.journals_needs_processing {
                let title = t("search:review.journals.title");
                let sub = t("search:review.journals.subtitle");
                push(
                    score(&format!("{title} {sub}"), &terms),
                    item(
                        Group::Review,
                        &title,
                        Some(sub),
                        None,
                        &I::CLIPBOARD_LIST,
                        Action::ProcessJournals,
                    ),
                );
            }
        }
        let mut built_wallets = false;
        if let Some(snap) = app.snapshot() {
            {
                let mut wslot = snap.wallet_search.borrow_mut();
                if wslot.as_ref().is_none_or(|w| w.lang != lang) {
                    *wslot = Some(WalletIndex::build(snap, lang));
                    built_wallets = true;
                }
                let wallets = wslot.as_ref().unwrap();
                for (fields, entry) in &wallets.entries {
                    let s = fields
                        .iter()
                        .map(|f| score_lowercase(f, &terms))
                        .max()
                        .unwrap_or(0);
                    if s > 0 {
                        push(s, entry.clone());
                    }
                }
            }
            let index = snap.search.get_or_init(|| TransactionIndex::new(snap));
            for (s, i) in index.best(&terms) {
                let tx = snap
                    .txs
                    .get(i)
                    .unwrap_or_else(|| &snap.activity_txs[i - snap.txs.len()]);
                let label = if !tx.counter.is_empty() {
                    tx.counter.clone()
                } else if !tx.account.is_empty() {
                    tx.account.clone()
                } else {
                    crate::format::compact_id(&tx.external_id)
                };
                let detail = format!(
                    "{} · {} · {}",
                    crate::format::tx_date(&tx.date, tx.conf > 0.0),
                    tx.tx_type,
                    crate::format::btc(tx.amount_sat / 1e8, 8, true)
                );
                scored.push((
                    s,
                    item(
                        Group::Transactions,
                        &label,
                        Some(detail),
                        None,
                        &I::ARROW_LEFT_RIGHT,
                        Action::Nav(format!("/transactions?tx={}", tx.id)),
                    ),
                ));
            }
        }
        if let Some((rq, tx)) = &app.shell.resolved
            && rq == q
            && let Some(id) = tx["id"].as_str()
        {
            // appSearch.ts `resolvedTransactionResults`: these two strings are hard-coded
            // English in the web, not in the bundles.
            let date = crate::format::tx_date(
                tx["date"].as_str().unwrap_or(""),
                tx["conf"].as_f64().unwrap_or(0.0) > 0.0,
            );
            let detail = [
                "Exact txid match",
                tx["account"].as_str().unwrap_or(""),
                tx["type"].as_str().unwrap_or(""),
                &date,
            ]
            .iter()
            .filter(|p| !p.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ");
            scored.push((
                100,
                item(
                    Group::Transactions,
                    "Open exact transaction",
                    Some(detail),
                    None,
                    &I::ARROW_LEFT_RIGHT,
                    Action::Nav(format!("/transactions?tx={id}")),
                ),
            ));
        }
        scored.sort_by(|a, b| a.1.group.rank().cmp(&b.1.group.rank()).then(b.0.cmp(&a.0)));
        let items: Vec<Item> = scored.into_iter().map(|(_, i)| i).collect();
        let rows = build_rows(&items);
        (Rc::new(items), Rc::new(rows), built_wallets)
    };

    let mut cache = app.shell.search_cache.borrow_mut();
    cache.next_version = cache.next_version.wrapping_add(1).max(1);
    #[cfg(test)]
    {
        cache.results_rebuilds += 1;
        if built_wallets {
            cache.wallet_index_builds += 1;
        }
    }
    #[cfg(not(test))]
    let _ = built_wallets;
    let cached = CachedResults {
        version: cache.next_version,
        items,
        rows,
    };
    cache.entry = Some((ResultsKey::from_app(app, q, lang), cached.clone()));
    cached
}

#[cfg(test)]
pub fn results(app: &App) -> Vec<Item> {
    (*cached_results(app).items).clone()
}

/// `chrome:routeMeta.<id>` for the palette's placeholder and label on each route: AppShell's
/// `ROUTE_META`, the first prefix the path starts with.
pub(crate) fn route_meta(path: &str) -> Option<&'static str> {
    const META: [(&str, &str); 23] = [
        ("/activity", "activity"),
        ("/connections/", "walletDetail"),
        ("/connections", "wallets"),
        ("/books/", "booksOverview"),
        ("/books", "books"),
        ("/journals", "ledger"),
        ("/imports", "imports"),
        ("/egress", "egress"),
        ("/logs", "logs"),
        ("/settings", "settings"),
        ("/reports", "reports"),
        ("/chain-analysis", "chainAnalysis"),
        ("/privacy-mirror", "privacyMirror"),
        ("/key-exposure", "keyExposure"),
        ("/exit-tax", "exitTax"),
        ("/source-of-funds", "sourceOfFunds"),
        ("/review", "review"),
        ("/reconcile", "reconcile"),
        ("/custody-gaps", "custodyGaps"),
        ("/transfers", "swaps"),
        ("/transactions", "transactions"),
        ("/assistant", "assistant"),
        ("/overview", "overview"),
    ];
    META.iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map(|(_, id)| *id)
}

pub fn run(app: &mut App, action: Action) {
    app.shell.popup = None;
    match action {
        Action::Nav(href) => go(app, &href),
        Action::Refresh => app.refresh_book_from_title_bar(false),
        Action::FullRescan => app.refresh_book_from_title_bar(true),
        // As from the app menu: the connection dialog opens once Connections shows.
        Action::AddWallet => crate::native::intent::add_wallet(app),
        Action::ProcessJournals => app.process_journals(),
        Action::Lock => super::overlays::lock(app),
        Action::Settings => app.shell.settings_open = true,
    }
}

/// How long typing must pause before a txid-shaped query is looked up (a typed txid would
/// otherwise send one lookup per character from the 12th on).
pub const RESOLVE_DEBOUNCE: f64 = 0.25;

fn on_change(s: &mut App, tx: &mut Tx) {
    s.shell.search_sel = 0;
    tx.scroll_to_instant("sh-search-scroll", 0.0, 0.0);
    let q = s.shell.search.text.trim().to_owned();
    let known = s.shell.resolving.as_ref().is_some_and(|(r, _)| *r == q)
        || s.shell.resolved.as_ref().is_some_and(|r| r.0 == q);
    s.shell.resolve_due =
        (looks_like_txid(&q) && !known).then_some((q, s.clock + RESOLVE_DEBOUNCE));
}

/// Every frame: sends the lookup once typing paused (`ui.transactions.resolve`, a local read).
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some((q, at)) = app.shell.resolve_due.clone() else {
        return false;
    };
    if app.clock < at {
        tx.wake_after(std::time::Duration::from_secs_f64(
            (at - app.clock).max(0.01),
        ));
        return false;
    }
    app.shell.resolve_due = None;
    if app.shell.search.text.trim() != q {
        return false;
    }
    let ticket = app.send_ticket(
        "ui.transactions.resolve",
        json!({"query": q}),
        "shell.resolve",
    );
    app.shell.resolving = Some((q, ticket));
    false
}

/// A lookup's answer, taken only when it answers the newest lookup: an answer for a superseded
/// query (a shorter prefix, say) is dropped, whatever order the daemon answers in.
pub fn on_resolve(app: &mut App, r: &Reply) {
    let current = app
        .shell
        .resolving
        .as_ref()
        .is_some_and(|(_, ticket)| ticket.answers(app));
    if !current {
        return;
    }
    let Some((q, _)) = app.shell.resolving.take() else {
        return;
    };
    let tx = if r.error.is_some() {
        Value::Null
    } else {
        r.data.get("transaction").cloned().unwrap_or(Value::Null)
    };
    app.shell.resolved = Some((q, tx));
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Down | Key::Up => {
            let n = cached_results(s).items.len();
            if n == 0 {
                return false;
            }
            let step = if ev.key == Key::Down { 1 } else { n - 1 };
            s.shell.search_sel = (s.shell.search_sel + step) % n;
            tx.scroll_into_view(format!("sh-search-{}", s.shell.search_sel));
        }
        Key::Enter => {
            let action = cached_results(s)
                .items
                .get(s.shell.search_sel)
                .map(|it| it.action.clone());
            if let Some(action) = action {
                run(s, action);
            }
        }
        Key::Escape => s.shell.popup = None,
        _ => return false,
    }
    true
}

pub fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    if app.shell.popup != Some(Popup::Search) {
        return;
    }
    let k = tk.kit();
    let (placeholder, label) = match route_meta(app.route.path()) {
        Some(id) => (
            t(&format!("chrome:routeMeta.{id}.placeholder")),
            t(&format!("chrome:routeMeta.{id}.label")),
        ),
        None => (
            t("chrome:shell.fallback.placeholder"),
            t("chrome:shell.fallback.label"),
        ),
    };
    let input = TextInput::new(&app.shell.search)
        .placeholder(placeholder)
        .label(label.clone())
        .plain()
        .height(tk.r(3.0))
        .text_style(tk.tbase(400.0))
        .on_edit(|s: &mut App| &mut s.shell.search)
        .on_change(on_change)
        .on_key(on_key)
        .build(&k)
        .key("sh-search-input")
        .grow(1.0);
    // `flex h-12 items-center gap-2.5 px-4`: the icon and a `text-base` input, no rule below.
    let head = row()
        .w_full()
        .h(tk.r(3.0))
        .px(tk.r(1.0))
        .gap(tk.r(0.625))
        .center_y()
        .child(ic(&I::SEARCH, tk.r(1.0), tk.muted_fg))
        .child(input);
    let cached = cached_results(app);
    let items = &cached.items;
    let sel = app.shell.search_sel.min(items.len().saturating_sub(1));
    // `min-h-0 flex-1 overflow-y-auto px-2 pb-2`; groups `not-first:mt-2`.
    let mut list = col()
        .key("sh-search-list")
        .w_full()
        .px(tk.r(0.5))
        .pb(tk.r(0.5))
        .role("listbox");
    if items.is_empty() {
        list = list.child(
            col()
                .w_full()
                .py(tk.r(2.5))
                .items_center()
                .gap(tk.r(0.25))
                .child(
                    text(t("chrome:shell.searchNoMatches"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                )
                .child(
                    text(t("chrome:shell.searchPrompt"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    // A broad query can match nearly every setting and wallet. Build only
    // the visible options, keeping the complete ranking for keyboard navigation.
    if items.len() > 48 {
        let theme = tk.clone();
        let rows = Rc::clone(&cached.rows);
        let keys = Rc::clone(&cached.rows);
        let items_rc = Rc::clone(&cached.items);
        let version = cached.version;
        let lang = crate::i18n::lang();
        list = list
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                rows.len(),
                tk.r(2.0),
                move |_: &App, i| match keys[i] {
                    ResultRow::Heading(group) => format!("sh-search-group-{group:?}").into(),
                    ResultRow::Option(index) => format!("sh-search-{index}").into(),
                },
                move |_: &App, i| match rows[i] {
                    ResultRow::Heading(group) => rune::memo(
                        format!("sh-search-h-{group:?}"),
                        (version, i == 0, theme.dark, theme.rem.to_bits(), lang),
                        || heading(&theme, group, i == 0),
                    ),
                    ResultRow::Option(index) => rune::memo(
                        format!("sh-search-o-{index}"),
                        (version, index == sel, theme.dark, theme.rem.to_bits(), lang),
                        || option(&theme, &items_rc[index], index, sel),
                    ),
                },
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.5, 0.25);
    } else {
        for (i, item) in items.iter().enumerate() {
            if i == 0 || items[i - 1].group != item.group {
                list = list.child(heading(tk, item.group, i == 0));
            }
            list = list.child(option(tk, item, i, sel).key(format!("sh-search-{i}")));
        }
    }
    // `--kb-window-top-inset` (the macOS title bar) + `--kb-dialog-top` = max(1 rem, 8 vh);
    // `--kb-dialog-max-h` is what the window leaves.
    let win_h = if app.shell.window_h > 0.0 {
        app.shell.window_h
    } else {
        900.0
    };
    let top = super::dialog_top(tk, win_h);
    let dialog_max = (win_h - top - tk.r(1.0)).max(tk.r(10.0));
    // `w-full max-w-[36rem]` in the `px-4` column: what the window leaves, at most 36 rem.
    let win_w = if app.shell.window_w > 0.0 {
        app.shell.window_w
    } else {
        1440.0
    };
    let width = (win_w - tk.r(2.0)).min(tk.r(36.0)).max(0.0);
    let dialog = super::glass_dialog(
        tk,
        col()
            .key("sh-search-dialog")
            .w(width)
            .role("dialog")
            .label(label)
            .child(head)
            // An auto-height dialog: the list's own cap is what the window leaves under the head.
            .child(
                col()
                    .key("sh-search-scroll")
                    .w_full()
                    .max_h(dialog_max - tk.r(3.0) - 2.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            ),
    )
    .clip_rounded(tk.r(1.0))
    .modal(true, |s: &mut App| s.shell.popup = None);
    layer.push(
        super::window_backdrop("sh-search-backdrop", tk.glass_backdrop)
            .on_press(|s: &mut App| s.shell.popup = None),
    );
    layer.push(super::centered(dialog, win_w, width, top));
}

#[derive(Clone, Copy)]
enum ResultRow {
    Heading(Group),
    Option(usize),
}

fn heading(tk: &Tk, group: Group, first: bool) -> El {
    // `px-2.5 pt-1.5 pb-1 text-xs font-medium text-muted-foreground`
    row()
        .w_full()
        .mt(if first { 0.0 } else { tk.r(0.5) })
        .px(tk.r(0.625))
        .pt(tk.r(0.375))
        .pb(tk.r(0.25))
        .child(text(group.heading()).font(tk.txs(500.0)).color(tk.muted_fg))
}

fn option(tk: &Tk, it: &Item, i: usize, sel: usize) -> El {
    let action = it.action.clone();
    let active = i == sel;
    // `flex min-h-8 items-center gap-2.5 rounded-lg px-2.5 py-1 text-sm`: icon, title, the
    // detail inline (`max-w-[45%] text-xs`), then the shortcut `Kbd`.
    let title_attr = match &it.detail {
        Some(d) => format!("{} — {d}", it.label),
        None => it.label.clone(),
    };
    let mut r = row()
        .w_full()
        .min_h(tk.r(2.0))
        .px(tk.r(0.625))
        .py(tk.r(0.25))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.5))
        .fill(if active {
            tk.accent
        } else {
            Color::TRANSPARENT
        })
        .role("option")
        .checked(active)
        .label(it.label.clone())
        .help(title_attr)
        .on_press(move |s: &mut App| run(s, action.clone()))
        .on_hover(move |s: &mut App| s.shell.search_sel = i)
        .child(ic(it.icon, tk.r(1.0), tk.muted_fg))
        .child(
            text(it.label.clone())
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        );
    if let Some(d) = &it.detail {
        r = r.child(
            text(d.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate()
                .max_w(tk.r(36.0) * 0.45),
        );
    }
    if let Some(sc) = &it.shortcut {
        r = r.child(
            row()
                .h(tk.r(1.25))
                .min_w(tk.r(1.25))
                .px(tk.r(0.25))
                .center()
                .radius(tk.r(0.25))
                .fill(tk.fg.alpha(0.06))
                .child(
                    text(sc.clone())
                        .font(tk.tkbd().tracking(tk.r(0.75) * 0.025))
                        .color(tk.muted_fg),
                ),
        );
    }
    r
}

/// A page result's icon (`iconKey` in search/appSearch.ts through ShellSearch's icon map).
fn page_icon(href: &str) -> &'static Icon {
    match href {
        "/overview" => &I::GAUGE,
        "/transactions" | "/transfers" | "/chain-analysis" | "/custody-gaps" => {
            &I::ARROW_LEFT_RIGHT
        }
        "/connections" => &I::WALLET,
        "/books" => &I::BOOK_OPEN,
        "/source-of-funds" | "/review" | "/egress" => &I::SHIELD_ALERT,
        "/journals" => &I::CLIPBOARD_LIST,
        "/reports" | "/exit-tax" => &I::CHART_COLUMN,
        "/settings" => &I::SETTINGS,
        "/logs" | "/diagnostics" => &I::SQUARE_TERMINAL,
        "/assistant" => &I::MESSAGE_SQUARE_TEXT,
        "/key-exposure" => &I::KEY_ROUND,
        _ => &I::SEARCH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Load, model::Snapshot};

    #[test]
    fn broad_query_can_reveal_the_last_hit_and_restart_at_the_top() {
        let size = (920.0, 500.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "search",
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
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("e");
        });
        let last = results(&rt.state).len() - 1;
        assert!(last >= 48);
        let key = format!("sh-search-{last}");
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.find("sh-search-0").is_some());
        assert!(rt.find(&key).is_none());
        rt.update(|a, tx| {
            on_key(
                a,
                &KeyEvent {
                    key: Key::Up,
                    mods: Default::default(),
                },
                tx,
            );
        });
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.shell.search_sel, last);
        assert!(rt.find(&key).is_some());
        rt.update(|a, tx| {
            a.shell.search = rune::TextEdit::new("a");
            on_change(a, tx);
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.shell.search_sel, 0);
        assert!(rt.find("sh-search-0").is_some());
        assert_eq!(rt.scroll_offset_f64("sh-search-scroll").unwrap().1, 0.0);
    }

    #[test]
    fn cached_pages_follow_language_and_visibility_changes() {
        let mut app = crate::app::tests::quiet_app();
        let original = crate::i18n::lang();
        let page = |a: &App, href: &str| {
            results(a)
                .into_iter()
                .find(|it| {
                    it.group == Group::Pages
                        && matches!(&it.action, Action::Nav(url) if url == href)
                })
                .map(|it| it.label)
        };
        app.shell.search = rune::TextEdit::new("overview");
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let english = page(&app, "/overview").unwrap();
        crate::i18n::set_lang(crate::i18n::Lang::De);
        let german = page(&app, "/overview").unwrap();
        crate::i18n::set_lang(original);
        assert_ne!(english, german);
        app.shell.search = rune::TextEdit::new("assistant");
        app.prefs.ai_features = true;
        assert!(page(&app, "/assistant").is_some());
        app.prefs.ai_features = false;
        assert!(page(&app, "/assistant").is_none());
    }

    #[test]
    fn search_ranks_before_limiting_and_refreshes_for_an_equal_length_snapshot() {
        let mut app = crate::app::tests::quiet_app();
        app.shell.search = rune::TextEdit::new("ÖL");
        let snapshot = |label: &str| {
            let mut rows: Vec<_> = (0..10)
                .map(|i| json!({"id":i.to_string(), "counter":format!("Shop Öl {i}")}))
                .collect();
            rows.push(json!({"id":"first", "counter":label}));
            Load::Ready(
                Snapshot::parse(&json!({
                    "txs":[{"id":"0", "counter":"Recent Öl"}],
                    "activityTxs":rows,
                }))
                .unwrap(),
            )
        };
        let labels = |a: &App| {
            results(a)
                .into_iter()
                .filter(|i| i.group == Group::Transactions)
                .map(|i| i.label)
                .collect::<Vec<_>>()
        };
        app.overview = snapshot("Öl");
        let matches = labels(&app);
        assert_eq!(matches.len(), 8);
        assert_eq!(&matches[..3], ["Öl", "Recent Öl", "Shop Öl 1"]);
        assert_eq!(matches[7], "Shop Öl 6");
        app.overview = snapshot("Water");
        assert_eq!(labels(&app)[0], "Recent Öl");
        app.reset_book_state();
        assert!(labels(&app).is_empty());
    }

    #[test]
    fn hover_and_scroll_reuse_cached_results_and_wallet_aliases_while_mutations_invalidate() {
        let size = (920.0, 500.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "search-cache",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let original = crate::i18n::lang();
        crate::i18n::set_lang(crate::i18n::Lang::En);

        let wallets: Vec<_> = (0..60)
            .map(|i| {
                json!({
                    "id": format!("w{i}"),
                    "label": format!("Atlas Vault {i}"),
                    "kind": "descriptor",
                    "status": "ok",
                    "balance": 0.25 + i as f64 * 0.01,
                    "chain": "bitcoin",
                    "network": "mainnet"
                })
            })
            .collect();
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.overview = Load::Ready(Snapshot::parse(&json!({ "connections": wallets })).unwrap());
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("e");
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let builds_after_open = rt.state.shell.search_cache.borrow().results_rebuilds;
        let wallet_builds_after_open = rt.state.shell.search_cache.borrow().wallet_index_builds;
        assert_eq!(wallet_builds_after_open, 1);

        // Hover / selection moves and scrolling must NOT re-rank results or rebuild wallet aliases.
        for sel in [1usize, 3, 2, 0] {
            rt.update(|a, _| a.shell.search_sel = sel);
            rt.frame(1.0 / 60.0);
        }
        rt.update(|a, tx| {
            on_key(
                a,
                &KeyEvent {
                    key: Key::Down,
                    mods: Default::default(),
                },
                tx,
            );
            on_key(
                a,
                &KeyEvent {
                    key: Key::Up,
                    mods: Default::default(),
                },
                tx,
            );
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            rt.state.shell.search_cache.borrow().results_rebuilds,
            builds_after_open,
            "hover and keyboard navigation must reuse cached results"
        );
        assert_eq!(
            rt.state.shell.search_cache.borrow().wallet_index_builds,
            wallet_builds_after_open,
            "hover and scroll must not rebuild wallet aliases"
        );

        // Typing a second query reuses the same snapshot's WalletIndex without rebuilding aliases.
        rt.update(|a, tx| {
            a.shell.search = rune::TextEdit::new("atlas");
            on_change(a, tx);
        });
        rt.frame(1.0 / 60.0);
        assert_eq!(
            rt.state.shell.search_cache.borrow().wallet_index_builds,
            wallet_builds_after_open,
            "new query on same snapshot/language must reuse WalletIndex"
        );
        assert_eq!(
            rt.state.shell.search_cache.borrow().results_rebuilds,
            builds_after_open + 1
        );

        // Invalidation on live badge change (review queue & journals).
        rt.update(|a, _| {
            a.shell.search = rune::TextEdit::new("review");
            a.badges = Some(crate::model::Badges {
                quarantine: Some(3.0),
                ..Default::default()
            });
        });
        assert!(results(&rt.state).iter().any(|i| i.group == Group::Review));
        rt.update(|a, _| {
            a.badges = Some(crate::model::Badges {
                journals_needs_processing: true,
                ..Default::default()
            });
            a.shell.search = rune::TextEdit::new("journal");
        });
        assert!(
            results(&rt.state).iter().any(|i| {
                i.group == Group::Review && matches!(i.action, Action::ProcessJournals)
            })
        );

        // Invalidation on resolved txid arrival and change.
        let txid = "0123456789abcdef0123456789abcdef";
        rt.update(|a, _| {
            a.shell.search = rune::TextEdit::new(txid);
        });
        assert!(
            !results(&rt.state)
                .iter()
                .any(|i| i.label == "Open exact transaction")
        );
        rt.update(|a, _| {
            a.shell.resolved = Some((
                txid.into(),
                json!({
                    "id": "tx-exact-1",
                    "date": "2025-04-01",
                    "conf": 6,
                    "account": "Atlas Vault 0",
                    "type": "Receive"
                }),
            ));
        });
        let resolved_hit = results(&rt.state)
            .into_iter()
            .find(|i| i.label == "Open exact transaction")
            .expect("resolved txid should appear after live resolution");
        assert!(matches!(
            resolved_hit.action,
            Action::Nav(ref u) if u == "/transactions?tx=tx-exact-1"
        ));

        // Invalidation on developer_tools visibility and language change.
        rt.update(|a, _| {
            a.shell.search = rune::TextEdit::new("lightning");
            a.prefs.developer_tools = false;
        });
        assert!(
            !results(&rt.state).iter().any(
                |i| matches!(&i.action, Action::Nav(u) if u.starts_with("/settings/lightning"))
            )
        );
        rt.update(|a, _| a.prefs.developer_tools = true);
        assert!(
            results(&rt.state).iter().any(
                |i| matches!(&i.action, Action::Nav(u) if u.starts_with("/settings/lightning"))
            )
        );

        let before_lang_wallets = rt.state.shell.search_cache.borrow().wallet_index_builds;
        crate::i18n::set_lang(crate::i18n::Lang::De);
        let de_wallets = results(&rt.state);
        assert!(
            rt.state.shell.search_cache.borrow().wallet_index_builds > before_lang_wallets,
            "language switch must rebuild localized wallet aliases"
        );
        let _ = de_wallets;
        crate::i18n::set_lang(original);
    }

    #[test]
    fn broad_queries_keep_virtual_keys_headings_labels_and_actions_accurate() {
        let size = (920.0, 500.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "search-two-broad",
            size,
            crate::app::tests::quiet_app,
            crate::view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let original = crate::i18n::lang();
        crate::i18n::set_lang(crate::i18n::Lang::En);

        let wallets: Vec<_> = (0..55)
            .map(|i| {
                json!({
                    "id": format!("wallet-{i}"),
                    "label": format!("Alpha Echo Wallet {i}"),
                    "kind": "descriptor",
                    "status": "ok",
                    "balance": 1.0,
                    "chain": "bitcoin",
                    "network": "mainnet"
                })
            })
            .collect();
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.overview = Load::Ready(Snapshot::parse(&json!({ "connections": wallets })).unwrap());
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("e");
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let el_label = |rt: &rune::Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .and_then(|e| e.label.clone())
        };
        let q1_items = results(&rt.state);
        assert!(q1_items.len() > 48);
        assert!(rt.find("sh-search-0").is_some());
        let first_group_1 = q1_items[0].group;
        assert!(
            rt.find(&format!("sh-search-group-{first_group_1:?}"))
                .is_some()
        );
        assert_eq!(
            el_label(&rt, "sh-search-0").as_deref(),
            Some(q1_items[0].label.as_str())
        );

        // Switch to a second broad query "a" and verify headings, labels, virtual keys, and Enter action.
        rt.update(|a, tx| {
            a.shell.search = rune::TextEdit::new("a");
            on_change(a, tx);
        });
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let q2_items = results(&rt.state);
        assert!(q2_items.len() > 48);
        let first_group_2 = q2_items[0].group;
        assert!(
            rt.find(&format!("sh-search-group-{first_group_2:?}"))
                .is_some()
        );
        assert_eq!(
            el_label(&rt, "sh-search-0").as_deref(),
            Some(q2_items[0].label.as_str())
        );

        // Navigate to the first Nav item in query 2 and press Enter to confirm exact action dispatch.
        let nav_idx = q2_items
            .iter()
            .position(|it| matches!(it.action, Action::Nav(_)))
            .expect("broad query 'a' should include a navigable item");
        let expected_href = match &q2_items[nav_idx].action {
            Action::Nav(href) => href.clone(),
            _ => unreachable!(),
        };
        rt.update(|a, tx| {
            for _ in 0..nav_idx {
                on_key(
                    a,
                    &KeyEvent {
                        key: Key::Down,
                        mods: Default::default(),
                    },
                    tx,
                );
            }
        });
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.shell.search_sel, nav_idx);
        assert_eq!(
            el_label(&rt, &format!("sh-search-{nav_idx}")).as_deref(),
            Some(q2_items[nav_idx].label.as_str())
        );
        rt.update(|a, tx| {
            on_key(
                a,
                &KeyEvent {
                    key: Key::Enter,
                    mods: Default::default(),
                },
                tx,
            );
        });
        assert_eq!(rt.state.shell.popup, None);
        if expected_href.starts_with("/settings") {
            assert!(rt.state.shell.settings_open);
        } else {
            assert_eq!(rt.state.route.0, expected_href);
        }
        crate::i18n::set_lang(original);
    }
}
