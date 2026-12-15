//! Book-local wallet navigation. Membership is presentation only. Every leaf
//! routes to a real connection, even when two stores settle to the same one.
use super::{
    accounts, common,
    conn::{self, Conn},
    detail, groups, node,
};
use crate::{
    app::App,
    i18n::{t, tc},
    icons as I, logos,
    theme::Tk,
    ui::{
        button::{Variant, icon_button},
        ic,
    },
};
use rune::{Color, Cx, El, ScrollSpec, TextEdit, col, row, text};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const WIDTH: f32 = 15.5;
const PAGE: usize = 80;

#[derive(Default)]
pub(super) struct State {
    expanded: BTreeSet<String>,
    collapsed: BTreeSet<String>,
    preferred: BTreeMap<String, String>,
    search: Option<TextEdit>,
    extra: usize,
    revealed: Option<String>,
}

pub(crate) fn area(a: &App) -> bool {
    !a.locked && (a.route.path() == "/connections" || a.route.path().starts_with("/connections/"))
}

pub(crate) fn allowed(a: &App) -> bool {
    area(a) && !a.prefs.hide_sensitive() && a.onboarding.import_root_error.is_none()
}

pub(crate) fn visible(a: &App, cx: &Cx<App>) -> bool {
    allowed(a) && !crate::shell::nav_folded(a, cx)
}

/// Reveal an entry once per route, including direct links and Back. User scrolling wins afterwards.
pub(super) fn poll(a: &mut App, tx: &mut rune::Tx) -> bool {
    if !allowed(a) {
        a.wallets.tree = State::default();
        return false;
    }
    let id = super::route_id(a);
    if a.wallets.tree.revealed == id || conn::snapshot(a).is_none() {
        return false;
    }
    a.wallets.tree.revealed = id;
    if a.wallets.tree.revealed.is_some() {
        tx.scroll_into_view("wt-active");
    }
    true
}

pub(super) fn dismiss_search(a: &mut App) -> bool {
    if a.wallets.tree.search.as_ref().is_some_and(|s| s.focused) {
        a.wallets.tree.search = None;
        return true;
    }
    false
}

pub(super) fn open(a: &mut App, id: &str, parent: Option<&str>) {
    let state = &mut a.wallets.tree;
    state.search = None;
    state.collapsed.clear();
    if let Some(key) = parent {
        state.preferred.insert(id.to_owned(), key.to_owned());
        state.expanded.insert(key.to_owned());
    }
    a.navigate(&format!("/connections/{id}"));
}

struct Branch<'a> {
    key: String,
    name: String,
    store: bool,
    wallets: Vec<&'a Conn>,
}

fn branches<'a>(
    rows: &'a [Conn],
    stores: &[groups::Group],
    multi: bool,
    accounts: &[accounts::Group],
) -> (Vec<Branch<'a>>, Vec<&'a Conn>) {
    let by_id: BTreeMap<_, _> = rows
        .iter()
        .filter(|c| !c.is_backend())
        .map(|c| (c.id.as_str(), c))
        .collect();
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for g in stores {
        let wallets: Vec<_> = g
            .wallets
            .iter()
            .filter_map(|m| by_id.get(m.wallet_id.as_str()).copied())
            .collect();
        if wallets.is_empty() {
            continue;
        }
        used.extend(wallets.iter().map(|c| c.id.as_str()));
        let mut name = g.name();
        if multi {
            name.push_str(&format!(" · {}", g.backend));
        }
        out.push(Branch {
            key: g.key.clone(),
            name,
            store: true,
            wallets,
        });
    }
    for g in accounts {
        let wallets: Vec<_> = g
            .accounts
            .iter()
            .filter(|m| m.available)
            .filter_map(|m| by_id.get(m.wallet.as_str()).copied())
            .collect();
        if wallets.is_empty() {
            continue;
        }
        used.extend(wallets.iter().map(|c| c.id.as_str()));
        out.push(Branch {
            key: g.group.clone(),
            name: g.label.clone(),
            store: false,
            wallets,
        });
    }
    let singles = rows
        .iter()
        .filter(|c| !c.is_backend() && !used.contains(c.id.as_str()))
        .collect();
    (out, singles)
}

fn parent<'a>(groups: &'a [Branch], id: &str, state: &State) -> Option<&'a str> {
    let mut matches = groups
        .iter()
        .filter(|g| g.wallets.iter().any(|c| c.id == id))
        .map(|g| g.key.as_str());
    let first = matches.next()?;
    Some(
        matches
            .find(|k| state.preferred.get(id).is_some_and(|v| v == k))
            .unwrap_or(first),
    )
}

fn matches(c: &Conn, q: &str) -> bool {
    q.is_empty()
        || [
            c.label.as_str(),
            &c.type_label(),
            c.network.as_deref().unwrap_or_default(),
            &c.kind,
            c.asset_label(),
        ]
        .iter()
        .any(|v| v.to_lowercase().contains(q))
}

fn line(tk: &Tk, key: String, name: &str, active: bool) -> El {
    row()
        .key(key)
        .w_full()
        .h(tk.r(2.15))
        .center_y()
        .gap(tk.r(0.48))
        .px(tk.r(0.48))
        .radius(tk.r(0.43))
        .fill(if active {
            tk.row_active
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.row_hover)
        .role("link")
        .label(name.to_owned())
        .focusable(true)
}

fn label(tk: &Tk, name: &str, active: bool) -> El {
    text(name.to_owned())
        .font(tk.tsm(if active { 600. } else { 480. }))
        .color(if active {
            tk.sidebar_fg
        } else {
            tk.sidebar_muted_fg
        })
        .grow(1.)
        .min_w(0.)
        .truncate_middle()
}

pub(super) fn link(
    tk: &Tk,
    key: String,
    glyph: &'static rune::Icon,
    name: String,
    active: bool,
) -> El {
    let ink = if active {
        tk.chart_btc
    } else {
        tk.sidebar_muted_fg
    };
    line(tk, key, &name, false)
        .h(tk.r(1.82))
        .child(ic(glyph, tk.r(0.88), ink))
        .child(
            text(name)
                .font(tk.tsm(if active { 600. } else { 450. }))
                .color(ink)
                .grow(1.)
                .truncate(),
        )
}

fn node_menu(a: &App, tk: &Tk) -> El {
    col()
        .w_full()
        .children(node::Tab::ALL.into_iter().map(|tab| {
            use node::Tab::*;
            let icon = match tab {
                Overview => &I::LAYOUT_DASHBOARD,
                Channels => &I::NETWORK,
                Activity => &I::HISTORY,
                Profitability => &I::CHART_LINE,
                Accounting => &I::BOOK_OPEN,
            };
            link(
                tk,
                format!("node-tab-{}", tab.key()),
                icon,
                t(&format!("connections:node.tabs.{}", tab.key())),
                tab == a.wallets.node.tab,
            )
            .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                a.wallets.node.tab = tab;
                a.wallets.node.open_channel = None;
                tx.scroll_to_instant("app-main", 0., 0.);
            })
        }))
}

fn logo(a: &App, cx: &Cx<App>, tk: &Tk, c: &Conn) -> El {
    let size = tk.r(1.1);
    if let Some(mark) = super::marks::badge(a, tk, c, size) {
        return mark;
    }
    let bytes = match c.asset_label() {
        "LN-BTC" => logos::LIGHTNING,
        "LBTC" => logos::LIQUID,
        _ => logos::BITCOIN,
    };
    if let Some(src) = common::provider(c) {
        super::add::picker::art(a, cx, tk, src, size, size, tk.r(0.8))
    } else {
        logos::fitted(a, cx, logos::Logo::svg(bytes), size, size)
    }
}

fn leaf(
    a: &App,
    cx: &Cx<App>,
    tk: &Tk,
    key: String,
    c: &Conn,
    group: Option<&str>,
    active: bool,
) -> El {
    let id = c.id.clone();
    let parent = group.map(str::to_owned);
    let block_key = format!("{key}-block");
    let item = line(tk, key, &c.label, active)
        .on_press(move |a: &mut App, tx: &mut rune::Tx| {
            open(a, &id, parent.as_deref());
            tx.scroll_into_view("wt-active");
        })
        .child(logo(a, cx, tk, c))
        .child(label(tk, &c.label, active));
    let watch = detail::watch_only(a, c);
    let help = if watch {
        format!(
            "{} · {} · {}",
            c.label,
            c.type_label(),
            t("connections:workspace.readOnly")
        )
    } else {
        format!("{} · {}", c.label, c.type_label())
    };
    let mut block = col().w_full().child(
        item.label(help.clone())
            .help(help)
            .help_side(rune::Side::Right),
    );
    if active && (!c.is_node() || node::node_value(a, c).is_some()) {
        let menu = if c.is_node() {
            node_menu(a, tk)
        } else {
            detail::tree_menu(a, tk, c)
        };
        block = block.child(col().w_full().pl(tk.r(1.15)).pb(tk.r(0.36)).child(menu));
    }
    if active {
        block.key("wt-active")
    } else {
        block.key(block_key)
    }
}

fn heading(
    a: &App,
    cx: &Cx<App>,
    tk: &Tk,
    g: &Branch,
    index: usize,
    expanded: bool,
    active: bool,
) -> El {
    let key = g.key.clone();
    let glyph = if expanded {
        &I::CHEVRON_DOWN
    } else {
        &I::CHEVRON_RIGHT
    };
    let art = if let Some(src) = super::add::meta::source("btcpay").filter(|_| g.store) {
        super::add::picker::art(a, cx, tk, src, tk.r(1.15), tk.r(1.15), tk.r(0.8))
    } else {
        ic(&I::WALLET, tk.r(1.1), tk.sidebar_fg)
    };
    let count = tc(
        if g.store {
            "connections:table.wallets"
        } else {
            "connections:accounts.count"
        },
        g.wallets.len(),
        &[],
    );
    let hint = format!("{} · {count}", g.name);
    let toggle = move |a: &mut App| {
        let state = &mut a.wallets.tree;
        if expanded {
            state.expanded.remove(&key);
            state.collapsed.insert(key.clone());
        } else {
            state.expanded.insert(key.clone());
            state.collapsed.remove(&key);
        }
    };
    let item = line(tk, format!("wt-group-{index}"), &g.name, active)
        .label(hint.clone())
        .help(hint.clone())
        .children(g.store.then(|| ic(glyph, tk.r(0.85), tk.sidebar_muted_fg)))
        .child(art)
        .child(label(tk, &g.name, true))
        .child(
            text(g.wallets.len().to_string())
                .key(format!("wt-count-{index}"))
                .font(tk.txs(500.).features("'tnum' 1"))
                .color(tk.sidebar_muted_fg),
        );
    if g.store {
        return item.role("button").expanded(expanded).on_press(toggle);
    }
    let id = g.key.clone();
    row()
        .w_full()
        .center_y()
        .child(
            icon_button(
                tk,
                format!("wt-toggle-{index}"),
                Variant::Ghost,
                tk.r(1.33),
                glyph,
                tk.r(0.85),
                hint,
            )
            .expanded(expanded)
            .on_press(toggle),
        )
        .child(
            item.w(0.)
                .grow(1.)
                .label(format!("{} · {}", g.name, t("connections:accounts.all")))
                .on_press(move |a: &mut App| {
                    a.wallets.tree.search = None;
                    a.wallets.tree.collapsed.remove(&id);
                    accounts::open(a, &id)
                }),
        )
}

pub(crate) fn view(a: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let state = &a.wallets.tree;
    let search = t("connections:workspace.search");
    let title = t("connections:workspace.tree");
    let mut header = row()
        .w_full()
        .center_y()
        .pl(tk.r(0.45))
        .h(tk.r(2.35))
        .child(
            text(title.clone())
                .font(tk.tsm(620.))
                .color(tk.sidebar_fg)
                .grow(1.)
                .truncate(),
        );
    header = header.child(if state.search.is_some() {
        icon_button(
            tk,
            "wt-clear",
            Variant::Ghost,
            tk.r(1.9),
            &I::X,
            tk.r(1.),
            t("common:actions.close"),
        )
        .on_press(|a: &mut App| a.wallets.tree.search = None)
    } else {
        icon_button(
            tk,
            "wt-search",
            Variant::Ghost,
            tk.r(1.9),
            &I::SEARCH,
            tk.r(1.),
            search.clone(),
        )
        .on_press(|a: &mut App, tx: &mut rune::Tx| {
            a.wallets.tree.search = Some(TextEdit::default());
            tx.focus("wt-query-field".to_owned(), false);
        })
    });
    let mut pane = col()
        .key("wt-nav")
        .role("navigation")
        .label(title)
        .w(tk.r(WIDTH))
        .h_full()
        .px(tk.r(0.58))
        .pt(tk.r(0.18))
        .gap(tk.r(0.3))
        .fill(tk.chrome)
        .border_sides([0., 0., 0., 1.], tk.sidebar_border)
        .border_layout()
        .child(header);
    if let Some(q) = &state.search {
        pane = pane.child(detail::ui::input(
            tk,
            "wt-query",
            q,
            &search,
            &search,
            |a| a.wallets.tree.search.get_or_insert_with(Default::default),
            false,
        ));
    }
    let account = accounts::route(a);
    let id = super::route_id(a).unwrap_or_default();
    let all = t("connections:workspace.all");
    let home = id.is_empty() && account.is_none();
    pane = pane.child(
        line(tk, "wt-all".into(), &all, home)
            .child(ic(&I::WALLET_CARDS, tk.r(1.06), tk.sidebar_fg))
            .child(label(tk, &all, home))
            .on_press(|a: &mut App| {
                a.wallets.tree.search = None;
                a.navigate("/connections")
            }),
    );
    let rows = conn::cached_all(a);
    let list = &a.wallets.list;
    let data = list.groups().filter(|_| {
        !list.groups_failed
            && list.groups_ticket.is_none()
            && list.groups_generation == Some(a.book_generation)
    });
    let stores = data.map(groups::parse).unwrap_or_default();
    let acc = &a.wallets.accounts;
    let (branches, singles) = branches(
        &rows,
        &stores,
        data.is_some_and(|v| groups::backend_count(v) > 1),
        if acc.current(a) { &acc.groups } else { &[] },
    );
    let current = parent(&branches, &id, state);
    let q = state
        .search
        .as_ref()
        .map_or_else(String::new, |q| q.text.trim().to_lowercase());
    let mut body = col()
        .key("wt-scroll")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pt(tk.r(0.4))
        .pb(tk.r(1.))
        .gap(tk.r(0.12));
    let limit = PAGE + state.extra;
    let mut count = 0;
    for (i, g) in branches.iter().enumerate() {
        let selected = current == Some(&g.key);
        let home = account == Some(&g.key);
        let name_match = q.is_empty() || g.name.to_lowercase().contains(&q);
        let children: Vec<_> = g
            .wallets
            .iter()
            .filter(|c| name_match || matches(c, &q))
            .collect();
        if children.is_empty() {
            continue;
        }
        count += 1;
        if count > limit && !selected && !home {
            continue;
        }
        let expanded = state.expanded.contains(&g.key)
            || ((selected || home || !q.is_empty()) && !state.collapsed.contains(&g.key));
        body = body.child(heading(
            a,
            cx,
            tk,
            g,
            i,
            expanded,
            home || (selected && !expanded),
        ));
        if expanded {
            let mut items = col()
                .key(format!("wt-items-{i}"))
                .w_full()
                .pl(tk.r(1.16))
                .gap(tk.r(0.08));
            for (j, c) in children.into_iter().enumerate() {
                count += 1;
                let active = selected && c.id == id;
                if count <= limit || active {
                    items = items.child(leaf(
                        a,
                        cx,
                        tk,
                        format!("wt-child-{i}-{j}"),
                        c,
                        Some(&g.key),
                        active,
                    ));
                }
            }
            body = body.child(items);
        }
    }
    for (i, c) in singles.iter().enumerate().filter(|(_, c)| matches(c, &q)) {
        count += 1;
        if count <= limit || c.id == id {
            body = body.child(leaf(
                a,
                cx,
                tk,
                format!("wt-single-{i}"),
                c,
                None,
                c.id == id,
            ));
        }
    }
    if count > limit {
        body = body.child(
            link(
                tk,
                "wt-more".into(),
                &I::CHEVRON_DOWN,
                t("connections:workspace.more"),
                false,
            )
            .on_press(|a: &mut App| a.wallets.tree.extra += PAGE),
        );
    } else if count == 0 && !q.is_empty() {
        body = body.child(
            text(t("connections:workspace.noMatches"))
                .font(tk.tsm(450.))
                .color(tk.muted_fg)
                .wrap()
                .padding(tk.r(0.45)),
        );
    }
    pane.child(body)
}

#[cfg(feature = "pro")]
pub(super) fn scene(a: &mut App) {
    use serde_json::json;
    let id = a.wallets.detail.wallet.clone();
    if let Some(rows) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
    {
        rows.retain(|c| c["id"] == id);
        for (id, label, kind) in [
            ("ln", "Zitadelle LND", "lnd"),
            ("shop", "Webshop BTC", "custom"),
            ("shop-ln", "Webshop Lightning", "custom"),
            ("ops", "Operations", "descriptor"),
            ("reserve", "Reserve", "descriptor"),
            ("donations", "Spenden", "descriptor"),
        ] {
            rows.push(json!({"id":id,"label":label,"kind":kind,"chain":"bitcoin","network":"signet","status":"synced"}));
        }
    }
    a.wallets.list.groups_generation = Some(a.book_generation);
    *a.wallets.list.groups_mut() = Some(json!({"groups":[
        {"key":"z","label":"Zitadelle","wallets":[{"wallet_id":id,"role":"mapped"},{"wallet_id":"ln","role":"mapped"}]},
        {"key":"web","label":"Webshop","wallets":[{"wallet_id":"shop","role":"payment_ledger"},{"wallet_id":"shop-ln","role":"payment_ledger"}]}
    ]}));
    accounts::scene_tree(a);
}

#[cfg(feature = "pro")]
pub(super) fn expand_demo(a: &mut App) {
    a.wallets.tree.expanded.insert("web".to_owned());
    if let Some(group) = a.wallets.accounts.groups.first() {
        a.wallets.tree.expanded.insert(group.group.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, Reply, Route, tests::quiet_app};
    use serde_json::json;

    fn book() -> App {
        let mut a = quiet_app();
        a.locked = false;
        a.onboarding.identity = Some(Default::default());
        a.prefs.privacy = Privacy::Normal;
        a.prefs.nav_collapsed = false;
        a.shell.window_w = 1440.;
        a.route = Route("/connections/w".into());
        a.shell.page = a.route.0.clone();
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        let reply = Reply {
            kind: "ui.overview.snapshot".into(),
            error: None,
            error_detail: Default::default(),
            elapsed: Default::default(),
            data: json!({"connections":[
                {"id":"w","kind":"descriptor","label":"Treasury","network":"signet"},
                {"id":"node","kind":"lnd","label":"Lightning","node":{}},
                {"id":"ledger","kind":"custom","label":"Ledger","asset":"LN-BTC"},
                {"id":"single","kind":"address","label":"Spenden"},
                {"id":"backend","kind":"backend","label":"Electrum"}
            ]}),
        };
        a.reads.insert(reply.kind.clone(), reply);
        a.wallets.list.groups_generation = Some(a.book_generation);
        *a.wallets.list.groups_mut() = Some(json!({"groups":[
            {"key":"A","label":"Store A","wallets":[{"wallet_id":"w"},{"wallet_id":"node"}]},
            {"key":"B","label":"Store B","wallets":[{"wallet_id":"w"},{"wallet_id":"ledger"}]},
            {"key":"C","label":"Records","records_only":[{"id":"invoice"}]},
            {"key":"D","label":"Missing","wallets":[{"wallet_id":"unknown"}]}
        ]}));
        a
    }

    fn shell(a: &App, cx: &mut Cx<App>) -> El {
        let mut layer = Vec::new();
        let sidebar = crate::shell::sidebar::view(
            a,
            cx,
            &a.tk(),
            crate::shell::nav_folded(a, cx),
            &mut layer,
        );
        rune_kit::root(row().key("sh-root").w_full().h_full().child(sidebar), layer)
    }
    fn runtime() -> rune::Runtime<App> {
        let size = (1440., 960.);
        let mut rt = rune::App::new(rune::AppSpec::new("wallet-tree", size, book, shell))
            .headless_runtime(size, rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        rt
    }
    fn press(rt: &mut rune::Runtime<App>, key: &str) {
        rt.click(key);
        rt.settle_all();
        rt.frame(1. / 60.);
    }
    #[cfg(feature = "pro")]
    #[test]
    fn counts_align_and_only_the_group_name_opens_the_summary() {
        let mut rt = runtime();
        rt.update(|a, _| {
            let profile = Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeProfileId":"p","activeWorkspaceId":"b"}),
                error: None,
                error_detail: Default::default(),
                elapsed: Default::default(),
            };
            a.reads.insert(profile.kind.clone(), profile);
            scene(a);
        });
        rt.settle_all();
        rt.frame(1. / 60.);
        let right = |key: &str| {
            let r = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            r[0] + r[2]
        };
        assert!((right("wt-count-0") - right("wt-count-2")).abs() < 1.);
        press(&mut rt, "wt-toggle-2");
        assert!(rt.find("wt-items-2").is_some());
        assert!(rt.find("wt-home-2").is_none());
        assert!(accounts::route(&rt.state).is_none());
        press(&mut rt, "wt-toggle-2");
        assert!(rt.find("wt-items-2").is_none());
        press(&mut rt, "wt-group-2");
        assert_eq!(
            accounts::route(&rt.state),
            Some(rt.state.wallets.accounts.groups[0].group.as_str())
        );
    }

    fn refresh_shell(a: &App, cx: &mut Cx<App>) -> El {
        let mut layer = Vec::new();
        let bar =
            crate::shell::titlebar::view(a, &a.tk(), cx.chrome_insets(), false, false, &mut layer);
        rune_kit::root(col().w_full().h_full().child(bar), layer)
    }

    fn bar_runtime() -> rune::Runtime<App> {
        let size = (1440., 950.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet-refresh",
            size,
            book,
            refresh_shell,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_h = size.1;
        rt.state.prefs.ai_features = true;
        rt.state.sent.clear();
        rt.frame(1. / 60.);
        rt
    }

    #[test]
    fn title_bar_toggles_the_panel_directly_and_keeps_currency_in_appearance() {
        let mut rt = bar_runtime();
        for key in ["sh-bell", "sh-currency"] {
            assert!(rt.find(key).is_none(), "{key}");
        }
        let shown = crate::assistant::panel_shown(&rt.state);
        press(&mut rt, "sh-side-panel");
        assert_ne!(crate::assistant::panel_shown(&rt.state), shown);
        press(&mut rt, "sh-side-panel");
        assert_eq!(crate::assistant::panel_shown(&rt.state), shown);
        let currency = rt.state.prefs.currency;
        press(&mut rt, "sh-theme");
        press(&mut rt, "sh-currency");
        assert_ne!(rt.state.prefs.currency, currency);
        assert!(rt.state.shell.popup.is_none() && rt.state.sent.is_empty());
        rt.update(|a, _| a.prefs.ai_features = false);
        rt.frame(1. / 60.);
        assert!(rt.find("sh-side-panel").is_none());
    }

    #[test]
    fn clearing_recent_keeps_the_open_bell_anchored_until_dismissed() {
        let mut rt = bar_runtime();
        rt.update(|a, _| {
            a.shell.book = Some("book".into());
            a.shell
                .note("Done", None, crate::app::ToastTone::Success, 0.);
        });
        rt.frame(1. / 60.);
        press(&mut rt, "sh-bell");
        press(&mut rt, "sh-notes-clear");
        assert!(rt.state.shell.recent_here().next().is_none());
        assert!(rt.find("sh-bell").is_some());
        press(&mut rt, "sh-bell");
        assert!(rt.find("sh-bell").is_none());
        rt.update(|a, _| a.busy.syncing = true);
        rt.frame(1. / 60.);
        assert!(rt.find("sh-bell").is_some());
        rt.update(|a, _| {
            a.busy.syncing = false;
            a.shell.sync_failed = true;
        });
        rt.frame(1. / 60.);
        assert!(rt.find("sh-bell").is_some());
    }

    #[test]
    fn refresh_outside_wallets_needs_a_choice_and_keeps_offline_and_errors_distinct() {
        use crate::shell::titlebar::{Freshness, freshness_state};
        let mut rt = bar_runtime();
        rt.update(|a, _| {
            a.route = Route("/transactions".into());
            let mut network = a.reads.get("ui.overview.snapshot").unwrap().clone();
            network.kind = "ui.network.offline".into();
            network.data = json!({"environment_blocked":true});
            a.reads.insert(network.kind.clone(), network);
        });
        rt.frame(1. / 60.);
        press(&mut rt, "sh-refresh-caret");
        assert_eq!(freshness_state(&rt.state), Freshness::Offline);
        assert!(rt.find("sh-refresh-current").is_none());
        assert!(rt.find("sh-refresh-all").is_some());
        assert!(rt.state.sent.is_empty());
        rt.update(|a, _| a.shell.sync_failed = true);
        assert_eq!(freshness_state(&rt.state), Freshness::Failed);
    }

    #[test]
    fn opening_refresh_is_local_and_each_choice_dispatches_only_its_scope() {
        for (choice, kind) in [
            ("sh-refresh-current", "ui.wallets.sync"),
            ("sh-refresh-all", "ui.freshness.run"),
        ] {
            let mut rt = bar_runtime();
            press(&mut rt, "sh-refresh-caret");
            assert!(rt.state.sent.is_empty() && rt.find("sh-refresh").is_none());
            press(&mut rt, choice);
            assert!(rt.state.shell.popup.is_none());
            assert_eq!(rt.state.sent.len(), 1);
            let request = &rt.state.sent[0];
            assert_eq!(request.0, kind);
            if choice == "sh-refresh-current" {
                assert_eq!(request.1["wallet"], "Treasury");
                assert_eq!(request.1["force_full"], false);
            } else {
                assert_eq!(request.1["all"], true);
            }
        }
    }

    #[test]
    fn stale_refresh_never_targets_another_wallet_or_book() {
        use crate::wallets::RefreshTarget;
        let mut a = book();
        a.sent.clear();
        let wallet = RefreshTarget::current(&a).unwrap();
        a.book_generation += 1;
        wallet.run(&mut a);
        assert!(a.sent.is_empty());
        a.book_generation -= 1;
        a.navigate("/connections/node");
        wallet.run(&mut a);
        assert!(a.sent.is_empty());
        let target = RefreshTarget::current(&a).unwrap();
        target.run(&mut a);
        target.run(&mut a);
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, "ui.connections.node.snapshot");
        assert_eq!(a.sent[0].1["connection"], "node");
    }

    #[test]
    fn shared_leaf_has_one_local_menu_and_the_clicked_parent() {
        let mut rt = runtime();
        assert!(rt.find("sh-nav/transactions").is_some());
        assert!(rt.find("wt-group-2").is_none());
        assert!(rt.find("wt-single-0").is_some() && rt.find("wt-single-1").is_none());
        assert!(rt.find("wd-tab-addresses").is_none() && rt.find("wd-tab-send").is_none());
        press(&mut rt, "wt-group-1");
        press(&mut rt, "wt-child-1-0");
        assert_eq!(rt.state.wallets.tree.preferred["w"], "B");
        assert_eq!(
            rt.elements()
                .iter()
                .filter(|e| e.key.as_deref() == Some("wd-tab-transactions"))
                .count(),
            1
        );
        assert!(rt.find("wt-items-1/wt-active/wd-tab-overview").is_some());
        press(&mut rt, "wd-tab-transactions");
        assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Transactions);
        press(&mut rt, "wt-child-1-1");
        assert_eq!(rt.state.route.path(), "/connections/ledger");
        assert!(rt.find("wd-tab-coins").is_none() && rt.find("wd-tab-keys").is_none());
        press(&mut rt, "wt-group-0");
        press(&mut rt, "wt-child-0-1");
        assert!(rt.find("wd-tab-overview").is_none());
        press(&mut rt, "node-tab-channels");
        assert_eq!(rt.state.wallets.node.tab, node::Tab::Channels);
        press(&mut rt, "wt-all");
        assert_eq!(rt.state.route.path(), "/connections");
        assert!(rt.find("wt-active").is_none());
    }
    #[test]
    fn local_search_finds_collapsed_members_and_hides_with_privacy() {
        let mut rt = runtime();
        press(&mut rt, "wt-search");
        assert!(rt.find("wt-query-field").is_some());
        rt.update(|a, _| a.wallets.tree.search = Some(TextEdit::new("  LEDGER  ")));
        rt.frame(1. / 60.);
        assert!(rt.find("wt-child-1-0").is_some() && rt.find("wt-group-0").is_none());
        press(&mut rt, "wt-child-1-0");
        assert_eq!(rt.state.route.path(), "/connections/ledger");
        assert!(rt.state.wallets.tree.search.is_none());
        for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
            rt.update(|a, _| a.prefs.privacy = privacy);
            rt.frame(1. / 60.);
            assert!(rt.find("wt-nav").is_none());
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("Store A"))
            );
        }
    }
    #[test]
    fn large_book_keeps_current_wallet_and_filters_past_the_first_page() {
        let mut rt = runtime();
        rt.update(|a,_|{
            let rows=(0..1000).map(|i|json!({"id":format!("w{i}"),"kind":"descriptor","label":format!("Account {i}")})).collect();
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"]=serde_json::Value::Array(rows);
            a.navigate("/connections/w999");
        });
        rt.frame(1. / 60.);
        let has = |key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
        assert!(has("wt-more") && has("wt-single-999"));
        assert!(!has("wt-single-900") && has("wt-active"));
        rt.update(|a, _| a.wallets.tree.search = Some(TextEdit::new("account 900")));
        rt.frame(1. / 60.);
        assert!(rt.find("wt-single-900").is_some() && rt.find("wt-more").is_none());
    }
}
