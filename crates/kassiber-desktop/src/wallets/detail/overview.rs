//! Local navigation and overview shared by both desktop editions.
use super::{Conn, Tab, history, signers, ui};
#[cfg(feature = "pro")]
use super::{actions, draft};
use crate::{
    app::App,
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button, button_trailing},
        ic,
        oneline::{Cut, revealed},
    },
    wallets::{accounts, conn, signer_view},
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
        && active(c)
        && signers::available(app, c)
        && !actions::is_deprecated(app, c)
}

pub(super) fn select(a: &mut App, tab: Tab) {
    super::addresses::clear(a);
    let d = &mut a.wallets.detail;
    d.signers = None;
    d.switching = None;
    if tab != Tab::Coins {
        d.selected.clear();
    }
    #[cfg(feature = "pro")]
    if d.tab != tab {
        d.queue.collapse();
    }
    d.tab = tab;
}

fn go(next: impl Fn(&mut App)) -> impl Fn(&mut App, &mut rune::Tx) {
    move |a, tx| {
        #[cfg(feature = "pro")]
        if super::composing(a) {
            draft::close(a);
        }
        next(a);
        tx.scroll_to_instant("app-main", 0., 0.);
    }
}

pub(super) fn kind(kind: &str) -> String {
    match kind {
        "address" => t("connections:explorer.address"),
        "descriptor" | "xpub" => t("connections:detail.connectionDetails.descriptorMaterial"),
        _ => conn::kind_label(kind).to_owned(),
    }
}

pub(crate) fn sidebar(a: &App, tk: &Tk, folded: bool, pad: f32) -> Option<El> {
    let c = super::current(a).filter(active)?;
    Some(menu(a, tk, &c, folded, pad, false))
}

pub(in crate::wallets) fn tree_menu(a: &App, tk: &Tk, c: &Conn) -> El {
    menu(a, tk, c, false, 0., true)
}

fn menu(a: &App, tk: &Tk, c: &Conn, folded: bool, pad: f32, nested: bool) -> El {
    let workspace = active(c);
    let d = &a.wallets.detail;
    let managing = signers::inline(a);
    let available = workspace && signers::available(a, c);
    let item = |id: &str, icon, label: &str, on| {
        if nested {
            return crate::wallets::tree::link(tk, format!("wd-tab-{id}"), icon, t(label), on);
        }
        crate::shell::sidebar::nav_button(
            tk,
            format!("wd-tab-{id}"),
            icon,
            &t(label),
            on,
            folded,
            false,
        )
    };
    let section = |label: String| {
        if folded {
            rune::el().h(tk.r(0.5))
        } else {
            revealed(label, Cut::Middle)
                .font(tk.txs(500.))
                .color(tk.sidebar_muted_fg)
                .px(tk.r(0.5))
                .mt(tk.r(1.1))
                .mb(tk.r(0.25))
                .w_full()
        }
    };
    let mut menu = col().w_full().px(pad).py(tk.r(0.375)).gap(tk.r(0.25));
    if folded {
        menu = menu.items_center();
    }
    if nested {
        menu = menu.py(0.).gap(tk.r(0.06));
    }
    let tab = |tab: Tab, icon, label: &str| {
        item(
            tab.key(),
            icon,
            label,
            !super::composing(a)
                && !managing
                && (d.tab == tab
                    || (!workspace && d.tab == Tab::Overview && tab == Tab::Transactions)),
        )
        .on_press(go(move |a: &mut App| select(a, tab)))
    };
    let mut transactions = tab(
        Tab::Transactions,
        &I::ARROW_LEFT_RIGHT,
        "connections:detail.tabs.transactions",
    );
    if !nested
        && !folded
        && !a.prefs.hide_sensitive()
        && let Some(n) = c.transaction_count
    {
        transactions = transactions.child(
            text(super::count(n))
                .font(tk.txs(500.))
                .color(tk.sidebar_muted_fg),
        );
    }
    if !nested {
        menu = menu
            .child(
                item("back", &I::ARROW_LEFT, "connections:workspace.all", false)
                    .on_press(|a: &mut App| a.navigate("/connections")),
            )
            .child(section(c.label.clone()));
    }
    if workspace {
        menu = menu.child(tab(
            Tab::Overview,
            &I::LAYOUT_DASHBOARD,
            "connections:workspace.overview",
        ));
    }
    menu = menu.child(transactions);
    if super::composing(a) {
        menu = menu.child(item(
            "send",
            &I::ARROW_UP_RIGHT,
            "connections:draft.createNav",
            true,
        ));
    }
    if !nested {
        menu = menu.child(section(t("connections:workspace.holdings")));
    }
    if available {
        menu = menu.child(
            item(
                "addresses",
                &I::BOOK_OPEN,
                "connections:explorer.title",
                !super::composing(a) && !managing && d.tab == Tab::Addresses,
            )
            .on_press(go(super::addresses::open)),
        );
    }
    let mut coins = tab(Tab::Coins, &I::COINS, "connections:detail.metric.utxos");
    if !nested
        && !folded
        && !a.prefs.hide_sensitive()
        && d.wallet == c.id
        && let Some(n) = d.utxos.ready().and_then(super::hero::active_count)
    {
        coins = coins.child(
            text(super::count(n))
                .font(tk.txs(500.))
                .color(tk.sidebar_muted_fg),
        );
    }
    if workspace
        || d.tab == Tab::Coins
        || (d.wallet == c.id
            && d.utxos.ready().is_some_and(|v| {
                v["support"]["supported"] == true
                    || v["utxos"].as_array().is_some_and(|rows| !rows.is_empty())
            }))
    {
        menu = menu.child(coins);
    }
    if !nested {
        menu = menu.child(section(t("connections:workspace.manage")));
    }
    if available {
        menu = menu.child(
            item("keys", &I::KEY_ROUND, "connections:pro.keys", managing)
                .on_press(go(signers::manage)),
        );
    }
    menu.child(tab(
        Tab::Details,
        &I::SETTINGS_2,
        "connections:detail.tabs.details",
    ))
}

fn choices(app: &App, wallets: Vec<Conn>, current: &str, query: &str) -> Vec<(Conn, String)> {
    let query = query.trim().to_lowercase();
    let group = accounts::parent(app, current).map(|p| p.0.group.as_str());
    let mut choices = Vec::new();
    for c in wallets.into_iter().filter(active) {
        let chain = if c.chain.as_deref() == Some("liquid") {
            "Liquid"
        } else {
            "Bitcoin"
        };
        let ty = kind(&c.kind);
        let network = c.network.as_deref().unwrap_or_default();
        let parent = accounts::parent(app, &c.id);
        let mut info = if let Some((g, account)) = parent {
            let mut description = format!("{} · {}", g.label, account.policy());
            if !app.prefs.hide_sensitive()
                && let Some(n) = account.index
            {
                description.push_str(&format!(" · #{n}"));
            }
            description
        } else {
            format!("{ty} · {chain}")
        };
        if !network.is_empty() {
            info.push_str(" · ");
            info.push_str(network);
        }
        let haystack = format!("{} {info} {ty} {chain}", c.label).to_lowercase();
        if query.split_whitespace().all(|word| haystack.contains(word)) {
            choices.push((c, info));
        }
    }
    choices.sort_by_cached_key(|(c, _)| {
        let p = accounts::parent(app, &c.id);
        let same = p.is_some_and(|(g, _)| group == Some(g.group.as_str()));
        (
            c.id != current,
            !same,
            p.is_none(),
            p.map(|(g, _)| g.label.to_lowercase()),
            p.and_then(|(_, a)| a.index).unwrap_or(u32::MAX),
        )
    });
    choices
}

pub(super) fn switcher(app: &App, tk: &Tk, layer: &mut Vec<El>, query: &rune::TextEdit) {
    let label = t("connections:workspace.switch");
    let search = t("connections:workspace.search");
    let mut body = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            text(label.clone())
                .role("heading")
                .font(tk.tlg(600.))
                .color(tk.fg),
        )
        .child(ui::input(
            tk,
            "wd-filter",
            query,
            &search,
            &search,
            |a| {
                a.wallets
                    .detail
                    .switching
                    .get_or_insert_with(Default::default)
            },
            false,
        ));
    let current_id = &app.wallets.detail.wallet;
    let group = accounts::parent(app, current_id).map(|p| p.0);
    let choices = choices(app, conn::all(app), current_id, &query.text);
    if let Some(g) = group {
        let id = g.group.clone();
        let name = format!("{} · {}", g.label, t("connections:accounts.all"));
        body = body.child(
            row()
                .key("wd-parent")
                .role("button")
                .label(name.clone())
                .focusable(true)
                .center_y()
                .w_full()
                .hover(tk.accent)
                .radius(tk.r(0.5))
                .padding(tk.r(0.65))
                .gap(tk.r(0.75))
                .child(ic(&I::WALLET_CARDS, tk.r(1.15), tk.chart_btc))
                .child(
                    revealed(name, Cut::Middle)
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .grow(1.)
                        .w(0.),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                .on_press(move |a: &mut App| {
                    a.wallets.detail.switching = None;
                    accounts::open(a, &id)
                }),
        );
    }
    let row_height = tk.r(3.25);
    let mut list = col()
        .key("wd-choices")
        .w_full()
        .h(row_height * choices.len().clamp(1, 7) as f32)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if choices.is_empty() {
        list = list.child(ui::helper(tk, &t("connections:workspace.noMatches")).py(tk.r(1.)));
    }
    for (c, info) in choices {
        let balance = (!app.prefs.hide_sensitive()).then(|| match accounts::parent(app, &c.id) {
            Some((_, acc)) => acc
                .balance_msat
                .map(accounts::value)
                .unwrap_or_else(|| "—".into()),
            None => super::hero::asset_amount(&c),
        });
        let id = c.id;
        let current = id == app.wallets.detail.wallet;
        let mut description = format!("{} · {info}", c.label);
        if let Some(value) = &balance {
            description.push_str(&format!(" · {value}"));
        }
        let mut line = ui::strip(tk)
            .h(row_height)
            .px(tk.r(0.65))
            .py(tk.r(0.48))
            .key(format!("wd-switch-{id}"))
            .role("button")
            .focusable(true)
            .label(description)
            .radius(tk.r(0.5))
            .hover(tk.accent)
            .child(ic(
                if current { &I::CHECK } else { &I::WALLET },
                tk.r(1.1),
                if current { tk.good.text } else { tk.muted_fg },
            ))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .child(
                        revealed(c.label, Cut::Middle)
                            .font(tk.tsm(600.))
                            .color(tk.fg),
                    )
                    .child(
                        revealed(info, Cut::End)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg),
                    ),
            );
        if let Some(balance) = balance {
            line = line.child(
                text(balance)
                    .font(tk.tsm(500.).features("'tnum' 1"))
                    .color(tk.fg),
            );
        }
        if current {
            line = line.fill(tk.muted);
        }
        list = list.child(line.on_press(move |a: &mut App| {
            a.wallets.detail.switching = None;
            if !current {
                a.navigate(&format!("/connections/{id}"))
            }
        }));
    }
    let mut bottom = row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(
            button(
                tk,
                "wd-switch-all",
                Variant::Ghost,
                Size::Sm,
                Some(&I::ARROW_LEFT),
                &t("connections:workspace.all"),
                true,
            )
            .on_press(|a: &mut App| {
                a.wallets.detail.switching = None;
                a.navigate("/connections")
            }),
        );
    if let Some(c) = super::current(app).filter(|c| accounts::eligible(app, c)) {
        bottom = bottom.child(
            button(
                tk,
                "wd-switch-manage",
                Variant::Outline,
                Size::Sm,
                Some(&I::WALLET_CARDS),
                &t("connections:accounts.manage"),
                true,
            )
            .on_press(move |a: &mut App| accounts::manage(a, &c.id)),
        );
    }
    body = body.child(list).child(bottom);
    ui::dialog(
        app,
        tk,
        layer,
        "wd-switch-dialog",
        tk.r(34.),
        &label,
        body,
        |a| a.wallets.detail.switching = None,
    );
}

#[cfg(feature = "pro")]
pub(super) fn payments(app: &App, tk: &Tk, c: &Conn, actions: El) -> El {
    let d = &app.wallets.detail;
    if d.tab != Tab::Overview
        || signers::inline(app)
        || !eligible(app, c)
        || super::sync_running(app)
    {
        return actions;
    }
    let Some(inv) = d.utxos.ready().filter(|v| draft::available(v)) else {
        return actions;
    };
    let mut group = row()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(draft::receive(tk));
    if draft::spendable(inv).any(|(op, _)| !d.queue.blocked(op)) {
        group = group.child(draft::send(tk, inv, "wd-send-bitcoin", false));
    }
    actions.child(group)
}

// The complete roster and the local receipts live together in Signers.
// The overview carries a single entry, without repeating a second key list.
fn keys(app: &App, tk: &Tk, width: f32) -> El {
    let signers::Policy::Ready { required, total } = app.wallets.detail.policy else {
        return rune::el();
    };
    let label = signer_view::signing_rule(required, total);
    #[cfg(feature = "pro")]
    let label = if signers::health::due(app) {
        format!("{label} · {}", t("connections:safety.due"))
    } else {
        label
    };
    let group = row()
        .key("wd-manage-keys")
        .w_full()
        .gap(tk.r(0.6))
        .center_y()
        .role("button")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .label(format!(
            "{} · {label} · {}",
            t("connections:pro.keys"),
            t("connections:pro.records")
        ))
        .pt(tk.r(0.68))
        .border_sides([1., 0., 0., 0.], tk.border)
        .border_layout()
        .child(ic(&I::SHIELD, tk.r(1.1), tk.muted_fg))
        .child(text(label).font(tk.tsm(550.)).color(tk.fg))
        .on_press(go(signers::manage));
    let group = group.child(rune::el().grow(1.));
    group
        .children((width > tk.r(26.)).then(|| {
            text(t("connections:pro.records"))
                .font(tk.tsm(500.))
                .color(tk.muted_fg)
        }))
        .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
        .hover(tk.accent)
}

pub(super) fn activity(app: &App, tk: &Tk, c: &Conn, width: f32, pending: Option<String>) -> El {
    let pad = tk.card_pad();
    let w = width - 2. - pad * 2.;
    let top = row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .gap(tk.r(0.8))
        .child(super::hero::balance(app, tk, c, false).0);
    #[cfg(feature = "pro")]
    let top = payments(app, tk, c, top);
    let mut balance = ui::card(tk)
        .key("wd-wallet-balance")
        .w_full()
        .padding(pad)
        .gap(tk.r(1.05))
        .child(top);
    if crate::wallets::list::has_legacy_holdings(app, &c.id) {
        balance = balance.child(
            row()
                .key("wd-tax-free")
                .center_y()
                .gap(tk.r(0.45))
                .child(ic(&I::CIRCLE_CHECK, tk.r(1.), tk.good.text))
                .child(
                    text(t("connections:metrics.legacyHoldings"))
                        .font(tk.tsm(500.))
                        .color(tk.good.text),
                ),
        );
    }
    if !app.prefs.hide_sensitive()
        && (history::has_history(app) || app.wallets.detail.history.failed())
    {
        balance = balance.child(history::view(app, tk, c, w + tk.r(0.5)));
    }
    if signers::available(app, c) {
        balance = balance.child(keys(app, tk, w));
    }
    let page = col().w_full().gap(tk.section_gap()).child(balance);
    let mut header = row()
        .key("wd-activity-header")
        .w_full()
        .center_y()
        .gap(tk.r(0.85))
        .flex_wrap()
        .child(
            text(t("connections:detail.recentTransactions.title"))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .role("heading"),
        )
        .children(pending.map(|label| {
            crate::ui::tag(tk, tk.warn.text, Some(&I::CLOCK), label).key("wd-status-pending")
        }))
        .child(rune::el().key("wd-activity-space").grow(1.));
    let d = &app.wallets.detail;
    if super::txs::more_drafts(app, c)
        || d.tx_cursor.is_some()
        || d.txs
            .ready()
            .is_some_and(|rows| rows.len() > d.recent.len())
        || c.transaction_count
            .is_some_and(|n| n > d.recent.len() as f64)
    {
        header = header.child(
            button_trailing(
                tk,
                "wd-all-txs",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("connections:workspace.more"),
                &I::ARROW_RIGHT,
                true,
            )
            .on_press(go(|a: &mut App| select(a, Tab::Transactions))),
        );
    }
    page.child(
        col()
            .w_full()
            .gap(tk.r(0.45))
            .child(header)
            .child(super::txs::panel(app, tk, c, width)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picker_filters_duplicate_names_by_network_and_keeps_wallet_ids() {
        let wallet = |id: &str, kind: &str, network: &str| Conn {
            id: id.into(),
            label: "Treasury".into(),
            network: Some(network.into()),
            kind: kind.into(),
            ..Default::default()
        };
        let wallets = vec![
            wallet("a", "address", "regtest"),
            wallet("b", "descriptor", "signet"),
            wallet("c", "exchange", "regtest"),
        ];
        let app = crate::app::tests::quiet_app();
        let all = choices(&app, wallets.clone(), "b", "  ");
        assert_eq!(
            all.iter().map(|(c, _)| &*c.id).collect::<Vec<_>>(),
            ["b", "a"]
        );
        let filtered = choices(&app, wallets, "b", "REGTEST  treas");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].0.id, "a");
    }

    #[test]
    fn picker_shows_matching_wallet_but_omits_balance_when_masked() {
        fn view(a: &App, _: &mut rune::Cx<App>) -> El {
            let mut layer = Vec::new();
            switcher(a, &a.tk(), &mut layer, &rune::TextEdit::new("treas"));
            rune_kit::root(col().w_full(), layer)
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "picker",
            (940., 810.),
            crate::app::tests::quiet_app,
            view,
        ))
        .headless_runtime((940., 810.), rune::Env::new(true, 1.));
        let snapshot = crate::app::Reply {
            kind: "ui.overview.snapshot".into(),
            data: serde_json::json!({"connections":[
                {"id":"w","label":"Treasury","kind":"descriptor","balance":0.125},
                {"id":"x","label":"Savings","kind":"address","balance":0.5}
            ]}),
            error: None,
            error_detail: serde_json::Value::Null,
            elapsed: Default::default(),
        };
        rt.state.reads.insert(snapshot.kind.clone(), snapshot);
        use crate::app::Privacy;
        for privacy in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
            rt.update(|a, _| a.prefs.privacy = privacy);
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let elements = rt.elements();
            let viewport = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("wd-choices"))
                .unwrap();
            assert!(viewport.rect[3] > 40.);
            assert!(
                elements
                    .iter()
                    .any(|e| e.key.as_deref() == Some("wd-switch-w"))
            );
            assert!(
                !elements
                    .iter()
                    .any(|e| e.key.as_deref() == Some("wd-switch-x"))
            );
            assert_eq!(
                elements
                    .iter()
                    .any(|e| e.text.as_deref() == Some("₿ 0.12500000")),
                privacy == Privacy::Normal
            );
        }
    }

    #[test]
    fn only_on_chain_wallets_use_the_workspace() {
        for (kind, chain, expected) in [
            ("descriptor", "bitcoin", true),
            ("descriptor", "liquid", true),
            ("address", "bitcoin", true),
            ("xpub", "bitcoin", true),
            ("exchange", "bitcoin", false),
            ("lnd", "bitcoin", false),
            ("backend", "bitcoin", false),
            ("file", "bitcoin", false),
        ] {
            let c = Conn {
                kind: kind.into(),
                chain: Some(chain.into()),
                ..Default::default()
            };
            assert_eq!(active(&c), expected, "{kind}");
        }
    }

    #[test]
    fn legacy_inventory_hint_is_current_wallet_specific_and_private() {
        use crate::app::{Privacy, Reply, tests::quiet_app};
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
        use crate::app::{Privacy, Route, tests::quiet_app};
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
            d.policy = signers::Policy::Ready {
                required: 2,
                total: 3,
            };
            d.txs = super::super::Read::Ready(vec![]);
            #[cfg(feature = "pro")]
            d.queue.set_saved(&serde_json::json!({"revision":"r","amount_sat":1500,"recipient":"demo",
                "names":{"aabbccdd":"Confidential Treasury"},"required":2,"signed_by":["aabbccdd"]}));
            a
        }
        fn view(a: &App, _cx: &mut rune::Cx<App>) -> El {
            crate::i18n::set_lang(a.prefs.lang);
            let tk = a.tk();
            let c = Conn {
                id: "w".into(),
                kind: "descriptor".into(),
                chain: Some("bitcoin".into()),
                ..Default::default()
            };
            let layout = col().w(790.);

            rune_kit::root(layout.child(activity(a, &tk, &c, 790., None)), vec![])
        }
        let mut rt = rune::App::new(rune::AppSpec::new("overview", (800., 680.), make, view))
            .headless_runtime((800., 680.), rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        let has = |key: &str| els.iter().any(|e| e.key.as_deref() == Some(key));
        assert_eq!(has("wd-activity-first"), !cfg!(feature = "pro"));
        assert!(has("wd-manage-keys"));
        assert!(!has("wd-empty-refresh") && !has("wd-empty-import") && !has("wd-all-txs"));
        #[cfg(feature = "pro")]
        assert!(has("wd-proposal-0") && !has("wd-resume"));
        for e in els {
            for s in [&e.text, &e.label, &e.help, &e.key].into_iter().flatten() {
                assert!(!s.contains("Confidential Treasury") && !s.contains("aabbccdd"));
            }
        }
    }

    #[test]
    fn leaving_coins_drops_selection_and_returning_home_closes_sensitive_panels() {
        let mut a = crate::app::tests::quiet_app();
        a.wallets.detail.selected.insert("a:0".into(), 12);
        a.wallets.detail.switching = Some(rune::TextEdit::new("treasury"));
        signers::scene_manage(&mut a, false);
        select(&mut a, Tab::Overview);
        let d = &a.wallets.detail;
        assert!(d.signers.is_none() && d.selected.is_empty() && d.switching.is_none());
        assert_eq!(d.tab, Tab::Overview);
    }
}
