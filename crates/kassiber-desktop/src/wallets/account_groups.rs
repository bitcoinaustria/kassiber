//! A Bitcoin account group has a local activity page and no wallet identity.
//! Only individual accounts participate in totals or expose source actions.
use super::{add::exchange::model::format_msat_as_btc, conn, detail::ui, pro};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tc, tr},
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button, icon_button},
        ic,
        oneline::{Cut, revealed},
    },
};
use rune::{El, TextEdit, col, row, text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod editor;
mod home;
mod scenes;
pub(super) use scenes::SCENES;
#[cfg(feature = "pro")]
pub(super) use scenes::scene_tree;

#[derive(Deserialize)]
pub(super) struct Account {
    pub wallet: String,
    utxos: Option<u64>,
    #[serde(default)]
    pub stale: bool,
    pub name: String,
    pub available: bool,
    #[serde(default)]
    selected: bool,
    pub balance_msat: Option<i64>,
}

/// What the wallet setup knows about an account: its script, path and index.
/// The shared group list leaves them out, because agents read that one too.
#[derive(Deserialize, Default)]
pub(super) struct Details {
    wallet: String,
    #[serde(default)]
    script: String,
    path: Option<String>,
    index: Option<u32>,
    #[serde(default)]
    required: usize,
    #[serde(default)]
    total: usize,
    #[cfg(feature = "pro")]
    #[serde(default)]
    pending: bool,
}

impl Details {
    pub(super) fn index(&self) -> Option<u32> {
        self.index
    }
    pub(super) fn policy(&self) -> Option<String> {
        Some(match self.script.as_str() {
            "wpkh" => "P2WPKH".into(),
            "wsh" => format!("P2WSH {}/{}", self.required, self.total),
            "sh" => format!("P2SH {}/{}", self.required, self.total),
            "sh-wsh" => format!("P2SH-P2WSH {}/{}", self.required, self.total),
            "tr" => "P2TR".into(),
            "pkh" => "P2PKH".into(),
            "sh-wpkh" => "P2SH-P2WPKH".into(),
            _ => return None,
        })
    }
    pub(super) fn help(&self) -> Option<String> {
        let policy = self.policy()?;
        Some(match &self.path {
            Some(path) => format!("{policy}   ·   {path}"),
            None => policy,
        })
    }
}

fn read_details(data: &Value) -> BTreeMap<String, Details> {
    data["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| serde_json::from_value::<Vec<Details>>(g["accounts"].clone()).ok())
        .flatten()
        .map(|d| (d.wallet.clone(), d))
        .collect()
}

#[derive(Deserialize)]
pub(super) struct Group {
    pub group: String,
    pub label: String,
    pub accounts: Vec<Account>,
    #[serde(default)]
    network: String,
    #[serde(default)]
    version: String,
    utxos: Option<u64>,
    balance_msat: Option<i64>,
    stale: bool,
    overlap: bool,
}

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    scope: Value,
    loading: Option<Ticket>,
    groups: Vec<Group>,
    details: BTreeMap<String, Details>,
    details_loading: Option<Ticket>,
    page: Option<Page>,
    failed: bool,
    editor: Option<editor::Editor>,
}

pub(super) struct Submitted {
    ticket: Ticket,
    scope: Value,
    group: Option<String>,
}

#[derive(Default)]
struct Page {
    group: String,
    requested: u64,
    loading: Option<Ticket>,
    data: Value,
    failed: bool,
    expanded: Option<usize>,
}

fn visible(a: &App) -> bool {
    (a.route.path() == "/connections" || super::route_id(a).is_some())
        && !a.locked
        && !a.prefs.hide_sensitive()
        && !super::detail::switching_book(a)
}

pub(super) fn route(a: &App) -> Option<&str> {
    a.route
        .0
        .strip_prefix("/connections?accounts=")
        .filter(|s| !s.is_empty() && !s.contains(['/', '?', '#', '&']))
}

pub(super) fn cache_key(a: &App) -> Option<u64> {
    (!groups(a).is_empty()).then_some(a.book_generation)
}

pub(super) fn groups(a: &App) -> &[Group] {
    let state = &a.wallets.account_groups;
    if state.current(a) { &state.groups } else { &[] }
}

pub(super) fn current(a: &App) -> Option<&Group> {
    let id = route(a)?;
    groups(a).iter().find(|g| g.group == id)
}

pub(super) fn parent<'a>(a: &'a App, id: &str) -> Option<&'a Group> {
    groups(a)
        .iter()
        .find(|g| g.accounts.iter().any(|c| c.wallet == id))
}

/// An account together with the group it belongs to.
pub(super) fn member<'a>(a: &'a App, id: &str) -> Option<(&'a Group, &'a Account)> {
    let group = parent(a, id)?;
    Some((group, group.accounts.iter().find(|c| c.wallet == id)?))
}

pub(super) fn details<'a>(a: &'a App, id: &str) -> Option<&'a Details> {
    let state = &a.wallets.account_groups;
    state.current(a).then(|| state.details.get(id)).flatten()
}

pub(super) fn account_color(a: &App, tk: &Tk, id: &str) -> rune::Color {
    let n = parent(a, id)
        .and_then(|g| g.accounts.iter().position(|c| c.wallet == id))
        .unwrap_or_default();
    home::tone(tk, n)
}

/// Whether a wallet's own menu offers to organize its accounts.
pub(super) fn eligible(a: &App, c: &conn::Conn) -> bool {
    !a.locked
        && !a.prefs.hide_sensitive()
        && a.wallets.group_write.is_none()
        && (parent(a, &c.id).is_some()
            || (!c.deprecated
                && matches!(c.kind.as_str(), "descriptor" | "xpub")
                && c.chain.as_deref() != Some("liquid")
                && !matches!(c.sync_mode.as_deref(), Some("btcpay" | "file_import"))
                && c.sync_source.as_deref() != Some("btcpay")
                && super::detail::wallet_detail(a, c).is_none_or(|w| {
                    w["btcpay_provenance"].as_array().is_none_or(Vec::is_empty)
                        && w["script_types"].as_array().is_none_or(|v| v.len() <= 1)
                })))
}

/// Opens the editor from a wallet: its group, or a new one that starts with it.
pub(super) fn manage_wallet(a: &mut App, id: &str) {
    if a.locked || a.prefs.hide_sensitive() || a.wallets.group_write.is_some() {
        return;
    }
    a.wallets.detail.menu = false;
    if let Some(group) = parent(a, id).map(|g| g.group.clone()) {
        open(a, &group);
        manage(a, Some(group));
    } else {
        a.navigate("/connections");
        manage(a, None);
    }
    if let Some(e) = &mut a.wallets.account_groups.editor {
        e.anchor = Some(id.to_owned());
    }
}

pub(super) fn open(a: &mut App, id: &str) {
    if groups(a).iter().any(|g| g.group == id)
        && !id.contains(['/', '?', '#', '&'])
        && !a.wallets.account_groups.editing()
    {
        a.navigate(&format!("/connections?accounts={id}"));
    }
}

fn open_member(a: &mut App, id: &str) {
    if current(a).is_some_and(|g| g.accounts.iter().any(|c| c.wallet == id))
        && !id.contains(['/', '?', '#'])
        && conn::find(a, id).is_some()
    {
        super::tree::open(a, id, None, None);
    }
}

pub(super) fn view(a: &App, cx: &mut rune::Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    if a.wallets.account_groups.current(a) {
        editor::mount(a, tk, layer);
    }
    home::view(a, cx, tk)
}

fn count(n: usize) -> String {
    tc("connections:accountGroups.count", n, &[])
}

fn request_page(a: &mut App, page: u64) {
    let Some(g) = current(a) else { return };
    if g.accounts.iter().any(|c| !c.available) || g.version.is_empty() {
        return;
    }
    let group = g.group.clone();
    let state = &a.wallets.account_groups;
    let allowed = match &state.page {
        None => page == 0,
        Some(p) => {
            p.group == group
                && p.loading.is_none()
                && !p.failed
                && p.data["page"]
                    .as_u64()
                    .is_some_and(|n| n.abs_diff(page) == 1 && (n > page || p.data["more"] == true))
        }
    };
    if !allowed {
        return;
    }
    let args = json!({"expected_scope":state.scope,"group":group,"version":g.version,"page":page});
    let ticket = a.send_ticket(
        "ui.wallets.groups.activity",
        args,
        "wallets.groups.activity",
    );
    let p = a.wallets.account_groups.page.get_or_insert_with(|| Page {
        group,
        ..Default::default()
    });
    p.loading = Some(ticket);
    p.requested = page;
}

fn activity_reply(a: &mut App, r: &Reply) {
    let Some(g) = current(a) else { return };
    let Some(p) = a
        .wallets
        .account_groups
        .page
        .as_ref()
        .filter(|p| p.group == g.group && p.loading.as_ref().is_some_and(|t| t.answers(a)))
    else {
        return;
    };
    let valid = r.error.is_none()
        && r.kind == "ui.wallets.groups.activity"
        && r.data["group"] == g.group
        && r.data["version"] == g.version
        && r.data["page"] == p.requested
        && r.data["entries"].as_array().is_some_and(|rows| {
            rows.len() <= 25
                && rows.iter().all(|tx| {
                    tx["observations"].as_array().is_some_and(|legs| {
                        !legs.is_empty()
                            && legs
                                .iter()
                                .all(|leg| g.accounts.iter().any(|c| leg["wallet"] == c.wallet))
                    })
                })
        });
    let p = a.wallets.account_groups.page.as_mut().unwrap();
    p.loading = None;
    p.failed = !valid;
    p.expanded = None;
    p.data = if valid { r.data.clone() } else { Value::Null };
}

impl State {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }

    fn editor_on_route(&self, a: &App) -> bool {
        a.route.path() == "/connections"
            && self
                .editor
                .as_ref()
                .is_some_and(|e| e.group.as_deref() == route(a))
    }

    fn same_book(&self, a: &App) -> bool {
        visible(a)
            && a.read("ui.profiles.snapshot").is_some_and(|p| {
                p["activeProfileId"].is_string()
                    && p["activeProfileId"] == self.scope["profile_id"]
                    && p["activeWorkspaceId"].is_string()
                    && p["activeWorkspaceId"] == self.scope["workspace_id"]
            })
    }

    fn current(&self, a: &App) -> bool {
        self.generation == Some(a.book_generation) && self.same_book(a)
    }
}

fn key(name: &str) -> String {
    t(&format!("connections:accountGroups.{name}"))
}

pub(super) fn poll(a: &mut App) -> bool {
    if !visible(a) {
        let changed = a.wallets.account_groups.generation.is_some();
        if changed {
            a.wallets.account_groups = State::default();
        }
        return changed;
    }
    // Switching between the list and a group changes only the query.
    // The shell's path-based leave hook does not run in this case.
    if a.wallets.account_groups.editing() && !a.wallets.account_groups.editor_on_route(a) {
        a.wallets.account_groups.editor = None;
        return true;
    }
    if a.wallets.account_groups.current(a) {
        let state = &a.wallets.account_groups;
        if state
            .page
            .as_ref()
            .is_some_and(|p| Some(p.group.as_str()) != route(a))
        {
            a.wallets.account_groups.page = None;
            return true;
        }
        if state.page.is_none()
            && current(a)
                .is_some_and(|g| !g.version.is_empty() && g.accounts.iter().all(|c| c.available))
        {
            request_page(a, 0);
            return true;
        }
        return false;
    }
    let scope = a.expected_scope();
    if a.wallets.account_groups.generation.is_some() && scope != a.wallets.account_groups.scope {
        a.wallets.account_groups = State::default();
        return true;
    }
    if conn::snapshot(a).is_none() {
        return false;
    }
    if !scope["profile_id"].is_string() || !scope["workspace_id"].is_string() {
        return false;
    }
    let ticket = a.send_ticket(
        "ui.wallets.groups.list",
        json!({"expected_scope":scope}),
        "wallets.groups.list",
    );
    let state = &mut a.wallets.account_groups;
    if let Some(editor) = &mut state.editor {
        editor.invalidate();
    }
    *state = State {
        generation: Some(a.book_generation),
        scope,
        loading: Some(ticket),
        editor: state.editor.take(),
        ..Default::default()
    };
    true
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    if !tag.starts_with("wallets.groups.") {
        return;
    }
    // Group results belong only to the requesting page, editor or write.
    a.reads.remove_unique(&r.kind);
    if tag == "wallets.groups.save" {
        editor::write_reply(a, r);
        return;
    }
    let state = &a.wallets.account_groups;
    if !state.current(a) {
        return;
    }
    match tag {
        "wallets.groups.activity" => activity_reply(a, r),
        "wallets.groups.list" if state.loading.as_ref().is_some_and(|t| t.answers(a)) => {
            a.wallets.list.invalidate_accounts();
            let state = &mut a.wallets.account_groups;
            state.loading = None;
            let groups = serde_json::from_value(r.data["groups"].clone());
            state.failed = r.error.is_some() || groups.is_err();
            state.groups = groups.unwrap_or_default();
            if !state.groups.is_empty() {
                let ticket = a.send_ticket(
                    pro::CONFIG,
                    json!({"action":"group_list"}),
                    "wallets.groups.details",
                );
                a.wallets.account_groups.details_loading = Some(ticket);
            }
        }
        // Without them the accounts keep their plain type label.
        "wallets.groups.details"
            if state.details_loading.as_ref().is_some_and(|t| t.answers(a)) =>
        {
            a.wallets.list.invalidate_accounts();
            let state = &mut a.wallets.account_groups;
            state.details_loading = None;
            if r.error.is_none() {
                state.details = read_details(&r.data);
            }
        }
        "wallets.groups.add" => editor::add_reply(a, r),
        "wallets.groups.options"
            if state
                .editor
                .as_ref()
                .and_then(|e| e.loading.as_ref())
                .is_some_and(|t| t.answers(a)) =>
        {
            editor::reply(a, tag, r)
        }
        _ => {}
    }
}

fn manage(a: &mut App, group: Option<String>) {
    if !a.wallets.account_groups.current(a)
        || a.wallets.group_write.is_some()
        || a.route.path() != "/connections"
        || group.as_deref() != route(a)
    {
        return;
    }
    let ticket = options(a, group.as_deref());
    a.wallets.account_groups.editor = Some(editor::Editor::loading(group, ticket));
}

fn options(a: &mut App, group: Option<&str>) -> Ticket {
    let mut args = json!({"expected_scope":a.wallets.account_groups.scope});
    if group.is_some() {
        args["group"] = json!(group);
    }
    a.send_ticket("ui.wallets.groups.options", args, "wallets.groups.options")
}

pub(super) fn leave(a: &mut App) {
    let state = &mut a.wallets.account_groups;
    state.editor = None;
    state.page = None;
    if !visible(a) {
        a.wallets.account_groups = State::default();
    }
}

pub(super) fn escape(a: &mut App) -> bool {
    let Some(e) = &mut a.wallets.account_groups.editor else {
        return false;
    };
    if e.confirm {
        e.confirm = false;
    } else if !e.saving {
        a.wallets.account_groups.editor = None;
    }
    true
}

/// An account's exact observed balance, as the wallet pages write it.
pub(super) fn value(msat: i64) -> String {
    crate::custody::model::msat_btc(i128::from(msat)).replace('₿', "₿ ")
}

fn amount(msat: Option<i64>) -> String {
    use crate::i18n::Lang;
    let Some(n) = msat else {
        return "—".into();
    };
    let exact = format_msat_as_btc(n);
    let local = match crate::i18n::lang() {
        Lang::En | Lang::DeCh => exact,
        Lang::De | Lang::DeDe => exact.replace('.', ","),
    };
    format!("{local} BTC")
}

pub(super) fn header(a: &App, tk: &Tk, id: &str, shown: usize, collapsed: bool) -> El {
    let Some(g) = groups(a).iter().find(|g| g.group == id) else {
        return rune::el();
    };
    let all = shown == g.accounts.len();
    let caption = if all {
        count(shown)
    } else {
        tr(
            "connections:accountGroups.filtered",
            &[
                ("n", &shown.to_string()),
                ("total", &g.accounts.len().to_string()),
            ],
        )
    };
    let total = if all {
        amount(g.balance_msat)
    } else {
        key("filteredBalance")
    };
    let fold = format!("account:{id}");
    let id = id.to_owned();
    let toggle = icon_button(
        tk,
        format!("accounts-fold-{id}"),
        Variant::Ghost,
        tk.r(1.9),
        if collapsed {
            &I::CHEVRON_RIGHT
        } else {
            &I::CHEVRON_DOWN
        },
        tk.r(1.),
        tr(
            if collapsed {
                "connections:groups.expand"
            } else {
                "connections:groups.collapse"
            },
            &[("store", &g.label)],
        ),
    )
    .expanded(!collapsed)
    .on_press(move |a: &mut App| {
        let set = &mut a.wallets.list.collapsed;
        if !set.remove(&fold) {
            set.insert(fold.clone());
        }
    });
    let main = row()
        .key(format!("accounts-open-{id}"))
        .role("button")
        .focusable(true)
        .label(format!("{} · {caption} · {total}", g.label))
        .grow(1.)
        .w(0.)
        .center_y()
        .gap(tk.r(0.65))
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .py(tk.r(0.65))
        .child(ic(&I::WALLET_CARDS, tk.r(1.3), tk.chart_btc))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(
                    revealed(g.label.clone(), Cut::Middle)
                        .font(tk.tsm(600.))
                        .color(tk.fg),
                )
                .child(text(caption).font(tk.txs(450.)).color(tk.muted_fg)),
        )
        .children(
            (g.stale || g.balance_msat.is_none())
                .then(|| ic(&I::CIRCLE_ALERT, tk.r(1.), tk.warn.text)),
        )
        .child(text(total).font(tk.tsm(550.)).color(tk.fg))
        .child(ic(&I::CHEVRON_RIGHT, tk.r(0.9), tk.muted_fg))
        .on_press(move |a: &mut App, tx: &mut rune::Tx| {
            open(a, &id);
            tx.scroll_to_instant("app-main", 0., 0.);
        });
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.3))
        .fill(tk.muted.alpha(0.3))
        .pr(tk.r(0.8))
        .child(toggle)
        .child(main)
}

pub(super) fn panel(a: &App, tk: &Tk, layer: &mut Vec<El>, conns: &[conn::Conn]) -> Option<El> {
    let state = &a.wallets.account_groups;
    if !state.current(a) {
        return None;
    }
    // The draft must remain reachable even if the list is reloading, failed,
    // or the last eligible accounts have disappeared.
    editor::mount(a, tk, layer);
    if state.loading.is_some() {
        return None;
    }
    if state.failed {
        return Some(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(ui::helper(tk, &key("loadError")))
                .child(
                    button(
                        tk,
                        "account-groups-reload",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &key("reload"),
                        true,
                    )
                    .on_press(|a: &mut App| a.wallets.account_groups = State::default()),
                ),
        );
    }
    if state.groups.is_empty()
        && conns
            .iter()
            .filter(|c| {
                !c.deprecated
                    && matches!(c.kind.as_str(), "descriptor" | "xpub")
                    && c.chain.as_deref() != Some("liquid")
            })
            .take(2)
            .count()
            < 2
    {
        return None;
    }
    let mut card = ui::card(tk).padding(tk.r(0.85)).gap(tk.r(0.45)).child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .flex_wrap()
            .gap(tk.r(0.55))
            .child(ui::card_title(tk, &key("title")))
            .child(
                button(
                    tk,
                    "account-groups-new",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::PLUS),
                    &key("organize"),
                    a.wallets.group_write.is_none(),
                )
                .on_press(|a: &mut App| manage(a, None)),
            ),
    );
    // A group remains manageable even after its last active account
    // disappears from the normal table.
    let active: BTreeSet<_> = conns
        .iter()
        .filter(|c| !super::list::in_archive(c))
        .map(|c| c.id.as_str())
        .collect();
    for g in &state.groups {
        if g.accounts
            .iter()
            .any(|c| active.contains(c.wallet.as_str()))
        {
            continue;
        }
        let id = g.group.clone();
        card = card.child(
            button(
                tk,
                format!("accounts-inactive-{id}"),
                Variant::Ghost,
                Size::Sm,
                Some(&I::WALLET_CARDS),
                &g.label,
                true,
            )
            .on_press(move |a: &mut App| open(a, &id)),
        );
    }
    Some(card)
}

#[cfg(test)]
pub(super) fn grouped_book(a: &mut App) {
    a.route = crate::app::Route("/connections".into());
    a.shell.page = a.route.0.clone();
    a.prefs.privacy = crate::app::Privacy::Normal;
    a.locked = false;
    a.onboarding.identity = Some(Default::default());
    a.reads.insert(
        "ui.profiles.snapshot".into(),
        crate::scene_reply(json!({"activeProfileId":"p","activeWorkspaceId":"w"}), None),
    );
    a.reads.insert(
        "ui.overview.snapshot".into(),
        crate::scene_reply(
            json!({"connections":[
                {"id":"w","kind":"descriptor","label":"Treasury","network":"signet","balance":1.0},
                {"id":"b","kind":"descriptor","label":"Savings","network":"signet","balance":2.0},
                {"id":"other","kind":"address","label":"Other","network":"signet","balance":4.0}
            ]}),
            None,
        ),
    );
    *a.wallets.list.groups_mut() = None;
    a.wallets.account_groups=State{
        generation:Some(a.book_generation),
        scope:a.expected_scope(),
        groups:serde_json::from_value(json!([{"group":"g","version":"v","label":"Family","network":"signet","balance_msat":300000000000_i64,"stale":false,"overlap":false,"accounts":[
            {"wallet":"w","name":"Treasury","available":true},{"wallet":"b","name":"Savings","available":true}
        ]}])).unwrap(),
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };

    #[test]
    fn activity_only_installs_for_the_requested_group_page_and_book() {
        for case in [
            "book", "profile", "masked", "version", "page", "route", "ok",
        ] {
            let mut a = quiet_app();
            grouped_book(&mut a);
            open(&mut a, "g");
            assert!(poll(&mut a));
            assert!(!poll(&mut a));
            let kind = "ui.wallets.groups.activity";
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "wallets.groups.activity")
                .unwrap()
                .0
                .clone();
            let mut data = json!({"group":"g","version":"v","page":0,"entries":[],"more":true});
            match case {
                "book" => a.book_generation += 1,
                "profile" => a.wallets.account_groups.scope["profile_id"] = json!("another"),
                "masked" => a.prefs.privacy = Privacy::HideAll,
                "version" => data["version"] = json!("another"),
                "page" => data["page"] = json!(1),
                "route" => a.navigate("/connections"),
                _ => {}
            }
            crate::app::tests::drop_answers(&mut a);
            answer(&mut a, &id, kind, data);
            a.pump();
            let page = a.wallets.account_groups.page.as_ref().unwrap();
            assert_eq!(page.data.is_object(), case == "ok", "{case}");
            if case == "ok" {
                request_page(&mut a, 2);
                assert!(
                    a.wallets
                        .account_groups
                        .page
                        .as_ref()
                        .unwrap()
                        .loading
                        .is_none()
                );
                request_page(&mut a, 1);
                assert_eq!(a.wallets.account_groups.page.as_ref().unwrap().requested, 1);
            }
        }
    }

    #[test]
    fn wallet_commands_leave_an_open_group_editor_alone() {
        use crate::native::menu::{ENTRIES, MenuState, fire};

        for saving in [false, true] {
            let mut a = quiet_app();
            a.route = Route("/connections".into());
            a.onboarding.identity = Some(Default::default());
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(json!({"activeProfileId":"p","activeWorkspaceId":"w"}), None),
            );
            a.locked = false;
            a.prefs.privacy = Privacy::Normal;
            a.sent.clear();
            let normal = MenuState::of(&a);
            a.wallets.account_groups.editor = Some(Default::default());
            a.wallets.account_groups.editor.as_mut().unwrap().saving = saving;
            let editing = MenuState::of(&a);
            let mut tx = rune::Tx::default();
            for id in [
                "kassiber:workflow:connections-imports",
                "kassiber:workflow:sync-all",
            ] {
                let entry = ENTRIES.iter().find(|e| e.id == id).unwrap();
                assert!(normal.enabled(entry.gate), "{id}");
                assert!(!editing.enabled(entry.gate), "{id}");
                fire(&mut a, &mut tx, id);
            }
            for key in ['i', 'r', 'k'] {
                let mut event = rune::KeyEvent {
                    key: rune::Key::Command(key),
                    mods: Default::default(),
                };
                event.mods.shift = key == 'i';
                assert!(crate::on_key(&mut a, &event, &mut tx));
            }
            assert!(a.sent.is_empty());
            assert!(!a.ov.add_open);
            assert!(a.shell.popup.is_none());
            assert!(a.wallets.account_groups.editing());
        }
    }

    #[test]
    fn exact_group_balances_follow_the_wallet_decimal_separator() {
        use crate::i18n::{Lang, set_lang};
        for lang in [Lang::De, Lang::DeDe] {
            set_lang(lang);
            assert_eq!(amount(Some(150_000_000_000)), "1,50000000 BTC");
            assert_eq!(amount(Some(9_007_199_254_741_001)), "90071,99254741001 BTC");
            assert_eq!(amount(None), "—");
        }
        for lang in [Lang::DeCh, Lang::En] {
            set_lang(lang);
            assert_eq!(amount(Some(150_000_000_000)), "1.50000000 BTC");
        }
    }

    #[test]
    fn only_a_current_visible_group_request_can_install_memberships() {
        for case in ["book", "profile", "masked", "superseded", "ok"] {
            let mut a = quiet_app();
            a.route = Route("/connections".into());
            a.prefs.privacy = Privacy::Normal;
            a.reads.insert(
                "ui.profiles.snapshot".into(),
                crate::scene_reply(json!({"activeProfileId":"p","activeWorkspaceId":"w"}), None),
            );
            let kind = "ui.wallets.groups.list";
            let (id, ticket) = inject_ticket(&mut a, kind, "wallets.groups.list");
            a.wallets.account_groups = State {
                generation: Some(a.book_generation),
                scope: a.expected_scope(),
                loading: Some(ticket),
                ..Default::default()
            };
            match case {
                "book" => a.book_generation += 1,
                "profile" => a.wallets.account_groups.scope["profile_id"] = json!("other"),
                "masked" => a.prefs.privacy = Privacy::HideAmounts,
                "superseded" => a.wallets.account_groups.loading = None,
                _ => {}
            }
            answer(
                &mut a,
                &id,
                kind,
                json!({"groups":[{"group":"g","label":"Family","balance_msat":9007199254741000i64,"stale":true,"overlap":false,"accounts":[
                  {"wallet":"w","name":"First","available":true},{"wallet":"b","name":"Second","available":true}
                ]}]}),
            );
            a.pump();
            assert!(a.read(kind).is_none());
            assert_eq!(
                a.wallets.account_groups.groups.len(),
                usize::from(case == "ok"),
                "{case}"
            );
            if case == "ok" {
                assert_eq!(
                    amount(a.wallets.account_groups.groups[0].balance_msat),
                    "90071.99254741 BTC"
                );
                a.prefs.privacy = Privacy::HideAll;
                assert!(poll(&mut a));
                assert!(a.wallets.account_groups.groups.is_empty());
            }
        }
    }

    #[test]
    fn setup_details_only_add_policy_and_path_to_known_accounts() {
        let mut a = quiet_app();
        grouped_book(&mut a);
        let (id, ticket) = inject_ticket(&mut a, pro::CONFIG, "wallets.groups.details");
        a.wallets.account_groups.details_loading = Some(ticket);
        answer(
            &mut a,
            &id,
            pro::CONFIG,
            json!({"groups":[{"group":"g","accounts":[
                {"wallet":"w","name":"Treasury","available":true,"script":"wsh","required":2,"total":3,
                 "index":0,"path":"m/48'/1'/0'/2'"},
                {"wallet":"b","name":"Savings","available":false}]}]}),
        );
        a.pump();
        let known = details(&a, "w").unwrap();
        assert_eq!(known.policy().as_deref(), Some("P2WSH 2/3"));
        assert!(known.help().unwrap().contains("m/48'"));
        assert!(details(&a, "b").unwrap().policy().is_none());
        assert_eq!(member(&a, "b").unwrap().1.name, "Savings");
        // Another book, or the privacy mode, forgets them with the group.
        a.prefs.privacy = Privacy::HideAll;
        assert!(details(&a, "w").is_none() && member(&a, "w").is_none());
        assert_eq!(value(9_007_199_254_741_000), "₿ 90071.99254741");
    }

    #[test]
    fn a_group_never_becomes_a_payment_or_source_route() {
        let mut a = quiet_app();
        grouped_book(&mut a);
        open(&mut a, "g");
        assert_eq!(route(&a), Some("g"));
        assert!(crate::wallets::route_id(&a).is_none());
        assert!(conn::find(&a, "g").is_none());
        for path in [
            "/connections/w",
            "/connections?accounts=../../",
            "/connections?accounts=secret&wallet=foo",
        ] {
            a.route = Route(path.into());
            assert!(route(&a).is_none(), "{path}");
        }
    }

    #[test]
    fn a_wallets_own_menu_opens_its_group_or_starts_a_new_one_with_it() {
        for (wallet, route, group) in [
            ("b", "/connections?accounts=g", Some("g")),
            ("other", "/connections", None),
        ] {
            let mut a = quiet_app();
            grouped_book(&mut a);
            a.navigate(&format!("/connections/{wallet}"));
            manage_wallet(&mut a, wallet);
            assert_eq!(a.route.0, route);
            let e = a.wallets.account_groups.editor.as_ref().unwrap();
            assert_eq!(e.group.as_deref(), group);
            assert_eq!(e.anchor.as_deref(), Some(wallet));
        }
    }
}
