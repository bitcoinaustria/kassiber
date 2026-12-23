//! Prices for coins without one (docs/reference/price-history.md): one press loads them from
//! Kraken's public archive. Offered where the gap shows, in Review and in Settings › Market
//! data; opening either contacts nobody.

use std::collections::{BTreeMap, BTreeSet};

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
    /// Pairs Kraken has no market for, so they are not offered again.
    unlisted: BTreeSet<String>,
    error: Option<String>,
    /// The claims on the newest status and on the running download. A new book drops both, and
    /// with them the answers of the old one.
    status: Option<Ticket>,
    running: Option<Ticket>,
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
    /// The coins a press can help and those it cannot.
    fn split(&self) -> (Coins, Coins) {
        let (open, closed): (Vec<_>, Vec<_>) = self.needs.iter().partition(|row| {
            row["available"].as_bool() == Some(true)
                && !self.unlisted.contains(row["pair"].as_str().unwrap_or(""))
        });
        (coins(open.into_iter()), coins(closed.into_iter()))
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

fn start(app: &mut App) {
    if app.settings.prices.running.is_some() {
        return;
    }
    app.settings.prices.error = None;
    let args = json!({"expected_scope": app.expected_scope()});
    let ticket = app.send_ticket("ui.rates.history.fetch", args, LOAD);
    app.settings.prices.running = Some(ticket);
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let held = |ticket: &Option<Ticket>| ticket.as_ref().is_some_and(|t| t.answers(app));
    let state = &app.settings.prices;
    match tag {
        STATUS if held(&state.status) => app.settings.prices.status = None,
        LOAD if held(&state.running) => app.settings.prices.running = None,
        _ => return,
    }
    match (tag, &r.error) {
        (STATUS, None) => app.settings.prices.needs = pairs(&r.data),
        (LOAD, None) => {
            let rows = pairs(&r.data);
            let of = |status: &'static str| rows.iter().filter(move |row| row["status"] == status);
            let loaded = coins(of("loaded"));
            let unlisted: Vec<String> = of("not_listed")
                .filter_map(|row| row["pair"].as_str().map(str::to_owned))
                .collect();
            app.settings.prices.unlisted.extend(unlisted);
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
                app.refresh_reads();
            }
            load(app);
        }
        (LOAD, Some(error)) => app.settings.prices.error = Some(error.clone()),
        _ => {}
    }
}

fn load_button(app: &App, tk: &Tk, key: String, variant: Variant, label: &str) -> El {
    let busy = app.settings.prices.running.is_some();
    let label = if busy {
        t("settings:marketData.historyPending")
    } else {
        t(label)
    };
    let b = button_busy(tk, key, variant, Size::Sm, busy, None, &label, !busy);
    if busy { b } else { b.on_press(start) }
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
        .pb(tk.r(0.9375));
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
    let (open, closed) = state.split();
    if open.is_empty() && closed.is_empty() && state.error.is_none() {
        return None;
    }
    let mut g = group().title(t("settings:marketData.historyHeading"));
    if !open.is_empty() {
        let load = load_button(
            app,
            tk,
            "set-prices-load".into(),
            Variant::Outline,
            "settings:marketData.historyButton",
        );
        g = g.row(
            col()
                .w_full()
                .child(srow_a(
                    app,
                    tk,
                    tc("settings:marketData.historyLabel", total(&open), &[]),
                    desc(tk, t("settings:marketData.historyDescription")),
                    vec![load],
                    Some(ANCHOR),
                ))
                .child(marks(app, tk, "set-prices-open", &open)),
        );
    }
    if !closed.is_empty() {
        g = g.row(
            col()
                .w_full()
                .child(srow_a(
                    app,
                    tk,
                    tc("settings:marketData.historyUnlisted", total(&closed), &[]),
                    desc(tk, t("settings:marketData.historyUnlistedHint")),
                    vec![],
                    open.is_empty().then_some(ANCHOR),
                ))
                .child(marks(app, tk, "set-prices-closed", &closed)),
        );
    }
    if let Some(error) = &state.error {
        g = g.row(error_line(tk, error.clone()).py(tk.r(0.9375)));
    }
    Some(g.build(app, tk))
}

/// What a missing-price cause in Review offers for its `assets`: the button, and below the
/// actions who learns what. `None` when Kraken is known to have none of them.
pub fn offer(app: &App, tk: &Tk, key: &str, assets: &[&str]) -> Option<(El, El)> {
    let state = &app.settings.prices;
    let (open, closed) = state.split();
    let known = |of: &Coins, asset: &str| of.iter().any(|(coin, _)| coin == asset);
    // Until the book has answered, a coin counts as one Kraken may know.
    let hopeless = |asset: &str| known(&closed, asset) && !known(&open, asset);
    if assets.iter().all(|asset| hopeless(asset)) {
        return None;
    }
    let load = load_button(
        app,
        tk,
        format!("{key}-prices"),
        Variant::Outline,
        "settings:marketData.historyCardButton",
    );
    let mut note = col().w_full().mt(tk.r(0.5)).gap(tk.r(0.25)).child(
        text(t("settings:marketData.historyDescription"))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .max_w(tk.r(48.0)),
    );
    if let Some(error) = &state.error {
        note = note.child(error_line(tk, error.clone()));
    }
    Some((load, note))
}

/// SYNTHETIC: `n` coins without a price; Kraken cannot answer for the last two.
pub(super) fn scene(app: &mut App, n: usize) {
    let coins = "ETH SOL DOGE ADA DOT XRP LTC LINK AVAX ATOM UNI AAVE NEAR ARB OP TRX XLM ALGO FIL \
                 ICP PEPE SHIB BONK WIF INJ SUI APT SEI TIA JUP";
    app.settings.prices.needs = coins
        .split_whitespace()
        .take(n)
        .enumerate()
        .map(|(i, coin)| {
            json!({"pair": format!("{coin}-EUR"), "transactions": 420 / (i + 1),
                "available": i + 2 < n})
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::app::tests::{answer, inject_ticket, quiet_app};

    /// Answers a download the way the daemon does.
    fn loaded(app: &mut App, data: Value) {
        let (id, ticket) = inject_ticket(app, "ui.rates.history.fetch", LOAD);
        app.settings.prices.running = Some(ticket);
        answer(app, &id, "ui.rates.history.fetch", data);
        app.pump();
        assert!(app.settings.prices.running.is_none());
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
        app.settings.prices.running = Some(ticket);
        app.settings.prices.scope = json!("another book");
        load(&mut app);
        assert!(app.settings.prices.running.is_none());
        let late = json!({"pairs": [{"pair": "ETH-EUR", "status": "not_listed"}]});
        answer(&mut app, &fetch, "ui.rates.history.fetch", late);
        app.pump();
        assert!(app.settings.prices.unlisted.is_empty());
    }

    #[test]
    fn a_coin_kraken_lacks_is_named_and_not_offered_again() {
        let mut app = quiet_app();
        load(&mut app);
        app.settings.prices.needs = vec![
            json!({"pair": "SOL-EUR", "transactions": 3, "available": true}),
            json!({"pair": "ETH-EUR", "transactions": 14, "available": true}),
            json!({"pair": "LUNA-EUR", "transactions": 1, "available": false}),
        ];
        let coin = |name: &str, count| (name.to_owned(), count);
        assert_eq!(
            app.settings.prices.split(),
            (vec![coin("ETH", 14), coin("SOL", 3)], vec![coin("LUNA", 1)])
        );
        loaded(
            &mut app,
            json!({"pairs": [
                {"pair": "ETH-EUR", "status": "loaded"},
                {"pair": "SOL-EUR", "status": "not_listed"},
                {"pair": "ETH-USD", "status": "no_prices"},
            ], "error": {"message": "offline"},
            "journals": {"ok": false, "error": {"message": "held"}}}),
        );
        let state = &app.settings.prices;
        assert_eq!(state.split().1, [coin("SOL", 3), coin("LUNA", 1)]);
        // A listed pair without prices yet can be asked again.
        assert_eq!(state.split().0, [coin("ETH", 14)]);
        let error = state.error.as_ref().unwrap();
        assert!(
            error.contains("offline") && error.contains("held"),
            "{error}"
        );
        let tk = app.tk();
        assert!(offer(&app, &tk, "k", &["SOL"]).is_none());
        assert!(offer(&app, &tk, "k", &["LUNA"]).is_none());
        assert!(offer(&app, &tk, "k", &["SOL", "ETH"]).is_some());
    }
}
