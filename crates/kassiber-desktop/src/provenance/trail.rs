//! Two presentations of the same public observation. The report chooses the
//! evidence; the workbench can focus a subrange without changing the query.
use super::chain::{
    self,
    kit::ca,
    model::{AResult, Query, Sel, short_id},
};
use crate::{
    app::App,
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
    },
};
use rune::{Color, El, LineCap, Shape, canvas, col, el, row, text};
use serde::Deserialize;
use serde_json::Value;

#[derive(Default)]
pub(super) struct State {
    index: usize,
    lens: usize,
    chosen: Option<usize>,
    range: Range,
    branches: bool,
    pub path: Option<Path>,
    pub active: bool,
}

#[derive(Default, Clone, Copy)]
enum Range {
    #[default]
    Whole,
    PickStart,
    PickEnd(usize),
    Selected([usize; 2]),
}

#[derive(Deserialize)]
struct Step {
    tx: String,
    out: String,
    amount_msat: Option<String>,
    others: Vec<String>,
    other_count: usize,
}
#[derive(Deserialize)]
pub(super) struct Path {
    steps: Vec<Step>,
    second: Option<Step>,
    end: String,
    spends_own: bool,
    known_inputs: usize,
}

impl Path {
    fn parse(value: &Value) -> Option<Self> {
        let p: Self = serde_json::from_value(value.clone()).ok()?;
        ((1..=3).contains(&p.steps.len())
            && !p.end.is_empty()
            && p.steps
                .iter()
                .chain(&p.second)
                .all(|s| !s.tx.is_empty() && !s.out.is_empty()))
        .then_some(p)
    }
    fn end(&self) -> usize {
        self.steps.len()
    }
    fn last(&self) -> usize {
        self.end() + usize::from(self.second.is_some())
    }
    fn step(&self, i: usize) -> Option<&Step> {
        if i == self.end() + 1 {
            self.second.as_ref()
        } else {
            self.steps.get(i)
        }
    }
    fn id(&self, i: usize) -> &str {
        self.step(i).map_or(&self.end, |s| &s.tx)
    }
    fn name(&self, i: usize) -> String {
        if i == 0 {
            label("start")
        } else if i > self.end() {
            label("other")
        } else if i == self.end() {
            label(if self.second.is_some() {
                "joint"
            } else {
                "end"
            })
        } else {
            format!("{} {i}", label("hop"))
        }
    }
    pub(super) fn selected_id(&self, state: &State) -> String {
        let i = state.chosen.unwrap_or(self.end());
        self.step(i).map_or(&self.end, |s| &s.out).clone()
    }
    fn context(&self) -> String {
        let known = self.known_inputs.to_string();
        let k = if self.spends_own { "spent" } else { "received" };
        tr(&format!("privacyMirror:trail.{k}"), &[("n", &known)])
    }
    fn focus(&self, state: &State) -> [usize; 2] {
        match state.range {
            Range::Selected(points) => points,
            _ => [0, self.last()],
        }
    }
    fn valid(&self, r: &AResult) -> bool {
        // Never reconstruct a missing leg from a similar amount or tx label.
        let edge = |a: &str, b: &str, kind: &str| {
            r.edges.iter().any(|e| {
                e.source == a
                    && e.target == b
                    && e.kind == kind
                    && e.status.as_deref() == Some("observed")
                    && e.evidence_level == "observed"
            })
        };
        let safe = |id: &str| {
            r.node(id)
                .is_some_and(|n| n.status.as_deref() == Some("observed"))
        };
        safe(&self.end)
            && (0..=self.last()).all(|i| {
                let Some(s) = self.step(i) else { return true };
                safe(&s.tx)
                    && safe(&s.out)
                    && edge(&s.tx, &s.out, "creates")
                    && edge(&s.out, self.id((i + 1).min(self.end())), "spends")
                    && s.others
                        .iter()
                        .all(|other| safe(other) && edge(&s.tx, other, "creates"))
            })
    }
}
pub(super) fn restore(r: &AResult, hint: Option<&Value>) -> State {
    let mut state = State::default();
    if let Some(h) = hint
        && r.query.observer == "public"
        && !r.snapshot_id.is_empty()
        && h["investigation"]["snapshot_id"] == r.snapshot_id
        && Query::from_json(&h["investigation"]["query"]).key() == r.query.key()
        && let Some(p) = Path::parse(&h["trail"])
        && p.valid(r)
    {
        state.chosen = h["chosen"]
            .as_u64()
            .map(|n| n as usize)
            .filter(|i| *i <= p.last());
        state.path = Some(p);
        state.active = true;
    }
    state
}
fn label(k: &str) -> String {
    t(&format!("privacyMirror:trail.{k}"))
}
fn ink(tk: &Tk, i: usize, end: usize) -> Color {
    if i == end {
        tk.warn.text
    } else if i > end {
        ca::custody().mix(tk.fg, 0.22)
    } else {
        ca::physical().mix(tk.fg, 0.22)
    }
}
fn reference(id: &str, hidden: bool, i: usize) -> String {
    if hidden {
        return format!("#{}", i + 1);
    }
    short_id(
        id.rsplit_once(":tx:")
            .or_else(|| id.rsplit_once(":out:"))
            .map_or(id, |(_, v)| v),
        14,
    )
}
fn explanation(tk: &Tk, title: String, body: String) -> El {
    col()
        .w_full()
        .gap(tk.r(0.35))
        .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap().w_full())
        .child(
            text(body)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
}

pub(super) fn handoff(payload: &Value, raw: &Value, chosen: usize) -> Value {
    serde_json::json!({"investigation":payload["investigation"],"category":"pattern","trail":raw,"chosen":chosen})
}

pub(super) fn mirror(app: &App, tk: &Tk, payload: &Value, width: f32) -> Option<El> {
    let s = &app.provenance.mirror.trail;
    let paths = payload["local_trails"].as_array()?;
    let raw = paths.get(s.index)?;
    let path = Path::parse(raw)?;
    let lens = ["public", "exchange", "receiver"][s.lens];
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(ui::segmented(
            tk,
            ["public", "exchange", "receiver"]
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    ui::segment(tk, &format!("pm-lens-{i}"), label(k), s.lens == i).on_press(
                        move |a: &mut App| {
                            let state = &mut a.provenance.mirror.trail;
                            state.lens = i;
                            state.chosen = None;
                        },
                    )
                })
                .collect(),
        ))
        .child(el().grow(1.));
    if paths.len() > 1 {
        bar = bar.child(
            text(format!(
                "{}  {} / {}",
                label("sample"),
                s.index + 1,
                paths.len()
            ))
            .font(tk.txs(500.))
            .color(tk.muted_fg),
        );
        for (dir, icon, index) in [
            ("previous", &I::CHEVRON_LEFT, s.index.checked_sub(1)),
            (
                "next",
                &I::CHEVRON_RIGHT,
                (s.index + 1 < paths.len()).then_some(s.index + 1),
            ),
        ] {
            let b = icon_button(
                tk,
                format!("pm-trail-{dir}"),
                Variant::Ghost,
                tk.r(1.75),
                icon,
                tk.r(1.),
                t(&format!("chainAnalysis:flow.{dir}")),
            );
            bar = bar.child(if let Some(index) = index {
                b.on_press(move |a: &mut App| {
                    let state = &mut a.provenance.mirror.trail;
                    state.index = index;
                    state.chosen = None;
                })
            } else {
                b.disabled(true).focusable(false).opacity(0.35)
            });
        }
    }
    let i = s.chosen.unwrap_or(path.end());
    let joined = path.second.is_some();
    let mut body = col()
        .w_full()
        .padding(tk.r(1.25))
        .gap(tk.r(0.65))
        .child(bar)
        .child(
            text(label(&format!("{lens}Title")))
                .font(tk.txl(600.))
                .color(tk.fg)
                .wrap()
                .w_full()
                .role("heading")
                .level(2),
        )
        .child(
            text(label(&format!("{lens}Lead")))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
        .child(plot(app, tk, &path, s, width - tk.r(2.75), false))
        .child(el().w_full().h(1.).fill(tk.border));
    let hidden = app.prefs.hide_sensitive();
    let (title, detail) = if let Some(step) = path.step(i) {
        (
            format!("{} · {}", path.name(i), reference(&step.out, hidden, i)),
            tr(
                "privacyMirror:trail.leg",
                &[("next", &path.name((i + 1).min(path.end())))],
            ),
        )
    } else {
        (
            label(if joined { "jointTitle" } else { "linearTitle" }),
            label(&format!(
                "{lens}{}",
                if joined { "Joint" } else { "Linear" }
            )),
        )
    };
    let handoff = handoff(payload, raw, i);
    body = body.child(explanation(tk, title, detail)).child(
        row()
            .w_full()
            .gap(tk.r(0.5))
            .center_y()
            .flex_wrap()
            .child(
                text(format!("{} · {}", path.context(), label("scope")))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .min_w(tk.r(9.))
                    .w(0.)
                    .grow(1.),
            )
            .child(
                button(
                    tk,
                    "pm-trail-open",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::NETWORK),
                    &label("open"),
                    true,
                )
                .on_press(move |a: &mut App| super::mirror::open_finding(a, &handoff)),
            ),
    );
    Some(ui::surface(tk).key("pm-trail").w_full().child(body))
}

fn stacked(tk: &Tk, p: &Path, width: f32, map: bool) -> bool {
    width < tk.r((p.end() + 1) as f32 * if map { 10.5 } else { 8. })
}

fn plot(app: &App, tk: &Tk, p: &Path, state: &State, width: f32, map: bool) -> El {
    let n = p.end();
    let joined = p.second.is_some();
    let width = width.max(tk.r(10.));
    let vertical = stacked(tk, p, width, map);
    let card = if map { tk.r(8.7) } else { tk.r(7.5) };
    let card = card.min(width * 0.46);
    let stride = tk.r(if map { 5.4 } else { 5.7 });
    let h = if vertical {
        stride * (n + 1) as f32
    } else if joined {
        tk.r(12.5)
    } else {
        tk.r(7.)
    };
    let position = |i: usize| {
        if vertical {
            let x = if !joined || i == n {
                width * 0.5
            } else if i > n {
                width * 0.75
            } else {
                width * 0.25
            };
            [
                x,
                stride * (if i > n { n - 1 } else { i }) as f32 + stride * 0.5,
            ]
        } else {
            let x = card * 0.5 + (width - card) * (if i > n { n - 1 } else { i }) as f32 / n as f32;
            [
                x,
                h * if !joined || i == n {
                    0.5
                } else if i > n {
                    0.75
                } else {
                    0.25
                },
            ]
        }
    };
    // Keep side outputs in their creator's column. The second input's
    // siblings grow downwards so they never cross the main spend.
    let lanes = |second: bool| {
        if !map || !state.branches || vertical {
            return 0.;
        }
        let rows = (0..=p.last())
            .filter(|&i| (i > n) == second)
            .filter_map(|i| p.step(i))
            .map(|step| step.others.len())
            .max()
            .unwrap_or(0);
        tk.r(2.15) * rows as f32
    };
    let top = lanes(false);
    let height = top + h + lanes(true);
    let point = |i: usize| {
        let [x, y] = position(i);
        [x, y + top]
    };
    let selected = state.chosen.unwrap_or(n);
    let [a, b] = p.focus(state);
    let (lo, hi) = (a.min(b), a.max(b));
    let lit = |i| i >= lo && i <= hi;
    let mut shape = Shape::new();
    let mut cards = Vec::new();
    for i in 0..=p.last() {
        let [x, y] = point(i);
        let color = ink(tk, i, n);
        let on = match state.range {
            Range::PickStart => false,
            Range::PickEnd(start) => i == start,
            _ => i == selected,
        };
        if i != n {
            let [u, v] = point((i + 1).min(n));
            let (dx, dy) = if vertical {
                (0., tk.r(if map { 1.8 } else { 2.1 }))
            } else {
                (if map { card / 2. } else { tk.r(0.7) }, 0.)
            };
            let points: Vec<_> = (0..=32)
                .map(|j| {
                    let t = j as f32 / 32.;
                    let f = t * t * (3. - 2. * t);
                    [
                        x + dx + (u - x - 2. * dx) * if vertical { f } else { t },
                        y + dy + (v - y - 2. * dy) * if vertical { t } else { f },
                    ]
                })
                .collect();
            let c = if lit(i) && lit((i + 1).min(n)) {
                color
            } else {
                tk.border
            };
            let [cx, cy] = points[16];
            let angle = (points[17][1] - points[15][1]).atan2(points[17][0] - points[15][0]);
            let (sin, cos) = angle.sin_cos();
            let tri = |a: f32, b: f32| [cx + tk.r(a * cos - b * sin), cy + tk.r(a * sin + b * cos)];
            shape = shape
                .stroke_with(points, false, tk.r(0.12), LineCap::Butt, c)
                .fill(vec![tri(0.26, 0.), tri(-0.2, 0.23), tri(-0.2, -0.23)], c);
        }
        if map
            && state.branches
            && !vertical
            && let Some(step) = p.step(i)
        {
            let sign = if i > n { 1. } else { -1. };
            for (j, id) in step.others.iter().enumerate() {
                let cy = y + sign * tk.r(3.55 + j as f32 * 2.15);
                let cx = x - card / 2. + tk.r(0.55);
                let c = tk.muted_fg.alpha(0.60);
                shape = shape.stroke_with(
                    vec![[cx, y + sign * tk.r(1.8)], [cx, cy], [cx + tk.r(0.55), cy]],
                    false,
                    1.3,
                    LineCap::Round,
                    c,
                );
                let caption = reference(id, app.prefs.hide_sensitive(), p.last() + 1 + i * 3 + j);
                let sel = Sel::node(id.clone());
                let active = app.provenance.chain.sel.as_ref() == Some(&sel);
                cards.push(
                    row()
                        .key(format!("trail-other-{i}-{j}"))
                        .absolute(cx + tk.r(0.55), cy - tk.r(0.83))
                        .size(card - tk.r(1.1), tk.r(1.66))
                        .center()
                        .radius(tk.r(0.45))
                        .fill(if active { tk.accent } else { tk.background })
                        .border(1., tk.border)
                        .hover(tk.accent)
                        .role("button")
                        .focusable(true)
                        .cursor(rune::Cursor::Pointer)
                        .label(format!("{} · {} · {caption}", p.name(i), label("branch")))
                        .on_press(move |a: &mut App| chain::select(a, sel.clone()))
                        .child(
                            text(caption)
                                .font(tk.txs(440.).mono())
                                .color(tk.muted_fg)
                                .truncate(),
                        ),
                );
            }
        }
        let name = p.name(i);
        let hidden = app.prefs.hide_sensitive();
        let id = if !hidden
            && let Some(amount) = p.step(i).and_then(|step| step.amount_msat.as_deref())
        {
            chain::model::format_amount(Some(amount), Some("BTC"))
        } else if !hidden && i == n {
            tr(
                "privacyMirror:trail.count",
                &[("n", &p.known_inputs.to_string())],
            )
        } else {
            reference(p.id(i), hidden, i)
        };
        let mut item = col()
            .key(format!("trail-node-{i}"))
            .w(card)
            .items_center()
            .justify_center()
            .role("button")
            .label(format!("{name} · {id}"))
            .focusable(true)
            .checked(on)
            .radius(tk.r(0.6))
            .hover(tk.muted.alpha(0.35))
            .cursor(rune::Cursor::Pointer)
            .on_press(move |a: &mut App| {
                if map {
                    choose_step(a, i);
                } else {
                    a.provenance.mirror.trail.chosen = Some(i);
                }
            });
        let name = text(name)
            .font(tk.tsm(550.))
            .color(if on { color } else { tk.fg })
            .truncate();
        let id = text(id)
            .font(tk.txs(400.).mono())
            .color(tk.muted_fg)
            .truncate();
        item = if map {
            item.absolute(x - card / 2., y - tk.r(1.8))
                .h(tk.r(3.6))
                .gap(tk.r(0.24))
                .fill(if on { tk.card.mix(color, 0.1) } else { tk.card })
                .border(
                    if on { 1.5 } else { 1. },
                    if on { color } else { tk.border },
                )
                .child(name)
                .child(id)
        } else {
            let filled = on || (state.lens == 1 && i == 0) || (state.lens == 2 && i == n);
            let mark = el()
                .size(tk.r(0.86), tk.r(0.86))
                .radius(tk.r(if i == n { 0.18 } else { 0.43 }))
                .border(2., color)
                .fill(if filled { color } else { tk.card });
            item.absolute(x - card / 2., y - tk.r(2.1))
                .h(tk.r(4.2))
                .child(row().h(tk.r(1.45)).center().child(name))
                .child(
                    row()
                        .size(tk.r(1.3), tk.r(1.3))
                        .radius(tk.r(0.65))
                        .center()
                        .fill(color.alpha(if filled { 0.15 } else { 0. }))
                        .child(mark),
                )
                .child(row().h(tk.r(1.45)).center().child(id))
        };
        cards.push(if lit(i) || on {
            item
        } else {
            item.opacity(0.55)
        });
    }
    el().w_full()
        .h(height)
        .instant_changes()
        .child(canvas(shape).absolute(0., 0.).size(width, height).inert())
        .children(cards)
}

fn choose_step(app: &mut App, i: usize) {
    let s = &mut app.provenance.chain.trail;
    let Some(path) = s.path.as_ref().filter(|p| i <= p.last()) else {
        return;
    };
    match s.range {
        Range::PickStart => s.range = Range::PickEnd(i),
        Range::PickEnd(first) => {
            if i != first {
                s.range = Range::Selected([first, i]);
                s.chosen = Some(i);
            }
        }
        Range::Whole | Range::Selected(_) => {
            s.chosen = Some(i);
            let sel = Sel::node(path.selected_id(s));
            chain::select(app, sel);
        }
    }
}

pub(super) fn workbench(app: &App, tk: &Tk, r: &AResult, width: f32) -> El {
    let s = &app.provenance.chain.trail;
    let Some(p) = &s.path else { return el() };
    let points = p.focus(s);
    let count: usize = p.steps.iter().chain(&p.second).map(|s| s.other_count).sum();
    let (lo, hi) = (points[0].min(points[1]), points[0].max(points[1]));
    let joint = hi > p.end() && lo < p.end();
    let hops = if joint { p.end() - lo } else { hi - lo };
    let title = if joint {
        label("jointTitle")
    } else {
        label("direct")
    };
    let summary = tr(
        if joint {
            "privacyMirror:trail.merge"
        } else {
            "privacyMirror:trail.walk"
        },
        &[("n", &hops.to_string())],
    );
    let hidden = app.prefs.hide_sensitive();
    let mut body = col()
        .key("ca-trail")
        .w_full()
        .padding(tk.r(1.))
        .gap(tk.r(0.7));
    let mut heading = row().w_full().center_y().flex_wrap().gap(tk.r(0.5)).child(
        text(title)
            .font(tk.tsm(600.))
            .color(tk.fg)
            .role("heading")
            .level(2)
            .wrap()
            .min_w(tk.r(12.))
            .grow(1.),
    );
    if p.last() > 1 || count > 0 {
        let picking = matches!(s.range, Range::PickStart | Range::PickEnd(_));
        let mut bar = row()
            .key("trail-controls")
            .min_w(0.)
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.5));
        if picking {
            let prompt = if matches!(s.range, Range::PickStart) {
                "pickStart"
            } else {
                "pickEnd"
            };
            bar = bar.child(
                text(label(prompt))
                    .key("trail-prompt")
                    .role("status")
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap()
                    .min_w(0.)
                    .grow(1.),
            );
        }
        if p.last() > 1 {
            let action = match s.range {
                Range::Whole => label("range"),
                Range::Selected(_) => label("whole"),
                _ => t("common:actions.cancel"),
            };
            bar = bar.child(
                button(
                    tk,
                    "trail-range",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &action,
                    true,
                )
                .on_press(|a: &mut App| {
                    let s = &mut a.provenance.chain;
                    s.trail.range = if matches!(s.trail.range, Range::Whole) {
                        s.sel = None;
                        s.trail.branches = false;
                        Range::PickStart
                    } else {
                        Range::Whole
                    };
                }),
            );
        }
        if count > 0 && !picking {
            bar = bar.child(
                button(
                    tk,
                    "trail-branches",
                    Variant::Ghost,
                    Size::Sm,
                    Some(if s.branches {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    }),
                    &format!("{} · {count}", label("branches")),
                    true,
                )
                .expanded(s.branches)
                .on_press(|a: &mut App| {
                    let s = &mut a.provenance.chain.trail;
                    s.branches = !s.branches;
                }),
            );
        }
        heading = heading.child(bar);
    }
    body = body.child(heading).child(
        text(format!("{summary} {}", p.context()))
            .w_full()
            .wrap()
            .font(tk.tsm(400.))
            .color(tk.muted_fg),
    );
    body = body.child(plot(app, tk, p, s, width - tk.r(2.5), true).key("trail-plot"));
    if s.branches && count > 0 {
        if stacked(tk, p, width - tk.r(2.5), true) {
            let mut branches = row()
                .key("trail-side-list")
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.4));
            for i in 0..=p.last() {
                let Some(step) = p.step(i) else { continue };
                for (j, id) in step.others.iter().enumerate() {
                    if let Some(n) = r.node(id) {
                        let caption = format!(
                            "{} · {}",
                            p.name(i),
                            reference(id, hidden, p.last() + 1 + i * 3 + j)
                        );
                        let sel = Sel::node(n.id.clone());
                        branches = branches.child(
                            button(
                                tk,
                                format!("trail-other-{i}-{j}"),
                                Variant::Outline,
                                Size::Xs,
                                None,
                                &caption,
                                true,
                            )
                            .on_press(move |a: &mut App| chain::select(a, sel.clone())),
                        );
                    }
                }
            }
            body = body.child(branches);
        }
        body = body.child(
            text(label("limits"))
                .key("trail-limits")
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> (Value, Value) {
        let step = |tx: &str, out: &str| json!({"tx":tx,"out":out,"amount_msat":"12500000000","others":[],"other_count":0});
        let mut raw = json!({"steps":[step("private-a","private-1"),step("private-b","private-2")],
            "second":step("private-c","private-3"),"end":"private-d","spends_own":false,"known_inputs":2});
        raw["steps"][0]["others"] = json!(["private-4"]);
        raw["steps"][0]["other_count"] = json!(1);
        let mut nodes = vec![];
        let mut edges = vec![];
        for i in ["a", "b", "c", "d", "1", "2", "3", "4"] {
            nodes.push(json!({"id":format!("private-{i}"),"status":"observed"}));
        }
        for (a, b, kind) in [
            ("a", "1", "creates"),
            ("1", "b", "spends"),
            ("b", "2", "creates"),
            ("2", "d", "spends"),
            ("c", "3", "creates"),
            ("3", "d", "spends"),
            ("a", "4", "creates"),
        ] {
            edges.push(
                json!({"source":format!("private-{a}"),"target":format!("private-{b}"),"kind":kind,
                "status":"observed","evidence_level":"observed"}),
            );
        }
        let query = json!({"observer":"public","mode":"overview","direction":"both"});
        let report =
            json!({"investigation":{"snapshot_id":"current","query":query},"local_trails":[raw]});
        let result = json!({"snapshot_id":"current","query":query,"nodes":nodes,"edges":edges});
        (report, result)
    }

    #[test]
    fn only_observed_steps_on_the_same_public_snapshot_survive() {
        let (payload, result) = sample();
        let hint = handoff(&payload, &payload["local_trails"][0], 1);
        let state = restore(&AResult::parse(result.clone()), Some(&hint));
        let path = state.path.as_ref().unwrap();
        assert_eq!(path.focus(&state), [0, 3]);
        assert_eq!(path.selected_id(&state), "private-2");
        for (path, value) in [
            ("/snapshot_id", "new"),
            ("/query/observer", "owner"),
            ("/query/direction", "forward"),
            ("/edges/3/evidence_level", "hypothesis"),
            ("/edges/2/status", "conflicting"),
            ("/edges/1/target", "private-c"),
            ("/nodes/7/status", "missing"),
        ] {
            let mut changed = result.clone();
            *changed.pointer_mut(path).unwrap() = json!(value);
            assert!(
                !restore(&AResult::parse(changed), Some(&hint)).active,
                "{path}"
            );
        }
    }

    #[test]
    fn focused_path_selects_a_range_or_opens_the_exact_output_without_a_read() {
        for width in [590., 1220.] {
            let size = (width, 1600.);
            let spec =
                rune::AppSpec::new("path", size, crate::app::tests::quiet_app, |a: &App, cx| {
                    let mut layer = vec![];
                    let page = chain::page::view(a, cx, &a.tk(), &mut layer);
                    col().w_full().child(page).children(layer)
                });
            let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
            let (payload, result) = sample();
            let r = AResult::parse(result);
            let hint = handoff(&payload, &payload["local_trails"][0], 2);
            rt.state.shell.window_w = width;
            rt.state.prefs.privacy = crate::app::Privacy::HideAmounts;
            let s = &mut rt.state.provenance.chain;
            s.mounted_for = Some("test".into());
            s.tab = "patterns";
            s.query = r.query.clone();
            s.trail = restore(&r, Some(&hint));
            s.result = Some(std::rc::Rc::new(r));
            let frames = |rt: &mut rune::Runtime<App>| {
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
            };
            let click = |rt: &mut rune::Runtime<App>, key: &str| {
                assert!(rt.find(key).is_some(), "{key} at {width}");
                rt.click(key);
                frames(rt);
            };
            frames(&mut rt);
            for key in ["ca-run", "ca-tab", "trail-other-0-0", "ca-insp-close"] {
                assert!(rt.find(key).is_none(), "{key}");
            }
            click(&mut rt, "trail-branches");
            assert!(rt.find("trail-other-0-0").is_some());
            let tree = rt.accessibility_json().to_string();
            assert!(!tree.contains("0.125") && !tree.contains("private-"));
            click(&mut rt, "trail-range");
            click(&mut rt, "trail-node-1");
            click(&mut rt, "trail-node-1");
            assert!(matches!(
                rt.state.provenance.chain.trail.range,
                Range::PickEnd(1)
            ));
            click(&mut rt, "trail-node-0");
            assert!(matches!(
                rt.state.provenance.chain.trail.range,
                Range::Selected([1, 0])
            ));
            assert!(rt.state.provenance.chain.sel.is_none());
            click(&mut rt, "trail-range");
            click(&mut rt, "trail-node-1");
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-2")));
            click(&mut rt, "ca-insp-close");
            click(&mut rt, "ca-coverage-chip");
            assert_eq!(rt.state.provenance.chain.tab, "coverage");
            assert!(rt.find("ca-tab").is_some());
            click(&mut rt, "ca-tools");
            click(&mut rt, "ca-tool-query");
            assert!(rt.find("ca-run").is_some());
            assert!(rt.state.sent.is_empty());
        }
    }

    #[test]
    fn lenses_select_evidence_locally_and_mask_values_before_rendering() {
        let size = (840., 900.);
        let spec = rune::AppSpec::new("trail", size, crate::app::tests::quiet_app, |a: &App, _| {
            mirror(
                a,
                &a.tk(),
                a.provenance.mirror.payload.as_ref().unwrap(),
                a.shell.window_w,
            )
            .unwrap()
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.provenance.mirror.payload = Some(sample().0);
        rt.state.shell.window_w = 840.;
        rt.frame(0.);
        rt.click("pm-lens-1");
        rt.frame(0.);
        rt.click("trail-node-1");
        rt.frame(0.);
        assert_eq!(rt.state.provenance.mirror.trail.lens, 1);
        assert_eq!(rt.state.provenance.mirror.trail.chosen, Some(1));
        assert!(rt.state.sent.is_empty());
        for privacy in [
            crate::app::Privacy::Normal,
            crate::app::Privacy::HideAmounts,
            crate::app::Privacy::HideAll,
        ] {
            rt.set_viewport((390., 900.), 1.);
            rt.update(|a, _| {
                a.prefs.privacy = privacy;
                a.shell.window_w = 390.;
            });
            rt.frame(0.);
            let tree = rt.accessibility_json().to_string();
            for token in ["private-", "0.125"] {
                assert_eq!(
                    tree.contains(token),
                    privacy == crate::app::Privacy::Normal,
                    "{token}"
                );
            }
            assert!(crate::checks::a11y_findings(&rt, &rt.elements()).is_empty());
        }
    }
}
