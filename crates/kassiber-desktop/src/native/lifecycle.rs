//! Native interruptions, exit requests and external actions. Never infer consent from focus.
use super::{
    intent::{self, Intent},
    menu::{Gate, MenuState},
};
use crate::{
    app::App,
    i18n::t,
    settings::{self, controls, subpage},
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{CloseResponse, El, PowerEvent, QuitReason, QuitResponse, Tx, col, row};

#[derive(Clone, Debug, PartialEq)]
pub enum Prompt {
    Journal(u64, serde_json::Value),
    Close,
    Quit,
}

fn conceal(a: &mut App) {
    crate::shell::sidebar::dismiss(a);
    settings::effects::conceal_secrets(a);
    a.shell.close_popups();
    a.native.find = None;
    a.native.commands = None;
    crate::wallets::detail::conceal(a);
}

pub fn focus(a: &mut App, focused: bool, tx: &mut Tx) {
    if a.settings.prefs.hide_in_background {
        tx.instant();
    }
    if focused && a.settings.prefs.hide_in_background && !a.locked && !settings::showing(a) {
        tx.scroll_to_instant("app-main", 0., a.nav.main.get());
        if a.route.path() == "/transactions" {
            tx.scroll_to_instant("txs-scroll", 0., a.nav.table.get());
        }
    }
    settings::effects::window_focus(a, focused);
    if !focused {
        conceal(a);
    }
}

pub fn visible(a: &mut App, visible: bool, tx: &mut Tx) {
    a.native.hidden = !visible;
    if a.settings.prefs.hide_in_background {
        tx.instant();
    }
    if !visible {
        conceal(a);
    }
}

pub fn power(a: &mut App, event: PowerEvent, tx: &mut Tx) {
    if !matches!(
        event,
        PowerEvent::WillSleep | PowerEvent::ScreenLocked | PowerEvent::SessionInactive
    ) {
        return;
    }
    conceal(a);
    if a.locked && !a.lock.submitting && !a.lock.touch_submitting {
        a.lock.reset_credentials();
    }
    a.secrets.auto_prompt_pending = false;
    subpage::cancel_journal(a);
    a.native.prompt = None;
    a.native.pending.clear();
    a.native.pending_since = None;
    crate::osleaks::clipboard::clear_held(Some(tx));
    if a.settings.prefs.lock_on_sleep
        && a.onboarding.identity.is_some()
        && (!a.locked || a.lock.submitting || a.lock.touch_submitting)
        && (a.encrypted || settings::effects::encrypted(a))
    {
        a.lock_session(true);
    }
}

fn journal_allowed(a: &App) -> bool {
    !a.switching()
        && !a.busy.processing
        && !a.busy.syncing
        && MenuState::of(a).enabled(Gate::Workspace)
}

pub(super) fn ask_journal(a: &mut App) {
    if a.native.prompt.is_none() && journal_allowed(a) {
        a.native.prompt = Some(Prompt::Journal(a.session, a.expected_scope()));
    }
}

fn valid(a: &App, p: &Prompt) -> bool {
    match p {
        Prompt::Journal(session, scope) => {
            a.session == *session && journal_allowed(a) && *scope == a.expected_scope()
        }
        _ => true,
    }
}

pub(super) fn poll(a: &mut App) -> bool {
    if a.native.prompt.as_ref().is_some_and(|p| !valid(a, p)) {
        a.native.prompt = None;
        return true;
    }
    false
}

pub(super) fn taskbar(a: &App) -> rune::TaskbarProgress {
    use rune::TaskbarProgress as P;
    if !a.settings.prefs.desktop_notifications || a.locked || a.switching() {
        P::None
    } else if a.native.prompt.is_some() {
        P::Paused
    } else if work_in_progress(a) {
        P::Busy
    } else if a.native.failed_in_background {
        P::Error
    } else {
        P::None
    }
}

/// Only a generic indicator is sent to the OS, for explicitly started work.
pub fn work_in_progress(a: &App) -> bool {
    a.busy.syncing
        || a.busy.processing
        || a.pending.values().any(|(_, kind, _)| {
            kind.starts_with("ui.reports.export_")
                || matches!(
                    kind.as_str(),
                    "ui.backup.apply"
                        | "ui.backup.export"
                        | "ui.wallets.import_file"
                        | "ui.wallets.import_samourai"
                        | "ui.documents.import_report"
                        | "ui.documents.import_statement"
                        | "ui.metadata.bip329.import"
                )
        })
}
pub fn busy(a: &App) -> bool {
    work_in_progress(a)
        || a.detail.saving()
        || a.onboarding.submitting
        || a.reports.books.submitting
        || a.settings.backend.saving
        || a.pending.values().any(|(_, kind, _)| {
            matches!(
                kind.as_str(),
                "ui.secrets.security_key"
                    | "ui.secrets.change_passphrase"
                    | "ui.secrets.init"
                    | "ui.profiles.update"
                    | "ui.profiles.delete"
                    | "ui.profiles.reset_data"
                    | "ui.workspace.delete"
            )
        })
}

fn dirty(a: &App) -> bool {
    a.detail.unsaved()
        || settings::showing(a)
            && (subpage::changes(a) > 0
                || (a.reports.books.form.page && crate::reports::books::settings::page_changed(a)))
}

fn interrupt(a: &mut App, p: Prompt) -> bool {
    if !dirty(a) && !busy(a) {
        return false;
    }
    a.native.prompt = Some(p);
    true
}

pub fn close(a: &mut App, _: &mut Tx) -> CloseResponse {
    if interrupt(a, Prompt::Close) {
        CloseResponse::Defer
    } else {
        CloseResponse::Close
    }
}

pub fn quit(a: &mut App, reason: QuitReason, _: &mut Tx) -> QuitResponse {
    if reason != QuitReason::SessionEnd && interrupt(a, Prompt::Quit) {
        a.native.deferred_quit = true;
        QuitResponse::Defer
    } else {
        QuitResponse::Quit
    }
}

fn cancel(a: &mut App) {
    a.native.prompt = None;
}

pub(super) fn confirm(a: &mut App, tx: &mut Tx) {
    let Some(p) = a.native.prompt.take() else {
        return;
    };
    if !valid(a, &p) {
        return;
    }
    match p {
        Prompt::Close => tx.close_window(),
        Prompt::Quit => {
            a.native.deferred_quit = false;
            tx.quit()
        }
        Prompt::Journal(session, scope) => {
            let i = Intent::Action("process-journals");
            if settings::showing(a) {
                subpage::leave(a, subpage::After::Journal(session, scope));
            } else {
                intent::dispatch(a, &i);
            }
        }
    }
}

/// Recovery skips normal commands, but the OS may still be waiting for an exit decision.
pub(crate) fn recovery_overlay(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    if matches!(a.native.prompt, Some(Prompt::Close | Prompt::Quit)) {
        overlay(a, tk, layer);
    }
}

pub(super) fn overlay(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(p) = a.native.prompt.as_ref().filter(|p| valid(a, p)) else {
        return;
    };
    let (heading, action, style) = match p {
        Prompt::Journal(..) => (
            "chrome:desktop.journal",
            "chrome:desktop.process",
            Variant::Default,
        ),
        Prompt::Close => (
            "chrome:desktop.close",
            "chrome:desktop.leave",
            Variant::Destructive,
        ),
        Prompt::Quit => (
            "chrome:desktop.quit",
            "chrome:desktop.exit",
            Variant::Destructive,
        ),
    };
    let mut body = col()
        .w_full()
        .gap(tk.r(1.))
        .role("alertdialog")
        .label(t(heading))
        .child(controls::dialog_title(tk, t(heading)));
    if matches!(p, Prompt::Journal(..)) {
        body = body.child(controls::muted(tk, t("chrome:desktop.link")));
    } else {
        if dirty(a) {
            body = body.child(controls::muted(tk, t("chrome:desktop.unsaved")));
        }
        if busy(a) {
            body = body.child(controls::muted(tk, t("chrome:desktop.busy")));
        }
    }
    let expected = p.clone();
    body = body.child(
        row()
            .w_full()
            .gap(tk.r(0.5))
            .justify_end()
            .child(
                button(
                    tk,
                    "native-cancel",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    true,
                )
                .autofocus()
                .on_press(cancel),
            )
            .child(
                button(
                    tk,
                    "native-approve",
                    style,
                    Size::Sm,
                    None,
                    &t(action),
                    true,
                )
                .on_press(move |a: &mut App, tx: &mut Tx| {
                    if a.native.prompt.as_ref() == Some(&expected) {
                        confirm(a, tx)
                    }
                }),
            ),
    );
    controls::dialog(
        a,
        tk,
        layer,
        "native-confirm",
        tk.r(28.),
        body,
        cancel,
        true,
    );
}

/// Only a hidden main window follows the user between Spaces. Never move a visible
/// window or retain the temporary collection behavior after ordering it forward.
#[cfg(target_os = "macos")]
pub(super) fn reopen_hidden() {
    use objc2::{MainThreadMarker, class, msg_send, runtime::AnyObject};
    let Some(_main) = MainThreadMarker::new() else {
        return;
    };
    let Some(number) = crate::persist::window::handle().and_then(|h| h.window_number()) else {
        return;
    };
    // SAFETY: executed synchronously on the main thread. The window belongs to this
    // application and is looked up anew on every invocation, never retained across turns.
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        if app.is_null() {
            return;
        }
        let window: *mut AnyObject = msg_send![app,windowWithWindowNumber:number as isize];
        if window.is_null() {
            return;
        }
        let hidden: bool = msg_send![app, isHidden];
        let visible: bool = msg_send![window, isVisible];
        if visible && !hidden {
            return;
        }
        const JOIN_ALL: usize = 1;
        const MOVE_TO_ACTIVE: usize = 2;
        let original: usize = msg_send![window, collectionBehavior];
        let temporary = (original & !JOIN_ALL) | MOVE_TO_ACTIVE;
        let _: () = msg_send![window,setCollectionBehavior:temporary];
        let _: () = msg_send![window,orderFront:std::ptr::null_mut::<AnyObject>()];
        let _: () = msg_send![window,setCollectionBehavior:original];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    #[test]
    fn taskbar_is_generic_opt_in_and_clears_on_lock() {
        use rune::TaskbarProgress as P;
        let mut a = quiet_app();
        a.busy.syncing = true;
        assert_eq!(taskbar(&a), P::None);
        a.settings.prefs.desktop_notifications = true;
        assert_eq!(taskbar(&a), P::Busy);
        a.native.prompt = Some(Prompt::Quit);
        assert_eq!(taskbar(&a), P::Paused);
        a.native.prompt = None;
        a.busy.syncing = false;
        a.native.failed_in_background = true;
        assert_eq!(taskbar(&a), P::Error);
        a.locked = true;
        assert_eq!(taskbar(&a), P::None);
    }

    #[test]
    fn interruptions_hide_credentials_without_discarding_the_draft_or_unlocking() {
        let mut a = quiet_app();
        let mut tx = Tx::default();
        for event in [
            None,
            Some(PowerEvent::ScreenLocked),
            Some(PowerEvent::WillSleep),
            Some(PowerEvent::SessionInactive),
        ] {
            a.onboarding
                .reveal
                .extend(["corePassword", "folder-factor", "passphrase"]);
            a.onboarding.import_reveal = true;
            a.lock.revealed = true;
            if let Some(e) = event {
                power(&mut a, e, &mut tx);
            } else {
                focus(&mut a, false, &mut tx);
            }
            focus(&mut a, true, &mut tx);
            assert!(
                a.onboarding.reveal.is_empty() && !a.onboarding.import_reveal && !a.lock.revealed
            );
            assert!(!a.locked);
        }
        a.onboarding.identity = Some(Default::default());
        a.encrypted = true;
        power(&mut a, PowerEvent::ScreenLocked, &mut tx);
        assert!(!a.locked);
        a.settings.prefs.lock_on_sleep = true;
        power(&mut a, PowerEvent::WillSleep, &mut tx);
        power(&mut a, PowerEvent::ScreenLocked, &mut tx);
        power(&mut a, PowerEvent::DidWake { user: true }, &mut tx);
        power(&mut a, PowerEvent::ScreenUnlocked, &mut tx);
        assert!(a.locked && !a.secrets.auto_prompt_pending);
        assert_eq!(a.sent.iter().filter(|(k, _)| k == "daemon.lock").count(), 1);
    }

    #[test]
    fn closing_checks_unparked_inputs_and_parked_saves() {
        let mut a = quiet_app();
        crate::txdetail::open(&mut a, "a", "details");
        a.detail.tag.text = "draft".into();
        assert!(dirty(&a));
        a.detail.tag.text.clear();
        a.detail.split_notes.text = "draft".into();
        assert!(dirty(&a));
        a.detail.split_notes.text.clear();
        a.detail.open.as_mut().unwrap().saving = true;
        a.detail.tabs[a.detail.active_tab].pinned = true;
        crate::txdetail::open(&mut a, "b", "details");
        assert!(!a.detail.open.as_ref().unwrap().saving && busy(&a));
        assert!(matches!(
            close(&mut a, &mut Tx::default()),
            CloseResponse::Defer
        ));
    }

    #[test]
    fn journal_confirmation_is_single_use_and_bound_to_the_open_book() {
        for case in ["cancel", "locked", "session", "book", "busy", "accept"] {
            let mut a = quiet_app();
            a.onboarding.identity = Some(Default::default());
            let book =
                |id: &str| crate::scene_reply(serde_json::json!({"activeProfileId":id}), None);
            a.reads.insert("ui.profiles.snapshot".into(), book("one"));
            ask_journal(&mut a);
            assert!(a.native.prompt.is_some() && !a.busy.processing);
            match case {
                "cancel" => cancel(&mut a),
                "locked" => a.locked = true,
                "session" => a.session += 1,
                "book" => {
                    a.reads.insert("ui.profiles.snapshot".into(), book("two"));
                }
                "busy" => a.busy.syncing = true,
                _ => {}
            }
            confirm(&mut a, &mut Tx::default());
            assert_eq!(a.busy.processing, case == "accept");
            assert!(a.native.prompt.is_none());
        }
    }

    #[test]
    fn recovery_shows_deferred_exit_decisions_only() {
        let mut a = quiet_app();
        let tk = Tk::new(true, 1.);
        let mut layer = Vec::new();
        a.native.prompt = Some(Prompt::Journal(a.session, a.expected_scope()));
        recovery_overlay(&a, &tk, &mut layer);
        assert!(layer.is_empty());
        for prompt in [Prompt::Close, Prompt::Quit] {
            a.native.prompt = Some(prompt);
            recovery_overlay(&a, &tk, &mut layer);
            assert!(!layer.is_empty());
            layer.clear();
        }
    }

    #[test]
    fn quit_guards_drafts_and_active_work_but_allows_logout() {
        let mut a = quiet_app();
        let mut tx = Tx::default();
        assert!(matches!(close(&mut a, &mut tx), CloseResponse::Close));
        a.busy.processing = true;
        assert!(matches!(
            quit(&mut a, QuitReason::User, &mut tx),
            QuitResponse::Defer
        ));
        assert!(matches!(
            quit(&mut a, QuitReason::SessionEnd, &mut tx),
            QuitResponse::Quit
        ));
        cancel(&mut a);
        a.busy.processing = false;
        a.onboarding.identity = Some(Default::default());
        settings::open_section(&mut a, "bitcoin#addBackend");
        a.settings.backend.name.text = "Draft".into();
        assert!(matches!(close(&mut a, &mut tx), CloseResponse::Defer));
        cancel(&mut a);
        assert_eq!(a.settings.backend.name.text, "Draft");
    }
}
