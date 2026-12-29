//! Book decisions next to a trace. A blocked trace may stop *before* the relevant
//! transaction. Never claim these book-wide questions belong to the selected coins.
//! Changes go through the same review plan, explicit confirmation and verified
//! receipt as Review and the Assistant. This screen never constructs a custody link.

use rune::{El, TextEdit, col, row, text};
use serde_json::{Value, json};

use super::{
    kit,
    model::{arr, s},
};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::assistant::thread::approval;
use crate::custody::{gaps::model as gaps, model::msat_sats};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button, button_busy};

#[derive(Default)]
struct Pages {
    data: Vec<Value>,
    ticket: Option<Ticket>,
    failed: bool,
}

impl Pages {
    fn cursor(&self) -> Option<&str> {
        self.data.last()?["next_cursor"]
            .as_str()
            .filter(|v| !v.is_empty())
    }
    fn rows(&self, field: &'static str) -> impl Iterator<Item = &Value> {
        self.data.iter().flat_map(move |p| arr(p, field))
    }
}

#[derive(Default)]
pub(super) struct Panel {
    generation: Option<u64>,
    cases: Pages,
    gaps: Pages,
    edit: Option<Edit>,
    error: Option<String>,
    expanded: bool,
    show_all: bool,
}

impl Panel {
    /// A started answer whose question is gone from the whole list ends.
    fn drop_answered(&mut self) {
        let read = |page: &Pages| !page.data.is_empty() && !page.failed && page.cursor().is_none();
        if !read(&self.cases) || !read(&self.gaps) {
            return;
        }
        if !self.shows_edit() {
            self.edit = None;
        }
    }

    /// Whether no answer is started, or its question is among those read.
    fn shows_edit(&self) -> bool {
        self.edit.as_ref().is_none_or(|e| {
            let id = json!(e.id).to_string();
            (self.cases.data.iter().chain(&self.gaps.data)).any(|v| v.to_string().contains(&id))
        })
    }
}

struct Edit {
    id: String,
    class: String,
    amount: TextEdit,
    batch: bool,
    planning: Option<Ticket>,
    preview: Option<(Value, String)>,
}

impl Edit {
    fn new(id: String, class: String) -> Self {
        Self {
            id,
            class,
            amount: TextEdit::new(""),
            batch: false,
            planning: None,
            preview: None,
        }
    }
}

fn panel(app: &App) -> Option<&Panel> {
    Some(&app.provenance.sof.case.as_ref()?.questions)
}
fn panel_mut(app: &mut App) -> &mut Panel {
    &mut app
        .provenance
        .sof
        .case
        .as_mut()
        .expect("mounted case")
        .questions
}

fn read(app: &mut App, gaps: bool) {
    let Some(p) = panel(app) else { return };
    let (page, kind, tag) = if gaps {
        (
            &p.gaps,
            "ui.custody.gaps.list",
            "provenance.sof.questions.gaps",
        )
    } else {
        (
            &p.cases,
            "ui.review.cases",
            "provenance.sof.questions.cases",
        )
    };
    if page.ticket.is_some() {
        return;
    }
    let mut args = json!({"limit":100});
    if let Some(cursor) = page.cursor() {
        args["cursor"] = json!(cursor);
    } else if !page.data.is_empty() {
        return;
    }
    let ticket = app.send_ticket(kind, super::scoped(app, args), tag);
    let p = panel_mut(app);
    let page = if gaps { &mut p.gaps } else { &mut p.cases };
    page.ticket = Some(ticket);
    page.failed = false;
}

pub(super) fn load(app: &mut App) {
    let Some(p) = panel(app) else { return };
    if p.generation == Some(app.book_generation) || app.provenance.sof.review_apply.is_some() {
        return;
    }
    let generation = Some(app.book_generation);
    let p = panel_mut(app);
    // A started answer stays. What was planned for it belongs to the book as it was.
    let edit = (p.edit.take())
        .filter(|e| !e.class.is_empty())
        .map(|e| Edit {
            planning: None,
            preview: None,
            ..e
        });
    *p = Panel {
        generation,
        edit,
        expanded: p.expanded,
        show_all: p.show_all,
        ..Panel::default()
    };
    read(app, false);
    read(app, true);
}

// The plan may be shown only in the book and version the questions came from.
fn matches_scope(app: &App, packet: &Value) -> bool {
    super::scope_value(app).is_some_and(|scope| {
        packet["workspace_id"] == scope["workspace_id"]
            && packet["profile_id"] == scope["profile_id"]
    })
}

fn version(p: &Panel) -> Option<u64> {
    p.cases.data.first()?["input_version"].as_u64()
}

fn plan(app: &mut App, op: Value) {
    let Some(p) = panel(app) else { return };
    let Some(v) = version(p) else { return };
    if p.generation != Some(app.book_generation)
        || super::mutating(app)
        || p.edit
            .as_ref()
            .is_none_or(|e| e.planning.is_some() || e.preview.is_some())
    {
        return;
    }
    let args = super::scoped(app, json!({"expected_input_version":v,"operations":[op]}));
    let ticket = app.send_ticket("ui.review.plan", args, "provenance.sof.questions.plan");
    let p = panel_mut(app);
    p.error = None;
    p.edit.as_mut().expect("editing").planning = Some(ticket);
}

fn apply(app: &mut App) {
    let Some(p) = panel(app) else { return };
    let Some((artifact, key)) = p.edit.as_ref().and_then(|e| e.preview.as_ref()) else {
        return;
    };
    if p.generation != Some(app.book_generation)
        || !matches_scope(app, artifact)
        || artifact["base_input_version"].as_u64() != version(p)
        || super::mutating(app)
    {
        return;
    }
    let args = super::scoped(app, json!({"artifact":artifact,"idempotency_key":key}));
    let digest = s(artifact, "digest").to_owned();
    app.provenance.sof.review_apply = Some((
        app.send_ticket("ui.review.apply", args, "provenance.sof.questions.apply"),
        digest,
    ));
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) {
    if tag == "questions.apply" {
        let Some((ticket, digest)) = app.provenance.sof.review_apply.as_ref() else {
            return;
        };
        if !ticket.answers(app) {
            return;
        }
        let verified = r.error.is_none()
            && approval::review_receipt(&r.data).is_some_and(|v| v["artifact_digest"] == *digest);
        let same = panel(app).is_some_and(|p| {
            p.edit
                .as_ref()
                .and_then(|e| e.preview.as_ref())
                .is_some_and(|(v, _)| v["digest"] == *digest)
        });
        app.provenance.sof.review_apply = None;
        if !verified && same {
            panel_mut(app).error = Some(t("sourceFunds:origin.applyFailed"));
        } else {
            if let Some(case) = app.provenance.sof.case.as_mut() {
                case.questions = Panel::default();
                case.reviewed_fingerprint = None;
            }
            super::invalidate(app);
            app.refresh_reads();
        }
        app.toast(
            if verified {
                ToastTone::Success
            } else {
                ToastTone::Warning
            },
            &t(if verified {
                "sourceFunds:origin.applied"
            } else {
                "sourceFunds:origin.applyFailed"
            }),
            None,
            Some("sof-review"),
        );
        return;
    }
    let Some(p) = panel(app) else { return };
    if p.generation != Some(app.book_generation) {
        return;
    }
    if tag == "questions.plan" {
        if !p
            .edit
            .as_ref()
            .and_then(|e| e.planning.as_ref())
            .is_some_and(|ticket| ticket.answers(app))
        {
            return;
        }
        let valid = r.error.is_none()
            && matches_scope(app, &r.data)
            && approval::review_artifact(&r.data).is_some()
            && version(p) == r.data["base_input_version"].as_u64();
        let p = panel_mut(app);
        let e = p.edit.as_mut().expect("planning");
        e.planning = None;
        if valid {
            e.preview = Some((r.data.clone(), crate::review::model::uuid()));
        } else {
            p.error = Some(t("sourceFunds:origin.planFailed"));
        }
        return;
    }
    let is_gap = tag == "questions.gaps";
    let page = if is_gap { &p.gaps } else { &p.cases };
    if !page
        .ticket
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
    {
        return;
    }
    let failed = r.error.is_some()
        || if is_gap {
            !r.data["gaps"].is_array()
        } else {
            !matches_scope(app, &r.data)
                || !r.data["cases"].is_array()
                || r.data["input_version"].as_u64().is_none()
                || version(p).is_some_and(|v| r.data["input_version"] != v)
        };
    let p = panel_mut(app);
    let page = if is_gap { &mut p.gaps } else { &mut p.cases };
    page.ticket = None;
    page.failed = failed;
    if !failed {
        page.data.push(r.data.clone());
    }
    // The started answer's question can stand on a later page than the first.
    let next = !failed && !p.shows_edit() && page_of(p, is_gap).cursor().is_some();
    p.drop_answered();
    if next {
        read(app, is_gap);
    }
}

fn page_of(p: &Panel, gaps: bool) -> &Pages {
    if gaps { &p.gaps } else { &p.cases }
}

fn quantity(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| *n >= 0)
}

fn sats(v: &Value) -> String {
    quantity(v)
        .map(|m| msat_sats(m.into()))
        .unwrap_or_else(|| "—".to_owned())
}

fn short(id: &str) -> String {
    if id.is_ascii() && id.len() > 16 {
        format!("{}…{}", &id[..8], &id[id.len() - 6..])
    } else {
        id.to_owned()
    }
}

fn supports(case: &Value, op: &str) -> bool {
    arr(case, "supported_operations").iter().any(|o| o == op)
}

/// Headless scene. Preview the actual book's batch, never confirm it.
pub(super) fn scene_batch(app: &mut App, preview: bool) {
    if let Some(case) = app.provenance.sof.case.as_mut() {
        case.open.insert("trace-tools".into());
        case.open.insert("book-questions".into());
    }
    super::prime(app);
    let Some(p) = panel(app) else {
        return;
    };
    let Some(c) = p
        .cases
        .rows("cases")
        .filter(|c| supports(c, "shared_residual_classification"))
        .max_by_key(|c| c["waiting_count"].as_u64().unwrap_or(0))
    else {
        return;
    };
    let row = &c["shared_transaction"];
    let mut edit = Edit::new(s(row, "txid").to_owned(), "network_fee".to_owned());
    edit.batch = true;
    let op = shared_operation(&group(p, row), "network_fee", "");
    panel_mut(app).edit = Some(edit);
    if preview && let Some(op) = op {
        plan(app, op);
    }
}

fn group<'a>(p: &'a Panel, item: &'a Value) -> Vec<&'a Value> {
    let key = s(item, "group_key");
    if key.is_empty() || !item["stale_answer_id"].is_null() {
        return vec![item];
    }
    let mut group = vec![item];
    // Similarity determines which choices we can offer. No answer is applied
    // until the user previews that exact list and confirms the server plan.
    group.extend(
        p.cases
            .rows("cases")
            .filter(|c| supports(c, "shared_residual_classification"))
            .map(|c| &c["shared_transaction"])
            .filter(|v| {
                s(v, "group_key") == key
                    && v["txid"] != item["txid"]
                    && v["suggested_classification"] == item["suggested_classification"]
                    && v["stale_answer_id"].is_null()
            })
            .take(99),
    );
    group
}

fn shared_operation(items: &[&Value], class: &str, amount: &str) -> Option<Value> {
    let mut txids = Vec::new();
    for item in items {
        let id = item["txid"].as_str()?;
        if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) || txids.contains(&id) {
            return None;
        }
        txids.push(id);
    }
    if !(1..=100).contains(&txids.len()) {
        return None;
    }
    let mut op = json!({"type":"shared_residual_classification","txids":txids,"classification":class,"reason":t("sourceFunds:origin.reviewReason")});
    match class {
        "external_payment" | "service_fee" => {
            // On-chain Bitcoin amounts are whole sats. Do not silently interpret
            // punctuation or fall back to a rounded floating-point amount.
            let raw = amount.trim();
            if items.len() != 1 || !raw.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let amount = raw.parse::<i64>().ok()?.checked_mul(1000)?;
            if amount == 0 || amount > quantity(&items[0]["residual_msat"])? {
                return None;
            }
            op["amount_msat"] = json!(amount.to_string());
        }
        "network_fee" => {}
        "external_loss" if items.len() == 1 => {}
        _ => return None,
    }
    Some(op)
}

fn line(tk: &Tk, content: String) -> El {
    text(content)
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap_anywhere()
}

fn actions(tk: &Tk) -> El {
    row().w_full().gap(tk.r(0.5)).flex_wrap().center_y()
}

fn start(tk: &Tk, id: &str, label: &str, class: &str) -> El {
    let id = id.to_owned();
    let class = class.to_owned();
    button(
        tk,
        format!("sof-decide-{id}"),
        Variant::Outline,
        Size::Xs,
        None,
        label,
        true,
    )
    .on_press(move |a: &mut App| {
        let p = panel_mut(a);
        p.error = None;
        p.edit = Some(Edit::new(id.clone(), class.clone()));
    })
}

fn choices(tk: &Tk, e: &Edit, options: &[&'static str], gap: bool) -> El {
    let mut row = actions(tk);
    for &class in options {
        let label = if gap {
            t(&format!("custodyGaps:residual.options.{class}.label"))
        } else {
            t(&format!("sourceFunds:origin.choices.{class}"))
        };
        row = row.child(
            crate::ui::chip(tk, &format!("sof-class-{class}"), &label, e.class == class).on_press(
                move |a: &mut App| {
                    let p = panel_mut(a);
                    p.error = None;
                    if let Some(e) = p.edit.as_mut() {
                        e.class = class.into();
                        e.batch = false;
                        e.amount = TextEdit::new("");
                    }
                },
            ),
        );
    }
    row
}

fn editor(app: &App, tk: &Tk, p: &Panel, e: &Edit, body: El, op: Option<Value>) -> El {
    let applying = app.provenance.sof.review_apply.is_some();
    let mut out = col().w_full().gap(tk.r(0.625));
    let mut buttons = actions(tk);
    if let Some((artifact, _)) = &e.preview {
        out = out.child(approval::proposal_view(
            app,
            tk,
            "sof-review",
            artifact,
            true,
        ));
        buttons = buttons.child(
            button_busy(
                tk,
                "sof-confirm-answer",
                Variant::Outline,
                Size::Sm,
                applying,
                Some(&I::CHECK),
                &t("sourceFunds:origin.apply"),
                !applying && !super::mutating(app),
            )
            .on_press(apply),
        );
    } else {
        let busy = e.planning.is_some();
        if !busy {
            out = out.child(body);
        }
        let mut b = button_busy(
            tk,
            "sof-plan-answer",
            Variant::Outline,
            Size::Sm,
            busy,
            None,
            &t("sourceFunds:origin.preview"),
            op.is_some() && !busy && !super::mutating(app),
        );
        if let Some(op) = op {
            b = b.on_press(move |a: &mut App| plan(a, op.clone()));
        }
        buttons = buttons.child(b);
    }
    if !applying {
        buttons = buttons.child(
            button(
                tk,
                "sof-close-answer",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("sourceFunds:origin.leaveOpen"),
                true,
            )
            .on_press(|a: &mut App| {
                let p = panel_mut(a);
                p.edit = None;
                p.error = None;
            }),
        );
    }
    if let Some(err) = &p.error {
        out = out.child(line(tk, err.clone()));
        buttons = buttons.child(
            button(
                tk,
                "sof-answer-retry",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("sourceFunds:origin.retry"),
                !applying,
            )
            .on_press(|a: &mut App| panel_mut(a).generation = None),
        );
    }
    out.child(buttons)
}

fn box_row(tk: &Tk, title: String, sub: String) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .py(tk.r(0.75))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(text(title).font(tk.tsm(600.0)).color(tk.fg).wrap_anywhere())
        .child(line(tk, sub))
}

fn shared(app: &App, tk: &Tk, p: &Panel, case: &Value) -> El {
    let v = &case["shared_transaction"];
    let id = s(v, "txid");
    let wallets = arr(v, "wallets")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let mut card = box_row(
        tk,
        tr(
            "sourceFunds:origin.difference",
            &[("amount", &sats(&v["residual_msat"]))],
        ),
        tr(
            "sourceFunds:origin.flow",
            &[
                ("wallets", &wallets),
                ("date", &gaps::fmt_date(case["occurred_at"].as_str())),
                ("id", &short(id)),
                ("sent", &gaps::fmt_msat(&v["own_in_msat"], "BTC")),
                ("received", &gaps::fmt_msat(&v["own_out_msat"], "BTC")),
            ],
        ),
    );
    if !v["stale_answer_id"].is_null() {
        card = card.child(line(tk, t("sourceFunds:origin.changed")));
    }
    let suggested = s(v, "suggested_classification");
    let Some(e) = p.edit.as_ref().filter(|e| e.id == id) else {
        if p.edit.is_none() {
            card = card.child(actions(tk).child(start(
                tk,
                id,
                &t("sourceFunds:origin.review"),
                suggested,
            )));
        }
        return card;
    };
    let mut body = col().w_full().gap(tk.r(0.625));
    if suggested == "network_fee" {
        body = body.child(line(tk, t("sourceFunds:origin.suggestion")));
    }
    body = body.child(choices(
        tk,
        e,
        &[
            "network_fee",
            "service_fee",
            "external_payment",
            "external_loss",
        ],
        false,
    ));
    let mut items = vec![v];
    if e.class == "external_loss" {
        body = body.child(line(tk, t("sourceFunds:origin.lossWarning")));
    }
    if matches!(e.class.as_str(), "service_fee" | "external_payment") {
        let label = t("sourceFunds:origin.payment");
        let field = kit::input(
            tk,
            "sof-payment",
            &e.amount,
            &label,
            &t("sourceFunds:origin.wholeSats"),
            |a| &mut panel_mut(a).edit.as_mut().expect("editing payment").amount,
            tk.r(2.25),
        );
        body = body.child(kit::field(tk, &label, field));
    } else if e.class == "network_fee" && v["stale_answer_id"].is_null() {
        let similar = group(p, v);
        if similar.len() > 1 {
            body = body.child(kit::checkbox(
                tk,
                "sof-batch",
                e.batch,
                &tc("sourceFunds:origin.batch", similar.len(), &[]),
                |a| {
                    if let Some(e) = panel_mut(a).edit.as_mut() {
                        e.batch = !e.batch;
                    }
                },
            ));
            if e.batch {
                let list = similar
                    .iter()
                    .map(|v| format!("{} · {}", short(s(v, "txid")), sats(&v["residual_msat"])))
                    .collect::<Vec<_>>()
                    .join("   /   ");
                body = body.child(line(tk, list));
                items = similar;
            }
        }
    }
    let op = shared_operation(&items, &e.class, &e.amount.text);
    card.child(editor(app, tk, p, e, body, op))
}

fn simple(app: &App, tk: &Tk, p: &Panel, card: El, id: &str, label: &str, op: Value) -> El {
    match &p.edit {
        None => {
            let id = id.to_owned();
            card.child(
                actions(tk).child(
                    button(
                        tk,
                        format!("sof-decide-{id}"),
                        Variant::Outline,
                        Size::Xs,
                        None,
                        label,
                        !super::mutating(app) && version(p).is_some(),
                    )
                    .on_press(move |a: &mut App| {
                        panel_mut(a).edit = Some(Edit::new(id.clone(), String::new()));
                        plan(a, op.clone());
                    }),
                ),
            )
        }
        Some(e) if e.id == id => card.child(editor(app, tk, p, e, col(), Some(op))),
        _ => card,
    }
}

fn gap(app: &App, tk: &Tk, p: &Panel, g: &gaps::Gap) -> El {
    let residual = gaps::offer_residual(g);
    let id = &g.gap_id;
    let action = if residual {
        "classify_residual"
    } else {
        match gaps::action_mode(g) {
            gaps::ActionMode::Reopen => "reopen",
            gaps::ActionMode::Revise => "revise",
            _ => "create",
        }
    };
    let title = match action {
        "classify_residual" => tr(
            "sourceFunds:origin.residual",
            &[("amount", &gaps::fmt_msat(&g.residual_msat, &g.asset))],
        ),
        "reopen" => t("sourceFunds:origin.bridged"),
        _ => tr(
            "sourceFunds:origin.gap",
            &[("from", &g.source_wallet_label), ("to", &g.destinations())],
        ),
    };
    let mut card = box_row(
        tk,
        title,
        format!(
            "{} · {} · {}   →   {} · {} · {}",
            g.source_wallet_label,
            gaps::fmt_date(g.started_at.as_deref()),
            gaps::fmt_msat(&g.source_total_msat, &g.asset),
            g.destinations(),
            gaps::fmt_date(g.ended_at.as_deref()),
            gaps::fmt_msat(&g.return_total_msat, &g.asset)
        ),
    );
    let reason = t(if action == "reopen" {
        "sourceFunds:origin.undoReason"
    } else {
        "sourceFunds:origin.gapReason"
    });
    let mut op = json!({"type":"custody_gap","gap_id":id,"action":action,"reason":reason});
    if !residual {
        let undo = action == "reopen";
        if !undo {
            card = card.child(line(tk, t("sourceFunds:origin.bridgeWarning")));
            if g.status == "conflicting" {
                card = card.child(line(tk, t("custodyGaps:warnings.competing_candidates")));
            }
        } else if let Some((class, amount)) = &g.residual_classification {
            let key = format!("custodyGaps:residual.options.{class}.label");
            if crate::i18n::has(&key) {
                card = card.child(line(
                    tk,
                    tr(
                        "custodyGaps:residual.current",
                        &[
                            ("amount", &gaps::fmt_msat(amount, &g.asset)),
                            ("classification", &t(&key)),
                        ],
                    ),
                ));
            }
        }
        return simple(
            app,
            tk,
            p,
            card,
            id,
            &t(if undo {
                "sourceFunds:origin.undo"
            } else {
                "sourceFunds:origin.bridge"
            }),
            op,
        );
    }
    let Some(e) = p.edit.as_ref().filter(|e| e.id == *id) else {
        if p.edit.is_none() {
            card =
                card.child(actions(tk).child(start(tk, id, &t("sourceFunds:origin.review"), "")));
        }
        // Keep the original confirmation reversible even while the residual
        // still needs attention.
        return simple(
            app,
            tk,
            p,
            card,
            &format!("reopen-{id}"),
            &t("sourceFunds:origin.undo"),
            json!({"type":"custody_gap","gap_id":id,"action":"reopen","reason":t("sourceFunds:origin.undoReason")}),
        );
    };
    op["classification"] = json!(e.class);
    let mut body =
        col()
            .w_full()
            .gap(tk.r(0.5))
            .child(choices(tk, e, &gaps::RESIDUAL_CLASSIFICATIONS, true));
    if !e.class.is_empty() {
        body = body.child(line(
            tk,
            t(&format!(
                "custodyGaps:residual.options.{}.description",
                e.class
            )),
        ));
    }
    card.child(editor(
        app,
        tk,
        p,
        e,
        body,
        (!e.class.is_empty()).then_some(op),
    ))
}

/// A confirmed bridge can leave the candidate scan before its residual
/// is classified. Keep the latest recorded review beside live candidates,
/// preferring current state when both streams contain the same gap.
fn book_gaps(p: &Panel) -> Vec<gaps::Gap> {
    let mut list = gaps::collect_pages(&p.gaps.data);
    for row in p.cases.rows("resolved_gaps") {
        let id = s(row, "gap_id");
        if !id.is_empty() && !list.iter().any(|g| g.gap_id == id) {
            list.push(gaps::Gap::parse(row));
        }
    }
    list.sort_by_key(|g| std::cmp::Reverse((gaps::offer_residual(g), g.affected_disposals)));
    list
}

pub(super) fn view(app: &App, tk: &Tk) -> Option<El> {
    let p = panel(app)?;
    if p.generation != Some(app.book_generation) {
        return None;
    }
    let mut cases: Vec<_> = p
        .cases
        .rows("cases")
        .filter(|c| {
            supports(c, "shared_residual_classification")
                || (c["reason"] == "privacy_hop_unresolved" && supports(c, "kind_override"))
        })
        .collect();
    cases.sort_by_key(|case| std::cmp::Reverse(case["waiting_count"].as_u64().unwrap_or(0)));
    let gaps = book_gaps(p);
    let answers: Vec<_> = p.cases.rows("shared_answers").collect();
    let pending = gaps
        .iter()
        .filter(|g| g.in_queue() || gaps::offer_residual(g));
    let recent: Vec<_> = gaps
        .iter()
        .filter(|g| g.status == "resolved" && !gaps::offer_residual(g))
        .collect();
    let count = cases.len() + pending.clone().count();
    let done = answers.len() + recent.len();
    let failed = p.cases.failed || p.gaps.failed;
    let more = p.cases.cursor().is_some() || p.gaps.cursor().is_some();
    if count == 0 && done == 0 && !failed && !more {
        return None;
    }
    let title = tc("sourceFunds:origin.questions", count, &[]);
    let open = app.provenance.sof.case.as_ref()?.is_open("book-questions");
    let section = |body| {
        super::target::optional_section(
            tk,
            "sof-book-review",
            open,
            &I::GIT_BRANCH,
            &title,
            Some(t(if failed {
                "sourceFunds:origin.readFailed"
            } else {
                "sourceFunds:origin.scope"
            })),
            |a| super::target::toggle_open(a, "book-questions"),
            body,
        )
    };
    if !open {
        return Some(section(col()));
    }
    let mut out = col().w_full().gap(tk.r(0.5));
    let hidden = app.prefs.hide_sensitive();
    if hidden {
        out = out.child(line(tk, t("sourceFunds:origin.hidden")));
    } else {
        let limit = if p.show_all || p.edit.is_some() {
            usize::MAX
        } else {
            2
        };
        let remaining = limit.saturating_sub(cases.len());
        for case in cases.into_iter().take(limit) {
            if supports(case, "shared_residual_classification") {
                out = out.child(shared(app, tk, p, case));
            } else {
                let id = s(case, "transaction_id");
                let title = if quantity(&case["receipt_msat"]).is_some_and(|n| n > 0) {
                    tr(
                        "sourceFunds:origin.gain",
                        &[("amount", &sats(&case["receipt_msat"]))],
                    )
                } else {
                    t("sourceFunds:origin.reviewReceipt")
                };
                let sub = [
                    s(case, "wallet").to_owned(),
                    gaps::fmt_date(case["occurred_at"].as_str()),
                    short(id),
                ]
                .into_iter()
                .filter(|v| !v.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                let op = json!({"type":"kind_override","transaction_id":id,"kind":"income","reason":t("sourceFunds:origin.incomeReason")});
                out = out.child(simple(
                    app,
                    tk,
                    p,
                    box_row(tk, title, sub),
                    id,
                    &t("sourceFunds:origin.income"),
                    op,
                ));
            }
        }
        for item in pending.take(remaining) {
            out = out.child(gap(app, tk, p, item));
        }
        if count > 2 && p.edit.is_none() {
            let label = t(if p.show_all {
                "sourceFunds:origin.showLess"
            } else {
                "sourceFunds:origin.showAll"
            });
            out = out.child(kit::summary(
                tk,
                "sof-questions-all",
                p.show_all,
                &label,
                tk.tsm(500.0),
                tk.fg,
                |a| {
                    let p = panel_mut(a);
                    p.show_all = !p.show_all;
                },
            ));
        }
        if done > 0 && (p.edit.is_none() || p.expanded) {
            out = out.child(kit::summary(
                tk,
                "sof-answers",
                p.expanded,
                &tc("sourceFunds:origin.answers", done, &[]),
                tk.tsm(500.0),
                tk.fg,
                |a| {
                    if a.provenance.sof.review_apply.is_none() {
                        let p = panel_mut(a);
                        p.expanded = !p.expanded;
                        p.edit = None;
                    }
                },
            ));
            if p.expanded {
                for v in answers {
                    let id = s(v, "txid");
                    let title = t(&format!(
                        "sourceFunds:origin.choices.{}",
                        s(v, "classification")
                    ));
                    let sub = format!(
                        "{} · {} · {}",
                        short(id),
                        gaps::fmt_date(v["created_at"].as_str()),
                        sats(&v["residual_msat"])
                    );
                    let op = json!({"type":"undo_shared_residual","txids":[id],"reason":t("sourceFunds:origin.undoReason")});
                    out = out.child(simple(
                        app,
                        tk,
                        p,
                        box_row(tk, title, sub),
                        &format!("undo-{id}"),
                        &t("sourceFunds:origin.undo"),
                        op,
                    ));
                }
                for item in recent {
                    out = out.child(gap(app, tk, p, item));
                }
            }
        }
    }
    if failed {
        out = out
            .child(line(tk, t("sourceFunds:origin.readFailed")))
            .child(
                actions(tk).child(
                    button(
                        tk,
                        "sof-questions-retry",
                        Variant::Outline,
                        Size::Xs,
                        None,
                        &t("sourceFunds:origin.retry"),
                        true,
                    )
                    .on_press(|a: &mut App| panel_mut(a).generation = None),
                ),
            );
    } else if more && p.edit.is_none() {
        let busy = p.cases.ticket.is_some() || p.gaps.ticket.is_some();
        out = out.child(
            actions(tk).child(
                button_busy(
                    tk,
                    "sof-questions-more",
                    Variant::Outline,
                    Size::Xs,
                    busy,
                    None,
                    &t("sourceFunds:origin.more"),
                    !busy,
                )
                .on_press(|a: &mut App| {
                    read(a, false);
                    read(a, true);
                }),
            ),
        );
    }
    Some(section(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};
    use crate::provenance::sof::{Case, Draft};

    fn row(hex: &str) -> Value {
        json!({"txid":hex.repeat(64),"residual_msat":302000,"group_key":"a","suggested_classification":"network_fee"})
    }

    #[test]
    fn a_reviewed_gap_keeps_its_follow_up_until_the_residual_is_classified() {
        let mut p = Panel::default();
        let mut gap = json!({"gap_id":"cg","status":"resolved","residual_msat":2_000_000});
        p.cases.data.push(json!({"resolved_gaps":[gap]}));
        let items = book_gaps(&p);
        assert!(gaps::offer_residual(&items[0]));
        gap["residual_classification"] =
            json!({"classification":"network_fee","amount_msat":2_000_000});
        p.gaps.data.push(json!({"gaps":[gap]}));
        let items = book_gaps(&p);
        assert_eq!(items.len(), 1);
        assert!(!gaps::offer_residual(&items[0]));
        assert_eq!(gaps::action_mode(&items[0]), gaps::ActionMode::Reopen);
    }

    #[test]
    fn payment_is_a_positive_exact_single_transaction_amount() {
        let a = row("a");
        let b = row("b");
        for class in ["external_payment", "service_fee"] {
            for bad in ["", "-2", "0", "1.2", "3,2", "303", "999999999999999999"] {
                assert!(shared_operation(&[&a], class, bad).is_none());
            }
            assert!(shared_operation(&[&a, &b], class, "50").is_none());
            let op = shared_operation(&[&a], class, "000102").unwrap();
            assert_eq!(op["amount_msat"], "102000");
            assert_eq!(op["txids"], json!([a["txid"]]));
        }
        for bad in [vec![], vec![&a, &a], vec![&Value::Null]] {
            assert!(shared_operation(&bad, "network_fee", "").is_none());
        }
        assert!(shared_operation(&[&a], "", "").is_none());
    }

    #[test]
    fn batch_never_includes_stale_different_or_unsupported_questions() {
        let a = row("a");
        let b = row("b");
        let mut stale = row("c");
        stale["stale_answer_id"] = json!("old");
        let mut other = row("d");
        other["group_key"] = json!("other");
        let mut suggestion = row("e");
        suggestion["suggested_classification"] = Value::Null;
        let mut p = Panel::default();
        let mut cases = [&a, &b, &stale, &other, &suggestion]
            .map(|v| {
                json!({
                    "shared_transaction":v,"supported_operations":["shared_residual_classification"]
                })
            })
            .to_vec();
        cases.push(json!({"shared_transaction":row("f")}));
        p.cases.data.push(json!({"cases":cases}));
        assert_eq!(group(&p, &a), vec![&a, &b]);
        assert_eq!(group(&p, &stale), vec![&stale]);
        let op = shared_operation(&group(&p, &a), "network_fee", "").unwrap();
        assert_eq!(op["txids"], json!([a["txid"], b["txid"]]));
        assert!(op.get("amount_msat").is_none());
    }

    /// The book was read again: the started answer waits for its question, also on a later page,
    /// and ends only once that is gone.
    #[test]
    fn a_started_answer_stays_until_its_question_is_gone() {
        let kind = "ui.review.cases";
        for gone in [false, true] {
            let mut app = quiet_app();
            app.provenance.sof.scope = Some(Ok(("ws".into(), "p".into())));
            app.provenance.sof.case = Some(Case::new(&Draft::default(), "tx"));
            let mut edit = Edit::new("mine".into(), "external_payment".into());
            edit.amount = TextEdit::new("42");
            edit.preview = Some((json!({}), "old".into()));
            panel_mut(&mut app).edit = Some(edit);
            load(&mut app);
            let answered = |app: &mut App, kind: &str, data: Value| {
                crate::app::tests::drop_answers(app);
                let asked = app.pending.iter().find(|(_, (_, k, _))| k == kind);
                let id = asked.expect("a page is read").0.clone();
                answer(app, &id, kind, data);
                app.pump();
            };
            answered(&mut app, "ui.custody.gaps.list", json!({"gaps":[]}));
            let page = |id: &str, next: Value| {
                json!({"workspace_id":"ws","profile_id":"p","input_version":23,
                    "cases":[{"shared_transaction":{"txid":id}}],"next_cursor":next})
            };
            answered(&mut app, kind, page("first", json!("more")));
            assert!(panel(&app).unwrap().edit.is_some());
            let id = if gone { "another" } else { "mine" };
            answered(&mut app, kind, page(id, Value::Null));
            let edit = panel(&app).unwrap().edit.as_ref();
            assert_eq!(
                edit.map(|e| e.amount.text.as_str()),
                (!gone).then_some("42")
            );
            assert!(edit.is_none_or(|e| e.preview.is_none()), "planned again");
        }
    }

    #[test]
    fn questions_require_the_current_scope_generation_and_request() {
        let mut app = quiet_app();
        app.provenance.sof.scope = Some(Ok(("ws".into(), "p".into())));
        app.provenance.sof.case = Some(Case::new(&Draft::default(), "tx"));
        panel_mut(&mut app).generation = Some(app.book_generation);
        let tag = "provenance.sof.questions.cases";
        let kind = "ui.review.cases";
        let page = json!({"workspace_id":"ws","profile_id":"p","cases":[],"input_version":23});
        let (old, _) = inject_ticket(&mut app, kind, tag);
        let (now, ticket) = inject_ticket(&mut app, kind, tag);
        panel_mut(&mut app).cases.ticket = Some(ticket);
        answer(&mut app, &old, kind, page.clone());
        app.pump();
        assert_eq!(version(panel(&app).unwrap()), None);
        let mut wrong = page.clone();
        wrong["profile_id"] = json!("other");
        answer(&mut app, &now, kind, wrong);
        app.pump();
        assert!(panel(&app).unwrap().cases.failed);
        assert_eq!(version(panel(&app).unwrap()), None);
        let (id, ticket) = inject_ticket(&mut app, kind, tag);
        panel_mut(&mut app).cases.ticket = Some(ticket);
        app.book_generation += 1;
        answer(&mut app, &id, kind, page.clone());
        app.pump();
        assert_eq!(version(panel(&app).unwrap()), None);
        panel_mut(&mut app).generation = Some(app.book_generation);
        let (id, ticket) = inject_ticket(&mut app, kind, tag);
        panel_mut(&mut app).cases.ticket = Some(ticket);
        answer(&mut app, &id, kind, page);
        app.pump();
        assert_eq!(version(panel(&app).unwrap()), Some(23));
    }
}
