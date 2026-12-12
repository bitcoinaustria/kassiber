//! Where the chart's hover card goes in the window, as a trading chart places its tooltip:
//! right-below of the pointer; left of it when the right side would cross the window's right
//! edge; above it when below would cross the bottom; clamped inside the window when it fits
//! neither above nor below. It always stays `MARGIN` points inside the window, and keeps clear
//! of the pointer's own point (the hovered dot) wherever the window leaves room beside it.

/// Recharts' tooltip offset from the pointer, on both axes.
pub const GAP: f32 = 32.0;
/// How far the card stays inside the window's edges.
pub const MARGIN: f32 = 8.0;

/// How far the card keeps clear of the date pill's ends.
pub const PILL_CLEAR: f32 = 6.0;

/// The crosshair's date pill under the plot, in window points. A card whose vertical span
/// reaches the pill's also stays `PILL_CLEAR` beyond its left or right end. The pill is
/// clamped inside the plot, so at the plot's edges it reaches further past the pointer on one
/// side than its half width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillBand {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}

/// The card's top-left in window points, for a card of `size` (w, h) next to pointer `p`
/// (window points) in a `window` (w, h).
pub fn place(p: [f32; 2], size: [f32; 2], window: [f32; 2], pill: Option<PillBand>) -> [f32; 2] {
    let [px, py] = p;
    let [w, h] = size;
    let [ww, wh] = window;
    // Vertical: below, else above, else as low as the window lets it (beside the pointer).
    let below = py + GAP;
    let above = py - GAP - h;
    let y = if below + h <= wh - MARGIN {
        below
    } else if above >= MARGIN {
        above
    } else {
        // Fits neither: pinned to the window's bottom margin (top margin when taller than the
        // window), so it covers as little above the pointer as it can.
        (wh - MARGIN - h).max(MARGIN)
    };
    // The date pill under the plot: a card reaching down to it hangs beyond the pill's end.
    let (right, left) = match pill {
        Some(b) if y + h >= b.top && y <= b.bottom => (
            (px + GAP).max(b.right + PILL_CLEAR),
            (px - GAP).min(b.left - PILL_CLEAR) - w,
        ),
        _ => (px + GAP, px - GAP - w),
    };
    // Horizontal: right, else left, else clamped on the side with more room.
    let x = if right + w <= ww - MARGIN {
        right
    } else if left >= MARGIN {
        left
    } else {
        let start = if ww - px >= px { right } else { left };
        start.min(ww - MARGIN - w).max(MARGIN)
    };
    [x, y]
}

/// How many of a merged dot's `members` the event card lists so the card stays inside the
/// window: `want` (the 8 it lists at most), fewer when the window is short. `base` is the
/// card's height without its event list and `list_h(rows, more)` the list's height with
/// `rows` rows and, when `more`, the "+ N more events" line; at least one row stays.
pub fn rows_that_fit(
    want: usize,
    members: usize,
    base: f32,
    window_h: f32,
    list_h: impl Fn(usize, bool) -> f32,
) -> usize {
    let room = window_h - 2.0 * MARGIN - base;
    let want = want.min(members);
    (1..=want)
        .rev()
        .find(|&n| list_h(n, members > n) <= room)
        .unwrap_or(1.min(want))
}

#[cfg(test)]
mod tests {
    use super::*;
    const CARD: [f32; 2] = [300.0, 250.0];

    fn inside(r: [f32; 2], size: [f32; 2], win: [f32; 2]) -> bool {
        r[0] >= MARGIN
            && r[1] >= MARGIN
            && r[0] + size[0] <= win[0] - MARGIN
            && r[1] + size[1] <= win[1] - MARGIN
    }

    fn band(top: f32, left: f32, right: f32) -> Option<PillBand> {
        Some(PillBand {
            top,
            bottom: top + 15.0,
            left,
            right,
        })
    }

    #[test]
    fn every_pointer_position_with_a_pill_stays_inside() {
        let win = [1000.0, 700.0];
        let mut x = 0.0;
        while x <= win[0] {
            // The pill clamped inside a plot from 60 to 940.
            let l = (x - 50.0f32).clamp(60.0, 840.0);
            let pill = band(560.0, l, l + 100.0);
            let mut y = 0.0;
            while y <= win[1] {
                let r = place([x, y], CARD, win, pill);
                assert!(inside(r, CARD, win), "at {x},{y}: {r:?}");
                y += 25.0;
            }
            x += 10.0;
        }
    }

    #[test]
    fn every_pointer_position_stays_inside() {
        for win in [[1440.0, 900.0], [1000.0, 700.0], [800.0, 600.0]] {
            for size in [[262.0, 124.0], [300.0, 250.0], [320.0, 420.0]] {
                let mut x = 0.0;
                while x <= win[0] {
                    let mut y = 0.0;
                    while y <= win[1] {
                        let r = place([x, y], size, win, None);
                        assert!(inside(r, size, win), "{win:?} {size:?} at {x},{y}: {r:?}");
                        y += 25.0;
                    }
                    x += 25.0;
                }
            }
        }
    }
}
