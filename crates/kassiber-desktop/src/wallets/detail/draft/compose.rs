//! Editable recipients and local coin control. Fee and change always come from BDK.
use super::*;
use crate::{ui::ic, wallets::workspace};

/// Group whole sats for reading while keeping the editable and copied
/// digits exact. Rates, BTC decimals and invalid input stay as entered.
pub(super) fn amount_field(edit: &TextEdit, style: rune::TextStyle, sat: bool) -> El {
    let field = rune::text_input(edit, style);
    let digits = &edit.text;
    if sat && (4..=16).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit()) {
        field.replace_ranges(
            (1..digits.len())
                .filter(|i| (digits.len() - i).is_multiple_of(3))
                .map(|i| (i..i + 1, format!(" {}", &digits[i..i + 1]))),
        )
    } else {
        field
    }
}

pub(super) fn payee(a: &App, tk: &Tk, f: &Form, row_data: &intent::Payee, index: usize) -> El {
    use crate::ui::{segment, segmented};
    let p = &f.payment;
    let id = row_data.id;
    let many = p.payees.len() > 1;
    let address_key = if id == 0 {
        "wd-draft-recipient".into()
    } else {
        format!("wd-recipient-{id}")
    };
    let label = if many {
        format!("{} {}", t("connections:draft.payTo"), index + 1)
    } else {
        t("connections:draft.payTo")
    };
    let mut top = row()
        .key(format!("wd-payee-title-{id}"))
        .w_full()
        .center_y()
        .gap(tk.r(0.4))
        .child(ic(&I::ARROW_UP_RIGHT, tk.r(1.12), tk.chart_btc))
        .child(workspace::heading(tk, &label).w(0.).grow(1.));
    if many && f.fiat.is_none() {
        top = top.child(
            crate::ui::icon_button(
                tk,
                &format!("wd-remove-{id}"),
                &I::TRASH_2,
                &t("connections:draft.removePayee"),
            )
            .on_press(move |a: &mut App| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                {
                    f.payment.remove(id);
                    f.batch.reset_page();
                }
            }),
        );
    }
    let mut entry = col().key(format!("wd-payee-{id}")).w_full().gap(tk.r(0.67));
    let destination = ui::address_editor(
        tk,
        &address_key,
        &row_data.address,
        &t("connections:draft.recipient"),
        move |a| {
            let f = a
                .wallets
                .detail
                .draft
                .as_mut()
                .filter(|x| x.review.is_none() && x.pending.is_none())?;
            Some(&mut f.payment.row(id)?.address)
        },
    );
    if let Some(ed) = f.fiat.as_ref().filter(|ed| ed.id == id) {
        return entry
            .child(top)
            .child(destination)
            .child(fiat::panel(a, tk, ed));
    }
    if f.batch.use_table(p.payees.len()) {
        let label = t("connections:draft.rowLabel");
        entry = entry.child(
            ui::field_frame(tk, &format!("wd-label-{id}"))
                .w_full()
                .h(tk.r(2.2))
                .center_y()
                .child(
                    rune::text_input(&row_data.label, tk.tsm(450.))
                        .single_line()
                        .px(tk.r(0.7))
                        .grow(1.)
                        .min_w(0.)
                        .key(format!("wd-label-{id}-field"))
                        .color(tk.fg)
                        .caret(tk.fg, tk.primary.alpha(0.3))
                        .label(label.clone())
                        .placeholder(label, tk.muted_fg)
                        .on_edit_opt(move |a: &mut App| {
                            let f = a
                                .wallets
                                .detail
                                .draft
                                .as_mut()
                                .filter(|x| x.review.is_none() && x.pending.is_none())?;
                            Some(&mut f.payment.row(id)?.label)
                        }),
                ),
        );
    }
    let btc = p.btc;
    let key = if id == 0 {
        "wd-draft-amount".into()
    } else {
        format!("wd-amount-{id}")
    };
    let amt = if p.max {
        quote::current(f, &a.wallets.detail.wallet)
            .and_then(|q| q.view.as_ref())
            .and_then(|(v, _)| v["amount_sat"].as_u64())
    } else {
        intent::amount(&row_data.amount.text, btc)
    };
    let style = rune::TextStyle::new(tk.r(if many { 1.38 } else { 2.08 }), 640.).mono();
    let value = if p.max {
        text(amt.map_or_else(
            || "—".into(),
            |sat| {
                if btc {
                    intent::btc(sat)
                } else {
                    crate::format::count_in(sat as usize, crate::i18n::lang())
                }
            },
        ))
        .font(style)
        .color(tk.fg)
        .grow(1.)
        .w(0.)
        .truncate()
    } else {
        amount_field(&row_data.amount, style, !btc)
            .single_line()
            .key(format!("{key}-field-{}", if btc { "btc" } else { "sat" }))
            .min_w(0.)
            .grow(1.)
            .color(tk.fg)
            .caret(tk.fg, tk.primary.alpha(0.3))
            .placeholder(if btc { intent::btc(0) } else { "0".into() }, tk.muted_fg)
            .label(format!(
                "{} · {}",
                t("connections:draft.value"),
                if btc { "BTC" } else { "sat" }
            ))
            .on_edit_opt(move |a: &mut App| {
                let f = a.wallets.detail.draft.as_mut().filter(|x| {
                    x.review.is_none()
                        && x.pending.is_none()
                        && !x.payment.max
                        && x.payment.btc == btc
                })?;
                Some(&mut f.payment.row(id)?.amount)
            })
            .on_input_change(move |a: &mut App, _| {
                if let Some(row) = a
                    .wallets
                    .detail
                    .draft
                    .as_mut()
                    .and_then(|f| f.payment.row(id))
                {
                    row.conversion = None;
                }
            })
    };
    let switches = segmented(
        tk,
        [false, true]
            .into_iter()
            .map(|to_btc| {
                let unit = if to_btc { "BTC" } else { "sat" };
                segment(
                    tk,
                    &format!("wd-{unit}-{id}"),
                    unit.to_owned(),
                    btc == to_btc,
                )
                .on_press(move |a: &mut App| {
                    if quote::composing(a)
                        && let Some(f) = &mut a.wallets.detail.draft
                        && !f.payment.switch(to_btc)
                    {
                        f.error = Some(t("connections:draft.unitError"));
                    }
                })
            })
            .chain((!p.max && f.fiat.is_none()).then(|| {
                segment(
                    tk,
                    &format!("wd-fiat-{id}"),
                    t("connections:draft.fiat"),
                    false,
                )
                .on_press(move |a: &mut App, tx: &mut Tx| fiat::open(a, id, tx))
            }))
            .collect(),
    );
    let mut line = row()
        .key(format!("wd-payee-unit-{id}"))
        .w_full()
        .center_y()
        .gap(tk.r(0.55))
        .flex_wrap()
        .child(
            workspace::heading(tk, &t("connections:draft.value"))
                .w(0.)
                .grow(1.),
        )
        .child(switches);
    if !many {
        line = line.child(
            button(
                tk,
                "wd-max",
                if p.max {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                Size::Xs,
                None,
                &t("connections:draft.maximum"),
                true,
            )
            .checked(p.max)
            .help(t("connections:draft.maxHelp"))
            .on_press(|a: &mut App| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                    && f.payment.payees.len() == 1
                {
                    f.payment.max = !f.payment.max;
                }
            }),
        );
    }
    entry = entry.child(line).child(
        ui::field_frame(tk, &key)
            .h(tk.r(if many { 3. } else { 4.1 }))
            .px(tk.r(0.8))
            .center_y()
            .gap(tk.r(0.5))
            .child(value)
            .child(
                text(if btc { "BTC" } else { "sat" })
                    .font(tk.tlg(520.))
                    .color(tk.muted_fg),
            ),
    );
    let hint = if let Some(n) = amt {
        if btc {
            sats(n)
        } else {
            format!("{} BTC", intent::btc(n))
        }
    } else if p.max {
        t("connections:draft.maxHelp")
    } else if !row_data.amount.text.is_empty() {
        t("connections:draft.unitError")
    } else {
        String::new()
    };
    if !hint.is_empty() {
        entry = entry.child(ui::helper(tk, &hint).key(format!("wd-payee-value-{id}")));
    }
    if let Some(rate) = row_data
        .conversion
        .as_ref()
        .filter(|pinned| !p.max && pinned["amount_sat"].as_u64() == amt)
    {
        entry = entry.child(fiat::annotation(tk, rate).key(format!("wd-payee-conversion-{id}")));
    }
    entry = entry.child(top.mt(tk.r(0.56))).child(destination);
    if !row_data.address.text.is_empty() && !row_data.valid_address() {
        entry = entry.child(ui::helper(tk, &t("connections:draft.addressHint")));
    }
    entry
}

pub(super) fn form(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    layout: workspace::Layout,
    f: &Form,
    buttons: &mut Vec<El>,
) -> El {
    if let Some(plan) = &f.payment.bump {
        let mut options = ui::card(tk)
            .padding(tk.r(1.22))
            .gap(tk.r(1.1))
            .child(fees::editor(a, tk, f));
        if let Some(extra) = accelerate::extra_controls(a, tk, f, plan) {
            options = options.child(workspace::divider(tk)).child(extra);
        }
        let q = quote::current(f, &a.wallets.detail.wallet);
        let left = if let Some((r, graph)) = q.and_then(|q| q.view.as_ref()) {
            let summary = diagram::receipt(a, cx, tk, r, Some(graph), f);
            diagram::details(a, tk, r, f, summary)
        } else {
            let mut section = accelerate::comparison(tk, plan, None);
            if let Some(error) = q.and_then(|q| q.error.as_ref()) {
                section = section.child(crate::ui::error_line(tk, error));
            } else if plan.ready() && q.is_some() {
                section = section.child(ui::helper(tk, &t("connections:draft.calculating")));
            }
            section
        };
        footer(a, tk, layout, f, buttons);
        return layout.columns(
            tk,
            left,
            col()
                .w_full()
                .gap(tk.r(1.2))
                .child(options)
                .children(fees::depth(a, cx, tk, f)),
        );
    }
    let mut payments = col().w_full().gap(tk.r(0.95));
    let table = f.batch.use_table(f.payment.payees.len());
    if table {
        payments = payments.child(batch::compose_list(a, tk, f));
    } else {
        for (i, dest) in f.payment.payees.iter().enumerate() {
            payments = payments.child(
                col()
                    .w_full()
                    .key(format!("output:payee-{i}"))
                    .child(payee(a, tk, f, dest, i)),
            );
        }
    }
    if f.fiat.is_none() && !f.payment.max {
        let mut actions = row().w_full().gap(tk.r(0.4)).center_y().flex_wrap();
        if f.payment.payees.len() < intent::MAX_RECIPIENTS {
            actions = actions.child(
                button(
                    tk,
                    "wd-add-payee",
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::PLUS),
                    &t("connections:draft.addPayee"),
                    true,
                )
                .on_press(|a: &mut App, tx: &mut Tx| {
                    if quote::composing(a)
                        && let Some(f) = &mut a.wallets.detail.draft
                        && let Some(id) = f.payment.append()
                    {
                        f.batch.focus(f.payment.payees.len() - 1, id);
                        tx.scroll_into_view(format!("wd-payee-{id}"));
                        tx.focus(format!("wd-recipient-{id}-field"), false);
                    }
                }),
            );
        }
        actions = actions.child(
            button(
                tk,
                "wd-batch-open",
                Variant::Outline,
                Size::Xs,
                Some(&I::FILE_SPREADSHEET),
                &t("connections:draft.batch"),
                true,
            )
            .on_press(batch::begin),
        );
        if table || f.payment.payees.len() > 1 {
            actions = actions
                .child(rune::el().grow(1.))
                .child(batch::export_button(tk));
        }
        payments = payments.child(actions);
    }
    let secondary = ui::card(tk)
        .padding(tk.r(1.1))
        .gap(tk.r(0.9))
        .child(coins::editor(
            tk,
            f,
            f.source.as_ref().or_else(|| a.wallets.detail.utxos.ready()),
        ))
        .child(workspace::divider(tk))
        .child(fees::editor(a, tk, f));
    let mut fields = col().w_full().gap(tk.r(1.)).child(payments);
    if let Some(q) = quote::current(f, &a.wallets.detail.wallet) {
        if let Some((r, graph)) = &q.view {
            fields = fields.child(diagram::receipt(a, cx, tk, r, Some(graph), f));
        } else if let Some(error) = &q.error {
            fields = fields.child(crate::ui::error_line(tk, error));
        } else {
            fields = fields.child(ui::helper(tk, &t("connections:draft.calculating")));
        }
        fields = fields.child(ui::helper(tk, &t("connections:draft.notice")));
    }
    footer(a, tk, layout, f, buttons);
    layout.columns(
        tk,
        fields,
        col()
            .w_full()
            .gap(tk.r(1.))
            .child(secondary)
            .children(fees::depth(a, cx, tk, f)),
    )
}

fn footer(a: &App, tk: &Tk, layout: workspace::Layout, f: &Form, buttons: &mut Vec<El>) {
    buttons.push(
        button(
            tk,
            "wd-draft-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(close),
    );
    buttons.push(rune::el().grow(1.));
    // On a stacked layout a valid recipient can fill the viewport, with
    // coin control below it. Take the user there without selecting inputs.
    let complete = quote::ready(f);
    if let Some(sat) = quote::large_fee(f, &a.wallets.detail.wallet) {
        buttons.push(slider::control(
            a,
            tk,
            slider::Target::LargeFee(sat, f.quote_serial),
        ));
    } else if !layout.split && complete && f.selected.is_empty() {
        buttons.push(
            button(
                tk,
                "wd-find-coins",
                Variant::Default,
                Size::Sm,
                Some(&I::CHEVRON_DOWN),
                &t("connections:draft.addCoins"),
                true,
            )
            .on_press(|_: &mut App, tx: &mut Tx| tx.scroll_into_view("payment-inputs")),
        );
    } else {
        let ready = !f.selected.is_empty()
            && complete
            && ((f.payment.bump.is_none() && f.payment.payees.len() == 1)
                || quote::current(f, &a.wallets.detail.wallet).is_some_and(|q| q.view.is_some()));
        let mut next = button(
            tk,
            "wd-draft-review",
            Variant::Default,
            Size::Sm,
            Some(&I::ARROW_RIGHT),
            &t("connections:draft.review"),
            ready,
        );
        if ready {
            next = next.on_press(|a: &mut App| request(a, Action::Review));
        }
        buttons.push(next);
    }
}
