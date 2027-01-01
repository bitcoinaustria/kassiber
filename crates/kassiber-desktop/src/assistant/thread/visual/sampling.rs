//! Screen-space reduction only. Indices always refer to the unmodified snapshot.
use std::ops::Range;

/// Consecutive, nearly equal spans. No trailing partial column or dropped tail.
pub(super) fn span(index: usize, columns: usize, rows: usize) -> Range<usize> {
    index * rows / columns..(index + 1) * rows / columns
}

/// Source indices of the lowest and highest observations, ignoring gaps.
pub(super) fn extrema(values: &[Option<f64>], range: Range<usize>) -> Option<(usize, usize)> {
    let mut known = range.filter_map(|i| values.get(i).copied().flatten().map(|v| (i, v)));
    let first = known.next()?;
    let (mut low, mut high) = (first, first);
    for point in known {
        if point.1 < low.1 {
            low = point;
        }
        if point.1 > high.1 {
            high = point;
        }
    }
    Some((low.0, high.0))
}

/// Retain the first, last and both extremes in each horizontal interval,
/// in source order. Never connect two retained points across a missing value.
pub(super) fn line(values: &[Option<f64>], width: f32) -> Vec<usize> {
    let n = values.len();
    let columns = ((width / 2.) as usize).max(1);
    if n <= columns * 4 {
        return (0..n).collect();
    }
    let mut indices = Vec::with_capacity(columns * 4);
    let mut next = 0;
    for i in 0..columns {
        let range = span(i, columns, n);
        let Some((low, high)) = extrema(values, range.clone()) else {
            continue;
        };
        let mut known = range.filter(|&j| values[j].is_some());
        let first = known.next().unwrap();
        let last = known.next_back().unwrap_or(first);
        for j in [first, low.min(high), low.max(high), last] {
            if j < next {
                continue;
            }
            if let Some(gap) = values[next..j].iter().position(Option::is_none) {
                indices.push(next + gap);
            }
            indices.push(j);
            next = j + 1;
        }
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_plot_retains_spikes_in_order_and_separates_runs() {
        let mut values = vec![Some(0.); 2401];
        values[11] = Some(72.);
        values[12] = None;
        values[13] = Some(-89.);
        values[70..180].fill(None);
        values[117] = Some(0.5);
        let short = line(&values, 80.);
        assert!(short.len() < line(&values, 800.).len());
        assert_eq!(short.first(), Some(&0));
        assert_eq!(short.last(), Some(&2400));
        assert!(short.windows(3).any(|s| s == [11, 12, 13]));
        assert!(short.contains(&117));
        for w in short.windows(2) {
            assert!(w[0] < w[1]);
            if values[w[0]].is_some() && values[w[1]].is_some() {
                assert!(values[w[0]..w[1]].iter().all(Option::is_some));
            }
        }
        assert_eq!(line(&values, 1400.), (0..values.len()).collect::<Vec<_>>());
    }

    #[test]
    fn bar_spans_cover_every_row_and_keep_both_signs() {
        let indices: Vec<_> = (0..83).flat_map(|i| span(i, 83, 2003)).collect();
        assert_eq!(indices, (0..2003).collect::<Vec<_>>());
        assert_eq!(
            extrema(&[None, Some(9.), Some(-3.), Some(2.)], 0..4),
            Some((2, 1))
        );
        assert_eq!(extrema(&[None; 8], 0..8), None);
    }
}
