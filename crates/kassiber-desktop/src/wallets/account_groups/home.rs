//! Parent wallet and activity across accounts. Only the allocations use
//! floating-point layout weights. Displayed Bitcoin units stay exact.
use super::*;

fn coins(n: u64) -> String {
    crate::i18n::tc("connections:accountGroups.utxos", n as usize, &[])
}
pub(super) fn tone(tk: &Tk, i: usize) -> rune::Color {
    [
        tk.chart_btc,
        tk.sky.text,
        tk.good.text,
        tk.chart_basis,
        tk.chart_price,
    ][i % 5]
}
fn line(tk: &Tk, id: String, label: String) -> El {
    row()
        .key(id)
        .w_full()
        .role("button")
        .label(label)
        .focusable(true)
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .center_y()
        .gap(tk.r(0.75))
        .px(tk.r(1.))
        .py(tk.r(0.86))
}
fn mark(tk: &Tk, icon: &'static rune::Icon, ink: rune::Color, d: f32) -> El {
    row()
        .size(tk.r(d), tk.r(d))
        .radius(tk.r(d * 0.32))
        .fill(ink.alpha(if tk.dark { 0.14 } else { 0.1 }))
        .center()
        .child(ic(icon, tk.r(d * 0.51), ink))
}
fn money(tk: &Tk, label: String, color: rune::Color) -> El {
    text(label)
        .font(tk.tsm(550.).features("'tnum' 1"))
        .color(color)
        .single_line()
}

fn banner(tk: &Tk, message: &str) -> El {
    row()
        .w_full()
        .gap(tk.r(0.55))
        .center_y()
        .child(ic(&I::CIRCLE_ALERT, tk.r(1.), tk.warn.text))
        .child(
            text(key(message))
                .font(tk.tsm(400.))
                .color(tk.warn.text)
                .wrap()
                .w(0.)
                .grow(1.),
        )
}

fn holdings(a: &App, tk: &Tk, g: &Group) -> El {
    let mut body = col()
        .w_full()
        .gap(tk.r(0.72))
        .padding(tk.card_pad())
        .child(text(key("total")).font(tk.tsm(450.)).color(tk.muted_fg));
    let mut amounts = row().center_y().flex_wrap().gap(tk.r(0.8)).child(
        text(amount(g.balance_msat))
            .font(
                rune::TextStyle::new(tk.r(1.94), 600.)
                    .features("'tnum' 1")
                    .tracking(-tk.r(0.045)),
            )
            .color(tk.fg),
    );
    if !a.prefs.hide_sensitive()
        && let Some(n) = g.balance_msat
    {
        let (cur, rate) = super::super::detail::fiat(a);
        if rate > 0. && !super::super::detail::rate_missing(a) {
            amounts = amounts.child(
                text(crate::format::fiat((n as f64 / 1e11) * rate, &cur))
                    .font(tk.tbase(450.).features("'tnum' 1"))
                    .color(tk.muted_fg),
            );
        }
    }
    body = body.child(amounts);
    if !a.prefs.hide_sensitive() {
        if let Some(total) = g.balance_msat.filter(|n| *n > 0) {
            let mut strip = row()
                .w_full()
                .h(tk.r(0.58))
                .radius(tk.r(0.3))
                .clip_rounded(tk.r(0.3));
            for (i, c) in g.accounts.iter().enumerate() {
                if let Some(n) = c.balance_msat.filter(|n| *n > 0) {
                    strip = strip.child(
                        rune::el()
                            .w(0.)
                            .grow(n as f32 / total as f32 * 100.)
                            .h(tk.r(0.58))
                            .fill(tone(tk, i)),
                    );
                }
            }
            body = body.child(strip);
        }
        let note = if g.overlap {
            Some("overlap")
        } else if g.accounts.iter().any(|c| !c.available) {
            Some("changedAccount")
        } else if g.balance_msat.is_none() {
            Some("missing")
        } else if g.stale {
            Some("stale")
        } else {
            None
        };
        if let Some(n) = note {
            body = body.child(banner(tk, n));
        }
    }
    body
}

fn accounts(a: &App, tk: &Tk, g: &Group, wide: bool) -> El {
    let mut card = ui::card(tk).child(holdings(a, tk, g));
    let mut cap = ui::strip(tk)
        .border_sides([1., 0., 1., 0.], tk.border)
        .center_y()
        .child(ui::card_title(tk, &key("accounts")));
    if !a.prefs.hide_sensitive()
        && let Some(total) = g.utxos
    {
        cap = cap.child(text(coins(total)).font(tk.txs(450.)).color(tk.muted_fg));
    }
    cap = cap.child(rune::el().grow(1.));
    {
        let id = g.group.clone();
        cap = cap.child(
            button(
                tk,
                "accounts-manage",
                Variant::Ghost,
                Size::Xs,
                Some(&I::SETTINGS_2),
                &key("manageShort"),
                a.wallets.group_write.is_none(),
            )
            .help(key("manage"))
            .on_press(move |a: &mut App| manage(a, Some(id.clone()))),
        );
    }
    card = card.child(cap);
    let mut list = col().w_full().key("accounts-children");
    if g.accounts.len() > 7 {
        list = list.h(tk.r(26.)).scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    }
    for (i, c) in g.accounts.iter().enumerate() {
        let id = c.wallet.clone();
        let details = details(a, &id);
        let mut info = if c.available {
            details.and_then(Details::policy).unwrap_or_else(|| {
                conn::find(a, &id)
                    .map(|w| w.type_label())
                    .unwrap_or_default()
            })
        } else {
            key("unavailable")
        };
        if !wide
            && let Some(n) = c.utxos
            && !a.prefs.hide_sensitive()
        {
            info.push_str(&format!("   ·   {}", coins(n)));
        }
        let name = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.36))
            .child(
                revealed(c.name.clone(), Cut::Middle)
                    .font(tk.tsm(600.))
                    .color(tk.fg)
                    .shrink(),
            )
            .children(
                details
                    .and_then(|d| d.index)
                    .map(|n| text(format!("#{n}")).font(tk.txs(450.)).color(tk.muted_fg)),
            );
        let mut entry = line(
            tk,
            format!("accounts-child-{id}"),
            format!("{} · {info} · {}", c.name, amount(c.balance_msat)),
        )
        .child(
            rune::el()
                .size(tk.r(0.55), tk.r(0.55))
                .radius(tk.r(0.28))
                .fill(tone(tk, i)),
        )
        .child(
            col().w(0.).grow(1.).gap(tk.r(0.12)).child(name).child(
                revealed(info, Cut::End)
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            ),
        );
        let mut right =
            col()
                .items_end()
                .gap(tk.r(0.12))
                .child(money(tk, amount(c.balance_msat), tk.fg));
        if !a.prefs.hide_sensitive() {
            if c.stale {
                entry = entry.child(ic(&I::CIRCLE_ALERT, tk.r(0.9), tk.warn.text));
            }
            #[cfg(feature = "pro")]
            if a.prefs.experimental_pro && details.is_some_and(|d| d.pending) {
                right = right.child(
                    text(t("connections:workspace.savedProposal"))
                        .font(tk.txs(500.))
                        .color(tk.warn.text),
                );
            }
            if wide && let Some(n) = c.utxos {
                let mut summary = coins(n);
                if let (Some(b), Some(total)) = (c.balance_msat, g.balance_msat.filter(|n| *n > 0))
                {
                    let share = (i128::from(b) * 1000 + i128::from(total) / 2) / i128::from(total);
                    let sep = match crate::i18n::lang() {
                        crate::i18n::Lang::En | crate::i18n::Lang::DeCh => ".",
                        _ => ",",
                    };
                    summary = format!("{summary}  ·  {}{sep}{} %", share / 10, share % 10);
                }
                right = right.child(text(summary).font(tk.txs(400.)).color(tk.muted_fg));
            }
        }
        if let Some(help) = details.and_then(Details::help) {
            entry = entry.help(help);
        }
        list = list.child(
            entry
                .child(right)
                .child(ic(&I::CHEVRON_RIGHT, tk.r(0.9), tk.muted_fg))
                .on_press(move |a: &mut App| open_member(a, &id)),
        );
    }
    card.child(list)
}

fn signed_amount(a: &App, delta: Option<i64>) -> String {
    if a.prefs.hide_sensitive() {
        return "••••••".into();
    }
    match delta {
        Some(n) if n > 0 => format!("+{}", amount(Some(n))),
        Some(n) if n < 0 => format!("−{}", amount(n.checked_abs())),
        _ => amount(delta),
    }
}
fn account_name(g: &Group, leg: &Value) -> String {
    g.accounts
        .iter()
        .find(|c| leg["wallet"] == c.wallet)
        .map(|c| c.name.clone())
        .unwrap_or_default()
}
fn leg_title(g: &Group, leg: &Value) -> String {
    let name = account_name(g, leg);
    match leg["count"].as_u64().filter(|n| *n > 1) {
        Some(n) => tr(
            "connections:accountGroups.repeated",
            &[("name", &name), ("n", &n.to_string())],
        ),
        None => name,
    }
}

fn leg_link(a: &App, tk: &Tk, g: &Group, leg: &Value, mut entry: El) -> El {
    if let Some(id) = leg["id"]
        .as_str()
        .filter(|id| !id.is_empty() && leg["count"] == 1)
        .map(str::to_owned)
    {
        if a.detail.open.as_ref().and_then(|o| o.id()) == Some(&id) {
            entry = entry.fill(tk.muted.alpha(0.6));
        }
        let version = g.version.clone();
        entry.on_press(move |a: &mut App| {
            if current(a).is_some_and(|g| g.version == version) {
                crate::txdetail::open(a, &id, "details")
            }
        })
    } else {
        entry.disabled(true)
    }
}

// Keep repeats inside the versioned activity response. The transaction
// search accepts both labels and IDs, so it cannot identify this exact set.
fn repeated(a: &App, tk: &Tk, g: &Group, leg: &Value) -> El {
    let title = format!(
        "{} · {}",
        leg_title(g, leg),
        leg["wallet"].as_str().unwrap_or_default()
    );
    let mut list = col()
        .w_full()
        .px(tk.r(1.))
        .py(tk.r(0.5))
        .child(revealed(title, Cut::Middle).font(tk.tsm(550.)).color(tk.fg));
    let mut ids = BTreeSet::new();
    let Some(records) = leg["records"].as_array().filter(|rows| {
        (2..=25).contains(&rows.len())
            && leg["count"] == rows.len()
            && leg["id"].is_null()
            && rows.iter().all(|r| {
                r["id"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty() && ids.insert(id))
            })
    }) else {
        return list.child(ui::helper(tk, &key("matchesUnavailable")));
    };
    for record in records {
        let date = crate::format::short_date(record["time"].as_str());
        let id = record["id"].as_str().unwrap_or_default();
        list = list.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .py(tk.r(0.4))
                .child(
                    revealed(format!("{date} · {id}"), Cut::Middle)
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .w(0.)
                        .grow(1.),
                )
                .child(money(
                    tk,
                    signed_amount(a, record["delta_msat"].as_i64()),
                    tk.fg,
                )),
        );
    }
    list
}

fn transaction(a: &App, tk: &Tk, g: &Group, p: &Page, i: usize, tx: &Value) -> El {
    let Some(legs) = tx["observations"].as_array().filter(|v| !v.is_empty()) else {
        return rune::el();
    };
    let several = legs.len() > 1;
    let expandable = several || legs[0]["count"].as_u64().is_some_and(|n| n > 1);
    let expanded = p.expanded == Some(i);
    let delta = tx["delta_msat"].as_i64();
    let incoming = delta.is_some_and(|n| n > 0);
    let (icon, ink) = if several {
        (&I::ARROW_LEFT_RIGHT, tk.sky.text)
    } else if incoming {
        (&I::ARROW_DOWN_LEFT, tk.good.text)
    } else if delta.is_some() {
        (&I::ARROW_UP_RIGHT, tk.fg)
    } else {
        (&I::CIRCLE_DASHED, tk.muted_fg)
    };
    let title = match legs.as_slice() {
        [one] => leg_title(g, one),
        [one, two] => format!("{} · {}", account_name(g, one), account_name(g, two)),
        _ => count(legs.len()),
    };
    let date = crate::format::short_date(tx["time"].as_str());
    let sub = if let Some(txid) = tx["txid"]
        .as_str()
        .filter(|v| v.len() == 64 && v.is_ascii())
    {
        format!("{date}   ·   {}…{}", &txid[..6], &txid[58..])
    } else {
        date
    };
    let label = signed_amount(a, delta);
    let mut entry = line(
        tk,
        format!("accounts-tx-{i}"),
        format!("{title} · {sub} · {label}"),
    )
    .child(mark(tk, icon, ink, 2.12))
    .child(
        col()
            .w(0.)
            .grow(1.)
            .gap(tk.r(0.12))
            .child(revealed(title, Cut::Middle).font(tk.tsm(550.)).color(tk.fg))
            .child(
                revealed(sub, Cut::End)
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            ),
    )
    .child(money(
        tk,
        label,
        if incoming { tk.good.text } else { tk.fg },
    ))
    .child(ic(
        if expanded {
            &I::CHEVRON_UP
        } else if expandable {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        },
        tk.r(0.9),
        tk.muted_fg,
    ));
    if !expandable {
        return leg_link(a, tk, g, &legs[0], entry);
    }
    entry = entry.expanded(expanded).on_press(move |a: &mut App| {
        if let Some(p) = &mut a.wallets.account_groups.page {
            p.expanded = (!expanded).then_some(i);
        }
    });
    let mut section = col().w_full().child(entry);
    if expanded {
        section = section.fill(tk.muted.alpha(0.4));
        if delta.is_none() {
            section = section.child(ui::helper(tk, &key("ambiguous")).px(tk.r(1.)));
        }
        for (n, leg) in legs.iter().enumerate() {
            if leg["count"].as_u64().is_some_and(|n| n > 1) {
                section = section.child(repeated(a, tk, g, leg));
                continue;
            }
            let title = leg_title(g, leg);
            let delta = leg["delta_msat"].as_i64();
            let (icon, ink) = match delta {
                Some(v) if v < 0 => (&I::ARROW_UP_RIGHT, tk.fg),
                Some(v) if v > 0 => (&I::ARROW_DOWN_LEFT, tk.good.text),
                _ => (&I::CIRCLE_DASHED, tk.muted_fg),
            };
            let line = line(
                tk,
                format!("accounts-leg-{n}"),
                format!("{title} · {}", signed_amount(a, delta)),
            )
            .pl(tk.r(2.2))
            .child(ic(icon, tk.r(1.), ink))
            .child(
                revealed(title, Cut::End)
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .w(0.)
                    .grow(1.),
            )
            .child(money(tk, signed_amount(a, delta), ink))
            .child(ic(&I::CHEVRON_RIGHT, tk.r(0.9), tk.muted_fg));
            section = section.child(leg_link(a, tk, g, leg, line));
        }
    }
    section
}

fn activity(a: &App, tk: &Tk, g: &Group) -> El {
    let mut top = ui::strip(tk).h(tk.r(3.)).child(ui::card_title(
        tk,
        &t("connections:detail.tabs.transactions"),
    ));
    let card = ui::card(tk);
    if g.accounts.iter().any(|c| !c.available) {
        return card
            .child(top)
            .child(banner(tk, "changedAccount").padding(tk.card_pad()));
    }
    let Some(p) = a
        .wallets
        .account_groups
        .page
        .as_ref()
        .filter(|p| p.group == g.group && (p.loading.is_none() || !p.data.is_null()))
    else {
        return card
            .child(top)
            .child(ui::skeleton(tk, None, tk.r(7.)).padding(tk.card_pad()));
    };
    if p.failed {
        return card
            .child(top)
            .child(banner(tk, "activityChanged").padding(tk.card_pad()))
            .child(
                button(
                    tk,
                    "accounts-retry",
                    Variant::Ghost,
                    Size::Sm,
                    Some(&I::REFRESH_CW),
                    &key("reload"),
                    true,
                )
                .on_press(|a: &mut App| a.wallets.account_groups = State::default()),
            );
    }
    let page = p.data["page"].as_u64().unwrap_or_default();
    let total = p.data["total"].as_u64().unwrap_or_default();
    top = top
        .child(ui::badge_secondary(tk, &total.to_string()))
        .child(rune::el().grow(1.));
    let mut body = col().w_full();
    if let Some(entries) = p.data["entries"].as_array() {
        if entries.is_empty() {
            body = body.child(ui::helper(tk, &key("noActivity")).padding(tk.card_pad()));
        }
        for (i, tx) in entries.iter().enumerate() {
            body = body.child(transaction(a, tk, g, p, i, tx));
        }
    }
    for (name, icon, target) in [
        ("previous", &I::CHEVRON_LEFT, page.checked_sub(1)),
        (
            "next",
            &I::CHEVRON_RIGHT,
            (p.data["more"] == true).then_some(page + 1),
        ),
    ] {
        let mut control = icon_button(
            tk,
            format!("accounts-{name}"),
            Variant::Ghost,
            tk.r(1.9),
            icon,
            tk.r(1.),
            key(name),
        );
        if let Some(target) = target.filter(|_| p.loading.is_none()) {
            control = control.on_press(move |a: &mut App, tx: &mut rune::Tx| {
                request_page(a, target);
                tx.scroll_to_instant("app-main", 0., 0.);
            });
        } else {
            control = control.disabled(true);
        }
        top = top.child(control);
    }
    card.child(top).child(body)
}

pub(super) fn view(a: &App, cx: &mut rune::Cx<App>, tk: &Tk) -> El {
    let width = cx
        .layout_size("accounts-page")
        .map(|[w, _]| w - 2. * tk.page_pad())
        .unwrap_or(1100.);
    let wide = width >= tk.r(60.);
    let mut page = col()
        .key("accounts-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background);
    let back = icon_button(
        tk,
        "accounts-back",
        Variant::Ghost,
        tk.r(2.),
        &I::ARROW_LEFT,
        tk.r(1.),
        t("connections:sidebar.all"),
    )
    .on_press(|a: &mut App| a.navigate("/connections"));
    let Some(g) = current(a) else {
        page = page.child(back);
        if a.prefs.hide_sensitive() {
            return page.child(ui::helper(tk, &key("hidden")));
        }
        if a.wallets.account_groups.generation.is_none()
            || a.wallets.account_groups.loading.is_some()
        {
            return page.child(ui::skeleton(tk, None, tk.r(8.)));
        }
        return page.child(banner(tk, "activityChanged")).child(
            button(
                tk,
                "accounts-list-retry",
                Variant::Outline,
                Size::Sm,
                None,
                &key("reload"),
                true,
            )
            .on_press(|a: &mut App| a.wallets.account_groups = State::default()),
        );
    };
    let title = row()
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .children((!crate::wallets::tree::allowed(a)).then_some(back))
        .child(mark(tk, &I::WALLET_CARDS, tk.chart_btc, 2.55))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .gap(tk.r(0.1))
                .child(
                    // The title bar names the group while the sidebar shows it.
                    revealed(
                        if crate::wallets::tree::allowed(a) {
                            t("connections:accounts.all")
                        } else {
                            g.label.clone()
                        },
                        Cut::Middle,
                    )
                    .font(tk.txl(600.))
                    .color(tk.fg)
                    .role("heading"),
                )
                .child(
                    text(format!(
                        "Bitcoin · {} · {}",
                        g.network,
                        count(g.accounts.len())
                    ))
                    .font(tk.txs(450.))
                    .color(tk.muted_fg),
                ),
        );
    page = page.child(title);
    let holdings = accounts(a, tk, g, wide);
    let txs = activity(a, tk, g);
    if wide {
        page.child(
            row()
                .w_full()
                .items_start()
                .gap(tk.section_gap())
                .child(txs.w(0.).grow(1.14))
                .child(holdings.w(0.).grow(0.86)),
        )
    } else {
        page.child(holdings).child(txs)
    }
}
