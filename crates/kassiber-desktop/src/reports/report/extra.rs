//! Capital-gain explanation for `/reports?result=<reference>`.

use rune::{El, TextStyle, col, row, text};
use serde_json::Value;

use super::model;
use crate::app::{App, Load};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{self as w, Size, Variant};
use crate::ui::ic;

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn mono_text(tk: &Tk, v: String, small: bool) -> El {
    let size = if small { tk.r(0.75) } else { tk.r(0.875) };
    text(v)
        .font(
            TextStyle::new(size, 400.0)
                .mono()
                .lh(if small { tk.r(1.0) } else { tk.r(1.25) }),
        )
        .color(tk.fg)
        .wrap_anywhere()
        .w_full()
}

fn para(tk: &Tk, v: String, muted: bool) -> El {
    text(v)
        .font(tk.tsm(400.0))
        .color(if muted { tk.muted_fg } else { tk.fg })
        .wrap()
        .w_full()
}

/// A text link that navigates to `href`.
fn link(tk: &Tk, key: String, label: String, href: String, small: bool) -> El {
    w::button(
        tk,
        key,
        Variant::Link,
        if small { Size::Xs } else { Size::Sm },
        None,
        &label,
        true,
    )
    .role("link")
    .on_press(move |a: &mut App| a.navigate(&href))
}

fn result_link(reference: &Value) -> String {
    format!("/reports?result={}", model::encode(&reference.to_string()))
}

/// `explanationPage`: `screenPanelClassName` around `ExplanationBody`.
pub fn explanation_page(app: &App, tk: &Tk) -> El {
    let ui = &app.reports.report;
    let page = col()
        .key("rep-page")
        .w_full()
        .padding(tk.page_pad())
        .fill(tk.background);
    let Some((raw, load)) = &ui.explain else {
        return page;
    };
    let reference: Value = serde_json::from_str(raw).unwrap_or(Value::Null);
    let body = match load {
        Load::Idle | Load::Loading => para(tk, t("journals:explanation.loading"), false),
        Load::Failed(e) => para(
            tk,
            if e.is_empty() {
                t("journals:explanation.unavailable")
            } else {
                e.clone()
            },
            false,
        )
        .role("alert"),
        Load::Ready(d) => explanation_body(app, tk, d, &reference),
    };
    page.child(body)
}

pub fn explanation_body(app: &App, tk: &Tk, d: &Value, reference: &Value) -> El {
    let calc = &d["calculation"];
    let status = d["status"].as_str().unwrap_or("");
    if status != "available" || !calc.is_object() {
        return para(
            tk,
            t(if status == "engine_detail_mismatch" {
                "journals:explanation.mismatch"
            } else {
                "journals:explanation.unavailable"
            }),
            false,
        )
        .role("alert");
    }
    // A blurred container would still expose each amount to assistive tools.
    if app.prefs.hide_sensitive() {
        return para(tk, crate::ui::hidden_amount(), true);
    }
    let cur = s(&d["currency"]);
    let version = s(&reference["input_version"]);
    let totals = &d["totals"];
    let mut out = col().w_full().gap(tk.r(1.0));
    out = out
        .child(para(
            tk,
            format!(
                "{} · {} · {cur} · {}",
                s(&d["book_label"]),
                s(&calc["method"]),
                tr("journals:explanation.version", &[("version", &version)])
            ),
            true,
        ))
        .child(link(
            tk,
            "rep-explain-link".into(),
            t("journals:explanation.link"),
            result_link(reference),
            false,
        ))
        .child(mono_text(
            tk,
            format!(
                "{} − {} = {} {cur}",
                s(&totals["proceeds_exact"]),
                s(&totals["cost_basis_exact"]),
                s(&totals["gain_loss_exact"])
            ),
            false,
        ));
    let q = d["quarantines"].as_u64().unwrap_or(0);
    if q > 0 {
        out = out.child(
            para(
                tk,
                tr(
                    "journals:explanation.quarantines",
                    &[("count", &q.to_string())],
                ),
                false,
            )
            .role("status"),
        );
    }
    out = out.child(para(tk, t("journals:explanation.poolNote"), true));
    out = calculation(app, tk, out, calc, &cur, reference, "");
    let mut custody = col()
        .w_full()
        .gap(tk.r(0.25))
        .child(
            text(t("journals:explanation.custody"))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .role("heading"),
        )
        .child(para(tk, t("journals:explanation.custodyContext"), true));
    let decisions = d["custody_decisions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if decisions.is_empty() {
        custody = custody.child(para(tk, t("journals:explanation.noCustody"), false));
    }
    for c in decisions {
        custody = custody.child(mono_text(
            tk,
            format!(
                "{} → {} · {} · {} · {}",
                s(&c["source_transaction_id"]),
                s(&c["target_transaction_id"]),
                s(&c["custody_state"]),
                s(&c["basis_state"]),
                s(&c["reason"])
            ),
            true,
        ));
    }
    if d["custody_truncated"].as_bool() == Some(true) {
        custody = custody.child(para(tk, t("journals:explanation.custodyTruncated"), false));
    }
    out.child(custody)
}

#[allow(clippy::too_many_arguments)]
fn calculation(
    app: &App,
    tk: &Tk,
    mut out: El,
    calc: &Value,
    cur: &str,
    reference: &Value,
    prefix: &str,
) -> El {
    for (i, f) in calc["fragments"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let event = &f["event"];
        let mut sec = col()
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .radius(tk.r(0.375))
            .border(1.0, tk.border)
            .border_layout()
            .child(
                text(format!(
                    "{} · {} msat",
                    tr(
                        "journals:explanation.fragment",
                        &[("index", &(i + 1).to_string())]
                    ),
                    s(&f["quantity_msat_exact"])
                ))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .role("heading"),
            )
            .child(mono_text(
                tk,
                format!(
                    "{} − {} = {} {cur}",
                    s(&f["proceeds_exact"]),
                    s(&f["cost_basis_exact"]),
                    s(&f["gain_loss_exact"])
                ),
                false,
            ));
        if !f["unit_basis_override_exact"].is_null() {
            sec = sec.child(para(
                tk,
                format!(
                    "{}: {} {cur}/{}",
                    t("journals:explanation.unitBasis"),
                    s(&f["unit_basis_override_exact"]),
                    s(&event["asset"])
                ),
                false,
            ));
        }
        sec = sec.child(source(
            app,
            tk,
            event,
            &t("journals:explanation.disposal"),
            reference,
            &format!("{prefix}event-{i}"),
        ));
        let lot = &f["lot"];
        if lot.is_object() {
            sec = sec
                .child(para(
                    tk,
                    format!(
                        "{}: {} {cur} / {} msat",
                        t("journals:explanation.acquisitionBasis"),
                        s(&f["acquisition_basis_exact"]),
                        s(&f["acquisition_quantity_msat_exact"])
                    ),
                    false,
                ))
                .child(source(
                    app,
                    tk,
                    lot,
                    &t("journals:explanation.acquisition"),
                    reference,
                    &format!("{prefix}lot-{i}"),
                ));
            let inh = &lot["inherited_basis"];
            if inh.is_object() {
                let mut b = col()
                    .w_full()
                    .pl(tk.r(0.75))
                    .gap(tk.r(0.5))
                    .border_sides([0.0, 0.0, 0.0, 2.0], tk.border)
                    .border_layout()
                    .child(
                        text(t("journals:explanation.inheritedBasis"))
                            .font(tk.tsm(500.0))
                            .color(tk.fg),
                    )
                    .child(para(tk, t("journals:explanation.inheritedContext"), true));
                for r in inh["relations"].as_array().cloned().unwrap_or_default() {
                    b = b.child(mono_text(
                        tk,
                        format!(
                            "{} → {} · {} · {} · {}\n{} {} msat → {} {} msat · {}: {} msat",
                            s(&r["source_transaction_id"]),
                            s(&r["target_transaction_id"]),
                            s(&r["reason"]),
                            s(&r["policy"]),
                            s(&r["basis_state"]),
                            s(&r["source_quantity_msat_exact"]),
                            s(&r["source_asset"]),
                            s(&r["target_quantity_msat_exact"]),
                            s(&r["target_asset"]),
                            t("journals:explanation.fee"),
                            if r["swap_fee_msat_exact"].is_null() {
                                "—".into()
                            } else {
                                s(&r["swap_fee_msat_exact"])
                            }
                        ),
                        true,
                    ));
                }
                let st = inh["status"].as_str().unwrap_or("");
                if st != "available" {
                    let key = match st {
                        "inherited_detail_truncated" => "journals:explanation.inheritedTruncated",
                        "engine_detail_mismatch" => "journals:explanation.mismatch",
                        _ => "journals:explanation.inheritedUnavailable",
                    };
                    b = b.child(para(tk, t(key), false).role("status"));
                }
                for (si, src) in inh["source_calculations"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let mut sc = col().w_full().gap(tk.r(0.5)).child(
                        text(format!(
                            "{} · {} · {}",
                            s(&src["transaction_id"]),
                            s(&src["asset"]),
                            s(&src["calculation"]["method"])
                        ))
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w_full(),
                    );
                    let tt = &src["totals"];
                    if tt.is_object() {
                        sc = sc.child(mono_text(
                            tk,
                            format!(
                                "{} − {} = {} {cur} · {} msat",
                                s(&tt["proceeds_exact"]),
                                s(&tt["cost_basis_exact"]),
                                s(&tt["gain_loss_exact"]),
                                s(&tt["quantity_msat_exact"])
                            ),
                            false,
                        ));
                    }
                    if src["calculation"].is_object() {
                        sc = calculation(
                            app,
                            tk,
                            sc,
                            &src["calculation"],
                            cur,
                            reference,
                            &format!("{prefix}carry-{i}-{si}-"),
                        );
                    }
                    b = b.child(sc);
                }
                sec = sec.child(b);
            }
        }
        out = out.child(sec);
    }
    out
}

/// `SourceEvidence`: a `<details>` with the source's timestamp, spot price, fee and pricing.
fn source(app: &App, tk: &Tk, src: &Value, label: &str, reference: &Value, node: &str) -> El {
    let open = app.reports.report.explain_open.iter().any(|n| n == node);
    let summary_text = format!(
        "{label}: {}",
        if src["transaction_id"].is_null() {
            t("journals:explanation.missingSource")
        } else {
            s(&src["transaction_id"])
        }
    );
    let n = node.to_owned();
    let summary = row()
        .key(format!("rep-explain-{node}"))
        .w_full()
        .gap(tk.r(0.375))
        .items_start()
        .role("button")
        .label(summary_text.clone())
        .expanded(open)
        .focusable(true)
        .on_press(move |a: &mut App| {
            let v = &mut a.reports.report.explain_open;
            if let Some(i) = v.iter().position(|x| *x == n) {
                v.remove(i);
            } else {
                v.push(n.clone());
            }
        })
        // A disclosure row (its summary wraps, which a shared button cannot): the chevron the
        // Files card's folds use.
        .child(
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(0.875),
                tk.muted_fg,
            )
            .mt(tk.r(0.1875)),
        )
        .child(
            text(summary_text)
                .font(tk.tsm(400.0))
                .color(tk.fg)
                .wrap_anywhere()
                .grow(1.0)
                .w(0.0),
        );
    let mut d = col()
        .w_full()
        .padding(tk.r(0.5))
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout()
        .child(summary);
    if open {
        let labels = |k: &str| -> String {
            let key = match k {
                "fiat_currency" => "priceCurrency",
                "fiat_rate_exact" => "sourceRate",
                "fiat_value_exact" => "sourceValue",
                "pricing_source_kind" => "priceKind",
                "pricing_quality" => "priceQuality",
                "fiat_price_source" => "priceSource",
                "pricing_timestamp" => "priceTimestamp",
                "pricing_provider" => "priceProvider",
                "pricing_pair" => "pricePair",
                "pricing_fetched_at" => "priceFetched",
                "pricing_granularity" => "priceGranularity",
                "pricing_method" => "priceMethod",
                _ => return String::new(),
            };
            t(&format!("journals:explanation.{key}"))
        };
        let mut facts: Vec<(String, String)> = vec![
            (t("journals:explanation.timestamp"), s(&src["occurred_at"])),
            (
                t("journals:explanation.spotPrice"),
                s(&src["spot_price_exact"]),
            ),
            (
                t("journals:explanation.fee"),
                format!(
                    "{} · {} msat",
                    if src["fiat_fee_exact"].is_null() {
                        "—".into()
                    } else {
                        s(&src["fiat_fee_exact"])
                    },
                    s(&src["crypto_fee_msat_exact"])
                ),
            ),
        ];
        if let Some(p) = src["pricing"].as_object() {
            for (k, v) in p {
                if !v.is_null() {
                    facts.push((labels(k), s(v)));
                }
            }
        }
        let label_w = facts
            .iter()
            .map(|(l, _)| crate::reports::ledger::common::tw(l, tk.txs(400.0)))
            .fold(0.0, f32::max);
        let mut dl = col().w_full().mt(tk.r(0.5)).gap(tk.r(0.25));
        for (l, v) in facts {
            dl = dl.child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .items_start()
                    .child(
                        text(l)
                            .font(tk.txs(400.0))
                            .color(tk.fg)
                            .w(label_w)
                            .min_w(label_w),
                    )
                    .child(
                        text(v)
                            .font(tk.txs(400.0))
                            .color(tk.fg)
                            .wrap_anywhere()
                            .grow(1.0)
                            .w(0.0),
                    ),
            );
        }
        d = d
            .child(link(
                tk,
                format!("rep-explain-{node}-link"),
                t("journals:explanation.sourceLink"),
                format!("{}#{node}", result_link(reference)),
                true,
            ))
            .child(dl);
    }
    d
}

#[test]
fn concealed_calculation_omits_exact_operands_and_links() {
    let size = (820., 600.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "gain",
        size,
        crate::app::tests::quiet_app,
        |app: &App, _| {
            let data = serde_json::json!({"status":"available", "currency":"EUR",
                "totals":{"proceeds_exact":"135.7531"},
                "calculation":{"fragments":[{"quantity_msat_exact":"2345678123"}]}
            });
            explanation_body(app, &app.tk(), &data, &Value::Null)
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    for privacy in [
        crate::app::Privacy::Normal,
        crate::app::Privacy::HideAmounts,
    ] {
        rt.update(|a, _| a.prefs.privacy = privacy);
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert_eq!(
            rt.find("rep-explain-link").is_some(),
            !rt.state.prefs.hide_sensitive()
        );
        for v in ["135.7531", "2345678123"] {
            assert_eq!(tree.contains(v), !rt.state.prefs.hide_sensitive());
        }
    }
}
