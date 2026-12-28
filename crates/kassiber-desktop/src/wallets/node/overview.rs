//! The node's first tab, in the parts of every wallet page: what it holds and what that earned
//! in one card, then its best channels and its latest transactions straight on the page.
//! Everything is drawn from the book as the last sync left it.

use rune::{Color, El, TextStyle, col, el, row, text};
use serde_json::Value;

use super::model as m;
use super::result::{Channel, Now, Range, Report, State};
use super::view::sens;
use super::{Tab, chart, open_tab};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_trailing};
use crate::ui::{dot, table as tb};
use crate::wallets::conn::Conn;
use crate::wallets::detail::hero::{BalanceLayout, amount};
use crate::wallets::detail::{Read, fiat, history, rate_missing, txs, ui};

/// The most rows a list previews; the page reads as many transactions.
pub(super) const MOST: usize = 12;
/// The fewest, however low the window.
const LEAST: usize = 5;

/// The rows both lists have room for below the card, so that a tall window is used and a low
/// one scrolls little.
fn rows(tk: &Tk, chart_w: f32, page_h: f32) -> usize {
    // The page's head, the card without its chart, and the lists' title.
    let above = tk.r(22.0) + history::workspace_h(tk, chart_w);
    let room = (page_h - above) / tk.r(3.9);
    (room.max(0.0) as usize).clamp(LEAST, MOST)
}

fn tabular(style: TextStyle) -> TextStyle {
    style.features("'tnum' 1")
}
/// The node's own side of a channel, in the color the app draws every bitcoin balance.
fn own(tk: &Tk) -> Color {
    tk.chart_btc
}
fn peers(tk: &Tk) -> Color {
    tk.fg.alpha(if tk.dark { 0.28 } else { 0.2 })
}

/// A channel's liquidity as the app draws every split: what this node can send, then what it
/// can receive. The "hide all" mode draws one plain bar: the split tells how the money moves.
pub fn bar(app: &App, tk: &Tk, height: f32, ch: &Channel) -> El {
    let bar = row().w_full().h(height).gap(2.0).role("img");
    let plain = || el().grow(1.0).h(height).radius(height / 2.0).fill(tk.muted);
    if app.prefs.hide_shares() {
        return bar.label(crate::ui::hidden_amount()).child(plain());
    }
    let (send, receive) = (ch.send.unwrap_or(0), ch.receive.unwrap_or(0));
    let label = tr(
        "connections:node.channels.balanceAria",
        &[
            ("send", &m::btc(send)),
            ("receive", &m::btc(receive)),
            ("size", &m::btc(ch.size_sat * 1000)),
        ],
    );
    let bar = bar.label(if app.prefs.hide_sensitive() {
        crate::ui::hidden_amount()
    } else {
        label
    });
    if send + receive <= 0 {
        return bar.child(plain());
    }
    let fade = if ch.connected { 1.0 } else { 0.45 };
    bar.children(
        [(send, own(tk)), (receive, peers(tk))]
            .into_iter()
            .filter(|(msat, _)| *msat > 0)
            .map(|(msat, ink)| {
                el().grow((msat as f64 / (send + receive) as f64) as f32 * 100.0)
                    .w(0.0)
                    .min_w(3.0)
                    .h(height)
                    .radius(height / 2.0)
                    .fill(ink.alpha(ink.a * fade))
            }),
    )
}

/// `w` is the content's width, `page_h` the height the page can show at once.
pub fn view(app: &App, tk: &Tk, c: &Conn, w: f32, page_h: f32) -> El {
    let page = col().w_full().gap(tk.section_gap());
    let pad = tk.card_pad();
    let card = ui::card(tk)
        .key("node-result")
        .padding(pad)
        .gap(tk.r(0.875));
    let report = match &app.wallets.node.result.report.read {
        Read::Loading => {
            let line = |w: f32, h: f32| ui::skeleton(tk, Some(tk.r(w)), tk.r(h));
            return page.child(
                card.busy(true)
                    .label(t("common:state.loading"))
                    .child(line(16.0, 2.25))
                    .child(line(24.0, 1.5))
                    .child(ui::skeleton(tk, None, tk.r(15.0))),
            );
        }
        Read::Failed(e) => Err(e.clone()),
        // Core Lightning keeps the fees in its bookkeeper.
        Read::Ready(None) if c.kind == "coreln" => Err(t("connections:node.neverSyncedCln")),
        Read::Ready(None) => Err(t("connections:node.neverSynced")),
        Read::Ready(Some(report)) => Ok(report),
    };
    let room = w - 2.0 - pad * 2.0;
    let report = match report {
        Ok(report) => report,
        Err(why) => {
            return page
                .child(
                    card.child(amount(app, tk, c.balance, BalanceLayout::Summary, room).0)
                        .child(note(tk, why)),
                )
                .child(activity(app, tk, c, w, LEAST));
        }
    };
    let chart_w = room + tk.r(0.5);
    let mut card = card.child(head(app, tk, &report.now, room));
    // As on every wallet page: no history while amounts are hidden.
    if !app.prefs.hide_sensitive() {
        card = card.child(result(app, tk, report, chart_w));
    }
    let page = page.child(card);
    let gap = tk.r(2.5);
    if w >= tk.r(62.0) {
        let half = (w - gap) / 2.0;
        let n = rows(tk, chart_w, page_h);
        page.child(
            row()
                .w_full()
                .gap(gap)
                .items_start()
                .child(channels(app, tk, report, half, n).w(half))
                .child(activity(app, tk, c, half, n).w(half)),
        )
    } else {
        page.child(channels(app, tk, report, w, LEAST))
            .child(activity(app, tk, c, w, LEAST))
    }
}

/// A quiet sentence where figures would stand.
pub fn note(tk: &Tk, message: String) -> El {
    text(message)
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap()
        .w_full()
}

// ---- What it holds and what that earned ------------------------------------------------------

/// The balance as every wallet shows it, and what the node can do with it. The two dots are
/// also the key to the channels' bars.
fn head(app: &App, tk: &Tk, now: &Now, room: f32) -> El {
    let hide = app.prefs.hide_sensitive();
    let held = (now.in_channels + now.onchain.unwrap_or(0)) as f64 / 1e11;
    let mut facts = row().gap(tk.r(1.75)).center_y().flex_wrap().key("node-now");
    for (key, ink, value) in [
        ("canSend", Some(own(tk)), now.send),
        ("canReceive", Some(peers(tk)), now.receive),
        ("onChain", None, now.onchain),
    ] {
        // What the node did not say is said to be unknown: the balance beside it lacks it.
        let value = match value {
            Some(value) => sens(m::btc(value), tabular(tk.tsm(500.0)), tk.fg, hide),
            None => text(t("connections:node.result.unknownFee"))
                .font(tk.tsm(500.0))
                .color(tk.warn.text),
        };
        let label = text(t(&format!("connections:node.overview.{key}")))
            .font(tk.txs(400.0))
            .color(tk.muted_fg);
        facts = facts.child(
            col()
                .gap(tk.r(0.125))
                .child(
                    row()
                        .gap(tk.r(0.375))
                        .center_y()
                        .children(ink.map(|ink| dot(tk.r(0.5), ink)))
                        .child(label),
                )
                .child(value),
        );
    }
    row()
        .key("node-balance")
        .w_full()
        .gap(tk.r(1.0))
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(amount(app, tk, held, BalanceLayout::Summary, room).0)
        .child(facts)
}

/// The result over the chosen period, headed and drawn as a wallet's balance history.
fn result(app: &App, tk: &Tk, report: &Report, chart_w: f32) -> El {
    let total = &report.total;
    let mut left = row()
        .min_w(0.0)
        .gap(tk.r(0.625))
        .center_y()
        .flex_wrap()
        .child(
            text(t("connections:node.result.title"))
                .role("heading")
                .font(tk.tsm(550.0))
                .color(tk.fg),
        );
    if report.covered {
        let ink = match total.result {
            0 => tk.muted_fg,
            n if n > 0 => ui::emerald_text(tk),
            _ => ui::red_text(tk),
        };
        left = left.child(crate::ui::motion::figure(
            tk,
            "node-result-total",
            m::btc_signed(total.result),
            tabular(tk.tsm(500.0)),
            ink,
            false,
            f32::INFINITY,
        ));
        let mut about = Vec::new();
        if let Some((day, _)) = report.steps.first() {
            let from = chart::first(report.step, *day);
            about.push(tr("connections:node.result.since", &[("date", &from)]));
        }
        if let Some(rate) = &report.rate {
            let rate = crate::format::decimal_input(rate);
            about.push(tr("connections:node.result.rate", &[("rate", &rate)]));
        }
        let mut about = text(about.join(" · "))
            .font(tk.txs(400.0))
            .color(tk.muted_fg);
        if let Some(funds) = report.funds {
            let funds = [("funds", m::btc(funds))];
            let funds = funds.each_ref().map(|(k, v)| (*k, v.as_str()));
            about = about.help(tr("connections:node.result.funds", &funds));
        }
        left = left.child(about);
    }
    let mut chips = row()
        .gap(tk.r(0.125))
        .center_y()
        .flex_wrap()
        .role("group")
        .label(t("connections:node.result.rangeLabel"));
    for range in Range::ALL {
        let label = t(&format!("connections:node.result.range.{}", range.key()));
        let on = app.wallets.node.result.range == range;
        chips = chips.child(
            crate::ui::chip_of(
                tk,
                "node-ranges",
                &format!("node-range-{}", range.key()),
                &label,
                on,
            )
            .on_press(move |a: &mut App| {
                a.wallets.node.result.range = range;
                a.wallets.node.chart_hover = None;
            }),
        );
    }
    let out = col().w_full().min_w(0.0).child(
        row()
            .w_full()
            .gap(tk.r(0.625))
            .flex_wrap()
            .center_y()
            .justify_between()
            .child(left)
            .child(chips),
    );
    if !report.covered {
        return out.child(note(tk, t("connections:node.result.notCovered")).mt(tk.r(0.5)));
    }
    // A fee nobody knows is not nothing: then only the line below says so.
    let mut out = out;
    if total.any() {
        let mut parts = row()
            .w_full()
            .gap(tk.r(1.5))
            .center_y()
            .flex_wrap()
            .mt(tk.r(0.375));
        for (key, msat) in total.parts() {
            parts = parts.child(
                row()
                    .gap(tk.r(0.375))
                    .center_y()
                    .child(
                        text(t(&format!("connections:node.result.{key}")))
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg),
                    )
                    .child(
                        text(m::btc_signed(msat))
                            .font(tabular(tk.txs(500.0)))
                            .color(tk.fg),
                    ),
            );
        }
        // A single step is said in full by the line above and the parts below.
        let line = report.steps.len() > 1;
        out = out
            .children(line.then(|| chart::view(app, tk, chart_w, report).mt(tk.r(0.5))))
            .child(parts);
    } else if total.unknown == 0 {
        out = out.child(note(tk, t("connections:node.result.nothing")).mt(tk.r(0.5)));
    }
    if total.unknown > 0 {
        let n = total.unknown as usize;
        return out.child(
            text(tc("connections:node.result.unknown", n, &[]))
                .font(tk.txs(400.0))
                .color(tk.warn.text)
                .wrap()
                .mt(tk.r(0.5)),
        );
    }
    out
}

// ---- The lists -------------------------------------------------------------------------------

/// A list's title line, as over a wallet's latest transactions.
fn heading(tk: &Tk, title: String, about: Option<String>, more: Option<El>) -> El {
    row()
        .w_full()
        .min_h(tk.r(2.0))
        .center_y()
        .gap(tk.r(0.5))
        .justify_between()
        .child(
            row()
                .gap(tk.r(0.625))
                .center_y()
                .child(text(title).font(tk.tsm(600.0)).color(tk.fg).role("heading"))
                .children(about.map(|s| text(s).font(tk.txs(400.0)).color(tk.muted_fg))),
        )
        .children(more)
}

fn more(tk: &Tk, key: &str, press: impl Fn(&mut App) + 'static) -> El {
    button_trailing(
        tk,
        key,
        Variant::Ghost,
        Size::Sm,
        None,
        &t("connections:detail.recentTransactions.more"),
        &I::ARROW_RIGHT,
        true,
    )
    .on_press(press)
}

/// The open channels that earned the most, each with its liquidity.
fn channels(app: &App, tk: &Tk, report: &Report, width: f32, most: usize) -> El {
    let open: Vec<&Channel> = (report.channels.iter())
        .filter(|c| c.state == State::Open)
        .collect();
    let now = &report.now;
    let mut about = vec![tc("connections:node.overview.open", now.open, &[])];
    if now.connected < now.open {
        let n = now.open - now.connected;
        about.push(tc("connections:node.overview.offline", n, &[]));
    }
    let all = (!report.channels.is_empty())
        .then(|| more(tk, "node-all-channels", |a| open_tab(a, Tab::Channels)));
    let list = col().key("node-channels").min_w(0.0).gap(tk.r(0.5));
    let title = t("connections:node.channels.title");
    if open.is_empty() {
        return list
            .child(heading(tk, title, None, all))
            .child(note(tk, t("connections:node.channels.empty")).py(tk.r(0.75)));
    }
    let n = open.len().min(most);
    let rows = open.iter().take(most).enumerate();
    list.child(heading(tk, title, Some(about.join(" · ")), all))
        .child(
            col()
                .w_full()
                .children(rows.map(|(i, c)| channel(app, tk, c, width, i + 1 == n))),
        )
}

fn channel(app: &App, tk: &Tk, ch: &Channel, width: f32, last: bool) -> El {
    let hide = app.prefs.hide_sensitive();
    let narrow = width < tk.r(37.0);
    let mut name = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .center_y()
        .child(tb::cell_text(ch.name(hide).to_owned(), tk.tsm(540.0), tk.fg).shrink());
    if !ch.connected {
        let offline = t("connections:node.overview.offlineChannel");
        name = name.child(tb::chip(tk, tb::Tone::Warning, None, offline));
    }
    let since = ch.opened_at.as_deref().map(|at| {
        let date = crate::wallets::detail::hero::month_year(at);
        tr("connections:node.result.since", &[("date", &date)])
    });
    let who = col().min_w(0.0).gap(tk.r(0.25)).child(name).child(
        tb::cell_text(
            since.unwrap_or_else(|| "–".into()),
            tabular(tk.txs(400.0)),
            tk.muted_fg,
        )
        .shrink(),
    );
    let small = tabular(tk.txs(400.0));
    let side = |msat: Option<i64>| match msat {
        Some(msat) => sens(m::btc(msat), small, tk.muted_fg, hide),
        None => text("–").font(small).color(tk.muted_fg),
    };
    let liquidity = col()
        .gap(tk.r(0.375))
        .child(bar(app, tk, tk.r(0.5), ch))
        .child(
            row()
                .w_full()
                .justify_between()
                .child(side(ch.send))
                .child(side(ch.receive)),
        );
    let result = ch.fees.result;
    let ink = match result {
        0 => tk.muted_fg,
        n if n > 0 => m::ink_emerald(tk),
        _ => m::ink_red(tk),
    };
    let mut earned = col().items_end().gap(tk.r(0.25)).child(sens(
        match result {
            0 => "–".into(),
            _ => m::btc_signed(result),
        },
        tabular(tk.tsm(560.0)),
        ink,
        hide,
    ));
    if result != 0 && !rate_missing(app) {
        let (currency, price) = fiat(app);
        let value = crate::format::fiat(result.unsigned_abs() as f64 / 1e11 * price, &currency);
        earned = earned.child(sens(value, small, tk.muted_fg, hide));
    }
    let top = row()
        .w_full()
        .gap(tk.r(if narrow { 0.6 } else { 0.85 }))
        .center_y()
        .child(tb::lead_tile(tk, &I::ZAP, tb::Tone::Neutral))
        .child(who.w(0.0).grow(1.0))
        .children((!narrow).then(|| liquidity.clone().w(0.0).grow(1.35).mr(tk.r(0.75))))
        .child(earned.min_w(tk.r(if narrow { 0.0 } else { 7.5 })));
    let id = ch.id.clone();
    let line = tb::interactive(tb::tr(tk, last), tk, false)
        .key(format!("node-channel-{}", ch.id))
        .role("button")
        .label(tr(
            "connections:node.channels.openDetail",
            &[("peer", ch.name(hide))],
        ))
        .focusable(true)
        .on_press(move |a: &mut App| a.wallets.node.open_channel = Some(id.clone()))
        .py(tk.r(0.75))
        .px(tk.r(0.625));
    if narrow {
        line.child(col().w_full().gap(tk.r(0.625)).child(top).child(liquidity))
    } else {
        line.child(top)
    }
}

/// The node's latest transactions, in the wallet page's own rows.
fn activity(app: &App, tk: &Tk, c: &Conn, width: f32, most: usize) -> El {
    let read = &app.wallets.node.result.activity.read;
    let rows = read.ready().map(Vec::as_slice).unwrap_or_default();
    let all = (!rows.is_empty()).then(|| {
        let to = super::view::transactions_route(c);
        more(tk, "node-all-transactions", move |a| a.navigate(&to))
    });
    let title = t("connections:detail.recentTransactions.title");
    let list = col()
        .key("node-activity")
        .min_w(0.0)
        .gap(tk.r(0.5))
        .child(heading(tk, title, None, all));
    let why = match read {
        Read::Loading => "common:state.loading",
        Read::Failed(_) => "connections:detail.recentTransactions.unavailable",
        Read::Ready(_) if rows.is_empty() => "connections:detail.recentTransactions.first",
        Read::Ready(_) => {
            let rows: Vec<Value> = rows.iter().take(most).map(plain).collect();
            return list.child(txs::recent(app, tk, &rows, width));
        }
    };
    list.child(note(tk, t(why)).py(tk.r(0.75)))
}

/// A row as the owner reads it: a day's routing fees and a payment without a text of its own
/// are named for what they are, not by an adapter's filler or an id.
fn plain(tx: &Value) -> Value {
    const FILLER: [&str; 4] = [
        "LND payment",
        "LND invoice",
        "Core Lightning payment",
        "Core Lightning invoice",
    ];
    let mut tx = tx.clone();
    let word = |key: &str| tx[key].as_str().unwrap_or("").trim().to_owned();
    let (note, counter) = (word("note"), word("counter"));
    if word("kind") == "routing_income" {
        // They are booked on the day's last minute: the time would say nothing.
        let day = word("date").get(..10).map(str::to_owned);
        tx["note"] = t("connections:node.overview.routingFees").into();
        if let Some(day) = day {
            tx["date"] = day.into();
        }
    } else if note.is_empty()
        && (FILLER.contains(&counter.as_str())
            || counter.is_empty() && word("type").starts_with("LN "))
    {
        tx["note"] = crate::overview::l10n::transaction_type(&word("type")).into();
        // The type is its title now; below it stands which way the money went.
        (tx["type"], tx["tag"]) = ("".into(), "".into());
    }
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_payment_without_a_text_is_named_by_its_type_and_routing_by_its_day() {
        let row = |kind: &str, ty: &str, counter: &str| {
            plain(
                &json!({"kind": kind, "type": ty, "tag": ty, "counter": counter, "note": "",
                "date": "2026-12-22 23:59"}),
            )
        };
        let fees = row("routing_income", "Income", "LND routing");
        assert_eq!(fees["note"], t("connections:node.overview.routingFees"));
        assert_eq!(
            (&fees["date"], &fees["type"]),
            (&json!("2026-12-22"), &json!("Income"))
        );
        for counter in ["LND payment", ""] {
            let paid = row("", "LN payment", counter);
            assert_eq!(
                paid["note"],
                crate::overview::l10n::transaction_type("LN payment")
            );
            assert_eq!((&paid["type"], &paid["tag"]), (&json!(""), &json!("")));
        }
        // An invoice's own text and an on-chain row keep what every wallet page shows.
        for (ty, counter) in [("LN invoice", "Order 2041"), ("Deposit", "")] {
            let kept = row("", ty, counter);
            assert_eq!((&kept["note"], &kept["type"]), (&json!(""), &json!(ty)));
        }
    }

    #[test]
    fn a_tall_window_lists_more_rows() {
        let tk = crate::app::tests::quiet_app().tk();
        let at = |h: f32| rows(&tk, 1600.0, h);
        assert_eq!((at(0.0), at(500.0), at(5000.0)), (LEAST, LEAST, MOST));
        assert!(at(1400.0) > at(1000.0));
    }
}
