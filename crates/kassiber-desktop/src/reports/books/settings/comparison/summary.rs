//! Exact, locale-aware display of the daemon's scenario and revision summaries.
use super::*;

fn decimal(raw: &str) -> String {
    // Group digits only. A leading sign is not part of the integer.
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    let value = crate::review::model::format_exact_decimal(digits);
    if digits == raw {
        value
    } else {
        format!("−{value}")
    }
}

fn number(v: &Value) -> String {
    v.as_str().map(decimal).unwrap_or_else(|| "—".into())
}

fn change(v: &Value) -> String {
    let mut entries = Vec::new();
    for d in rows(v) {
        let mut parts = vec![
            display(&d["asset"]).to_owned(),
            format!("{} {}", label("gain"), number(&d["gain"])),
            format!("{} {}", label("basis"), number(&d["basis"])),
        ];
        if let Some(deductible) = d["loss_deductible"].as_bool() {
            parts.push(label(if deductible { "lossYes" } else { "lossNo" }));
        }
        for lot in rows(&d["lots"]) {
            parts.push(format!(
                "{} {} × {}",
                label("lot"),
                display(&lot["lot"]),
                number(&lot["quantity"])
            ));
        }
        entries.push(parts.join(" · "));
    }
    if entries.is_empty() {
        "—".into()
    } else {
        entries.join("\n")
    }
}

fn line(tk: &Tk, cells: [String; 4], header: bool, hidden: bool) -> El {
    use crate::ui::table;
    let mut r = row().w_full().center_y().py(tk.r(0.375));
    if header {
        r = r.fill(tk.muted.alpha(0.4));
    }
    for (i, cell) in cells.into_iter().enumerate() {
        let style = if header {
            tk.txs(500.0)
        } else {
            table::num_style(tk)
        };
        let ink = if header || i == 0 { tk.muted_fg } else { tk.fg };
        let value = if hidden && !header && i > 0 && !cell.is_empty() {
            crate::ui::hidden_amount()
        } else {
            cell
        };
        let content = if i == 0 {
            text(value).font(style).color(ink).wrap().w_full()
        } else {
            table::cell_text(value, style, ink)
        };
        r = r.child(table::td(tk, None, i > 0, 0.0, content).grow(if i == 0 { 1.5 } else { 1.0 }));
    }
    r
}

pub(super) fn results(tk: &Tk, c: &State, base: &Settings, hidden: bool, fields: &mut Vec<El>) {
    let r = &c.result;
    let baseline = &r["baseline"];
    let fiat = &base.fiat_currency;
    if let Some(rev) = r["revision"].as_u64() {
        fields.push(crate::ui::tag(
            tk,
            tk.fg,
            Some(&I::CIRCLE_CHECK),
            format!("{} {rev}", label("done")),
        ));
    }
    for (i, v) in rows(&r["variants"]).enumerate() {
        let mut table = col()
            .key(format!("books-v-{i}"))
            .w_full()
            .radius(tk.r(0.625))
            .border(1.0, tk.border)
            .clip_rounded(tk.r(0.625))
            .child(line(
                tk,
                [
                    fiat.clone(),
                    label("active"),
                    label("option"),
                    label("delta"),
                ],
                true,
                hidden,
            ));
        for (key, name) in [
            ("realized_gain", "gain"),
            ("remaining_basis", "remaining"),
            ("income", "income"),
        ] {
            let delta = if key == "realized_gain" {
                number(&v["delta"])
            } else {
                String::new()
            };
            table = table.child(line(
                tk,
                [label(name), number(&baseline[key]), number(&v[key]), delta],
                false,
                hidden,
            ));
        }
        for (y, n) in v["year_deltas"].as_object().into_iter().flatten() {
            table = table.child(line(
                tk,
                [
                    y.clone(),
                    decimal(baseline["years"][y].as_str().unwrap_or("0")),
                    decimal(v["years"][y].as_str().unwrap_or("0")),
                    number(n),
                ],
                false,
                hidden,
            ));
        }
        let mut items = vec![table];
        if c.details && !hidden {
            if v["truncated"] == true {
                items.push(note(tk, &label("truncated")));
            }
            for d in rows(&v["changes"]) {
                items.push(
                    col()
                        .w_full()
                        .gap(tk.r(0.25))
                        .child(
                            text(display(&d["row"]).to_owned())
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .wrap()
                                .w_full(),
                        )
                        .child(note(
                            tk,
                            &format!("{} · {}", label("active"), change(&d["before"])),
                        ))
                        .child(note(
                            tk,
                            &format!("{} · {}", label("option"), change(&d["after"])),
                        )),
                );
            }
        }
        let heading = format!(
            "{}  ·  {} ({})",
            display(&v["rules"]["name"]),
            label("rows"),
            v["changed_count"]
        );
        fields.push(section(
            tk,
            &format!("books-result-{i}"),
            &heading,
            None,
            false,
            items,
        ));
    }
    if c.details && !hidden {
        let references = rows(&r["row_references"])
            .map(|v| {
                format!(
                    "{} · {} · {} · {} {} msat · {}",
                    display(&v["at"]),
                    display(&v["wallet_id"]),
                    display(&v["kind"]),
                    display(&v["asset"]),
                    v["msat"],
                    display(&v["row"])
                )
            })
            .collect::<Vec<_>>();
        fields.push(fact(
            tk,
            "books-variant-references",
            &format!(
                "{} ({}/{})",
                label("references"),
                references.len(),
                r["row_count"]
            ),
            &references.join("\n"),
        ));
    }
}

pub(in crate::reports::books::settings) fn history(tk: &Tk, base: &Settings, hidden: bool) -> El {
    let mut body = col().w_full().gap(tk.r(1.25));
    if base.variants.is_empty() && base.history.is_empty() {
        return body.child(note(tk, &label("empty")));
    }
    if !base.variants.is_empty() {
        let recent = base
            .variants
            .iter()
            .rev()
            .take(10)
            .map(|v| {
                let currency = v["policy"]["fiat_currency"]
                    .as_str()
                    .unwrap_or(&base.fiat_currency);
                let amount = format!("{} {currency}", number(&v["summary"]["realized_gain"]));
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .center_y()
                    .child(crate::ui::tag(
                        tk,
                        tk.muted_fg,
                        Some(&I::HISTORY),
                        format!("#{}", v["revision"]),
                    ))
                    .child(
                        text(display(&v["rules"]["name"]).to_owned())
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .wrap()
                            .grow(1.0)
                            .min_w(0.0),
                    )
                    .child(crate::ui::table::num(tk, amount, tk.fg, hidden))
            })
            .collect();
        body = body.child(section(
            tk,
            "books-variant-revisions",
            &label("recent"),
            Some(&label("gain")),
            true,
            recent,
        ));
    }
    if !base.history.is_empty() {
        let changes = base
            .history
            .iter()
            .rev()
            .take(10)
            .map(|h| {
                let diffs = h["after"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, v)| h["before"][*k] != **v)
                    .map(|(k, v)| {
                        note(
                            tk,
                            &format!(
                                "{}  {} → {}",
                                field_name(k),
                                value_text(k, &h["before"][k]),
                                value_text(k, v)
                            ),
                        )
                    });
                col()
                    .w_full()
                    .gap(tk.r(0.25))
                    .child(crate::ui::tag(
                        tk,
                        tk.fg,
                        Some(&I::HISTORY),
                        format!("#{} · {}", h["revision"], display(&h["recorded_at"])),
                    ))
                    .children(diffs)
            })
            .collect();
        body = body.child(section(
            tk,
            "books-policy-history",
            &label("history"),
            None,
            base.variants.is_empty(),
            changes,
        ));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_figures_keep_the_sign_and_all_digits() {
        assert_eq!(decimal("-100"), "−100");
        let s = decimal("-9007199254740993.00000000001");
        assert!(s.starts_with('−'));
        assert_eq!(
            s.chars().filter(char::is_ascii_digit).collect::<String>(),
            "900719925474099300000000001"
        );
        assert_eq!(number(&Value::Null), "—");
    }

    #[test]
    fn zero_delta_can_still_change_loss_deductibility() {
        let mut rows =
            json!([{"asset":"BTC", "gain":"-100", "basis":"150", "loss_deductible":false}]);
        let before = change(&rows);
        rows[0]["loss_deductible"] = json!(true);
        let after = change(&rows);
        assert!(before.contains(&label("lossNo")));
        assert!(after.contains(&label("lossYes")));
        assert_ne!(before, after);
    }
}
