//! Presentation only. The server supplies both balances, history and allowed changes.
use super::super::{follow, tabs, widgets};
use super::*;
use crate::icons as I;

pub(super) fn btc(v: &Value, key: &str) -> String {
    match s(v, key).parse::<i128>() {
        Ok(n) if n < 0 => format!("−{}", msat_btc(n)),
        Ok(n) => msat_btc(n),
        Err(_) => "—".into(),
    }
}

pub(super) fn duplicate_names<'a>(
    groups: impl Iterator<Item = &'a Value>,
) -> std::collections::HashSet<&'a str> {
    let mut seen = std::collections::HashSet::new();
    groups
        .filter_map(|v| v["name"].as_str())
        .filter(|name| !seen.insert(*name))
        .collect()
}

pub(super) fn name(
    app: &App,
    choice: &Value,
    duplicates: &std::collections::HashSet<&str>,
) -> String {
    if let Some(label) = choice["name"].as_str() {
        return if duplicates.contains(label) {
            format!(
                "{label} · {}",
                crate::format::compact_id(s(choice, "source"))
            )
        } else {
            label.into()
        };
    }
    let id = s(choice, "source");
    let mark = tabs::loan_of(app, id).unwrap_or_default();
    let label = s(&mark, "description").trim();
    if label.is_empty() {
        crate::format::compact_id(id)
    } else {
        format!(
            "{} · {}",
            draft::short_txid(label),
            crate::format::compact_id(id)
        )
    }
}

pub(super) fn amount_row(tk: &Tk, label: String, value: String) -> El {
    row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .child(
            text(label)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .wrap(),
        )
        .child(text(value).font(tk.tsm(500.)).color(tk.fg).wrap())
}

fn back(tk: &Tk) -> El {
    button(
        tk,
        "txd-collateral-back",
        Variant::Ghost,
        Size::Sm,
        None,
        &t("transactions:collateral.cancel"),
        true,
    )
    .on_press(loan::cancel)
}

fn notice(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    let key = if !app.detail.tag.text.is_empty() {
        "transactions:collateral.finishTag"
    } else if o.dirty().count > 0 {
        "transactions:collateral.saveFirst"
    } else {
        return None;
    };
    Some(hint(tk, t(key)))
}

pub(super) fn history_toggle(tk: &Tk, o: &Open) -> El {
    let expanded = o.collateral.expanded;
    let serial = o.serial;
    row().child(
        button(
            tk,
            "txd-loan-history",
            Variant::Link,
            Size::Xs,
            Some(if expanded {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            }),
            &t("transactions:collateral.history"),
            true,
        )
        .expanded(expanded)
        .on_press(move |a: &mut App| {
            if let Some(o) = a.detail.open.as_mut().filter(|o| o.serial == serial) {
                o.collateral.expanded = !expanded;
            }
        }),
    )
}

fn history(app: &App, tk: &Tk, o: &Open, body: El) -> El {
    let data = &o.collateral.data;
    let serial = o.serial;
    let enabled = clean(app, o);
    let mut body = body.child(history_toggle(tk, o));
    if !o.collateral.expanded {
        return body;
    }
    if let Some(choice) = plans(data).iter().find(|p| p["action"] == "rename") {
        let digest = s(choice, "plan_digest").to_owned();
        body = body.child(
            row().child(
                button(
                    tk,
                    "txd-loan-rename",
                    Variant::Link,
                    Size::Xs,
                    Some(&I::PENCIL),
                    &t("transactions:collateral.rename"),
                    enabled,
                )
                .on_press(move |a: &mut App| choose(a, serial, &digest, false)),
            ),
        );
    }
    body.children(data["history"].as_array().into_iter().flatten().map(|leg| {
        let id = s(leg, "transaction").to_owned();
        let here = data["transaction"] == id;
        let (event, sign) = match s(leg, "kind") {
            "initial" => ("transactions:collateral.initial", "+"),
            "topup" => ("transactions:collateral.added", "+"),
            _ => ("transactions:collateral.returned", "−"),
        };
        let mut when = date(leg, "date");
        if here {
            when = format!("{when} · {}", t("transactions:collateral.here"));
        }
        let amount = if leg["amount_msat"].is_string() {
            format!("{sign} {}", btc(leg, "amount_msat"))
        } else {
            "—".into()
        };
        let label = format!("{} · {when} · {amount}", t(event));
        let mut line = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .key(format!("txd-loan-leg-{id}"))
            .padding(tk.r(0.5))
            .radius(tk.r(0.375))
            .child(
                col()
                    .min_w(0.)
                    .grow(1.)
                    .child(text(t(event)).font(tk.tsm(500.)).color(tk.fg).wrap())
                    .child(text(when).font(tk.txs(400.)).color(tk.muted_fg).wrap()),
            )
            .child(text(amount).font(tk.tsm(500.)).color(tk.fg).wrap());
        if here {
            line = line.fill(tk.row_active);
        }
        if here || !enabled {
            line = line.child(row().w(tk.r(0.875)));
        } else {
            line = line
                .role("button")
                .label(label)
                .hover(tk.muted)
                .cursor(rune::Cursor::Pointer)
                .focusable(true)
                .child(crate::ui::ic(
                    &crate::icons::ARROW_RIGHT,
                    tk.r(0.875),
                    tk.muted_fg,
                ))
                .on_press(move |a: &mut App| {
                    if current(a, serial).is_some() {
                        follow(a, &id);
                        if let Some(o) = a.detail.open.as_mut() {
                            o.tab = Tab::Classify;
                        }
                    }
                });
        }
        line
    }))
}

fn saved(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    let data = &o.collateral.data;
    let reason = unavailable(app, o, o.record.as_ref()?);
    let serial = o.serial;
    let enabled = clean(app, o);
    let can_move = data["can_correct"] == true || plans(data).iter().any(destination);
    let mut body = picker::field(
        tk,
        o,
        &correction::loan_name(data),
        enabled && reason.is_none() && can_move,
    )
    .key("txd-loan-saved");
    if data["review"] == false && data["remaining_msat"] == "0" {
        body = body.child(
            row()
                .key("txd-loan-returned")
                .center_y()
                .gap(tk.r(0.375))
                .child(crate::ui::ic(
                    &crate::icons::CIRCLE_CHECK,
                    tk.r(1.),
                    tk.good.text,
                ))
                .child(
                    text(t("transactions:collateral.fullyReturned"))
                        .font(tk.tsm(500.))
                        .color(tk.good.text)
                        .shrink()
                        .wrap(),
                ),
        );
    } else {
        body = body.child(amount_row(
            tk,
            t("transactions:collateral.remaining"),
            btc(data, "remaining_msat"),
        ));
    }
    body = body.children(notice(app, tk, o));
    if data["review"] == true {
        body = body.child(hint(tk, t("transactions:collateral.held")));
    }
    if let Some(reason) = reason {
        return Some(history(app, tk, o, body.child(hint(tk, t(reason)))));
    }
    body = history(app, tk, o, body);
    if o.collateral.expanded {
        body = path(app, tk, body, &data["path"]);
    }
    let receipt = &data["path"]["receipt"];
    if let Some(target) = receipt["transaction_id"].as_str()
        && tabs::loan_of(app, target).is_none()
    {
        let target = target.to_owned();
        let label = tr(
            "transactions:collateral.check",
            &[
                ("date", &date(receipt, "occurred_at")),
                ("amount", &msat_btc(s(receipt, "amount_msat").parse().ok()?)),
            ],
        );
        body = body.child(
            row().child(
                button(
                    tk,
                    "txd-receipt",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &label,
                    enabled,
                )
                .on_press(move |a: &mut App| {
                    if current(a, serial)
                        .is_some_and(|v| v["path"]["receipt"]["transaction_id"] == target)
                    {
                        follow(a, &target);
                        if let Some(o) = a.detail.open.as_mut() {
                            o.tab = Tab::Classify;
                        }
                        start(a);
                    }
                }),
            ),
        );
    }

    Some(body)
}

pub(super) fn destination(c: &Value) -> bool {
    !matches!(s(c, "action"), "rename" | "remove" | "borrowed")
}

fn selection(app: &App, tk: &Tk, o: &Open) -> El {
    let data = &o.collateral.data;
    if !plans(data).iter().any(destination) {
        return col()
            .w_full()
            .key("txd-loan-empty")
            .child(hint(tk, t("transactions:collateral.none")))
            .child(row().child(back(tk)));
    }
    if !wanted(app, o) {
        return row().key("txd-loan-suggestion").child(
            button(
                tk,
                "txd-return-suggestion",
                Variant::Link,
                Size::Xs,
                None,
                &t("transactions:collateral.possible"),
                clean(app, o),
            )
            .on_press(start),
        );
    }
    picker::field(tk, o, &t("transactions:collateral.review"), clean(app, o))
        .key("txd-loan-choices")
        .children(notice(app, tk, o))
}

fn naming(tk: &Tk, o: &Open, edit: &rune::TextEdit) -> El {
    let label = t("transactions:collateral.name");
    let input = rune_kit::TextInput::new(edit)
        .label(label.clone())
        .placeholder(t("transactions:collateral.example"))
        .height(tk.r(2.25))
        .text_style(tk.tsm(400.))
        .on_edit(|a: &mut App| {
            a.detail
                .open
                .as_mut()
                .unwrap()
                .collateral
                .name
                .as_mut()
                .unwrap()
        })
        .build(&widgets::form_kit(tk))
        .key("txd-loan-name")
        .w_full();
    col()
        .w_full()
        .gap(tk.r(0.25))
        .child(hint(tk, label))
        .child(input)
        .children(
            (!o.collateral.valid_name()).then(|| hint(tk, t("transactions:collateral.nameLimit"))),
        )
}

fn preview(app: &App, tk: &Tk, o: &Open, choice: &Value, footer: &mut Option<El>) -> El {
    let data = &o.collateral.data;
    let send = data["send"] == true;
    let action = s(choice, "action");
    let confirm = match action {
        "rename" => "transactions:collateral.saveName",
        "remove" => "transactions:collateral.remove",
        "borrowed" => "transactions:collateral.confirm",
        _ if data["history"].is_array() => "transactions:collateral.confirmChange",
        _ if !send => "transactions:collateral.confirmReturn",
        _ if choice["source"].is_string() => "transactions:collateral.confirmTopup",
        _ => "transactions:collateral.confirmNew",
    };
    let mut body = if destination(choice) {
        let value = if choice["source"].is_string() {
            name(
                app,
                choice,
                &duplicate_names(
                    plans(data)
                        .iter()
                        .filter(|v| destination(v))
                        .chain(data["history"].is_array().then_some(data)),
                ),
            )
        } else {
            t("transactions:collateral.newLoan")
        };
        picker::field(tk, o, &value, clean(app, o))
    } else {
        loan::panel(
            tk,
            t(match action {
                "rename" => "transactions:collateral.rename",
                "remove" => "transactions:collateral.remove",
                _ => "transactions:classification.borrowedBtc",
            }),
        )
    }
    .key("txd-loan-preview")
    .children(notice(app, tk, o));
    if let Some(edit) = &o.collateral.name {
        body = body.child(naming(tk, o, edit));
    }
    if action != "rename" && data["without_msat"].is_string() {
        let old = data["name"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| t("transactions:collateral.previous"));
        body = body.child(amount_row(
            tk,
            old,
            format!(
                "{} → {}",
                btc(data, "remaining_msat"),
                btc(data, "without_msat")
            ),
        ));
    }
    if destination(choice) {
        body = path(
            app,
            tk,
            body,
            if send { &data["path"] } else { &choice["path"] },
        );
        let amount = btc(data, "amount_msat");
        let sign = if send { "+" } else { "−" };
        body = body
            .child(amount_row(
                tk,
                t("transactions:collateral.before"),
                btc(choice, "before_msat"),
            ))
            .child(amount_row(
                tk,
                t("transactions:collateral.payment"),
                format!("{sign} {amount}"),
            ))
            .child(
                amount_row(
                    tk,
                    t("transactions:collateral.after"),
                    btc(choice, "after_msat"),
                )
                .border_sides([1., 0., 0., 0.], tk.border)
                .pt(tk.r(0.375)),
            )
            .child(hint(
                tk,
                tr(
                    if send {
                        "transactions:collateral.postEffect"
                    } else {
                        "transactions:collateral.returnEffect"
                    },
                    &[("amount", &amount)],
                ),
            ));
    } else if action != "rename" {
        body = body.child(hint(
            tk,
            t(if action == "remove" {
                "transactions:classify.loanOffEffect"
            } else if send {
                "transactions:classify.loanRepaidEffect"
            } else {
                "transactions:classify.loanReceivedEffect"
            }),
        ));
    }
    if action != "rename" && (data["without_review"] == true || choice["review"] == true) {
        body = body.child(hint(tk, t("transactions:collateral.held")));
    }
    let serial = o.serial;
    let digest = s(choice, "plan_digest").to_owned();
    let enabled = clean(app, o)
        && o.collateral.valid_name()
        && (action != "rename"
            || o.collateral
                .name
                .as_ref()
                .is_some_and(|n| n.text.trim() != s(data, "name")));
    *footer = Some(
        row().gap(tk.r(0.5)).flex_wrap().child(back(tk)).child(
            button(
                tk,
                "txd-collateral-apply",
                if action == "remove" {
                    Variant::Destructive
                } else {
                    Variant::Default
                },
                Size::Sm,
                None,
                &t(confirm),
                enabled,
            )
            .on_press(move |a: &mut App| choose(a, serial, &digest, true)),
        ),
    );
    body
}

pub(in crate::txdetail) fn view(
    app: &App,
    tk: &Tk,
    o: &Open,
    r: &Value,
    footer: &mut Option<El>,
) -> Option<El> {
    if active(app)?.serial != o.serial {
        return None;
    }
    let c = &o.collateral;
    let data = &c.data;
    let booked = loan::marked(app, o) == Some(Loan::Collateral);
    if c.generation != Some(app.book_generation) || data["transaction"] != s(r, "id") {
        return (c.ticket.is_none() && c.generation.is_some() && (wanted(app, o) || booked)).then(
            || {
                loan::panel(tk, t("transactions:collateral.failed"))
                    .child(hint(tk, t("transactions:collateral.failedHint")))
                    .child(
                        row().gap(tk.r(0.5)).flex_wrap().child(back(tk)).child(
                            button(
                                tk,
                                "txd-collateral",
                                Variant::Outline,
                                Size::Sm,
                                None,
                                &t("transactions:collateral.retry"),
                                clean(app, o),
                            )
                            .on_press(request),
                        ),
                    )
            },
        );
    }
    if let Some(editor) = &c.correction
        && editor.changed()
    {
        return Some(correction::view(app, tk, o, editor, footer).children(notice(app, tk, o)));
    }
    if let Some(digest) = c.selected.as_deref()
        && let Some(choice) = plans(data).iter().find(|v| v["plan_digest"] == digest)
    {
        return Some(preview(app, tk, o, choice, footer));
    }
    if booked {
        if loan::pending(app, o).is_some() {
            return Some(
                col()
                    .w_full()
                    .gap(tk.r(0.5))
                    .child(hint(tk, t("transactions:collateral.dependent")))
                    .child(row().child(back(tk))),
            );
        }
        return saved(app, tk, o);
    }
    (wanted(app, o) || plans(data).iter().any(|v| v["match"].is_string()))
        .then(|| selection(app, tk, o))
}
