//! On-chain wallet overview. All reads are shared with the other wallet tabs.
use super::{Conn, Tab, txs};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::button::{Size, Variant, button_trailing},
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

pub(super) fn summary(app: &App, tk: &Tk, c: &Conn, width: f32) -> El {
    let pad = tk.card_pad();
    let mut card = super::ui::card(tk)
        .key("wd-wallet-balance")
        .padding(pad)
        .gap(tk.r(0.875))
        .child(
            super::hero::balance(
                app,
                tk,
                c,
                super::hero::BalanceLayout::Summary,
                width - 2. - pad * 2.,
            )
            .0,
        );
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
    card
}

pub(super) fn activity(app: &App, tk: &Tk, c: &Conn, width: f32, pending: Option<String>) -> El {
    let mut header = row()
        .key("wd-activity-header")
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .flex_wrap()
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
    if d.tx_cursor.is_some()
        || d.txs.ready().is_some_and(|rows| rows.len() > txs::PREVIEW)
        || c.transaction_count.is_some_and(|n| n > txs::PREVIEW as f64)
    {
        header = header.child(rune::el().grow(1.0)).child(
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
            .on_press(|a: &mut App| super::select_tab(a, Tab::Transactions)),
        );
    }
    col()
        .key("wd-activity")
        .w_full()
        .gap(tk.r(0.5))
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
}
