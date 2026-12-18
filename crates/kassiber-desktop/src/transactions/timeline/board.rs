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
    },
};

pub(super) fn tools(tk: &Tk, h: &Timeline, index: &Index) -> El {
    let mut group = row().center_y().gap(tk.r(0.375)).flex_wrap();
    if let Some((date, name, page)) = index.next_review(h.selected.as_ref(), h.event_page) {
        group = group.child(
            button(
                tk,
                "history-review-next",
                Variant::Outline,
                Size::Sm,
                Some(&I::CIRCLE_HELP),
                &t("transactions:timeline.nextReview"),
                true,
            )
            .on_press(move |a: &mut App| {
                let h = &mut a.txs.timeline;
                h.select(date, name.clone());
                h.event_page = page;
            }),
        );
    }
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
            Variant::Outline,
            tk.r(2.),
            icon,
            tk.r(1.),
            t(label),
        );
        group = group.child(if (-1..=1).contains(&zoom) && zoom != h.zoom {
            control.on_press(move |a: &mut App| a.txs.timeline.zoom = zoom)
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

pub(super) struct Board<'a> {
    pub ui: &'a TxUi,
    pub tk: &'a Tk,
    pub hide: bool,
    pub index: &'a Index,
    pub first: usize,
    pub columns: &'a [Column],
    pub lanes: &'a [usize],
    pub labels: &'a [String],
    pub width: f32,
    pub label_w: f32,
    pub cell_w: f32,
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
fn edge(
    mut shape: Shape,
    start: [f32; 2],
    finish: [f32; 2],
    via: f32,
    color: Color,
    unit: f32,
) -> Shape {
    let [x, y] = start;
    let [u, v] = finish;
    let bend = (4. * unit).min(x - via).min(u - via);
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
    let size = (u - via).min(7. * unit);
    pts.push([u - size * 0.5, v]);
    shape = shape.stroke_with(pts, false, 1.65 * unit, LineCap::Butt, color.alpha(0.8));
    shape.fill(
        vec![
            [u, v],
            [u - size, v - size * 0.6],
            [u - size, v + size * 0.6],
        ],
        color,
    )
}

impl Board<'_> {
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

    fn node(&self, activity: &Activity, lane: usize, col: usize, heading: &str) -> El {
        let tk = self.tk;
        let r = &self.ui.rows[activity.rows[0]];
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
        let bottom = if self.hide {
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
            tc("transactions:timeline.events", activity.rows.len(), &[]),
        ];
        parts.extend(activity.kinds().map(Flow::label));
        if activity.review {
            parts.push(t("transactions:status.review"))
        }
        let mut footer = row().center_y().gap(tk.r(0.25)).w_full().child(
            text(bottom)
                .font(tk.txs(500.))
                .color(tk.fg)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        );
        if activity.rows.len() > 1 {
            footer = footer.child(
                text(format!("+{}", activity.rows.len() - 1))
                    .font(tk.txs(600.))
                    .color(tk.fg),
            );
        }
        if activity.review {
            footer = footer.child(ui::ic(&I::TRIANGLE_ALERT, tk.r(0.875), tk.warn.text));
        }
        rune::col()
            .key(format!("history-cell-{lane}-{}", self.first + col))
            .padding(tk.r(0.5))
            .justify_center()
            .gap(tk.r(0.25))
            .fill(tk.card.mix(tone.fg, if selected { 0.065 } else { 0.036 }))
            .hover(tone.fg.alpha(0.03))
            .focus_highlight(tone.fg.alpha(0.03))
            .border(
                if selected { 2. } else { 1. },
                if selected {
                    tk.primary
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
            .on_press(move |a: &mut App| a.txs.timeline.select(date, name.clone()))
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.25))
                    .center_y()
                    .child(ui::ic(glyph(r.flow), tk.r(0.875), tone.fg))
                    .child(
                        text(top.clone())
                            .font(tk.txs(600.))
                            .color(tone.fg)
                            .grow(1.)
                            .min_w(0.)
                            .truncate()
                            .help_when_truncated(top),
                    ),
            )
            .child(footer)
    }

    pub fn render(&self) -> (El, Option<El>) {
        let tk = self.tk;
        let unit = tk.r(1. / 16.);
        let pitch = tk.r(5.25);
        let band = tk.r(3.);
        let header = tk.r(2.4);
        let top = header + band;
        let bottom = top + self.lanes.len() as f32 * pitch;
        let height = bottom + band;
        let lane_y = |i: usize| top + (i as f32 + 0.5) * pitch;
        let mut plot = el()
            .size(self.width, height)
            .fill(tk.background)
            .clip_rounded(tk.r(0.75));
        let mut shape = Shape::new();
        let mut overlays = vec![];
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

            overlays.push(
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
            overlays.push(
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
            let left = self.label_w + self.cell_w * c as f32;
            let x = left + tk.r(1.45);
            let w = (self.cell_w - tk.r(1.75)).min(tk.r(17.));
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
                    shape = shape.stroke_with(
                        vec![[x, y], [x + w, y]],
                        false,
                        unit,
                        LineCap::Butt,
                        tk.border,
                    );
                    continue;
                };
                let heading = format!("{} · {date}", self.wallet(lane));
                if self.selected(column, lane) {
                    details = Some(events(self.ui, tk, activity, &heading, self.hide));
                }
                overlays.push(
                    self.node(activity, lane, c, &heading)
                        .absolute(x, y - tk.r(1.875))
                        .size(w, tk.r(3.75)),
                );
                let id = activity.rows[0];
                let r = &self.ui.rows[id];
                let track = x - (9. + i as f32 * 3.) * unit;
                if let Some(pair) = &r.pair {
                    // Same displayed reference in both lanes only. Descriptions,
                    // equal amounts and candidate pairs cannot establish this link.
                    if matches!(pair["type"].as_str(), Some("transfer" | "swap"))
                        && let [Some(a), Some(b)] = r.wallet_legs()
                        && a == self.index.wallets[lane]
                        && a != b
                        && let Some(j) = self.lanes.iter().position(|&other| {
                            self.index.wallets[other] == b
                                && column.lanes.get(&other).is_some_and(|d| d.rows[0] == id)
                        })
                    {
                        shape = edge(
                            shape,
                            [x, y],
                            [x, lane_y(j)],
                            track,
                            style::flow_chip(tk, r.flow).fg,
                            unit,
                        );
                    }
                } else if r.flow == Flow::Incoming {
                    inlets.push((i, r));
                } else if r.flow == Flow::Outgoing && r.tx_type != "Fee" {
                    outlets.push((i, r));
                }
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
                for &(i, _) in &list {
                    let p = [x, lane_y(i)];
                    let q = [x, cy];
                    let (start, end) = if incoming { (q, p) } else { (p, q) };
                    shape = edge(
                        shape,
                        start,
                        end,
                        x - (9. + i as f32 * 3.) * unit,
                        tone.fg,
                        unit,
                    );
                }
                let r = list[0].1;
                let unknown = !self.hide && list.len() == 1 && r.counterparty.trim().is_empty();
                let title = if self.hide || list.len() > 1 {
                    tc("transactions:timeline.events", list.len(), &[])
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
                    let label = format!("{direction} · {title} · {} · {date}", self.wallet(lane));
                    chip.key(format!("history-end-{}-{lane}", self.first + c))
                        .role("button")
                        .focusable(true)
                        .label(label)
                        .cursor(rune::Cursor::Pointer)
                        .hover(tk.row_hover)
                        .focus_highlight(tk.row_active)
                        .on_press(move |a: &mut App| a.txs.timeline.select(slot, name.clone()))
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
            .children(overlays);
        (plot, details)
    }
}
