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

pub(super) fn receipt(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    r: &Value,
    graph: Option<&crate::txdetail::graph::Proposal>,
    form: &Form,
) -> El {
    let expanded = form.graph_open;
    let count = r["recipients"].as_array().map_or(1, Vec::len);
    let mut totals = col()
        .w_full()
        .key("wd-bdk-preview")
        .gap(tk.r(0.65))
        .child(workspace::divider(tk));
    if count > 1 {
        let title = super::batch::count(count);
        totals = totals.child(ui::detail_row(
            tk,
            &title,
            &amount(&r["amount_sat"]),
            ui::Val::Number,
            None,
        ));
    }
    let rate = r["rate_tenths"]
        .as_u64()
        .or_else(|| r["sat_vb"].as_u64()?.checked_mul(10));
    let child = r["fee_bump"]["method"] == "cpfp";
    let fee = if child {
        t("connections:bump.childFee")
    } else if r["fee_bump"]["method"] == "rbf" {
        t("connections:bump.newFee")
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
    let sent = r["acceleration"]["extra_fee_sat"].as_u64().or_else(|| {
        r["amount_sat"]
            .as_u64()
            .and_then(|v| v.checked_add(r["fee_sat"].as_u64()?))
    });
    let mut facts = Vec::new();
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
    if r["change_sat"] != 0
        && (form.review.is_none() && form.payment.bump.is_none()
            || r["change"].as_str().is_none_or(str::is_empty))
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
    if let Some(n) = sent {
        totals = totals.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.7))
                .center_y()
                .child(
                    text(t(if form.payment.bump.is_some() {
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
    if let Some(graph) = graph {
        let label = t("connections:draft.txFlow");
        totals = totals.child(workspace::divider(tk)).child(
            row()
                .key("wd-graph-toggle")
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
                .child(
                    text(facts.join("  ·  "))
                        .font(tk.txs(440.))
                        .color(tk.muted_fg)
                        .shrink()
                        .wrap(),
                )
                .child(ic(
                    if expanded {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    tk.r(1.),
                    tk.muted_fg,
                ))
                .on_press(|a: &mut App| {
                    if let Some(form) = &mut a.wallets.detail.draft {
                        form.graph_open = !form.graph_open;
                    }
                }),
        );
        if expanded {
            totals = totals.child(graph.view(a, cx, tk));
            if graph.folded() {
                totals = totals.child(ui::helper(tk, &t("connections:draft.groupedGraph")));
            }
        }
    } else if !facts.is_empty() {
        totals = totals.child(ui::helper(tk, &facts.join("  ·  ")));
    }
    totals
}

fn destinations(a: &App, tk: &Tk, r: &Value, f: &Form) -> (El, Option<El>) {
    let payees = r["recipients"]
        .as_array()
        .map_or_else(|| std::slice::from_ref(r), Vec::as_slice);
    let mut card = col().key("wd-review-recipients").w_full().gap(tk.r(0.8));
    let add = |id: String, title: String, address: &str, value: &Value, change: bool| {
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
                                TextStyle::new(
                                    tk.r(if !change && payees.len() == 1 {
                                        1.65
                                    } else {
                                        1.03
                                    }),
                                    620.,
                                )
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
            .child(address_text::groups(
                tk,
                address,
                address_text::Comparison::Empty,
            ))
    };
    let shown = super::batch::window(f, payees.len());
    if payees.len() > super::batch::PAGE || shown.indices.len() != payees.len() {
        card = card.child(super::batch::controls(tk, f, &shown, payees.len()));
    }
    for (n, i) in shown.indices.into_iter().enumerate() {
        let payee = &payees[i];
        if n > 0 {
            card = card.child(workspace::divider(tk));
        }
        let child = r["fee_bump"]["method"] == "cpfp";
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
        if !child && r["wallet_outputs"][i] == true {
            label = format!("{} · {}", label, t("connections:draft.ownAddress"));
        }
        card = card.child(add(
            format!("payee-{i}"),
            label,
            payee["recipient"].as_str().unwrap_or_default(),
            &payee["amount_sat"],
            child,
        ));
        if let Some(price) = row
            .and_then(|row| row.conversion.as_ref())
            .filter(|v| !f.payment.max && v["amount_sat"] == payee["amount_sat"])
        {
            card = card.child(super::fiat::annotation(tk, price));
        }
    }
    let change = r["change"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|change| {
            add(
                "change".into(),
                t("connections:draft.return"),
                change,
                &r["change_sat"],
                true,
            )
        });
    (card, change)
}

pub(super) fn details(a: &App, tk: &Tk, r: &Value, f: &Form, summary: El) -> El {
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
        receipt
            .child(details)
            .child(workspace::divider(tk))
            .child(recipients)
    } else {
        receipt = receipt.child(recipients);
        if let Some(change) = change {
            receipt = receipt.child(workspace::divider(tk)).child(change);
        }
        receipt.child(details).child(summary)
    }
}

pub(super) fn approvals(tk: &Tk, r: &Value, interactive: bool) -> El {
    let signed = r["signed_by"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let keys = r["fingerprints"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(signed);
    let required = r["required"].as_u64().unwrap_or_default() as usize;
    let mut group = col().w_full().gap(tk.r(0.28)).child(
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.6))
            .py(tk.r(0.45))
            .child(ic(&I::SHIELD_CHECK, tk.r(1.18), tk.chart_btc))
            .child(
                text(if interactive && signed.len() < required {
                    crate::i18n::tc(
                        "connections:draft.pendingSignatures",
                        required - signed.len(),
                        &[],
                    )
                } else {
                    t("connections:draft.validations")
                })
                .font(TextStyle::new(
                    tk.r(if interactive { 1.55 } else { 1.04 }),
                    620.,
                ))
                .color(tk.fg)
                .grow(1.0)
                .w(0.)
                .wrap(),
            )
            .children((required <= 6).then(|| view::meter(tk, signed.len(), required)))
            .child(
                text(format!("{} / {required}", signed.len()))
                    .font(tk.tsm(600.0))
                    .color(tk.fg),
            ),
    );
    group = group
        .child(ui::helper(
            tk,
            &crate::wallets::signing_rule(required, keys.len()),
        ))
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
