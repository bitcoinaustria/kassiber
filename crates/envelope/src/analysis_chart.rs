//! Shared by the calculation host and desktop history reader. Only inert
//! labels and plain decimal cells cross this boundary, never drawing code.
pub fn label(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.trim() == s
        && s.chars().count() <= max
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn decimal(cell: &str) -> bool {
    if cell.is_empty() {
        return true; // missing observation
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let unsigned = cell.strip_prefix('-').unwrap_or(cell);
    cell.len() <= 64
        && unsigned.split_once('.').map_or_else(
            || digits(unsigned),
            |(whole, fraction)| digits(whole) && digits(fraction),
        )
}

pub fn valid(kind: &str, title: &str, unit: &str, table: &str) -> bool {
    if !matches!(kind, "line" | "bar")
        || !label(title, 80)
        || !label(unit, 16)
        || table.len() > 32 * 1024
    {
        return false;
    }
    let mut lines = table.split('\n');
    let columns: Vec<_> = lines
        .next()
        .unwrap_or_default()
        .split('\t')
        .take(6)
        .collect();
    if !(2..=5).contains(&columns.len())
        || columns
            .iter()
            .enumerate()
            .any(|(i, s)| !label(s, 48) || columns[..i].contains(s))
    {
        return false;
    }
    let mut observed = false;
    for line in lines {
        let mut cells = line.split('\t');
        if !label(cells.next().unwrap_or_default(), 80) {
            return false;
        }
        for _ in 1..columns.len() {
            let Some(cell) = cells.next() else {
                return false;
            };
            if !decimal(cell) {
                return false;
            }
            observed |= !cell.is_empty();
        }
        if cells.next().is_some() {
            return false;
        }
    }
    observed
}

#[test]
fn validate_on_publication_and_replay() {
    let accepts = |table| valid("line", "Prices", "EUR", table);
    assert!(accepts(
        "Date\tPrice\tBasis\nA\t\t-0.00000000001\nB\t9007199254740993\t0"
    ));
    for bad in [
        "",
        "A\tB",
        "A\tA\nx\t2",
        "A\tB\nx\t",
        "A\tB\nx\t1\ny",
        "A\tB\nx\t2\t3",
        "A\tB\nx\t=1",
        "A\tB\n\u{202e}X\t2",
        "A\tB\nx\t1e999",
        "A\tB\nx\tNaN",
        "A\tB\nx\t+2",
        "A\tB\nx\t.",
    ] {
        assert!(!accepts(bad), "{bad}");
    }
    let full = format!("xx\ty{}", "\nx\t1".repeat(8191));
    assert_eq!(full.len(), 32 * 1024);
    assert!(accepts(&full));
    assert!(!accepts(&format!("{full}0")));
    assert!(!valid("html", "title", "units", "x\ty\nx\t1"));
}
