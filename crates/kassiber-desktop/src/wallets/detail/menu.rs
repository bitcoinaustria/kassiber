//! The native menu gets only generic labels and enablement flags. Recheck
//! the active route and book on every selection, including accelerators.
use super::{Tab, addresses, descriptor, roster};
#[cfg(feature = "pro")]
use super::{draft, overview};
use crate::{app::App, wallets};
use rune::Tx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Add,
    Setup,
    Import,
    SyncAll,
    Sync,
    Page(Tab),
    Signers,
    Descriptor,
    Qr,
    Copy,
    #[cfg(feature = "pro")]
    Receive,
    #[cfg(feature = "pro")]
    Send,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Availability {
    setup: bool,
    public_keys: bool,
    wallet: bool,
    sync_all: bool,
    sync: bool,
    addresses: bool,
    keys: bool,
    descriptor: bool,
    #[cfg(feature = "pro")]
    receive: bool,
    #[cfg(feature = "pro")]
    send: bool,
}

/// A Core probe can finish while a wallet dialog is open. Share the
/// dialog checks without treating a routine page refetch as a cancellation.
pub(super) fn wallet_dialog_open(a: &App) -> bool {
    let d = &a.wallets.detail;
    a.ov.add_open
        || a.wallets.account_groups.editing()
        || wallets::bulk::reviewing(a)
        || a.wallets.sources.clear.is_some()
        || a.wallets.sources.attest.is_some()
        || a.wallets.checks.card.add.is_some()
        || a.wallets.node.open_channel.is_some()
        || d.edit.is_some()
        || d.delete.is_some()
        || d.rollback.is_some()
        || d.archive.is_some()
        || d.cert.open
        || d.reveal.is_some()
        || super::export_open(a)
}

impl Availability {
    pub(crate) fn of(a: &App) -> Self {
        let d = &a.wallets.detail;
        let mut state = Self::default();
        let setup_pending = a.wallets.add.deferred.is_some()
            || a.wallets.list.attach.is_some()
            || a.wallets.list.store_dialog.is_some();
        if a.locked
            || super::switching_book(a)
            || a.onboarding.identity.is_none()
            || a.onboarding.import_root_error.is_some()
            || wallet_dialog_open(a)
            || (setup_pending && a.route.path() == "/connections")
            || wallets::add::submitting(a)
            || !d.list_reads.is_empty()
            // A payment, an address request or a wallet setup owns the page.
            || wallets::focused(a)
            || wallets::add::showing(a)
            || a.wallets.mark.is_some()
            || roster::editing(a)
        {
            return state;
        }
        #[cfg(feature = "pro")]
        if d.draft.is_some() || d.queue.busy() {
            return state;
        }
        #[cfg(feature = "pro")]
        if !d.selected.is_empty() {
            // Picked coins wait for their payment. Nothing else may replace them.
            state.send = !a.shell.settings_open
                && !a.detail.maximized
                && super::current(a).is_some_and(|c| overview::payment_inventory(a, &c).is_some());
            return state;
        }
        // A setup waiting for the list must not block other pages or be
        // overwritten by another command that opens the list.
        state.public_keys = !setup_pending && !a.prefs.hide_sensitive();
        // Only Add goes through Settings' discard and navigation checks.
        if a.shell.settings_open {
            return state;
        }
        state.setup = !setup_pending;
        state.sync_all = !crate::shell::offline(a)
            && !a.busy.processing
            && !d.core_testing
            && !a.wallets.node.fetching
            && (!super::sync_running(a) || a.busy.syncing);
        if d.generation != a.book_generation || a.detail.maximized {
            return state;
        }
        let Some(c) = super::current(a).filter(|c| d.wallet == c.id && !c.is_backend()) else {
            return state;
        };
        state.wallet = true;
        // File imports have no server, and exchange sync stays on its own card.
        state.sync = state.sync_all
            && !a.busy.syncing
            && super::actions::supports_checked_sync(a)
            && wallets::bulk::can_sync(&c)
            && !(super::actions::is_deprecated(a, &c) && super::retired_from_sync(&c))
            // The daemon also checks the ID in the final plan. Suppress the
            // action here when the displayed data already disagrees.
            && super::wallet_detail(a, &c).is_some_and(|w| w["id"] == c.id && w["label"] == c.label)
            && !super::backend_required(a, &c)
            && super::exchange_kind(a, &c).is_none()
            && super::sync_mode(a, &c) != "file_import";
        state.addresses = addresses::available(a, &c);
        state.keys = roster::available(a, &c);
        state.descriptor = !a.prefs.hide_sensitive() && descriptor::available(a, &c);
        #[cfg(feature = "pro")]
        if let Some(inv) = overview::payment_inventory(a, &c) {
            state.receive = true;
            state.send = d.queue.can_send(inv);
        }
        state
    }

    pub(crate) fn enabled(&self, action: Action) -> bool {
        use Action::*;
        match action {
            Add => self.public_keys,
            Setup => self.setup && self.public_keys,
            Import => self.setup,
            SyncAll => self.sync_all,
            Sync => self.sync,
            Page(Tab::Addresses) => self.addresses,
            Page(_) => self.wallet,
            Signers => self.keys,
            Descriptor | Qr | Copy => self.descriptor,
            #[cfg(feature = "pro")]
            Receive => self.receive,
            #[cfg(feature = "pro")]
            Send => self.send,
        }
    }
}

pub(crate) fn run(a: &mut App, tx: &mut Tx, action: Action) {
    use Action::*;
    a.shell.close_popups();
    a.wallets.detail.menu = false;
    match action {
        Add => {
            crate::native::intent::dispatch(a, &crate::native::intent::Intent::Action("add-wallet"))
        }
        Setup | Import => {
            a.navigate("/connections");
            if a.route.path() == "/connections" {
                if action == Import {
                    wallets::add::open_files(a);
                } else {
                    wallets::add::open(a, None);
                }
            }
        }
        SyncAll => crate::native::intent::wallet_sync(a),
        Sync => super::actions::sync_current(a),
        Page(tab) => {
            super::select_tab(a, tab);
            super::restore_position(a, tx);
        }
        Signers => {
            roster::manage(a);
            tx.scroll_to_instant("app-main", 0., 0.);
        }
        Descriptor | Qr | Copy => {
            // The descriptor is shown and copied from Details only.
            super::select_tab(a, Tab::Details);
            descriptor::open(
                a,
                match action {
                    Qr => descriptor::Mode::Qr,
                    Copy => descriptor::Mode::Copy,
                    _ => descriptor::Mode::Text,
                },
            );
        }
        #[cfg(feature = "pro")]
        Receive => draft::start_receive(a),
        #[cfg(feature = "pro")]
        Send => draft::start_payment(a),
    }
}

#[cfg(test)]
pub(crate) fn test_wallet() -> App {
    use crate::app::{Privacy, Reply, Route, tests::quiet_app};
    use serde_json::json;
    let mut a = quiet_app();
    a.sent.clear();
    a.onboarding.identity = Some(Default::default());
    a.daemon_error = None;
    a.daemon_ready = Some(json!({"supported_kinds":["ui.wallets.sync_checked"]}));
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    a.route = Route("/connections/w".into());
    let wallet = json!({
        "id":"w", "label":"Test", "kind":"descriptor", "chain":"bitcoin",
        "syncMode":"backend_descriptor", "backend":{"name":"local"}, "descriptor":true,
        "coverage":{"source_mode":"live"}
    });
    for (kind, data) in [
        ("ui.overview.snapshot", json!({"connections":[wallet]})),
        (
            "ui.profiles.snapshot",
            json!({"activeProfileId":"p", "activeWorkspaceId":"b"}),
        ),
    ] {
        a.reads.insert(
            kind.into(),
            Reply {
                kind: kind.into(),
                data,
                error: None,
                error_detail: Default::default(),
                elapsed: Default::default(),
            },
        );
    }
    let d = &mut a.wallets.detail;
    d.generation = a.book_generation;
    d.wallet = "w".into();
    d.wallets = super::Read::Ready(vec![wallet]);
    d.policy = roster::Policy::Ready {
        required: 1,
        total: 1,
    };
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{Privacy, Route},
        native::menu::{Gate, MenuState, fire},
    };
    use serde_json::json;

    #[test]
    fn deletion_confirms_the_reviewed_source_once_and_rejects_a_stale_book() {
        for stale in [true, false] {
            let mut a = test_wallet();
            a.encrypted = true;
            super::super::actions::open_delete(&mut a);
            assert!(a.sent.is_empty());
            if stale {
                a.reads.get_mut("ui.profiles.snapshot").unwrap().data["activeProfileId"] =
                    json!("another");
            }
            super::super::actions::submit_delete(&mut a);
            if stale {
                assert!(a.sent.is_empty());
                assert!(a.wallets.detail.delete.is_none());
                continue;
            }
            super::super::actions::submit_delete(&mut a);
            assert_eq!(a.sent.len(), 1);
            let args = &a.sent[0].1;
            assert_eq!(args["expected_wallet_id"], "w");
            assert_eq!(args["confirm_wallet"], "Test");
            assert_eq!(args["expected_scope"], a.expected_scope());
            assert!(args.get("auth_response").is_none());
        }
    }
    #[test]
    fn sync_only_starts_on_selection_and_targets_the_current_wallet_once() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        let state = MenuState::of(&a);
        assert!(state.enabled(Gate::Wallet(Action::Sync)));
        let _ = crate::native::menu::items(&state);
        assert!(a.sent.is_empty());
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        assert_eq!(a.sent.len(), 1);
        let (kind, args) = &a.sent[0];
        assert_eq!(kind, "ui.wallets.sync_checked");
        assert_eq!(args["process_journals"], false);
        assert_eq!(args["wallet"], "Test");
        assert_eq!(args["expected_wallet_id"], "w");
        assert_eq!(args["expected_scope"], a.expected_scope());
        assert_eq!(args["force_full"], false);
        assert!(args.get("all").is_none());
    }

    #[test]
    fn a_legacy_daemon_cannot_receive_a_single_wallet_sync() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        assert!(MenuState::of(&a).enabled(Gate::Wallet(Action::Sync)));
        for ready in [None, Some(json!({"supported_kinds":["ui.wallets.sync"]}))] {
            a.daemon_ready = ready;
            let state = MenuState::of(&a);
            assert!(!state.enabled(Gate::Wallet(Action::Sync)));
            assert!(state.enabled(Gate::Wallet(Action::SyncAll)));
            fire(&mut a, &mut tx, "kassiber:wallet:sync");
            super::super::sync_now(&mut a);
            assert!(a.sent.is_empty());
            assert!(a.wallets.detail.sync_error.is_some());
        }
    }

    #[test]
    fn refresh_after_exit_rechecks_the_daemon_and_the_original_wallet() {
        use crate::app::tests::{answer, drop_answers};
        for case in [
            "ready", "legacy", "switched", "left", "reset", "changed", "offline", "no_ready",
        ] {
            let mut a = test_wallet();
            a.daemon_error = Some("exited".into());
            assert!(!MenuState::of(&a).enabled(Gate::Wallet(Action::Sync)));
            super::super::sync_now(&mut a);
            super::super::sync_now(&mut a);
            assert_eq!(a.sent.len(), 1);
            assert_eq!(a.sent[0].0, "ui.network.offline");
            let id = a.pending.keys().next().unwrap().clone();
            drop_answers(&mut a);
            if case != "no_ready" {
                a.daemon_error = None;
                let kind = if case == "legacy" {
                    "ui.wallets.sync"
                } else {
                    "ui.wallets.sync_checked"
                };
                a.daemon_ready = Some(json!({"supported_kinds":[kind]}));
            }
            if case == "switched" {
                a.shell.switching_profile = Some("next".into());
            }
            if case == "left" {
                a.wallets.detail.leave();
            }
            if case == "reset" {
                a.reset_book_state();
            }
            if case == "changed" {
                a.wallets.detail.wallets = super::super::Read::Ready(vec![
                    json!({"id":"other","label":"Test","backend":{"name":"local"}}),
                ]);
            }
            answer(
                &mut a,
                &id,
                "ui.network.offline",
                json!({
                    "offline":case == "offline", "environment_blocked":false
                }),
            );
            a.pump();
            if case == "ready" {
                assert_eq!(a.sent.len(), 2);
                assert_eq!(a.sent[1].0, "ui.wallets.sync_checked");
                assert_eq!(a.sent[1].1["expected_wallet_id"], "w");
                assert_eq!(a.sent[1].1["expected_scope"], a.expected_scope());
            } else {
                assert_eq!(a.sent.len(), 1, "{case}");
                if matches!(case, "left" | "reset" | "changed") {
                    assert_eq!(
                        a.wallets.detail.sync_error.is_some(),
                        case == "changed",
                        "{case}"
                    );
                }
            }
        }
    }

    #[test]
    fn reconnect_rescan_checks_the_live_backend_before_probing_core() {
        use crate::app::tests::{answer, drop_answers};
        for case in [
            "same",
            "reassigned",
            "changed_during_probe",
            "edit_pending",
            "left",
            "left_during_probe",
        ] {
            let mut a = test_wallet();
            let mut row = json!({"id":"w","label":"Test","birthday":"2024-01-01",
                "backend":{"name":"first", "kind":"bitcoinrpc"}});
            a.wallets.detail.wallets = super::super::Read::Ready(vec![row.clone()]);
            a.daemon_error = Some("exited".into());
            super::super::actions::sync(&mut a, true);
            let reply = |a: &mut App, kind: &str, data: serde_json::Value| {
                let id = a
                    .pending
                    .iter()
                    .find(|(_, (_, k, _))| k == kind)
                    .unwrap()
                    .0
                    .clone();
                drop_answers(a);
                a.daemon_error = None;
                answer(a, &id, kind, data);
                a.pump();
            };
            reply(
                &mut a,
                "ui.network.offline",
                json!({"offline":false,"environment_blocked":false}),
            );
            assert_eq!(a.sent[1].0, "ui.wallets.list");
            assert_eq!(a.sent[1].1["expected_scope"], a.expected_scope());
            if case == "reassigned" {
                row["backend"]["name"] = json!("next");
            }
            if case == "left" {
                a.wallets.detail.leave();
            }
            reply(&mut a, "ui.wallets.list", json!({"wallets":[row]}));
            if matches!(case, "left" | "reassigned") {
                assert_eq!(a.sent.len(), 2);
                assert_eq!(a.wallets.detail.sync_error.is_some(), case == "reassigned");
                continue;
            }
            assert_eq!(a.sent[2].0, "ui.backends.bitcoinrpc.test");
            assert_eq!(a.sent[2].1["backend"], "first");
            assert_eq!(a.sent[2].1["expected_scope"], a.expected_scope());
            if case == "changed_during_probe" {
                row["backend"]["name"] = json!("next");
                a.wallets.detail.wallets = super::super::Read::Ready(vec![row]);
            }
            if case == "edit_pending" {
                super::super::actions::open_edit(&mut a);
                let edit = a.wallets.detail.edit.as_mut().unwrap();
                edit.backend = "next".into();
                super::super::actions::submit_edit(&mut a);
                assert_eq!(a.sent.last().unwrap().0, "ui.wallets.update");
                assert_eq!(a.sent.last().unwrap().1["backend"], "next");
            }
            if case == "left_during_probe" {
                a.wallets.detail.leave();
            }
            let before = a.sent.len();
            reply(
                &mut a,
                "ui.backends.bitcoinrpc.test",
                json!({"reachable":true,"pruned":false}),
            );
            if case == "same" {
                assert_eq!(a.sent[3].0, "ui.wallets.sync_checked");
                assert_eq!(a.sent[3].1["force_full"], true);
            } else {
                assert_eq!(a.sent.len(), before, "{case}");
                assert_eq!(
                    a.wallets.detail.sync_error.is_some(),
                    case != "left_during_probe",
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn detail_refresh_keeps_the_journal_step_with_the_same_id_guard() {
        let mut a = test_wallet();
        super::super::sync_now(&mut a);
        assert_eq!(a.sent.len(), 1);
        let (kind, args) = &a.sent[0];
        assert_eq!(kind, "ui.wallets.sync_checked");
        assert_eq!(args["process_journals"], true);
        assert_eq!(args["expected_wallet_id"], "w");
    }

    #[test]
    fn sync_needs_matching_live_wallet_data() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        for wallet in [
            json!({"id":"w","label":"Renamed","backend":{"name":"local"}}),
            json!({"id":"other","label":"Test","backend":{"name":"local"}}),
            json!({"id":"w","label":"Test","sync_mode":"file_import"}),
            json!({"id":"w","label":"Test","kind":"kraken","backend":{"name":"exchange"}}),
        ] {
            a.wallets.detail.wallets = super::super::Read::Ready(vec![wallet]);
            fire(&mut a, &mut tx, "kassiber:wallet:sync");
        }
        assert!(a.sent.is_empty());
    }

    fn shortcut(a: &mut App, key: char, shift: bool) {
        let mut event = rune::KeyEvent {
            key: rune::Key::Command(key),
            mods: Default::default(),
        };
        event.mods.shift = shift;
        assert!(crate::on_key(a, &event, &mut Tx::default()));
    }

    #[test]
    fn address_tab_requires_a_fresh_local_read_and_respects_privacy() {
        let mut a = test_wallet();
        super::super::select_tab(&mut a, Tab::Addresses);
        assert_eq!(a.wallets.detail.tab, Tab::Addresses);
        assert_eq!(
            a.sent
                .iter()
                .filter(|(kind, _)| kind == "ui.wallets.addresses")
                .count(),
            2
        );
        shortcut(&mut a, 't', true);
        assert_eq!(a.wallets.detail.tab, Tab::Transactions);
        a.locked = true;
        super::super::select_tab(&mut a, Tab::Addresses);
        assert_eq!(a.wallets.detail.tab, Tab::Transactions);
        assert_eq!(a.sent.len(), 2);
    }

    #[test]
    fn wallet_commands_wait_for_book_switches_started_outside_the_shell() {
        for kind in [
            "ui.profiles.switch",
            "ui.projects.select",
            "ui.projects.create",
        ] {
            let mut a = test_wallet();
            let mut tx = Tx::default();
            crate::app::tests::inject(&mut a, kind, "test.switch");
            a.sent.clear();
            fire(&mut a, &mut tx, "kassiber:wallet:sync");
            shortcut(&mut a, 'r', false);
            assert!(a.sent.is_empty(), "{kind}");
            shortcut(&mut a, 'i', true);
            assert!(!a.ov.add_open, "{kind}");
            assert_eq!(a.route.path(), "/connections/w");
        }
    }

    #[test]
    fn a_deferred_setup_leaves_wallet_navigation_and_sync_available() {
        let mut a = test_wallet();
        a.wallets.add.deferred = Some("descriptor");
        a.wallets.detail.tab = Tab::Details;
        shortcut(&mut a, 'i', true);
        assert!(!a.ov.add_open);
        shortcut(&mut a, 't', true);
        assert_eq!(a.wallets.detail.tab, Tab::Transactions);
        shortcut(&mut a, 'r', false);
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, "ui.freshness.run");
        assert_eq!(a.wallets.add.deferred, Some("descriptor"));
    }

    #[test]
    fn keyboard_navigation_and_import_use_the_native_gates() {
        let mut a = test_wallet();
        shortcut(&mut a, 'd', true);
        assert_eq!(a.wallets.detail.tab, Tab::Details);
        shortcut(&mut a, 'c', true);
        assert_eq!(a.wallets.detail.tab, Tab::Coins);
        shortcut(&mut a, 't', true);
        assert_eq!(a.wallets.detail.tab, Tab::Transactions);
        assert!(a.sent.is_empty());
        shortcut(&mut a, 'i', true);
        assert_eq!(a.ov.add_selected, Some("csv"));
        shortcut(&mut a, 'a', true);
        assert!(a.wallets.add.deferred.is_none());
        assert_eq!(a.ov.add_selected, Some("csv"));
        assert!(
            !a.sent
                .iter()
                .any(|(kind, _)| kind.contains("sync") || kind == "ui.freshness.run")
        );
    }

    #[test]
    fn sync_all_keeps_the_existing_menu_and_title_bar_scopes() {
        for keyboard in [false, true] {
            let mut a = test_wallet();
            let run = |a: &mut App| {
                if keyboard {
                    shortcut(a, 'r', false);
                } else {
                    fire(a, &mut Tx::default(), "kassiber:workflow:sync-all");
                }
            };
            a.shell.settings_open = true;
            run(&mut a);
            assert!(a.sent.is_empty());
            a.shell.settings_open = false;
            run(&mut a);
            run(&mut a);
            assert_eq!(a.sent.len(), 1);
            let (kind, args) = &a.sent[0];
            assert_eq!(kind, "ui.freshness.run");
            assert_eq!(args["all"], true);
            assert_eq!(args["force_full"], false);
            assert_eq!(a.shell.run.exchanges, keyboard);
        }
    }

    #[test]
    fn native_commands_follow_the_visible_wallet_and_recheck_before_dispatch() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        let state = MenuState::of(&a);
        for action in [
            Action::Import,
            Action::Page(Tab::Transactions),
            Action::Page(Tab::Coins),
            Action::Page(Tab::Details),
            Action::Page(Tab::Addresses),
            Action::Signers,
            Action::Copy,
        ] {
            assert!(state.enabled(Gate::Wallet(action)), "{action:?}");
        }
        fire(&mut a, &mut tx, "kassiber:wallet:details");
        assert_eq!(a.wallets.detail.tab, Tab::Details);
        a.shell.settings_open = true;
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor-copy");
        a.shell.settings_open = false;
        a.prefs.privacy = Privacy::HideAmounts;
        fire(&mut a, &mut tx, "kassiber:workflow:add-wallet");
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor-copy");
        assert!(a.wallets.add.deferred.is_none());
        a.prefs.privacy = Privacy::Normal;
        a.route = Route("/connections/other".into());
        fire(&mut a, &mut tx, "kassiber:wallet:coins");
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        assert_eq!(a.wallets.detail.tab, Tab::Details);
        a.route = Route("/connections/w".into());
        a.book_generation += 1;
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        a.wallets.detail.generation = a.book_generation;
        a.reads.insert(
            "ui.network.offline".into(),
            crate::app::Reply {
                kind: "ui.network.offline".into(),
                data: json!({"offline":true}),
                error: None,
                error_detail: Default::default(),
                elapsed: Default::default(),
            },
        );
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        fire(&mut a, &mut tx, "kassiber:workflow:sync-all");
        a.locked = true;
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor-qr");
        fire(&mut a, &mut tx, "kassiber:workflow:connections-imports");
        assert!(a.sent.is_empty());
        assert!(!a.ov.add_open);
        a.locked = false;
        fire(&mut a, &mut tx, "kassiber:workflow:connections-imports");
        assert!(a.ov.add_open);
        assert_eq!(a.ov.add_selected, Some("csv"));
    }

    #[cfg(feature = "pro")]
    #[test]
    fn payment_menu_reuses_the_draft_and_never_replaces_it() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        a.prefs.experimental_pro = false;
        a.wallets.detail.utxos = super::super::Read::Ready(json!({
            "wallet":{"id":"w","kind":"descriptor","chain":"bitcoin","network":"signet","backend":{"kind":"electrum"}},
            "freshness":{"status":"current"},
            "utxos":[{"asset":"BTC","confirmation_status":"confirmed","outpoint":"op:1","amount_sat":10000}]
        }));
        fire(&mut a, &mut tx, "kassiber:wallet:send");
        assert!(a.wallets.detail.draft.is_none());
        a.prefs.experimental_pro = true;
        assert!(Availability::of(&a).enabled(Action::Receive));
        assert!(Availability::of(&a).enabled(Action::Send));
        a.wallets.detail.selected.insert("op:1".into(), 10000);
        fire(&mut a, &mut tx, "kassiber:wallet:overview");
        assert_eq!(a.wallets.detail.selected.len(), 1);
        fire(&mut a, &mut tx, "kassiber:wallet:send");
        assert!(a.wallets.detail.draft.is_some());
        assert!(!Availability::of(&a).enabled(Action::Receive));
        fire(&mut a, &mut tx, "kassiber:wallet:receive");
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor");
        fire(&mut a, &mut tx, "kassiber:wallet:sync");
        assert!(a.sent.is_empty());
    }
}
