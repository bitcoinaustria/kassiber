//! Native wallet commands read the active page only. No wallet labels,
//! key material or payment details are sent to the OS menu.
use super::{Tab, addresses, descriptor, overview, signers};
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
    book: bool,
    public_keys: bool,
    wallet: bool,
    sync_all: bool,
    sync: bool,
    keys: bool,
    descriptor: bool,
    #[cfg(feature = "pro")]
    receive: bool,
    #[cfg(feature = "pro")]
    send: bool,
}

impl Availability {
    pub(crate) fn of(a: &App) -> Self {
        let d = &a.wallets.detail;
        let mut state = Self::default();
        if a.locked
            || a.shell.settings_open
            || a.ov.add_open
            || a.shell.switching_profile.is_some()
            || a.onboarding.import_root_error.is_some()
            || wallets::focused(a)
            || a.wallets.mark.is_some()
            || wallets::accounts::editing(a)
            || a.wallets.list.attach.is_some()
            || a.wallets.list.store_dialog.is_some()
            || wallets::bulk::reviewing(a)
            || a.wallets.sources.clear.is_some()
            || a.wallets.sources.attest.is_some()
            || a.wallets.checks.card.add.is_some()
            || d.edit.is_some()
            || d.delete.is_some()
            || d.rollback.is_some()
            || d.archive.is_some()
            || d.cert.open
            || d.reveal.is_some()
            || d.output.is_some()
            || d.addresses.export.is_some()
            || signers::editing(a)
        {
            return state;
        }
        #[cfg(feature = "pro")]
        if d.draft.is_some() || d.queue.busy() {
            return state;
        }
        state.book = d.selected.is_empty();
        state.public_keys = state.book && !a.prefs.hide_sensitive();
        state.sync_all = state.book
            && !crate::shell::offline(a)
            && !a.busy.processing
            && (!super::sync_running(a) || a.busy.syncing);
        if d.generation != a.book_generation || a.detail.maximized {
            return state;
        }
        let Some(c) = super::current(a).filter(|c| d.wallet == c.id && overview::active(c)) else {
            return state;
        };
        state.wallet = state.book;
        state.sync = state.sync_all
            && !super::backend_required(a, &c)
            && wallets::RefreshTarget::current(a).is_some_and(|t| !t.busy);
        state.keys = state.wallet && signers::available(a, &c);
        state.descriptor = !a.prefs.hide_sensitive()
            && descriptor::bitcoin(a, &c)
            && super::wallet_detail(a, &c).is_some_and(|w| w["descriptor"] == true);
        #[cfg(feature = "pro")]
        if overview::eligible(a, &c)
            && !super::sync_running(a)
            && let Some(inv) = d.utxos.ready().filter(|v| super::draft::available(v))
        {
            state.receive = true;
            state.send = !d.selected.is_empty() || d.queue.can_send(inv);
        }
        state
    }

    pub(crate) fn enabled(&self, action: Action) -> bool {
        use Action::*;
        match action {
            Add | Setup => self.public_keys,
            Import => self.book,
            SyncAll => self.sync_all,
            Sync => self.sync,
            Page(Tab::Addresses) | Signers => self.keys,
            Page(_) => self.wallet,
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
    a.wallets.detail.view_menu = false;
    match action {
        Add => crate::native::intent::add_wallet(a),
        Setup => wallets::pro::start(a),
        SyncAll => crate::native::intent::wallet_sync(a),
        Import => {
            a.navigate("/connections");
            if a.route.path() == "/connections" {
                wallets::add::open_files(a);
            }
        }
        Sync => {
            if let Some(target) = wallets::RefreshTarget::current(a) {
                target.run(a);
            }
        }
        Descriptor => descriptor::open(a, descriptor::Mode::Text),
        Qr => descriptor::open(a, descriptor::Mode::Qr),
        Copy => descriptor::copy(a),
        #[cfg(feature = "pro")]
        Receive => super::draft::start_receive(a),
        #[cfg(feature = "pro")]
        Send => super::draft::start_payment(a),
        Page(tab) => {
            if tab == Tab::Addresses {
                addresses::open(a);
            } else {
                overview::select(a, tab);
            }
            tx.scroll_to_instant("app-main", 0., 0.);
        }
        Signers => {
            signers::manage(a);
            tx.scroll_to_instant("app-main", 0., 0.);
        }
    }
}

#[cfg(test)]
pub(super) fn test_wallet() -> App {
    use crate::app::{Privacy, Reply, Route, tests::quiet_app};
    use serde_json::json;
    let mut a = quiet_app();
    a.sent.clear();
    a.onboarding.identity = Some(Default::default());
    a.locked = false;
    a.prefs.privacy = Privacy::Normal;
    a.route = Route("/connections/w".into());
    let wallet =
        json!({"id":"w","label":"Test","kind":"descriptor","chain":"bitcoin","descriptor":true});
    for (kind, data) in [
        ("ui.overview.snapshot", json!({"connections":[wallet]})),
        ("ui.profiles.snapshot", json!({"activeProfileId":"p"})),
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
    d.policy = signers::Policy::Ready {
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
        assert_eq!(kind, "ui.wallets.sync");
        assert_eq!(args["wallet"], "Test");
        assert_eq!(args["force_full"], false);
        assert!(args.get("all").is_none());
    }

    #[test]
    fn native_commands_follow_the_visible_wallet_and_recheck_before_dispatch() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        let state = MenuState::of(&a);
        for action in [
            Action::Import,
            Action::Page(Tab::Addresses),
            Action::Signers,
            Action::Copy,
            Action::Page(Tab::Details),
        ] {
            assert!(state.enabled(Gate::Wallet(action)), "{action:?}");
        }
        fire(&mut a, &mut tx, "kassiber:wallet:details");
        assert_eq!(a.wallets.detail.tab, Tab::Details);
        a.shell.settings_open = true;
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor-copy");
        a.shell.settings_open = false;
        a.prefs.privacy = Privacy::HideAmounts;
        fire(&mut a, &mut tx, "kassiber:wallet:descriptor-copy");
        a.prefs.privacy = Privacy::Normal;
        a.route = Route("/connections/other".into());
        fire(&mut a, &mut tx, "kassiber:wallet:addresses");
        a.route = Route("/connections/w".into());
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
