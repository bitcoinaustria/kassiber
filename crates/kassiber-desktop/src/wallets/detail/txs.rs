//! The tabs strip and the Transactions tab: `WalletTransactionsTable` (the wallet's rows, newest
//! first, 25 more each time the page is scrolled to its bottom, opening in the docked detail), its
//! loading skeleton and empty state.

use rune::{Color, El, col, el, row, text};
use serde_json::Value;

use super::ui::{self, h};
use super::{Read, Tab, btc, count, f, s};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::{ic, sensitive};
use crate::wallets::conn::Conn;

/// `PAGE_SIZE`.
pub const PAGE: usize = 25;

/// Shows the next `PAGE` rows: from the rows already read, and once those run out, the
/// wallet's next page from the daemon (the cursor of the first read, its filters unchanged).
fn more(app: &mut App) {
    let d = &mut app.wallets.detail;
    let Read::Ready(rows) = &d.txs else {
        return;
    };
    let loaded = rows.len();
    let fetch = d.tx_fetch.is_none() && d.tx_cursor.is_some();
    if d.tx_visible >= loaded && !fetch {
        return;
    }
    d.tx_visible = d.tx_visible.min(loaded) + PAGE;
    if d.tx_visible <= loaded || !fetch {
        return;
    }
    let Some(cursor) = d.tx_cursor.clone() else {
        return;
    };
    let wallet = d.wallet.clone();
    // The answer is appended to this wallet's rows, which a wallet change or a book reset
    // replaces: the page state holds the ticket.
    let ticket = app.send_ticket(
        "ui.transactions.list",
        serde_json::json!({"wallet": wallet, "limit": super::RECENT_LIMIT, "cursor": cursor}),
        "wallets.detail.txs_more",
    );
    app.wallets.detail.tx_fetch = Some(ticket);
}

/// The next page's answer, appended to the rows (any already there skipped).
pub(super) fn on_more(app: &mut App, r: &crate::app::Reply) {
    let ours = app
        .wallets
        .detail
        .tx_fetch
        .as_ref()
        .is_some_and(|t| t.answers(app));
    if !ours {
        return;
    }
    let d = &mut app.wallets.detail;
    d.tx_fetch = None;
    if r.error.is_some() {
        // The cursor stays: the next scroll to the bottom asks again.
        return;
    }
    let Read::Ready(rows) = &mut d.txs else {
        return;
    };
    let id = |v: &Value| v.get("id").and_then(Value::as_str).map(str::to_owned);
    let have: std::collections::HashSet<String> = rows.iter().filter_map(id).collect();
    let page = r.data.get("txs").and_then(Value::as_array);
    rows.extend(
        page.into_iter()
            .flatten()
            .filter(|v| id(v).is_none_or(|i| !have.contains(&i)))
            .cloned(),
    );
    d.tx_cursor = super::next_cursor(r);
}

fn tab_count(tk: &Tk, n: f64) -> El {
    text(count(n))
        .font(tk.txs(400.0).features("'tnum' 1"))
        .color(tk.muted_fg)
}

pub fn tabs(app: &App, tk: &Tk, c: &Conn) -> El {
    let d = &app.wallets.detail;
    let tx_count = c
        .transaction_count
        .unwrap_or_else(|| d.txs.ready().map(|v| v.len() as f64).unwrap_or(0.0));
    let inv = d.utxos.ready();
    let tracked = inv.is_none_or(|i| {
        i.get("support")
            .and_then(|s| s.get("supported"))
            .and_then(Value::as_bool)
            != Some(false)
    });
    let utxo_active = if d.utxos.loading() {
        None
    } else {
        inv.and_then(super::hero::active_count)
    };
    // The shared segmented control, keeping the tab roles; a tab's count follows its name.
    let mut items = Vec::new();
    for tab in Tab::ALL {
        let name = t(&format!("connections:detail.tabs.{}", tab.key()));
        let mut trig = crate::ui::segment(
            tk,
            &format!("wd-tab-{}", tab.key()),
            name.clone(),
            d.tab == tab || (d.tab == Tab::Overview && tab == Tab::Transactions),
        )
        .gap(tk.r(0.375))
        .role("tab")
        .label(match tab {
            Tab::Transactions => format!("{name} {}", count(tx_count)),
            Tab::Coins if tracked && utxo_active.is_some() => {
                format!("{name} {}", count(utxo_active.unwrap_or(0.0)))
            }
            _ => name.clone(),
        })
        .on_press(move |a: &mut App| super::overview::select(a, tab));
        match tab {
            Tab::Transactions => trig = trig.child(tab_count(tk, tx_count)),
            Tab::Coins => {
                if let (true, Some(n)) = (tracked, utxo_active) {
                    trig = trig.child(tab_count(tk, n));
                }
            }
            Tab::Overview | Tab::Addresses | Tab::Details => {}
        }
        items.push(trig);
    }
    row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(
            crate::ui::segmented(tk, items)
                .role("tablist")
                .focus_group(),
        )
}

/// One row of the table, as `toDashboardTransaction` shapes it.
struct RowData {
    id: String,
    date: String,
    flow: &'static str,
    type_label: String,
    counterparty: String,
    amount_btc: f64,
    fiat: Option<f64>,
    fiat_cur: Option<String>,
    status: &'static str,
}

/// `fmtShortTxid`.
fn short_txid(v: &str) -> String {
    if v.is_empty() {
        return "no id".into();
    }
    if v.chars().count() <= 18 {
        return v.to_owned();
    }
    let head: String = v.chars().take(10).collect();
    let tail: String = v
        .chars()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

fn parse_row(tx: &Value) -> RowData {
    let ty = s(tx, "type").unwrap_or("");
    let amount_sat = f(tx, "amountSat").unwrap_or(0.0);
    let fee = f(tx, "feeSat").unwrap_or(0.0);
    let display_sat = if ty == "Consolidation" && amount_sat == 0.0 && fee != 0.0 {
        -fee.abs()
    } else {
        amount_sat
    };
    let eur = tx.get("eur").and_then(Value::as_f64);
    let rate = tx.get("rate").and_then(Value::as_f64);
    let fiat = eur.or_else(|| rate.map(|r| display_sat / 1e8 * r));
    let internal = tx.get("internal").and_then(Value::as_bool).unwrap_or(false);
    let flow = if internal || matches!(ty, "Transfer" | "Consolidation" | "Rebalance") {
        "transfer"
    } else if matches!(ty, "Swap" | "Mint" | "Melt") {
        "swap"
    } else if amount_sat >= 0.0 {
        "incoming"
    } else {
        "outgoing"
    };
    let tag = s(tx, "tag").unwrap_or("");
    // The daemon also puts a display fallback in "tag" when no metadata tags exist.
    // A real tag can have the same spelling, including the literal word "outbound".
    let first = tag
        .split(',')
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or(ty);
    let untagged = tx
        .get("tags")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    let type_label = match first {
        "" => t(&format!("overview:txFlow.{flow}")),
        "outbound" | "inbound" | "Unlabeled" if untagged => t(&format!("overview:txFlow.{flow}")),
        "Review" if untagged => t("transactions:classification.review"),
        _ => crate::overview::l10n::transaction_type(first),
    };
    let status = match s(tx, "queueStatus") {
        Some("review") => "review",
        Some("pending") => "pending",
        Some("failed") => "failed",
        Some("completed") => "confirmed",
        _ => {
            if internal {
                "pending"
            } else if f(tx, "conf").unwrap_or(0.0) > 0.0 {
                "confirmed"
            } else if tag.to_lowercase().contains("review") {
                "review"
            } else {
                "pending"
            }
        }
    };
    let note = s(tx, "note").map(str::trim).filter(|x| !x.is_empty());
    let counter = s(tx, "counter").map(str::trim).filter(|x| !x.is_empty());
    let counterparty = note
        .or(counter)
        .map(str::to_owned)
        .unwrap_or_else(|| short_txid(s(tx, "externalId").or_else(|| s(tx, "id")).unwrap_or("")));
    RowData {
        id: s(tx, "id").unwrap_or("").to_owned(),
        date: crate::format::tx_date(
            s(tx, "date").unwrap_or(""),
            f(tx, "conf").unwrap_or(0.0) > 0.0,
        ),
        flow,
        type_label,
        counterparty,
        amount_btc: display_sat / 1e8,
        fiat,
        fiat_cur: s(tx, "fiatCurrency").map(str::to_owned),
        status,
    }
}

/// `overviewFlowStyles`: (fill, ink, ring).
fn flow_chip(tk: &Tk, flow: &str) -> (Color, Color, Color) {
    let (l50, l700, ring_l, d900, d_alpha, d300, ring_d) = match flow {
        "incoming" => (
            "#ecfdf5",
            "#047857",
            h("#059669").alpha(0.20),
            "#064e3b",
            0.25,
            "#6ee7b7",
            h("#34d399").alpha(0.2),
        ),
        "outgoing" => (
            "#fef2f2",
            "#b91c1c",
            h("#dc2626").alpha(0.15),
            "#7f1d1d",
            0.25,
            "#fca5a5",
            h("#f87171").alpha(0.2),
        ),
        "transfer" => (
            "#fafafa",
            "#3f3f46",
            h("#71717a").alpha(0.20),
            "#27272a",
            0.70,
            "#d4d4d8",
            h("#a1a1aa").alpha(0.2),
        ),
        _ => (
            "#f0f9ff",
            "#0369a1",
            h("#0284c7").alpha(0.20),
            "#0c4a6e",
            0.25,
            "#7dd3fc",
            h("#38bdf8").alpha(0.2),
        ),
    };
    if tk.dark {
        (h(d900).alpha(d_alpha), h(d300), ring_d)
    } else {
        (h(l50), h(l700), ring_l)
    }
}

fn amount_ink(tk: &Tk, flow: &str) -> Color {
    match (flow, tk.dark) {
        ("incoming", false) => h("#047857"),
        ("incoming", true) => h("#6ee7b7"),
        ("outgoing", false) => h("#b91c1c"),
        ("outgoing", true) => h("#fca5a5"),
        _ => tk.muted_fg,
    }
}

/// The Transactions tab: skeleton while loading, the table, or the empty state.
pub fn panel(app: &App, tk: &Tk, c: &Conn, width: f32) -> El {
    let d = &app.wallets.detail;
    let preview = super::overview::active(c) && d.tab == Tab::Overview;
    let rows = if preview {
        &d.recent[..]
    } else {
        d.txs.ready().map(Vec::as_slice).unwrap_or_default()
    };
    if d.txs.loading() && rows.is_empty() {
        return ui::card(tk).child(
            col()
                .w_full()
                .padding(tk.r(1.0))
                .gap(tk.r(0.75))
                .child(ui::skeleton(tk, None, tk.r(2.0)))
                .child(ui::skeleton(tk, None, tk.r(2.0)))
                .child(ui::skeleton(tk, Some(width * 0.66), tk.r(2.0))),
        );
    }
    if matches!(d.txs, Read::Failed(_)) {
        return ui::helper(tk, &t("connections:detail.recentTransactions.unavailable"))
            .key("wd-activity-failed")
            .py(tk.r(0.75));
    }
    if preview && rows.is_empty() {
        return row()
            .key("wd-activity-first")
            .w_full()
            .gap(tk.r(0.95))
            .center_y()
            .py(tk.r(0.95))
            .child(
                row()
                    .size(tk.r(2.2), tk.r(2.2))
                    .center()
                    .radius(tk.r(1.1))
                    .fill(tk.muted)
                    .child(ic(&I::ARROW_LEFT_RIGHT, tk.r(1.1), tk.muted_fg)),
            )
            .child(
                text(t("connections:detail.recentTransactions.first"))
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .grow(1.)
                    .w(0.),
            );
    }
    if rows.is_empty() {
        return empty(app, tk);
    }
    if preview {
        return recent(app, tk, rows, width);
    }
    table(app, tk, c, rows, width)
}

/// Keep the same descriptions, proofs, valuation and detail links as the
/// ledger. The short overview has no horizontal table or empty status cells.
fn recent(app: &App, tk: &Tk, rows: &[Value], width: f32) -> El {
    use crate::ui::table as tb;
    let hide = app.prefs.hide_sensitive();
    let (currency, _) = super::fiat(app);
    let mut list = col().key("wd-latest").w_full();
    let narrow = width < tk.r(37.);
    for (index, tx) in rows.iter().enumerate() {
        let r = parse_row(tx);
        let id = r.id.clone();
        let mut label = row_label(&r, hide, &currency);
        let proof = super::proofs::marker(app, tk, tx).map(|(name, el)| {
            label.push_str(" · ");
            label.push_str(&name);
            el
        });
        let selected = !id.is_empty() && app.detail.open.as_ref().and_then(|o| o.id()) == Some(&id);
        let (bg, ink, _) = flow_chip(tk, r.flow);
        let glyph = match r.flow {
            "incoming" => &I::ARROW_DOWN_RIGHT,
            "outgoing" => &I::ARROW_UP_RIGHT,
            _ => &I::ARROW_LEFT_RIGHT,
        };
        let mut item = tb::interactive(tb::tr(tk, index + 1 == rows.len()), tk, selected)
            .key(format!("wd-tx-{id}"))
            .role("button")
            .label(label)
            .focusable(true)
            .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"))
            .gap(tk.r(if narrow { 0.6 } else { 0.85 }))
            .py(tk.r(0.7))
            .px(tk.r(0.65))
            .child(
                row()
                    .size(tk.r(2.2), tk.r(2.2))
                    .center()
                    .radius(tk.r(1.1))
                    .fill(bg)
                    .a11y_hidden()
                    .child(ic(glyph, tk.r(1.2), ink)),
            );
        let title = if hide {
            sensitive(r.counterparty.clone(), tk.tsm(540.), tk.fg, true).truncate()
        } else {
            tb::cell_text(r.counterparty.clone(), tk.tsm(540.), tk.fg)
        };
        let mut line = row()
            .w_full()
            .min_w(0.)
            .gap(tk.r(0.45))
            .center_y()
            .child(title.shrink())
            .children(proof);
        let mut sub = row().w_full().min_w(0.).gap(tk.r(0.45)).center_y().child(
            tb::cell_text(
                r.date.clone(),
                tk.txs(400.).features("'tnum' 1"),
                tk.muted_fg,
            )
            .shrink(),
        );
        if !narrow || r.status == "confirmed" {
            sub = sub
                .child(text("·").font(tk.txs(450.)).color(tk.muted_fg))
                .child(tb::cell_text(r.type_label, tk.txs(450.), tk.muted_fg).shrink());
        }
        if r.status != "confirmed" {
            let tone = match r.status {
                "pending" => tb::Tone::Warning,
                "review" => tb::Tone::Info,
                _ => tb::Tone::Danger,
            };
            let state = tb::chip(
                tk,
                tone,
                None,
                t(&format!("overview:txStatus.{}", r.status)),
            );
            if narrow {
                sub = sub.child(state);
            } else {
                line = line.child(state);
            }
        }
        let amount = btc(r.amount_btc, 8, r.amount_btc != 0.);
        let mut values = col().items_end().gap(tk.r(0.18)).child(sensitive(
            amount,
            tk.tsm(560.).features("'tnum' 1"),
            amount_ink(tk, r.flow),
            hide,
        ));
        if let Some(v) = r.fiat {
            values = values.child(sensitive(
                crate::format::fiat(v.abs(), r.fiat_cur.as_deref().unwrap_or(&currency)),
                tk.txs(400.).features("'tnum' 1"),
                tk.muted_fg,
                hide,
            ));
        }
        item = item
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .min_w(0.)
                    .gap(tk.r(0.19))
                    .child(line)
                    .child(sub),
            )
            .child(values);
        list = list.child(item);
    }
    list
}

fn empty(app: &App, tk: &Tk) -> El {
    let running = super::sync_running(app);
    let label = t(if running {
        "connections:detail.refreshing"
    } else {
        "connections:detail.recentTransactions.refreshNow"
    });
    let mut refresh = crate::ui::button::button_busy(
        tk,
        "wd-empty-refresh",
        Variant::Outline,
        Size::Sm,
        running,
        Some(&I::REFRESH_CW),
        &label,
        !running,
    );
    if !running {
        refresh = refresh.on_press(|a: &mut App| super::actions::sync(a, false));
    }
    ui::card(tk)
        .child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.625))
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .border_layout()
                .child(
                    text(t("connections:detail.recentTransactions.title"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg),
                ),
        )
        .child(
            col()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(1.5))
                .gap(tk.r(0.75))
                .items_start()
                .child(
                    text(t("connections:detail.recentTransactions.empty"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                )
                .child(
                    row().gap(tk.r(0.5)).child(refresh).child(
                        button(
                            tk,
                            "wd-empty-import",
                            Variant::Outline,
                            Size::Sm,
                            Some(&I::PLUS),
                            &t("connections:detail.recentTransactions.importFile"),
                            true,
                        )
                        .role("link")
                        .on_press(|a: &mut App| a.navigate("/imports")),
                    ),
                ),
        )
}

fn table(app: &App, tk: &Tk, c: &Conn, rows: &[Value], width: f32) -> El {
    let d = &app.wallets.detail;
    let hide = app.prefs.hide_sensitive();
    let (cur, _) = super::fiat(app);
    let show_type = width >= tk.r(42.0);
    let show_value = width >= tk.r(48.0);
    let show_status = width >= tk.r(36.0);
    let total = c.transaction_count.unwrap_or(rows.len() as f64);
    let visible: Vec<RowData> = rows.iter().take(d.tx_visible).map(parse_row).collect();
    let remaining = rows.len().saturating_sub(visible.len());
    // Column widths: content-sized (the table's auto layout), the description takes the rest.
    let w_date = tk.r(1.5) + 6.5 * 16.0;
    // The other columns size to their widest cell (estimated from the text, as the table's auto
    // layout measures it); the description takes the rest (`max-w-0 w-full`).
    let chars = |s: &str| s.chars().count() as f32;
    let hdr = |k: &str| chars(&t(k)) * 7.4;
    let w_type = visible
        .iter()
        .map(|r| {
            rune::text::measure(&r.type_label, &[], tk.tsm(400.0), None).0
                + 1.0
                + tk.r(crate::ui::table::LEAD + crate::ui::table::LEAD_GAP)
        })
        .fold(hdr("connections:detail.transactionsTable.type"), f32::max)
        + tk.r(1.0);
    // Amounts and values are measured in their own font, never cut: a character estimate ran
    // an 8-decimal amount past its cell.
    let measure =
        |s: &str, style: rune::TextStyle| rune::text::measure(s, &[], style, None).0 + 1.0;
    let w_amount = visible
        .iter()
        .map(|r| {
            measure(
                &btc(r.amount_btc, 8, r.amount_btc != 0.0),
                tk.tsm(500.0).features("'tnum' 1"),
            )
        })
        .fold(hdr("connections:detail.transactionsTable.amount"), f32::max)
        + tk.r(1.0);
    let w_value = visible
        .iter()
        .map(|r| {
            measure(
                &r.fiat
                    .map(|x| crate::format::fiat(x.abs(), r.fiat_cur.as_deref().unwrap_or(&cur)))
                    .unwrap_or_else(|| t("common:state.unpriced")),
                tk.txs(400.0).features("'tnum' 1"),
            )
        })
        .fold(hdr("connections:detail.transactionsTable.value"), f32::max)
        + tk.r(1.0);
    let w_status = visible
        .iter()
        .filter(|r| r.status != "confirmed")
        .map(|r| chars(&t(&format!("overview:txStatus.{}", r.status))) * 5.6 + 12.8)
        .fold(hdr("connections:detail.transactionsTable.status"), f32::max)
        + tk.r(1.5);
    use crate::ui::table as tb;
    let head = |s: &str| tb::th_text(tk, s.to_owned());
    let mut hr = tb::head(tk).h(tk.r(tb::HEAD_H)).center_y();
    hr = hr.child(
        row()
            .w(w_date)
            .pl(tk.r(1.0))
            .pr(tk.r(0.5))
            .child(head(&t("connections:detail.transactionsTable.date"))),
    );
    if show_type {
        hr = hr.child(
            row()
                .w(w_type)
                .px(tk.r(0.5))
                .child(head(&t("connections:detail.transactionsTable.type"))),
        );
    }
    hr = hr.child(
        row()
            .grow(1.0)
            .min_w(0.0)
            .px(tk.r(0.5))
            .child(head(&t("connections:detail.transactionsTable.description"))),
    );
    hr = hr.child(
        row()
            .w(w_amount)
            .px(tk.r(0.5))
            .justify_end()
            .child(head(&t("connections:detail.transactionsTable.amount"))),
    );
    if show_value {
        hr = hr.child(
            row()
                .w(w_value)
                .px(tk.r(0.5))
                .justify_end()
                .child(head(&t("connections:detail.transactionsTable.value"))),
        );
    }
    if show_status {
        hr = hr.child(
            row()
                .w(w_status)
                .pl(tk.r(0.5))
                .pr(tk.r(1.0))
                .child(head(&t("connections:detail.transactionsTable.status"))),
        );
    }
    let mut body = col().w_full();
    let n = visible.len();
    for (i, r) in visible.into_iter().enumerate() {
        let id = r.id.clone();
        let (fb, ff, fr) = flow_chip(tk, r.flow);
        let mut label = row_label(&r, hide, &cur);
        #[cfg(feature = "pro")]
        let local_note = (!hide)
            .then(|| {
                s(&rows[i], "externalId").and_then(|id| d.queue.workspace["note"][id].as_str())
            })
            .flatten();
        #[cfg(feature = "pro")]
        if let Some(note) = local_note {
            label.push_str(" · ");
            label.push_str(note);
        }
        let marker = super::proofs::marker(app, tk, &rows[i]).map(|(status, el)| {
            label.push_str(" · ");
            label.push_str(&status);
            el
        });
        let tr0 = tb::tr(tk, i + 1 == n)
            .key(format!("wd-tx-{}", r.id))
            .min_h(tk.r(2.75))
            .role("button")
            .label(label)
            .focusable(true);
        let selected = !id.is_empty() && app.detail.open.as_ref().and_then(|o| o.id()) == Some(&id);
        let mut tr_ = tb::interactive(tr0, tk, selected)
            .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"));
        tr_ = tr_.child(
            row().w(w_date).pl(tk.r(1.0)).pr(tk.r(0.5)).child(
                text(r.date.clone())
                    .font(tk.txs(400.0).features("'tnum' 1"))
                    .color(tk.muted_fg),
            ),
        );
        if show_type {
            // The direction tile in the leading slot, then the type.
            let glyph = match r.flow {
                "incoming" => &I::ARROW_DOWN_RIGHT,
                "outgoing" => &I::ARROW_UP_RIGHT,
                _ => &I::ARROW_LEFT_RIGHT,
            };
            let tile = row()
                .size(tk.r(tb::LEAD), tk.r(tb::LEAD))
                .center()
                .radius(tk.r(0.375))
                .fill(fb)
                .border(1.0, fr)
                .border_layout()
                .a11y_hidden()
                .child(ic(glyph, tk.r(0.875), ff));
            tr_ = tr_.child(
                row()
                    .w(w_type)
                    .px(tk.r(0.5))
                    .gap(tk.r(tb::LEAD_GAP))
                    .center_y()
                    .min_w(0.0)
                    .child(tile)
                    .child(tb::cell_text(r.type_label.clone(), tk.tsm(400.0), tk.fg)),
            );
        }
        let desc = if hide {
            sensitive(r.counterparty.clone(), tk.tsm(400.0), tk.fg, true).truncate()
        } else {
            tb::cell_text(r.counterparty.clone(), tk.tsm(400.0), tk.fg)
        };
        #[cfg(feature = "pro")]
        let desc = if let Some(note) = local_note {
            col().grow(1.).min_w(0.).child(desc).child(
                text(note.to_owned())
                    .font(tk.txs(440.))
                    .color(tk.muted_fg)
                    .truncate(),
            )
        } else {
            desc
        };
        tr_ = tr_.child(
            row()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .center_y()
                .gap(tk.r(0.42))
                .px(tk.r(0.5))
                .child(desc.shrink())
                .children(marker),
        );
        let amount = btc(r.amount_btc, 8, r.amount_btc != 0.0);
        tr_ = tr_.child(
            row()
                .w(w_amount)
                .px(tk.r(0.5))
                .justify_end()
                .child(sensitive(
                    amount,
                    tk.tsm(500.0).features("'tnum' 1"),
                    amount_ink(tk, r.flow),
                    hide,
                )),
        );
        if show_value {
            let v = match r.fiat {
                None => t("common:state.unpriced"),
                Some(x) => crate::format::fiat(x.abs(), r.fiat_cur.as_deref().unwrap_or(&cur)),
            };
            tr_ = tr_.child(
                row()
                    .w(w_value)
                    .px(tk.r(0.5))
                    .justify_end()
                    .child(sensitive(
                        v,
                        tk.txs(400.0).features("'tnum' 1"),
                        tk.muted_fg,
                        hide,
                    )),
            );
        }
        if show_status {
            // A chip only while the transaction needs a look; a confirmed one shows none.
            let cell = row().w(w_status).pl(tk.r(0.5)).pr(tk.r(1.0)).min_w(0.0);
            let tone = match r.status {
                "pending" => Some(tb::Tone::Warning),
                "review" => Some(tb::Tone::Info),
                "confirmed" => None,
                _ => Some(tb::Tone::Danger),
            };
            tr_ = tr_.child(match tone {
                Some(tone) => cell.child(tb::chip(
                    tk,
                    tone,
                    None,
                    t(&format!("overview:txStatus.{}", r.status)),
                )),
                None => cell,
            });
        }
        body = body.child(tr_);
    }
    // While rows are left to show (read, or still with the daemon), the next show as the
    // table's end scrolls into view.
    let paged = super::pages::use_pages(app, c);
    if remaining > 0 || (!paged && d.tx_cursor.is_some()) {
        body = body.child(crate::ui::more::end("wd-tx", n, more));
    }
    let label = c.label.clone();
    let mut actions = row().gap(tk.r(0.25)).center_y();
    actions = actions.child(
        crate::ui::button::button_trailing(
            tk,
            "wd-tx-open-all",
            Variant::Link,
            Size::Xs,
            None,
            &t("connections:detail.transactionsTable.openAll"),
            &I::ARROW_RIGHT,
            true,
        )
        .role("link")
        .on_press(move |a: &mut App| {
            a.navigate(&format!(
                "/transactions?wallet={}",
                super::notices_enc(&label)
            ))
        }),
    );
    let footer = row()
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(
            text(tr(
                "connections:detail.transactionsTable.showing",
                &[("shown", &count(n as f64)), ("total", &count(total))],
            ))
            .font(tk.txs(400.0).features("'tnum' 1"))
            .color(tk.muted_fg),
        )
        .child(actions);
    // shadcn's `overflow-x-auto` container: the description (`max-w-0 w-full`) gives way
    // first; below the other columns' widths the table scrolls sideways.
    let least = w_date
        + w_amount
        + tk.r(5.5)
        + [
            (show_type, w_type),
            (show_value, w_value),
            (show_status, w_status),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, w)| w)
        .sum::<f32>();
    let (table_w, overflow) = crate::ui::table::fit(width - 2.0, least);
    let grid = col().w(table_w).child(hr).child(body);
    let grid = crate::ui::table::hscroll_if(
        "wd-tx-scroll",
        t("connections:detail.recentTransactions.title"),
        overflow,
        grid,
    );
    let panel = ui::card(tk);
    let panel = if paged {
        panel.children(super::pages::controls(app, tk, Tab::Transactions))
    } else {
        panel
    };
    panel.child(grid).child(footer)
}

/// The row's accessible name: its cells' text, as the web's `role="button"` row reads.
fn row_label(r: &RowData, hide: bool, cur: &str) -> String {
    let mask = |s: String| {
        if hide {
            crate::theme::MASK.to_owned()
        } else {
            s
        }
    };
    let value = match r.fiat {
        None => t("common:state.unpriced"),
        Some(x) => crate::format::fiat(x.abs(), r.fiat_cur.as_deref().unwrap_or(cur)),
    };
    format!(
        "{} {} {} {} {} {}",
        r.date,
        r.type_label,
        mask(r.counterparty.clone()),
        mask(btc(r.amount_btc, 8, r.amount_btc != 0.0)),
        mask(value),
        t(&format!("overview:txStatus.{}", r.status))
    )
}

#[allow(dead_code)]
fn _e() -> El {
    el()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn localize_daemon_directions_only_when_there_are_no_real_tags() {
        for (tag, amount, flow) in [
            ("outbound", -220_000, "outgoing"),
            ("inbound", 5, "incoming"),
        ] {
            let mut tx = json!({"tag":tag, "amountSat":amount, "tags":[]});
            assert_eq!(
                parse_row(&tx).type_label,
                t(&format!("overview:txFlow.{flow}"))
            );
            tx["tags"] = json!([tag]);
            assert_eq!(parse_row(&tx).type_label, tag);
        }
        let review = json!({"tag":"Review", "tags":[]});
        assert_eq!(
            parse_row(&review).type_label,
            t("transactions:classification.review")
        );
    }

    fn rows(ids: std::ops::Range<usize>) -> Vec<Value> {
        ids.map(|i| json!({"id": format!("t{i}")})).collect()
    }

    fn fetches(app: &App) -> Vec<Value> {
        app.sent
            .iter()
            .filter(|(k, a)| k == "ui.transactions.list" && a.get("cursor").is_some())
            .map(|(_, a)| a.clone())
            .collect()
    }

    fn fetch_id(app: &App) -> String {
        app.pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "wallets.detail.txs_more")
            .map(|(id, _)| id.clone())
            .expect("the next page was asked for")
    }

    fn page_of(app: &mut App, loaded: usize, cursor: Option<&str>) {
        let d = &mut app.wallets.detail;
        d.wallet = "w1".into();
        d.txs = Read::Ready(rows(0..loaded));
        d.tx_cursor = cursor.map(str::to_owned);
        d.tx_visible = PAGE;
    }

    /// The bottom first shows the rows already read, 25 at a time, without asking the daemon.
    #[test]
    fn the_bottom_shows_read_rows_first() {
        let mut app = crate::app::tests::quiet_app();
        page_of(&mut app, 100, Some("c1"));
        more(&mut app);
        assert_eq!(app.wallets.detail.tx_visible, 2 * PAGE);
        assert!(fetches(&app).is_empty());
    }

    /// Past the rows read, the bottom asks for the next page once (the first read's filters and
    /// its cursor), and the answer extends the table: 100 shown of 113 is not the end.
    #[test]
    fn past_the_read_rows_the_bottom_reads_the_next_page() {
        let mut app = crate::app::tests::quiet_app();
        page_of(&mut app, 100, Some("c1"));
        app.wallets.detail.tx_visible = 100;
        more(&mut app);
        more(&mut app);
        let sent = fetches(&app);
        assert_eq!(sent.len(), 1, "one page at a time: {sent:?}");
        assert_eq!(sent[0]["wallet"], "w1");
        assert_eq!(
            sent[0]["limit"],
            json!(crate::wallets::detail::RECENT_LIMIT)
        );
        assert_eq!(sent[0]["cursor"], "c1");
        assert_eq!(app.wallets.detail.tx_visible, 100 + PAGE);
        let id = fetch_id(&app);
        crate::app::tests::drop_answers(&mut app); // the unit app's transport error
        let mut page = rows(99..113);
        page[0]["dup"] = json!(true);
        crate::app::tests::answer(
            &mut app,
            &id,
            "ui.transactions.list",
            json!({"txs": page, "filters": {"wallet": "w1"}, "hasMore": false, "nextCursor": null}),
        );
        app.pump();
        let d = &app.wallets.detail;
        let ids: Vec<&str> = d
            .txs
            .ready()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert_eq!(ids.len(), 113, "the row already shown is not repeated");
        assert_eq!(ids[112], "t112");
        assert!(d.tx_cursor.is_none() && d.tx_fetch.is_none());
        more(&mut app);
        assert_eq!(fetches(&app).len(), 1, "no more pages to ask for");
    }

    /// A page asked for one wallet never lands on the next one opened.
    #[test]
    fn a_page_for_a_wallet_left_is_dropped() {
        let mut app = crate::app::tests::quiet_app();
        page_of(&mut app, 100, Some("c1"));
        app.wallets.detail.tx_visible = 100;
        more(&mut app);
        let id = fetch_id(&app);
        crate::app::tests::drop_answers(&mut app);
        app.wallets.detail = Default::default();
        page_of(&mut app, 10, None);
        crate::app::tests::answer(
            &mut app,
            &id,
            "ui.transactions.list",
            json!({"txs": rows(100..113), "filters": {"wallet": "w1"}, "hasMore": false}),
        );
        app.pump();
        assert_eq!(app.wallets.detail.txs.ready().unwrap().len(), 10);
    }

    /// A failed page leaves the cursor: the next time the page reaches its bottom asks again.
    #[test]
    fn a_failed_page_is_asked_for_again() {
        let mut app = crate::app::tests::quiet_app();
        page_of(&mut app, 100, Some("c1"));
        app.wallets.detail.tx_visible = 100;
        more(&mut app);
        app.pump(); // the unit app's transport error
        assert!(app.wallets.detail.tx_fetch.is_none());
        more(&mut app);
        assert_eq!(fetches(&app).len(), 2);
    }

    /// The wallet page in a headless window of `size`, holding the first 100 of 113 rows.
    fn wallet_page(size: (f32, f32)) -> rune::Runtime<App> {
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            poll: Some(crate::poll),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", size, crate::app::tests::quiet_app, crate::view)
        });
        let mut rt = spec.headless_runtime(size, rune::Env::new(true, 1.0));
        rt.state.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Book".into(),
            ..Default::default()
        });
        rt.state.reads.insert(
            "ui.overview.snapshot".into(),
            crate::app::Reply {
                kind: "ui.overview.snapshot".into(),
                data: json!({"connections": [{"id": "w1", "label": "Imported", "kind": "exchange",
                    "transaction_count": 113}]}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        rt.state.route = crate::app::Route("/connections/w1".into());
        // The page's own reads fail at once in the unit app; then it holds the first page.
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(rt.state.wallets.detail.wallet, "w1");
        page_of(&mut rt.state, 100, Some("c1"));
        rt
    }

    /// In the window: scrolling the wallet page to its bottom shows the next rows, and past the
    /// rows read it asks the daemon for the next page.
    #[test]
    fn scrolling_the_page_to_its_bottom_shows_more() {
        let size = (1280.0, 800.0);
        let mut rt = wallet_page(size);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(
            rt.state.wallets.detail.tx_visible, PAGE,
            "nothing more before a scroll"
        );
        let bottom = |rt: &mut rune::Runtime<App>| {
            for _ in 0..40 {
                rt.wheel(size.0 / 2.0, size.1 / 2.0, -4000.0);
                rt.frame(1.0 / 60.0);
            }
        };
        bottom(&mut rt);
        assert!(
            rt.state.wallets.detail.tx_visible > PAGE,
            "the bottom showed more rows"
        );
        for _ in 0..6 {
            bottom(&mut rt);
        }
        assert!(rt.state.wallets.detail.tx_visible > 100);
        assert_eq!(fetches(&rt.state).len(), 1, "{:?}", fetches(&rt.state));
    }

    /// A window taller than the first rows fills itself: with nothing to scroll, the end of
    /// the table is in view at once and the next rows show until it is not.
    #[test]
    fn a_tall_window_fills_without_a_scroll() {
        let mut rt = wallet_page((1280.0, 2400.0));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let shown = rt.state.wallets.detail.tx_visible;
        assert!(shown > PAGE && shown < 100, "{shown}");
        assert!(fetches(&rt.state).is_empty());
    }
}
