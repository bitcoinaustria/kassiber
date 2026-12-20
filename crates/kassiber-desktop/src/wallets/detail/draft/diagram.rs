//! Render the local BDK quote or the immutable review with the transaction
//! detail graph. Neither path opens a transaction or queries a backend.
use super::{Form, identifier, ui};
use crate::{
    app::App,
    ui::button::{Size, Variant, button},
    wallets::{address_text, pro::view, workspace},
};
use crate::{i18n::t, icons as I, theme::Tk, ui::ic};
use rune::{El, TextStyle, col, row, text};
use serde_json::Value;

use super::sats;

fn amount(value: &Value) -> String {
    value.as_u64().map(sats).unwrap_or_else(|| "—".to_owned())
}

pub(super) fn debit(r: &Value) -> Option<u64> {
    if r["fee_bump"]["method"] == "spend" {
        return r["amount_sat"]
            .as_u64()?
            .checked_add(r["fee_sat"].as_u64()?);
    }
    r["acceleration"]["extra_fee_sat"].as_u64().or_else(|| {
        r["amount_sat"]
            .as_u64()?
            .checked_add(r["fee_sat"].as_u64()?)
    })
}

pub(super) fn receipt(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    r: &Value,
    graph: Option<&crate::txdetail::graph::Proposal>,
    form: &Form,
) -> El {
    let composing = form.review.is_none() && form.payment.editable();

    let count = r["recipients"].as_array().map_or(1, Vec::len);
    let mut totals = col()
        .w_full()
        .key("wd-bdk-preview")
        .gap(tk.r(0.65))
        .children((!composing).then(|| workspace::divider(tk)));
    if let Some(height) = r["lock_height"].as_u64() {
        totals = totals.child(ui::detail_row(
            tk,
            &t("connections:advanced.firstBlock"),
            &format!("#{}", height + 1),
            ui::Val::Number,
            None,
        ));
        if r["waiting_height"] == true {
            totals = totals.child(ui::helper(tk, &t("connections:advanced.waitingHeight")));
        }
    }
    if r["external"] == true {
        totals = totals.child(ui::helper(tk, &t("connections:advanced.externalReview")));
    }
    if count > 1 || (composing && r["subtract_fee_from"].is_null()) {
        let title = if count > 1 {
            super::batch::count(count)
        } else {
            t("connections:draft.paymentAmount")
        };
        totals = totals.child(ui::detail_row(
            tk,
            &title,
            &amount(&r["amount_sat"]),
            ui::Val::Number,
            None,
        ));
    }
    if composing && let Some(own) = r.get("self_spend") {
        totals = totals.child(ui::detail_row(
            tk,
            &t("connections:draft.selfSpend"),
            &amount(&own["amount_sat"]),
            ui::Val::Number,
            None,
        ));
    }
    if let Some(i) = r["subtract_fee_from"].as_u64() {
        let recipient_amount = if count == 1 {
            &r["amount_sat"]
        } else {
            &r["recipients"][i as usize]["amount_sat"]
        };
        totals = totals.child(ui::detail_row(
            tk,
            &format!("{} {}", t("connections:draft.payTo"), i + 1),
            &amount(recipient_amount),
            ui::Val::Number,
            None,
        ));
    }
    let rate = r["rate_tenths"]
        .as_u64()
        .or_else(|| r["sat_vb"].as_u64()?.checked_mul(10));
    let child = matches!(r["fee_bump"]["method"].as_str(), Some("cpfp" | "spend"));
    let fee = if child {
        t("connections:bump.childFee")
    } else if matches!(r["fee_bump"]["method"].as_str(), Some("rbf" | "cancel")) {
        t("connections:bump.newFee")
    } else if composing && rate.is_some() {
        t("connections:draft.miner")
    } else if let Some(n) = rate {
        format!(
            "{} · {} sat/vB",
            t("connections:draft.miner"),
            super::intent::localized_rate(n)
        )
    } else {
        format!(
            "{} · {}",
            t("connections:draft.miner"),
            t("connections:draft.fixed")
        )
    };
    totals = totals.child(ui::detail_row(
        tk,
        &fee,
        &amount(&r["fee_sat"]),
        ui::Val::Number,
        None,
    ));
    if child {
        totals = totals.children(super::accelerate::package_line(tk, r));
    }
    if let Some(forecast) = super::fees::forecast(a, tk, form, r) {
        totals = totals.child(forecast);
    }
    if r["fee_sat"].as_u64().is_some_and(|n| n > 10_000) {
        totals = totals.child(
            text(t("connections:draft.highFee"))
                .font(tk.tsm(550.))
                .color(tk.warn.text)
                .wrap()
                .w_full(),
        );
    }
    if !composing && let Some(n) = debit(r) {
        totals = totals.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.7))
                .center_y()
                .child(
                    text(t(if !form.payment.editable() {
                        "connections:bump.extra"
                    } else {
                        "connections:draft.withFee"
                    }))
                    .font(tk.tsm(550.))
                    .color(tk.fg),
                )
                .child(rune::el().grow(1.))
                .child(
                    text(sats(n))
                        .font(TextStyle::new(tk.r(1.36), 630.).mono())
                        .color(tk.fg)
                        .wrap(),
                ),
        );
    }
    if composing {
        totals = totals.children(super::comparison::view(a, tk, form, r));
    }
    if form.step() <= 1 {
        totals = totals.children(super::safety::notice(tk, form, r));
    }
    if !composing {
        totals = totals.child(breakdown(a, cx, tk, r, graph, form));
    }
    totals
}

pub(super) fn breakdown(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    r: &Value,
    graph: Option<&crate::txdetail::graph::Proposal>,
    form: &Form,
) -> El {
    let compact_batch = r["recipients"].as_array().is_some_and(|v| v.len() > 2)
        && !workspace::Layout::transaction(a, cx, tk).split;
    let expanded = form
        .graph_open
        .unwrap_or_else(|| !compact_batch && form.graph_expanded());
    let mut totals = col().w_full().gap(tk.r(0.65));
    let composing = form.review.is_none() && form.payment.editable();
    let show_details = !composing || expanded || graph.is_none();
    let mut facts = Vec::new();
    if let Some(i) = r["subtract_fee_from"].as_u64() {
        facts.push(format!(
            "{} · {} {}",
            t("connections:draft.inclusive"),
            t("connections:draft.payTo"),
            i + 1
        ));
    }
    if let Some(v) = r["vbytes"].as_u64() {
        facts.push(format!("{v} vB"));
    } else if let Some(v) = r["max_vbytes"].as_u64() {
        facts.push(format!("≤ {v} vB"));
    }
    if let Some(replaceable) = r["rbf"].as_bool() {
        facts.push(t(if replaceable {
            "connections:draft.withRbf"
        } else {
            "connections:draft.withoutRbf"
        }));
    }

    if graph.is_some() {
        let label = t("connections:draft.txFlow");
        totals = totals.child(workspace::divider(tk)).child(
            row()
                .key("wd-graph-toggle")
                .cursor(rune::Cursor::Pointer)
                .role("button")
                .expanded(expanded)
                .focusable(true)
                .focus_highlight(tk.accent)
                .label(label.clone())
                .w_full()
                .center_y()
                .py(tk.r(0.35))
                .gap(tk.r(0.45))
                .hover(tk.accent)
                .child(ic(&I::GIT_BRANCH, tk.r(1.), tk.muted_fg))
                .child(
                    text(label)
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .w(0.)
                        .grow(1.)
                        .wrap(),
                )
                .children(show_details.then(|| {
                    text(facts.join("  ·  "))
                        .font(tk.txs(440.))
                        .color(tk.muted_fg)
                        .shrink()
                        .wrap()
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
                .on_press(move |a: &mut App| {
                    if let Some(form) = &mut a.wallets.detail.draft {
                        form.graph_open = Some(!expanded);
                    }
                }),
        );
    }
    if composing && show_details {
        totals = totals.child(
            ui::detail_row(
                tk,
                &crate::i18n::tc("connections:draft.inputCount", form.selected.len(), &[]),
                &amount(&r["input_sat"]),
                ui::Val::Number,
                None,
            )
            .key("wd-preview-inputs"),
        );
    }
    if show_details
        && r["change_sat"] != 0
        && (composing || r["change"].as_str().is_none_or(str::is_empty))
    {
        totals = totals.child(
            ui::detail_row(
                tk,
                &t("connections:draft.return"),
                &amount(&r["change_sat"]),
                ui::Val::Number,
                None,
            )
            .key("output:change"),
        );
    }
    if let Some(graph) = graph {
        if expanded {
            totals = totals.child(
                col()
                    .w_full()
                    .key("wd-graph-view")
                    .child(graph.view(a, cx, tk)),
            );
            if graph.folded() {
                totals = totals.child(ui::helper(tk, &t("connections:draft.groupedGraph")));
            }
        }
    } else if !facts.is_empty() {
        totals = totals.child(ui::helper(tk, &facts.join("  ·  ")));
    }
    totals
}

#[allow(clippy::too_many_arguments)]
fn output(
    a: &App,
    tk: &Tk,
    dense: bool,
    id: String,
    title: String,
    address: &str,
    value: &Value,
    change: bool,
) -> El {
    let copy = format!("wd-copy-{id}");
    let (icon, tone) = if change {
        (&I::UNDO_2, tk.good.text)
    } else {
        (&I::ARROW_UP_RIGHT, tk.chart_btc)
    };
    col()
        .key(format!("output:{id}"))
        .w_full()
        .gap(tk.r(0.32))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(icon, tk.r(1.), tone))
                .child(
                    text(title)
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .grow(1.)
                        .w(0.)
                        .wrap(),
                )
                .child(
                    text(amount(value))
                        .font(
                            TextStyle::new(tk.r(if !change && !dense { 1.65 } else { 1.03 }), 620.)
                                .mono(),
                        )
                        .color(tk.fg)
                        .wrap(),
                )
                .child(ui::copy_button(
                    tk,
                    &copy,
                    address,
                    Some(t("connections:draft.copy")),
                    true,
                    a.wallets.detail.is_copied(&copy, a.clock),
                )),
        )
        .child(if dense {
            crate::ui::address::text(address)
                .font(tk.tsm(500.).mono())
                .color(tk.fg)
                .w_full()
                .wrap()
        } else {
            address_text::groups(tk, address, address_text::Comparison::Empty)
        })
}
fn recipient(a: &App, tk: &Tk, r: &Value, f: &Form, i: usize) -> El {
    let payees = r["recipients"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(r), Vec::as_slice);
    let Some(payee) = payees.get(i) else {
        return rune::el();
    };
    let mut card = col().w_full().gap(tk.r(0.35));
    let child = matches!(r["fee_bump"]["method"].as_str(), Some("cpfp" | "cancel"));
    let mut label = t(if child {
        "connections:bump.self"
    } else {
        "connections:draft.payTo"
    });
    if payees.len() > 1 {
        label = format!("{label} {}", i + 1);
    }
    let row = f.payment.payees.get(i);
    if let Some(name) = row
        .map(|row| row.label.text.trim())
        .filter(|s| !s.is_empty())
    {
        label = format!("{label} · {name}");
    }
    if f.privacy["seen"].as_array().is_some_and(|indices| {
        indices
            .binary_search_by_key(&(i as u64), |v| v.as_u64().unwrap_or(u64::MAX))
            .is_ok()
    }) {
        label = format!("{label} · {}", t("connections:advanced.seen"));
    }
    let output_index = if r["self_spend"]["index"] == 0 { 1 } else { i };
    if !child && r["wallet_outputs"][output_index] == true {
        label = format!("{} · {}", label, t("connections:draft.ownAddress"));
    }
    card = card.child(output(
        a,
        tk,
        payees.len() > 2,
        format!("payee-{i}"),
        label,
        payee["recipient"].as_str().unwrap_or_default(),
        &payee["amount_sat"],
        child,
    ));
    if let Some(price) = row.and_then(|row| row.conversion.as_ref()).filter(|v| {
        !f.payment.max
            && v["amount_sat"].as_u64()
                == payee["amount_sat"].as_u64().and_then(|n| {
                    n.checked_add(if r["subtract_fee_from"] == i {
                        r["fee_sat"].as_u64()?
                    } else {
                        0
                    })
                })
    }) {
        card = card.child(super::fiat::annotation(tk, price));
    }
    card
}
fn destinations(a: &App, tk: &Tk, r: &Value, f: &Form) -> (El, Option<El>) {
    let payees = r["recipients"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(r), Vec::as_slice);
    let dense = payees.len() > 2;
    let mut card = col()
        .key("wd-review-recipients")
        .w_full()
        .gap(tk.r(if dense { 0.35 } else { 0.8 }));
    let shown = super::batch::window(f, payees.len());
    if payees.len() > super::batch::PAGE || shown.indices.len() != payees.len() {
        card = card.child(super::batch::controls(tk, f, &shown, payees.len()));
    }
    if dense {
        let theme = tk.clone();
        let indices = std::rc::Rc::new(shown.indices);
        let keys = indices.clone();
        let indices_version = indices.clone();
        let list = col()
            .key("wd-review-list")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                indices.len(),
                tk.r(5.5),
                move |_: &App, n| std::borrow::Cow::Owned(format!("payee-{}", keys[n])),
                move |a: &App, n| {
                    let Some(f) = &a.wallets.detail.draft else {
                        return rune::el();
                    };
                    let Some(review) = f.review.as_ref().or_else(|| {
                        super::quote::current(f, &a.wallets.detail.wallet)?
                            .view
                            .as_ref()
                            .map(|(r, _)| r)
                    }) else {
                        return rune::el();
                    };
                    recipient(a, &theme, review, f, indices[n])
                        .py(theme.r(0.48))
                        .border_sides([0., 0., 1., 0.], theme.border)
                },
            )
            .virtual_rows_version((payees.len(), indices_version));
        card = card.child(
            col()
                .w_full()
                .key("wd-review-viewport")
                .h(tk.r(5.6 * payees.len().min(5) as f32))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        );
    } else {
        for i in shown.indices {
            if i > 0 {
                card = card.child(workspace::divider(tk));
            }
            let payee = recipient(a, tk, r, f, i);
            if let Some(own) = r.get("self_spend") {
                let extra = output(
                    a,
                    tk,
                    false,
                    "self-spend".into(),
                    t("connections:draft.selfSpend"),
                    own["address"].as_str().unwrap_or_default(),
                    &own["amount_sat"],
                    true,
                );
                let (first, second) = if own["index"] == 0 {
                    (extra, payee)
                } else {
                    (payee, extra)
                };
                card = card
                    .child(first)
                    .child(workspace::divider(tk))
                    .child(second);
            } else {
                card = card.child(payee);
            }
        }
    }
    let change = r["change"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|change| {
            output(
                a,
                tk,
                dense,
                "change".into(),
                t("connections:draft.return"),
                change,
                &r["change_sat"],
                true,
            )
        });
    (card, change)
}

pub(super) fn details(
    a: &App,
    tk: &Tk,
    r: &Value,
    f: &Form,
    summary: El,
    aside: Option<&mut Option<El>>,
) -> El {
    let count = r["outpoints"].as_array().map_or(0, Vec::len);
    let mut details = col().w_full().gap(tk.r(0.6)).child(workspace::divider(tk));
    let label = format!(
        "{} · {count} · {}",
        t("connections:draft.inputs"),
        amount(&r["input_sat"])
    );
    let server = if f.step() == 3 {
        ""
    } else {
        r["backend"].as_str().unwrap_or_default()
    };
    details = details.child(
        row()
            .key("payment-inputs")
            .w_full()
            .gap(tk.r(0.5))
            .py(tk.r(0.2))
            .center_y()
            .role("button")
            .expanded(f.details)
            .label(label.clone())
            .focusable(true)
            .hover(tk.accent)
            .child(ic(&I::COINS, tk.r(1.), tk.muted_fg))
            .child(text(label).font(tk.tsm(500.)).color(tk.fg))
            .child(
                row().grow(1.).w(0.).justify_end().child(
                    text(server.to_owned())
                        .font(tk.txs(450.))
                        .color(tk.muted_fg)
                        .shrink()
                        .wrap_anywhere(),
                ),
            )
            .child(ic(
                if f.details {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                },
                tk.r(1.),
                tk.muted_fg,
            ))
            .on_press(|a: &mut App| {
                if let Some(f) = &mut a.wallets.detail.draft {
                    f.details = !f.details;
                }
            }),
    );
    if f.details {
        if let Some(lock) = r["lock_time"].as_u64() {
            details = details.child(ui::detail_row(
                tk,
                "nLockTime",
                &lock.to_string(),
                ui::Val::Number,
                None,
            ));
        }
        let window = super::coins::Window::new(f.review_page, count);
        for (i, p) in window.rows(r["outpoints"].as_array().into_iter().flatten()) {
            details = details.child(
                row()
                    .key(format!("wd-review-coin-{i}"))
                    .w_full()
                    .gap(tk.r(0.55))
                    .center_y()
                    .child(
                        identifier(tk, p.as_str().unwrap_or_default())
                            .grow(1.)
                            .w(0.),
                    )
                    .child(
                        text(amount(&r["input_values_sat"][i]))
                            .font(tk.txs(550.).mono())
                            .color(tk.fg),
                    ),
            );
        }
        if count > super::coins::PER_PAGE {
            details = details.child(window.input_navigation(tk, f));
        }
    }
    details = details.child(ui::detail_row(
        tk,
        &t("connections:draft.lastSync"),
        &super::fiat::moment(r["last_sync"].as_str().unwrap_or_default()),
        ui::Val::Name,
        None,
    ));
    if f.step() == 1 && f.pending.is_none() {
        details = details.children(super::organize::note(a, tk, r));
        if f.details && !f.privacy.is_null() {
            for (key, label) in [
                ("links", "connections:advanced.links"),
                ("reuse", "connections:advanced.reuse"),
                ("unknown", "connections:advanced.unknown"),
            ] {
                details = details.child(ui::detail_row(
                    tk,
                    &t(label),
                    &f.privacy[key]
                        .as_u64()
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "—".into()),
                    ui::Val::Number,
                    None,
                ));
            }
            details = details.child(ui::helper(
                tk,
                &t(if f.privacy["complete"] == true {
                    "connections:advanced.model"
                } else {
                    "connections:advanced.incomplete"
                }),
            ));
        }
    }
    let (recipients, change) = destinations(a, tk, r, f);
    let mut receipt = col().w_full().gap(tk.r(0.95));
    if let Some(plan) = &f.payment.bump {
        receipt = receipt
            .child(super::accelerate::comparison(tk, plan, Some(r)))
            .child(workspace::divider(tk));
    }
    if r["recipients"].as_array().is_some_and(|v| v.len() > 2) {
        // Filtering or paging through a long list must never bury the
        // change address, inputs or last sync below the recipient rows.
        receipt = receipt.child(summary);
        if let Some(change) = change {
            receipt = receipt.child(workspace::divider(tk)).child(change);
        }
        if let Some(slot) = aside {
            *slot = Some(recipients);
            receipt.child(details)
        } else {
            receipt
                .child(details)
                .child(workspace::divider(tk))
                .child(recipients)
        }
    } else {
        receipt = receipt.child(recipients);
        if let Some(change) = change {
            receipt = receipt.child(workspace::divider(tk)).child(change);
        }
        receipt.child(details).child(summary)
    }
}

// A segment represents one required signature, never an assigned key.
fn signature_progress(tk: &Tk, signed: usize, required: usize) -> El {
    use std::f32::consts::{FRAC_PI_2, TAU};
    let mut ring = rune::Shape::new().view_box(64., 64.);
    let slots = required.clamp(1, crate::wallets::script::Script::MAX_COSIGNERS);
    let sweep = TAU / slots as f32;
    let gap = if slots == 1 {
        0.
    } else {
        0.15_f32.min(sweep * 0.21)
    };
    for n in 0..slots {
        let start = n as f32 * sweep - FRAC_PI_2 + gap;
        let points: Vec<_> = (0..=48)
            .map(|i| {
                let angle = start + (sweep - 2. * gap) * i as f32 / 48.;
                [32. + 27. * angle.cos(), 32. + 27. * angle.sin()]
            })
            .collect();
        ring = ring.stroke(
            points,
            5.,
            if n < signed { tk.good.text } else { tk.border },
        );
    }
    if signed >= required && required > 0 {
        ring = ring.stroke(vec![[20., 32.], [29., 41.], [45., 23.]], 4., tk.good.text);
    } else {
        ring = ring.stroke(vec![[32., 18.], [32., 32.], [41., 37.]], 3.5, tk.muted_fg);
    }
    row()
        .key("wd-signature-progress")
        .center_y()
        .gap(tk.r(0.55))
        .child(
            text(format!("{signed}/{required}"))
                .font(tk.tsm(600.).mono())
                .color(tk.fg),
        )
        .child(
            rune::canvas(ring)
                .size(tk.r(2.15), tk.r(2.15))
                .role("img")
                .label(format!(
                    "{} {signed}/{required}",
                    t("connections:draft.validations")
                )),
        )
}

pub(super) fn approvals(tk: &Tk, r: &Value, interactive: bool, signing: bool) -> El {
    let signed = r["signed_by"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let keys = r["fingerprints"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(signed);
    let required = r["required"].as_u64().unwrap_or_default() as usize;
    let group = col()
        .w_full()
        .gap(tk.r(0.45))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.6))
                .child(
                    workspace::heading(tk, &crate::wallets::signing_rule(required, keys.len()))
                        .grow(1.)
                        .w(0.),
                )
                .children(signing.then(|| signature_progress(tk, signed.len(), required))),
        )
        .child(workspace::divider(tk));
    let mut roster = col().w_full().gap(tk.r(0.28));
    if keys.len() > 4 {
        roster = roster
            .key("wd-signing-keys")
            .max_h(tk.r(12.5))
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
    }
    for key in keys {
        if signing && r["confirmation"].is_string() && !signed.contains(key) {
            continue;
        }
        let fp = key.as_str().unwrap_or_default();
        let name = r["names"][fp].as_str().unwrap_or_default();
        let done = signed.contains(key);
        let mut line = row()
            .w_full()
            .gap(tk.r(0.65))
            .center_y()
            .py(tk.r(if interactive && keys.len() <= 3 {
                0.68
            } else {
                0.32
            }))
            .child(view::signer(tk, fp, name, done));
        if done || signed.len() >= required {
            line = line.child(
                text(t(if done {
                    "connections:draft.verified"
                } else {
                    "connections:draft.available"
                }))
                .font(tk.tsm(500.0))
                .color(if done { tk.good.text } else { tk.muted_fg }),
            );
        } else if interactive {
            let target = fp.to_owned();
            let title = t("connections:draft.usbOption");
            line = line.child(
                button(
                    tk,
                    format!("sign-{fp}"),
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::CABLE),
                    &title,
                    true,
                )
                .label(format!("{title} {name} {fp}"))
                .on_press(move |a: &mut App| super::choose_key(a, &target)),
            );
        }
        roster = roster.child(line);
    }
    group.child(roster)
}
