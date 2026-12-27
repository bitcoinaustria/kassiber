//! One draft for a pledge and its returns. Only the server can issue a
//! confirmation digest. A new selection drops the previous preview immediately.
use super::panel::{amount_row, btc};
use super::*;
use crate::ui;
use std::collections::HashSet;

pub(super) struct Draft {
    pub(super) edits: Value,
    pub(super) plan: Option<Value>,
    shared_days: HashSet<String>,
}

impl Draft {
    pub(super) fn changed(&self) -> bool {
        self.edits.as_object().is_some_and(|m| !m.is_empty())
    }

    pub fn reply(&mut self, valid: bool, data: &Value) {
        if valid && data["correction"] == self.edits && data["history"].is_array() {
            let mut days = HashSet::new();
            for leg in data["history"].as_array().into_iter().flatten() {
                let day = s(leg, "date").get(..10).unwrap_or_default();
                if !days.insert(day) {
                    self.shared_days.insert(day.to_owned());
                }
            }
            self.plan = Some(data.clone());
        }
    }
}

pub(super) fn request_plan(a: &mut App, serial: u64, edits: Value) {
    let Some(data) = current(a, serial).filter(|v| v["can_correct"] == true) else {
        return;
    };
    let args = json!({"transaction":data["transaction"],"expected_scope":a.expected_scope(),"correction":edits});
    let ticket = a.send_ticket("ui.loans.review", args, "txd.collateral");
    let o = a.detail.open.as_mut().unwrap();
    o.collateral.search = Default::default();
    o.collateral.expanded = false;
    o.collateral.ticket = Some(ticket);
    o.collateral.correction = Some(Draft {
        edits,
        plan: None,
        shared_days: HashSet::new(),
    });
}

fn confirm(a: &mut App, serial: u64, digest: &str) {
    if digest.is_empty() || current(a, serial).is_none() {
        return;
    }
    let Some(o) = active(a).filter(|o| o.record.as_ref().is_some_and(|r| bookable(a, o, r))) else {
        return;
    };
    let Some(editor) = &o.collateral.correction else {
        return;
    };
    let Some(plan) = &editor.plan else { return };
    if o.select.is_some()
        || !editor.changed()
        || plan["plan_digest"] != digest
        || plan["correction"] != editor.edits
    {
        return;
    }
    let tag = if editor.edits[s(plan, "transaction")] == "remove" {
        "txd.loan_unmark"
    } else {
        "txd.loan_mark"
    };
    let args = json!({"transaction":o.id(),"expected_scope":a.expected_scope(),
        "correction":editor.edits,"plan_digest":digest});
    let o = a.detail.open.as_mut().unwrap();
    o.busy.loan = true;
    o.collateral = Review::default();
    super::super::send_for(a, "ui.loans.apply", args, tag, Value::Null);
}

pub(super) fn loan_name(v: &Value) -> String {
    v["name"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| t("transactions:loans.unnamed"))
}

fn destination(v: &Value, plan: &Value) -> String {
    let name = loan_name(v);
    if v["name"].is_null()
        || plan["destinations"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(std::iter::once(plan))
            .filter(|other| other["name"] == v["name"])
            .count()
            > 1
    {
        format!(
            "{name} · {} · {}",
            date(v, "date"),
            crate::format::compact_id(s(v, "source"))
        )
    } else {
        name
    }
}

fn assignment(plan: &Value, target: &Value) -> String {
    if target == "new" {
        return t("transactions:collateral.newLoan");
    }
    if target == "remove" {
        return t("transactions:collateral.remove");
    }
    if let Some(other) = plan["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| v["source"] == target["existing"])
    {
        return destination(other, plan);
    }
    loan_name(plan)
}

// Same-day payments can even have identical amounts. Use the same identifier
// in the editor and in the explanation of any shortfall.
fn payment_date(editor: &Draft, leg: &Value) -> String {
    let when = date(leg, "date");
    if editor
        .shared_days
        .contains(s(leg, "date").get(..10).unwrap_or_default())
    {
        format!(
            "{when} · {}",
            crate::format::compact_id(s(leg, "transaction"))
        )
    } else {
        when
    }
}

fn payments(tk: &Tk, o: &Open, editor: &Draft, plan: &Value, enabled: bool) -> El {
    let target = &editor.edits[s(plan, "transaction")];
    let mut body = col().w_full().gap(tk.r(0.5));
    if target != "remove" {
        body = body.child(picker::field(tk, o, &assignment(plan, target), enabled));
    }
    let mut has_other_payments = false;
    // A dependent return can be resolved without leaving the payment being classified.
    for (i, leg) in plan["history"].as_array().into_iter().flatten().enumerate() {
        let id = s(leg, "transaction");
        if plan["transaction"] == id {
            continue;
        }
        let target = &editor.edits[id];
        let short = plan["effects"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|e| e["short"]["transaction"] == id);
        if !short && target.is_null() {
            has_other_payments = true;
            if !o.collateral.expanded {
                continue;
            }
        }
        let event = t(match s(leg, "kind") {
            "initial" => "transactions:collateral.initial",
            "topup" => "transactions:collateral.added",
            _ => "transactions:collateral.returned",
        });
        let title = format!(
            "{event} · {} · {}",
            payment_date(editor, leg),
            btc(leg, "amount_msat")
        );
        body = body
            .child(
                text(title.clone())
                    .font(tk.txs(500.))
                    .color(if short { tk.warn.text } else { tk.muted_fg })
                    .wrap(),
            )
            .child(picker::trigger(
                tk,
                o,
                Select::Payment(i),
                &title,
                &assignment(plan, target),
                enabled,
            ));
    }
    if has_other_payments {
        body = body.child(panel::history_toggle(tk, o));
    }
    body
}

fn effects(tk: &Tk, editor: &Draft, plan: &Value) -> El {
    let mut body = col()
        .key("txd-correction-effects")
        .w_full()
        .gap(tk.r(0.375))
        .child(ui::hairline(tk.border))
        .child(
            text(t("transactions:correction.balances"))
                .font(tk.txs(600.))
                .color(tk.fg)
                .wrap(),
        );
    for v in plan["effects"].as_array().into_iter().flatten() {
        let label = if v["original"] == true {
            loan_name(v)
        } else if v["source"].is_string() {
            destination(v, plan)
        } else {
            t("transactions:collateral.newLoan")
        };
        let after = if v["empty"] == true {
            t("transactions:correction.empty")
        } else {
            btc(v, "posted_after_msat")
        };
        body = body.child(amount_row(
            tk,
            label,
            format!("{} → {after}", btc(v, "posted_before_msat")),
        ));
        let short = &v["short"];
        if short.is_object() {
            let msg = tr(
                "transactions:correction.short",
                &[
                    ("date", &payment_date(editor, short)),
                    ("amount", &btc(short, "msat")),
                ],
            );
            body = body.child(
                text(msg)
                    .font(tk.txs(500.))
                    .color(tk.warn.text)
                    .w_full()
                    .wrap(),
            );
        } else if v["empty"] != true {
            if v["after_msat"] == "0" && v["remaining_msat"] == "0" {
                body = body.child(
                    text(t("transactions:correction.settled"))
                        .font(tk.txs(500.))
                        .color(tk.good.text)
                        .wrap(),
                );
            } else if v["remaining_msat"] != v["posted_before_msat"]
                || v["after_msat"] != v["posted_after_msat"]
            {
                body = body.child(hint(
                    tk,
                    tr(
                        "transactions:correction.outstanding",
                        &[
                            ("before", &btc(v, "remaining_msat")),
                            ("after", &btc(v, "after_msat")),
                        ],
                    ),
                ));
            }
            if v["review"] == true {
                body = body.child(hint(tk, t("transactions:collateral.held")));
            }
        }
    }
    if plan["correction"]
        .as_object()
        .is_some_and(|map| map.values().any(|v| v == "remove"))
    {
        body = body.child(hint(tk, t("transactions:correction.unmark")));
    }
    body
}

pub(super) fn view(app: &App, tk: &Tk, o: &Open, editor: &Draft, footer: &mut Option<El>) -> El {
    let serial = o.serial;
    let enabled = clean(app, o);
    let mut body = col().w_full().gap(tk.r(0.5)).key("txd-correction");
    let mut actions = row()
        .key("txd-correction-actions")
        .gap(tk.r(0.375))
        .flex_wrap()
        .child(
            button(
                tk,
                "txd-correction-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("transactions:correction.cancel"),
                true,
            )
            .on_press(move |a: &mut App| {
                if let Some(o) = a
                    .detail
                    .open
                    .as_mut()
                    .filter(|o| o.serial == serial && o.collateral.correction.is_some())
                {
                    o.loan_pick = None;
                    o.collateral.ticket = None;
                    o.collateral.correction = None;
                }
            }),
        );
    if let Some(plan) = &editor.plan {
        body = body
            .child(payments(tk, o, editor, plan, enabled))
            .child(effects(tk, editor, plan));
        let digest = s(plan, "plan_digest").to_owned();
        actions = actions.child(
            button(
                tk,
                "txd-correction-save",
                Variant::Default,
                Size::Sm,
                None,
                &t("transactions:correction.save"),
                enabled && o.select.is_none() && !digest.is_empty(),
            )
            .on_press(move |a: &mut App| confirm(a, serial, &digest)),
        );
    } else if o.collateral.ticket.is_some() {
        body = body.child(hint(tk, t("transactions:correction.loading")));
    } else {
        body = body.child(hint(tk, t("transactions:correction.failed")));
    }
    *footer = Some(actions);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, tests::quiet_app};

    #[test]
    fn ambiguous_returns_have_distinct_dates_including_the_blocking_row() {
        let first = json!({"date":"2025-06-02T10:00:00Z","transaction":"first","kind":"return","amount_msat":"1"});
        let second = json!({"date":"2025-06-02T11:00:00Z","transaction":"second","kind":"return","amount_msat":"1"});
        let mut draft = Draft {
            edits: json!({}),
            plan: None,
            shared_days: HashSet::new(),
        };
        draft.reply(true, &json!({"correction":{},"history":[first,second]}));
        assert_ne!(payment_date(&draft, &first), payment_date(&draft, &second));
        assert_eq!(
            payment_date(&draft, &second),
            payment_date(
                &draft,
                &json!({"date":second["date"],"transaction":"second","msat":"1"})
            )
        );
    }

    #[test]
    fn stale_hidden_dirty_or_superseded_previews_cannot_commit() {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.navigate("/transactions");
        let mut o = Open::new("one", Tab::Classify, vec![]);
        o.record = Some(json!({"id":"one","asset":"BTC","amountSat":-1000}));
        o.loading = false;
        o.generation = Some(a.book_generation);
        o.scope = Some(a.expected_scope());
        o.collateral.generation = o.generation;
        o.collateral.data = json!({"transaction":"one","can_correct":true});
        let serial = o.serial;
        let mut editor = Draft {
            edits: json!({"one":"new"}),
            plan: None,
            shared_days: HashSet::new(),
        };
        editor.reply(true,&json!({"transaction":"one","history":[],"correction":{"one":"remove"},"plan_digest":"wrong"}));
        assert!(editor.plan.is_none());
        editor.reply(true,&json!({"transaction":"one","history":[],"correction":{"one":"new"},"plan_digest":"reviewed"}));
        o.collateral.correction = Some(editor);
        a.detail.open = Some(Box::new(o));
        a.detail.loans = Some(vec![
            json!({"transaction_id":"one","role":"collateral_lock"}),
        ]);
        a.detail.loans_generation = a.book_generation;
        confirm(&mut a, serial + 1, "reviewed");
        confirm(&mut a, serial, "wrong");
        a.prefs.privacy = Privacy::HideAmounts;
        confirm(&mut a, serial, "reviewed");
        a.prefs.privacy = Privacy::Normal;
        a.detail.open.as_mut().unwrap().draft.note = "dirty".into();
        confirm(&mut a, serial, "reviewed");
        a.detail.open.as_mut().unwrap().draft.note.clear();
        a.book_generation += 1;
        confirm(&mut a, serial, "reviewed");
        assert!(!a.sent.iter().any(|(kind, _)| kind == "ui.loans.apply"));
    }
}
