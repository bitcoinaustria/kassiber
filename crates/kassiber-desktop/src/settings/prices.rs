//! Smart Import fills missing prices from Kraken after a changed import.
//! Approximate DefiLlama prices require a separate request. Opening Review or
//! Settings only checks local prices (docs/reference/price-history.md).

use std::collections::BTreeMap;

use rune::{El, col, row, text};
use serde_json::{Value, json};

use super::controls::{desc, group, srow_a};
use super::{is_open, toggle_open};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, button_busy};
use crate::ui::error_line;

const LOAD: &str = "settings.prices";
const STATUS: &str = "settings.prices_status";
pub const ANCHOR: &str = "priceHistory";

#[derive(Default)]
pub struct Prices {
    /// `pairs` of the last status: coins with unpriced transactions.
    needs: Vec<Value>,
    /// The book `needs` are of.
    scope: Value,
    /// Pairs a source has given all it has for, so they are not offered from it again, with the
    /// transactions still left without a price then: more of them are a new gap.
    spent: BTreeMap<(Source, String), Left>,
    error: Option<String>,
    status_error: Option<String>,
    /// The claims on the newest status and on the running download, with the source it asks. A
    /// new book drops both, and with them the answers of the old one.
    status: Option<Ticket>,
    /// A one-shot check after committing an import.
    /// A display refresh alone never arms this.
    after_import: Option<String>,
    running: Option<(Source, Ticket)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Left {
    /// The source does not have the coin at all.
    Never,
    /// The next status says how many.
    Unknown,
    Some(u64),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Source {
    Kraken,
    DefiLlama,
}
impl Source {
    fn name(self) -> &'static str {
        match self {
            Self::Kraken => "kraken",
            Self::DefiLlama => "defillama",
        }
    }
    /// The status field that says whether the source can be asked for a pair.
    fn field(self) -> &'static str {
        match self {
            Self::Kraken => "available",
            Self::DefiLlama => "approximate",
        }
    }
}

fn coin(pair: &str) -> String {
    pair.split_once('-').map_or(pair, |(coin, _)| coin).into()
}
fn pairs(v: &Value) -> Vec<Value> {
    v["pairs"].as_array().cloned().unwrap_or_default()
}
/// Each coin with its transactions, the most frequent first.
type Coins = Vec<(String, usize)>;
fn coins<'a>(rows: impl Iterator<Item = &'a Value>) -> Coins {
    let mut found = BTreeMap::<String, usize>::new();
    for row in rows {
        let count = row["transactions"].as_u64().unwrap_or(0) as usize;
        *found
            .entry(coin(row["pair"].as_str().unwrap_or("")))
            .or_default() += count;
    }
    let mut found: Coins = found.into_iter().collect();
    found.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    found
}
fn total(coins: &Coins) -> usize {
    coins.iter().map(|(_, count)| count).sum()
}

impl Prices {
    fn errors(&self) -> impl Iterator<Item = &String> {
        self.status_error.iter().chain(&self.error)
    }

    /// The coins each source can still help, and those left to the owner.
    fn split(&self) -> (Coins, Coins, Coins) {
        let can = |row: &Value, source: Source| {
            let pair = row["pair"].as_str().unwrap_or("").to_owned();
            row[source.field()].as_bool() == Some(true) && !self.spent.contains_key(&(source, pair))
        };
        let (open, rest): (Vec<_>, Vec<_>) =
            self.needs.iter().partition(|row| can(row, Source::Kraken));
        let (rough, closed): (Vec<_>, Vec<_>) = rest
            .into_iter()
            .partition(|row| can(row, Source::DefiLlama));
        (
            coins(open.into_iter()),
            coins(rough.into_iter()),
            coins(closed.into_iter()),
        )
    }
}

impl Prices {
    /// Takes a new status. A pair with more unpriced transactions than its source left behind has
    /// a new gap, from an import or a sync, and is offered again.
    fn update(&mut self, needs: Vec<Value>) {
        self.needs = needs;
        let needs = &self.needs;
        self.spent.retain(|(_, pair), left| {
            let row = needs.iter().find(|row| row["pair"] == pair.as_str());
            let now = row
                .and_then(|row| row["transactions"].as_u64())
                .unwrap_or(0);
            match *left {
                Left::Never => return true,
                Left::Some(before) if now > before => return false,
                _ => *left = Left::Some(now),
            }
            true
        });
    }
}

/// Reads which coins lack a price, from the book alone.
pub fn load(app: &mut App) {
    let scope = app.expected_scope();
    if app.settings.prices.scope != scope {
        app.settings.prices = Prices {
            scope,
            ..Default::default()
        };
    }
    let ticket = app.send_ticket("ui.rates.history.status", Value::Null, STATUS);
    app.settings.prices.status = Some(ticket);
}

/// Capture the book before an import write. Check it again after commit and
/// after the local price lookup. Offline work never queues a later download.
pub(crate) fn online_book(app: &App) -> Option<String> {
    let network_state = app.read("ui.network.offline")?;
    if app.locked
        || app.switching()
        || app.demo.preview
        || app.demo.active.is_some()
        || network_state["offline"] != false
        || network_state["environment_blocked"] != false
    {
        return None;
    }
    crate::app::book_key(app.daemon.data_root(), app.read("ui.profiles.snapshot")?)
}

pub(crate) fn after_import(app: &mut App, book: Option<String>) {
    if book.is_some() && book == online_book(app) {
        load(app);
        app.settings.prices.after_import = book;
    }
}

/// Keep the drop target clear while online. An offline import stays local.
pub(crate) fn offline_note(app: &App, tk: &Tk) -> Option<El> {
    crate::shell::offline(app).then(|| {
        text(t("settings:marketData.autoKrakenOffline"))
            .key("import-prices-offline")
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
    })
}

/// Remaining gaps can be retried manually. Never start a download from a view.
pub(crate) fn automatic(app: &App, tk: &Tk, show_pairs: bool) -> Option<El> {
    price_status(app, tk, show_pairs, true)
}

/// Only explain paused downloads on the receipt when price work remains.
pub(crate) fn import_status(app: &App, tk: &Tk) -> Option<El> {
    price_status(app, tk, true, false)
}

fn price_status(
    app: &App,
    tk: &Tk,
    show_pairs: bool,
    show_offline_without_gaps: bool,
) -> Option<El> {
    if app.demo.preview || app.demo.active.is_some() || app.prefs.hide_sensitive() {
        return None;
    }
    let st = &app.settings.prices;
    let offline = crate::shell::offline(app);
    let pending = st.running.is_some() || st.after_import.is_some();
    let gaps = show_pairs && st.scope == app.expected_scope() && !st.needs.is_empty();
    if !(offline && show_offline_without_gaps) && !pending && !gaps && st.errors().next().is_none()
    {
        return None;
    }
    let mut panel = col()
        .w_full()
        .gap(tk.r(0.25))
        .children(offline_note(app, tk));
    if !offline && pending {
        panel = panel.child(
            text(t("settings:marketData.historyPending"))
                .role("status")
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    for error in st.errors() {
        panel = panel.child(error_line(tk, error.clone()));
    }
    if gaps && !pending {
        let (open, rough, closed) = st.split();
        let mut actions = row().center_y().flex_wrap().gap(tk.r(0.5));
        if !offline && !open.is_empty() {
            actions = actions.child(load_button(
                app,
                tk,
                "import-kraken-once".into(),
                Source::Kraken,
                "settings:marketData.historyCardButton",
            ));
        } else if !offline && !rough.is_empty() {
            actions = actions
                .child(load_button(
                    app,
                    tk,
                    "import-rough-once".into(),
                    Source::DefiLlama,
                    "settings:marketData.historyRoughButton",
                ))
                .child(
                    text(t("settings:marketData.historyRoughDescription"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                );
        }
        let coins = coins(st.needs.iter());
        // This is a book-wide lookup. Earlier gaps can still be here even
        // when every transaction in the latest drop already has a price.
        if !show_offline_without_gaps {
            panel = panel.child(
                text(tc("connections:inbox.priceGaps", total(&coins), &[]))
                    .key("inbox-price-gaps")
                    .role("status")
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap(),
            );
            if !closed.is_empty() {
                actions = actions.child(
                    button(
                        tk,
                        "inbox-review-prices",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("reports:readiness.openReview"),
                        true,
                    )
                    .role("link")
                    .on_press(|a: &mut App| a.navigate("/review")),
                );
            }
        }
        panel = panel
            .child(marks(app, tk, "import-price-coins", &coins))
            .child(actions);
    }
    Some(panel)
}

fn start(app: &mut App, source: Source) {
    if app.settings.prices.running.is_some() {
        return;
    }
    app.settings.prices.after_import = None;
    app.settings.prices.error = None;
    let args = json!({"expected_scope": app.expected_scope(), "provider": source.name()});
    let ticket = app.send_ticket("ui.rates.history.fetch", args, LOAD);
    app.settings.prices.running = Some((source, ticket));
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let state = &app.settings.prices;
    let mut source = Source::Kraken;
    match (tag, &state.status, &state.running) {
        (STATUS, Some(ticket), _) if ticket.answers(app) => app.settings.prices.status = None,
        (LOAD, _, Some((asked, ticket))) if ticket.answers(app) => {
            source = *asked;
            app.settings.prices.running = None;
        }
        _ => return,
    }
    match (tag, &r.error) {
        (STATUS, None) => {
            let state = &mut app.settings.prices;
            state.status_error = None;
            state.update(pairs(&r.data));
            if state.running.is_none()
                && let Some(book) = state.after_import.take()
                && !state.split().0.is_empty()
                && online_book(app) == Some(book)
            {
                start(app, Source::Kraken);
            }
        }
        (STATUS, Some(error)) => {
            if app.settings.prices.after_import.take().is_some() {
                app.settings.prices.status_error = Some(error.clone());
            }
        }
        (LOAD, None) => {
            let rows = pairs(&r.data);
            let of = |status: &'static str| rows.iter().filter(move |row| row["status"] == status);
            let loaded = coins(of("loaded"));
            // What still lacks a price after a complete answer, the source does not have.
            // An import committed during this download can extend the date range
            // for the same pair. Let its own one-shot status check decide.
            let newer_import =
                source == Source::Kraken && app.settings.prices.after_import.is_some();
            let complete = r.data["error"].is_null() && !newer_import;
            for row in &rows {
                let left = match row["status"].as_str() {
                    Some("not_listed") => Left::Never,
                    _ if complete => Left::Unknown,
                    _ => continue,
                };
                let pair = row["pair"].as_str().unwrap_or("").to_owned();
                app.settings.prices.spent.insert((source, pair), left);
            }
            let told = |of: &Value, key| {
                of["message"]
                    .as_str()
                    .map(|error| tr(&format!("settings:marketData.{key}"), &[("error", error)]))
            };
            let errors = [
                told(&r.data["error"], "historyPartial"),
                told(&r.data["journals"]["error"], "historyBlocked"),
            ];
            let errors: Vec<String> = errors.into_iter().flatten().collect();
            app.settings.prices.error = (!errors.is_empty()).then(|| errors.join(" "));
            if !loaded.is_empty() {
                let priced = r.data["journals"]["result"]["auto_priced"]
                    .as_u64()
                    .unwrap_or(0) as usize;
                app.toast(
                    ToastTone::Success,
                    &tc("settings:marketData.historyLoaded", loaded.len(), &[]),
                    (priced > 0).then(|| tc("settings:marketData.historyPriced", priced, &[])),
                    Some("price-history"),
                );
                crate::review::prices_loaded(app);
                app.refresh_reads();
            }
            load(app);
        }
        (LOAD, Some(error)) => {
            app.settings.prices.after_import = None;
            app.settings.prices.error = Some(error.clone());
        }
        _ => {}
    }
}

fn load_button(app: &App, tk: &Tk, key: String, source: Source, label: &str) -> El {
    let running = app.settings.prices.running.as_ref();
    let busy = running.is_some();
    let mine = running.is_some_and(|(asked, _)| *asked == source);
    let label = if mine {
        t("settings:marketData.historyPending")
    } else {
        t(label)
    };
    let b = button_busy(
        tk,
        key,
        Variant::Outline,
        Size::Sm,
        mine,
        None,
        &label,
        !busy,
    );
    if busy {
        b
    } else {
        b.on_press(move |a: &mut App| start(a, source))
    }
}

/// More coins than this wait behind a count.
const SHOWN: usize = 10;

/// The coins as small marks, `ETH 14`; however many a book holds, they stay one or two lines
/// until the owner asks for all.
fn marks(app: &App, tk: &Tk, key: &'static str, coins: &Coins) -> El {
    let all = is_open(app, key, false) || coins.len() <= SHOWN + 1;
    let shown = if all { coins.len() } else { SHOWN };
    let mut line = row()
        .key(key)
        .w_full()
        .gap(tk.r(0.375))
        .flex_wrap()
        .center_y()
        .pb(tk.r(0.875));
    for (coin, count) in &coins[..shown] {
        line = line.child(
            row()
                .h(tk.r(1.5))
                .px(tk.r(0.5))
                .gap(tk.r(0.375))
                .center_y()
                .radius(tk.r(0.375))
                .fill(tk.muted)
                .child(text(coin.clone()).font(tk.txs(500.0)).color(tk.fg))
                .child(
                    text(crate::format::count(*count))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    if coins.len() > SHOWN + 1 {
        let label = if all {
            t("settings:marketData.historyLess")
        } else {
            tc("settings:marketData.historyMore", coins.len() - SHOWN, &[])
        };
        line = line.child(
            button(
                tk,
                format!("{key}-more"),
                Variant::Ghost,
                Size::Xs,
                None,
                &label,
                true,
            )
            .on_press(move |a: &mut App| toggle_open(a, key, false)),
        );
    }
    line
}

/// The settings group; nothing when every transaction has its price.
pub fn view(app: &App, tk: &Tk) -> Option<El> {
    let state = &app.settings.prices;
    let (open, rough, closed) = state.split();
    let mut rows = Vec::new();
    let mut add = |coins: &Coins, key: &'static str, label: &str, hint: &str, load: Option<El>| {
        if coins.is_empty() {
            return;
        }
        let row = srow_a(
            app,
            tk,
            tc(&format!("settings:marketData.{label}"), total(coins), &[]),
            desc(tk, t(&format!("settings:marketData.{hint}"))),
            load.into_iter().collect(),
            rows.is_empty().then_some(ANCHOR),
        );
        rows.push(col().w_full().child(row).child(marks(app, tk, key, coins)));
    };
    let load = |key: &str, source, label: &str| {
        let label = format!("settings:marketData.{label}");
        Some(load_button(app, tk, key.into(), source, &label))
    };
    add(
        &open,
        "set-prices-open",
        "historyLabel",
        "historyDescription",
        load("set-prices-load", Source::Kraken, "historyButton"),
    );
    add(
        &rough,
        "set-prices-rough",
        "historyRough",
        "historyRoughDescription",
        load(
            "set-prices-load-rough",
            Source::DefiLlama,
            "historyRoughButton",
        ),
    );
    add(
        &closed,
        "set-prices-closed",
        "historyUnlisted",
        "historyUnlistedHint",
        None,
    );
    if rows.is_empty() && state.errors().next().is_none() {
        return None;
    }
    let mut g = group().title(t("settings:marketData.historyHeading"));
    for row in rows {
        g = g.row(row);
    }
    for error in state.errors() {
        g = g.row(error_line(tk, error.clone()).py(tk.r(0.875)));
    }
    Some(g.build(app, tk))
}

/// What a missing-price cause in Review offers for its `assets`: the button, and below the
/// actions who learns what. Approximate prices once Kraken has none of them; `None` when no
/// source has.
pub fn offer(app: &App, tk: &Tk, key: &str, assets: &[&str]) -> Option<(El, El)> {
    if crate::shell::offline(app) {
        return None;
    }
    let state = &app.settings.prices;
    let (open, rough, closed) = state.split();
    let any = |of: &Coins| of.iter().any(|(coin, _)| assets.contains(&coin.as_str()));
    // Until the book has answered, a coin counts as one Kraken may know.
    let unknown = |asset: &&str| {
        ![&open, &rough, &closed]
            .iter()
            .any(|of| of.iter().any(|(coin, _)| coin == asset))
    };
    let (source, label, hint) = if any(&open) || assets.iter().any(unknown) {
        (Source::Kraken, "historyCardButton", "historyDescription")
    } else if any(&rough) {
        (
            Source::DefiLlama,
            "historyRoughButton",
            "historyRoughDescription",
        )
    } else {
        return None;
    };
    let load = load_button(
        app,
        tk,
        format!("{key}-prices"),
        source,
        &format!("settings:marketData.{label}"),
    );
    let mut note = col().w_full().mt(tk.r(0.5)).gap(tk.r(0.25)).child(
        text(t(&format!("settings:marketData.{hint}")))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .max_w(tk.r(48.0)),
    );
    for error in state.errors() {
        note = note.child(error_line(tk, error.clone()));
    }
    Some((load, note))
}

/// SYNTHETIC: the three unpriced transactions on the Review page.
pub(crate) fn scene_gaps(app: &mut App) {
    app.settings.prices.status = None;
    app.settings.prices.scope = app.expected_scope();
    app.settings.prices.needs = ["ETH", "SOL", "DOGE"]
        .map(|coin| json!({"pair":format!("{coin}-EUR"), "transactions":1, "available":true}))
        .into();
}

/// SYNTHETIC: `n` coins without a price; Kraken cannot answer for the last four, nobody for the
/// last.
pub(super) fn scene(app: &mut App, n: usize) {
    let coins = "ETH SOL DOGE ADA DOT XRP LTC LINK AVAX ATOM UNI AAVE NEAR ARB OP TRX XLM ALGO FIL \
                 ICP PEPE SHIB BONK WIF INJ SUI APT SEI TIA JUP BEST CRO MATIC LUNA";
    app.settings.prices.needs = coins
        .split_whitespace()
        .filter(|coin| n > 9 || ["ETH", "SOL", "BEST", "CRO", "LUNA"].contains(coin))
        .take(n)
        .enumerate()
        .map(|(i, coin)| {
            json!({"pair": format!("{coin}-EUR"), "transactions": 420 / (i + 1),
                "available": !["BEST", "CRO", "MATIC", "LUNA"].contains(&coin),
                "approximate": coin != "LUNA"})
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::app::tests::{answer, inject_ticket, quiet_app};

    /// Answers a download the way the daemon does.
    fn loaded(app: &mut App, source: Source, rows: Value, error: Value) {
        let data = json!({"pairs": rows, "error": error,
            "journals": {"ok": false, "error": {"message": "held"}}});
        let (id, ticket) = inject_ticket(app, "ui.rates.history.fetch", LOAD);
        app.settings.prices.running = Some((source, ticket));
        answer(app, &id, "ui.rates.history.fetch", data);
        app.pump();
        assert!(app.settings.prices.running.is_none());
    }

    #[test]
    fn a_recovered_local_status_clears_only_its_own_error() {
        let mut app = quiet_app();
        let kind = "ui.rates.history.status";
        app.settings.prices.after_import = Some("book".into());
        app.settings.prices.error = Some("journal".into());
        let (id, ticket) = inject_ticket(&mut app, kind, STATUS);
        app.settings.prices.status = Some(ticket);
        crate::app::tests::refuse(&mut app, &id, "database_busy");
        app.pump();
        assert_eq!(app.settings.prices.errors().count(), 2);
        let (id, ticket) = inject_ticket(&mut app, kind, STATUS);
        app.settings.prices.status = Some(ticket);
        answer(&mut app, &id, kind, json!({"pairs":[]}));
        app.pump();
        assert_eq!(
            app.settings.prices.errors().collect::<Vec<_>>(),
            ["journal"]
        );
    }

    /// Only the newest status counts, and a download of the book before this one changes nothing.
    #[test]
    fn a_superseded_answer_reaches_nobody() {
        let mut app = quiet_app();
        load(&mut app);
        let kind = "ui.rates.history.status";
        let status = |coin: &str| json!({"pairs": [{"pair": format!("{coin}-EUR"), "transactions": 1, "available": true}]});
        let (old, first) = inject_ticket(&mut app, kind, STATUS);
        app.settings.prices.status = Some(first);
        let (new, second) = inject_ticket(&mut app, kind, STATUS);
        app.settings.prices.status = Some(second);
        answer(&mut app, &new, kind, status("ETH"));
        answer(&mut app, &old, kind, status("SOL"));
        app.pump();
        assert_eq!(app.settings.prices.split().0, [("ETH".to_owned(), 1)]);

        let (fetch, ticket) = inject_ticket(&mut app, "ui.rates.history.fetch", LOAD);
        app.settings.prices.running = Some((Source::Kraken, ticket));
        app.settings.prices.scope = json!("another book");
        load(&mut app);
        assert!(app.settings.prices.running.is_none());
        let late = json!({"pairs": [{"pair": "ETH-EUR", "status": "not_listed"}]});
        answer(&mut app, &fetch, "ui.rates.history.fetch", late);
        app.pump();
        assert!(app.settings.prices.spent.is_empty());
    }

    /// Kraken first, then approximate prices, then the owner; a source that has said all it knows
    /// is not offered again.
    #[test]
    fn a_coin_moves_on_when_a_source_has_nothing_for_it() {
        let mut app = quiet_app();
        load(&mut app);
        let need = |pair: &str, count: u64, exact: bool, rough: bool| json!({"pair": pair, "transactions": count, "available": exact, "approximate": rough});
        app.settings.prices.needs = vec![
            need("SOL-EUR", 3, true, true),
            need("ETH-EUR", 14, true, true),
            need("BEST-EUR", 2, false, true),
            need("LUNA-EUR", 1, false, false),
        ];
        let names = |app: &App| {
            let (open, rough, closed) = app.settings.prices.split();
            [open, rough, closed].map(|of| {
                let names: Vec<String> = of.into_iter().map(|(coin, _)| coin).collect();
                names.join(" ")
            })
        };
        assert_eq!(names(&app), ["ETH SOL", "BEST", "LUNA"]);
        // Not all of it came: only what Kraken does not list moves on.
        loaded(
            &mut app,
            Source::Kraken,
            json!([{"pair": "ETH-EUR", "status": "loaded"},
                {"pair": "SOL-EUR", "status": "not_listed"}]),
            json!({"message": "offline"}),
        );
        assert_eq!(names(&app), ["ETH", "SOL BEST", "LUNA"]);
        let error = app.settings.prices.error.clone().unwrap();
        assert!(
            error.contains("offline") && error.contains("held"),
            "{error}"
        );
        // All of it came and ETH still lacks one: older than Kraken's first price.
        let all = json!([{"pair": "ETH-EUR", "status": "loaded"}]);
        loaded(&mut app, Source::Kraken, all, Value::Null);
        assert_eq!(names(&app), ["", "ETH SOL BEST", "LUNA"]);
        let tk = app.tk();
        assert!(offer(&app, &tk, "k", &["LUNA"]).is_none());
        assert!(offer(&app, &tk, "k", &["LUNA", "BEST"]).is_some());
        let rough = json!([{"pair": "BEST-EUR", "status": "no_prices"}]);
        loaded(&mut app, Source::DefiLlama, rough, Value::Null);
        assert_eq!(names(&app), ["", "ETH SOL", "BEST LUNA"]);
        assert!(offer(&app, &tk, "k", &["BEST"]).is_none());
        // The status after the downloads says what they left; more than that is a new gap, for
        // which the sources that have the coin are offered again.
        let status = |eth, sol, best| {
            vec![
                need("ETH-EUR", eth, true, true),
                need("SOL-EUR", sol, true, true),
                need("BEST-EUR", best, false, true),
            ]
        };
        app.settings.prices.update(status(5, 3, 2));
        assert_eq!(names(&app), ["", "ETH SOL", "BEST"]);
        app.settings.prices.update(status(4, 3, 2));
        app.settings.prices.update(status(5, 9, 3));
        assert_eq!(names(&app), ["ETH", "SOL BEST", ""]);
    }
}
