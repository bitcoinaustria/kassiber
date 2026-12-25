//! Two presentations of the same public observation. The report chooses the
//! evidence; the workbench can focus a subrange without changing the query.
mod outputs;
mod plot;

use super::chain::{
    self,
    kit::ca,
    model::{AResult, Query, Sel, short_id},
};
use crate::{
    app::App,
    i18n::{t, tc, tr},
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button, icon_button},
    },
};
use rune::{Color, El, col, el, row, text};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Lens {
    #[default]
    Public,
    Exchange,
    Receiver,
}

const LENSES: [Lens; 3] = [Lens::Public, Lens::Exchange, Lens::Receiver];

impl Lens {
    fn key(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Exchange => "exchange",
            Self::Receiver => "receiver",
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    index: usize,
    lens: Lens,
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

#[derive(Clone, Copy, Deserialize)]
struct Cardinality {
    inputs: usize,
    outputs: usize,
}

impl Cardinality {
    fn caption(self) -> String {
        let inputs = tc("privacyMirror:trail.inputs", self.inputs, &[]);
        let outputs = tc("privacyMirror:trail.outputs", self.outputs, &[]);
        format!("{inputs} · {outputs}")
    }
}

#[derive(Deserialize)]
struct Step {
    tx: String,
    out: String,
    amount_msat: Option<String>,
    cardinality: Option<Cardinality>,
    #[serde(default)]
    other_inputs: Vec<String>,
    #[serde(default)]
    other_input_count: usize,
    others: Vec<String>,
    other_count: usize,
}
#[derive(Deserialize)]
pub(super) struct Path {
    steps: Vec<Step>,
    second: Option<Step>,
    end: String,
    end_cardinality: Option<Cardinality>,
    #[serde(default)]
    other_inputs: Vec<String>,
    spends_own: bool,
    known_inputs: usize,
}

impl Path {
    fn parse(value: &Value) -> Option<Self> {
        let p: Self = serde_json::from_value(value.clone()).ok()?;
        ((1..=3).contains(&p.steps.len())
            && !p.end.is_empty()
            && p.other_inputs.len() <= 6
            && p.drawn() + p.other_inputs.len() <= p.known_inputs
            && p.end_cardinality
                .is_none_or(|c| c.inputs >= p.known_inputs && c.outputs > 0)
            && p.steps.iter().chain(&p.second).enumerate().all(|(i, s)| {
                !s.tx.is_empty()
                    && !s.out.is_empty()
                    && s.other_inputs.len() <= s.other_input_count
                    && (s.other_input_count == 0
                        || (i > 0 && i < p.end() && s.other_inputs.len() <= 6))
                    && s.others.len() <= 3
                    && s.other_count >= s.others.len()
                    && s.cardinality
                        .is_none_or(|c| c.inputs > s.other_input_count && c.outputs > s.other_count)
            }))
        .then_some(p)
    }
    fn end(&self) -> usize {
        self.steps.len()
    }
    fn last(&self) -> usize {
        self.end() + usize::from(self.second.is_some())
    }
    fn drawn(&self) -> usize {
        1 + usize::from(self.second.is_some())
    }
    fn size(&self, i: usize) -> Option<Cardinality> {
        if i == self.end() {
            self.end_cardinality
        } else {
            self.step(i)?.cardinality
        }
    }
    fn next(&self, i: usize) -> usize {
        (i + 1).min(self.end())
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
            label("end")
        } else {
            format!("{} {i}", label("hop"))
        }
    }
    pub(super) fn selected_id(&self, state: &State) -> String {
        let i = state.chosen.unwrap_or(self.end());
        self.step(i).map_or(&self.end, |s| &s.out).clone()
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
            && self
                .other_inputs
                .iter()
                .all(|out| safe(out) && edge(out, &self.end, "spends"))
            && (0..=self.last()).all(|i| {
                let Some(s) = self.step(i) else { return true };
                safe(&s.tx)
                    && safe(&s.out)
                    && edge(&s.tx, &s.out, "creates")
                    && edge(&s.out, self.id(self.next(i)), "spends")
                    && s.other_inputs
                        .iter()
                        .all(|out| safe(out) && edge(out, &s.tx, "spends"))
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
        state.lens = LENSES
            .into_iter()
            .find(|lens| Some(lens.key()) == h["lens"].as_str())
            .unwrap_or_default();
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
fn reference(id: &str) -> String {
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
        .gap(tk.r(0.375))
        .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap().w_full())
        .child(
            text(body)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
}

pub(super) fn handoff(payload: &Value, raw: &Value, chosen: usize, lens: Lens) -> Value {
    serde_json::json!({"investigation":payload["investigation"],"category":"pattern","trail":raw,"chosen":chosen,"lens":lens.key()})
}

pub(super) fn mirror(app: &App, tk: &Tk, payload: &Value, width: f32) -> Option<El> {
    let s = &app.provenance.mirror.trail;
    let paths = payload["local_trails"].as_array()?;
    let raw = paths.get(s.index)?;
    let path = Path::parse(raw)?;
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(ui::segmented(
            tk,
            LENSES
                .into_iter()
                .enumerate()
                .map(|(i, lens)| {
                    ui::segment(
                        tk,
                        &format!("pm-lens-{i}"),
                        label(lens.key()),
                        s.lens == lens,
                    )
                    .on_press(move |a: &mut App| {
                        a.provenance.mirror.trail.lens = lens;
                    })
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
    let scenario = path.scenario(s.lens);
    let (title, detail) = path.detail(s, app.prefs.hide_sensitive());
    let handoff = handoff(payload, raw, i, s.lens);
    let open = button(
        tk,
        "pm-trail-open",
        Variant::Outline,
        Size::Sm,
        Some(&I::NETWORK),
        &label("open"),
        true,
    )
    .on_press(move |a: &mut App| super::mirror::open_finding(a, &handoff));
    let footer = if width < tk.r(36.) {
        col()
            .w_full()
            .gap(tk.r(0.75))
            .child(explanation(tk, title, detail))
            .child(row().child(open))
    } else {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(1.25))
            .child(explanation(tk, title, detail).w(0.).min_w(0.).grow(1.))
            .child(open)
    };
    let body = col()
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.625))
        .child(bar)
        .child(
            text(label(&format!("{scenario}Title")))
                .font(tk.txl(600.))
                .color(tk.fg)
                .wrap()
                .w_full()
                .role("heading")
                .level(2),
        )
        .child(
            text(label(&format!("{scenario}Lead")))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        )
        .child(plot::view(
            tk,
            &path,
            s,
            width - 2. * tk.card_pad() - tk.r(0.25),
            false,
        ))
        .child(el().w_full().h(1.).fill(tk.border))
        .child(footer);
    Some(ui::surface(tk).key("pm-trail").w_full().child(body))
}

impl Path {
    fn scenario(&self, lens: Lens) -> &'static str {
        match lens {
            Lens::Public if self.spends_own => "spent",
            Lens::Public => "received",
            _ => lens.key(),
        }
    }

    fn detail(&self, state: &State, hidden: bool) -> (String, String) {
        let i = state.chosen.unwrap_or(self.end());
        if let Some(step) = self.step(i) {
            let mut title = self.name(i);
            if !hidden && let Some(value) = step.amount_msat.as_deref() {
                let amount = chain::model::format_amount(Some(value), Some("BTC"));
                title.push_str(&format!(" · {amount}"));
            }
            if !hidden {
                title.push_str(&format!(" · {}", reference(&step.out)));
            }
            let next = self.name(self.next(i));
            let args = &[("next", next.as_str())];
            let message = match step.cardinality {
                None => tr("privacyMirror:trail.partialLeg", args),
                Some(_) if i == 0 && state.lens == Lens::Exchange => {
                    tr("privacyMirror:trail.exchangeStart", args)
                }
                Some(_) if i > self.end() && state.lens == Lens::Exchange => label("exchangeJoint"),
                Some(c) if i > 0 && i < self.end() && c.inputs > 1 => {
                    let key = match state.lens {
                        Lens::Exchange => "exchangeInputs",
                        Lens::Receiver => "receiverInputs",
                        Lens::Public => "moreInputs",
                    };
                    tc(&format!("privacyMirror:trail.{key}"), c.inputs - 1, args)
                }
                Some(c) if c.outputs > 1 => match state.lens {
                    Lens::Exchange => tr("privacyMirror:trail.exchangeSplit", args),
                    Lens::Receiver => label("receiverSplit"),
                    Lens::Public => tc("privacyMirror:trail.split", c.outputs, args),
                },
                Some(_) => tr("privacyMirror:trail.leg", args),
            };
            return (title, message);
        }
        let title = if let Some(c) = self.end_cardinality {
            tc(
                "privacyMirror:trail.drawn",
                c.inputs,
                &[("shown", &self.drawn().to_string())],
            )
        } else {
            tc("privacyMirror:trail.localInputs", self.known_inputs, &[])
        };
        let suffix = if self.second.is_some() {
            "Joint"
        } else {
            "Linear"
        };
        (title, label(&format!("{}{suffix}", state.lens.key())))
    }

    // The second branch enters the final transaction directly. Its numeric
    // position after the end is a layout convention, never a forward spend.
    fn segment(&self, a: usize, b: usize) -> (String, String) {
        let (lo, hi) = (a.min(b), a.max(b));
        if hi > self.end() && lo < self.end() {
            return (
                format!(
                    "{} → {} ← {}",
                    self.name(lo),
                    self.name(self.end()),
                    self.name(hi)
                ),
                tc(
                    "privacyMirror:trail.merge",
                    self.end() - lo,
                    &[("from", &self.name(lo))],
                ),
            );
        }
        let (from, to) = if lo == self.end() { (hi, lo) } else { (lo, hi) };
        (
            format!("{} → {}", self.name(from), self.name(to)),
            tc("privacyMirror:trail.walk", hi - lo, &[]),
        )
    }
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
            if let Range::Selected([a, b]) = s.range
                && !(a.min(b)..=a.max(b)).contains(&i)
            {
                s.range = Range::Whole;
            }
            s.chosen = Some(i);
            let sel = Sel::node(path.selected_id(s));
            chain::select(app, sel);
        }
    }
}

pub(super) fn workbench(app: &App, tk: &Tk, width: f32) -> El {
    let s = &app.provenance.chain.trail;
    let Some(p) = &s.path else { return el() };
    let more = p.connections(s).next().is_some();
    let (title, summary) = match s.range {
        Range::Selected([a, b]) => p.segment(a, b),
        _ => {
            let key = if p.second.is_some() {
                "branchesLength"
            } else {
                "length"
            };
            (
                tc(&format!("privacyMirror:trail.{key}"), p.end(), &[]),
                label(&format!("{}Lead", p.scenario(s.lens))),
            )
        }
    };
    let mut body = col()
        .key("ca-trail")
        .w_full()
        .padding(tk.r(1.))
        .gap(tk.r(0.75));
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
    if p.last() > 1 || more {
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
        if more && !picking {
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
                    &label("branches"),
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
    body = body
        .child(heading)
        .child(
            text(summary)
                .w_full()
                .wrap()
                .font(tk.tsm(400.))
                .color(tk.muted_fg),
        )
        .child(plot::view(tk, p, s, width - tk.r(2.5), true).key("trail-plot"));
    if !matches!(s.range, Range::Selected(_)) {
        let (title, detail) = p.detail(s, app.prefs.hide_sensitive());
        body = body.child(explanation(tk, title, detail));
    }
    if !matches!(s.range, Range::PickStart | Range::PickEnd(_)) {
        body = body.child(outputs::list(app, tk, p, width));
    }
    if s.branches && more {
        body = body.child(related(app, tk, p));
    }
    body
}

struct Connections<'a> {
    step: usize,
    kind: &'static str,
    key: String,
    total: usize,
    links: &'a [String],
}

impl Path {
    // At an internal hop exclude the input already drawn and the output
    // being followed. Total can exceed the bounded list of local links.
    fn connections(&self, s: &State) -> impl Iterator<Item = Connections<'_>> {
        let [a, b] = self.focus(s);
        (a.min(b)..=a.max(b))
            .flat_map(|i| {
                let Some(step) = self.step(i) else {
                    return [
                        Some(Connections {
                            step: i,
                            kind: "extraInputs",
                            key: "trail-input".into(),
                            total: self.end_cardinality.map_or(self.known_inputs, |c| c.inputs)
                                - self.drawn(),
                            links: &self.other_inputs,
                        }),
                        None,
                    ];
                };
                let inputs = (i > 0 && i < self.end()).then(|| Connections {
                    step: i,
                    kind: "sideInputs",
                    key: format!("trail-side-{i}"),
                    total: step
                        .cardinality
                        .map_or(step.other_input_count, |c| c.inputs - 1),
                    links: &step.other_inputs,
                });
                let outputs = Connections {
                    step: i,
                    kind: "extraOutputs",
                    key: format!("trail-other-{i}"),
                    total: step.cardinality.map_or(step.other_count, |c| c.outputs - 1),
                    links: &step.others,
                };
                [inputs, Some(outputs)]
            })
            .flatten()
            .filter(|group| group.total > 0)
    }
}
fn related(app: &App, tk: &Tk, p: &Path) -> El {
    let hidden = app.prefs.hide_sensitive();
    let mut body = col()
        .w_full()
        .gap(tk.r(0.625))
        .pt(tk.r(0.75))
        .border_sides([1., 0., 0., 0.], tk.border);
    let Some(result) = &app.provenance.chain.result else {
        return body;
    };
    let render_group = |name: String, ids: &[String], key: &str| {
        let mut line = row().w_full().center_y().flex_wrap().gap(tk.r(0.5)).child(
            text(name.clone())
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .wrap(),
        );
        for (j, id) in ids.iter().enumerate() {
            let sel = Sel::node(id.clone());
            let active = app.provenance.chain.sel.as_ref() == Some(&sel);
            let caption = if hidden {
                result.private_ref(id)
            } else {
                reference(id)
            };
            line = line.child(
                button(
                    tk,
                    format!("{key}-{j}"),
                    if active {
                        Variant::Default
                    } else {
                        Variant::Outline
                    },
                    Size::Xs,
                    None,
                    &caption,
                    true,
                )
                .label(format!("{name} · {caption}"))
                .checked(active)
                .on_press(move |a: &mut App| chain::select(a, sel.clone())),
            );
        }
        line
    };
    for group in p.connections(&app.provenance.chain.trail) {
        let mut name = tc(
            &format!("privacyMirror:trail.{}", group.kind),
            group.total,
            &[("step", &p.name(group.step))],
        );
        let missing = group.total - group.links.len();
        if missing > 0 {
            let explanation = if group.links.is_empty() {
                label("unlinked")
            } else {
                tc("privacyMirror:trail.omitted", missing, &[])
            };
            name.push_str(&format!(" · {explanation}"));
        }
        body = body.child(render_group(name, group.links, &group.key));
    }
    body.child(
        text(label("limits"))
            .key("trail-limits")
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
            .w_full(),
    )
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
        raw["steps"][0]["cardinality"] = json!({"inputs":1,"outputs":2});
        raw["steps"][1]["cardinality"] = json!({"inputs":3,"outputs":2});
        raw["steps"][1]["other_inputs"] = json!(["private-6"]);
        raw["steps"][1]["other_input_count"] = json!(1);
        raw["end_cardinality"] = json!({"inputs":7,"outputs":1});
        raw["other_inputs"] = json!(["private-5"]);
        raw["known_inputs"] = json!(3);
        let mut nodes = vec![];
        let mut edges = vec![];
        for i in ["a", "b", "c", "d", "1", "2", "3", "4", "5", "6"] {
            let kind = if i.parse::<usize>().is_ok() {
                "output"
            } else {
                "transaction"
            };
            nodes.push(json!({"id":format!("private-{i}"),"status":"observed","chain":"bitcoin","network":"regtest","kind":kind,
                "label":format!("private-label-{i}"),"txid":"private-txid","wallet_ids":["private-wallet"],"address":"private-address","amount_msat":"12500000000","asset":"BTC"}));
        }
        for (a, b, kind) in [
            ("a", "1", "creates"),
            ("1", "b", "spends"),
            ("b", "2", "creates"),
            ("2", "d", "spends"),
            ("c", "3", "creates"),
            ("3", "d", "spends"),
            ("a", "4", "creates"),
            ("5", "d", "spends"),
            ("6", "b", "spends"),
        ] {
            edges.push(
                json!({"id":format!("{a}-{b}"),"source":format!("private-{a}"),"target":format!("private-{b}"),"kind":kind,"label":"private-edge",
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
        let hint = handoff(&payload, &payload["local_trails"][0], 1, Lens::Receiver);
        let state = restore(&AResult::parse(result.clone()), Some(&hint));
        let path = state.path.as_ref().unwrap();
        assert_eq!(state.lens, Lens::Receiver);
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
            ("/edges/7/kind", "hypothesis"),
            ("/edges/8/status", "conflicting"),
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
    fn observed_counts_and_direction_are_independent_of_layout_and_click_order() {
        let (payload, _) = sample();
        let mut raw = payload["local_trails"][0].clone();
        let p = Path::parse(&raw).unwrap();
        let (title, _) = p.detail(&State::default(), true);
        assert!(title.contains('2') && title.contains('7'));
        let (target, branch) = (p.end(), p.last());
        for (a, b, expected) in [
            (
                0,
                branch,
                format!("{} → {} ← {}", p.name(0), p.name(target), p.name(branch)),
            ),
            (
                target,
                branch,
                format!("{} → {}", p.name(branch), p.name(target)),
            ),
            (1, 0, format!("{} → {}", p.name(0), p.name(1))),
        ] {
            assert_eq!(p.segment(a, b), p.segment(b, a));
            assert_eq!(p.segment(a, b).0, expected);
        }
        raw["end_cardinality"] = Value::Null;
        let partial = Path::parse(&raw).unwrap();
        assert_eq!(
            partial.detail(&State::default(), true).0,
            tc("privacyMirror:trail.localInputs", 3, &[])
        );
        raw["end_cardinality"] = json!({"inputs":2,"outputs":1});
        assert!(Path::parse(&raw).is_none());
    }

    #[test]
    fn perspective_changes_the_implication_but_does_not_fill_in_missing_evidence() {
        let (payload, _) = sample();
        let mut raw = payload["local_trails"][0].clone();
        let p = Path::parse(&raw).unwrap();
        let explain = |path: &Path, lens| {
            path.detail(
                &State {
                    chosen: Some(1),
                    lens,
                    ..Default::default()
                },
                false,
            )
        };
        let [(title, public), (a, exchange), (b, receiver)] = LENSES.map(|lens| explain(&p, lens));
        assert_eq!(title, a);
        assert_eq!(title, b);
        assert_ne!(public, exchange);
        assert_ne!(exchange, receiver);
        assert_eq!(exchange, tc("privacyMirror:trail.exchangeInputs", 2, &[]));
        assert_eq!(receiver, tc("privacyMirror:trail.receiverInputs", 2, &[]));

        raw["steps"][1]["cardinality"] = Value::Null;
        raw["steps"][1]["other_input_count"] = json!(7);
        raw["steps"][1]["other_inputs"] = json!(["a", "b", "c", "d", "e", "f"]);
        let partial = Path::parse(&raw).unwrap();
        for lens in LENSES {
            assert_eq!(
                explain(&partial, lens).1,
                tr(
                    "privacyMirror:trail.partialLeg",
                    &[("next", &p.name(p.end()))]
                )
            );
        }
        let extras = partial
            .connections(&State::default())
            .find(|g| g.kind == "sideInputs")
            .unwrap();
        assert_eq!((extras.total, extras.links.len()), (7, 6));
    }

    #[test]
    fn large_counts_fit_their_hop_and_the_side_branch_precedes_the_target() {
        let size = (1120., 800.);
        let spec = rune::AppSpec::new(
            "trail sizes",
            size,
            crate::app::tests::quiet_app,
            |a: &App, _| {
                let s = &a.provenance.chain.trail;
                plot::view(&a.tk(), s.path.as_ref().unwrap(), s, a.shell.window_w, true)
            },
        );
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let (payload, _) = sample();
        let mut raw = payload["local_trails"][0].clone();
        raw["steps"][1]["cardinality"] = json!({"inputs":10001,"outputs":6000});
        rt.state.provenance.chain.trail.path = Path::parse(&raw);
        for width in [1120., 700., 540., 360., 310., 260.] {
            rt.set_viewport((width, size.1), 1.);
            rt.update(|a, _| a.shell.window_w = width);
            rt.frame(0.);
            let tree = rt.elements();
            let stations: Vec<_> = tree
                .iter()
                .filter(|e| {
                    e.key
                        .as_deref()
                        .is_some_and(|k| k.starts_with("trail-node-"))
                })
                .collect();
            assert_eq!(stations.len(), 4);
            for (station, i) in stations.iter().zip([0, 1, 3, 2]) {
                assert_eq!(station.key, Some(format!("trail-node-{i}")));
                let [x, y, w, h] = station.rect;
                assert!(x >= -1. && x + w <= width + 1.);
                let prefix = format!("{}/", station.path);
                for label in tree
                    .iter()
                    .filter(|e| e.path.starts_with(&prefix) && e.text.is_some())
                {
                    let [u, v, a, b] = label.rect;
                    assert!(
                        u >= x - 1. && u + a <= x + w + 1. && v >= y - 1. && v + b <= y + h + 1.,
                        "{width}: {:?} {:?} outside {:?}",
                        label.text,
                        label.rect,
                        station.rect
                    );
                }
            }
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
            let hint = handoff(&payload, &payload["local_trails"][0], 2, Lens::Public);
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
            click(&mut rt, "trail-side-1-0");
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-6")));
            click(&mut rt, "ca-insp-close");
            click(&mut rt, "trail-input-0");
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-5")));
            click(&mut rt, "ca-insp-close");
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
            assert!(rt.find("trail-output-0").is_some());
            assert!(rt.find("trail-output-1").is_none());
            assert!(rt.find("trail-output-3").is_none());
            click(&mut rt, "trail-node-3");
            assert!(matches!(
                rt.state.provenance.chain.trail.range,
                Range::Whole
            ));
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-3")));
            click(&mut rt, "ca-insp-close");
            click(&mut rt, "trail-range");
            click(&mut rt, "trail-node-2");
            click(&mut rt, "trail-node-3");
            assert!(rt.find("trail-output-1").is_none());
            click(&mut rt, "trail-output-3");
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-3")));
            click(&mut rt, "ca-insp-close");
            click(&mut rt, "trail-range");
            click(&mut rt, "trail-output-1");
            assert_eq!(rt.state.provenance.chain.sel, Some(Sel::node("private-2")));
            let tree = rt.accessibility_json().to_string();
            assert!(
                !tree.contains("private-"),
                "inspection disclosed an identifier"
            );
            assert!(rt.find("ca-insp-copy").is_none());
            for mode in [crate::app::Privacy::Normal, crate::app::Privacy::HideAll] {
                rt.update(|app, _| app.prefs.privacy = mode);
                frames(&mut rt);
                let tree = rt.accessibility_json().to_string();
                for id in ["private-", "0.125"] {
                    assert_eq!(tree.contains(id), mode == crate::app::Privacy::Normal);
                }
                assert_eq!(
                    rt.find("ca-insp-copy").is_some(),
                    mode == crate::app::Privacy::Normal
                );
            }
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
        assert_eq!(rt.state.provenance.mirror.trail.lens, Lens::Exchange);
        assert_eq!(rt.state.provenance.mirror.trail.chosen, Some(1));
        rt.click("pm-lens-2");
        rt.frame(0.);
        assert_eq!(rt.state.provenance.mirror.trail.chosen, Some(1));
        assert_eq!(rt.state.provenance.mirror.trail.lens, Lens::Receiver);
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
