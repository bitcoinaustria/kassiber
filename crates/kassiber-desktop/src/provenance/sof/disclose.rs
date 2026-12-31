//! Report detail, optional disclosures and saving a reviewed case.

use rune::{Color, Cx, El, col, el, row, text};
use serde_json::Value;

use super::Edition;
use super::kit::{self, amber};
use super::model::{self, REVEAL_MODES};
use super::target::toggle_open;
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::reports::ledger::common as lc;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::ic;

fn case(a: &mut App) -> &mut super::Case {
    a.provenance.sof.case.as_mut().expect("case")
}

fn reveal_label(m: &str) -> String {
    let k = format!("sourceFunds:reveal.{m}");
    if crate::i18n::has(&k) {
        t(&k)
    } else {
        m.to_owned()
    }
}

fn details(
    app: &App,
    tk: &Tk,
    key: &str,
    label: &str,
    body: impl FnOnce() -> El,
    last: bool,
) -> El {
    let open = app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.is_open(key));
    let k = key.to_owned();
    let mut d = col().w_full().child(
        kit::summary(
            tk,
            &format!("sof-{key}"),
            open,
            label,
            tk.tsm(500.0),
            tk.fg,
            move |a| toggle_open(a, &k),
        )
        .py(tk.r(0.5)),
    );
    if open {
        d = d.child(body().py(tk.r(0.5)));
    }
    if !last {
        d = d
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout();
    }
    d
}

// Use only the recipient projection. Shared routes remain visible even
// when no transaction identifiers or individual amounts are released.
fn edition_scope(edition: Edition, path: &Value, confirming: bool) -> String {
    let detail = t(match edition {
        Edition::Overview => return t("sourceFunds:review.privateScope"),
        Edition::Technical => return t("sourceFunds:review.detailScope"),
        Edition::PaymentPath if !confirming => "sourceFunds:review.pathScope",
        Edition::PaymentPath if path["amounts"].is_object() => "sourceFunds:review.pathWithAmounts",
        Edition::PaymentPath => "sourceFunds:review.pathWithoutAmounts",
    });
    if path["shared"] == true || matches!(model::s(path, "route"), "shared" | "parallel") {
        format!("{} {detail}", t("sourceFunds:review.sharedVisible"))
    } else {
        detail
    }
}

pub fn disclose(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let r = super::report(app).unwrap_or(&Value::Null);
    let mut choice = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            text(t(if c.edition.compact() {
                "sourceFunds:review.title"
            } else {
                "sourceFunds:review.technical"
            }))
            .font(tk.tbase(600.0))
            .color(tk.fg)
            .role("heading")
            .level(2),
        )
        .child(
            text(edition_scope(
                c.edition,
                if super::current(app) {
                    &r["disclosure_preview"]["payment_path"]
                } else {
                    &Value::Null
                },
                false,
            ))
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .wrap(),
        );
    if c.edition.compact() {
        choice = choice.child(kit::checkbox(
            tk,
            "sof-payment-path",
            c.edition == Edition::PaymentPath,
            &t("sourceFunds:review.includePath"),
            |a| {
                let c = case(a);
                c.change_edition(if c.edition == Edition::Overview {
                    Edition::PaymentPath
                } else {
                    Edition::Overview
                });
            },
        ));
        if c.summary_target_id
            || c.path_amounts
            || !c.reveal_overrides.is_empty()
            || !c.statement.recipe.is_null()
        {
            choice = choice.child(
                text(t("sourceFunds:review.pathReset"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
    } else {
        choice = choice.child(
            button(
                tk,
                "sof-back-overview",
                Variant::Link,
                Size::Sm,
                Some(&I::ARROW_LEFT),
                &t("sourceFunds:review.backOverview"),
                true,
            )
            .on_press(|a: &mut App| case(a).change_edition(Edition::Overview)),
        );
    }
    let stacked = lc::avail(cx, "sof-stage-disclose", lc::page_w(app, cx, tk)) < tk.r(54.0);
    let mut amounts = col()
        .w_full()
        .gap(tk.r(if stacked { 0.5 } else { 0.75 }))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(
                    text(t("sourceFunds:review.breakdown"))
                        .font(tk.tbase(600.0))
                        .color(tk.fg)
                        .role("heading")
                        .level(2),
                )
                .child(
                    button(
                        tk,
                        "sof-change-amount",
                        Variant::Ghost,
                        Size::Sm,
                        Some(&I::PENCIL),
                        &t("sourceFunds:journey.editAmount"),
                        true,
                    )
                    .expanded(c.is_open("amount"))
                    .on_press(|a: &mut App| toggle_open(a, "amount")),
                ),
        );
    if c.is_open("amount") {
        amounts = amounts.child(super::target::amount_field(c, tk));
    }
    amounts = amounts.child(summary_amounts(app, tk, r)).child(
        text(t("sourceFunds:journey.basis"))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap(),
    );
    let overview = |options: El| {
        if !stacked {
            row()
                .w_full()
                .items_start()
                .gap(tk.r(2.5))
                .child(amounts.grow(1.0).w(0.0).min_w(0.0))
                .child(options.grow(1.0).w(0.0).min_w(0.0))
        } else {
            col()
                .w_full()
                .gap(tk.section_gap())
                .child(amounts)
                .child(options)
        }
    };
    let mut view = col()
        .w_full()
        .gap(tk.r(if stacked { 0.625 } else { 1.0 }))
        .child(choice);
    if c.edition.compact() {
        if c.purpose == "existing_transaction" {
            view = view.child(kit::checkbox(
                tk,
                "sof-summary-target",
                c.summary_target_id,
                &t("sourceFunds:review.targetId"),
                |a| {
                    let c = case(a);
                    c.summary_target_id = !c.summary_target_id;
                    c.reviewed_fingerprint = None;
                },
            ));
        }
        let preview = &r["disclosure_preview"];
        if c.edition == Edition::PaymentPath
            && (r["path_amounts_available"] == true || c.path_amounts)
        {
            view = view.child(kit::checkbox(
                tk,
                "sof-path-amounts",
                c.path_amounts,
                &t("sourceFunds:review.pathAmounts"),
                |a| {
                    let c = case(a);
                    c.path_amounts = !c.path_amounts;
                    c.reviewed_fingerprint = None;
                },
            ));
            if c.path_amounts
                && super::current(app)
                && !preview["payment_path"]["amounts"].is_object()
            {
                view = view.child(
                    text(t("sourceFunds:review.noPathAmounts"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                );
            }
        }
        if c.edition == Edition::PaymentPath && !model::arr(r, "path_candidates").is_empty() {
            view = view.child(details(
                app,
                tk,
                "path-options",
                &t("sourceFunds:review.pathOptions"),
                || {
                    let mut options = col().w_full().gap(tk.r(0.5));
                    let nodes = model::arr(&r["graph"], "nodes");
                    let mut warned = false;
                    let near = |candidate: &Value| {
                        matches!(model::s(candidate, "role"), "before" | "after")
                    };
                    let candidates = model::arr(r, "path_candidates");
                    for candidate in candidates
                        .iter()
                        .filter(|v| !near(v))
                        .chain(candidates.iter().filter(|v| near(v)))
                    {
                        let id = model::s(candidate, "transaction_id").to_owned();
                        let Some(node) = nodes.iter().find(|n| model::s(n, "transaction_id") == id)
                        else {
                            continue;
                        };
                        if near(candidate) && !warned {
                            options = options.child(
                                text(t("sourceFunds:review.nearIds"))
                                    .font(tk.tsm(500.0))
                                    .color(kit::ink(tk, &amber()))
                                    .wrap(),
                            );
                            warned = true;
                        }
                        let role = t(reference_key(model::s(candidate, "role")));
                        let label = format!(
                            "{role} · {} · {} · {}",
                            model::s(node, "wallet"),
                            model::tx_date(node),
                            quantity(
                                &node["amount_msat"],
                                model::s(node, "asset"),
                                app.prefs.hide_sensitive()
                            ),
                        );
                        options = options.child(kit::checkbox(
                            tk,
                            &format!("sof-path-{id}"),
                            c.reveal_overrides.contains_key(&id),
                            &label,
                            move |a| {
                                let c = case(a);
                                if c.reveal_overrides.remove(&id).is_none() {
                                    c.reveal_overrides.insert(id.clone(), "show".into());
                                }
                                c.reviewed_fingerprint = None;
                            },
                        ));
                    }
                    options
                },
                true,
            ));
        }
        if super::current(app)
            && c.summary_target_id
            && c.purpose == "existing_transaction"
            && model::s(&r["target"], "external_id").is_empty()
        {
            view = view.child(
                text(t("sourceFunds:review.noTargetId"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
        view = view
            .child(super::statement::view(app, tk, layer))
            .child(details(
                app,
                tk,
                "advanced-pdf",
                &t("sourceFunds:review.technical"),
                || {
                    col()
                        .w_full()
                        .gap(tk.r(0.5))
                        .child(
                            text(t("sourceFunds:review.detailScope"))
                                .font(tk.tsm(400.))
                                .color(tk.muted_fg)
                                .wrap(),
                        )
                        .child(
                            text(t("sourceFunds:review.technicalReset"))
                                .font(tk.txs(400.))
                                .color(tk.muted_fg)
                                .wrap(),
                        )
                        .child(
                            button(
                                tk,
                                "sof-use-technical",
                                Variant::Outline,
                                Size::Sm,
                                Some(&I::SETTINGS),
                                &t("sourceFunds:review.configureTechnical"),
                                true,
                            )
                            .on_press(|a: &mut App| {
                                let c = case(a);
                                c.change_edition(Edition::Technical);
                                c.open.insert("report-options".into());
                            }),
                        )
                },
                true,
            ));
        let graph = if super::current(app) {
            view = view.children(release_summary(app, tk, r, false));
            // Share the inspection graph and expansion state with Review
            // payment path. The PDF still follows the separate edition choice.
            super::trace::flow_preview(app, cx, tk, "trace", &r["simplified_flow"], true)
        } else {
            None
        };
        return col()
            .w_full()
            .min_w(0.)
            .gap(tk.section_gap())
            .child(overview(
                view.child(super::page::save_actions(app, tk, layer)),
            ))
            .children(graph);
    }
    let reveal_opts: Vec<(String, String, bool)> = REVEAL_MODES
        .iter()
        .map(|m| ((*m).to_owned(), reveal_label(m), false))
        .collect();
    let rl = t("sourceFunds:disclosure.revealMode");
    view = view.child(kit::field(
        tk,
        &rl,
        kit::select(
            app,
            tk,
            layer,
            "reveal",
            &rl,
            reveal_opts,
            &c.reveal_mode,
            "",
            tk.r(2.25),
            |a, v| case(a).reveal_mode = v.to_owned(),
        ),
    ));
    if super::current(app) {
        view = view.child(summary(tk, r));
    }
    let out = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.25))
        .child(overview(view));
    let preview = &r["disclosure_preview"];
    let mut sections = col()
        .key("sof-disclose-sections")
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout();
    let has_svg = !model::s(super::diagrams(app).unwrap_or(&Value::Null), "flow_svg").is_empty();
    sections = sections.child(details(
        app,
        tk,
        "preview-details",
        &t("sourceFunds:journey.previewDetails"),
        || {
            if !super::current(app) {
                return text(t("sourceFunds:case.loading"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg);
            }
            let mut b = col()
                .w_full()
                .gap(tk.r(1.0))
                .children(merchant_references(app, tk, r))
                .child(txid_list(app, tk, r, true))
                .child(node_overrides(app, tk, r));
            let att: Vec<String> = model::arr(preview, "attachments")
                .iter()
                .map(|a| model::s(a, "label").to_owned())
                .collect();
            b = b.child(disclosure_list(tk, &t("sourceFunds:evidence.label"), &att));
            let excl: Vec<String> = model::arr(preview, "excluded")
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            b = b.child(disclosure_list(
                tk,
                &t("sourceFunds:disclosure.excluded"),
                &excl,
            ));
            let pn = model::s(preview, "privacy_note");
            if !pn.is_empty() {
                b = b.child(
                    kit::bordered(tk).px(tk.r(0.75)).py(tk.r(0.5)).child(
                        text(pn.to_owned())
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
                );
            }
            let on = model::s(preview, "ownership_note");
            if !on.is_empty() {
                b = b.child(
                    text(on.to_owned())
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                );
            }
            if let Some(l) = level_details(
                app,
                tk,
                r,
                c.omit_sections.iter().any(|s| s == "transaction_details"),
            ) {
                b = b.child(l);
            }
            b
        },
        false,
    ));
    sections = sections.child(details(
        app,
        tk,
        "report-options",
        &t("sourceFunds:journey.reportOptions"),
        || report_options(app, tk, layer),
        !has_svg,
    ));
    if has_svg {
        let d = super::diagrams(app).cloned().unwrap_or(Value::Null);
        let ww = cx
            .layout_size("sof-stage-disclose")
            .map(|[w, _]| w)
            .unwrap_or(1000.0);
        sections = sections.child(details(
            app,
            tk,
            "print-graphics",
            &t("sourceFunds:review.printGraphics"),
            || {
                let half = (ww - tk.r(1.0)) / 2.0;
                col()
                    .w_full()
                    .gap(tk.r(1.0))
                    .child(diagram(
                        app,
                        cx,
                        tk,
                        model::s(&d, "flow_svg"),
                        &t("sourceFunds:flowPath.title"),
                        ww,
                        true,
                    ))
                    .child(
                        row()
                            .w_full()
                            .gap(tk.r(1.0))
                            .items_start()
                            .child(col().grow(1.0).w(0.0).min_w(0.0).child(diagram(
                                app,
                                cx,
                                tk,
                                model::s(&d, "source_mix_ring_svg"),
                                &t("sourceFunds:workstation.sourceMix"),
                                half,
                                false,
                            )))
                            .child(col().grow(1.0).w(0.0).min_w(0.0).child(diagram(
                                app,
                                cx,
                                tk,
                                model::s(&d, "data_source_ring_svg"),
                                &t("sourceFunds:workstation.dataSources"),
                                half,
                                false,
                            ))),
                    )
            },
            true,
        ));
    }
    // Keep the PDF controls together above the interactive, local-only graph.
    out.child(sections)
        .child(super::page::save_actions(app, tk, layer))
        .children(super::trace::flow_preview(
            app,
            cx,
            tk,
            "disclose",
            &r["simplified_flow"],
            false,
        ))
}

fn summary_breakdown(r: &Value) -> &[Value] {
    let rows = model::arr(&r["disclosure_preview"]["evidence_summary"], "breakdown");
    if rows.is_empty() {
        model::arr(&r["evidence_grades"], "breakdown")
    } else {
        rows
    }
}

/// A gap in the source mix is gross of fees. The evidence breakdown is
/// apportioned to the target, so never substitute its amount here.
fn gap_message(r: &Value, hidden: bool) -> Option<String> {
    let mut gaps = model::arr(r, "source_mix")
        .iter()
        .filter(|s| s["source_type"] == "missing_history");
    let first = gaps.next();
    if first.is_none()
        && !summary_breakdown(r).iter().any(|g| {
            g["grade"] == "owner_declared_gap" && model::msat(&g["amount_msat"]) != Some(0)
        })
        && !model::arr(&r["explain_gates"], "warnings")
            .iter()
            .any(|w| w["code"] == "missing_history")
    {
        return None;
    }
    if !hidden
        && let Some(source) = first
        && gaps.next().is_none()
        && model::msat(&source["amount_msat"]).is_some_and(|v| v > 0)
        && !model::s(source, "asset").is_empty()
    {
        let amount = quantity(&source["amount_msat"], model::s(source, "asset"), hidden);
        return Some(tr(
            "sourceFunds:journey.gapInPdfAmount",
            &[("amount", &amount)],
        ));
    }
    Some(t("sourceFunds:journey.gapInPdf"))
}

pub(super) fn gap_notice(app: &App, tk: &Tk) -> Option<El> {
    if !super::current(app) || !super::exportable(app) {
        return None;
    }
    let message = gap_message(super::report(app)?, app.prefs.hide_sensitive())?;
    Some(
        text(message)
            .font(tk.tsm(500.0))
            .color(kit::ink(tk, &amber()))
            .wrap()
            .role("status"),
    )
}

/// Exact msat display. Align satoshis without rounding away smaller units.
pub(super) fn quantity(amount: &Value, asset: &str, hidden: bool) -> String {
    if hidden {
        return "••••".into();
    }
    let mut raw = model::amount_input(amount);
    if raw.is_empty() {
        return "—".into();
    }
    if asset == "BTC" || asset == "L-BTC" {
        if !raw.contains('.') {
            raw.push('.');
        }
        let digits = raw.split_once('.').unwrap().1.len();
        raw.extend(std::iter::repeat_n('0', 8usize.saturating_sub(digits)));
    }
    format!("{} {asset}", super::statement::number(&raw, false))
}

/// Use only the core's explanation of a single-asset route. Never infer fees
/// from the difference between two amounts.
fn deductions(allocations: &Value, asset: &str) -> Vec<(&'static str, String)> {
    let [gross] = model::arr(allocations, "gross_source_requirement") else {
        return vec![];
    };
    if gross["asset"] != asset || allocations["gross_matches_target"] != false {
        return vec![];
    }
    let explanation = &allocations["route_difference_explanation"];
    if !matches!(
        model::s(explanation, "kind"),
        "network_fees" | "booked_custody"
    ) {
        return vec![];
    }
    [
        ("fee_msat", "sourceFunds:review.fees"),
        ("disposal_msat", "sourceFunds:review.outflows"),
        ("own_wallet_msat", "sourceFunds:review.wallets"),
        ("not_continued_msat", "sourceFunds:review.remainder"),
    ]
    .into_iter()
    .filter_map(|(key, label)| {
        let n = model::msat(&explanation[key])?;
        (n > 0).then(|| (label, format!("-{n}")))
    })
    .collect()
}

/// Match the compact PDF's whole-transaction and price-only rules.
fn reference_value(r: &Value) -> Option<String> {
    if super::statement::price_only(&r["disclosure_preview"]) {
        return None;
    }
    let target = &r["target"];
    if model::msat(&target["amount_msat"])? != model::msat(&target["required_amount_msat"])? {
        return None;
    }
    let overview = &r["overview"];
    let currency = model::s(overview, "target_fiat_currency");
    let value = model::f(overview, "target_fiat_value")?;
    (!currency.is_empty() && value.is_finite()).then(|| {
        if currency == "EUR" {
            format!(
                "{} EUR",
                super::statement::number(&format!("{value:.2}"), false)
            )
        } else {
            crate::format::fiat(value, currency)
        }
    })
}

/// Mirror only aggregate figures from the reviewed case. Never reuse
/// transaction or wallet labels as fallbacks in this view.
fn summary_amounts(app: &App, tk: &Tk, r: &Value) -> El {
    let hidden = app.prefs.hide_sensitive();
    let line = |name: String, value: String, total: bool| {
        row()
            .w_full()
            .gap(tk.r(1.0))
            .justify_between()
            .center_y()
            .child(
                text(name)
                    .font(if total {
                        tk.tbase(600.0)
                    } else {
                        tk.tsm(400.0)
                    })
                    .color(if total { tk.fg } else { tk.muted_fg })
                    .wrap()
                    .shrink(),
            )
            .child(crate::ui::sensitive(
                value,
                kit::tnum(if total { tk.txl(600.0) } else { tk.tsm(400.0) }),
                if total { tk.fg } else { tk.muted_fg },
                hidden,
            ))
    };
    let entry = |name: String, amount: &Value, asset: &str| {
        line(name, quantity(amount, asset, hidden), false)
    };
    let target = &r["target"];
    let asset = model::s(target, "asset");
    let mut body = col().w_full().gap(tk.r(0.5));
    if target.is_null() {
        return body;
    }
    let total = line(
        t(if r["purpose"]["type"] == "planned_exchange_sale" {
            "sourceFunds:setup.amountLabelPlanned"
        } else if model::msat(&target["amount_msat"])
            != model::msat(&target["required_amount_msat"])
        {
            "sourceFunds:review.partial"
        } else if r["disclosure_preview"]["target_is_platform"] == true
            && model::s(target, "direction") == "inbound"
            && r["purpose"]["type"] == "existing_transaction"
        {
            "sourceFunds:review.deposit"
        } else {
            "sourceFunds:journey.roles.target"
        }),
        quantity(&target["required_amount_msat"], asset, hidden),
        true,
    );
    for source in model::arr(r, "source_mix") {
        let key = format!("sourceFunds:sourceType.{}", model::s(source, "source_type"));
        let name = if source["source_type"] == "fiat_purchase" {
            t("sourceFunds:journey.fiatTotal")
        } else if crate::i18n::has(&key) {
            t(&key)
        } else {
            t("sourceFunds:sourceType.unknown")
        };
        let amount = entry(name, &source["amount_msat"], model::s(source, "asset"));
        body = body.child(if source["source_type"] == "missing_history" {
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    el().size(6.0, 6.0)
                        .radius(3.0)
                        .fill(kit::ink(tk, &amber()))
                        .a11y_hidden(),
                )
                .child(amount.grow(1.0).w(0.0).min_w(0.0))
        } else {
            amount
        });
    }
    for (key, raw) in deductions(&r["allocations"], asset) {
        if key == "sourceFunds:review.outflows" {
            let open = app
                .provenance
                .sof
                .case
                .as_ref()
                .is_some_and(|c| c.is_open("outflows"));
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .justify_between()
                    .gap(tk.r(0.75))
                    .child(
                        kit::summary(
                            tk,
                            "sof-outflows",
                            open,
                            &t(key),
                            tk.tsm(400.0),
                            tk.muted_fg,
                            |a| toggle_open(a, "outflows"),
                        )
                        .shrink(),
                    )
                    .child(crate::ui::sensitive(
                        quantity(&Value::String(raw), asset, hidden),
                        kit::tnum(tk.tsm(400.0)),
                        tk.muted_fg,
                        hidden,
                    )),
            );
            if open {
                body = body.child(
                    text(t("sourceFunds:journey.outflowHint"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                );
                for (i, part) in model::arr(&r["allocations"], "partial_continuations")
                    .iter()
                    .enumerate()
                {
                    let id = model::s(part, "ref").to_owned();
                    let Some(amount) =
                        model::msat(&part["disposal_msat"]).filter(|n| *n > 0 && !id.is_empty())
                    else {
                        continue;
                    };
                    let node = model::arr(&r["graph"], "nodes")
                        .iter()
                        .find(|n| n["transaction_id"] == id);
                    let label = node
                        .map(|n| format!("{} · {}", model::tx_wallet(n), model::tx_date(n)))
                        .unwrap_or_else(|| t("sourceFunds:workstation.openTransactionToFix"));
                    body = body.child(
                        row()
                            .w_full()
                            .center_y()
                            .justify_between()
                            .flex_wrap()
                            .child(
                                button(
                                    tk,
                                    format!("sof-outflow-{i}"),
                                    Variant::Link,
                                    Size::Sm,
                                    Some(&I::EYE),
                                    &label,
                                    true,
                                )
                                .on_press(move |a: &mut App| super::open_tx(a, &id)),
                            )
                            .child(crate::ui::sensitive(
                                quantity(
                                    &Value::String(format!("-{amount}")),
                                    model::s(part, "asset"),
                                    hidden,
                                ),
                                kit::tnum(tk.tsm(400.0)),
                                tk.muted_fg,
                                hidden,
                            )),
                    );
                }
            }
            continue;
        }
        body = body.child(entry(t(key), &Value::String(raw), asset));
    }
    body = body.child(
        total
            .pt(tk.r(0.625))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout(),
    );
    if let Some(value) = reference_value(r) {
        body = body.child(line(t("sourceFunds:review.fiatReference"), value, false));
    }
    let breakdown = summary_breakdown(r);
    for grade in breakdown {
        let key = match model::s(grade, "grade") {
            "untraced" if model::only_history_gaps(r) && !super::exportable(app) => continue,
            "untraced" => "sourceFunds:review.untraced",
            "owner_at_source" => "sourceFunds:review.ownerAtSource",
            "owner_confirmed" => "sourceFunds:review.ownerAllocation",
            _ => continue,
        };
        if model::msat(&grade["amount_msat"]).is_some_and(|v| v > 0) {
            body = body.child(text(t(key)).font(tk.tsm(500.0)).color(tk.fg).wrap());
        }
    }
    if breakdown.is_empty()
        && r["disclosure_preview"]["evidence_summary"]["purchases"]
            .as_u64()
            .unwrap_or_default()
            == 0
    {
        return body;
    }
    body.child(details(
        app,
        tk,
        "private-checks",
        &t("sourceFunds:review.evidence"),
        || {
            let mut body = col().w_full().gap(tk.r(0.75));
            for grade in breakdown {
                let amount = &grade["amount_msat"];
                if model::msat(amount).is_some_and(|v| v > 0) {
                    let name = match model::s(grade, "grade") {
                        "owner_at_source" => t("sourceFunds:review.ownerAtSource"),
                        "owner_confirmed" => t("sourceFunds:review.ownerAllocation"),
                        "owner_declared_gap" => t("sourceFunds:journey.roles.owner_declared_gap"),
                        "proven" => t("sourceFunds:journey.roles.proven"),
                        _ => t("sourceFunds:review.untraced"),
                    };
                    body = body.child(entry(name, amount, asset));
                }
            }
            let summary = &r["disclosure_preview"]["evidence_summary"];
            if let (Some(total), Some(linked)) = (
                summary["purchases"].as_u64(),
                summary["bank_linked"].as_u64(),
            ) && total > 0
            {
                body = body.child(line(
                    t("sourceFunds:review.bankPurchases"),
                    tr(
                        "sourceFunds:review.bankCount",
                        &[
                            ("linked", &linked.to_string()),
                            ("total", &total.to_string()),
                        ],
                    ),
                    false,
                ));
            }
            body
        },
        true,
    ))
}

/// The private graph cannot predict how many links the server will confirm.
/// Only claim the omission of other IDs when the PDF projection confirms it.
fn proof_scope(
    edition: Edition,
    report: &Value,
    scope: super::held::Disclosure,
) -> (String, String) {
    use super::held::Disclosure;
    let preview = &report["disclosure_preview"];
    let mut shared = vec![t("sourceFunds:sharing.deposit")];
    match scope {
        Disclosure::Cutoff => shared.push(t("sourceFunds:sharing.cutoff")),
        Disclosure::Path | Disclosure::History { .. } => {
            shared.push(t("sourceFunds:sharing.path"));
            if let Disclosure::History { dated, partial } = scope {
                shared.push(t("sourceFunds:sharing.matches"));
                if dated {
                    shared.push(t("sourceFunds:sharing.dated"));
                }
                if partial {
                    shared.push(t("sourceFunds:held.partialDisclosure"));
                }
            }
        }
    }
    let mut private = vec![t("sourceFunds:sharing.private")];
    if edition.compact() {
        private.push(t("sourceFunds:sharing.names"));
        let target = &report["target"]["external_id"];
        if preview["txids"]
            .as_array()
            .is_some_and(|ids| ids.iter().all(|id| id == target))
        {
            private.push(t("sourceFunds:sharing.otherIds"));
        }
    } else {
        shared.push(t("sourceFunds:review.detailScope"));
    }
    (shared.join(" "), private.join(" · "))
}

pub(super) fn proof_preview(
    tk: &Tk,
    edition: Edition,
    report: &Value,
    scope: super::held::Disclosure,
) -> El {
    let (shared, private) = proof_scope(edition, report, scope);
    let group = |icon, key, body: String| {
        row()
            .w_full()
            .items_start()
            .gap(tk.r(0.625))
            .child(ic(icon, tk.r(1.), tk.muted_fg).a11y_hidden())
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(tk.r(0.25))
                    .child(text(t(key)).font(tk.tsm(600.)).color(tk.fg).wrap())
                    .child(text(body).font(tk.tsm(400.)).color(tk.muted_fg).wrap()),
            )
    };
    col()
        .gap(tk.card_gap())
        .key("sof-proof-disclosure")
        .child(group(&I::EYE, "sourceFunds:sharing.visible", shared))
        .child(group(
            &I::LOCK_KEYHOLE,
            "sourceFunds:sharing.hidden",
            private,
        ))
        .child(group(
            &I::SERVER,
            "sourceFunds:sharing.server",
            t("sourceFunds:sharing.network"),
        ))
}

/// The same last check in the editor and at export. Only show current, projected fields.
fn release_summary(app: &App, tk: &Tk, report: &Value, saving: bool) -> Option<El> {
    let preview = &report["disclosure_preview"];
    let details = super::statement::released_details(preview, app.prefs.hide_sensitive());
    let txids = model::arr(preview, "txids");
    let originals = model::arr(preview, "attachments");
    let empty = details.is_empty() && txids.is_empty() && originals.is_empty();
    if empty && !saving {
        return None;
    }
    let mut out = col()
        .w_full()
        .gap(tk.r(0.5))
        .pt(tk.r(1.0))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout();
    let heading = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .child(ic(&I::FILE_TEXT, tk.r(1.0), tk.fg).a11y_hidden())
        .child(
            text(t(if !saving {
                "sourceFunds:review.selectedExtras"
            } else if originals.is_empty() {
                "sourceFunds:review.pdfOnly"
            } else {
                "sourceFunds:review.zip"
            }))
            .font(tk.tsm(600.0))
            .color(tk.fg)
            .wrap()
            .shrink(),
        );
    out = out.child(heading);
    if saving {
        let statement = &preview["statement"];
        let mut omitted = Vec::new();
        if model::arr(statement, "purchases").is_empty() && !statement["sale"].is_object() {
            omitted.push(t("sourceFunds:review.noStatement"));
        }
        if model::arr(statement, "documents").is_empty() && originals.is_empty() {
            omitted.push(t("sourceFunds:review.noDocuments"));
        }
        if txids.is_empty()
            && !app
                .provenance
                .sof
                .case
                .as_ref()
                .is_some_and(|c| c.proof && super::provable(app, c, false))
        {
            omitted.push(t("sourceFunds:review.noReferences"));
        }
        if !omitted.is_empty() {
            out = out.child(
                text(omitted.join(" · "))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
    }
    for detail in details {
        out = out.child(
            text(detail)
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .wrap_anywhere(),
        );
    }
    if !txids.is_empty() {
        let warn =
            saving
                || !app.provenance.sof.case.as_ref().is_some_and(|c| {
                    c.edition == Edition::PaymentPath && c.is_open("path-options")
                });
        out = out.child(txid_list(app, tk, report, warn));
    }
    if !originals.is_empty() {
        out = out.child(
            text(t("sourceFunds:proof.originalWarning"))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap(),
        );
    }
    Some(out)
}

/// `DisclosureSummary`.
fn summary(tk: &Tk, r: &Value) -> El {
    let p = &r["disclosure_preview"];
    let wallets: Vec<String> = match p.get("wallets_named").and_then(Value::as_array) {
        Some(a) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        None => model::unique_sorted(
            model::arr(&r["graph"], "nodes")
                .iter()
                .map(|n| model::s(n, "wallet").to_owned()),
        ),
    };
    let mut out = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            text(tr(
                "sourceFunds:review.contents",
                &[
                    ("references", &model::arr(p, "txids").len().to_string()),
                    ("evidence", &model::arr(p, "attachments").len().to_string()),
                ],
            ))
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .wrap(),
        )
        .child(
            row()
                .flex_wrap()
                .child(
                    text(format!("{}: ", t("sourceFunds:disclosure.walletLabels")))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg),
                )
                .child(
                    text(if wallets.is_empty() {
                        t("sourceFunds:disclosure.none")
                    } else {
                        wallets.join(", ")
                    })
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .wrap()
                    .shrink(),
                ),
        );
    if !model::s(p, "ownership_note").is_empty() {
        out = out.child(
            text(t("sourceFunds:review.ownership"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    out
}

fn id_warning(linkable: bool) -> String {
    let mut warning = t("sourceFunds:review.amountRisk");
    if linkable {
        warning.push(' ');
        warning.push_str(&t("sourceFunds:review.pathRisk"));
    }
    warning
}

fn reference_key(role: &str) -> &'static str {
    match role {
        "target" => "sourceFunds:review.pathTarget",
        "before" => "sourceFunds:review.pathBefore",
        "after" => "sourceFunds:review.pathAfter",
        _ => "sourceFunds:review.pathTransfer",
    }
}

/// Only label an ID that the current recipient projection actually releases.
fn reference_role<'a>(report: &'a Value, txid: &str) -> Option<&'a str> {
    let p = &report["disclosure_preview"];
    if txid.is_empty() || !model::arr(p, "txids").iter().any(|id| id == txid) {
        return None;
    }
    if let Some(reference) = model::arr(&p["payment_path"], "references")
        .iter()
        .find(|v| v["txid"] == txid)
    {
        return Some(model::s(reference, "role"));
    }
    (report["target"]["external_id"] == txid).then_some("target")
}

pub(super) fn receipt_reference(r: &Value) -> String {
    let invoice = format!(
        "{} {}",
        t("transactions:commercial.invoice"),
        model::s(r, "invoice_id")
    );
    match model::s(r, "order_id") {
        "" => invoice,
        order => format!(
            "{} · {invoice}",
            tr("transactions:commercial.orderId", &[("order", order)])
        ),
    }
}

fn merchant_references(app: &App, tk: &Tk, report: &Value) -> Option<El> {
    let receipts = model::arr(&report["disclosure_preview"], "btcpay_receipts");
    if receipts.is_empty() {
        return None;
    }
    let references = receipts
        .iter()
        .map(|r| {
            if app.prefs.hide_sensitive() {
                "••••".into()
            } else {
                receipt_reference(r)
            }
        })
        .collect::<Vec<_>>();
    Some(disclosure_list(
        tk,
        &t("sourceFunds:sourceType.btcpay_payment"),
        &references,
    ))
}

/// Every disclosed reference. An explorer link opens only on a press.
fn txid_list(app: &App, tk: &Tk, report: &Value, warn_linkage: bool) -> El {
    let p = &report["disclosure_preview"];
    let txids: Vec<String> = model::arr(p, "txids")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let links = model::arr(p, "explorer_links");
    let mut list = col().w_full().gap(tk.r(0.25));
    if txids.is_empty() {
        list = list.child(
            kit::bordered(tk).px(tk.r(0.75)).py(tk.r(0.5)).child(
                text(t("sourceFunds:disclosure.none"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    if !txids.is_empty() {
        // Even a target ID alone can reveal amounts absent from the graph.
        let linkable = warn_linkage
            && txids
                .iter()
                .any(|id| matches!(reference_role(report, id), Some("before" | "after")));
        list = list.child(
            text(id_warning(linkable))
                .font(tk.tsm(500.0))
                .color(kit::ink(tk, &amber()))
                .wrap(),
        );
    }
    for (i, txid) in txids.iter().enumerate() {
        if let Some(role) = reference_role(report, txid) {
            list = list.child(
                text(t(reference_key(role)))
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .wrap(),
            );
        }
        // An explorer link would also reveal the ID through its help or URL.
        // Keep the disclosure warning and role visible in privacy mode.
        if app.prefs.hide_sensitive() {
            list = list.child(text("••••").font(tk.tsm(400.)).color(tk.muted_fg));
            continue;
        }
        let link = links.iter().find(|l| model::s(l, "txid") == txid);
        let right = match link {
            Some(l) => {
                let url = model::s(l, "url").to_owned();
                let label = model::s(l, "label").to_owned();
                button(
                    tk,
                    format!("sof-explorer-{i}"),
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::EXTERNAL_LINK),
                    &label,
                    true,
                )
                .help(tr(
                    "sourceFunds:disclosure.openTitle",
                    &[("txid", txid), ("label", &label)],
                ))
                .on_press(move |a: &mut App| {
                    // Opening the user's explorer is egress the user asked for with this press.
                    // Only an http(s) link opens (`openExternalUrl`'s check).
                    let ok = crate::txdetail::actions::external_url(&url)
                        .is_ok_and(|u| crate::txdetail::open_external(&u));
                    if !ok {
                        a.toast(
                            crate::app::ToastTone::Error,
                            &t("sourceFunds:disclosure.openError"),
                            None,
                            Some("sof"),
                        );
                    }
                })
            }
            None => text(t("sourceFunds:disclosure.noExplorerLink"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        };
        list = list.child(
            kit::bordered(tk).px(tk.r(0.75)).py(tk.r(0.5)).child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .center_y()
                    .justify_between()
                    .child(
                        text(txid.clone())
                            .font(tk.txs(400.0).mono())
                            .color(tk.fg)
                            .wrap_anywhere()
                            .shrink(),
                    )
                    .child(right),
            ),
        );
    }
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            text(t("sourceFunds:disclosure.txids"))
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(list)
}

/// `DisclosureNodeOverrides`: Show / Hide per disclosed transaction.
fn node_overrides(app: &App, tk: &Tk, r: &Value) -> El {
    let nodes: Vec<&Value> = model::arr(&r["graph"], "nodes")
        .iter()
        .filter(|n| model::s(n, "node_type") == "transaction")
        .collect();
    if nodes.is_empty() {
        return el();
    }
    let c = app.provenance.sof.case.as_ref().expect("case");
    let mut list = col().w_full().gap(tk.r(0.25));
    for n in nodes {
        let id = model::s(n, "transaction_id").to_owned();
        if id.is_empty() {
            continue;
        }
        let ext = model::s(n, "external_id");
        let decision = c.reveal_overrides.get(&id).cloned();
        // Show / Hide are a pair of toggle chips: the chosen one takes the soft fill.
        let btn = |tone: &str, label: String| {
            let active = decision.as_deref() == Some(tone);
            let id2 = id.clone();
            let tone2 = tone.to_owned();
            crate::ui::chip(tk, &format!("sof-ovr-{tone}-{id}"), &label, active)
                .label(format!("{label} {}", model::s(n, "label")))
                .on_press(move |a: &mut App| {
                    let o = &mut case(a).reveal_overrides;
                    if o.get(&id2).map(String::as_str) == Some(tone2.as_str()) {
                        o.remove(&id2);
                    } else {
                        o.insert(id2.clone(), tone2.clone());
                    }
                })
        };
        let label = {
            let l = model::s(n, "label");
            if l.is_empty() {
                id.clone()
            } else {
                l.to_owned()
            }
        };
        list = list.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .px(tk.r(0.5))
                .py(tk.r(0.25))
                .center_y()
                .justify_between()
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .border_layout()
                .child(
                    col()
                        .min_w(0.0)
                        .shrink()
                        .child(text(label).font(tk.txs(400.0)).color(tk.fg).truncate())
                        .child(
                            text(if ext.is_empty() {
                                "(redacted)".to_owned()
                            } else {
                                model::short_id(ext)
                            })
                            .font(tk.t2xs(400.0).mono())
                            .color(tk.muted_fg)
                            .truncate(),
                        ),
                )
                .child(
                    row()
                        .gap(tk.r(0.25))
                        .child(btn("show", t("sourceFunds:workstation.show")))
                        .child(btn("hide", t("sourceFunds:workstation.hide"))),
                ),
        );
    }
    col()
        .w_full()
        .gap(tk.r(0.25))
        .child(
            text(t("sourceFunds:workstation.pertransactionDisclosure").to_uppercase())
                .font(tk.txs(500.0).tracking(0.3))
                .color(tk.muted_fg),
        )
        .child(
            text(t("sourceFunds:workstation.overrideTheRevealModeFor"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(list)
}

/// `DisclosureList`.
fn disclosure_list(tk: &Tk, label: &str, values: &[String]) -> El {
    let mut list = col().w_full().gap(tk.r(0.25));
    if values.is_empty() {
        list = list.child(
            kit::bordered(tk).px(tk.r(0.75)).py(tk.r(0.5)).child(
                text(t("sourceFunds:disclosure.none"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    for v in values {
        list = list.child(
            kit::bordered(tk).px(tk.r(0.75)).py(tk.r(0.5)).child(
                text(v.clone())
                    .font(tk.txs(400.0).mono())
                    .color(tk.fg)
                    .wrap_anywhere(),
            ),
        );
    }
    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(
            text(label.to_owned())
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(list)
}

/// `FlowLevelDetailPreview`.
fn level_details(app: &App, tk: &Tk, r: &Value, omitted: bool) -> Option<El> {
    let levels = model::arr(r, "flow_levels");
    if levels.is_empty() {
        return None;
    }
    let hidden = app.prefs.hide_sensitive();
    let mut head = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .child(
            text(t("sourceFunds:workstation.transactionDetailsByLevel"))
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .role("heading")
                .level(3),
        );
    if omitted {
        head = head.child(
            row()
                .px(tk.r(0.5))
                .py(2.0)
                .radius(999.0)
                .border(1.0, tk.border)
                .border_layout()
                .child(
                    text(t("sourceFunds:case.omitted"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    let mut body = col()
        .w_full()
        .gap(tk.r(0.75))
        .opacity(if omitted { 0.5 } else { 1.0 });
    for lv in levels {
        let lh = row()
            .w_full()
            .px(tk.r(0.75))
            .py(tk.r(0.375))
            .center_y()
            .justify_between()
            .fill(tk.muted.alpha(0.4))
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout()
            .child(
                text(tr(
                    "sourceFunds:case.levelSummary",
                    &[
                        ("level", &lv["level"].to_string()),
                        ("transactions", &lv["transaction_count"].to_string()),
                        ("sources", &lv["source_count"].to_string()),
                    ],
                ))
                .font(tk.txs(500.0))
                .color(tk.fg),
            );
        let mut b = kit::bordered(tk).clip_rounded(tk.r(0.375)).child(lh);
        let nodes = model::arr(lv, "nodes");
        for (i, n) in nodes.iter().enumerate() {
            let src = model::s(n, "node_type") == "source";
            let amount = model::f(n, "required_amount").or_else(|| model::f(n, "amount"));
            let inbound = src || model::s(n, "direction") == "inbound";
            let prov = match model::s(n, "data_provenance") {
                "btcpay_record" => t("sourceFunds:sourceType.btcpay_payment"),
                "platform_export" if src => t("sourceFunds:workstation.exchangeRecord"),
                "chain_sync" => t("sourceFunds:workstation.chainRecord"),
                "platform_export" => t("sourceFunds:workstation.platformRecord"),
                "manual_import" => t("sourceFunds:workstation.manualRecord"),
                "owner_confirmed" => t("sourceFunds:journey.roles.owner_confirmed"),
                _ if src => t("sourceFunds:journey.roles.declared_source"),
                _ => String::new(),
            };
            let date = {
                let d = model::s(n, "occurred_at");
                model::format_datetime(if d.is_empty() {
                    model::s(n, "acquired_at")
                } else {
                    d
                })
            };
            let name = if src {
                model::s(n, "label").to_owned()
            } else {
                model::first(n, &["wallet", "label"]).to_owned()
            };
            let kind = if src {
                model::pretty({
                    let s = model::s(n, "source_type");
                    if s.is_empty() { "source" } else { s }
                })
            } else {
                model::pretty(model::s(n, "direction"))
            };
            let amt = match amount {
                None => text("—").font(tk.txs(400.0)).color(tk.fg),
                Some(v) => crate::ui::sensitive(
                    format!(
                        "{}{}",
                        if inbound { "+" } else { "−" },
                        model::format_btc(Some(v), {
                            let a = model::s(n, "asset");
                            if a.is_empty() { "BTC" } else { a }
                        })
                    ),
                    kit::tnum(tk.txs(400.0).mono()),
                    tk.fg,
                    hidden,
                ),
            };
            let mut r = row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.375))
                .gap(tk.r(0.75))
                .center_y()
                .child(
                    text(date)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .truncate()
                        .w(110.0),
                )
                .child(
                    text(name)
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .truncate()
                        .grow(1.0)
                        .w(0.0),
                )
                .child(
                    text(kind)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .truncate()
                        .w(90.0),
                )
                .child(amt.w(120.0).align(rune::Align::End))
                .child(
                    text(prov)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .truncate()
                        .w(70.0)
                        .align(rune::Align::End),
                );
            if i + 1 < nodes.len() {
                r = r
                    .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                    .border_layout();
            }
            b = b.child(r);
        }
        body = body.child(b);
    }
    Some(
        col()
            .w_full()
            .gap(tk.r(0.5))
            .child(head)
            .child(
                text(t("sourceFunds:workstation.level1IsTheReport"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap(),
            )
            .child(body),
    )
}

// A layout changes only the optional PDF appendices and diagram density.
// Disclosure, precision and the recipient remain independent review choices.
fn toggle_appendix(c: &mut super::Case, section: &str) {
    // The exported recipe specifies omissions. The UI checks included tables.
    if let Some(i) = c.omit_sections.iter().position(|s| s == section) {
        c.omit_sections.remove(i);
    } else {
        c.omit_sections.push(section.to_owned());
    }
    c.reviewed_fingerprint = None;
}

fn report_options(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let al = t("sourceFunds:workstation.amounts");
    let mut left = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(tk.r(1.0))
        .child(kit::field(
            tk,
            &al,
            kit::select(
                app,
                tk,
                layer,
                "precision",
                &al,
                vec![
                    ("btc".into(), "BTC".into(), false),
                    ("sats".into(), "sats".into(), false),
                ],
                &c.amount_precision,
                "",
                tk.r(2.25),
                |a, v| case(a).amount_precision = v.to_owned(),
            ),
        ))
        .child(kit::checkbox(
            tk,
            "sof-mask",
            c.mask_recipient,
            &t("sourceFunds:workstation.maskRecipientNameOnThe"),
            |a| case(a).mask_recipient ^= true,
        ));
    let mut tables = col()
        .w_full()
        .gap(tk.r(0.375))
        .pt(tk.r(0.75))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(
            text(t("sourceFunds:workstation.appendices"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        );
    tables = tables.child(kit::checkbox(
        tk,
        "sof-detailed-diagram",
        c.diagram_detail == "detailed",
        &t("sourceFunds:workstation.detailedDiagram"),
        |a| {
            let c = case(a);
            c.diagram_detail = if c.diagram_detail == "detailed" {
                "summary"
            } else {
                "detailed"
            }
            .into();
            c.reviewed_fingerprint = None;
        },
    ));
    for (k, l) in [
        ("flow_levels", "case.omitFlow"),
        ("transaction_details", "case.omitTransactions"),
        ("flow_links", "case.omitLinks"),
        ("graph_nodes", "case.omitNodes"),
    ] {
        let included = !c.omit_sections.iter().any(|s| s == k);
        tables = tables.child(kit::checkbox(
            tk,
            &format!("sof-include-{k}"),
            included,
            &t(&format!("sourceFunds:{l}")),
            move |a| toggle_appendix(case(a), k),
        ));
    }
    left = left.child(tables);
    let recipients: Vec<Value> = app
        .provenance
        .sof
        .recipients
        .data()
        .map(|d| model::arr(d, "recipients").to_vec())
        .unwrap_or_default();
    let mut right = col().grow(1.0).w(0.0).min_w(0.0).gap(tk.r(1.0));
    if recipients.is_empty() {
        right = right.child(
            text(t("sourceFunds:case.optionalRecipient"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    } else {
        let mut opts = vec![(String::new(), t("sourceFunds:recipient.none"), false)];
        for r in &recipients {
            let inactive = r["active"].as_bool() == Some(false);
            let label = format!(
                "{} · {}{}",
                model::s(r, "label"),
                reveal_label(model::s(r, "default_reveal_mode")),
                if inactive {
                    t("sourceFunds:recipient.inactiveSuffix")
                } else {
                    String::new()
                }
            );
            opts.push((model::s(r, "id").to_owned(), label, inactive));
        }
        let rl = t("sourceFunds:recipient.ariaLabel");
        let mut picker = kit::bordered(tk)
            .px(tk.r(0.75))
            .py(tk.r(0.75))
            .child(
                text(rl.clone())
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .mb(tk.r(0.25)),
            )
            .child(
                text(t("sourceFunds:recipient.hint"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .mb(tk.r(0.5)),
            )
            .child(kit::select(
                app,
                tk,
                layer,
                "recipient",
                &rl,
                opts,
                &c.recipient,
                "",
                tk.r(2.25),
                |a, v| case(a).recipient = v.to_owned(),
            ));
        let sel = recipients.iter().find(|r| model::s(r, "id") == c.recipient);
        if let Some(s) = sel
            && !model::s(s, "notes").is_empty()
        {
            picker = picker.child(
                text(model::s(s, "notes").to_owned())
                    .font(tk.txs(400.0))
                    .color(tk.fg.alpha(0.8))
                    .wrap()
                    .mt(tk.r(0.5)),
            );
        }
        right = right.child(picker);
        // `RecipientPreferenceAdvisory`: the recipient's default is advice; the user's choice wins.
        if let Some(s) = sel {
            let pref = model::s(s, "default_reveal_mode").to_owned();
            if !pref.is_empty() && pref != c.reveal_mode {
                let raw = tr(
                    "sourceFunds:recipient.advisory",
                    &[
                        ("label", model::s(s, "label")),
                        ("preferred", &reveal_label(&pref)),
                        ("current", &reveal_label(&c.reveal_mode)),
                    ],
                );
                right = right.child(
                    row()
                        .w_full()
                        .gap(tk.r(0.75))
                        .px(tk.r(0.75))
                        .py(tk.r(0.5))
                        .center_y()
                        .justify_between()
                        .radius(tk.r(0.375))
                        .border(1.0, tk.border)
                        .border_layout()
                        .fill(tk.muted.alpha(0.3))
                        .child(rich(tk, &raw))
                        .child(
                            button(
                                tk,
                                "sof-apply-pref",
                                Variant::Outline,
                                Size::Sm,
                                None,
                                &t("sourceFunds:recipient.applyPreference"),
                                true,
                            )
                            .on_press(move |a: &mut App| case(a).reveal_mode = pref.clone()),
                        ),
                );
            }
        }
    }
    row()
        .w_full()
        .gap(tk.r(1.5))
        .items_start()
        .child(left)
        .child(right)
}

/// `<Trans>` with `<0>`/`<1>` emphasis: muted text with the tagged parts in the foreground.
fn rich(tk: &Tk, raw: &str) -> El {
    let mut r = row().flex_wrap().shrink().min_w(0.0);
    let mut rest = raw;
    while !rest.is_empty() {
        let next = ["<0>", "<1>"]
            .iter()
            .filter_map(|tag| rest.find(tag).map(|i| (i, *tag)))
            .min();
        match next {
            Some((i, tag)) => {
                if i > 0 {
                    r = r.child(
                        text(rest[..i].to_owned())
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg),
                    );
                }
                let close = tag.replace('<', "</");
                let after = &rest[i + tag.len()..];
                let end = after.find(&close).unwrap_or(after.len());
                r = r.child(
                    text(after[..end].to_owned())
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                );
                rest = after.get(end + close.len()..).unwrap_or("");
            }
            None => {
                r = r.child(text(rest.to_owned()).font(tk.txs(400.0)).color(tk.muted_fg));
                rest = "";
            }
        }
    }
    r
}

/// `ReportDiagram`: the server-rendered SVG, inert, on white in its original print palette.
fn diagram(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    svg: &str,
    label: &str,
    avail: f32,
    wide: bool,
) -> El {
    if svg.is_empty() {
        return el();
    }
    let (vw, vh) = crate::reports::viewer::view_box(svg).unwrap_or((900.0, 400.0));
    let w = if wide { avail.max(900.0) } else { avail };
    let h = w * vh / vw.max(1.0);
    let img = app
        .ov
        .images()
        .svg(svg.as_bytes().to_vec(), w.max(h), cx.env().scale.max(1.0));
    let pic = el()
        .size(w, h)
        .pixels(img.pixels())
        .role("img")
        .label(label.to_owned());
    let frame = kit::bordered(tk)
        .fill(Color::WHITE)
        .clip_rounded(tk.r(0.375));
    let frame = if wide && w > avail {
        frame.child(row().w_full().scroll_x().child(pic))
    } else {
        frame.child(pic)
    };
    col().w_full().gap(tk.r(0.5)).child(frame).child(
        text(label.to_owned())
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
    )
}

/// Save after confirming additional disclosures.
pub fn export(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let exportable = super::can_export(app);
    let done = super::completed(app);
    let completed_pdf = done.filter(|d| !d.bundle && d.pdf.is_some());
    let mut out = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.25))
        .children(completed_pdf.map(|d| super::page::saved_file(app, tk, d, layer)))
        .children(super::page::proof_choice(app, tk, c, layer))
        .child(
            col()
                .w_full()
                .gap(tk.r(0.375))
                .child(
                    text(t(if completed_pdf.is_some() {
                        "sourceFunds:journey.savedDisclosures"
                    } else {
                        "sourceFunds:journey.approvePreview"
                    }))
                    .font(tk.tlg(600.0))
                    .color(tk.fg)
                    .role("heading")
                    .level(2),
                )
                .child(
                    text(t("sourceFunds:review.localSave"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        );
    if !exportable && !sof.preview.fetching() {
        let a = amber();
        let tone = kit::notice(tk, &a, a.c950, a.c100);
        out = out.child(
            kit::notice_box(tk, tone)
                .py(tk.r(0.625))
                .child(
                    row()
                        .gap(tk.r(0.5))
                        .center_y()
                        .child(ic(&I::SHIELD_ALERT, tk.r(1.0), tone.2).a11y_hidden())
                        .child(
                            text(t("sourceFunds:case.exportBlocked"))
                                .font(tk.tsm(500.0))
                                .color(tone.2),
                        ),
                )
                .child(
                    row().mt(tk.r(0.25)).child(
                        button(
                            tk,
                            "sof-export-blocked-trace",
                            Variant::Link,
                            Size::Xs,
                            None,
                            &t("sourceFunds:workstation.goToTheTraceWork"),
                            true,
                        )
                        .on_press(|a: &mut App| super::go_stage(a, super::Stage::Trace)),
                    ),
                ),
        );
    }
    if c.edition.compact()
        && exportable
        && let Some(report) = super::report(app)
    {
        let scope = col()
            .w_full()
            .gap(tk.r(0.5))
            .child(
                text(t(c.edition.label()))
                    .font(tk.tbase(600.0))
                    .color(tk.fg),
            )
            .child(
                text(edition_scope(
                    c.edition,
                    &report["disclosure_preview"]["payment_path"],
                    true,
                ))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
            );
        out = out
            .child(scope)
            .children(release_summary(app, tk, report, true));
    } else if exportable && let Some(report) = super::report(app) {
        let preview = &report["disclosure_preview"];
        out = out
            .child(
                text(t(c.edition.label()))
                    .font(tk.tbase(600.0))
                    .color(tk.fg),
            )
            .child(summary(tk, report))
            .children(merchant_references(app, tk, report));
        if !model::arr(preview, "txids").is_empty() {
            out = out.child(txid_list(app, tk, report, true));
        }
        let files: Vec<_> = model::arr(preview, "attachments")
            .iter()
            .map(|a| model::s(a, "label").to_owned())
            .collect();
        if !files.is_empty() {
            out = out.child(disclosure_list(
                tk,
                &t("sourceFunds:evidence.label"),
                &files,
            ));
        }
    }
    if let Some(notice) = gap_notice(app, tk) {
        out = out.child(notice);
    }
    let running = c.exporting.as_ref();
    let saving = running.is_some_and(|(_, _, saved)| saved.is_none());
    let rendering_pdf = running.is_some_and(|(b, _, saved)| !*b && saved.is_some());
    let rendering_zip = running.is_some_and(|(b, _, saved)| *b && saved.is_some());
    let saved_pdf = done.is_some_and(|d| !d.bundle);
    let pdf_label = t(if saving {
        "sourceFunds:export.savingCase"
    } else if rendering_pdf {
        "sourceFunds:case.rendering"
    } else if saved_pdf {
        "reports:print.saveAgain"
    } else {
        "sourceFunds:export.saveAndExport"
    });
    let can = exportable && running.is_none();
    let can_pdf = can && !super::unsigned(app);
    let pdf_btn = button(
        tk,
        "sof-export-pdf",
        if saved_pdf {
            Variant::Outline
        } else {
            Variant::Default
        },
        Size::Sm,
        Some(&I::FILE_DOWN),
        &pdf_label,
        can_pdf,
    );
    let pdf_btn = if can_pdf {
        pdf_btn.on_press(|a: &mut App| super::export(a, false))
    } else {
        pdf_btn
    };
    let mut pdf = col().w_full().gap(tk.r(0.75)).child(
        row()
            .w_full()
            .justify_end()
            .center_y()
            .gap(tk.r(0.75))
            .flex_wrap()
            .child(crate::reports::report::print::sof_action(app, tk))
            .child(pdf_btn),
    );
    if let Some(d) = done.filter(|_| !c.edition.compact()) {
        let row_ = |l: String, v: String, mono: bool| {
            row()
                .w_full()
                .gap(tk.r(0.75))
                .justify_between()
                .child(text(l).font(tk.txs(400.0)).color(tk.muted_fg))
                .child(
                    text(v)
                        .font(if mono {
                            tk.txs(400.0).mono()
                        } else {
                            tk.txs(400.0)
                        })
                        .color(tk.fg)
                        .truncate()
                        .shrink(),
                )
        };
        pdf = pdf.child(
            kit::bordered(tk)
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.25))
                .child(row_(
                    t("sourceFunds:workstation.case"),
                    model::s(&d.case, "id").to_owned(),
                    true,
                ))
                .child(row_(
                    t("sourceFunds:workstation.status"),
                    model::s(&d.case, "status").to_owned(),
                    false,
                ))
                .child(row_(
                    t("sourceFunds:workstation.snapshot"),
                    model::s(&d.case, "snapshot_hash").to_owned(),
                    true,
                )),
        );
    }
    if let Some(f) = done.filter(|d| !d.bundle && d.pdf.is_none()) {
        pdf = pdf.child(
            row()
                .w_full()
                .justify_end()
                .child(super::page::saved_file(app, tk, f, layer).max_w(tk.r(32.))),
        );
    }
    if c.edition.compact() && !c.statement.originals() {
        return out.child(pdf);
    }
    let zip_label = t(if saving {
        "sourceFunds:export.savingCase"
    } else if rendering_zip {
        "sourceFunds:case.buildingBundle"
    } else {
        "sourceFunds:case.exportBundle"
    });
    let zip_btn = button(
        tk,
        "sof-export-bundle",
        if c.edition.compact() {
            Variant::Default
        } else {
            Variant::Outline
        },
        Size::Sm,
        Some(&I::FILE_DOWN),
        &zip_label,
        can,
    );
    let zip_btn = if can {
        zip_btn.on_press(|a: &mut App| super::export(a, true))
    } else {
        zip_btn
    };
    let mut zip = col().w_full().gap(tk.r(0.75));
    let mut actions = row()
        .w_full()
        .justify_end()
        .center_y()
        .gap(tk.r(0.75))
        .flex_wrap();
    if c.edition.compact() {
        actions = actions.child(crate::reports::report::print::sof_action(app, tk));
    }
    zip = zip.child(actions.child(zip_btn));
    if let Some(f) = done.filter(|d| d.bundle) {
        zip = zip.child(super::page::saved_file(app, tk, f, layer));
    }
    if c.edition.compact() {
        return out.child(zip);
    }
    for (name, description, actions) in [
        (
            "sourceFunds:workstation.sourceoffundsPdf",
            "sourceFunds:workstation.savesTheCaseSnapshotFirst",
            pdf,
        ),
        (
            "sourceFunds:workstation.evidenceBundle",
            "sourceFunds:workstation.reportPdfPlusTheOriginal",
            zip,
        ),
    ] {
        out = out.child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .pt(tk.r(1.0))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(text(t(name)).font(tk.tbase(600.0)).color(tk.fg))
                .child(
                    text(t(description))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                )
                .child(actions),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Case, Draft, Stage, preview_args};
    use super::*;
    #[test]
    fn both_views_name_shared_paths_even_without_ids_or_amounts() {
        let visible = t("sourceFunds:review.sharedVisible");
        for confirming in [false, true] {
            for path in [
                serde_json::json!({"shared":true}),
                serde_json::json!({"route":"shared"}),
                serde_json::json!({"route":"parallel","amounts":{}}),
            ] {
                assert!(edition_scope(Edition::PaymentPath, &path, confirming).contains(&visible));
                assert!(!edition_scope(Edition::Overview, &path, confirming).contains(&visible));
            }
            let ordinary = serde_json::json!({"route":"ordinary","shared":false});
            assert!(!edition_scope(Edition::PaymentPath, &ordinary, confirming).contains(&visible));
        }
    }
    #[test]
    fn amount_warning_applies_even_without_a_shared_transaction() {
        let amount = t("sourceFunds:review.amountRisk");
        assert_eq!(id_warning(false), amount);
        assert!(id_warning(true).starts_with(&amount));
        assert!(id_warning(true).contains(&t("sourceFunds:review.pathRisk")));
    }

    #[test]
    fn a_payment_path_can_disclose_ids_that_the_proof_leaves_out() {
        use super::super::held::Disclosure;
        let mut r = serde_json::json!({"target":{"external_id":"dest"},
            "disclosure_preview":{"txids":["dest"]}});
        let omitted = t("sourceFunds:sharing.otherIds");
        let private = |edition, report: &Value| proof_scope(edition, report, Disclosure::Path).1;
        assert!(private(Edition::PaymentPath, &r).contains(&omitted));
        assert!(!private(Edition::Technical, &r).contains(&omitted));
        r["disclosure_preview"]["txids"] = serde_json::json!(["prior", "dest"]);
        assert!(!private(Edition::PaymentPath, &r).contains(&omitted));
        let (shared, _) = proof_scope(
            Edition::PaymentPath,
            &r,
            Disclosure::History {
                dated: true,
                partial: true,
            },
        );
        assert!(shared.contains(&t("sourceFunds:held.partialDisclosure")));
        assert!(shared.contains(&t("sourceFunds:sharing.dated")));
        assert!(!shared.contains("prior"));
    }

    #[test]
    fn references_use_the_projected_role_and_only_the_released_target() {
        let mut r = serde_json::json!({"target":{"external_id":"dest"},
            "disclosure_preview":{"txids":["other","before","after"],
            "payment_path":{"references":[{"txid":"before","role":"before"},{"txid":"after","role":"after"}]}}});
        assert_eq!(reference_role(&r, "dest"), None);
        assert_eq!(reference_role(&r, "other"), None);
        assert_eq!(reference_role(&r, "before"), Some("before"));
        assert_eq!(reference_role(&r, "after"), Some("after"));
        r["disclosure_preview"] = serde_json::json!({"txids":["dest"]});
        assert_eq!(reference_role(&r, "dest"), Some("target"));
        assert_eq!(reference_role(&r, "after"), None);
    }

    #[test]
    fn gap_at_save_uses_one_visible_gross_amount_or_a_generic_notice() {
        let mut r = serde_json::json!({"source_mix": [
            {"asset": "BTC", "source_type":"fiat_purchase","amount_msat":"4500000000"},
            {"asset": "BTC", "source_type":"missing_history","amount_msat":"2497000000"}
        ], "evidence_grades":{"breakdown":[{"grade":"owner_declared_gap","amount_msat":2496000000_u64}]}});
        let generic = t("sourceFunds:journey.gapInPdf");
        assert!(
            gap_message(&r, false)
                .unwrap()
                .replace(',', ".")
                .contains("0.02497000 BTC")
        );
        assert_eq!(gap_message(&r, true).unwrap(), generic);
        r["source_mix"][0]["source_type"] = Value::from("missing_history");
        r["source_mix"][0]["asset"] = Value::from("L-BTC");
        assert_eq!(gap_message(&r, false).unwrap(), generic);
        r["source_mix"] = Value::Null;
        assert_eq!(gap_message(&r, false).unwrap(), generic);
        r["evidence_grades"]["breakdown"][0]["amount_msat"] = Value::from(0);
        assert!(gap_message(&r, false).is_none());
    }

    #[test]
    fn reference_value_is_only_shown_for_a_whole_valued_transaction() {
        let mut r = serde_json::json!({
            "target":{"amount_msat":"2445896000","required_amount_msat":2445896000_u64},
            "overview":{"target_fiat_currency":"EUR","target_fiat_value":733.7688}
        });
        assert_eq!(
            reference_value(&r),
            Some(format!(
                "{} EUR",
                super::super::statement::number("733.77", false)
            ))
        );
        r["target"]["required_amount_msat"] = serde_json::json!(2445895999_u64);
        assert!(reference_value(&r).is_none());
        r["target"]["required_amount_msat"] = r["target"]["amount_msat"].clone();
        r["disclosure_preview"] = serde_json::json!({"statement":{"purchases":[{"eur":"450"}]}});
        assert!(reference_value(&r).is_none());
        r["disclosure_preview"]["statement"]["purchases"][0]["btc_msat"] =
            serde_json::json!(1500000000);
        assert!(reference_value(&r).is_some());
        r["overview"]["target_fiat_value"] = Value::Null;
        assert!(reference_value(&r).is_none());
    }

    #[test]
    fn preview_preserves_msat_and_only_labels_reconciled_fees() {
        let mut allocations = serde_json::json!({
            "gross_source_requirement":[{"asset":"BTC"}], "gross_matches_target":false,
            "route_difference_msat":"125000001",
        });
        assert!(deductions(&allocations, "BTC").is_empty());
        allocations["route_difference_explanation"] = serde_json::json!({
            "kind":"booked_custody","fee_msat":125000000,"disposal_msat":1
        });
        assert!(deductions(&allocations, "L-BTC").is_empty());
        let rows = deductions(&allocations, "BTC");
        assert_eq!(rows.len(), 2);
        let last = Value::String(rows[1].1.clone());
        assert_eq!(
            quantity(&last, "BTC", false).replace(',', "."),
            "-0.00000000001 BTC"
        );
        assert!(!quantity(&last, "BTC", true).contains('1'));
    }

    #[test]
    fn payment_path_is_an_independent_disclosure_choice() {
        let mut c = Case::new(&Draft::default(), "tx");
        c.summary_target_id = true;
        c.change_edition(Edition::PaymentPath);
        assert_eq!(
            preview_args(&c)["report_options"]["diagram_detail"],
            "summary"
        );
        c.path_amounts = true;
        assert_eq!(
            preview_args(&c)["report_options"]["diagram_detail"],
            "detailed"
        );
        c.reveal_overrides.insert("spend".into(), "show".into());
        c.statement.recipe = serde_json::json!({"documents":[{"release":"original"}],"purchases":[{"share":true}],"sale":{"share":true}});
        let path = preview_args(&c);
        assert_eq!(path["reveal_mode"], "labels_only");
        assert_eq!(
            path["report_options"]["omit_sections"],
            serde_json::json!(["identifying_details", "intermediate_details"])
        );
        assert_eq!(path["report_options"]["reveal_overrides"]["spend"], "show");
        c.change_edition(Edition::Technical);
        assert!(c.reveal_overrides.is_empty());
        assert!(preview_args(&c).get("statement").is_none());
        c.change_edition(Edition::PaymentPath);
        assert!(!c.path_amounts);
        assert!(!c.statement.originals());
        assert_eq!(c.statement.recipe["purchases"][0]["share"], false);
        assert_eq!(c.statement.recipe["sale"]["share"], false);
        assert_eq!(
            Case::new(&c.draft(Stage::Disclose), "tx").edition,
            Edition::Overview
        );
    }
    #[test]
    fn summary_uses_the_frozen_split_without_adding_the_combined_grade() {
        let mut r = serde_json::json!({
            "evidence_grades":{"breakdown":[{"grade":"owner_confirmed"}]}
        });
        assert_eq!(summary_breakdown(&r)[0]["grade"], "owner_confirmed");
        r["disclosure_preview"] = serde_json::json!({
            "evidence_summary":{"breakdown":[{"grade":"owner_at_source"}]}
        });
        assert_eq!(summary_breakdown(&r).len(), 1);
        assert_eq!(summary_breakdown(&r)[0]["grade"], "owner_at_source");
    }
    #[test]
    fn a_restored_case_starts_with_an_aggregate_pdf() {
        let draft = Draft {
            target: "tx".into(),
            selected_recipient: "Bank".into(),
            ..Draft::default()
        };
        let mut c = Case::new(&draft, "tx");
        c.reveal_overrides.insert("tx".into(), "show".into());
        let limited = preview_args(&c);
        assert_eq!(limited["reveal_mode"], "labels_only");
        assert_eq!(
            limited["report_options"]["omit_sections"],
            serde_json::json!(["identifying_details"])
        );
        assert_eq!(
            limited["report_options"]["reveal_overrides"],
            serde_json::json!({})
        );
        assert_eq!(limited["report_options"]["mask_recipient"], true);
        assert!(limited.get("recipient").is_none());
        c.summary_target_id = true;
        assert_eq!(preview_args(&c)["reveal_mode"], "minimal");
        c.purpose = "planned_exchange_sale".into();
        assert_eq!(preview_args(&c)["reveal_mode"], "labels_only");
        c.purpose = "existing_transaction".into();
        assert!(!Case::new(&c.draft(Stage::Disclose), "tx").summary_target_id);
        c.change_edition(Edition::Technical);
        assert_eq!(preview_args(&c)["reveal_mode"], "labels_only");
        assert_ne!(preview_args(&c), limited);
        c.reveal_mode = "full".into();
        let restored = Case::new(&c.draft(Stage::Disclose), "tx");
        assert_eq!(restored.edition, Edition::Overview);
        assert_eq!(restored.reveal_mode, "labels_only");
    }
    #[test]
    fn appendix_changes_require_review_without_changing_other_disclosures() {
        let mut c = Case::new(&Draft::default(), "tx");
        c.change_edition(Edition::Technical);

        c.mask_recipient = true;
        c.reveal_mode = "labels_only".into();
        c.amount_precision = "sats".into();
        c.recipient = "recipient".into();
        c.reveal_overrides.insert("tx".into(), "hidden".into());
        let mut expected = preview_args(&c);
        c.reviewed_fingerprint = Some("previous".into());
        toggle_appendix(&mut c, "graph_nodes");
        assert!(c.reviewed_fingerprint.is_none());
        expected["report_options"]["omit_sections"] = serde_json::json!(["flow_levels"]);
        assert_eq!(preview_args(&c), expected);
        toggle_appendix(&mut c, "transaction_details");
        expected["report_options"]["omit_sections"] =
            serde_json::json!(["flow_levels", "transaction_details"]);
        assert_eq!(preview_args(&c), expected);
    }
}
