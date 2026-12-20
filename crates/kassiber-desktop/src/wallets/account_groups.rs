//! A group is a summary above the account table. Only real accounts open a
//! connection page, participate in totals or expose source actions.
use super::{add::exchange::model::format_msat_as_btc, conn, detail::ui};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tc, tr},
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic,
        oneline::{Cut, revealed},
    },
};
use rune::{El, TextEdit, col, row, text};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod editor;

#[derive(Deserialize)]
struct Account {
    wallet: String,
    name: String,
    available: bool,
    #[serde(default)]
    selected: bool,
    balance_msat: Option<i64>,
}

#[derive(Deserialize)]
struct Group {
    group: String,
    label: String,
    accounts: Vec<Account>,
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
    expanded: BTreeSet<String>,
    failed: bool,
    editor: Option<editor::Editor>,
}

impl State {
    pub(super) fn editing(&self) -> bool {
        self.editor.is_some()
    }

    fn same_book(&self, a: &App) -> bool {
        a.route.path() == "/connections"
            && !a.locked
            && !a.prefs.hide_sensitive()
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
    if a.route.path() != "/connections" || a.locked || a.prefs.hide_sensitive() {
        let changed = a.wallets.account_groups.generation.is_some();
        if changed {
            a.wallets.account_groups = State::default();
        }
        return changed;
    }
    if a.wallets.account_groups.current(a) {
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
        expanded: std::mem::take(&mut state.expanded),
        ..Default::default()
    };
    true
}

pub(super) fn on_reply(a: &mut App, tag: &str, r: &Reply) {
    if !tag.starts_with("wallets.groups.") {
        return;
    }
    // These reads belong only to the requesting page or editor.
    a.reads.remove_unique(&r.kind);
    let state = &a.wallets.account_groups;
    // A submitted write still belongs to this editor if a refresh started
    // before its response. Reads must match the generation as well.
    if !state.same_book(a) || (tag != "wallets.groups.save" && !state.current(a)) {
        return;
    }
    match tag {
        "wallets.groups.list" if state.loading.as_ref().is_some_and(|t| t.answers(a)) => {
            let state = &mut a.wallets.account_groups;
            state.loading = None;
            let groups = serde_json::from_value(r.data["groups"].clone());
            state.failed = r.error.is_some() || groups.is_err();
            state.groups = groups.unwrap_or_default();
        }
        "wallets.groups.options" | "wallets.groups.save"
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
    if !a.wallets.account_groups.current(a) {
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

fn group_row(a: &App, tk: &Tk, g: &Group) -> El {
    let expanded = a.wallets.account_groups.expanded.contains(&g.group);
    let id = g.group.clone();
    let toggle = id.clone();
    let count = tc("connections:accountGroups.count", g.accounts.len(), &[]);
    let total = amount(g.balance_msat);
    let mut panel = col().w_full().gap(tk.r(0.35)).child(
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.65))
            .flex_wrap()
            .child(
                row()
                    .key(format!("account-group-{id}"))
                    .role("button")
                    .focusable(true)
                    .label(format!("{} · {count} · {total}", g.label))
                    .center_y()
                    .gap(tk.r(0.5))
                    .grow(1.)
                    .w(0.)
                    .min_w(tk.r(9.))
                    .padding(tk.r(0.4))
                    .radius(tk.r(0.4))
                    .hover(tk.accent)
                    .child(ic(
                        if expanded {
                            &I::CHEVRON_DOWN
                        } else {
                            &I::CHEVRON_RIGHT
                        },
                        tk.r(1.),
                        tk.muted_fg,
                    ))
                    .child(
                        revealed(g.label.clone(), Cut::Middle)
                            .font(tk.tsm(600.))
                            .color(tk.fg)
                            .shrink(),
                    )
                    .child(ui::badge_secondary(tk, &count))
                    .on_press(move |a: &mut App| {
                        let set = &mut a.wallets.account_groups.expanded;
                        if !set.remove(&toggle) {
                            set.insert(toggle.clone());
                        }
                    }),
            )
            .child(text(total).font(tk.tsm(550.)).color(tk.fg))
            .child(
                button(
                    tk,
                    format!("manage-{id}"),
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &key("manageShort"),
                    true,
                )
                .on_press(move |a: &mut App| manage(a, Some(id.clone()))),
            ),
    );
    let warning = if g.overlap {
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
    if let Some(w) = warning {
        panel = panel.child(
            text(key(w))
                .color(tk.warn.text)
                .font(tk.tsm(400.))
                .wrap()
                .w_full(),
        );
    }
    if expanded {
        for c in &g.accounts {
            let wallet = c.wallet.clone();
            let balance = if c.available {
                amount(c.balance_msat)
            } else {
                key("unavailable")
            };
            panel = panel.child(
                row()
                    .w_full()
                    .center_y()
                    .key(format!("group-wallet-{wallet}"))
                    .role("button")
                    .focusable(true)
                    .label(format!("{} · {balance}", c.name))
                    .gap(tk.r(0.5))
                    .padding(tk.r(0.45))
                    .pl(tk.r(2.))
                    .radius(tk.r(0.4))
                    .hover(tk.accent)
                    .child(
                        revealed(c.name.clone(), Cut::Middle)
                            .font(tk.tsm(450.))
                            .color(tk.fg)
                            .grow(1.)
                            .w(0.),
                    )
                    .child(text(balance).font(tk.tsm(400.)).color(tk.muted_fg))
                    .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                    .on_press(move |a: &mut App| a.navigate(&format!("/connections/{wallet}"))),
            );
        }
    }
    panel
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
                    true,
                )
                .on_press(|a: &mut App| manage(a, None)),
            ),
    );
    for g in &state.groups {
        card = card.child(group_row(a, tk, g));
    }
    Some(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };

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
}
