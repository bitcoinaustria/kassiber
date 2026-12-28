//! A window onto loaded events. Canvas geometry and accessible buttons share
//! the same coordinates. A wallet rail is a guide, never a link between rows.
mod fold;
pub(in crate::transactions) use fold::Fold;
mod links;
mod loans;
pub(super) use links::Void;
use links::{Cell, Link};
use rune::{Color, El, LineCap, Shape, canvas, el, row, text};

use super::super::{
    TxUi,
    model::{Flow, Row},
    style,
};
use super::index::{Activity, Column, Goal, Index};
use super::{Timeline, answer, caption, events};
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

pub(super) fn tools(tk: &Tk, ui: &TxUi, index: &Index, hide: bool) -> El {
    let h = &ui.timeline;
    let mut group = row()
        .key("history-tools")
        .center_y()
        .gap(tk.r(0.375))
        .flex_wrap();
    // One way in for everything that is missing: a link between two wallets,
    // a whole wallet, or the history before a sale.
    let (matches, missing) = answer::open_gaps(ui, index);
    if !hide && matches + missing > 0 {
        let label = if missing > 0 {
            tc("transactions:timeline.gaps", matches + missing, &[])
        } else {
            tc("transactions:timeline.answer.matches", matches, &[])
        };
        let next = t("transactions:timeline.nextGap");
        let (glyph, ink, fill) = if missing > 0 {
            (&I::LINK_2_OFF, tk.warn.text, tk.warn.bg)
        } else {
            (&I::ARROW_RIGHT_LEFT, tk.fg, ui::button::soft_fill(tk))
        };
        group = group.child(
            row()
                .key("history-gap-next")
                .center_y()
                .gap(tk.r(0.375))
                .px(tk.r(0.65))
                .h(tk.r(2.))
                .radius(tk.r(1.))
                .fill(fill)
                .hover(ink.alpha(0.12))
                .focus_highlight(ink.alpha(0.12))
                .role("button")
                .cursor(rune::Cursor::Pointer)
                .focusable(true)
                .label(format!("{label} · {next}"))
                .help(next)
                .child(ui::ic(glyph, tk.r(0.95), ink))
                .child(text(label).font(tk.txs(600.)).color(ink))
                .child(ui::ic(&I::CHEVRON_RIGHT, tk.r(0.85), ink))
                .on_press(answer::next_gap),
        );
    }
    if !hide && index.questions > 0 {
        let label = tc("transactions:timeline.answer.unnamed", index.questions, &[]);
        group = group.child(
            ui::icon_button(tk, "history-question-next", &I::TAG, &label)
                .on_press(|a: &mut App| answer::walk(a, Goal::Question)),
        );
    }
    // Gap targets are a subset of review targets. Only offer a second jump
    // when it can reach something the gap button cannot.
    let showing_gaps = !hide && index.gaps > 0;
    if (!showing_gaps || index.has_other_reviews())
        && let Some((date, name, pos)) = h.next_review(index, Goal::Review)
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
            h.target(date, name.clone(), pos, Goal::Review);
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
            super::MIN_ZOOM,
        ),
        (
            "history-zoom-out",
            &I::MINUS,
            "transactions:timeline.out",
            (h.zoom - super::ZOOM_STEP).max(super::MIN_ZOOM),
        ),
        (
            "history-zoom-in",
            &I::PLUS,
            "transactions:timeline.in",
            (h.zoom + super::ZOOM_STEP).min(super::MAX_ZOOM),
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
        group = group.child(if zoom != h.zoom {
            control.on_press(move |a: &mut App| a.txs.timeline.set_zoom(zoom, None))
        } else {
            control.disabled(true).focusable(false).opacity(0.4)
        });
    }
    group
}

// Use the list's sat projection for display only. Shift the decimal point in
// text to retain all three fractional sat digits, including tiny altcoin fees.
pub(super) fn units(sats: f64, asset: &str) -> String {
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
    format!("{} {asset}", crate::format::decimal_input(&value))
        .trim_end()
        .to_owned()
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

/// How much of a card its row has room for.
#[derive(Clone, Copy, PartialEq)]
enum Face {
    Line,
    Footer,
    Full,
}

pub(super) struct Board<'a> {
    pub ui: &'a TxUi,
    pub tk: &'a Tk,
    pub hide: bool,
    pub show_loans: bool,
    pub index: &'a Index,
    pub span: super::overview::Span,
    pub first: usize,
    pub offset: f32,
    pub columns: &'a [Column],
    pub lanes: &'a [usize],
    pub labels: &'a [String],
    pub width: f32,
    pub label_w: f32,
    pub cell_w: f32,
    pub node_limit: f32,
    pub voids: Vec<Void>,
}

fn glyph(flow: Flow) -> &'static rune::Icon {
    match flow {
        Flow::Incoming => &I::ARROW_DOWN_RIGHT,
        Flow::Outgoing => &I::ARROW_UP_RIGHT,
        Flow::Transfer => &I::ARROW_RIGHT,
        _ => &I::ARROW_RIGHT_LEFT,
    }
}

/// Tells the arrows of one payment apart.
fn part(n: usize) -> String {
    if n == 0 {
        String::new()
    } else {
        format!("-{n}")
    }
}

// One routing channel to the left of each card, with a different
// offset per lane. Line ends stay out of neighboring transaction cards.
fn edge(start: f32, finish: f32, offset: f32, color: Color, unit: f32, dashed: bool) -> El {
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
    let shape = arrow(pts, [x, v], color, unit, dashed);
    canvas(shape)
        .absolute(-x, top)
        .size(x, (finish - start).abs() + 2. * pad)
        .inert()
}

fn arrow(pts: Vec<[f32; 2]>, [x, y]: [f32; 2], color: Color, unit: f32, dashed: bool) -> Shape {
    let mut shape = Shape::new();
    if dashed {
        // Bound the stroke count for very tall boards.
        let step = (pts
            .windows(2)
            .map(|p| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]))
            .sum::<f32>()
            / 2048.)
            .max(unit);
        for dash in ui::reveal::dashes(&pts, 5. * step, 4. * step) {
            shape = shape.stroke_with(dash, false, 2. * unit, LineCap::Butt, color);
        }
    } else {
        shape = shape.stroke_with(pts, false, 2. * unit, LineCap::Butt, color);
    }
    let size = 7. * unit;
    shape.fill(
        vec![
            [x, y],
            [x - size, y - size * 0.6],
            [x - size, y + size * 0.6],
        ],
        color,
    )
}

// A label is display text only. Keep the original value for matching and selection.
fn display_name(name: &str) -> String {
    if name.trim().is_empty() {
        return t("transactions:fallback.unassignedWallet");
    }
    if name.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\t']) {
        name.replace(['\n', '\r', '\u{2028}', '\u{2029}'], " ↵ ")
            .replace('\t', " ")
    } else {
        name.to_owned()
    }
}

// Sorted neighbours suffice to find the longest common prefix. Start the
// second line at the distinguishing word, or grapheme for an unbroken ID.
fn name_split<'a>(name: &str, neighbours: impl Iterator<Item = &'a str>) -> Option<usize> {
    use rune::text::segmenter::graphemes;
    let shared = neighbours
        .map(|other| {
            graphemes(name)
                .zip(graphemes(other))
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len())
                .sum::<usize>()
        })
        .max()?;
    let prefix = &name[..shared];
    if shared == name.len() || prefix.chars().count() < 5 {
        return None;
    }
    let word = prefix.rsplit(char::is_whitespace).next()?;
    let split = if word.chars().count() <= 4 && word.len() < shared {
        shared - word.len()
    } else {
        shared
    };
    (split > 0 && !name[split..].trim().is_empty()).then_some(split)
}

/// The band of payments from and to elsewhere, above and below the wallets.
fn band(tk: &Tk) -> f32 {
    tk.r(2.625)
}

/// The date axis.
fn header(tk: &Tk) -> f32 {
    tk.r(2.25)
}

/// The least height at which a wallet's cards stay readable.
fn min_pitch(tk: &Tk, zoom: f32) -> f32 {
    tk.r(4. + zoom)
}

/// The height for wallet rows, with or without the space the selected events need.
fn room(ui: &TxUi, tk: &Tk, hide: bool, details: bool) -> f32 {
    // Measure from the page origin, independent of the page's scroll offset.
    // Leave the navigator and the first few selected events within reach.
    let available = match (
        rune::memo::layout_size("app-main"),
        rune::memo::layout("txs-page"),
        rune::memo::layout(super::GRID),
    ) {
        (Some([_, h]), Some([_, page, ..]), Some([_, grid, ..])) => h - (grid - page),
        _ => tk.r(42.),
    };
    // A short selection needs its heading and actual rows. Reserve a
    // little more for a recovery action, and cap long lists at four rows.
    let selected = ui.timeline.activity().filter(|_| details);
    let details_h = selected.map_or(0., |activity| {
        let recovery = usize::from(!hide && activity.first_gap.is_some());
        let rows = (activity.total.min(4) + recovery).min(4);
        tk.r(3. + 2.25 * rows as f32)
    });
    (available - header(tk) - 2. * band(tk) - tk.r(6.) - details_h).max(2. * min_pitch(tk, 0.))
}

/// Rows for possibly missing wallets, kept while the history has such a gap.
fn gap_lanes(ui: &TxUi, index: &Index, hide: bool) -> usize {
    usize::from(!hide && (index.missing > 0 || !super::paths::detours(ui).is_empty()))
}

/// Whether every wallet of the selection has room for a row of its own. With
/// more of them the board shows those of its dates, and scrolls.
pub(super) fn steady(ui: &TxUi, tk: &Tk, index: &Index, hide: bool) -> bool {
    let rows = index.wallets.len() + gap_lanes(ui, index, hide);
    rows as f32 * min_pitch(tk, 0.) <= room(ui, tk, hide, false)
}

impl Board<'_> {
    fn summary(&self) -> bool {
        self.ui.timeline.zoom < -0.25
    }

    fn detailed(&self) -> bool {
        self.ui.timeline.zoom >= 0.75
    }

    fn value_font(&self) -> rune::TextStyle {
        if self.detailed() {
            self.tk.txs(600.)
        } else {
            self.tk.t2xs(550.)
        }
    }

    fn gutter(&self) -> f32 {
        self.tk.r(if self.detailed() { 1.75 } else { 1.25 })
    }

    fn card_w(&self) -> f32 {
        (self.cell_w - self.gutter()).min(self.node_limit)
    }

    fn card_x(&self, col: usize) -> f32 {
        self.cell_w * col as f32 - self.offset
            + self.gutter() * (23. / 28.)
            + (self.cell_w - self.gutter() - self.card_w()) * 0.5
    }

    fn padding(&self) -> f32 {
        self.tk.r(if self.detailed() { 0.375 } else { 0.25 })
    }

    fn amount_font(&self, value: &str, width: f32) -> rune::TextStyle {
        let font = self.value_font();
        if !self.detailed() && ui::table::text_width(value, font) + 2. * self.padding() + 1. > width
        {
            self.tk.t3xs(550.)
        } else {
            font
        }
    }

    // Reserve room for every visible principal, including swap legs. A long
    // amount widens the existing scroll region instead of dropping digits.
    pub fn fit_amounts(&mut self) {
        let summary = self.summary();
        if self.hide && !summary {
            return;
        }
        for column in self.columns {
            for &lane in self.lanes {
                if let Some(activity) = column.lanes.get(&lane) {
                    let value = if summary {
                        tc("transactions:workbench.meta.txCount", activity.total, &[])
                    } else {
                        amount(
                            self.preview(column, lane, activity),
                            Some(&self.index.wallets[lane]),
                        )
                    };
                    let icon = if summary && self.flag(activity).is_some() {
                        self.tk.r(1.)
                    } else {
                        0.
                    };
                    let font = self.amount_font(&value, self.cell_w - self.gutter() - icon);
                    let needed =
                        ui::table::text_width(&value, font) + 2. * self.padding() + 1. + icon;
                    self.node_limit = self.node_limit.max(needed);
                    self.cell_w = self.cell_w.max(needed + self.gutter());
                }
            }
        }
    }

    // Surface missing history even if a routine payment came first. Every
    // arrow, caption and local jump must refer to the same displayed event.
    // While a question is open, its own payment stands for the period.
    fn preview(&self, column: &Column, lane: usize, activity: &Activity) -> &Row {
        if !self.hide
            && let Some(row) = self
                .ui
                .answers
                .asking(column.slot, &self.index.wallets[lane])
        {
            return row;
        }
        let at = if self.hide || activity.rows.len() == 1 {
            0
        } else {
            activity.shown()
        };
        &self.ui.timeline.rows(self.ui)[activity.rows[at]]
    }

    fn shown(&self, cell: Cell) -> &Row {
        let column = &self.columns[cell.col];
        self.preview(column, cell.lane, &column.lanes[&cell.lane])
    }

    /// Period, wallet and position of the payment a cell shows.
    fn place(&self, cell: Cell) -> (super::Slot, String, usize) {
        let column = &self.columns[cell.col];
        let pos = column.lanes[&cell.lane].shown();
        (column.slot, self.index.wallets[cell.lane].clone(), pos)
    }

    // What still needs attention in a period, the most pressing first.
    fn flag(&self, activity: &Activity) -> Option<&'static rune::Icon> {
        if !self.hide && activity.first_gap.is_some() {
            Some(&I::LINK_2_OFF)
        } else if activity.review {
            Some(&I::TRIANGLE_ALERT)
        } else {
            let missing = activity.first_missing.map(|_| &I::LINK_2_OFF);
            let matched = activity.first_match.map(|_| &I::ARROW_RIGHT_LEFT);
            missing.or(matched).filter(|_| !self.hide)
        }
    }

    fn wallet(&self, lane: usize) -> String {
        if self.hide {
            tr(
                "transactions:timeline.wallet",
                &[("n", &(lane + 1).to_string())],
            )
        } else {
            display_name(&self.index.wallets[lane])
        }
    }

    fn lane_label(&self, i: usize, name: &str) -> El {
        let tk = self.tk;
        let font = if self.detailed() {
            tk.tsm(600.)
        } else {
            tk.txs(550.)
        };
        let width = self.label_w - tk.r(2.35);
        let neighbours = [i.checked_sub(1), Some(i + 1)]
            .into_iter()
            .flatten()
            .filter_map(|j| self.lanes.get(j))
            .map(|&j| self.index.wallets[j].as_str());
        if !self.hide
            && ui::table::text_width(name, font) > width
            && let Some(split) = name_split(name, neighbours).or_else(|| {
                let last = name.split_whitespace().next_back()?;
                let start = name.trim_end().len() - last.len();
                (start > 0 && ui::table::text_width(last, tk.t2xs(550.)) <= width).then_some(start)
            })
        {
            let tail = name[split..].trim();
            let font = if ui::table::text_width(tail, font) > width
                && ui::table::text_width(tail, tk.t2xs(550.)) <= width
            {
                tk.t2xs(550.)
            } else {
                font
            };
            // Keep whole identifying words when the middle would be clipped.
            let mut shown = tail.to_owned();
            if ui::table::text_width(tail, font) > width {
                let mut words = tail.split_whitespace();
                if let (Some(first), Some(last)) = (words.next(), words.next_back())
                    && words.next().is_some()
                {
                    let short = format!("{first} … {last}");
                    if ui::table::text_width(&short, font) <= width {
                        shown = short;
                    }
                }
            }
            return rune::col()
                .w(width)
                .role("group")
                .label(name.to_owned())
                .help(name.to_owned())
                .child(
                    text(name[..split].trim_end().to_owned())
                        .font(tk.t2xs(500.))
                        .color(tk.muted_fg)
                        .truncate()
                        .a11y_hidden(),
                )
                .child(text(shown).font(font).color(tk.fg).truncate().a11y_hidden());
        }
        text(name.to_owned())
            .w(width)
            .font(font)
            .color(tk.fg)
            .max_lines(2)
            .elide_middle()
            .help_when_truncated(name.to_owned())
    }

    fn selected(&self, column: &Column, lane: usize) -> bool {
        self.ui
            .timeline
            .selected
            .as_ref()
            .is_some_and(|(slot, name)| *slot == column.slot && *name == self.index.wallets[lane])
    }

    fn group(&self, col: usize, lane: usize) -> String {
        format!("history-movement-{}-{lane}", self.first + col)
    }

    fn node(
        &self,
        activity: &Activity,
        cell: Cell,
        link: Option<Link>,
        heading: &str,
        face: Face,
        pinned: bool,
    ) -> El {
        let tk = self.tk;
        let width = self.card_w();
        let Cell { lane, col } = cell;
        let r = self.shown(cell);
        let gap = !self.hide && activity.first_gap.is_some();
        let pos = if self.hide { 0 } else { activity.shown() };
        let wallet = &self.index.wallets[lane];
        let column = &self.columns[col];
        let selected = self.selected(column, lane);
        let date = column.slot;
        let tone = style::flow_chip(tk, r.flow);
        let name = wallet.clone();
        // Both ends of a gap open the question where the payment left.
        let void = self
            .voids
            .iter()
            .find(|v| v.from == cell || v.to == Some(cell))
            .map(|v| self.place(v.from));
        let asks = !self.hide && r.question && r.matched.is_some() || void.is_some();
        let (at, whose, pos) = void.unwrap_or((date, name, pos));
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
                        format!("→ {}", display_name(b))
                    } else {
                        format!("{} →", display_name(a))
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
        if !self.hide && (activity.first_question.is_some() || activity.first_match.is_some()) {
            parts.push(t("transactions:timeline.answer.unexplained"));
        }
        let more = activity.total - 1;
        let full = face == Face::Full;
        let summary = self.summary();
        let footer = (face != Face::Line).then(|| {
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
                    .truncate_middle()
                    .help_when_truncated(detail),
            );
            if gap && more > 0 {
                footer = footer.child(
                    text(format!("+{}", activity.total - 1))
                        .font(tk.txs(600.))
                        .color(tk.fg),
                );
            }
            // The displayed payment already asks beside its arrow.
            if let Some(icon) = self
                .flag(activity)
                .filter(|_| activity.review || !r.question)
            {
                footer = footer.child(ui::ic(icon, tk.r(0.875), tk.warn.text));
            }
            footer
        });
        if let Some(link) = link
            && !self.hide
        {
            parts.extend(self.annotation(link));
            let [(a, out), (b, input)] = [link.from, link.to].map(|cell| self.leg(link, cell));
            parts.push(format!("{a} {out} → {b} {input}"));
        }
        let hint = parts.join(" · ");
        let top = if summary {
            tc("transactions:workbench.meta.txCount", activity.total, &[])
        } else {
            top
        };
        let flag = self.flag(activity).filter(|_| summary);
        let icon = if flag.is_some() { tk.r(1.) } else { 0. };
        let font = self.amount_font(&top, width - icon);
        let icon_fits =
            ui::table::text_width(&top, font) + 2. * self.padding() + tk.r(1.125) <= width;
        // On white the text colour only greys a card. Tint it with the brighter one.
        let (ink, resting, hovered) = match (tk.dark, pinned) {
            (true, true) => (tone.fg, 0.12, 0.12),
            (true, false) => (tone.fg, 0.036, 0.12),
            (false, true) => (tone.ring.alpha(1.), 0.24, 0.24),
            (false, false) => (tone.ring.alpha(1.), 0.11, 0.2),
        };
        let node = rune::col()
            .key(format!("history-cell-{lane}-{}", self.first + col))
            .px(self.padding())
            .justify_center()
            .gap(if full { tk.r(0.25) } else { 0. })
            .fill(if gap {
                tk.warn.bg
            } else {
                tk.card.mix(ink, resting)
            })
            .border(
                if selected { 2. } else { 1. },
                if selected {
                    tk.primary
                } else if gap {
                    tk.warn.text.alpha(0.65)
                } else if pinned {
                    tone.fg
                } else if !full {
                    tone.fg.alpha(0.)
                } else {
                    tone.fg.alpha(0.25)
                },
            )
            .radius(tk.r(if full { 0.625 } else { 0.4 }))
            .role("button")
            .focusable(true)
            .checked(selected)
            .cursor(rune::Cursor::Pointer)
            .label(hint.clone())
            .on_press(move |a: &mut App| {
                if asks {
                    answer::open(a, at, &whose, pos);
                } else {
                    a.txs.timeline.toggle_cell(at, &whose, pos);
                }
            })
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.25))
                    .center_y()
                    .children(if let Some(flag) = flag {
                        Some(ui::ic(flag, tk.r(0.75), tk.warn.text))
                    } else if link.is_some() && r.pair.is_some() {
                        // The connector already gives the direction. A second
                        // right arrow inside either amount can contradict it.
                        None
                    } else {
                        icon_fits.then(|| {
                            ui::ic(
                                glyph(r.flow),
                                tk.r(if full { 0.875 } else { 0.75 }),
                                tone.fg,
                            )
                        })
                    })
                    .child(
                        text(top)
                            .font(font)
                            .color(tone.fg)
                            .truncate()
                            .grow(1.)
                            .min_w(0.),
                    ),
            )
            .children(footer);
        let node = if let Some(link) = link
            && !self.hide
        {
            fold::watch(node, link, cell, self.first)
        } else {
            node.help(hint)
        };
        if gap || pinned {
            node.hover(tone.fg.alpha(0.04))
                .focus_highlight(tone.fg.alpha(0.04))
        } else {
            let node = node
                .hover_fill(tk.card.mix(ink, hovered))
                .hover_border(tone.fg);
            if activity.review || !full {
                node
            } else {
                node.group_border(tone.fg.alpha(0.22))
            }
        }
    }

    /// The time in the unknown wallet, as long as it lasted.
    fn void_node(
        &self,
        v: &Void,
        card_x: &impl Fn(usize) -> f32,
        w: f32,
        [y, row_h]: [f32; 2],
    ) -> El {
        let tk = self.tk;
        let x = card_x(v.from.col);
        let width = v.to.map_or(w, |to| card_x(to.col) - x + w);
        let h = tk.r(2.125).min(row_h - tk.r(0.15));
        let (slot, wallet, pos) = self.place(v.from);
        let label = t(if v.to.is_some() {
            "transactions:timeline.answer.between"
        } else {
            "transactions:timeline.answer.to"
        });
        let r = tk.r(0.4);
        let mut outline = vec![];
        for (cx, cy, start) in [
            (width - r, r, -1.),
            (width - r, h - r, 0.),
            (r, h - r, 1.),
            (r, r, 2.),
        ] {
            for step in 0..=4 {
                let angle = (start + step as f32 / 4.) * std::f32::consts::FRAC_PI_2;
                outline.push([cx + r * angle.cos(), cy + r * angle.sin()]);
            }
        }
        outline.push(outline[0]);
        let mut shape = Shape::new();
        for dash in ui::reveal::dashes(&outline, tk.r(0.3), tk.r(0.22)) {
            shape = shape.stroke_with(dash, false, 1.25, LineCap::Butt, tk.warn.text.alpha(0.7));
        }
        row()
            .key(format!(
                "history-void-{}-{}",
                v.from.lane,
                self.first + v.from.col
            ))
            .absolute(x, y - h / 2.)
            .size(width, h)
            .center()
            .gap(tk.r(0.25))
            .px(tk.r(0.25))
            .radius(r)
            .fill(tk.card)
            .hover_fill(tk.card.mix(tk.warn.text, 0.12))
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .label(format!("{label} · {}", self.wallet(v.from.lane)))
            .on_press(move |a: &mut App| answer::open(a, slot, &wallet, pos))
            .child(canvas(shape).absolute(0., 0.).size(width, h).inert())
            .child(ui::ic(&I::CIRCLE_HELP, tk.r(0.75), tk.warn.text))
            .child(
                text(label)
                    .font(self.value_font())
                    .color(tk.warn.text)
                    .truncate()
                    .shrink(),
            )
    }

    pub fn render(&self) -> (El, Option<El>, bool) {
        let tk = self.tk;
        let zoom = self.ui.timeline.zoom;
        let unit = self.gutter() / 28.;
        // The board's height ignores the zoom. The navigator below it must not
        // move away from the hand that is resizing the window.
        let (band, header) = (band(tk), header(tk));
        let loans = self.loan_rows();
        let room = (room(self.ui, tk, self.hide, true) - loans.as_ref().map_or(0., |(_, h)| *h))
            .max(2. * min_pitch(tk, 0.));
        let min_pitch = min_pitch(tk, zoom);
        // Gaps that overlap in time get rows of their own, two to a lane.
        let mut ends: Vec<usize> = vec![];
        let mut order: Vec<_> = (0..self.voids.len()).collect();
        order.sort_by_key(|&i| (self.voids[i].from.col, self.voids[i].from.lane));
        let mut void_rows = vec![0; self.voids.len()];
        for i in order {
            let v = &self.voids[i];
            let last = v.to.map_or(v.from.col, |to| to.col);
            let free = ends.iter().position(|&end| end < v.from.col);
            void_rows[i] = free.unwrap_or(ends.len());
            match free {
                Some(row) => ends[row] = last,
                None => ends.push(last),
            }
        }
        // Shorter stays go on top. The arrows of a longer one pass beside them,
        // while theirs would have to run through it.
        let mut longest = vec![0; ends.len()];
        for (v, &row) in self.voids.iter().zip(&void_rows) {
            let stay = v.to.map_or(0, |to| to.col.saturating_sub(v.from.col));
            longest[row] = longest[row].max(stay);
        }
        let mut order: Vec<_> = (0..ends.len()).collect();
        order.sort_by_key(|&row| longest[row]);
        for row in &mut void_rows {
            *row = order.iter().position(|r| r == row).unwrap();
        }
        let mut depth = ends.len().div_ceil(2);
        let kept = &self.ui.timeline.gap_rows;
        if self.ui.timeline.moving() {
            depth = depth.max(kept.get());
        }
        if steady(self.ui, tk, self.index, self.hide) {
            depth = depth.max(gap_lanes(self.ui, self.index, self.hide));
        }
        kept.set(depth);
        let extra = depth > 0;
        let count = (self.lanes.len() + depth) as f32;
        // Extra height belongs between the wallets. When scrolling, the bottom
        // band is below the fold. Use its space for full wallet rows instead
        // of cutting through the last amount.
        let usual = if count * min_pitch > room + 0.5 {
            let rows = ((room + band) / min_pitch).floor();
            (room + band) / rows
        } else {
            (room / count).min(tk.r(6.))
        };
        // Dragging the wallet names squeezes the rows down to one line each.
        let pitch = (usual * self.ui.timeline.rows.exp2()).max(tk.r(2.5).min(usual));
        let frame = &self.ui.timeline.frame;
        let held = frame.get()[1] > 0.
            && self.ui.timeline.moving()
            && self.ui.timeline.held_rows.is_none();
        let (pitch, limit) = if held {
            let [pitch, limit] = frame.get();
            (pitch, limit)
        } else {
            (pitch, room.min(count * pitch) + 2. * band)
        };
        frame.set([pitch, limit]);
        let vertical = count * pitch + 2. * band > limit + 0.5;
        let tallest = pitch - tk.r(0.35);
        let full = self.detailed() && tk.r(3. + 0.375 * zoom) <= tallest;
        let (links, more) = self.links();
        let fold = self.ui.timeline.fold.layout(self, &links);
        // The date axis, external bands, scroll extent and navigator stay
        // fixed while the wallet rows between the two endpoints contract.
        let boundary = |n: usize| band + fold.boundary(n) * pitch;
        let bottom = band + count * pitch;
        let height = bottom + band;
        let lane_y = |i: usize| (boundary(i) + boundary(i + 1)) * 0.5;
        let name_h = tk.r(2.75).min(pitch);
        let context = 1. - 0.6 * fold.compression();
        let void_top = boundary(self.lanes.len());
        let void_h = pitch * depth as f32;
        let void_y = |i: usize| void_top + void_h * (void_rows[i] as f32 + 0.5) / ends.len() as f32;
        let void_row = void_h / ends.len().max(1) as f32;
        let mut plot = el().size(self.width, height);
        let mut dates = el()
            .key("history-dates")
            .size(self.width - self.label_w, header)
            .clip_rounded(0.)
            .cursor(rune::Cursor::ResizeColumn)
            .hover_fill(tk.fg.alpha(0.03))
            .on_drag(self.span.squeeze())
            .on_double_press(self.span.unsqueeze());
        if !self.ui.timeline.known[0] {
            dates = dates.help(t("transactions:timeline.dragTime"));
        }
        let mut shape = Shape::new();
        // The wallet names, which also scale the rows like a price axis.
        let mut rail = vec![];
        let mut labels = vec![];
        let mut overlays = vec![];
        let mut highlights = vec![];
        let mut details = None;
        let mut routes = vec![];
        let channel = |idx: usize| (9. + (idx % 5) as f32 * 3.) * unit;
        let w = self.card_w();
        let card_x = |c: usize| self.card_x(c);
        let mut fallback = None;
        if let Some(link) = fold.link.filter(|_| fold.amount > 0.85) {
            let [a, b] = [link.from, link.to].map(|cell| {
                let i = self.lanes.binary_search(&cell.lane).unwrap();
                (card_x(cell.col), lane_y(i), channel(i))
            });
            let left = a.0.min(b.0) - 25. * unit;
            let span = (a.0 - b.0).abs() + w + 25. * unit + self.gutter();
            let middle = (a.1 + b.1) / 2.;
            let card_height = if full {
                tk.r(3. + 0.375 * zoom)
            } else {
                tk.r(2.625)
            };
            if fold.amount == 1. {
                // Include both bends, even when approaching the far half of
                // a card. Actual cards sit above the bridge and own clicks.
                routes.push(Fold::bridge(
                    el().key("history-crossing")
                        .absolute(left, a.1.min(b.1) - card_height / 2.)
                        .size(span, pitch + card_height)
                        .a11y_hidden()
                        .reveal_shared(self.group(link.from.col, link.from.lane)),
                    link,
                ));
            }
            if let Some(label) = self.annotation(link) {
                let font = tk.t2xs(550.);
                let width = ui::table::text_width(&label, font) + tk.r(0.75);
                let height = tk.r(1.125);
                // Center over the dashed horizontal segment when possible.
                // Leave both bends clear even for adjacent dates. For a
                // vertical arrow the label sits on the card side of the line.
                let lo = (a.0 - a.2).min(b.0 - b.2);
                let hi = (a.0 - a.2).max(b.0 - b.2);
                let x = if link.from.col == link.to.col {
                    (a.0 + (w - width) / 2.).max(a.0 - a.2 + unit)
                } else if hi - lo >= width + 12. * unit {
                    (lo + hi - width) / 2.
                } else {
                    hi + unit
                };
                let color = if link.hint.is_some() {
                    tk.sky.text
                } else {
                    tk.muted_fg
                };
                if pitch >= card_height + height + tk.r(0.125)
                    && x >= 0.
                    && x + width <= (self.width - self.label_w).min(left + span)
                {
                    overlays.push(
                        row()
                            .key("history-annotation")
                            .absolute(x, middle - height / 2.)
                            .size(width, height)
                            .center()
                            .fill(tk.card)
                            .opacity(((fold.amount - 0.85) / 0.15).min(1.))
                            .inert()
                            .a11y_hidden()
                            .child(text(label).font(font).color(color)),
                    );
                } else {
                    fallback = Some((label, color));
                }
            }
        }
        for n in 0..=self.lanes.len() {
            let y = boundary(n);
            let alpha = if n > 0 { fold.opacity(n - 1) } else { 1. };
            if alpha == 0. {
                continue;
            }
            shape = shape.stroke_with(
                vec![[0., y], [self.width, y]],
                false,
                unit,
                LineCap::Butt,
                tk.border.alpha(tk.border.a * alpha),
            );
        }
        for (i, &lane) in self.lanes.iter().enumerate() {
            let y = lane_y(i);
            let alpha = fold.opacity(i);
            if alpha == 0. {
                continue;
            }
            let name = self.wallet(lane);
            let endpoint = fold
                .link
                .filter(|l| l.from.lane == lane || l.to.lane == lane);
            let alpha = if endpoint.is_some() {
                alpha
            } else {
                alpha * context
            };
            let icon = if let Some(link) = endpoint.filter(|_| fold.amount >= 0.5) {
                let icon = if link.from.lane == lane {
                    &I::ARROW_UP_RIGHT
                } else {
                    &I::ARROW_DOWN_RIGHT
                };
                ui::ic(
                    icon,
                    tk.r(1.),
                    if link.hint.is_some() {
                        tk.sky.text
                    } else {
                        tk.fg
                    },
                )
            } else {
                ui::ic(&I::WALLET, tk.r(1.), tk.muted_fg)
            };
            rail.push(
                row()
                    .key(format!("history-lane-{lane}"))
                    .opacity(alpha)
                    .center_y()
                    .gap(tk.r(0.35))
                    .absolute(tk.r(0.65), y - band - name_h / 2.)
                    .size(self.label_w - tk.r(0.75), name_h)
                    .child(icon)
                    .child(self.lane_label(i, &name)),
            );
        }
        if extra {
            shape = shape
                .fill(
                    vec![
                        [0., void_top],
                        [self.width, void_top],
                        [self.width, void_top + void_h],
                        [0., void_top + void_h],
                    ],
                    tk.warn.text.alpha(0.035),
                )
                .stroke_with(
                    vec![[0., bottom], [self.width, bottom]],
                    false,
                    unit,
                    LineCap::Butt,
                    tk.border,
                );
            rail.push(
                row()
                    .key("history-lane-missing")
                    .opacity(context)
                    .center_y()
                    .gap(tk.r(0.35))
                    .absolute(tk.r(0.65), void_top - band + void_h / 2. - tk.r(1.375))
                    .size(self.label_w - tk.r(0.75), tk.r(2.75))
                    .help(t("transactions:timeline.answer.laneHint"))
                    .child(ui::ic(&I::LINK_2_OFF, tk.r(1.), tk.warn.text))
                    .child(
                        text(t("transactions:timeline.answer.lane"))
                            .w(self.label_w - tk.r(2.35))
                            .font(tk.txs(550.))
                            .color(tk.warn.text)
                            .max_lines(2)
                            .wrap(),
                    ),
            );
        }
        for (y, key) in [
            (0., "transactions:timeline.sources"),
            (bottom, "transactions:timeline.destinations"),
        ] {
            labels.push(
                row()
                    .center_y()
                    .absolute(tk.r(0.65), y)
                    .opacity(context)
                    .size(self.label_w - tk.r(0.7), band)
                    .child(caption(tk, t(key)).shrink().truncate()),
            );
        }
        let mut tails = vec![];
        let mut until = vec![];
        for (i, &lane) in self.lanes.iter().enumerate() {
            let left = |c: usize| self.cell_w * c as f32 - self.offset;
            let area = [boundary(i), boundary(i + 1) - boundary(i)];
            if fold.opacity(i) == 1. {
                let width = self.width - self.label_w;
                if let Some([hatch, label]) = super::tail::hatch(self, lane, left, width, area) {
                    tails.push(hatch);
                    until.push(label);
                }
            }
        }
        for (c, column) in self.columns.iter().enumerate() {
            let left = self.cell_w * c as f32 - self.offset;
            let x = card_x(c);
            let mut inlets = vec![];
            let mut outlets = vec![];
            let date = &self.labels[c];
            let active = fold.link.is_some_and(|l| l.from.col == c || l.to.col == c);
            dates = dates.child(
                row()
                    .key(format!("history-date-{}", self.first + c))
                    .opacity(if active { 1. } else { context })
                    .center()
                    .absolute(left, 0.)
                    .size(self.cell_w, header)
                    .child(
                        text(date.clone())
                            .font(self.value_font())
                            .color(tk.fg)
                            .truncate()
                            .shrink()
                            .help_when_truncated(date.clone()),
                    ),
            );
            for (i, &lane) in self.lanes.iter().enumerate() {
                let y = lane_y(i);
                let alpha = fold.opacity(i);
                let Some(activity) = column.lanes.get(&lane) else {
                    continue;
                };
                let name = self.wallet(lane);
                let heading = format!("{name} · {date}");
                if self.selected(column, lane) {
                    details = Some(events(
                        self.ui,
                        tk,
                        activity,
                        &name,
                        date,
                        self.hide,
                        self.show_loans,
                    ));
                }
                if alpha == 0. {
                    continue;
                }
                let here = Cell { col: c, lane };
                let r = self.shown(here);
                let link = links.get(&here).copied();
                let emphasis = if link == fold.link { 1. } else { context };
                let parts = || more.iter().copied().filter(|l| l.from == here);
                let pinned = self.selected(column, lane)
                    || link.into_iter().chain(parts()).any(|link| {
                        let other = link.other(here);
                        self.selected(&self.columns[other.col], other.lane)
                    });
                let owner = link.map_or(here, |link| link.from);
                let tone = style::flow_chip(tk, r.flow).fg;
                let (face, half) = if full {
                    (Face::Full, tk.r(3. + 0.375 * zoom) / 2.)
                } else if !self.summary()
                    && tk.r(2.625) <= tallest
                    && (activity.review || activity.total > 1)
                {
                    (Face::Footer, tk.r(2.625) / 2.)
                } else {
                    (Face::Line, tk.r(2.125 + 0.5 * zoom).min(tallest) / 2.)
                };
                let track = channel(i);
                let peer_alpha = link.map_or(1., |l| {
                    fold.opacity(self.lanes.binary_search(&l.other(here).lane).unwrap())
                });
                let proposed = link.is_some_and(|l| l.hint.is_some());
                // A hint waits for the pointer. A match is a question, so it shows.
                let quiet =
                    link.is_some_and(|l| !matches!(l.hint, None | Some(super::paths::Hint::Match)));
                let leaves = self.voids.iter().position(|v| v.from == here);
                let returns = self.voids.iter().position(|v| v.to == Some(here));
                let detour = leaves.or(returns).is_some();
                let ink = if detour {
                    tk.warn.text
                } else if proposed {
                    tk.sky.text
                } else {
                    tone
                };
                let movement = self.group(owner.col, owner.lane);
                let mut paths = vec![];
                if let Some(n) = leaves {
                    paths.push((0, half, half + void_y(n) - y, peer_alpha));
                } else if let Some(n) = returns {
                    paths.push((0, half + void_y(n) - y, half, peer_alpha));
                } else if link.is_some() {
                    for (n, link) in link.into_iter().chain(parts()).enumerate() {
                        let j = self.lanes.binary_search(&link.to.lane).unwrap();
                        let peer_alpha = if n == 0 { peer_alpha } else { fold.opacity(j) };
                        if link.from != here || peer_alpha == 0. {
                            continue;
                        }
                        let target = lane_y(j);
                        if link.from.col == link.to.col {
                            paths.push((n, half, half + target - y, peer_alpha));
                        } else {
                            let dx = (link.to.col as f32 - c as f32) * self.cell_w;
                            let mid = boundary(if target > y { i + 1 } else { i });
                            let dest = channel(j);
                            let left = (x - track).min(x + dx - dest);
                            let top = y.min(target) - 5. * unit;
                            let (a, b) = (x - left, x + dx - left);
                            let line = arrow(
                                vec![
                                    [a, y - top],
                                    [a - track, y - top],
                                    [a - track, mid - top],
                                    [b - dest, mid - top],
                                    [b - dest, target - top],
                                    [b - 3. * unit, target - top],
                                ],
                                [b, target - top],
                                ink,
                                unit,
                                true,
                            );
                            let line = canvas(line)
                                .key(format!("history-path-{lane}-{}{}", self.first + c, part(n)))
                                .size(a.max(b), (target - y).abs() + 10. * unit)
                                .inert();
                            routes.push(
                                el().absolute(left, top)
                                    .opacity(alpha.min(peer_alpha) * emphasis)
                                    .size(0., 0.)
                                    .reveal_shared(movement.clone())
                                    .child(
                                        if pinned || !quiet {
                                            line
                                        } else {
                                            line.on_reveal()
                                        }
                                        .absolute(0., 0.),
                                    ),
                            );
                        }
                    }
                } else if r.pair.is_some() {
                } else if r.flow == Flow::Incoming {
                    inlets.push((i, r));
                    paths.push((0, half + band / 2. - y, half, peer_alpha));
                } else if r.flow == Flow::Outgoing && r.tx_type != "Fee" {
                    outlets.push((i, r));
                    paths.push((0, half, half + bottom + band / 2. - y, peer_alpha));
                }
                // Each endpoint highlights its own wallet label.
                let wallet = el()
                    .key(format!("history-wallet-{lane}-{}", self.first + c))
                    .size(self.label_w - tk.r(0.5), name_h)
                    .radius(tk.r(0.5))
                    .fill(ink.alpha(0.12 * alpha))
                    .inert();

                let left = tk.r(0.25);
                let top = y - name_h / 2.;
                highlights.push(if pinned {
                    wallet.absolute(left, top)
                } else {
                    ui::reveal::overlay(movement.clone(), left, top, wallet)
                        .key(format!("history-highlight-{lane}-{}", self.first + c))
                });
                let mut cell = el()
                    .key(format!("history-trace-{lane}-{}", self.first + c))
                    .absolute(x, y - half)
                    .opacity(alpha * emphasis)
                    .size(w, 2. * half)
                    .reveal_shared(movement.clone());
                for (n, from, to, peer_alpha) in paths {
                    // A long unrelated inlet or outlet would otherwise
                    // appear to run into empty space during the fold.
                    let visibility = if link.is_none() && !pinned {
                        1. - fold.compression()
                    } else {
                        peer_alpha
                    };
                    let line = edge(
                        from,
                        to,
                        track,
                        ink.alpha(ink.a * visibility),
                        unit,
                        proposed || detour,
                    )
                    .key(format!(
                        "history-path-{lane}-{}{}",
                        self.first + c,
                        part(n)
                    ));
                    // Only established wallet links belong in the resting
                    // diagram. An external payment can cross many other lanes.
                    cell = cell.child(if pinned {
                        line
                    } else if detour || link.is_some() && !quiet {
                        line.reveal_hint()
                    } else {
                        line.on_reveal()
                    });
                }
                // The board group quiets borders only while a cell is active.
                // Its own movement's hover overrides that, including at the peer.
                let node = self
                    .node(activity, here, link, &heading, face, pinned)
                    .size(w, 2. * half)
                    .reveal_shared(movement);
                let cell = if alpha < 1. {
                    cell.inert().a11y_hidden()
                } else {
                    cell
                };
                overlays.push(
                    cell.child(
                        el().size(w, 2. * half)
                            .reveal_shared("history-active")
                            .child(node),
                    ),
                );
            }
            for (list, incoming, cy) in [
                (inlets, true, band / 2.),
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
                let question = list.iter().find(|(_, r)| !self.hide && r.question);
                // An answered payment without a name still says what it was.
                let named = if r.counterparty.trim().is_empty() {
                    answer::recorded(r).or_else(|| {
                        if !self.show_loans {
                            return None;
                        }
                        let (group, kind) = self.ui.loans.payment(&r.id)?;
                        Some(group.name.clone().unwrap_or_else(|| kind.label()))
                    })
                } else {
                    Some(r.counterparty.clone())
                };
                let unknown =
                    question.is_some() || !self.hide && list.len() == 1 && named.is_none();
                let title = if self.hide || list.len() > 1 {
                    tc("transactions:workbench.meta.txCount", list.len(), &[])
                } else if question.is_some() {
                    t(if incoming {
                        "transactions:timeline.answer.from"
                    } else {
                        "transactions:timeline.answer.to"
                    })
                } else {
                    named.unwrap_or_else(|| t("transactions:timeline.unlabelled"))
                };
                let color = if question.is_some() {
                    tk.muted_fg
                } else if unknown {
                    tk.warn.text
                } else {
                    tone.fg
                };
                let chip_h = if full { tk.r(1.75) } else { tk.r(1.375) };
                let summary = self.summary();
                let chip = row()
                    .center()
                    .gap(tk.r(0.25))
                    .absolute(x, cy - chip_h / 2.)
                    .size(w, chip_h)
                    .px(if summary { 0. } else { tk.r(0.25) })
                    .fill(color.alpha(if full { 0.09 } else { 0. }))
                    .radius(tk.r(1.))
                    .children((!summary || unknown).then(|| {
                        ui::ic(
                            if unknown {
                                &I::CIRCLE_HELP
                            } else {
                                glyph(r.flow)
                            },
                            tk.r(if full { 0.875 } else { 0.75 }),
                            color,
                        )
                    }))
                    .help(title.clone())
                    .children((!summary || !unknown).then(|| {
                        text(title.clone())
                            .font(if full { tk.txs(500.) } else { tk.t2xs(500.) })
                            .color(color)
                            .truncate()
                            .shrink()
                            .help_when_truncated(title.clone())
                    }));
                // Keep selecting a source local. Opening the existing editor
                // is a separate, explicit action on the chosen transaction.
                let chip = if list.len() == 1 || question.is_some() {
                    let lane = self.lanes[question.unwrap_or(&list[0]).0];
                    let direction = t(if incoming {
                        "transactions:timeline.sources"
                    } else {
                        "transactions:timeline.destinations"
                    });
                    let name = self.index.wallets[lane].clone();
                    let slot = column.slot;
                    let selected = self.selected(column, lane);
                    let activity = &column.lanes[&lane];
                    let asks = question.is_some();
                    let pos = if self.hide {
                        0
                    } else {
                        activity
                            .first_gap
                            .or(activity.first_question.filter(|_| asks))
                            .unwrap_or(0)
                    };
                    let label = format!("{direction} · {title} · {} · {date}", self.wallet(lane));
                    chip.key(format!("history-end-{}-{lane}", self.first + c))
                        .reveal_shared(self.group(c, lane))
                        .role("button")
                        .focusable(true)
                        .checked(selected)
                        .label(label)
                        .cursor(rune::Cursor::Pointer)
                        .fill(color.alpha(if selected {
                            0.18
                        } else if full {
                            0.09
                        } else {
                            0.
                        }))
                        .hover_fill(color.alpha(0.18))
                        .on_press(move |a: &mut App| {
                            if asks {
                                answer::open(a, slot, &name, pos);
                            } else {
                                a.txs.timeline.toggle_cell(slot, &name, pos);
                            }
                        })
                } else {
                    chip.key(format!("history-ends-{}-{incoming}", self.first + c))
                };
                overlays.push(
                    chip.opacity(
                        context
                            * list
                                .iter()
                                .map(|(i, _)| fold.opacity(*i))
                                .fold(0., f32::max),
                    ),
                );
            }
        }
        for (n, v) in self.voids.iter().enumerate() {
            overlays.push(
                self.void_node(v, &card_x, w, [void_y(n), void_row])
                    .opacity(context),
            );
        }
        // On top of the arrows, which would otherwise cross the date.
        overlays.extend(until);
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
                    .children(tails)
                    .children(routes)
                    .children(overlays),
            )
            .children(highlights)
            .child(super::navigation::rail(
                if self.ui.timeline.known[1] {
                    el()
                } else {
                    el().help(t("transactions:timeline.dragRows"))
                }
                .key("history-rail")
                .absolute(0., band)
                .size(self.label_w, count * pitch)
                .hover_fill(tk.fg.alpha(0.03))
                .children(rail),
                vertical,
                tk.r(4.),
            ))
            .children(labels);
        // Keep the detail pane reachable with many wallets. Reveal the
        // selected lane when a gap jump lands outside the current viewport.
        if vertical
            && let Some((_, name)) = &self.ui.timeline.selected
            && let Some(lane) = self
                .lanes
                .iter()
                .position(|&i| self.index.wallets[i] == *name)
        {
            let target = (lane_y(lane) - limit / 2.).max(0.);
            plot = plot.child(
                el().key(format!("history-lane-anchor-{lane}"))
                    .size(0., 0.)
                    .absolute(0., 0.)
                    .on_mount(move |_: &mut App, tx| {
                        tx.scroll_to_instant(super::navigation::SCROLL, 0., target);
                    }),
            );
        }
        // The same element with and without scrolling, or a drag that makes
        // the rows outgrow the board would lose what it is holding.
        let mut rows = rune::col()
            .key(super::navigation::SCROLL)
            .w_full()
            .h(limit)
            .child(plot);
        if vertical {
            rows = rows
                .role("region")
                .label(t("transactions:timeline.wallets"))
                .focusable(true)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                });
        }
        let caption = if let Some((status, color)) = fallback {
            text(status.clone())
                .font(tk.t2xs(550.))
                .color(color)
                .truncate()
                .help_when_truncated(status)
        } else {
            caption(tk, t("transactions:timeline.wallets")).truncate()
        };
        let heading = row()
            .center_y()
            .size(self.width, header)
            .child(row().w(self.label_w).pl(tk.r(0.65)).child(caption.shrink()))
            .child(dates);
        let graph = rune::col()
            .w(self.width)
            .fill(tk.card)
            .clip_rounded(tk.card_radius())
            .child(heading)
            .child(ui::hairline(tk.border))
            .child(rows)
            .children(loans.map(|(rows, _)| rows));
        (graph, details, vertical)
    }
}
