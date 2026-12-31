//! The ⌘K palette (ShellSearch.tsx + search/appSearch.ts). An empty query shows the launcher
//! ("Go to", "Quick actions"); a typed one ranks pages, actions, settings, wallets, review
//! items and transactions from the snapshot. A pause also searches local records for
//! older notes and tags, exact identifiers or Bitcoin addresses, and for the
//! user's labels of addresses and coins.

use std::cell::Cell;
use std::rc::Rc;

use rune::{Color, El, Icon, Key, KeyEvent, Tx, col, row, text};
use rune_kit::TextInput;
use serde_json::{Value, json};

use super::sidebar::shortcut;
use super::{PAGES, Popup, go};
use crate::app::{App, Reply};
use crate::i18n::{Lang, t, tc};
use crate::icons as I;
use crate::model::Snapshot;
use crate::native::{commands, menu};
use crate::theme::Tk;
use crate::ui::ic;

use crate::wallets::detail::labels::KIND as LABELS;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Command(&'static str),
    Nav(String),
    Transaction(String),
    /// A wallet, open on the address with this index, or on its coins without one.
    Address(String, Option<u32>),
    Refresh,
    AddWallet,
    ProcessJournals,
    Lock,
    CheckMessage,
    Settings,
    FullRescan,
    /// The planned sale the query describes, on Reports.
    PlanSale,
}

/// A palette group: the id selects `chrome:search.group.<id>` for its heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    GoTo,
    QuickActions,
    Actions,
    Pages,
    /// What a sale would cost; it answers the query itself.
    Sale,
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
            Group::Sale => "chrome:search.group.sale",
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
            Group::Sale => 2,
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
    amount: Option<String>,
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
        amount: None,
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

/// How well the lowercased `h` matches every term of the query (0 = no match); prefix matches
/// rank higher.
fn score(h: &str, terms: &[String]) -> u32 {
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
            &[
                "tx",
                "counterparty",
                "account",
                "amount",
                "import",
                "umsätze",
                "zahlungen",
                "buchungen",
                "transaktionen",
            ],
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
        "/reports" => (
            "Reports",
            &[
                "csv",
                "pdf",
                "xlsx",
                "tax",
                "austria",
                "e1kv",
                "steuern",
                "steuerbericht",
                "export",
                "berichte",
            ],
        ),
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
        "/imports" => ("Imports", &["import", "csv", "dateien", "importieren"]),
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
        c.id.clone(),
        format!(
            "{} {} {} {} {}",
            c.label,
            c.kind,
            chain_network,
            c.status,
            if c.deprecated {
                "archived archiviert"
            } else {
                ""
            }
        ),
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

/// Results with the lowercased fields each matches on; a result scores as its best field.
type Entries = Vec<(Vec<String>, Item)>;

fn lowercase(fields: Vec<String>) -> Vec<String> {
    fields.into_iter().map(|f| f.to_lowercase()).collect()
}

/// The wallets of one snapshot in one language (their phrases are localized). Lives on
/// `Snapshot`, so book resets and locks drop it with the snapshot.
#[derive(Clone, Debug)]
pub(crate) struct WalletIndex {
    lang: Lang,
    entries: Entries,
}

impl WalletIndex {
    fn new(snap: &Snapshot, lang: Lang) -> Self {
        let entries = snap
            .connections
            .iter()
            .map(|c| {
                let detail = [
                    match c.kind.as_str() {
                        "address" => t("connections:utxos.column.address"),
                        "descriptor" | "xpub" => {
                            t("connections:detail.connectionDetails.descriptorMaterial")
                        }
                        _ => c.kind.replace('_', " "),
                    },
                    c.network.clone().unwrap_or_default(),
                    if c.deprecated {
                        t("connections:detail.deprecatedBadge")
                    } else {
                        String::new()
                    },
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                (
                    lowercase(wallet_fields(c)),
                    item(
                        Group::Wallets,
                        &c.label,
                        Some(detail),
                        None,
                        &I::WALLET,
                        Action::Nav(format!("/connections/{}", c.id)),
                    ),
                )
            })
            .collect();
        Self { lang, entries }
    }
}

/// Each transaction's lowercased search text with its position in `txs` then `activity_txs`.
/// A transaction in both keeps its recent copy, which has the fuller record. Prepared with
/// large snapshots, otherwise on the first typed search.
#[derive(Clone, Debug)]
pub(crate) struct TransactionIndex(Vec<(usize, String, Option<u64>)>);

/// A bare modern year searches dates. An explicit unit always searches sats.
fn sats(term: &str) -> Option<u64> {
    let lower = term.to_ascii_lowercase();
    if lower.len() == 4 && lower.starts_with("20") {
        return None;
    }
    let number = lower
        .strip_suffix("sats")
        .or_else(|| lower.strip_suffix("sat"))
        .unwrap_or(&lower);
    number
        .trim_end()
        .parse::<i64>()
        .ok()
        .map(i64::unsigned_abs)
        .filter(|n| *n <= 2_100_000_000_000_000)
}

impl TransactionIndex {
    pub(crate) fn new(s: &Snapshot) -> Self {
        let mut seen = std::collections::HashSet::new();
        Self(
            // Activity arrives oldest first. Retain the source index and put
            // the newest matches first, preserving the richer recent records.
            s.txs
                .iter()
                .enumerate()
                .chain(
                    s.activity_txs
                        .iter()
                        .enumerate()
                        .rev()
                        .map(|(i, tx)| (s.txs.len() + i, tx)),
                )
                .filter(|(_, tx)| seen.insert(tx.id.as_str()))
                .map(|(i, tx)| {
                    let hay = format!(
                        "{} {} {} {} {} {} {} {} {} {} {} {} {}",
                        tx.counter,
                        tx.account,
                        tx.tag,
                        tx.tx_type,
                        tx.external_id,
                        tx.note,
                        tx.date,
                        tx.id,
                        tx.tags.join(" "),
                        tx.asset,
                        tx.kind,
                        tx.explorer_id.as_deref().unwrap_or(""),
                        tx.payment_method.as_deref().unwrap_or("")
                    );
                    let sat = tx.moved_sat().unwrap_or(tx.amount_sat);
                    let amount = (matches!(tx.asset.as_str(), "" | "BTC" | "LBTC" | "L-BTC")
                        && sat.fract() == 0.0)
                        .then_some(sat.abs() as u64);
                    (i, hay.to_lowercase(), amount)
                })
                .collect(),
        )
    }

    /// The eight best matches as (score, position): best first, ties in snapshot order.
    fn best(&self, terms: &[String], sats: Option<u64>) -> Vec<(u32, usize)> {
        const LIMIT: usize = 8;
        let mut best: Vec<(u32, usize)> = Vec::with_capacity(LIMIT);
        for (i, hay, amount) in &self.0 {
            let s = if let Some(n) = sats {
                if *amount != Some(n) {
                    continue;
                }
                3 * terms.len() as u32
            } else {
                score(hay, terms)
            };
            if s == 0 {
                continue;
            }
            // Insert after equal scores to preserve snapshot order. Once all eight
            // are full prefix matches no later row can displace one.
            let pos = best.partition_point(|&(n, _)| n >= s);
            if pos < LIMIT {
                best.truncate(LIMIT - 1);
                best.insert(pos, (s, *i));
                if best.len() == LIMIT && best[LIMIT - 1].0 == 3 * terms.len() as u32 {
                    break;
                }
            }
        }
        best
    }
}

/// Actions, pages and settings: they follow the language and which routes show, never the
/// book or the query.
fn fixed_entries(app: &App) -> Entries {
    let mut out = Entries::new();
    // Actions (`search:action.*`): title and subtitle both match.
    let actions: [(&str, Option<String>, &'static Icon, Action); 7] = [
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
        ("check-message", None, &I::FILE_CHECK, Action::CheckMessage),
    ];
    for (id, sc, icon, action) in actions {
        let title = t(&format!("search:action.{id}.title"));
        let subtitle = t(&format!("search:action.{id}.subtitle"));
        out.push((
            vec![format!("{title} {subtitle}").to_lowercase()],
            item(Group::Actions, &title, Some(subtitle), sc, icon, action),
        ));
    }
    let rescan = t("chrome:shell.refreshMenu.fullRescan");
    out.push((
        vec![rescan.to_lowercase()],
        item(
            Group::Actions,
            &rescan,
            None,
            Some(shortcut("R", true)),
            &I::ROTATE_CCW,
            Action::FullRescan,
        ),
    ));
    for (href, key) in PAGES {
        let gated = (super::DEV_LOCKED.contains(href) || super::DEV_HIDDEN.contains(href))
            && !app.prefs.developer_tools;
        if gated || *href == "/diagnostics" || (*href == "/assistant" && !app.prefs.ai_features) {
            continue;
        }
        let title = t(key);
        let sub = page_subtitle(href);
        out.push((
            lowercase(page_fields(href, &title, sub.as_deref())),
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
    // The local page and workflow aliases above keep the richer subtitles.
    for e in menu::ENTRIES.iter().filter(|e| !e.id.is_empty()) {
        if matches!(
            e.id,
            menu::LOCK
                | menu::OPEN_SETTINGS
                | menu::SEARCH
                | menu::REFRESH
                | menu::RESCAN
                | "kassiber:workflow:process-journals"
                | "kassiber:workflow:add-wallet"
        ) || e.id.starts_with("kassiber:navigate:")
        {
            continue;
        }
        let title = e.text.get(app.prefs.lang);
        out.push((
            vec![commands::fields(e, app)],
            item(
                Group::Actions,
                &title,
                None,
                commands::shortcut(e),
                &I::SETTINGS,
                Action::Command(e.id),
            ),
        ));
    }
    // Sections and one result per setting (`settingsResults`); a setting opens its row.
    for r in crate::settings::search::results(app) {
        out.push((
            vec![format!("{} {} {}", r.title, r.subtitle, r.keywords).to_lowercase()],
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
    out
}

/// Explicit prefixes only consume a whole word. "tx…" identifiers stay searchable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Transactions,
    Wallets,
    Pages,
}

fn query(q: &str) -> (Filter, &str) {
    if let Some(page) = q.strip_prefix('>') {
        return (Filter::Pages, page.trim());
    }
    if let Some((word, rest)) = q.split_once(char::is_whitespace) {
        if word.eq_ignore_ascii_case("tx") {
            return (Filter::Transactions, rest.trim());
        }
        if word.eq_ignore_ascii_case("wallet") {
            return (Filter::Wallets, rest.trim());
        }
    }
    (Filter::All, q)
}

fn transaction(tx: &crate::model::Tx, terms: &[String]) -> Item {
    let ty = crate::overview::l10n::transaction_type(&tx.tx_type);
    let date = crate::format::tx_date(&tx.date, tx.conf > 0.);
    let id = crate::format::compact_id(if tx.external_id.is_empty() {
        &tx.id
    } else {
        &tx.external_id
    });
    let matches = |v: &str| {
        let v = v.to_lowercase();
        terms.iter().any(|term| v.contains(term))
    };
    // A move's counter is the daemon's name for its fee ("Transfer fee - BTC -> BTC"), not a
    // counterparty.
    let moved = tx.moved_sat();
    let label = [&tx.counter, &tx.note, &ty, &id]
        .into_iter()
        .skip(usize::from(moved.is_some()))
        .find(|s| !s.is_empty())
        .unwrap_or(&id);
    let hit = std::iter::once(&tx.note)
        .chain(tx.tags.iter())
        .chain([&tx.tag, &tx.external_id, &tx.id])
        .find(|v| *v != label && matches(v))
        .map(|v| {
            if v == &tx.external_id || v == &tx.id {
                crate::format::compact_id(v)
            } else {
                v.clone()
            }
        })
        .unwrap_or_default();
    let detail = unique(
        [date, tx.account.clone(), hit, ty.clone()]
            .into_iter()
            .filter(|v| v != label),
    )
    .join(" · ");
    let mut row = item(
        Group::Transactions,
        label,
        Some(detail),
        None,
        &I::ARROW_LEFT_RIGHT,
        Action::Transaction(tx.id.clone()),
    );
    row.amount = Some(match tx.asset.as_str() {
        "" | "BTC" | "LBTC" | "L-BTC" => {
            let value = match moved {
                Some(sat) => {
                    let v = crate::format::signed_msat_btc((sat.abs() * 1000.).round() as i128);
                    v.trim_start_matches("+ ").to_owned()
                }
                None => crate::format::signed_msat_btc((tx.amount_sat * 1000.).round() as i128),
            };
            if tx.asset.starts_with('L') {
                value.replace('₿', "L-BTC")
            } else {
                value
            }
        }
        asset => asset.to_owned(),
    });
    row
}

/// A labelled address opens its wallet there, a labelled coin the transaction that made it.
fn labelled(row: &Value, c: &crate::model::Connection) -> Item {
    let reference = crate::format::compact_id(row["ref"].as_str().unwrap_or_default());
    let index = row["index"].as_u64().and_then(|i| u32::try_from(i).ok());
    let action = match row["transaction"].as_str() {
        Some(id) => Action::Transaction(id.to_owned()),
        None => Action::Address(c.id.clone(), index),
    };
    item(
        Group::Wallets,
        row["label"].as_str().unwrap_or_default(),
        Some(format!("{} · {reference}", c.label)),
        None,
        &I::TAG,
        action,
    )
}

fn ranked(app: &App, raw: &str, fixed: &Entries, lookup: Option<&Lookup>) -> Vec<Item> {
    let (filter, q) = query(raw);
    let extra = lookup.map_or(&[][..], |v| v.rows.as_slice());
    let resolved = lookup.and_then(|v| v.resolved.as_ref());
    let lower = q.to_lowercase();
    let terms: Vec<String> = lower.split_whitespace().map(str::to_owned).collect();
    let mut scored: Vec<(u32, Item)> = Vec::new();
    let mut hit = |fields: &[String], it: &Item| {
        let s = if it.label.to_lowercase() == lower {
            120
        } else if filter == Filter::Pages && terms.is_empty() {
            1
        } else {
            fields.iter().map(|f| score(f, &terms)).max().unwrap_or(0)
        };
        if s > 0 {
            scored.push((s, it.clone()));
        }
    };
    for (fields, it) in fixed {
        hit(fields, it);
    }
    if let Some(b) = &app.badges {
        if b.total() > 0.0 {
            let n = b.total() as usize;
            let title = t("search:review.queue.title");
            let sub = tc("search:review.queue.subtitle", n, &[]);
            hit(
                &[format!("{title} {sub}").to_lowercase()],
                &item(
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
            hit(
                &[format!("{title} {sub}").to_lowercase()],
                &item(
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
    let show_book = !app.locked && !app.prefs.hide_sensitive();
    if show_book && let Some(snap) = app.snapshot() {
        if matches!(filter, Filter::All | Filter::Wallets) {
            let lang = crate::i18n::lang();
            let mut slot = snap.wallet_search.borrow_mut();
            let wallets = slot.take().filter(|w| w.lang == lang);
            let wallets = slot.insert(wallets.unwrap_or_else(|| WalletIndex::new(snap, lang)));
            for (fields, it) in &wallets.entries {
                hit(fields, it);
            }
        }
        if matches!(filter, Filter::All | Filter::Transactions) {
            let index = snap.search.get_or_init(|| TransactionIndex::new(snap));
            for (s, i) in index.best(&terms, sats(q)) {
                let tx = snap
                    .txs
                    .get(i)
                    .unwrap_or_else(|| &snap.activity_txs[i - snap.txs.len()]);
                let tx = extra.iter().find(|row| row.id == tx.id).unwrap_or(tx);
                if !tx.id.is_empty() {
                    let exact =
                        tx.id.eq_ignore_ascii_case(q) || tx.external_id.eq_ignore_ascii_case(q);
                    scored.push((if exact { 150 } else { s }, transaction(tx, &terms)));
                }
            }
        }
    }
    if show_book {
        for tx in extra {
            if tx.id.is_empty()
                || scored
                    .iter()
                    .any(|(_, it)| matches!(&it.action,Action::Transaction(id) if id==&tx.id))
            {
                continue;
            }
            scored.push((3 * terms.len() as u32, transaction(tx, &terms)));
        }
    }
    if show_book
        && let Some(tx) = resolved
        && let Some(id) = tx["id"].as_str().filter(|id| !id.is_empty())
        && !scored
            .iter()
            .any(|(_, it)| matches!(&it.action,Action::Transaction(v) if v==id))
    {
        let date = crate::format::tx_date(
            tx["date"].as_str().unwrap_or(""),
            tx["conf"].as_f64().unwrap_or(0.0) > 0.0,
        );
        let detail = [
            &t("search:exactTransaction.detail"),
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
                &t("search:exactTransaction.title"),
                Some(detail),
                None,
                &I::ARROW_LEFT_RIGHT,
                Action::Transaction(id.to_owned()),
            ),
        ));
    }
    if show_book
        && let Some(snapshot) = app.snapshot()
        && let Some(lookup) = lookup.filter(|v| !v.wallet_ids.is_empty())
    {
        for c in &snapshot.connections {
            if !lookup.wallet_ids.contains(&c.id) {
                continue;
            }
            let href = format!("/connections/{}", c.id);
            scored.retain(|(_, it)| !matches!(&it.action, Action::Nav(path) if path == &href));
            scored.push((
                150,
                item(
                    Group::Wallets,
                    &c.label,
                    Some(q.to_owned()),
                    None,
                    &I::WALLET,
                    Action::Nav(href),
                ),
            ));
        }
    }
    if show_book
        && let Some(snapshot) = app.snapshot()
        && let Some(lookup) = lookup
    {
        for row in &lookup.labels {
            let wallet = |c: &&crate::model::Connection| row["wallet"] == c.id;
            if let Some(c) = snapshot.connections.iter().find(wallet) {
                let it = labelled(row, c);
                let exact = it.label.to_lowercase() == lower;
                let s = score(&it.label.to_lowercase(), &terms).max(1);
                scored.push((if exact { 120 } else { s }, it));
            }
        }
    }
    if filter == Filter::All
        && let Some((title, detail)) = crate::reports::plan::found(app)
    {
        scored.push((
            200,
            item(
                Group::Sale,
                &title,
                Some(detail),
                None,
                &I::BANKNOTE,
                Action::PlanSale,
            ),
        ));
    }
    scored.retain(|(_, it)| match filter {
        Filter::All => true,
        Filter::Pages => matches!(it.group, Group::Pages | Group::Settings),
        Filter::Transactions => it.group == Group::Transactions,
        Filter::Wallets => it.group == Group::Wallets,
    });
    // Keep headings unique. Move the best matching group up as a whole.
    let mut best = [0u32; 7];
    for (s, it) in &scored {
        let rank = it.group.rank();
        let weight = if matches!(
            it.action,
            Action::Refresh | Action::FullRescan | Action::ProcessJournals | Action::Lock
        ) && *s < 120
        {
            0
        } else {
            *s
        };
        best[rank] = best[rank].max(weight);
    }
    let broad = q.chars().nth(1).is_none();
    scored.sort_by_key(|(score, it)| {
        let r = it.group.rank();
        (
            std::cmp::Reverse(if broad { 0 } else { best[r] }),
            it.group == Group::Actions && best[r] == 0,
            r,
            std::cmp::Reverse(*score),
        )
    });
    let mut count = 0;
    scored
        .into_iter()
        .map(|(_, it)| it)
        .filter(|it| {
            if it.group != Group::Transactions {
                return true;
            }
            count += 1;
            count <= 8
        })
        .collect()
}

/// Inputs that can change the ranking without a new query or lookup.
#[derive(PartialEq)]
struct Scope {
    commands: menu::MenuState,
    hide_sensitive: bool,
    generation: u64,
    lang: Lang,
    developer_tools: bool,
    ai_features: bool,
    /// The review total and whether journals need processing.
    badges: Option<(u64, bool)>,
    /// The snapshot's revision.
    snap: Option<u64>,
}

/// Items and their group headings share one version for virtual row reuse.
struct Results {
    version: u64,
    items: Vec<Item>,
    rows: Vec<ResultRow>,
    selected: Cell<usize>,
    reveal: Cell<bool>,
}

impl Results {
    fn selection_in(&self, items: &[Item]) -> usize {
        let index = self.selected.get();
        self.items
            .get(index)
            .and_then(|selected| {
                items
                    .iter()
                    .position(|it| it.group == selected.group && it.action == selected.action)
            })
            .unwrap_or_else(|| index.min(items.len().saturating_sub(1)))
    }
}

/// What the palette keeps between frames: hovering, arrow keys and scrolling rank nothing.
#[derive(Default)]
pub(super) struct Cache {
    /// `fixed_entries` for a language, developer tools and AI features.
    fixed: Option<((Lang, bool, bool), Entries)>,
    last: Option<(String, Scope, Rc<Results>)>,
    rerank: bool,
    version: u64,
}

impl Cache {
    pub(super) fn answered(&mut self) {
        self.rerank = true;
    }

    /// Drops the list (a book reset or lock); `fixed` holds nothing of a book.
    pub(super) fn clear(&mut self) {
        self.last = None;
        self.rerank = false;
    }
}

/// The launcher for an empty query, a ranked list for a typed one.
fn results(app: &App) -> Rc<Results> {
    let q = app.shell.search.text.trim();
    let scope = Scope {
        commands: menu::MenuState::of(app),
        hide_sensitive: app.locked || app.prefs.hide_sensitive(),
        generation: app.book_generation,
        lang: crate::i18n::lang(),
        developer_tools: app.prefs.developer_tools,
        ai_features: app.prefs.ai_features,
        badges: app
            .badges
            .as_ref()
            .map(|b| (b.total().to_bits(), b.journals_needs_processing)),
        snap: app.snapshot().map(|s| s.rev),
    };
    let mut cache = app.shell.search_cache.borrow_mut();
    let cache = &mut *cache;
    if let Some((query, s, list)) = &cache.last
        && query == q
        && *s == scope
        && !cache.rerank
        && scope.snap != Some(0)
    {
        return list.clone();
    }
    let mut items = if q.is_empty() {
        launcher(app)
    } else {
        let key = (scope.lang, scope.developer_tools, scope.ai_features);
        let fixed = cache.fixed.take().filter(|(k, _)| *k == key);
        let (_, fixed) = cache
            .fixed
            .insert(fixed.unwrap_or_else(|| (key, fixed_entries(app))));
        let lookup = app.shell.lookup.as_ref().filter(|v| v.current(app));
        ranked(app, q, fixed, lookup)
    };
    items.retain(|it| match it.action {
        Action::Command(id) => menu::ENTRIES
            .iter()
            .any(|e| e.id == id && scope.commands.enabled(e.gate)),
        _ => true,
    });
    // Both delayed replies and snapshot refreshes can reorder the same query.
    // Resolve the highlighted action once per rebuild, before painting or Enter.
    let (selected, reveal) = match &cache.last {
        Some((query, previous, list))
            if query == q && previous.hide_sensitive == scope.hide_sensitive =>
        {
            let index = list.selection_in(&items);
            (
                index,
                !items.is_empty() && (list.reveal.get() || index != list.selected.get()),
            )
        }
        _ => (0, false),
    };
    cache.rerank = false;
    cache.version += 1;
    let list = Rc::new(Results {
        version: cache.version,
        rows: result_rows(&items),
        items,
        selected: Cell::new(selected),
        reveal: Cell::new(reveal),
    });
    cache.last = Some((q.to_owned(), scope, list.clone()));
    list
}

/// A row built before a query, book or privacy change no longer has a valid action.
fn select(app: &mut App, index: usize, version: u64, tx: &mut Tx) {
    if app.locked || app.shell.popup != Some(Popup::Search) {
        return;
    }
    let list = results(app);
    if list.version == version
        && let Some(it) = list.items.get(index)
    {
        run(app, it.action.clone(), tx);
    }
}

fn run(app: &mut App, action: Action, tx: &mut Tx) {
    if app.shell.popup != Some(Popup::Search) || app.locked {
        return;
    }
    close(app);
    match action {
        Action::Command(id) => menu::fire(app, tx, id),
        Action::Nav(href) => go(app, &href),
        Action::Transaction(id) => crate::txdetail::open_search_result(app, &id),
        Action::Address(id, index) => crate::wallets::detail::open_address(app, &id, index),
        Action::Refresh => menu::fire(app, tx, menu::REFRESH),
        Action::FullRescan => menu::fire(app, tx, menu::RESCAN),
        // As from the app menu: the connection dialog opens once Connections shows.
        Action::AddWallet => menu::fire(app, tx, "kassiber:workflow:add-wallet"),
        Action::ProcessJournals => menu::fire(app, tx, "kassiber:workflow:process-journals"),
        Action::Lock => menu::fire(app, tx, menu::LOCK),
        Action::CheckMessage => super::message_check::open(app),
        Action::Settings => menu::fire(app, tx, menu::OPEN_SETTINGS),
        Action::PlanSale => crate::reports::plan::open_found(app),
    }
}

fn close(app: &mut App) {
    app.shell.close_popups();
    app.shell.clear_search_cache();
    app.shell.search = Default::default();
}

/// A lookup belongs to one open palette and one version of the active book.
/// Dropping the ticket on edits, close or reset also discards late replies.
#[derive(Default)]
pub(super) struct Lookup {
    query: String,
    generation: u64,
    snapshot: Option<u64>,
    due: Option<f64>,
    ticket: Option<crate::app::Ticket>,
    records_unavailable: bool,
    rows: Vec<crate::model::Tx>,
    resolved: Option<Value>,
    wallet_ids: std::collections::HashSet<String>,
    labels_ticket: Option<crate::app::Ticket>,
    labels: Vec<Value>,
}

impl Lookup {
    fn new(app: &App) -> Self {
        Self {
            query: app.shell.search.text.trim().to_owned(),
            generation: app.book_generation,
            snapshot: app.snapshot().map(|s| s.rev),
            due: Some(app.clock + 0.25),
            ..Default::default()
        }
    }

    fn current(&self, app: &App) -> bool {
        !app.locked
            && !app.prefs.hide_sensitive()
            && app.shell.popup == Some(Popup::Search)
            && self.query == app.shell.search.text.trim()
            && self.generation == app.book_generation
            && self.snapshot == app.snapshot().map(|s| s.rev)
    }
}

fn on_change(s: &mut App, tx: &mut Tx) {
    tx.scroll_to_instant("sh-search-scroll", 0.0, 0.0);
    s.shell.clear_search_cache();
}

/// Local Reconcile only. A zero scan floor still respects each wallet's
/// configured derivation coverage and gap limit.
fn request(raw: &str) -> Option<(&'static str, Value)> {
    use crate::wallets::add::libs::address_list;
    let (filter, term) = query(raw);
    if filter == Filter::Pages || !(3..=160).contains(&term.len()) {
        return None;
    }
    if filter != Filter::Transactions {
        let address: String = term.split_whitespace().collect();
        if address_list::looks_like_bitcoin_address(&address) {
            return Some((
                "ui.wallets.identify",
                json!({"addresses":[address],"scan_to_index":0}),
            ));
        }
    }
    if filter == Filter::Wallets || address_list::classify_key_material(term).is_some() {
        return None;
    }
    if looks_like_txid(term) {
        return Some(("ui.transactions.resolve", json!({"query":term})));
    }
    // Keep wildcard-like input and exact whole-satoshi amounts local to the snapshot.
    if term.chars().count() < 3
        || term.contains(['%', '_'])
        || term.parse::<i64>().is_ok()
        || sats(term).is_some()
    {
        return None;
    }
    Some((
        "ui.transactions.list",
        json!({"query":term,"match_all_terms":true,"limit":8}),
    ))
}

/// The words to look for in the user's address and coin labels: any text that is not itself
/// an identifier or an amount.
fn label_request(raw: &str) -> Option<Value> {
    use crate::wallets::add::libs::address_list;
    let (filter, term) = query(raw);
    let address: String = term.split_whitespace().collect();
    let text = matches!(filter, Filter::All | Filter::Wallets)
        && term.chars().count() >= 3
        && term.len() <= 160
        && !address_list::looks_like_bitcoin_address(&address)
        && address_list::classify_key_material(term).is_none()
        && !looks_like_txid(term)
        && sats(term).is_none();
    text.then(|| json!({ "query": term }))
}

/// Wait until typing pauses. Refreshing a book invalidates the previous answer
/// even if both snapshots contain the same number of rows.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    if app.locked || app.shell.popup != Some(Popup::Search) {
        if app.shell.lookup.is_some() || !app.shell.search.text.is_empty() {
            app.shell.clear_search_cache();
            app.shell.search = Default::default();
        }
        return false;
    }
    if app.prefs.hide_sensitive() || app.shell.search.text.trim().is_empty() {
        if app.shell.lookup.is_some() {
            app.shell.clear_search_cache();
        }
        return false;
    }
    if !app.shell.lookup.as_ref().is_some_and(|v| v.current(app)) {
        app.shell.lookup = Some(Lookup::new(app));
    }
    let list = results(app);
    if list.reveal.replace(false) {
        tx.scroll_into_view(ResultRow::Option(list.selected.get()).key());
    }
    let Some(lookup) = app.shell.lookup.as_mut() else {
        return false;
    };
    let Some(at) = lookup.due else { return false };
    if app.clock < at {
        tx.wake_after(std::time::Duration::from_secs_f64(
            (at - app.clock).max(0.01),
        ));
        return false;
    }
    lookup.due = None;
    if let Some((kind, args)) = request(&lookup.query) {
        let ticket = app.send_ticket(kind, args, "shell.resolve");
        app.shell.lookup.as_mut().unwrap().ticket = Some(ticket);
    }
    let query = &app.shell.lookup.as_ref().unwrap().query;
    if let Some(mut args) = label_request(query) {
        args["expected_scope"] = app.expected_scope();
        let (_, ticket) = app.send_independent(LABELS, args, "shell.resolve");
        app.shell.lookup.as_mut().unwrap().labels_ticket = Some(ticket);
    }
    false
}

pub fn on_resolve(app: &mut App, r: &Reply) {
    if r.kind == LABELS {
        let lookup = app.shell.lookup.as_ref().filter(|v| v.current(app));
        if lookup.is_some_and(|v| v.labels_ticket.as_ref().is_some_and(|t| t.answers(app))) {
            let lookup = app.shell.lookup.as_mut().unwrap();
            lookup.labels_ticket = None;
            lookup.labels = r.data["matches"].as_array().cloned().unwrap_or_default();
            app.shell.search_cache.get_mut().rerank = true;
        }
        return;
    }
    if !app
        .shell
        .lookup
        .as_ref()
        .is_some_and(|v| v.current(app) && v.ticket.as_ref().is_some_and(|t| t.answers(app)))
    {
        return;
    }
    let lookup = app.shell.lookup.as_mut().unwrap();
    lookup.ticket = None;
    if r.error.is_some() {
        lookup.records_unavailable = r.kind == "ui.transactions.list";
        return;
    }
    match r.kind.as_str() {
        "ui.transactions.list" => {
            let Some(rows) = r.data["txs"].as_array() else {
                lookup.records_unavailable = true;
                return;
            };
            lookup.rows = rows
                .iter()
                .take(8)
                .filter_map(|row| serde_json::from_value(row.clone()).ok())
                .collect();
            lookup.records_unavailable = lookup.rows.len() < rows.len().min(8);
        }
        "ui.transactions.resolve" => lookup.resolved = r.data.get("transaction").cloned(),
        "ui.wallets.identify" => {
            // Keep each matching wallet once, including ambiguous matches. Never
            // infer a single owner or retain the report's derivation details.
            lookup.wallet_ids = r.data["results"][0]["matches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| m["wallet_id"].as_str().map(str::to_owned))
                .collect();
        }
        _ => return,
    }
    app.shell.search_cache.get_mut().rerank = true;
}

fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Down | Key::Up => {
            let list = results(s);
            let n = list.items.len();
            if n == 0 {
                return false;
            }
            let step = if ev.key == Key::Down { 1 } else { n - 1 };
            let index = (list.selected.get() + step) % n;
            list.selected.set(index);
            list.reveal.set(false);
            tx.scroll_into_view(ResultRow::Option(index).key());
        }
        Key::Enter => {
            let list = results(s);
            if let Some(item) = list.items.get(list.selected.get()) {
                run(s, item.action.clone(), tx);
            }
        }
        Key::Escape => close(s),
        _ => return false,
    }
    true
}

fn hint(app: &App) -> Option<&'static str> {
    if app.shell.search.text.trim().is_empty() {
        Some("search:scopes")
    } else if app
        .shell
        .lookup
        .as_ref()
        .is_some_and(|v| v.current(app) && v.records_unavailable)
    {
        Some("search:recordsUnavailable")
    } else {
        None
    }
}

pub fn mount(app: &App, tk: &Tk, (win_w, win_h): (f32, f32), layer: &mut Vec<El>) {
    if app.shell.popup != Some(Popup::Search) {
        return;
    }
    let mut k = tk.kit();
    k.c.text_faint = tk.muted_fg;
    let label = t("search:global");
    let placeholder = t("search:prompt");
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
        .min_w(0.)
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
    let found = results(app);
    let hint = hint(app);
    let items = &found.items;
    let sel = found.selected.get();
    // `min-h-0 flex-1 overflow-y-auto px-2 pb-2`; groups `not-first:mt-2`.
    let mut list = col()
        .key("sh-search-list")
        .w_full()
        .px(tk.r(0.5))
        .pb(tk.r(0.5))
        .role("listbox");
    if items.is_empty() && hint.is_none() {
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
    if items.len() > VIRTUAL_FROM {
        let theme = tk.clone();
        let keys = Rc::clone(&found);
        let version = found.version;
        list = list
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                found.rows.len(),
                tk.r(2.0),
                move |_: &App, i| keys.rows[i].key().into(),
                move |_: &App, i| {
                    let row = found.rows[i];
                    let active = row == ResultRow::Option(sel);
                    // The list's version stands for its content and language.
                    let seen = (version, active, i == 0, theme.dark, theme.rem.to_bits());
                    rune::memo(row.key(), seen, || match row {
                        ResultRow::Heading(group) => heading(&theme, group, i == 0),
                        ResultRow::Option(index) => {
                            option(&theme, &found.items[index], index, sel, version)
                        }
                    })
                },
            )
            .virtual_rows_version(version)
            .virtual_overscan(0.5, 0.25);
    } else {
        for (r, &row) in found.rows.iter().enumerate() {
            list = list.child(match row {
                ResultRow::Heading(group) => heading(tk, group, r == 0),
                ResultRow::Option(i) => option(tk, &items[i], i, sel, found.version).key(row.key()),
            });
        }
    }
    // `--kb-window-top-inset` (the macOS title bar) + `--kb-dialog-top` = max(1 rem, 8 vh);
    // `--kb-dialog-max-h` is what the window leaves.
    let top = super::dialog_top(tk, win_h);
    let dialog_max = (win_h - top - tk.r(1.0)).max(tk.r(10.0));
    // `w-full max-w-[36rem]` in the `px-4` column: what the window leaves, at most 36 rem.
    let width = (win_w - tk.r(2.0)).min(tk.r(36.0)).max(0.0);
    let dialog = super::glass_dialog(
        tk,
        col()
            .key("sh-search-dialog")
            .w(width)
            .role("dialog")
            .label(label)
            .child(head)
            .children(hint.map(|key| {
                text(t(key))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .px(tk.r(1.25))
                    .pb(tk.r(0.5))
                    .truncate()
            }))
            // An auto-height dialog: the list's own cap is what the window leaves under the head.
            .child(
                col()
                    .key("sh-search-scroll")
                    .w_full()
                    .max_h(dialog_max - tk.r(if hint.is_some() { 4.5 } else { 3. }) - 2.0)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(list),
            ),
    )
    .clip_rounded(tk.r(1.0))
    .modal(true, close);
    layer.push(super::window_backdrop("sh-search-backdrop", tk.glass_backdrop).on_press(close));
    layer.push(super::centered(dialog, win_w, width, top));
}

/// Above this many results only the rows in view are built: a broad query can match nearly
/// every setting and wallet. The whole ranking stays for the arrow keys.
const VIRTUAL_FROM: usize = 48;

/// A line of the list: a group's heading, or the result at an index.
#[derive(Clone, Copy, PartialEq)]
enum ResultRow {
    Heading(Group),
    Option(usize),
}

impl ResultRow {
    fn key(self) -> String {
        match self {
            ResultRow::Heading(group) => format!("sh-search-group-{group:?}"),
            ResultRow::Option(i) => format!("sh-search-{i}"),
        }
    }
}

fn result_rows(items: &[Item]) -> Vec<ResultRow> {
    let mut rows = Vec::with_capacity(items.len() + 8);
    for (i, item) in items.iter().enumerate() {
        if i == 0 || items[i - 1].group != item.group {
            rows.push(ResultRow::Heading(item.group));
        }
        rows.push(ResultRow::Option(i));
    }
    rows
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

fn option(tk: &Tk, it: &Item, i: usize, sel: usize, version: u64) -> El {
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
        .help(if let Some(amount) = &it.amount {
            format!("{title_attr} · {amount}")
        } else {
            title_attr
        })
        .on_press(move |s: &mut App, tx: &mut Tx| select(s, i, version, tx))
        .on_hover(move |s: &mut App| {
            let list = results(s);
            if list.version == version {
                list.selected.set(i);
                list.reveal.set(false);
            }
        })
        .child(ic(it.icon, tk.r(1.0), tk.muted_fg));
    let title = text(it.label.clone())
        .font(tk.tsm(400.))
        .color(tk.fg)
        .truncate()
        .min_w(0.);
    if it.group == Group::Transactions {
        let mut lines = col().min_w(0.).grow(1.).child(title);
        if let Some(d) = &it.detail {
            lines = lines.child(
                text(d.clone())
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .truncate(),
            );
        }
        r = r
            .py(tk.r(0.5))
            .child(lines)
            .children(it.amount.as_ref().map(|n| {
                text(n.clone())
                    .font(tk.txs(500.).features("'tnum' 1"))
                    .color(tk.fg)
            }));
    } else {
        r = r.child(title.grow(1.));
        if let Some(d) = &it.detail {
            r = r.child(
                text(d.clone())
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .truncate()
                    .max_w(tk.r(36.) * 0.45),
            );
        }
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
    use crate::app::{Load, tests::quiet_app};
    use crate::model::Badges;

    #[test]
    fn settings_results_cannot_open_over_welcome() {
        let mut app = quiet_app();
        crate::onboarding::enter_welcome_with(&mut app, false);
        for action in [
            Action::Settings,
            Action::Nav("/settings/data#backup".into()),
        ] {
            app.shell.popup = Some(Popup::Search);
            run(&mut app, action, &mut Tx::default());
            assert!(crate::onboarding::shows(&app));
            assert!(!app.shell.settings_open);
            assert!(app.settings.pending_anchor.is_none());
        }
    }

    /// A book of `wallets` wallets, "Alpha Echo 0" to open at `/connections/w0`.
    fn book(wallets: usize) -> Load<Snapshot> {
        let wallets: Vec<_> = (0..wallets)
            .map(|i| {
                json!({
                    "id": format!("w{i}"),
                    "label": format!("Alpha Echo {i}"),
                    "kind": "descriptor",
                    "status": "ok",
                    "balance": 1.0,
                    "chain": "bitcoin",
                    "network": "mainnet"
                })
            })
            .collect();
        Load::Ready(Snapshot::parse(&json!({ "connections": wallets })).unwrap())
    }

    fn found(app: &App, group: Group) -> Vec<Item> {
        let list = results(app);
        list.items
            .iter()
            .filter(|it| it.group == group)
            .cloned()
            .collect()
    }

    fn href(it: &Item) -> &str {
        match &it.action {
            Action::Nav(href) => href.as_str(),
            _ => "",
        }
    }

    fn has(app: &App, group: Group, href_prefix: &str) -> bool {
        found(app, group)
            .iter()
            .any(|it| href(it).starts_with(href_prefix))
    }

    fn press(key: Key) -> KeyEvent {
        KeyEvent {
            key,
            mods: Default::default(),
        }
    }

    fn frames(rt: &mut rune::Runtime<App>, n: usize) {
        for _ in 0..n {
            rt.frame(1.0 / 60.0);
        }
    }

    fn inject_lookup(a: &mut App, kind: &str) -> String {
        let (id, ticket) = crate::app::tests::inject_ticket(a, kind, "shell.resolve");
        a.shell.lookup = Some(Lookup {
            ticket: Some(ticket),
            due: None,
            ..Lookup::new(a)
        });
        id
    }

    fn resolve(a: &mut App, row: Value) {
        let kind = "ui.transactions.resolve";
        let id = inject_lookup(a, kind);
        crate::app::tests::answer(a, &id, kind, json!({"transaction":row}));
        a.pump();
        assert!(a.read(kind).is_none());
    }

    #[test]
    fn the_message_check_opens_from_any_page_without_a_wallet() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        a.route = crate::app::Route("/reports".into());
        a.shell.popup = Some(Popup::Search);
        a.shell.search = rune::TextEdit::new("bip322");
        let index = (results(&a).items.iter())
            .position(|it| it.action == Action::CheckMessage)
            .expect("listed");
        let version = results(&a).version;
        select(&mut a, index, version, &mut Tx::default());
        assert!(a.shell.message_check.is_some());
        assert_eq!(a.route.path(), "/reports");
        a.reset_book_state();
        assert!(a.shell.message_check.is_none(), "not behind a lock");
    }

    #[test]
    fn typing_waits_for_a_pause_and_privacy_cancels_the_lookup() {
        let size = (920., 500.);
        let mut rt = rune::App::new(rune::AppSpec::new("search", size, quiet_app, crate::view))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.update(|a, tx| {
            a.sent.clear();
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("tx office");
            on_change(a, tx);
            poll(a, tx);
            assert!(a.sent.is_empty());
            a.prefs.privacy = crate::app::Privacy::HideAmounts;
            a.clock += 1.;
            poll(a, tx);
            assert!(a.sent.is_empty());
            a.prefs.privacy = crate::app::Privacy::Normal;
            a.shell.search = rune::TextEdit::new("tx invoice");
            on_change(a, tx);
            poll(a, tx);
            assert!(a.sent.is_empty());
            a.clock += 1.;
            poll(a, tx);
            poll(a, tx);
            assert_eq!(a.sent.len(), 1);
            assert_eq!(a.sent[0].0, "ui.transactions.list");
            assert_eq!(a.sent[0].1["query"], "invoice");
            close(a);
            assert!(a.shell.lookup.is_none());
            assert!(a.shell.search.text.is_empty());
        });
    }

    #[test]
    fn address_search_uses_local_identification_and_keeps_each_active_book_match_once() {
        let mut a = quiet_app();
        a.overview = book(2);
        a.shell.toggle(Popup::Search);
        let address = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
        let q = format!("wallet {address}");
        let (kind, args) = request(&q).unwrap();
        assert_eq!(kind, "ui.wallets.identify");
        assert_eq!(args["addresses"], json!([address]));
        assert_eq!(args["scan_to_index"], 0);
        assert!(request("wallet 1BoatSLRHtKNngkdXEeobR76b53LETtpyU").is_none());
        assert!(request("> settings").is_none());
        assert!(request("tx 123 sats").is_none());
        a.shell.search = rune::TextEdit::new(&q);
        let id = inject_lookup(&mut a, kind);
        crate::app::tests::answer(
            &mut a,
            &id,
            kind,
            json!({"results":[{
                "input":address, "type":"address", "ownership_ambiguous":true,
                "matches":[{"wallet_id":"w1"},{"wallet_id":"other"},{"wallet_id":"w1"},{"wallet_id":"w0"}]
            }]}),
        );
        a.pump();
        assert!(a.read(kind).is_none());
        let before = results(&a);
        let hits = found(&a, Group::Wallets);
        assert_eq!(
            hits.iter().map(href).collect::<Vec<_>>(),
            ["/connections/w0", "/connections/w1"]
        );
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(found(&a, Group::Wallets).is_empty());
        select(&mut a, 0, before.version, &mut Tx::default());
        assert_eq!(a.shell.popup, Some(Popup::Search));
        close(&mut a);
        assert!(a.shell.lookup.is_none());
    }

    #[test]
    fn labels_lead_to_the_address_or_transaction_they_name() {
        // Identifiers, amounts, pages and transaction searches never look for a label.
        for q in [
            "re",
            "tx rent",
            "> rent",
            "123 sats",
            "1BoatSLRHtKNngkdXEeobR76b53LETtpyT",
        ] {
            assert!(label_request(q).is_none(), "{q}");
        }
        for (q, words) in [("Rent March", "Rent March"), ("wallet rent", "rent")] {
            assert_eq!(label_request(q), Some(json!({ "query": words })));
        }
        let mut a = quiet_app();
        a.overview = book(2);
        a.shell.toggle(Popup::Search);
        a.shell.search = rune::TextEdit::new("rent");
        let (id, ticket) = crate::app::tests::inject_ticket(&mut a, LABELS, "shell.resolve");
        a.shell.lookup = Some(Lookup {
            labels_ticket: Some(ticket),
            due: None,
            ..Lookup::new(&a)
        });
        let matches = json!({"matches":[
            {"ref":"bc1qaddress","label":"Rent March","wallet":"w0","index":7,"transaction":null},
            {"ref":"aa:0","label":"Rent deposit","wallet":"w1","index":null,"transaction":"row"},
            {"ref":"3Single","label":"Rent old","wallet":"w1","index":null,"transaction":null},
            {"ref":"bc1qgone","label":"Rent elsewhere","wallet":"other","index":1,"transaction":null}
        ]});
        crate::app::tests::answer(&mut a, &id, LABELS, matches);
        a.pump();
        assert!(a.read(LABELS).is_none());
        let hits = found(&a, Group::Wallets);
        let actions: Vec<_> = hits.iter().map(|h| (h.label.as_str(), &h.action)).collect();
        assert_eq!(
            actions,
            [
                ("Rent March", &Action::Address("w0".into(), Some(7))),
                ("Rent deposit", &Action::Transaction("row".into())),
                ("Rent old", &Action::Address("w1".into(), None)),
            ]
        );
        assert!(hits[0].detail.as_ref().unwrap().contains("bc1qaddress"));
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(found(&a, Group::Wallets).is_empty());
    }

    #[test]
    fn transaction_hits_open_in_place_and_never_repeat_or_cross_books() {
        let mut a = quiet_app();
        a.route = crate::app::Route("/connections/w".into());
        a.shell.toggle(Popup::Search);
        let row = json!({
            "id":"row1","externalId":"abcdef1234567890","counter":"Rent","account":"Merchant",
            "tags":["office","monthly"],"date":"2022-08-12 11:23","amountSat":-135
        });
        a.overview = Load::Ready(
            Snapshot::parse(&json!({
                "txs":[row],
                "connections":[{"id":"w","label":"Merchant","kind":"address"}]
            }))
            .unwrap(),
        );
        for q in [
            "tx Merchant monthly",
            "tx 2022-08 Rent",
            "tx row1",
            "tx 135 sats",
            "tx 2022",
        ] {
            a.shell.search = rune::TextEdit::new(q);
            assert_eq!(results(&a).items.len(), 1, "{q}");
            let hits = found(&a, Group::Transactions);
            assert_eq!(hits[0].label, "Rent");
            assert!(hits[0].detail.as_ref().unwrap().contains("Merchant"));
        }
        a.shell.search = rune::TextEdit::new("Merchant");
        assert_eq!(results(&a).items[0].group, Group::Wallets);
        a.shell.search = rune::TextEdit::new("wallet Merchant");
        assert_eq!(results(&a).items.len(), 1);
        a.prefs.privacy = crate::app::Privacy::HideAll;
        assert!(results(&a).items.is_empty());
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.shell.search = rune::TextEdit::new("> reports");
        assert_eq!(href(&results(&a).items[0]), "/reports");
        a.shell.search = rune::TextEdit::new("abcdef1234567890");
        resolve(&mut a, row);
        let hits = found(&a, Group::Transactions);
        assert_eq!(hits.len(), 1);
        let version = results(&a).version;
        a.sent.clear();
        select(&mut a, 0, version, &mut Tx::default());
        assert_eq!(a.route.0, "/connections/w");
        assert!(a.detail.open.is_some());
        assert!(
            a.sent
                .iter()
                .any(|(kind, args)| kind == "ui.transactions.resolve" && args["query"] == "row1")
        );
        a.reset_book_state();
        a.sent.clear();
        a.shell.toggle(Popup::Search);
        select(&mut a, 0, version, &mut Tx::default());
        assert!(a.sent.is_empty());
    }

    #[test]
    fn search_keeps_a_parked_draft_and_reveals_existing_results() {
        let mut a = quiet_app();
        a.route = crate::app::Route("/overview".into());
        a.prefs.ai_features = true;
        let search = |a: &mut App, id: &str| {
            a.shell.toggle(Popup::Search);
            run(a, Action::Transaction(id.to_owned()), &mut Tx::default());
        };
        search(&mut a, "first");
        crate::txdetail::pin(&mut a);
        search(&mut a, "draft");
        let o = a.detail.open.as_mut().unwrap();
        o.record = Some(json!({"id":"draft","counter":"private counterparty"}));
        o.draft.note = "pending".into();
        crate::txdetail::activate(&mut a, 0);
        search(&mut a, "third");
        assert_eq!(a.detail.tabs.len(), 3);
        use crate::app::Privacy;
        assert_eq!(
            crate::txdetail::view::slot_label(&a, 1),
            "private counterparty"
        );
        for mode in [Privacy::HideAmounts, Privacy::HideAll] {
            a.prefs.privacy = mode;
            assert_eq!(
                crate::txdetail::view::slot_label(&a, 1),
                crate::i18n::t("common:field.details")
            );
        }
        a.prefs.privacy = Privacy::Normal;
        search(&mut a, "draft");
        assert_eq!(a.detail.note.text, "pending");
        crate::assistant::open_panel(&mut a);
        crate::assistant::hide_panel(&mut a);
        a.sent.clear();
        search(&mut a, "draft");
        assert!(crate::assistant::detail_in_view(&a));
        assert_eq!(a.detail.note.text, "pending");
        assert!(a.sent.is_empty());
    }

    #[test]
    fn delayed_matches_keep_the_selected_transaction() {
        let mut a = quiet_app();
        a.overview = Load::Ready(
            Snapshot::parse(&json!({"txs":[
                {"id":"a","counter":"Shop office invoice"},
                {"id":"b","counter":"Desk office invoice"}
            ]}))
            .unwrap(),
        );
        a.shell.toggle(Popup::Search);
        a.shell.search = rune::TextEdit::new("tx office invoice");
        let kind = "ui.transactions.list";
        let id = inject_lookup(&mut a, kind);
        let mut tx = Tx::default();
        on_key(&mut a, &press(Key::Down), &mut tx);
        assert_eq!(
            results(&a).items[results(&a).selected.get()].action,
            Action::Transaction("b".into())
        );

        crate::app::tests::answer(
            &mut a,
            &id,
            kind,
            json!({"txs":[{"id":"old","note":"office invoice"}]}),
        );
        a.pump();
        assert_eq!(results(&a).selected.get(), 2);
        on_key(&mut a, &press(Key::Enter), &mut tx);
        assert!(
            a.sent
                .iter()
                .any(|(kind, args)| kind == "ui.transactions.resolve" && args["query"] == "b")
        );
    }

    #[test]
    fn snapshot_refresh_follows_the_selected_wallet_without_a_lookup() {
        for poll_first in [true, false] {
            let mut a = quiet_app();
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.overview = book(2);
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("wallet Alpha Echo");
            assert!(request(&a.shell.search.text).is_none());
            let mut tx = Tx::default();
            poll(&mut a, &mut tx);
            on_key(&mut a, &press(Key::Down), &mut tx);
            assert_eq!(href(&results(&a).items[1]), "/connections/w1");
            a.book_generation += 1;
            a.overview = Load::Ready(
                Snapshot::parse(&json!({"connections":[
                    {"id":"w1","label":"Alpha Echo 1","kind":"descriptor"},
                    {"id":"w0","label":"Alpha Echo 0","kind":"descriptor"}
                ]}))
                .unwrap(),
            );
            if poll_first {
                poll(&mut a, &mut tx);
                assert_eq!(results(&a).selected.get(), 0);
            }
            on_key(&mut a, &press(Key::Enter), &mut tx);
            assert_eq!(a.route.0, "/connections/w1");
        }
    }

    #[test]
    fn a_full_record_refusal_is_distinct_from_no_matches() {
        let mut a = quiet_app();
        a.shell.toggle(Popup::Search);
        a.shell.search = rune::TextEdit::new("tx office invoice");
        let kind = "ui.transactions.list";
        let id = inject_lookup(&mut a, kind);
        crate::app::tests::refuse(&mut a, &id, "validation");
        a.pump();
        assert_eq!(hint(&a), Some("search:recordsUnavailable"));
        assert!(a.read(kind).is_none());
        a.shell.search = rune::TextEdit::new("tx other");
        assert_eq!(hint(&a), None);
        let id = inject_lookup(&mut a, kind);
        crate::app::tests::answer(&mut a, &id, kind, json!({"txs":[]}));
        a.pump();
        assert_eq!(hint(&a), None);
    }

    #[test]
    fn keyboard_uses_the_visible_selection_after_the_snapshot_shrinks() {
        let mut a = quiet_app();
        a.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Test".into(),
            ..Default::default()
        });
        a.overview = book(3);
        a.shell.toggle(Popup::Search);
        a.shell.search = rune::TextEdit::new("wallet Alpha Echo");
        let mut tx = Tx::default();
        on_key(&mut a, &press(Key::Up), &mut tx);
        assert_eq!(results(&a).selected.get(), 2);

        a.overview = book(2);
        on_key(&mut a, &press(Key::Down), &mut tx);
        assert_eq!(results(&a).selected.get(), 0);
        on_key(&mut a, &press(Key::Up), &mut tx);
        assert_eq!(results(&a).selected.get(), 1);
        a.overview = book(1);
        on_key(&mut a, &press(Key::Enter), &mut tx);
        assert_eq!(a.route.0, "/connections/w0");
    }

    #[test]
    fn old_notes_are_only_delivered_to_the_current_search() {
        use crate::app::tests::answer;
        for case in [
            "open",
            "masked",
            "locked",
            "closed",
            "changed",
            "reset",
            "refresh",
            "new snapshot",
        ] {
            let mut a = quiet_app();
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("tx shop invoice");
            let kind = "ui.transactions.list";
            assert_eq!(
                request(&a.shell.search.text),
                Some((
                    kind,
                    json!({"query":"shop invoice","match_all_terms":true,"limit":8})
                ))
            );
            let id = inject_lookup(&mut a, kind);
            match case {
                "locked" => a.locked = true,
                "refresh" => a.book_generation += 1,
                "new snapshot" => a.overview = book(1),
                "masked" => a.prefs.privacy = crate::app::Privacy::HideAmounts,
                "closed" => close(&mut a),
                "changed" => a.shell.search = rune::TextEdit::new("other"),
                "reset" => a.reset_book_state(),
                _ => {}
            }
            answer(
                &mut a,
                &id,
                kind,
                json!({"txs":[{"id":"old","note":"invoice 17","counter":"Shop"}]}),
            );
            a.pump();
            assert!(a.read(kind).is_none());
            a.shell.search = rune::TextEdit::new("tx shop invoice");
            a.prefs.privacy = crate::app::Privacy::Normal;
            a.locked = false;
            let txs = found(&a, Group::Transactions);
            assert_eq!(txs.len(), usize::from(case == "open"), "{case}");
            if case == "open" {
                assert!(txs[0].detail.as_ref().unwrap().contains("invoice 17"));
            }
        }
    }

    #[test]
    fn amounts_match_exact_whole_satoshis() {
        let mut a = quiet_app();
        a.overview = Load::Ready(
            Snapshot::parse(&json!({"txs":[
                {"id":"12345","amountSat":12345},
                {"id":"fraction","amountSat":123.001},
                {"id":"other","amountSat":123,"asset":"ETH"},
                {"id":"hit","amountSat":-123,"asset":"BTC"}
            ]}))
            .unwrap(),
        );
        for q in ["123", "123 SAT", "-123sats"] {
            a.shell.search = rune::TextEdit::new(q);
            let hits = found(&a, Group::Transactions);
            assert_eq!(hits.len(), 1);
            assert!(matches!(&hits[0].action,Action::Transaction(id) if id=="hit"));
        }
    }

    #[test]
    fn a_transfer_shows_and_matches_what_it_moved() {
        let mut a = quiet_app();
        a.overview = Load::Ready(
            Snapshot::parse(&json!({"txs":[{
                "id":"move","amountSat":0,"asset":"BTC","type":"Transfer","internal":true,
                "account":"Vault -> Spending","counter":"Transfer fee - BTC -> BTC",
                "pair":{"type":"transfer","outWallet":"Vault","outAmountSat":150200,
                    "inWallet":"Spending","inAmountSat":150000,"feeSat":200}
            }]}))
            .unwrap(),
        );
        for q in ["vault", "150000"] {
            a.shell.search = rune::TextEdit::new(q);
            let hits = found(&a, Group::Transactions);
            assert_eq!(hits.len(), 1, "{q}");
            assert_eq!(hits[0].amount.as_deref(), Some("₿ 0.00150000"));
            assert_eq!(hits[0].label, "Transfer");
            assert!(hits[0].detail.as_ref().unwrap().contains("Vault"));
        }
        // A fraction of a satoshi shows as one.
        let Load::Ready(s) = &mut a.overview else {
            unreachable!()
        };
        s.txs[0].pair.as_mut().unwrap().in_amount_sat = 0.1;
        a.shell.search = rune::TextEdit::new("vault");
        assert_eq!(
            found(&a, Group::Transactions)[0].amount.as_deref(),
            Some("₿ 0.00000000100")
        );
    }

    #[test]
    fn a_broad_query_builds_the_rows_in_view_and_keeps_keys_labels_and_actions() {
        let size = (920.0, 500.0);
        let mut rt = rune::App::new(rune::AppSpec::new("search", size, quiet_app, crate::view))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        let label = |rt: &rune::Runtime<App>, i: usize| {
            let key = ResultRow::Option(i).key();
            rt.elements()
                .iter()
                .find(|e| e.key.as_deref() == Some(key.as_str()))
                .and_then(|e| e.label.clone())
        };
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            a.overview = book(55);
            a.shell.toggle(Popup::Search);
            a.shell.search = rune::TextEdit::new("e");
        });
        frames(&mut rt, 4);
        let first = results(&rt.state);
        let last = first.items.len() - 1;
        assert!(last >= VIRTUAL_FROM);
        let group = ResultRow::Heading(first.items[0].group).key();
        assert!(rt.find(&group).is_some());
        assert_eq!(
            label(&rt, 0).as_deref(),
            Some(first.items[0].label.as_str())
        );
        assert!(rt.find(&ResultRow::Option(last).key()).is_none());

        // Up wraps to the last result and reveals it; neither the key nor the frames rank again.
        rt.update(|a, tx| {
            on_key(a, &press(Key::Up), tx);
        });
        frames(&mut rt, 30);
        assert_eq!(results(&rt.state).selected.get(), last);
        assert_eq!(
            label(&rt, last).as_deref(),
            Some(first.items[last].label.as_str())
        );
        assert_eq!(results(&rt.state).version, first.version);

        // Another broad query starts at the top, and the rows in view are its own.
        rt.update(|a, tx| {
            a.shell.search = rune::TextEdit::new("a");
            on_change(a, tx);
        });
        frames(&mut rt, 4);
        let second = results(&rt.state);
        let last = second.items.len() - 1;
        assert!(last >= VIRTUAL_FROM);
        assert_ne!(second.items[0].label, first.items[0].label);
        assert_eq!(results(&rt.state).selected.get(), 0);
        assert_eq!(rt.scroll_offset_f64("sh-search-scroll").unwrap().1, 0.0);
        assert_eq!(
            label(&rt, 0).as_deref(),
            Some(second.items[0].label.as_str())
        );

        // Enter runs the selected result: the last one is the last wallet, in snapshot order.
        rt.update(|a, tx| {
            on_key(a, &press(Key::Up), tx);
        });
        frames(&mut rt, 30);
        assert_eq!(
            label(&rt, last).as_deref(),
            Some(second.items[last].label.as_str())
        );
        rt.update(|a, tx| {
            on_key(a, &press(Key::Enter), tx);
        });
        assert_eq!(rt.state.shell.popup, None);
        assert_eq!(rt.state.route.0, "/connections/w54");
    }

    #[test]
    fn a_list_is_kept_until_something_it_shows_changes() {
        let original = crate::i18n::lang();
        crate::i18n::set_lang(Lang::En);
        let mut app = quiet_app();
        app.overview = book(2);
        app.badges = None;
        app.prefs.developer_tools = false;
        app.prefs.ai_features = false;

        // The same state gives the same list, whatever is selected.
        app.shell.search = rune::TextEdit::new("review");
        let kept = results(&app).version;
        results(&app).selected.set(1);
        assert_eq!(results(&app).version, kept);

        // The badges alone, with the query held: the review queue and its count.
        assert!(found(&app, Group::Review).is_empty());
        app.badges = Some(Badges {
            quarantine: Some(3.0),
            ..Default::default()
        });
        let three = found(&app, Group::Review);
        assert_eq!(href(&three[0]), "/review");
        app.badges = Some(Badges {
            quarantine: Some(5.0),
            ..Default::default()
        });
        assert_ne!(found(&app, Group::Review)[0].detail, three[0].detail);
        app.badges = None;
        assert!(found(&app, Group::Review).is_empty());

        // The same for journals that need processing.
        app.shell.search = rune::TextEdit::new("journals need");
        assert!(found(&app, Group::Review).is_empty());
        app.badges = Some(Badges {
            journals_needs_processing: true,
            ..Default::default()
        });
        assert!(matches!(
            found(&app, Group::Review)[0].action,
            Action::ProcessJournals
        ));
        app.badges = Some(Badges::default());
        assert!(found(&app, Group::Review).is_empty());

        // A resolved transaction arrives, changes and goes.
        let txid = "0123456789abcdef0123456789abcdef";
        app.shell.toggle(Popup::Search);
        app.shell.search = rune::TextEdit::new(txid);
        assert!(found(&app, Group::Transactions).is_empty());
        resolve(&mut app, json!({"id":"one"}));
        assert!(
            matches!(&found(&app,Group::Transactions)[0].action,Action::Transaction(id) if id=="one")
        );
        let english = found(&app, Group::Transactions);
        crate::i18n::set_lang(Lang::De);
        let german = found(&app, Group::Transactions);
        assert_ne!(english[0].label, german[0].label);
        assert_ne!(english[0].detail, german[0].detail);
        crate::i18n::set_lang(Lang::En);
        resolve(&mut app, json!({"id":"two"}));
        assert!(
            matches!(&found(&app,Group::Transactions)[0].action,Action::Transaction(id) if id=="two")
        );
        app.shell.clear_search_cache();
        assert!(found(&app, Group::Transactions).is_empty());

        // Developer tools and AI features decide which settings and pages show.
        app.shell.search = rune::TextEdit::new("lightning");
        assert!(!has(&app, Group::Settings, "/settings/lightning"));
        app.prefs.developer_tools = true;
        assert!(has(&app, Group::Settings, "/settings/lightning"));
        app.prefs.developer_tools = false;
        assert!(!has(&app, Group::Settings, "/settings/lightning"));
        app.shell.search = rune::TextEdit::new("assistant");
        assert!(!has(&app, Group::Pages, "/assistant"));
        app.prefs.ai_features = true;
        assert!(has(&app, Group::Pages, "/assistant"));
        app.prefs.ai_features = false;
        assert!(!has(&app, Group::Pages, "/assistant"));

        // Another query ranks from the wallet phrases already built: a marked one still matches.
        app.shell.search = rune::TextEdit::new("alpha");
        assert_eq!(found(&app, Group::Wallets).len(), 2);
        let index = &app.snapshot().unwrap().wallet_search;
        index.borrow_mut().as_mut().unwrap().entries[0]
            .0
            .push("marked".into());
        app.shell.search = rune::TextEdit::new("marked");
        assert_eq!(found(&app, Group::Wallets).len(), 1);

        // The language alone, with the query held: the wallets' phrases and the page titles.
        crate::i18n::set_lang(Lang::De);
        assert!(found(&app, Group::Wallets).is_empty());
        app.shell.search = rune::TextEdit::new("öffnen");
        assert_eq!(found(&app, Group::Wallets).len(), 2);
        crate::i18n::set_lang(Lang::En);
        assert!(found(&app, Group::Wallets).is_empty());
        let overview = |a: &App| {
            let pages = found(a, Group::Pages);
            let page = pages.iter().find(|it| href(it) == "/overview");
            page.unwrap().label.clone()
        };
        app.shell.search = rune::TextEdit::new("overview");
        let english = overview(&app);
        crate::i18n::set_lang(Lang::De);
        assert_ne!(overview(&app), english);
        crate::i18n::set_lang(original);
    }

    #[test]
    fn search_ranks_before_limiting_and_refreshes_for_an_equal_length_snapshot() {
        let mut app = quiet_app();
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
            found(a, Group::Transactions)
                .into_iter()
                .map(|i| i.label)
                .collect::<Vec<_>>()
        };
        app.overview = snapshot("Öl");
        let matches = labels(&app);
        assert_eq!(matches.len(), 8);
        assert_eq!(&matches[..3], ["Öl", "Recent Öl", "Shop Öl 9"]);
        assert_eq!(matches[7], "Shop Öl 4");
        app.overview = snapshot("Water");
        assert_eq!(labels(&app)[0], "Recent Öl");
        app.reset_book_state();
        assert!(labels(&app).is_empty());
    }
}
