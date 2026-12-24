//! On-chain wallet overview. All reads are shared with the other wallet tabs.
use super::{Conn, Tab, roster, txs};
#[cfg(feature = "pro")]
use super::{actions, draft};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button_trailing},
        ic,
    },
    wallets::conn,
};
use rune::{El, col, row, text};

pub(super) fn active(c: &Conn) -> bool {
    !c.is_backend()
        && !c.is_node()
        && matches!(
            c.kind.as_str(),
            "descriptor" | "xpub" | "address" | "silent-payment" | "samourai"
        )
}

#[cfg(feature = "pro")]
pub(super) fn eligible(app: &App, c: &Conn) -> bool {
    app.prefs.experimental_pro
        && app.wallets.detail.watch_script.is_none()
        && active(c)
        && roster::available(app, c)
        && !actions::is_deprecated(app, c)
}

#[cfg(feature = "pro")]
pub(super) fn payment_inventory<'a>(a: &'a App, c: &Conn) -> Option<&'a serde_json::Value> {
    let d = &a.wallets.detail;
    if !eligible(a, c) || super::sync_running(a) || d.queue.busy() {
        return None;
    }
    d.utxos.ready().filter(|v| draft::available(v))
}

pub(super) fn kind(kind: &str) -> String {
    match kind {
        "address" => t("connections:explorer.address"),
        "descriptor" | "xpub" => t("connections:detail.connectionDetails.descriptorMaterial"),
        _ => conn::kind_label(kind).to_owned(),
    }
}

/// The open view, for the title bar when it does not show the wallet's name.
pub(in crate::wallets) fn navigation_title(a: &App, c: &Conn) -> Option<String> {
    #[cfg(feature = "pro")]
    if draft::receive_active(a) {
        return Some(t("connections:draft.receiveButton"));
    } else if draft::editing(a) {
        return Some(t("connections:draft.action"));
    }
    if roster::inline(a) {
        return Some(t("connections:pro.keys"));
    }
    let tab = a.wallets.detail.tab.for_connection(c);
    Some(t(&format!("connections:detail.tabs.{}", tab.key())))
}

/// Receive and Send beside the tabs, while the wallet's coins and queue allow them. They stay
/// in place on their own pages.
#[cfg(feature = "pro")]
pub(super) fn payment_actions(a: &App, tk: &Tk, c: &Conn) -> Option<El> {
    let d = &a.wallets.detail;
    let inventory = payment_inventory(a, c);
    let receiving = draft::receive_active(a);
    let composing = draft::editing(a);
    let action = |key: &str, icon, label: &str, selected: bool, open: fn(&mut App)| {
        let button = crate::ui::button::button(
            tk,
            key.to_owned(),
            Variant::Outline,
            Size::Sm,
            Some(icon),
            &t(label),
            true,
        );
        if selected {
            return button
                .fill(tk.fg.alpha(if tk.dark { 0.18 } else { 0.11 }))
                .current(rune::Current::Page);
        }
        button.on_press(move |a: &mut App, tx: &mut rune::Tx| {
            // Moving between Receive and an unsigned payment replaces the page.
            if super::navigable(a) {
                draft::close(a);
            }
            open(a);
            super::restore_position(a, tx);
        })
    };
    let receive = (receiving || inventory.is_some()).then(|| {
        action(
            "wd-tab-receive",
            &I::ARROW_DOWN_LEFT,
            "connections:draft.receiveButton",
            receiving,
            draft::start_receive,
        )
    });
    // Picked coins have their own Send in the Coins table.
    let sendable = inventory.is_some_and(|inv| d.selected.is_empty() && d.queue.can_send(inv));
    let send = (composing || sendable).then(|| {
        action(
            "wd-tab-send",
            &I::ARROW_UP_RIGHT,
            "connections:draft.action",
            composing,
            draft::start_payment,
        )
    });
    (receive.is_some() || send.is_some()).then(|| {
        row()
            .key("wd-payment-actions")
            .center_y()
            .gap(tk.r(0.35))
            .children(receive)
            .children(send)
    })
}

/// The signing rule with a due signer check, in Pro only. Details lists the keys.
#[cfg(feature = "pro")]
fn keys(app: &App, tk: &Tk, c: &Conn) -> Option<El> {
    if !app.prefs.experimental_pro || !roster::available(app, c) {
        return None;
    }
    let rule = roster::rule(app, c)?;
    let label = if roster::health::due(app) {
        format!("{rule} · {}", t("connections:safety.due"))
    } else {
        rule
    };
    Some(
        row()
            .key("wd-overview-keys")
            .w_full()
            .gap(tk.r(0.6))
            .center_y()
            .role("button")
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .label(format!("{} · {label}", t("connections:pro.keys")))
            .pt(tk.r(0.68))
            .border_sides([1., 0., 0., 0.], tk.border)
            .border_layout()
            .hover(tk.accent)
            .on_press(|a: &mut App, tx: &mut rune::Tx| {
                roster::manage(a);
                tx.scroll_to_instant("app-main", 0., 0.);
            })
            .child(ic(&I::SHIELD, tk.r(1.1), tk.muted_fg))
            .child(text(label).font(tk.tsm(550.)).color(tk.fg).wrap().shrink())
            .child(rune::el().grow(1.))
            .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg)),
    )
}

pub(super) fn legacy_hint(app: &App, tk: &Tk, c: &Conn) -> Option<El> {
    if crate::wallets::list::has_legacy_holdings(app, &c.id) {
        return Some(
            row()
                .key("wd-tax-free")
                .center_y()
                .gap(tk.r(0.45))
                .child(ic(&I::INFO, tk.r(0.9), tk.muted_fg))
                .child(
                    text(t("connections:metrics.legacyHoldings"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink(),
                ),
        );
    }
    None
}

pub(super) fn summary(app: &App, tk: &Tk, c: &Conn, width: f32) -> El {
    let pad = tk.card_pad();
    let mut card = super::ui::card(tk)
        .key("wd-wallet-balance")
        .padding(pad)
        .gap(tk.r(0.9))
        .child(super::hero::balance(app, tk, c, super::hero::BalanceLayout::Summary).0);
    if !app.prefs.hide_sensitive()
        && (super::history::has_history(app) || app.wallets.detail.history.failed())
    {
        card = card.child(super::history::view(
            app,
            tk,
            c,
            width - 2. - pad * 2. + tk.r(0.5),
        ));
    }
    #[cfg(feature = "pro")]
    let card = card.children(keys(app, tk, c));
    card
}

pub(super) fn activity(app: &App, tk: &Tk, c: &Conn, width: f32, pending: Option<String>) -> El {
    let mut header = row()
        .key("wd-activity-header")
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .justify_between()
        .child(
            text(t("connections:detail.recentTransactions.title"))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .role("heading"),
        );
    if !app.prefs.hide_sensitive()
        && let Some(span) = super::hero::activity_span(app)
    {
        header = header.child(text(span).font(tk.txs(400.)).color(tk.muted_fg));
    }
    if let Some(label) = pending {
        header = header.child(super::ui::badge_secondary(tk, &label).key("wd-status-pending"));
    }
    let d = &app.wallets.detail;
    if txs::more_drafts(app, c)
        || d.tx_cursor.is_some()
        || d.txs.ready().is_some_and(|rows| rows.len() > txs::PREVIEW)
        || c.transaction_count.is_some_and(|n| n > txs::PREVIEW as f64)
    {
        header = header.child(
            button_trailing(
                tk,
                "wd-all-txs",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("connections:detail.recentTransactions.more"),
                &I::ARROW_RIGHT,
                true,
            )
            .on_press(|a: &mut App, tx: &mut rune::Tx| {
                super::select_tab(a, Tab::Transactions);
                super::restore_position(a, tx);
            }),
        );
    }
    col()
        .key("wd-activity")
        .w_full()
        .gap(tk.r(0.45))
        .child(header)
        .child(txs::panel(app, tk, c, width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{Privacy, Route, tests::quiet_app},
        wallets::detail::{Read, history},
    };
    use serde_json::json;

    #[test]
    fn only_on_chain_wallets_open_on_overview() {
        for (kind, chain, expected) in [
            ("descriptor", "bitcoin", Tab::Overview),
            ("descriptor", "liquid", Tab::Overview),
            ("address", "bitcoin", Tab::Overview),
            ("xpub", "bitcoin", Tab::Overview),
            ("kraken", "bitcoin", Tab::Transactions),
            ("lnd", "bitcoin", Tab::Transactions),
            ("backend", "bitcoin", Tab::Transactions),
            ("file", "bitcoin", Tab::Transactions),
        ] {
            let c = Conn {
                kind: kind.into(),
                chain: Some(chain.into()),
                ..Default::default()
            };
            assert_eq!(Tab::default().for_connection(&c), expected, "{kind}");
        }
    }

    fn wallet() -> App {
        let mut a = quiet_app();
        a.sent.clear();
        a.route = Route("/connections/w".into());
        a.locked = false;
        a.prefs.privacy = Privacy::Normal;
        a.prefs.lang = crate::i18n::Lang::De;
        a.prefs.scale = 1.1;
        let d = &mut a.wallets.detail;
        d.wallet = "w".into();
        d.generation = a.book_generation;
        d.tx_visible = txs::PAGE;
        d.txs = Read::Ready(
            (0..6)
                .map(|i| {
                    if i == 1 {
                        return json!({
                            "id":"row1","type":"Swap","asset":"ETH","amountSat":-12345678.901,
                            "note":"Private description","tag":"Private tag","date":"2026-12-13 12:00",
                            "pair":{"crossAsset":true,"outAsset":"ETH","outAmountSat":12345678.901,
                                    "inAsset":"BTC","inAmountSat":2000000}
                        });
                    }
                    json!({
                        "id":format!("row{i}"), "asset":"BTC", "amountSat":12345678, "note":"Private description",
                        "tag":"Private tag", "date":"2026-12-13 12:00", "queueStatus":"pending"
                    })
                })
                .collect(),
        );
        d.history = history::History::scene(json!({"rows":[
            {"asset":"BTC", "quantity":0.12345678, "period_start":"2020-03-01"},
            {"asset":"BTC", "quantity":0.25, "period_start":"2026-12-01"}
        ]}));
        a
    }

    fn view(a: &App, cx: &mut rune::Cx<App>) -> El {
        crate::i18n::set_lang(a.prefs.lang);
        let c = Conn {
            id: "w".into(),
            label: "Treasury".into(),
            kind: "descriptor".into(),
            chain: Some("bitcoin".into()),
            balance: 0.12345678,
            ..Default::default()
        };
        let mut layer = vec![];
        let page = super::super::view(a, cx, &a.tk(), &mut layer, &c);
        rune_kit::root(page, layer)
    }

    #[test]
    fn docked_width_keeps_ranges_and_recent_rows_accessible_and_private() {
        let size = (410., 1500.);
        let mut rt = rune::App::new(rune::AppSpec::new("overview", size, wallet, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        for key in [
            "wd-tab-overview",
            "wd-tab-transactions",
            "wd-tab-coins",
            "wd-tab-details",
            "wd-range-24h",
            "wd-range-7d",
            "wd-range-30d",
            "wd-range-1y",
            "wd-range-3y",
            "wd-range-all",
            "wd-tx-row3",
            "wd-all-txs",
        ] {
            let e = els
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(e.focusable && e.accessible_name.is_some(), "{key}");
            assert!(
                e.rect[0] >= 0. && e.rect[0] + e.rect[2] <= size.0 + 1.,
                "{key} {:?}",
                e.rect
            );
        }
        let has = |rt: &rune::Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key))
        };
        let check_swap = |rt: &rune::Runtime<App>| {
            let amount = "− 0,12345678901 ETH";
            let els = rt.elements();
            let text = els
                .iter()
                .find(|e| !e.exiting && e.text.as_deref() == Some(amount))
                .unwrap();
            assert!(text.rect[0] >= 0. && text.rect[0] + text.rect[2] <= size.0 + 1.);
            let row = els
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("wd-tx-row1"))
                .unwrap();
            let name = row.accessible_name.as_deref().unwrap();
            assert!(name.contains(amount) && !name.contains('₿'), "{name}");
        };
        assert!(has(&rt, "wd-history-plot") && !has(&rt, "wd-tx-row4"));
        check_swap(&rt);
        rt.click("wd-all-txs");
        rt.settle_all();
        rt.frame(1. / 60.);
        assert_eq!(rt.state.wallets.detail.tab, Tab::Transactions);
        assert!(
            has(&rt, "wd-tx-row5"),
            "missing table row, keys {:?}",
            rt.elements()
                .into_iter()
                .filter_map(|e| e.key)
                .collect::<Vec<_>>()
        );
        assert!(!has(&rt, "wd-history-plot"));
        check_swap(&rt);
        for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
            rt.click("wd-tab-overview");
            rt.update(|a, _| {
                a.prefs.privacy = privacy;
                a.wallets.detail.hist_hover = Some(0);
            });
            rt.settle_all();
            rt.frame(1. / 60.);
            assert!(has(&rt, "wd-activity") && !has(&rt, "wd-balance-history"));
            for tab in [Tab::Overview, Tab::Transactions] {
                if tab == Tab::Transactions {
                    rt.click("wd-all-txs");
                    rt.settle_all();
                    rt.frame(1. / 60.);
                }
                assert_eq!(rt.state.wallets.detail.tab, tab);
                assert!(has(&rt, "wd-tx-row1"));
                for e in rt.elements() {
                    for s in [&e.text, &e.label, &e.help, &e.accessible_name]
                        .into_iter()
                        .flatten()
                    {
                        assert!(
                            !s.contains("Private") && !s.contains("12345678") && !s.contains("ETH"),
                            "{:?} leaked {s}",
                            e.key
                        );
                    }
                }
            }
        }
        assert!(rt.state.sent.is_empty());
    }

    #[test]
    fn legacy_inventory_hint_is_current_wallet_specific_and_private() {
        use crate::app::Reply;
        let mut a = quiet_app();
        for (status, privacy, expected) in [
            ("current", Privacy::Normal, true),
            ("current", Privacy::HideAll, false),
            ("needs_journals", Privacy::Normal, false),
            ("quarantines", Privacy::Normal, false),
        ] {
            a.prefs.privacy = privacy;
            let kind = "ui.overview.snapshot";
            a.reads.insert(kind.into(),Reply{kind:kind.into(),error:None,error_detail:serde_json::Value::Null,elapsed:Default::default(),data:serde_json::json!({"taxFreeBalance":{"status":status,"taxFreeQuantitySats":10000,"wallets":[{"walletId":"a","hasTaxFreeBalance":true}]}})});
            assert_eq!(crate::wallets::list::has_legacy_holdings(&a, "a"), expected);
            assert!(!crate::wallets::list::has_legacy_holdings(&a, "b"));
        }
    }

    #[test]
    fn overview_exposes_counts_only_and_has_one_empty_state() {
        fn make() -> App {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.prefs.experimental_pro = cfg!(feature = "pro");
            a.locked = false;
            a.prefs.privacy = Privacy::Normal;
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".into();
            d.tab = Tab::Overview;
            d.policy = roster::Policy::Ready {
                required: 2,
                total: 3,
            };
            d.txs = Read::Ready(vec![]);
            #[cfg(feature = "pro")]
            d.queue.set_saved(&json!({"revision":"r","amount_sat":1500,"recipient":"demo",
                "names":{"aabbccdd":"Confidential Treasury"},"required":2,"signed_by":["aabbccdd"]}));
            a
        }
        fn page(a: &App, _cx: &mut rune::Cx<App>) -> El {
            crate::i18n::set_lang(a.prefs.lang);
            let tk = a.tk();
            let c = Conn {
                id: "w".into(),
                kind: "descriptor".into(),
                chain: Some("bitcoin".into()),
                ..Default::default()
            };
            let layout = col().w(790.);

            rune_kit::root(
                layout
                    .child(summary(a, &tk, &c, 790.))
                    .child(activity(a, &tk, &c, 790., None)),
                vec![],
            )
        }
        let mut rt = rune::App::new(rune::AppSpec::new("overview", (800., 680.), make, page))
            .headless_runtime((800., 680.), rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        let has = |key: &str| els.iter().any(|e| e.key.as_deref() == Some(key));
        assert_eq!(has("wd-activity-first"), !cfg!(feature = "pro"));
        assert_eq!(has("wd-overview-keys"), cfg!(feature = "pro"));
        assert!(!has("wd-empty-refresh") && !has("wd-empty-import") && !has("wd-all-txs"));
        #[cfg(feature = "pro")]
        assert!(has("wd-proposal-0") && !has("wd-resume"));
        for e in els {
            for s in [&e.text, &e.label, &e.help, &e.key].into_iter().flatten() {
                assert!(!s.contains("Confidential Treasury") && !s.contains("aabbccdd"));
            }
        }
    }
}
