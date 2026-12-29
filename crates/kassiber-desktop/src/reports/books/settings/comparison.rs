//! Planning against the last processed book. A result is bound to the exact
//! submitted form and input version, including during an outstanding reply.
use super::*;
use crate::app::moved::Moved;

const TAG: &str = "reports.books.comparison";

#[derive(Default)]
pub(super) struct State {
    choice: String,
    name: TextEdit,
    custom: TextEdit,
    method: String,
    days: TextEdit,
    fee: String,
    order: String,
    group: Vec<String>,
    picker: browse::Picker,
    history_start: usize,
    positions: Vec<usize>,
    jumps: Vec<TextEdit>,
    paging: Option<(usize, usize)>,
    pending: Option<crate::app::Ticket>,
    pub(super) submitted: Value,
    result: Value,
    error: Option<String>,
    details: Option<usize>,
    expanded: Option<(usize, usize)>,
    references: bool,
    advanced: bool,
    pub(super) moved: Moved,
    /// The settings are being read again for the rules asked last.
    pub(super) reread: bool,
}

pub(super) fn label(k: &str) -> String {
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
    /// The shown comparison may be of another state of the book. Whether there was one.
    pub(super) fn outdated(&mut self) -> bool {
        !std::mem::take(&mut self.result).is_null()
    }

    /// The book could not be read for it; Compare asks again.
    pub(super) fn unread(&mut self, why: String) {
        if std::mem::take(&mut self.reread) {
            self.error = Some(why);
        }
    }

    /// Whether the settings just read are to be compared again, by the rules asked last.
    pub(super) fn again(&mut self, moved: bool) -> bool {
        std::mem::take(&mut self.reread) || (moved && !self.submitted.is_null())
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    // A settings reload may change the snapshot and the wallet list. Keep
    // the draft rules but discard results, pending replies and search indices.
    pub(super) fn invalidate(&mut self) {
        self.pending = None;
        self.paging = None;
        self.result = Value::Null;
        self.submitted = Value::Null;
        self.error = None;
        self.picker = browse::Picker::default();
        self.positions.clear();
        self.jumps.clear();
        self.details = None;
        self.expanded = None;
        self.references = false;
    }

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
    // Closing the options must not conceal a rule that changes the comparison.
    fn overrides(&self) -> String {
        let mut parts = Vec::new();
        if !self.method.is_empty() {
            parts.push(model::method_label(&self.method));
        }
        if !self.order.is_empty() {
            parts.push(value_text("disposal_order", &json!(self.order)));
        }
        if !self.fee.is_empty() {
            parts.push(label(&self.fee));
        }
        if !self.name.text.trim().is_empty() {
            parts.push(self.name.text.trim().to_owned());
        }
        parts.join(" · ")
    }

    fn rules(&self, base: &Settings) -> Option<Value> {
        let k = self.choice(base);
        let mut v = match k {
            "saved" => return Some(json!("saved")),
            k if k.starts_with("revision:") || k.starts_with("saved:") => {
                let rev = k.split_once(':')?.1.parse::<u64>().ok()?;
                return base
                    .variants
                    .iter()
                    .any(|v| v["revision"] == rev)
                    .then(|| json!(k));
            }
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

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Sale,
    Scenarios,
    History,
}

pub(crate) fn show_tab(a: &mut App, tab: Tab) {
    if !a.reports.books.submitting && form(a).preview.is_none() {
        a.reports.books.popup = None;
        form(a).tab = tab;
        if tab == Tab::Sale {
            sale::ask_again(a);
        }
    }
}

pub(super) fn fail(a: &mut App, why: &str) {
    form(a).comparison.error = Some(label(why));
}

pub(crate) fn preview(a: &mut App) {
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
    args["include_activity"] = json!(true);
    if c.paging.is_some() {
        args["expected_snapshot"] = c.result["snapshot_sha256"].clone();
        args["activity_offsets"] = json!(browse::offsets(c));
    }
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
    if state.paging.is_none() {
        state.result = Value::Null;
        state.positions.clear();
        state.jumps.clear();
        state.details = None;
        state.references = false;
    }
    state.submitted = rules;
    state.expanded = None;
}

/// Why the core gave no answer: the book itself, or only the rules tried.
pub(crate) fn refused(r: &Reply) -> String {
    match r.error_detail["code"].as_str() {
        Some("journals_stale") => label("stale"),
        Some("comparison_blocked") => label("blocked"),
        Some("scenario_blocked") => label("scenarioBlocked"),
        Some("stale_input") => label("changed"),
        _ => refusal(r),
    }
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
    let changed = replied(a, r);
    if sale::wait(a, r, Tab::Scenarios) {
        form(a).comparison.error = None;
        return true;
    }
    let c = &mut form(a).comparison;
    if !changed {
        c.moved = Moved::default();
    } else if c.moved.again(false) {
        // Read the book as it is now, then compare by the same rules.
        (c.reread, c.error) = (true, None);
        load_settings(a);
    }
    true
}

/// Whether the book changed under the comparison.
fn replied(a: &mut App, r: &Reply) -> bool {
    let f = form(a);
    f.comparison.pending = None;
    let paging = std::mem::take(&mut f.comparison.paging);
    if r.error.is_some() {
        f.comparison.result = Value::Null;
        f.comparison.error = Some(refused(r));
        return r.error_detail["code"] == "stale_input";
    } else if let Some(base) = &mut f.base
        && r.data["profile_id"] == base.profile_id
        && r.data["input_version"] == base.input_version
        && r.data["planning_only"] == true
    {
        let c = &mut f.comparison;
        if paging.is_some()
            && (c.result["snapshot_sha256"] != r.data["snapshot_sha256"]
                || !rows(&c.result["variants"])
                    .map(|v| &v["rules"])
                    .eq(rows(&r.data["variants"]).map(|v| &v["rules"])))
        {
            c.result = Value::Null;
            c.error = Some(label("changed"));
            return true;
        }
        let saved = c.result["revision"].clone();
        c.result = r.data.clone();
        if let Some((i, start)) = paging {
            c.positions[i] = start;
            if !saved.is_null() {
                c.result["revision"] = saved;
            }
        }
        c.positions.resize(rows(&c.result["variants"]).count(), 0);
        c.jumps.resize_with(c.positions.len(), TextEdit::default);
        if let Some(rev) = r.data["revision"].as_u64() {
            base.variants
                .push(json!({"rules":f.comparison.submitted,"revision":rev,"summary":{"realized_gain":r.data["variants"][0]["realized_gain"]}}));
        }
    } else {
        f.comparison.result = Value::Null;
        f.comparison.error = Some(label("changed"));
        return true;
    }
    false
}

pub(crate) fn toggle_entries(a: &mut App, index: usize) {
    let c = &mut form(a).comparison;
    let count = c.result["variants"][index]["changed_count"]
        .as_u64()
        .unwrap_or(0);
    if c.busy() || count == 0 {
        return;
    }
    c.details = (c.details != Some(index)).then_some(index);
    c.expanded = (c.details.is_some() && count == 1).then_some((index, 0));
    c.references = false;
}

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}
fn display(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
mod activity;
mod browse;
mod summary;
pub(super) use summary::{decimal, history};

/// A choice row pairs the rule with what it means for a sale.
fn pool_option(tk: &Tk, key: &'static str, selected: bool, enabled: bool) -> El {
    let help = label(match key {
        "global" => "globalHelp",
        "wallet" => "walletHelp",
        _ => "groupHint",
    });
    let marker = if selected {
        ic(&I::CIRCLE_CHECK, tk.r(1.125), kit::amber(tk))
    } else {
        el().size(tk.r(1.125), tk.r(1.125))
            .radius(tk.r(0.5625))
            .border(1.0, tk.input)
    };
    let mut option = row()
        .key(format!("books-scope-{key}"))
        .w_full()
        .center_y()
        .gap(tk.r(0.875))
        .py(tk.r(0.875))
        .px(tk.r(0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .role("radio")
        .label(title(key))
        .description(help.clone())
        .checked(selected)
        .focus_selected(selected)
        .focusable(enabled)
        .disabled(!enabled)
        .child(marker.a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.25))
                .a11y_hidden()
                .child(
                    text(title(key))
                        .font(tk.tsm(if selected { 600.0 } else { 500.0 }))
                        .color(tk.fg)
                        .wrap()
                        .w_full(),
                )
                .child(note(tk, &help)),
        );
    if enabled {
        option = option
            .hover(tk.row_hover)
            .on_press(move |a: &mut App| choose(a, key));
    }
    option
}

fn choose(a: &mut App, key: &str) {
    let c = &mut form(a).comparison;
    c.choice = key.to_owned();
    if key.is_empty() {
        c.advanced = true;
    }
    c.error = None;
    a.reports.books.popup = None;
}

fn more(app: &App, tk: &Tk, layer: &mut Vec<El>, base: &Settings, k: &str, enabled: bool) -> El {
    use crate::ui::{button::trigger, popup};
    let open = sel_open(app, "scenario") && enabled;
    let key = "books-set-scenario";
    if open {
        let mut options = vec!["fifo", "lifo", "hifo", "lofo", "moving_average"];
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
        select_menu(
            tk,
            layer,
            key,
            tk.r(18.0),
            options
                .into_iter()
                .map(|s| (s.to_owned(), title(s), false))
                .collect(),
            k,
            choose,
        );
    }
    popup::trigger(
        trigger(
            tk,
            key,
            Some(&I::SLIDERS_HORIZONTAL),
            &label("more"),
            enabled,
        ),
        popup::Kind::Listbox,
        open,
        |a: &mut App| toggle_sel(a, "scenario"),
    )
}

fn columns(tk: &Tk, horizontal: bool, items: Vec<El>) -> El {
    if horizontal {
        row()
            .w_full()
            .gap(tk.r(0.75))
            .children(items.into_iter().map(|e| e.grow(1.0).w(0.0).min_w(0.0)))
    } else {
        col().w_full().gap(tk.r(0.625)).children(items)
    }
}

fn wallet_group(tk: &Tk, base: &Settings, c: &State, horizontal: bool, enabled: bool) -> El {
    let visible = c.picker.visible(&base.wallets);
    let wallets = visible.chunks(if horizontal { 2 } else { 1 }).map(|pair| {
        let mut items = Vec::new();
        for &(id, name) in pair {
            let member = id.clone();
            let entry = crate::wallets::detail::ui::checkbox_row(
                tk,
                &format!("books-set-scenario-group-opt-{id}"),
                c.group.contains(id),
                enabled,
                name,
                crate::ui::table::cell_text(name, tk.tsm(400.0), tk.fg)
                    .shrink()
                    .a11y_hidden(),
                move |a| {
                    let state = &mut form(a).comparison;
                    state.error = None;
                    if let Some(pos) = state.group.iter().position(|v| v == &member) {
                        state.group.remove(pos);
                    } else {
                        state.group.push(member.clone());
                    }
                },
            );
            items.push(
                entry
                    .py(tk.r(0.375))
                    .px(tk.r(0.5))
                    .radius(tk.r(0.375))
                    .hover(tk.row_hover),
            );
        }
        if horizontal && pair.len() == 1 {
            items.push(el());
        }
        columns(tk, horizontal, items)
    });
    col()
        .key("books-set-scenario-group")
        .w_full()
        .gap(tk.r(0.375))
        .role("group")
        .label(label("group"))
        .child(note(tk, &label("groupHelp")))
        .children(browse::search(tk, c, base, enabled))
        .child(col().w_full().children(wallets))
}

pub(super) fn current(c: &State, base: &Settings) -> bool {
    c.result["planning_only"] == true && c.rules(base).as_ref() == Some(&c.submitted)
}

pub(super) fn panel(
    tk: &Tk,
    c: &State,
    base: &Settings,
    hidden: bool,
    wide: bool,
    split: bool,
) -> El {
    summary::results(tk, c, base, hidden, wide, split)
}

pub(super) fn view(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    base: &Settings,
    horizontal: bool,
) -> El {
    let c = &app.reports.books.form.comparison;
    let enabled = c.pending.is_none() && !app.reports.books.submitting;
    let k = c.choice(base);
    let pool = matches!(k, "global" | "wallet" | "group");
    let revision = k
        .strip_prefix("revision:")
        .or_else(|| k.strip_prefix("saved:"));
    let saved = k == "saved" || revision.is_some();
    let heading = if pool {
        label("scope")
    } else if let Some(rev) = revision {
        format!("{} · #{rev}", label("saved"))
    } else {
        title(k)
    };
    let summary = format!(
        "{} · {} · {}",
        label("active"),
        model::pool_scope_label(&base.pool),
        model::method_label(&base.method)
    );
    let mut fields = vec![
        row()
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .flex_wrap()
            .child(
                col()
                    .grow(1.0)
                    .min_w(tk.r(13.0))
                    .gap(tk.r(0.375))
                    .child(
                        text(heading)
                            .font(tk.tbase(600.0))
                            .color(tk.fg)
                            .wrap()
                            .w_full()
                            .role("heading")
                            .level(3),
                    )
                    .child(note(tk, &summary)),
            )
            .children((!pool).then(|| more(app, tk, layer, base, k, enabled))),
    ];
    if pool {
        let cards = ["global", "wallet", "group"]
            .into_iter()
            .filter(|s| *s != "group" || base.wallets.entries.len() >= 2)
            .map(|s| pool_option(tk, s, s == k, enabled));
        fields.push(
            col()
                .w_full()
                .children(cards)
                .focus_group()
                .key("books-variant-scopes")
                .role("radiogroup")
                .label(label("scope")),
        );
    } else {
        fields.push(
            row().child(
                button(
                    tk,
                    "books-return-scope",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::CHEVRON_LEFT),
                    &label("back"),
                    enabled,
                )
                .on_press(|a: &mut App| choose(a, "")),
            ),
        );
    }
    if k == "group" {
        fields.push(wallet_group(tk, base, c, horizontal, enabled));
    }
    let advanced = c.advanced || !pool;
    if pool {
        let mut controls = row()
            .key("books-variant-options")
            .w_full()
            .center_y()
            .justify_between()
            .gap(tk.r(0.5))
            .flex_wrap()
            .child(
                button(
                    tk,
                    "books-advanced",
                    Variant::Link,
                    Size::Sm,
                    Some(if advanced {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    }),
                    &label(if advanced { "less" } else { "advanced" }),
                    enabled,
                )
                .expanded(advanced)
                .on_press(|a: &mut App| {
                    let state = &mut form(a).comparison;
                    state.advanced = !state.advanced;
                    a.reports.books.popup = None;
                }),
            );
        if advanced {
            controls = controls.child(more(app, tk, layer, base, k, enabled));
        }
        fields.push(controls);
        if !advanced {
            let selected = c.overrides();
            if !selected.is_empty() {
                fields.push(
                    note(
                        tk,
                        &tr(
                            "onboarding:books.settings.comparison.overrides",
                            &[("values", &selected)],
                        ),
                    )
                    .key("books-variant-overrides"),
                );
            }
        }
    }
    if pool && advanced {
        let mut rules = Vec::new();
        let methods = ["", "fifo", "lifo", "hifo", "lofo", "moving_average"];
        let method_label =
            |m: &str| model::method_label(if m.is_empty() { &base.method } else { m });
        rules.push(select(
            app,
            tk,
            layer,
            "scenario-method",
            &field_name("gains_algorithm"),
            None,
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
        if base.tax_country == "at" && !base.disposal_orders.is_empty() {
            let order_label = |key: &str| {
                if key.is_empty() {
                    label("unchanged")
                } else {
                    value_text("disposal_order", &json!(key))
                }
            };
            rules.push(select(
                app,
                tk,
                layer,
                "scenario-order",
                &field_name("disposal_order"),
                None,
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
        if !matches!(base.tax_country.as_str(), "at" | "us") {
            let fee = |f: &str| label(if f.is_empty() { "unchanged" } else { f });
            rules.push(select(
                app,
                tk,
                layer,
                "scenario-fee",
                &label("fee"),
                None,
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

        fields.push(columns(tk, horizontal, rules).key("books-variant-rules"));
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

    let mut actions = row()
        .key("books-variant-actions")
        .w_full()
        .gap(tk.r(0.75))
        .items_end()
        .justify_end();
    if advanced && !saved {
        let l = label("name");
        let name = labelled(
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
        );
        actions = actions.child(name.grow(1.0).w(0.0).min_w(0.0));
    }
    let action = crate::ui::button::button_busy(
        tk,
        "books-compare",
        Variant::Default,
        Size::Sm,
        c.pending.is_some(),
        Some(&I::GIT_COMPARE_ARROWS),
        &label("run"),
        enabled,
    )
    .on_press(preview);
    fields.push(actions.child(action));
    if let Some(e) = &c.error {
        fields.push(error_box(tk, e).key("books-variant-error"));
    }
    col()
        .key("reports-simulation")
        .w_full()
        .gap(tk.r(1.0))
        .children(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparisons_start_on_the_overview_even_for_one_change() {
        let mut a = crate::app::tests::quiet_app();
        let c = &mut form(&mut a).comparison;
        c.result =
            json!({"variants":[{"changed_count":1},{"changed_count":5001},{"changed_count":0}]});
        assert!(c.details.is_none() && c.expanded.is_none());
        toggle_entries(&mut a, 0);
        assert_eq!(form(&mut a).comparison.expanded, Some((0, 0)));
        form(&mut a).comparison.references = true;
        toggle_entries(&mut a, 1);
        let c = &form(&mut a).comparison;
        assert_eq!(c.details, Some(1));
        assert!(c.expanded.is_none() && !c.references);
        toggle_entries(&mut a, 1);
        toggle_entries(&mut a, 2);
        assert!(form(&mut a).comparison.details.is_none());
        assert!(a.pending.is_empty());
    }

    #[test]
    fn switching_report_sections_keeps_the_simulation_and_closes_the_menu() {
        let mut a = crate::app::tests::quiet_app();
        let base = Settings {
            pool: "global".into(),
            ..Default::default()
        };
        seed(&mut a, base.clone());

        show_tab(&mut a, Tab::Scenarios);
        choose(&mut a, "global");
        form(&mut a).comparison.name = te("Trial");
        toggle_sel(&mut a, "scenario");
        show_tab(&mut a, Tab::History);
        assert!(a.reports.books.popup.is_none());
        show_tab(&mut a, Tab::Sale);

        show_tab(&mut a, Tab::Scenarios);
        assert_eq!(
            form(&mut a).comparison.rules(&base),
            Some(json!({"name":"Trial","pool":"global"}))
        );
        assert!(a.pending.is_empty());
    }

    #[test]
    fn replay_uses_only_a_stored_revision_and_ignores_draft_overrides() {
        let base = Settings {
            variants: vec![json!({"revision":2})],
            ..Default::default()
        };
        let mut state = State {
            choice: "revision:2".into(),
            method: "lifo".into(),
            ..Default::default()
        };
        assert_eq!(state.rules(&base), Some(json!("revision:2")));
        state.choice = "saved:2".into();
        assert_eq!(state.rules(&base), Some(json!("saved:2")));
        state.choice = "revision:1".into();
        assert_eq!(state.rules(&base), None);
    }

    #[test]
    fn collapsed_options_keep_non_default_rules_visible() {
        let c = State {
            method: "lifo".into(),
            fee: "disposal".into(),
            order: TAX_FREE_FIRST.into(),
            name: te("Trial"),
            ..State::default()
        };
        let hint = c.overrides();
        assert!(hint.contains("Trial"));
        assert!(hint.contains(&model::method_label("lifo")));
        assert!(hint.contains(&label("disposal")));
        assert!(hint.contains(&value_text("disposal_order", &json!(TAX_FREE_FIRST))));
        assert!(State::default().overrides().is_empty());
    }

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
