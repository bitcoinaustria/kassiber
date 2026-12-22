//! A shared, width-aware path for expanded matches. Each point owns its
//! displayed amount. Only observed transaction IDs make a point interactive.
use super::super::{route::entity_id, show_transaction};
use super::*;
use crate::ui::pixels::Strip;

// Only the core's itemized charges belong to a conversion. Keep each
// amount in its native unit and the evidence kind available on hover.
pub(super) struct Fee {
    pub text: String,
    evidence: String,
}

impl Fee {
    pub fn view(&self, tk: &Tk) -> El {
        let label = hint(tk, &self.text)
            .font(c::tnum(tk.txs(500.)))
            .group_color(tk.fg);
        label.help(&self.evidence).label(&self.evidence)
    }
}

pub(super) fn fees(event: &Value) -> Vec<Fee> {
    let items = arr(event, "fees");
    items
        .iter()
        .map(|item| {
            let kind = match s(item, "kind") {
                "fiat" => "fee",
                "attested" => "attested",
                "provider" => "providerFee",
                _ => "observedFee",
            };
            let value = detail::leg_amount(item);
            let evidence = format!("{} {value}", l(kind));
            let text = if items.len() == 1 && !matches!(s(item, "kind"), "attested" | "provider") {
                format!("{} {value}", l("fee"))
            } else {
                evidence.clone()
            };
            Fee { text, evidence }
        })
        .collect()
}

pub(super) struct Point {
    pub marker: El,
    /// Colours the links on either side.
    pub mark: AssetMark,
    pub provider: Option<El>,
    pub inferred_after: bool,
    pub label: String,
    pub amount: String,
    pub caption: Option<String>,
    pub delta: Option<String>,
    pub fees: Vec<Fee>,
    pub accent: bool,
    pub help: Option<String>,
    pub transaction: Option<String>,
}

impl Point {
    pub fn leg(marker: El, event: &Value, side: &str, in_route: bool) -> Self {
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
            marker,
            mark: asset_mark(v),
            provider: None,
            inferred_after: side == "out" && unknown_cash(event),
            label,
            amount: value,
            caption: None,
            delta: None,
            fees: if side == "in" {
                fees(event)
            } else {
                Vec::new()
            },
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

pub(super) fn pair(
    tk: &Tk,
    marks: AssetMarks<'_>,
    event: &Value,
    width: f32,
    step: Option<usize>,
) -> El {
    let points = ["out", "in"].map(|side| {
        Point::leg(
            marks.icon(tk, asset_mark(&event[side]), role::ASSET_BADGE_SM),
            event,
            side,
            step.is_some(),
        )
    });
    view(tk, points.into(), width, step, pulse(marks.app))
}

pub(super) fn unknown_cash(event: &Value) -> bool {
    event["out"]["basis"] == "missing" || event["in"]["basis"] == "missing"
}

pub(super) fn dashes(tk: &Tk, width: f32) -> El {
    let mut shape = rune::Shape::new();
    let mut x = 0.;
    while x < width {
        shape = shape.line(
            [x, 1.],
            [(x + tk.r(0.25)).min(width), 1.],
            1.,
            rune::LineCap::Butt,
            tk.muted_fg.alpha(0.6),
        );
        x += tk.r(0.5);
    }
    rune::canvas(shape).size(width, 2.).a11y_hidden()
}

/// The coloured link between two assets. A possible or estimated one is broken into dashes.
pub(super) fn strip(
    tk: &Tk,
    marks: [AssetMark; 2],
    inferred: bool,
    length: f32,
    pitch: f32,
    frame: Option<u8>,
) -> Strip {
    Strip {
        colors: marks.map(|mark| mark.color(tk)),
        pitch,
        columns: Strip::columns(length, pitch, 1, 201),
        dense: true,
        vertical: false,
        reverse: false,
        clear: None,
        dashed: inferred,
        frame,
    }
}

/// The link in a stacked path, with the dashed one explained on hover.
pub(super) fn down(tk: &Tk, marks: [AssetMark; 2], inferred: bool, frame: Option<u8>) -> El {
    let strip = Strip {
        vertical: true,
        columns: 7,
        ..strip(tk, marks, inferred, 0., tk.r(0.1875), frame)
    };
    let link = col()
        .center()
        .child(strip.view(tk).a11y_hidden())
        .child(ic(&I::CHEVRON_DOWN, tk.r(0.625), tk.muted_fg).a11y_hidden());
    if inferred {
        link.help(l("inferred"))
    } else {
        link
    }
}

/// The link between two stations: `length` points centred on their boundary, open in the middle
/// for the `charges` it carries.
fn link(
    tk: &Tk,
    marks: [AssetMark; 2],
    inferred: bool,
    length: f32,
    height: f32,
    charge: f32,
    frame: Option<u8>,
) -> El {
    let pitch = tk.r(0.1875);
    let head = tk.r(0.625);
    // The same room at both ends, so the gap sits under the charges.
    let mut strip = Strip {
        dense: false,
        ..strip(tk, marks, inferred, length - 2. * head, pitch, frame)
    };
    if charge > 0. {
        strip.clear = Some((charge / 2. / pitch).ceil() as i32);
    }
    let (w, h) = strip.size();
    rune::el()
        .absolute(0., 0.)
        .size(length, height)
        .inert()
        .a11y_hidden()
        .child(
            strip
                .view(tk)
                .absolute((length - w) / 2., (height - h) / 2.),
        )
        .child(
            ic(&I::CHEVRON_RIGHT, head, tk.muted_fg)
                .group_color(tk.sky.text)
                .absolute(length - head, (height - head) / 2.),
        )
}

pub(super) fn view(
    tk: &Tk,
    points: Vec<Point>,
    width: f32,
    step: Option<usize>,
    frame: Option<u8>,
) -> El {
    let len = points.len();
    let measure = ui::table::text_width;
    let amount_font = c::tnum(tk.tbase(600.));
    let delta_font = c::tnum(tk.txs(500.));
    let cell = points
        .iter()
        .map(|p| {
            (measure(&p.label, tk.txs(400.)) + if p.provider.is_some() { tk.r(1.25) } else { 0. })
                .max(measure(&p.amount, amount_font))
                .max(
                    p.caption
                        .as_deref()
                        .map_or(0., |s| measure(s, tk.txs(400.))),
                )
        })
        .fold(tk.r(5.), f32::max)
        + tk.r(0.45);
    let widths: Vec<_> = points
        .iter()
        .map(|p| {
            p.delta
                .iter()
                .chain(p.fees.iter().map(|f| &f.text))
                .map(|s| measure(s, delta_font) + tk.r(0.55))
                .fold(0., f32::max)
        })
        .collect();
    // Stations own equal columns. A link straddles the boundary between two of them and leaves
    // the width of its charges clear. With no room for pixels beside them, the path stacks.
    let link_space = widths.iter().copied().fold(0., f32::max) + tk.r(5.6);
    let wide = width >= cell.max(link_space) * len as f32;
    let height = points
        .iter()
        .map(|p| tk.r(p.fees.len() as f32))
        .fold(tk.r(2.), f32::max);
    let mut path = if wide { row() } else { col() }
        .w_full()
        .py(tk.r(0.35))
        .hover_motion_within(fade(), fade());
    let length = (width / len as f32 - tk.r(role::ASSET_BADGE_SM.1) - tk.r(0.45)).max(0.);
    let mut before: Option<(AssetMark, bool)> = None;
    for (i, p) in points.into_iter().enumerate() {
        let key = match step {
            Some(n) => format!("route-step-{n}-point-{i}"),
            None => format!("path-point-{i}"),
        };
        // The fee straddles the boundary between two points. Paint focus
        // on the symbol, so the adjacent point cannot cover the fee.
        let marker = p
            .marker
            .group_scale(1.08)
            .focus_ring_for(key.clone(), 1.5, 2., tk.sky.text)
            .focus_ring_radius(tk.r(1.));
        let charge = widths[i];
        let here = p.mark;
        let label = hint(tk, p.label).color(if p.accent { tk.sky.text } else { tk.muted_fg });
        let label = row()
            .center_y()
            .gap(tk.r(0.35))
            .children(p.provider)
            .child(label.min_w(0.).shrink());
        let amount = strong(tk, p.amount)
            .font(amount_font)
            .group_color(tk.sky.text);
        // Never hide a cash basis, a rail without a transaction, or a gap.
        // Only a focusable station can defer the extra timestamp line.
        let caption = p.caption.map(|s| {
            let caption = hint(tk, s);
            if p.transaction.is_some() {
                caption.on_reveal().group_color(tk.sky.text)
            } else {
                caption
            }
        });
        let delta = p.delta.map(|s| hint(tk, s).font(delta_font));
        let mut node = if wide {
            if let Some((from, inferred)) = before {
                path = path.child(
                    col()
                        .key(format!("{key}-link"))
                        .reveal_shared(key.clone())
                        .w(length)
                        .mx(-length / 2.)
                        .h(height)
                        .center()
                        .child(link(
                            tk,
                            [from, here],
                            inferred,
                            length,
                            height,
                            charge,
                            frame,
                        ))
                        .children(delta)
                        .children(p.fees.iter().map(|fee| fee.view(tk))),
                );
            }
            col()
                .w(0.)
                .grow(1.)
                .center_y()
                .gap(tk.r(0.15))
                .child(row().h(height).center().child(marker))
                .child(amount)
                .child(label)
                .children(caption)
        } else {
            if let Some((from, inferred)) = before {
                path = path.child(
                    row()
                        .key(format!("{key}-link"))
                        .reveal_shared(key.clone())
                        .center_y()
                        .gap(tk.r(0.5))
                        .child(row().w(tk.r(1.85)).center().child(down(
                            tk,
                            [from, here],
                            inferred,
                            frame,
                        )))
                        .child(
                            col()
                                .shrink()
                                .min_w(0.)
                                .children(p.fees.iter().map(|fee| fee.view(tk))),
                        ),
                );
            }
            let name = row()
                .center_y()
                .gap(tk.r(0.5))
                .child(marker)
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
        before = Some((here, p.inferred_after));
        if let Some(help) = p.help {
            node = node.help(help);
        }
        if let Some(id) = p.transaction {
            node = node
                .role("button")
                .focusable(true)
                .no_focus_ring()
                .on_press(move |a: &mut App| show_transaction(a, &id, None));
        }
        path = path.child(node.reveal_shared(key.clone()).key(key));
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unequal_fees_leave_markers_centered_over_the_amounts() {
        let items = crate::ui::oneline::probe::elements(720., || {
            let tk = Tk::new(true, 1.);
            let points = ["", "2 EUR", "", "3 000 sats"]
                .into_iter()
                .enumerate()
                .map(|(i, fee)| {
                    let marker = row().size(32., 32.).key(format!("marker-{i}"));
                    let mut point = Point::leg(
                        marker,
                        &json!({ "kind":"swap", "in":{"asset":"BTC"} }),
                        "in",
                        true,
                    );
                    point.amount = format!("amount-{i}");
                    if !fee.is_empty() {
                        point.fees.push(Fee {
                            text: fee.into(),
                            evidence: fee.into(),
                        });
                    }
                    point
                })
                .collect();
            view(&tk, points, 720., None, None)
        });
        let center = |name: &str| {
            let [x, _, width, _] = items
                .iter()
                .find(|it| it.key.as_deref() == Some(name) || it.text.as_deref() == Some(name))
                .unwrap()
                .rect;
            x + width / 2.
        };
        for i in 0..4 {
            let marker = center(&format!("marker-{i}"));
            assert!((marker - center(&format!("amount-{i}"))).abs() < 1.);
            assert!((marker - center("marker-0") - i as f32 * 180.).abs() < 1.);
        }
    }

    #[test]
    fn charges_belong_to_one_connector_and_keep_their_units() {
        let mut v = json!({"kind":"buy","out":{"asset":"EUR","basis":"payment"},
            "in":{"asset":"BTC"},"difference_msat":"4500000","effective_delta":"20",
            "effective_premium_pct":"2.00"});
        assert!(fees(&v).is_empty());
        v["fees"] = json!([{"kind":"fiat","amount":"2","asset":"EUR"},
            {"kind":"observed","msat":"2501","asset":"BTC"}]);
        assert!(Point::leg(rune::el(), &v, "out", true).fees.is_empty());
        let incoming = Point::leg(rune::el(), &v, "in", true);
        assert_eq!(incoming.fees.len(), 2);
        assert_eq!(incoming.fees[0].text, format!("{} 2 EUR", l("fee")));
        assert_eq!(
            incoming.fees[1].text,
            format!(
                "{} {}",
                l("observedFee"),
                crate::custody::model::msat_sats(2501)
            )
        );
    }

    #[test]
    fn single_network_fee_keeps_provenance_visible_and_accessible_in_both_languages() {
        use crate::i18n::{self, Lang};
        let prior = i18n::lang();
        for lang in [Lang::De, Lang::En] {
            i18n::set_lang(lang);
            for (kind, key) in [("attested", "attested"), ("provider", "providerFee")] {
                let expected = l(key);
                let items = crate::ui::oneline::probe::elements(280., move || {
                    let event = json!({"fees":[{"kind":kind,"asset":"BTC","msat":"2501"}]});
                    fees(&event)[0].view(&Tk::new(true, 1.))
                });
                assert!(items.iter().any(|e| {
                    e.text
                        .as_deref()
                        .is_some_and(|text| text.contains(&expected))
                        && e.label == e.text
                        && e.help == e.text
                }));
            }
        }
        i18n::set_lang(prior);
    }

    #[test]
    fn cash_labels_distinguish_local_estimates_imports_and_actual_payments() {
        let mut v = json!({"kind":"buy","market_value":"470",
            "out":{"basis":"missing","asset":"EUR"},"in":{"asset":"BTC","amount":"0.005"}});
        let estimate = Point::leg(rune::el(), &v, "out", false);
        assert_eq!(estimate.label, l("market_value"));
        assert_eq!(estimate.amount, format!("≈ {}", amount("470", "EUR")));
        v["market_value"] = Value::Null;
        let unknown = Point::leg(rune::el(), &v, "out", false);
        assert_eq!(unknown.label, l("noAmount"));
        assert_eq!(unknown.amount, "—");
        v["out"]["amount"] = json!("480");
        for (basis, key) in [
            ("reported", "reported"),
            ("consideration", "consideration"),
            ("payment", "paid"),
        ] {
            v["out"]["basis"] = json!(basis);
            let point = Point::leg(rune::el(), &v, "out", false);
            assert_eq!(point.amount, amount("480", "EUR"));
            assert_eq!(point.label, l(key));
            assert!(point.transaction.is_none());
        }
    }

    #[test]
    fn a_sale_in_a_route_keeps_the_same_unit_as_the_preceding_transfer() {
        let v = json!({"kind":"sell","out":{"asset":"BTC","amount":"0.003","msat":"300000000"},
            "in":{"basis":"payment","asset":"EUR","amount":"301"}});
        assert_eq!(
            Point::leg(rune::el(), &v, "out", false).amount,
            amount("0.003", "BTC")
        );
        assert_eq!(
            Point::leg(rune::el(), &v, "out", true).amount,
            crate::custody::model::msat_sats(300000000)
        );
        assert_eq!(Point::leg(rune::el(), &v, "in", true).label, l("received"));
    }

    #[test]
    fn each_station_uses_only_its_own_transaction_and_preserves_sub_sats() {
        let mut v = json!({"kind":"payout","transaction_id":"parent",
            "out":{"transaction_id":"send","asset":"BTC","msat":"2001","rail":"bitcoin"},
            "in":{"asset":"BTC","msat":"1951","rail":"lightning"}});
        let send = Point::leg(rune::el(), &v, "out", false);
        assert_eq!(send.transaction.as_deref(), Some("send"));
        assert_eq!(send.label, l("bitcoin"));
        let payout = Point::leg(rune::el(), &v, "in", false);
        assert_eq!(payout.label, l("lightning"));
        assert_eq!(payout.amount, crate::custody::model::msat_sats(1951));
        assert!(payout.transaction.is_none());
        v["in"]["transaction_id"] = json!("invalid?tab=other");
        assert!(
            Point::leg(rune::el(), &v, "in", false)
                .transaction
                .is_none()
        );
        v["in"]["transaction_id"] = json!("receipt");
        assert_eq!(
            Point::leg(rune::el(), &v, "in", false)
                .transaction
                .as_deref(),
            Some("receipt")
        );
    }
}
