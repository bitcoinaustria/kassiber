//! How much local evidence was examined, separately from what was inferred.
use super::*;

pub(super) fn summary(app: &App, tk: &Tk, p: &Value) -> El {
    let s = &p["summary"];
    let c = &p["coverage"];
    let status = c["status"].as_str().unwrap_or("unavailable");
    let title = t("privacyMirror:coverage.title");
    let state = t(&format!("privacyMirror:coverage.status.{status}"));
    let population = tr(
        "privacyMirror:population.transactions",
        &[
            ("examined", &num(n(s, "analyzed_transaction_count"))),
            ("available", &num(n(s, "local_transaction_count"))),
        ],
    );
    let outputs = tc(
        "privacyMirror:population.outputs",
        n(s, "owned_output_count") as usize,
        &[],
    );
    let domains = tc(
        "privacyMirror:population.domains",
        n(s, "domain_count") as usize,
        &[],
    );
    let mut limits = Vec::new();
    for (field, key) in [
        ("missing_nodes", "missing"),
        ("stale_nodes", "stale"),
        ("conflicting_nodes", "conflicting"),
    ] {
        let count = n(c, field) as usize;
        if count > 0 {
            limits.push(tc(&format!("privacyMirror:coverage.{key}"), count, &[]));
        }
    }
    if c["truncated"] == true {
        limits.push(t("privacyMirror:coverage.truncated"));
    }
    let gaps = limits.join(" · ");
    let line = if gaps.is_empty() {
        state
    } else {
        format!("{state} · {gaps}")
    };
    let label = format!("{title} · {population} · {outputs} · {domains} · {line}");
    let mut body = col()
        .self_start()
        .gap(tk.r(0.625))
        .child(frame::caption(tk, &I::LIST_CHECKS, &title))
        .child(
            text(population)
                .font(tk.tbase(600.).features("'tnum' 1"))
                .color(tk.fg)
                .wrap(),
        )
        .child(
            text(format!("{outputs} · {domains}"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    let mut status_line = row().w_full().gap(tk.r(0.375)).items_start();
    if status != "complete" {
        status_line =
            status_line.child(ic(&I::TRIANGLE_ALERT, tk.r(0.875), warn_ink(tk)).a11y_hidden());
    }
    body = body.child(
        status_line.child(
            text(line)
                .key("pm-limits")
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .wrap()
                .min_w(0.)
                .grow(1.),
        ),
    );
    surface(tk)
        .key("pm-coverage")
        .clip_rounded(tk.card_radius())
        .child(
            disclosure(
                tk,
                "coverage",
                is_open(app, "coverage"),
                label,
                body,
                [tk.card_pad(); 2],
            )
            .grow(1.),
        )
}

/// Assumptions and conditional results expand independently.
fn sub_disclosure(tk: &Tk, k: &str, open: bool, label: String) -> El {
    col()
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(disclosure(
            tk,
            k,
            open,
            label.clone(),
            text(label).font(tk.tsm(500.0)).color(tk.fg).wrap(),
            [tk.r(1.0), tk.r(0.625)],
        ))
}

pub(super) fn details(app: &App, tk: &Tk, p: &Value, compact: bool) -> El {
    let coverage = &p["coverage"];
    let hide = app.prefs.hide_sensitive();
    let small = tk.txs(400.);
    let mut d = surface(tk)
        .key("pm-checks")
        .w_full()
        .clip_rounded(tk.card_radius())
        .child(
            col()
                .w_full()
                .px(tk.card_pad())
                .py(tk.r(0.75))
                .child(frame::caption(
                    tk,
                    &I::LIST_CHECKS,
                    &t("privacyMirror:checksTitle"),
                )),
        );
    let checks = items(coverage, "checks");
    let mut list = col()
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .role("table")
        .label(t("privacyMirror:coverage.title"));
    for (i, c) in checks.iter().enumerate() {
        let code = c.get("code").and_then(Value::as_str).unwrap_or("");
        let status = c.get("status").and_then(Value::as_str).unwrap_or("");
        let mut left = col().min_w(0.0).grow(1.0).gap(tk.r(0.125)).child(
            text(t_or(
                &format!("privacyMirror:checks.{code}"),
                &readable(code),
            ))
            .font(tk.tsm(400.0))
            .color(tk.fg)
            .wrap(),
        );
        if let Some(r) = c.get("reason").and_then(Value::as_str) {
            left = left.child(
                text(t_or(&format!("privacyMirror:reason.{r}"), &readable(r)))
                    .font(small)
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
        let count = format!(
            "{} / {}",
            num(c.get("evaluated").and_then(Value::as_u64).unwrap_or(0)),
            num(c.get("eligible").and_then(Value::as_u64).unwrap_or(0))
        );
        let status_label = t(&format!("privacyMirror:checkStatus.{status}"));
        let state = match status {
            "complete" => text(status_label)
                .font(small)
                .color(tk.muted_fg)
                .single_line(),
            "partial" | "bounded" => tb::chip(tk, Tone::Warning, None, status_label),
            _ => tb::chip(tk, Tone::Neutral, None, status_label),
        };
        let numbers = row()
            .gap(tk.r(0.75))
            .center_y()
            .flex_wrap()
            .child(
                text(count)
                    .font(tk.tsm(500.).features("'tnum' 1"))
                    .color(tk.fg)
                    .single_line(),
            )
            .child(if compact {
                state
            } else {
                row().w(tk.r(7.5)).justify_end().child(state)
            });
        let mut r = if compact {
            col().gap(tk.r(0.375)).child(left).child(numbers)
        } else {
            row().center_y().gap(tk.r(0.75)).child(left).child(numbers)
        };
        r = r.w_full().px(tk.card_pad()).py(tk.r(tb::PY)).role("row");
        if i > 0 {
            r = r
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout();
        }
        list = list.child(r);
    }
    d = d.child(list);
    let reasons: Vec<String> = coverage
        .get("stopped_reasons")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|code| {
                    let k = format!("privacyMirror:reason.{code}");
                    if crate::i18n::has(&k) {
                        t(&k)
                    } else {
                        t_or(
                            &format!(
                                "privacyMirror:reason.{}",
                                code.strip_prefix("entropy_").unwrap_or(code)
                            ),
                            &readable(code),
                        )
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if !reasons.is_empty() {
        d = d.child(
            col()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.75))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(bullets(tk, reasons)),
        );
    }
    let entropy = &p["entropy"];
    let results = items(entropy, "results");
    let omitted = n(entropy, "omitted") as usize;
    if !results.is_empty() || omitted > 0 {
        let eopen = is_open(app, "entropy");
        let mut e = sub_disclosure(
            tk,
            "entropy",
            eopen,
            tc(
                "privacyMirror:entropy.title",
                n(entropy, "evaluated") as usize,
                &[],
            ),
        );
        if eopen {
            let mut body = col()
                .w_full()
                .px(tk.card_pad())
                .pb(tk.r(0.75))
                .gap(tk.r(0.375))
                .child(paragraph(tk, t("privacyMirror:entropy.body")));
            for (i, r) in results.iter().enumerate() {
                let inv = r["investigation"].clone();
                let subject = subject_label(&inv, i, hide);
                let label = entropy_label(r);
                body = body.child(
                    row()
                        .key(format!("pm-ent-{i}"))
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .padding(tk.r(0.5))
                        .radius(tk.r(0.375))
                        .hover(tk.muted.alpha(0.35))
                        .focus_highlight(tk.muted)
                        .cursor(rune::Cursor::Pointer)
                        .role("button")
                        .focusable(true)
                        .label(format!(
                            "{} · {subject} · {label}",
                            t("privacyMirror:entropy.inspect")
                        ))
                        .on_press(move |a: &mut App| {
                            investigate(a, &inv, Workspace::Graph, "entropy")
                        })
                        .child(
                            col()
                                .w(0.)
                                .grow(1.)
                                .gap(tk.r(0.125))
                                .child(text(subject).font(small.mono()).color(tk.fg).wrap())
                                .child(paragraph(tk, label)),
                        )
                        .child(ic(&I::ARROW_UP_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden()),
                );
            }
            if omitted > 0 {
                body = body.child(
                    text(tc("privacyMirror:entropy.omitted", omitted, &[]))
                        .font(small)
                        .color(tk.muted_fg)
                        .wrap()
                        .pt(tk.r(0.5)),
                );
            }
            e = e.child(body);
        }
        d = d.child(e);
    }
    let aopen = is_open(app, "assumptions");
    let mut a = sub_disclosure(tk, "assumptions", aopen, t("privacyMirror:assumptions"));
    if aopen {
        let items = p
            .get("assumptions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| t_or(&format!("privacyMirror:statement.{s}"), s))
                    .collect()
            })
            .unwrap_or_default();
        a = a.child(
            col()
                .w_full()
                .px(tk.r(1.0))
                .pb(tk.r(0.75))
                .child(bullets(tk, items)),
        );
    }
    d.child(a)
}
/// One conditional-interpretation row's text: the exact count, a lower bound when the search
/// stopped early, else the reason (or status) it could not be evaluated.
pub fn entropy_label(r: &Value) -> String {
    let status = r.get("status").and_then(Value::as_str).unwrap_or("");
    let as_text = |k: &str| {
        r.get(k).and_then(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
        })
    };
    let (count, lower) = (
        as_text("interpretation_count"),
        as_text("interpretation_count_lower_bound"),
    );
    if status == "exact" && count.as_deref() == Some("1") {
        return t("privacyMirror:entropy.interpretationOne");
    }
    if status == "exact" && count.is_some() {
        return tr(
            "privacyMirror:entropy.interpretations",
            &[("countText", &count.unwrap_or_default())],
        );
    }
    if ["budget_exhausted", "timeout", "model_bounded"].contains(&status)
        && count.is_none()
        && lower.is_some()
    {
        return tr(
            "privacyMirror:entropy.lowerBound",
            &[("countText", &lower.unwrap_or_default())],
        );
    }
    let code = r
        .get("reason")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(status);
    t_or(&format!("privacyMirror:reason.{code}"), &readable(code))
}
