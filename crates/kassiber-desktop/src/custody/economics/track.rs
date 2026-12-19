//! A shared, width-aware path for expanded matches. Each point owns its
//! displayed amount. Only observed transaction IDs make a point interactive.
use super::super::{route::entity_id, show_transaction};
use super::*;

pub(super) struct Point {
    pub marker: El,
    pub label: String,
    pub amount: String,
    pub caption: Option<String>,
    pub delta: Option<String>,
    pub accent: bool,
    pub help: Option<String>,
    pub transaction: Option<String>,
}

impl Point {
    pub fn leg(tk: &Tk, event: &Value, side: &str, in_route: bool) -> Self {
        let v = &event[side];
        // A standalone trade quotes a price per BTC. Keep Bitcoin amounts
        // consistent in sats along a route, including a sale after a split.
        let sats = in_route || !matches!(s(event, "kind"), "buy" | "sell");
        let (value, note) = leg_value(event, side, sats);
        let label = match s(v, "basis") {
            "payment" if side == "out" => l("paid"),
            "payment" => l("received"),
            "missing" if event["market_value"].is_string() => l("market_value"),
            _ => note.unwrap_or_else(|| l(side)),
        };
        let transaction = entity_id(v["transaction_id"].as_str());
        Self {
            marker: asset_icon(tk, v, true),
            label,
            amount: value,
            caption: None,
            delta: None,
            accent: transaction.is_some(),
            help: transaction.as_ref().map(|_| {
                l(if side == "out" {
                    "inspectSend"
                } else {
                    "inspectReceipt"
                })
            }),
            transaction,
        }
    }
}

pub(super) fn pair(tk: &Tk, event: &Value, width: f32, step: Option<usize>) -> El {
    let points = ["out", "in"].map(|side| Point::leg(tk, event, side, step.is_some()));
    view(tk, points.into(), width, step)
}

fn track(tk: &Tk, marker: El, first: bool, last: bool) -> El {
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
        .child(half(!first, true))
        .child(marker)
        .child(half(!last, false))
}

pub(super) fn view(tk: &Tk, points: Vec<Point>, width: f32, step: Option<usize>) -> El {
    let len = points.len();
    let measure = ui::table::text_width;
    let amount_font = c::tnum(tk.tbase(600.));
    let delta_font = c::tnum(tk.txs(500.));
    let cell = points
        .iter()
        .map(|p| {
            measure(&p.label, tk.txs(400.))
                .max(measure(&p.amount, amount_font))
                .max(
                    p.caption
                        .as_deref()
                        .map_or(0., |s| measure(s, tk.txs(400.))),
                )
        })
        .fold(tk.r(5.), f32::max)
        + tk.r(0.45);
    let link = points
        .iter()
        .filter_map(|p| p.delta.as_deref())
        .map(|s| measure(s, delta_font))
        .map(|w| w + tk.r(0.8))
        .fold(0., f32::max);
    let wide = width >= cell * len as f32 + link * len.saturating_sub(1) as f32;
    let mut path = if wide { row() } else { col() }.w_full().py(tk.r(0.35));
    for (i, p) in points.into_iter().enumerate() {
        let label = hint(tk, p.label).color(if p.accent { tk.sky.text } else { tk.muted_fg });
        let amount = strong(tk, p.amount).font(amount_font);
        let caption = p.caption.map(|s| hint(tk, s));
        let delta = p.delta.map(|s| hint(tk, s).font(delta_font));
        let mut node = if wide {
            if i > 0 && link > 0. {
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
                .child(track(tk, p.marker, i == 0, i + 1 == len))
                .child(amount)
                .child(label)
                .children(caption)
        } else {
            let name = row()
                .center_y()
                .gap(tk.r(0.5))
                .child(p.marker)
                .child(col().min_w(0.).shrink().child(label).children(caption));
            let values = row()
                .center_y()
                .gap(tk.r(0.8))
                .flex_wrap()
                .justify_end()
                .children(delta)
                .child(amount);
            line(tk).py(tk.r(0.2)).child(name).child(values)
        };
        if let Some(help) = p.help {
            node = node.help(help);
        }
        if let Some(id) = p.transaction {
            node = node
                .role("button")
                .focusable(true)
                .radius(tk.r(0.4))
                .hover(tk.row_hover)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| show_transaction(a, &id, None));
        }
        let key = match step {
            Some(n) => format!("route-step-{n}-point-{i}"),
            None => format!("path-point-{i}"),
        };
        path = path.child(node.key(key));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cash_labels_distinguish_local_estimates_imports_and_actual_payments() {
        let tk = Tk::new(true, 1.);
        let mut v = json!({"kind":"buy","market_value":"470",
            "out":{"basis":"missing","asset":"EUR"},"in":{"asset":"BTC","amount":"0.005"}});
        let estimate = Point::leg(&tk, &v, "out", false);
        assert_eq!(estimate.label, l("market_value"));
        assert_eq!(estimate.amount, format!("≈ {}", amount("470", "EUR")));
        v["market_value"] = Value::Null;
        let unknown = Point::leg(&tk, &v, "out", false);
        assert_eq!(unknown.label, l("noAmount"));
        assert_eq!(unknown.amount, "—");
        v["out"]["amount"] = json!("480");
        for (basis, key) in [
            ("reported", "reported"),
            ("consideration", "consideration"),
            ("payment", "paid"),
        ] {
            v["out"]["basis"] = json!(basis);
            let point = Point::leg(&tk, &v, "out", false);
            assert_eq!(point.amount, amount("480", "EUR"));
            assert_eq!(point.label, l(key));
            assert!(point.transaction.is_none());
        }
    }

    #[test]
    fn a_sale_in_a_route_keeps_the_same_unit_as_the_preceding_transfer() {
        let tk = Tk::new(true, 1.);
        let v = json!({"kind":"sell","out":{"asset":"BTC","amount":"0.003","msat":"300000000"},
            "in":{"basis":"payment","asset":"EUR","amount":"301"}});
        assert_eq!(
            Point::leg(&tk, &v, "out", false).amount,
            amount("0.003", "BTC")
        );
        assert_eq!(
            Point::leg(&tk, &v, "out", true).amount,
            crate::custody::model::msat_sats(300000000)
        );
        assert_eq!(Point::leg(&tk, &v, "in", true).label, l("received"));
    }

    #[test]
    fn each_station_uses_only_its_own_transaction_and_preserves_sub_sats() {
        let tk = Tk::new(true, 1.);
        let mut v = json!({"kind":"payout","transaction_id":"parent",
            "out":{"transaction_id":"send","asset":"BTC","msat":"2001","rail":"bitcoin"},
            "in":{"asset":"BTC","msat":"1951","rail":"lightning"}});
        let send = Point::leg(&tk, &v, "out", false);
        assert_eq!(send.transaction.as_deref(), Some("send"));
        assert_eq!(send.label, l("bitcoin"));
        let payout = Point::leg(&tk, &v, "in", false);
        assert_eq!(payout.label, l("lightning"));
        assert_eq!(payout.amount, crate::custody::model::msat_sats(1951));
        assert!(payout.transaction.is_none());
        v["in"]["transaction_id"] = json!("invalid?tab=other");
        assert!(Point::leg(&tk, &v, "in", false).transaction.is_none());
        v["in"]["transaction_id"] = json!("receipt");
        assert_eq!(
            Point::leg(&tk, &v, "in", false).transaction.as_deref(),
            Some("receipt")
        );
    }
}
