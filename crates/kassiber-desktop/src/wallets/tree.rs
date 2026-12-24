//! Book-local wallet navigation. Membership is presentation only. Every leaf
//! routes to a real connection, even when two stores settle to the same one.
use super::{
    account_groups, common,
    conn::{self, Conn},
    detail, groups,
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
    search_collapsed: BTreeSet<String>,
    preferred: BTreeMap<String, String>,
    search: TextEdit,
    extra: usize,
    popup_search: bool,
}

fn allowed(a: &App) -> bool {
    !a.locked
        && !detail::switching_book(a)
        && !a.prefs.hide_sensitive()
        && a.onboarding.identity.is_some()
        && a.onboarding.import_root_error.is_none()
}

fn current(a: &App) -> Option<Conn> {
    if !allowed(a) {
        return None;
    }
    conn::find(a, &super::route_id(a)?).filter(|c| !c.is_backend())
}

pub(super) fn visible(a: &App) -> bool {
    allowed(a) && (account_groups::current(a).is_some() || current(a).is_some())
}

fn toggle(a: &mut App) {
    if visible(a) {
        a.wallets.tree.search = TextEdit::default();
        a.wallets.tree.search.focused = true;
        a.wallets.tree.popup_search = true;
        a.wallets.tree.extra = 0;
        a.shell.toggle(crate::shell::Popup::Wallets);
    }
}

fn dismiss(a: &mut App) {
    if a.shell.popup == Some(crate::shell::Popup::Wallets) {
        a.shell.popup = None;
    }
    a.wallets.tree.search = TextEdit::default();
    a.wallets.tree.extra = 0;
    a.wallets.tree.search_collapsed.clear();
    a.wallets.tree.popup_search = false;
}

pub(super) fn poll(a: &mut App) {
    if !visible(a) {
        if a.shell.popup == Some(crate::shell::Popup::Wallets) {
            a.shell.popup = None;
        }
        a.wallets.tree = State::default();
    } else if a.wallets.tree.popup_search
        && (a.shell.popup != Some(crate::shell::Popup::Wallets)
            || !crate::shell::folded_for(a, crate::shell::narrow_now(a))
            || !can_switch(a))
    {
        // A resize can replace the popup trigger with the inline wallet list.
        dismiss(a);
    }
}

pub(super) fn open(a: &mut App, id: &str, parent: Option<&str>, keep_open: Option<String>) {
    if !visible(a) || a.wallets.account_groups.editing() {
        return;
    }
    let from = current(a);
    let Some(to) = conn::find(a, id).filter(|c| !c.is_backend()) else {
        return;
    };
    if a.wallets.tree.popup_search {
        dismiss(a);
    }
    let state = &mut a.wallets.tree;
    state.expanded.extend(keep_open);
    if let Some(key) = parent {
        state.collapsed.remove(key);
        state.preferred.insert(id.to_owned(), key.to_owned());
        state.expanded.insert(key.to_owned());
    }
    if from.as_ref().is_some_and(|c| c.id == id) {
        return;
    }
    // Carry only the selected tab. Bind fresh detail reads to the new wallet
    // before the next frame, without opening a sync or a live node request.
    let tab = from
        .as_ref()
        .filter(|c| !c.is_node())
        .map(|c| a.wallets.detail.tab.for_connection(c));
    let node_tab = a.wallets.node.tab;
    a.navigate(&format!("/connections/{id}"));
    if super::route_id(a).as_deref() != Some(id) {
        return;
    }
    if to.is_node() {
        super::node::switch(
            a,
            id,
            if from.as_ref().is_some_and(Conn::is_node) {
                node_tab
            } else {
                Default::default()
            },
        );
    } else {
        detail::load(a, &to);
        if let Some(tab) = tab {
            detail::select_tab(a, tab);
        }
    }
}

struct Branch<'a> {
    store: &'a groups::Group,
    name: String,
    hint: String,
    wallets: Vec<&'a Conn>,
}

fn branches<'a>(
    rows: &'a [Conn],
    stores: &'a [groups::Group],
    multi: bool,
) -> (Vec<Branch<'a>>, Vec<&'a Conn>) {
    if stores.is_empty() {
        return (
            Vec::new(),
            rows.iter().filter(|c| !c.is_backend()).collect(),
        );
    }
    let by_id: BTreeMap<_, _> = rows
        .iter()
        .filter(|c| !c.is_backend())
        .map(|c| (c.id.as_str(), c))
        .collect();
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    let mut names = BTreeMap::new();
    if multi {
        for g in stores {
            *names.entry(g.name()).or_insert(0) += 1;
        }
    }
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
        let short = g.name();
        let mut name = short.clone();
        if multi {
            name.push_str(&format!(" · {}", g.backend));
        }
        out.push(Branch {
            store: g,
            name: if names.get(&short).is_some_and(|n| *n > 1) {
                name.clone()
            } else {
                short
            },
            hint: name,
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
        .map(|g| g.store.key.as_str());
    let first = matches.next()?;
    Some(
        matches
            .find(|k| state.preferred.get(id).is_some_and(|v| v == k))
            .unwrap_or(first),
    )
}

pub(super) fn matches(c: &Conn, store_fields: &[String], q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let fields = [
        &c.label,
        &c.type_label(),
        c.network.as_deref().unwrap_or_default(),
        c.chain.as_deref().unwrap_or_default(),
        &c.kind,
        c.source_format.as_deref().unwrap_or_default(),
        &conn::category_display(c.category_label()),
        c.asset_label(),
    ]
    .map(str::to_lowercase);
    matches_terms(store_fields, &fields, q)
}

pub(super) fn matches_terms(store_fields: &[String], fields: &[String], q: &str) -> bool {
    q.split_whitespace()
        .all(|word| fields.iter().chain(store_fields).any(|v| v.contains(word)))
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
            tk.chart_btc.alpha(0.13)
        } else {
            Color::TRANSPARENT
        })
        .hover(tk.row_hover)
        .focus_highlight(tk.row_hover)
        .role("link")
        .label(name.to_owned())
        .focusable(true)
}

fn label(tk: &Tk, name: &str, active: bool) -> El {
    text(name.to_owned())
        .font(tk.tsm(if active { 600. } else { 480. }))
        .color(if active { tk.chart_btc } else { tk.sidebar_fg })
        .grow(1.)
        .min_w(0.)
        .truncate_middle()
}

type Jump = Box<dyn Fn(&mut App, &mut rune::Tx)>;

/// Bind Enter in the search field to the same action as the first matching row.
#[derive(Default)]
struct FirstMatch {
    jump: Option<Jump>,
    keep_open: Option<String>,
}

impl FirstMatch {
    fn bind(&mut self, row: El, run: impl Fn(&mut App, &mut rune::Tx) + Clone + 'static) -> El {
        if self.jump.is_none() {
            self.jump = Some(Box::new(run.clone()));
        }
        row.on_press(run)
    }
}

fn logo(a: &App, cx: &Cx<App>, tk: &Tk, c: &Conn) -> El {
    let size = tk.r(1.1);
    if let Some(icon) = super::icon::badge(a, tk, c, size) {
        return icon;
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
    let keep_open = first.keep_open.clone();
    let item = first
        .bind(
            line(tk, key, &c.label, active),
            move |a: &mut App, tx: &mut rune::Tx| {
                open(a, &id, parent.as_deref(), keep_open.clone());
                tx.scroll_to_instant("app-main", 0., 0.);
            },
        )
        .child(badge)
        .child(label(tk, &c.label, active))
        .children(
            c.deprecated
                .then(|| ic(&I::FILE_ARCHIVE, tk.r(0.85), tk.sidebar_muted_fg)),
        );
    let mut help = format!("{} · {}", c.label, c.type_label());
    if let Some(network) = &c.network {
        help.push_str(&format!(" · {network}"));
    }
    let help = if c.deprecated {
        format!("{help} · {}", t("connections:detail.deprecatedBadge"))
    } else {
        help
    };
    item.label(help.clone())
        .help(help)
        .help_side(rune::Side::Right)
}

fn heading(tk: &Tk, g: &Branch, expanded: bool, active: bool) -> El {
    let key = g.store.key.clone();
    let glyph = if expanded {
        &I::CHEVRON_DOWN
    } else {
        &I::CHEVRON_RIGHT
    };
    let count = tc("connections:table.wallets", g.wallets.len(), &[]);
    let hint = format!("{} · {count}", g.hint);
    let toggle = move |a: &mut App| {
        let state = &mut a.wallets.tree;
        if !state.search.text.trim().is_empty() {
            if expanded {
                state.search_collapsed.insert(key.clone());
            } else {
                state.search_collapsed.remove(&key);
            }
        } else if expanded {
            state.expanded.remove(&key);
            state.collapsed.insert(key.clone());
        } else {
            state.expanded.insert(key.clone());
            state.collapsed.remove(&key);
        }
    };
    let item = line(tk, format!("wt-group-{}", g.store.key), &g.name, active)
        .label(hint.clone())
        .help(hint)
        .child(ic(glyph, tk.r(0.95), tk.sidebar_muted_fg))
        .child(label(tk, &g.name, active).font(tk.tsm(600.)))
        .child(
            text(g.wallets.len().to_string())
                .key(format!("wt-count-{}", g.store.key))
                .font(tk.txs(500.).features("'tnum' 1"))
                .color(tk.sidebar_muted_fg),
        );
    item.role("button").expanded(expanded).on_press(toggle)
}

fn can_switch(a: &App) -> bool {
    conn::cached_all(a)
        .iter()
        .filter(|c| !c.is_backend())
        .nth(1)
        .is_some()
}

/// A large wallet list owns the visible search in the expanded sidebar.
pub(crate) fn inline_filter(a: &App) -> bool {
    !a.wallets.tree.search.text.trim().is_empty()
        || conn::cached_all(a)
            .iter()
            .filter(|c| !c.is_backend())
            .nth(3)
            .is_some()
}

pub(crate) fn sidebar(
    a: &App,
    cx: &Cx<App>,
    tk: &Tk,
    compact: bool,
    layer: &mut Vec<El>,
) -> Option<El> {
    if !visible(a) {
        return None;
    }
    let wallet = current(a);
    let open = a.shell.popup == Some(crate::shell::Popup::Wallets);
    let back = crate::shell::sidebar::nav_button(
        tk,
        "wt-back".into(),
        &I::ARROW_LEFT,
        &t("connections:sidebar.all"),
        false,
        compact,
        false,
    )
    .on_press(|a: &mut App, tx: &mut rune::Tx| {
        dismiss(a);
        a.navigate("/connections");
        tx.scroll_to_instant("app-main", 0., 0.);
    });
    // Never fade wallet names across scopes.
    let pane = col()
        .key("wt-nav")
        .instant_changes()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(tk.r(0.5))
        .pt(tk.r(0.25))
        .gap(tk.r(0.15))
        .child(back.mb(tk.r(0.45)))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    if compact {
        let header = row().key("wt-heading").w_full().h(tk.r(2.)).center_y();
        let hint = format!(
            "{} · {}",
            wallet
                .as_ref()
                .map(|w| w.label.as_str())
                .or_else(|| account_groups::current(a).map(|g| g.label.as_str()))
                .unwrap_or_default(),
            t("connections:sidebar.switchWallet")
        );
        let mut switch = header.justify_center().child(wallet.as_ref().map_or_else(
            || ic(&I::WALLET_CARDS, tk.r(1.1), tk.sidebar_fg),
            |w| logo(a, cx, tk, w),
        ));
        if can_switch(a) {
            switch = switch
                .key("wt-toggle")
                .radius(tk.r(0.4))
                .hover(tk.row_hover)
                .role("button")
                .focusable(true)
                .expanded(open)
                .label(hint.clone())
                .help(hint)
                .help_side(rune::Side::Right)
                .on_press(|a: &mut App, tx: &mut rune::Tx| {
                    toggle(a);
                    tx.focus("wt-query-field", false);
                    tx.scroll_to_instant("wt-scroll", 0., 0.);
                });
        }

        if open && can_switch(a) {
            crate::shell::mount_popup_as(
                tk,
                layer,
                "wt-list",
                "wt-toggle",
                rune_kit::Placement::RightStart,
                col().min_h(0.).child(wallet_list(a, cx, tk, true)),
                true,
            );
        }
        Some(pane.child(switch))
    } else {
        Some(pane.child(wallet_list(a, cx, tk, false)))
    }
}

fn wallet_list(a: &App, cx: &Cx<App>, tk: &Tk, popup: bool) -> El {
    let state = &a.wallets.tree;
    let search = t("connections:manage.searchWallets");
    let title = t("connections:dashboard.eyebrow");
    let id = super::route_id(a).unwrap_or_default();
    let rows = conn::cached_all(a);
    // Keep the last committed headings and focus keys even if a refresh fails.
    // Book resets clear the groups. Only wallets in the current snapshot can open.
    let data = a.wallets.list.groups();
    let stores = data.map(groups::parse).unwrap_or_default();
    let (branches, singles) = branches(
        &rows,
        &stores,
        data.is_some_and(|v| groups::backend_count(v) > 1),
    );
    let current = parent(&branches, &id, state);
    let mut first = FirstMatch {
        keep_open: current
            .filter(|k| !state.collapsed.contains(*k))
            .map(str::to_owned),
        jump: None,
    };
    let q = state.search.text.trim().to_lowercase();
    let section = |name: String| {
        text(name)
            .font(tk.txs(600.))
            .color(tk.muted_fg)
            .px(tk.r(0.5))
            .py(tk.r(0.35))
            .truncate_middle()
    };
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
    let mut wallets = col().w_full().gap(tk.r(0.12));
    let limit = PAGE + state.extra;
    let mut count = 0;
    let mut shops = false;
    for g in &branches {
        let key = &g.store.key;
        let selected = current == Some(key);
        let fields = if q.is_empty() {
            Default::default()
        } else {
            g.store.search_fields(a)
        };
        let children: Vec<_> = g
            .wallets
            .iter()
            .filter(|c| matches(c, &fields, &q))
            .collect();
        if children.is_empty() {
            continue;
        }
        count += 1;
        if count > limit && !selected {
            continue;
        }
        let expanded = if q.is_empty() {
            state.expanded.contains(key) || (selected && !state.collapsed.contains(key))
        } else {
            !state.search_collapsed.contains(key)
        };
        if !shops {
            wallets = wallets.child(section(t("connections:sidebar.shops")));
            shops = true;
        }
        wallets = wallets.child(heading(tk, g, expanded, selected && !expanded));
        if expanded {
            let mut items = col()
                .key(format!("wt-items-{key}"))
                .w_full()
                .pl(tk.r(1.16))
                .gap(tk.r(0.08));
            for c in children {
                count += 1;
                let active = selected && c.id == id;
                if count <= limit || active {
                    items = items.child(leaf(
                        tk,
                        logo(a, cx, tk, c),
                        format!("wt-child-{}:{key}-{}", key.len(), c.id),
                        c,
                        (Some(key), active),
                        &mut first,
                    ));
                }
            }
            wallets = wallets.child(items);
        }
    }
    let by_id: BTreeMap<_, _> = rows
        .iter()
        .filter(|c| !c.is_backend())
        .map(|c| (c.id.as_str(), c))
        .collect();
    let mut grouped = BTreeSet::new();
    let mut grouped_title = false;
    for group in account_groups::groups(a) {
        let fields = [group.label.to_lowercase()];
        let children: Vec<_> = group
            .accounts
            .iter()
            .filter_map(|m| {
                let c = by_id.get(m.wallet.as_str())?;
                grouped.insert(c.id.as_str());
                matches(c, &fields, &q).then_some(*c)
            })
            .collect();
        if children.is_empty() {
            continue;
        }
        count += 1;
        let home = account_groups::route(a) == Some(group.group.as_str());
        let selected = home || children.iter().any(|c| c.id == id);
        if count > limit && !selected {
            continue;
        }
        if !grouped_title {
            wallets = wallets.child(section(t("connections:accountGroups.title")));
            grouped_title = true;
        }
        let group_id = group.group.clone();
        let heading = line(tk, format!("wt-accounts-{group_id}"), &group.label, home)
            .child(ic(&I::WALLET_CARDS, tk.r(1.), tk.sidebar_muted_fg))
            .child(label(tk, &group.label, home).font(tk.tsm(600.)))
            .child(
                text(group.accounts.len().to_string())
                    .font(tk.txs(500.))
                    .color(tk.sidebar_muted_fg),
            );
        let go = move |a: &mut App, tx: &mut rune::Tx| {
            if visible(a) {
                if a.wallets.tree.popup_search {
                    dismiss(a);
                }
                account_groups::open(a, &group_id);
                tx.scroll_to_instant("app-main", 0., 0.);
            }
        };
        wallets = wallets.child(if matches_terms(&fields, &[], &q) {
            first.bind(heading, go)
        } else {
            heading.on_press(go)
        });
        if selected || !q.is_empty() {
            let mut items = col().w_full().pl(tk.r(1.16)).gap(tk.r(0.08));
            for c in children {
                count += 1;
                if count <= limit || c.id == id {
                    items = items.child(leaf(
                        tk,
                        logo(a, cx, tk, c),
                        format!("wt-account-{}", c.id),
                        c,
                        (None, c.id == id),
                        &mut first,
                    ));
                }
            }
            wallets = wallets.child(items);
        }
    }
    let mut singles_title = shops || grouped_title;
    for c in singles
        .into_iter()
        .filter(|c| !grouped.contains(c.id.as_str()) && matches(c, &[], &q))
    {
        count += 1;
        if count <= limit || c.id == id {
            if singles_title {
                wallets = wallets.child(section(t("connections:sidebar.singles")));
                singles_title = false;
            }
            wallets = wallets.child(leaf(
                tk,
                logo(a, cx, tk, c),
                format!("wt-single-{}", c.id),
                c,
                (None, c.id == id),
                &mut first,
            ));
        }
    }
    if count > 0 {
        body = body.child(wallets);
    }
    if count > limit {
        body = body.child(
            crate::shell::sidebar::nav_button(
                tk,
                "wt-more".into(),
                &I::CHEVRON_DOWN,
                &t("connections:sidebar.more"),
                false,
                false,
                false,
            )
            .role("button")
            .on_press(|a: &mut App| a.wallets.tree.extra += PAGE),
        );
    } else if count == 0 && !q.is_empty() {
        body = body.child(
            text(t("chrome:shell.searchNoMatches"))
                .font(tk.tsm(450.))
                .color(tk.muted_fg)
                .wrap()
                .padding(tk.r(0.45)),
        );
    }
    let input = rune_kit::TextInput::new(&state.search)
        .plain()
        .height(tk.r(2.))
        .text_style(tk.tsm(500.))
        .on_edit(|a: &mut App| &mut a.wallets.tree.search)
        .on_change(|a: &mut App, tx: &mut rune::Tx| {
            a.wallets.tree.extra = 0;
            a.wallets.tree.search_collapsed.clear();
            tx.scroll_to_instant("wt-scroll", 0., 0.);
        })
        .placeholder(search.clone())
        .label(search)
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
        });
    let input = input
        .build(&tk.kit())
        .key("wt-query-field")
        .min_w(0.)
        .grow(1.);
    let mut field = row()
        .min_w(0.)
        .grow(1.)
        .center_y()
        .gap(tk.r(0.35))
        .px(tk.r(0.4))
        .radius(tk.r(0.375))
        .fill(tk.sidebar_control)
        .child(ic(&I::SEARCH, tk.r(0.95), tk.sidebar_muted_fg))
        .child(input);
    if !state.search.text.is_empty() {
        field = field.child(
            icon_button(
                tk,
                "wt-clear",
                Variant::Ghost,
                tk.r(1.25),
                &I::X,
                tk.r(0.875),
                t("connections:manage.clearSearch"),
            )
            .on_press(|a: &mut App, tx: &mut rune::Tx| {
                a.wallets.tree.search = TextEdit::default();
                a.wallets.tree.extra = 0;
                a.wallets.tree.search_collapsed.clear();
                tx.focus("wt-query-field", false);
                tx.scroll_to_instant("wt-scroll", 0., 0.);
            }),
        );
    }
    if !popup {
        let mut list = col().w_full().h(0.).grow(1.).min_h(tk.r(6.));
        if inline_filter(a) {
            list = list.child(
                row()
                    .w_full()
                    .center_y()
                    .mb(tk.r(0.25))
                    .gap(tk.r(0.3))
                    .child(field)
                    .child(
                        crate::shell::sidebar::search_shortcut(tk)
                            .key("wt-global-search")
                            .role("button")
                            .focusable(true)
                            .label(t("chrome:shell.searchLabel"))
                            .help(t("chrome:shell.searchLabel"))
                            .hover(tk.accent)
                            .on_press(|a: &mut App| a.shell.toggle(crate::shell::Popup::Search)),
                    ),
            );
        }
        return list.child(body.grow(1.));
    }
    let header = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.25))
        .child(field)
        .child(
            icon_button(
                tk,
                "wt-close",
                Variant::Ghost,
                tk.r(1.75),
                &I::X,
                tk.r(0.95),
                t("connections:sidebar.hideList"),
            )
            .on_press(dismiss),
        );
    let pane = col()
        .key("wt-picker")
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Reply, Route,
        tests::{answer, drop_answers, quiet_app},
    };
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

    fn press(rt: &mut rune::Runtime<App>, key: &str) {
        assert!(rt.find(key).is_some(), "missing control {key}");
        rt.click(key);
        rt.settle_all();
        rt.frame(1. / 60.);
    }

    fn navigation(size: (f32, f32)) -> rune::Runtime<App> {
        let mut spec = rune::AppSpec::new("wallet-navigation", size, book, |a, cx| {
            let mut layer = Vec::new();
            let tk = a.tk();
            let page = super::super::view(a, cx, &tk, &mut layer);
            let frame = crate::shell::view(a, cx, &tk, page, &mut layer);
            rune_kit::root(frame, layer)
        });
        spec.on_key = Some(crate::on_key);
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = size.0;
        rt.state.shell.window_h = size.1;
        rt.frame(1. / 60.);
        rt.settle_all();
        rt.frame(1. / 60.);
        rt
    }

    /// From the menu to the sidebar: initials are the only picture with a text to look for.
    #[test]
    fn a_picture_chosen_on_the_wallet_page_shows_there_and_in_the_sidebar() {
        let mut rt = navigation((1440., 900.));
        rt.update(|a, _| a.shell.book = Some("root|w|p".into()));
        let shown = |rt: &rune::Runtime<App>| {
            let initial = |e: &rune::ElementInfo| !e.exiting && e.text.as_deref() == Some("T");
            rt.elements().into_iter().filter(initial).count()
        };
        assert_eq!(shown(&rt), 0);
        for key in [
            "wd-more",
            "wd-menu-icon",
            "wd-icon-initials",
            "wd-icon-rose",
        ] {
            press(&mut rt, key);
        }
        press(&mut rt, "wd-icon-save");
        assert!(rt.find("wd-icon-save").is_none());
        assert!(shown(&rt) >= 2, "the page and the sidebar");

        press(&mut rt, "wd-more");
        press(&mut rt, "wd-menu-icon");
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        });
        rt.settle_all();
        rt.frame(1. / 60.);
        assert!(rt.find("wd-icon-save").is_none());

        rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
        rt.settle_all();
        rt.frame(1. / 60.);
        assert_eq!(shown(&rt), 0);
    }

    #[test]
    fn repeated_group_observations_stay_inline_and_never_search_by_account_name() {
        let mut rt = navigation((1440., 900.));
        rt.update(|a, _| {
            account_groups::grouped_book(a);
            account_groups::open(a, "g");
            account_groups::poll(a);
            let id = a.pending.iter()
                .find(|(_, (tag, _, _))| *tag == "wallets.groups.activity").unwrap().0.clone();
            drop_answers(a);
            let records = json!([
                {"id":"local-first","time":"2026-03-01","delta_msat":1000},
                {"id":"local-second","time":"2026-03-02","delta_msat":2000}
            ]);
            answer(a, &id, "ui.wallets.groups.activity", json!({
                "group":"g","version":"v","page":0,"total":2,"entries":[
                    {"txid":"ab".repeat(32),"observations":[{"wallet":"w","count":2,"records":records}]},
                    {"txid":"bc".repeat(32),"observations":[{"wallet":"w","count":2}]}
                ]
            }));
            a.pump();
            a.sent.clear();
        });
        rt.frame(1. / 60.);
        rt.settle_all();
        press(&mut rt, "accounts-tx-0");
        let tree = rt.accessibility_json().to_string();
        assert!(tree.contains("local-first") && tree.contains("local-second"));
        // A legacy response with only the count cannot offer a safe link.
        press(&mut rt, "accounts-tx-1");
        assert!(!rt.accessibility_json().to_string().contains("local-first"));
        assert_eq!(account_groups::route(&rt.state), Some("g"));
        assert!(rt.state.detail.open.is_none());
        assert!(
            rt.state
                .sent
                .iter()
                .all(|(kind, _)| !kind.starts_with("ui.transactions."))
        );
    }

    #[test]
    fn group_home_switch_account_and_back_keep_actions_on_real_wallets() {
        let mut rt = navigation((1440., 900.));
        rt.update(|a, _| {
            account_groups::grouped_book(a);
            a.sent.clear();
        });
        rt.frame(1. / 60.);
        rt.settle_all();
        press(&mut rt, "accounts-open-g");
        assert_eq!(account_groups::route(&rt.state), Some("g"));
        assert!(super::super::route_id(&rt.state).is_none());
        assert!(rt.find("wd-refresh").is_none());
        press(&mut rt, "accounts-child-w");
        assert_eq!(rt.state.wallets.detail.wallet, "w");
        press(&mut rt, "wd-tab-coins");
        press(&mut rt, "wt-account-b");
        assert_eq!(rt.state.wallets.detail.wallet, "b");
        assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Coins);
        press(&mut rt, "wd-back");
        assert_eq!(account_groups::route(&rt.state), Some("g"));
        press(&mut rt, "accounts-back");
        assert_eq!(rt.state.route.0, "/connections");
        for (kind, args) in &rt.state.sent {
            assert_ne!(args["wallet"], "g");
            assert!(
                !kind.contains("sync") && !kind.contains("descriptor"),
                "{kind}"
            );
        }
    }

    fn key(rt: &mut rune::Runtime<App>, key: rune::Key) {
        rt.key(rune::KeyEvent {
            key,
            mods: Default::default(),
        });
        rt.frame(1. / 60.);
        rt.settle_all();
        rt.frame(1. / 60.);
    }

    fn pending(a: &App) -> Vec<(String, String)> {
        a.pending
            .iter()
            .filter(|(_, (tag, _, _))| {
                matches!(
                    *tag,
                    "wallets.detail.txs"
                        | "wallets.detail.dash"
                        | "wallets.detail.history"
                        | "wallets.detail.utxos"
                        | "wallets.detail.imports"
                        | "wallets.sources.read"
                        | "wallets.list.groups"
                        | "wallets.checks.card"
                )
            })
            .map(|(id, (_, kind, _))| (id.clone(), kind.clone()))
            .collect()
    }

    fn deliver(a: &mut App, reads: &[(String, String)], wallet: &str) {
        drop_answers(a);
        for (id, kind) in reads {
            answer(
                a,
                id,
                kind,
                json!({
                    "wallet":wallet, "txs":[{"id":wallet}], "batches":[{"id":wallet}],
                    "filters":{"wallet":wallet,"interval":"month"},
                    "rows":[{"asset":"BTC","period_start":"2020-03-01","quantity":0.25}],
                    "sources":[{"wallet_id":wallet}]
                }),
            );
        }
        a.pump();
    }

    #[test]
    fn revision_invalidates_wallet_reads_before_the_next_poll() {
        let mut a = book();
        let first = conn::find(&a, "w").unwrap();
        detail::load(&mut a, &first);
        a.wallets.list.groups_generation = None;
        a.wallets.list.group_by_store = true;
        a.wallets.list.server = "east".into();
        super::super::list::poll(&mut a, &mut rune::Tx::default());
        let stale = pending(&a);
        assert_eq!(stale.len(), 8);
        let generation = a.book_generation;
        a.refresh_reads();
        let revision = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == "app.revision")
            .unwrap()
            .0
            .clone();
        drop_answers(&mut a);
        answer(&mut a, &revision, "status", json!({"revision":"new"}));
        a.pump();
        assert_eq!(a.book_generation, generation + 1);
        deliver(&mut a, &stale, "w");
        for (_, kind) in stale {
            assert!(a.read(&kind).is_none(), "pre-poll {kind} reached the cache");
        }
        assert!(a.wallets.detail.dash.loading() && a.wallets.sources.read.loading());
        assert!(a.wallets.list.group_by_store);
        assert_eq!(a.wallets.list.server, "east");
        super::super::list::poll(&mut a, &mut rune::Tx::default());
        detail::poll(&mut a, &mut rune::Tx::default());
        assert_eq!(pending(&a).len(), 8);
    }

    #[test]
    fn switching_and_refreshing_drop_superseded_wallet_reads() {
        let mut rt = navigation((1440., 960.));
        let a = &mut rt.state;
        let first = conn::find(a, "w").unwrap();
        detail::load(a, &first);
        detail::poll(a, &mut rune::Tx::default());
        for switching in [true, false] {
            let stale = pending(a);
            assert_eq!(stale.len(), 7);
            if switching {
                open(a, "single", None, None);
            } else {
                a.book_generation += 1;
            }
            detail::poll(a, &mut rune::Tx::default());
            deliver(a, &stale, if switching { "w" } else { "old" });
            assert_eq!(a.wallets.detail.wallet, "single");
            for (_, kind) in stale {
                assert!(a.read(&kind).is_none(), "stale {kind} reached the cache");
            }
            let d = &a.wallets.detail;
            assert!(d.dash.loading() && d.utxos.loading() && d.txs.loading());
            assert!(d.imports.is_empty() && a.wallets.sources.read.loading());
        }
        let fresh = pending(a);
        assert_eq!(fresh.len(), 7);
        rt.frame(1. / 60.);
        assert!(rt.find("wd-history-plot").is_none());
        assert!(rt.find("wd-tx-w").is_none() && rt.find("wd-tx-old").is_none());
        rt.update(|a, _| deliver(a, &fresh, "single"));
        let a = &rt.state;
        let d = &a.wallets.detail;
        assert_eq!(d.txs.ready().unwrap()[0]["id"], "single");
        assert_eq!(d.dash.ready().unwrap()["wallet"], "single");
        assert_eq!(d.utxos.ready().unwrap()["wallet"], "single");
        assert_eq!(d.imports[0]["id"], "single");
        assert_eq!(a.wallets.sources.read.ready().unwrap()["wallet"], "single");
        rt.frame(1. / 60.);
        for key in ["wd-tx-single", "wd-history-plot", "wd-history-current"] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(key)),
                "{key}"
            );
        }
    }

    #[test]
    fn german_wallet_types_are_visible_to_search_and_assistive_technology() {
        use crate::i18n::{Lang, lang, set_lang};
        let previous = lang();
        set_lang(Lang::De);
        let rt = navigation((1440., 960.));
        let wallet = conn::find(&rt.state, "single").unwrap();
        let elements = rt.elements();
        let row = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("wt-single-single"))
            .unwrap();
        let found =
            matches(&wallet, &[], "spenden adressliste") && matches(&wallet, &[], "address");
        set_lang(previous);
        assert_eq!(row.label.as_deref(), Some("Spenden · Adressliste"));
        assert_eq!(row.help, row.label);
        assert!(found);
    }

    #[test]
    fn grouped_wallet_keeps_keyboard_focus_through_a_book_refresh() {
        let mut rt = navigation((1440., 960.));
        let groups = rt.state.wallets.list.groups().unwrap().clone();
        let target = "wt-child-1:A-node";
        rt.update(|_, tx| tx.focus(target, true));
        rt.frame(0.);
        let focused = |rt: &rune::Runtime<App>| {
            rt.elements()
                .into_iter()
                .find(|e| e.focused)
                .and_then(|e| e.key)
        };
        assert_eq!(focused(&rt).as_deref(), Some(target));
        for failed in [true, false] {
            rt.update(|a, tx| {
                a.book_generation += 1;
                super::super::list::poll(a, tx);
                drop_answers(a);
            });
            rt.frame(1. / 60.);
            assert_eq!(focused(&rt).as_deref(), Some(target));
            rt.update(|a, _| {
                let (id, kind) = pending(a)
                    .into_iter()
                    .find(|(_, k)| k == "ui.sources.groups")
                    .unwrap();
                if failed {
                    crate::app::tests::answer_error(
                        a,
                        &id,
                        json!({"code":"busy","message":"Busy"}),
                    );
                } else {
                    answer(a, &id, &kind, groups.clone());
                }
                a.pump();
            });
            rt.frame(1. / 60.);
            assert_eq!(rt.state.wallets.list.groups_failed, failed);
            assert!(rt.find("wt-group-A").is_some());
            assert_eq!(focused(&rt).as_deref(), Some(target));
        }
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.route.path(), "/connections/node");
    }

    #[test]
    fn focus_follows_the_wallet_when_another_row_is_inserted() {
        let mut rt = navigation((1440., 960.));
        rt.update(|_, tx| tx.focus("wt-single-single", true));
        rt.frame(0.);
        rt.update(|a, _| {
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"id":"new","kind":"address","label":"New"}));
        });
        rt.frame(1. / 60.);
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.route.path(), "/connections/single");
    }

    #[test]
    fn back_to_the_same_wallet_restarts_interrupted_reads_once() {
        let mut a = book();
        let first = conn::find(&a, "w").unwrap();
        detail::load(&mut a, &first);
        open(&mut a, "node", None, None);
        a.go_back();
        assert_eq!(a.route.path(), "/connections/w");
        a.sent.clear();
        for _ in 0..2 {
            detail::poll(&mut a, &mut rune::Tx::default());
        }
        assert_eq!(
            a.sent
                .iter()
                .filter(|(kind, _)| kind == "ui.wallets.utxos")
                .count(),
            1
        );
    }

    #[test]
    fn switching_back_from_a_wallet_without_overview_keeps_transactions_visible() {
        let mut a = book();
        open(&mut a, "ledger", None, None);
        assert_eq!(a.route.path(), "/connections/ledger");
        open(&mut a, "w", None, None);
        assert_eq!(a.route.path(), "/connections/w");
        assert_eq!(a.wallets.detail.tab, detail::Tab::Transactions);
    }

    #[test]
    fn store_metadata_filters_only_its_own_wallets_without_changing_the_heading() {
        let mut rt = navigation((1440., 960.));
        rt.update(|a, _| {
            let store = &mut a.wallets.list.groups_mut().as_mut().unwrap()["groups"][1];
            store["store_id"] = json!("merchant-42");
            store["backend"] = json!("west");
            a.reads.insert(
                "ui.backends.settings.list".into(),
                crate::scene_reply(json!({"backends":[
                    {"kind":"btcpay","name":"west","url":"https://shop.example.test/private-path"}
                ]}), None),
            );
        });
        for query in ["merchant-42 descriptor", "shop.example.test treasury"] {
            rt.update(|a, _| a.wallets.tree.search = rune::TextEdit::new(query));
            rt.frame(1. / 60.);
            assert!(rt.find("wt-child-1:B-w").is_some(), "{query}");
            assert!(rt.find("wt-child-1:B-ledger").is_none());
            assert!(rt.find("wt-group-A").is_none());
            let elements = rt.elements();
            let heading = elements
                .iter()
                .find(|e| e.key.as_deref() == Some("wt-group-B"))
                .unwrap();
            let label = heading.label.as_deref().unwrap();
            assert!(!label.contains("merchant-42") && !label.contains("shop.example.test"));
            assert_eq!(heading.help, heading.label);
        }
    }

    #[test]
    fn switch_keeps_the_tab_and_filter_and_back_restores_navigation() {
        let mut rt = navigation((1440., 960.));
        assert!(rt.find("sh-nav/transactions").is_none());
        assert!(rt.find("sh-user").is_some() && rt.find("sh-search-row").is_none());
        assert!(rt.find("wt-group-C").is_none() && rt.find("wt-single-backend").is_none());
        rt.state.sent.clear();
        press(&mut rt, "wd-tab-details");
        press(&mut rt, "wt-query-field");
        key(&mut rt, rune::Key::Text("store b LEDGER".into()));
        assert!(rt.find("wt-group-A").is_none() && rt.find("wt-child-1:B-ledger").is_some());
        key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.state.route.path(), "/connections/ledger");
        assert_eq!(rt.state.wallets.detail.wallet, "ledger");
        assert_eq!(rt.state.wallets.detail.tab, detail::Tab::Details);
        assert_eq!(rt.state.wallets.tree.search.text, "store b LEDGER");
        press(&mut rt, "wt-clear");
        press(&mut rt, "wt-child-1:B-w");
        assert_eq!(rt.state.wallets.tree.preferred["w"], "B");
        press(&mut rt, "wt-child-1:A-node");
        assert_eq!(rt.state.route.path(), "/connections/node");
        assert!(
            !rt.state
                .sent
                .iter()
                .any(|(kind, _)| kind.contains("sync") || kind == "ui.connections.node.snapshot")
        );
        press(&mut rt, "wt-back");
        assert_eq!(rt.state.route.path(), "/connections");
        assert!(rt.find("wt-nav").is_none() && rt.find("sh-nav/transactions").is_some());
        rt.update(|a, _| a.go_back());
        assert_eq!(rt.state.route.path(), "/connections/node");
    }

    #[test]
    fn folded_picker_switches_and_closes_on_expansion() {
        let mut rt = navigation((940., 800.));
        assert!(rt.find("sh-search-row").is_some());
        press(&mut rt, "wt-toggle");
        assert!(rt.find("wt-picker").is_some());
        press(&mut rt, "wt-single-single");
        assert_eq!(rt.state.route.path(), "/connections/single");
        assert!(rt.find("wt-picker").is_none());
        press(&mut rt, "wt-toggle");
        rt.update(|a, _| {
            crate::shell::toggle_nav(a, true);
            poll(a);
        });
        rt.frame(1. / 60.);
        assert!(rt.state.shell.popup.is_none() && rt.find("wt-toggle").is_none());
    }

    #[test]
    fn privacy_and_lock_drop_picker_and_refuse_stale_actions() {
        for privacy in [Privacy::HideAmounts, Privacy::HideAll, Privacy::Normal] {
            let mut rt = navigation((940., 800.));
            press(&mut rt, "wt-toggle");
            rt.update(|a, _| {
                a.wallets.tree.search = TextEdit::new("treasury");
                if privacy == Privacy::Normal {
                    a.lock_session(false);
                } else {
                    a.prefs.privacy = privacy;
                }
                poll(a);
                toggle(a);
                open(a, "node", None, None);
            });
            rt.frame(1. / 60.);
            assert!(rt.state.shell.popup.is_none());
            assert!(rt.state.wallets.tree.search.text.is_empty());
            assert!(rt.find("wt-nav").is_none() && rt.find("wt-picker").is_none());
            assert!(
                !rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("Store A"))
            );
            assert_ne!(rt.state.route.path(), "/connections/node");
        }
    }

    #[test]
    fn list_search_keeps_network_and_keyboard_navigation_without_a_second_picker() {
        let mut rt = navigation((1120., 800.));
        press(&mut rt, "wt-back");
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
    fn large_book_keeps_current_wallet_and_filters_past_the_first_page() {
        let mut rt = navigation((1440., 960.));
        rt.update(|a, _| {
            let rows = (0..1000).map(|i| {
                json!({"id":format!("w{i}"),"kind":"descriptor","label":format!("Account {i}")})
            }).collect();
            a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"] =
                serde_json::Value::Array(rows);
            a.navigate("/connections/w999");
        });
        rt.frame(1. / 60.);
        let has = |key: &str| rt.elements().iter().any(|e| e.key.as_deref() == Some(key));
        assert!(has("wt-more") && has("wt-single-w999"));
        assert!(!has("wt-single-w900"));
        rt.update(|a, _| a.wallets.tree.search = TextEdit::new("account 900"));
        rt.frame(1. / 60.);
        assert!(rt.find("wt-single-w900").is_some() && rt.find("wt-more").is_none());
    }
}
