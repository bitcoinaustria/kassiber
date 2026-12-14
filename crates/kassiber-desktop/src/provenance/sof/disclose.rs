//! Stage 3, `DiscloseStage` (what you share: reveal mode, summary, the route, references,
//! per-transaction overrides, evidence, exclusions, level details, report options, recipient
//! and the original PDF graphics) and stage 4, `ExportStage` (save the frozen case, export the
//! PDF or the evidence bundle).

use rune::{Color, Cx, El, col, el, row, text};
use serde_json::Value;

use super::Edition;
use super::kit::{self, amber};
use super::model::{self, REVEAL_MODES};
use super::target::{stage_header, toggle_open};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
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
    let mut d = col().w_full().py(tk.r(1.0)).child(kit::summary(
        tk,
        &format!("sof-{key}"),
        open,
        label,
        tk.tsm(500.0),
        tk.fg,
        move |a| toggle_open(a, &k),
    ));
    if open {
        d = d.child(body().pt(tk.r(1.0)));
    }
    if !last {
        d = d
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout();
    }
    d
}

pub fn disclose(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let report = super::report(app).cloned();
    let r = report.clone().unwrap_or(Value::Null);
    let mut formats = row().w_full().flex_wrap().gap(tk.r(0.5));
    for (key, edition) in [
        ("sof-summary-only", Edition::Overview),
        ("sof-path", Edition::PaymentPath),
        ("sof-technical", Edition::Technical),
    ] {
        formats = formats.child(
            crate::ui::chip(tk, key, &t(edition.label()), c.edition == edition)
                .on_press(move |a: &mut App| case(a).change_edition(edition)),
        );
    }
    let choice = kit::bordered(tk)
        .px(tk.r(0.875))
        .py(tk.r(0.75))
        .gap(tk.r(0.5))
        .child(formats)
        .child(
            text(t(match c.edition {
                Edition::Overview => "sourceFunds:review.privateScope",
                Edition::PaymentPath => "sourceFunds:review.pathScope",
                Edition::Technical => "sourceFunds:review.detailScope",
            }))
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .wrap(),
        );
    if c.edition.compact() {
        let mut view = col()
            .w_full()
            .gap(tk.r(1.0))
            .child(
                text(t("sourceFunds:review.title"))
                    .font(tk.tlg(600.0))
                    .color(tk.fg)
                    .role("heading")
                    .level(2),
            )
            .child(choice)
            .child(summary_amounts(app, tk, &r));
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
            if c.path_amounts && super::current(app) {
                let amounts = &preview["payment_path"]["amounts"];
                let caption = if amounts.is_object() {
                    super::statement::path_values(amounts, app.prefs.hide_sensitive())
                } else {
                    t("sourceFunds:review.noPathAmounts")
                };
                view = view.child(text(caption).font(tk.tsm(400.0)).color(tk.muted_fg).wrap());
            }
        }
        if c.edition == Edition::PaymentPath && !model::arr(&r, "path_candidates").is_empty() {
            view = view.child(details(
                app,
                tk,
                "path-options",
                &t("sourceFunds:review.pathOptions"),
                || {
                    let mut options = col().w_full().gap(tk.r(0.5));
                    let nodes = model::arr(&r["graph"], "nodes");
                    for candidate in model::arr(&r, "path_candidates") {
                        let id = model::s(candidate, "transaction_id").to_owned();
                        let Some(node) = nodes.iter().find(|n| model::s(n, "transaction_id") == id)
                        else {
                            continue;
                        };
                        let role = t(match model::s(candidate, "role") {
                            "before" => "sourceFunds:review.pathBefore",
                            "after" => "sourceFunds:review.pathAfter",
                            _ => "sourceFunds:review.pathTransfer",
                        });
                        let label = format!(
                            "{role} · {} · {} · {} {}",
                            model::s(node, "wallet"),
                            model::tx_date(node),
                            super::statement::number(
                                &model::amount_input(&node["amount_msat"]),
                                app.prefs.hide_sensitive()
                            ),
                            model::s(node, "asset")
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
        if super::current(app) {
            if c.summary_target_id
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
            if !model::arr(preview, "txids").is_empty() {
                view = view.child(txid_list(tk, preview));
            }
        }
        return view.child(super::statement::view(app, tk, layer));
    }
    let reveal_opts: Vec<(String, String, bool)> = REVEAL_MODES
        .iter()
        .map(|m| ((*m).to_owned(), reveal_label(m), false))
        .collect();
    let rl = t("sourceFunds:disclosure.revealMode");
    let head = row()
        .w_full()
        .gap(tk.r(1.0))
        .items_end()
        .justify_between()
        .flex_wrap()
        .child(
            text(t("sourceFunds:review.title"))
                .font(tk.tlg(600.0))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(col().w(tk.r(11.0)).child(kit::field(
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
        )));
    let mut out = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.25))
        .child(head)
        .child(choice)
        .child(summary(app, tk, &r));
    if let Some(f) =
        super::trace::flow_preview(app, cx, tk, "disclose", &r["simplified_flow"], false)
    {
        out = out.child(f);
    }
    let preview = &r["disclosure_preview"];
    // Keyed: the flow preview above comes and goes while an option reloads the report, and an
    // unkeyed column would remount here, taking the focused select with it.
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
            let mut b = col()
                .w_full()
                .gap(tk.r(1.0))
                .child(txid_list(tk, preview))
                .child(node_overrides(app, tk, &r));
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
                &r,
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
            .unwrap_or(1000.0)
            - 2.0 * tk.card_pad();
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
    out.child(sections)
}

fn summary_breakdown(r: &Value) -> &[Value] {
    let rows = model::arr(&r["disclosure_preview"]["evidence_summary"], "breakdown");
    if rows.is_empty() {
        model::arr(&r["evidence_grades"], "breakdown")
    } else {
        rows
    }
}

/// Mirror only aggregate figures from the reviewed case. Never reuse
/// transaction or wallet labels as fallbacks in this view.
fn summary_amounts(app: &App, tk: &Tk, r: &Value) -> El {
    let hidden = app.prefs.hide_sensitive();
    let line = |name: String, value: String| {
        row()
            .w_full()
            .gap(tk.r(1.0))
            .justify_between()
            .center_y()
            .child(text(name).font(tk.tsm(400.0)).color(tk.fg).wrap().shrink())
            .child(crate::ui::sensitive(
                value,
                kit::tnum(tk.tsm(500.0).mono()),
                tk.fg,
                hidden,
            ))
    };
    let entry = |name: String, amount: &Value, asset: &str| {
        line(
            name,
            format!(
                "{} {asset}",
                super::statement::number(&model::amount_input(amount), hidden)
            ),
        )
    };
    let target = &r["target"];
    let asset = model::s(target, "asset");
    let mut body = col().w_full().gap(tk.r(0.75));
    if target.is_null() {
        return body;
    }
    body = body.child(entry(
        t(
            if r["disclosure_preview"]["target_is_platform"] == true
                && model::s(target, "direction") == "inbound"
                && r["purpose"]["type"] == "existing_transaction"
            {
                "sourceFunds:review.deposit"
            } else {
                "sourceFunds:journey.roles.target"
            },
        ),
        &target["required_amount_msat"],
        asset,
    ));
    for source in model::arr(r, "source_mix") {
        let key = format!("sourceFunds:sourceType.{}", model::s(source, "source_type"));
        let name = if crate::i18n::has(&key) {
            t(&key)
        } else {
            t("sourceFunds:sourceType.unknown")
        };
        body = body.child(entry(
            name,
            &source["amount_msat"],
            model::s(source, "asset"),
        ));
    }
    let breakdown = summary_breakdown(r);
    for grade in breakdown {
        let key = match model::s(grade, "grade") {
            "owner_declared_gap" => "sourceFunds:journey.roles.owner_declared_gap",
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
                ));
            }
            body
        },
        true,
    ))
}

/// `DisclosureSummary`.
fn summary(app: &App, tk: &Tk, r: &Value) -> El {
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
    let _ = app;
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

/// `DisclosureTxidList`: every disclosed reference; an explorer link opens only on a press.
fn txid_list(tk: &Tk, p: &Value) -> El {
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
    for (i, txid) in txids.iter().enumerate() {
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
pub(super) const COMPLIANCE_OMISSIONS: &[&str] = &["flow_levels", "graph_nodes"];
const LAYOUTS: [(&str, &str, &[&str]); 3] = [
    (
        "executive",
        "summary",
        &[
            "flow_levels",
            "transaction_details",
            "flow_links",
            "graph_nodes",
        ],
    ),
    ("compliance", "summary", COMPLIANCE_OMISSIONS),
    ("forensic", "detailed", &[]),
];

fn layout(c: &super::Case) -> &'static str {
    LAYOUTS
        .into_iter()
        .find(|(_, detail, omit)| {
            c.diagram_detail == *detail
                && c.omit_sections.len() == omit.len()
                && c.omit_sections.iter().all(|s| omit.contains(&s.as_str()))
        })
        .map_or("custom", |(name, _, _)| name)
}

fn apply_layout(c: &mut super::Case, name: &str) {
    if let Some((_, detail, omit)) = LAYOUTS.into_iter().find(|(id, _, _)| *id == name) {
        c.diagram_detail = detail.into();
        c.omit_sections = omit.iter().map(|s| (*s).to_owned()).collect();
    }
}

/// "Adjust report": diagram detail, amount precision, masking, omitted sections, recipient.
fn report_options(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let dl = t("sourceFunds:workstation.diagramDetail");
    let profile = t("sourceFunds:workstation.reportLayout");
    let al = t("sourceFunds:workstation.amounts");
    let mut left = col()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(tk.r(1.0))
        .child(kit::field(
            tk,
            &profile,
            kit::select(
                app,
                tk,
                layer,
                "sof-layout",
                &profile,
                vec![
                    (
                        "executive".into(),
                        t("sourceFunds:workstation.executive"),
                        false,
                    ),
                    (
                        "compliance".into(),
                        t("sourceFunds:workstation.compliance"),
                        false,
                    ),
                    (
                        "forensic".into(),
                        t("sourceFunds:workstation.forensic"),
                        false,
                    ),
                    ("custom".into(), t("sourceFunds:workstation.custom"), true),
                ],
                layout(c),
                "",
                tk.r(2.25),
                |a, v| apply_layout(case(a), v),
            ),
        ))
        .child(
            text(t("sourceFunds:workstation.layoutHint"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(kit::field(
            tk,
            &dl,
            kit::select(
                app,
                tk,
                layer,
                "diagram",
                &dl,
                vec![
                    (
                        "summary".into(),
                        t("sourceFunds:workstation.summary"),
                        false,
                    ),
                    (
                        "detailed".into(),
                        t("sourceFunds:workstation.detailed"),
                        false,
                    ),
                ],
                &c.diagram_detail,
                "",
                tk.r(2.25),
                |a, v| case(a).diagram_detail = v.to_owned(),
            ),
        ))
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
    let mut omit = col()
        .w_full()
        .gap(tk.r(0.375))
        .pt(tk.r(0.75))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(
            text(t("sourceFunds:workstation.omitVerboseSections"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        );
    for (k, l) in [
        ("flow_levels", "case.omitFlow"),
        ("transaction_details", "case.omitTransactions"),
        ("flow_links", "case.omitLinks"),
        ("graph_nodes", "case.omitNodes"),
    ] {
        let on = c.omit_sections.iter().any(|s| s == k);
        omit = omit.child(kit::checkbox(
            tk,
            &format!("sof-omit-{k}"),
            on,
            &t(&format!("sourceFunds:{l}")),
            move |a| {
                let o = &mut case(a).omit_sections;
                if let Some(i) = o.iter().position(|s| s == k) {
                    o.remove(i);
                } else {
                    o.push(k.to_owned());
                }
            },
        ));
    }
    left = left.child(omit);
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
            kit::bordered(tk)
                .px(tk.r(0.75))
                .py(tk.r(0.75))
                .fill(tk.muted.alpha(0.3))
                .child(
                    text(t("sourceFunds:case.optionalRecipient"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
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
    let (vw, vh) = view_box(svg).unwrap_or((900.0, 400.0));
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

fn view_box(svg: &str) -> Option<(f32, f32)> {
    let i = svg.find("viewBox=\"")? + 9;
    let rest = &svg[i..];
    let v: Vec<f32> = rest[..rest.find('"')?]
        .split([' ', ','])
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect();
    (v.len() == 4).then(|| (v[2], v[3]))
}

/// Stage 4: save and hand over.
pub fn export(app: &App, tk: &Tk) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let exportable = super::exportable(app)
        && !sof.preview.fetching()
        && !sof.preview.error()
        && !sof.resolved.error();
    let mut out = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.25))
        .child(stage_header(
            tk,
            &t("sourceFunds:journey.exportTitle"),
            &t(if c.edition.compact() && c.statement.originals() {
                "sourceFunds:proof.originalWarning"
            } else if c.edition == Edition::PaymentPath {
                "sourceFunds:review.pathScope"
            } else if c.edition.compact() {
                "sourceFunds:review.privateScope"
            } else {
                "sourceFunds:journey.exportHint"
            }),
            None,
        ));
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
    let running = c.exporting.as_ref();
    let saving = running.is_some_and(|(_, _, saved)| saved.is_none());
    let rendering_pdf = running.is_some_and(|(b, _, saved)| !*b && saved.is_some());
    let rendering_zip = running.is_some_and(|(b, _, saved)| *b && saved.is_some());
    let done = super::completed(app);
    let pdf_label = t(if saving {
        "sourceFunds:export.savingCase"
    } else if rendering_pdf {
        "sourceFunds:case.rendering"
    } else {
        "sourceFunds:export.saveAndExport"
    });
    let can = exportable && running.is_none();
    let pdf_btn = button(
        tk,
        "sof-export-pdf",
        Variant::Default,
        Size::Sm,
        Some(&I::FILE_DOWN),
        &pdf_label,
        can,
    )
    .w_full();
    let pdf_btn = if can {
        pdf_btn.on_press(|a: &mut App| super::export(a, false))
    } else {
        pdf_btn
    };
    let mut pdf = col().w_full().gap(tk.r(0.75)).child(pdf_btn);
    if let Some(d) = done {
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
        if let Some(f) = &d.pdf {
            pdf = pdf.child(
                text(tr("sourceFunds:case.exported", &[("filename", f)]))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
    }
    if c.edition.compact() && !c.statement.originals() {
        if super::current(app)
            && let Some(report) = super::report(app)
        {
            let preview = &report["disclosure_preview"];
            if !model::arr(preview, "txids").is_empty() {
                pdf = pdf.child(txid_list(tk, preview));
            }
        }
        return out.child(kit::card(
            tk,
            "sof-export-pdf-card",
            None,
            &t("sourceFunds:workstation.sourceoffundsPdf"),
            Some(t(c.edition.label())),
            pdf,
        ));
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
        Variant::Outline,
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
    let mut zip = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            text(t("sourceFunds:workstation.saveAFrozenCaseAnd"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(row().child(zip_btn));
    if let Some(f) = done.and_then(|d| d.bundle.as_ref()) {
        zip = zip.child(
            text(tr("sourceFunds:case.exported", &[("filename", f)]))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    if c.edition.compact() {
        if super::current(app)
            && let Some(report) = super::report(app)
        {
            let preview = &report["disclosure_preview"];
            if !model::arr(preview, "txids").is_empty() {
                zip = zip.child(txid_list(tk, preview));
            }
        }
        return out.child(kit::card(
            tk,
            "sof-export-zip-card",
            None,
            &t("sourceFunds:workstation.evidenceBundle"),
            Some(t(c.edition.label())),
            zip,
        ));
    }
    let cards = vec![
        kit::card(
            tk,
            "sof-export-pdf-card",
            None,
            &t("sourceFunds:workstation.sourceoffundsPdf"),
            Some(t("sourceFunds:workstation.savesTheCaseSnapshotFirst")),
            pdf,
        ),
        kit::card(
            tk,
            "sof-export-zip-card",
            None,
            &t("sourceFunds:workstation.evidenceBundle"),
            Some(t("sourceFunds:workstation.reportPdfPlusTheOriginal")),
            zip,
        ),
    ];
    // `grid gap-4 lg:grid-cols-2`: the two cards share a row height.
    if app.shell.window_w >= 1024.0 || app.shell.window_w == 0.0 {
        let mut r = row().w_full().gap(tk.r(1.0)).items_stretch();
        for c in cards {
            r = r.child(col().grow(1.0).w(0.0).min_w(0.0).child(c.h_full()));
        }
        out.child(r)
    } else {
        out.child(col().w_full().gap(tk.r(1.0)).children(cards))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Case, Draft, preview_args};
    use super::*;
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
        assert_eq!(Case::new(&c.draft(), "tx").edition, Edition::Overview);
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
        assert!(!Case::new(&c.draft(), "tx").summary_target_id);
        c.change_edition(Edition::Technical);
        assert_eq!(preview_args(&c)["reveal_mode"], "labels_only");
        assert_ne!(preview_args(&c), limited);
        c.reveal_mode = "full".into();
        let restored = Case::new(&c.draft(), "tx");
        assert_eq!(restored.edition, Edition::Overview);
        assert_eq!(restored.reveal_mode, "labels_only");
    }
    #[test]
    fn layout_only_changes_the_reviewed_pdf_options() {
        let mut c = Case::new(&Draft::default(), "tx");
        c.change_edition(Edition::Technical);
        assert_eq!(layout(&c), "compliance");
        c.mask_recipient = true;
        c.reveal_mode = "labels_only".into();
        c.amount_precision = "sats".into();
        c.recipient = "recipient".into();
        c.reveal_overrides.insert("tx".into(), "hidden".into());
        let baseline = preview_args(&c);
        for (name, detail, omit) in LAYOUTS {
            apply_layout(&mut c, name);
            let mut expected = baseline.clone();
            expected["report_options"]["diagram_detail"] = serde_json::json!(detail);
            expected["report_options"]["omit_sections"] = serde_json::json!(omit);
            assert_eq!(preview_args(&c), expected);
            assert_eq!(layout(&c), name);
        }
        c.omit_sections.push("transaction_details".into());
        assert_eq!(layout(&c), "custom");
    }
}
