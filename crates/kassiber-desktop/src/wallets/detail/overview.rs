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
        button::{Size, Variant, button_trailing},
        ic,
    },
    wallets::{conn, signer_view},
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
        && signers::available(app, c)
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

pub(super) fn select(a: &mut App, tab: Tab) {
    a.wallets.detail.after_policy = None;
    super::addresses::clear(a);
    let d = &mut a.wallets.detail;
    d.signers = None;
    d.roster = Default::default();
    if tab != Tab::Coins {
        d.selected.clear();
    }
    #[cfg(feature = "pro")]
    if d.tab != tab {
        d.queue.collapse();
    }
    d.focused_coin = None;
    d.tab = tab;
}

fn go(next: impl Fn(&mut App) + Clone) -> impl Fn(&mut App, &mut rune::Tx) + Clone {
    move |a, tx| {
        #[cfg(feature = "pro")]
        if super::navigable(a) {
            draft::close(a);
        }
        a.wallets.detail.view_menu = false;
        if a.shell.popup == Some(crate::shell::Popup::Wallets) {
            crate::wallets::tree::dismiss(a);
        }
        next(a);
        super::restore_position(a, tx);
    }
}

pub(super) fn kind(kind: &str) -> String {
    match kind {
        "address" => t("connections:explorer.address"),
        "descriptor" | "xpub" => t("connections:detail.connectionDetails.descriptorMaterial"),
        _ => conn::kind_label(kind).to_owned(),
    }
}

// The tab strip and the privacy picker share the same eligibility checks.
struct Destination {
    id: &'static str,
    icon: &'static rune::Icon,
    label: String,
    selected: bool,
    open: fn(&mut App),
}

fn destinations(a: &App, c: &Conn) -> Vec<Destination> {
    let workspace = active(c);
    let d = &a.wallets.detail;
    let available = workspace && signers::available(a, c);
    let task = super::navigable(a);
    let managing = !task && signers::inline(a);
    let selected = |tab| {
        !task
            && !managing
            && (d.tab == tab || (!workspace && d.tab == Tab::Overview && tab == Tab::Transactions))
    };
    let mut views = Vec::new();
    if workspace {
        views.push(Destination {
            id: "overview",
            icon: &I::LAYOUT_DASHBOARD,
            label: t("connections:workspace.overview"),
            selected: selected(Tab::Overview),
            open: |a| select(a, Tab::Overview),
        });
    }
    views.push(Destination {
        id: "transactions",
        icon: &I::ARROW_LEFT_RIGHT,
        label: t("connections:detail.tabs.transactions"),
        selected: selected(Tab::Transactions),
        open: |a| select(a, Tab::Transactions),
    });
    #[cfg(feature = "pro")]
    {
        let inventory = payment_inventory(a, c);
        let receiving = draft::receive_active(a);
        let composing = draft::editing(a);
        if receiving || inventory.is_some() {
            views.push(Destination {
                id: "receive",
                icon: &I::ARROW_DOWN_LEFT,
                label: t("connections:draft.receiveButton"),
                selected: receiving,
                open: draft::start_receive,
            });
        }
        if composing || inventory.is_some_and(|inv| d.selected.is_empty() && d.queue.can_send(inv))
        {
            views.push(Destination {
                id: "send",
                icon: &I::ARROW_UP_RIGHT,
                label: t("connections:draft.action"),
                selected: composing,
                open: draft::start_payment,
            });
        }
    }
    if available {
        views.push(Destination {
            id: "addresses",
            icon: &I::BOOK_OPEN,
            label: t("connections:explorer.title"),
            selected: selected(Tab::Addresses),
            open: super::addresses::open,
        });
    }
    if workspace
        || d.tab == Tab::Coins
        || (d.wallet == c.id
            && d.utxos.ready().is_some_and(|v| {
                v["support"]["supported"] == true
                    || v["utxos"].as_array().is_some_and(|rows| !rows.is_empty())
            }))
    {
        views.push(Destination {
            id: "coins",
            icon: &I::COINS,
            label: t("connections:detail.metric.utxos"),
            selected: selected(Tab::Coins),
            open: |a| select(a, Tab::Coins),
        });
    }
    if available {
        views.push(Destination {
            id: "keys",
            icon: &I::KEY_ROUND,
            label: t("connections:pro.keys"),
            selected: managing,
            open: signers::manage,
        });
    }
    views.push(Destination {
        id: "details",
        icon: &I::SETTINGS_2,
        label: t("connections:detail.tabs.details"),
        selected: selected(Tab::Details),
        open: |a| select(a, Tab::Details),
    });
    views
}

pub(in crate::wallets) fn navigation_title(a: &App, c: &Conn) -> Option<String> {
    destinations(a, c)
        .into_iter()
        .find(|v| v.selected)
        .map(|v| v.label)
}

pub(super) fn tabs(a: &App, tk: &Tk, c: &Conn, more: Option<El>) -> El {
    // Keep each track at its natural width. Split only if the pane cannot
    // hold all views, e.g. alongside a docked transaction or assistant.
    let width = rune::memo::layout_size("wd-tabs").map_or(f32::INFINITY, |s| s[0]);
    let mut tabs = col()
        .key("wd-views")
        .gap(tk.r(0.25))
        .items_start()
        .role("tablist")
        .label(t("connections:workspace.view"))
        .focus_group();
    let mut track = Vec::new();
    let mut used = 4.;
    let mut actions = row().center_y().gap(tk.r(0.35)).flex_wrap();
    for view in destinations(a, c) {
        let key = format!("wd-tab-{}", view.id);
        let action = matches!(view.id, "send" | "receive");
        let mut item = if action {
            let button = crate::ui::button::button(
                tk,
                &key,
                Variant::Outline,
                Size::Sm,
                Some(view.icon),
                &view.label,
                true,
            );
            if view.selected {
                button
                    .fill(tk.fg.alpha(if tk.dark { 0.18 } else { 0.11 }))
                    .current(rune::Current::Page)
            } else {
                button
            }
        } else {
            let w = rune::text::measure(&view.label, &[], tk.txs(500.), None)
                .0
                .ceil()
                + tk.r(1.25)
                + 2.;
            if !track.is_empty() && used + w > width {
                tabs =
                    tabs.child(crate::ui::segmented(tk, std::mem::take(&mut track)).role("none"));
                used = 4.;
            }
            used += w;
            crate::ui::segment(tk, &key, view.label, view.selected)
                .role("tab")
                .focus_selected(view.selected)
                .a11y_selected(view.selected)
        };
        if !view.selected || a.wallets.detail.after_policy.is_some() {
            item = item.on_press(go(view.open));
        }
        if action {
            actions = actions.child(item);
        } else {
            track.push(item);
        }
    }
    tabs = tabs.child(crate::ui::segmented(tk, track).role("none"));
    row()
        .key("wd-tabs")
        .w_full()
        .center_y()
        .flex_wrap()
        .justify_between()
        .gap(tk.r(0.5))
        .child(tabs)
        .child(actions.children(more))
}

// Privacy mode keeps view navigation while hiding every other wallet.
pub(super) fn view_picker(
    a: &App,
    tk: &Tk,
    c: &Conn,
    layer: &mut Vec<El>,
    name: &str,
    font: rune::TextStyle,
) -> El {
    use crate::ui::popup::{Popup, TriggerExt};
    let d = &a.wallets.detail;
    let title = t("connections:workspace.view");
    let trigger = crate::shell::context_title(tk, "wd-view", name, font, d.view_menu)
        .label(format!("{title} · {name}"))
        .menu_trigger(d.view_menu, |a: &mut App| {
            a.wallets.detail.view_menu = !a.wallets.detail.view_menu;
        });
    if d.view_menu {
        let mut menu = Popup::menu("wd-view", |a: &mut App| a.wallets.detail.view_menu = false);
        for view in destinations(a, c) {
            let key = format!("wd-view-{}", view.id);
            let mut item = super::dialogs::menu_item(tk, &key, view.icon, &view.label, false, true)
                .role("menuitemradio")
                .checked(view.selected);
            if view.selected {
                item = item
                    .child(rune::el().grow(1.))
                    .child(ic(&I::CHECK, tk.r(0.9), tk.fg));
            }
            menu.item(
                item.on_press(go(view.open)),
                key,
                view.label,
                true,
                view.selected,
            );
        }
        menu.mount(
            tk,
            layer,
            col().w(tk.r(13.)).label(title),
            |list| {
                crate::shell::glass(tk, col().min_h(0.).padding(tk.r(0.25)).child(list))
                    .key("wd-views")
            },
            rune_kit::Placement::BottomStart,
            4.,
        );
    }
    trigger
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

pub(super) fn summary(app: &App, tk: &Tk, c: &Conn, width: f32, header: El) -> El {
    let pad = tk.card_pad();
    let w = width - 2. - pad * 2.;
    let mut balance = ui::card(tk)
        .key("wd-wallet-balance")
        .w_full()
        .padding(pad)
        .gap(tk.r(0.9))
        .child(header);
    if !app.prefs.hide_sensitive()
        && (history::has_history(app) || app.wallets.detail.history.failed())
    {
        balance = balance.child(history::view(app, tk, c, w + tk.r(0.5)));
    }
    if signers::available(app, c) {
        balance = balance.child(keys(app, tk, w));
    }
    balance
}

pub(super) fn activity(app: &App, tk: &Tk, c: &Conn, width: f32, pending: Option<String>) -> El {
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
    col()
        .w_full()
        .gap(tk.r(0.45))
        .child(header)
        .child(super::txs::panel(app, tk, c, width))
}

#[cfg(test)]
mod tests {
    use super::*;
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

            rune_kit::root(
                layout
                    .child(summary(a, &tk, &c, 790., rune::el()))
                    .child(activity(a, &tk, &c, 790., None)),
                vec![],
            )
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
        signers::scene_manage(&mut a, false);
        select(&mut a, Tab::Overview);
        let d = &a.wallets.detail;
        assert!(d.signers.is_none() && d.selected.is_empty());
        assert_eq!(d.tab, Tab::Overview);
    }
}
