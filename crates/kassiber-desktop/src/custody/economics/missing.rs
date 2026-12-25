//! A possible missing wallet, expanded inline with the known endpoints.
use super::super::{
    model::msat_sats,
    route::{Search, Tab, entity_id},
    select,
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

fn points(tk: &Tk, v: &Value) -> Vec<track::Point> {
    let balances = arr(v, "balances_msat");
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
            let transaction = side.and_then(|k| entity_id(v[k]["transaction_id"].as_str()));
            track::Point {
                marker: marker(tk, side.is_some()),
                mark: asset_mark(&v["out"]),
                provider: None,
                inferred_after: i + 1 < balances.len(),
                caption: None,
                accent: side.is_some(),
                help: transaction.as_ref().map(|_| {
                    l(if i == 0 {
                        "inspectSend"
                    } else {
                        "inspectReceipt"
                    })
                }),
                transaction,
                label: side
                    .map(l)
                    .unwrap_or_else(|| tr("review:economics.hop", &[("n", &i.to_string())])),
                amount: sats(b),
                delta: i.checked_sub(1).and_then(|prev| change(&balances[prev], b)),
                fees: Vec::new(),
            }
        })
        .collect()
}

fn marker(tk: &Tk, known: bool) -> El {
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

pub(super) fn view(tk: &Tk, v: &Value, width: f32, dev: bool, frame: Option<u8>) -> El {
    let pad = tk.r(0.85);
    let path = track::view(tk, points(tk, v), width - 2. * pad, None, frame);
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
        .pb(tk.r(0.75))
        .gap(tk.r(0.375))
        .child(path)
        .child(footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_use_adjacent_observations_and_preserve_missing_amounts() {
        let values = json!(["997000000", "996000000", "995000000", "987000000"]);
        let path = points(&Tk::new(true, 1.), &json!({"balances_msat":values}));
        assert_eq!(
            path.iter().map(|p| p.inferred_after).collect::<Vec<_>>(),
            [true, true, true, false]
        );
        assert!(path[0].delta.is_none());
        assert_eq!(path[1].delta, Some(format!("−{}", msat_sats(1_000_000))));
        assert_eq!(path[3].delta, Some(format!("−{}", msat_sats(8_000_000))));
        assert_eq!(change(&Value::Null, &values[1]), None);
    }
}
