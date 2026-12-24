//! Exact, locale-aware display of the daemon's scenario and revision summaries.
use super::*;

pub(in crate::reports::books::settings) fn decimal(raw: &str) -> String {
    // Group digits only. A leading sign is not part of the integer.
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    // Austrian currency groups use a dot where plain numbers use a space.
    let value = crate::review::model::format_exact_decimal(digits).replace('\u{a0}', ".");
    if digits == raw {
        value
    } else {
        format!("−{value}")
    }
}

// Compare the sign and digits directly so a tiny change never rounds to zero.
fn nonzero(raw: &str) -> bool {
    raw.bytes().any(|b| matches!(b, b'1'..=b'9'))
}

// Decimal strings can differ in precision, e.g. 60000 and 60000.00.
fn magnitude(raw: &str) -> &str {
    let raw = raw.trim_start_matches('-');
    if raw.contains('.') {
        raw.trim_end_matches('0').trim_end_matches('.')
    } else {
        raw
    }
}

/// A total as the overview shows it: rounded half up to cents. A change too
/// small for that says so instead of reading as none.
fn cents(raw: &str) -> String {
    let digits = raw.trim_start_matches('-');
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if fraction.len() <= 2 || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return decimal(raw);
    }
    let mut kept: Vec<u8> = whole.bytes().chain(fraction.bytes().take(2)).collect();
    if fraction.as_bytes()[2] >= b'5' {
        let mut i = kept.len();
        while i > 0 && kept[i - 1] == b'9' {
            kept[i - 1] = b'0';
            i -= 1;
        }
        match i {
            0 => kept.insert(0, b'1'),
            _ => kept[i - 1] += 1,
        }
    }
    if nonzero(digits) && kept.iter().all(|b| *b == b'0') {
        return if raw.starts_with('-') {
            format!("> {}", decimal("-0.01"))
        } else {
            format!("< {}", decimal("0.01"))
        };
    }
    let text = String::from_utf8(kept).unwrap_or_default();
    let (whole, fraction) = text.split_at(text.len() - 2);
    let sign = if raw.starts_with('-') && nonzero(&text) {
        "-"
    } else {
        ""
    };
    decimal(&format!("{sign}{whole}.{fraction}"))
}

pub(super) fn signed(v: &Value) -> String {
    match v.as_str() {
        Some(raw) if !raw.starts_with('-') && nonzero(raw) => {
            let shown = cents(raw);
            if shown.starts_with('<') {
                shown
            } else {
                format!("+{shown}")
            }
        }
        _ => number(v),
    }
}

fn outcome(variant: &Value, currency: &str, hidden: bool) -> Option<String> {
    if hidden {
        return None;
    }
    let raw = variant["delta"].as_str()?;
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    if !nonzero(digits) {
        let mut years = variant["year_deltas"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(year, n)| Some((year.as_str(), n.as_str().filter(|x| nonzero(x))?)));
        let Some((first, a)) = years.next() else {
            return Some(label("equal"));
        };
        // Name the years only for a single, fully offsetting pair. Do not
        // infer a transfer between individual sales from annual totals.
        if let Some((second, b)) = years.next()
            && years.next().is_none()
            && a.starts_with('-') != b.starts_with('-')
            && magnitude(a) == magnitude(b)
        {
            let (lower, higher) = if a.starts_with('-') {
                (first, second)
            } else {
                (second, first)
            };
            return Some(tr(
                "onboarding:books.settings.comparison.twoYears",
                &[
                    ("lower", lower),
                    ("higher", higher),
                    ("amount", &cents(magnitude(a))),
                    ("currency", currency),
                ],
            ));
        }
        return Some(label("shift"));
    }
    Some(tr(
        if raw.starts_with('-') {
            "onboarding:books.settings.comparison.lower"
        } else {
            "onboarding:books.settings.comparison.higher"
        },
        &[("amount", &cents(digits)), ("currency", currency)],
    ))
}

fn number(v: &Value) -> String {
    v.as_str().map(cents).unwrap_or_else(|| "—".into())
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Header,
    Year,
    Total,
}

fn line(tk: &Tk, cells: [String; 4], kind: Line, hidden: bool) -> El {
    use crate::ui::table;
    let header = kind == Line::Header;
    let mut r = row().w_full().center_y().py(tk.r(0.625));
    if header {
        r = r.fill(tk.muted.alpha(0.4));
    } else if kind == Line::Total {
        r = r
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout();
    }
    for (i, cell) in cells.into_iter().enumerate() {
        let style = if header {
            tk.txs(500.0)
        } else if kind == Line::Total {
            tk.tsm(600.0).features("'tnum' 1")
        } else {
            table::num_style(tk)
        };
        let ink = if header { tk.muted_fg } else { tk.fg };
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
        r = r.child(table::td(tk, None, i > 0, 0.0, content));
    }
    r
}

fn columns_for(base: &Settings, rules: &Value) -> [String; 2] {
    if let Some(scope @ ("wallet" | "global")) = rules["pool"].as_str()
        && scope != base.pool
        && matches!(base.pool.as_str(), "wallet" | "global")
    {
        let trial = if rows(&rules["groups"]).next().is_some() {
            label("group")
        } else {
            title(scope)
        };
        [model::pool_scope_label(&base.pool), trial]
    } else {
        [label("active"), label("option")]
    }
}

fn extra_figures(tk: &Tk, baseline: &Value, variant: &Value, fiat: &str, items: &mut Vec<El>) {
    for (field, caption) in [("remaining_basis", "remaining"), ("income", "income")] {
        let (Some(before), Some(after)) = (baseline[field].as_str(), variant[field].as_str())
        else {
            continue;
        };
        if !nonzero(before) && !nonzero(after) {
            continue;
        }
        let changed = magnitude(before) != magnitude(after)
            || before.starts_with('-') != after.starts_with('-');
        let amounts = if changed {
            format!("{} {fiat} → {} {fiat}", cents(before), cents(after))
        } else {
            format!("{} {fiat}", cents(after))
        };
        let mut detail = col().key(field).w_full().gap(tk.r(0.375)).child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .flex_wrap()
                .justify_between()
                .child(
                    text(label(caption))
                        .font(tk.tsm(500.0))
                        .color(tk.muted_fg)
                        .wrap(),
                )
                .child(
                    text(amounts)
                        .font(crate::ui::table::num_style(tk))
                        .color(tk.fg)
                        .wrap_anywhere(),
                ),
        );
        if field == "remaining_basis" && changed {
            detail = detail.child(note(tk, &label("future")));
        }
        items.push(detail);
    }
}

fn edit(a: &mut App) {
    let c = &mut form(a).comparison;
    if c.busy() {
        return;
    }
    c.result = Value::Null;
    if !c.submitted.is_object() {
        c.choice.clear();
    }
}

pub(super) fn results(
    tk: &Tk,
    c: &State,
    base: &Settings,
    hidden: bool,
    wide: bool,
    split: bool,
) -> El {
    let mut fields = vec![];
    let mut actions = row().w_full().center_y().gap(tk.r(0.5)).flex_wrap();
    if !split {
        actions = actions.child(
            button(
                tk,
                "books-variant-edit",
                Variant::Outline,
                Size::Sm,
                Some(&I::SLIDERS_HORIZONTAL),
                &label(if c.submitted.is_object() {
                    "edit"
                } else {
                    "back"
                }),
                !c.busy(),
            )
            .on_press(edit),
        );
    }
    let save = c.submitted.is_object() && c.result["revision"].is_null();
    if save {
        actions = actions.child(el().grow(1.0)).child(
            button(
                tk,
                "books-variant-save",
                Variant::Default,
                Size::Sm,
                Some(&I::SAVE),
                &label("save"),
                !c.busy(),
            )
            .on_press(|a: &mut App| request(a, true)),
        );
    }
    let footer = if !split {
        fields.push(actions);
        None
    } else {
        save.then_some(actions)
    };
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
        let [active, trial] = columns_for(base, &v["rules"]);
        let mut table = col()
            .key(format!("books-v-{i}"))
            .w_full()
            .radius(tk.r(0.625))
            .border(1.0, tk.border)
            .clip_rounded(tk.r(0.625))
            .child(line(
                tk,
                [t("reports:page.taxYear"), active, trial, label("delta")],
                Line::Header,
                hidden,
            ));
        let years = v["year_deltas"].as_object();
        if let Some(years) = years
            && years.len() > 1
        {
            for (y, n) in years {
                table = table.child(line(
                    tk,
                    [
                        y.clone(),
                        cents(baseline["years"][y].as_str().unwrap_or("0")),
                        cents(v["years"][y].as_str().unwrap_or("0")),
                        signed(n),
                    ],
                    Line::Year,
                    hidden,
                ));
            }
        }
        let total = years
            .filter(|y| y.len() == 1)
            .and_then(|y| y.keys().next())
            .cloned()
            .unwrap_or_else(|| label("allYears"));
        table = table.child(line(
            tk,
            [
                total,
                number(&baseline["realized_gain"]),
                number(&v["realized_gain"]),
                signed(&v["delta"]),
            ],
            Line::Total,
            hidden,
        ));
        let mut items = Vec::new();
        if let Some(sentence) = outcome(v, fiat, hidden) {
            items.push(
                text(sentence)
                    .font(tk.tlg(600.0))
                    .color(tk.fg)
                    .wrap()
                    .w_full()
                    .role("status"),
            );
        }
        items.push(note(tk, &format!("{} · {fiat}", label("gain"))));
        items.push(table);
        if !hidden {
            extra_figures(tk, baseline, v, fiat, &mut items);
        }
        let count = v["changed_count"].as_u64().unwrap_or(0) as usize;
        if !hidden && count > 0 {
            let open = c.details == Some(i);
            let caption = tc("onboarding:books.settings.comparison.entries", count, &[]);
            items.push(
                row().items_start().child(
                    button(
                        tk,
                        format!("books-entries-toggle-{i}"),
                        Variant::Link,
                        Size::Sm,
                        Some(if open {
                            &I::CHEVRON_DOWN
                        } else {
                            &I::CHEVRON_RIGHT
                        }),
                        &caption,
                        !c.busy(),
                    )
                    .expanded(open)
                    .on_press(move |a: &mut App| toggle_entries(a, i)),
                ),
            );
            if open {
                activity::append(tk, c, base, i, wide, &mut items);
                references(tk, c, &mut items);
            }
        }
        let heading = format!("{} · {}", label("option"), display(&v["rules"]["name"]));
        fields.push(section(
            tk,
            &format!("books-result-{i}"),
            &heading,
            None,
            i == 0,
            items,
        ));
    }
    fields.extend(footer);
    // Keep source IDs reachable for custom elections even without a change.
    if !hidden && c.details.is_none() && c.advanced {
        references(tk, c, &mut fields);
    }
    col()
        .key("reports-simulation-result")
        .w_full()
        .gap(tk.r(0.875))
        .children(fields)
}

fn references(tk: &Tk, c: &State, fields: &mut Vec<El>) {
    let r = &c.result;
    fields.push(
        row().key("books-references-toggle").child(
            button(
                tk,
                "books-toggle-ids",
                Variant::Link,
                Size::Sm,
                Some(if c.references {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                }),
                &label("references"),
                true,
            )
            .expanded(c.references)
            .on_press(|a: &mut App| {
                let state = &mut form(a).comparison;
                state.references = !state.references;
            }),
        ),
    );
    if c.references {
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

pub(in crate::reports::books::settings) fn history(
    tk: &Tk,
    base: &Settings,
    hidden: bool,
    c: &State,
) -> El {
    let busy = c.busy();
    let mut body = col().w_full().gap(tk.r(1.25));
    if base.variants.is_empty() && base.history.is_empty() {
        return body.child(note(tk, &label("empty")));
    }
    if !base.variants.is_empty() {
        let total = base.variants.len();
        let start = c.history_start.min((total - 1) / 10 * 10);
        let mut recent: Vec<El> = base
            .variants
            .iter()
            .rev()
            .skip(start)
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
                    .flex_wrap()
                    .children(v["revision"].as_u64().map(|rev| {
                        button(
                            tk,
                            format!("sale-compare-{rev}"),
                            Variant::Outline,
                            Size::Xs,
                            None,
                            &label("reapply"),
                            !busy,
                        )
                        .on_press(move |a: &mut App| {
                            choose(a, &format!("saved:{rev}"));
                            show_tab(a, Tab::Scenarios);
                            preview(a);
                        })
                    }))
                    .children(v["revision"].as_u64().map(|rev| {
                        button(
                            tk,
                            format!("sale-replay-{rev}"),
                            Variant::Outline,
                            Size::Xs,
                            None,
                            &label("replay"),
                            !busy,
                        )
                        .on_press(move |a: &mut App| {
                            choose(a, &format!("revision:{rev}"));
                            show_tab(a, Tab::Scenarios);
                            preview(a);
                        })
                    }))
            })
            .collect();
        if total > 10 {
            recent.push(browse::pager(
                tk,
                "books-revisions",
                start,
                total,
                10,
                !busy,
                |app, start| form(app).comparison.history_start = start,
            ));
        }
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
                        format!("#{} · {}", h["revision"], sale::date(&h["recorded_at"])),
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
    fn editing_cannot_clear_the_snapshot_during_a_page_request() {
        let mut a = crate::app::tests::quiet_app();
        let ticket = a.send_ticket("ui.profiles.settings", json!({}), TAG);
        let c = &mut form(&mut a).comparison;
        c.result = json!({"snapshot_sha256":"snapshot"});
        c.paging = Some((0, 100));
        c.pending = Some(ticket);
        edit(&mut a);
        let c = &mut form(&mut a).comparison;
        assert_eq!(c.result["snapshot_sha256"], "snapshot");
        c.pending = None;
        c.paging = None;
        edit(&mut a);
        assert!(form(&mut a).comparison.result.is_null());
    }

    #[test]
    fn overview_names_the_compared_pools_and_distinguishes_groups() {
        let base = Settings {
            pool: "global".into(),
            ..Settings::default()
        };
        assert_eq!(
            columns_for(&base, &json!({"pool":"wallet"})),
            [title("global"), title("wallet")]
        );
        assert_eq!(
            columns_for(&base, &json!({"pool":"wallet","groups":[["a","b"]]}))[1],
            label("group")
        );
        assert_eq!(
            columns_for(&base, &json!({"method":"lifo"})),
            [label("active"), label("option")]
        );
    }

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
    fn totals_round_to_cents_but_never_hide_a_change() {
        for (raw, shown) in [
            ("19074.406412945555820354347017344", "19074.41"),
            ("-19.995", "-20.00"),
            ("999.999", "1000.00"),
            ("0.995", "1.00"),
            ("12.3", "12.3"),
            ("60000", "60000"),
            ("-0.000", "0.00"),
        ] {
            assert_eq!(cents(raw), decimal(shown), "{raw}");
        }
        assert_eq!(cents("0.004"), format!("< {}", decimal("0.01")));
        assert_eq!(cents("-0.004"), format!("> {}", decimal("-0.01")));
        assert!(signed(&json!("0.004")).starts_with('<'));
    }

    #[test]
    fn outcome_respects_privacy_and_exact_changes() {
        let show = |n: &str| outcome(&json!({"delta":n}), "EUR", false).unwrap();
        let shift = json!({"delta":"0.00","year_deltas":{"2024":"-60000.00","2025":"60000"}});
        let sentence = outcome(&shift, "EUR", false).unwrap();
        assert!(
            sentence.contains("2024")
                && sentence.contains("2025")
                && sentence.contains(&decimal("60000"))
        );
        let many = json!({"delta":"0","year_deltas":{"2023":"100","2024":"-200","2025":"100"}});
        assert_eq!(outcome(&many, "EUR", false), Some(label("shift")));
        let uneven = json!({"delta":"0","year_deltas":{"2024":"-60000.00001","2025":"60000"}});
        assert_eq!(outcome(&uneven, "EUR", false), Some(label("shift")));
        assert_eq!(outcome(&shift, "EUR", true), None);
        assert_eq!(signed(&json!("60000")), format!("+{}", decimal("60000")));
        assert_eq!(signed(&json!("0.00")), decimal("0.00"));
        assert_eq!(show("-0.000"), label("equal"));
        assert_ne!(show("0.00000000001"), show("-0.00000000001"));
        assert!(show("-9007199254740993.00000000001").contains("EUR"));
        assert_eq!(outcome(&json!({"delta":"-12"}), "EUR", true), None);
        assert_eq!(outcome(&Value::Null, "EUR", false), None);
    }

    #[test]
    fn zero_delta_can_still_change_loss_deductibility() {
        let mut rows =
            json!([{"asset":"BTC", "gain":"-100", "basis":"150", "loss_deductible":false}]);
        let before = activity::classification(&rows[0]);
        rows[0]["loss_deductible"] = json!(true);
        let after = activity::classification(&rows[0]);
        assert!(before.contains(&label("lossNo")));
        assert!(after.contains(&label("lossYes")));
        assert_ne!(before, after);
    }
}
