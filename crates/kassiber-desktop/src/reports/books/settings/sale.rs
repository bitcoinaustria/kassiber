//! Report-only explanation. The two sides come from one immutable replay.
//! Neither the scope switch nor browsing another sale edits the profile.
use super::*;
use crate::app::moved::Moved;
use crate::reports::report::effective_year;
use crate::ui::{segment, segmented};

const TAG: &str = "reports.books.sale";

pub(crate) struct State {
    generation: u64,
    year: i32,
    requested: u64,
    /// The sale on screen. Only its place can change with the book.
    row: Option<String>,
    stale: bool,
    ticket: Option<crate::app::Ticket>,
    result: Value,
    error: Option<String>,
    trial: bool,
    /// The user opened the sale. Its figures may be gone since, the way back to it is not.
    asked: bool,
    moved: Moved,
    /// Kassiber is bringing the figures up to date; the calculations of these tabs follow by
    /// themselves. Both can wait at once.
    waits: Vec<Tab>,
}

/// The figures are out of date: whether the calculation of `tab` can wait for Kassiber.
pub(super) fn wait(a: &mut App, r: &Reply, tab: Tab) -> bool {
    let waits = r.error_detail["code"] == "journals_stale" && !a.journals_need_user();
    let f = form(a);
    let Some(state) = &mut f.sale else {
        return false;
    };
    state.waits.retain(|waiting| *waiting != tab);
    let moved = if tab == Tab::Scenarios {
        &mut f.comparison.moved
    } else {
        &mut state.moved
    };
    let waits = waits && moved.again(false);
    if waits {
        state.waits.push(tab);
    }
    waits
}

/// Whether the calculation of `tab` waits for the figures.
pub(super) fn waits(f: &Form, tab: Tab) -> bool {
    f.sale
        .as_ref()
        .is_some_and(|state| state.waits.contains(&tab))
}

/// Ends the wait: calculates with the new figures, or says why there are none. The user may
/// look at another tab by then.
fn settle(a: &mut App) -> bool {
    let (failed, settled) = (a.journals_need_user(), a.journals_settled());
    let Some(state) = &mut form(a).sale else {
        return false;
    };
    if state.waits.is_empty() || !(failed || settled) {
        return false;
    }
    for tab in std::mem::take(&mut state.waits) {
        match (failed, tab == Tab::Scenarios) {
            (true, false) => fail(a, comparison::label("stale")),
            (true, true) => comparison::fail(a, "stale"),
            (false, false) => request_selected(a),
            (false, true) => comparison::preview(a),
        }
    }
    true
}

fn fail(a: &mut App, why: String) {
    if let Some(state) = &mut form(a).sale {
        state.error = Some(why);
    }
}

/// The book could not be read again. The shown figures may be older than it, so they go; after
/// a few attempts the user reads why and can try again.
pub(super) fn unread(a: &mut App, why: String) {
    let Some(state) = &mut form(a).sale else {
        return;
    };
    state.result = Value::Null;
    let again = state.moved.again(false);
    if !again {
        state.stale = true;
        state.error = Some(why.clone());
    }
    let c = &mut form(a).comparison;
    c.reread |= c.outdated();
    if again {
        load_settings(a);
    } else {
        c.unread(why);
    }
}

pub(super) fn loading(state: &State) -> bool {
    state.result.is_null() && state.error.is_none()
}

/// Figures are on their way: asked for, or waited for.
fn calculates(state: &State) -> bool {
    state.ticket.is_some() || !state.result.is_object()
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
        row: None,
        stale: false,
        ticket: None,
        result: Value::Null,
        error: None,
        trial: false,
        asked: false,
        moved: Moved::default(),
        waits: vec![],
    });
}
pub(super) fn from_sale(state: &State) -> bool {
    state.asked || !state.result.is_null() || state.error.is_some()
}

pub(crate) fn close(a: &mut App) {
    if form(a).sale.is_some() {
        super::super::dialogs::close(a);
    }
}
/// Another year or book closes the calculation. The same book, changed or only read again,
/// keeps it open: it is checked quietly, and only calculated again when it did change.
pub(crate) fn follow(a: &mut App) -> bool {
    let f = &a.reports.books.form;
    let Some(state) = &f.sale else { return false };
    let elsewhere =
        |p: &Value| p["activeProfileId"] != f.profile_id || p["activeWorkspaceId"] != f.ws;
    if a.shell.settings_open
        // The default year may move with the book. Only the user's choice asks for another one.
        || a.reports.report.year.is_some_and(|year| year != state.year)
        || a.read("ui.profiles.snapshot").is_some_and(elsewhere)
    {
        close(a);
        return true;
    }
    if a.book_generation == state.generation {
        return settle(a);
    }
    let generation = a.book_generation;
    if let Some(state) = &mut form(a).sale {
        state.generation = generation;
    }
    load_settings(a);
    true
}

/// The settings are read: `moved` says that the book is another one than was calculated with.
pub(super) fn settings_read(a: &mut App, moved: bool) {
    let Some(state) = &mut form(a).sale else {
        return;
    };
    if moved {
        state.result = Value::Null;
        state.ticket = None;
    }
    // Behind the scenarios it is calculated again once it is shown.
    if form(a).tab != Tab::Scenarios {
        ask_again(a);
    }
}

/// Calculates what is missing or failed.
pub(super) fn ask_again(a: &mut App) {
    if let Some(state) = &mut form(a).sale
        && state.ticket.is_none()
        && !state.waits.contains(&Tab::Sale)
        && (state.result.is_null() || state.error.is_some())
    {
        state.error = None;
        request_selected(a);
    }
}

pub(super) fn request_selected(a: &mut App) {
    if let Some(state) = &form(a).sale {
        let (index, row) = (state.requested, state.row.clone());
        request(a, index, row);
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

pub(super) fn request(a: &mut App, index: u64, row: Option<String>) {
    let f = &a.reports.books.form;
    let (Some(base), Some(s)) = (&f.base, &f.sale) else {
        return;
    };
    let mut args = sm::update_args(&base.profile_id, &Map::new(), false, &a.expected_scope());
    args["expected_input_version"] = base.input_version.clone();
    args["compare"] = json!({"sale_year":s.year,"index":index});
    if let Some(row) = &row {
        args["compare"]["row"] = json!(row);
    }
    if s.result["snapshot_sha256"].is_string() {
        args["expected_snapshot"] = s.result["snapshot_sha256"].clone();
    }
    let ticket = a.send_ticket("ui.profiles.settings", args, TAG);
    if let Some(state) = &mut form(a).sale {
        (state.requested, state.row) = (index, row);
        state.asked = true;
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
    replied(a, r);
    let wait = wait(a, r, Tab::Sale);
    if let Some(s) = &mut form(a).sale {
        if wait {
            // The figures on screen are older than the book: it loads until the new ones come.
            (s.error, s.result) = (None, Value::Null);
        } else if !s.stale {
            s.moved = Moved::default();
        } else if r.error_detail["code"] != "journals_stale" && s.moved.again(false) {
            retry(a);
        }
    }
    true
}

fn replied(a: &mut App, r: &Reply) {
    let f = form(a);
    let (Some(s), Some(base)) = (&mut f.sale, &f.base) else {
        return;
    };
    s.ticket = None;
    if r.error.is_some() {
        s.stale = matches!(
            r.error_detail["code"].as_str(),
            Some("stale_input" | "journals_stale")
        );
        s.error = Some(match r.error_detail["code"].as_str() {
            Some("stale_input") => label("stale"),
            _ => comparison::refused(r),
        });
    } else if r.data["profile_id"] == base.profile_id
        && r.data["input_version"] == base.input_version
        && r.data["planning_only"] == true
        && r.data["sale"]["year"] == s.year
        && let Some(index) = r.data["sale"]["index"].as_u64()
        && (index == s.requested || s.row.is_some())
        && r.data["sale"]["count"]
            .as_u64()
            .is_some_and(|n| index < n || (index == 0 && n == 0))
        && r.data["snapshot_sha256"].is_string()
        && (s.result.is_null() || s.result["snapshot_sha256"] == r.data["snapshot_sha256"])
    {
        s.requested = index;
        s.row = r.data["sale"]["row"].as_str().map(str::to_owned);
        s.result = r.data.clone();
    } else {
        s.stale = true;
        s.error = Some(label("stale"))
    }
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
    } else if calculates(state) {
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
                    .gap(tk.r(0.25))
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
                    .on_press(move |a: &mut App| request(a, i.saturating_sub(1), None)),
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
                    .on_press(move |a: &mut App| request(a, i + 1, None)),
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
            row: None,
            stale: false,
            ticket: None,
            result: json!({"snapshot_sha256":"old","sale":{"index":1}}),
            error: Some("failed".into()),
            trial: false,
            asked: false,
            moved: Moved::default(),
            waits: vec![],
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
    fn switching_preview_is_local_and_a_refresh_keeps_the_open_calculation() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.report.year = Some(2024);
        form(&mut a).sale = Some(State {
            generation: a.book_generation,
            year: 2024,
            requested: 0,
            row: None,
            stale: false,
            ticket: None,
            result: json!({"sale":{"trial":{"gain":"20"}}}),
            error: None,
            trial: false,
            asked: false,
            moved: Moved::default(),
            waits: vec![],
        });
        select(&mut a, true);
        assert!(form(&mut a).sale.as_ref().unwrap().trial);
        select(&mut a, false);
        assert!(!form(&mut a).sale.as_ref().unwrap().trial);
        assert!(a.pending.is_empty());

        // A refresh, for example after a sync of Kassiber's own, only looks whether the book
        // is still the one that was calculated with.
        let settings = |version: u64| json!({"profile_id":"p","label":"Book","journal_input_version":version,"tax_country":"at"});
        form(&mut a).profile_id = "p".into();
        form(&mut a).base = Settings::parse(&settings(1));
        assert!(form(&mut a).base.is_some());
        let read = |a: &mut App, version: u64| {
            a.book_generation += 1;
            assert!(follow(a) && !follow(a));
            assert!(form(a).sale.as_ref().unwrap().result.is_object());
            crate::app::tests::drop_answers(a);
            let asked = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "reports.books.form_settings");
            let id = asked.unwrap().0.clone();
            crate::app::tests::answer(a, &id, "ui.profiles.settings", settings(version));
            a.pump();
        };
        read(&mut a, 1);
        let state = form(&mut a).sale.as_ref().unwrap();
        assert!(state.result.is_object() && state.ticket.is_none());
        read(&mut a, 2);
        assert_eq!(form(&mut a).base.as_ref().unwrap().input_version, 2);
        assert!(form(&mut a).sale.as_ref().unwrap().result.is_null());
        let asked = |a: &App| {
            a.sent
                .iter()
                .filter(|(_, args)| args["compare"].is_object())
                .count()
        };
        assert_eq!(asked(&a), 1, "only the changed book is calculated again");

        // Behind the scenarios the old figures go as well, and come back new with the tab.
        let state = form(&mut a).sale.as_mut().unwrap();
        (state.result, state.ticket) = (json!({"sale":{}}), None);
        form(&mut a).tab = Tab::Scenarios;
        a.book_generation += 1;
        assert!(follow(&mut a));
        crate::app::tests::drop_answers(&mut a);
        let mut open = a.pending.iter();
        let settings_id = open.find(|(_, (tag, _, _))| *tag == "reports.books.form_settings");
        let id = settings_id.unwrap().0.clone();
        crate::app::tests::answer(&mut a, &id, "ui.profiles.settings", settings(3));
        a.pump();
        let state = form(&mut a).sale.as_ref().unwrap();
        assert!(
            state.result.is_null() && from_sale(state),
            "the way back stays"
        );
        let sent = asked(&a);
        show_tab(&mut a, Tab::Sale);
        assert_eq!(asked(&a), sent + 1);
        form(&mut a).tab = Tab::default();

        // The book's default year may move with it: that is not the user's choice.
        a.reports.report.year = None;
        assert!(!follow(&mut a) && form(&mut a).sale.is_some());

        // Another year is another calculation.
        a.reports.report.year = Some(2025);
        assert!(follow(&mut a) && form(&mut a).sale.is_none());
    }

    /// A book that changes between two answers is read again without a press, a few times.
    #[test]
    fn a_calculation_the_book_moved_under_starts_over_by_itself() {
        let mut a = crate::app::tests::quiet_app();
        a.reports.report.year = Some(2024);
        let f = form(&mut a);
        f.profile_id = "p".into();
        let settings =
            json!({"profile_id":"p","label":"Book","journal_input_version":1,"tax_country":"at"});
        f.base = Settings::parse(&settings);
        f.sale = Some(State {
            generation: 0,
            year: 2024,
            requested: 0,
            row: None,
            stale: false,
            ticket: None,
            result: Value::Null,
            error: None,
            trial: false,
            asked: false,
            moved: Moved::default(),
            waits: vec![],
        });
        request_selected(&mut a);
        let respond = |a: &mut App, tag: &str, data: Result<&Value, &str>| {
            crate::app::tests::drop_answers(a);
            let asked = a.pending.iter().find(|(_, (t, _, _))| *t == tag);
            let id = asked.expect(tag).0.clone();
            match data {
                Ok(data) => crate::app::tests::answer(a, &id, "ui.profiles.settings", data.clone()),
                Err(code) => crate::app::tests::refuse(a, &id, code),
            }
            a.pump();
        };
        for _ in 0..3 {
            respond(&mut a, TAG, Err("stale_input"));
            assert!(form(&mut a).sale.as_ref().unwrap().error.is_none());
            respond(&mut a, "reports.books.form_settings", Ok(&settings));
        }
        respond(&mut a, TAG, Err("stale_input"));
        assert!(form(&mut a).sale.as_ref().unwrap().error.is_some());
        assert!(form(&mut a).loading.is_none(), "it does not go on for ever");

        // Out-of-date figures are Kassiber's job: the calculation waits for them.
        for scenarios in [false, true] {
            let f = form(&mut a);
            f.tab = if scenarios {
                Tab::Scenarios
            } else {
                Tab::default()
            };
            let state = f.sale.as_mut().unwrap();
            (state.moved, state.error, state.generation) = (Moved::default(), None, 0);
            state.result = json!({"sale":{}});
            if scenarios {
                comparison::preview(&mut a);
            } else {
                request_selected(&mut a);
            }
            let tag = a.sent.len();
            let asked = if scenarios {
                "reports.books.comparison"
            } else {
                TAG
            };
            respond(&mut a, asked, Err("journals_stale"));
            let f = form(&mut a);
            let waiting = if scenarios { Tab::Scenarios } else { Tab::Sale };
            let state = f.sale.as_ref().unwrap();
            assert!(state.error.is_none());
            assert_eq!(loading(state), !scenarios, "no older sale stays up");
            assert!(waits(f, waiting));
            if !scenarios {
                let state = f.sale.as_ref().unwrap();
                assert!(calculates(state), "it does not say that there is no sale");
            }
            assert_eq!(a.sent.len(), tag);
            // Wherever the user looks meanwhile.
            form(&mut a).tab = Tab::History;
            assert!(follow(&mut a) && !waits(form(&mut a), waiting));
            let compares = a.sent.last().unwrap().1["compare"]["sale_year"].is_null();
            assert_eq!(compares, scenarios);
            assert_eq!(
                a.sent.len(),
                tag + 1,
                "asked again once they are up to date"
            );
        }

        // Both can wait at once, and both go on.
        form(&mut a).tab = Tab::Sale;
        a.pending.clear();
        for (scenarios, asked) in [(false, TAG), (true, "reports.books.comparison")] {
            if scenarios {
                form(&mut a).comparison.invalidate();
                comparison::preview(&mut a);
            } else {
                request_selected(&mut a);
            }
            respond(&mut a, asked, Err("journals_stale"));
        }
        assert_eq!(form(&mut a).sale.as_ref().unwrap().waits.len(), 2);
        let before = a.sent.len();
        assert!(follow(&mut a));
        assert_eq!(a.sent.len(), before + 2);

        // A book that cannot be read again leaves no old figures behind, and says so.
        let state = form(&mut a).sale.as_mut().unwrap();
        (state.moved, state.ticket) = (Moved::default(), None);
        state.result = json!({"sale":{}});
        a.book_generation += 1;
        assert!(follow(&mut a));
        for n in 0..4 {
            respond(&mut a, "reports.books.form_settings", Err("daemon_timeout"));
            let state = form(&mut a).sale.as_ref().unwrap();
            assert!(state.result.is_null());
            assert_eq!(state.error.is_some(), n == 3);
        }
        assert!(form(&mut a).loading.is_none());
        retry(&mut a);
        assert!(form(&mut a).loading.is_some(), "the user can try again");
    }
}
