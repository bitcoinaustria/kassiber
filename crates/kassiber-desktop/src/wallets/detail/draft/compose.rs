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

/// A selected value needs contrast both on the page and inside the fee card.
pub(super) fn segment(tk: &Tk, key: &str, label: String, on: bool) -> El {
    let item = crate::ui::segment(tk, key, label, on).radius(tk.r(0.375));
    if on {
        item.fill(if tk.dark { tk.fg.alpha(0.15) } else { tk.card })
            .border(1., tk.fg.alpha(0.10))
    } else {
        item
    }
}
pub(super) fn segmented(tk: &Tk, items: Vec<El>) -> El {
    crate::ui::segmented(tk, items).radius(tk.r(0.5))
}

fn unit(f: &Form, id: u64) -> &'static str {
    if let Some(ed) = f.fiat.as_ref().filter(|ed| ed.id == id) {
        ed.currency
    } else if f.payment.btc {
        "BTC"
    } else {
        "sat"
    }
}

fn unit_picker(tk: &Tk, f: &Form, id: u64) -> El {
    use crate::ui::popup::TriggerExt;
    let open = f.unit_menu == Some(id);
    let code = unit(f, id);
    crate::ui::button::button_trailing(
        tk,
        format!("wd-unit-{id}"),
        Variant::Ghost,
        Size::Sm,
        None,
        code,
        &I::CHEVRON_DOWN,
        true,
    )
    .role("combobox")
    .label(t("connections:draft.amountUnit"))
    .a11y_value(code)
    .select_trigger(open, move |a| {
        if quote::composing(a)
            && let Some(f) = &mut a.wallets.detail.draft
        {
            f.unit_menu = (!open).then_some(id);
        }
    })
}

pub(super) fn mount_units(a: &App, tk: &Tk, layer: &mut Vec<El>, f: &Form) {
    let Some(id) = f.unit_menu else { return };
    let close = |a: &mut App| {
        if let Some(f) = &mut a.wallets.detail.draft {
            f.unit_menu = None;
        }
    };
    let mut menu = crate::ui::popup::Popup::listbox(format!("wd-unit-{id}"), close);
    let fiat = fiat::book_unit(a)
        .filter(|_| !f.payment.max && f.fiat.as_ref().is_none_or(|ed| ed.id == id));
    for code in ["sat", "BTC"].into_iter().chain(fiat) {
        let checked = unit(f, id) == code;
        menu.item(
            row()
                .w_full()
                .min_h(tk.r(2.1))
                .px(tk.r(0.65))
                .center_y()
                .justify_between()
                .radius(tk.r(0.25))
                .hover(tk.accent)
                .focus_highlight(tk.accent)
                .role("option")
                .checked(checked)
                .label(code)
                .focusable(true)
                .focus_selected(checked)
                .child(text(code).font(tk.tsm(500.)).color(tk.fg))
                .children(checked.then(|| ic(&I::CHECK, tk.r(0.9), tk.fg)))
                .on_press(move |a: &mut App, tx: &mut Tx| {
                    if !quote::composing(a)
                        || !a.wallets.detail.draft.as_ref().is_some_and(|f| {
                            f.unit_menu == Some(id) && f.payment.payees.iter().any(|r| r.id == id)
                        })
                    {
                        return;
                    }
                    close(a);
                    if Some(code) == fiat {
                        fiat::open(a, id, code, tx);
                        return;
                    }
                    if a.wallets
                        .detail
                        .draft
                        .as_ref()
                        .and_then(|f| f.fiat.as_ref())
                        .is_some_and(|ed| ed.id == id)
                    {
                        fiat::dismiss_calendar(a);
                        fiat::back(a);
                    }
                    if let Some(f) = &mut a.wallets.detail.draft
                        && !f.payment.switch(code == "BTC")
                    {
                        f.error = Some(t("connections:draft.unitError"));
                    }
                }),
            format!("wd-{code}-{id}"),
            code,
            true,
            checked,
        );
    }
    menu.mount(
        tk,
        layer,
        col()
            .w(tk.r(7.))
            .padding(tk.r(0.25))
            .label(t("connections:draft.amountUnit")),
        |l| crate::shell::glass(tk, col().min_h(0.).child(l)),
        rune_kit::Placement::BottomStart,
        4.,
    );
}

pub(super) fn payee(a: &App, tk: &Tk, f: &Form, row_data: &intent::Payee, index: usize) -> El {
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
        .child(workspace::heading(tk, &label).w(0.).grow(1.));
    top = top.min_h(tk.r(if many { 2. } else { 1.75 }));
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
    let mut entry = col().key(format!("wd-payee-{id}")).w_full().gap(tk.r(0.48));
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
    let fiat = f.fiat.as_ref().filter(|ed| ed.id == id);
    let destination = own::picker(a, tk, f, id, destination.fill(tk.background));
    entry = entry.child(top).child(destination);
    if !row_data.address.text.is_empty()
        && !row_data.valid_address()
        && !row_data
            .address
            .text
            .trim()
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("bitcoin:"))
    {
        entry = entry.child(ui::helper(tk, &t("connections:draft.addressHint")));
    }
    if f.batch.use_table(p.payees.len()) {
        let label = t("connections:draft.rowLabel");
        entry = entry.child(
            ui::field_frame(tk, &format!("wd-label-{id}"))
                .w_full()
                .h(tk.r(2.25))
                .center_y()
                .child(
                    rune::text_input(&row_data.label, tk.tsm(450.))
                        .single_line()
                        .px(tk.r(0.75))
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
    let style = rune::TextStyle::new(tk.r(if many { 1.2 } else { 1.5 }), 550.).mono();
    let value = if let Some(ed) = fiat {
        fiat::amount(ed, tk, style)
    } else if p.max {
        text(amt.map_or_else(
            || "…".into(),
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
    let mut line = row()
        .mt(tk.r(0.7))
        .key(format!("wd-payee-unit-{id}"))
        .w_full()
        .center_y()
        .gap(tk.r(0.55))
        .flex_wrap()
        .min_h(tk.r(1.75))
        .child(
            workspace::heading(tk, &t("connections:draft.value"))
                .w(0.)
                .grow(1.),
        );
    if !many && fiat.is_none() && !p.self_spend {
        line = line.child(
            button(
                tk,
                "wd-max",
                if p.max {
                    Variant::Default
                } else {
                    Variant::Ghost
                },
                Size::Xs,
                None,
                &t("connections:draft.maximum"),
                fiat.is_none(),
            )
            .checked(p.max)
            .help(t("connections:draft.maxHelp"))
            .on_press(coins::toggle_max),
        );
    }
    entry = entry.child(line).child(
        ui::field_frame(tk, &key)
            .fill(tk.background)
            .h(tk.r(3.25))
            .pl(tk.r(0.75))
            .pr(tk.r(0.35))
            .center_y()
            .gap(tk.r(0.5))
            .child(value)
            .children(fiat.map(|ed| fiat::equivalent(ed, tk, &a.wallets.detail.wallet, btc)))
            .child(unit_picker(tk, f, id)),
    );
    if !p.max && many {
        entry = entry.child(deduction(tk, p, id));
    }
    if let Some(ed) = fiat {
        entry = entry.child(fiat::panel(a, tk, ed).mt(tk.r(0.45)));
    }
    if fiat.is_none() && amt.is_none() && (p.max || !row_data.amount.text.is_empty()) {
        let hint = t(if p.max {
            "connections:draft.maxHelp"
        } else {
            "connections:draft.unitError"
        });
        entry = entry.child(ui::helper(tk, &hint).key(format!("wd-payee-value-{id}")));
    }
    if let Some(rate) = row_data
        .conversion
        .as_ref()
        .filter(|pinned| fiat.is_none() && !p.max && pinned["amount_sat"].as_u64() == amt)
    {
        entry = entry.child(fiat::annotation(tk, rate).key(format!("wd-payee-conversion-{id}")));
    }
    entry
}

pub(super) fn deduction(tk: &Tk, p: &intent::Payment, id: u64) -> El {
    let label = t("connections:draft.deductFee");
    ui::checkbox_row(
        tk,
        &format!("wd-deduct-{id}"),
        p.deduct == Some(id),
        true,
        &label,
        text(label.clone())
            .font(tk.tsm(450.))
            .color(tk.fg)
            .wrap()
            .shrink(),
        move |a| {
            if quote::composing(a)
                && let Some(f) = &mut a.wallets.detail.draft
                && !f.payment.max
                && f.payment.row(id).is_some()
            {
                f.payment.deduct = (f.payment.deduct != Some(id)).then_some(id);
            }
        },
    )
    .cursor(rune::Cursor::Pointer)
}

fn recipient_actions(tk: &Tk, f: &Form) -> El {
    let mut actions = row().gap(tk.r(0.25)).center_y().flex_wrap();
    if f.payment.payees.len() < intent::MAX_RECIPIENTS {
        actions = actions.child(
            button(
                tk,
                "wd-add-payee",
                Variant::Ghost,
                Size::Xs,
                Some(&I::PLUS),
                &t("connections:draft.addPayee"),
                true,
            )
            .label(t("connections:draft.addPayee"))
            .help(t("connections:draft.addPayee"))
            .on_press(|a: &mut App, tx: &mut Tx| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                    && f.fiat.is_none()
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
            Variant::Ghost,
            Size::Xs,
            Some(&I::FILE_SPREADSHEET),
            &t("connections:draft.importRows"),
            true,
        )
        .label(t("connections:draft.batch"))
        .help(t("connections:draft.batch"))
        .on_press(batch::begin),
    );
    actions
}

pub(super) fn form(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    layout: workspace::Layout,
    f: &Form,
    buttons: &mut Vec<El>,
) -> (El, Option<El>) {
    if let Some(plan) = &f.payment.bump
        && !plan.spend()
    {
        let mut options = ui::card(tk)
            .padding(tk.r(1.22))
            .gap(tk.r(1.1))
            .child(fees::editor(a, tk, f));
        if let Some(extra) = accelerate::extra_controls(a, tk, f, plan) {
            options = options.child(workspace::divider(tk)).child(extra);
        }
        options = options.children(accelerate::alternative(tk, f));
        let q = quote::current(f, &a.wallets.detail.wallet);
        let left = if let Some((r, graph)) = q.and_then(|q| q.view.as_ref()) {
            let summary = diagram::receipt(a, cx, tk, r, Some(graph), f);
            diagram::details(a, tk, r, f, summary, None)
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
        return (
            layout.columns(
                tk,
                left,
                col()
                    .w_full()
                    .gap(tk.r(1.2))
                    .child(options)
                    .children(fees::depth(a, cx, tk, f)),
            ),
            None,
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
    if !f.payment.max && !f.payment.self_spend && f.fiat.is_none() && f.payment.bump.is_none() {
        let actions = recipient_actions(tk, f).w_full().child(rune::el().grow(1.));
        payments = payments.child(if table || f.payment.payees.len() > 1 {
            actions.child(batch::export_button(tk))
        } else {
            actions
        });
    } else if table {
        payments = payments.child(ui::helper(tk, &batch::count(f.payment.payees.len())));
    }

    let mut fields = col().w_full().gap(tk.r(1.05)).child(payments);
    if f.fiat.is_none() {
        fields = fields
            .child(workspace::divider(tk))
            .child(fees::summary(a, cx, tk, f));
        if f.payment.bump.as_ref().is_some_and(accelerate::Plan::spend) {
            fields = fields.child(ui::helper(tk, &t("connections:bump.spendHelp")));
        } else {
            fields = options(a, tk, f, fields);
        }
    }
    let mut actions = Vec::new();
    footer(a, tk, layout, f, &mut actions);
    if layout.split {
        (fields, Some(preview(a, cx, tk, f, Some(actions))))
    } else {
        *buttons = actions;
        (fields.child(preview(a, cx, tk, f, None)), None)
    }
}

fn options(a: &App, tk: &Tk, f: &Form, mut fields: El) -> El {
    if !f.payment.max && f.payment.payees.len() == 1 && f.payment.deduct.is_none() {
        let strategies = [(false, "strategyEconomy"), (true, "strategyPrivate")]
            .into_iter()
            .map(|(private, key)| {
                segment(
                    tk,
                    &format!("wd-{key}"),
                    t(&format!("connections:draft.{key}")),
                    f.payment.self_spend == private,
                )
                .grow(1.)
                .on_press(move |a: &mut App| {
                    if quote::composing(a)
                        && let Some(f) = &mut a.wallets.detail.draft
                        && f.payment.bump.is_none()
                        && !f.payment.max
                        && f.payment.payees.len() == 1
                        && f.payment.deduct.is_none()
                        && f.payment.self_spend != private
                    {
                        f.payment.self_spend = private;
                        f.quote = Default::default();
                        f.error = None;
                    }
                })
            })
            .collect();
        fields = fields.child(segmented(tk, strategies));
        if f.payment.self_spend {
            fields = fields.child(ui::helper(tk, &t("connections:draft.selfSpendHint")));
        }
    }
    let choose = f.automatic.is_none() && f.selected.is_empty();
    let options = f.options_open || choose;
    let mode = t(match f.automatic {
        Some("privacy") => "connections:draft.private",
        Some(_) => "connections:draft.efficient",
        None => "connections:draft.manual",
    });
    let mode = if f.payment.no_rbf {
        format!("{mode} · {}", t("connections:draft.withoutRbf"))
    } else {
        mode
    };
    let mode = if f.selected.is_empty() {
        mode
    } else {
        let count = crate::i18n::tc("connections:draft.inputCount", f.selected.len(), &[]);
        format!("{mode} · {count}")
    };
    fields = fields.child(workspace::divider(tk));
    if !choose {
        fields = fields.child(
            disclosure(
                tk,
                "wd-options",
                &t("connections:draft.options"),
                &mode,
                options,
            )
            .on_press(|a: &mut App| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                {
                    f.options_open = !f.options_open;
                }
            }),
        );
    }
    if !options && f.selected.len() > 1 && f.automatic != Some("privacy") {
        fields = fields.child(ui::helper(
            tk,
            &t(if f.automatic.is_some() {
                "connections:draft.efficientHint"
            } else {
                "connections:draft.linkCoins"
            }),
        ));
    }
    if !options
        && f.automatic.is_some()
        && a.wallets
            .detail
            .utxos
            .ready()
            .is_some_and(|inv| inv["summary"]["truncated"] == true)
    {
        fields = fields.child(ui::helper(tk, &t("connections:draft.currentPage")));
    }
    if options {
        fields = fields.child(coins::editor(
            a,
            tk,
            f,
            f.source.as_ref().or_else(|| a.wallets.detail.utxos.ready()),
        ));
    }
    fields = fields.children(organize::rules(a, tk, options));
    if options && quote::current(f, &a.wallets.detail.wallet).is_some_and(|q| q.view.is_some()) {
        fields = fields.child(ui::helper(tk, &t("connections:draft.notice")));
    }
    if !f.payment.max
        && f.payment.payees.len() == 1
        && f.payment.payees[0].address.text.is_empty()
        && f.payment.payees[0].amount.text.is_empty()
        && f.selected.is_empty()
        && f.source.is_none()
    {
        fields = fields.child(
            row().w_full().justify_end().child(
                button(
                    tk,
                    "wd-open-psbt",
                    Variant::Ghost,
                    Size::Sm,
                    Some(&I::FILE_UP),
                    &t("connections:advanced.open"),
                    true,
                )
                .on_press(|a: &mut App| {
                    if quote::composing(a)
                        && let Some(f) = &mut a.wallets.detail.draft
                        && f.own.pending.is_none()
                    {
                        f.opening = true;
                        f.own = Default::default();
                    }
                }),
            ),
        );
    }
    fields
}

/// A quote belongs to one exact edit. Never fall back to the last good
/// transaction while a rate, input selection or recipient is changing.
fn preview(a: &App, cx: &rune::Cx<App>, tk: &Tk, f: &Form, actions: Option<Vec<El>>) -> El {
    let quote = quote::current(f, &a.wallets.detail.wallet);
    let view = quote.and_then(|q| q.view.as_ref());
    let mut totals = col()
        // Discard the old amounts and graph together when the inputs change.
        .instant_changes()
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.85))
        .radius(tk.r(0.7))
        .fill(tk.muted.alpha(0.4));
    // Keep the scope of a preselection explicit, including a partial inventory.
    // A previous automatic suggestion stops being relevant as soon as the quote changes.
    if view.is_none() && actions.is_some() {
        let funds = if f.automatic.is_none() && !f.selected.is_empty() {
            f.selected
                .values()
                .try_fold(0u64, |sum, n| sum.checked_add(*n))
                .map(|n| (t("connections:draft.inputSum"), n))
        } else {
            f.source
                .as_ref()
                .or_else(|| a.wallets.detail.utxos.ready())
                .and_then(|inv| {
                    let key = if inv["summary"]["truncated"] == true || inv["more_coins"] == true {
                        "connections:draft.eligiblePage"
                    } else {
                        "connections:draft.eligible"
                    };
                    coins::eligible(a, inv)
                        .try_fold(0u64, |sum, (_, n)| sum.checked_add(n))
                        .map(|n| (t(key), n))
                })
        };
        if let Some((label, n)) = funds {
            totals = totals.child(
                ui::detail_row(tk, &label, &sats(n), ui::Val::Number, None).key("wd-available"),
            );
        }
    }
    if let Some((r, graph)) = view {
        totals = totals.child(diagram::receipt(a, cx, tk, r, Some(graph), f));
    } else if let Some(error) = quote.and_then(|q| q.error.as_ref()) {
        totals = totals.child(crate::ui::error_line(tk, error));
    } else {
        let hint = if let Some(ed) = &f.fiat {
            if ed.current(&a.wallets.detail.wallet).is_none() {
                "connections:draft.priceHint"
            } else {
                "connections:draft.applyFirst"
            }
        } else if f.own.pending.is_some() {
            "connections:draft.loadingAddress"
        } else if let Some(reason) = quote::missing(f) {
            reason
        } else if f.automatic.is_none() && f.selected.is_empty() {
            "connections:draft.addCoins"
        } else if f.error.is_some() {
            "connections:draft.checkInputs"
        } else {
            "connections:draft.calculating"
        };
        totals = totals.child(ui::helper(tk, &t(hint)).key("wd-review-hint"));
    }
    if let Some(actions) = actions {
        if let Some(amount) = view.and_then(|(r, _)| diagram::debit(r)).map(sats) {
            totals = totals.child(workspace::divider(tk)).child(
                row()
                    .key("wd-debit")
                    .w_full()
                    .center_y()
                    .flex_wrap()
                    .gap(tk.r(0.45))
                    .child(
                        text(t("connections:draft.withFee"))
                            .font(tk.tsm(550.))
                            .color(tk.fg),
                    )
                    .child(rune::el().grow(1.))
                    .child(
                        text(amount)
                            .font(rune::TextStyle::new(tk.r(1.42), 640.).mono())
                            .color(tk.fg)
                            .wrap(),
                    ),
            );
        }
        totals = totals.child(
            col()
                .key("wallet-task-actions")
                .w_full()
                .items_center()
                .children(actions),
        );
    }
    if let Some((r, graph)) = view {
        totals = totals.child(diagram::breakdown(a, cx, tk, r, Some(graph), f));
    }
    totals
}

pub(super) fn disclosure(tk: &Tk, key: &str, title: &str, summary: &str, expanded: bool) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .expanded(expanded)
        .label(if summary.is_empty() {
            title.to_owned()
        } else {
            format!("{title} · {summary}")
        })
        .focusable(true)
        .focus_highlight(tk.accent)
        .cursor(rune::Cursor::Pointer)
        .w_full()
        .min_h(tk.r(1.9))
        .center_y()
        .gap(tk.r(0.65))
        .hover(tk.accent)
        .radius(tk.r(0.4))
        .child(
            text(title.to_owned())
                .font(tk.tsm(480.))
                .color(tk.fg)
                .wrap()
                .w(0.)
                .grow(1.),
        )
        .children((!summary.is_empty()).then(|| {
            text(summary.to_owned())
                .font(tk.tsm(480.))
                .color(tk.muted_fg)
                .wrap()
                .shrink()
        }))
        .child(ic(
            if expanded {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            },
            tk.r(1.),
            tk.muted_fg,
        ))
}

fn footer(a: &App, tk: &Tk, layout: workspace::Layout, f: &Form, buttons: &mut Vec<El>) {
    let wallet = &a.wallets.detail.wallet;
    let standard = f.payment.editable();
    let side = standard && layout.split;
    if standard && !side {
        let debit = quote::current(f, wallet)
            .and_then(|q| q.view.as_ref())
            .and_then(|(r, _)| diagram::debit(r));
        buttons.push(debit.map_or_else(
            || rune::el().grow(1.),
            |n| {
                col()
                    .key("wd-debit")
                    .gap(tk.r(0.12))
                    .grow(1.)
                    .child(
                        text(t("connections:draft.withFee"))
                            .font(tk.txs(500.))
                            .color(tk.muted_fg),
                    )
                    .child(text(sats(n)).font(tk.txl(630.).mono()).color(tk.fg))
            },
        ));
    }
    if !side {
        buttons.push(
            button(
                tk,
                "wd-draft-cancel",
                if standard {
                    Variant::Ghost
                } else {
                    Variant::Outline
                },
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(close),
        );
        if !standard {
            buttons.push(rune::el().grow(1.));
        }
    }
    // Take the user to the picker without selecting inputs or submitting.
    let complete = quote::ready(f);
    if let Some(sat) = quote::large_fee(f, &a.wallets.detail.wallet) {
        let review = slider::control(a, tk, slider::Target::LargeFee(sat, f.quote_serial));
        buttons.push(if side { review.w_full() } else { review });
    } else if standard && complete && f.automatic.is_none() && f.selected.is_empty() {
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
        let ready = f.scan.is_none()
            && f.own.pending.is_none()
            && !f.selected.is_empty()
            && complete
            && ((f.automatic.is_none()
                && !f.payment.max
                && !f.payment.self_spend
                && f.payment.bump.is_none()
                && f.payment.payees.len() == 1)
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
        buttons.push(if side { next.w_full() } else { next });
    }
}
