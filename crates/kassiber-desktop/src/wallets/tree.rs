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

const PAGE: usize = 80;

#[derive(Default)]
pub(super) struct State {
    expanded: BTreeSet<String>,
    collapsed: BTreeSet<String>,
    preferred: BTreeMap<String, String>,
    search: TextEdit,
    extra: usize,
}

pub(crate) fn area(a: &App) -> bool {
    !a.locked && (a.route.path() == "/connections" || a.route.path().starts_with("/connections/"))
}

pub(crate) fn allowed(a: &App) -> bool {
    area(a) && !a.prefs.hide_sensitive() && a.onboarding.import_root_error.is_none()
}

pub(super) fn title(a: &App, tk: &Tk, name: String, font: rune::TextStyle) -> El {
    let open = a.shell.popup == Some(crate::shell::Popup::Wallets);
    if !allowed(a) {
        return crate::ui::oneline::revealed(name, crate::ui::oneline::Cut::Middle)
            .font(font)
            .color(tk.fg)
            .role("heading")
            .level(1)
            .shrink();
    }
    let hint = t(if open {
        "connections:workspace.hideList"
    } else {
        "connections:workspace.showList"
    });
    crate::shell::context_title(tk, "wt-toggle", &name, font, open)
        .label(format!("{name} · {hint}"))
        .help(hint)
        .on_press(|a: &mut App, tx: &mut rune::Tx| {
            toggle(a);
            if a.shell.popup == Some(crate::shell::Popup::Wallets) {
                tx.focus("wt-query-field", false);
                tx.scroll_to_instant("wt-scroll", 0., 0.);
            }
        })
}

pub(crate) fn toggle(a: &mut App) {
    if allowed(a) {
        a.wallets.tree.search = TextEdit::default();
        a.wallets.tree.search.focused = true;
        a.wallets.tree.extra = 0;
        a.shell.toggle(crate::shell::Popup::Wallets);
    }
}

pub(super) fn dismiss(a: &mut App) {
    if a.shell.popup == Some(crate::shell::Popup::Wallets) {
        a.shell.popup = None;
        a.wallets.tree.search = TextEdit::default();
    }
}

pub(crate) fn mount(a: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) {
    if allowed(a) && a.shell.popup == Some(crate::shell::Popup::Wallets) {
        crate::shell::mount_popup_as(
            tk,
            layer,
            "wt-list",
            "wt-toggle",
            rune_kit::Placement::BottomStart,
            col().min_h(0.).child(view(a, cx, tk)),
            true,
        );
    }
}

pub(super) fn poll(a: &mut App) {
    if !allowed(a) {
        dismiss(a);
        a.wallets.tree = State::default();
    } else if a.shell.popup != Some(crate::shell::Popup::Wallets)
        && (a.wallets.tree.search.focused || !a.wallets.tree.search.text.is_empty())
    {
        a.wallets.tree.search = TextEdit::default();
    }
}

pub(super) fn open(a: &mut App, id: &str, parent: Option<&str>) {
    dismiss(a);
    let state = &mut a.wallets.tree;
    state.search = TextEdit::default();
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

pub(super) fn matches(c: &Conn, group: &str, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let fields = [
        group,
        &c.label,
        &c.type_label(),
        c.network.as_deref().unwrap_or_default(),
        c.chain.as_deref().unwrap_or_default(),
        &c.kind,
        c.asset_label(),
    ]
    .map(str::to_lowercase);
    q.split_whitespace()
        .all(|word| fields.iter().any(|v| v.contains(word)))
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
        .h(tk.r(2.))
        .child(ic(glyph, tk.r(0.88), ink))
        .child(
            text(name)
                .font(tk.tsm(if active { 600. } else { 450. }))
                .color(ink)
                .grow(1.)
                .truncate(),
        )
        .children(active.then(|| ic(&I::CHECK, tk.r(0.9), ink)))
}

type Jump = Box<dyn Fn(&mut App, &mut rune::Tx)>;

/// Bind Enter in the search field to the same action as the first matching row.
#[derive(Default)]
pub(super) struct FirstMatch {
    jump: Option<Jump>,
}

impl FirstMatch {
    pub(super) fn bind(
        &mut self,
        row: El,
        run: impl Fn(&mut App, &mut rune::Tx) + Clone + 'static,
    ) -> El {
        if self.jump.is_none() {
            self.jump = Some(Box::new(run.clone()));
        }
        row.on_press(run)
    }
}

fn node_menu(a: &App, tk: &Tk, q: &str, first: &mut FirstMatch) -> Vec<El> {
    node::Tab::ALL
        .into_iter()
        .filter_map(|tab| {
            let name = t(&format!("connections:node.tabs.{}", tab.key()));
            if !name.to_lowercase().contains(q) {
                return None;
            }
            use node::Tab::*;
            let icon = match tab {
                Overview => &I::LAYOUT_DASHBOARD,
                Channels => &I::NETWORK,
                Activity => &I::HISTORY,
                Profitability => &I::CHART_LINE,
                Accounting => &I::BOOK_OPEN,
            };
            Some(first.bind(
                link(
                    tk,
                    format!("node-tab-{}", tab.key()),
                    icon,
                    name,
                    tab == a.wallets.node.tab,
                ),
                move |a: &mut App, tx: &mut rune::Tx| {
                    dismiss(a);
                    a.wallets.node.tab = tab;
                    a.wallets.node.open_channel = None;
                    tx.scroll_to_instant("app-main", 0., 0.);
                },
            ))
        })
        .collect()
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
    tk: &Tk,
    badge: El,
    key: String,
    c: &Conn,
    membership: (Option<&str>, bool),
    first: &mut FirstMatch,
) -> El {
    let (group, active) = membership;
    let id = c.id.clone();
    let parent = group.map(str::to_owned);
    let block_key = format!("{key}-block");
    let item = first
        .bind(
            line(tk, key, &c.label, active),
            move |a: &mut App, tx: &mut rune::Tx| {
                open(a, &id, parent.as_deref());
                tx.scroll_to_instant("app-main", 0., 0.);
            },
        )
        .child(badge)
        .child(label(tk, &c.label, active))
        .children(detail::picker_balance(a, c).map(|amount| {
            text(amount)
                .font(tk.txs(500.).features("'tnum' 1"))
                .color(tk.sidebar_muted_fg)
        }));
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
    let block = col().w_full().child(
        item.label(help.clone())
            .help(help)
            .help_side(rune::Side::Right),
    );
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
                    a.wallets.tree.search = TextEdit::default();
                    dismiss(a);
                    a.wallets.tree.collapsed.remove(&id);
                    accounts::open(a, &id)
                }),
        )
}

fn view(a: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let state = &a.wallets.tree;
    let search = t("connections:workspace.search");
    let title = t("connections:workspace.tree");
    let mut first = FirstMatch::default();
    let account = accounts::route(a);
    let id = super::route_id(a).unwrap_or_default();
    let all = t("connections:workspace.all");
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
    let q = state.search.text.trim().to_lowercase();
    let current_wallet = rows.iter().find(|c| c.id == id && !c.is_backend());
    let views = match current_wallet {
        Some(c) if c.is_node() && node::node_value(a, c).is_some() => {
            node_menu(a, tk, &q, &mut first)
        }
        Some(c) if !c.is_node() => detail::tree_menu(a, tk, c, &q, &mut first),
        _ => vec![],
    };
    let section = |name: String| {
        text(name)
            .font(tk.txs(600.))
            .color(tk.muted_fg)
            .px(tk.r(0.5))
            .py(tk.r(0.35))
            .truncate_middle()
    };
    let has_views = !views.is_empty();
    let mut body = col()
        .key("wt-scroll")
        .w_full()
        .shrink()
        .min_h(0.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .pt(tk.r(0.4))
        .gap(tk.r(0.12));
    if has_views {
        body = body.children(views);
    }
    let mut wallets = col().w_full().gap(tk.r(0.12));
    let limit = PAGE + state.extra;
    let mut count = 0;
    for (i, g) in branches.iter().enumerate() {
        let selected = current == Some(&g.key);
        let home = account == Some(&g.key);
        let children: Vec<_> = g
            .wallets
            .iter()
            .filter(|c| matches(c, &g.name, &q))
            .collect();
        if children.is_empty() {
            continue;
        }
        count += 1;
        if count > limit && !selected && !home {
            continue;
        }
        let expanded = state.expanded.contains(&g.key)
            || !q.is_empty()
            || ((selected || home) && !state.collapsed.contains(&g.key));
        wallets = wallets.child(heading(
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
                        tk,
                        logo(a, cx, tk, c),
                        format!("wt-child-{i}-{j}"),
                        c,
                        (Some(&g.key), active),
                        &mut first,
                    ));
                }
            }
            wallets = wallets.child(items);
        }
    }
    for (i, c) in singles
        .iter()
        .enumerate()
        .filter(|(_, c)| (c.id != id || !q.is_empty()) && matches(c, "", &q))
    {
        count += 1;
        if count <= limit || c.id == id {
            wallets = wallets.child(leaf(
                a,
                tk,
                logo(a, cx, tk, c),
                format!("wt-single-{i}"),
                c,
                (None, c.id == id),
                &mut first,
            ));
        }
    }
    let show_all = all.to_lowercase().contains(&q);
    if count > 0 {
        if has_views {
            body = body.child(crate::shell::menu_sep(tk));
        }
        body = body.child(section(title.clone())).child(wallets);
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
    } else if count == 0 && !has_views && !show_all && !q.is_empty() {
        body = body.child(
            text(t("connections:workspace.noMatches"))
                .font(tk.tsm(450.))
                .color(tk.muted_fg)
                .wrap()
                .padding(tk.r(0.45)),
        );
    }
    let all_link = show_all.then(|| {
        first.bind(
            line(tk, "wt-all".into(), &all, false)
                .child(ic(&I::WALLET_CARDS, tk.r(1.06), tk.sidebar_fg))
                .child(label(tk, &all, false)),
            |a, tx| {
                dismiss(a);
                a.navigate("/connections");
                tx.scroll_to_instant("app-main", 0., 0.);
            },
        )
    });
    let input = rune_kit::TextInput::new(&state.search)
        .placeholder(search.clone())
        .label(search)
        .leading_icon(&I::SEARCH)
        .plain()
        .height(tk.r(2.4))
        .text_style(tk.tsm(400.))
        .on_edit(|a: &mut App| &mut a.wallets.tree.search)
        .on_change(|a: &mut App, _| a.wallets.tree.extra = 0)
        .on_key(move |a: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            if ev.key == rune::Key::Escape {
                dismiss(a);
                true
            } else if ev.key == rune::Key::Enter
                && !a.wallets.tree.search.text.trim().is_empty()
                && let Some(jump) = &first.jump
            {
                jump(a, tx);
                true
            } else {
                false
            }
        })
        .build(&crate::ui::fields::form_kit(tk))
        .key("wt-query-field")
        .min_w(0.)
        .grow(1.);
    let header = row().w_full().center_y().child(input).child(
        icon_button(
            tk,
            "wt-close",
            Variant::Ghost,
            tk.r(1.75),
            &I::X,
            tk.r(0.95),
            t("connections:workspace.hideList"),
        )
        .on_press(dismiss),
    );
    let pane = col()
        .key("wt-nav")
        .role("navigation")
        .label(title)
        .w(tk.r(20.))
        .max_h((crate::shell::window_h(a) - tk.r(7.)).clamp(tk.r(8.), tk.r(33.)))
        .min_h(0.)
        .px(tk.r(0.5))
        .py(tk.r(0.38))
        .child(header)
        .child(rune::el().w_full().h(1.).fill(tk.border));
    pane.child(body)
        .children(show_all.then(|| crate::shell::menu_sep(tk)))
        .children(all_link)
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
        let mut root = row()
            .key("sh-root")
            .w_full()
            .h_full()
            .child(crate::shell::sidebar::view(
                a,
                cx,
                &a.tk(),
                false,
                &mut Vec::new(),
            ));
        if allowed(a) {
            root = root.child(view(a, cx, &a.tk()));
        }
        rune_kit::root(root, Vec::new())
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
        assert!(rt.find(key).is_some(), "missing control {key}");
        rt.click(key);
        rt.settle_all();
        rt.frame(1. / 60.);
    }

    fn navigation(size: (f32, f32)) -> rune::Runtime<App> {
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet-navigation",
            size,
            book,
            |a, cx| {
                let mut layer = Vec::new();
                let tk = a.tk();
                let page = super::super::view(a, cx, &tk, &mut layer);
                let frame = crate::shell::view(a, cx, &tk, page, &mut layer);
                rune_kit::root(frame, layer)
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = size.0;
        rt.state.shell.window_h = size.1;
        rt.frame(1. / 60.);
        rt.settle_all();
        rt.frame(1. / 60.);
        rt
    }

    fn rect(rt: &rune::Runtime<App>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    }

    #[test]
    fn wallet_navigation_floats_over_the_same_page_at_every_width() {
        for size in [(1440., 900.), (960., 780.)] {
            let mut rt = navigation(size);
            assert!(
                rt.find("wt-nav").is_none()
                    && rt.find("wd-view").is_none()
                    && rt.find("wt-toggle").is_some()
            );
            let before = rect(&rt, "app-main");
            let book = rect(&rt, "sh-book-crumb");
            assert!((book[0] + book[2] / 2. - size.0 / 2.).abs() < 1.);
            press(&mut rt, "wt-toggle");
            assert_eq!(rect(&rt, "app-main"), before);
            assert!(rect(&rt, "wt-nav")[3] > 100.);
            press(&mut rt, "wd-tab-transactions");
            assert!(rt.find("wt-nav").is_none());
            assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Transactions);
            press(&mut rt, "wt-toggle");
            press(&mut rt, "wd-tab-details");
            assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Details);
            press(&mut rt, "sh-toggle-nav");
            assert_eq!(rect(&rt, "sh-book-crumb"), book);
            assert!(rt.find("sh-nav/transactions").is_some() && rt.find("wt-nav").is_none());
            assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Details);
            press(&mut rt, "wt-toggle");
            press(&mut rt, "wt-all");
            assert!(rt.find("wt-nav").is_none());
            assert_eq!(rt.state.route.path(), "/connections");
            assert!(rt.find("wt-toggle").is_none());
            assert!(rt.find("wallets-search").is_some());
            press(&mut rt, "sh-nav/transactions");
            assert!(rt.find("wt-toggle").is_none());
        }
    }

    #[test]
    fn title_search_accepts_views_and_wallets_and_preserves_privacy() {
        let mut rt = navigation((1120., 800.));
        let type_key = |rt: &mut rune::Runtime<App>, key| {
            rt.key(rune::KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
        };
        press(&mut rt, "wt-toggle");
        type_key(
            &mut rt,
            rune::Key::Text(t("connections:detail.tabs.details")),
        );
        assert!(rt.find("wd-tab-details").is_some() && rt.find("wd-tab-overview").is_none());
        type_key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Details);
        press(&mut rt, "wt-toggle");
        type_key(&mut rt, rune::Key::Text("spenden".into()));
        assert!(rt.find("wt-single-0").is_some() && rt.find("wd-tab-details").is_none());
        type_key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.route.path(), "/connections/single");
        rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
        rt.frame(1. / 60.);
        assert!(rt.find("wt-toggle").is_none());
        press(&mut rt, "wd-view");
        assert!(rt.find("wd-view-details").is_some() && rt.find("wt-nav").is_none());
    }

    #[test]
    fn list_search_keeps_network_and_keyboard_navigation_without_a_second_picker() {
        let mut rt = navigation((1120., 800.));
        press(&mut rt, "wt-toggle");
        press(&mut rt, "wt-all");
        press(&mut rt, "wallets-search");
        for key in [rune::Key::Text("treas signet".into()), rune::Key::Enter] {
            assert_eq!(rt.state.route.path(), "/connections");
            if key == rune::Key::Enter {
                assert_eq!(rt.state.wallets.list.query.text, "treas signet");
                assert!(rt.find("wallets-row-w").is_some());
            }
            rt.key(rune::KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(1. / 60.);
            rt.settle_all();
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.state.route.path(), "/connections/w");
    }

    #[test]
    fn docked_chat_and_wallet_keep_their_space_while_switching() {
        let mut rt = navigation((1120., 780.));
        rt.update(|a, _| {
            a.prefs.ai_features = true;
            a.prefs.nav_collapsed = true;
            a.detail.width = 600.;
            crate::assistant::open_panel(a);
        });
        rt.frame(1. / 60.);
        rt.settle_all();
        rt.frame(1. / 60.);
        let page = rect(&rt, "app-main");
        let chat = rect(&rt, "asst-panel");
        assert!(rt.find("wd-switch").is_none());
        assert!(rt.find("wd-view").is_none());
        let book = rect(&rt, "sh-book-crumb");
        for choice in ["wd-tab-transactions", "wt-close"] {
            press(&mut rt, "wt-toggle");
            assert_eq!(rect(&rt, "app-main"), page);
            assert_eq!(rect(&rt, "asst-panel"), chat);
            let [x, y, w, h] = rect(&rt, "wt-nav");
            assert!(
                x + w <= chat[0] + 1. && y + h <= 780.,
                "wallet menu at {x} {y} {w} {h} beside {chat:?}"
            );
            press(&mut rt, choice);
            assert!(rt.find("wt-nav").is_none());
            assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Transactions);
            assert_eq!(rect(&rt, "sh-book-crumb"), book);
        }
        press(&mut rt, "wt-toggle");
        press(&mut rt, "wt-single-0");
        assert!(rt.find("wt-nav").is_none());
        assert_eq!(rt.state.route.path(), "/connections/single");
        assert!(crate::assistant::assistant_in_view(&rt.state));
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
        let bar = crate::shell::titlebar::view(a, &a.tk(), cx.chrome_insets(), false, &mut layer);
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
        assert!(rt.find("sh-theme").is_none());
        press(&mut rt, "sh-more");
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
        press(&mut rt, "sh-more");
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
            press(&mut rt, "sh-more");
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
        assert!(rect(&rt, "wd-tab-overview")[1] < rect(&rt, "wt-group-0")[1]);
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
    fn picker_filters_duplicate_names_by_network_and_masks_balances() {
        let mut a = book();
        let mut c = Conn {
            label: "Treasury".into(),
            kind: "descriptor".into(),
            network: Some("regtest".into()),
            balance: 0.125,
            ..Default::default()
        };
        assert!(matches(&c, "Store A", "regtest  treas store"));
        c.network = Some("signet".into());
        assert!(!matches(&c, "Store A", "regtest  treas store"));
        assert_eq!(
            detail::picker_balance(&a, &c).as_deref(),
            Some("₿ 0.12500000")
        );
        for privacy in [Privacy::HideAmounts, Privacy::HideAll] {
            a.prefs.privacy = privacy;
            assert!(detail::picker_balance(&a, &c).is_none());
        }
    }

    #[test]
    fn local_search_finds_collapsed_members_and_hides_with_privacy() {
        let mut rt = runtime();
        assert!(rt.find("wt-query-field").is_some());
        rt.update(|a, _| a.wallets.tree.search = TextEdit::new("  LEDGER  "));
        rt.frame(1. / 60.);
        assert!(rt.find("wt-child-1-0").is_some() && rt.find("wt-group-0").is_none());
        press(&mut rt, "wt-child-1-0");
        assert_eq!(rt.state.route.path(), "/connections/ledger");
        assert!(rt.state.wallets.tree.search.text.is_empty());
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
    fn large_book_puts_current_views_first_and_filters_past_the_first_page() {
        let mut rt = runtime();
        rt.update(|a,_|{
            let rows=(0..1000).map(|i|json!({"id":format!("w{i}"),"kind":"descriptor","label":format!("Account {i}")})).collect();
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"]=serde_json::Value::Array(rows);
            a.navigate("/connections/w999");
        });
        rt.frame(1. / 60.);
        let has = |key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
        assert!(has("wt-more") && !has("wt-single-999"));
        assert!(!has("wt-single-900") && has("wd-tab-overview"));
        rt.update(|a, _| a.wallets.tree.search = TextEdit::new("account 900"));
        rt.frame(1. / 60.);
        assert!(rt.find("wt-single-900").is_some() && rt.find("wt-more").is_none());
    }
}
