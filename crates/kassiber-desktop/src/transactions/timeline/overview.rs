//! A bounded overview of loaded active periods, including off-screen wallets.
//! Each bar is a jump target, never a claim about intervening calendar time.
use super::{Index, Slot, Timeline, caption};
use crate::{
    app::App,
    i18n::{t, tc, tr},
    theme::Tk,
};
use rune::{El, col, el, row};

pub(super) fn strip(
    tk: &Tk,
    h: &Timeline,
    index: &Index,
    visible: std::ops::Range<usize>,
    width: f32,
    hide: bool,
) -> El {
    let count = index.columns.len();
    let max = (width / tk.r(1.75)).clamp(4., 32.) as usize;
    let bins = max.min(count);
    // Undated observations retain a dedicated jump target at every width.
    let tail = usize::from(
        index
            .columns
            .last()
            .is_some_and(|c| c.slot == Slot::Unknown),
    );
    let extent = |i| {
        if i == bins {
            count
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
    let edge = |i| {
        caption(tk, date(i))
            .truncate()
            .shrink()
            .help_when_truncated(date(i))
    };
    let mut bars = row().grow(1.).min_w(0.).gap(tk.r(0.125)).items_end();
    let events = |i: usize| index.counts(extent(i)..extent(i + 1)).0;
    let peak = (0..bins).map(events).max().unwrap_or(1).max(1);
    for i in 0..bins {
        let start = extent(i);
        let end = extent(i + 1);
        let active = visible.start < end && visible.end > start;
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
            let at = index.gap_pages.partition_point(|(s, _, _)| *s < slot);
            if let Some(&(day, lane, page)) = index.gap_pages.get(at) {
                target = Some((day, index.wallets[lane].clone(), page));
            }
            label.push_str(&format!(
                " · {}",
                tc("transactions:timeline.gaps", missing, &[])
            ));
        }
        let color = if gap {
            tk.warn.text
        } else if active {
            tk.chart_value
        } else {
            tk.muted_fg.alpha(0.5)
        };
        let height = 0.25 + n as f32 / peak as f32;
        let mut bar = col()
            .key(format!("history-strip-{start}"))
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .h(tk.r(2.))
            .justify_end()
            .gap(tk.r(0.125))
            .radius(tk.r(0.2))
            .hover(tk.row_hover)
            .focus_highlight(tk.row_active)
            .checked(active)
            .role("button")
            .cursor(rune::Cursor::Pointer)
            .focusable(true)
            .label(label.clone())
            .help(label)
            .on_press(move |a: &mut App| {
                let timeline = &mut a.txs.timeline;
                if let Some((day, wallet, page)) = &target
                    && !a.prefs.hide_sensitive()
                {
                    timeline.select(*day, wallet.clone());
                    timeline.event_page = *page;
                } else {
                    timeline.start = Some(slot);
                    timeline.selected = None;
                    timeline.lane_page = 0;
                    timeline.event_page = 0;
                }
            });
        if gap {
            bar = bar.child(
                row().w_full().center().child(
                    el().size(tk.r(0.3), tk.r(0.3))
                        .fill(color)
                        .radius(tk.r(0.15)),
                ),
            );
        }
        bars = bars.child(
            bar.child(
                el().w_full()
                    .h(tk.r(height))
                    .radius(tk.r(0.125))
                    .fill(color),
            )
            .child(
                el().w_full()
                    .h(tk.r(0.125))
                    .fill(if active { tk.fg } else { tk.border }),
            ),
        );
    }
    let mut strip = row()
        .key("history-overview")
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .gap(tk.r(0.65))
        .center_y()
        .role("group")
        .label(t("transactions:timeline.periods"));
    if width >= tk.r(36.) {
        strip = strip.child(edge(0)).child(bars).child(edge(count - 1));
    } else {
        strip = strip.child(bars);
    }
    strip
}
