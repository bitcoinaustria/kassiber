//! Explicit public output descriptor handoff. No descriptor on page load,
//! and no raw configuration or authentication response on this path.
use super::{actions, local, signers, ui};
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::button::{Size, Variant, button, icon_button},
    wallets::{conn::Conn, frames::Frames, pro::CONFIG},
};
use rune::{El, Tx, col, row, text};
use serde_json::json;
use zeroize::Zeroizing;

pub(super) const TAG: &str = "wallets.detail.output_descriptor";
const COPY: &str = "wd-reveal-inline";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Copy,
    Text,
    Qr,
}

pub(super) struct Output {
    wallet: String,
    tab: super::Tab,
    serial: u64,
    mode: Mode,
    pending: Option<Ticket>,
    value: Option<Zeroizing<String>>,
    pub(super) binding: Option<(String, String)>,
    qr: Option<Frames>,
}

pub(super) fn bitcoin(a: &App, c: &Conn) -> bool {
    c.kind == "descriptor" && super::wallet_chain(a, c) == "bitcoin"
}

pub(super) fn copy_label(a: &App, c: &Conn) -> String {
    t(if bitcoin(a, c) {
        "connections:detail.reveal.copyPublic"
    } else {
        "connections:detail.reveal.menuItem"
    })
}

pub(super) fn copy(a: &mut App) {
    open(a, Mode::Copy)
}

pub(super) fn open(a: &mut App, mode: Mode) {
    a.wallets.detail.menu = false;
    if !signers::visible(a) || a.wallets.detail.output.is_some() {
        return;
    }
    let Some(c) = super::current(a) else { return };
    if !bitcoin(a, &c) {
        if mode == Mode::Copy {
            actions::open_reveal(a);
        }
        return;
    }
    let pending = a.send_ticket(
        CONFIG,
        json!({"action":"output_descriptor","wallet":c.id}),
        TAG,
    );
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    d.output = Some(Box::new(Output {
        wallet: c.id,
        tab: d.tab,
        serial: d.dialogs,
        mode,
        pending: Some(pending),
        value: None,
        binding: None,
        qr: None,
    }));
}

fn current(a: &App) -> Option<&Output> {
    let d = &a.wallets.detail;
    d.output.as_deref().filter(|o| {
        o.wallet == d.wallet
            && o.tab == d.tab
            && !a.shell.settings_open
            && !a.ov.add_open
            && signers::visible(a)
    })
}

fn close(a: &mut App) {
    a.wallets.detail.output = None;
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(o) = current(a) else { return };
    if !o.pending.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    let matching = r.error.is_none() && r.kind == CONFIG && r.data["wallet"] == o.wallet;
    if matching && r.data["supported"] == false && o.mode == Mode::Copy {
        // Only the original, authenticated workflow can copy other material.
        close(a);
        actions::open_reveal(a);
        return;
    }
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
    a.wallets.detail.local.bind(&r.data);
    let o = a.wallets.detail.output.as_mut().unwrap();
    o.pending = None;
    o.binding = r.data["account_id"]
        .as_str()
        .zip(r.data["policy_id"].as_str())
        .map(|(account, policy)| (account.to_owned(), policy.to_owned()));
    o.value = Some(Zeroizing::new(value.to_owned()));
    if o.mode == Mode::Qr {
        switch(a);
    }
}

fn switch(a: &mut App) {
    let Some(o) = a.wallets.detail.output.as_mut() else {
        return;
    };
    if o.qr.take().is_none()
        && let Some(v) = &o.value
    {
        o.qr = Frames::plain(v);
        let channel = if o.qr.is_some() {
            local::Channel::Qr
        } else {
            o.qr = Frames::wallet(v, false);
            local::Channel::Bbqr
        };
        if o.qr.is_some() {
            local::export(a, local::Format::Descriptor, channel);
        } else {
            a.toast(
                ToastTone::Error,
                &t("connections:pro.qrTooLarge"),
                None,
                None,
            );
        }
    }
}

fn copy_ready(a: &mut App, tx: &mut Tx) {
    let Some(value) = current(a).and_then(|o| o.value.as_ref()) else {
        return;
    };
    crate::osleaks::clipboard::copy_descriptor(tx, value);
    local::export(
        a,
        local::Format::Descriptor,
        local::Channel::ClipboardRequested,
    );
    tx.wake_after(std::time::Duration::from_millis(1500));
    a.wallets.detail.copied = Some((COPY.into(), a.clock + 1.5));
    let first = !std::mem::replace(&mut a.wallets.descriptor_notice_shown, true);
    a.toast(
        ToastTone::Success,
        &t("connections:detail.reveal.publicCopied"),
        first.then(|| t("connections:detail.reveal.privacy")),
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
    if o.mode == Mode::Copy && o.value.is_some() {
        copy_ready(a, tx);
        close(a);
        return true;
    }
    a.wallets
        .detail
        .output
        .as_mut()
        .and_then(|o| o.qr.as_mut())
        .is_some_and(|q| q.poll(tx))
}

fn save(a: &mut App, tx: &mut Tx) {
    let Some(o) = current(a) else { return };
    let token = (a.book_generation, o.serial, o.wallet.clone());
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("descriptor.txt".into()),
            ..Default::default()
        },
        move |a: &mut App, result, _: &mut Tx| {
            let Some(o) = current(a) else { return };
            if (a.book_generation, o.serial, &o.wallet) != (token.0, token.1, &token.2) {
                return;
            }
            let Some(value) = &o.value else { return };
            match result {
                Ok(None) => return,
                Ok(Some(path)) => {
                    if super::write_new(&path, value.as_bytes()).is_ok() {
                        local::export(a, local::Format::Descriptor, local::Channel::File);
                        let path = path.to_string_lossy();
                        crate::toastopen::saved_toast(
                            a,
                            ToastTone::Success,
                            &t("connections:draft.saved"),
                            Some(path.to_string()),
                            Some("wallet-descriptor"),
                            &path,
                            false,
                        );
                        return;
                    }
                }
                Err(_) => {}
            }
            a.toast(
                ToastTone::Error,
                &t("connections:pro.exportError"),
                None,
                None,
            );
        },
    );
}

pub(super) fn controls(a: &App, tk: &Tk, c: &Conn) -> El {
    let public = bitcoin(a, c);
    let mut line = row().w_full().min_w(0.).center_y().gap(tk.r(0.25)).child(
        text(t(if public {
            "connections:detail.reveal.public"
        } else {
            "connections:detail.connectionDetails.descriptorMaterial"
        }))
        .font(tk.txs(500.))
        .color(tk.muted_fg)
        .truncate()
        .min_w(0.)
        .grow(1.),
    );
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
    if public {
        line = line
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
    }
    let checked = a.wallets.detail.is_copied(COPY, a.clock);
    line.child(
        icon(
            COPY,
            if checked { &I::CHECK } else { &I::COPY },
            copy_label(a, c),
        )
        .on_press(copy),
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
            (&I::SCAN_LINE, "connections:pro.showQr")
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
                        &t("connections:pro.saveFile"),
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
                        true,
                    )
                    .on_press(copy_ready),
                ),
        );
    } else {
        body = body.child(ui::helper(tk, &t("connections:pro.checking")));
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
    use super::super::{Tab, menu::test_wallet};
    use super::*;
    use crate::{
        app::{
            Privacy, Route,
            tests::{answer, drop_answers},
        },
        osleaks::clipboard,
    };
    use serde_json::Value;

    fn deliver(a: &mut App, data: Value) {
        let id = a
            .pending
            .iter()
            .find(|(_, v)| v.0 == TAG)
            .unwrap()
            .0
            .clone();
        assert_eq!(a.sent_args[&id]["action"], "output_descriptor");
        drop_answers(a);
        answer(a, &id, CONFIG, data);
        a.pump();
        assert!(a.read(CONFIG).is_none());
    }

    #[test]
    fn public_copy_is_explicit_timed_and_does_not_reveal_raw_configuration() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        a.settings.prefs.clear_clipboard = false;
        for encrypted in [false, true] {
            a.wallets.detail.encrypted = encrypted;
            a.toasts.clear();
            let before = clipboard::recorded().len();
            copy(&mut a);
            deliver(&mut a, json!({"wallet":"w","descriptor":"public"}));
            assert!(poll(&mut a, &mut tx));
            let plans = clipboard::recorded();
            assert_eq!(plans.len(), before + 1);
            assert_eq!(
                plans.last().unwrap().clear_after,
                Some(std::time::Duration::from_secs(60))
            );
            assert!(a.wallets.detail.output.is_none() && a.wallets.detail.reveal.is_none());
            assert!(a.wallets.detail.is_copied(COPY, a.clock));
            assert_eq!(a.toasts.last().unwrap().body.is_some(), !encrypted);
        }
        let before = clipboard::recorded().len();
        copy(&mut a);
        deliver(&mut a, json!({"wallet":"w","supported":false}));
        poll(&mut a, &mut tx);
        assert!(a.wallets.detail.reveal.is_some());
        assert!(a.sent.iter().all(|(kind, _)| kind == CONFIG));
        assert_eq!(clipboard::recorded().len(), before);
    }

    #[test]
    fn showing_text_or_qr_never_copies_and_privacy_dismisses_the_view() {
        let mut a = test_wallet();
        let mut tx = Tx::default();
        let before = clipboard::recorded().len();
        open(&mut a, Mode::Qr);
        deliver(&mut a, json!({"wallet":"w","descriptor":"public"}));
        assert!(current(&a).unwrap().qr.is_some());
        switch(&mut a);
        assert!(current(&a).unwrap().qr.is_none());
        a.prefs.privacy = Privacy::HideAll;
        poll(&mut a, &mut tx);
        assert!(a.wallets.detail.output.is_none());
        assert_eq!(clipboard::recorded().len(), before);
    }

    #[test]
    fn only_a_handoff_of_the_bound_descriptor_creates_a_history_entry() {
        let mut a = test_wallet();
        let dir = local::fixture(&mut a);
        local::enable_exports(&mut a);
        let path = dir.join("c".repeat(64));
        open(&mut a, Mode::Text);
        deliver(
            &mut a,
            json!({"wallet":"w","descriptor":"public material","account_id":"c".repeat(64),"policy_id":"a".repeat(64)}),
        );
        let read = || -> Value { serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap() };
        assert_eq!(read()["events"], json!([]));
        switch(&mut a);
        assert_eq!(read()["events"][0]["check"]["Export"]["channel"], "Qr");
        switch(&mut a);
        a.wallets
            .detail
            .local
            .load(&"c".repeat(64), &"b".repeat(64));
        switch(&mut a);
        let log = read();
        assert_eq!(log["events"].as_array().unwrap().len(), 2);
        assert!(log["events"][1]["check"]["Changed"].is_object());
        assert!(!log.to_string().contains("public material"));
        std::fs::remove_dir_all(dir).unwrap();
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
            copy(&mut a);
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
