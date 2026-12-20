//! A window onto loaded events. Canvas geometry and accessible buttons share
//! the same coordinates. A wallet rail is a guide, never a link between rows.
use rune::{Color, El, LineCap, Shape, canvas, el, row, text};

use super::super::{
    TxUi,
    model::{Flow, Row},
    style,
};
use super::index::{Activity, Column, Index};
use super::{Timeline, caption, events};
use crate::{
    app::App,
    i18n::{t, tc, tr},
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
        reveal::Reveal,
    },
};

pub(super) fn tools(tk: &Tk, h: &Timeline, index: &Index, hide: bool) -> El {
    let mut group = row()
        .key("history-tools")
        .center_y()
        .gap(tk.r(0.375))
        .flex_wrap();
    if !hide && let Some((date, name, pos)) = h.next_review(index, true) {
        let label = tc("transactions:timeline.gaps", index.gaps, &[]);
        let next = t("transactions:timeline.nextGap");
        group = group.child(
            row()
                .key("history-gap-next")
                .center_y()
                .gap(tk.r(0.375))
                .px(tk.r(0.65))
                .h(tk.r(2.))
                .radius(tk.r(1.))
                .fill(tk.warn.bg)
                .hover(tk.warn.text.alpha(0.12))
                .focus_highlight(tk.warn.text.alpha(0.12))
                .role("button")
                .cursor(rune::Cursor::Pointer)
                .focusable(true)
                .label(format!("{label} · {next}"))
                .help(next)
                .child(ui::ic(&I::LINK_2_OFF, tk.r(0.95), tk.warn.text))
                .child(text(label).font(tk.txs(600.)).color(tk.warn.text))
                .child(ui::ic(&I::CHEVRON_RIGHT, tk.r(0.85), tk.warn.text))
                .on_press(move |a: &mut App| {
                    if !a.prefs.hide_sensitive() {
                        let h = &mut a.txs.timeline;
                        h.target(date, name.clone(), pos, true);
                    }
                }),
        );
    }
    // Gap targets are a subset of review targets. Only offer a second jump
    // when it can reach something the gap button cannot.
    let showing_gaps = !hide && index.gaps > 0;
    if (!showing_gaps || index.has_other_reviews())
        && let Some((date, name, pos)) = h.next_review(index, false)
    {
        let label = t("transactions:timeline.nextReview");
        let review = if showing_gaps {
            ui::icon_button(tk, "history-review-next", &I::CIRCLE_HELP, &label)
        } else {
            button(
                tk,
                "history-review-next",
                Variant::Outline,
                Size::Sm,
                Some(&I::CIRCLE_HELP),
                &label,
                true,
            )
        };
        group = group.child(review.on_press(move |a: &mut App| {
            let h = &mut a.txs.timeline;
            h.target(date, name.clone(), pos, false);
        }));
    }
    group
}

pub(super) fn zoom_controls(tk: &Tk, h: &Timeline) -> El {
    let mut group = row().key("history-zoom").center_y().on_reveal();
    for (key, icon, label, zoom) in [
        (
            "history-fit",
            &I::MAXIMIZE_2,
            "transactions:timeline.fit",
            -1,
        ),
        (
            "history-zoom-out",
            &I::MINUS,
            "transactions:timeline.out",
            h.zoom - 1,
        ),
        (
            "history-zoom-in",
            &I::PLUS,
            "transactions:timeline.in",
            h.zoom + 1,
        ),
    ] {
        let control = ui::button::icon_button(
            tk,
            key,
            Variant::Ghost,
            tk.r(1.75),
            icon,
            tk.r(1.),
            t(label),
        );
        group = group.child(if (-1..=1).contains(&zoom) && zoom != h.zoom {
            control.on_press(move |a: &mut App| a.txs.timeline.set_zoom(zoom, None))
        } else {
            control.disabled(true).focusable(false).opacity(0.4)
        });
    }
    group
}

// Use the list's sat projection for display only. Shift the decimal point in
// text to retain all three fractional sat digits, including tiny altcoin fees.
fn units(sats: f64, asset: &str) -> String {
    let digits = format!("{:013.3}", sats.abs()).replace('.', "");
    let (a, b) = digits.split_at(digits.len() - 11);
    let whole = a.trim_start_matches('0');
    let fraction = b.trim_end_matches('0');
    let mut value = if whole.is_empty() {
        "0".to_string()
    } else {
        whole.to_owned()
    };
    if !fraction.is_empty() {
        value.push('.');
        value.push_str(fraction);
    }
    format!("{value} {asset}").trim_end().to_owned()
}

pub(super) fn amount(r: &Row, wallet: Option<&str>) -> String {
    if let Some(pair) = &r.pair {
        let leg = |side: &str| {
            let sat = pair[format!("{side}AmountSat")].as_f64()?;
            let asset = pair[format!("{side}Asset")]
                .as_str()
                .filter(|v| !v.is_empty())?;
            Some(units(sat, asset))
        };
        let [from, to] = r.wallet_legs();
        if let (Some(send), Some(receive)) = (leg("out"), leg("in")) {
            if wallet.is_none() || from == to {
                return format!("{send} → {receive}");
            }
            return if wallet == from { send } else { receive };
        }
        // Never show a transfer's fee or one leg's asset as the other leg.
        return r.flow.label();
    }
    units(r.amount_sat, &r.asset)
}

pub(super) const VISIBLE_LANES: usize = 6;

pub(super) struct Board<'a> {
    pub ui: &'a TxUi,
    pub tk: &'a Tk,
    pub hide: bool,
    pub index: &'a Index,
    pub first: usize,
    pub offset: f32,
    pub columns: &'a [Column],
    pub lanes: &'a [usize],
    pub labels: &'a [String],
    pub width: f32,
    pub label_w: f32,
    pub cell_w: f32,
    pub node_limit: f32,
}

fn glyph(flow: Flow) -> &'static rune::Icon {
    match flow {
        Flow::Incoming => &I::ARROW_DOWN_RIGHT,
        Flow::Outgoing => &I::ARROW_UP_RIGHT,
        Flow::Transfer => &I::ARROW_RIGHT,
        _ => &I::ARROW_RIGHT_LEFT,
    }
}

// One routing channel to the left of each card, with a different
// offset per lane. Line ends stay out of neighboring transaction cards.
fn edge(start: f32, finish: f32, offset: f32, color: Color, unit: f32) -> El {
    // Keep each stroke inside its own narrow canvas. Its origin is the
    // owning cell's top left, even for an arrow coming from the upper band.
    let pad = 5. * unit;
    let top = start.min(finish) - pad;
    let (y, v) = (start - top, finish - top);
    let via = 2. * unit;
    let x = offset + via;
    let bend = 4. * unit;
    let direction = (v - y).signum();
    let mut pts = vec![[x, y], [via + bend, y]];
    for n in 1..=6 {
        let angle = n as f32 * std::f32::consts::FRAC_PI_2 / 6.;
        pts.push([
            via + bend * (1. - angle.sin()),
            y + direction * bend * (1. - angle.cos()),
        ]);
    }
    for n in 0..=6 {
        let angle = n as f32 * std::f32::consts::FRAC_PI_2 / 6.;
        pts.push([
            via + bend * (1. - angle.cos()),
            v - direction * bend * (1. - angle.sin()),
        ]);
    }
    let size = 7. * unit;
    pts.push([x - size * 0.5, v]);
    let shape = Shape::new()
        .stroke_with(pts, false, 2. * unit, LineCap::Butt, color)
        .fill(
            vec![
                [x, v],
                [x - size, v - size * 0.6],
                [x - size, v + size * 0.6],
            ],
            color,
        );
    canvas(shape)
        .absolute(-x, top)
        .size(x, (finish - start).abs() + 2. * pad)
        .inert()
}

impl Board<'_> {
    // Reserve room for every visible principal, including swap legs. A long
    // amount widens the existing scroll region instead of dropping digits.
    pub fn fit_amounts(&mut self) {
        if self.hide {
            return;
        }
        for column in self.columns {
            for &lane in self.lanes {
                if let Some(activity) = column.lanes.get(&lane) {
                    let value = amount(
                        &self.ui.timeline.rows(self.ui)[self.preview(activity)],
                        Some(&self.index.wallets[lane]),
                    );
                    let width = ui::table::text_width(&value, self.tk.txs(600.));
                    let needed = width + self.tk.r(0.75) + 2.;
                    self.node_limit = self.node_limit.max(needed);
                    self.cell_w = self.cell_w.max(needed + self.tk.r(1.75));
                }
            }
        }
    }

    // Surface missing history even if a routine payment came first. Every
    // arrow, caption and local jump must refer to the same displayed event.
    fn preview(&self, activity: &Activity) -> usize {
        activity.rows[if self.hide || activity.rows.len() == 1 {
            0
        } else {
            activity.first_gap.unwrap_or(0)
        }]
    }

    fn wallet(&self, lane: usize) -> String {
        if self.hide {
            tr(
                "transactions:timeline.wallet",
                &[("n", &(lane + 1).to_string())],
            )
        } else {
            self.index.wallets[lane].clone()
        }
    }

    fn selected(&self, column: &Column, lane: usize) -> bool {
        self.ui
            .timeline
            .selected
            .as_ref()
            .is_some_and(|(slot, name)| *slot == column.slot && *name == self.index.wallets[lane])
    }

    // A group spans two lanes only when both show the very same observed
    // movement. A shared wallet, candidate or hidden row in a stack is not a link.
    fn peer(&self, column: &Column, lane: usize, id: usize) -> Option<usize> {
        let r = &self.ui.timeline.rows(self.ui)[id];
        if !matches!(r.pair.as_ref()?["type"].as_str(), Some("transfer" | "swap")) {
            return None;
        }
        let [Some(a), Some(b)] = r.wallet_legs() else {
            return None;
        };
        let peer = if a == self.index.wallets[lane] { b } else { a };
        self.lanes.iter().position(|&other| {
            lane != other
                && self.index.wallets[other] == peer
                && column
                    .lanes
                    .get(&other)
                    .is_some_and(|cell| self.preview(cell) == id)
        })
    }

    fn group(&self, col: usize, lane: usize) -> String {
        format!("history-movement-{}-{lane}", self.first + col)
    }

    fn node(
        &self,
        activity: &Activity,
        lane: usize,
        col: usize,
        heading: &str,
        width: f32,
        pinned: bool,
    ) -> El {
        let tk = self.tk;
        let r = &self.ui.timeline.rows(self.ui)[self.preview(activity)];
        let gap = !self.hide && activity.first_gap.is_some();
        let pos = if gap {
            activity.first_gap.unwrap_or(0)
        } else {
            0
        };
        let wallet = &self.index.wallets[lane];
        let column = &self.columns[col];
        let selected = self.selected(column, lane);
        let date = column.slot;
        let tone = style::flow_chip(tk, r.flow);
        let name = wallet.clone();
        let top = if self.hide {
            r.flow.label()
        } else {
            amount(r, Some(wallet))
        };
        let bottom = if gap {
            t("transactions:timeline.gap")
        } else if self.hide {
            r.status.label()
        } else if r.pair.is_some() {
            let [from, to] = r.wallet_legs();
            match (from, to) {
                (Some(a), Some(b)) if a != b => {
                    if a == wallet {
                        format!("→ {b}")
                    } else {
                        format!("{a} →")
                    }
                }
                _ => r.flow.label(),
            }
        } else {
            r.classification(r.flow).unwrap_or_else(|| r.flow.label())
        };
        let mut parts = vec![
            heading.to_owned(),
            top.clone(),
            bottom.clone(),
            tc("transactions:timeline.events", activity.total, &[]),
        ];
        parts.extend(activity.kinds().map(Flow::label));
        if activity.review {
            parts.push(t("transactions:status.review"))
        }
        let more = activity.total - 1;
        let detail = if more > 0 && !gap {
            tc("transactions:timeline.more", more, &[])
        } else {
            bottom
        };
        let mut footer = row().center_y().gap(tk.r(0.25)).w_full().child(
            text(detail.clone())
                .font(tk.txs(500.))
                .color(if gap { tk.warn.text } else { tk.fg })
                .grow(1.)
                .min_w(0.)
                .truncate()
                .help_when_truncated(detail),
        );
        if gap && more > 0 {
            footer = footer.child(
                text(format!("+{}", activity.total - 1))
                    .font(tk.txs(600.))
                    .color(tk.fg),
            );
        }
        if activity.review {
            footer = footer.child(ui::ic(
                if gap {
                    &I::LINK_2_OFF
                } else {
                    &I::TRIANGLE_ALERT
                },
                tk.r(0.875),
                tk.warn.text,
            ));
        }
        let icon_fits = ui::table::text_width(&top, tk.txs(600.)) + tk.r(1.875) <= width;
        let resting = if pinned { 0.12 } else { 0.036 };
        let node = rune::col()
            .key(format!("history-cell-{lane}-{}", self.first + col))
            .px(tk.r(0.375))
            .justify_center()
            .gap(tk.r(0.25))
            .fill(if gap {
                tk.warn.bg
            } else {
                tk.card.mix(tone.fg, resting)
            })
            .border(
                if selected { 2. } else { 1. },
                if selected {
                    tk.primary
                } else if gap {
                    tk.warn.text
                } else if pinned {
                    tone.fg
                } else if self.ui.timeline.selected.is_some() && !activity.review {
                    tone.fg.alpha(0.22)
                } else {
                    tone.fg.alpha(0.42)
                },
            )
            .radius(tk.r(0.625))
            .role("button")
            .focusable(true)
            .checked(selected)
            .cursor(rune::Cursor::Pointer)
            .label(parts.join(" · "))
            .on_press(move |a: &mut App| {
                a.txs.timeline.toggle_cell(date, &name, pos);
            })
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.25))
                    .center_y()
                    .children(icon_fits.then(|| ui::ic(glyph(r.flow), tk.r(0.875), tone.fg)))
                    .child(
                        text(top.clone())
                            .font(tk.txs(600.))
                            .color(tone.fg)
                            .grow(1.)
                            .min_w(0.),
                    ),
            )
            .child(footer);
        if gap || pinned {
            node.hover(tone.fg.alpha(0.04))
                .focus_highlight(tone.fg.alpha(0.04))
        } else {
            let node = node
                .hover_fill(tk.card.mix(tone.fg, 0.12))
                .hover_border(tone.fg);
            if activity.review {
                node
            } else {
                node.group_border(tone.fg.alpha(0.22))
            }
        }
    }

    pub fn render(&self) -> (El, Option<El>) {
        let tk = self.tk;
        let unit = tk.r(1. / 16.);
        let pitch = tk.r(4.5);
        let band = tk.r(2.4);
        let header = tk.r(2.4);
        let top = header + band;
        let bottom = top + self.lanes.len() as f32 * pitch;
        let height = bottom + band;
        let lane_y = |i: usize| top + (i as f32 + 0.5) * pitch;
        let mut plot = el()
            .size(self.width, height)
            .fill(tk.card)
            .clip_rounded(tk.r(0.75));
        let mut shape = Shape::new();
        let mut labels = vec![];
        let mut overlays = vec![];
        let mut highlights = vec![];
        let mut details = None;
        for y in
            std::iter::once(header).chain((0..=self.lanes.len()).map(|n| top + n as f32 * pitch))
        {
            shape = shape.stroke_with(
                vec![[0., y], [self.width, y]],
                false,
                unit,
                LineCap::Butt,
                tk.border,
            );
        }
        for (i, &lane) in self.lanes.iter().enumerate() {
            let y = lane_y(i);
            let name = self.wallet(lane);

            labels.push(
                row()
                    .center_y()
                    .gap(tk.r(0.35))
                    .absolute(tk.r(0.65), y - tk.r(1.))
                    .size(self.label_w - tk.r(0.75), tk.r(2.))
                    .child(ui::ic(&I::WALLET, tk.r(1.), tk.muted_fg))
                    .child(
                        text(name.clone())
                            .font(tk.tsm(600.))
                            .color(tk.fg)
                            .truncate_middle()
                            .min_w(0.)
                            .shrink()
                            .help_when_truncated(name),
                    ),
            );
        }
        for (y, key) in [
            (0., "transactions:timeline.wallets"),
            (header, "transactions:timeline.sources"),
            (bottom, "transactions:timeline.destinations"),
        ] {
            labels.push(
                row()
                    .center_y()
                    .absolute(tk.r(0.65), y)
                    .size(
                        self.label_w - tk.r(0.7),
                        if y == 0. { header } else { band },
                    )
                    .child(caption(tk, t(key)).shrink().truncate()),
            );
        }
        for (c, column) in self.columns.iter().enumerate() {
            let left = self.cell_w * c as f32 - self.offset;
            let x = left + tk.r(1.45);
            let w = (self.cell_w - tk.r(1.75)).min(self.node_limit);
            let x = x + (self.cell_w - tk.r(1.75) - w) * 0.5;
            let mut inlets = vec![];
            let mut outlets = vec![];
            let date = &self.labels[c];
            overlays.push(
                row().center().absolute(x, 0.).size(w, header).child(
                    text(date.clone())
                        .font(tk.txs(600.))
                        .color(tk.fg)
                        .truncate()
                        .shrink()
                        .help_when_truncated(date.clone()),
                ),
            );
            for (i, &lane) in self.lanes.iter().enumerate() {
                let y = lane_y(i);
                let Some(activity) = column.lanes.get(&lane) else {
                    let start = (self.label_w + x).max(self.label_w);
                    let end = (self.label_w + x + w).min(self.width);
                    if start < end {
                        shape = shape.stroke_with(
                            vec![[start, y], [end, y]],
                            false,
                            unit,
                            LineCap::Butt,
                            tk.border,
                        );
                    }
                    continue;
                };
                let heading = format!("{} · {date}", self.wallet(lane));
                if self.selected(column, lane) {
                    details = Some(events(self.ui, tk, activity, &heading, self.hide));
                }
                let id = self.preview(activity);
                let r = &self.ui.timeline.rows(self.ui)[id];
                let peer = self.peer(column, lane, id);
                let pinned = self.selected(column, lane)
                    || peer.is_some_and(|j| self.selected(column, self.lanes[j]));
                let owner = peer.map_or(lane, |j| self.lanes[j].min(lane));
                let tone = style::flow_chip(tk, r.flow).fg;
                let half = tk.r(1.875);
                let track = (9. + (i % 5) as f32 * 3.) * unit;
                let path = if r.pair.is_some() {
                    peer.filter(|_| r.wallet_legs()[0] == Some(self.index.wallets[lane].as_str()))
                        .map(|j| (half, half + lane_y(j) - y))
                } else if r.flow == Flow::Incoming {
                    inlets.push((i, r));
                    Some((half + header + band / 2. - y, half))
                } else if r.flow == Flow::Outgoing && r.tx_type != "Fee" {
                    outlets.push((i, r));
                    Some((half, half + bottom + band / 2. - y))
                } else {
                    None
                };
                // Only paint changes while exploring. Each peer lights its
                // own wallet label, even if the pointer is on the other leg.
                let wallet = el()
                    .key(format!("history-wallet-{lane}-{}", self.first + c))
                    .size(self.label_w - tk.r(0.5), tk.r(2.))
                    .radius(tk.r(0.5))
                    .fill(tone.alpha(0.12))
                    .inert();
                let movement = self.group(c, owner);
                let left = tk.r(0.25);
                let top = y - tk.r(1.);
                highlights.push(if pinned {
                    wallet.absolute(left, top)
                } else {
                    ui::reveal::overlay(movement.clone(), left, top, wallet)
                });
                let mut cell = el()
                    .key(format!("history-trace-{lane}-{}", self.first + c))
                    .absolute(x, y - half)
                    .size(w, 2. * half)
                    .reveal_shared(movement.clone());
                if let Some((from, to)) = path {
                    let line = edge(from, to, track, tone, unit)
                        .key(format!("history-path-{lane}-{}", self.first + c));
                    cell = cell.child(if pinned { line } else { line.reveal_hint() });
                }
                // The board group quiets borders only while a cell is active.
                // Its own movement's hover overrides that, including at the peer.
                let node = self
                    .node(activity, lane, c, &heading, w, pinned)
                    .size(w, 2. * half)
                    .reveal_shared(movement);
                overlays.push(
                    cell.child(
                        el().size(w, 2. * half)
                            .reveal_shared("history-active")
                            .child(node),
                    ),
                );
            }
            for (list, incoming, cy) in [
                (inlets, true, header + band / 2.),
                (outlets, false, bottom + band / 2.),
            ] {
                if list.is_empty() {
                    continue;
                }
                let tone = style::flow_chip(
                    tk,
                    if incoming {
                        Flow::Incoming
                    } else {
                        Flow::Outgoing
                    },
                );
                let r = list[0].1;
                let unknown = !self.hide && list.len() == 1 && r.counterparty.trim().is_empty();
                let title = if self.hide || list.len() > 1 {
                    tc("transactions:workbench.meta.txCount", list.len(), &[])
                } else if unknown {
                    t("transactions:timeline.unlabelled")
                } else {
                    r.counterparty.clone()
                };
                let color = if unknown { tk.warn.text } else { tone.fg };
                let chip = row()
                    .center()
                    .gap(tk.r(0.25))
                    .absolute(x, cy - tk.r(0.875))
                    .size(w, tk.r(1.75))
                    .px(tk.r(0.4))
                    .fill(color.alpha(0.09))
                    .radius(tk.r(1.))
                    .child(ui::ic(
                        if unknown {
                            &I::CIRCLE_HELP
                        } else {
                            glyph(r.flow)
                        },
                        tk.r(0.875),
                        color,
                    ))
                    .child(
                        text(title.clone())
                            .font(tk.txs(500.))
                            .color(color)
                            .truncate()
                            .shrink()
                            .help_when_truncated(title.clone()),
                    );
                // Keep selecting a source local. Opening the existing editor
                // is a separate, explicit action on the chosen transaction.
                let chip = if list.len() == 1 {
                    let lane = self.lanes[list[0].0];
                    let direction = t(if incoming {
                        "transactions:timeline.sources"
                    } else {
                        "transactions:timeline.destinations"
                    });
                    let name = self.index.wallets[lane].clone();
                    let slot = column.slot;
                    let selected = self.selected(column, lane);
                    let pos = if self.hide {
                        0
                    } else {
                        column.lanes[&lane].first_gap.unwrap_or(0)
                    };
                    let label = format!("{direction} · {title} · {} · {date}", self.wallet(lane));
                    chip.key(format!("history-end-{}-{lane}", self.first + c))
                        .reveal_shared(self.group(c, lane))
                        .role("button")
                        .focusable(true)
                        .checked(selected)
                        .label(label)
                        .cursor(rune::Cursor::Pointer)
                        .fill(color.alpha(if selected { 0.18 } else { 0.09 }))
                        .hover_fill(color.alpha(0.18))
                        .on_press(move |a: &mut App| {
                            a.txs.timeline.toggle_cell(slot, &name, pos);
                        })
                } else {
                    chip
                };
                overlays.push(chip);
            }
        }
        plot = plot
            .child(
                canvas(shape)
                    .absolute(0., 0.)
                    .size(self.width, height)
                    .inert(),
            )
            .child(
                el().absolute(self.label_w, 0.)
                    .size(self.width - self.label_w, height)
                    .clip_rounded(0.)
                    .children(overlays),
            )
            .children(highlights)
            .children(labels);
        // Keep the detail pane reachable with many wallets. Reveal the
        // selected lane when a gap jump lands outside the current viewport.
        let limit = top + VISIBLE_LANES as f32 * pitch + band;
        if self.lanes.len() > VISIBLE_LANES {
            if let Some((_, name)) = &self.ui.timeline.selected
                && let Some(lane) = self
                    .lanes
                    .iter()
                    .position(|&i| self.index.wallets[i] == *name)
            {
                plot = plot.child(
                    el().key(format!("history-lane-anchor-{lane}"))
                        .size(0., 0.)
                        .absolute(0., 0.)
                        .on_mount(move |_: &mut App, tx| {
                            tx.scroll_to_instant(
                                "history-wallet-scroll",
                                0.,
                                (top + (lane as f32 + 0.5) * pitch - limit / 2.).max(0.),
                            );
                        }),
                );
            }
            plot = rune::col().w_full().child(
                rune::col()
                    .key("history-wallet-scroll")
                    .w_full()
                    .h(limit)
                    .role("region")
                    .label(t("transactions:timeline.wallets"))
                    .focusable(true)
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .child(plot),
            );
        }
        (plot, details)
    }
}
