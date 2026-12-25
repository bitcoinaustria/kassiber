//! One read-only activity list. Existing review workspaces own all decisions.
mod detail;
mod missing;
pub mod payments;
mod route;
mod scenes;
mod track;
use crate::{
    app::{App, Reply, Ticket},
    format,
    i18n::{t, tr},
    icons as I,
    logos::{AssetMark, AssetMarks, role},
    provenance::sof::model::{arr, s},
    reports::ledger::common as c,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
        ic, pairing, pixels,
        reveal::{Reveal, fade},
        surface,
    },
};
use rune::{Cx, El, Tx, col, row, text};
pub(super) use scenes::{
    sample, sample_annual_sale, sample_ark, sample_comparison, sample_fees, sample_missing,
    sample_move, sample_open, sample_payments, sample_route,
};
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
    page_version: Option<[Value; 4]>,
    show_all: bool,
    show_comparison: bool,
    show_details: bool,
    /// The light that runs once along a match when it opens: its start and current frame.
    pulse: Option<(f64, u8)>,
}
/// The frame of the open match's pulse.
fn pulse(a: &App) -> Option<u8> {
    a.custody.economics.pulse.map(|(_, frame)| frame)
}
fn expand(a: &mut App, row: Option<usize>) {
    let motion = !a.shell.marks.reduced_motion();
    let p = &mut a.custody.economics;
    p.expanded = row;
    p.show_details = false;
    p.pulse = row.filter(|_| motion).map(|_| (a.clock, 0));
}
/// Advances the pulse. True when the open match has to be drawn again.
pub(super) fn animate(a: &mut App, tx: &mut Tx) -> bool {
    let Some((start, shown)) = a.custody.economics.pulse else {
        return false;
    };
    let frame = pixels::frame_at(a.clock - start)
        .filter(|_| eligible(a) && !a.shell.marks.reduced_motion());
    a.custody.economics.pulse = frame.map(|frame| (start, frame));
    if let Some(frame) = frame {
        let next = start + f64::from(frame + 1) * pixels::STEP;
        tx.wake_after(std::time::Duration::from_secs_f64((next - a.clock).max(0.)));
    }
    frame != Some(shown)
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
    // The first annual page is also a continuation of the summary.
    p.page_version = p.data.as_ref().map(page_version);
    p.selected_group = group.and_then(|i| p.data.as_ref()?.get("annual")?.get(i).cloned());
    p.offset = offset;
    p.expanded = None;
    p.show_details = false;
    p.group = group;
    p.data = None;
    p.failed = false;
}
fn page_version(data: &Value) -> [Value; 4] {
    // Keep checking the original markers when connected to an older daemon.
    [
        data["input_version"].clone(),
        data["wallet_search"]["graph_revision"].clone(),
        data["journal_current"].clone(),
        data["snapshot"].clone(),
    ]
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
    let mut args = json!({"economics":true,"group_routes":true,"limit":PAGE,"offset":p.offset,"expected_scope":scope});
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
    if p.group.is_some()
        && r.error.is_some()
        && r.error_detail["details"]["unknown_annual_group"] == true
    {
        // The group disappeared between the summary and the drilldown.
        *p = State::default();
        return;
    }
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
    t(&format!("review:economics.comparison.{key}"))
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
/// The network to show for a leg: an Ark wallet's own, else the chain it settles on.
fn network(v: &Value) -> &str {
    match s(v, "layer") {
        "ark" => "ark",
        _ => s(v, "rail"),
    }
}
fn asset_mark(v: &Value) -> AssetMark {
    if v["basis"].is_string() {
        AssetMark::Fiat
    } else {
        AssetMark::crypto(s(v, "asset"), network(v))
    }
}
fn leg_value(event: &Value, key: &str, sats: bool) -> (String, Option<String>) {
    let v = &event[key];
    let asset = s(v, "asset");
    let same = event["in"]["asset"] == event["out"]["asset"]
        && network(&event["in"]) != network(&event["out"]);
    let note = match s(v, "basis") {
        "reported" => Some(l("reported")),
        "consideration" => Some(l("consideration")),
        "missing" if !event["market_value"].is_string() => Some(l("noAmount")),
        _ if same && matches!(network(v), "bitcoin" | "lightning" | "liquid" | "ark") => {
            Some(l(network(v)))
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
fn inferred_connection(event: &Value, grouped: bool) -> bool {
    grouped || event["kind"] == "wallet_path" || track::unknown_cash(event)
}

fn flow(
    tk: &Tk,
    marks: AssetMarks<'_>,
    event: &Value,
    group: Option<&Value>,
    available: f32,
) -> El {
    let horizontal = available >= tk.r(22.);
    let inferred = inferred_connection(event, group.is_some());
    let leg = |key: &str| {
        let endpoint = |e: &Value| {
            let (value, note) = leg_value(e, key, group.is_some());
            pairing::Size::List.leg(
                tk,
                marks.icon(tk, asset_mark(&e[key]), role::RAIL),
                None,
                value,
                false,
                note.map(|n| hint(tk, n)),
            )
        };
        match group {
            Some(path) => col()
                .min_w(0.)
                .shrink()
                .gap(tk.r(0.375))
                .children(route::endpoints(path, key).map(endpoint)),
            None => endpoint(event),
        }
    };
    let fees = if group.is_some() {
        Vec::new()
    } else {
        track::fees(event)
    };

    // A route can start or end in several places. Its first one names the colour.
    let end = |key: &str| {
        let event = group
            .and_then(|path| route::endpoints(path, key).next())
            .unwrap_or(event);
        asset_mark(&event[key])
    };
    let ends = [end("out"), end("in")];
    let charges = col()
        .min_w(0.)
        .shrink()
        .children(fees.iter().map(|f| f.view(tk)));
    if !horizontal {
        return col()
            .w_full()
            .gap(tk.r(0.375))
            .child(leg("out"))
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(track::down(tk, ends, inferred, None))
                    .child(charges),
            )
            .child(leg("in"));
    }
    // Reserve the same fee lane across the page, including rows without charges.
    // Keep at least 8.25 rem for the incoming amount after the arrow and gaps.
    let minimum = tk.r(14.).min(available - tk.r(10.55));
    let slot = minimum.max((available - tk.r(2.3)) / 2.);
    let preview = group.and_then(|path| route::preview(tk, marks, path, slot));
    // What the outgoing amount and the charges leave of the slot.
    let sent = match group {
        Some(path) => route::endpoints(path, "out").collect(),
        None => vec![event],
    }
    .into_iter()
    .map(|e| {
        let (value, note) = leg_value(e, "out", group.is_some());
        ui::table::text_width(&value, c::tnum(tk.tsm(500.)))
            .max(note.map_or(0., |s| ui::table::text_width(&s, tk.txs(400.))))
    })
    .fold(0., f32::max);
    let charged = fees
        .iter()
        .map(|f| ui::table::text_width(&f.text, c::tnum(tk.txs(500.))) + tk.r(0.5))
        .fold(0., f32::max);
    let length = slot - tk.r(role::RAIL.1 + 1.25) - sent - charged;
    let strip = track::strip(tk, ends, inferred, length, tk.r(0.1875), None);
    let connector = row()
        .w(0.)
        .grow(1.)
        .center()
        .clip_x()
        .a11y_hidden()
        // A few loose pixels say less than the arrow alone.
        .children((strip.columns >= 7).then(|| strip.view(tk)));
    let connector = if let Some(preview) = preview {
        row()
            .w(0.)
            .grow(1.)
            .center_y()
            .h(tk.r(1.5))
            .child(connector.group_opacity(0.8, 0.35))
            .child(preview)
    } else {
        connector.group_opacity(0.8, 1.)
    };
    let from = row()
        .center_y()
        .gap(tk.r(0.5))
        .child(leg("out").min_w(0.).shrink())
        .child(connector)
        .children((!fees.is_empty()).then_some(charges));
    pairing::Size::List.slots_with_minimum(tk, from, leg("in"), minimum)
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
    } else {
        (String::new(), tk.muted_fg)
    };
    let font = if pct.is_empty() {
        tk.txs(500.)
    } else {
        tk.tsm(500.)
    };
    text(label).font(c::tnum(font)).color(color).wrap()
}
fn entry(tk: &Tk, marks: AssetMarks<'_>, v: &Value, i: usize, p: &State, width: f32) -> El {
    let wide = width >= tk.r(43.);
    let open = p.expanded == Some(i);
    let path = p.data.as_ref().and_then(|d| route::lookup(v, d));
    let grouped = path.filter(|path| path["grouped"] == true);
    let first = grouped.and_then(|g| arr(g, "steps").first()).unwrap_or(v);
    let last = if v["kind"] == "wallet_path" {
        s(v, "received_at")
    } else {
        s(v, "occurred_at")
    };
    let mut stamp = date(s(first, "occurred_at"));
    if let (Some(a), Some(b)) = (
        format::Day::parse(s(first, "occurred_at")),
        format::Day::parse(last),
    ) && a.iso() != b.iso()
    {
        stamp = format!("{} – {}", a.numeric_ui(), b.numeric_ui());
    }
    if let Some(path) = path.filter(|_| grouped.is_none()) {
        stamp.push_str(" · ");
        stamp.push_str(&route::count(path, open.then_some(v)));
    }
    let label = if grouped.is_some() {
        l("route")
    } else {
        title(v)
    };
    let icon = if let Some(group) = grouped {
        Some(
            ic(
                if group["branched"] == true {
                    &I::GIT_BRANCH
                } else {
                    &I::LINK_2
                },
                tk.r(1.25),
                tk.muted_fg,
            )
            .a11y_hidden(),
        )
    } else {
        marks.provider(tk, s(v, "provider"), 1.25)
    };
    let meta = row().center_y().gap(tk.r(0.5)).children(icon).child(
        if open && width >= tk.r(35.) {
            row().center_y().flex_wrap().gap(tk.r(0.5))
        } else {
            col().gap(tk.r(0.125))
        }
        .min_w(0.)
        .shrink()
        .child(strong(tk, label).font(tk.tsm(if open { 600. } else { 500. })))
        .child(hint(tk, stamp)),
    );
    let mut end = row().center_y().gap(tk.r(0.625)).justify_end();
    if let Some(path) = grouped {
        let rate = open.then(|| route::rate_label(tk, path)).flatten();
        end = end
            .min_w(0.)
            .shrink()
            .child(rate.unwrap_or_else(|| hint(tk, route::count(path, None))));
    } else if !open
        || v["kind"] == "wallet_path"
        || v["estimated"] == true
        || v["partial"] == true
        || (v["effective_premium_pct"].is_string() && !v["effective_delta"].is_string())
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
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(meta.w(0.).grow(1.))
            .child(end.max_w(width * 0.56))
    } else {
        let (left, right) = if width >= tk.r(52.) {
            (11.5, 10.)
        } else {
            (9., 7.5)
        };
        let available = width - tk.r(1.3) - if wide { tk.r(left + right + 2.) } else { 0. };
        pairing::line(
            tk,
            if wide { meta.w(tk.r(left)) } else { meta },
            flow(tk, marks, v, grouped, available),
            if wide { end.w(tk.r(right)) } else { end },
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
                .fill(tk.fg.alpha(0.055))
                .a11y_hidden(),
        )
    }
    let btn = row()
        .w_full()
        .key(format!("economics-{i}"))
        .reveal_group()
        .px(tk.r(0.625))
        .py(tk.r(0.625))
        .child(body)
        .role("button")
        .focusable(true)
        .expanded(open)
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .on_press(move |a: &mut App| {
            expand(a, (!open).then_some(i));
        });
    let btn = if inferred_connection(v, grouped.is_some()) {
        btn.help(l("inferred"))
    } else {
        btn
    };
    if open {
        let content = if v["kind"] == "wallet_path" {
            missing::view(
                tk,
                v,
                width,
                marks.app.prefs.developer_tools,
                pulse(marks.app),
            )
        } else {
            detail::view(tk, marks, v, p.data.as_ref().unwrap(), width)
        };
        outer = outer
            .fill(tk.card)
            .radius(tk.r(0.625))
            .child(btn)
            .child(content.key(format!("economics-detail-{i}")));
    } else {
        outer = outer.child(btn)
    }
    outer
}
fn can_compare(p: &State, data: &Value) -> bool {
    p.group.is_some() || arr(data, "annual").iter().any(|g| magnitude(g).is_some())
}

fn actions(app: &App, tk: &Tk) -> Option<El> {
    if app.route.0 != super::route::HOME
        || app.locked
        || app.switching()
        || crate::txdetail::view::page_hidden(app)
    {
        return None;
    }
    let actions = row().center_y().gap(tk.r(0.125)).justify_end();
    let transfers = |key| {
        ui::icon_button(
            tk,
            key,
            &I::ARROW_LEFT_RIGHT,
            &t("review:transfersPage.title"),
        )
    };
    if app.prefs.hide_sensitive() {
        return Some(
            actions.child(transfers("economics-private-tools").on_press(super::open_tools)),
        );
    }
    let p = &app.custody.economics;
    let chart =
        (current(app) && p.data.as_ref().is_some_and(|data| can_compare(p, data))).then(|| {
            ui::icon_button(
                tk,
                "economic-chart",
                if p.show_comparison {
                    &I::X
                } else {
                    &I::CHART_COLUMN
                },
                &l("compare"),
            )
            .expanded(p.show_comparison)
            .on_press(|a: &mut App| a.custody.economics.show_comparison ^= true)
        });
    Some(
        actions
            .children(chart)
            .child(
                ui::icon_button(
                    tk,
                    "economics-payments",
                    &I::LANDMARK,
                    &t("review:payments.title"),
                )
                .on_press(|a: &mut App| a.navigate(super::route::PAYMENTS)),
            )
            .child(transfers("economics-tools").on_press(super::open_transfers)),
    )
}

fn pagination(tk: &Tk, p: &State, data: &Value, total: usize) -> Option<El> {
    if total <= PAGE && p.offset == 0 {
        return None;
    }
    let n = arr(data, "events").len();
    let count = (n > 0).then(|| {
        format!(
            "{}–{} / {}",
            format::count(p.offset + 1),
            format::count(p.offset + n),
            format::count(total)
        )
    });
    let on = [p.offset >= PAGE, data["next_offset"].is_u64()];
    Some(pager(tk, "economics-more", count, on, |a, next| {
        let p = &a.custody.economics;
        let following = || p.data.as_ref()?["next_offset"].as_u64();
        let offset = if next {
            following().map(|n| n as usize)
        } else {
            p.offset.checked_sub(PAGE)
        };
        if let Some(offset) = offset {
            move_to(a, offset, p.group)
        }
    }))
}

/// Where a long list stands, with a step back and one forward.
fn pager(tk: &Tk, key: &str, count: Option<String>, on: [bool; 2], go: fn(&mut App, bool)) -> El {
    let steps = [false, true].map(|next| {
        let on = on[usize::from(next)];
        icon_button(
            tk,
            format!("{key}-{next}"),
            Variant::Ghost,
            tk.r(1.75),
            if next {
                &I::CHEVRON_RIGHT
            } else {
                &I::CHEVRON_LEFT
            },
            tk.r(1.),
            pay(if next { "nextPage" } else { "prevPage" }),
        )
        .disabled(!on)
        .focusable(on)
        .opacity(if on { 1. } else { 0.4 })
        .on_press(move |a: &mut App| {
            if on {
                go(a, next)
            }
        })
    });
    row()
        .center_y()
        .gap(tk.r(0.25))
        .children(count.map(|count| hint(tk, count)))
        .children(steps)
}

pub(super) fn view(app: &App, cx: &mut Cx<App>, tk: &Tk) -> El {
    let mut page = c::shell(tk).key("economics");
    let page_with_actions = |page: El| page.children(actions(app, tk).map(|a| a.w_full()));
    let h = c::free_h(app, tk);
    if !eligible(app) {
        return page_with_actions(page).child(c::centered(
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
    let p = &app.custody.economics;
    if current(app) && p.failed {
        return page_with_actions(page).child(c::centered(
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
        return page_with_actions(page).child(
            col()
                .w_full()
                .min_h(h)
                .center()
                .gap(tk.r(0.625))
                .child(ui::loading(tk.r(1.5), tk.muted_fg))
                .child(hint(tk, t("sourceFunds:case.loading"))),
        );
    };
    let width = (cx
        .layout_size("app-main")
        .map_or(app.shell.window_w, |[w, _]| w)
        - 2. * tk.page_pad())
    .max(0.);
    let groups = arr(data, "annual");
    let events = arr(data, "events");

    let total = data["total"].as_u64().unwrap_or(0) as usize;
    if let Some(n) = data["skipped"].as_u64().filter(|n| *n > 0) {
        page = page.child(hint(
            tk,
            tr("review:economics.skipped", &[("n", &n.to_string())]),
        ))
    }
    let limited = data["wallet_search"]["limited"] == true && p.group.is_none();
    if limited && total > 0 {
        page = page.child(hint(tk, l("pathLimited")));
    }
    if total == 0 && p.group.is_none() {
        return page_with_actions(page).child(c::centered(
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
    let marks = AssetMarks {
        app,
        scale: cx.env().scale,
    };
    let mut rows = col().w_full();
    for (i, event) in events.iter().enumerate() {
        rows = rows.child(entry(tk, marks, event, i, p, width))
    }
    let clear = p.group.and_then(|i| groups.get(i)).map(|group| {
        row().child(
            button(
                tk,
                "economic-clear",
                Variant::Outline,
                Size::Xs,
                Some(&I::X),
                &format!(
                    "{} · {} · {}/{}",
                    title(group),
                    s(group, "year"),
                    s(group, "asset"),
                    s(group, "currency")
                ),
                true,
            )
            .help(pay("clearGroup"))
            .on_press(|a: &mut App| move_to(a, 0, None)),
        )
    });
    let pages = pagination(tk, p, data, total);
    let head = line(tk).children(clear).child(
        row()
            .grow(1.)
            .center_y()
            .justify_end()
            .flex_wrap()
            .gap(tk.r(0.5))
            .children(pages)
            .children(actions(app, tk)),
    );
    page.child(
        col()
            .key("economics-history")
            .w_full()
            .gap(tk.r(0.25))
            .child(head)
            .children(
                (can_compare(p, data) && p.show_comparison)
                    .then(|| chart(tk, marks, p, groups, width >= tk.r(40.))),
            )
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

fn chart(tk: &Tk, marks: AssetMarks<'_>, p: &State, groups: &[Value], wide: bool) -> El {
    let mut panel = surface(tk)
        .key("economics-comparison")
        .w_full()
        .px(tk.r(0.875))
        .py(tk.r(0.625))
        .gap(tk.r(0.25));
    let header = line(tk).child(hint(tk, pay("annual"))).child(
        row()
            .gap(tk.r(0.875))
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
    panel = panel.child(header.key("economics-comparison-header"));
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
            "review:economics.comparison.priced",
            &[
                ("priced", &g["priced_count"].to_string()),
                ("all", &g["count"].to_string()),
            ],
        );
        let name = format!("{} · {}", title(g), s(g, "year"));
        let details = format!("{}/{} · {all}", s(g, "asset"), s(g, "currency"));
        let info = row()
            .center_y()
            .gap(tk.r(0.5))
            .children(marks.provider(tk, s(g, "provider"), 1.25))
            .child(
                col()
                    .shrink()
                    .min_w(0.)
                    .gap(tk.r(0.125))
                    .child(strong(tk, name.clone()))
                    .child(hint(tk, details.clone())),
            );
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
                .py(tk.r(0.375))
                .radius(tk.r(0.375))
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
    fn an_opened_match_lights_up_once_and_not_with_reduced_motion() {
        let size = (720., 720.);
        let spec = rune::AppSpec::new("matches", size, book, |_, _| col());
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, tx| {
            expand(a, Some(0));
            assert_eq!(pulse(a), Some(0));
            a.clock += 0.25;
            assert!(animate(a, tx));
            assert!(pulse(a).is_some_and(|frame| frame > 0));
            a.clock += 0.25;
            assert!(animate(a, tx));
            assert_eq!(pulse(a), None);
            assert!(!animate(a, tx));
            expand(a, None);
            assert_eq!(pulse(a), None);
            a.shell.marks.set_reduced_for_test(true);
            expand(a, Some(0));
            assert_eq!(pulse(a), None);
        });
    }

    #[test]
    fn an_ark_wallet_shows_its_own_network_on_a_transfer_to_the_chain() {
        let event = json!({"kind":"transfer",
            "out":{"asset":"BTC","amount":"0.01","rail":"bitcoin","layer":"ark"},
            "in":{"asset":"BTC","amount":"0.01","rail":"bitcoin"}});
        assert_eq!(leg_value(&event, "out", false).1, Some(l("ark")));
        assert_eq!(leg_value(&event, "in", false).1, Some(l("bitcoin")));
        assert!(matches!(
            asset_mark(&event["out"]),
            AssetMark::Rail(crate::logos::RailLogo::Ark)
        ));
    }

    #[test]
    fn narrow_connectors_distinguish_possible_links_with_and_without_charges() {
        for fees in [
            json!([]),
            json!([{"asset":"BTC","kind":"observed","msat":"5000"}]),
        ] {
            for (kind, missing, grouped, dashed) in [
                ("transfer", false, false, false),
                ("wallet_path", false, false, true),
                ("buy", true, false, true),
                ("swap", false, true, true),
            ] {
                let a = book();
                let event = json!({"kind":kind,"fees":fees,"out":{"asset":"EUR","amount":"2",
                    "basis":if missing {"missing"} else {"payment"}},"in":{"asset":"BTC","msat":"7000"}});
                let path = json!({"steps":[event]});
                let items = crate::ui::oneline::probe::elements(240., move || {
                    flow(
                        &Tk::new(true, 1.),
                        AssetMarks { app: &a, scale: 1. },
                        &event,
                        grouped.then_some(&path),
                        240.,
                    )
                });
                assert_eq!(
                    items
                        .iter()
                        .any(|e| e.help.as_deref() == Some(l("inferred").as_str())),
                    dashed,
                    "{kind}"
                );
            }
        }
    }

    #[test]
    fn annual_sale_reuses_the_purchase_amount_but_keeps_both_observations_accessible() {
        for width in [260., 860.] {
            let mut a = book();
            sample_annual_sale(&mut a);
            let items = crate::ui::oneline::probe::elements(width, move || {
                let data = a.custody.economics.data.as_ref().unwrap();
                route::view(
                    &Tk::new(true, 1.),
                    AssetMarks { app: &a, scale: 1. },
                    &data["events"][0],
                    data,
                    width,
                )
            });
            let amount = crate::custody::model::msat_sats(2000000000);
            assert_eq!(
                items
                    .iter()
                    .filter(|e| e.text.as_ref() == Some(&amount))
                    .count(),
                1
            );
            for key in ["path-point-1", "route-send-1"] {
                assert!(
                    items
                        .iter()
                        .any(|e| e.key.as_deref() == Some(key) && e.help.is_some()),
                    "{key}"
                );
            }
        }
    }

    #[test]
    fn grouped_row_hides_the_middle_and_keeps_each_transaction_accessible() {
        for (expanded, details) in [(false, false), (true, false), (true, true)] {
            let mut a = book();
            sample_route(&mut a, false, expanded);
            a.custody.economics.show_details = details;
            let items = crate::ui::oneline::probe::elements(720., move || {
                let state = &a.custody.economics;
                let event = &state.data.as_ref().unwrap()["events"][3];
                entry(
                    &Tk::new(true, 1.),
                    AssetMarks { app: &a, scale: 1. },
                    event,
                    3,
                    state,
                    720.,
                )
            });
            let has = |label: &str| items.iter().any(|e| e.text.as_deref() == Some(label));
            assert!(has(&amount("920", "EUR")));
            assert!(has(&crate::custody::model::msat_sats(900_000_000)));
            assert_eq!(has(&amount("1000", "USDT")), expanded);
            assert_eq!(
                has(&format!("{} {}", l("fee"), amount("2", "EUR"))),
                expanded
            );
            for id in ["0-in", "1-out", "1-in", "2-out", "2-in"] {
                let key = format!("economics-step-{id}");
                assert_eq!(
                    items.iter().any(|e| e.key.as_deref() == Some(key.as_str())),
                    details
                );
            }
        }
    }

    #[test]
    fn actions_follow_visibility_and_hide_comparisons_in_private_mode() {
        for mode in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
            let mut a = book();
            a.custody.economics.scope = a.expected_scope();
            a.custody.economics.generation = a.book_generation;
            a.custody.economics.data = Some(json!({"annual":[{"average_premium_percent":"1.0"}]}));
            a.prefs.privacy = mode;
            let items = crate::ui::oneline::probe::elements(720., move || {
                actions(&a, &Tk::new(true, 1.)).unwrap()
            });
            let has = |key| items.iter().any(|e| e.key.as_deref() == Some(key));
            assert_eq!(has("economic-chart"), mode == Privacy::Normal);
            assert_eq!(has("economics-payments"), mode == Privacy::Normal);
            assert_eq!(has("economics-private-tools"), mode != Privacy::Normal);
        }
        let mut a = book();
        a.route = Route(crate::custody::route::TOOLS.into());
        assert!(actions(&a, &Tk::new(true, 1.)).is_none());
    }

    #[test]
    fn toolbar_leaves_the_title_to_the_shell_and_only_counts_when_paging() {
        for paged in [false, true] {
            let items = crate::ui::oneline::probe::elements(720., move || {
                let state = State {
                    offset: if paged { PAGE } else { 0 },
                    ..State::default()
                };
                col().children(pagination(
                    &Tk::new(true, 1.),
                    &state,
                    &json!({"events":[{},{}]}),
                    state.offset + 2,
                ))
            });
            assert!(!items.iter().any(|e| e.role == "heading"));
            assert!(
                !items
                    .iter()
                    .any(|e| e.key.as_deref() == Some("economic-chart"))
            );
            assert_eq!(
                items
                    .iter()
                    .any(|e| e.text.as_deref() == Some("26–27 / 27")),
                paged
            );
            assert_eq!(
                items
                    .iter()
                    .any(|e| e.key.as_deref() == Some("economics-more-false")),
                paged
            );
        }
    }

    #[test]
    fn drilldown_keeps_the_selected_group_and_discards_reordered_replies() {
        let mut a = book();
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
        let data = json!({"annual":[{"provider":"Peach","count":42}],"events":[{"kind":"buy"}]});
        respond(&mut a, data.clone());
        assert_eq!(a.custody.economics.data, Some(data.clone()));
        a.custody.economics.show_details = true;
        move_to(&mut a, 0, Some(0));
        assert!(!a.custody.economics.show_details);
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
        assert_eq!(req["group_routes"], true);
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
    fn only_a_vanished_annual_group_restarts_after_a_failed_drilldown() {
        for missing in [true, false] {
            let mut a = book();
            assert!(poll(&mut a));
            respond(&mut a, json!({"annual":[{"count":1}],"events":[]}));
            move_to(&mut a, 0, Some(0));
            assert!(poll(&mut a));
            let id = a
                .pending
                .iter()
                .find(|(_, (_, k, _))| k == "ui.transfers.list")
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            crate::app::tests::answer_error(
                &mut a,
                &id,
                json!({
                    "code":"validation","message":"Unavailable","details":{"unknown_annual_group":missing}
                }),
            );
            a.pump();
            assert_eq!(poll(&mut a), missing);
            if missing {
                let args = &a.sent.last().unwrap().1;
                assert_eq!(args["offset"], 0);
                assert!(args.get("annual_index").is_none());
            } else {
                assert!(a.custody.economics.failed);
            }
        }
    }

    #[test]
    fn publication_restarts_list_and_annual_navigation_before_showing_mixed_rows() {
        for (offset, group) in [(25, None), (0, Some(0)), (25, Some(0))] {
            for was_current in [false, true] {
                let mut a = book();
                let mut data = json!({"input_version":1,"wallet_search":{"graph_revision":12},
                    "journal_current":was_current,"snapshot":"original","annual":[{"count":50}],
                    "events":[{"kind":"sell"}]});
                assert!(poll(&mut a));
                respond(&mut a, data.clone());
                move_to(&mut a, offset, group);
                assert!(poll(&mut a));
                data["snapshot"] = json!("republished");
                data["journal_current"] = json!(true);
                respond(&mut a, data.clone());
                let state = &a.custody.economics;
                assert!(state.data.is_none() && state.group.is_none());
                assert_eq!(state.offset, 0);
                assert!(poll(&mut a));
                let req = &a.sent.last().unwrap().1;
                assert_eq!(req["offset"], 0);
                assert!(req.get("annual_index").is_none());
                respond(&mut a, data.clone());
                assert_eq!(a.custody.economics.data, Some(data));
            }
        }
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
    fn leaving_matches_discards_the_preview_and_its_ticket_even_on_return() {
        use crate::custody::{open_suggestions, route};
        let mut a = book();
        a.onboarding.identity = Some(Default::default());
        crate::shell::on_leave(&mut a);
        assert!(poll(&mut a));
        respond(&mut a, json!({"events":[{"payment":"100"}]}));
        assert!(a.custody.economics.data.is_some());
        a.custody.economics.expanded = Some(0);
        open_suggestions(&mut a);
        assert_eq!(a.route.0, route::TOOLS);
        assert!(a.custody.economics.data.is_none());
        assert!(a.custody.economics.expanded.is_none());
        a.go_back();
        assert_eq!(a.route.0, route::HOME);
        assert!(a.custody.page.tab.is_none());
        assert!(poll(&mut a));
        let kind = "ui.transfers.list";
        let old = a
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        a.go_forward();
        assert_eq!(a.route.0, route::TOOLS);
        assert!(a.custody.economics.pending.is_none());
        a.go_back();
        assert!(poll(&mut a));
        drop_answers(&mut a);
        answer(&mut a, &old, kind, json!({"events":[{"payment":"stale"}]}));
        a.pump();
        assert!(a.custody.economics.data.is_none());
        assert!(a.custody.economics.pending.is_some());
        assert!(a.read(kind).is_none());
        let current = json!({"events":[{"payment":"200"}]});
        respond(&mut a, current.clone());
        assert_eq!(a.custody.economics.data, Some(current));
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
