//! Report-only explanation. The two sides come from one immutable replay.
//! Neither the scope switch nor browsing another sale edits the profile.
use super::*;
use crate::reports::report::effective_year;
use crate::ui::{segment, segmented};

const TAG: &str = "reports.books.sale";

pub(crate) struct State {
    generation: u64,
    year: i32,
    requested: u64,
    stale: bool,
    ticket: Option<crate::app::Ticket>,
    result: Value,
    error: Option<String>,
    trial: bool,
}

pub(super) fn loading(state: &State) -> bool {
    state.result.is_null() && state.error.is_none()
}

pub(super) fn label(key: &str) -> String {
    t(&format!("reports:sale.{key}"))
}
fn message(key: &str, values: &[(&str, &str)]) -> String {
    tr(&format!("reports:sale.{key}"), values)
}
fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}
pub(super) fn date(v: &Value) -> String {
    crate::format::Day::parse(string(v))
        .map(model::long_date)
        .unwrap_or_else(|| "—".into())
}

pub(super) fn when(event: &Value) -> String {
    let day = date(&event["date"]);
    match event["clock"].as_str() {
        Some(clock) => format!("{day} · {clock}"),
        None => day,
    }
}

pub(crate) fn open_report(a: &mut App) {
    let p = super::super::snapshot(a);
    let Some(year) = effective_year(a) else {
        return;
    };
    let Some(pr) = p.profile(&p.active_workspace, &p.active_profile) else {
        return;
    };
    a.reports.report.popup = None;
    open(a, &p.active_workspace, &pr.id, &pr.name);
    // Always wait for this opening's settings, including the wallet labels.
    form(a).base = None;
    form(a).sale = Some(State {
        generation: a.book_generation,
        year,
        requested: 0,
        stale: false,
        ticket: None,
        result: Value::Null,
        error: None,
        trial: false,
    });
}
pub(super) fn from_sale(state: &State) -> bool {
    !state.result.is_null() || state.error.is_some() || state.ticket.is_some()
}

pub(crate) fn close(a: &mut App) {
    if form(a).sale.is_some() {
        super::super::dialogs::close(a);
    }
}
pub(crate) fn dismiss_stale(a: &mut App) -> bool {
    let f = &a.reports.books.form;
    let Some(state) = &f.sale else { return false };
    if a.shell.settings_open
        || a.book_generation != state.generation
        || effective_year(a) != Some(state.year)
        || a.read("ui.profiles.snapshot")
            .is_none_or(|p| p["activeProfileId"] != f.profile_id || p["activeWorkspaceId"] != f.ws)
    {
        close(a);
        return true;
    }
    false
}

pub(super) fn request_selected(a: &mut App) {
    if let Some(state) = &form(a).sale {
        let index = state.requested;
        request(a, index);
    }
}

fn retry(a: &mut App) {
    let f = form(a);
    let Some(state) = &mut f.sale else { return };
    if state.stale {
        state.result = Value::Null;
        state.error = None;
        f.comparison.invalidate();
        f.base = None;
        load_settings(a);
    } else {
        request_selected(a);
    }
}

pub(super) fn request(a: &mut App, index: u64) {
    let f = &a.reports.books.form;
    let (Some(base), Some(s)) = (&f.base, &f.sale) else {
        return;
    };
    let mut args = sm::update_args(&base.profile_id, &Map::new(), false, &a.expected_scope());
    args["expected_input_version"] = base.input_version.clone();
    args["compare"] = json!({"sale_year":s.year,"index":index});
    if s.result["snapshot_sha256"].is_string() {
        args["expected_snapshot"] = s.result["snapshot_sha256"].clone();
    }
    let ticket = a.send_ticket("ui.profiles.settings", args, TAG);
    if let Some(state) = &mut form(a).sale {
        state.requested = index;
        state.stale = false;
        state.ticket = Some(ticket);
        state.error = None;
        state.trial = false;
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
        .sale
        .as_ref()
        .and_then(|s| s.ticket.as_ref())
        .is_some_and(|t| t.answers(a))
    {
        return true;
    }
    let f = form(a);
    let (Some(s), Some(base)) = (&mut f.sale, &f.base) else {
        return true;
    };
    s.ticket = None;
    if r.error.is_some() {
        s.stale = matches!(
            r.error_detail["code"].as_str(),
            Some("stale_input" | "journals_stale")
        );
        s.error = Some(match r.error_detail["code"].as_str() {
            Some("journals_stale") => t("onboarding:books.settings.comparison.stale"),
            Some("comparison_blocked") => t("onboarding:books.settings.comparison.blocked"),
            Some("stale_input") => label("stale"),
            _ => refusal(r),
        });
    } else if r.data["profile_id"] == base.profile_id
        && r.data["input_version"] == base.input_version
        && r.data["planning_only"] == true
        && r.data["sale"]["year"] == s.year
        && r.data["sale"]["index"] == s.requested
        && r.data["sale"]["count"]
            .as_u64()
            .is_some_and(|n| s.requested < n || (s.requested == 0 && n == 0))
        && r.data["snapshot_sha256"].is_string()
        && (s.result.is_null() || s.result["snapshot_sha256"] == r.data["snapshot_sha256"])
    {
        s.result = r.data.clone();
    } else {
        s.stale = true;
        s.error = Some(label("stale"))
    }
    true
}

pub(crate) fn select(a: &mut App, trial: bool) {
    if let Some(s) = &mut form(a).sale {
        s.trial = trial && s.result["sale"]["trial"].is_object();
    }
}

pub(super) fn nav(tk: &Tk, tab: Tab, from_sale: bool) -> El {
    let link = |to, key: &str, name: String, icon| {
        button(tk, key, Variant::Link, Size::Sm, Some(icon), &name, true).on_press(
            move |a: &mut App| {
                show_tab(a, to);
                if tab == Tab::Sale
                    && to == Tab::Scenarios
                    && form(a).comparison.submitted.is_null()
                {
                    comparison::preview(a);
                }
            },
        )
    };
    let mut bar = row()
        .key("sale-nav")
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .flex_wrap();
    if tab != Tab::Sale && from_sale {
        bar = bar.child(link(Tab::Sale, "sale-back", label("back"), &I::ARROW_LEFT));
    }
    if tab != Tab::Scenarios {
        bar = bar.child(link(
            Tab::Scenarios,
            "sale-advanced",
            label("advanced"),
            &I::SLIDERS_HORIZONTAL,
        ));
    }
    if tab != Tab::History {
        bar = bar.child(link(
            Tab::History,
            "sale-history",
            t("onboarding:books.settings.comparison.timeline"),
            &I::HISTORY,
        ));
    }
    bar
}

pub(super) fn build(
    app: &App,
    tk: &Tk,
    base: &Settings,
    state: &State,
) -> (String, String, El, f32) {
    let hidden = app.prefs.hide_sensitive();
    let wide = app.shell.window_w >= tk.r(45.0);
    let sale = &state.result["sale"];
    let side = &sale[if state.trial { "trial" } else { "active" }];
    let mut title = label("open");
    let mut body = col().w_full().gap(tk.r(0.875));
    let desc = message(
        "year",
        &[("year", &state.year.to_string()), ("book", &base.label)],
    );
    if let Some(error) = &state.error {
        body = body.child(error_box(tk, error)).child(
            row().child(
                button(
                    tk,
                    "sale-retry",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.retry"),
                    true,
                )
                .on_press(retry),
            ),
        );
    } else if state.ticket.is_some() {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(spinner(tk, tk.r(1.0)))
                .child(note(tk, &t("common:state.loading"))),
        );
    } else if !side.is_object() {
        body = body.child(note(tk, &label("empty")));
    } else {
        let view = Sale {
            base,
            sale,
            side,
            hidden,
            trial: state.trial,
        };
        title = view.heading();
        body = body.child(view.contents(tk, wide).key("sale-contents"));
    }
    body = body.child(nav(tk, Tab::Sale, true));
    let head = col()
        .w_full()
        .pr(tk.r(2.0))
        .gap(tk.r(0.25))
        .child(
            text(title.clone())
                .font(tk.tlg(600.0))
                .wrap()
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(note(tk, &desc));
    (
        title,
        desc,
        col().w_full().gap(tk.r(1.0)).child(head).child(body),
        tk.r(44.0),
    )
}

fn fragments(side: &Value) -> &[Value] {
    side["lots"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

// Use the same order when toggling scopes. A partial match is still used,
// and a truncated result cannot prove that a lot was left out.
fn cards_for(sale: &Value, trial: bool) -> Vec<(&Value, bool)> {
    let side = &sale[if trial { "trial" } else { "active" }];
    let other = &sale[if trial { "active" } else { "trial" }];
    let used = fragments(side);
    let mut list = used.iter().map(|lot| (lot, true)).collect::<Vec<_>>();
    if side["truncated"] != true {
        list.extend(
            fragments(other)
                .iter()
                .filter(|lot| {
                    lot["row"].is_string() && !used.iter().any(|u| u["row"] == lot["row"])
                })
                .map(|lot| (lot, false)),
        );
    }
    list.sort_by_key(|(lot, _)| (string(&lot["date"]), string(&lot["row"])));
    list
}

struct Sale<'a> {
    base: &'a Settings,
    sale: &'a Value,
    side: &'a Value,
    hidden: bool,
    trial: bool,
}
impl Sale<'_> {
    fn amount(&self, raw: &str, unit: &str) -> String {
        if self.hidden {
            return crate::ui::hidden_amount();
        }
        let symbol = if unit == "EUR" { "€" } else { unit };
        format!("{} {symbol}", comparison::decimal(raw))
    }
    fn money(&self, v: &Value) -> String {
        v.as_str()
            .map(|n| self.amount(n, &self.base.fiat_currency))
            .unwrap_or_else(|| "—".into())
    }
    fn wallet(&self, v: &Value) -> &str {
        self.base.wallets.name(v).unwrap_or("—")
    }
    fn heading(&self) -> String {
        let gain = string(&self.side["gain"]);
        if self.hidden || !gain.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            return label("open");
        }
        let key = match (self.trial, gain.starts_with('-')) {
            (false, false) => "gain",
            (false, true) => "loss",
            (true, false) => "trialGain",
            (true, true) => "trialLoss",
        };
        message(
            key,
            &[(
                "amount",
                &self.amount(gain.trim_start_matches('-'), &self.base.fiat_currency),
            )],
        )
    }
    fn contents(&self, tk: &Tk, wide: bool) -> El {
        let sale = self.sale;
        let mut body = col().w_full().gap(tk.r(0.875));
        let quantity = self.amount(string(&self.side["quantity"]), string(&sale["asset"]));
        let name = message(
            if self.hidden { "soldHidden" } else { "sold" },
            &[
                ("amount", &quantity),
                ("wallet", self.wallet(&sale["wallet_id"])),
            ],
        );
        let mut head = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .py(tk.r(0.75))
            .border_sides([1.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout()
            .child(ic(&I::TRENDING_UP, tk.r(1.25), kit::amber(tk)).a11y_hidden())
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(tk.r(0.2))
                    .child(text(name).font(tk.tsm(600.0)).color(tk.fg).wrap_anywhere())
                    .child(note(tk, &when(sale))),
            );
        let count = sale["count"].as_u64().unwrap_or(0);
        if count > 1 {
            let i = sale["index"].as_u64().unwrap_or(0);
            let nav = row()
                .center_y()
                .gap(tk.r(0.375))
                .child(
                    button(
                        tk,
                        "sale-prev",
                        Variant::Ghost,
                        Size::Xs,
                        Some(&I::CHEVRON_LEFT),
                        &label("prev"),
                        i > 0,
                    )
                    .on_press(move |a: &mut App| request(a, i.saturating_sub(1))),
                )
                .child(note(tk, &format!("{} / {count}", i + 1)))
                .child(
                    button(
                        tk,
                        "sale-next",
                        Variant::Ghost,
                        Size::Xs,
                        Some(&I::CHEVRON_RIGHT),
                        &label("next"),
                        i + 1 < count,
                    )
                    .on_press(move |a: &mut App| request(a, i + 1)),
                );
            head = if wide {
                head.child(nav)
            } else {
                col().w_full().gap(tk.r(0.5)).child(head).child(nav)
            };
        } else if wide {
            head = head.child(
                text(self.money(&self.side["proceeds"]))
                    .font(tk.tbase(600.0))
                    .color(tk.fg)
                    .wrap_anywhere()
                    .shrink(),
            );
        }
        body = body.child(head);
        let scope = if self.trial {
            string(&sale["scope"])
        } else {
            &self.base.pool
        };
        if sale["trial"].is_object() {
            let items = [
                (false, &*self.base.pool, "active"),
                (true, string(&sale["scope"]), "try"),
            ]
            .into_iter()
            .map(|(trial, pool, key)| {
                let name = message(key, &[("scope", &model::pool_scope_label(pool))]);
                segment(tk, &format!("sale-{key}"), name, self.trial == trial)
                    .role("radio")
                    .focus_selected(self.trial == trial)
                    .grow(1.0)
                    .on_press(move |a: &mut App| select(a, trial))
            })
            .collect();
            body = body.child(
                segmented(tk, items)
                    .w_full()
                    .role("radiogroup")
                    .label(label("scope")),
            );
        } else {
            body = body.child(note(
                tk,
                &format!(
                    "{} · {}",
                    model::pool_scope_label(scope),
                    label("unavailable")
                ),
            ));
        }
        let mut cards = col().w_full().gap(tk.r(0.375));
        let used = fragments(self.side);
        for (lot, counts) in cards_for(sale, self.trial) {
            cards = cards.child(self.fragment(tk, lot, counts));
        }
        if !used.is_empty() {
            body = body.child(cards);
        }
        if self.side["truncated"] == true {
            body = body.child(note(tk, &label("truncated")));
        }
        let method = self.base.method.to_ascii_lowercase();
        let why = match method.as_str() {
            "fifo" | "lifo" | "hifo" | "lofo" => label(&method),
            "uk_share_matching" => label("matching"),
            "moving_average_at" => label("austrian"),
            _ => message("average", &[("method", &model::method_label(&method))]),
        };
        let pool = match scope {
            "wallet" => message("wallet", &[("wallet", self.wallet(&sale["wallet_id"]))]),
            "global" => label("global"),
            _ => model::pool_scope_help(scope).unwrap_or_default(),
        };
        let mut explanation = format!("{pool} {why}");
        if let [lot] = used
            && lot["date"].is_string()
            && self.wallet(&lot["wallet_id"]) != "—"
            && self.side["truncated"] != true
        {
            explanation.push(' ');
            explanation.push_str(&message(
                "source",
                &[
                    ("date", &date(&lot["date"])),
                    ("wallet", self.wallet(&lot["wallet_id"])),
                ],
            ));
        }
        body = body
            .child(
                text(explanation)
                    .w_full()
                    .wrap()
                    .font(tk.tsm(400.0))
                    .color(tk.fg),
            )
            .child(self.math(tk, wide));
        if self.trial && !self.hidden {
            let n = string(&sale["delta"]);
            let change = if !n.bytes().any(|b| matches!(b, b'1'..=b'9')) {
                label("same")
            } else {
                message(
                    if n.starts_with('-') {
                        "lower"
                    } else {
                        "higher"
                    },
                    &[(
                        "amount",
                        &self.amount(n.trim_start_matches('-'), &self.base.fiat_currency),
                    )],
                )
            };
            body = body.child(
                text(change)
                    .w_full()
                    .wrap()
                    .font(tk.tsm(600.0))
                    .color(tk.fg)
                    .role("status"),
            );
        }
        if !self.hidden {
            let remaining = if self.trial && sale["active"]["remaining"] != self.side["remaining"] {
                message(
                    "remainingTrial",
                    &[
                        ("before", &self.money(&sale["active"]["remaining"])),
                        ("after", &self.money(&self.side["remaining"])),
                    ],
                )
            } else {
                message(
                    "remaining",
                    &[("amount", &self.money(&self.side["remaining"]))],
                )
            };
            body = body.child(note(tk, &remaining));
        }
        if self.trial {
            body = body.child(note(tk, &label("preview")));
        }
        body
    }

    fn fragment(&self, tk: &Tk, lot: &Value, used: bool) -> El {
        let amber = crate::settings::controls::amber_soft(tk);
        let ink = if used { tk.fg } else { tk.muted_fg };
        let amount = self.amount(string(&lot["quantity"]), string(&self.sale["asset"]));
        let name = message(
            "lot",
            &[
                ("amount", &amount),
                ("wallet", self.wallet(&lot["wallet_id"])),
            ],
        );
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .padding(tk.r(0.75))
            .radius(tk.r(0.625))
            .border(1.0, if used { amber.alpha(0.55) } else { tk.border })
            .border_layout()
            .fill(if used {
                amber.alpha(0.06)
            } else {
                tk.background
            })
            .child(
                ic(
                    if used { &I::CIRCLE_CHECK } else { &I::WALLET },
                    tk.r(1.125),
                    if used { amber } else { ink },
                )
                .a11y_hidden(),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(tk.r(0.125))
                    .child(text(name).font(tk.tsm(500.0)).color(ink).wrap_anywhere())
                    .child(note(tk, &date(&lot["date"]))),
            )
            .child(
                col()
                    .items_end()
                    .gap(tk.r(0.125))
                    .shrink()
                    .child(
                        text(self.money(&lot["basis"]))
                            .font(tk.tsm(600.0))
                            .color(ink)
                            .wrap_anywhere(),
                    )
                    .child(
                        text(label(if used { "used" } else { "unused" }))
                            .font(tk.txs(500.0))
                            .color(if used { amber } else { ink })
                            .wrap(),
                    ),
            )
    }

    fn math(&self, tk: &Tk, wide: bool) -> El {
        let horizontal = wide && self.side["expenses"].is_null();
        let mut line = if horizontal { row().center_y() } else { col() };
        let mut fields = vec![("proceeds", ""), ("basis", "−")];
        if self.side["expenses"].is_string() {
            fields.push(("expenses", "−"));
        }
        fields.push(("gain", "="));
        for (k, op) in fields {
            let caption = label(if k == "gain" { "result" } else { k });
            let value = text(self.money(&self.side[k]))
                .font(tk.tlg(600.0))
                .color(tk.fg)
                .wrap_anywhere();
            let sign = if self.side["simple"] == true { op } else { "" };
            if horizontal {
                if !sign.is_empty() {
                    line = line.child(text(sign).color(tk.muted_fg).font(tk.tlg(400.0)));
                }
                line = line.child(
                    col()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .gap(tk.r(0.25))
                        .child(note(tk, &caption))
                        .child(value),
                );
            } else {
                line = line.child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(tk.r(0.5))
                        .child(note(tk, &format!("{sign} {caption}")))
                        .child(value.shrink()),
                );
            }
        }
        line.w_full()
            .padding(tk.r(1.0))
            .gap(tk.r(0.75))
            .radius(tk.r(0.75))
            .fill(tk.muted.alpha(0.45))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparing_keeps_the_rows_stable_and_never_guesses_unused_lots() {
        let mut sale = json!({"active":{"lots":[{"date":"2024-01-01","row":"a"},{"date":"2024-01-03","row":"c","quantity":"1"}]},"trial":{"lots":[{"date":"2024-02-01","row":"b"},{"date":"2024-01-03","row":"c","quantity":"0.5"}]}});
        let cards = |s: &Value, trial| {
            cards_for(s, trial)
                .into_iter()
                .map(|(lot, used)| (lot["row"].clone(), used))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            cards(&sale, false),
            vec![(json!("a"), true), (json!("c"), true), (json!("b"), false)]
        );
        assert_eq!(
            cards(&sale, true),
            vec![(json!("a"), false), (json!("c"), true), (json!("b"), true)]
        );
        sale["trial"]["truncated"] = json!(true);
        assert!(cards(&sale, true).iter().all(|(_, used)| *used));
    }
    #[test]
    fn privacy_masks_gain_in_the_title_and_each_amount() {
        let base = Settings {
            fiat_currency: "EUR".into(),
            ..Default::default()
        };
        let side = json!({"gain":"-1200.00000000001"});
        let mut sale = Sale {
            base: &base,
            sale: &Value::Null,
            side: &side,
            hidden: true,
            trial: true,
        };
        assert_eq!(sale.heading(), label("open"));
        assert_eq!(sale.money(&side["gain"]), crate::ui::hidden_amount());
        sale.hidden = false;
        assert!(sale.heading().contains("00000000001"));
        assert!(sale.money(&side["gain"]).starts_with('−'));
    }
    #[test]
    fn retry_keeps_the_failed_index_and_refreshes_only_a_stale_snapshot() {
        let mut a = crate::app::tests::quiet_app();
        let f = form(&mut a);
        f.base = Some(Settings::default());
        f.sale = Some(State {
            generation: 0,
            year: 2024,
            requested: 2,
            stale: false,
            ticket: None,
            result: json!({"snapshot_sha256":"old","sale":{"index":1}}),
            error: Some("failed".into()),
            trial: false,
        });
        f.comparison.submitted = json!({"pool":"wallet"});
        retry(&mut a);
        let f = form(&mut a);
        assert!(f.comparison.submitted.is_object());
        let state = f.sale.as_mut().unwrap();
        assert_eq!(state.requested, 2);
        assert!(state.ticket.take().is_some());
        assert_eq!(state.result["snapshot_sha256"], "old");
        state.stale = true;
        retry(&mut a);
        let f = form(&mut a);
        assert!(f.loading.is_some() && f.base.is_none());
        let state = f.sale.as_ref().unwrap();
        assert_eq!(state.requested, 2);
        assert!(state.result.is_null() && f.comparison.submitted.is_null());
    }

    #[test]
    fn switching_preview_is_local_and_book_refresh_drops_the_dialog() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.report.year = Some(2024);
        form(&mut a).sale = Some(State {
            generation: a.book_generation,
            year: 2024,
            requested: 0,
            stale: false,
            ticket: None,
            result: json!({"sale":{"trial":{"gain":"20"}}}),
            error: None,
            trial: false,
        });
        select(&mut a, true);
        assert!(form(&mut a).sale.as_ref().unwrap().trial);
        select(&mut a, false);
        assert!(!form(&mut a).sale.as_ref().unwrap().trial);
        assert!(a.pending.is_empty());
        a.book_generation += 1;
        assert!(dismiss_stale(&mut a));
        assert!(form(&mut a).sale.is_none());
    }
}
