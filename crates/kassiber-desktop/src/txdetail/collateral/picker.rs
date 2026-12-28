//! The same loan field handles a first booking, a move and a dependent return.
//! A selection only changes the draft. The daemon still supplies the preview.
use super::super::widgets;
use super::*;
use crate::{
    icons as I,
    ui::{
        self,
        popup::{Popup, TriggerExt},
    },
};

pub(super) fn field(tk: &Tk, o: &Open, value: &str, enabled: bool) -> El {
    let label = t("transactions:collateral.loan");
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(widgets::field_label(tk, &label, None, false).min_h(tk.r(1.)))
        .child(trigger(tk, o, Select::Loan, &label, value, enabled))
}

fn anchor(field: Select) -> String {
    match field {
        Select::Payment(i) => format!("txd-payment-{i}"),
        _ => "txd-loan-select".into(),
    }
}

pub(super) fn trigger(
    tk: &Tk,
    o: &Open,
    field: Select,
    label: &str,
    value: &str,
    enabled: bool,
) -> El {
    let serial = o.serial;
    widgets::select_trigger(tk, &anchor(field), label, value, enabled)
        .w_full()
        .min_w(0.)
        .select_trigger(o.select == Some(field), move |a| {
            if !enabled || current(a, serial).is_none() {
                return;
            }
            let o = a.detail.open.as_mut().unwrap();
            o.collateral.search = Default::default();
            let load =
                o.collateral.data["can_correct"] == true && o.collateral.correction.is_none();
            widgets::toggle_select(a, field);
            if load {
                correction::request_plan(a, serial, json!({}));
            }
        })
}

fn close(a: &mut App) {
    widgets::close_select(a);
    if let Some(o) = a.detail.open.as_mut() {
        let c = &mut o.collateral;
        if c.correction.as_ref().is_some_and(|d| !d.changed()) {
            c.correction = None;
            c.ticket = None;
        }
    }
}

fn option(tk: &Tk, label: &str, detail: Option<(String, String)>, same: bool) -> El {
    if let Some((date, amount)) = detail {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .px(tk.r(0.625))
            .min_h(tk.r(3.))
            .role("option")
            .checked(same)
            .label(format!("{label} · {date} · {amount}"))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .child(
                        text(label.to_owned())
                            .font(tk.tsm(500.))
                            .color(tk.fg)
                            .truncate_middle()
                            .help_when_truncated(label.to_owned()),
                    )
                    .child(
                        text(date.clone())
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .truncate()
                            .help_when_truncated(date),
                    ),
            )
            .child(text(amount).font(tk.tsm(400.)).color(tk.fg))
            .children(same.then(|| ui::ic(&I::CHECK, tk.r(0.875), tk.fg)))
    } else {
        ui::popup::option(tk, label, same)
    }
}

fn pick(a: &mut App, serial: u64, field: Select, id: &str, target: &Value, same: bool) {
    if current(a, serial).is_none() || a.detail.open.as_ref().and_then(|o| o.select) != Some(field)
    {
        return;
    }
    if same {
        close(a);
        return;
    }
    widgets::close_select(a);
    let o = a.detail.open.as_mut().unwrap();
    if let Some(d) = &o.collateral.correction {
        let mut edits = d.edits.clone();
        if target.is_null() {
            edits.as_object_mut().unwrap().remove(id);
        } else {
            edits[id] = target.clone();
        }
        if edits == json!({}) {
            o.collateral.correction = None;
        } else {
            correction::request_plan(a, serial, edits);
        }
    } else if target.is_null() {
        o.collateral.selected = None;
        o.collateral.name = None;
    } else {
        choose(a, serial, target.as_str().unwrap_or_default(), false);
    }
}

pub(in crate::txdetail) fn menu(app: &App, tk: &Tk, o: &Open, layer: &mut Vec<El>) {
    let Some(field @ (Select::Loan | Select::Payment(_))) = o.select else {
        return;
    };
    let serial = o.serial;
    let Some(data) = current(app, serial) else {
        return;
    };
    let c = &o.collateral;
    let mut popup = Popup::listbox(anchor(field), close).max_h(tk.r(16.));
    let draft = c.correction.as_ref();
    let plan = draft.and_then(|d| d.plan.as_ref());
    let id = match field {
        Select::Payment(i) => s(&plan.unwrap_or(data)["history"][i], "transaction"),
        _ => s(data, "transaction"),
    };
    let saved = data["history"].is_array();
    let mut options: Vec<_> = if let Some(plan) = plan {
        plan["destinations"]
            .as_array()
            .into_iter()
            .flatten()
            .collect()
    } else {
        plans(data)
            .iter()
            .filter(|v| panel::destination(v))
            .collect()
    };
    options.sort_by_key(|v| v["match"].is_null());
    let count = options.iter().filter(|v| v["source"].is_string()).count();
    let search = count > 5 && (draft.is_none() || plan.is_some());
    let query = if search {
        c.search.text.trim().to_lowercase()
    } else {
        String::new()
    };
    let duplicates = panel::duplicate_names(options.iter().copied().chain(saved.then_some(data)));
    let mut first = None;
    let mut add = |key: String, target: Value, label: String, detail: Option<(String, String)>| {
        let same = if let Some(plan) = plan {
            plan["correction"][id] == target
        } else if target.is_null() {
            c.selected.is_none()
        } else {
            c.selected.as_deref() == target.as_str()
        };
        let row = option(tk, &label, detail, same);
        first.get_or_insert_with(|| key.clone());
        let id = id.to_owned();
        popup.item(
            row.on_press(move |a: &mut App| {
                pick(a, serial, field, &id, &target, same);
            }),
            key,
            label,
            true,
            same,
        );
    };
    if draft.is_some() && plan.is_none() {
        popup.add(hint(
            tk,
            t(if c.ticket.is_some() {
                "transactions:correction.loading"
            } else {
                "transactions:correction.failed"
            }),
        ));
    } else {
        if query.is_empty() {
            if saved {
                add(
                    "txd-move-keep".into(),
                    Value::Null,
                    correction::loan_name(data),
                    None,
                );
            }
            if let Some(new) = plan.map(|_| json!("new")).or_else(|| {
                options
                    .iter()
                    .find(|v| !v["source"].is_string())
                    .map(|v| v["plan_digest"].clone())
            }) {
                add(
                    "txd-move-new".into(),
                    new,
                    format!("+ {}", t("transactions:collateral.newLoan")),
                    None,
                );
            }
        }
        let mut found = false;
        for (i, v) in options.iter().enumerate() {
            let Some(source) = v["source"].as_str() else {
                continue;
            };
            let title = panel::name(app, v, &duplicates);
            let amount = panel::btc(
                v,
                if plan.is_some() {
                    "remaining_msat"
                } else {
                    "before_msat"
                },
            );
            let mut when = date(v, "date");
            if !query.is_empty()
                && !amount.contains(&query.replace(',', "."))
                && !format!("{title} {when} {}", s(v, "date"))
                    .to_lowercase()
                    .contains(&query)
            {
                continue;
            }
            if v["match"].is_string() {
                when.push_str(" · ");
                when.push_str(&t(if v["match"] == "path" {
                    "transactions:collateral.path"
                } else {
                    "transactions:collateral.exact"
                }));
            }
            let target = if plan.is_some() {
                json!({"existing":source})
            } else {
                v["plan_digest"].clone()
            };
            add(
                format!("txd-move-existing-{i}"),
                target,
                title,
                Some((when, amount)),
            );
            found = true;
        }
        if matches!(field, Select::Payment(_)) && query.is_empty() {
            add(
                "txd-move-remove".into(),
                json!("remove"),
                t("transactions:collateral.remove"),
                None,
            );
        }
        if !found && !query.is_empty() {
            popup.add(hint(tk, t("transactions:collateral.noResults")).padding(tk.r(0.5)));
        }
    }
    let input = search.then(|| {
        let label = t("transactions:collateral.search");
        let field = rune_kit::TextInput::new(&c.search)
            .label(label.clone())
            .placeholder(label)
            .on_edit(|a: &mut App| &mut a.detail.open.as_mut().unwrap().collateral.search)
            .on_change(move |_: &mut App, tx: &mut rune::Tx| {
                tx.scroll_to_instant(format!("{}-scroll", anchor(field)), 0., 0.)
            })
            .on_key(move |a: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
                match ev.key {
                    rune::Key::Escape => {
                        close(a);
                        tx.return_focus(anchor(field), true);
                    }
                    rune::Key::Down | rune::Key::Enter => {
                        if let Some(key) = &first {
                            tx.focus(key.clone(), true);
                        }
                    }
                    _ => return false,
                }
                true
            });
        ui::search_input(tk, field)
            .key("txd-loan-search")
            .autofocus()
    });
    let list = col()
        .min_w(tk.r(12.))
        .padding(crate::shell::menu_pad(tk))
        .label(t("transactions:collateral.loan"));
    popup.mount(
        tk,
        layer,
        list,
        |list| crate::shell::glass(tk, col().min_h(0.).children(input).child(list)),
        rune_kit::Placement::BottomStart,
        4.,
    );
}
