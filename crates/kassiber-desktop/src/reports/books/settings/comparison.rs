//! Planning against the last processed book. A result is bound to the exact
//! submitted form and input version, including during an outstanding reply.
use super::*;

const TAG: &str = "reports.books.comparison";

#[derive(Default)]
pub(super) struct State {
    expanded: bool,
    choice: String,
    name: TextEdit,
    custom: TextEdit,
    method: String,
    days: TextEdit,
    fee: String,
    order: String,
    group: Vec<String>,
    pending: Option<crate::app::Ticket>,
    submitted: Value,
    result: Value,
    error: Option<String>,
    details: bool,
}

fn label(k: &str) -> String {
    t(&format!("onboarding:books.settings.comparison.{k}"))
}
fn title(k: &str) -> String {
    match k {
        "wallet" | "global" => model::pool_scope_label(k),
        "fifo" | "lifo" | "hifo" | "lofo" | "moving_average" => model::method_label(k),
        _ => label(k),
    }
}
impl State {
    fn choice(&self, base: &Settings) -> &str {
        if self.choice.is_empty() {
            if base.pool == "wallet" {
                "global"
            } else {
                "wallet"
            }
        } else {
            &self.choice
        }
    }
    fn rules(&self, base: &Settings) -> Option<Value> {
        let k = self.choice(base);
        let mut v = match k {
            "saved" => return Some(json!("saved")),
            "wallet" | "global" => json!({"pool":k}),
            "group" => {
                if self.group.len() < 2 {
                    return None;
                }
                json!({"pool":"wallet","groups":[self.group]})
            }
            "split" => json!({"split_mixed_fees":true}),
            "deferral" => {
                json!({"defer_loss_days":self.days.text.trim().parse::<u16>().ok().filter(|n|(1..=365).contains(n))?,"pool":"global"})
            }
            "days" => {
                json!({"matching_days":self.days.text.trim().parse::<u16>().ok().filter(|n|*n<=365)?,"pool":"global"})
            }
            "annual" => json!({"periodic_average":true,"pool":"global"}),
            "same" | "window" => json!({"matching_days":if k=="same"{0}else{30},"pool":"global"}),
            "custom" => serde_json::from_str::<Value>(&self.custom.text)
                .ok()
                .filter(Value::is_object)?,
            _ => json!({"method":k}),
        };
        let mut fallback = title(k);
        if matches!(k, "global" | "wallet" | "group") {
            if !self.order.is_empty() {
                v["disposal_order"] = json!(self.order);
            }
            if !self.method.is_empty() {
                v["method"] = json!(self.method);
                fallback.push_str(&format!(" · {}", model::method_label(&self.method)));
            }
            if !self.fee.is_empty() {
                v["fee_units"] = json!(self.fee);
            }
        }
        let name = self.name.text.trim();
        v["name"] = if name.is_empty() {
            json!(fallback)
        } else {
            json!(name)
        };
        Some(v)
    }
}

pub(crate) fn toggle_comparison(a: &mut App) {
    let state = &mut form(a).comparison;
    state.expanded = !state.expanded;
}

pub(super) fn preview(a: &mut App) {
    request(a, false)
}
fn request(a: &mut App, save: bool) {
    let f = &a.reports.books.form;
    let Some(base) = &f.base else { return };
    let c = &f.comparison;
    if c.pending.is_some() || a.reports.books.submitting {
        return;
    }
    let Some(rules) = c.rules(base) else {
        let msg = if matches!(c.choice(base), "days" | "deferral") {
            "invalidDays"
        } else if c.choice(base) == "group" {
            "groupHelp"
        } else {
            "invalid"
        };
        form(a).comparison.error = Some(label(msg));
        return;
    };
    let mut args = sm::update_args(&base.profile_id, &Map::new(), false, &a.expected_scope());
    args["expected_input_version"] = base.input_version.clone();
    let kind = if save {
        if !rules.is_object()
            || c.submitted != rules
            || c.result["input_version"] != base.input_version
            || c.result["planning_only"] != true
            || !c.result["revision"].is_null()
        {
            return;
        }
        args["expected_snapshot"] = c.result["snapshot_sha256"].clone();
        args["save_variant"] = rules.clone();
        "ui.profiles.update"
    } else {
        args["compare"] = if rules.is_object() {
            json!([rules])
        } else {
            rules.clone()
        };
        "ui.profiles.settings"
    };
    let ticket = a.send_ticket(kind, args, TAG);
    let state = &mut form(a).comparison;
    state.pending = Some(ticket);
    state.error = None;
    state.result = Value::Null;
    state.submitted = rules;
    state.details = false;
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) -> bool {
    if tag != TAG {
        return false;
    }
    if !a
        .reports
        .books
        .form
        .comparison
        .pending
        .as_ref()
        .is_some_and(|t| t.answers(a))
    {
        return true;
    }
    let f = form(a);
    f.comparison.pending = None;
    if r.error.is_some() {
        f.comparison.error = Some(match r.error_detail["code"].as_str() {
            Some("journals_stale") => label("stale"),
            Some("comparison_blocked") => label("blocked"),
            Some("stale_input") => label("changed"),
            _ => refusal(r),
        });
    } else if let Some(base) = &mut f.base
        && r.data["profile_id"] == base.profile_id
        && r.data["input_version"] == base.input_version
        && r.data["planning_only"] == true
    {
        f.comparison.result = r.data.clone();
        if let Some(rev) = r.data["revision"].as_u64() {
            base.variants
                .push(json!({"rules":f.comparison.submitted,"revision":rev,"summary":{"realized_gain":r.data["variants"][0]["realized_gain"]}}));
        }
    }
    true
}

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn display(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
fn change(v: &Value) -> String {
    rows(v)
        .map(|d| {
            let lots = rows(&d["lots"])
                .map(|l| format!("{} × {}", display(&l["lot"]), display(&l["quantity"])))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{} · {} {} · {} {} · {}",
                display(&d["asset"]),
                label("gain"),
                display(&d["gain"]),
                label("basis"),
                display(&d["basis"]),
                lots
            )
        })
        .collect::<Vec<_>>()
        .join(" / ")
}
fn results(tk: &Tk, c: &State, base: &Settings, fields: &mut Vec<El>) {
    let r = &c.result;
    let fiat = &base.fiat_currency;
    fields.push(fact(
        tk,
        "books-gain",
        &label("gain"),
        &format!(
            "{} · {} · {} {fiat}",
            model::method_label(&base.method),
            model::pool_scope_label(&base.pool),
            display(&r["baseline"]["realized_gain"])
        ),
    ));
    fields.push(
        button(
            tk,
            "books-variant-details",
            Variant::Outline,
            Size::Sm,
            None,
            &label(if c.details { "hide" } else { "details" }),
            true,
        )
        .on_press(|a: &mut App| {
            let state = &mut form(a).comparison;
            state.details = !state.details;
        }),
    );
    if c.details {
        let references = rows(&r["row_references"])
            .map(|v| {
                format!(
                    "{} · {} · {} · {} {} msat · {}",
                    display(&v["at"]),
                    display(&v["wallet_id"]),
                    display(&v["kind"]),
                    display(&v["asset"]),
                    v["msat"],
                    display(&v["row"])
                )
            })
            .collect::<Vec<_>>();
        fields.push(fact(
            tk,
            "books-variant-references",
            &format!(
                "{} ({}/{})",
                label("references"),
                references.len(),
                r["row_count"]
            ),
            &references.join("\n"),
        ));
    }
    for (i, v) in rows(&r["variants"]).enumerate() {
        let mut lines = vec![
            format!(
                "{} {fiat}   Δ {} {fiat}",
                display(&v["realized_gain"]),
                display(&v["delta"])
            ),
            format!(
                "{}  {} → {} {fiat}",
                label("remaining"),
                display(&r["baseline"]["remaining_basis"]),
                display(&v["remaining_basis"])
            ),
            format!(
                "{}  {} → {} {fiat}",
                label("income"),
                display(&r["baseline"]["income"]),
                display(&v["income"])
            ),
        ];
        for (y, n) in v["year_deltas"].as_object().into_iter().flatten() {
            lines.push(format!(
                "{y}   {} → {} {fiat}   Δ {}",
                r["baseline"]["years"][y].as_str().unwrap_or("0"),
                v["years"][y].as_str().unwrap_or("0"),
                display(n)
            ));
        }
        lines.push(format!("{}  {}", label("rows"), v["changed_count"]));
        if c.details {
            if v["truncated"] == true {
                lines.push(label("truncated"));
            }
            for d in rows(&v["changes"]) {
                lines.push(format!(
                    "{} · {} → {}",
                    display(&d["row"]),
                    change(&d["before"]),
                    change(&d["after"])
                ));
            }
        }
        fields.push(fact(
            tk,
            &format!("books-v-{i}"),
            display(&v["rules"]["name"]),
            &lines.join("\n"),
        ));
    }
    if let Some(rev) = r["revision"].as_u64() {
        fields.push(note(tk, &format!("{} {rev}", label("done"))));
    }
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, base: &Settings) -> El {
    let c = &app.reports.books.form.comparison;
    let enabled = c.pending.is_none() && !app.reports.books.submitting;
    let mut fields = vec![
        button(
            tk,
            "books-compare-expand",
            Variant::Outline,
            Size::Sm,
            None,
            &label(if c.expanded { "collapse" } else { "expand" }),
            true,
        )
        .on_press(toggle_comparison),
    ];
    if c.expanded {
        let k = c.choice(base);
        let mut options = vec![
            "wallet",
            "global",
            "fifo",
            "lifo",
            "hifo",
            "lofo",
            "moving_average",
        ];
        if base.wallets.len() >= 2 {
            options.insert(2, "group");
        }
        if base.tax_country != "at" {
            options.extend(["annual", "same", "window", "days"]);
        }
        if base.tax_country == "generic" {
            options.push("deferral");
        }
        options.extend(["split", "custom"]);
        if !base.variants.is_empty() {
            options.push("saved");
        }
        fields.push(select(
            app,
            tk,
            layer,
            "scenario",
            &label("option"),
            &title(k),
            false,
            options
                .into_iter()
                .map(|s| (s.to_owned(), title(s), false))
                .collect(),
            k,
            enabled,
            |a, s| {
                form(a).comparison.choice = s.to_owned();
                a.reports.books.popup = None;
            },
        ));
        if k == "group" {
            let members = base
                .wallets
                .iter()
                .filter(|(id, _)| c.group.contains(id))
                .map(|(_, name)| name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            fields.push(note(tk, &label("groupHelp")));
            fields.push(select(
                app,
                tk,
                layer,
                "scenario-group",
                &label("group"),
                if members.is_empty() { "—" } else { &members },
                false,
                base.wallets
                    .iter()
                    .map(|(id, name)| {
                        let display = if c.group.contains(id) {
                            format!("✓ {name}")
                        } else {
                            name.clone()
                        };
                        (id.clone(), display, false)
                    })
                    .collect(),
                "",
                enabled,
                |a, id| {
                    let members = &mut form(a).comparison.group;
                    if let Some(pos) = members.iter().position(|v| v == id) {
                        members.remove(pos);
                    } else {
                        members.push(id.to_owned());
                    }
                    a.reports.books.popup = None;
                },
            ));
        }
        if matches!(k, "global" | "wallet" | "group") {
            if base.tax_country == "at" && !base.disposal_orders.is_empty() {
                let order_label = |key: &str| {
                    if key.is_empty() {
                        label("unchanged")
                    } else {
                        value_text("disposal_order", &json!(key))
                    }
                };
                fields.push(select(
                    app,
                    tk,
                    layer,
                    "scenario-order",
                    &field_name("disposal_order"),
                    &order_label(&c.order),
                    false,
                    std::iter::once("")
                        .chain(base.disposal_orders.iter().map(String::as_str))
                        .map(|o| (o.to_owned(), order_label(o), false))
                        .collect(),
                    &c.order,
                    enabled,
                    |a, o| {
                        form(a).comparison.order = o.to_owned();
                        a.reports.books.popup = None;
                    },
                ));
            }
            let methods = ["", "fifo", "lifo", "hifo", "lofo", "moving_average"];
            let method_label =
                |m: &str| model::method_label(if m.is_empty() { &base.method } else { m });
            fields.push(select(
                app,
                tk,
                layer,
                "scenario-method",
                &field_name("gains_algorithm"),
                &method_label(&c.method),
                false,
                methods
                    .into_iter()
                    .filter(|m| m.is_empty() || !m.eq_ignore_ascii_case(&base.method))
                    .map(|m| (m.to_owned(), method_label(m), false))
                    .collect(),
                &c.method,
                enabled,
                |a, m| {
                    form(a).comparison.method = m.to_owned();
                    a.reports.books.popup = None;
                },
            ));
            if !matches!(base.tax_country.as_str(), "at" | "us") {
                let fee = |f: &str| label(if f.is_empty() { "unchanged" } else { f });
                fields.push(select(
                    app,
                    tk,
                    layer,
                    "scenario-fee",
                    &label("fee"),
                    &fee(&c.fee),
                    false,
                    ["", "basis", "disposal", "disposal_before_sale"]
                        .into_iter()
                        .map(|m| (m.to_owned(), fee(m), false))
                        .collect(),
                    &c.fee,
                    enabled,
                    |a, m| {
                        form(a).comparison.fee = m.to_owned();
                        a.reports.books.popup = None;
                    },
                ));
            }
        }
        if matches!(k, "deferral" | "days") {
            let l = label("dayCount");
            fields.push(labelled(
                tk,
                &l,
                input(
                    app,
                    tk,
                    "books-variant-days",
                    &l,
                    &c.days,
                    Some("30"),
                    false,
                    None,
                    |a| &mut form(a).comparison.days,
                    "variant-days",
                ),
            ));
        }
        if k != "saved" {
            let l = label("name");
            fields.push(labelled(
                tk,
                &l,
                input(
                    app,
                    tk,
                    "books-variant-name",
                    &l,
                    &c.name,
                    Some(&title(k)),
                    false,
                    None,
                    |a| &mut form(a).comparison.name,
                    "variant-name",
                ),
            ));
        }
        if k == "custom" {
            fields.push(note(tk, &label("help")));
            fields.push(input(
                app,
                tk,
                "books-variant-custom",
                &label("custom"),
                &c.custom,
                Some(r#"{"pool":"wallet","method":"hifo"}"#),
                false,
                None,
                |a| &mut form(a).comparison.custom,
                "variant-custom",
            ));
        }
        let current =
            c.result["planning_only"] == true && c.rules(base).as_ref() == Some(&c.submitted);
        let mut actions = row().gap(tk.r(0.5)).child(
            button(
                tk,
                "books-compare",
                Variant::Default,
                Size::Sm,
                None,
                &label("run"),
                enabled,
            )
            .on_press(preview),
        );
        if current && k != "saved" && c.result["revision"].is_null() {
            actions = actions.child(
                button(
                    tk,
                    "books-variant-save",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &label("save"),
                    enabled,
                )
                .on_press(|a: &mut App| request(a, true)),
            );
        }
        fields.push(actions);
        if let Some(e) = &c.error {
            fields.push(error_box(tk, e));
        }
        if current {
            results(tk, c, base, &mut fields);
        }
        if !base.variants.is_empty() {
            let recent = base
                .variants
                .iter()
                .rev()
                .take(10)
                .map(|v| {
                    format!(
                        "#{} · {} · {} {}",
                        v["revision"],
                        display(&v["rules"]["name"]),
                        display(&v["summary"]["realized_gain"]),
                        v["policy"]["fiat_currency"]
                            .as_str()
                            .unwrap_or(&base.fiat_currency)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            fields.push(fact(
                tk,
                "books-variant-revisions",
                &label("recent"),
                &recent,
            ));
        }
        if !base.history.is_empty() {
            let changes = base
                .history
                .iter()
                .rev()
                .take(10)
                .map(|h| {
                    let diffs = h["after"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, v)| h["before"][*k] != **v)
                        .map(|(k, v)| {
                            format!(
                                "{}  {} → {}",
                                field_name(k),
                                value_text(k, &h["before"][k]),
                                value_text(k, v)
                            )
                        })
                        .collect::<Vec<_>>();
                    format!(
                        "#{} · {} · {}",
                        h["revision"],
                        display(&h["recorded_at"]),
                        diffs.join(", ")
                    )
                })
                .collect::<Vec<_>>();
            fields.push(fact(
                tk,
                "books-policy-history",
                &label("history"),
                &changes.join("\n"),
            ));
        }
    }
    section(
        tk,
        "books-set-comparison",
        &label("title"),
        Some(&label("lead")),
        false,
        fields,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scenario_uses_saved_pool_and_rejects_non_object_rules() {
        let base = Settings {
            pool: "wallet".into(),
            ..Settings::default()
        };
        let mut c = State {
            name: te("Test"),
            ..State::default()
        };
        assert_eq!(c.rules(&base), Some(json!({"name":"Test","pool":"global"})));
        c.choice = "group".into();
        c.group = vec!["a".into()];
        assert_eq!(c.rules(&base), None);
        c.group.push("b".into());
        c.order = TAX_FREE_FIRST.into();
        assert_eq!(
            c.rules(&base),
            Some(
                json!({"name":"Test","pool":"wallet","groups":[["a","b"]],"disposal_order":"tax_free_first"})
            )
        );
        c.choice = "custom".into();
        c.custom = te("[]");
        assert_eq!(c.rules(&base), None);
        c.custom = te(r#"{"groups":[["a","b"]],"pool":"wallet"}"#);
        assert_eq!(c.rules(&base).unwrap()["groups"], json!([["a", "b"]]));
    }
}
