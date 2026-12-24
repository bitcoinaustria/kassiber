//! The suggestions card's view (`ReviewTransfers` with `framed`): the titled header with its
//! count, the info note, the saved view's chip and the bulk actions; the live status line; one
//! row per candidate laid out by the list's width (`@min-[60rem]/moves`); "Show more"; the bulk
//! confirmation with the core's plan.

use rune::{Cx, El, col, el, row, text};
use rune_kit::Placement;
use serde_json::Value;

use super::model::{self, candidate_key, s};
use super::{Popup, SHOWN};
use crate::app::{App, ThemeMode};
use crate::custody::kit::{self, Entry};
use crate::i18n::{Lang, t, tc, tr};
use crate::icons as I;
use crate::theme::{MASK, Tk};
use crate::ui::button::{self as btn, Size, Variant};
use crate::ui::reveal::Reveal;
use crate::ui::sensitive;

pub fn card(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    filter_label: Option<&str>,
) -> El {
    let st = &app.custody.sugg;
    let hidden = app.prefs.hide_sensitive();
    // `if (suggest.isLoading && framed) return null`.
    if st.loading && st.live.is_none() {
        return el();
    }
    if st.failed && st.live.is_none() {
        return kit::surface(tk)
            .key("review-transfers")
            .w_full()
            .px(tk.card_pad())
            .py(tk.r(0.875))
            .role("alert")
            .child(
                text(t("review:inbox.transfers.title"))
                    .font(tk.tsm(600.0))
                    .color(tk.fg)
                    .role("heading"),
            )
            .child(
                text(t("review:inbox.transfers.unavailable"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .mt(tk.r(0.25)),
            );
    }
    let cands = st.candidates();
    if cands.is_empty() && st.undo.is_none() && st.error.is_none() && filter_label.is_none() {
        return el();
    }
    let exact = model::bulk_pairable(&cands);
    let chosen = cands
        .iter()
        .filter(|c| st.selected.contains(&candidate_key(c)))
        .count();
    let bulk_busy = st.bulk.as_ref().is_some_and(|b| b.busy);
    let refreshing = crate::custody::updating(app);

    // Header actions.
    let mut actions = row().gap(tk.r(0.5)).center_y().flex_wrap();
    if chosen > 0 {
        let enabled = st.saving == 0 && !bulk_busy;
        let mut b = btn::button(
            tk,
            "tp-sugg-dismiss-selected",
            Variant::Outline,
            Size::Sm,
            None,
            &tc("review:inbox.transfers.dismissSelected", chosen, &[]),
            enabled,
        );
        if enabled {
            b = b.on_press(super::dismiss_selected);
        }
        actions = actions.child(b);
    }
    if !exact.is_empty() {
        let enabled = !refreshing && st.saving == 0 && !bulk_busy;
        let mut b = btn::button(
            tk,
            "tp-sugg-pair-exact",
            Variant::Default,
            Size::Sm,
            None,
            &tc("review:inbox.transfers.pairExact", exact.len(), &[]),
            enabled,
        );
        if enabled {
            b = b.on_press(super::prepare_bulk);
        }
        actions = actions.child(b);
    }
    let mut extras = vec![crate::review::kit::info_note(
        tk,
        "tp-sugg-about",
        t("review:inbox.transfers.aboutLabel"),
        &[
            t("review:inbox.transfers.why"),
            t("review:inbox.transfers.policyNote"),
        ],
        st.popup == Some(Popup::Info),
        layer,
        |a: &mut App, _: &str| super::toggle_popup(a, Popup::Info),
    )];
    if let Some(name) = filter_label {
        extras.push(
            crate::ui::filter_chip(
                tk,
                "tp-sugg-view-chip",
                &tr("review:inbox.transfers.view", &[("name", name)]),
                tr("review:inbox.transfers.clearView", &[("name", name)]),
            )
            .on_press(crate::custody::page::clear_saved_view),
        );
    }
    let count = (!cands.is_empty()).then(|| cands.len().to_string());
    let has_actions = chosen > 0 || !exact.is_empty();
    let mut c = kit::surface(tk)
        .key("review-transfers")
        .w_full()
        .role("region")
        .label(t("review:inbox.transfers.title"));
    c = c.child(kit::card_header(
        tk,
        t("review:inbox.transfers.title"),
        count,
        extras,
        has_actions.then_some(actions),
    ));
    if filter_label.is_some() && cands.is_empty() {
        c = c.child(kit::rule(tk)).child(
            row().w_full().px(tk.card_pad()).py(tk.r(0.75)).child(
                text(t("review:inbox.transfers.viewEmpty"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    // The status line (saving / the undo offer) and the error, both live regions.
    if st.saving > 0 {
        c = c.child(
            row()
                .key("tp-sugg-status")
                .w_full()
                .px(tk.card_pad())
                .pb(tk.r(0.75))
                .gap(tk.r(0.375))
                .center_y()
                .role("status")
                .child(kit::spinner(tk, tk.r(0.75), tk.muted_fg))
                .child(
                    text(t("review:inbox.transfers.saving"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    } else if let Some(u) = &st.undo {
        c = c.child(
            row()
                .key("tp-sugg-status")
                .w_full()
                .px(tk.card_pad())
                .pb(tk.r(0.75))
                .gap(tk.r(0.5))
                .center_y()
                .flex_wrap()
                .role("status")
                .child(sensitive(
                    u.label.clone(),
                    tk.txs(400.0),
                    tk.muted_fg,
                    hidden,
                ))
                .child(
                    btn::button(
                        tk,
                        "tp-sugg-undo",
                        Variant::Link,
                        Size::Xs,
                        None,
                        &t("review:inbox.transfers.undo"),
                        true,
                    )
                    .on_press(super::run_undo),
                ),
        );
    }
    if let Some(e) = &st.error {
        c = c.child(
            row().w_full().px(tk.card_pad()).pb(tk.r(0.75)).child(
                text(e.clone())
                    .font(tk.txs(400.0))
                    .color(tk.destructive)
                    .role("alert")
                    .wrap(),
            ),
        );
    }
    if !cands.is_empty() {
        let lw = cx
            .layout_size("review-transfers")
            .map(|[w, _]| w)
            .filter(|w| *w > 0.0)
            .unwrap_or_else(|| kit::page_w(app, cx, tk));
        let wide = lw >= tk.r(55.0);
        let shown: Vec<&Value> = if st.expanded {
            cands.iter().collect()
        } else {
            cands.iter().take(SHOWN).collect()
        };
        // Auto columns are as wide as their widest cell, so every row's edges line up.
        let act_w = shown
            .iter()
            .map(|c| action_width(tk, c))
            .fold(0.0f32, f32::max);
        let mut list = col().key("review-transfers-list").w_full().role("list");
        for cnd in shown {
            list = list
                .child(kit::rule(tk))
                .child(candidate_row(app, cx, tk, layer, cnd, wide, act_w));
        }
        c = c.child(list);
        if cands.len() > SHOWN {
            let label = if st.expanded {
                t("review:inbox.transfers.showFewer")
            } else {
                tc("review:inbox.transfers.showMore", cands.len() - SHOWN, &[])
            };
            c = c.child(
                row().w_full().child(
                    btn::button(
                        tk,
                        "tp-sugg-more",
                        Variant::Ghost,
                        Size::Sm,
                        None,
                        &label,
                        true,
                    )
                    .mx(tk.r(0.5))
                    .my(tk.r(0.5))
                    .expanded(st.expanded)
                    .on_press(|a: &mut App| a.custody.sugg.expanded = !a.custody.sugg.expanded),
                ),
            );
        }
    }
    if st.bulk.is_some() {
        bulk_dialog(app, tk, layer, exact.len());
    }
    c
}

/// The actions cell's width: the Link or Review button and the menu (`gap-0.5`).
fn action_width(tk: &Tk, c: &Value) -> f32 {
    let review = model::needs_review(c);
    let label = t(if review {
        "review:inbox.transfers.review"
    } else {
        "review:inbox.transfers.pair"
    });
    // Measured in the button's font: a character estimate is narrower than macOS draws it.
    let text_w = rune::text::measure(&label, &[], tk.txs(500.0), None).0 + 1.0;
    let icon = if review {
        0.0
    } else {
        tk.r(0.875) + tk.r(0.25)
    };
    tk.r(0.625) * 2.0 + text_w + icon + tk.r(0.125) + tk.r(1.75)
}

#[allow(clippy::too_many_arguments)]
fn candidate_row(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    c: &Value,
    wide: bool,
    act_w: f32,
) -> El {
    let hidden = app.prefs.hide_sensitive();
    let key = candidate_key(c);
    let route_label = crate::review::transfer::route(c, hidden);
    let review = model::needs_review(c);
    // Checkbox and date.
    let sel = app.custody.sugg.selected.contains(&key);
    let k1 = key.clone();
    let check = crate::review::kit::checkbox(
        tk,
        format!("tp-sugg-select-{key}"),
        sel,
        true,
        tr(
            "review:inbox.transfers.selectLabel",
            &[("route", &route_label)],
        ),
    )
    .on_press(move |a: &mut App| super::toggle_selected(a, &k1));
    let date_style = if wide { tk.txs(400.0) } else { tk.t2xs(400.0) };
    let date = row()
        .gap(tk.r(0.625))
        .center_y()
        .child(check)
        .child(sensitive(
            crate::format::short_date(c["out_occurred_at"].as_str()),
            date_style.features("'tnum' 1"),
            tk.muted_fg,
            hidden,
        ));
    // Link (exact, uncontested) or Review (opens Link manually on the send), then the menu.
    let out_id = s(c, "out_id");
    let in_id = s(c, "in_id");
    let primary = if review {
        let o = out_id.clone();
        btn::button(
            tk,
            format!("tp-sugg-review-{key}"),
            Variant::Outline,
            Size::Xs,
            None,
            &t("review:inbox.transfers.review"),
            true,
        )
        .label(tr(
            "review:inbox.transfers.reviewLabel",
            &[("route", &route_label)],
        ))
        .on_press(move |a: &mut App| crate::custody::page::open_link(a, Some(o.clone())))
    } else {
        let cc = c.clone();
        btn::button(
            tk,
            format!("tp-sugg-pair-{key}"),
            Variant::Outline,
            Size::Xs,
            Some(&I::CHECK),
            &t("review:inbox.transfers.pair"),
            true,
        )
        .label(tr(
            "review:inbox.transfers.pairLabel",
            &[("route", &route_label)],
        ))
        .on_press(move |a: &mut App| super::decide(a, &cc, true))
    };
    let menu_key = format!("tp-sugg-menu-{key}");
    let open = app.custody.sugg.popup == Some(Popup::Row(key.clone()));
    if open {
        let (cc, o, o2, i2) = (c.clone(), out_id.clone(), out_id.clone(), in_id.clone());
        let entries = vec![
            Entry::Item {
                key: format!("tp-sugg-dismiss-{key}"),
                glyph: Some(&I::X),
                label: t("review:inbox.transfers.dismiss"),
                hint: None,
                badge: false,
                disabled: false,
                title: None,
                on: std::rc::Rc::new(move |a: &mut App| super::decide(a, &cc, false)),
            },
            Entry::item(
                format!("tp-sugg-diff-{key}"),
                Some(&I::LINK_2),
                t("review:inbox.transfers.linkDifferently"),
                move |a: &mut App| crate::custody::page::open_link(a, Some(o.clone())),
            ),
            Entry::Sep,
            Entry::item(
                format!("tp-sugg-sent-{key}"),
                Some(&I::ARROW_UP_RIGHT),
                t("review:transfersPage.rowMenu.showSent"),
                move |a: &mut App| crate::custody::show_transaction(a, &o2, None),
            ),
            Entry::item(
                format!("tp-sugg-recv-{key}"),
                Some(&I::ARROW_UP_RIGHT),
                t("review:transfersPage.rowMenu.showReceived"),
                move |a: &mut App| crate::custody::show_transaction(a, &i2, None),
            ),
        ];
        kit::menu(
            tk,
            layer,
            &format!("{menu_key}-content"),
            &menu_key,
            Placement::BottomEnd,
            None,
            entries,
            super::close_popup,
        );
    }
    let k2 = key.clone();
    let menu = btn::icon_button(
        tk,
        menu_key,
        Variant::Ghost,
        tk.r(1.75),
        &I::ELLIPSIS,
        tk.r(0.875),
        tr(
            "review:inbox.transfers.moreLabel",
            &[("route", &route_label)],
        ),
    )
    .expanded(open)
    .on_press(move |a: &mut App| super::toggle_popup(a, Popup::Row(k2.clone())));
    let actions = row()
        .w(act_w)
        .gap(tk.r(0.125))
        .center_y()
        .justify_end()
        .child(primary)
        .child(if open { menu } else { menu.reveal_hint() });
    crate::review::transfer::Row {
        date,
        actions,
        wide,
        uniform: false,
    }
    .render(app, cx, tk, c)
    .key(format!("tp-sugg-row-{key}"))
    .px(tk.r(crate::ui::table::EDGE))
}

/// `ReviewTaxDeltaView`: the previewed tax change by year.
fn tax_delta(tk: &Tk, artifact: &Value, hidden: bool) -> Option<El> {
    let (tax, years) = model::tax_delta(artifact)?;
    let cur = s(&tax, "fiat_currency");
    let money = |v: f64| {
        if hidden {
            MASK.to_owned()
        } else {
            format!(
                "{}{}",
                if v > 0.0 { "+" } else { "" },
                crate::format::fiat(v, &cur)
            )
        }
    };
    let mut c = col()
        .w_full()
        .gap(tk.r(0.25))
        .label(t("assistant:review.tax.title"))
        .child(
            text(t("assistant:review.tax.title"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        );
    if years.is_empty() {
        return Some(
            c.child(
                text(t("assistant:review.tax.unchanged"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            ),
        );
    }
    let at = s(&tax, "jurisdiction") == "AT";
    for y in &years {
        let num = |k: &str| s(y, k).parse::<f64>().unwrap_or(0.0);
        let mut parts = vec![
            format!(
                "{} {}",
                t("assistant:review.tax.realized"),
                money(num("realized_gain_loss"))
            ),
            format!(
                "{} {}",
                t("assistant:review.tax.income"),
                money(num("income"))
            ),
        ];
        if at {
            let year = y["year"].as_i64().unwrap_or(0);
            parts.push(if let Some(cents) = y["estimated_tax_eur_cents"].as_f64() {
                format!(
                    "{} {}",
                    t("assistant:review.tax.indicative"),
                    money(cents / 100.0)
                )
            } else if let Some(after) = tax["years"]
                .as_array()
                .and_then(|a| a.iter().find(|r| r["year"].as_i64() == Some(year)))
                .and_then(|r| r["indicative_tax"]["estimated_tax_eur_cents"].as_f64())
            {
                let amount = if hidden {
                    MASK.to_owned()
                } else {
                    crate::format::fiat(after / 100.0, &cur)
                };
                tr(
                    "assistant:review.tax.indicativeAfter",
                    &[("amount", &amount)],
                )
            } else {
                t("assistant:review.tax.withheld")
            });
        }
        c = c.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .items_end()
                .flex_wrap()
                .child(
                    text(y["year"].to_string())
                        .font(tk.txs(500.0).features("'tnum' 1"))
                        .color(tk.fg),
                )
                .child(
                    text(parts.join(" · "))
                        .font(tk.txs(400.0).features("'tnum' 1"))
                        .color(tk.fg)
                        .wrap(),
                ),
        );
    }
    Some(c)
}

/// The bulk confirmation: the core's plan, then one confirmation that applies exactly it.
fn bulk_dialog(app: &App, tk: &Tk, layer: &mut Vec<El>, exact: usize) {
    let st = &app.custody.sugg;
    let b = st.bulk.as_ref().unwrap();
    let hidden = app.prefs.hide_sensitive();
    let count = b
        .preview
        .as_ref()
        .and_then(|(a, _)| a["operations"].as_array().map(Vec::len))
        .unwrap_or(if b.count > 0 { b.count } else { exact });
    let title = tc("review:inbox.transfers.bulk.title", count, &[]);
    let mut c = col()
        .w_full()
        .gap(tk.r(1.0))
        .label(title.clone())
        .child(kit::dialog_header(
            tk,
            title,
            Some(t("review:inbox.transfers.bulk.body")),
        ));
    if let Some(e) = &st.error {
        c = c.child(
            text(e.clone())
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
        );
    }
    match &b.preview {
        Some((a, _)) => {
            if let Some(d) = tax_delta(tk, a, hidden) {
                c = c.child(d);
            }
        }
        None => {
            c = c.child(
                text(t("review:inbox.transfers.saving"))
                    .font(tk.tsm(400.0))
                    .color(tk.fg)
                    .role("status"),
            )
        }
    }
    let enabled = !b.busy && b.preview.is_some();
    let label = tc("review:inbox.transfers.bulk.confirm", count, &[]);
    let mut confirm = if b.applying {
        btn::button_busy(
            tk,
            "tp-sugg-bulk-confirm",
            Variant::Default,
            Size::Sm,
            true,
            None,
            &label,
            false,
        )
    } else {
        btn::button(
            tk,
            "tp-sugg-bulk-confirm",
            Variant::Default,
            Size::Sm,
            None,
            &label,
            enabled,
        )
    };
    if enabled {
        confirm = confirm.on_press(super::pair_all_exact);
    }
    let cancel = btn::button(
        tk,
        "tp-sugg-bulk-cancel",
        Variant::Outline,
        Size::Sm,
        None,
        &t("review:inbox.transfers.bulk.cancel"),
        !b.busy,
    )
    .on_press(super::close_bulk);
    c = c.child(kit::dialog_footer(tk).child(cancel).child(confirm));
    kit::dialog(app, tk, layer, "tp-sugg-bulk", 32.0, c, super::close_bulk);
}

// ---- Scenes ------------------------------------------------------------------------------------

/// The page on its Needs-you list with the suggestions read.
fn needs(a: &mut App) {
    a.navigate(crate::custody::route::TOOLS);
    crate::custody::prime(a);
    a.custody.page.tab = Some(crate::custody::page::StatusTab::Needs);
    // The card asks for its read while drawing; start it as the first frame would.
    *a.custody.sugg.want.borrow_mut() = Some(Default::default());
    prime_card(a);
}

/// Runs the card's first read and settles it (headless).
fn prime_card(a: &mut App) {
    let mut tx = rune::Tx::default();
    super::poll(a, &mut tx);
    crate::custody::settle(a);
}

fn first_key(a: &App) -> Option<String> {
    a.custody.sugg.candidates().first().map(candidate_key)
}

/// Hides the first `n` suggestions as decided and offers their Undo, as a dismissal's reply does.
fn fake_undo(a: &mut App, n: usize) {
    let cands: Vec<Value> = a.custody.sugg.candidates().into_iter().take(n).collect();
    // A book without suggestions has nothing to undo.
    if cands.is_empty() {
        return;
    }
    let keys: Vec<String> = cands.iter().map(candidate_key).collect();
    super::hide_for_scene(a, &keys);
    let label = if n == 1 {
        tr(
            "review:inbox.transfers.dismissed",
            &[(
                "route",
                &tr(
                    "review:inbox.transfers.route",
                    &[
                        ("from", &s(&cands[0], "out_wallet_label")),
                        ("to", &s(&cands[0], "in_wallet_label")),
                    ],
                ),
            )],
        )
    } else {
        tc("review:inbox.transfers.dismissedMany", n, &[])
    };
    a.custody.sugg.undo = Some(super::Undo {
        decisions: vec![],
        label,
        deadline: a.clock + 3600.0,
    });
}

/// Opens the page on a saved view, by name (`savedView=<id>`), with the card read for its filter.
fn open_view(a: &mut App, name: &str) {
    crate::custody::rules::open(a);
    crate::custody::settle(a);
    let views: Vec<Value> = a
        .custody
        .rules
        .transfer_views
        .iter()
        .chain(a.custody.rules.swap_views.iter())
        .cloned()
        .collect();
    crate::custody::rules::close(a);
    let Some(v) = views.into_iter().find(|v| v["name"] == name) else {
        return needs(a);
    };
    a.navigate(&format!("/transfers?savedView={}", s(&v, "id")));
    crate::custody::prime(a);
    // The page's `viewFilter`: the matcher's own filters, the surface's candidate type.
    let get = |k: &str| {
        v["filter"][k]
            .as_str()
            .filter(|x| !x.is_empty() && *x != "all")
            .map(str::to_owned)
    };
    let mut f = super::Filter {
        confidence: get("confidence"),
        method: get("method"),
        asset_pair: get("asset_pair"),
        route_pair: get("route_pair"),
        candidate_type: get("candidate_type"),
    };
    if f.candidate_type.is_none() {
        f.candidate_type = Some(
            if v["surface"] == "swap_candidates" {
                "swap"
            } else {
                "transfer"
            }
            .into(),
        );
    }
    *a.custody.sugg.want.borrow_mut() = Some(f);
    prime_card(a);
}

pub const SCENES: &[crate::app::Scene] = &[
    ("custody-sugg", needs),
    ("custody-sugg-light", |a| {
        a.prefs.theme = ThemeMode::Light;
        needs(a);
    }),
    ("custody-sugg-de", |a| {
        a.prefs.lang = Lang::De;
        crate::i18n::set_lang(Lang::De);
        needs(a);
    }),
    ("custody-sugg-expanded", |a| {
        needs(a);
        a.custody.sugg.expanded = true;
    }),
    ("custody-sugg-selected", |a| {
        needs(a);
        let keys: Vec<String> = a
            .custody
            .sugg
            .candidates()
            .iter()
            .take(2)
            .map(candidate_key)
            .collect();
        a.custody.sugg.selected.extend(keys);
    }),
    ("custody-sugg-menu", |a| {
        needs(a);
        if let Some(k) = first_key(a) {
            a.custody.sugg.popup = Some(Popup::Row(k));
        }
    }),
    ("custody-sugg-about", |a| {
        needs(a);
        a.custody.sugg.popup = Some(Popup::Info);
    }),
    // The bulk confirmation with the core's plan (cases + plan: reads, nothing applied).
    ("custody-sugg-bulk", |a| {
        needs(a);
        super::prepare_bulk(a);
        crate::custody::settle(a);
    }),
    // The undo offer after setting one aside (shown as the reply leaves it; nothing is sent).
    ("custody-sugg-undo", |a| {
        needs(a);
        fake_undo(a, 1);
    }),
    // Every suggestion decided, the Undo still on offer: the card stays with only the offer.
    ("custody-sugg-empty-undo", |a| {
        needs(a);
        let n = a.custody.sugg.candidates().len();
        fake_undo(a, n);
    }),
    // A saved view's filter: the chip that clears it.
    ("custody-sugg-view", |a| open_view(a, "Likely transfers")),
    // A saved view nothing matches.
    ("custody-sugg-view-empty", |a| open_view(a, "Exact swaps")),
    ("custody-sugg-narrow", |a| {
        needs(a);
        a.prefs.nav_collapsed = false;
    }),
];
