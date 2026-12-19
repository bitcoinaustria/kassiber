//! Navigation for named Bitcoin wallets. A parent has no source ID, sync
//! action, address or payment entry point. Those always target a real account.
use super::{conn, detail::ui, pro};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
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
pub(super) use editor::mount;
pub(super) use home::{header, tone, view};
pub(super) use scenes::SCENES;
#[cfg(feature = "pro")]
pub(super) use scenes::scene_tree;

#[derive(Clone, Deserialize, Default)]
pub(super) struct Account {
    pub wallet: String,
    pub name: String,
    pub available: bool,
    #[serde(default)]
    script: String,
    pub path: Option<String>,
    pub index: Option<u32>,
    #[serde(default)]
    required: usize,
    #[serde(default)]
    total: usize,
    #[serde(default)]
    selected: bool,
    pub balance_msat: Option<i64>,
    utxos: Option<u64>,
    #[serde(default)]
    pub stale: bool,
    #[cfg(feature = "pro")]
    #[serde(default)]
    pending: bool,
}

impl Account {
    pub fn policy(&self) -> String {
        match self.script.as_str() {
            "wpkh" => "P2WPKH".into(),
            "wsh" => format!("P2WSH {}/{}", self.required, self.total),
            "sh" => format!("P2SH {}/{}", self.required, self.total),
            "sh-wsh" => format!("P2SH-P2WSH {}/{}", self.required, self.total),
            "tr" => "P2TR".into(),
            "pkh" => "P2PKH".into(),
            "sh-wpkh" => "P2SH-P2WPKH".into(),
            _ => t("connections:accounts.unavailable"),
        }
    }
    fn detail(&self, hidden: bool) -> String {
        if !hidden && let Some(path) = &self.path {
            format!("{}   ·   {path}", self.policy())
        } else {
            self.policy()
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Group {
    pub group: String,
    pub label: String,
    network: String,
    pub accounts: Vec<Account>,
    pub balance_msat: Option<i64>,
    utxos: Option<u64>,
    #[serde(default)]
    stale: bool,
    #[serde(default)]
    overlap: bool,
}

#[derive(Default)]
pub(super) struct State {
    generation: Option<u64>,
    scope: Value,
    loading: Option<Ticket>,
    pub groups: Vec<Group>,
    by_wallet: BTreeMap<String, (usize, usize)>,
    pub collapsed: BTreeSet<String>,
    failed: bool,
    editor: Option<editor::Editor>,
    page: Option<Page>,
}

impl State {
    pub(super) fn current(&self, a: &App) -> bool {
        self.generation == Some(a.book_generation)
            && !a.locked
            && a.read("ui.profiles.snapshot").is_some_and(|p| {
                p["activeProfileId"].is_string()
                    && p["activeProfileId"] == self.scope["profile_id"]
                    && p["activeWorkspaceId"].is_string()
                    && p["activeWorkspaceId"] == self.scope["workspace_id"]
            })
    }
    fn install(&mut self, data: &Value) {
        let groups = serde_json::from_value::<Vec<Group>>(data["groups"].clone());
        self.failed = groups.is_err();
        self.groups = groups.unwrap_or_default();
        self.by_wallet.clear();
        for (i, g) in self.groups.iter().enumerate() {
            for (j, a) in g.accounts.iter().enumerate() {
                self.by_wallet.insert(a.wallet.clone(), (i, j));
            }
        }
        self.collapsed
            .retain(|id| self.groups.iter().any(|g| g.group == *id));
    }
}

#[derive(Default)]
struct Page {
    group: String,
    loading: Option<Ticket>,
    data: Value,
    failed: bool,
    expanded: Option<usize>,
}

// Group IDs are opaque and live in the query, never in the wallet-id path.
pub(super) fn route(a: &App) -> Option<&str> {
    let id = a.route.0.strip_prefix("/connections?accounts=")?;
    (id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')).then_some(id)
}
pub(super) fn open(a: &mut App, id: &str) {
    a.navigate(&format!("/connections?accounts={id}"));
}

pub(super) fn parent<'a>(a: &'a App, id: &str) -> Option<(&'a Group, &'a Account)> {
    let state = &a.wallets.accounts;
    if !state.current(a) {
        return None;
    }
    let (i, j) = *state.by_wallet.get(id)?;
    let group = state.groups.get(i)?;
    Some((group, group.accounts.get(j)?))
}
pub(super) fn account_color(a: &App, tk: &Tk, id: &str) -> rune::Color {
    let n = a.wallets.accounts.by_wallet.get(id).map_or(0, |(_, n)| *n);
    tone(tk, n)
}
pub(super) fn list_failure(a: &App, tk: &Tk) -> Option<El> {
    let s = &a.wallets.accounts;
    (s.failed && s.current(a)).then(|| {
        row()
            .w_full()
            .gap(tk.r(0.7))
            .center_y()
            .child(
                text(key("loadError"))
                    .font(tk.tsm(400.))
                    .color(tk.warn.text)
                    .role("alert")
                    .wrap()
                    .shrink(),
            )
            .child(
                button(
                    tk,
                    "wallets-accounts-reload",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &key("reload"),
                    true,
                )
                .on_press(|a: &mut App| a.wallets.accounts.generation = None),
            )
    })
}
pub(super) fn current(a: &App) -> Option<&Group> {
    if !a.wallets.accounts.current(a) {
        return None;
    }
    let id = route(a)?;
    a.wallets.accounts.groups.iter().find(|g| g.group == id)
}

pub(super) fn eligible(a: &App, c: &conn::Conn) -> bool {
    !a.locked
        && !a.prefs.hide_sensitive()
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

pub(super) fn manage(a: &mut App, anchor: &str) {
    if a.locked || a.prefs.hide_sensitive() {
        return;
    }
    a.wallets.detail.menu = false;
    let ticket = a.send_ticket(
        pro::CONFIG,
        json!({"action":"group_options","wallet":anchor}),
        "wallets.accounts.options",
    );
    a.wallets.accounts.editor = Some(editor::Editor {
        anchor: anchor.into(),
        loading: Some(ticket),
        ..Default::default()
    });
}

pub(super) fn leave(a: &mut App) {
    a.wallets.accounts.editor = None;
    a.wallets.accounts.page = None;
}

pub(super) fn editing(a: &App) -> bool {
    a.wallets.accounts.editor.is_some()
}
pub(super) fn escape(a: &mut App) -> bool {
    if let Some(editor) = &mut a.wallets.accounts.editor {
        if editor.confirm {
            editor.confirm = false;
        } else if !editor.saving {
            a.wallets.accounts.editor = None;
        }
        return true;
    }
    false
}

fn request_page(a: &mut App, page: u64) {
    let Some(group) = route(a).map(str::to_owned) else {
        return;
    };
    if a.locked || a.prefs.hide_sensitive() {
        return;
    }
    let mut args = json!({"action":"group_activity","group":group,"page":page});
    if page != 0 {
        let Some(p) = &a.wallets.accounts.page else {
            return;
        };
        if p.loading.is_some()
            || p.failed
            || p.group != group
            || p.data["more"] != true
            || p.data["page"] != page - 1
            || !p.data["version"].is_string()
        {
            return;
        }
        args["version"] = p.data["version"].clone();
    }
    let ticket = a.send_ticket(pro::CONFIG, args, "wallets.accounts.activity");
    if page != 0
        && let Some(p) = &mut a.wallets.accounts.page
    {
        p.loading = Some(ticket);
        return;
    }
    a.wallets.accounts.page = Some(Page {
        group,
        loading: Some(ticket),
        ..Default::default()
    });
}

pub(super) fn poll(a: &mut App) -> bool {
    if a.locked || a.route.path() == "/imports" || conn::snapshot(a).is_none() {
        return false;
    }
    if !a.wallets.accounts.current(a) {
        let scope = a.expected_scope();
        if !scope["profile_id"].is_string() || !scope["workspace_id"].is_string() {
            if a.wallets.accounts.generation.take().is_none() {
                return false;
            }
            a.wallets.accounts = State::default();
            return true;
        }
        let collapsed = if a.wallets.accounts.scope == scope {
            std::mem::take(&mut a.wallets.accounts.collapsed)
        } else {
            BTreeSet::new()
        };
        let ticket = a.send_ticket(
            pro::CONFIG,
            json!({"action":"group_list"}),
            "wallets.accounts.list",
        );
        a.wallets.accounts = State {
            generation: Some(a.book_generation),
            scope,
            loading: Some(ticket),
            collapsed,
            ..Default::default()
        };
        return true;
    }
    if a.prefs.hide_sensitive() {
        let s = &mut a.wallets.accounts;
        let changed = s.editor.is_some() || s.page.is_some();
        leave(a);
        return changed;
    }
    if let Some(g) = current(a) {
        if g.accounts.iter().all(|c| c.available)
            && a.wallets
                .accounts
                .page
                .as_ref()
                .is_none_or(|p| p.group != g.group)
        {
            request_page(a, 0);
            return true;
        }
    } else {
        a.wallets.accounts.page = None;
    }
    false
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    let s = &a.wallets.accounts;
    if !s.current(a) {
        return;
    }
    match tag {
        "wallets.accounts.list" if s.loading.as_ref().is_some_and(|t| t.answers(a)) => {
            a.wallets.list.invalidate();
            let s = &mut a.wallets.accounts;
            s.loading = None;
            s.install(if r.error.is_some() {
                &Value::Null
            } else {
                &r.data
            });
        }
        "wallets.accounts.activity"
            if !a.prefs.hide_sensitive()
                && s.page.as_ref().is_some_and(|p| {
                    Some(p.group.as_str()) == route(a)
                        && p.loading.as_ref().is_some_and(|t| t.answers(a))
                }) =>
        {
            let Some(p) = a.wallets.accounts.page.as_mut() else {
                return;
            };
            p.loading = None;
            p.failed =
                r.error.is_some() || r.data["group"] != p.group || !r.data["entries"].is_array();
            if !p.failed {
                if p.data.is_null() {
                    p.failed = r.data["page"] != 0;
                    if !p.failed {
                        p.data = r.data.clone();
                    }
                } else if p.data["version"] != r.data["version"]
                    || p.data["total"] != r.data["total"]
                    || p.data["page"].as_u64().and_then(|n| n.checked_add(1))
                        != r.data["page"].as_u64()
                    || r.data["entries"].as_array().is_none_or(Vec::is_empty)
                {
                    p.failed = true;
                } else if let (Some(entries), Some(next)) = (
                    p.data["entries"].as_array_mut(),
                    r.data["entries"].as_array(),
                ) {
                    entries.extend_from_slice(next);
                    p.data["page"] = r.data["page"].clone();
                    p.data["more"] = r.data["more"].clone();
                }
            }
        }
        "wallets.accounts.options" | "wallets.accounts.save"
            if !a.prefs.hide_sensitive()
                && s.editor
                    .as_ref()
                    .and_then(|e| e.loading.as_ref())
                    .is_some_and(|t| t.answers(a)) =>
        {
            editor::reply(a, tag, r);
        }
        _ => {}
    }
}

pub(super) fn value(msat: i64) -> String {
    crate::custody::model::msat_btc(i128::from(msat)).replace('₿', "₿ ")
}
fn amount(a: &App, msat: Option<i64>) -> String {
    if a.prefs.hide_sensitive() {
        return "••••••".into();
    }
    msat.map(value).unwrap_or_else(|| "—".into())
}

fn key(name: &str) -> String {
    t(&format!("connections:accounts.{name}"))
}
fn count(n: usize) -> String {
    crate::i18n::tc("connections:accounts.count", n, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };
    const ID: &str = "b5d17c38-39f0-4461-a420-741c3b03c6f4";
    fn setup() -> App {
        let mut a = quiet_app();
        a.route = Route(format!("/connections?accounts={ID}"));
        a.prefs.privacy = Privacy::Normal;
        for (kind, data) in [
            (
                "ui.profiles.snapshot",
                json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
            ),
            (
                "ui.overview.snapshot",
                json!({"connections":[{"id":"a","label":"A","kind":"descriptor"}]}),
            ),
        ] {
            a.reads.insert(
                kind.into(),
                Reply {
                    kind: kind.into(),
                    data,
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
        }
        a.wallets.accounts = State {
            generation: Some(a.book_generation),
            scope: a.expected_scope(),
            ..Default::default()
        };
        a
    }
    fn groups() -> Value {
        json!({"groups":[{"group":ID,"label":"Treasury","network":"regtest","balance_msat":9007199254741000i64,"accounts":[
            {"wallet":"a","name":"A","script":"wsh","required":2,"total":3,"index":0,"path":"m/48'/1'/0'/2'","available":true},
            {"wallet":"b","name":"B","script":"tr","index":1,"available":true}]}]})
    }
    #[test]
    fn activity_only_appends_a_contiguous_matching_snapshot() {
        for (page, version, valid) in [(1, "v1", true), (1, "v2", false), (2, "v1", false)] {
            let mut a = setup();
            let (id, ticket) = inject_ticket(&mut a, pro::CONFIG, "wallets.accounts.activity");
            a.wallets.accounts.page = Some(Page {
                group: ID.into(),
                loading: Some(ticket),
                expanded: Some(0),
                data: json!({"page":0,"entries":[1],"version":"v1","total":2,"more":true}),
                ..Default::default()
            });
            answer(
                &mut a,
                &id,
                pro::CONFIG,
                json!({"group":ID,"version":version,"page":page,"entries":[2],"total":2,"more":false}),
            );
            a.pump();
            let p = a.wallets.accounts.page.as_ref().unwrap();
            assert_eq!(p.failed, !valid);
            assert_eq!(p.expanded, Some(0));
            assert_eq!(
                p.data["entries"],
                if valid { json!([1, 2]) } else { json!([1]) }
            );
        }
    }
    #[test]
    fn old_book_wrong_scope_and_superseded_reads_are_inert() {
        for case in ["book", "profile", "workspace", "lock", "newer", "ok"] {
            let mut a = setup();
            let kind = pro::CONFIG;
            let (id, ticket) = inject_ticket(&mut a, kind, "wallets.accounts.list");
            a.wallets.accounts.loading = Some(ticket);
            match case {
                "book" => a.book_generation += 1,
                "profile" => a.wallets.accounts.scope["profile_id"] = json!("other"),
                "workspace" => a.wallets.accounts.scope["workspace_id"] = Value::Null,
                "lock" => a.locked = true,
                "newer" => a.wallets.accounts.loading = None,
                _ => {}
            }
            answer(&mut a, &id, kind, groups());
            a.pump();
            assert!(a.read(kind).is_none());
            assert_eq!(current(&a).is_some(), case == "ok");
            assert_eq!(parent(&a, "a").is_some(), case == "ok");
            assert!(crate::wallets::route_id(&a).is_none());
            a.book_generation += 1;
            assert!(parent(&a, "a").is_none());
            assert!(current(&a).is_none());
        }
    }

    #[test]
    fn visible_balances_remain_exact_and_masking_forgets_activity_and_the_editor() {
        let mut a = setup();
        a.wallets.accounts.install(&groups());
        let g = current(&a).unwrap();
        assert_eq!(amount(&a, g.balance_msat), "₿ 90071.99254741");
        assert_eq!(amount(&a, None), "—");
        assert!(g.accounts[0].detail(false).contains("m/48'"));
        assert!(!g.accounts[0].detail(true).contains("m/48'"));
        a.wallets.accounts.page = Some(Page {
            group: ID.into(),
            data: json!({"entries":[{"id":"private"}]}),
            ..Default::default()
        });
        a.wallets.accounts.editor = Some(Default::default());
        a.wallets.accounts.collapsed.insert(ID.into());
        a.prefs.privacy = Privacy::HideAll;
        assert!(poll(&mut a));
        assert!(a.wallets.accounts.page.is_none() && !editing(&a));
        assert_eq!(amount(&a, Some(1234)), amount(&a, None));
        assert!(!poll(&mut a));
        a.wallets.accounts.install(&json!({"groups":[]}));
        assert!(a.wallets.accounts.collapsed.is_empty());
        assert!(parent(&a, "a").is_none());
    }
    #[test]
    fn the_parent_cannot_turn_into_a_payment_or_source_route() {
        let mut a = setup();
        assert_eq!(route(&a), Some(ID));
        a.wallets.accounts.install(&groups());
        assert!(crate::wallets::route_id(&a).is_none());
        assert!(conn::find(&a, ID).is_none());
        for v in [
            "/connections/a",
            "/connections?accounts=a",
            "/connections?accounts=../../",
            "/connections?accounts=secret&wallet=foo",
        ] {
            a.route = Route(v.into());
            assert!(route(&a).is_none());
        }
    }
}
