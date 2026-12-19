//! One read-only activity list. Existing review workspaces own all decisions.
mod detail;
mod missing;
mod route;
mod scenes;
mod track;
use crate::{
    app::{App, Reply, Ticket},
    format,
    i18n::{t, tr},
    icons as I,
    provenance::sof::model::{arr, s},
    reports::ledger::common as c,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
        ic, pairing, surface,
    },
};
use rune::{Cx, El, col, row, text};
pub(super) use scenes::{sample, sample_missing, sample_move, sample_open, sample_route};
use serde_json::{Value, json};
const PAGE: usize = 25;
#[derive(Default)]
pub struct State {
    pending: Option<Ticket>,
    scope: Value,
    generation: u64,
    data: Option<Value>,
    failed: bool,
    offset: usize,
    expanded: Option<usize>,
    group: Option<usize>,
    selected_group: Option<Value>,
    page_version: Option<(Value, Value)>,
    show_all: bool,
    folded: bool,
}
fn eligible(a: &App) -> bool {
    a.route.0 == super::route::HOME && !a.locked && !a.switching() && !a.prefs.hide_sensitive()
}
fn current(a: &App) -> bool {
    let p = &a.custody.economics;
    eligible(a) && p.scope == a.expected_scope() && p.generation == a.book_generation
}
fn move_to(a: &mut App, offset: usize, group: Option<usize>) {
    let p = &mut a.custody.economics;
    p.page_version = p.data.as_ref().filter(|_| offset > 0).map(page_version);
    p.selected_group = group.and_then(|i| p.data.as_ref()?.get("annual")?.get(i).cloned());
    p.offset = offset;
    p.expanded = None;
    p.group = group;
    p.data = None;
    p.failed = false;
}
fn page_version(data: &Value) -> (Value, Value) {
    (
        data["input_version"].clone(),
        data["wallet_search"]["graph_revision"].clone(),
    )
}
pub(super) fn poll(a: &mut App) -> bool {
    if !current(a) {
        a.custody.economics = State::default();
    }
    let p = &a.custody.economics;
    if !eligible(a) || p.failed || p.pending.is_some() || p.data.is_some() {
        return false;
    }
    let scope = a.expected_scope();
    if s(&scope, "profile_id").is_empty() || s(&scope, "workspace_id").is_empty() {
        return false;
    }
    let mut args = json!({"economics":true,"limit":PAGE,"offset":p.offset,"expected_scope":scope});
    if let Some(i) = p.group {
        args["annual_index"] = json!(i)
    }
    let ticket = a.send_ticket("ui.transfers.list", args, "custody.economics.list");
    let p = &mut a.custody.economics;
    p.scope = scope;
    p.generation = a.book_generation;
    p.pending = Some(ticket);
    true
}
pub(super) fn on_reply(a: &mut App, _: &str, r: &Reply) {
    if !current(a)
        || !a
            .custody
            .economics
            .pending
            .as_ref()
            .is_some_and(|t| t.answers(a))
    {
        return;
    }
    let p = &mut a.custody.economics;
    p.pending = None;
    if r.error.is_some() || !r.data["events"].is_array() {
        p.failed = true;
        return;
    }
    if p.page_version
        .as_ref()
        .is_some_and(|version| version != &page_version(&r.data))
        || p.group
            .is_some_and(|i| r.data["annual"].get(i) != p.selected_group.as_ref())
    {
        *p = State::default();
        return;
    }
    p.data = Some(r.data.clone());
}
fn l(key: &str) -> String {
    t(&format!("review:economics.{key}"))
}
fn pay(key: &str) -> String {
    t(&format!("review:payments.{key}"))
}
fn line(tk: &Tk) -> El {
    row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .gap(tk.r(0.5))
}
fn hint(tk: &Tk, title: impl Into<String>) -> El {
    text(title.into())
        .wrap()
        .font(tk.txs(400.))
        .color(tk.muted_fg)
}
fn strong(tk: &Tk, title: impl Into<String>) -> El {
    text(title.into())
        .wrap()
        .font(c::tnum(tk.tsm(600.)))
        .color(tk.fg)
}
fn title(v: &Value) -> String {
    let kind = l(s(v, "kind"));
    let provider = match s(v, "provider") {
        "" | "other" => return kind,
        "cash" => pay("platforms.cash"),
        name => name.to_owned(),
    };
    format!("{kind} · {provider}")
}
fn date(raw: &str) -> String {
    format::Day::parse(raw)
        .map(|d| d.long_ui())
        .unwrap_or_else(|| t("journals:review.unknownDate"))
}
fn number(raw: &str) -> String {
    let (sign, raw) = raw.strip_prefix('-').map_or(("", raw), |n| ("−", n));
    let (whole, frac) = raw.split_once('.').unwrap_or((raw, ""));
    let whole = whole
        .parse()
        .map(format::count)
        .unwrap_or_else(|_| whole.to_owned());
    let tail = if frac.is_empty() {
        String::new()
    } else if frac.len() > 11 && frac.bytes().take(11).any(|b| b != b'0') {
        format!(
            "{}…",
            format::decimal_input(&format!(".{}", frac.get(..11).unwrap_or(frac)))
        )
    } else {
        format::decimal_input(&format!(".{frac}"))
    };
    format!("{sign}{whole}{tail}")
}
fn amount(raw: &str, asset: &str) -> String {
    if raw.is_empty() {
        return "—".into();
    }
    format!("{} {asset}", number(raw))
}
fn percent(raw: &str) -> String {
    if raw.is_empty() {
        return "—".into();
    }
    let sign = if !raw.starts_with('-') && raw.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        "+"
    } else {
        ""
    };
    format!("{sign}{} %", number(raw))
}
fn asset_icon(tk: &Tk, v: &Value, expanded: bool) -> El {
    let asset = s(v, "asset");
    let (glyph, tint) = match (asset, s(v, "rail")) {
        (_, "lightning") => (&I::ZAP, tk.chart_btc),
        ("BTC" | "LBTC", _) => (&I::BITCOIN, tk.chart_btc),
        _ if v["basis"].is_string() => (&I::LANDMARK, tk.sky.solid),
        _ => (&I::COINS, super::kit::emerald_icon(tk)),
    };
    let size = tk.r(if expanded { 1.85 } else { 1.45 });
    row()
        .size(size, size)
        .radius(size / 2.)
        .center()
        .fill(tint.alpha(0.16))
        .child(ic(glyph, tk.r(if expanded { 1.05 } else { 0.95 }), tint))
        .a11y_hidden()
}
fn leg_value(event: &Value, key: &str, sats: bool) -> (String, Option<String>) {
    let v = &event[key];
    let asset = s(v, "asset");
    let same = event["in"]["asset"] == event["out"]["asset"]
        && event["in"]["rail"] != event["out"]["rail"];
    let note = match s(v, "basis") {
        "reported" => Some(l("reported")),
        "consideration" => Some(l("consideration")),
        "missing" if !event["market_value"].is_string() => Some(l("noAmount")),
        _ if same && matches!(s(v, "rail"), "bitcoin" | "lightning" | "liquid") => {
            Some(l(s(v, "rail")))
        }
        _ => None,
    };
    let value = if v["basis"] == "missing" && event["market_value"].is_string() {
        format!("≈ {}", amount(s(event, "market_value"), asset))
    } else if sats {
        detail::leg_amount(v)
    } else {
        amount(s(v, "amount"), asset)
    };
    (value, note)
}
fn flow(tk: &Tk, event: &Value, horizontal: bool) -> El {
    let leg = |key: &str| {
        let (value, note) = leg_value(event, key, false);
        pairing::Size::List.leg(
            tk,
            asset_icon(tk, &event[key], false),
            None,
            value,
            false,
            note.map(|n| hint(tk, n)),
        )
    };
    pairing::Size::List.flow(tk, leg("out"), leg("in"), horizontal)
}
fn badge(tk: &Tk, v: &Value) -> El {
    let pct = s(v, "effective_premium_pct");
    let (label, color) = if v["kind"] == "wallet_path" {
        (
            crate::i18n::tc(
                "review:economics.hops",
                v["hops"].as_u64().unwrap_or_default() as usize,
                &[],
            ),
            tk.sky.text,
        )
    } else if v["estimated"] == true {
        (pay("estimateOnly"), tk.muted_fg)
    } else if v["partial"] == true {
        (l("partial"), tk.muted_fg)
    } else if !pct.is_empty() {
        (
            percent(pct),
            if pct.starts_with('-') {
                tk.sky.text
            } else {
                tk.warn.text
            },
        )
    } else if v["difference"].is_string() {
        (l("difference"), tk.muted_fg)
    } else if let [fee] = arr(v, "fees") {
        (
            format!(
                "{} · {}",
                l("fee"),
                amount(s(fee, "amount"), s(fee, "asset"))
            ),
            tk.muted_fg,
        )
    } else {
        (String::new(), tk.muted_fg)
    };
    text(label).font(c::tnum(tk.tsm(500.))).color(color).wrap()
}
fn entry(tk: &Tk, v: &Value, i: usize, p: &State, width: f32, dev: bool) -> El {
    let wide = width >= tk.r(52.);
    let open = p.expanded == Some(i);
    let mut stamp = date(s(v, "occurred_at"));
    if v["kind"] == "wallet_path"
        && let (Some(a), Some(b)) = (
            format::Day::parse(s(v, "occurred_at")),
            format::Day::parse(s(v, "received_at")),
        )
        && a.iso() != b.iso()
    {
        stamp = format!("{} – {}", a.numeric_ui(), b.numeric_ui());
    }
    if let Some(path) = p.data.as_ref().and_then(|d| route::lookup(v, d)) {
        stamp.push_str(" · ");
        stamp.push_str(&route::count(path));
    }
    let meta = if open {
        let (glyph, color) = match s(v, "kind") {
            "wallet_path" => (&I::BITCOIN, tk.chart_btc),
            "buy" => (&I::ARROW_DOWN_LEFT, super::kit::emerald_icon(tk)),
            "sell" | "payout" => (&I::ARROW_UP_RIGHT, tk.sky.text),
            _ => (&I::ARROW_LEFT_RIGHT, tk.sky.text),
        };
        row()
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.55))
            .child(ic(glyph, tk.r(1.1), color).a11y_hidden())
    } else {
        col().gap(tk.r(0.125))
    }
    .child(strong(tk, title(v)))
    .child(hint(tk, stamp));
    let mut end = row().center_y().gap(tk.r(0.65)).justify_end();
    if !open
        || v["kind"] == "wallet_path"
        || v["estimated"] == true
        || v["partial"] == true
        || v["effective_premium_pct"].is_string()
    {
        end = end.child(badge(tk, v).min_w(0.).shrink());
    }
    let end = end.child(ic(
        if open {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        },
        tk.r(1.),
        tk.muted_fg,
    ));
    let body = if open {
        line(tk).child(meta).child(end)
    } else {
        pairing::line(
            tk,
            if wide { meta.w(tk.r(11.5)) } else { meta },
            flow(tk, v, width > tk.r(28.)),
            if wide { end.w(tk.r(10.)) } else { end },
            wide,
        )
    };
    let mut outer = col()
        .key(format!("economics-row-{}-{i}", p.offset))
        .w_full();
    if i > 0 {
        outer = outer.child(
            rune::el()
                .h(1.)
                .w_full()
                .fill(tk.fg.alpha(0.10))
                .a11y_hidden(),
        )
    }
    let btn = row()
        .w_full()
        .key(format!("economics-{i}"))
        .px(tk.r(0.65))
        .py(tk.r(0.7))
        .child(body)
        .role("button")
        .focusable(true)
        .expanded(open)
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .on_press(move |a: &mut App| a.custody.economics.expanded = (!open).then_some(i));
    if open {
        let content = if v["kind"] == "wallet_path" {
            missing::view(tk, v, width, dev)
        } else {
            detail::view(tk, v, p.data.as_ref().unwrap(), width)
        };
        outer = outer
            .fill(tk.card)
            .radius(tk.r(0.65))
            .child(btn)
            .child(content.key(format!("economics-detail-{i}")));
    } else {
        outer = outer.child(btn)
    }
    outer
}
fn actions(tk: &Tk) -> El {
    let item = |key, icon, title: String, variant, action: fn(&mut App)| {
        button(tk, key, variant, Size::Sm, Some(icon), &title, true).on_press(action)
    };
    line(tk)
        .child(
            row()
                .center_y()
                .gap(tk.r(0.4))
                .flex_wrap()
                .child(item(
                    "economics-review",
                    &I::LIST_CHECKS,
                    l("suggestions"),
                    Variant::Outline,
                    super::open_suggestions,
                ))
                .child(item(
                    "economics-tools",
                    &I::ARROW_LEFT_RIGHT,
                    t("review:transfersPage.title"),
                    Variant::Ghost,
                    super::open_tools,
                )),
        )
        .child(
            row()
                .center_y()
                .gap(tk.r(0.4))
                .flex_wrap()
                .child(item(
                    "economics-link",
                    &I::LINK_2,
                    l("link"),
                    Variant::Outline,
                    super::open_link,
                ))
                .child(item(
                    "economics-payment",
                    &I::LANDMARK,
                    pay("title"),
                    Variant::Default,
                    super::open_payment,
                )),
        )
}
pub(super) fn view(app: &App, cx: &mut Cx<App>, tk: &Tk) -> El {
    let mut page = c::shell(tk).key("economics");
    let h = c::free_h(app, tk);
    if !eligible(app) {
        page = page.child(
            row().child(
                button(
                    tk,
                    "economics-private-tools",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::ARROW_LEFT_RIGHT),
                    &t("review:transfersPage.title"),
                    true,
                )
                .on_press(super::open_tools),
            ),
        );
        return page.child(c::centered(
            tk,
            "economics-hidden",
            &I::EYE_OFF,
            tk.muted_fg,
            l("hidden"),
            pay("hidden"),
            None,
            h,
        ));
    }
    page = page.child(actions(tk));
    let p = &app.custody.economics;
    if current(app) && p.failed {
        return page.child(c::centered(
            tk,
            "economics-error",
            &I::CIRCLE_ALERT,
            tk.warn.text,
            l("error"),
            String::new(),
            Some(
                button(
                    tk,
                    "economics-retry",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::REFRESH_CW),
                    &l("retry"),
                    true,
                )
                .on_press(|a: &mut App| a.custody.economics = State::default()),
            ),
            h,
        ));
    }
    let Some(data) = p.data.as_ref().filter(|_| current(app)) else {
        return page.child(
            col()
                .w_full()
                .min_h(h)
                .center()
                .gap(tk.r(0.65))
                .child(ui::loading(tk.r(1.5), tk.muted_fg))
                .child(hint(tk, t("sourceFunds:case.loading"))),
        );
    };
    let width = crate::shell::content_width(app, cx, tk);
    let groups = arr(data, "annual");
    let events = arr(data, "events");
    if !groups.is_empty() && (p.group.is_some() || groups.iter().any(|g| magnitude(g).is_some())) {
        page = page.child(chart(tk, p, groups, width >= tk.r(40.)));
    }
    let total = data["total"].as_u64().unwrap_or(0) as usize;
    if let Some(n) = data["skipped"].as_u64().filter(|n| *n > 0) {
        page = page.child(hint(
            tk,
            tr("review:economics.skipped", &[("n", &n.to_string())]),
        ))
    }
    if let Some(n) = data["inactive_count"].as_u64().filter(|n| *n > 0) {
        page = page.child(hint(
            tk,
            crate::i18n::tc("review:payments.inactive", n as usize, &[]),
        ));
    }
    let limited = data["wallet_search"]["limited"] == true && p.group.is_none();
    if limited && total > 0 {
        page = page.child(hint(tk, l("pathLimited")));
    }
    if total == 0 {
        return page.child(c::centered(
            tk,
            "economics-empty",
            &I::ARROW_RIGHT_LEFT,
            tk.muted_fg,
            l("empty"),
            l(if limited { "pathLimited" } else { "emptyHint" }),
            None,
            h,
        ));
    }
    let mut rows = col().w_full();
    for (i, event) in events.iter().enumerate() {
        rows = rows.child(entry(tk, event, i, p, width, app.prefs.developer_tools))
    }
    let mut head = line(tk).child(
        strong(tk, format!("{} · {}", l("activity"), format::count(total)))
            .role("heading")
            .level(2),
    );
    if total > PAGE || p.offset > 0 {
        let mut nav = row().center_y().gap(tk.r(0.4));
        for next in [false, true] {
            let offset = if next {
                data["next_offset"].as_u64().map(|n| n as usize)
            } else {
                p.offset.checked_sub(PAGE)
            };
            let group = p.group;
            nav = nav.child(
                button(
                    tk,
                    format!("economics-more-{next}"),
                    Variant::Ghost,
                    Size::Xs,
                    Some(if next {
                        &I::CHEVRON_RIGHT
                    } else {
                        &I::CHEVRON_LEFT
                    }),
                    &pay(if next { "nextPage" } else { "prevPage" }),
                    offset.is_some(),
                )
                .on_press(move |a: &mut App| {
                    if let Some(offset) = offset {
                        move_to(a, offset, group)
                    }
                }),
            );
        }
        head = head.child(nav)
    }
    page.child(
        col()
            .key("economics-history")
            .w_full()
            .gap(tk.r(0.3))
            .child(head)
            .child(rows),
    )
}
// Only the lengths of the bars use floats. Labels and coverage come from
// the core, including the distinction between an absent quote and zero.
fn magnitude(group: &Value) -> Option<f32> {
    s(group, "average_premium_percent")
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn bar(tk: &Tk, group: &Value, max: f32) -> El {
    let v = magnitude(group);
    let mut bar = row().center_y().h(tk.r(1.7)).a11y_hidden();
    for left in [true, false] {
        let half = row().w(0.).grow(1.).h(tk.r(0.55)).radius(2.);
        let mut half = if v.is_some() {
            half.fill(tk.fg.alpha(0.065))
        } else {
            half
        };
        if let Some(value) = v.filter(|n| if left { *n < 0. } else { *n > 0. }) {
            let width = value.abs() / max;
            let rest = rune::el().w(0.).grow((1. - width) * 100.);
            let mark = rune::el()
                .w(0.)
                .grow(width * 100.)
                .min_w(2.)
                .h(tk.r(0.55))
                .radius(2.)
                .fill(if left { tk.sky.solid } else { tk.chart_btc });
            half = if left {
                half.child(rest).child(mark)
            } else {
                half.child(mark).child(rest)
            };
        }
        bar = bar.child(half);
        if left {
            bar = bar.child(rune::el().w(1.).h(tk.r(1.7)).fill(tk.muted_fg));
        }
    }
    bar
}

fn chart(tk: &Tk, p: &State, groups: &[Value], wide: bool) -> El {
    let mut panel = surface(tk)
        .key("economics-comparison")
        .w_full()
        .px(tk.r(0.9))
        .py(tk.r(0.65))
        .gap(tk.r(0.3));
    let mut header = line(tk).child(
        button(
            tk,
            "economic-chart",
            Variant::Ghost,
            Size::Xs,
            Some(if p.folded {
                &I::CHEVRON_RIGHT
            } else {
                &I::CHEVRON_DOWN
            }),
            &pay("annual"),
            true,
        )
        .expanded(!p.folded)
        .on_press(|a: &mut App| a.custody.economics.folded ^= true),
    );
    if let Some(i) = p.group {
        header = header.child(
            button(
                tk,
                "economic-clear",
                Variant::Outline,
                Size::Xs,
                Some(&I::X),
                &format!("{} · {}", title(&groups[i]), pay("clearGroup")),
                true,
            )
            .on_press(|a: &mut App| move_to(a, 0, None)),
        );
    } else if !p.folded {
        header = header.child(
            row()
                .gap(tk.r(0.9))
                .child(ui::tag(
                    tk,
                    tk.sky.text,
                    Some(&I::ARROW_LEFT),
                    pay("belowMarket"),
                ))
                .child(ui::tag(
                    tk,
                    tk.warn.text,
                    Some(&I::ARROW_RIGHT),
                    pay("aboveMarket"),
                )),
        );
    }
    panel = panel.child(header.key("economics-comparison-header"));
    if p.folded {
        return panel;
    }
    let max = groups
        .iter()
        .filter_map(magnitude)
        .map(f32::abs)
        .fold(0., f32::max);
    for (i, g) in groups
        .iter()
        .enumerate()
        .filter(|(_, group)| p.show_all || magnitude(group).is_some())
        .take(if p.show_all { usize::MAX } else { 3 })
    {
        let selected = p.group == Some(i);
        let all = tr(
            "review:payments.priced",
            &[
                ("priced", &g["priced_count"].to_string()),
                ("all", &g["count"].to_string()),
            ],
        );
        let name = format!("{} · {}", title(g), s(g, "year"));
        let details = format!("{}/{} · {all}", s(g, "asset"), s(g, "currency"));
        let info = col()
            .gap(tk.r(0.1))
            .child(strong(tk, name.clone()))
            .child(hint(tk, details.clone()));
        let val = percent(s(g, "average_premium_percent"));
        let mark = bar(tk, g, max);
        let pct = row()
            .w(tk.r(6.))
            .justify_end()
            .child(strong(tk, val.clone()));
        let item = if wide {
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .child(info.w(tk.r(16.)))
                .child(mark.w(0.).grow(1.))
                .child(pct)
        } else {
            col()
                .w_full()
                .child(line(tk).child(info).child(pct))
                .child(mark.w_full())
        };
        panel = panel.child(
            item.key(format!("economic-group-{i}"))
                .px(tk.r(0.5))
                .py(tk.r(0.35))
                .radius(tk.r(0.4))
                .fill(if selected { tk.accent } else { tk.card })
                .hover(tk.row_hover)
                .focus_highlight(tk.accent)
                .role("button")
                .focusable(true)
                .label(format!("{name} · {details} · {val}"))
                .help(pay(if selected {
                    "clearGroup"
                } else {
                    "filterGroup"
                }))
                .on_press(move |a: &mut App| move_to(a, 0, (!selected).then_some(i))),
        );
    }
    if groups.len() > 3 || groups.iter().any(|g| magnitude(g).is_none()) {
        panel = panel.child(
            row().key("economics-groups").child(
                button(
                    tk,
                    "economic-all",
                    Variant::Link,
                    Size::Xs,
                    None,
                    &pay(if p.show_all {
                        "lessGroups"
                    } else {
                        "allGroups"
                    }),
                    true,
                )
                .on_press(|a: &mut App| a.custody.economics.show_all ^= true),
            ),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, drop_answers, quiet_app},
    };

    fn book() -> App {
        let mut a = quiet_app();
        a.route = Route(crate::custody::route::HOME.into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        a
    }
    fn respond(a: &mut App, data: Value) {
        let kind = "ui.transfers.list";
        let id = a
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        answer(a, &id, kind, data);
        a.pump();
    }
    #[test]
    fn drilldown_keeps_the_selected_group_and_discards_reordered_replies() {
        let mut a = book();
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
        let data = json!({"annual":[{"provider":"Peach","count":42}],"events":[{"kind":"buy"}]});
        respond(&mut a, data.clone());
        assert_eq!(a.custody.economics.data, Some(data.clone()));
        move_to(&mut a, 0, Some(0));
        assert!(poll(&mut a));
        respond(&mut a, data);
        move_to(&mut a, 25, Some(0));
        assert!(poll(&mut a));
        let req = &a
            .sent
            .iter()
            .rev()
            .find(|(k, _)| k == "ui.transfers.list")
            .unwrap()
            .1;
        assert_eq!(req["offset"], 25);
        assert_eq!(req["annual_index"], 0);
        assert_eq!(req["expected_scope"], a.expected_scope());
        respond(
            &mut a,
            json!({"annual":[{"provider":"Kraken"}],"events":[{}]}),
        );
        assert!(a.custody.economics.data.is_none());
        assert!(a.custody.economics.group.is_none());
    }
    #[test]
    fn new_graph_evidence_restarts_paging_even_when_book_inputs_are_unchanged() {
        let mut a = book();
        let mut data = json!({"input_version":1,"events":[{"kind":"wallet_path"}],"wallet_search":{"graph_revision":12}});
        assert!(poll(&mut a));
        respond(&mut a, data.clone());
        move_to(&mut a, 25, None);
        assert!(poll(&mut a));
        data["wallet_search"]["graph_revision"] = json!(13);
        respond(&mut a, data);
        assert_eq!(a.custody.economics.offset, 0);
        assert!(a.custody.economics.data.is_none());
    }
    #[test]
    fn late_prices_cannot_populate_a_hidden_or_refreshed_book() {
        for mode in [Privacy::Normal, Privacy::HideAll, Privacy::HideAmounts] {
            let mut a = book();
            assert!(poll(&mut a));
            a.prefs.privacy = mode;
            if mode == Privacy::Normal {
                a.book_generation += 1
            }
            respond(&mut a, json!({"events":[{"payment":"100"}]}));
            assert!(a.custody.economics.data.is_none());
            assert_eq!(poll(&mut a), mode == Privacy::Normal);
        }
    }
}
