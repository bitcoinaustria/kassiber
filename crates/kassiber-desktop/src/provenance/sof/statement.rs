//! Compact statement editor. Inspecting a file never selects or shares it.
//! Draft entries only become case inputs when the holder accepts them.
use super::{
    kit,
    model::{arr, s},
};
use crate::{
    app::{App, Reply, Ticket},
    i18n::t,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Panel {
    pub recipe: Value,
    pub edit: Option<Edit>,
    pending: Option<(Value, Edit)>,
    invalid: bool,
    ticket: Option<Ticket>,
    inspected: Value,
    error: bool,
}
impl Panel {
    pub(super) fn clear_releases(&mut self) {
        // The new edition has a different preview. Roll back an unvalidated
        // submission and let the holder reapply the draft with fresh consent.
        let (mut recipe, mut edit) = match self.pending.take() {
            Some((before, draft)) => (before, Some(draft)),
            None => (std::mem::take(&mut self.recipe), self.edit.take()),
        };
        if let Some(draft) = &mut edit {
            draft.share = false;
            draft.share_quantity = false;
            draft.release = "internal".into();
        }
        if let Some(rows) = recipe.get_mut("purchases").and_then(Value::as_array_mut) {
            for row in rows {
                row["share"] = Value::Bool(false);
                if let Some(fields) = row.as_object_mut() {
                    fields.remove("share_quantity");
                }
            }
        }
        if let Some(rows) = recipe.get_mut("documents").and_then(Value::as_array_mut) {
            for row in rows {
                row["release"] = "internal".into();
            }
        }
        if recipe["sale"].is_object() {
            recipe["sale"]["share"] = Value::Bool(false);
        }
        *self = Self {
            recipe,
            edit,
            ..Self::default()
        };
    }
    // Until the server validates the submitted recipe, retain the exact
    // form and the previous entries, including document release choices.
    pub(super) fn validated(&mut self, ok: bool) {
        if let Some((before, edit)) = self.pending.take()
            && !ok
        {
            self.recipe = before;
            self.edit = Some(edit);
            self.invalid = true;
        }
    }
    pub fn originals(&self) -> bool {
        arr(&self.recipe, "documents")
            .iter()
            .any(|d| d["release"] == "original")
    }
}
pub(super) struct Edit {
    mode: &'static str,
    subject: String,
    role: String,
    attachment: String,
    release: String,
    price: TextEdit,
    date: TextEdit,
    amount: TextEdit,
    kind: String,
    from: String,
    include_origin: bool,
    parts: Vec<Value>,
    availability: String,
    share: bool,
    share_quantity: bool,
}
impl Edit {
    fn new(mode: &'static str, id: &str) -> Self {
        Self {
            mode,
            subject: id.into(),
            role: "receipt".into(),
            attachment: String::new(),
            release: "internal".into(),
            price: TextEdit::new(""),
            date: TextEdit::new(""),
            amount: TextEdit::new(""),
            kind: "unknown".into(),
            from: "unknown".into(),
            include_origin: false,
            parts: vec![],
            availability: "declared".into(),
            share: false,
            share_quantity: false,
        }
    }
    fn purchase(row: &Value) -> Self {
        let mut edit = Self::new("purchase", s(row, "source_id"));
        edit.price = TextEdit::new(number(s(row, "eur"), false));
        edit.parts = arr(row, "origins").to_vec();
        edit.include_origin = !edit.parts.is_empty();
        if let Some(status) = row["availability"].as_str() {
            edit.availability = status.into();
        }
        edit.share = row["share"] == true;
        edit.share_quantity = edit.share && row["share_quantity"] == true;
        edit
    }
    fn part(&self) -> Value {
        let mut v = json!({"kind":self.kind,"eur":if self.amount.text.is_empty() && self.parts.is_empty(){money(&self.price)}else{money(&self.amount)}});
        if self.kind == "savings" {
            v["from"] = json!(self.from);
        }
        v
    }
    fn entry(&self) -> Value {
        let mut entry = match self.mode {
            "sale" => json!({"date":self.date.text,"eur":money(&self.price),"share":self.share}),
            "purchase" if !self.include_origin => json!({
                "source_id":self.subject,"eur":money(&self.price),"origins":[],
                "availability":"declared","share":self.share
            }),
            "purchase" => {
                let mut parts = self.parts.clone();
                if parts.is_empty() || !self.amount.text.is_empty() {
                    parts.push(self.part());
                }
                json!({"source_id":self.subject,"eur":money(&self.price),"origins":parts,"availability":self.availability,"share":self.share})
            }
            _ => {
                json!({"attachment_id":self.attachment,"subject":self.subject,"role":self.role,"release":self.release})
            }
        };
        if self.mode == "purchase" && self.share && self.share_quantity {
            entry["share_quantity"] = json!(true);
        }
        entry
    }
}
fn money(v: &TextEdit) -> String {
    v.text.trim().replace(',', ".")
}
fn panel(a: &mut App) -> &mut Panel {
    let c = a.provenance.sof.case.as_mut().expect("case");
    c.reviewed_fingerprint = None;
    &mut c.statement
}
fn edit(a: &mut App) -> &mut Edit {
    panel(a).edit.as_mut().expect("open statement editor")
}
fn label(key: &str) -> String {
    t(&format!("sourceFunds:proof.{key}"))
}
fn line(tk: &Tk, v: String) -> El {
    text(v)
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap_anywhere()
}
fn action(tk: &Tk, id: &str, key: &str) -> El {
    button(
        tk,
        format!("sof-proof-{id}"),
        Variant::Outline,
        Size::Sm,
        None,
        &label(key),
        true,
    )
}
fn start(a: &mut App, e: Edit) {
    if let Some(c) = a.provenance.sof.case.as_mut() {
        c.open.remove("match-details");
    }
    let p = panel(a);
    p.inspected = Value::Null;
    p.error = false;
    p.edit = Some(e);
}
fn apply(a: &mut App) {
    let p = panel(a);
    let Some(e) = p.edit.take() else { return };
    let entry = e.entry();
    let mode = e.mode;
    p.invalid = false;
    p.pending = Some((p.recipe.clone(), e));
    if mode == "sale" {
        p.recipe["sale"] = entry;
        return;
    }
    let key = if mode == "purchase" {
        "purchases"
    } else {
        "documents"
    };
    let mut list = arr(&p.recipe, key).to_vec();
    if key == "documents" {
        for other in &mut list {
            if other["attachment_id"] == entry["attachment_id"] {
                other["release"] = entry["release"].clone();
            }
        }
    }
    list.retain(|d| {
        if key == "purchases" {
            d["source_id"] != entry["source_id"]
        } else {
            d["attachment_id"] != entry["attachment_id"]
                || d["role"] != entry["role"]
                || d["subject"] != entry["subject"]
        }
    });
    list.push(entry);
    p.recipe[key] = json!(list);
}
fn inspect(a: &mut App) {
    let Some(c) = a.provenance.sof.case.as_ref() else {
        return;
    };
    let Some(e) = &c.statement.edit else { return };
    let args = json!({"attachment_id":e.attachment,"target_transaction":c.selected_target()});
    let ticket = a.send_ticket(
        "ui.source_funds.evidence.inspect",
        super::scoped(a, args),
        "provenance.sof.statement.inspect",
    );
    let p = panel(a);
    p.ticket = Some(ticket);
    p.inspected = Value::Null;
    p.error = false;
}
fn pick(a: &mut App, tx: &mut Tx) {
    let Some(scope) = super::scope_value(a) else {
        return;
    };
    let generation = a.book_generation;
    let id = super::selected_tx_id(a);
    if id.is_empty() {
        return;
    }
    tx.open_file(
        rune::FileDialogOptions {
            title: label("attach"),
            ..Default::default()
        },
        move |a: &mut App, result, _tx: &mut Tx| {
            if generation != a.book_generation
                || super::scope_value(a).as_ref() != Some(&scope)
                || super::selected_tx_id(a) != id
                || a.provenance.sof.case.is_none()
            {
                return;
            }
            let Ok(Some(path)) = result else { return };
            let args =
                json!({"transaction":id,"file_path":path.to_string_lossy(),"expected_scope":scope});
            let ticket = a.send_ticket(
                "ui.attachments.add",
                args,
                "provenance.sof.statement.attach",
            );
            panel(a).ticket = Some(ticket);
        },
    );
}
pub(super) fn reply(a: &mut App, tag: &str, r: &Reply) {
    let Some(c) = a.provenance.sof.case.as_ref() else {
        return;
    };
    if !c.statement.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    let p = panel(a);
    p.ticket = None;
    p.error = r.error.is_some();
    if tag == "statement.attach" {
        if r.error.is_none() {
            a.refresh_reads();
            super::invalidate(a);
        }
    } else if p
        .edit
        .as_ref()
        .is_some_and(|e| e.attachment == s(&r.data, "attachment_id"))
    {
        p.inspected = r.data.clone();
    }
}
const ORIGINS: &[&str] = &[
    "unknown",
    "salary",
    "savings",
    "business",
    "gift",
    "inheritance",
    "asset_sale",
    "investment",
    "rent",
    "pension",
    "other",
];
fn options(keys: &[&str]) -> Vec<(String, String, bool)> {
    keys.iter()
        .map(|k| (k.to_string(), label(k), false))
        .collect()
}
fn input(tk: &Tk, key: &str, v: &TextEdit, access: kit::EditFn) -> El {
    let l = label(key);
    kit::field(
        tk,
        &l,
        kit::input(tk, &format!("proof-{key}"), v, &l, "", access, tk.r(2.25)),
    )
}
pub(super) fn number(raw: &str, hidden: bool) -> String {
    if hidden {
        return "••••".into();
    }
    if crate::i18n::lang().is_german() {
        raw.replace('.', ",")
    } else {
        raw.into()
    }
}
fn date(raw: &str) -> String {
    crate::format::Day::parse(raw)
        .map(|d| d.numeric_ui())
        .unwrap_or_else(|| raw.into())
}
fn summary(v: &Value, hidden: bool, req: &Value) -> String {
    if v["role"].is_string() {
        return format!("{} · {}", label(s(v, "role")), label(s(v, "release")));
    }
    let mut words = if v["source_id"].is_string() {
        vec![purchase_label(req, v, hidden)]
    } else {
        vec![
            label("sale"),
            date(s(v, "date")),
            format!("{} EUR", number(s(v, "eur"), hidden)),
        ]
    };
    for part in arr(v, "origins") {
        words.push(part_label(part, hidden));
    }
    if v["availability"].is_string()
        && (!arr(v, "origins").is_empty() || v["availability"] != "declared")
    {
        words.push(label(s(v, "availability")));
    }
    words.join(" · ")
}
pub(super) fn path_values(amounts: &Value, hidden: bool) -> String {
    let btc = |key: &str| super::disclose::quantity(&amounts[key], "BTC", hidden);
    crate::i18n::tr(
        "sourceFunds:review.pathValues",
        &[
            ("shared", &btc("shared_msat")),
            ("ordinary", &btc("ordinary_msat")),
            ("fee", &btc("fee_msat")),
        ],
    )
}

fn difference(field: &str, v: &Value, hidden: bool) -> String {
    if hidden && field == "target_amount_msat" {
        return number("", true);
    }
    match v {
        Value::Array(values) if !values.is_empty() => values
            .iter()
            .map(|v| difference(field, v, hidden))
            .collect::<Vec<_>>()
            .join(" / "),
        Value::String(id) => id.clone(),
        Value::Object(_) if v["references"].is_array() => {
            if v["amounts"].is_object() {
                path_values(&v["amounts"], hidden)
            } else {
                t("sourceFunds:review.paymentPath")
            }
        }
        Value::Object(_) if v["net_eur"].is_string() => {
            format!(
                "{} · {} EUR",
                date(s(v, "date")),
                number(s(v, "net_eur"), hidden)
            )
        }
        Value::Object(_) if v["role"].is_string() => {
            format!(
                "{} · {}",
                summary(v, hidden, &Value::Null),
                s(v, "kind").to_uppercase()
            )
        }
        Value::Object(_) => std::iter::once(date(s(v, "date")))
            .filter(|day| !day.is_empty())
            .chain(purchase_quantity(v, hidden))
            .chain(std::iter::once(format!(
                "{} EUR",
                number(s(v, "eur"), hidden)
            )))
            .chain(arr(v, "origins").iter().map(|v| part_label(v, hidden)))
            .chain(std::iter::once(label(s(v, "availability"))))
            .collect::<Vec<_>>()
            .join(" · "),
        _ => label("none"),
    }
}
fn part_label(v: &Value, hidden: bool) -> String {
    let from = if v["from"].is_string() {
        format!(" ({})", label(s(v, "from")))
    } else {
        String::new()
    };
    format!(
        "{}{} {} EUR",
        label(s(v, "kind")),
        from,
        number(s(v, "eur"), hidden)
    )
}
fn inspection_hints(local: &Value, hidden: bool) -> String {
    let mut hints = Vec::new();
    for key in ["sender", "date"] {
        if !s(local, key).is_empty() {
            if key == "date" {
                let sent = s(local, key);
                let day = sent.get(..10).unwrap_or(sent);
                if !arr(local, "dates").iter().any(|d| d == day) {
                    hints.push(date(day));
                }
            } else {
                hints.push(s(local, key).to_owned());
            }
        }
    }
    hints.extend(
        arr(local, "dates")
            .iter()
            .filter_map(Value::as_str)
            .map(date),
    );
    for (key, unit) in [("eur", "EUR"), ("btc_msat", "msat")] {
        for raw in arr(local, key).iter().filter_map(Value::as_str) {
            hints.push(format!("{} {unit}", number(raw, hidden)));
        }
    }
    hints.join(" · ")
}

fn editor(app: &App, tk: &Tk, layer: &mut Vec<El>, e: &Edit, p: &Panel, ctx: &Value) -> El {
    let mut out = col().w_full().gap(tk.r(0.625));
    let target = s(&ctx["target"], "transaction_id");
    macro_rules! select {
        ($id:literal,$key:literal,$opts:expr,$field:ident,$f:expr) => {{
            let l = label($key);
            out = out.child(kit::field(
                tk,
                &l,
                kit::select(
                    app,
                    tk,
                    layer,
                    $id,
                    &l,
                    $opts,
                    &e.$field,
                    &label("choose"),
                    tk.r(2.25),
                    $f,
                ),
            ));
        }};
    }
    if e.mode == "document" {
        out = out.child(line(tk, label("localFile")));
        let file = arr(ctx, "evidence")
            .iter()
            .find(|a| s(a, "id") == e.attachment);
        out = out.child(line(tk, file.map(|f| s(f, "label")).unwrap_or("").into()));
        if p.ticket.is_none() {
            out = out.child(row().child(action(tk, "inspect", "inspect").on_press(inspect)));
        } else {
            out = out.child(line(tk, label("reading")));
        }
        if p.inspected.is_object() {
            out = out
                .child(text(label("candidate")).font(tk.tsm(600.0)).color(tk.fg))
                .child(line(tk, label("partial")));
            out = out.child(line(
                tk,
                inspection_hints(&p.inspected["local_candidates"], app.prefs.hide_sensitive()),
            ));
            if p.inspected["suggested_purchase"].is_null() {
                out = out.child(line(tk, label("noSuggestion")));
            }
            if let Some(id) = p.inspected["suggested_purchase"].as_str()
                && let Some(purchase) = arr(&ctx["requirements"], "purchases")
                    .iter()
                    .find(|r| r["source_id"] == id)
                && (e.role != "purchase" || e.subject != id)
            {
                let id = id.to_owned();
                out =
                    out.child(line(
                        tk,
                        purchase_label(&ctx["requirements"], purchase, app.prefs.hide_sensitive()),
                    ))
                    .child(row().child(
                        action(tk, "suggested", "selectPurchase").on_press(move |a: &mut App| {
                            let e = edit(a);
                            e.subject = id.clone();
                            e.role = "purchase".into();
                            e.release = "internal".into();
                        }),
                    ));
            }
            let matches = arr(&p.inspected, "matches");
            if !matches.is_empty() {
                let open = app
                    .provenance
                    .sof
                    .case
                    .as_ref()
                    .is_some_and(|c| c.is_open("match-details"));
                out = out.child(kit::summary(
                    tk,
                    "sof-match-details",
                    open,
                    &label("showMatches"),
                    tk.tsm(500.0),
                    tk.fg,
                    |a| super::target::toggle_open(a, "match-details"),
                ));
                if open {
                    for item in matches {
                        let subject = s(item, "subject");
                        let name = arr(&ctx["requirements"], "purchases")
                            .iter()
                            .find(|v| v["source_id"] == subject)
                            .map(|v| {
                                purchase_label(&ctx["requirements"], v, app.prefs.hide_sensitive())
                            })
                            .unwrap_or_else(|| super::model::short_id(subject));
                        let mut words = vec![name];
                        for k in ["reasons", "conflicts"] {
                            let fields: Vec<_> = arr(item, k)
                                .iter()
                                .filter_map(Value::as_str)
                                .map(label)
                                .collect();
                            if !fields.is_empty() {
                                words.push(format!("{} ({})", label(k), fields.join(", ")));
                            }
                        }
                        out = out.child(line(tk, words.join(" · ")));
                    }
                }
            }
        }
        let mut roles = vec!["receipt", "transfer", "swap"];
        if !arr(&ctx["requirements"], "purchases").is_empty() {
            roles.extend(["purchase", "funding"]);
        }
        if p.recipe["sale"].is_object() {
            roles.push("sale");
        }
        let target = target.to_owned();
        select!("proof-role", "role", options(&roles), role, move |a, v| {
            let e = edit(a);
            e.role = v.into();
            e.subject = if matches!(v, "receipt" | "sale") {
                target.clone()
            } else {
                String::new()
            };
        });
        if !matches!(e.role.as_str(), "receipt" | "sale") {
            let subjects = if matches!(e.role.as_str(), "purchase" | "funding") {
                arr(&ctx["requirements"], "purchases")
                    .iter()
                    .map(|v| {
                        (
                            s(v, "source_id").into(),
                            purchase_label(&ctx["requirements"], v, app.prefs.hide_sensitive()),
                            false,
                        )
                    })
                    .collect()
            } else {
                arr(&ctx["report"]["graph"], "nodes")
                    .iter()
                    .filter(|v| v["node_type"] == "transaction")
                    .map(|v| {
                        (
                            s(v, "transaction_id").to_string(),
                            format!(
                                "{} · {} · {}",
                                s(v, "wallet"),
                                s(v, "occurred_at"),
                                super::model::short_id(s(v, "transaction_id"))
                            ),
                            false,
                        )
                    })
                    .collect()
            };
            select!("proof-subject", "subject", subjects, subject, |a, v| {
                edit(a).subject = v.into()
            });
        }
        select!(
            "proof-release",
            "release",
            options(&["internal", "summary", "original"]),
            release,
            |a, v| edit(a).release = v.into()
        );
        out = out.child(line(
            tk,
            label(if e.release == "original" {
                "originalWarning"
            } else if e.release == "internal" {
                "internalHint"
            } else {
                "releaseHint"
            }),
        ));
    } else {
        if e.mode == "sale" {
            out =
                out.child(line(tk, label("saleHint")))
                    .child(input(tk, "saleDate", &e.date, |a| &mut edit(a).date));
        }
        out = out.child(input(
            tk,
            if e.mode == "sale" { "net" } else { "price" },
            &e.price,
            |a| &mut edit(a).price,
        ));
        if e.mode == "purchase" {
            out = out.child(kit::checkbox(
                tk,
                "proof-include-origin",
                e.include_origin,
                &label("addOrigin"),
                |a| {
                    let e = edit(a);
                    e.include_origin = !e.include_origin;
                },
            ));
        }
        if e.mode == "purchase" && e.include_origin {
            for (i, v) in e.parts.iter().enumerate() {
                out = out.child(
                    row()
                        .center_y()
                        .gap(tk.r(0.5))
                        .child(line(tk, part_label(v, app.prefs.hide_sensitive())))
                        .child(action(tk, &format!("remove-part-{i}"), "remove").on_press(
                            move |a: &mut App| {
                                edit(a).parts.remove(i);
                            },
                        )),
                );
            }
            select!("proof-origin", "origin", options(ORIGINS), kind, |a, v| {
                edit(a).kind = v.into()
            });
            if e.kind == "savings" {
                select!(
                    "proof-savings",
                    "from",
                    options(ORIGINS)
                        .into_iter()
                        .filter(|(k, _, _)| k != "savings")
                        .collect(),
                    from,
                    |a, v| edit(a).from = v.into()
                );
            }
            out = out
                .child(input(tk, "split", &e.amount, |a| &mut edit(a).amount))
                .child(
                    row().child(action(tk, "add-part", "addPart").on_press(|a: &mut App| {
                        let e = edit(a);
                        if !e.amount.text.trim().is_empty() {
                            e.parts.push(e.part());
                            e.amount = TextEdit::new("");
                            e.kind = "unknown".into();
                            e.from = "unknown".into();
                        }
                    })),
                );
            select!(
                "proof-status",
                "status",
                options(&["declared", "unavailable", "unknown"]),
                availability,
                |a, v| edit(a).availability = v.into()
            );
        }
        out = out.child(kit::checkbox(
            tk,
            "proof-share",
            e.share,
            &label("share"),
            |a| {
                let e = edit(a);
                e.share = !e.share;
                e.share_quantity = false;
            },
        ));
        if e.mode == "purchase"
            && e.share
            && let Some(amount) = arr(&ctx["requirements"], "purchases")
                .iter()
                .find(|v| v["source_id"] == e.subject)
                .and_then(|v| purchase_quantity(v, app.prefs.hide_sensitive()))
        {
            out = out.child(kit::checkbox(
                tk,
                "proof-share-quantity",
                e.share_quantity,
                &quantity_choice(&amount),
                |a| {
                    let e = edit(a);
                    e.share_quantity = !e.share_quantity;
                },
            ));
        }
        if e.mode == "purchase" && e.share && !e.share_quantity {
            out = out.child(line(tk, label("priceOnlyHint")));
        }
    }
    let mut actions = row().gap(tk.r(0.5));
    if p.ticket.is_none() && !e.subject.is_empty() {
        actions = actions.child(
            button(
                tk,
                "sof-proof-apply",
                Variant::Default,
                Size::Sm,
                None,
                &label("apply"),
                true,
            )
            .on_press(apply),
        );
    }
    out.child(
        actions.child(action(tk, "cancel", "cancel").on_press(|a: &mut App| {
            let p = panel(a);
            p.edit = None;
            p.invalid = false;
            p.ticket = None;
            p.error = false;
            p.inspected = Value::Null;
        })),
    )
}
fn gap_hint(tk: &Tk, req: &Value, source_id: &str) -> El {
    let missing: Vec<_> = arr(req, "gaps")
        .iter()
        .filter(|v| s(v, "source_id") == source_id)
        .filter_map(|v| match s(v, "role") {
            "origin" => Some(label("originMissing")),
            "purchase" => Some(label("purchaseMissing")),
            "funding" => Some(label("fundingMissing")),
            "sale" => Some(label("saleMissing")),
            _ => None,
        })
        .collect();
    if missing.is_empty() {
        return col();
    }
    text(format!("{} · {}", label("optional"), missing.join(", ")))
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .wrap()
}

fn purchase_quantity(v: &Value, hidden: bool) -> Option<String> {
    let msat = &v["btc_msat"];
    super::model::msat(msat)
        .filter(|n| *n > 0)
        .map(|_| super::disclose::quantity(msat, "BTC", hidden))
}

fn quantity_choice(amount: &str) -> String {
    crate::i18n::tr("sourceFunds:proof.shareQuantity", &[("amount", amount)])
}

fn purchase_label(req: &Value, v: &Value, hidden: bool) -> String {
    let purchases = arr(req, "purchases");
    let mut title = label("purchase");
    // The local draft carries the edited price. Its date stays on the source.
    let mut day = s(v, "date");
    let mut quantity = None;
    if let Some((i, source)) = purchases
        .iter()
        .enumerate()
        .find(|(_, p)| p["source_id"] == v["source_id"])
    {
        if purchases.len() > 1 {
            title.push_str(&format!(" {}", i + 1));
        }
        day = s(source, "date");
        quantity = purchase_quantity(source, hidden);
    }
    let mut words = vec![title];
    if !day.is_empty() {
        words.push(date(day));
    }
    words.extend(quantity);
    if v["eur"].is_string() {
        words.push(format!("{} EUR", number(s(v, "eur"), hidden)));
    }
    words.join(" · ")
}
pub(super) fn price_only(preview: &Value) -> bool {
    arr(&preview["statement"], "purchases")
        .iter()
        .any(|entry| entry["btc_msat"].is_null())
}

/// Use only the server's recipient projection. The local recipe also contains
/// private entries and file identifiers, even when sharing just a summary.
pub(super) fn released_details(preview: &Value, hidden: bool) -> Vec<String> {
    let statement = &preview["statement"];
    let mut details = Vec::new();
    // The short PDF numbers only the purchases the recipient can see.
    let mut refs = std::collections::BTreeMap::new();
    for row in arr(statement, "purchases")
        .iter()
        .chain(arr(statement, "documents"))
    {
        if let Some(id) = row["reference"].as_u64() {
            let next = refs.len() + 1;
            refs.entry(id).or_insert(next);
        }
    }
    for field in ["purchases", "sale", "documents"] {
        let entries = if field == "sale" && statement[field].is_object() {
            std::slice::from_ref(&statement[field])
        } else {
            arr(statement, field)
        };
        for entry in entries {
            let mut title = if field == "documents" {
                label(s(entry, "role"))
            } else {
                label(if field == "sale" { "sale" } else { "purchase" })
            };
            if refs.len() > 1
                && let Some(i) = entry["reference"].as_u64().and_then(|id| refs.get(&id))
            {
                title.push_str(&format!(" {i}"));
            }
            if field == "documents" {
                let mut parts = vec![
                    title,
                    label(s(entry, "release")),
                    s(entry, "kind").to_uppercase(),
                ];
                if entry["release"] == "original"
                    && let Some(n) = entry["number"].as_u64()
                {
                    parts.push(format!("Document-{n:02}"));
                }
                details.push(parts.join(" · "));
            } else {
                details.push(format!("{title} · {}", difference(field, entry, hidden)));
                if field == "purchases" && entries.len() == 1 {
                    details.push(label(if purchase_quantity(entry, hidden).is_some() {
                        "quantityScope"
                    } else {
                        "purchaseScope"
                    }));
                }
            }
        }
    }
    if arr(statement, "purchases").len() > 1 && price_only(preview) {
        details.push(label("priceOnlyHint"));
    }
    if preview["payment_path"]["amounts"].is_object() {
        details.push(path_values(&preview["payment_path"]["amounts"], hidden));
    }
    details
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let p = &c.statement;
    // Keep an active editor and errors visible even if the edition changed.
    if p.edit.is_some() || p.pending.is_some() || p.error || app.provenance.sof.preview.error() {
        return records(app, tk, layer);
    }
    let open = c.is_open("records");
    super::target::optional_section(
        tk,
        "sof-records",
        open,
        &crate::icons::PAPERCLIP,
        &label("title"),
        Some(label("recordsHint")),
        |a| super::target::toggle_open(a, "records"),
        if open { records(app, tk, layer) } else { col() },
    )
}

fn records(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let p = &c.statement;
    let ctx = super::context(app).unwrap_or(&Value::Null);
    let mut out = col().w_full().gap(tk.r(0.75));
    if let Some(e) = &p.edit {
        out = out.child(
            text(match e.mode {
                "document" => label("assign"),
                "purchase" => arr(&ctx["requirements"], "purchases")
                    .iter()
                    .find(|v| v["source_id"] == e.subject)
                    .map(|v| purchase_label(&ctx["requirements"], v, app.prefs.hide_sensitive()))
                    .unwrap_or_else(|| label("editPurchase")),
                _ => label("sale"),
            })
            .font(tk.tbase(600.0))
            .color(tk.fg)
            .role("heading")
            .level(3),
        );
    }
    if p.error {
        out = out.child(line(tk, label("failed")));
    }
    if p.invalid {
        out = out.child(line(tk, label("invalid")));
    }
    if p.pending.is_some() {
        return out.child(line(tk, t("sourceFunds:case.loading")).role("status"));
    }
    if let Some(e) = &p.edit {
        return out.child(editor(app, tk, layer, e, p, ctx));
    }
    out = out.child(line(tk, label("hint")));
    let req = &ctx["requirements"];
    for key in ["purchases", "documents", "sale"] {
        let items = if key == "sale" && p.recipe[key].is_object() {
            std::slice::from_ref(&p.recipe[key])
        } else {
            arr(&p.recipe, key)
        };
        for (i, v) in items.iter().enumerate() {
            let mut desc = summary(v, app.prefs.hide_sensitive(), req);
            if key == "documents"
                && let Some(a) = arr(ctx, "evidence")
                    .iter()
                    .find(|a| a["id"] == v["attachment_id"])
            {
                desc = format!("{} · {}", s(a, "label"), desc);
                if let Some(purchase) = arr(req, "purchases")
                    .iter()
                    .find(|p| p["source_id"] == v["subject"])
                {
                    desc.push_str(&format!(
                        " · {}",
                        purchase_label(req, purchase, app.prefs.hide_sensitive())
                    ));
                } else if matches!(s(v, "role"), "transfer" | "swap") {
                    desc.push_str(&format!(" · {}", super::model::short_id(s(v, "subject"))));
                }
            }
            let mut toggle = row();
            if key != "documents" {
                toggle = toggle.child(kit::checkbox(
                    tk,
                    &format!("proof-include-{key}-{i}"),
                    v["share"] == true,
                    &label("shared"),
                    move |a| {
                        let p = panel(a);
                        let item = if key == "sale" {
                            &mut p.recipe[key]
                        } else {
                            &mut p.recipe[key][i]
                        };
                        item["share"] = json!(item["share"] != true);
                        if let Some(fields) = item.as_object_mut() {
                            fields.remove("share_quantity");
                        }
                    },
                ));
            }
            let mut item = col()
                .w_full()
                .min_w(0.0)
                .child(text(desc).font(tk.tsm(500.0)).color(tk.fg).wrap_anywhere());
            if key != "documents" {
                item = item.child(gap_hint(tk, req, s(v, "source_id")));
            }
            let mut controls = row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(toggle);
            if key == "purchases" {
                controls = controls.child(
                    action(tk, &format!("edit-purchase-{i}"), "editEntry").on_press(
                        move |a: &mut App| {
                            let Some(purchase) = a
                                .provenance
                                .sof
                                .case
                                .as_ref()
                                .and_then(|c| c.statement.recipe["purchases"].get(i))
                                .map(Edit::purchase)
                            else {
                                return;
                            };
                            start(a, purchase);
                        },
                    ),
                );
            }
            controls = controls.child(
                action(tk, &format!("remove-{key}-{i}"), "discardEntry").on_press(
                    move |a: &mut App| {
                        let p = panel(a);
                        if key == "sale" {
                            p.recipe.as_object_mut().unwrap().remove("sale");
                        } else {
                            p.recipe[key].as_array_mut().unwrap().remove(i);
                        }
                    },
                ),
            );
            item = item.gap(tk.r(0.25)).child(controls);
            if key == "purchases"
                && v["share"] == true
                && let Some(amount) = arr(req, "purchases")
                    .iter()
                    .find(|source| source["source_id"] == v["source_id"])
                    .and_then(|source| purchase_quantity(source, app.prefs.hide_sensitive()))
            {
                item = item.child(kit::checkbox(
                    tk,
                    &format!("proof-quantity-{i}"),
                    v["share_quantity"] == true,
                    &quantity_choice(&amount),
                    move |a| {
                        let purchase = &mut panel(a).recipe["purchases"][i];
                        purchase["share_quantity"] = json!(purchase["share_quantity"] != true);
                    },
                ));
            }
            out = out.child(item);
        }
    }
    if p.originals() && !super::current(app) {
        out = out.child(line(tk, label("originalWarning")));
    }
    if app.provenance.sof.preview.error() {
        return out.child(line(tk, label("invalid"))).child(row().child(
            action(tk, "reset", "reset").on_press(|a: &mut App| *panel(a) = Panel::default()),
        ));
    }
    for (i, v) in arr(req, "purchases").iter().enumerate() {
        let id = s(v, "source_id").to_owned();
        let price = s(v, "eur").to_owned();
        if arr(&p.recipe, "purchases")
            .iter()
            .any(|r| r["source_id"] == id)
        {
            continue;
        }
        out = out.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.125))
                        .child(
                            text(purchase_label(req, v, app.prefs.hide_sensitive()))
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .wrap_anywhere(),
                        )
                        .child(gap_hint(tk, req, &id)),
                )
                .child(
                    action(tk, &format!("purchase-{i}"), "editPurchase").on_press(
                        move |a: &mut App| {
                            let mut e = Edit::new("purchase", &id);
                            e.price = TextEdit::new(number(&price, false));
                            start(a, e);
                        },
                    ),
                ),
        );
    }
    if c.purpose == "existing_transaction" && !p.recipe["sale"].is_object() {
        out = out.child(
            row().child(
                action(tk, "sale", "addSale")
                    .on_press(|a: &mut App| start(a, Edit::new("sale", "sale"))),
            ),
        );
    }
    out = out.child(
        col()
            .w_full()
            .pt(tk.r(0.75))
            .gap(tk.r(0.25))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout()
            .child(text(label("files")).font(tk.tsm(600.0)).color(tk.fg))
            .child(line(tk, label("localFile"))),
    );
    for (i, v) in arr(ctx, "evidence").iter().enumerate() {
        let mut r = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(line(tk, s(v, "label").into()).grow(1.0).min_w(0.0));
        if v["attachment_type"] == "file" {
            let id = s(v, "id").to_owned();
            let tx = s(&ctx["target"], "transaction_id").to_owned();
            r = r.child(
                action(tk, &format!("file-{i}"), "assign").on_press(move |a: &mut App| {
                    let mut e = Edit::new("document", &tx);
                    e.attachment = id.clone();
                    start(a, e);
                }),
            );
        } else {
            r = r.child(line(tk, label("privateLink")));
        }
        out = out.child(r);
    }
    if p.ticket.is_none() {
        out = out.child(row().child(action(tk, "attach", "attach").on_press(pick)));
    }
    if let Some(id) = ctx["previous_case"]["id"].as_str() {
        let id = id.to_owned();
        out = out.child(kit::checkbox(
            tk,
            "proof-compare",
            p.recipe["previous_case"].is_string(),
            &format!(
                "{} · {}",
                label("compare"),
                s(&ctx["previous_case"], "created_at")
            ),
            move |a| {
                let p = panel(a);
                if p.recipe["previous_case"].is_string() {
                    p.recipe.as_object_mut().unwrap().remove("previous_case");
                } else {
                    p.recipe["previous_case"] = json!(id);
                }
            },
        ));
        if p.recipe["previous_case"].is_string() {
            if req["local_reuse"].is_object() && p.recipe.as_object().is_some_and(|o| o.len() == 1)
            {
                let mut reuse = req["local_reuse"].clone();
                reuse["previous_case"] = p.recipe["previous_case"].clone();
                out = out.child(
                    row().child(
                        action(tk, "reuse", "reuse")
                            .on_press(move |a: &mut App| panel(a).recipe = reuse.clone()),
                    ),
                );
            }
            for change in arr(req, "changes") {
                let field = s(change, "field");
                out = out.child(line(
                    tk,
                    format!(
                        "{} · {} → {}",
                        label(field),
                        difference(field, &change["before"], app.prefs.hide_sensitive()),
                        difference(field, &change["after"], app.prefs.hide_sensitive())
                    ),
                ));
            }
            if arr(req, "changes").is_empty() {
                out = out.child(line(tk, label("same")));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_purchase_keeps_the_source_date_and_uses_the_entered_price() {
        let req = json!({"purchases":[{"source_id":"src","date":"2026-12-07","eur":"450.00"}]});
        let draft = json!({"source_id":"src","eur":"475.00","share":true});
        let shown = summary(&draft, false, &req);
        assert!(shown.contains(&date("2026-12-07")) && shown.contains("475"));
        assert!(!shown.contains("450") && !summary(&draft, true, &req).contains("475"));
    }

    #[test]
    fn purchase_labels_hide_private_ids_and_number_only_released_references() {
        let req = json!({"purchases":[{"source_id":"journal:private","eur":"450.00"},{"source_id":"journal:other","eur":"450.00"}]});
        let item = purchase_label(&req, &req["purchases"][1], true);
        assert!(item.contains(" 2") && !item.contains("450") && !item.contains("journal"));
        let mut p = json!({"statement":{"purchases":[{"reference":37,"eur":"450.00","availability":"declared"}],
            "documents":[{"role":"purchase","kind":"pdf","release":"original","reference":37,"number":1}]}});
        let lines = released_details(&p, false);
        assert_eq!(lines[1], label("purchaseScope"));
        assert!(lines[2].contains("Document-01"));
        assert!(
            !lines[2].contains("37") && !lines[2].starts_with(&format!("{} 1", label("purchase")))
        );
        p["statement"]["documents"][0]["reference"] = json!(20);
        let lines = released_details(&p, false);
        assert!(lines[0].starts_with(&format!("{} 1", label("purchase"))));
        assert!(lines[2].starts_with(&format!("{} 2", label("purchase"))));
        p["statement"]["purchases"]
            .as_array_mut()
            .unwrap()
            .push(json!({"reference":20,"eur":"300.00"}));
        let multiple = released_details(&p, false);
        assert!(!multiple.contains(&label("purchaseScope")));
        assert!(multiple.contains(&label("priceOnlyHint")));
    }

    #[test]
    fn release_summary_uses_only_projected_values_and_masks_amounts() {
        let preview = json!({
            "statement":{"purchases":[{"date":"2024-01-03","eur":"1234.00","origins":[{"kind":"gift","eur":"1234.00"}],"availability":"declared"}],
            "sale":{"date":"2025-03-01","net_eur":"2199.00"},
            "documents":[{"role":"purchase","kind":"pdf","release":"summary"}]},
            "attachments":[{"id":"private-id","label":"bank.pdf"}],
            "holder_review":{"purchases":[{"eur":"9876.00"}]}
        });
        let lines = released_details(&preview, false).join(" ");
        assert!(lines.contains("1234") && lines.contains("2199"));
        assert!(
            !lines.contains("private-id") && !lines.contains("bank.pdf") && !lines.contains("9876")
        );
        let masked = released_details(&preview, true).join(" ");
        assert!(!masked.contains("1234") && !masked.contains("2199"));
        assert!(released_details(&json!({"statement":{}}), false).is_empty());
    }

    #[test]
    fn quantity_release_is_distinct_from_price_and_uses_the_recipient_projection() {
        let mut edit = Edit::new("purchase", "src");
        edit.price = TextEdit::new("450");
        edit.share = true;
        assert!(edit.entry().get("share_quantity").is_none());
        edit.share_quantity = true;
        assert_eq!(edit.entry()["share_quantity"], true);
        edit.share = false;
        assert!(edit.entry().get("share_quantity").is_none());
        let p = json!({"statement":{"purchases":[{"date":"2026-12-07","btc_msat":1500000000,"eur":"450.00","availability":"declared"}]}});
        let visible = released_details(&p, false);
        assert_eq!(visible[1], label("quantityScope"));
        assert!(visible[0].contains(&number("0.01500000 BTC", false)));
        assert!(!released_details(&p, true)[0].contains("01500000"));
    }

    #[test]
    fn editing_a_purchase_keeps_funding_parts_and_only_explicit_releases() {
        let mut row = json!({"source_id":"p","eur":"450.00","origins":[
            {"kind":"gift","eur":"50.00"},{"kind":"savings","from":"salary","eur":"400.00"}
        ],"availability":"unknown","share":true,"share_quantity":true});
        assert_eq!(Edit::purchase(&row).entry(), row);
        row["share"] = json!(false);
        let private = Edit::purchase(&row).entry();
        assert_eq!(private["share"], false);
        assert!(private.get("share_quantity").is_none());
    }

    #[test]
    fn switching_editions_restores_pending_work_without_restoring_consent() {
        use super::super::{Case, Draft, Edition, preview_args};

        let mut case = Case::new(&Draft::default(), "tx");
        let mut draft = Edit::new("document", "source");
        draft.attachment = "receipt".into();
        draft.release = "original".into();
        draft.share = true;
        case.statement.pending = Some((
            json!({
                "purchases":[{"share":true,"share_quantity":true,"eur":"900"}],
                "documents":[{"release":"original"}],
                "sale":{"share":true}
            }),
            draft,
        ));
        case.statement.recipe =
            json!({"documents":[{"attachment_id":"receipt","release":"original"}]});
        case.change_edition(Edition::Technical);
        assert!(preview_args(&case).get("statement").is_none());
        case.change_edition(Edition::PaymentPath);
        case.statement.validated(false);
        let restored = &case.statement;
        assert!(restored.pending.is_none());
        assert_eq!(
            restored.recipe["purchases"][0],
            json!({"share":false,"eur":"900"})
        );
        assert_eq!(restored.recipe["sale"]["share"], false);
        assert_eq!(
            restored.recipe["documents"],
            json!([{"release":"internal"}])
        );
        let edit = restored.edit.as_ref().unwrap();
        assert_eq!(edit.attachment, "receipt");
        assert!(!edit.share);
        assert_eq!(edit.entry()["release"], "internal");
    }

    #[test]
    fn inspected_currency_amounts_follow_the_current_privacy_setting() {
        let local = json!({"sender":"Example", "dates":["2025-01-01"],
            "eur":["9876.54"],"btc_msat":["50000000000"]});
        let hidden = inspection_hints(&local, true);
        assert!(hidden.contains("Example") && hidden.contains(&date("2025-01-01")));
        assert!(!hidden.contains("9876") && !hidden.contains("50000000000"));
        let visible = inspection_hints(&local, false);
        assert!(visible.contains("9876") && visible.contains("50000000000"));
    }

    #[test]
    fn case_comparison_masks_partial_amounts_but_preserves_references() {
        for raw in ["12000000", "23500000"] {
            let amount = json!(raw);
            assert_eq!(difference("target_amount_msat", &amount, true), "••••");
            assert_eq!(difference("target_amount_msat", &amount, false), raw);
            assert_eq!(difference("txids", &json!([raw]), true), raw);
        }
    }

    #[test]
    fn rejected_entry_restores_the_form_and_the_previous_recipe() {
        for mode in ["purchase", "document", "sale"] {
            let mut editor = Edit::new(mode, "source");
            editor.price = TextEdit::new("1000,00");
            editor.amount = TextEdit::new("900");
            editor.attachment = "record".into();
            let before = json!({"previous_case":"earlier"});
            let mut p = Panel {
                pending: Some((before.clone(), editor)),
                recipe: json!({"bad":true}),
                ..Default::default()
            };
            p.validated(false);
            assert_eq!(p.recipe, before);
            assert!(p.invalid);
            let restored = p.edit.unwrap();
            assert_eq!(money(&restored.price), "1000.00");
            assert_eq!(money(&restored.amount), "900");
            assert_eq!(restored.attachment, "record");
        }
        assert!(!number("0.40012345", true).contains('4'));
    }

    #[test]
    fn purchase_starts_private_and_hidden_origin_fields_are_omitted() {
        let mut e = Edit::new("purchase", "source");
        e.price = TextEdit::new("1000,00");
        assert_eq!(e.entry()["share"], false);
        e.include_origin = true;
        e.kind = "salary".into();
        e.availability = "unavailable".into();
        assert_eq!(e.entry()["origins"][0]["kind"], "salary");
        e.include_origin = false;
        e.share = true;
        assert_eq!(
            e.entry(),
            json!({"source_id":"source", "eur":"1000.00", "origins":[], "availability":"declared", "share":true})
        );
    }
}
