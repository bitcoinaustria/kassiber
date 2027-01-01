//! A terminal calculation has no tool call to reopen or page to navigate to.
//! Derive its figure, hover values and CSV from the same validated snapshot.
use super::*;

pub(in crate::assistant::thread) fn local_chart(
    id: &str,
    index: usize,
    result: &Value,
) -> Option<Visual> {
    let chart = &result["chart"];
    if !crate::analysis_chart::valid(
        chart["kind"].as_str()?,
        chart["title"].as_str()?,
        chart["unit"].as_str()?,
        chart["table"].as_str()?,
    ) {
        return None;
    }
    Some(Visual {
        call_id: format!("local-{id}-{index}"),
        source: "analysis",
        visual: chart.clone(),
        data: Value::Null,
    })
}

fn rows(v: &Visual) -> impl Iterator<Item = Vec<&str>> {
    v.visual["table"]
        .as_str()
        .unwrap_or_default()
        .split('\n')
        .map(|r| r.split('\t').collect())
}

fn value(cell: &str) -> String {
    if cell.is_empty() {
        t("assistant:visual.unknownValue")
    } else {
        crate::format::decimal_input(cell)
    }
}

pub(super) fn table(v: &Visual) -> Table {
    let mut rows = rows(v);
    let columns = rows
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let rows = rows
        .map(|row| {
            row.into_iter()
                .enumerate()
                .map(|(i, s)| {
                    if i == 0 {
                        (s.to_owned(), Some(s.to_owned()), false)
                    } else {
                        (value(s), (!s.is_empty()).then(|| s.to_owned()), true)
                    }
                })
                .collect()
        })
        .collect();
    Table { columns, rows }
}

// Validated chart cells are plain signed decimals. Only drawing uses f64.
fn extrema<'a>(cells: impl Iterator<Item = &'a str>) -> Option<(&'a str, &'a str)> {
    fn parts(cell: &str) -> (bool, usize, &str, &str) {
        let abs = cell.trim_start_matches('-');
        let (whole, frac) = abs.split_once('.').unwrap_or((abs, ""));
        let whole = whole.trim_start_matches('0');
        let frac = frac.trim_end_matches('0');
        (
            cell.starts_with('-') && !(whole.is_empty() && frac.is_empty()),
            whole.len(),
            whole,
            frac,
        )
    }
    let less = |a: &str, b: &str| {
        let a = parts(a);
        let b = parts(b);
        if a.0 { a > b } else { !b.0 && a < b }
    };
    let mut cells = cells.filter(|s| !s.is_empty());
    let first = cells.next()?;
    Some(cells.fold((first, first), |(lo, hi), s| {
        (
            if less(s, lo) { s } else { lo },
            if less(hi, s) { s } else { hi },
        )
    }))
}

#[test]
fn tooltip_extrema_compare_original_digits() {
    assert_eq!(
        extrema(["", "9007199254740993", "9007199254740992"].into_iter()),
        Some(("9007199254740992", "9007199254740993"))
    );
    assert_eq!(
        extrema(["-01.02", "-1.0201", "-1.2", "-0.00", "0.0"].into_iter()),
        Some(("-1.2", "-0.00"))
    );
    assert_eq!(extrema(["", ""].into_iter()), None);
}

pub(super) fn plot(app: &App, tk: &Tk, v: &Visual, key: &str, expanded: bool) -> El {
    let mut data = rows(v);
    let header = data.next().unwrap_or_default();
    let rows: Vec<_> = data.collect();
    let labels: Vec<_> = rows.iter().map(|r| r[0].to_owned()).collect();
    let colors = palette(tk).series;
    let series_key = format!("asst-visual-{}-type", v.call_id);
    let kind = choice(
        app,
        &series_key,
        v.visual["kind"].as_str().unwrap_or("line"),
    );
    let bars = kind == "bar";
    let names: Vec<_> = header[1..]
        .iter()
        .enumerate()
        .map(|(i, s)| (s.to_string(), colors[i]))
        .collect();
    // Scale only the drawing coordinates. A sat fraction and a large fiat
    // total both need distinct axis ticks. Tooltip and table stay exact.
    let mut lines: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(i, (_, color))| Series {
            values: rows.iter().map(|r| r[i + 1].parse::<f64>().ok()).collect(),
            color: *color,
            area: names.len() == 1,
            step: false,
            width: tk.r(0.125),
        })
        .collect();
    let max = lines
        .iter()
        .flat_map(|l| l.values.iter().flatten())
        .map(|x| x.abs())
        .fold(0., f64::max);
    let scale = if max > 0. && !(0.01..100_000.).contains(&max) {
        10_f64.powf(max.log10().floor())
    } else {
        1.
    };
    for y in lines.iter_mut().flat_map(|l| l.values.iter_mut().flatten()) {
        *y /= scale;
    }
    let tick = |y: f64| {
        if scale == 1. || y.abs() < 1e-10 {
            number(y, 5, 0)
        } else {
            crate::format::decimal_input(&format!("{:.2e}", y * scale))
        }
    };
    let tip = |range: std::ops::Range<usize>| {
        let first = rows[range.start][0];
        let title = if range.len() == 1 {
            first.to_owned()
        } else {
            format!("{first} – {}", rows[range.end - 1][0])
        };
        let items = names
            .iter()
            .enumerate()
            .map(|(j, (name, color))| {
                let label = match extrema(rows[range.clone()].iter().map(|row| row[j + 1])) {
                    Some((lo, hi)) if lo != hi => format!("{} … {}", value(lo), value(hi)),
                    Some((i, _)) => value(i),
                    None => value(""),
                };
                tip_row(Some(*color), name.clone(), label)
            })
            .collect();
        (title, items)
    };
    let controls = segmented_choice(
        tk,
        &format!("{key}-type"),
        &series_key,
        t("assistant:visual.chartType"),
        &kind,
        vec![
            ("line".into(), t("assistant:visual.line")),
            ("bar".into(), t("assistant:visual.bar")),
        ],
    );
    let missing = lines
        .iter()
        .flat_map(|l| &l.values)
        .filter(|v| v.is_none())
        .count();
    let mut footer = row()
        .w_full()
        .flex_wrap()
        .center_y()
        .justify_between()
        .gap(tk.r(0.5))
        .child(legend(tk, &names));
    if missing > 0 {
        footer = footer.child(
            text(tc("assistant:visual.missing", missing, &[]))
                .font(tk.t2xs(400.))
                .color(tk.muted_fg),
        );
    }
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(tk.r(0.5))
                .child(
                    text(format!(
                        "{} · {}",
                        header[0],
                        v.visual["unit"].as_str().unwrap_or_default()
                    ))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg)
                    .truncate()
                    .min_w(0.)
                    .shrink(),
                )
                .child(controls),
        )
        .child(axis_chart(
            app,
            tk,
            format!("{key}-plot"),
            &lines,
            bars,
            &labels,
            tk.r(0.75),
            if expanded { tk.r(20.) } else { tk.r(12.) },
            (tk.r(0.5), tk.r(0.75)),
            &tick,
            &tip,
        ))
        .child(footer)
}

#[test]
fn dense_snapshot_exports_every_original_row() {
    let mut source = String::from("Day\tBTC");
    for i in 1..=2400 {
        source.push_str(&format!("\n{i}\t{i}"));
    }
    source.push_str("\n2401\t\n2402\t-0.00000000001");
    let result =
        serde_json::json!({"chart":{"kind":"line","title":"Flow","unit":"BTC","table":source}});
    let chart = local_chart("test", 0, &result).unwrap();
    let full = table(&chart);
    assert_eq!(full.rows.len(), 2402);
    assert_eq!(table_csv(&full), source.replace('\t', ","));
}

#[test]
fn replay_keeps_decimal_cells_and_gaps_but_never_trusts_formula_cells() {
    let mut result = serde_json::json!({"chart":{"kind":"bar","title":"Flow","unit":"BTC",
        "table":"Day\tIn\tOut\n=1\t9007199254740993\t\nB\t0\t-0.00000000001"}});
    let chart = local_chart("test", 0, &result).unwrap();
    assert_eq!(
        table_csv(&table(&chart)),
        "Day,In,Out\n'=1,9007199254740993,\nB,0,-0.00000000001"
    );
    result["chart"]["table"] = Value::from("Day\tValue\nx\t=1");
    assert!(local_chart("test", 0, &result).is_none());
}
