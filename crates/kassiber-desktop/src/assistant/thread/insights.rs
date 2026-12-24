//! Shortcuts based only on completed local tool envelopes, never answer text.
use rune::{El, col, row, text};
use serde_json::Value;

use super::{message, visual};
use crate::app::App;
use crate::assistant::model::{Msg, ToolStatus};
use crate::i18n::{t, tc};
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};

fn data<'a>(m: &'a Msg, name: &str) -> Option<&'a Value> {
    m.tool_calls
        .iter()
        .rev()
        .filter(|c| c.name == name && c.status == ToolStatus::Done)
        .filter_map(|c| c.result.as_ref())
        .find(|r| r["kind"] == name)
        .map(|r| &r["data"])
}

fn panel(tk: &Tk) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .padding(tk.r(0.75))
        .radius(tk.r(0.625))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.card)
        .mb(tk.r(0.5))
}

pub(super) fn review(app: &App, tk: &Tk, m: &Msg) -> Option<El> {
    let work = data(m, "ui.review.worklist").map(|d| &d["sections"]);
    let summary = data(m, "ui.journals.quarantine")
        .or_else(|| work.map(|w| &w["quarantine"]))
        .map(|d| &d["summary"])?;
    let attention = summary["attention_count"].as_u64()?;
    let waiting = summary["waiting_count"].as_u64()?;
    if attention == 0 || attention.checked_add(waiting) != summary["count"].as_u64() {
        return None;
    }
    let custody = m.tool_calls.iter().any(message::report_blocked);
    let group = summary["groups"]
        .get(0)
        .filter(|_| summary["group_count"] == 1);
    let mut card = panel(tk);
    if custody {
        card = card.child(
            text(t("assistant:insights.blocked"))
                .font(tk.tsm(600.0))
                .color(tk.fg),
        );
    } else if let Some(group) = group
        && !app.prefs.hide_sensitive()
    {
        let g = crate::review::model::Group::parse(group);
        let cause = crate::review::model::cause_copy_full(
            &g.reason,
            &g.category,
            &g.evidence,
            g.root_wallet.as_deref(),
            g.root_asset.as_deref(),
            None,
            &g.actions,
        );
        card = card.child(text(cause.title).font(tk.tsm(600.0)).color(tk.fg));
    }
    card = card.child(
        text(tc("assistant:insights.attention", attention as usize, &[]))
            .font(tk.tsm(600.0))
            .color(tk.fg),
    );
    if waiting > 0 {
        card = card.child(
            text(tc("assistant:insights.waiting", waiting as usize, &[]))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    let mut actions = row()
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.5))
        .child(review_button(tk, m, custody));
    if let Some(group) = group {
        if let Some(date) = group["root_occurred_at"].as_str() {
            card = card.child(
                text(visual::date(date, "short"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            );
        }
        if group["root_count"] == 1
            && let Some(id) = group["root_transaction_ids"]
                .get(0)
                .and_then(Value::as_str)
                .map(str::to_owned)
        {
            actions = actions.child(
                button::button(
                    tk,
                    format!("asst-root-{}", m.id),
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("assistant:insights.details"),
                    true,
                )
                .on_press(move |a: &mut App| super::open_transaction(a, &id)),
            );
        }
    }
    Some(card.child(actions))
}

fn review_button(tk: &Tk, m: &Msg, custody: bool) -> El {
    button::button(
        tk,
        format!("asst-review-{}", m.id),
        Variant::Outline,
        Size::Sm,
        None,
        &t(if custody {
            "assistant:insights.review"
        } else {
            "assistant:insights.openReview"
        }),
        true,
    )
    .on_press(|a: &mut App| a.navigate("/review"))
}

pub(super) fn blocked(tk: &Tk, m: &Msg) -> Option<El> {
    let blockers = data(m, "ui.report.blockers").or_else(|| {
        data(m, "ui.review.worklist").map(|d| &d["sections"]["readiness"]["report_blockers"])
    });
    let custody = blockers.map(|d| &d["custody_quantity"]);
    if !m.tool_calls.iter().any(message::report_blocked)
        && !custody.is_some_and(|s| s["issue_count"].as_u64().unwrap_or_default() > 0)
    {
        return None;
    }
    let mut card = panel(tk).child(
        text(t("assistant:insights.blocked"))
            .font(tk.tsm(600.0))
            .color(tk.fg),
    );
    if let Some(from) = custody.and_then(|s| s["blocked_from"].as_str()) {
        card = card.child(
            text(visual::date(from, "short"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        );
    }
    Some(card.child(row().child(review_button(tk, m, true))))
}

fn movement_kind(tx: &Value) -> &'static str {
    if tx["type"] == "Fee" || tx["kind"] == "fee" {
        "fee"
    } else if tx["type"] == "Swap" || tx["kind"] == "swap" {
        "swap"
    } else if tx["internal"] == true
        || tx["pair"].is_object()
        || matches!(
            tx["type"].as_str(),
            Some("Transfer" | "Rebalance" | "Consolidation")
        )
    {
        "transfer"
    } else if tx["amountSat"].as_f64().unwrap_or_default() < 0.0 {
        "sent"
    } else {
        "received"
    }
}

pub(super) fn extremes(app: &App, tk: &Tk, m: &Msg) -> Option<El> {
    let d = data(m, "ui.transactions.extremes")?;
    let mut card = panel(tk);
    let mut first = None;
    for key in ["largest", "smallest"] {
        let tx = d[key].get(0)?;
        let id = tx["id"].as_str()?;
        if first == Some(id) {
            continue;
        }
        first = Some(id);
        let id = id.to_owned();
        let asset = tx["asset"].as_str()?;
        tx["movementMsat"].as_u64()?;
        let amount = visual::exact_amount(&tx["movementMsat"], asset);
        let label = t(&format!("assistant:insights.{key}"));
        let kind = t(&format!("assistant:insights.{}", movement_kind(tx)));
        let date = visual::date(tx["date"].as_str()?, "short");
        let account = tx["account"].as_str().unwrap_or_default();
        let meta = format!("{kind} · {date} · {account}");
        let hidden = app.prefs.hide_sensitive();
        card = card.child(
            col()
                .w_full()
                .min_w(0.0)
                .key(format!("asst-{key}-{}", m.id))
                .radius(tk.r(0.375))
                .padding(tk.r(0.375))
                .hover(tk.muted)
                .role("button")
                .label(label.clone())
                .focusable(true)
                .on_press(move |a: &mut App| super::open_transaction(a, &id))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .flex_wrap()
                        .gap(tk.r(0.25))
                        .child(text(label).font(tk.tsm(500.0)).color(tk.fg))
                        .child(crate::ui::sensitive(amount, tk.tsm(600.0), tk.fg, hidden)),
                )
                .child(crate::ui::sensitive(meta, tk.txs(400.0), tk.muted_fg, hidden).truncate()),
        );
    }
    Some(card)
}
