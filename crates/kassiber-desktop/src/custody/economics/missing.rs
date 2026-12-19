//! A possible missing wallet, expanded inline with the known endpoints.
use super::super::{
    model::msat_sats,
    route::{Search, Tab, entity_id},
    select, show_transaction,
};
use super::*;

fn msat(raw: &Value) -> Option<i128> {
    raw.as_str()?.parse::<i64>().ok().map(i128::from)
}

fn sats(raw: &Value) -> String {
    msat(raw).map(msat_sats).unwrap_or_else(|| "—".into())
}

// A signed change between two displayed observations carries no fee classification.
fn change(before: &Value, after: &Value) -> Option<String> {
    let n = msat(after)? - msat(before)?;
    Some(match n.cmp(&0) {
        std::cmp::Ordering::Less => format!("−{}", msat_sats(-n)),
        std::cmp::Ordering::Greater => format!("+{}", msat_sats(n)),
        std::cmp::Ordering::Equal => msat_sats(0),
    })
}

struct Point {
    label: String,
    amount: String,
    delta: Option<String>,
    side: Option<&'static str>,
}

fn points(balances: &[Value]) -> Vec<Point> {
    balances
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let side = if i == 0 {
                Some("out")
            } else if i + 1 == balances.len() {
                Some("in")
            } else {
                None
            };
            Point {
                label: side
                    .map(l)
                    .unwrap_or_else(|| tr("review:economics.hop", &[("n", &i.to_string())])),
                amount: sats(b),
                delta: i.checked_sub(1).and_then(|prev| change(&balances[prev], b)),
                side,
            }
        })
        .collect()
}

fn marker(tk: &Tk, p: &Point) -> El {
    let known = p.side.is_some();
    let color = if known { tk.sky.text } else { tk.muted_fg };
    row()
        .size(tk.r(1.85), tk.r(1.85))
        .center()
        .radius(tk.r(1.))
        .fill(if known {
            tk.sky.solid.alpha(0.16)
        } else {
            tk.fg.alpha(0.06)
        })
        .child(ic(
            if known {
                &I::WALLET_CARDS
            } else {
                &I::CIRCLE_DASHED
            },
            tk.r(1.05),
            color,
        ))
        .a11y_hidden()
}

fn track(tk: &Tk, p: &Point) -> El {
    // Each point contributes half the connector on either side of its marker.
    let half = |visible: bool, arrow: bool| {
        let mut stem = row().w(0.).grow(1.).center_y().a11y_hidden();
        if visible {
            stem = stem.child(rune::el().grow(1.).h(1.).fill(tk.muted_fg.alpha(0.5)));
            if arrow {
                stem = stem.child(ic(&I::CHEVRON_RIGHT, tk.r(0.8), tk.muted_fg));
            }
        }
        stem
    };
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.3))
        .child(half(p.side != Some("out"), true))
        .child(marker(tk, p))
        .child(half(p.side != Some("in"), false))
}

fn path(tk: &Tk, v: &Value, width: f32) -> El {
    let points = points(arr(v, "balances_msat"));
    let measure = ui::table::text_width;
    let amount_font = c::tnum(tk.tbase(600.));
    let delta_font = c::tnum(tk.txs(500.));
    let cell = points
        .iter()
        .map(|p| measure(&p.label, tk.txs(400.)).max(measure(&p.amount, amount_font)))
        .fold(tk.r(5.), f32::max)
        + tk.r(0.45);
    let link = points
        .iter()
        .filter_map(|p| p.delta.as_deref())
        .map(|s| measure(s, delta_font))
        .fold(0., f32::max)
        + tk.r(0.8);
    let wide = width >= cell * points.len() as f32 + link * points.len().saturating_sub(1) as f32;
    let mut path = if wide { row() } else { col() }.w_full().py(tk.r(0.35));
    for (i, p) in points.iter().enumerate() {
        let label = hint(tk, p.label.clone()).color(if p.side.is_some() {
            tk.sky.text
        } else {
            tk.muted_fg
        });
        let amount = strong(tk, p.amount.clone()).font(amount_font);
        let delta = p
            .delta
            .as_ref()
            .map(|s| hint(tk, s.clone()).font(delta_font));
        let mut node = if wide {
            if i > 0 {
                path = path.child(
                    row()
                        .key(format!("path-change-{i}"))
                        .w(link)
                        .h(tk.r(1.85))
                        .center()
                        .children(delta),
                );
            }
            col()
                .w(0.)
                .grow(1.)
                .center_y()
                .gap(tk.r(0.15))
                .child(track(tk, p))
                .child(amount)
                .child(label)
        } else {
            let name = row()
                .center_y()
                .gap(tk.r(0.5))
                .child(marker(tk, p))
                .child(label);
            let values = row()
                .center_y()
                .gap(tk.r(0.8))
                .flex_wrap()
                .justify_end()
                .children(delta)
                .child(amount);
            line(tk).py(tk.r(0.2)).child(name).child(values)
        };
        if let Some(side) = p.side
            && let Some(id) = entity_id(v[side]["transaction_id"].as_str())
        {
            node = node
                .role("button")
                .focusable(true)
                .help(l(if side == "out" {
                    "inspectSend"
                } else {
                    "inspectReceipt"
                }))
                .radius(tk.r(0.4))
                .hover(tk.row_hover)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| show_transaction(a, &id, None));
        }
        path = path.child(node.key(format!("path-point-{i}")));
    }
    path
}

pub(super) fn view(tk: &Tk, v: &Value, width: f32, dev: bool) -> El {
    let pad = tk.r(0.85);
    let path = path(tk, v, width - 2. * pad);
    let mut footer = line(tk)
        .child(hint(
            tk,
            l(if v["competing"] == true {
                "pathCompeting"
            } else {
                "pathHint"
            }),
        ))
        .child(strong(
            tk,
            format!("{} · {}", l("difference"), sats(&v["difference_msat"])),
        ));
    if dev && let Some(gap) = entity_id(v["gap_id"].as_str()) {
        footer = footer.child(
            button(
                tk,
                "path-review",
                Variant::Ghost,
                Size::Xs,
                Some(&I::ARROW_UP_RIGHT),
                &l("pathReview"),
                true,
            )
            .on_press(move |a: &mut App| {
                select(
                    a,
                    Search {
                        advanced: true,
                        tab: Some(Tab::Gaps),
                        gap: Some(gap.clone()),
                        ..Default::default()
                    },
                )
            }),
        );
    }
    col()
        .w_full()
        .px(pad)
        .pb(tk.r(0.8))
        .gap(tk.r(0.35))
        .child(path)
        .child(footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_use_adjacent_observations_and_preserve_missing_amounts() {
        let values = json!(["997000000", "996000000", "995000000", "987000000"]);
        let path = points(values.as_array().unwrap());
        assert!(path[0].delta.is_none());
        assert_eq!(path[1].delta, Some(format!("−{}", msat_sats(1_000_000))));
        assert_eq!(path[3].delta, Some(format!("−{}", msat_sats(8_000_000))));
        assert_eq!(change(&Value::Null, &values[1]), None);
    }
}
