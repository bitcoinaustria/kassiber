//! A possible missing wallet, expanded inline with the known endpoints.
use super::super::{
    model::msat_sats,
    route::{Search, Tab, entity_id},
    select, show_transaction,
};
use super::*;

fn sats(raw: &Value) -> String {
    raw.as_str()
        .and_then(|s| s.parse().ok())
        .map(msat_sats)
        .unwrap_or_else(|| "—".into())
}

pub(super) fn view(tk: &Tk, v: &Value, width: f32, dev: bool) -> El {
    let balances = arr(v, "balances_msat");
    let wide = width >= tk.r(3. + balances.len() as f32 * 10.);
    let mut path = if wide { row().center_y() } else { col() }
        .w_full()
        .gap(tk.r(0.45))
        .py(tk.r(0.4));
    for (i, balance) in balances.iter().enumerate() {
        if i > 0 {
            path = path.child(
                ic(
                    if wide {
                        &I::ARROW_RIGHT
                    } else {
                        &I::ARROW_DOWN
                    },
                    tk.r(1.),
                    tk.muted_fg,
                )
                .key(format!("path-arrow-{i}"))
                .a11y_hidden(),
            );
        }
        let endpoint = if i == 0 {
            Some(("out", "inspectSend"))
        } else if i + 1 == balances.len() {
            Some(("in", "inspectReceipt"))
        } else {
            None
        };
        let mut node = if wide { col() } else { line(tk) }
            .gap(tk.r(0.25))
            .min_w(0.);
        let (icon, color, label) = if let Some((side, _)) = endpoint {
            (&I::WALLET_CARDS, tk.sky.text, l(side))
        } else {
            (
                &I::CIRCLE_DASHED,
                tk.muted_fg,
                tr("review:economics.hop", &[("n", &i.to_string())]),
            )
        };
        node = node
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.4))
                    .child(ic(icon, tk.r(1.), color).a11y_hidden())
                    .child(hint(tk, label).color(color)),
            )
            .child(strong(tk, sats(balance)));
        if let Some((side, action)) = endpoint
            && let Some(id) = entity_id(v[side]["transaction_id"].as_str())
        {
            node = node
                .role("button")
                .focusable(true)
                .help(l(action))
                .hover(tk.row_hover)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| show_transaction(a, &id, None));
        }
        let node = node
            .key(format!("path-point-{i}"))
            .px(tk.r(0.45))
            .py(tk.r(0.35))
            .radius(tk.r(0.35));
        path = path.child(if wide {
            node.w(0.).grow(1.)
        } else {
            node.w_full()
        });
    }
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
        .px(tk.r(0.85))
        .pb(tk.r(0.8))
        .gap(tk.r(0.35))
        .child(path)
        .child(footer)
}
