//! A bounded overview of matching active periods, including off-screen wallets.
//! Each period is a jump target, never a claim about intervening calendar time.
use super::{Index, Scale, Slot, Timeline};
use crate::{
    app::App,
    i18n::{t, tc, tr},
    theme::Tk,
    ui::{
        self,
        navigator::{self, H},
    },
};
use rune::{Cursor, El, Phase, Shape, Tx, el, row, text};

// Years have equal width, but may contain different numbers of active periods.
// Map both drawing and dragging through the same bounded list of boundaries.
struct Axis {
    bounds: Vec<usize>,
    pitch: f32,
}

impl Axis {
    fn x(&self, column: f32) -> f32 {
        let i = self
            .bounds
            .partition_point(|&b| b as f32 <= column)
            .saturating_sub(1)
            .min(self.bounds.len() - 2);
        let fraction =
            (column - self.bounds[i] as f32) / (self.bounds[i + 1] - self.bounds[i]) as f32;
        (i as f32 + fraction) * self.pitch
    }

    fn column(&self, x: f32) -> f32 {
        let at = (x / self.pitch).clamp(0., (self.bounds.len() - 1) as f32);
        let i = (at as usize).min(self.bounds.len() - 2);
        self.bounds[i] as f32 + (at - i as f32) * (self.bounds[i + 1] - self.bounds[i]) as f32
    }

    // Only the miniature uses a square-root scale. Tooltips show exact counts.
    fn activity(&self, tk: &Tk, index: &Index) -> Shape {
        let mut bars = Vec::new();
        let mut peak = 1;
        for (i, pair) in self.bounds.windows(2).enumerate() {
            let len = pair[1] - pair[0];
            let samples = len.min((self.pitch / 4.).clamp(1., 12.) as usize);
            let step = self.pitch / samples as f32;
            for j in 0..samples {
                let start = pair[0] + j * len / samples;
                let end = pair[0] + (j + 1) * len / samples;
                let n = index.counts(start..end).0;
                peak = peak.max(n);
                let x = i as f32 * self.pitch + (j as f32 + 0.5) * step;
                bars.push((x, step, n));
            }
        }
        let mut shape = Shape::new();
        for (x, step, n) in bars {
            let height = 3. + 13. * (n as f32 / peak as f32).sqrt();
            shape = shape.line(
                [x, H - 3.],
                [x, H - 3. - height],
                (step * 0.72).min(9.),
                rune::LineCap::Butt,
                tk.chart_btc.alpha(0.8),
            );
        }
        shape
    }
}

pub(super) fn strip(
    tk: &Tk,
    h: &Timeline,
    index: &Index,
    visible: usize,
    width: f32,
    hide: bool,
) -> El {
    let count = index.columns.len();
    let max = (width / tk.r(3.9)).clamp(4., 32.) as usize;
    // Undated observations retain a dedicated jump target at every width.
    let tail = usize::from(
        index
            .columns
            .last()
            .is_some_and(|c| c.slot == Slot::Unknown),
    );
    // Prefer actual year boundaries, keeping each label inside its jump
    // target. At narrow widths fall back to compact, equally sized bins.
    let mut years = Vec::new();
    let mut start = 0;
    let available = width - tail as f32 * tk.r(6.);
    let capacity = (available / tk.r(3.4)).min(32.) as usize;
    while !hide && start < count - tail && years.len() < capacity {
        let year = index.columns[start].slot.at_scale(Scale::Year);
        years.push(start);
        start += index.columns[start..].partition_point(|c| c.slot.at_scale(Scale::Year) == year);
    }
    let annual = start == count - tail && years.len() >= 2;
    let bins = if annual {
        years.len() + tail
    } else {
        max.min(count)
    };
    let extent = |i| {
        if i == bins {
            count
        } else if annual {
            years.get(i).copied().unwrap_or(count - tail)
        } else {
            i * (count - tail) / (bins - tail)
        }
    };
    let date = |i: usize| {
        if hide {
            tr(
                "transactions:timeline.period",
                &[("n", &(i + 1).to_string())],
            )
        } else {
            index.columns[i].slot.label(h.scale)
        }
    };
    let axis = Axis {
        bounds: (0..=bins).map(extent).collect(),
        pitch: width / bins as f32,
    };
    let position = h.position(index, visible);
    let left = axis.x(position);
    let right = axis.x(position + visible as f32);
    let track = navigator::track(tk, axis.activity(tk, index), width, left, right, 15.);
    let mut strip = el()
        .key("history-overview")
        .w_full()
        .h(H)
        .instant_changes()
        .role("group")
        .label(t("transactions:timeline.periods"))
        .child(track.absolute(0., 0.));
    for (i, pair) in axis.bounds.windows(2).enumerate() {
        let (start, end) = (pair[0], pair[1]);
        let active = position < end as f32 && position + visible as f32 > start as f32;
        let mut label = date(start);
        if end > start + 1 {
            label.push_str(&format!(" – {}", date(end - 1)));
        }
        let (n, missing) = index.counts(start..end);
        label.push_str(&format!(
            " · {}",
            tc("transactions:timeline.events", n, &[])
        ));
        let gap = !hide && missing > 0;
        let mut target = None;
        let slot = index.columns[start].slot;
        if gap {
            let at = index.gap_targets.partition_point(|(s, _, _)| *s < slot);
            if let Some(&(day, lane, pos)) = index.gap_targets.get(at) {
                target = Some((
                    day,
                    index.wallets.get(lane).cloned().unwrap_or_default(),
                    pos,
                ));
            }
            label.push_str(&format!(
                " · {}",
                tc("transactions:timeline.gaps", missing, &[])
            ));
        }
        let tick = if annual {
            Some(slot.label(Scale::Year))
        } else if !hide && axis.pitch >= tk.r(3.5) {
            Some(match (slot, h.scale) {
                (Slot::Dated(day), Scale::Day) => day.month_day_ui(),
                _ => date(start),
            })
        } else {
            None
        };
        let item = row()
            .key(format!("history-strip-{start}"))
            .absolute(i as f32 * axis.pitch, 0.)
            .size(axis.pitch, H)
            .pt(3.)
            .gap(3.)
            .justify_center()
            .hover(tk.fg.alpha(0.06))
            .focus_highlight(tk.row_active)
            .cursor(if h.navigator_drag.is_some() {
                Cursor::Grabbing
            } else if active {
                Cursor::Grab
            } else {
                Cursor::Pointer
            })
            .role("button")
            .checked(active)
            .focusable(true)
            .children(tick.map(|label| {
                text(label)
                    .font(tk.px(11., 500.).lh(12.))
                    .color(if active { tk.fg } else { tk.muted_fg })
                    .truncate()
                    .shrink()
            }))
            .children(gap.then(|| ui::dot(5., tk.warn.text).mt(3.5).a11y_hidden()))
            .label(label.clone())
            .help(label)
            .on_press(move |a: &mut App| {
                let timeline = &mut a.txs.timeline;
                if let Some((day, wallet, pos)) = &target
                    && !a.prefs.hide_sensitive()
                {
                    timeline.target(*day, wallet.clone(), *pos, true);
                } else {
                    timeline.jump(slot);
                }
            });
        strip = strip.child(item);
    }
    strip
        .claims_drag_axis(true)
        .on_drag(move |a: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
            let h = &mut a.txs.timeline;
            match d.phase {
                Phase::Down => h.navigator_drag = Some(left),
                Phase::Move => {
                    if let Some(origin) = h.navigator_drag {
                        tx.instant();
                        h.pan(axis.column(origin + d.dx), visible);
                    }
                }
                Phase::Up => {
                    if let Some(origin) = h.navigator_drag.take() {
                        // Keep the movement continuous but leave the outer cards readable.
                        let at = if d.cancelled() {
                            axis.column(origin)
                        } else {
                            axis.column(origin + d.dx).round()
                        };
                        tx.instant();
                        h.pan(at, visible);
                    }
                }
            }
        })
}
