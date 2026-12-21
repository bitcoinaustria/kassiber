//! Wallet row actions and store-wide archive/restore. Fix the reviewed wallets and
//! book before sending one scoped command at a time.
use super::{
    add::exchange,
    conn::{self, Conn},
    coverage,
    detail::{self, ui},
    groups::{self, Group},
};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use rune::{El, TextEdit, col, text};
use serde_json::{Value, json};
use std::collections::{BTreeSet, VecDeque};

#[derive(Default)]
pub struct State {
    review: Option<Review>,
    input: TextEdit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Sync,
    Archive,
    Restore,
    Rename,
}

impl Action {
    fn label(self) -> String {
        t(match self {
            Self::Sync => "connections:manage.sync",
            Self::Archive => "connections:detail.archive.confirm",
            Self::Restore => "connections:detail.archive.restore",
            Self::Rename => "connections:manage.rename",
        })
    }

    fn applies(self, c: &Conn) -> bool {
        !c.is_backend()
            && !c.id.trim().is_empty()
            && match self {
                Self::Sync => can_sync(c),
                Self::Archive => !c.deprecated,
                Self::Restore => c.deprecated,
                Self::Rename => true,
            }
    }
}

pub fn can_sync(c: &Conn) -> bool {
    !c.is_backend()
        && c.status != "syncing"
        && c.coverage
            .as_ref()
            .is_some_and(|v| matches!(coverage::mode(v), "live" | "hybrid"))
}

struct Review {
    store: Option<Group>,
    action: Action,
    scope: Value,
    targets: VecDeque<Conn>,
    total: usize,
    pending: Option<Ticket>,
    stop_after_current: bool,
    dismissed: bool,
    error: Option<String>,
}

/// A dismissed review still owns the in-flight request.
pub(super) fn pending_exchange(app: &App) -> Option<&str> {
    let review = app.wallets.list.bulk.review.as_ref()?;
    review.pending.as_ref()?;
    let target = review.targets.front()?;
    (review.action == Action::Sync && exchange::model::is_kind(&target.kind))
        .then_some(target.id.as_str())
}

fn current_store(app: &App, key: &str) -> Option<Group> {
    let list = &app.wallets.list;
    if list.groups_failed
        || list.groups_ticket.is_some()
        || list.groups_generation != Some(app.book_generation)
    {
        return None;
    }
    groups::parse(list.groups()?)
        .into_iter()
        .find(|g| g.key == key)
}

/// A wallet may have several roles in a store. The core counts all stores
/// across servers, even when search or a filter hides one of them.
fn exclusive_ids(g: &Group) -> BTreeSet<&str> {
    g.wallets
        .iter()
        .filter(|m| m.store_count == 1)
        .map(|m| m.wallet_id.as_str())
        .collect()
}

pub fn store_targets(app: &App, g: &Group, action: Action) -> VecDeque<Conn> {
    if !matches!(action, Action::Archive | Action::Restore) {
        return VecDeque::new();
    }
    let ids = exclusive_ids(g);
    conn::all(app)
        .into_iter()
        .filter(|c| ids.contains(c.id.as_str()) && action.applies(c))
        .collect()
}

pub fn open_store(app: &mut App, action: Action, key: &str) {
    app.wallets.list.row_menu = None;
    let Some(g) = current_store(app, key) else {
        changed(app);
        return;
    };
    let targets = store_targets(app, &g, action);
    review(app, action, targets, Some(g));
}

pub fn open(app: &mut App, action: Action, id: &str) {
    app.wallets.list.row_menu = None;
    let targets = conn::find(app, id)
        .filter(|c| action.applies(c))
        .into_iter()
        .collect();
    review(app, action, targets, None);
}

fn changed(app: &mut App) {
    let progress = app.wallets.list.bulk.review.as_ref().and_then(|r| {
        let done = r.total - r.targets.len();
        (done > 0).then(|| {
            tr(
                "connections:manage.stopped",
                &[("done", &done.to_string()), ("total", &r.total.to_string())],
            )
        })
    });
    close(app);
    app.toast(
        ToastTone::Error,
        &t("connections:manage.changed"),
        progress,
        None,
    );
    app.refresh_reads();
}

fn review(app: &mut App, action: Action, targets: VecDeque<Conn>, store: Option<Group>) {
    if app.wallets.list.bulk.review.is_some() {
        return;
    }
    let Some(first) = targets.front() else {
        changed(app);
        return;
    };
    if action == Action::Sync && detail::sync_running_for(app, &first.id) {
        return;
    }
    let scope = app.expected_scope();
    let state = &mut app.wallets.list.bulk;
    state.input = if action == Action::Rename {
        TextEdit::new(&first.label)
    } else {
        TextEdit::default()
    };
    state.review = Some(Review {
        store,
        action,
        scope,
        total: targets.len(),
        targets,
        pending: None,
        stop_after_current: false,
        dismissed: false,
        error: None,
    });
}

fn stop_after_current(app: &mut App) {
    let state = &mut app.wallets.list.bulk;
    if let Some(r) = &mut state.review
        && r.pending.is_some()
        && r.targets.len() > 1
    {
        r.stop_after_current = true;
        state.input = Default::default();
    }
}

fn close(app: &mut App) {
    let state = &mut app.wallets.list.bulk;
    if state.review.as_ref().is_some_and(|r| r.pending.is_some()) {
        return;
    }
    state.review = None;
    state.input = Default::default();
}

/// Navigation dismisses the prompt and clears secrets immediately. The
/// in-flight write still owns its ticket until we can reconcile the reply.
pub fn leave(state: &mut State) {
    state.input = Default::default();
    if let Some(r) = &mut state.review
        && r.pending.is_some()
    {
        r.dismissed = true;
        r.stop_after_current = r.targets.len() > 1;
    } else {
        state.review = None;
    }
}

pub(super) fn reviewing(app: &App) -> bool {
    app.wallets.list.bulk.review.is_some()
}

pub fn escape(app: &mut App) -> bool {
    if app
        .wallets
        .list
        .bulk
        .review
        .as_ref()
        .is_none_or(|r| r.dismissed)
    {
        return false;
    }
    close(app);
    true
}

const TAG: &str = "wallets.list.action";

fn submit(app: &mut App) {
    let state = &app.wallets.list.bulk;
    let Some(r) = &state.review else { return };
    if r.pending.is_some() || r.error.is_some() {
        return;
    }
    let Some(c) = r.targets.front() else { return };
    if app.expected_scope() != r.scope
        || ["workspace_id", "profile_id"]
            .iter()
            .any(|key| r.scope[*key].as_str().is_none_or(str::is_empty))
        || app.locked
        || r.store.as_ref().is_some_and(|store| {
            current_store(app, &store.key).is_none_or(|now| {
                let ids = exclusive_ids(&now);
                now.backend != store.backend
                    || now.store_id != store.store_id
                    || r.targets
                        .iter()
                        .any(|target| !ids.contains(target.id.as_str()))
            })
        })
        || conn::find(app, &c.id)
            .is_none_or(|now| now.label != c.label || now.kind != c.kind || !r.action.applies(&now))
    {
        changed(app);
        return;
    }
    // A title-bar refresh can have reached this wallet since the menu opened.
    if r.action == Action::Sync && detail::sync_running_for(app, &c.id) {
        close(app);
        return;
    }
    let mut args = json!({"wallet":c.id,"expected_scope":r.scope});
    let kind = match r.action {
        Action::Sync if exchange::model::is_kind(&c.kind) => {
            let wallet = c.id.clone();
            exchange::manual_started(app, &wallet);
            "ui.connections.exchange.sync"
        }
        Action::Sync => "ui.wallets.sync",
        Action::Rename => {
            let label = state.input.text.trim();
            if label.is_empty() || label == c.label {
                return;
            }
            args["label"] = json!(label);
            "ui.wallets.update"
        }
        Action::Archive | Action::Restore => {
            args["deprecated"] = json!(r.action == Action::Archive);
            if let Some(store) = &r.store {
                args["expected_exclusive_store"] =
                    json!({"backend":store.backend,"store_id":store.store_id});
            }
            args["auth_response"] = if app.encrypted {
                if state.input.text.is_empty() {
                    return;
                }
                json!({"passphrase_secret":state.input.text})
            } else {
                json!({"plaintext_change_ack":detail::CHANGE_ACK})
            };
            "ui.wallets.update"
        }
    };
    let ticket = app.send_ticket(kind, args, TAG);
    if let Some(r) = &mut app.wallets.list.bulk.review {
        r.pending = Some(ticket);
    }
}

pub fn on_reply(app: &mut App, tag: &str, reply: &Reply) {
    if tag != TAG {
        return;
    }
    let Some(r) = app.wallets.list.bulk.review.as_ref() else {
        return;
    };
    if !r.pending.as_ref().is_some_and(|ticket| ticket.answers(app)) {
        return;
    }
    let Some(c) = r.targets.front() else { return };
    let mut error = reply.error.clone();
    let syncing_exchange = pending_exchange(app).map(str::to_owned);
    if syncing_exchange.is_some()
        && let Some(message) = &reply.error
    {
        if super::reimport::Refusal::of(&reply.error_detail).is_some() {
            let (id, label) = (c.id.clone(), c.label.clone());
            app.wallets.list.bulk.review = None;
            exchange::refresh::card_follows(app, &id, reply);
            exchange::sync_paused(app, &label);
            app.refresh_reads();
            return;
        }
        let detail = exchange::model::ErrorInfo::from_reply(&reply.error_detail, Some(message));
        error = Some(exchange::error_text(
            exchange::provider_name(&c.kind),
            &detail,
        ));
    }
    if r.action == Action::Sync && error.is_none() {
        let journals = &reply.data["journals"];
        if syncing_exchange.is_none() {
            let res = reply.data["results"]
                .as_array()
                .and_then(|v| v.iter().find(|row| row["wallet"] == c.label));
            if !res.is_some_and(|v| v["status"] == "synced") {
                error = Some(crate::shell::maint::describe_wallet_sync(
                    res, &c.label, journals,
                ));
            }
        }
        if !journals.is_null() {
            crate::shell::maint::record_journal_step(app, journals);
        }
    }
    if let Some(wallet) = syncing_exchange {
        exchange::refresh::card_follows(app, &wallet, reply);
    }
    let state = &mut app.wallets.list.bulk;
    let Some(r) = &mut state.review else { return };
    r.pending = None;
    let Some(c) = r.targets.pop_front() else {
        return;
    };
    if let Some(msg) = error {
        r.error = Some(format!("{} — {}", c.label, msg));
    }
    // A refusal (especially failed re-authentication) stops the batch. Never replay
    // earlier successes or send the same incorrect passphrase to every wallet.
    if r.error.is_some() {
        if r.dismissed {
            let error = r.error.take();
            let title = tr(
                "connections:manage.stopped",
                &[
                    ("done", &(r.total - r.targets.len() - 1).to_string()),
                    ("total", &r.total.to_string()),
                ],
            );
            close(app);
            app.toast(ToastTone::Error, &title, error, Some("wallet-list-action"));
            app.refresh_reads();
            return;
        }
        state.input = Default::default();
        app.refresh_reads();
    } else if r.stop_after_current {
        let msg = tr(
            "connections:manage.stopped",
            &[
                ("done", &(r.total - r.targets.len()).to_string()),
                ("total", &r.total.to_string()),
            ],
        );
        close(app);
        app.toast(ToastTone::Info, &msg, None, Some("wallet-list-action"));
        app.refresh_reads();
    } else if !r.targets.is_empty() {
        submit(app);
    } else {
        let msg = tc("connections:manage.done", r.total, &[]);
        close(app);
        app.toast(ToastTone::Success, &msg, None, Some("wallet-list-action"));
        app.refresh_reads();
    }
}

pub fn mount(app: &App, tk: &Tk, layer: &mut Vec<El>) {
    let state = &app.wallets.list.bulk;
    let Some(r) = state.review.as_ref().filter(|r| !r.dismissed) else {
        return;
    };
    let busy = r.pending.is_some();
    let failed = r.error.is_some();
    let title = r.action.label();
    let text_key = match r.action {
        Action::Sync => "connections:manage.syncBody",
        Action::Archive => "connections:manage.archiveBody",
        Action::Restore => "connections:manage.restoreBody",
        Action::Rename => "connections:manage.newName",
    };
    let mut body = col().w_full().gap(tk.r(0.875));
    if let Some(error) = &r.error {
        body = body
            .child(ui::dialog_header(
                tk,
                &title,
                &tr(
                    "connections:manage.stopped",
                    &[
                        ("done", &(r.total - r.targets.len() - 1).to_string()),
                        ("total", &r.total.to_string()),
                    ],
                ),
            ))
            .child(crate::ui::error_line(tk, error));
    } else {
        body = body.child(ui::dialog_header(tk, &title, &t(text_key)));
        if let Some(g) = &r.store {
            let identity = format!(
                "{} · {} · {}",
                g.name(),
                groups::server_label(app, &g.backend),
                g.store_id
            );
            body = body
                .child(
                    text(identity)
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w_full(),
                )
                .child(ui::helper(tk, &t("connections:manage.storeScope")));
        }
        let names = r
            .targets
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        body = body.child(
            text(names)
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    if busy {
        body = body.child(ui::helper(
            tk,
            &tr(
                "connections:manage.progress",
                &[
                    ("done", &(r.total - r.targets.len()).to_string()),
                    ("total", &r.total.to_string()),
                ],
            ),
        ));
    }
    let secure = matches!(r.action, Action::Archive | Action::Restore) && app.encrypted;
    let rename = r.action == Action::Rename;
    if !failed && !busy && (secure || rename) {
        let name = t(if secure {
            "connections:detail.reveal.passphrase"
        } else {
            "connections:manage.newName"
        });
        body = body.child(ui::input_submit(
            tk,
            "wallets-review-input",
            &state.input,
            &name,
            &name,
            |a| &mut a.wallets.list.bulk.input,
            secure,
            submit,
        ));
    }
    let can_stop = busy && r.targets.len() > 1;
    let mut footer = vec![
        button(
            tk,
            "wallets-review-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t(if failed {
                "connections:storeMethods.done"
            } else if r.stop_after_current {
                "connections:manage.stopping"
            } else if can_stop {
                "connections:manage.stop"
            } else {
                "common:actions.cancel"
            }),
            !busy || (can_stop && !r.stop_after_current),
        )
        .on_press(if can_stop { stop_after_current } else { close }),
    ];
    if !failed {
        let enabled = !busy
            && (!secure || !state.input.text.is_empty())
            && (!rename
                || (!state.input.text.trim().is_empty()
                    && r.targets
                        .front()
                        .is_some_and(|c| c.label != state.input.text.trim())));
        let mut confirm = button(
            tk,
            "wallets-review-confirm",
            Variant::Default,
            Size::Sm,
            None,
            &title,
            enabled,
        )
        .busy(busy);
        if enabled {
            confirm = confirm.on_press(submit);
        }
        footer.push(confirm);
    }
    ui::dialog(
        app,
        tk,
        layer,
        "wallets-review",
        tk.r(30.0),
        &title,
        body.child(ui::dialog_footer(tk, footer)),
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.route = crate::app::Route("/connections".into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(json!({"activeProfileId":"p","activeWorkspaceId":"w"}), None),
        );
        a.reads.insert("ui.overview.snapshot".into(),crate::scene_reply(json!({"connections":[
            {"id":"a","label":"Cafe","kind":"lnd","coverage":{"source_mode":"live"}},
            {"id":"b","label":"Reserve","kind":"descriptor","coverage":{"source_mode":"live"}},
            {"id":"c","label":"Export","kind":"bitstamp","coverage":{"source_mode":"file"}},
            {"id":"d","label":"Closed","kind":"address","deprecated":true}
        ]}),None));
        a.wallets.list.groups_generation = Some(a.book_generation);
        *a.wallets.list.groups_mut() = Some(json!({"groups":[
            {"key":"shop","backend":"west","store_id":"same","wallets":[
                {"wallet_id":"a","store_count":1},{"wallet_id":"a","store_count":1},
                {"wallet_id":"b","store_count":1},{"wallet_id":"c","store_count":2},
                {"wallet_id":"d","store_count":1}]},
            {"key":"second","backend":"east","store_id":"same","wallets":[
                {"wallet_id":"c","store_count":2}]}
        ]}));
        a
    }
    fn requests(a: &App) -> Vec<String> {
        a.pending
            .iter()
            .filter(|(_, r)| r.0 == TAG)
            .map(|(id, _)| id.clone())
            .collect()
    }
    #[test]
    fn sync_from_the_wallet_menu_targets_only_one_live_wallet() {
        let mut a = page();
        assert!(!can_sync(&conn::find(&a, "c").unwrap()));
        open(&mut a, Action::Sync, "a");
        assert!(requests(&a).is_empty());
        assert_eq!(a.wallets.list.bulk.review.as_ref().unwrap().total, 1);
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        assert_eq!(a.pending[&id].1, "ui.wallets.sync");
        assert_eq!(a.sent_args[&id]["wallet"], "a");
        assert_eq!(a.sent_args[&id]["expected_scope"], a.expected_scope());
        assert!(a.sent_args[&id].get("all").is_none());
        let reply = crate::scene_reply(
            json!({"results":[{"wallet":"Cafe","status":"error"}]}),
            None,
        );
        a.deliver_as(TAG, &id, reply);
        assert_eq!(requests(&a).len(), 1);
        assert!(a.wallets.list.bulk.review.as_ref().unwrap().error.is_some());
    }
    fn exchange_page() -> App {
        let mut a = page();
        a.reads.insert("ui.overview.snapshot".into(), crate::scene_reply(json!({
            "connections":[{"id":"api","label":"Broker","kind":"kraken","coverage":{"source_mode":"live"}}]
        }), None));
        a
    }

    #[test]
    fn menu_sync_and_title_bar_count_the_same_wallet_once_in_either_order() {
        use crate::wallets::add::exchange::{self, refresh};
        for menu_first in [true, false] {
            let mut a = exchange_page();
            let start = |app: &mut App| {
                open(app, Action::Sync, "api");
                submit(app);
                assert_eq!(requests(app).len(), 1);
            };
            if menu_first {
                start(&mut a);
            }
            refresh::sync_after_refresh(&mut a);
            let connections = ["first", "api", "last"]
                .map(|id| json!({"wallet_id":id, "backend_configured":true, "has_api_key":true}));
            refresh::on_reply(
                &mut a,
                "wallets.exchange.refresh_status",
                &crate::scene_reply(json!({"connections":connections}), None),
            );
            assert_eq!(refresh::refresh_running(&a), Some("first"));
            if !menu_first {
                start(&mut a);
            }
            let c = conn::find(&a, "api").unwrap();
            exchange::sync_prime(&mut a, &c);
            assert!(exchange::sync_pending(&a));
            exchange::run_sync(&mut a);
            assert_eq!(
                a.sent
                    .iter()
                    .filter(|(kind, args)| kind == "ui.connections.exchange.sync"
                        && args["wallet"] == "api")
                    .count(),
                1
            );
            refresh::on_reply(
                &mut a,
                "wallets.exchange.refresh_sync",
                &crate::scene_reply(json!({"imported":0}), None),
            );
            assert_eq!(refresh::refresh_running(&a), Some("last"));
        }
    }

    #[test]
    fn menu_sync_reports_the_same_wait_as_the_exchange_card() {
        use crate::app::tests::{answer_error, drop_answers};
        let mut a = exchange_page();
        let c = conn::find(&a, "api").unwrap();
        crate::wallets::add::exchange::sync_prime(&mut a, &c);
        open(&mut a, Action::Sync, "api");
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        assert_eq!(a.pending[&id].1, "ui.connections.exchange.sync");
        drop_answers(&mut a);
        answer_error(
            &mut a,
            &id,
            json!({
                "code":"rate_limited","message":"provider diagnostic","details":{"retry_after_seconds":47}
            }),
        );
        a.pump();
        let notice = a
            .wallets
            .list
            .bulk
            .review
            .as_ref()
            .unwrap()
            .error
            .as_deref()
            .unwrap();
        assert!(notice.contains("Kraken") && notice.contains("47"));
        assert!(!notice.contains("provider diagnostic"));
        let card = &a.wallets.add.exchange.sync;
        assert_eq!(
            card.last_error.as_ref().unwrap().code.as_deref(),
            Some("rate_limited")
        );
        assert!(!crate::wallets::add::exchange::sync_pending(&a));
        assert_eq!(
            a.sent
                .iter()
                .filter(|(kind, args)| kind == "ui.connections.exchange.status"
                    && args["wallet"] == "api")
                .count(),
            2
        );
    }
    #[test]
    fn store_action_uses_unique_exclusive_wallets_and_rechecks_before_sending() {
        let mut a = page();
        a.wallets.list.server = "west".into();
        a.wallets.list.query = TextEdit::new("Cafe");
        open_store(&mut a, Action::Archive, "shop");
        let review = a.wallets.list.bulk.review.as_ref().unwrap();
        assert_eq!(
            review
                .targets
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        a.wallets.list.groups_mut().as_mut().unwrap()["groups"][0]["wallets"][2]["store_count"] =
            json!(2);
        submit(&mut a);
        assert!(requests(&a).is_empty());
        assert!(a.wallets.list.bulk.review.is_none());
        open(&mut a, Action::Archive, "c");
        submit(&mut a);
        assert_eq!(a.sent_args[&requests(&a)[0]]["wallet"], "c");
    }
    #[test]
    fn a_stale_group_snapshot_cannot_authorize_an_archive() {
        let mut a = page();
        a.wallets.list.groups_failed = true;
        open_store(&mut a, Action::Archive, "shop");
        assert!(a.wallets.list.bulk.review.is_none());
        assert!(requests(&a).is_empty());
        let mut a = page();
        open_store(&mut a, Action::Archive, "shop");
        a.book_generation += 1;
        submit(&mut a);
        assert!(a.wallets.list.bulk.review.is_none());
        assert!(requests(&a).is_empty());
    }

    #[test]
    fn archives_are_serial_authenticated_and_stop_on_refusal() {
        let mut a = page();
        a.encrypted = true;
        open_store(&mut a, Action::Archive, "shop");
        assert_eq!(a.wallets.list.bulk.review.as_ref().unwrap().total, 2);
        submit(&mut a);
        assert!(requests(&a).is_empty());
        a.wallets.list.bulk.input = TextEdit::new("example");
        submit(&mut a);
        submit(&mut a);
        let first = requests(&a);
        assert_eq!(first.len(), 1);
        let args = &a.sent_args[&first[0]];
        assert_eq!(args["wallet"], "a");
        assert_eq!(args["deprecated"], true);
        assert_eq!(args["auth_response"]["passphrase_secret"], "example");
        a.deliver_as(TAG, &first[0], crate::scene_reply(json!({}), None));
        let next = requests(&a)
            .into_iter()
            .find(|id| !first.contains(id))
            .unwrap();
        assert_eq!(a.sent_args[&next]["wallet"], "b");
        a.deliver_as(TAG, &next, crate::scene_reply(Value::Null, Some("failed")));
        assert!(a.wallets.list.bulk.input.text.is_empty());

        assert_eq!(requests(&a).len(), 2);
    }
    #[test]
    fn leaving_stops_after_the_pending_write_and_refreshes_the_new_page() {
        let mut a = page();
        open_store(&mut a, Action::Archive, "shop");
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        let generation = a.book_generation;
        crate::wallets::on_leave(&mut a, "/connections");
        a.route = crate::app::Route("/overview".into());
        assert!(a.wallets.list.bulk.review.as_ref().unwrap().dismissed);
        a.deliver_as(TAG, &id, crate::scene_reply(json!({}), None));
        assert!(a.wallets.list.bulk.review.is_none());
        assert_eq!(requests(&a).len(), 1);
        let revision = a
            .pending
            .iter()
            .find(|(_, r)| r.0 == "app.revision")
            .unwrap()
            .0
            .clone();
        a.deliver_as(
            "app.revision",
            &revision,
            crate::scene_reply(json!({"revision":"after"}), None),
        );
        assert!(a.book_generation > generation);
    }

    #[test]
    fn a_changed_group_reports_the_completed_writes() {
        let mut a = page();
        open_store(&mut a, Action::Archive, "shop");
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        a.wallets.list.groups_failed = true;
        a.deliver_as(TAG, &id, crate::scene_reply(json!({}), None));
        assert_eq!(requests(&a).len(), 1);
        assert_eq!(
            a.toasts.last().unwrap().body,
            Some(tr(
                "connections:manage.stopped",
                &[("done", "1"), ("total", "2")]
            ))
        );
    }

    #[test]
    fn stopping_waits_for_the_current_wallet_and_skips_the_rest() {
        let mut a = page();
        open_store(&mut a, Action::Archive, "shop");
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        stop_after_current(&mut a);
        assert!(a.wallets.list.bulk.review.is_some());
        a.deliver_as(TAG, &id, crate::scene_reply(json!({}), None));
        assert!(a.wallets.list.bulk.review.is_none());

        assert_eq!(requests(&a).len(), 1);
    }
    #[test]
    fn restore_and_rename_only_touch_the_named_wallet_and_recheck_scope() {
        let mut a = page();
        open_store(&mut a, Action::Restore, "shop");
        submit(&mut a);
        let id = requests(&a).pop().unwrap();
        assert_eq!(
            a.sent_args[&id],
            json!({"wallet":"d","deprecated":false,"expected_exclusive_store":{"backend":"west","store_id":"same"},"expected_scope":a.expected_scope(),"auth_response":{"plaintext_change_ack":detail::CHANGE_ACK}})
        );
        a.deliver_as(TAG, &id, crate::scene_reply(json!({}), None));
        open(&mut a, Action::Rename, "a");
        a.wallets.list.bulk.input = TextEdit::new("Shop node");
        a.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] = json!("q");
        submit(&mut a);
        assert_eq!(requests(&a).len(), 1);
        open(&mut a, Action::Rename, "a");
        a.wallets.list.bulk.input = TextEdit::new("Shop node");
        submit(&mut a);
        let second = requests(&a).into_iter().find(|v| v != &id).unwrap();
        assert_eq!(
            a.sent_args[&second],
            json!({"wallet":"a","label":"Shop node","expected_scope":a.expected_scope()})
        );
    }
}
