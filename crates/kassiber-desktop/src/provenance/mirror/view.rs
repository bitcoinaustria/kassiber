//! Public-observer summary and responsive layout for the local report.
mod coverage;
mod findings;

use rune::{Color, Cx, El, col, el, row, text};
use serde_json::Value;

use super::{ask, group, headline, investigate, is_open, open_finding, personal, refresh, toggle};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::overview::grid::frame;
use crate::provenance::chain::model::Workspace;
use crate::provenance::chain::results::t_or;
use crate::theme::Tk;
use crate::txdetail::widgets as w;
use crate::ui::button::{self, Size, Variant, button};
use crate::ui::table::{self as tb, Tone};
use crate::ui::{ic, surface};

pub(super) const PAGE_SIZE: usize = 5;

fn readable(code: &str) -> String {
    code.replace('_', " ")
}

/// Grouped in the UI language.
fn num(n: u64) -> String {
    crate::format::count_in(n as usize, crate::i18n::lang())
}

fn bullets(tk: &Tk, items: Vec<String>) -> El {
    let small = tk.txs(400.0);
    col()
        .w_full()
        .gap(tk.r(0.25))
        .children(items.into_iter().map(|s| {
            row()
                .w_full()
                .items_start()
                .child(
                    row()
                        .w(tk.r(1.0))
                        .justify_end()
                        .pr(tk.r(0.375))
                        .child(text("•").font(small).color(tk.muted_fg))
                        .a11y_hidden(),
                )
                .child(
                    text(s)
                        .font(small)
                        .color(tk.muted_fg)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
        }))
}

/// The amber of a warning (the kit's warning ink).
fn warn_ink(tk: &Tk) -> Color {
    tb::tone(tk, Tone::Warning).1
}

/// The chevron at the end of a disclosure's summary.
fn chevron(tk: &Tk, open: bool) -> El {
    ic(
        if open {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        },
        tk.r(1.0),
        tk.muted_fg,
    )
    .a11y_hidden()
}

/// A disclosure's summary row (`pm-<k>-summary`): `content`, then the chevron.
fn disclosure(tk: &Tk, k: &str, open: bool, label: String, content: El, pad: [f32; 2]) -> El {
    let key = k.to_owned();
    row()
        .key(format!("pm-{k}-summary"))
        .w_full()
        .min_w(0.0)
        .px(pad[0])
        .py(pad[1])
        .gap(tk.r(0.75))
        .center_y()
        .role("button")
        .label(label)
        .expanded(open)
        .focusable(true)
        .hover(tk.muted.alpha(0.35))
        .focus_highlight(tk.muted.alpha(0.35))
        .on_press(move |a: &mut App| toggle(a, &key))
        .cursor(rune::Cursor::Pointer)
        .child(content.w(0.0).grow(1.0).min_w(0.0))
        .child(chevron(tk, open))
}

/// The glyph of a finding's category.
fn category_glyph(category: &str) -> &'static rune::Icon {
    match category {
        "linkage" => &I::LINK_2,
        "structure" => &I::WORKFLOW,
        "pattern" => &I::ACTIVITY,
        "attribution" => &I::TAG,
        _ => &I::EYE,
    }
}

/// `screenShellClassName` on the app's spacing scale (`Tk::page_pad`, `Tk::section_gap`).
fn shell(tk: &Tk) -> El {
    col()
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
}

/// The page header: whose view this is, what the read is doing, and the page's actions.
fn header(app: &App, tk: &Tk, payload: Option<&Value>) -> El {
    let s = &app.provenance.mirror;
    let mut left = row()
        .min_w(0.0)
        .gap(tk.r(0.375))
        .center_y()
        .flex_wrap()
        .child(
            row()
                .min_w(0.)
                .center_y()
                .gap(tk.r(0.375))
                .child(ic(&I::EYE, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(
                    text(t("privacyMirror:observer"))
                        .wrap()
                        .min_w(0.)
                        .font(tk.tsm(400.))
                        .color(tk.muted_fg),
                ),
        );
    if s.loading {
        left = left.child(progress(app, tk).ml(tk.r(0.5)));
    }
    let mut actions = row().min_w(0.0).gap(tk.r(0.5)).center_y();
    if let Some(p) = payload {
        let n_shown = items(p, "findings").len() as u64;
        let total = n(&p["summary"], "finding_count");
        if total > n_shown {
            left = left.child(
                text(tr(
                    "privacyMirror:coverage.shown",
                    &[("shown", &num(n_shown)), ("total", &num(total))],
                ))
                .key("pm-shown")
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .wrap()
                .min_w(0.),
            );
        }
        let open = is_open(app, "actions");
        let more = button::icon_button(
            tk,
            "pm-more",
            Variant::Ghost,
            tk.r(2.),
            &I::ELLIPSIS,
            tk.r(1.),
            t("chainAnalysis:tools"),
        );
        actions = actions.child(crate::ui::popup::trigger(
            more,
            crate::ui::popup::Kind::Menu,
            open,
            |a| toggle(a, "actions"),
        ));
    }
    actions = actions.child(refresh_button(tk, s.loading));
    row()
        .w_full()
        .min_h(tk.r(2.0))
        .gap(tk.r(0.75))
        .center_y()
        .child(left.w(0.).grow(1.))
        .child(actions)
}

/// What the read is doing: the local analysis runs for seconds, so the line says so and counts.
fn progress(app: &App, tk: &Tk) -> El {
    let s = &app.provenance.mirror;
    let secs = s
        .started
        .map(|at| (app.clock - at).max(0.0).floor() as u64)
        .unwrap_or(0);
    let label = t("chainAnalysis:running");
    let mut r = row()
        .key("pm-progress")
        .gap(tk.r(0.375))
        .center_y()
        .role("status")
        .label(label.clone())
        .child(w::spinner(tk, tk.r(0.875)).a11y_hidden())
        .child(text(label).font(tk.tsm(400.0)).color(tk.muted_fg));
    if secs >= 2 {
        r = r.child(
            text(format!("{secs} s"))
                .font(tk.txs(400.0).features("'tnum' 1"))
                .color(tk.muted_fg)
                .a11y_hidden(),
        );
    }
    r
}

/// A failed first read (or a report this build cannot show): the centred state the app's
/// empty pages use, with the daemon's message and the refresh the title asks for.
fn notice(app: &App, tk: &Tk, body: String) -> El {
    let win_h = if app.shell.window_h > 0.0 {
        app.shell.window_h
    } else {
        900.0
    };
    let free = (win_h - crate::shell::window_top_inset() - tk.r(10.0)).max(tk.r(14.0));
    let ink = warn_ink(tk);
    shell(tk).key("pm-page").child(header(app, tk, None)).child(
        col()
            .key("pm-unavailable")
            .w_full()
            .min_h(free)
            .center()
            .role("alert")
            .child(
                col()
                    .w_full()
                    .max_w(tk.r(32.0))
                    .items_center()
                    .gap(tk.r(0.5))
                    .child(
                        row()
                            .size(tk.r(3.0), tk.r(3.0))
                            .radius(tk.r(1.5))
                            .center()
                            .fill(ink.alpha(0.12))
                            .mb(tk.r(0.5))
                            .child(ic(&I::TRIANGLE_ALERT, tk.r(1.5), ink))
                            .a11y_hidden(),
                    )
                    .child(
                        text(t("privacyMirror:unavailable.title"))
                            .font(tk.tbase(600.0))
                            .color(tk.fg)
                            .align(rune::Align::Center)
                            .role("heading")
                            .level(2),
                    )
                    .child(
                        text(body)
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .align(rune::Align::Center),
                    ),
            ),
    )
}

fn n(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or_default()
}

fn items<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}

fn divided(tk: &Tk) -> El {
    col()
        .w_full()
        .border_sides([1., 0., 0., 0.], tk.border)
        .border_layout()
}

fn paragraph(tk: &Tk, body: String) -> El {
    text(body)
        .font(tk.tsm(400.))
        .color(tk.muted_fg)
        .wrap()
        .min_w(0.)
}

fn skeleton(app: &App, tk: &Tk) -> El {
    let line = |fraction| {
        row()
            .w_full()
            .child(
                el().w(0.)
                    .grow(fraction)
                    .h(tk.r(0.875))
                    .radius(tk.r(0.25))
                    .fill(tk.muted.alpha(0.7)),
            )
            .child(el().w(0.).grow(1. - fraction))
    };
    let block = || {
        surface(tk)
            .w_full()
            .padding(tk.card_pad())
            .gap(tk.r(0.875))
            .child(line(0.32))
            .child(line(0.72))
            .child(line(0.56))
    };
    shell(tk).key("pm-page").child(header(app, tk, None)).child(
        col()
            .key("pm-loading")
            .busy(true)
            .label(t("chainAnalysis:running"))
            .gap(tk.section_gap())
            .w_full()
            .child(block())
            .child(block()),
    )
}
pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let s = &app.provenance.mirror;
    let Some(p) = s.payload.as_ref() else {
        if s.loading || s.mounted_for.is_none() {
            return skeleton(app, tk);
        }
        return notice(
            app,
            tk,
            s.error
                .clone()
                .unwrap_or_else(|| t("privacyMirror:unavailable.body")),
        );
    };
    if p.get("payload_schema_version").and_then(Value::as_u64) != Some(2) {
        return notice(
            app,
            tk,
            s.error
                .clone()
                .unwrap_or_else(|| t("privacyMirror:unavailable.body")),
        );
    }
    if is_open(app, "actions") {
        actions(app, tk, layer, &p["investigation"]);
    }
    payload_view(app, cx, tk, p)
}

fn payload_view(app: &App, cx: &Cx<App>, tk: &Tk, p: &Value) -> El {
    let s = &app.provenance.mirror;
    let rows = items(p, "findings");
    let groups = group(rows);
    let summary = &p["summary"];
    let head = headline(summary, rows);
    let width = crate::provenance::content_width(app, cx, tk);
    let compact = width < tk.r(43.);
    let mut page = shell(tk).key("pm-page").child(header(app, tk, Some(p)));
    if let Some(e) = &s.error {
        let (bg, _, ring) = tb::tone(tk, Tone::Warning);
        page = page.child(
            row()
                .w_full()
                .padding(tk.r(0.75))
                .gap(tk.r(0.625))
                .items_start()
                .radius(tk.r(0.5))
                .border(1.0, ring)
                .border_layout()
                .fill(bg)
                .role("alert")
                .child(
                    ic(&I::TRIANGLE_ALERT, tk.r(1.0), warn_ink(tk))
                        .mt(tk.r(0.125))
                        .a11y_hidden(),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.125))
                        .child(
                            text(t("privacyMirror:refreshFailed"))
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .wrap(),
                        )
                        .child(
                            text(e.clone())
                                .font(tk.tsm(400.0))
                                .color(tk.muted_fg)
                                .wrap(),
                        ),
                ),
        );
    }
    let wide = cx
        .layout_size("pm-page")
        .is_some_and(|[w, _]| w - 2. * tk.page_pad() >= tk.r(54.));
    if let Some(panel) = super::origins::panel(app, tk, wide) {
        page = page.child(panel);
    }
    if let Some(e) = &s.action_error {
        page = page.child(
            text(e.clone())
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .role("alert"),
        );
    }

    // Use a real column when stacked. A wrapping flex row can split the two
    // cards’ intrinsic heights incorrectly when the coverage notes wrap.
    let mut overview = if compact { col() } else { row() }
        .w_full()
        .gap(tk.section_gap());
    for block in [
        findings::summary(app, tk, rows, head),
        coverage::summary(app, tk, p),
    ] {
        overview = overview.child(if compact {
            block.w_full()
        } else {
            col()
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .child(block.w_full().grow(1.))
        });
    }
    page = page.children(crate::provenance::trail::mirror(app, tk, p, width));
    page = page.child(overview);
    if is_open(app, "coverage") {
        page = page.child(coverage::details(app, tk, p, compact));
    }
    if rows.iter().any(personal) {
        page = page.child(findings::list(app, tk, rows, &groups, true, compact));
    }
    if rows.iter().any(|f| !personal(f)) {
        page = page.child(findings::list(app, tk, rows, &groups, false, compact));
    }
    page
}

fn actions(app: &App, tk: &Tk, layer: &mut Vec<El>, investigation: &Value) {
    use crate::ui::kit_menu::{self, Entry, Item};
    let close = |a: &mut App| {
        a.provenance.mirror.open.remove("actions");
    };
    let mut entries = Vec::new();
    for (workspace, icon, key) in [
        (Workspace::Graph, &I::NETWORK, "workbench"),
        (Workspace::Psbt, &I::FILE_SEARCH, "checkSpend"),
        (Workspace::Datasets, &I::TAGS, "datasets"),
    ] {
        let inv = investigation.clone();
        entries.push(Entry::Item(
            Item::new(t(&format!("privacyMirror:{key}")))
                .icon(icon)
                .on_select(move |a| {
                    close(a);
                    investigate(a, &inv, workspace, "findings");
                }),
        ));
    }
    if app.prefs.ai_features {
        entries.push(Entry::Sep);
        entries.push(Entry::Item(
            Item::new(t("privacyMirror:ask"))
                .icon(&I::SPARKLES)
                .disabled(app.provenance.mirror.asking || app.assistant.streaming)
                .on_select(move |a| {
                    close(a);
                    ask(a, None);
                }),
        ));
    }
    kit_menu::mount(
        tk,
        layer,
        "pm-actions",
        "pm-more",
        rune_kit::Placement::BottomEnd,
        4.,
        tk.r(13.),
        entries,
        std::rc::Rc::new(close),
    );
}

/// `Button variant="ghost" size="icon-sm"` with `RefreshCw` (the loading glyph while fetching). Built
/// on the shared surface because the shared icon button has no busy state that swaps its glyph.
fn refresh_button(tk: &Tk, refreshing: bool) -> El {
    let label = t("privacyMirror:refresh");
    let glyph = if refreshing {
        crate::ui::loading(tk.r(1.0), tk.muted_fg)
    } else {
        ic(&I::REFRESH_CW, tk.r(1.0), tk.muted_fg)
    };
    let b = button::sized_surface(
        tk,
        row().key("pm-refresh").size(tk.r(2.0), tk.r(2.0)).center(),
        Variant::Ghost,
        tk.r(2.0),
    )
    .role("button")
    .label(label.clone())
    .help(label)
    .child(glyph);
    if refreshing {
        b.disabled(true).busy(true).opacity(0.5)
    } else {
        b.focusable(true).on_press(refresh)
    }
}

/// A script investigation has no unique transaction. Preserve the output index for
/// outpoints and omit all identifiers (including from accessible names) in privacy mode.
fn subject_label(inv: &Value, i: usize, hidden: bool) -> String {
    let subject = inv["query"]["subject"].as_str().unwrap_or_default();
    let (kind, id) = if let Some(script) = subject.strip_prefix("script:") {
        ("script", script)
    } else if let Some((_, out)) = subject.rsplit_once("out:") {
        ("output", out)
    } else if let Some((_, tx)) = subject.rsplit_once("tx:") {
        ("transaction", tx)
    } else {
        ("finding", "")
    };
    let display = if hidden || id.is_empty() {
        format!("#{}", i + 1)
    } else {
        crate::provenance::chain::model::short_id(id, 16)
    };
    format!("{} {display}", t(&format!("privacyMirror:subject.{kind}")))
}
