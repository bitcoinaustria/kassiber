//! Explicit public output descriptor handoff. No descriptor on page load,
//! and no raw configuration or authentication response on this path.
mod qr;
use super::{Tab, local, ui};
use crate::new_export::{SaveError, write_new};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
    icons as I,
    osleaks::clipboard::Publication,
    theme::Tk,
    ui::button::{Size, Variant, button, icon_button},
    wallets::conn::Conn,
};
use rune::{El, Tx, col, row, text};
use serde_json::json;
use std::rc::Rc;
use zeroize::Zeroizing;

pub(super) const TAG: &str = "wallets.detail.output_descriptor";
const KIND: &str = "ui.wallets.output_descriptor";
const COPY: &str = "wd-reveal-inline";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Copy,
    Text,
    Qr,
}

pub(super) struct Output {
    wallet: String,
    generation: u64,
    mode: Mode,
    pending: Option<Ticket>,
    copy: Option<(rune::SecretCopy, f64)>,
    value: Option<Rc<Zeroizing<String>>>,
    qr: Option<qr::Frames>,
    /// The account and policy the daemon named, while the wallet keeps an export history.
    pub(super) binding: Option<(String, String)>,
}

impl Drop for Output {
    fn drop(&mut self) {
        // A dismissed or invalidated view must not publish a queued write later.
        if let Some((handle, _)) = &self.copy
            && handle.state() == rune::SecretState::Pending
        {
            handle.clear_now();
        }
    }
}

pub(super) fn available(a: &App, c: &Conn) -> bool {
    c.kind == "descriptor"
        && super::wallet_chain(a, c) == "bitcoin"
        && super::wallet_detail(a, c).is_some_and(|w| w["id"] == c.id && w["descriptor"] == true)
}

fn visible(a: &App) -> bool {
    let d = &a.wallets.detail;
    !a.locked
        && !a.switching()
        && !a.prefs.hide_sensitive()
        && !a.shell.settings_open
        && !a.ov.add_open
        && d.tab == Tab::Details
        && d.generation == a.book_generation
        && super::current(a).is_some_and(|c| c.id == d.wallet && available(a, &c))
}

pub(super) fn open(a: &mut App, mode: Mode) {
    if !visible(a) || a.wallets.detail.output.is_some() {
        return;
    }
    let wallet = a.wallets.detail.wallet.clone();
    let pending = a.send_ticket(
        KIND,
        json!({"wallet":wallet, "expected_scope": a.expected_scope()}),
        TAG,
    );
    a.wallets.detail.output = Some(Box::new(Output {
        wallet,
        generation: a.book_generation,
        mode,
        pending: Some(pending),
        copy: None,
        value: None,
        qr: None,
        binding: None,
    }));
}

fn current(a: &App) -> Option<&Output> {
    let d = &a.wallets.detail;
    d.output
        .as_deref()
        .filter(|o| o.wallet == d.wallet && o.generation == a.book_generation && visible(a))
}

fn close(a: &mut App) {
    a.wallets.detail.output = None;
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(o) = current(a) else {
        close(a);
        return;
    };
    if !o.pending.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    let matching = r.error.is_none() && r.kind == KIND && r.data["wallet"] == o.wallet;
    let Some(value) = r.data["descriptor"]
        .as_str()
        .filter(|v| matching && !v.is_empty())
    else {
        close(a);
        a.toast(
            ToastTone::Error,
            &t("connections:detail.reveal.publicUnavailable"),
            None,
            None,
        );
        return;
    };
    a.wallets.detail.local.bind_descriptor(&r.data);
    let o = a.wallets.detail.output.as_mut().unwrap();
    o.pending = None;
    o.binding = r.data["account_id"]
        .as_str()
        .zip(r.data["policy_id"].as_str())
        .filter(|_| r.data["record_exports"] == true)
        .map(|(account, policy)| (account.to_owned(), policy.to_owned()));
    o.value = Some(Rc::new(Zeroizing::new(value.to_owned())));
    if o.mode == Mode::Qr {
        switch(a);
    }
}

fn switch(a: &mut App) {
    if current(a).is_none() {
        close(a);
        return;
    }
    let o = a.wallets.detail.output.as_mut().unwrap();
    if o.qr.take().is_none()
        && let Some(v) = &o.value
    {
        o.qr = qr::Frames::new(v);
        if let Some(qr) = &o.qr {
            let channel = if qr.animated() {
                local::Channel::Bbqr
            } else {
                local::Channel::Qr
            };
            local::export(a, local::Format::Descriptor, channel);
        } else {
            a.toast(
                ToastTone::Error,
                &t("connections:detail.reveal.qrTooLarge"),
                None,
                None,
            );
        }
    }
}

fn copy_ready(a: &mut App, tx: &mut Tx) {
    let Some(value) = current(a)
        .filter(|o| o.copy.is_none())
        .and_then(|o| o.value.as_ref())
    else {
        return;
    };
    let publication = crate::osleaks::clipboard::copy_descriptor(tx, value);
    track_copy(a, tx, publication);
}

fn track_copy(a: &mut App, tx: &mut Tx, publication: Publication) {
    match publication {
        Publication::Complete(copied) => copy_result(a, tx, copied),
        Publication::Queued(handle) => {
            a.wallets.detail.copied = None;
            let o = a.wallets.detail.output.as_mut().unwrap();
            if o.mode == Mode::Copy {
                o.value = None;
            }
            o.copy = Some((handle, a.clock + 5.0));
            tx.wake_after(std::time::Duration::from_millis(30));
        }
    }
}

fn copy_result(a: &mut App, tx: &mut Tx, copied: bool) {
    if copied {
        local::export(
            a,
            local::Format::Descriptor,
            local::Channel::ClipboardRequested,
        );
    }
    if let Some(o) = a.wallets.detail.output.as_mut() {
        o.copy = None;
        if o.mode == Mode::Copy {
            close(a);
        }
    }
    if !copied {
        a.wallets.detail.copied = None;
        a.toast(
            ToastTone::Error,
            &t("connections:detail.reveal.publicCopyFailed"),
            None,
            Some("descriptor-copy"),
        );
        return;
    }
    tx.wake_after(std::time::Duration::from_millis(1500));
    a.wallets.detail.copied = Some((COPY.into(), a.clock + 1.5));
    a.toast(
        ToastTone::Success,
        &t("connections:detail.reveal.publicCopied"),
        Some(t("connections:detail.reveal.privacy")),
        Some("descriptor-copy"),
    );
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if a.wallets.detail.output.is_none() {
        return false;
    }
    let Some(o) = current(a) else {
        close(a);
        return true;
    };
    if let Some((handle, deadline)) = &o.copy {
        match handle.state() {
            rune::SecretState::Pending if a.clock < *deadline => {
                tx.wake_after(std::time::Duration::from_millis(30));
            }
            state => {
                if state == rune::SecretState::Pending {
                    handle.clear_now();
                }
                copy_result(a, tx, state == rune::SecretState::Holding);
                return true;
            }
        }
    } else if o.mode == Mode::Copy && o.value.is_some() {
        copy_ready(a, tx);
        return true;
    }
    a.wallets
        .detail
        .output
        .as_mut()
        .and_then(|o| o.qr.as_mut().zip(o.value.as_ref()))
        .is_some_and(|(q, value)| q.poll(value, tx))
}

fn save(a: &mut App, tx: &mut Tx) {
    let Some(value) = current(a).and_then(|o| o.value.as_ref()) else {
        return;
    };
    // A native picker may outlive this dialog. Never capture the descriptor in it.
    let requested = Rc::downgrade(value);
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("descriptor.txt".into()),
            ..Default::default()
        }
        .filter("TXT", &["txt"]),
        move |a: &mut App, result, _: &mut Tx| finish_save(a, &requested, result),
    );
}

fn finish_save(
    a: &mut App,
    requested: &std::rc::Weak<Zeroizing<String>>,
    result: rune::FileDialogResult,
) {
    let Some(value) = current(a)
        .and_then(|o| o.value.as_ref())
        .filter(|v| requested.ptr_eq(&Rc::downgrade(v)))
    else {
        return;
    };
    let (tone, key) = match result {
        Ok(None) => return,
        Ok(Some(path))
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("txt")) =>
        {
            match write_new(&path, value.as_bytes()) {
                Ok(()) => {
                    local::export(a, local::Format::Descriptor, local::Channel::File);
                    (ToastTone::Success, "connections:detail.reveal.saved")
                }
                Err(SaveError::DirectorySync) => {
                    (ToastTone::Error, "connections:detail.reveal.syncFailed")
                }
                Err(_) => (ToastTone::Error, "connections:detail.reveal.saveError"),
            }
        }
        _ => (ToastTone::Error, "connections:detail.reveal.saveError"),
    };
    a.toast(tone, &t(key), None, None);
}

pub(super) fn controls(a: &App, tk: &Tk) -> El {
    let line = row().w_full().min_w(0.).center_y().gap(tk.r(0.25)).child(
        text(t("connections:detail.reveal.public"))
            .font(tk.txs(500.))
            .color(tk.muted_fg)
            .wrap()
            .w(tk.r(8.5)),
    );
    if !visible(a) {
        return line.child(ui::label(tk, &t("common:state.hidden")));
    }
    let icon = |key, glyph, label| {
        icon_button(
            tk,
            key,
            Variant::Ghost,
            tk.r(1.75),
            glyph,
            tk.r(0.94),
            label,
        )
    };
    let line = line
        .child(
            icon(
                "wd-descriptor-show",
                &I::EYE,
                t("connections:detail.reveal.show"),
            )
            .on_press(|a: &mut App| open(a, Mode::Text)),
        )
        .child(
            icon(
                "wd-descriptor-qr",
                &I::SCAN_LINE,
                t("connections:detail.reveal.qr"),
            )
            .on_press(|a: &mut App| open(a, Mode::Qr)),
        );
    let checked = a.wallets.detail.is_copied(COPY, a.clock);
    line.child(
        icon(
            COPY,
            if checked { &I::CHECK } else { &I::COPY },
            t("connections:detail.reveal.copyPublic"),
        )
        .on_press(|a: &mut App| open(a, Mode::Copy)),
    )
}

pub(super) fn dialog(a: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) {
    let Some(o) = current(a).filter(|o| o.mode != Mode::Copy) else {
        return;
    };
    let title = tr(
        "connections:detail.reveal.publicTitle",
        &[("label", &c.label)],
    );
    let mut body = col().w_full().gap(tk.r(1.)).child(ui::dialog_header(
        tk,
        &title,
        &t("connections:detail.reveal.privacy"),
    ));
    if let Some(value) = &o.value {
        body = body.child(if let Some(qr) = &o.qr {
            qr.display(tk)
        } else {
            col()
                .w_full()
                .padding(tk.r(0.8))
                .radius(tk.r(0.5))
                .fill(tk.muted.alpha(0.5))
                .child(
                    text(value.to_string())
                        .font(tk.tsm(400.).mono())
                        .color(tk.fg)
                        .w_full()
                        .wrap_anywhere(),
                )
        });
        let (glyph, toggle) = if o.qr.is_some() {
            (&I::EYE, "connections:detail.reveal.show")
        } else {
            (&I::SCAN_LINE, "connections:detail.reveal.qr")
        };
        let checked = a.wallets.detail.is_copied(COPY, a.clock);
        body = body.child(
            row()
                .w_full()
                .flex_wrap()
                .justify_end()
                .gap(tk.r(0.5))
                .child(
                    button(
                        tk,
                        "wd-descriptor-toggle",
                        Variant::Ghost,
                        Size::Sm,
                        Some(glyph),
                        &t(toggle),
                        true,
                    )
                    .on_press(switch),
                )
                .child(
                    button(
                        tk,
                        "wd-descriptor-save",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::FILE_DOWN),
                        &t("connections:detail.reveal.saveFile"),
                        true,
                    )
                    .on_press(save),
                )
                .child(
                    button(
                        tk,
                        "wd-descriptor-copy",
                        Variant::Default,
                        Size::Sm,
                        Some(if checked { &I::CHECK } else { &I::COPY }),
                        &t(if checked {
                            "connections:detail.reveal.copied"
                        } else {
                            "common:actions.copy"
                        }),
                        o.copy.is_none(),
                    )
                    .on_press(copy_ready),
                ),
        );
    } else {
        body = body.child(ui::helper(tk, &t("common:state.loading")));
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-descriptor",
        tk.r(36.),
        &title,
        body,
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{
            Privacy, Route,
            tests::{answer, drop_answers},
        },
        osleaks::clipboard,
    };
    use serde_json::Value;

    fn test_wallet() -> App {
        use crate::app::tests::quiet_app;
        let mut a = quiet_app();
        a.sent.clear();
        a.onboarding.identity = Some(Default::default());
        a.locked = false;
        a.prefs.privacy = Privacy::Normal;
        a.route = Route("/connections/w".into());
        let wallet = json!({"id":"w","label":"Test","kind":"descriptor","chain":"bitcoin","descriptor":true});
        for (kind, data) in [
            ("ui.overview.snapshot", json!({"connections":[wallet]})),
            (
                "ui.profiles.snapshot",
                json!({"activeProfileId":"p","activeWorkspaceId":"space"}),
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
        d.wallets = super::super::Read::Ready(vec![wallet]);
        d.tab = Tab::Details;
        a
    }

    fn deliver(a: &mut App, data: Value) {
        let id = a
            .pending
            .iter()
            .find(|(_, v)| v.0 == TAG)
            .unwrap()
            .0
            .clone();
        assert_eq!(
            a.sent_args[&id],
            json!({"wallet":"w","expected_scope":{"workspace_id":"space","profile_id":"p"}})
        );
        drop_answers(a);
        answer(a, &id, KIND, data);
        a.pump();
        assert!(a.read(KIND).is_none());
    }

    #[test]
    fn a_failed_copy_does_not_keep_the_previous_success_indicator() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        copy_result(&mut a, &mut tx, true);
        assert!(a.wallets.detail.is_copied(COPY, a.clock));
        copy_result(&mut a, &mut tx, false);
        assert!(!a.wallets.detail.is_copied(COPY, a.clock));
        assert_eq!(a.toasts.len(), 1);
        assert_eq!(a.toasts.last().unwrap().tone, ToastTone::Error);
    }

    #[test]
    fn a_queued_copy_waits_for_publication_and_rejects_replacement_or_timeout() {
        for timeout in [false, true] {
            let mut a = test_wallet();
            let mut tx = Tx::default();
            open(&mut a, Mode::Copy);
            deliver(&mut a, json!({"wallet":"w","descriptor":"public"}));
            let (write, handle) =
                rune::ClipboardWrite::secret("example".into(), clipboard::CLEAR_DELAY);
            track_copy(&mut a, &mut tx, Publication::Queued(handle.clone()));
            assert!(!poll(&mut a, &mut tx));
            assert!(current(&a).unwrap().value.is_none());
            assert!(!a.wallets.detail.is_copied(COPY, a.clock));
            assert!(a.toasts.is_empty());
            if timeout {
                a.clock += 6.;
                assert!(poll(&mut a, &mut tx));
                drop(write);
                assert_eq!(handle.state(), rune::SecretState::Cleared);
            } else {
                drop(write);
                assert_eq!(handle.state(), rune::SecretState::Replaced);
                assert!(poll(&mut a, &mut tx));
            }
            assert!(a.wallets.detail.output.is_none());
            assert_eq!(a.toasts.last().unwrap().tone, ToastTone::Error);
        }
    }

    #[test]
    fn locking_discards_a_queued_descriptor_copy() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        open(&mut a, Mode::Text);
        deliver(&mut a, json!({"wallet":"w","descriptor":"public"}));
        let (write, handle) =
            rune::ClipboardWrite::secret("example".into(), clipboard::CLEAR_DELAY);
        track_copy(&mut a, &mut tx, Publication::Queued(handle.clone()));
        a.locked = true;
        assert!(poll(&mut a, &mut tx));
        drop(write);
        assert_eq!(handle.state(), rune::SecretState::Cleared);
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn public_copy_is_explicit_timed_and_does_not_reveal_raw_configuration() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        for clear_clipboard in [false, true] {
            a.settings.prefs.clear_clipboard = clear_clipboard;
            for encrypted in [false, true] {
                a.wallets.detail.encrypted = encrypted;
                a.toasts.clear();
                let before = clipboard::recorded().len();
                open(&mut a, Mode::Copy);
                deliver(&mut a, json!({"wallet":"w","descriptor":"public"}));
                assert!(poll(&mut a, &mut tx));
                let plans = clipboard::recorded();
                assert_eq!(plans.len(), before + 1);
                assert_eq!(
                    plans.last().unwrap().clear_after,
                    Some(clipboard::CLEAR_DELAY)
                );
                assert!(a.wallets.detail.output.is_none() && a.wallets.detail.reveal.is_none());
                assert!(a.wallets.detail.is_copied(COPY, a.clock));
                assert!(a.toasts.last().unwrap().body.is_some());
            }
        }
        let before = clipboard::recorded().len();
        open(&mut a, Mode::Copy);
        deliver(&mut a, json!({"wallet":"w","supported":false}));
        poll(&mut a, &mut tx);
        assert!(a.wallets.detail.reveal.is_none());
        assert!(a.sent.iter().all(|(kind, _)| kind == KIND));
        assert_eq!(clipboard::recorded().len(), before);
    }

    #[test]
    fn showing_text_or_qr_never_copies_and_privacy_dismisses_the_view() {
        let size = (820., 800.);
        let spec = rune::AppSpec::new("descriptor", size, test_wallet, |a: &App, _| {
            let mut layer = vec![];
            let c = super::super::current(a).unwrap();
            dialog(a, &a.tk(), &mut layer, &c);
            col()
                .w_full()
                .h_full()
                .children(super::super::info::panel(a, &a.tk(), &c, 820., None))
                .children(layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.state.shell.window_w = size.0;
        rt.state.shell.window_h = size.1;
        let before = clipboard::recorded().len();
        rt.frame(1. / 60.);
        assert!(rt.state.sent.is_empty());
        rt.click("wd-descriptor-qr");
        rt.update(|a, _| deliver(a, json!({"wallet":"w","descriptor":"public"})));
        rt.frame(1. / 60.);
        assert!(current(&rt.state).unwrap().qr.is_some());
        rt.click("wd-descriptor-toggle");
        rt.frame(1. / 60.);
        assert!(current(&rt.state).unwrap().qr.is_none());
        rt.state.prefs.privacy = Privacy::HideAll;
        poll(&mut rt.state, &mut Tx::default());
        assert!(rt.state.wallets.detail.output.is_none());
        assert_eq!(clipboard::recorded().len(), before);
    }

    #[test]
    fn only_a_current_picker_can_publish_a_new_text_file() {
        let mut a = test_wallet();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("descriptor.txt");
        let show = |a: &mut App| {
            open(a, Mode::Text);
            deliver(a, json!({"wallet":"w","descriptor":"public"}));
            Rc::downgrade(current(a).unwrap().value.as_ref().unwrap())
        };
        let old = show(&mut a);
        close(&mut a);
        assert!(old.upgrade().is_none());
        let live = show(&mut a);
        finish_save(&mut a, &old, Ok(Some(path.clone())));
        finish_save(&mut a, &live, Ok(None));
        assert!(!path.exists());
        finish_save(&mut a, &live, Ok(Some(path.clone())));
        assert_eq!(std::fs::read(&path).unwrap(), b"public");
        std::fs::write(&path, "other").unwrap();
        finish_save(&mut a, &live, Ok(Some(path.clone())));
        assert_eq!(std::fs::read(&path).unwrap(), b"other");
        std::fs::remove_file(&path).unwrap();
        a.prefs.privacy = Privacy::HideAmounts;
        finish_save(&mut a, &live, Ok(Some(path.clone())));
        assert!(!path.exists());
    }

    #[test]
    fn only_a_handoff_of_the_bound_descriptor_creates_a_history_entry() {
        let mut a = test_wallet();
        local::fixture(&mut a);
        open(&mut a, Mode::Text);
        deliver(
            &mut a,
            json!({"wallet":"w","descriptor":"public material","account_id":"c".repeat(64),
                "policy_id":"a".repeat(64),"record_exports":true}),
        );
        assert!(local::sent(&a).is_empty());
        switch(&mut a);
        assert_eq!(local::sent(&a)[0]["edit"]["Export"]["channel"], "Qr");
        switch(&mut a);
        a.wallets
            .detail
            .local
            .load(&"c".repeat(64), &"b".repeat(64), &Value::Null);
        switch(&mut a);
        let edits = local::sent(&a);
        assert_eq!(edits.len(), 1);
        assert!(!json!(edits).to_string().contains("public material"));
    }

    #[test]
    fn stale_public_material_is_never_copied() {
        for case in [
            "closed",
            "tab",
            "switched",
            "generation",
            "masked",
            "locked",
            "mismatch",
        ] {
            let mut a = test_wallet();
            let before = clipboard::recorded().len();
            open(&mut a, Mode::Copy);
            let wallet = if case == "mismatch" { "other" } else { "w" };
            if case == "closed" {
                close(&mut a);
            }
            deliver(&mut a, json!({"wallet":wallet,"descriptor":"public"}));
            match case {
                "tab" => a.wallets.detail.tab = Tab::Coins,
                "switched" => a.route = Route("/connections/other".into()),
                "generation" => a.book_generation += 1,
                "masked" => a.prefs.privacy = Privacy::HideAmounts,
                "locked" => a.locked = true,
                _ => {}
            }
            poll(&mut a, &mut Tx::default());
            assert!(a.wallets.detail.output.is_none(), "{case}");
            assert_eq!(clipboard::recorded().len(), before, "{case}");
        }
    }
}
