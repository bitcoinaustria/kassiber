//! Present and confirm the exact artifact returned by the shared review engine.
//! Only the platform is owner-supplied here. The core owns amounts and eligibility.
use super::*;
use crate::review::{dialogs, model};
use list::{heading, toolbar};

#[derive(Clone, Copy)]
pub(super) enum Choice {
    One(usize),
    Batch,
    Retract,
}

pub(super) struct Plan {
    version: u64,
    choice: Choice,
    ops: Vec<Value>,
    artifact: Option<Value>,
    idempotency_key: String,
    pub(super) page: usize,
}

fn trade(m: &Value, platform: &str) -> Option<Value> {
    let mut op = m.get("operation")?.clone();
    if m["candidate"] != true
        || op["type"] != "p2p_trade"
        || !op["trade"].is_object()
        || s(m, "transaction_id").is_empty()
        || op["transaction_id"] != m["transaction_id"]
    {
        return None;
    }
    op["platform"] = json!(platform);
    Some(op)
}

fn selection(p: &State, choice: Choice) -> Option<Plan> {
    let platform = p.platform.unwrap_or("unknown");
    let (version, ops) = match choice {
        Choice::One(i) => {
            let data = p.result.as_ref()?;
            (
                data["input_version"].as_u64()?,
                vec![trade(arr(data, "movements").get(i)?, platform)?],
            )
        }
        Choice::Batch => {
            let data = p.batch.as_ref()?;
            let ops = p
                .checked
                .iter()
                .map(|i| {
                    let r = arr(data, "results").get(*i)?;
                    if !list::eligible(r) {
                        return None;
                    }
                    trade(&r["movement"], platform)
                })
                .collect::<Option<Vec<_>>>()?;
            (data["input_version"].as_u64()?, ops)
        }
        Choice::Retract => {
            let (version, record) = p.withdrawal.as_ref()?;
            let op = record.get("retract_operation")?;
            if op["type"] != "p2p_retract" || op["transaction_id"] != record["transaction_id"] {
                return None;
            }
            (*version, vec![op.clone()])
        }
    };
    if !model::bounded_review(&ops)
        || p.revisit
            .as_ref()
            .is_some_and(|(id, expected)| ops[0]["transaction_id"] != *id || *expected != version)
    {
        return None;
    }
    Some(Plan {
        version,
        choice,
        ops,
        artifact: None,
        idempotency_key: model::uuid(),
        page: 0,
    })
}

pub(super) fn prepare(a: &mut App, choice: Choice) {
    let Some(p) =
        current(a).filter(|p| ready(p) && p.pending.is_none() && p.plan.is_none() && !p.changed())
    else {
        return;
    };
    let Some(plan) = selection(p, choice) else {
        edit(a).error = Some("planError");
        return;
    };
    let args = json!({"operations":plan.ops,"expected_input_version":plan.version,"preview":true});
    edit(a).plan = Some(plan);
    request(a, "ui.review.plan", args, PLAN);
}

fn matches(p: &State, plan: &Plan, artifact: &Value) -> bool {
    model::artifact_ok(artifact)
        && artifact["workspace_id"] == p.scope["workspace_id"]
        && artifact["profile_id"] == p.scope["profile_id"]
        && artifact["base_input_version"] == plan.version
        && artifact["operations"].as_array() == Some(&plan.ops)
}

pub(super) fn confirm(a: &mut App) {
    let Some(p) = current(a).filter(|p| p.pending.is_none() && ready(p) && !p.changed()) else {
        return;
    };
    let Some(plan) = &p.plan else { return };
    let Some(artifact) = plan.artifact.as_ref().filter(|v| matches(p, plan, v)) else {
        return;
    };
    let args = json!({"artifact":artifact,"idempotency_key":plan.idempotency_key});
    request(a, "ui.review.apply", args, APPLY);
    // Refresh on completion even after the owner has navigated away. No
    // bank facts or preview survive navigation in this extra ticket holder.
    a.review.payment_apply = edit(a)
        .pending
        .clone()
        .map(|ticket| (ticket, a.book_generation));
}

pub(super) fn cancel(a: &mut App) {
    if current(a).is_some_and(|p| p.pending.is_none()) {
        if edit(a).withdrawal.is_some() {
            a.navigate(crate::custody::route::HOME);
            return;
        }
        let p = edit(a);
        p.error = None;
        p.plan = None;
    }
}

pub(super) fn reply(p: &mut State, key: &str, r: &Reply) {
    let Some(plan) = &p.plan else { return };
    if r.error.is_some() {
        let stale =
            crate::review::state::stale(r) || r.error_detail["code"] == "stale_input_version";
        if key == PLAN || stale {
            p.plan = None;
            p.error = Some(if stale { "changed" } else { "planError" });
        } else {
            // A lost response must retry the *same* confirmed artifact and key.
            p.error = Some("applyError");
        }
        return;
    }
    if key == PLAN {
        if matches(p, plan, &r.data) {
            p.plan.as_mut().unwrap().artifact = Some(r.data.clone());
        } else {
            p.plan = None;
            p.error = Some("changed");
        }
        return;
    }
    if !plan.artifact.as_ref().is_some_and(|artifact| {
        r.data["status"] == "verified"
            && r.data["artifact_digest"] == artifact["digest"]
            && r.data["idempotency_key"] == plan.idempotency_key
            && r.data["profile_id"] == p.scope["profile_id"]
            && r.data["workspace_id"] == p.scope["workspace_id"]
    }) {
        p.error = Some("applyError");
        return;
    }
    let saved = match plan.choice {
        Choice::Retract => label("retracted"),
        Choice::One(_) if plan.ops[0]["trade"]["amount"].is_null() => label("estimateSaved"),
        _ => tc("review:payments.booked", plan.ops.len(), &[]),
    };
    // Only the remaining statement rows can be searched again. Their next
    // comparison is a fresh read against the new input version.
    let mut lines = p.lines.take();
    if let Some(rows) = lines.as_mut() {
        match plan.choice {
            Choice::One(_) => {
                if let Some(i) = p.selected {
                    rows.remove(i);
                }
            }
            Choice::Batch => {
                for i in p.checked.iter().rev() {
                    rows.remove(*i);
                }
            }
            Choice::Retract => (),
        }
    }
    *p = State {
        generation: p.generation,
        scope: p.scope.clone(),
        source: p.source,
        saved: Some(saved),
        incomplete: p.incomplete,
        lines: lines.filter(|ls| !ls.is_empty()),
        ..Default::default()
    };
}

pub(super) fn success(tk: &Tk, p: &State, message: &str) -> El {
    let mut actions = row().flex_wrap().center_y().gap(tk.r(0.5)).child(
        button(
            tk,
            "rc-new",
            Variant::Outline,
            Size::Sm,
            Some(&I::PLUS),
            &label("new"),
            true,
        )
        .on_press(|a: &mut App| choose(a, Source::Manual)),
    );
    if let Some(lines) = &p.lines {
        actions = actions.child(
            button(
                tk,
                "rc-remaining",
                Variant::Default,
                Size::Sm,
                None,
                &tc("review:payments.remaining", lines.len(), &[]),
                true,
            )
            .on_press(|a: &mut App| {
                edit(a).saved = None;
                compare_all(a);
            }),
        );
    }
    col()
        .key("rc-payment-done")
        .w_full()
        .items_center()
        .gap(tk.r(1.))
        .py(tk.r(2.))
        .child(ic(&I::CIRCLE_CHECK, tk.r(2.), tk.good.text))
        .child(heading(tk, message.to_owned()).role("status"))
        .child(actions)
}

pub(super) fn view(tk: &Tk, marks: AssetMarks<'_>, p: &State, plan: &Plan, wide: bool) -> El {
    let Some(artifact) = &plan.artifact else {
        return c::inline_status(tk, label("preparing"));
    };
    let n = plan.ops.len();
    let retract = matches!(plan.choice, Choice::Retract);
    let estimate = !retract && plan.ops[0]["trade"]["amount"].is_null();
    let (title, action, detail) = if retract {
        (
            label("retractTitle"),
            label("retract"),
            label("retractHint"),
        )
    } else if estimate {
        (
            label("previewEstimate"),
            label("recordEstimate"),
            label("recordHint"),
        )
    } else {
        (
            tc("review:payments.previewCount", n, &[]),
            tc("review:payments.book", n, &[]),
            label("bookingHint"),
        )
    };
    let mut card = list::panel(tk, "rc-approval").child(heading(tk, title));
    if let Some(price) = plan.ops[0]["trade"].get("replace_manual_price") {
        let total = s(price, "total");
        let currency = s(price, "currency");
        let prior = if total.is_empty() {
            format!("{} {currency}/BTC", number(s(price, "rate")))
        } else {
            format!("{} {currency}", number(total))
        };
        card = card.child(hint(tk, format!("{} ({prior})", label("replaceManual"))));
    }
    let mut rows = col().w_full();
    for (i, op) in plan
        .ops
        .iter()
        .enumerate()
        .skip(plan.page * list::PAGE)
        .take(list::PAGE)
    {
        let trade = if retract {
            &p.withdrawal.as_ref().unwrap().1
        } else {
            &op["trade"]
        };
        let platform = if retract {
            s(trade, "platform")
        } else {
            s(op, "platform")
        };
        let mut line = row().w_full().flex_wrap().gap(tk.r(0.75));
        let id = s(op, "transaction_id");
        line = line.child(
            hint(tk, crate::custody::link_model::short_id(Some(id), 7, 6)).help(id.to_owned()),
        );
        if !matches!(s(trade, "fee_msat"), "" | "0") {
            line = line.child(hint(
                tk,
                tr(
                    "review:payments.fee",
                    &[("fee", &amount(trade, "fee_msat"))],
                ),
            ));
        }
        rows = rows.child(
            list::preview_row(tk, marks, trade, platform, wide, line)
                .key(format!("rc-preview-line-{i}")),
        );
    }
    card = card.child(rows).children(list::pager(tk, plan.page, n));
    if !estimate && !retract {
        let before = &artifact["before"]["quarantine_count"];
        let after = &artifact["after"]["quarantine_count"];
        if before != after {
            card = card.child(hint(
                tk,
                tr(
                    "review:checks.effects",
                    &[
                        ("before", &before.to_string()),
                        ("after", &after.to_string()),
                    ],
                ),
            ));
        }
        card = card.children(dialogs::tax_delta(tk, artifact, false));
    }
    let enabled = p.pending.is_none();
    card.child(hint(tk, detail)).child(
        toolbar(tk)
            .child(
                button(
                    tk,
                    "rc-change",
                    Variant::Ghost,
                    Size::Sm,
                    Some(&I::CHEVRON_LEFT),
                    &label("back"),
                    enabled,
                )
                .on_press(cancel),
            )
            .child(
                crate::ui::button::button_busy(
                    tk,
                    "rc-apply",
                    Variant::Default,
                    Size::Sm,
                    !enabled,
                    Some(&I::CHECK),
                    &action,
                    enabled,
                )
                .on_press(confirm),
            ),
    )
}
