//! The Linked tab (TransactionLinkedTab.tsx): paired movement with Unpair, loan legs with Link,
//! and the journal entries of the row.

use rune::{El, col, el, row, text};
use serde_json::Value;

use super::Open;
use super::draft::{self, f, opt_s, s};
use crate::app::App;
use crate::format;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::ic;

fn amount(v: f64, asset: &str) -> String {
    format!(
        "{:.8} {}",
        (v / 1e8).abs(),
        if asset.is_empty() { "BTC" } else { asset }
    )
}

fn short_loan(id: &str) -> String {
    if id.chars().count() > 12 {
        let head: String = id.chars().take(8).collect();
        let tail: String = id
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{head}...{tail}")
    } else {
        id.to_owned()
    }
}

pub fn role_label(role: &str) -> String {
    t(match role {
        "collateral_release" => "transactions:table.row.collateral.returnedAccounting",
        "loan_principal_received" => {
            "transactions:table.row.collateral.principalReceivedAccounting"
        }
        "loan_interest_paid" => "transactions:table.row.collateral.interestPaid",
        "loan_principal_repaid" => "transactions:table.row.collateral.principalRepaidAccounting",
        _ => "transactions:table.row.collateral.collateralAccounting",
    })
}

pub fn linked(app: &App, tk: &Tk, o: &Open, r: &Value) -> El {
    use super::widgets::{
        ledger_header, ledger_row, ledger_table, ledger_value, outline_badge_2xs,
    };
    let hide = app.prefs.hide_sensitive();
    // Unpair, pairing review and loan links are wired by the Transactions page; the Review page
    // wires pairing review always and Unpair only for a pair that is one of its cases.
    let host = super::host_loans(app);
    let loan = super::tabs::loan_of(app, s(r, "id")).filter(|_| host);
    let review = super::review_host(app).is_some();
    // `space-y-3`.
    let mut body = col().key("txd-linked").w_full().gap(tk.r(0.75));
    match r.get("pair").filter(|p| p.is_object()) {
        Some(p) => {
            let mut action = None;
            if (host || review && crate::review::sheet_can_unpair(app, r))
                && s(p, "kind") != "journal-derived"
            {
                let pid = opt_s(p, "id").unwrap_or_default();
                let busy = if review {
                    crate::review::sheet_unpairing(app)
                } else {
                    o.busy.unpair
                };
                let mut b = crate::ui::button::button_busy(
                    tk,
                    "txd-unpair",
                    super::widgets::Variant::Ghost,
                    super::widgets::Size::Xs,
                    busy,
                    None,
                    &if busy {
                        t("transactions:linked.unpairing")
                    } else {
                        t("transactions:linked.unpair")
                    },
                    !busy,
                );
                if !busy {
                    b = b.on_press(move |a: &mut App| super::actions::unpair(a, &pid));
                }
                action = Some(b);
            }
            // The route card above the graph shows the legs, amounts and fee; here the pair's
            // header (policy, Unpair) and one line naming it, the figures behind the info mark.
            let fee = f(p, "feeSat")
                .filter(|v| *v != 0.0)
                .map(|v| draft::btc_amount((v / 1e8).abs()));
            let (out_w, in_w) = (
                opt_s(p, "outWallet").filter(|_| !hide).unwrap_or_else(|| {
                    t(if hide {
                        "transactions:graph.hidden"
                    } else {
                        "transactions:linked.unknown"
                    })
                }),
                opt_s(p, "inWallet").filter(|_| !hide).unwrap_or_else(|| {
                    t(if hide {
                        "transactions:graph.hidden"
                    } else {
                        "transactions:linked.unknown"
                    })
                }),
            );
            let shown = |v: String| {
                if hide {
                    t("transactions:graph.hidden")
                } else {
                    v
                }
            };
            let mut details = vec![
                format!(
                    "{}: {out_w}, {}",
                    t("transactions:linked.outWallet"),
                    shown(amount(
                        f(p, "outAmountSat").unwrap_or(0.0),
                        s(p, "outAsset")
                    ))
                ),
                format!(
                    "{}: {in_w}, {}",
                    t("transactions:linked.inWallet"),
                    shown(amount(f(p, "inAmountSat").unwrap_or(0.0), s(p, "inAsset")))
                ),
            ];
            if let Some(fee) = fee {
                details.push(format!(
                    "{}: {}",
                    t("transactions:linked.pairFee"),
                    shown(fee)
                ));
            }
            let kind = opt_s(p, "kind").map(|raw| {
                let key = crate::custody::link_model::kind_key(Some(&raw));
                if key == "manual" && raw != "manual" {
                    raw
                } else {
                    t(&format!("review:transfersPage.kind.{key}"))
                }
            });
            let policy = opt_s(p, "policy").map(|raw| {
                let key = format!("transactions:graph.policy.{raw}");
                if crate::i18n::has(&key) { t(&key) } else { raw }
            });
            if let Some(k) = &kind {
                details.push(format!("{}: {k}", t("transactions:linked.pairKind")));
            }
            let route = format!("{out_w} → {in_w}");
            let mut c = ledger_table(tk)
                .key("txd-pair")
                .child(ledger_header(
                    tk,
                    &I::REPEAT_2,
                    &t("transactions:linked.pairedMovement"),
                    None,
                    action,
                ))
                .child(
                    row()
                        .w_full()
                        .px(tk.r(0.75))
                        .py(tk.r(0.5))
                        .gap(tk.r(0.375))
                        .center_y()
                        .child(
                            text(route.clone())
                                .font(tk.tsm(400.0))
                                .color(tk.fg)
                                .truncate()
                                .min_w(0.0)
                                .shrink()
                                .help_when_truncated(route),
                        )
                        .children(kind.map(|k| {
                            text(format!("· {k}"))
                                .font(tk.txs(400.0))
                                .color(tk.muted_fg)
                                .single_line()
                        }))
                        .child(super::widgets::hint_named(
                            tk,
                            t("transactions:linked.pairedMovement"),
                            details.join("\n"),
                            tk.muted_fg,
                        )),
                );
            if let Some(policy) = policy {
                c = c.child(ledger_row(
                    tk,
                    &t("transactions:linked.pairPolicy"),
                    None,
                    text(policy).font(tk.tsm(500.)).color(tk.fg).wrap(),
                    false,
                    true,
                ));
            }
            body = body.child(c);
        }
        // A marked loan has its own linking controls. Pairing would conflict with the mark.
        None if loan.is_some() => {}
        None => {
            // One line: no pair (what a pair is behind the info mark), and the way to link one.
            let id = s(r, "id").to_owned();
            let title = t("transactions:linked.noPairedMovement");
            let mut c = row()
                .key("txd-no-pair")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.5))
                .center_y()
                .flex_wrap()
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .border_dash(4.0, 3.0)
                .child(ic(&I::REPEAT_2, tk.r(0.875), tk.muted_fg))
                .child(text(title.clone()).font(tk.tsm(400.0)).color(tk.muted_fg))
                .child(super::widgets::hint_named(
                    tk,
                    title,
                    t("transactions:linked.noPairedMovementBody"),
                    tk.muted_fg,
                ))
                .child(el().grow(1.0));
            if host || review {
                c = c.child(
                    super::widgets::button(
                        tk,
                        "txd-open-pairing",
                        super::widgets::Variant::Outline,
                        super::widgets::Size::Xs,
                        Some(&I::REPEAT_2),
                        &t("transactions:linked.openPairingReview"),
                        true,
                    )
                    .on_press(move |a: &mut App| {
                        if super::review_host(a).is_some() {
                            return crate::review::open_pairing_review(a);
                        }
                        super::close(a);
                        a.navigate(&format!(
                            "/transfers?link={}",
                            if id.is_empty() { "new" } else { id.as_str() }
                        ));
                    }),
                );
            }
            body = body.child(c);
        }
    }
    // Loan legs (the Transactions page passes `loanMark`).
    if let Some(mark) = loan.filter(|_| !hide) {
        let loan_id = s(&mark, "loan_id").to_owned();
        let all = app.detail.loans.clone().unwrap_or_default();
        let linked: Vec<&Value> = all
            .iter()
            .filter(|m| {
                !loan_id.is_empty()
                    && s(m, "loan_id") == loan_id
                    && s(m, "transaction_id") != s(r, "id")
            })
            .collect();
        let mut c = ledger_table(tk)
            .key("txd-loan")
            .child(
                ledger_header(
                    tk,
                    &I::COINS,
                    &tc("transactions:linked.loanLegs", linked.len() + 1, &[]),
                    None,
                    (!loan_id.is_empty()).then(|| {
                        outline_badge_2xs(
                            tk,
                            &tr(
                                "transactions:linked.loanId",
                                &[("id", &short_loan(&loan_id))],
                            )
                            .to_uppercase(),
                        )
                    }),
                )
                .flex_wrap(),
            )
            .child(ledger_row(
                tk,
                &t("transactions:linked.loanThisLeg"),
                None,
                ledger_value(tk, role_label(s(&mark, "role")), false),
                false,
                false,
            ));
        let leg = |m: &Value| {
            let sub = format!(
                "{}{}",
                opt_s(m, "description").unwrap_or_else(|| short_loan(s(m, "transaction_id"))),
                opt_s(m, "occurred_at")
                    .map(|d| format!(
                        " · {}",
                        format::Day::parse(&d).map_or(d, |day| day.long_ui())
                    ))
                    .unwrap_or_default()
            );
            col()
                .min_w(0.0)
                .grow(1.0)
                .child(
                    text(role_label(s(m, "role")))
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .truncate(),
                )
                .child(
                    text(sub.clone())
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .truncate()
                        .help_when_truncated(sub),
                )
        };
        if linked.is_empty() {
            c = c.child(
                row()
                    .w_full()
                    .px(tk.r(0.75))
                    .py(tk.r(0.5))
                    .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                    .child(
                        text(t("transactions:linked.noLoanLinks"))
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            );
        }
        for m in &linked {
            c = c.child(
                row()
                    .w_full()
                    .px(tk.r(0.75))
                    .py(tk.r(0.5))
                    .gap(tk.r(0.75))
                    .center_y()
                    .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                    .child(leg(m))
                    .child(outline_badge_2xs(tk, &t("transactions:linked.loanLinked"))),
            );
        }
        // BTC collateral uses the reviewed Classify flow. Other assets and
        // principal payments can still link an unassigned leg of the same kind.
        let principal = s(&mark, "role").starts_with("loan_principal_");
        let candidates: Vec<&Value> = all
            .iter()
            .filter(|m| {
                (principal || s(r, "asset") != "BTC")
                    && s(m, "role").starts_with("loan_principal_") == principal
                    && s(m, "asset") == s(&mark, "asset")
                    && s(m, "transaction_id") != s(r, "id")
                    && (loan_id.is_empty() || s(m, "loan_id").is_empty())
            })
            .collect();
        if !candidates.is_empty() {
            // `border-t bg-muted/30 px-3 py-2`, cards `rounded-md border bg-background px-2 py-1.5`.
            let mut cand = col()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.375))
                .fill(tk.muted.alpha(0.3))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .child(
                    text(t("transactions:linked.loanLinkCandidates").to_uppercase())
                        .font(tk.t2xs(600.0).tracking(0.25))
                        .color(tk.muted_fg)
                        .mb(tk.r(0.125)),
                );
            for m in candidates {
                let target = s(m, "transaction_id").to_owned();
                let busy = o.busy.link.as_deref() == Some(target.as_str());
                let label = if busy {
                    t("transactions:linked.loanLinking")
                } else {
                    t("transactions:linked.loanLink")
                };
                let mut b = crate::ui::button::button_busy(
                    tk,
                    format!("txd-loan-link-{target}"),
                    super::widgets::Variant::Outline,
                    super::widgets::Size::Xs,
                    busy,
                    None,
                    &label,
                    o.busy.link.is_none(),
                );
                if o.busy.link.is_none() {
                    let tg = target.clone();
                    b = b.on_press(move |a: &mut App| super::actions::loan_link(a, &tg));
                }
                cand = cand.child(
                    row()
                        .w_full()
                        .px(tk.r(0.5))
                        .py(tk.r(0.375))
                        .gap(tk.r(0.75))
                        .center_y()
                        .radius(tk.r(0.375))
                        .border(1.0, tk.border)
                        .fill(tk.background)
                        .child(leg(m))
                        .child(b),
                );
            }
            c = c.child(cand);
        }
        if s(&mark, "role").starts_with("collateral_") && s(r, "asset") == "BTC" {
            c = c.child(
                row().padding(tk.r(0.5)).child(
                    crate::ui::button::button_trailing(
                        tk,
                        "txd-loan-classify",
                        super::widgets::Variant::Ghost,
                        super::widgets::Size::Sm,
                        None,
                        &t("transactions:collateral.viewLoan"),
                        &I::ARROW_RIGHT,
                        true,
                    )
                    .on_press(|a: &mut App| {
                        if let Some(o) = a.detail.open.as_mut() {
                            o.tab = super::Tab::Classify;
                            o.collateral.expanded = true;
                        }
                    }),
                ),
            );
        }
        body = body.child(c);
    }
    // Journal entries.
    let events: Vec<Value> = o
        .events
        .as_ref()
        .and_then(|e| e["events"].as_array().cloned())
        .unwrap_or_default();
    // None yet: one muted line, not a table with a header and a sentence.
    if events.is_empty() {
        return body.child(
            row()
                .key("txd-journal")
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .gap(tk.r(0.5))
                .center_y()
                .radius(tk.r(0.375))
                .border(1.0, tk.border)
                .child(ic(&I::FILE_TEXT, tk.r(0.875), tk.muted_fg))
                .child(
                    text(t("transactions:linked.noJournalEntries"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink()
                        .min_w(0.0),
                ),
        );
    }
    let mut j = ledger_table(tk).key("txd-journal").child(ledger_header(
        tk,
        &I::FILE_TEXT,
        &t("transactions:linked.journalEntries"),
        None,
        None,
    ));
    let n = events.len();
    for (i, e) in events.iter().enumerate() {
        let label = [
            opt_s(e, "entryType").map(|x| entry_label(&x)),
            opt_s(e, "atCategory").map(|x| category_label(&x)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let v = format!(
            "{:.8} {} · {}",
            f(e, "quantity").unwrap_or(0.0),
            s(e, "asset"),
            f(e, "fiatValueEur")
                .map(|x| format::fiat(x, &super::tax::row_currency(Some(app), r)))
                .unwrap_or_else(|| "—".into())
        );
        j = j.child(ledger_row(
            tk,
            &label,
            opt_s(e, "description"),
            ledger_value(tk, v, hide),
            false,
            i + 1 == n,
        ));
    }
    body.child(j)
}

/// The Austrian category's short name, else its code in title case.
fn category_label(code: &str) -> String {
    let key = match code {
        "income_general" => "incomeGeneral",
        "neu_gain" => "neuGain",
        "neu_loss" => "neuLoss",
        "neu_swap" => "neuSwap",
        "alt_spekulation" => "altSpekulation",
        "alt_taxfree" => "altTaxfree",
        other => return entry_label(other),
    };
    t(&format!("transactions:taxClassification.{key}.short"))
}

/// `ledger.entryType.*`, else title case.
fn entry_label(code: &str) -> String {
    let camel: String = code
        .split('_')
        .enumerate()
        .map(|(i, w)| {
            if i == 0 {
                w.to_owned()
            } else {
                w[..1].to_uppercase() + &w[1..]
            }
        })
        .collect();
    let key = format!("journals:ledger.entryType.{camel}");
    if crate::i18n::has(&key) {
        return t(&key);
    }
    code.split('_')
        .filter(|w| !w.is_empty())
        .map(|w| w[..1].to_uppercase() + &w[1..])
        .collect::<Vec<_>>()
        .join(" ")
}
