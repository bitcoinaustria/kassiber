//! The tabs strip and the Transactions tab: `WalletTransactionsTable` (the wallet's rows, newest
//! first, 25 more each time the page is scrolled to its bottom, opening in the docked detail), its
//! loading skeleton and empty state.

use rune::{El, col, el, row, text};
use serde_json::Value;

use super::ui;
use super::{Read, Tab, btc, count, f, s};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::transactions::{amount_color, flow_chip, flow_glyph, flow_tile, model::Flow};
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
    flow: Flow,
    type_label: String,
    counterparty: String,
    amount_btc: f64,
    fiat: Option<f64>,
    fiat_cur: Option<String>,
    status: &'static str,
}

/// `fmtShortTxid`.
pub(super) fn short_txid(v: &str) -> String {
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
        Flow::Transfer
    } else if matches!(ty, "Swap" | "Mint" | "Melt") {
        Flow::Swap
    } else if amount_sat >= 0.0 {
        Flow::Incoming
    } else {
        Flow::Outgoing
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
    let waiting = s(tx, "quarantineReason") == Some("pending_onchain_confirmation")
        && s(tx, "reviewStatus").is_none_or(str::is_empty)
        && f(tx, "conf").unwrap_or(0.) == 0.;
    let type_label = match first {
        "Review" if waiting && untagged => t(&format!("overview:txFlow.{}", flow.param())),
        "" => t(&format!("overview:txFlow.{}", flow.param())),
        "outbound" | "inbound" | "Unlabeled" if untagged => {
            t(&format!("overview:txFlow.{}", flow.param()))
        }
        "Review" if untagged => t("transactions:classification.review"),
        _ => crate::overview::l10n::transaction_type(first),
    };
    let status = match s(tx, "queueStatus") {
        Some("review") if waiting => "mempool",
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

#[cfg(feature = "pro")]
use super::draft::queue;

/// Keep space for the latest observations even with a full signing queue.
#[cfg(feature = "pro")]
const PREVIEW_DRAFTS: usize = 2;

pub(super) fn more_drafts(app: &App, c: &Conn) -> bool {
    #[cfg(feature = "pro")]
    {
        let n = queue::entries(app, c).take(PREVIEW_DRAFTS + 1).count();
        n > PREVIEW_DRAFTS || n + app.wallets.detail.recent.len() > 4
    }
    #[cfg(not(feature = "pro"))]
    {
        let _ = (app, c);
        false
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
    #[cfg(feature = "pro")]
    let drafts = queue::entries(app, c).next().is_some();
    #[cfg(not(feature = "pro"))]
    let drafts = false;
    if drafts {
        let list = if preview {
            recent(app, tk, c, rows, width)
        } else {
            table(app, tk, c, rows, width)
        };
        return match &d.txs {
            Read::Loading => col()
                .w_full()
                .child(list)
                .child(ui::skeleton(tk, None, tk.r(2.))),
            Read::Failed(_) => col().w_full().child(list).child(
                ui::helper(tk, &t("connections:detail.recentTransactions.unavailable"))
                    .key("wd-activity-failed"),
            ),
            Read::Ready(_) => list,
        };
    }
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
        return recent(app, tk, c, rows, width);
    }
    table(app, tk, c, rows, width)
}

/// Keep the same descriptions, proofs, valuation and detail links as the
/// ledger. The short overview has no horizontal table or empty status cells.
fn recent(app: &App, tk: &Tk, _c: &Conn, rows: &[Value], width: f32) -> El {
    use crate::ui::table as tb;
    let hide = app.prefs.hide_sensitive();
    let (currency, _) = super::fiat(app);
    let mut list = col().key("wd-latest").w_full();
    let narrow = width < tk.r(37.);
    #[cfg(feature = "pro")]
    let rows = {
        let drafts = queue::entries(app, _c)
            .take(PREVIEW_DRAFTS)
            .collect::<Vec<_>>();
        let rows = &rows[..rows.len().min(4 - drafts.len())];
        for (i, draft) in drafts.iter().enumerate() {
            let warning = draft.warning();
            let color = if warning { tk.alert.text } else { tk.muted_fg };
            let sub = format!(
                "{} · {}",
                t("connections:workspace.savedProposal"),
                draft.status
            );
            let item = draft
                .row(app, tk, i, rows.is_empty() && i + 1 == drafts.len())
                .gap(tk.r(if narrow { 0.6 } else { 0.85 }))
                .py(tk.r(0.7))
                .px(tk.r(0.65))
                .child(
                    row()
                        .size(tk.r(2.2), tk.r(2.2))
                        .center()
                        .radius(tk.r(1.1))
                        .fill(tk.muted)
                        .a11y_hidden()
                        .child(ic(
                            if warning {
                                &I::TRIANGLE_ALERT
                            } else {
                                &I::SQUARE_PEN
                            },
                            tk.r(1.1),
                            color,
                        )),
                )
                .child(
                    col()
                        .w(0.)
                        .grow(1.)
                        .min_w(0.)
                        .gap(tk.r(0.19))
                        .child(tb::cell_text(
                            draft.destination.clone(),
                            tk.tsm(540.),
                            tk.fg,
                        ))
                        .child(tb::cell_text(sub, tk.txs(440.), color)),
                )
                .child(
                    text(draft.amount.clone())
                        .font(tk.tsm(560.).features("'tnum' 1"))
                        .color(tk.fg),
                );
            list = list.child(item).children(draft.details(app, tk));
        }
        rows
    };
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
        let chip = flow_chip(tk, r.flow);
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
                    .fill(chip.bg)
                    .a11y_hidden()
                    .child(ic(flow_glyph(r.flow), tk.r(1.2), chip.fg)),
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
        if let Some(state) = status_chip(tk, r.status) {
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
            amount_color(tk, r.flow),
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

fn status_chip(tk: &Tk, status: &str) -> Option<El> {
    use crate::ui::table::{Tone, chip};
    let tone = match status {
        "confirmed" => return None,
        "mempool" => Tone::Info,
        "pending" => Tone::Warning,
        "review" => Tone::Info,
        _ => Tone::Danger,
    };
    Some(chip(
        tk,
        tone,
        None,
        t(&format!("overview:txStatus.{status}")),
    ))
}

fn table(app: &App, tk: &Tk, c: &Conn, rows: &[Value], width: f32) -> El {
    let d = &app.wallets.detail;
    let hide = app.prefs.hide_sensitive();
    let (cur, _) = super::fiat(app);
    let show_type = width >= tk.r(42.0);
    let show_value = !rows.is_empty() && width >= tk.r(48.0);
    let total = c
        .transaction_count
        .unwrap_or((d.pages.skipped() + rows.len()) as f64);
    let paged = super::pages::windowed(app, c);
    let visible: Vec<RowData> = rows
        .iter()
        .take(if paged { rows.len() } else { d.tx_visible })
        .map(parse_row)
        .collect();
    let remaining = rows.len().saturating_sub(visible.len());
    use crate::ui::table::{self as tb, text_width as measure};
    let hdr = |key| tb::header_width(tk, key);
    #[cfg(feature = "pro")]
    let drafts = queue::entries(app, c).collect::<Vec<_>>();
    let has_status = visible.iter().any(|r| r.status != "confirmed");
    #[cfg(feature = "pro")]
    let has_status = has_status || !drafts.is_empty();
    let show_status = has_status && width >= tk.r(36.);
    let w_date = visible
        .iter()
        .map(|r| measure(&r.date, tk.txs(400.).features("'tnum' 1")))
        .fold(hdr("connections:detail.transactionsTable.date"), f32::max)
        + tk.r(1.5);
    let w_type = visible
        .iter()
        .map(|r| measure(&r.type_label, tk.tsm(400.)) + tk.r(tb::LEAD + tb::LEAD_GAP))
        .fold(hdr("connections:detail.transactionsTable.type"), f32::max)
        + tk.r(1.);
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
    #[cfg(feature = "pro")]
    let w_amount = drafts
        .iter()
        .map(|r| measure(&r.amount, tk.tsm(500.).features("'tnum' 1")) + tk.r(1.))
        .fold(w_amount, f32::max);
    #[cfg(feature = "pro")]
    let w_type = if drafts.is_empty() {
        w_type
    } else {
        w_type.max(
            measure(&t("overview:txFlow.outgoing"), tk.tsm(400.))
                + tk.r(1. + crate::ui::table::LEAD + crate::ui::table::LEAD_GAP),
        )
    };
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
        .map(|r| measure(&t(&format!("overview:txStatus.{}", r.status)), tk.txs(500.)))
        .fold(hdr("connections:detail.transactionsTable.status"), f32::max)
        + tk.r(1.5);
    #[cfg(feature = "pro")]
    let w_status = drafts
        .iter()
        .map(|r| measure(&r.status, tk.txs(500.)) + tk.r(2.6))
        .fold(w_status, f32::max);
    #[cfg(feature = "pro")]
    let w_date = if drafts.is_empty() {
        w_date
    } else {
        // The disclosure chevron and, on narrow screens, the progress line share this column.
        let label = measure(&t("connections:workspace.savedProposal"), tk.txs(500.))
            + tk.r(1.5 + 0.85 + 0.35);
        w_date.max(label)
    };
    let w_date = if has_status && !show_status {
        w_date.max(w_status)
    } else {
        w_date
    };
    let head = |s: &str| tb::th_text(tk, s.to_owned());
    let mut hr = tb::transaction_head(tk);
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
    let n = visible.len();
    let theme = tk.clone();
    let build = move |app: &App, i: usize| {
        let tk = &theme;
        let d = &app.wallets.detail;
        let Some(rows) = d.txs.ready() else {
            return el();
        };
        let Some(raw) = rows.get(i) else {
            return el();
        };
        let r = parse_row(raw);
        let id = r.id.clone();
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
            col()
                .w(w_date)
                .pl(tk.r(1.0))
                .pr(tk.r(0.5))
                .child(
                    text(r.date.clone())
                        .font(tk.txs(400.0).features("'tnum' 1"))
                        .color(tk.muted_fg),
                )
                .children((!show_status).then(|| status_chip(tk, r.status)).flatten()),
        );
        if show_type {
            let tile = flow_tile(tk, r.flow);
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
                    amount_color(tk, r.flow),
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
            tr_ = tr_.child(
                row()
                    .w(w_status)
                    .pl(tk.r(0.5))
                    .pr(tk.r(1.))
                    .min_w(0.)
                    .children(status_chip(tk, r.status)),
            );
        }
        tr_
    };
    let body = if paged {
        col()
            .key("wd-transaction-rows")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                n,
                tk.r(2.75),
                |app: &App, i| {
                    let row = app.wallets.detail.txs.ready().and_then(|v| v.get(i));
                    std::borrow::Cow::Owned(format!(
                        "wd-tx-{}",
                        row.map_or_else(
                            || i.to_string(),
                            |r| r["id"]
                                .as_str()
                                .map_or_else(|| r["id"].to_string(), str::to_owned)
                        )
                    ))
                },
                build,
            )
            .virtual_rows_version((
                n,
                rows.first().map(|r| r["id"].to_string()),
                rows.last().map(|r| r["id"].to_string()),
            ))
            .on_visible_rows(super::pages::visible)
    } else {
        let body = col().w_full().children((0..n).map(|i| build(app, i)));
        body.children(
            (remaining > 0 || d.tx_cursor.is_some())
                .then(|| crate::ui::more::end("wd-tx", n, more)),
        )
    };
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
                &[
                    ("shown", &count((d.pages.skipped() + n) as f64)),
                    ("total", &count(total)),
                ],
            ))
            .font(tk.txs(400.0).features("'tnum' 1"))
            .color(tk.muted_fg),
        )
        .child(actions);
    // shadcn's `overflow-x-auto` container: the description (`max-w-0 w-full`) gives way
    // first; below the other columns' widths the table scrolls sideways.
    let least = w_date
        + w_amount
        + (hdr("connections:detail.transactionsTable.description") + tk.r(1.)).max(tk.r(5.5))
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
    let grid = col().w(table_w).child(hr);
    // Keep saved proposals outside the virtual observation index. Cursor
    // ranges, scroll anchors, totals and the book ledger stay chain-only.
    #[cfg(feature = "pro")]
    let grid =
        {
            let mut grid = grid;
            for (i, draft) in drafts.iter().enumerate() {
                let status = tb::chip(
                    tk,
                    if draft.warning() {
                        tb::Tone::Danger
                    } else {
                        tb::Tone::Neutral
                    },
                    Some(if draft.warning() {
                        &I::TRIANGLE_ALERT
                    } else {
                        &I::PENCIL
                    }),
                    draft.status.clone(),
                )
                .help(draft.progress.clone());
                let mut first = col().w(w_date).pl(tk.r(1.)).pr(tk.r(0.5)).child(
                    row()
                        .center_y()
                        .gap(tk.r(0.35))
                        .child(ic(
                            if draft.expanded {
                                &I::CHEVRON_DOWN
                            } else {
                                &I::CHEVRON_RIGHT
                            },
                            tk.r(0.85),
                            tk.muted_fg,
                        ))
                        .child(
                            text(t("connections:workspace.savedProposal"))
                                .font(tk.txs(500.))
                                .color(tk.muted_fg),
                        ),
                );
                let status = if show_status {
                    Some(status)
                } else {
                    first = first.child(status);
                    None
                };
                let mut item = draft
                    .row(app, tk, i, n == 0 && i + 1 == drafts.len())
                    .min_h(tk.r(2.75))
                    .child(first);
                if show_type {
                    item = item.child(
                        row()
                            .w(w_type)
                            .px(tk.r(0.5))
                            .gap(tk.r(tb::LEAD_GAP))
                            .center_y()
                            .child(
                                row()
                                    .size(tk.r(tb::LEAD), tk.r(tb::LEAD))
                                    .center()
                                    .radius(tk.r(0.375))
                                    .fill(tk.muted)
                                    .a11y_hidden()
                                    .child(ic(&I::ARROW_UP_RIGHT, tk.r(0.875), tk.muted_fg)),
                            )
                            .child(tb::cell_text(
                                t("overview:txFlow.outgoing"),
                                tk.tsm(400.),
                                tk.fg,
                            )),
                    );
                }
                item = item
                    .child(row().grow(1.).w(0.).min_w(0.).px(tk.r(0.5)).child(
                        tb::cell_text(draft.destination.clone(), tk.tsm(400.), tk.fg).shrink(),
                    ))
                    .child(
                        row().w(w_amount).px(tk.r(0.5)).justify_end().child(
                            text(draft.amount.clone())
                                .font(tk.tsm(500.).features("'tnum' 1"))
                                .color(tk.fg),
                        ),
                    );
                if show_value {
                    item = item.child(row().w(w_value));
                }
                if let Some(status) = status {
                    item = item.child(row().w(w_status).pl(tk.r(0.5)).pr(tk.r(1.)).child(status));
                }
                grid = grid.child(item).children(draft.details(app, tk));
            }
            grid
        };
    let grid = grid.child(body);
    let grid = super::pages::viewport(
        app,
        tk,
        "wd-tx-scroll",
        t("connections:detail.recentTransactions.title"),
        overflow,
        grid,
    );
    let panel = ui::card(tk);
    let panel = if paged {
        panel.children(super::pages::retry(app, tk, Tab::Transactions))
    } else {
        panel
    };
    panel.child(grid).children((n > 0).then_some(footer))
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
    fn mempool_does_not_imply_a_signature_or_manual_task() {
        let mut tx = json!({"queueStatus":"review","tag":"Review","tags":[],"quarantineReason":"pending_onchain_confirmation","amountSat":-1000});
        let row = parse_row(&tx);
        assert_eq!(row.status, "mempool");
        assert_eq!(row.type_label, t("overview:txFlow.outgoing"));
        tx["reviewStatus"] = json!("review");
        assert_eq!(parse_row(&tx).status, "review");
    }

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

    #[test]
    fn dates_amounts_and_pending_state_fit_at_desktop_scales() {
        use crate::i18n::{Lang, lang, set_lang};
        let previous = lang();
        for (locale, width, scale) in [
            (Lang::En, 1120., 1.),
            (Lang::De, 960., 1.2),
            (Lang::De, 540., 1.2),
        ] {
            set_lang(locale);
            let size = (width, 450.);
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-columns",
                size,
                crate::app::tests::quiet_app,
                |a: &App, _: &mut rune::Cx<App>| {
                    let c = Conn {
                        kind: "descriptor".into(),
                        id: "w1".into(),
                        ..Default::default()
                    };
                    rune_kit::root(panel(a, &a.tk(), &c, a.shell.window_w), vec![])
                },
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.prefs.scale = scale;
                a.shell.window_w = width;
                a.route = crate::app::Route("/connections/w1".into());
                let d = &mut a.wallets.detail;
                d.generation = a.book_generation;
                d.wallet = "w1".into();
                d.tab = Tab::Transactions;
                d.txs = Read::Ready(vec![json!({"id":"row","date":"2026-11-03 18:25",
                    "queueStatus":"pending","counter":"Sample","amountSat":-123456789012_i64})]);
                #[cfg(feature = "pro")]
                {
                    a.prefs.experimental_pro = true;
                    d.policy = crate::wallets::detail::signers::Policy::Ready {
                        required: 2,
                        total: 2,
                    };
                    d.queue.set_saved(&json!({"revision":"r","amount_sat":10000,
                        "recipient":"demo","required":2,"signed_count":1}));
                }
            });
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            let elements = rt.elements();
            let check = |label: &str| {
                let cell = elements
                    .iter()
                    .find(|e| e.text.as_deref() == Some(label))
                    .unwrap_or_else(|| panic!("missing {label} at {width}"));
                assert!(
                    !cell.text_cut && cell.text_size.is_none_or(|[w, _]| w <= cell.rect[2] + 1.5),
                    "{label} clipped at {width}"
                );
            };
            check(&t("overview:txStatus.pending"));
            check(&crate::format::tx_date("2026-11-03 18:25", false));
            check(&btc(-1234.56789012, 8, true));
            #[cfg(feature = "pro")]
            {
                check(&t("connections:workspace.savedProposal"));
                check(&format!(
                    "{} · 1/2",
                    t("connections:workspace.continueSigning")
                ));
            }
        }
        set_lang(previous);
    }

    #[test]
    fn wallet_scroll_requests_one_local_chunk_at_the_edge() {
        let size = (1120., 620.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet-transactions",
            size,
            crate::app::tests::quiet_app,
            |a: &App, _: &mut rune::Cx<App>| {
                let c = Conn {
                    kind: "descriptor".into(),
                    id: "w1".into(),
                    ..Default::default()
                };
                rune_kit::root(
                    col()
                        .w_full()
                        .h_full()
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(panel(a, &a.tk(), &c, 1120.)),
                    vec![],
                )
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.route = crate::app::Route("/connections/w1".into());
            a.wallets.detail.generation = a.book_generation;
            a.wallets.detail.tab = Tab::Transactions;
            page_of(a, 100, Some("c1"));
        });
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert!(fetches(&rt.state).is_empty());
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("wd-tx-t99"))
        );
        for _ in 0..40 {
            rt.wheel(500., 300., -240.);
            rt.frame(1. / 60.);
        }
        let sent = fetches(&rt.state);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["cursor"], "c1");
        assert_eq!(sent[0]["wallet"], "w1");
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
}
