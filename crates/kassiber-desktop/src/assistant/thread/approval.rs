//! Rows and cards the user acts on: the pending-approval row (PendingApprovalRow.tsx) with its
//! plan (PlanConsentBody.tsx, planConsent.ts) or review proposal (ReviewWorkflowCard.tsx,
//! reviewWorkflow.ts), the review receipt, and the evidence and connection request cards
//! (EvidenceRequestCard.tsx, WalletInputRequestCard.tsx).
//!
//! Decline and Approve answer the daemon once (`ai.tool_call.consent`); More offers "Allow for
//! this chat" where the daemon allows it and "Stop the answer". Plan-bound and review approvals
//! run exactly the plan the daemon showed, so without a current one only Decline is live.

use rune::{Color, El, col, row, text};
use serde_json::Value;

use super::action::{fact, observation_date, principal};
use super::{is_open, toggle};
use crate::app::App;
use crate::assistant::model::{Consent, SharedOutput, ToolCall, ToolStatus};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::{Cut, address, ic, oneline};

const WALLET_CONFIRM: &str = "ui.chat_files.wallets.apply";
const LINK_CONFIRM: &str = "ui.chat_files.reference.apply";
const PLAN_BOUND: [&str; 5] = [
    WALLET_CONFIRM,
    LINK_CONFIRM,
    "ui.wallets.import_attachment.apply",
    "ui.wallets.import_document.apply",
    "ui.imports.rollback",
];

fn amber(tk: &Tk) -> Color {
    rune::color::hex(if tk.dark { "#fbbf24" } else { "#b45309" }).unwrap_or(tk.warn.text)
}

fn obj(v: &Value) -> bool {
    v.is_object()
}

fn count_ok(v: &Value) -> bool {
    v.as_u64().is_some()
}

fn effects_ok(v: &Value) -> bool {
    obj(v)
        && count_ok(&v["entries_count"])
        && count_ok(&v["quarantine_count"])
        && v["report_ready"].is_boolean()
        && v["quarantines"].is_array()
}

const OPERATION_TYPES: [&str; 15] = [
    "shared_residual_classification",
    "undo_shared_residual",
    "price_override",
    "exclude",
    "custody_component",
    "unpair",
    "pair",
    "dismiss_pair",
    "undismiss_pair",
    "custody_gap",
    "kind_override",
    "accept_coarse_prices",
    "classify_pair_residual",
    "channel_close",
    "p2p_trade",
];

/// `reviewArtifact`: a well-formed plan, or `None`.
pub fn review_artifact(v: &Value) -> Option<&Value> {
    let ops = v["operations"].as_array()?;
    let digest_ok = v["digest"].as_str().is_some_and(|d| {
        d.len() == 64
            && d.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    });
    (v["schema_version"].as_u64() == Some(1)
        && v["workspace_id"].is_string()
        && v["profile_id"].is_string()
        && count_ok(&v["base_input_version"])
        && digest_ok
        && !ops.is_empty()
        && ops.len() <= 50
        && ops
            .iter()
            .all(|o| o.is_object() && OPERATION_TYPES.contains(&o["type"].as_str().unwrap_or("")))
        && effects_ok(&v["before"])
        && effects_ok(&v["after"]))
    .then_some(v)
}

/// `reviewReceipt`: a verified receipt, or `None`.
pub fn review_receipt(v: &Value) -> Option<&Value> {
    (v["schema_version"].as_u64() == Some(1)
        && v["status"].as_str() == Some("verified")
        && v["id"].is_string()
        && v["artifact_digest"].is_string()
        && v["created_at"].is_string()
        && count_ok(&v["result_input_version"])
        && v["operations"].is_array()
        && effects_ok(&v["verification"])
        && (v.get("before").is_none() || effects_ok(&v["before"])))
    .then_some(v)
}

/// `reviewToolResult`: a plan or receipt a finished review call returned.
pub fn review_result(c: &ToolCall) -> Option<(bool, &Value)> {
    if c.status != ToolStatus::Done {
        return None;
    }
    let r = c.result.as_ref()?;
    match r["kind"].as_str()? {
        "ui.review.plan" => review_artifact(&r["data"]).map(|a| (true, a)),
        "ui.review.apply" | "ui.review.receipt" => review_receipt(&r["data"]).map(|a| (false, a)),
        _ => None,
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `formatCustodyMsat`: exact msat as `1.23456789 BTC`.
pub fn custody_msat(v: &Value, asset: &str) -> String {
    let raw = text_of(v);
    let Ok(msat) = raw.parse::<i128>() else {
        return format!("— {asset}");
    };
    let sign = if msat < 0 { "−" } else { "" };
    let abs = msat.unsigned_abs();
    let whole = abs / 100_000_000_000;
    let frac = format!("{:011}", abs % 100_000_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{sign}{whole} {asset}")
    } else {
        format!("{sign}{whole}.{frac} {asset}")
    }
}

/// A fact's value on one line: a long wallet name cuts at its end, an id or file name in its
/// middle, and shows whole on hover.
fn value_text(tk: &Tk, s: impl Into<String>) -> El {
    let s = s.into();
    let cut = Cut::of(&s);
    oneline::revealed(s, cut)
        .font(tk.tsm(500.0).features("'tnum' 1"))
        .color(tk.fg)
}

fn h4(tk: &Tk, s: String) -> El {
    text(s).font(tk.txs(500.0)).color(tk.muted_fg)
}

/// An amber notice box (`rounded-md border border-amber-500/30 bg-amber-500/5 p-3 text-sm`).
fn amber_box(tk: &Tk) -> El {
    col()
        .w_full()
        .gap(tk.r(0.25))
        .radius(tk.r(0.375))
        .border(1.0, tk.warn.border.alpha(0.3))
        .border_layout()
        .fill(tk.warn.bg.alpha(0.05))
        .padding(tk.r(0.75))
}

/// The field labels are local. File and type names are untrusted text.
fn mapped_columns(tk: &Tk, plan: &Value) -> Option<El> {
    let columns = plan["column_map"].as_object().filter(|o| !o.is_empty())?;
    let mut group = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.375))
        .child(h4(tk, t("assistant:consent.plan.columns")));
    let entry = |role: &str, value: &str| {
        fact(
            tk,
            role,
            text(value.to_owned())
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap_anywhere(),
        )
    };
    for (role, column) in columns {
        if role == "type_map" {
            for (original, kind) in column.as_object().into_iter().flatten() {
                if let Some(kind) = kind.as_str() {
                    group = group.child(entry(original, kind));
                }
            }
        } else if let Some(label) = column.as_str() {
            let key = format!("assistant:consent.plan.roles.{role}");
            let field = if crate::i18n::has(&key) {
                t(&key)
            } else {
                role.replace('_', " ")
            };
            group = group.child(entry(&field, label));
        }
    }
    if let Some(unused) = plan["unused_column_numbers"]
        .as_array()
        .filter(|v| !v.is_empty())
    {
        let positions = unused
            .iter()
            .filter_map(Value::as_u64)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        group = group
            .child(amber_box(tk).child(entry(&t("assistant:consent.plan.unused"), &positions)));
    }
    Some(group)
}

fn blockers(tk: &Tk, list: &Value) -> Option<El> {
    let items = list.as_array().filter(|a| !a.is_empty())?;
    let mut b = amber_box(tk).role("alert").child(
        text(t("assistant:consent.plan.blockers"))
            .font(tk.txs(500.0))
            .color(tk.fg),
    );
    for item in items {
        let code = item["code"].as_str().unwrap_or("");
        let key = format!("assistant:consent.plan.blocker.{code}");
        let label = if crate::i18n::has(&key) {
            t(&key)
        } else {
            item["message"]
                .as_str()
                .filter(|m| !m.is_empty())
                .unwrap_or(code)
                .to_owned()
        };
        let mut li = col()
            .w_full()
            .child(text(label).font(tk.tsm(400.0)).color(tk.fg).wrap());
        if item["remediation"]["desktop_only"].as_bool() == Some(true) {
            li = li.child(
                text(t("assistant:consent.plan.desktopOnly"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            );
        }
        b = b.child(li);
    }
    Some(b)
}

/// `PlanConsentBody`: the import or rollback plan the daemon recomputed when it asked.
pub fn plan_body(app: &App, tk: &Tk, name: &str, preview: &Value) -> El {
    let status = preview["status"].as_str().unwrap_or("unavailable");
    if !matches!(status, "ready" | "blocked") {
        let mut b = amber_box(tk).role("alert").child(
            text(t(if status == "stale" {
                "assistant:consent.plan.stale"
            } else {
                "assistant:consent.plan.unavailable"
            }))
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap(),
        );
        if let Some(code) = preview["code"].as_str().filter(|c| !c.is_empty()) {
            b = b.child(
                text(code.to_owned())
                    .font(tk.txs(400.0).mono())
                    .color(tk.fg)
                    .mt(tk.r(0.5)),
            );
        }
        return b;
    }
    let plan = &preview["plan"];
    let num = |v: &Value| v.as_u64().unwrap_or(0).to_string();
    let hide = app.prefs.hide_sensitive();
    let mut c = col().w_full().gap(tk.r(1.0));
    let mut dl = col().w_full().gap(tk.r(0.5));
    if name == WALLET_CONFIRM || name == LINK_CONFIRM {
        let detail = |label: &str, raw: String| {
            let value = if hide {
                "••••".to_string()
            } else {
                raw
            };
            fact(
                tk,
                t(label),
                text(value).font(tk.tsm(500.0)).color(tk.fg).wrap_anywhere(),
            )
        };
        if name == LINK_CONFIRM {
            return dl
                .child(detail(
                    "assistant:consent.workbook.host",
                    text_of(&plan["host"]),
                ))
                .child(detail(
                    "assistant:consent.workbook.source",
                    format!("{} · {}", text_of(&plan["sheet"]), text_of(&plan["cell"])),
                ))
                .child(detail(
                    "assistant:consent.workbook.payment",
                    format!(
                        "{} · {} · {} · {}",
                        text_of(&plan["wallet"]),
                        text_of(&plan["date"]),
                        custody_msat(&plan["amount"], &text_of(&plan["asset"])),
                        text_of(&plan["transaction"])
                    ),
                ))
                .child(detail(
                    "assistant:consent.workbook.txid",
                    text_of(&plan["txid"]),
                ));
        }
        for w in plan["wallets"].as_array().into_iter().flatten() {
            let at = &w["found_at"];
            dl = dl
                .child(detail(
                    "assistant:consent.workbook.wallet",
                    format!(
                        "{} · {} · {}",
                        text_of(&w["key"]),
                        text_of(&w["label"]),
                        text_of(&w["network"])
                    ),
                ))
                .child(detail(
                    "assistant:consent.workbook.source",
                    format!("{} · {}", text_of(&at["sheet"]), text_of(&at["cell"])),
                ))
                .child(detail(
                    "assistant:consent.workbook.scripts",
                    w["script_types"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(text_of)
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
            let account = &w["resolved_account"];
            if account.is_object() {
                dl = dl.child(detail(
                    "assistant:consent.workbook.account",
                    format!(
                        "{} · {}",
                        text_of(&account["code"]),
                        text_of(&account["label"])
                    ),
                ));
            }
            for origin in w["origins"].as_array().into_iter().flatten() {
                dl = dl.child(detail(
                    "assistant:consent.workbook.fingerprint",
                    text_of(&origin["fingerprint"]),
                ));
            }
            for address in w["first_receive_addresses"]
                .as_array()
                .into_iter()
                .flatten()
            {
                dl = dl.child(detail(
                    "assistant:consent.workbook.address",
                    address::grouped(&text_of(&address["address"])),
                ));
            }
            for issue in ["blockers", "warnings"] {
                for warning in w[issue].as_array().into_iter().flatten() {
                    let code = warning["code"].as_str().unwrap_or_default();
                    let key = format!("assistant:consent.workbook.checks.{code}");
                    let message = if crate::i18n::has(&key) {
                        tr(&key, &[("wallet", &text_of(&warning["wallet"]))])
                    } else {
                        text_of(&warning["message"])
                    };
                    dl = dl.child(detail("assistant:consent.workbook.check", message));
                }
            }
        }
        return dl;
    }
    if name == "ui.imports.rollback" {
        dl = dl.child(fact(
            tk,
            t("assistant:consent.plan.rowsToDelete"),
            value_text(tk, num(&plan["transactions_to_delete"])),
        ));
        if let Some(at) = plan["batch"]["imported_at"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            dl = dl.child(fact(
                tk,
                t("assistant:consent.plan.importedAt"),
                value_text(tk, at),
            ));
        }
        if let Some(f) = plan["batch"]["source_format"]
            .as_str()
            .filter(|s| !s.is_empty())
        {
            dl = dl.child(fact(
                tk,
                t("assistant:consent.plan.sourceFormat"),
                value_text(tk, f),
            ));
        }
        c = c
            .child(dl)
            .children(crate::wallets::detail::rollback_warnings(plan, tk));
        let removed: Vec<(String, u64)> = plan["also_removed"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_u64().filter(|n| *n > 0).map(|n| (k.clone(), n)))
            .collect();
        if !removed.is_empty() {
            let mut s = col()
                .w_full()
                .gap(tk.r(0.25))
                .child(h4(tk, t("assistant:consent.plan.alsoRemoved")));
            for (table, n) in removed {
                s = s.child(
                    text(format!("{table}: {n}"))
                        .font(tk.txs(400.0).mono())
                        .color(tk.fg),
                );
            }
            c = c.child(s);
        }
    } else {
        let target = &plan["target"];
        let label = target["label"].as_str().unwrap_or("");
        let into = tr(
            if target["action"].as_str() == Some("create") {
                "assistant:consent.plan.newWallet"
            } else {
                "assistant:consent.plan.existingWallet"
            },
            &[("label", label)],
        );
        dl = dl.child(fact(
            tk,
            t("assistant:consent.plan.target"),
            value_text(tk, into),
        ));
        if !hide
            && let Some(file) = plan["attachment"]["filename"]
                .as_str()
                .filter(|s| !s.is_empty())
        {
            dl = dl.child(fact(
                tk,
                t("assistant:consent.plan.file"),
                value_text(tk, file),
            ));
        }
        for (field, label) in [
            ("sheet", "assistant:consent.plan.sheet"),
            ("columns_row", "assistant:consent.plan.columnsRow"),
            ("last_row", "assistant:consent.plan.lastRow"),
        ] {
            if let Some(position) = plan["table"][field].as_u64() {
                dl = dl.child(fact(tk, t(label), value_text(tk, position.to_string())));
            }
        }
        dl = dl.child(fact(
            tk,
            t("assistant:consent.plan.rowsToImport"),
            value_text(tk, num(&plan["rows"]["to_import"])),
        ));
        dl = dl.child(fact(
            tk,
            t("assistant:consent.plan.rowsPresent"),
            value_text(tk, num(&plan["rows"]["already_present"])),
        ));
        if plan["rows"]["would_update_existing"].as_u64().unwrap_or(0) > 0 {
            dl = dl.child(fact(
                tk,
                t("assistant:consent.plan.rowsUpdated"),
                value_text(tk, num(&plan["rows"]["would_update_existing"])),
            ));
        }
        let range = &plan["date_range"];
        let dates = if range.is_object() {
            format!(
                "{} → {}",
                range["first"].as_str().unwrap_or("—"),
                range["last"].as_str().unwrap_or("—")
            )
        } else {
            t("assistant:consent.plan.withheld")
        };
        dl = dl.child(fact(
            tk,
            t("assistant:consent.plan.dateRange"),
            value_text(tk, dates),
        ));
        if let Some(included) = plan["amount_includes_fee"].as_bool() {
            dl = dl.child(fact(
                tk,
                t("connections:add.feeConvention.label"),
                value_text(
                    tk,
                    t(if included {
                        "connections:add.feeConvention.included"
                    } else {
                        "connections:add.feeConvention.onTop"
                    }),
                ),
            ));
        }
        for (k, label) in [
            (
                "existing_rows_in_date_range",
                "assistant:consent.plan.overlapRange",
            ),
            (
                "external_ids_in_other_wallets",
                "assistant:consent.plan.overlapOther",
            ),
        ] {
            if plan["overlap"][k].as_u64().unwrap_or(0) > 0 {
                dl = dl.child(fact(tk, t(label), value_text(tk, num(&plan["overlap"][k]))));
            }
        }
        c = c.child(dl);
        if let Some(totals) = plan["totals"].as_array().filter(|a| !a.is_empty()) {
            let mut s = col()
                .w_full()
                .gap(tk.r(0.25))
                .child(h4(tk, t("assistant:consent.plan.totals")));
            for total in totals {
                let asset = total["asset"].as_str().unwrap_or("");
                let dir = total["direction"].as_str().unwrap_or("");
                let dkey = format!("assistant:consent.plan.direction.{dir}");
                let mut line = row().flex_wrap().child(
                    text(format!(
                        "{} · {}",
                        if crate::i18n::has(&dkey) {
                            t(&dkey)
                        } else {
                            dir.to_owned()
                        },
                        tc(
                            "assistant:consent.plan.rowCount",
                            total["rows"].as_u64().unwrap_or(0) as usize,
                            &[]
                        )
                    ))
                    .font(tk.txs(400.0).mono())
                    .color(tk.fg),
                );
                if total["amount_msat"].is_i64() || total["amount_msat"].is_u64() {
                    line = line
                        .child(text(" · ").font(tk.txs(400.0).mono()).color(tk.fg))
                        .child(crate::ui::sensitive(
                            custody_msat(&total["amount_msat"], asset),
                            tk.txs(400.0).mono(),
                            tk.fg,
                            hide,
                        ));
                }
                if total["fee_msat"].as_i64().unwrap_or(0) != 0 {
                    line = line
                        .child(
                            text(format!(" · {} ", t("assistant:consent.plan.fee")))
                                .font(tk.txs(400.0).mono())
                                .color(tk.fg),
                        )
                        .child(crate::ui::sensitive(
                            custody_msat(&total["fee_msat"], asset),
                            tk.txs(400.0).mono(),
                            tk.fg,
                            hide,
                        ));
                }
                s = s.child(line);
            }
            c = c.child(s);
        }
        if !hide && let Some(mapping) = mapped_columns(tk, plan) {
            c = c.child(mapping);
        }
        if let Some(warnings) = plan["warnings"].as_array().filter(|a| !a.is_empty()) {
            let mut s = col()
                .w_full()
                .gap(tk.r(0.25))
                .child(h4(tk, t("assistant:consent.plan.warnings")));
            for w in warnings.iter().filter_map(Value::as_str) {
                let key = format!("assistant:consent.plan.warning.{w}");
                s = s.child(
                    row()
                        .w_full()
                        .gap(tk.r(0.375))
                        .pl(tk.r(0.25))
                        .child(text("•").font(tk.txs(400.0)).color(tk.fg))
                        .child(
                            text(if crate::i18n::has(&key) {
                                t(&key)
                            } else {
                                w.to_owned()
                            })
                            .font(tk.txs(400.0))
                            .color(tk.fg)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                        ),
                );
            }
            c = c.child(s);
        }
    }
    if let Some(b) = blockers(tk, &plan["blockers"]) {
        c = c.child(b);
    }
    c
}

/// `ReviewEffectsView`: quarantine and readiness, before → after.
fn effects_view(tk: &Tk, before: Option<&Value>, after: &Value) -> El {
    let ready = |v: &Value| {
        t(if v["report_ready"].as_bool() == Some(true) {
            "assistant:review.effects.ready"
        } else {
            "assistant:review.effects.blocked"
        })
    };
    let rows = [
        (
            t("assistant:review.effects.quarantine"),
            before.map(|b| text_of(&b["quarantine_count"])),
            text_of(&after["quarantine_count"]),
        ),
        (
            t("assistant:review.effects.readiness"),
            before.map(ready),
            ready(after),
        ),
    ];
    let mut dl = col().w_full().gap(tk.r(0.5));
    for (label, b, a) in rows {
        let mut v = row().gap(tk.r(0.5)).center_y();
        if let Some(b) = b {
            v = v.child(value_text(tk, b)).child(
                ic(&I::ARROW_RIGHT, tk.r(0.875), tk.muted_fg)
                    .label(t("assistant:review.effects.becomes")),
            );
        }
        dl = dl.child(fact(tk, label, v.child(value_text(tk, a))));
    }
    col()
        .w_full()
        .gap(tk.r(0.5))
        .role("group")
        .label(t("assistant:review.computed"))
        .child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(ic(&I::CIRCLE_CHECK, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(h4(tk, t("assistant:review.computed"))),
        )
        .child(dl)
}

/// The plan's `after.attested_fees` entry for operation `index`: the exact network fee the
/// owner attests there, as the daemon computed it for this preview.
fn attested_fee(artifact: &Value, index: usize) -> Option<Value> {
    artifact["after"]["attested_fees"]
        .as_array()?
        .iter()
        .find(|e| e["operation"].as_u64() == Some(index as u64))
        .cloned()
}

fn shared_answer<'a>(artifact: &'a Value, op: &Value, id: &Value) -> Option<&'a Value> {
    let side = if op["type"] == "undo_shared_residual" {
        "before"
    } else {
        "after"
    };
    artifact[side]["shared_transactions"]
        .as_array()?
        .iter()
        .find(|row| row["txid"] == *id)?
        .get("answer")
}

fn shared_split(answer: &Value) -> Option<String> {
    use crate::custody::model::{exact, msat_sats};
    let fee = exact(&answer["network_fee_msat"])?;
    let other = match answer["classification"].as_str()? {
        "external_loss" => exact(&answer["residual_msat"])?,
        "service_fee" | "external_payment" => exact(&answer["payment_msat"])?,
        "network_fee" => 0,
        _ => return None,
    };
    Some(tr(
        "sourceFunds:origin.feeSplit",
        &[("fee", &msat_sats(fee)), ("other", &msat_sats(other))],
    ))
}

/// What a booked payment sets: the trade, the money and the coins.
fn p2p_lines(trade: &Value) -> [String; 2] {
    let payment = &trade["payment"];
    let paid: f64 = text_of(&payment["amount"]).parse().unwrap_or(f64::NAN);
    let side = t(if paid < 0.0 {
        "assistant:review.op.p2pBuy"
    } else {
        "assistant:review.op.p2pSell"
    });
    let asset = text_of(&trade["asset"]);
    let mut coins = custody_msat(&trade["principal_msat"], &asset);
    if text_of(&trade["fee_msat"]) != "0" {
        let fee = custody_msat(&trade["fee_msat"], &asset);
        coins = format!(
            "{coins} · {}",
            tr("assistant:review.op.p2pFee", &[("fee", &fee)])
        );
    }
    [
        format!(
            "{side} · {} · {}",
            crate::format::fiat(paid.abs(), &text_of(&payment["currency"])),
            crate::format::short_date(payment["booking_date"].as_str())
        ),
        coins,
    ]
}

/// Why this trade may be another one.
fn p2p_doubts(trade: &Value) -> Vec<String> {
    let n = |key: &str| trade[key].as_u64().unwrap_or(0) as usize;
    let mut doubts = Vec::new();
    if n("rivals") > 0 {
        doubts.push(tc("assistant:review.op.p2pRivals", n("rivals"), &[]));
    }
    if n("candidates") > 1 {
        doubts.push(tc(
            "assistant:review.op.p2pCandidates",
            n("candidates"),
            &[],
        ));
    }
    if doubts.is_empty() && trade["alone"] == true && trade["replaces"].is_null() {
        doubts.push(t("assistant:review.op.p2pListed"));
    }
    doubts
}

/// The price the owner typed that this trade replaces.
fn p2p_replaced(trade: &Value) -> Option<String> {
    let old = trade["replaces"].as_object()?;
    let currency = text_of(&old["currency"]);
    let price = match old["value"].as_str() {
        Some(total) => format!("{total} {currency}"),
        None => format!("{} {currency}/BTC", text_of(&old["rate"])),
    };
    Some(tr("assistant:review.op.p2pReplaces", &[("price", &price)]))
}

fn operation_view(
    tk: &Tk,
    op: &Value,
    artifact: &Value,
    attested: Option<&Value>,
    hide: bool,
) -> El {
    let ty = op["type"].as_str().unwrap_or("custody_component");
    let key = format!("assistant:review.op.{ty}");
    let title = if OPERATION_TYPES.contains(&ty) {
        t(&key)
    } else {
        t("assistant:review.op.custody_component")
    };
    let request = &op["request"];
    let mono = |s: String| {
        text(s)
            .font(tk.txs(400.0).mono())
            .color(tk.fg)
            .wrap_anywhere()
    };
    let mut li = col()
        .w_full()
        .gap(tk.r(0.25))
        .py(tk.r(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(text(title).font(tk.tsm(500.0)).color(tk.fg));
    if op["transaction_id"].is_string() {
        li = li.child(mono(text_of(&op["transaction_id"])));
    }
    if op["out_transaction_id"].is_string() {
        li = li.child(mono(format!(
            "{} → {}",
            text_of(&op["out_transaction_id"]),
            text_of(&op["in_transaction_id"])
        )));
    }
    if op["gap_id"].is_string() {
        li = li.child(mono(text_of(&op["gap_id"])));
    }
    let detail: Vec<String> = match ty {
        "shared_residual_classification" | "undo_shared_residual" => {
            let mut parts = Vec::new();
            if let Some(c) = op["classification"].as_str() {
                parts.push(t(&format!("sourceFunds:origin.choices.{c}")));
                if c == "external_loss" {
                    li = li.child(
                        text(t("sourceFunds:origin.lossWarning"))
                            .font(tk.tsm(500.0))
                            .color(tk.warn.text)
                            .wrap(),
                    );
                }
            }
            if let Some(ids) = op["txids"].as_array() {
                parts.push(tc("assistant:review.op.transactions", ids.len(), &[]));
                for id in ids {
                    li = li.child(mono(text_of(id)));
                    if let Some(answer) = shared_answer(artifact, op, id)
                        && let Some(split) = shared_split(answer)
                    {
                        li = li.child(crate::ui::sensitive(split, tk.txs(400.0), tk.fg, hide));
                    } else if !op["amount_msat"].is_null() {
                        li = li.child(crate::ui::sensitive(
                            custody_msat(&op["amount_msat"], "BTC"),
                            tk.txs(400.0).mono(),
                            tk.fg,
                            hide,
                        ));
                    }
                }
            }
            parts
        }
        "custody_gap" => {
            let action = match op["action"].as_str() {
                Some("create" | "revise") => t("sourceFunds:origin.bridge"),
                Some("reopen") => t("sourceFunds:origin.undo"),
                Some("classify_residual") => t("custodyGaps:residual.title"),
                _ => text_of(&op["action"]),
            };
            let class = text_of(&op["classification"]);
            let key = format!("custodyGaps:residual.options.{class}.label");
            vec![
                action,
                if crate::i18n::has(&key) {
                    t(&key)
                } else {
                    class
                },
            ]
        }
        "kind_override" => vec![
            op["kind"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| t("assistant:review.op.kindCleared")),
        ],
        "accept_coarse_prices" => vec![match op["transaction_ids"].as_array() {
            Some(ids) => tc("assistant:review.op.transactions", ids.len(), &[]),
            None => t("assistant:review.op.allCoarse"),
        }],
        "classify_pair_residual" => vec![],
        "channel_close" => vec![],
        "p2p_trade" => {
            for line in p2p_lines(&op["trade"]) {
                li = li.child(crate::ui::sensitive(line, tk.txs(400.0), tk.fg, hide).wrap());
            }
            let replaced = p2p_replaced(&op["trade"]);
            for line in p2p_doubts(&op["trade"]).into_iter().chain(replaced) {
                li = li.child(crate::ui::sensitive(line, tk.tsm(500.0), tk.warn.text, hide).wrap());
            }
            vec![]
        }
        _ => vec![
            text_of(&op["pair_kind"]),
            text_of(&op["policy"]),
            op["expires_in_days"]
                .as_u64()
                .map(|n| tc("assistant:review.op.expiresDays", n as usize, &[]))
                .unwrap_or_default(),
        ],
    };
    let detail: Vec<String> = detail.into_iter().filter(|s| !s.is_empty()).collect();
    if !detail.is_empty() {
        li = li.child(
            text(detail.join(" · "))
                .font(tk.txs(400.0))
                .color(tk.fg)
                .wrap(),
        );
    }
    if op["pair_id"].is_string() {
        li = li.child(mono(text_of(&op["pair_id"])));
    }
    // The close fee the owner stated, hidden like every amount when amounts are.
    if !op["close_fee_msat"].is_null() {
        let asset = attested.and_then(|e| e["asset"].as_str()).unwrap_or("BTC");
        li = li.child(
            row()
                .flex_wrap()
                .child(
                    text(format!("{}: ", t("assistant:review.op.closeFee")))
                        .font(tk.txs(400.0))
                        .color(tk.fg),
                )
                .child(crate::ui::sensitive(
                    custody_msat(&op["close_fee_msat"], asset),
                    tk.txs(400.0).mono(),
                    tk.fg,
                    hide,
                )),
        );
    }
    // The exact network fee the owner attests, only where the plan books one.
    if let Some(fee) = attested.filter(|e| !e["network_fee_msat"].is_null()) {
        let amount = custody_msat(
            &fee["network_fee_msat"],
            fee["asset"].as_str().unwrap_or("BTC"),
        );
        li = li.child(
            row()
                .flex_wrap()
                .child(
                    text(format!("{}: ", t("assistant:review.op.residualNetworkFee")))
                        .font(tk.txs(400.0))
                        .color(tk.fg),
                )
                .child(crate::ui::sensitive(
                    amount,
                    tk.txs(400.0).mono(),
                    tk.fg,
                    hide,
                )),
        );
    }
    for (field, label) in [
        ("fiat_rate", "assistant:review.op.rate"),
        ("fiat_value", "assistant:review.op.value"),
    ] {
        if op.get(field).is_some() {
            li = li.child(
                row()
                    .flex_wrap()
                    .child(
                        text(format!("{}: ", t(label)))
                            .font(tk.txs(400.0))
                            .color(tk.fg),
                    )
                    .child(crate::ui::sensitive(
                        text_of(&op[field]),
                        tk.txs(400.0).mono(),
                        tk.fg,
                        hide,
                    )),
            );
        }
    }
    let reason = op["reason"]
        .as_str()
        .or_else(|| request["reason"].as_str())
        .unwrap_or("");
    if !reason.is_empty() {
        li = li.child(
            text(format!(
                "{}: {reason}",
                t("assistant:review.proposedInterpretation")
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap(),
        );
    }
    li
}

/// A `<details>`: a summary that toggles its content.
fn details(app: &App, tk: &Tk, key: String, summary: String, body: impl FnOnce() -> El) -> El {
    let open = is_open(app, &key, false);
    let k = key.clone();
    let mut c = col().key(key.clone()).w_full().child(
        row().py(tk.r(0.125)).child(
            disclosure(tk, format!("{key}-summary"), &summary, open)
                .on_press(move |a: &mut App| toggle(a, &k, false)),
        ),
    );
    if open {
        c = c.child(body());
    }
    c
}

/// A disclosure summary: a `Link` whose chevron points down while `open`.
pub(super) fn disclosure(tk: &Tk, key: String, label: &str, open: bool) -> El {
    button::button(
        tk,
        key,
        Variant::Link,
        Size::Xs,
        Some(if open {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        }),
        label,
        true,
    )
    .expanded(open)
}

fn raw_json(app: &App, tk: &Tk, key: String, v: &Value) -> El {
    // The raw call names every amount it books (fees included): hidden like any amount.
    let hide = app.prefs.hide_sensitive();
    details(app, tk, key, t("assistant:review.rawJson"), || {
        let body = serde_json::to_string_pretty(v).unwrap_or_default();
        super::nested_scroll(col().w_full().max_h(tk.r(16.0)))
            .radius(tk.r(0.375))
            .fill(tk.muted)
            .padding(tk.r(0.75))
            .child(
                crate::ui::sensitive(body, tk.txs(400.0).mono(), tk.muted_fg, hide).wrap_anywhere(),
            )
    })
}

fn remaining(app: &App, tk: &Tk, key: String, effects: &Value) -> Option<El> {
    let count = effects["quarantine_count"].as_u64().unwrap_or(0) as usize;
    if count == 0 {
        return None;
    }
    let listed = effects["quarantines"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let body = move || {
        let mut ul = col().w_full().gap(tk.r(0.25));
        for q in listed.iter().take(100) {
            ul = ul.child(
                text(format!(
                    "{} · {}",
                    text_of(&q["transaction_id"]),
                    text_of(&q["reason"])
                ))
                .font(tk.txs(400.0))
                .color(tk.fg)
                .wrap(),
            );
        }
        if count > listed.len() {
            ul = ul.child(
                text(tc("assistant:review.notListed", count - listed.len(), &[]))
                    .font(tk.txs(400.0))
                    .color(tk.fg)
                    .mt(tk.r(0.5)),
            );
        }
        ul
    };
    Some(
        amber_box(tk)
            .label(t("assistant:review.openQuestions"))
            .child(
                row()
                    .gap(tk.r(0.375))
                    .center_y()
                    .child(ic(&I::CIRCLE_HELP, tk.r(0.875), tk.fg).a11y_hidden())
                    .child(
                        text(tc("assistant:review.remaining", count, &[]))
                            .font(tk.txs(500.0))
                            .color(tk.fg),
                    ),
            )
            .child(details(
                app,
                tk,
                key,
                t("assistant:review.openQuestions"),
                body,
            )),
    )
}

/// `ReviewTaxDeltaView`: the per-year tax change the server computed for the plan.
fn tax_delta(app: &App, tk: &Tk, artifact: &Value) -> Option<El> {
    let tax = if artifact["after"].is_object() {
        &artifact["after"]["tax"]
    } else {
        &artifact["verification"]["tax"]
    };
    let years = artifact["delta"]["years"].as_array()?;
    let cur = tax["fiat_currency"].as_str()?;
    tax["years"].as_array()?;
    let hide = app.prefs.hide_sensitive();
    let money = |v: f64| {
        if hide {
            crate::theme::MASK.to_owned()
        } else {
            format!(
                "{}{}",
                if v > 0.0 { "+" } else { "" },
                crate::format::fiat(v, cur)
            )
        }
    };
    let mut s = col()
        .w_full()
        .gap(tk.r(0.375))
        .label(t("assistant:review.tax.title"))
        .child(h4(tk, t("assistant:review.tax.title")));
    if years.is_empty() {
        return Some(
            s.child(
                text(t("assistant:review.tax.unchanged"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    for y in years {
        let num = |v: &Value| {
            v.as_str()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| v.as_f64())
                .unwrap_or(0.0)
        };
        let mut parts = vec![
            format!(
                "{} {}",
                t("assistant:review.tax.realized"),
                money(num(&y["realized_gain_loss"]))
            ),
            format!(
                "{} {}",
                t("assistant:review.tax.income"),
                money(num(&y["income"]))
            ),
        ];
        if tax["jurisdiction"].as_str() == Some("AT") {
            parts.push(match y["estimated_tax_eur_cents"].as_f64() {
                Some(c) => format!(
                    "{} {}",
                    t("assistant:review.tax.indicative"),
                    money(c / 100.0)
                ),
                None => t("assistant:review.tax.withheld"),
            });
        }
        s = s.child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.75))
                .child(
                    text(text_of(&y["year"]))
                        .font(tk.txs(500.0).features("'tnum' 1"))
                        .color(tk.fg),
                )
                .child(
                    text(parts.join(" · "))
                        .font(tk.txs(400.0).features("'tnum' 1"))
                        .color(tk.fg)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                ),
        );
    }
    Some(s)
}

/// `ReviewProposalView`: revision, effects + tax change beside the corrections, remaining issues,
/// fingerprint and the raw plan.
pub fn proposal_view(app: &App, tk: &Tk, key: &str, a: &Value, wide: bool) -> El {
    let hide = app.prefs.hide_sensitive();
    let ops = a["operations"].as_array().cloned().unwrap_or_default();
    let mut left =
        col()
            .w_full()
            .gap(tk.r(1.0))
            .child(effects_view(tk, Some(&a["before"]), &a["after"]));
    if let Some(d) = tax_delta(app, tk, a) {
        left = left.child(d);
    }
    let mut list = col()
        .w_full()
        .label(tc("assistant:review.operations", ops.len(), &[]))
        .child(h4(tk, tc("assistant:review.operations", ops.len(), &[])));
    for (i, op) in ops.iter().enumerate().take(6) {
        list = list.child(operation_view(tk, op, a, attested_fee(a, i).as_ref(), hide));
    }
    if ops.len() > 6 {
        let rest: Vec<(Value, Option<Value>)> = ops[6..]
            .iter()
            .enumerate()
            .map(|(i, op)| (op.clone(), attested_fee(a, i + 6)))
            .collect();
        list = list.child(details(
            app,
            tk,
            format!("{key}-more"),
            tc("assistant:review.more", ops.len() - 6, &[]),
            move || {
                let mut c = col().w_full();
                for (op, fee) in &rest {
                    c = c.child(operation_view(tk, op, a, fee.as_ref(), hide));
                }
                c
            },
        ));
    }
    let grid = if wide {
        row()
            .w_full()
            .gap(tk.r(1.25))
            .child(left.grow(1.0).w(0.0).min_w(0.0))
            .child(list.grow(1.0).w(0.0).min_w(0.0))
    } else {
        col().w_full().gap(tk.r(1.25)).child(left).child(list)
    };
    let mut c = col()
        .w_full()
        .gap(tk.r(1.0))
        .child(
            text(tr(
                "assistant:review.proposal.revision",
                &[("revision", &text_of(&a["base_input_version"]))],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
        )
        .child(grid);
    if let Some(r) = remaining(app, tk, format!("{key}-remaining"), &a["after"]) {
        c = c.child(r);
    }
    c.child(
        text(format!(
            "{}: {}",
            t("assistant:review.fingerprint"),
            text_of(&a["digest"])
        ))
        .font(tk.t2xs(400.0).mono())
        .color(tk.muted_fg)
        .wrap_anywhere(),
    )
    .child(raw_json(app, tk, format!("{key}-raw"), a))
}

/// `kb-surface-inset my-3 space-y-3 p-4` (a primary/40 border on a proposal).
fn inset_card(tk: &Tk, key: String, primary: bool) -> El {
    col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .my(tk.r(0.75))
        .gap(tk.r(0.75))
        .padding(tk.r(1.0))
        .radius(tk.r(0.5))
        .fill(tk.card)
        .border(
            1.0,
            if primary {
                tk.primary.alpha(0.4)
            } else {
                tk.border.alpha(tk.border.a * 0.7)
            },
        )
        .border_layout()
}

/// `ReviewProposalCard`.
pub fn proposal_card(app: &App, tk: &Tk, a: &Value, applied: bool, wide: bool) -> El {
    let key = format!(
        "asst-review-plan-{}",
        text_of(&a["digest"]).chars().take(12).collect::<String>()
    );
    inset_card(tk, key.clone(), true)
        .role("region")
        .label(t("assistant:review.proposal.title"))
        .child(
            row()
                .gap(tk.r(0.5))
                .center_y()
                .child(
                    text(t("assistant:review.proposal.title"))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .role("heading"),
                )
                .child(
                    text(t(if applied {
                        "assistant:review.status.applied"
                    } else {
                        "assistant:review.status.proposed"
                    }))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
                ),
        )
        .child(proposal_view(app, tk, &key, a, wide))
}

/// `ReviewReceiptCard`.
pub fn receipt_card(app: &App, tk: &Tk, r: &Value) -> El {
    let key = format!("asst-review-receipt-{}", text_of(&r["id"]));
    let mut c = inset_card(tk, key.clone(), false)
        .role("region")
        .label(t("assistant:review.receipt.title"))
        .child(
            text(t("assistant:review.receipt.title"))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .role("heading"),
        )
        .child(
            text(tc(
                "assistant:review.receipt.verified",
                r["operations"].as_array().map_or(0, Vec::len),
                &[],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap(),
        )
        .child(
            text(format!(
                "{} · {}",
                text_of(&r["created_at"]),
                text_of(&r["id"])
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap(),
        )
        .child(effects_view(
            tk,
            r.get("before").filter(|b| b.is_object()),
            &r["verification"],
        ));
    if let Some(d) = tax_delta(app, tk, r) {
        c = c.child(d);
    }
    if let Some(rem) = remaining(app, tk, format!("{key}-remaining"), &r["verification"]) {
        c = c.child(rem);
    }
    c.child(
        button::button(
            tk,
            format!("{key}-open"),
            Variant::Ghost,
            Size::Xs,
            Some(&I::ARROW_UP_RIGHT),
            &t("assistant:review.receipt.openQuarantine"),
            true,
        )
        .on_press(|a: &mut App| a.navigate("/review")),
    )
    .child(raw_json(app, tk, format!("{key}-raw"), r))
}

// A retiring button may still receive a press after a new turn has started.
// Call IDs alone cannot distinguish the two requests.
fn pending_action<F: Fn(&mut App, &str)>(
    app: &App,
    r: &Consent,
    action: F,
) -> impl Fn(&mut App) + use<F> {
    let request = app.assistant.turn.as_ref().map(|t| t.request_id.clone());
    let id = r.call_id.clone();
    move |app: &mut App| {
        if app.assistant.turn.as_ref().map(|t| &t.request_id) == request.as_ref()
            && !app.assistant.turn.as_ref().is_some_and(|t| t.stopping)
            && app
                .assistant
                .pending_consents
                .iter()
                .any(|c| c.call_id == id)
        {
            app.assistant.thread.consent_menu = None;
            action(app, &id);
        }
    }
}

fn consent_action(app: &App, r: &Consent, decision: &'static str) -> impl Fn(&mut App) + use<> {
    pending_action(app, r, move |app, id| {
        crate::assistant::chat::send_consent(app, id, decision)
    })
}

/// The row's More menu (`side="top" align="start" min-w-44`).
fn more_menu(app: &App, tk: &Tk, r: &Consent, can_session: bool, layer: &mut Vec<El>) {
    let key = format!("asst-approval-{}", r.call_id);
    let mut p = crate::ui::popup::Popup::menu(format!("{key}-more"), |s: &mut App| {
        s.assistant.thread.consent_menu = None
    })
    .list_key(format!("{key}-menu"));
    if can_session {
        let l = t("assistant:consent.allowChat");
        p.item(
            crate::shell::menu_row(tk, format!("{key}-session"), None, &l, None)
                .on_press(consent_action(app, r, "allow_session")),
            format!("{key}-session"),
            l,
            true,
            false,
        );
    }
    let l = t("assistant:consent.stopAnswer");
    let stop = crate::assistant::page::destructive_item(tk, &format!("{key}-stop"), &l).on_press(
        pending_action(app, r, |app, _| crate::assistant::chat::abort(app)),
    );
    p.item(stop, format!("{key}-stop"), l, true, false);
    p.mount(
        tk,
        layer,
        col()
            .min_w(tk.r(11.0))
            .padding(tk.r(0.25))
            .label(t("assistant:consent.moreOptions")),
        |l| crate::shell::glass(tk, l),
        rune_kit::Placement::TopStart,
        4.0,
    );
}

pub(in crate::assistant) fn book_question(app: &App) -> String {
    let provider = app
        .assistant
        .turn
        .as_ref()
        .map(|turn| turn.provider.as_str())
        .map(|name| {
            crate::assistant::picker::providers(app)
                .iter()
                .find(|p| p.name == name)
                .map_or_else(|| name.to_owned(), |p| p.label())
        })
        .unwrap_or_else(|| t("assistant:bookScope.provider"));
    tr("assistant:bookScope.ask", &[("provider", &provider)])
}

fn book_permission_live(app: &App) -> bool {
    app.prefs.ai_features
        && app.assistant.streaming
        && app
            .assistant
            .turn
            .as_ref()
            .is_none_or(|turn| !turn.stopping)
        && app.assistant.book.is_some()
        && app.assistant.book == crate::assistant::chat::book_now(app)
}

fn book_permission(app: &App, tk: &Tk, r: &Consent) -> El {
    let key = format!("asst-approval-{}", r.call_id);
    let live = book_permission_live(app);
    let mut card = col()
        .key(key.clone())
        .w_full()
        .gap(tk.r(0.5))
        .padding(tk.r(0.75))
        .radius(tk.r(0.625))
        .border(1.0, tk.border)
        .fill(tk.card)
        .child(
            text(book_question(app))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap_anywhere(),
        );
    if let Some(snapshot) = app
        .read("ui.profiles.snapshot")
        .filter(|_| live && !app.prefs.hide_sensitive())
        && let Some(ws) = snapshot["workspaces"].as_array().and_then(|list| {
            list.iter()
                .find(|w| w["id"] == snapshot["activeWorkspaceId"])
        })
    {
        let names = ws["profiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["name"].as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        if !names.is_empty() {
            card = card.child(
                text(names)
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
    }
    let mut actions = row().w_full().flex_wrap().gap(tk.r(0.5));
    for (suffix, label, choice, variant) in [
        ("approve", "include", "allow_once", Variant::Default),
        ("decline", "stay", "deny", Variant::Outline),
    ] {
        let id = r.call_id.clone();
        let mut b = button::button(
            tk,
            format!("{key}-{suffix}"),
            variant,
            Size::Sm,
            None,
            &t(&format!("assistant:bookScope.{label}")),
            live,
        );
        if live {
            let request = app.assistant.turn.as_ref().map(|t| t.request_id.clone());
            b = b.on_press(move |a: &mut App| {
                if book_permission_live(a)
                    && a.assistant.turn.as_ref().map(|t| &t.request_id) == request.as_ref()
                    && a.assistant.pending_consents.iter().any(|c| {
                        c.call_id == id && crate::assistant::stream::book_set_read(&c.name)
                    })
                {
                    crate::assistant::chat::send_consent(a, &id, choice);
                }
            });
        }
        actions = actions.child(b);
    }
    card.child(actions)
}

#[derive(Clone, Copy, PartialEq)]
enum RowKind {
    Page,
    Ranked,
    Extreme,
}

// A short preview must account for every field. Keep fields specific to
// one layout out of the others, even if they are valid in another result.
fn preview_row(row: &Value, kind: RowKind) -> bool {
    use RowKind::*;
    super::action::valid_observation(row)
        && (kind != Ranked
            || row["tied"].is_boolean()
                && matches!(row["rank"].as_str(), Some("largest" | "smallest")))
        && row.as_object().is_some_and(|obj| {
            obj.iter().all(|(key, value)| match key.as_str() {
                "id" | "principal" | "asset" | "occurredAt" | "direction" => true,
                "kind" => value.is_string(),
                "timeUnknown" => value.is_boolean(),
                "account" => kind == Page && value.is_string(),
                "feeMsat" | "principalMsat" => kind == Page && value.is_i64(),
                "excluded" => kind == Page && value.is_boolean(),
                "fiatCurrency" => {
                    kind == Page
                        && (value.is_null()
                            || value.as_str().is_some_and(|c| {
                                c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())
                            }))
                }
                "fiatValue" | "rate" => {
                    kind == Page
                        && (value.is_null() || value.is_number() && row["fiatCurrency"].is_string())
                }
                "pricingQuality" | "pricingSourceKind" | "pricingTimestamp" => {
                    kind == Page && (value.is_null() || value.is_string())
                }
                "rank" | "tied" => kind == Ranked,
                _ => false,
            })
        })
}

fn shared_observation<'a>(output: &'a SharedOutput<'_>) -> Option<&'a Value> {
    if !matches!(
        output.source,
        "ui.transactions.extremes" | "ui.transactions.list" | "ui.transactions.search"
    ) {
        return None;
    }
    let value = &output.value;
    if value["ok"] != true {
        return None;
    }
    if let Some(rows) = value.get("tied_choices") {
        let rows = rows.as_array()?;
        if value.as_object()?.len() != 3
            || !value["more_tied"].is_boolean()
            || !(2..=3).contains(&rows.len())
            || !rows
                .iter()
                .all(|row| row["tied"] == true && preview_row(row, RowKind::Ranked))
        {
            return None;
        }
    } else if value.get("total").is_some() && output.source == "ui.transactions.extremes" {
        let total = value["total"].as_u64()?;
        let mut keys = 2;
        let mut shown = 0;
        for side in ["largest", "smallest"] {
            if let Some(rows) = value.get(side) {
                let rows = rows.as_array()?;
                if rows.is_empty()
                    || rows.len() as u64 > total
                    || !value[format!("{side}Tied")].is_boolean()
                    || !rows.iter().all(|row| preview_row(row, RowKind::Extreme))
                {
                    return None;
                }
                keys += 2;
                shown += rows.len();
            }
        }
        if !(1..=4).contains(&shown) || value.as_object()?.len() != keys {
            return None;
        }
    } else if value.as_object()?.len() != 2 || !preview_row(&value["observation"], RowKind::Ranked)
    {
        return None;
    }
    Some(value)
}

/// Present every field of a known summary, leaving the exact payload one
/// click away. Additional fields or unknown units use the full preview.
fn valid_totals(value: &Value) -> Option<&[Value]> {
    let precision = value.get("precision");
    let groups = value["groups"].as_array()?;
    if value["ok"] != true
        || value.as_object()?.len() != 5 + usize::from(precision.is_some())
        || precision.is_some_and(|v| v != "Exact decimal amounts. Copy each requested principal with all digits, including in tables. Do not round BTC.")
        || value["includes_excluded"] != true
        || value["individual_legs"] != true
        || groups.is_empty()
        || groups.len() > 500
    {
        return None;
    }
    let mut total = 0u64;
    for group in groups {
        let count = group["count"].as_u64()?;
        total = total.checked_add(count)?;
        if count == 0
            || !matches!(group["direction"].as_str(), Some("inbound" | "outbound"))
            || group["asset"].as_str()?.is_empty()
            || group
                .get("excluded")
                .is_some_and(|n| !n.as_u64().is_some_and(|x| x <= count))
            || ["wallet", "month", "year"]
                .iter()
                .any(|k| group.get(k).is_some_and(|v| !v.is_string()))
            || !group.as_object()?.keys().all(|k| {
                matches!(
                    k.as_str(),
                    "count"
                        | "asset"
                        | "direction"
                        | "principal"
                        | "fee"
                        | "walletDelta"
                        | "wallet"
                        | "month"
                        | "year"
                        | "excluded"
                        | "single_entry_amount_withheld"
                )
            })
        {
            return None;
        }
        let amounts = ["principal", "fee", "walletDelta"];
        if group.get("single_entry_amount_withheld").is_some() {
            if group["single_entry_amount_withheld"] != true
                || count != 1
                || amounts.iter().any(|k| group.get(k).is_some())
            {
                return None;
            }
        } else {
            for k in amounts {
                let raw = group[k].as_str()?;
                let n = if k == "walletDelta" {
                    raw.strip_prefix('-').unwrap_or(raw)
                } else {
                    raw
                };
                if n != "0" && !super::action::btc_decimal(n) {
                    return None;
                }
            }
        }
    }
    (value["total"].as_u64()? == total).then_some(groups)
}

fn totals_body(tk: &Tk, groups: &[Value]) -> El {
    use super::action::value_text;
    let mut body = col().w_full().min_w(0.0).gap(tk.r(0.375));
    for group in groups {
        let direction = if group["direction"] == "inbound" {
            "incoming"
        } else {
            "outgoing"
        };
        let mut title = ["wallet", "year", "month"]
            .iter()
            .filter_map(|k| group[k].as_str())
            .collect::<Vec<_>>()
            .join(" · ");
        if !title.is_empty() {
            title.push_str(" · ");
        }
        title.push_str(&tc(
            &format!("assistant:consent.totals.{direction}"),
            group["count"].as_u64().unwrap_or(0) as usize,
            &[],
        ));
        let asset = group["asset"].as_str().unwrap_or_default();
        if group["single_entry_amount_withheld"] == true {
            body = body.child(fact(
                tk,
                title,
                value_text(
                    tk,
                    format!("{asset} · {}", t("assistant:consent.totals.withheld")),
                ),
            ));
            continue;
        }
        let amount = |k: &str| {
            format!(
                "{} {asset}",
                crate::format::decimal_input(group[k].as_str().unwrap_or_default())
            )
        };
        body = body.child(fact(tk, title, principal(tk, group)));
        let mut detail = tr(
            "assistant:consent.totals.feesAndChange",
            &[("fee", &amount("fee")), ("change", &amount("walletDelta"))],
        );
        if let Some(n) = group["excluded"].as_u64().filter(|n| *n > 0) {
            detail.push_str(" · ");
            detail.push_str(&tr(
                "assistant:consent.totals.excluded",
                &[("n", &n.to_string())],
            ));
        }
        body = body.child(
            text(detail)
                .font(tk.txs(400.0).features("'tnum' 1"))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    body
}

fn totals_scope(tk: &Tk) -> El {
    text(t("assistant:consent.totals.scope"))
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .wrap()
}

/// A summary may replace the raw payload only for recognized fields.
/// Keep every date and amount visible, even when the query returned more
/// entries than the user requested. IDs and exact fees remain inspectable.
fn observation_page(value: &Value) -> Option<&[Value]> {
    let rows = value["observations"].as_array()?;
    if !(1..=500).contains(&rows.len())
        || value["ok"] != true
        || value["total"].as_u64()? < rows.len() as u64
        || !value.as_object()?.keys().all(|k| {
            matches!(
                k.as_str(),
                "ok" | "total" | "observations" | "hasMore" | "nextCursor" | "firstTied"
            )
        })
        || value.get("nextCursor").is_some_and(|v| {
            !v.is_null() && !(value["hasMore"] == true && v.as_str().is_some_and(page_reference))
        })
        || ["hasMore", "firstTied"]
            .iter()
            .any(|k| value.get(k).is_some_and(|v| !v.is_boolean()))
        || !rows.iter().all(|r| preview_row(r, RowKind::Page))
    {
        return None;
    }
    Some(rows.as_slice())
}

fn observation_rows(tk: &Tk, rows: &[Value]) -> El {
    let mut body = col().w_full().gap(tk.r(0.375));
    for r in rows {
        let mut labels = Vec::new();
        if let Some(wallet) = r["account"].as_str() {
            labels.push(wallet.to_owned());
        }
        labels.push(observation_date(r));
        labels.push(t(if r["direction"] == "inbound" {
            "assistant:facts.inbound"
        } else {
            "assistant:facts.outbound"
        }));
        if r["excluded"] == true {
            labels.push(t("assistant:action.edit.field.excluded"));
        }
        let mut amount = principal(tk, r);
        if let (Value::Number(n), Some(currency)) = (&r["fiatValue"], r["fiatCurrency"].as_str()) {
            amount = col().items_end().child(amount).child(
                text(format!(
                    "{} {currency}",
                    crate::format::decimal_input(&n.to_string())
                ))
                .font(tk.txs(400.0).features("'tnum' 1"))
                .color(tk.muted_fg)
                .wrap_anywhere(),
            );
        }
        body = body.child(fact(tk, labels.join(" · "), amount));
    }
    body
}

// Only the daemon's temporary page handles may be summarized as pagination.
fn page_reference(cursor: &str) -> bool {
    cursor
        .strip_prefix("page-")
        .and_then(|s| s.split_once('-'))
        .is_some_and(|(key, n)| {
            key.len() == 8
                && key.bytes().all(|b| b.is_ascii_hexdigit())
                && n.parse::<u64>().is_ok_and(|n| n > 0)
        })
}

// Keep the decision visible and bound the number of row widgets built per frame.
const INLINE_ROWS: usize = 4;
const PREVIEW_SIZE: usize = 50;
// Search terms belong to local review, not the exact provider payload.
// Quote them as data, keeping newlines and control characters visible.
fn search_fact(tk: &Tk, search: &Value, position: Option<usize>) -> Option<El> {
    let query = search["query"].as_str()?;
    let mut label = t(&format!(
        "assistant:action.edit.{}",
        super::action::match_label(search)
    ));
    if let Some(position) = position {
        let result = tr(
            "assistant:composer.resultNumber",
            &[("n", &position.to_string())],
        );
        label = format!("{result} · {label}");
    }
    Some(fact(
        tk,
        label,
        super::action::value_text(tk, format!("{query:?}")),
    ))
}

struct SharePreview<'a> {
    // One segment per result, preserving the daemon's order and repeated rows.
    segments: Vec<(&'a [Value], bool)>,
    rows: usize,
    totals: usize,
    includes_prices: bool,
}

impl<'a> SharePreview<'a> {
    fn parse(output: &'a SharedOutput<'_>) -> Option<Self> {
        let items = match output.source {
            "ui.transactions.batch" => output.batch()?,
            "ui.transactions.list" | "ui.transactions.search" => {
                std::slice::from_ref(&output.value)
            }
            _ => return None,
        };
        let mut preview = Self {
            segments: Vec::new(),
            rows: 0,
            totals: 0,
            includes_prices: false,
        };
        for item in items {
            if let Some(rows) = observation_page(item) {
                preview.rows += rows.len();
                preview.includes_prices |= rows.iter().any(|row| row.get("fiatValue").is_some());
                preview.segments.push((rows, false));
            } else {
                // A single unknown field anywhere requires the complete payload.
                let groups = valid_totals(item)?;
                preview.totals += groups.len();
                preview.segments.push((groups, true));
            }
        }
        Some(preview)
    }

    fn len(&self) -> usize {
        self.rows + self.totals
    }

    // The span describes the entire set being sent. A missing time or
    // summary group makes a date range incomplete, so omit it.
    fn date_span(&self) -> Option<String> {
        use crate::format::{Day, is_unknown_time};
        if self.totals != 0 {
            return None;
        }
        let mut dates = self
            .segments
            .iter()
            .flat_map(|(rows, _)| rows.iter())
            .map(|r| {
                let at = r["occurredAt"].as_str()?;
                if r["timeUnknown"] == true || is_unknown_time(at) {
                    return None;
                }
                Day::parse(at)
            });
        let first = dates.next()??;
        let (min, max) = dates.try_fold((first, first), |(min, max), day| {
            let day = day?;
            Some((min.min(day), max.max(day)))
        })?;
        Some(if min == max {
            min.long_ui()
        } else {
            format!("{} – {}", min.long_ui(), max.long_ui())
        })
    }

    fn view(&self, app: &App, tk: &Tk, key: &str, searches: &[Value]) -> El {
        let mut body = col().w_full().min_w(0.0).gap(tk.r(0.375));
        let last = (self.len() - 1) / PREVIEW_SIZE;
        let page = app
            .assistant
            .thread
            .choices
            .get(key)
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or_default()
            .min(last);
        let start = page * PREVIEW_SIZE;
        let end = (start + PREVIEW_SIZE).min(self.len());
        if self.len() > INLINE_ROWS
            && let Some(span) = self.date_span()
        {
            body = body.child(text(span).font(tk.tsm(500.0)).color(tk.fg).wrap());
        }
        if last > 0 {
            let arrow = |back: bool| {
                let (id, icon, label, enabled, next) = if back {
                    (
                        "prev",
                        &I::CHEVRON_LEFT,
                        "assistant:composer.previousRows",
                        page > 0,
                        page.saturating_sub(1),
                    )
                } else {
                    (
                        "next",
                        &I::CHEVRON_RIGHT,
                        "assistant:composer.nextRows",
                        page < last,
                        page + 1,
                    )
                };
                let k = key.to_owned();
                let button = button::icon_button(
                    tk,
                    format!("{key}-{id}"),
                    Variant::Ghost,
                    tk.r(1.75),
                    icon,
                    tk.r(0.875),
                    t(label),
                );
                if enabled {
                    button.on_press(move |a: &mut App| {
                        a.assistant
                            .thread
                            .choices
                            .insert(k.clone(), next.to_string());
                    })
                } else {
                    button.disabled(true).focusable(false).opacity(0.5)
                }
            };
            let range = tr(
                "assistant:composer.previewRange",
                &[
                    ("first", &crate::format::count(start + 1)),
                    ("last", &crate::format::count(end)),
                    ("total", &crate::format::count(self.len())),
                ],
            );
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(
                        text(range)
                            .font(tk.txs(500.0).features("'tnum' 1"))
                            .color(tk.fg)
                            .grow(1.0)
                            .role("status"),
                    )
                    .child(arrow(true))
                    .child(arrow(false)),
            );
        }
        let mut list = col().w_full().min_w(0.0).gap(tk.r(0.375));
        let mut offset = 0;
        for (i, &(items, totals)) in self.segments.iter().enumerate() {
            let from = start.saturating_sub(offset);
            let to = end.saturating_sub(offset).min(items.len());
            offset += items.len();
            if from >= to {
                continue;
            }
            let numbered = self.segments.len() > 1;
            if let Some(filter) = searches
                .get(i)
                .and_then(|v| search_fact(tk, v, numbered.then_some(i + 1)))
            {
                list = list.child(filter);
            } else if numbered && (self.len() > INLINE_ROWS || !searches.is_empty()) {
                list = list.child(
                    text(tr(
                        "assistant:composer.resultNumber",
                        &[("n", &(i + 1).to_string())],
                    ))
                    .font(tk.txs(500.0))
                    .color(tk.muted_fg),
                );
            }
            let slice = &items[from..to];
            list = list.child(if totals {
                totals_body(tk, slice)
            } else {
                observation_rows(tk, slice)
            });
        }
        if self.len() > INLINE_ROWS {
            list = super::nested_scroll(list.max_h(tk.r(10.0)))
                .key(format!("{key}-rows-{page}"))
                .scroll_edge_fade(tk.r(1.5))
                .label(t("assistant:consent.arguments"))
                .focusable(true);
        }
        body = body.child(list);
        if self.rows > 0 {
            body = body.child(
                text(t(if self.includes_prices {
                    "assistant:composer.pricedEntryFields"
                } else {
                    "assistant:composer.entryFields"
                }))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
            );
        }
        if self.totals > 0 {
            body = body.child(totals_scope(tk));
        }
        body
    }
}

/// `PendingApprovalRow`, drawn as Nativ's consent card (`tcard`): a soft filled panel with
/// the request's icon and title, what will run (the plan, or the call in a code block), the
/// risks, then Deny and the one primary decision as pills and the rarer choices under ⋯.
pub fn pending_row(app: &App, tk: &Tk, r: &Consent, layer: &mut Vec<El>) -> El {
    if crate::assistant::stream::book_set_read(&r.name) {
        return book_permission(app, tk, r);
    }
    let key = format!("asst-approval-{}", r.call_id);
    let share = r.name == "ai.share_result";
    let analysis = r.name == "ai.save_analysis";
    let workbook = r.verified_workbook();
    let refresh = r.refresh_title().is_some();
    let file_import = r.name == "ui.wallets.import_attachment.apply";
    let hidden = r.requires_visible_preview() && app.prefs.hide_sensitive();
    let searches = if share && !hidden {
        r.arguments_preview["searches"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    } else {
        &[]
    };
    let ranked = r.name == "ui.transactions.metadata.update"
        && r.arguments_preview.get("selected").is_some();
    let output = r.shared_output();
    let output = output.as_ref();
    let selected = output.and_then(shared_observation);
    let columns = output.and_then(SharedOutput::columns);
    let preview = output.and_then(SharePreview::parse);
    let visible = preview.as_ref().filter(|_| !hidden);
    let provider = r.arguments_preview["provider"].as_str().unwrap_or_default();
    let kind = if r.name == "ui.review.apply" {
        "review"
    } else if PLAN_BOUND.contains(&r.name.as_str()) {
        if r.name == WALLET_CONFIRM {
            "wallets"
        } else if r.name == LINK_CONFIRM {
            "reference"
        } else if r.name == "ui.imports.rollback" {
            "rollback"
        } else {
            "import"
        }
    } else {
        "tool"
    };
    // The common changes as the app's own card: what changes in plain terms, Apply / Decline.
    let native = if !hidden && kind == "tool" && !r.egresses {
        super::action::parse(&r.name, &r.arguments_preview)
    } else {
        None
    };
    let glyph: &'static rune::Icon = match kind {
        _ if share => &I::SHIELD_CHECK,
        _ if refresh => &I::REFRESH_CW,
        _ if analysis || workbook.is_some() => &I::DOWNLOAD,
        _ if native.is_some() => native.as_ref().map_or(&I::SQUARE_PEN, |n| n.glyph()),
        "review" => &I::LIST_CHECKS,
        "import" => &I::FILE_UP,
        "rollback" => &I::ROTATE_CCW,
        _ => &I::WRENCH,
    };
    let applied = r
        .review_preview
        .as_ref()
        .is_some_and(|p| p["status"].as_str() == Some("applied"));
    let approve = if let Some(p) = visible.filter(|p| p.len() > INLINE_ROWS) {
        tc("assistant:composer.shareAll", p.len(), &[])
    } else {
        t(match kind {
            _ if share => "assistant:composer.shareOnce",
            _ if analysis => "common:actions.save",
            _ if refresh => "common:actions.refresh",
            _ if workbook.is_some() => "reports:print.save",
            "wallets" => "assistant:consent.workbook.own",
            "reference" => "assistant:consent.workbook.save",
            "review" if applied => "assistant:consent.apply.returnReceipt",
            "review" => "assistant:consent.apply.confirm",
            "import" => "assistant:consent.plan.confirmImport",
            "rollback" => "assistant:consent.plan.confirmRollback",
            _ if native.is_some() => "assistant:action.apply",
            _ => "assistant:consent.allow",
        })
    };
    let reason = match kind {
        _ if columns.is_some() => Some(t("assistant:composer.columnReason")),
        _ if share => None,
        _ if file_import => None,
        "wallets" => Some(t("assistant:consent.workbook.ownership")),
        "reference" => Some(t("assistant:consent.workbook.privacy")),
        "review" => Some(t("assistant:consent.apply.description")),
        "tool" => None,
        _ => Some(t("assistant:consent.plan.description")),
    };
    let mut risks = vec![];
    if r.egresses && !share {
        risks.push(t("assistant:consent.risk.network"));
    }
    if !r.reversible && !share && !analysis && workbook.is_none() {
        risks.push(t("assistant:consent.risk.permanent"));
    }
    let title = native.as_ref().map_or_else(
        || match (kind, visible) {
            ("wallets", _) => t("assistant:consent.workbook.walletTitle"),
            ("reference", _) => t("assistant:consent.workbook.linkTitle"),
            (_, Some(p)) => {
                if p.totals == 0 {
                    tc(
                        "assistant:composer.shareRows",
                        p.rows,
                        &[("provider", provider)],
                    )
                } else if p.rows == 0 {
                    tr("assistant:composer.shareTotals", &[("provider", provider)])
                } else {
                    tr(
                        "assistant:composer.shareMixed",
                        &[
                            ("rows", &tc("assistant:composer.rows", p.rows, &[])),
                            (
                                "totals",
                                &tc("assistant:composer.groupTotals", p.totals, &[]),
                            ),
                            ("provider", provider),
                        ],
                    )
                }
            }
            _ if selected.is_some() => {
                tr("assistant:composer.shareEntries", &[("provider", provider)])
            }
            _ => workbook
                .as_ref()
                .map_or_else(|| r.summary_for(output), |w| w.0.clone()),
        },
        |n| n.title(),
    );
    let head = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.375))
        .child(
            row()
                .size(tk.r(1.5), tk.r(1.5))
                .center()
                .child(ic(glyph, tk.r(1.0), tk.muted_fg).a11y_hidden()),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .pt(2.0)
                .child(
                    text(title.clone())
                        .font(tk.tbase(500.0))
                        .color(tk.fg)
                        .wrap_anywhere(),
                )
                .children(match &native {
                    Some(_) => Some(
                        text(t("assistant:action.proposed"))
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg),
                    ),
                    // A plain call names itself in its code block.
                    None if kind == "tool" || file_import => None,
                    None => Some(
                        text(r.name.clone())
                            .font(tk.t2xs(400.0).mono())
                            .color(tk.muted_fg)
                            .truncate(),
                    ),
                }),
        );
    let mut body = col()
        .w_full()
        .min_w(0.0)
        .pl(if native.is_some() { tk.r(1.875) } else { 0.0 })
        .pb(tk.r(0.25))
        .gap(tk.r(0.375));
    if matches!(kind, "wallets" | "reference") && app.prefs.hide_sensitive() {
        body = body.child(
            text(t("assistant:consent.workbook.hidden"))
                .font(tk.txs(500.0))
                .color(tk.fg)
                .wrap(),
        );
    }
    let has_body = kind != "tool";
    if share {
        let model = r.arguments_preview["model"]
            .as_str()
            .filter(|m| !m.is_empty());
        let note = t("assistant:composer.shareReason");
        let text_line = model.map_or_else(|| note.clone(), |m| format!("{m} · {note}"));
        body = body.child(
            text(text_line)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    if let Some(reason) = reason {
        body = body.child(
            text(reason)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    if preview.is_none() {
        for (i, search) in searches.iter().enumerate() {
            if let Some(filter) = search_fact(tk, search, (searches.len() > 1).then_some(i + 1)) {
                body = body.child(filter);
            }
        }
    }
    if hidden {
        body = body.child(
            text(t("assistant:consent.workbook.hidden"))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap(),
        );
    } else if refresh {
        body = body.child(raw_json(
            app,
            tk,
            format!("{key}-raw"),
            &serde_json::json!({"tool": r.name, "arguments": r.arguments_preview}),
        ));
    } else if let Some((_, scope)) = &workbook {
        if let Some(wallet) = r.arguments_preview["wallet"].as_str() {
            body = body.child(fact(
                tk,
                t("assistant:composer.reportSheets"),
                crate::ui::sensitive(wallet, tk.tsm(500.0), tk.fg, app.prefs.hide_sensitive())
                    .wrap_anywhere(),
            ));
        }
        body = body
            .child(text(scope.clone()).font(tk.tsm(400.0)).color(tk.fg).wrap())
            .child(raw_json(
                app,
                tk,
                format!("{key}-raw"),
                &r.arguments_preview,
            ));
    } else if let Some(preview) = &preview {
        body = body.child(preview.view(app, tk, &key, searches));
    } else if let Some(columns) = columns {
        let mut labels = col().w_full().min_w(0.0).gap(tk.r(0.25));
        for label in columns {
            labels = labels.child(
                text(label.as_str().unwrap_or_default().to_owned())
                    .font(tk.tsm(400.0).mono())
                    .color(tk.fg)
                    .wrap_anywhere(),
            );
        }
        body = body.child(
            super::nested_scroll(col().w_full().max_h(tk.r(11.0)))
                .radius(tk.r(0.5))
                .fill(tk.background.alpha(0.6))
                .padding(tk.r(0.625))
                .label(t("assistant:consent.arguments"))
                .focusable(true)
                .child(labels),
        );
    } else if let Some(output) = selected {
        if let Some(rows) = output["tied_choices"].as_array() {
            body = body.child(super::action::observation_group(tk, rows));
            if output["more_tied"] == true {
                body = body.child(
                    text(t("assistant:action.edit.moreTied"))
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap(),
                );
            }
        } else if let Some(total) = output["total"].as_u64() {
            for side in ["largest", "smallest"] {
                if let Some(rows) = output[side].as_array() {
                    let mut heading = tr(
                        &format!("assistant:consent.ranking.{side}"),
                        &[
                            ("shown", &rows.len().to_string()),
                            ("total", &total.to_string()),
                        ],
                    );
                    if output[format!("{side}Tied")] == true {
                        heading.push_str(" · ");
                        heading.push_str(&t("assistant:consent.ranking.tied"));
                    }
                    body = body
                        .child(text(heading).font(tk.tsm(500.0)).color(tk.fg).wrap())
                        .child(super::action::observation_group(tk, rows));
                }
            }
        } else {
            body = body.child(super::action::observation(tk, &output["observation"]));
        }
    } else if file_import {
        // Keep the interpretation, omitted fields and totals in the thread.
        // A nested scroll box can put Import above warnings the user never saw.
        body = body.child(plan_body(app, tk, &r.name, &r.arguments_preview));
    } else if has_body {
        let bkey = format!("{key}-body");
        let open = is_open(app, &bkey, true);
        let label = t(if kind == "review" {
            "assistant:consent.proposalDetails"
        } else {
            "assistant:consent.planDetails"
        });
        let bk = bkey.clone();
        let mut coll = col().w_full().min_w(0.0).child(
            row().child(
                disclosure(tk, format!("{bkey}-trigger"), &label, open)
                    .on_press(move |a: &mut App| toggle(a, &bk, true)),
            ),
        );
        if open {
            let inner = if kind == "review" {
                match r.review_preview.as_ref() {
                    Some(p)
                        if p["status"].as_str() == Some("ready")
                            && review_artifact(&p["artifact"]).is_some() =>
                    {
                        proposal_view(app, tk, &bkey, &p["artifact"], false)
                    }
                    Some(p)
                        if p["status"].as_str() == Some("applied")
                            && review_receipt(&p["receipt"]).is_some() =>
                    {
                        col()
                            .w_full()
                            .gap(tk.r(0.5))
                            .child(
                                text(t("assistant:consent.apply.alreadyApplied"))
                                    .font(tk.tsm(400.0))
                                    .color(tk.fg)
                                    .wrap(),
                            )
                            .child(receipt_card(app, tk, &p["receipt"]))
                    }
                    p => {
                        let mut b = amber_box(tk).role("alert").child(
                            text(t("assistant:consent.apply.unavailable"))
                                .font(tk.tsm(400.0))
                                .color(tk.fg)
                                .wrap(),
                        );
                        if let Some(code) = p.and_then(|p| p["code"].as_str()) {
                            b = b.child(
                                text(code.to_owned())
                                    .font(tk.txs(400.0).mono())
                                    .color(tk.fg)
                                    .mt(tk.r(0.5)),
                            );
                        }
                        b
                    }
                }
            } else {
                plan_body(app, tk, &r.name, &r.arguments_preview)
            };
            coll = coll.child(
                super::nested_scroll(
                    col()
                        .w_full()
                        .mt(tk.r(0.375))
                        .max_h(tk.r(26.0).min(app.shell.window_h * 0.55).max(tk.r(10.0))),
                )
                .radius(tk.r(0.375))
                .border(1.0, tk.border.alpha(tk.border.a * 0.6))
                .border_layout()
                .fill(tk.background.alpha(0.6))
                .padding(tk.r(0.75))
                .label(label)
                .focusable(true)
                .child(inner),
            );
        }
        body = body.child(coll);
    } else if let Some(n) = &native {
        body = body.child(
            col()
                .w_full()
                .min_w(0.0)
                .gap(tk.r(0.5))
                .radius(tk.r(0.375))
                .border(1.0, tk.border.alpha(tk.border.a * 0.6))
                .border_layout()
                .fill(tk.background.alpha(0.6))
                .padding(tk.r(0.75))
                .role("group")
                .label(t("assistant:action.changes"))
                .child(super::action::body(app, tk, n, true))
                .child(raw_json(
                    app,
                    tk,
                    format!("{key}-raw"),
                    &r.arguments_preview,
                )),
        );
    } else if !analysis {
        let code = if share {
            output
                .and_then(|v| serde_json::to_string_pretty(&v.value).ok())
                .unwrap_or_else(|| {
                    r.arguments_preview["output"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                })
        } else if r
            .arguments_preview
            .as_object()
            .is_some_and(|o| !o.is_empty())
        {
            format!("{} {:#}", r.name, r.arguments_preview)
        } else {
            r.name.clone()
        };
        body = body.child(
            super::nested_scroll(col().w_full().max_h(tk.r(10.0)))
                .radius(tk.r(0.625))
                .fill(tk.background.alpha(if tk.dark { 0.55 } else { 0.8 }))
                .px(tk.r(0.75))
                .py(tk.r(0.5))
                .label(t("assistant:consent.arguments"))
                .focusable(true)
                .child(
                    text(code)
                        .font(tk.txs(400.0).mono().lh(tk.r(1.125)))
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                ),
        );
    }
    if !hidden
        && (preview.is_some() || columns.is_some() || selected.is_some())
        && let Some(output) = output
    {
        body = body.child(raw_json(app, tk, format!("{key}-raw"), &output.value));
    }
    if !risks.is_empty() {
        let mut line = row()
            .flex_wrap()
            .gap(tk.r(0.375))
            .center_y()
            .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), amber(tk)).a11y_hidden());
        for (i, risk) in risks.iter().enumerate() {
            if i > 0 {
                line = line.child(
                    text("·")
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .a11y_hidden(),
                );
            }
            line = line.child(text(risk.clone()).font(tk.txs(400.0)).color(amber(tk)));
        }
        body = body.child(line);
    }
    // Plan-bound and review approvals run exactly the plan the daemon showed.
    let can_approve = match kind {
        _ if hidden => false,
        _ if share => r.arguments_preview["output"]
            .as_str()
            .is_some_and(|s| !s.is_empty()),
        _ if ranked => true,
        "review" => r
            .review_preview
            .as_ref()
            .is_some_and(|p| match p["status"].as_str() {
                Some("ready") => review_artifact(&p["artifact"]).is_some(),
                Some("applied") => review_receipt(&p["receipt"]).is_some(),
                _ => false,
            }),
        // A pair attesting its shortfall waits for the exact fee it would book.
        "wallets" | "reference" => {
            !app.prefs.hide_sensitive() && r.arguments_preview["status"].as_str() == Some("ready")
        }
        "tool" => super::action::attested_fee_ready(app, &r.name, &r.arguments_preview),
        _ => r.arguments_preview["status"].as_str() == Some("ready"),
    };
    let can_session = can_approve && r.can_allow_session;
    let live = app.prefs.ai_features && app.assistant.streaming;
    let mut decline = button::button(
        tk,
        format!("{key}-decline"),
        Variant::Outline,
        Size::Xs,
        None,
        &t(if share {
            "assistant:composer.keepLocal"
        } else if analysis || workbook.is_some() || refresh {
            "common:actions.cancel"
        } else {
            "assistant:consent.deny"
        }),
        live,
    );
    if live {
        decline = decline.on_press(consent_action(app, r, "deny"));
    }
    // The approving decision is the card's one primary; a rollback removes, so it is red.
    let mut approve_btn = button::button(
        tk,
        format!("{key}-approve"),
        if kind == "rollback" {
            Variant::Destructive
        } else {
            Variant::Default
        },
        Size::Xs,
        None,
        &approve,
        live && can_approve,
    );
    if live && can_approve {
        approve_btn = approve_btn.on_press(consent_action(app, r, "allow_once"));
    }
    let menu_open = app.assistant.thread.consent_menu.as_deref() == Some(r.call_id.as_str());
    let id_m = r.call_id.clone();
    let mut more = button::icon_button(
        tk,
        format!("{key}-more"),
        Variant::Ghost,
        tk.r(1.75),
        &I::ELLIPSIS,
        tk.r(0.875),
        t("assistant:consent.moreOptions"),
    )
    .help(t("assistant:consent.more"))
    .expanded(menu_open);
    if !live {
        more = more.focusable(false).disabled(true).opacity(0.5);
    }
    if live {
        more = crate::ui::popup::trigger(
            more,
            crate::ui::popup::Kind::Menu,
            menu_open,
            move |s: &mut App| {
                s.assistant.thread.consent_menu =
                    if s.assistant.thread.consent_menu.as_deref() == Some(id_m.as_str()) {
                        None
                    } else {
                        Some(id_m.clone())
                    };
            },
        );
    }
    if menu_open && live {
        more_menu(app, tk, r, can_session && !share, layer);
    }
    // Nativ's `tc-foot`: Deny, the one primary decision, then the rarer choices.
    let actions = row()
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .pt(tk.r(0.25))
        .child(decline)
        .child(approve_btn);
    body = body.child(actions.child(more));
    let frame = col()
        .key(key)
        .w_full()
        .min_w(0.0)
        .mb(tk.r(0.5))
        .radius(tk.r(0.375));
    // A native card sits in the proposal's primary border (`ReviewProposalCard`).
    let frame = if native.is_some() {
        frame
            .radius(tk.r(0.5))
            .border(1.0, tk.primary.alpha(0.4))
            .border_layout()
            .fill(tk.card)
            .padding(tk.r(0.75))
    } else {
        // Nativ's consent card (`tcard`): a soft filled panel, no border.
        frame
            .radius(tk.r(1.0))
            .fill(tk.muted.alpha(if tk.dark { 0.7 } else { 1.0 }))
            .padding(tk.r(1.0))
            .gap(tk.r(0.5))
    };
    frame
        .role("group")
        .label(format!("{}: {}", t("assistant:consent.rowLabel"), title))
        // `tabIndex={-1}`: focus moves here when the row appears (`closed::poll`), Tab skips it.
        // The soft panel draws no ring for that programmatic focus (its pills ring under Tab).
        .focusable(true)
        .tab_index(-1)
        .focus_ring(
            2.0,
            0.0,
            if native.is_some() {
                tk.ring.alpha(tk.ring.a * 0.7)
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .child(head)
        .child(body)
}

/// `EvidenceRequestCard`: missing evidence as a local hand-off (never an approval).
pub fn evidence_card(app: &App, tk: &Tk, c: &ToolCall) -> Option<El> {
    crate::assistant::evidence::card(app, tk, c)
}

const WALLET_SOURCES: [&str; 11] = [
    "descriptor",
    "address-list",
    "silent-payment",
    "liquid-descriptor",
    "samourai",
    "core-ln",
    "lnd",
    "btcpay",
    "kraken",
    "coinbase",
    "binance",
];

/// `WalletInputRequestCard`: a connection the assistant may not set up itself; the button opens
/// the add-connection dialog on that source.
pub fn wallet_request_card(app: &App, tk: &Tk, c: &ToolCall) -> Option<El> {
    if c.name != "ui.wallets.request_input" || c.status != ToolStatus::Done {
        return None;
    }
    let env = c.result.as_ref()?;
    let d = &env["data"];
    let source = d["source"].as_str()?;
    let ok = env["kind"].as_str() == Some("ui.wallets.request_input")
        && d["schema_version"].as_u64() == Some(1)
        && d["action"].as_str() == Some("connect_wallet")
        && d["desktop_only"].as_bool() == Some(true)
        && d["request_id"].as_str().is_some_and(|s| s.len() == 64)
        && d["workspace_id"].as_str().is_some_and(|s| !s.is_empty())
        && d["profile_id"].as_str().is_some_and(|s| !s.is_empty())
        && WALLET_SOURCES.contains(&source)
        && (d["explanation"].is_null()
            || d["explanation"]
                .as_str()
                .is_some_and(|s| s.chars().count() <= 500));
    if !ok {
        return None;
    }
    let scope = app.expected_scope();
    let same_book = scope["workspace_id"].as_str() == d["workspace_id"].as_str()
        && scope["profile_id"].as_str() == d["profile_id"].as_str();
    let key = format!("asst-walletreq-{}", c.call_id);
    let explanation = d["explanation"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| t("assistant:walletRequest.why"));
    let state = crate::assistant::evidence::wallet_card_state(app, &c.call_id);
    let enabled = same_book && state == "idle";
    let mut act = button::button(
        tk,
        format!("{key}-act"),
        Variant::Outline,
        Size::Xs,
        None,
        &t("assistant:walletRequest.action"),
        enabled,
    );
    if enabled {
        let (call, src) = (c.call_id.clone(), source.to_owned());
        act = act.on_press(move |a: &mut App| {
            crate::assistant::evidence::open_wallet_request(a, &call, &src)
        });
    }
    Some(
        col()
            .key(key.clone())
            .w_full()
            .my(tk.r(0.75))
            .pl(tk.r(1.0))
            .border_sides([0.0, 0.0, 0.0, 2.0], tk.border)
            .role("region")
            .label(t("assistant:walletRequest.label"))
            .child(
                text(t(&format!("assistant:walletRequest.source.{source}")))
                    .font(tk.tsm(500.0))
                    .color(tk.fg),
            )
            .child(
                text(explanation)
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .mt(tk.r(0.25)),
            )
            .child(row().mt(tk.r(0.75)).child(act))
            .child(
                text(if same_book {
                    t(&format!("assistant:walletRequest.status.{state}"))
                } else {
                    t("assistant:walletRequest.otherBook")
                })
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .mt(tk.r(0.5))
                .role("status"),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn observations(n: usize) -> Value {
        let rows: Vec<_> = (1..=n)
            .map(|i| {
                json!({
                    "id":format!("tx-{i}"), "asset":"BTC", "direction":"outbound",
                    "occurredAt":"2025-02-02T00:00:00Z", "principal":format!("0.{i:08}")
                })
            })
            .collect();
        json!({"ok":true,"total":n+20,"hasMore":true,"nextCursor":"page-aabb0011-1","observations":rows})
    }

    #[test]
    fn large_batches_count_only_included_rows_and_check_every_page() {
        let mut batch = SharedOutput {
            source: "ui.transactions.batch",
            value: json!({"results":vec![observations(500);8]}),
        };
        let parse = |v: &SharedOutput<'_>| SharePreview::parse(v).map(|p| (p.rows, p.totals));
        assert_eq!(parse(&batch), Some((4000, 0)));
        assert!(SharePreview::parse(&batch).unwrap().date_span().is_some());
        batch.value["results"][7]["observations"][499]["timeUnknown"] = json!(true);
        assert!(SharePreview::parse(&batch).unwrap().date_span().is_none());
        batch.value["results"][7]["observations"][499]["note"] = json!("sensitive");
        assert_eq!(parse(&batch), None);
        batch.value["results"][7] = json!({"ok":true,"total":42,"includes_excluded":true,"individual_legs":true,
            "groups":[{"asset":"BTC","count":42,"direction":"inbound","principal":"1","fee":"0","walletDelta":"1"}]});
        assert_eq!(parse(&batch), Some((3500, 1)));
        batch.value["results"][6]["nextCursor"] = json!("private cursor");
        assert_eq!(parse(&batch), None);
    }

    fn preview_app(source: &str, output: Value) -> App {
        let mut app = crate::assistant::chat::tests::ready_app();
        crate::assistant::synthetic::load_consent(&mut app);
        let item = &mut app.assistant.pending_consents[0];
        item.call_id = "first".into();
        item.name = "ai.share_result".into();
        item.can_allow_session = false;
        item.arguments_preview =
            json!({"source":source,"provider":"Example","output":output.to_string()});
        app
    }

    fn preview_cards(app: &App, _: &mut rune::Cx<App>) -> El {
        let mut layer = vec![];
        let mut cards = col().w_full();
        for item in &app.assistant.pending_consents {
            cards = cards.child(pending_row(app, &app.tk(), item, &mut layer));
        }
        rune_kit::root(cards, layer)
    }

    #[test]
    fn a_refresh_names_its_scope_and_only_hides_fully_described_arguments() {
        fn setup() -> App {
            let mut app = crate::assistant::chat::tests::ready_app();
            crate::assistant::synthetic::load_consent(&mut app);
            let request = &mut app.assistant.pending_consents[0];
            request.name = "ui.maintenance.run".into();
            request.arguments_preview = json!({"sync":"always"});
            request.reversible = false;
            app
        }
        let size = (330., 760.);
        let mut rt = rune::App::new(rune::AppSpec::new("refresh", size, setup, preview_cards))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        let labels = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.text.as_deref())
                .collect::<Vec<_>>()
                .join("|")
        };
        rt.frame(0.);
        let shown = labels(&rt);
        for key in [
            "assistant:consent.refresh.sources",
            "assistant:consent.risk.network",
            "assistant:consent.risk.permanent",
            "common:actions.refresh",
        ] {
            assert!(shown.contains(&t(key)), "{shown}");
        }
        assert!(
            !shown.contains("ui.") && !shown.contains("always"),
            "{shown}"
        );
        let (x, y) = rt.find("asst-approval-cc2-raw-summary").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        let details = labels(&rt);
        assert!(
            details.contains("ui.maintenance.run") && details.contains("always"),
            "{details}"
        );
        assert_eq!(rt.state.assistant.pending_consents.len(), 1);
        let mut r = rt.state.assistant.pending_consents[0].clone();
        for (args, scope) in [
            (json!({}), "configured"),
            (json!({"sync":"if_enabled"}), "configured"),
            (json!({"sync":"never"}), "local"),
        ] {
            r.arguments_preview = args;
            assert_eq!(
                r.display_summary(),
                t(&format!("assistant:consent.refresh.{scope}"))
            );
        }
        for args in [
            json!({"sync":"unknown"}),
            json!({"sync":null}),
            json!({"sync":"always", "extra":true}),
        ] {
            r.arguments_preview = args;
            assert!(r.refresh_title().is_none());
        }
        r.name = "ui.wallets.sync".into();
        r.arguments_preview = json!({"all":true});
        assert_eq!(r.display_summary(), t("assistant:consent.refresh.all"));
        r.arguments_preview = json!({"wallet":"Summit"});
        assert!(r.refresh_title().is_none());
        r.arguments_preview = json!({"all":true,"force_full":true});
        assert!(r.refresh_title().is_none());
    }

    #[test]
    fn verified_workbook_displays_the_selected_wallet_and_the_wider_appendix() {
        fn setup() -> App {
            let mut app = crate::assistant::chat::tests::ready_app();
            crate::assistant::synthetic::load_consent(&mut app);
            app.assistant.pending_consents[0] = crate::assistant::stream::consent_request(&json!({
                "name":"ui.reports.export", "call_id":"save", "can_allow_session":true,
                "arguments_preview":{"report":"full","format":"xlsx","wallet":"Summit","verify":true}
            })).unwrap();
            app
        }
        let size = (460., 640.);
        let mut rt = rune::App::new(rune::AppSpec::new("save", size, setup, preview_cards))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.frame(0.);
        let shown = |rt: &rune::Runtime<App>, label: &str| {
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.text.as_deref() == Some(label))
        };
        let card = &rt.state.assistant.pending_consents[0];
        assert!(!card.can_allow_session);
        let scope = t("assistant:composer.verificationScope");
        assert!(card.display_summary().contains(&scope));
        assert!(shown(&rt, "Summit") && shown(&rt, &scope));
        assert!(shown(&rt, &t("reports:print.save")));
        assert!(!shown(&rt, &t("assistant:consent.risk.permanent")));
        rt.update(|app, _| {
            app.prefs.privacy = crate::app::Privacy::HideAmounts;
            let args = &mut app.assistant.pending_consents[0].arguments_preview;
            args["draft"] = json!(true);
            args["proof"] = json!(true);
        });
        rt.frame(1. / 60.);
        assert!(!shown(&rt, "Summit"));
        assert!(shown(&rt, &t("assistant:composer.saveVerifiedDraft")));
        assert!(shown(
            &rt,
            &t("assistant:composer.verificationScopeWithProof")
        ));
        let card = &mut rt.state.assistant.pending_consents[0];
        card.arguments_preview["unknown"] = json!(true);
        assert!(card.verified_workbook().is_none());
    }

    #[test]
    fn search_terms_follow_their_results_and_hide_with_private_data() {
        fn setup() -> App {
            let mut priced = observations(1);
            priced["observations"][0]["fiatValue"] = json!(-12.34);
            priced["observations"][0]["fiatCurrency"] = json!("USD");
            let mut app = preview_app(
                "ui.transactions.batch",
                json!({"results":[priced,observations(1),observations(1)]}),
            );
            app.assistant.pending_consents[0].arguments_preview["searches"] = json!([
                {"query_field":"note","query":"equipment\nrental"},
                null,
                {"query_field":"counterparty","query":"Summit"}
            ]);
            app
        }
        let size = (460., 1200.);
        let mut rt = rune::App::new(rune::AppSpec::new("share", size, setup, preview_cards))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        let labels = |rt: &rune::Runtime<App>| {
            rt.elements()
                .iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.text.clone())
                .collect::<Vec<_>>()
                .join("|")
        };
        rt.frame(0.);
        let rendered = labels(&rt);
        assert!(rendered.contains("-12.34 USD"), "{rendered}");
        for (i, key, query) in [
            ("1", "matchingNote", r#""equipment\nrental""#),
            ("3", "matchingCounterparty", r#""Summit""#),
        ] {
            let ordinal = tr("assistant:composer.resultNumber", &[("n", i)]);
            let field = t(&format!("assistant:action.edit.{key}"));
            assert!(
                rendered.contains(&format!("{ordinal} · {field}|{query}")),
                "{rendered}"
            );
        }
        // An unknown field forces the complete JSON preview. The context
        // must survive that fallback without becoming part of the output.
        let mut raw = observations(1);
        raw["extra"] = json!(true);
        rt.update(|app, _| {
            app.assistant.pending_consents[0].arguments_preview["output"] =
                json!(json!({"results":[raw,observations(1),observations(1)]}).to_string());
        });
        rt.frame(1. / 60.);
        let rendered = labels(&rt);
        assert!(
            rendered.contains("extra")
                && rendered.contains("equipment")
                && rendered.contains("Summit"),
            "{rendered}"
        );
        rt.update(|app, _| app.prefs.privacy = crate::app::Privacy::HideAmounts);
        rt.frame(1. / 60.);
        let hidden = labels(&rt);
        assert!(
            !["Summit", "equipment", "extra"]
                .iter()
                .any(|key| hidden.contains(key)),
            "{hidden}"
        );
    }

    #[test]
    fn paging_never_grants_consent_and_the_decision_is_per_call() {
        fn setup() -> App {
            let mut app = preview_app("ui.transactions.list", observations(101));
            let item = &mut app.assistant.pending_consents[0];
            let mut other = item.clone();
            other.call_id = "second".into();
            item.arguments_preview["source"] = json!("ui.transactions.search");
            item.arguments_preview["searches"] = json!([{"query":"invoice","query_field":"note"}]);
            app.assistant.pending_consents.push(other);
            app
        }
        let size = (460., 1200.);
        let mut rt = rune::App::new(rune::AppSpec::new("share", size, setup, preview_cards))
            .headless_runtime(size, rune::Env::new(true, 1.0));
        rt.frame(0.);
        let press = |rt: &mut rune::Runtime<App>, suffix: &str| {
            let (x, y) = rt.find(&format!("asst-approval-first-{suffix}")).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
        };
        let shown = |rt: &rune::Runtime<App>, label: &str| {
            rt.elements()
                .iter()
                .filter(|e| !e.exiting && e.text.as_deref() == Some(label))
                .count()
        };
        assert_eq!(shown(&rt, "0.00000001 BTC"), 2);
        assert_eq!(shown(&rt, r#""invoice""#), 1);
        press(&mut rt, "next");
        assert_eq!(shown(&rt, "0.00000051 BTC"), 1);
        assert_eq!(shown(&rt, "0.00000001 BTC"), 1);
        press(&mut rt, "next");
        assert_eq!(shown(&rt, "0.00000101 BTC"), 1);
        assert_eq!(shown(&rt, r#""invoice""#), 1);
        press(&mut rt, "prev");
        assert_eq!(shown(&rt, "0.00000051 BTC"), 1);
        assert_eq!(rt.state.assistant.pending_consents.len(), 2);
        assert!(rt.state.assistant.thread.decided.is_empty());
        press(&mut rt, "approve");
        assert_eq!(rt.state.assistant.pending_consents.len(), 1);
        assert_eq!(rt.state.assistant.pending_consents[0].call_id, "second");
        assert_eq!(shown(&rt, r#""invoice""#), 0);
        let message = rt.state.assistant.messages.last().unwrap();
        assert!(rt.state.assistant.thread.decided[&message.id]["first"].allowed);
    }

    #[test]
    fn short_page_only_for_known_observations() {
        let mut v = json!({"ok":true,"total":1,"hasMore":false,"observations":[{"id":"a","asset":"BTC","direction":"outbound","occurredAt":"2025-02-02T00:00:00Z","principal":"0.01","feeMsat":1000}]});
        assert!(observation_page(&v).is_some());
        v["observations"][0]["feeMsat"] = json!("not a number");
        assert!(observation_page(&v).is_none());
        v["observations"][0]["feeMsat"] = json!(1000);
        v["observations"][0]["note"] = json!("additional field");
        assert!(observation_page(&v).is_none());
        v["observations"][0].as_object_mut().unwrap().remove("note");
        v["metadata"] = json!("additional field");
        assert!(observation_page(&v).is_none());
    }

    #[test]
    fn column_name_card_requires_the_complete_disclosure_to_be_column_names() {
        let preview = |v: Value| Consent {
            call_id: "columns".into(),
            name: "ai.share_result".into(),
            summary: String::new(),
            arguments_preview: json!({"source":"ui.wallets.analyze_file","output":v.to_string()}),
            review_preview: None,
            reversible: false,
            egresses: true,
            can_allow_session: false,
        };
        let mut labels = json!({"ok":true,"columns":["MovementUTC","CoinQuantity"]});
        assert!(
            preview(labels.clone())
                .shared_output()
                .unwrap()
                .columns()
                .is_some()
        );
        labels["filename"] = json!("sensitive.csv");
        assert!(preview(labels).shared_output().unwrap().columns().is_none());
    }

    #[test]
    fn a_short_sharing_card_cannot_hide_an_additional_field_or_a_mismatched_target() {
        let preview = |v: &Value| SharedOutput {
            source: "ui.transactions.list",
            value: v.clone(),
        };
        let mut totals = json!({"ok":true,"total":3,"includes_excluded":true,"individual_legs":true,
            "groups":[{"asset":"BTC","count":3,"direction":"outbound","principal":"0.07719812","fee":"0","walletDelta":"-0.07719812"}]});
        assert!(valid_totals(&totals).is_some());
        totals["groups"][0]["note"] = json!("private");
        assert!(valid_totals(&totals).is_none());
        let mut ranked = json!({"ok":true,"observation":{"id":"a","direction":"inbound","rank":"smallest","principal":"0.00000000001","asset":"BTC","occurredAt":"2025-01-02T00:00:00Z","tied":false}});
        assert!(shared_observation(&preview(&ranked)).is_some());
        let mut row = ranked["observation"].clone();
        row["tied"] = json!(true);
        let mut ties = json!({"ok":true,"tied_choices":[row,row],"more_tied":false});
        assert!(shared_observation(&preview(&ties)).is_some());
        ties["tied_choices"][1]["note"] = json!("sensitive");
        assert!(shared_observation(&preview(&ties)).is_none());
        ranked["observation"]["account"] = json!("private");
        assert!(shared_observation(&preview(&ranked)).is_none());
        let page_preview = |v: &Value| SharedOutput {
            source: "ui.transactions.extremes",
            value: v.clone(),
        };
        let mut page = json!({"ok":true,"total":3,"largestTied":false,"largest":[
            {"id":"a","direction":"outbound","principal":"2","asset":"BTC","occurredAt":"2025-01-02T00:00:00Z"},
            {"id":"b","direction":"outbound","principal":"1","asset":"BTC","occurredAt":"2025-01-03T00:00:00Z"}
        ]});
        assert!(shared_observation(&page_preview(&page)).is_some());
        page["largest"][1]["note"] = json!("sensitive");
        assert!(shared_observation(&page_preview(&page)).is_none());
        let mut edit = json!({"transaction":"a","note":"equipment","selected":{
            "id":"a","direction":"outbound","account":"Summit","principal":"0.01","asset":"BTC","occurredAt":"2025-01-02T00:00:00Z","tied":false,"inputVersion":3,"query":{"order":"desc"}}});
        let action = |v: &Value| super::super::action::parse("ui.transactions.metadata.update", v);
        assert!(action(&edit).is_some());
        edit["selected"]["query"]["txids"] = json!(["a"]);
        assert!(action(&edit).is_some());
        edit["selected"]["query"]["txids"] = json!(["b"]);
        assert!(action(&edit).is_none());
        edit["selected"]["query"] = json!({"order":"desc"});
        edit["selected"]["query"]["query_field"] = json!("description");
        assert!(action(&edit).is_none());
        edit["selected"]["query"]["query"] = json!("Invoice");
        assert!(action(&edit).is_some());
        edit["transaction"] = json!("b");
        assert!(action(&edit).is_none());
        edit["transaction"] = json!("a");
        edit["selected"]["tied"] = json!(true);
        assert!(action(&edit).is_none());
    }

    #[test]
    fn hidden_details_cannot_be_approved_through_an_old_button() {
        use crate::assistant::chat;
        for name in [
            "ai.share_result",
            "ui.transactions.metadata.update",
            "ui.wallets.import_attachment.apply",
        ] {
            let mut app = chat::tests::ready_app();
            crate::assistant::synthetic::load_consent(&mut app);
            let card = &mut app.assistant.pending_consents[0];
            card.name = name.into();
            card.arguments_preview = json!({"selected":{},"output":"hidden"});
            let id = card.call_id.clone();
            app.prefs.privacy = crate::app::Privacy::HideAmounts;
            chat::send_consent(&mut app, &id, "allow_once");
            assert_eq!(app.assistant.pending_consents.len(), 1);
            assert!(app.assistant.thread.decided.is_empty());
            chat::send_consent(&mut app, &id, "deny");
            assert!(app.assistant.pending_consents.is_empty());
        }
    }

    #[test]
    fn stale_approval_controls_cannot_answer_a_later_request() {
        use crate::assistant::chat;
        let mut app = chat::tests::ready_app();
        app.assistant.announced.insert("same".into());
        assert!(chat::send_prompt(&mut app, "Read", None));
        assert!(app.assistant.announced.is_empty());
        let card = crate::assistant::stream::consent_request(&json!({
            "call_id":"same","name":"ui.saved_views.create","can_allow_session":true
        }))
        .unwrap();
        let buttons =
            ["allow_once", "deny", "allow_session"].map(|d| consent_action(&app, &card, d));
        let stop = pending_action(&app, &card, |app, _| chat::abort(app));
        app.assistant
            .turn
            .as_mut()
            .unwrap()
            .request_id
            .push_str("-new");
        app.assistant.pending_consents.push(card.clone());
        stop(&mut app);
        assert!(!app.assistant.turn.as_ref().unwrap().stopping);
        for press in buttons {
            press(&mut app);
            assert_eq!(app.assistant.pending_consents.len(), 1);
        }
        consent_action(&app, &card, "allow_once")(&mut app);
        assert!(app.assistant.pending_consents.is_empty());
    }

    #[test]
    fn book_prompt_is_bound_to_the_running_answer_and_open_book() {
        use crate::assistant::chat;
        let mut app = chat::tests::ready_app();
        assert!(chat::send_prompt(&mut app, "Compare my books", None));
        assert!(book_permission_live(&app));
        assert!(book_question(&app).contains("stub"));
        let snapshot = "ui.profiles.snapshot";
        app.reads.get_mut(snapshot).unwrap().data["activeProfileId"] = json!("next");
        assert!(!book_permission_live(&app));
        app.reads.get_mut(snapshot).unwrap().data["activeProfileId"] = json!("p");
        chat::abort(&mut app);
        assert!(!book_permission_live(&app));
    }

    #[test]
    fn an_operation_finds_the_fee_its_plan_attests() {
        let a = json!({"after": {"attested_fees": [
            {"operation": 0, "asset": "BTC", "network_fee_msat": 359_000},
            {"operation": 2, "asset": "BTC", "network_fee_msat": null}
        ]}});
        assert_eq!(
            attested_fee(&a, 0).unwrap()["network_fee_msat"],
            json!(359_000)
        );
        assert!(attested_fee(&a, 1).is_none());
        // A close with no shortfall is listed without an amount: no fee is shown.
        assert!(attested_fee(&a, 2).unwrap()["network_fee_msat"].is_null());
        assert_eq!(custody_msat(&json!(359_000), "BTC"), "0.00000359 BTC");
    }

    #[test]
    fn a_booked_payment_can_be_approved_and_names_what_it_sets_and_replaces() {
        let effects =
            json!({"entries_count":0,"quarantine_count":0,"report_ready":true,"quarantines":[]});
        let trade = |amount: &str, replaces: Value| {
            json!({"payment":{"amount":amount,"currency":"EUR","booking_date":"2025-03-03","line_id":null},
                "asset":"BTC","principal_msat":"1000000000","fee_msat":"10000000","replaces":replaces,"alone":true})
        };
        let plan = json!({"schema_version":1,"workspace_id":"w","profile_id":"p","base_input_version":1,
            "digest":"a".repeat(64),"before":effects,"after":effects,
            "operations":[{"type":"p2p_trade","transaction_id":"t","trade":trade("700.00", Value::Null)}]});
        assert!(review_artifact(&plan).is_some());
        let [sold, coins] = p2p_lines(&plan["operations"][0]["trade"]);
        assert!(sold.starts_with(&t("assistant:review.op.p2pSell")) && sold.contains("700"));
        assert!(
            coins.contains("0.01") && coins.contains("0.0001"),
            "{coins}"
        );
        assert_eq!(p2p_replaced(&plan["operations"][0]["trade"]), None);
        let replacing = trade(
            "-1000.00",
            json!({"currency":"EUR","value":"940","rate":"47000"}),
        );
        assert!(p2p_lines(&replacing)[0].starts_with(&t("assistant:review.op.p2pBuy")));
        assert!(p2p_replaced(&replacing).unwrap().contains("940 EUR"));
        assert!(p2p_doubts(&replacing).is_empty());
        let mut doubtful = trade("-1000.00", Value::Null);
        assert_eq!(p2p_doubts(&doubtful), [t("assistant:review.op.p2pListed")]);
        doubtful["rivals"] = json!(2);
        doubtful["candidates"] = json!(3);
        let doubts = p2p_doubts(&doubtful);
        assert!(
            doubts[0].contains('2') && doubts[1].contains('3'),
            "{doubts:?}"
        );
    }

    #[test]
    fn a_shared_answer_uses_the_planned_split_and_undo_uses_the_prior_one() {
        let answer =
            json!({"classification":"service_fee","network_fee_msat":102000,"payment_msat":200000});
        let a = json!({"before":{"shared_transactions":[{"txid":"a","answer":answer}]},"after":{"shared_transactions":[{"txid":"b","answer":answer}]}});
        let classify = json!({"type":"shared_residual_classification"});
        let undo = json!({"type":"undo_shared_residual"});
        assert!(shared_answer(&a, &classify, &json!("a")).is_none());
        let split = shared_split(shared_answer(&a, &classify, &json!("b")).unwrap()).unwrap();
        assert!(split.contains("102 sats") && split.contains("200 sats"));
        assert_eq!(shared_answer(&a, &undo, &json!("a")), Some(&answer));
    }

    #[test]
    fn custody_amounts_are_exact() {
        assert_eq!(
            custody_msat(&json!(123_456_789_000_i64), "BTC"),
            "1.23456789 BTC"
        );
        assert_eq!(custody_msat(&json!("-1"), "BTC"), "−0.00000000001 BTC");
        assert_eq!(custody_msat(&json!(200_000_000_000_i64), "BTC"), "2 BTC");
        assert_eq!(custody_msat(&json!("x"), "BTC"), "— BTC");
    }

    #[test]
    fn review_packets_validate() {
        let fx = |n: u64| json!({"entries_count": 10, "quarantine_count": n, "report_ready": n == 0, "quarantines": []});
        let a = json!({"schema_version": 1, "workspace_id": "w", "profile_id": "p", "base_input_version": 4,
            "digest": "a".repeat(64), "operations": [{"type": "exclude"}], "before": fx(2), "after": fx(0)});
        assert!(review_artifact(&a).is_some());
        let mut bad = a.clone();
        bad["operations"] = json!([{"type": "delete_everything"}]);
        assert!(review_artifact(&bad).is_none());
        let r = json!({"schema_version": 1, "status": "verified", "id": "r1", "artifact_digest": "a", "created_at": "2026-01-01",
            "result_input_version": 5, "operations": [], "verification": fx(0)});
        assert!(review_receipt(&r).is_some());
    }
}
