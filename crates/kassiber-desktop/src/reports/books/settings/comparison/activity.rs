//! Show the event and the portions actually matched by each calculation.
//! Technical identifiers are optional, never substitutes for a wallet name.
use super::*;

fn money(n: &Value, base: &Settings) -> String {
    n.as_str()
        .map(|s| format!("{} {}", decimal(s), base.fiat_currency))
        .unwrap_or_else(|| "—".into())
}

fn quantity(units: &Value, asset: &Value) -> String {
    let Some(n) = units.as_u64() else {
        return "—".into();
    };
    let scale = 100_000_000_000;
    let raw = format!("{}.{:011}", n / scale, n % scale);
    format!(
        "{} {}",
        crate::review::model::format_exact_decimal(raw.trim_end_matches('0').trim_end_matches('.')),
        display(asset)
    )
}

fn wallet(event: &Value, base: &Settings) -> String {
    let Some(name) = base.wallets.name(&event["wallet_id"]) else {
        return label("unknownWallet");
    };
    tr(
        "onboarding:books.settings.comparison.walletName",
        &[("name", name)],
    )
}

fn kind(event: &Value) -> String {
    crate::txdetail::tabs::type_label(match display(&event["kind"]) {
        "move" => "transfer",
        "donate" => "donation",
        "lending_interest" => "interest",
        k => k,
    })
}

pub(super) fn classification(d: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(deductible) = d["loss_deductible"].as_bool() {
        parts.push(label(if deductible { "lossYes" } else { "lossNo" }));
    }
    match d["holding"].as_str() {
        Some("long") => parts.push(label("longTerm")),
        Some("short") => parts.push(label("shortTerm")),
        _ => {}
    }
    if let Some(category) = d["category"].as_str() {
        parts.push(label(match category {
            "alt_taxfree" => "altTaxFree",
            "alt_spekulation" => "altSpeculation",
            "neu_gain" => "newGain",
            "neu_loss" => "newLoss",
            "neu_swap" => "newSwap",
            "income_general" => "generalIncome",
            "income_capital_yield" => "capitalYield",
            _ => "otherCategory",
        }));
    }
    parts.join(" · ")
}

fn strong(tk: &Tk, s: String) -> El {
    text(s).font(tk.tsm(600.0)).color(tk.fg).wrap_anywhere()
}

// Some pooled methods use FIFO fragments to track quantities. Their
// allocated cost does not come from that individual purchase.
fn pooled_method(saved: &str, rules: &Value) -> Option<String> {
    if rules["periodic_average"] == true {
        return Some(label("annual"));
    }
    if let Some(days) = rules["matching_days"].as_u64() {
        return Some(if days == 0 {
            label("same")
        } else {
            tr(
                "onboarding:books.settings.comparison.matchPeriod",
                &[("days", &days.to_string())],
            )
        });
    }
    let method = rules["method"].as_str().unwrap_or(saved);
    match method.to_ascii_lowercase().as_str() {
        "fifo" | "hifo" | "lifo" | "lofo" => None,
        _ => Some(model::method_label(method)),
    }
}

struct View<'a> {
    base: &'a Settings,
    events: &'a Value,
    references: bool,
}

impl View<'_> {
    fn side(&self, tk: &Tk, title: &str, entries: &Value, rules: &Value) -> El {
        let mut body = col()
            .w_full()
            .gap(tk.r(0.375))
            .padding(tk.r(0.75))
            .radius(tk.r(0.625))
            .fill(tk.muted.alpha(0.38))
            .child(strong(tk, label(title)));
        if rows(entries).next().is_none() {
            return body.child(note(tk, &label("noEntry")));
        }
        let pooled = pooled_method(&self.base.method, rules);
        if let Some(method) = &pooled {
            body = body.child(note(tk, method));
        }
        let adjusted = rows(entries).any(|leg| leg["kind"] == "adjusted_disposal");
        let mut truncated = false;
        for leg in rows(entries) {
            let income = leg["kind"] == "income";
            if adjusted && leg["kind"] == "disposal" {
                body = body.child(note(tk, &label("beforeAdjustment")));
            } else if leg["kind"] == "adjusted_disposal" {
                body = body.child(strong(tk, label("adjustedTotal")));
            }
            if matches!(leg["kind"].as_str(), Some("fee" | "transfer_fee")) {
                body = body.child(strong(tk, t("transactions:type.fee")));
            }
            truncated |= leg["lots_truncated"] == true;
            for lot in rows(&leg["lots"]) {
                let Some(id) = lot["lot"].as_str() else {
                    continue;
                };
                let event = &self.events[id];
                if pooled.is_none() && event.is_object() && event["asset"] == leg["asset"] {
                    let source = format!("{} · {}", kind(event), wallet(event, self.base));
                    let value = format!(
                        "{} {} · {}",
                        crate::review::model::format_exact_decimal(display(&lot["quantity"])),
                        display(&leg["asset"]),
                        money(&lot["basis"], self.base)
                    );
                    body = body.child(
                        col()
                            .w_full()
                            .gap(tk.r(0.25))
                            .py(tk.r(0.5))
                            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                            .child(strong(tk, source))
                            .child(note(tk, &sale::when(event)))
                            .child(strong(tk, value)),
                    );
                }
                if self.references {
                    body = body.child(
                        note(
                            tk,
                            &format!(
                                "{} · {id} × {}",
                                label("lot"),
                                decimal(display(&lot["quantity"]))
                            ),
                        )
                        .wrap_anywhere(),
                    );
                }
            }
            let info = classification(leg);
            for (key, caption) in [
                ("proceeds", t("reports:sale.proceeds")),
                ("basis", label("basis")),
                ("expenses", t("reports:sale.expenses")),
                (
                    "gain",
                    if income {
                        label("income")
                    } else {
                        t("reports:sale.result")
                    },
                ),
            ] {
                if !leg[key].is_string() || income && key == "proceeds" {
                    continue;
                }
                let value = money(&leg[key], self.base);
                body = body.child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .gap(tk.r(0.5))
                        .child(
                            text(caption)
                                .font(tk.txs(400.0))
                                .color(tk.muted_fg)
                                .wrap()
                                .shrink(),
                        )
                        .child(if key == "gain" {
                            strong(tk, value).shrink()
                        } else {
                            text(value)
                                .font(tk.tsm(400.0))
                                .color(tk.fg)
                                .wrap_anywhere()
                                .shrink()
                        }),
                );
            }
            if !info.is_empty() {
                body = body.child(note(tk, &info));
            }
        }
        if truncated && (pooled.is_none() || self.references) {
            body = body.child(note(tk, &t("reports:sale.truncated")));
        }
        body
    }

    fn header(&self, event: &Value, effect: &Value) -> (String, String, String) {
        let mut title = format!(
            "{} · {} · {}",
            kind(event),
            quantity(&event["msat"], &event["asset"]),
            wallet(event, self.base)
        );
        if event["fee_msat"].as_u64().is_some_and(|n| n > 0) {
            title.push_str(&format!(
                " · {} {}",
                t("transactions:type.fee"),
                quantity(&event["fee_msat"], &event["asset"])
            ));
        }
        let caption = if effect["income"] == true {
            label("income")
        } else {
            t("reports:sale.result")
        };
        let change = if effect.is_object() {
            format!(
                "{caption}  {} → {}",
                money(&effect["before"], self.base),
                money(&effect["after"], self.base)
            )
        } else {
            label("splitResult")
        };
        let delta = if effect["delta"].is_string() {
            format!(
                "{} {} {}",
                label("delta"),
                summary::signed(&effect["delta"]),
                self.base.fiat_currency
            )
        } else {
            String::new()
        };
        (title, change, delta)
    }
}

pub(super) fn append(
    tk: &Tk,
    c: &State,
    base: &Settings,
    i: usize,
    wide: bool,
    items: &mut Vec<El>,
) {
    let variant = &c.result["variants"][i];
    let activity = &c.result["activity"];
    let events = &activity["events"];
    let view = View {
        base,
        events,
        references: c.references,
    };
    let start = c.positions.get(i).copied().unwrap_or(0);
    let offset = variant["offset"].as_u64().unwrap_or(0) as usize;
    let total = variant["changed_count"].as_u64().unwrap_or(0) as usize;
    if total > browse::CHANGES {
        items.push(browse::entries(tk, c, i, start, total));
    }
    for (j, change) in rows(&variant["changes"])
        .skip(start.saturating_sub(offset))
        .take(browse::CHANGES)
        .enumerate()
    {
        let j = j + start;
        let id = display(&change["row"]);
        let event = &events[id];
        let effect = &activity["effects"][i][id];
        let (title, change_text, delta) = view.header(event, effect);
        let date = sale::when(event);
        let open = c.expanded == Some((i, j));
        let main = col()
            .min_w(0.0)
            .gap(tk.r(0.25))
            .child(strong(tk, title.clone()))
            .child(note(tk, &date));
        let mut amounts = col()
            .gap(tk.r(0.25))
            .min_w(0.0)
            .shrink()
            .child(strong(tk, change_text.clone()));
        if !delta.is_empty() {
            amounts = amounts.child(
                text(delta.clone())
                    .font(tk.txs(500.0))
                    .color(tk.muted_fg)
                    .wrap_anywhere(),
            );
        }
        let data = if wide {
            row()
                .center_y()
                .justify_between()
                .gap(tk.r(0.75))
                .child(main.grow(1.0))
                .child(amounts.items_end())
        } else {
            col()
                .gap(tk.r(0.5))
                .child(main.w_full())
                .child(amounts.w_full())
        };
        let toggle = row()
            .key(format!("books-change-{i}-{j}"))
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .padding(tk.r(0.75))
            .hover(tk.row_hover)
            .role("button")
            .expanded(open)
            .focusable(true)
            .label(format!("{title} · {date} · {change_text} {delta}"))
            .child(data.grow(1.0).min_w(0.0).a11y_hidden())
            .child(
                ic(
                    if open {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    tk.r(1.0),
                    tk.muted_fg,
                )
                .a11y_hidden(),
            )
            .on_press(move |a: &mut App| form(a).comparison.expanded = (!open).then_some((i, j)));
        let mut card = col()
            .w_full()
            .radius(tk.r(0.75))
            .border(1.0, tk.border)
            .border_layout()
            .clip_rounded(tk.r(0.75))
            .child(toggle);
        if open {
            card = card.child(
                col()
                    .w_full()
                    .px(tk.r(0.625))
                    .pb(tk.r(0.625))
                    .child(columns(
                        tk,
                        wide,
                        vec![
                            view.side(tk, "active", &change["before"], &Value::Null),
                            view.side(tk, "option", &change["after"], &variant["rules"]),
                        ],
                    )),
            );
        }
        if c.references {
            card = card.child(note(tk, id).wrap_anywhere().padding(tk.r(0.5)));
        }
        items.push(card);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn austrian_categories_are_translated_in_the_disposal_details() {
        let alt = classification(&json!({"category":"alt_taxfree"}));
        let neu = classification(&json!({"category":"neu_gain"}));
        assert_eq!(alt, label("altTaxFree"));
        assert_ne!(alt, neu);
        assert!(!alt.contains("alt_taxfree"));
    }

    #[test]
    fn pooled_methods_do_not_attribute_average_cost_to_a_purchase() {
        assert!(pooled_method("FIFO", &Value::Null).is_none());
        assert!(pooled_method("moving_average_at", &json!({"method":"hifo"})).is_none());
        assert!(pooled_method("moving_average_at", &json!({"pool":"wallet"})).is_some());
        assert!(pooled_method("FIFO", &json!({"periodic_average":true})).is_some());
        assert!(
            pooled_method("FIFO", &json!({"matching_days":7}))
                .unwrap()
                .contains('7')
        );
    }

    #[test]
    fn exact_asset_units_and_names_do_not_leak_ids() {
        let events = json!({"s":{"kind":"sell","asset":"BTC","msat":100000000001u64,"wallet_id":"secret-id","fee_msat":1}});
        let base = Settings {
            wallets: [("secret-id".into(), "Trading".into())]
                .into_iter()
                .collect::<sm::Wallets>()
                .into(),
            fiat_currency: "EUR".into(),
            ..Default::default()
        };
        let view = View {
            base: &base,
            events: &events,
            references: false,
        };
        let effect = json!({"before":"80000","after":"20000","delta":"-60000","income":false});
        let (header, change, delta) = view.header(&events["s"], &effect);
        assert!(header.contains("Trading") && !header.contains("secret-id"));
        assert!(header.contains("00000000001 BTC"));
        assert!(change.contains("EUR → ") && delta.contains('−'));
        assert_eq!(quantity(&json!(100000000000u64), &json!("ETH")), "1 ETH");
        assert_eq!(quantity(&Value::Null, &json!("BTC")), "—");
        assert_eq!(
            wallet(&json!({"wallet_id":"external-id"}), &base),
            label("unknownWallet")
        );
    }
}
