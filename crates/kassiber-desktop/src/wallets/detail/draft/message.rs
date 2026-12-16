//! An address proof has no path to a payment or a saved signature record.
//! Only a verified response to the pending private ticket releases a proof.
use super::*;
use crate::{ui::ic, wallets::detail::signers};

#[derive(Default)]
pub(super) struct State {
    text: TextEdit,
    signature: TextEdit,
    pub(super) reviewed: Option<String>,
    submitted: Option<String>,
    pub(super) verified: Option<String>,
}

pub(super) fn export_review(message: String) -> State {
    State {
        reviewed: Some(message),
        ..Default::default()
    }
}

fn state(a: &mut App) -> &mut State {
    a.wallets
        .detail
        .draft
        .get_or_insert_with(Default::default)
        .message
        .get_or_insert_with(Default::default)
}

fn valid(text: &str) -> bool {
    (1..=240).contains(&text.len())
        && text.trim() == text
        && text.bytes().all(|c| (32..=126).contains(&c))
}

fn review(a: &mut App) {
    if !signers::visible(a) {
        return;
    }
    if let Some(f) = &mut a.wallets.detail.draft
        && f.receiving
        && f.pending.is_none()
        && f.usb.is_none()
        && let Some(m) = &mut f.message
        && m.reviewed.is_none()
        && valid(&m.text.text)
    {
        m.reviewed = Some(m.text.text.clone());
    }
}

pub(super) fn verify(a: &mut App, proof: String) {
    if !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let Some(location) = &f.receive.location else {
        return;
    };
    let Some(m) = &f.message else { return };
    let Some(msg) = &m.reviewed else { return };
    if !f.receiving
        || f.receive.checking
        || f.pending.is_some()
        || f.usb.is_some()
        || f.device.is_some()
        || m.verified.is_some()
        || m.submitted.is_some()
        || !valid(msg)
        || proof.len() != 88
    {
        return;
    }
    let args = json!({"wallet":d.wallet,"inspect":location,"message":msg,"signature":proof});
    let ticket = a.send_ticket(pro::POLICY, args, TAG);
    if let Some(f) = &mut a.wallets.detail.draft
        && let Some(m) = &mut f.message
    {
        m.submitted = Some(proof);
        f.pending = Some(ticket);
        f.error = None;
    }
}

pub(super) fn verified(f: &mut Form, r: &Reply, wallet: &str) {
    let Some(m) = &mut f.message else { return };
    let proof = m.submitted.take();
    if r.error.is_none()
        && r.kind == pro::POLICY
        && r.data["verified"] == true
        && r.data["wallet"] == wallet
        && m.reviewed.is_some()
        && proof.is_some()
        && f.receive.location.as_ref().is_some_and(|loc| {
            ["address", "index", "branch", "network"]
                .iter()
                .all(|k| r.data[*k] == loc[*k])
        })
    {
        m.verified = proof;
        f.error = None;
    } else {
        m.verified = None;
        f.error = Some(t("connections:explorer.failed"));
    }
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, f: &Form, m: &State) {
    let Some(r) = &f.review else { return };
    let title = t(if f.address_export.is_some() {
        "connections:explorer.sign"
    } else {
        "connections:explorer.message"
    });
    let mut body = col()
        .w_full()
        .gap(tk.r(0.85))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .pr(tk.r(1.7))
                .child(
                    text(title.clone())
                        .font(tk.tlg(600.))
                        .color(tk.fg)
                        .role("heading"),
                )
                .child(rune::el().grow(1.))
                .child(
                    text(format!(
                        "BIP137 · {}",
                        r["network"].as_str().unwrap_or_default()
                    ))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
                ),
        )
        .child(receive::address_block(
            tk,
            r,
            r["address"].as_str().unwrap_or_default(),
            receive::Comparison::Empty,
        ));
    let mut footer = Vec::new();
    if let Some(msg) = &m.reviewed {
        body = body.child(
            ui::card(tk)
                .padding(tk.r(0.95))
                .gap(tk.r(0.45))
                .child(ui::label(tk, &t("connections:explorer.text")))
                .child(
                    text(msg.clone())
                        .font(tk.tsm(500.).mono())
                        .color(tk.fg)
                        .wrap_anywhere()
                        .w_full(),
                ),
        );
        if f.address_export.is_some() && m.verified.is_none() {
            body = body.child(ui::copy_button(
                tk,
                "wd-csv-message-copy",
                msg,
                None,
                false,
                a.wallets.detail.is_copied("wd-csv-message-copy", a.clock),
            ));
        }
        if let Some(proof) = &m.verified {
            if f.address_export.is_some() {
                footer.push(
                    button(
                        tk,
                        "wd-save-csv-proof",
                        Variant::Default,
                        Size::Sm,
                        Some(&I::FILE_DOWN),
                        &t("connections:explorer.saveSigned"),
                        true,
                    )
                    .on_press(crate::wallets::detail::addresses::export::save_signed),
                );
            }
            let key = "wd-proof-copy";
            let copied = a
                .wallets
                .detail
                .copied
                .as_ref()
                .is_some_and(|(id, _)| id == key);
            body = body
                .child(
                    row()
                        .center_y()
                        .gap(tk.r(0.45))
                        .child(ic(&I::CHECK, tk.r(1.), tk.good.text))
                        .child(
                            text(t("connections:explorer.success"))
                                .font(tk.tsm(500.))
                                .color(tk.good.text),
                        ),
                )
                .child(identifier(tk, proof))
                .child(ui::copy_button(tk, key, proof, None, false, copied));
        } else if let Some(job) = &f.usb {
            body = body.child(job.status(tk));
        } else if f.pending.is_some() {
            body = body.child(ui::helper(tk, &t("connections:explorer.checking")));
        } else {
            if r["device_display"] == true {
                body = body
                    .child(ui::label(tk, &t("connections:explorer.hardware")))
                    .child(
                        row()
                            .w_full()
                            .gap(tk.r(0.5))
                            .flex_wrap()
                            .child(receive::device_button(a, tk, usb::Device::BitBox, true))
                            .child(receive::device_button(a, tk, usb::Device::Trezor, true)),
                    )
                    .child(ui::helper(tk, &t("connections:explorer.warning")))
                    .child(rune::el().w_full().h(1.).fill(tk.border));
            }
            body = body.child(field(
                tk,
                "wd-proof",
                "connections:explorer.external",
                &m.signature,
                |a| &mut state(a).signature,
            ));
            let enabled = m.signature.text.trim().len() == 88;
            let mut check = button(
                tk,
                "wd-proof-verify",
                Variant::Default,
                Size::Sm,
                Some(&I::SHIELD_CHECK),
                &t("connections:explorer.verify"),
                enabled,
            );
            if enabled {
                check = check.on_press(|a: &mut App| {
                    let proof = state(a).signature.text.trim().to_owned();
                    verify(a, proof);
                });
            }
            footer.push(check);
        }
    } else {
        body = body
            .child(field(
                tk,
                "wd-message-input",
                "connections:explorer.text",
                &m.text,
                |a| &mut state(a).text,
            ))
            .child(ui::helper(tk, &t("connections:explorer.rules")));
        let enabled = valid(&m.text.text);
        let mut next = button(
            tk,
            "wd-proof-next",
            Variant::Default,
            Size::Sm,
            Some(&I::ARROW_RIGHT),
            &t("common:actions.next"),
            enabled,
        );
        if enabled {
            next = next.on_press(review);
        }
        footer.push(next);
    }
    if let Some(e) = &f.error {
        body = body.child(crate::ui::error_line(tk, e));
    }
    if f.pending.is_none() && f.usb.is_none() {
        footer.insert(
            0,
            button(
                tk,
                "wd-proof-back",
                Variant::Outline,
                Size::Sm,
                None,
                &t(if f.address_export.is_some() {
                    "common:actions.cancel"
                } else {
                    "common:actions.back"
                }),
                true,
            )
            .on_press(|a: &mut App| {
                if let Some(f) = &mut a.wallets.detail.draft
                    && f.address_export.is_none()
                    && let Some(m) = &mut f.message
                    && m.reviewed.is_some()
                    && m.verified.is_none()
                {
                    m.reviewed = None;
                    m.signature = TextEdit::default();
                    f.error = None;
                } else {
                    back(a);
                }
            }),
        );
    }
    if !footer.is_empty() {
        body = body.child(ui::dialog_footer(tk, footer).flex_wrap());
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-message-dialog",
        tk.r(34.),
        &title,
        body,
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, inject_ticket, quiet_app},
    };

    #[test]
    fn signed_export_requires_verified_proof_of_the_frozen_message() {
        use crate::wallets::detail::{addresses::export, menu};
        let mut a = menu::test_wallet();
        a.prefs.experimental_pro = true;
        scene_address(&mut a, 0);
        let review = a.wallets.detail.draft.take().unwrap().review.unwrap();
        let file = export::test_export(&review);
        let expected = file.message.clone();
        assert!(valid(&expected));
        sign_export(&mut a, file);
        assert!(verified_export(&a).is_none());
        let (id, ticket) = inject_ticket(&mut a, pro::POLICY, TAG);
        a.wallets.detail.draft.as_mut().unwrap().pending = Some(ticket);
        answer(&mut a, &id, pro::POLICY, review.clone());
        a.pump();
        assert_eq!(state(&mut a).reviewed.as_ref(), Some(&expected));
        assert!(verified_export(&a).is_none());
        let (id, ticket) = inject_ticket(&mut a, pro::POLICY, TAG);
        a.wallets.detail.draft.as_mut().unwrap().pending = Some(ticket);
        state(&mut a).submitted = Some("test-proof".into());
        let mut verified = review;
        verified["verified"] = json!(true);
        answer(&mut a, &id, pro::POLICY, verified);
        a.pump();
        assert_eq!(verified_export(&a).unwrap().1, "test-proof");
        state(&mut a).reviewed = Some("different file".into());
        assert!(verified_export(&a).is_none());
        back(&mut a);
        assert!(a.wallets.detail.draft.is_none());
    }

    #[test]
    fn exact_message_and_verified_reply_only() {
        for text in [
            "",
            "\na",
            "a\n",
            "x ",
            " a",
            "über",
            "a\tb",
            &"x".repeat(241),
        ] {
            assert!(!valid(text));
        }
        assert!(valid(&"X".repeat(240)));
        for field in [
            "address", "network", "index", "branch", "wallet", "verified", "ok",
        ] {
            let mut a = quiet_app();
            a.prefs.experimental_pro = true;
            a.prefs.privacy = Privacy::Normal;
            a.route = crate::app::Route("/connections/w".into());
            a.wallets.detail.wallet = "w".into();
            a.wallets.detail.generation = a.book_generation;
            scene_address(&mut a, 1);
            let (id, ticket) = inject_ticket(&mut a, pro::POLICY, TAG);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            f.pending = Some(ticket);
            f.message.as_mut().unwrap().submitted = Some("test-proof".into());
            let mut data = f.receive.location.clone().unwrap();
            data["wallet"] = json!("w");
            data["verified"] = json!(true);
            if field != "ok" {
                data[field] = Value::Null;
            }
            answer(&mut a, &id, pro::POLICY, data);
            a.pump();
            let f = a.wallets.detail.draft.as_ref().unwrap();
            let m = f.message.as_ref().unwrap();
            assert!(m.submitted.is_none() && f.usb.is_none() && f.receiving);
            assert_eq!(m.verified.is_some(), field == "ok");
            assert_eq!(f.error.is_some(), field != "ok");
            assert!(a.read(pro::POLICY).is_none());
        }
    }
}
