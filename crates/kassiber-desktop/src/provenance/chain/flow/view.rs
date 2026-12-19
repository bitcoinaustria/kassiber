use super::super::{
    graph, inspector,
    kit::ca,
    model::{AResult, Node, Sel, short_id},
    results::t_or,
    select, st,
};
use super::{Flow, Link, PER_SIDE, Position, navigate};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::{MASK, Tk},
    ui::{
        button::{Size, Variant, button, icon_button},
        ic,
    },
};
use rune::{El, LineCap, Shape, canvas, col, el, row, text};

pub(in crate::provenance::chain) fn pager(
    tk: &Tk,
    key: &str,
    page: usize,
    size: usize,
    total: usize,
    set: impl Fn(&mut App, usize) + Copy + 'static,
) -> El {
    let first = page * size;
    let range = if size == 1 {
        format!("{} / {total}", first + 1)
    } else {
        format!("{}–{} / {total}", first + 1, (first + size).min(total))
    };
    let mut bar = row().center_y().gap(tk.r(0.125)).child(
        text(range)
            .font(tk.txs(500.).features("'tnum' 1"))
            .color(tk.muted_fg),
    );
    for (name, icon, p) in [
        ("previous", &I::CHEVRON_LEFT, page.checked_sub(1)),
        (
            "next",
            &I::CHEVRON_RIGHT,
            (first + size < total).then_some(page + 1),
        ),
    ] {
        let b = icon_button(
            tk,
            format!("ca-{key}-{name}"),
            Variant::Ghost,
            tk.r(1.75),
            icon,
            tk.r(0.875),
            t(&format!("chainAnalysis:flow.{name}")),
        );
        bar = bar.child(if let Some(p) = p {
            b.on_press(move |a: &mut App| set(a, p))
        } else {
            b.disabled(true).focusable(false).opacity(0.35)
        });
    }
    bar
}

fn heading(tk: &Tk, f: &Flow) -> El {
    let here = f.current.node;
    let title = if let Some(code) = &f.finding
        && (here == f.start || f.members.contains(&here))
    {
        t_or(
            &format!("privacyMirror:findingTitle.{code}"),
            &t("chainAnalysis:privacy"),
        )
    } else if f.example && here == f.start {
        t("chainAnalysis:flow.example")
    } else {
        t("chainAnalysis:flow.direct")
    };
    let mut bar = row().w_full().center_y().flex_wrap().gap(tk.r(0.5));
    if !f.history.is_empty() {
        bar = bar.child(
            icon_button(
                tk,
                "ca-flow-back",
                Variant::Outline,
                tk.r(1.875),
                &I::ARROW_LEFT,
                tk.r(0.9),
                t("chainAnalysis:flow.back"),
            )
            .on_press(|a: &mut App| {
                navigate(a, |f| {
                    if let Some(p) = f.history.pop_back() {
                        f.current = p
                    }
                })
            }),
        );
    }
    bar = bar
        .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap().min_w(0.))
        .child(el().grow(1.));
    if f.members.len() > 1
        && let Some(i) = f.members.iter().position(|&n| n == here)
    {
        bar = bar
            .child(
                text(t("chainAnalysis:flow.member"))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            )
            .child(pager(tk, "member", i, 1, f.members.len(), |a, i| {
                navigate(a, |f| f.follow(f.members[i]))
            }));
    }
    if here != f.start {
        bar = bar.child(
            button(
                tk,
                "ca-flow-start",
                Variant::Ghost,
                Size::Xs,
                Some(&I::CROSSHAIR),
                &t("chainAnalysis:flow.start"),
                true,
            )
            .on_press(|a: &mut App| {
                navigate(a, |f| {
                    f.current = Position {
                        node: f.start,
                        ..Default::default()
                    };
                    f.history.clear()
                })
            }),
        );
    }
    bar
}

fn kind(n: &Node) -> String {
    match n.kind.as_str() {
        "transaction" => t("chainAnalysis:flow.transaction"),
        "output" => t("chainAnalysis:flow.output"),
        _ => t("chainAnalysis:flow.record"),
    }
}

// Arrows occupy dedicated gutters. Both endpoints are derived from the same
// fixed-height rows as the cards, even when the two pages differ in length.
const CARD: f32 = 5.25;
const GAP: f32 = 0.625;
fn connectors(tk: &Tk, r: &AResult, links: &[Link], side: usize, width: f32, height: f32) -> El {
    let mut shape = Shape::new();
    for (i, l) in links.iter().enumerate() {
        let offset = i as f32 - (links.len() as f32 - 1.) / 2.;
        let outer = height / 2. + offset * tk.r(CARD + GAP);
        let inner = height / 2. + offset * tk.r(1.375);
        let (y0, y1) = if side == 0 {
            (outer, inner)
        } else {
            (inner, outer)
        };
        let (style, dash) = graph::edge_style(&r.edges[l.edge]);
        let color = graph::edge_color(tk, style);
        let tip = tk.r(0.45);
        let points = (0..=32)
            .map(|i| {
                let u = i as f32 / 32.;
                let v = 1. - u;
                [
                    (width - tip * 0.8) * (1.65 * v * v * u + 1.35 * v * u * u + u * u * u),
                    y0 + (y1 - y0) * u * u * (3. - 2. * u),
                ]
            })
            .collect::<Vec<_>>();
        let strokes = match dash {
            Some((on, off)) => graph::dashed(&points, on, off),
            None => vec![points],
        };
        for stroke in strokes {
            shape = shape.stroke_with(stroke, false, tk.r(0.1125), LineCap::Butt, color);
        }
        shape = shape.fill(
            vec![
                [width, y1],
                [width - tip, y1 - tip * 0.55],
                [width - tip, y1 + tip * 0.55],
            ],
            color,
        );
    }
    canvas(shape).size(width, height).inert()
}

struct Diagram<'a> {
    tk: &'a Tk,
    flow: &'a Flow,
    result: &'a AResult,
    hide: bool,
    stacked: bool,
    height: f32,
}

impl Diagram<'_> {
    fn card(&self, index: usize, link: Option<(usize, usize, Link)>) -> El {
        let tk = self.tk;
        let n = &self.result.nodes[index];
        let focus = link.is_none();
        let kind = kind(n);
        let id = if self.hide {
            MASK.to_owned()
        } else {
            short_id(n.identity(), 20)
        };
        let value = if n.amount_msat.is_some() {
            n.display_amount(self.hide)
        } else {
            format!("{} · {}", n.chain, n.network)
        };
        let mut meta = kind;
        let mut color = tk.muted_fg;
        if let Some(status @ ("missing" | "conflicting" | "stale")) = n.status.as_deref() {
            meta.push_str(&format!(" · {}", inspector::translated_status(status)));
            color = tk.destructive;
        } else if self.flow.candidates.contains(&index) {
            meta.push_str(&format!(" · {}", t("chainAnalysis:hypothesis")));
            color = ca::hypothesis();
        } else if !n.wallet_ids.is_empty() {
            meta.push_str(&format!(" · {}", t("chainAnalysis:flow.wallet")));
            color = ca::owned();
        }
        let mut shell = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.25))
            .h(tk.r(if focus { 6.5 } else { CARD }))
            .radius(tk.r(0.75))
            .fill(if focus {
                tk.card.mix(ca::physical(), 0.065)
            } else {
                tk.card
            })
            .border(
                if focus { 1.5 } else { 1. },
                if focus { ca::physical() } else { tk.border },
            );
        if focus {
            shell = shell.box_shadow(rune::Shadow {
                blur: tk.r(1.625),
                color: ca::physical().alpha(0.18),
                ..Default::default()
            });
        }
        let key = link.map_or_else(
            || "ca-flow-focus".into(),
            |(side, i, _)| format!("ca-flow-{side}-{i}"),
        );
        let action = if focus {
            t("chainAnalysis:inspect")
        } else {
            t("chainAnalysis:flow.follow")
        };
        let glyph = if n.kind == "transaction" {
            &I::RECEIPT
        } else {
            &I::COINS
        };
        let info = if self.hide {
            id.clone()
        } else {
            n.identity().to_owned()
        };
        let mut main = col()
            .key(key)
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .h(tk.r(if focus { 6.25 } else { CARD - 0.25 }))
            .justify_center()
            .px(tk.r(0.75))
            .gap(tk.r(0.1875))
            .radius(tk.r(0.65))
            .role("button")
            .label(format!("{action} · {meta} · {value} · {info}"))
            .help(format!("{action}\n{info}\n{value}"))
            .cursor(rune::Cursor::Pointer)
            .focusable(true)
            .hover(tk.muted.alpha(0.55))
            .focus_highlight(tk.muted)
            .on_press(move |a: &mut App| {
                if focus {
                    if let Some(n) = a
                        .provenance
                        .chain
                        .result
                        .as_ref()
                        .and_then(|r| r.nodes.get(index))
                    {
                        select(a, Sel::node(n.id.clone()))
                    }
                } else {
                    navigate(a, |f| f.follow(index))
                }
            })
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.375))
                    .child(ic(glyph, tk.r(0.8125), color).a11y_hidden())
                    .child(
                        text(meta)
                            .font(tk.txs(500.))
                            .color(color)
                            .single_line()
                            .min_w(0.),
                    ),
            )
            .child(
                text(if n.amount_msat.is_some() {
                    value.clone()
                } else {
                    id.clone()
                })
                .font(tk.tsm(600.).mono())
                .color(tk.fg)
                .single_line()
                .truncate_middle()
                .w_full(),
            )
            .child(
                text(if n.amount_msat.is_some() { id } else { value })
                    .font(tk.txs(400.).mono())
                    .color(tk.muted_fg)
                    .single_line()
                    .truncate_middle()
                    .w_full(),
            );
        if focus {
            main = main.child(
                row()
                    .pt(tk.r(0.375))
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(text(action).font(tk.txs(500.)).color(tk.fg))
                    .child(ic(&I::CHEVRON_RIGHT, tk.r(0.75), tk.fg).a11y_hidden()),
            );
        }
        let card_key = link.map_or_else(
            || "ca-center-card".to_owned(),
            |(side, _, l)| format!("ca-side-{side}-edge-{}", l.edge),
        );
        shell = shell.key(card_key).child(main);
        if let Some((side, i, l)) = link {
            let e = &self.result.edges[l.edge];
            let (style, _) = graph::edge_style(e);
            let name = match e.kind.as_str() {
                "hypothesis" => "hypothesis",
                "custody" => "custody",
                _ => "physical",
            };
            let mut label = t(&format!("chainAnalysis:{name}"));
            if let Some(status @ ("missing" | "conflicting" | "stale")) = e.status.as_deref() {
                label.push_str(&format!(" · {}", inspector::translated_status(status)));
            }
            let sel = Sel {
                edge: true,
                id: e.id.clone(),
            };
            let icon = if name == "hypothesis" {
                &I::GIT_BRANCH
            } else if name == "custody" {
                &I::LIST_CHECKS
            } else if self.stacked {
                &I::ARROW_DOWN
            } else {
                &I::ARROW_RIGHT
            };
            let inspect = format!("{} · {label}", t("chainAnalysis:inspect"));
            let button = row()
                .key(format!("ca-link-{side}-{i}"))
                .size(tk.r(1.75), tk.r(1.75))
                .center()
                .radius(tk.r(0.875))
                .role("button")
                .focusable(true)
                .label(inspect.clone())
                .help(inspect)
                .cursor(rune::Cursor::Pointer)
                .hover(tk.muted)
                .focus_highlight(tk.muted)
                .on_press(move |a: &mut App| select(a, sel.clone()))
                .child(ic(icon, tk.r(0.9375), graph::edge_color(tk, style)).a11y_hidden());
            shell = shell.pr(tk.r(0.375)).child(button);
        }
        shell
    }

    fn lane(&self, side: usize) -> El {
        let tk = self.tk;
        let f = self.flow;
        let links = f.visible(side);
        let total = f.links[f.current.node][side].len();
        let label = if side == 0 {
            t("chainAnalysis:flow.incoming")
        } else {
            t("chainAnalysis:flow.outgoing")
        };
        let mut top = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.25))
            .justify_between()
            .min_h(tk.r(1.75))
            .child(text(label.clone()).font(tk.txs(500.)).color(tk.muted_fg));
        if total > PER_SIDE {
            top = top.child(pager(
                tk,
                &format!("side-{side}"),
                f.current.pages[side],
                PER_SIDE,
                total,
                move |a, p| st(a).flow.current.pages[side] = p,
            ));
        } else {
            top = top.child(
                text(total.to_string())
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            );
        }
        let mut cards = col().w_full().gap(tk.r(GAP)).justify_center();
        if !self.stacked {
            cards = cards.h(self.height);
        }
        if links.is_empty() {
            cards = cards.child(
                row()
                    .w_full()
                    .center()
                    .padding(tk.r(0.75))
                    .radius(tk.r(0.75))
                    .border(1., tk.border)
                    .child(
                        text(t("chainAnalysis:flow.none"))
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            );
        }
        for (i, &link) in links.iter().enumerate() {
            cards = cards.child(self.card(link.other, Some((side, i, link))));
        }
        let lane = col()
            .min_w(0.)
            .gap(tk.r(0.5))
            .role("group")
            .label(label)
            .child(top)
            .child(cards);
        if self.stacked {
            lane.w_full()
        } else {
            lane.w(0.).grow(1.)
        }
    }
}

pub(in crate::provenance::chain) fn view(app: &App, tk: &Tk, r: &AResult, width: f32) -> El {
    let f = &app.provenance.chain.flow;
    let stacked = width < tk.r(43.);
    let count = f.links[f.current.node]
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or_default()
        .clamp(2, PER_SIDE);
    let height = tk.r((CARD + GAP) * count as f32 - GAP);
    let gutter = (width * 0.095).clamp(tk.r(2.5), tk.r(8.));
    let diagram = Diagram {
        tk,
        flow: f,
        result: r,
        hide: app.prefs.hide_sensitive(),
        height,
        stacked,
    };
    let center = diagram.card(f.current.node, None);
    let plot = if stacked {
        col()
            .w_full()
            .gap(tk.r(0.75))
            .child(diagram.lane(0))
            .child(center)
            .child(diagram.lane(1))
    } else {
        let gutter = |side| {
            col()
                .pt(tk.r(2.25))
                .child(connectors(tk, r, f.visible(side), side, gutter, height))
        };
        row()
            .w_full()
            .items_start()
            .child(diagram.lane(0))
            .child(gutter(0))
            .child(
                col()
                    .w(0.)
                    .min_w(0.)
                    .grow(0.9)
                    .pt(tk.r(2.25))
                    .child(col().w_full().h(height).justify_center().child(center)),
            )
            .child(gutter(1))
            .child(diagram.lane(1))
    };
    col()
        .w_full()
        .padding(tk.r(1.))
        .gap(tk.r(0.75))
        .fill(tk.background.mix(tk.card, 0.5))
        .child(heading(tk, f))
        .child(plot)
}
