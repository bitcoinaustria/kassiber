//! Evidence types describe the returned personal findings only. A click narrows
//! the list without changing the report, its coverage or surrounding activity.
use super::*;

/// The report can use different codes for the same visible evidence label.
/// Keep the underlying groups distinct, but give each label just one filter.
fn authority(f: &Value) -> &str {
    match f["authority"].as_str() {
        Some("derived") => "heuristic",
        Some("source_claim") => "sourced_claim",
        Some(code) => code,
        None => "unavailable",
    }
}

fn evidence_label(code: &str) -> String {
    t_or(&format!("privacyMirror:authority.{code}"), &readable(code))
}

fn ink(tk: &Tk, code: &str) -> Color {
    match code {
        "observed" => tk.chart_value,
        "heuristic" | "hypothesis" => tk.chart_btc,
        _ => tk.chart_price,
    }
}

pub(super) fn summary(app: &App, tk: &Tk, rows: &[Value], head: &str) -> El {
    let title = t(&format!("privacyMirror:headline.{head}"));
    let mut card = surface(tk)
        .key("pm-summary")
        .padding(tk.card_pad())
        .gap(tk.r(0.625))
        .role("region")
        .label(title.clone());
    if head != "personal_findings" {
        card = card
            .child(
                text(title)
                    .font(tk.tbase(600.))
                    .color(tk.fg)
                    .wrap()
                    .role("heading")
                    .level(2),
            )
            .child(paragraph(
                tk,
                t(&format!("privacyMirror:headlineBody.{head}")),
            ));
        if matches!(head, "no_local_evidence" | "no_owned_outputs") {
            card = card.child(
                row().child(
                    button::button_trailing(
                        tk,
                        "pm-connect",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("privacyMirror:connect"),
                        &I::ARROW_UP_RIGHT,
                        true,
                    )
                    .on_press(|a: &mut App| crate::shell::go(a, "/connections")),
                ),
            );
        }
        return card;
    }

    let mut parts = std::collections::BTreeMap::new();
    for f in rows.iter().filter(|f| personal(f)) {
        *parts.entry(authority(f)).or_insert(0usize) += 1;
    }
    let count = parts.values().sum::<usize>();
    let mut parts: Vec<_> = parts.into_iter().collect();
    parts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    // The rows' hover fill reaches into the card's padding; their text stays on its edge.
    let mut chart = col().mx(-tk.r(0.375)).gap(tk.r(0.125));
    let filter = app.provenance.mirror.authority.as_deref();
    for (index, &(code, n)) in parts.iter().enumerate() {
        let color = ink(tk, code);
        let selected = filter == Some(code);
        let label = evidence_label(code);
        let mut track = row()
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .h(tk.r(0.5))
            .fill(tk.muted)
            .clip_rounded(tk.r(0.25))
            .a11y_hidden()
            .child(
                el().w(0.)
                    .min_w(2.)
                    .grow(n as f32)
                    .h(tk.r(0.5))
                    .radius(tk.r(0.25))
                    .fill(color)
                    .opacity(if filter.is_some() && !selected {
                        0.4
                    } else {
                        1.
                    }),
            );
        if count > n {
            track = track.child(el().w(0.).grow((count - n) as f32));
        }
        let mut item = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .radius(tk.r(0.375))
            .px(tk.r(0.375))
            .py(tk.r(0.3125))
            .child(
                text(label.clone())
                    .w(tk.r(7.))
                    .font(tk.txs(500.))
                    .color(tk.fg)
                    .wrap(),
            )
            .child(track)
            .child(
                text(n.to_string())
                    .w(tk.r(2.25))
                    .align(rune::Align::End)
                    .font(tk.txs(600.).features("'tnum' 1"))
                    .color(tk.fg),
            );
        if parts.len() > 1 {
            let code = code.to_owned();
            let help = if selected {
                t("privacyMirror:showAll")
            } else {
                tr("privacyMirror:filter", &[("kind", &label)])
            };
            if selected {
                item = item.fill(tk.muted);
            }
            item = item
                .key(format!("pm-filter-{index}"))
                .role("button")
                .checked(selected)
                .label(format!("{label} · {n}"))
                .help(help)
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .hover(tk.muted.alpha(0.6))
                .focus_highlight(tk.muted)
                .on_press(move |a: &mut App| {
                    a.provenance.mirror.authority = (!selected).then(|| code.clone())
                });
        }
        chart = chart.child(item);
    }
    let total = tc("privacyMirror:repeatedFindings", count, &[]);
    // Keep an observed, personal recommendation visible beside the scope.
    // Context and hypothetical links must never be promoted to a personal fact.
    let tip = rows
        .iter()
        .filter(|f| {
            personal(f)
                && authority(f) == "observed"
                && filter.is_none_or(|selected| selected == authority(f))
        })
        .find_map(|f| {
            let code = f["code"].as_str()?;
            let key = format!("privacyMirror:tip.{code}");
            crate::i18n::has(&key)
                .then(|| (t(&format!("privacyMirror:findingTitle.{code}")), t(&key)))
        });
    if let Some((finding, advice)) = tip {
        card = card
            .child(frame::caption(
                tk,
                &I::FINGERPRINT,
                &format!("{title} · {total}"),
            ))
            .child(
                text(finding)
                    .font(tk.tbase(600.))
                    .color(tk.fg)
                    .wrap()
                    .w_full(),
            )
            .child(paragraph(tk, advice).key("pm-advice"));
    } else {
        card = card
            .child(frame::caption(tk, &I::FINGERPRINT, &title))
            .child(
                text(total)
                    .font(frame::figure(tk, 1.625))
                    .color(tk.fg)
                    .wrap(),
            );
    }
    card.clip_rounded(tk.card_radius()).child(chart)
}

pub(super) fn list(
    app: &App,
    tk: &Tk,
    rows: &[Value],
    groups: &[Vec<usize>],
    own: bool,
    compact: bool,
) -> El {
    let mut card = surface(tk).w_full().clip_rounded(tk.card_radius());
    let filter = app.provenance.mirror.authority.as_deref();
    if own {
        let title = t("privacyMirror:groups.attention");
        let mut heading = row()
            .w_full()
            .center_y()
            .flex_wrap()
            .gap(tk.r(0.5))
            .px(tk.card_pad())
            .py(tk.r(0.75))
            .child(
                frame::caption(tk, &I::EYE, &title)
                    .w(0.)
                    .min_w(tk.r(12.))
                    .grow(1.),
            );
        if filter.is_some() {
            heading = heading.child(
                button(
                    tk,
                    "pm-show-all",
                    Variant::Link,
                    Size::Xs,
                    None,
                    &t("privacyMirror:showAll"),
                    true,
                )
                .on_press(|a: &mut App| a.provenance.mirror.authority = None),
            );
        }
        card = card
            .key("pm-attention")
            .role("region")
            .label(title)
            .child(heading);
    } else {
        let open = is_open(app, "context");
        let count = rows.iter().filter(|f| !personal(f)).count();
        let label = format!(
            "{} · {}",
            t("privacyMirror:groups.context"),
            tc("privacyMirror:repeatedFindings", count, &[])
        );
        let note = t("privacyMirror:groups.contextNote");
        let summary = row()
            .gap(tk.r(0.75))
            .center_y()
            .child(tb::lead_glyph(tk, &I::NETWORK, tk.muted_fg))
            .child(
                col()
                    .min_w(0.)
                    .grow(1.)
                    .gap(tk.r(0.125))
                    .child(text(label.clone()).font(tk.tsm(600.)).color(tk.fg).wrap())
                    .child(
                        text(note.clone())
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            );
        card = card.key("pm-context").child(disclosure(
            tk,
            "context",
            open,
            format!("{label} · {note}"),
            summary,
            [tk.card_pad(), tk.r(0.875)],
        ));
        if !open {
            return card;
        }
    }
    for g in groups {
        let first = &rows[g[0]];
        if personal(first) == own && (!own || filter.is_none_or(|code| code == authority(first))) {
            card = card.child(pattern(app, tk, rows, g, compact));
        }
    }
    card
}

fn pattern(app: &App, tk: &Tk, rows: &[Value], g: &[usize], compact: bool) -> El {
    let f = &rows[g[0]];
    let k = format!("group-{}", g[0]);
    let open = is_open(app, &k);
    let code = f["code"].as_str().unwrap_or_default();
    let title = t_or(
        &format!("privacyMirror:findingTitle.{code}"),
        f["title"].as_str().unwrap_or_default(),
    );
    let detail = t_or(
        &format!("privacyMirror:findingDetail.{code}"),
        f["detail"].as_str().unwrap_or_default(),
    );
    let category = f["category"].as_str().unwrap_or_default();
    let relevance = f["relevance"].as_str().unwrap_or_default();
    let count = tc("privacyMirror:repeatedFindings", g.len(), &[]);
    let meta = format!(
        "{} · {}",
        evidence_label(authority(f)),
        t_or(
            &format!("privacyMirror:relevance.{relevance}"),
            &readable(relevance)
        )
    );
    let warning = personal(f) && g.iter().any(|&i| rows[i]["severity"] == "warning");
    let icon = if warning {
        tb::lead_tile(tk, &I::TRIANGLE_ALERT, Tone::Warning)
    } else {
        tb::lead_glyph(tk, category_glyph(category), tk.muted_fg)
    };
    let label = format!("{title} · {count} · {meta}. {detail}");
    let content = row().items_start().gap(tk.r(0.75)).child(icon).child(
        col()
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .gap(tk.r(0.25))
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(tk.r(0.5))
                    .center_y()
                    .justify_between()
                    .child(text(title).font(tk.tsm(600.)).color(tk.fg).wrap().min_w(0.))
                    .child(text(count).font(tk.txs(500.)).color(tk.muted_fg)),
            )
            .child(text(meta).font(tk.txs(400.)).color(tk.muted_fg).wrap())
            .child(paragraph(tk, detail).mt(tk.r(0.25)).max_w(tk.r(52.))),
    );
    let content = if !compact && let Some(diagram) = illustration(tk, code) {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(1.25))
            .child(content.w(0.).grow(1.).min_w(0.))
            .child(diagram)
    } else {
        content
    };
    let mut panel = divided(tk).key(format!("pm-{k}")).child(disclosure(
        tk,
        &k,
        open,
        label,
        content,
        [tk.card_pad(), tk.r(0.875)],
    ));
    if open {
        panel = panel.child(instances(app, tk, rows, g));
    }
    panel
}

fn instances(app: &App, tk: &Tk, rows: &[Value], g: &[usize]) -> El {
    let first = g[0];
    let last = (g.len() - 1) / PAGE_SIZE;
    let page = app
        .provenance
        .mirror
        .pages
        .get(&first)
        .copied()
        .unwrap_or_default()
        .min(last);
    let start = page * PAGE_SIZE;
    let end = g.len().min(start + PAGE_SIZE);
    let mut body = divided(tk)
        .fill(tk.muted.alpha(0.16))
        .px(tk.card_pad())
        .py(tk.r(0.5));
    let tip = format!(
        "privacyMirror:tip.{}",
        rows[first]["code"].as_str().unwrap_or_default()
    );
    if personal(&rows[first]) && crate::i18n::has(&tip) {
        body = body.child(
            row()
                .w_full()
                .gap(tk.r(0.5))
                .py(tk.r(0.5))
                .items_start()
                .child(ic(&I::INFO, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(
                    text(t(&tip))
                        .font(tk.txs(500.))
                        .color(tk.fg)
                        .wrap()
                        .min_w(0.)
                        .grow(1.),
                ),
        );
    }
    for &i in &g[start..end] {
        body = body.child(instance(app, tk, &rows[i], i));
    }
    if last > 0 {
        let mut controls = row()
            .w_full()
            .center_y()
            .justify_end()
            .gap(tk.r(0.375))
            .pt(tk.r(0.375))
            .child(
                text(format!("{}–{} / {}", start + 1, end, g.len()))
                    .font(tk.txs(500.).features("'tnum' 1"))
                    .color(tk.muted_fg),
            );
        for (dir, glyph, next) in [
            ("previous", &I::CHEVRON_LEFT, page.checked_sub(1)),
            ("next", &I::CHEVRON_RIGHT, (page < last).then_some(page + 1)),
        ] {
            let b = button::icon_button(
                tk,
                format!("pm-{first}-{dir}"),
                Variant::Ghost,
                tk.r(1.75),
                glyph,
                tk.r(0.875),
                t(&format!("privacyMirror:{dir}")),
            );
            controls = controls.child(if let Some(p) = next {
                b.on_press(move |a: &mut App| {
                    a.provenance.mirror.pages.insert(first, p);
                })
            } else {
                b.focusable(false).disabled(true).opacity(0.4)
            });
        }
        body = body.child(controls);
    }
    body
}

fn instance(app: &App, tk: &Tk, f: &Value, i: usize) -> El {
    let inv = &f["investigation"];
    let subject = subject_label(inv, i, app.prefs.hide_sensitive());
    let affected = n(f, "affected_output_count") as usize;
    let mut target = col().min_w(0.).grow(1.).gap(tk.r(0.125)).child(
        text(subject.clone())
            .font(tk.txs(500.).mono())
            .color(tk.fg)
            .wrap(),
    );
    let mut label = format!("{} · {subject}", t("privacyMirror:investigate"));
    if affected > 0 {
        let effect = tc("privacyMirror:affectedOutputs", affected, &[]);
        label.push_str(&format!(" · {effect}"));
        target = target.child(text(effect).font(tk.txs(400.)).color(tk.muted_fg).wrap());
    }
    let finding = f.clone();
    let jump = row()
        .key(format!("pm-inv-{i}"))
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .gap(tk.r(0.5))
        .center_y()
        .role("button")
        .label(label)
        .help(t("privacyMirror:workbench"))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_highlight(tk.muted)
        .hover(tk.muted.alpha(0.5))
        .radius(tk.r(0.375))
        .padding(tk.r(0.5))
        .on_press(move |a: &mut App| open_finding(a, &finding))
        .child(target)
        .child(
            text(t("privacyMirror:diagram.open"))
                .font(tk.txs(500.))
                .color(tk.fg),
        )
        .child(ic(&I::ARROW_UP_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden());
    let mut line = row().w_full().gap(tk.r(0.375)).center_y().child(jump);
    let k = format!("basis-{i}");
    let open = is_open(app, &k);
    let basis = ["assumptions", "limitations"]
        .iter()
        .flat_map(|key| items(f, key))
        .filter_map(Value::as_str)
        .map(|s| t_or(&format!("privacyMirror:statement.{s}"), &readable(s)))
        .collect::<Vec<_>>();
    if !basis.is_empty() {
        let title = t("privacyMirror:findingBasis");
        line = line.child(
            button::icon_button(
                tk,
                format!("pm-{k}-summary"),
                Variant::Ghost,
                tk.r(1.75),
                &I::INFO,
                tk.r(0.875),
                title.clone(),
            )
            .expanded(open)
            .label(format!("{title} · {subject}"))
            .on_press(move |a: &mut App| toggle(a, &k)),
        );
    }
    if personal(f) && app.prefs.ai_features {
        let busy = app.provenance.mirror.asking || app.assistant.streaming;
        let query = inv.clone();
        let title = t("privacyMirror:explain");
        let b = button::icon_button(
            tk,
            format!("pm-explain-{i}-ask"),
            Variant::Ghost,
            tk.r(1.75),
            &I::SPARKLES,
            tk.r(0.875),
            title.clone(),
        )
        .label(format!("{title} · {subject}"));
        line = line.child(if busy {
            b.disabled(true).focusable(false).opacity(0.5)
        } else {
            b.on_press(move |a: &mut App| ask(a, Some(&query)))
        });
    }
    let mut entry = col().key(format!("pm-entry-{i}")).w_full().child(line);
    if open && !basis.is_empty() {
        entry = entry.child(
            col()
                .w_full()
                .padding(tk.r(0.5))
                .gap(tk.r(0.375))
                .child(
                    text(t("privacyMirror:findingBasis"))
                        .font(tk.txs(600.))
                        .color(tk.fg),
                )
                .child(bullets(tk, basis)),
        );
    }
    entry
}

/// A schematic of the returned finding code, never a second graph or a
/// claim about which individual outputs are linked. The text is authoritative.
fn illustration(tk: &Tk, code: &str) -> Option<El> {
    let (left, right, relation) = match code {
        "script_reuse" => ("output", "output", "script"),
        "change_script_return" => ("input", "output", "script"),
        "common_input_control" => ("input", "input", "joint"),
        _ => return None,
    };
    let label = |k: &str| t(&format!("privacyMirror:diagram.{k}"));
    let endpoint = |k: &str| {
        row()
            .center_y()
            .gap(tk.r(0.25))
            .px(tk.r(0.5))
            .h(tk.r(1.625))
            .radius(tk.r(0.5))
            .border(1., tk.border)
            .fill(tk.background)
            .child(ic(&I::COINS, tk.r(0.75), tk.muted_fg))
            .child(text(label(k)).font(tk.px(11., 500.)).color(tk.fg))
    };
    let ink = crate::provenance::chain::kit::ca::physical();
    let line = || el().h(1.5).w(0.).grow(1.).fill(ink);
    let symbol = if relation == "script" {
        &I::FINGERPRINT
    } else {
        &I::GIT_BRANCH
    };
    Some(
        col()
            .w(tk.r(15.5))
            .gap(tk.r(0.375))
            .a11y_hidden()
            .child(
                row()
                    .w_full()
                    .center_y()
                    .child(endpoint(left))
                    .child(line())
                    .child(
                        row()
                            .size(tk.r(1.875), tk.r(1.875))
                            .center()
                            .radius(tk.r(1.))
                            .fill(ink.alpha(0.12))
                            .child(ic(symbol, tk.r(1.125), ink)),
                    )
                    .child(line())
                    .child(endpoint(right)),
            )
            .child(
                text(format!("{} · {}", label("example"), label(relation)))
                    .w_full()
                    .align(rune::Align::Center)
                    .font(tk.px(11., 400.))
                    .color(tk.muted_fg),
            ),
    )
}
