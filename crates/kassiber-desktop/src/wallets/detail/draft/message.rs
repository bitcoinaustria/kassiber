//! An address proof has no path to a payment or a saved signature record.
//! Only a verified response to the pending private ticket releases a proof.
use super::*;
use crate::{ui::ic, wallets::detail::signers};
use bitcoin::base64::{Engine, engine::general_purpose::STANDARD};

#[derive(Default)]
pub(super) struct State {
    text: TextEdit,
    signature: TextEdit,
    pub(super) reviewed: Option<String>,
    submitted: Option<String>,
    requesting: bool,
    challenge: Option<String>,
    qr: Option<exchange::Frames>,
    scan: Option<airgap::Scan>,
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

fn request(a: &mut App) {
    if !payment_scope(a) || !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let (Some(m), Some(loc)) = (&f.message, &f.receive.location) else {
        return;
    };
    let Some(msg) = &m.reviewed else { return };
    if !f.receiving
        || f.pending.is_some()
        || f.usb.is_some()
        || f.device.is_some()
        || m.verified.is_some()
        || f.address_export.is_some()
    {
        return;
    }
    let ticket = a.send_ticket(
        pro::POLICY,
        json!({"wallet":d.wallet,"inspect":loc,"message":msg,"bip322_request":true}),
        TAG,
    );
    if let Some(f) = &mut a.wallets.detail.draft
        && let Some(m) = &mut f.message
    {
        m.requesting = true;
        f.pending = Some(ticket);
        f.error = None;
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
        || !(1..=16384).contains(&proof.len())
        || (f.address_export.is_some() && proof.len() != 88)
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
    let requesting = std::mem::take(&mut m.requesting);
    if r.error.is_none()
        && r.kind == pro::POLICY
        && ((requesting && r.data["challenge"].is_string())
            || (!requesting && r.data["verified"] == true && proof.is_some()))
        && r.data["wallet"] == wallet
        && m.reviewed.is_some()
        && f.receive.location.as_ref().is_some_and(|loc| {
            ["address", "index", "branch", "network"]
                .iter()
                .all(|k| r.data[*k] == loc[*k])
        })
    {
        if requesting {
            m.challenge = r.data["challenge"].as_str().map(str::to_owned);
        } else {
            m.verified = r.data["simple"].as_str().map(str::to_owned).or(proof);
        }
        f.error = None;
    } else {
        m.verified = None;
        f.error = Some(t("connections:explorer.failed"));
    }
}

// Bind asynchronous file dialogs to the reviewed message, book and address.
// File import is always verification, never a payment or a signing request.
#[derive(PartialEq)]
struct Selection {
    generation: u64,
    wallet: String,
    serial: u64,
    location: Value,
    message: String,
    proof: Option<String>,
}
impl Selection {
    fn current(a: &App) -> Option<Self> {
        Self::review(a).filter(|s| s.proof.is_none())
    }
    fn review(a: &App) -> Option<Self> {
        if !payment_scope(a) {
            return None;
        }
        let d = &a.wallets.detail;
        let f = d.draft.as_ref()?;
        let m = f.message.as_ref()?;
        if !f.receiving
            || f.address_export.is_some()
            || f.pending.is_some()
            || f.usb.is_some()
            || f.device.is_some()
            || m.qr.is_some()
            || m.scan.is_some()
        {
            return None;
        }
        Some(Self {
            generation: a.book_generation,
            wallet: d.wallet.clone(),
            serial: f.serial,
            location: f.receive.location.clone()?,
            message: m.reviewed.clone()?,
            proof: m.verified.clone(),
        })
    }
}
fn save_proof(a: &mut App, tx: &mut Tx) {
    let Some(token) = Selection::review(a).filter(|s| s.proof.is_some()) else {
        return;
    };
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("message.sig".into()),
            ..Default::default()
        },
        move |a: &mut App, result, _: &mut Tx| {
            if Selection::review(a).as_ref() != Some(&token) || matches!(result, Ok(None)) {
                return;
            }
            let (Some(proof), Some(address)) =
                (token.proof.as_deref(), token.location["address"].as_str())
            else {
                return;
            };
            let signed = signed_message(&token.message, address, proof);
            if let Ok(Some(path)) = result
                && write_new(&path, signed.as_bytes()).is_ok()
            {
                files::saved(a, &path, files::Kind::Message);
                if let Some(f) = &mut a.wallets.detail.draft {
                    f.error = None;
                }
            } else if let Some(f) = &mut a.wallets.detail.draft {
                f.error = Some(t("connections:pro.exportError"));
            }
        },
    );
}

fn save_challenge(a: &mut App, tx: &mut Tx) {
    let Some(token) = Selection::current(a) else {
        return;
    };
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("bip322-signmessage.psbt".into()),
            ..Default::default()
        },
        move |a: &mut App, result, _: &mut Tx| {
            if Selection::current(a).as_ref() != Some(&token) || matches!(result, Ok(None)) {
                return;
            }
            let Some(f) = &mut a.wallets.detail.draft else {
                return;
            };
            let raw = f
                .message
                .as_ref()
                .and_then(|m| m.challenge.as_ref())
                .and_then(|s| STANDARD.decode(s).ok())
                .filter(|b| b.starts_with(b"psbt\xff"));
            if let (Ok(Some(path)), Some(bytes)) = (result, raw)
                && write_new(&path, &bytes).is_ok()
            {
                files::saved(a, &path, files::Kind::Message);
            } else {
                f.error = Some(t("connections:draft.writeError"));
            }
        },
    );
}
fn import_proof(a: &mut App, tx: &mut Tx) {
    let Some(token) = Selection::current(a) else {
        return;
    };
    tx.open_file(
        rune::FileDialogOptions::default(),
        move |a: &mut App, result, _: &mut Tx| {
            if Selection::current(a).as_ref() != Some(&token) || matches!(result, Ok(None)) {
                return;
            }
            accept_response(
                a,
                result
                    .ok()
                    .flatten()
                    .and_then(|path| pro::read_file(&path, 16384)),
            );
        },
    );
}

fn accept_response(a: &mut App, raw: Option<Vec<u8>>) {
    if Selection::current(a).is_none() {
        return;
    }
    let proof = raw.filter(|b| b.len() <= 16384).and_then(|raw| {
        if raw.starts_with(b"psbt\xff") {
            Some(STANDARD.encode(raw))
        } else {
            String::from_utf8(raw).ok().map(|s| s.trim().to_owned())
        }
    });
    if let Some(proof) = proof.filter(|s| (1..=16384).contains(&s.len())) {
        verify(a, proof);
    } else if let Some(f) = &mut a.wallets.detail.draft {
        f.error = Some(t("connections:explorer.failed"));
    }
}

fn display_request(a: &mut App, ur: bool) {
    if Selection::current(a).is_none() {
        return;
    }
    let m = state(a);
    let Some(bytes) = m.challenge.as_ref().and_then(|s| STANDARD.decode(s).ok()) else {
        return;
    };
    m.qr = if ur {
        exchange::Frames::ur(&bytes, "crypto-psbt")
    } else {
        exchange::Frames::new(bytes)
    };
}

pub(super) fn exchanging(m: &State) -> bool {
    m.qr.is_some() || m.scan.is_some()
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> Option<bool> {
    let m = a.wallets.detail.draft.as_mut()?.message.as_mut()?;
    if let Some(qr) = &mut m.qr {
        return Some(qr.poll(tx));
    }
    let (changed, response) = m.scan.as_mut()?.poll(airgap::Purpose::Payment);
    if response.is_some() {
        m.scan = None;
        accept_response(a, response);
    }
    Some(changed)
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
                        "{} · {}",
                        if r["taproot"] == true {
                            "BIP322"
                        } else if f.address_export.is_some() {
                            "BIP137"
                        } else {
                            "BIP137 / BIP322"
                        },
                        r["network"].as_str().unwrap_or_default()
                    ))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
                ),
        )
        .children(if m.qr.is_none() && m.scan.is_none() {
            files::card(a, tk, &[files::Kind::Message])
        } else {
            None
        })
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
        if let Some(qr) = &m.qr {
            body = body.child(qr.display(tk));
            if qr.parts.len() > 1 {
                footer.push(
                    button(
                        tk,
                        "wd-message-pause",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t(if qr.paused {
                            "connections:draft.resume"
                        } else {
                            "connections:draft.pause"
                        }),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        if let Some(qr) = a
                            .wallets
                            .detail
                            .draft
                            .as_mut()
                            .and_then(|f| f.message.as_mut())
                            .and_then(|m| m.qr.as_mut())
                        {
                            qr.paused = !qr.paused;
                        }
                    }),
                );
            }
        } else if let Some(scan) = &m.scan {
            body = body.child(scan.panel(tk));
        } else if let Some(proof) = &m.verified {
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
            } else {
                footer.push(
                    button(
                        tk,
                        "wd-save-message",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::FILE_DOWN),
                        &t("connections:explorer.saveMessage"),
                        true,
                    )
                    .on_press(save_proof),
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
            body = body.child(job.status(a, tk));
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
            if f.address_export.is_none() {
                if let Some(psbt) = &m.challenge {
                    body = body
                        .child(ui::label(
                            tk,
                            &t("connections:explorer.challengeContainsMessage"),
                        ))
                        .child(
                            row()
                                .w_full()
                                .center_y()
                                .gap(tk.r(0.5))
                                .child(
                                    button(
                                        tk,
                                        "wd-bip322-save",
                                        Variant::Outline,
                                        Size::Sm,
                                        Some(&I::FILE_DOWN),
                                        &t("connections:explorer.saveChallenge"),
                                        true,
                                    )
                                    .on_press(save_challenge),
                                )
                                .children(["BBQr", "BC-UR"].into_iter().map(|label| {
                                    button(
                                        tk,
                                        format!("wd-proof-{label}"),
                                        Variant::Outline,
                                        Size::Sm,
                                        None,
                                        label,
                                        true,
                                    )
                                    .on_press(
                                        move |a: &mut App| display_request(a, label == "BC-UR"),
                                    )
                                }))
                                .flex_wrap()
                                .child(ui::copy_button(
                                    tk,
                                    "wd-bip322-copy",
                                    psbt,
                                    Some(t("connections:explorer.bip322Copy")),
                                    false,
                                    a.wallets.detail.is_copied("wd-bip322-copy", a.clock),
                                )),
                        );
                } else if r["path"].is_string() {
                    body = body.child(
                        button(
                            tk,
                            "wd-bip322",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("connections:explorer.bip322Request"),
                            true,
                        )
                        .on_press(request),
                    );
                }
            }
            body = body.child(field(
                tk,
                "wd-proof",
                if f.address_export.is_some() {
                    "connections:explorer.external"
                } else {
                    "connections:explorer.proofOrPsbt"
                },
                &m.signature,
                |a| &mut state(a).signature,
            ));
            let len = m.signature.text.trim().len();
            let enabled = if f.address_export.is_some() {
                len == 88
            } else {
                (1..=16384).contains(&len)
            };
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
            if f.address_export.is_none() {
                footer.push(
                    button(
                        tk,
                        "wd-proof-scan",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::SCAN_LINE),
                        &t("connections:pro.scan"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        if Selection::current(a).is_some() {
                            state(a).scan = Some(airgap::Scan::start());
                        }
                    }),
                );
                footer.push(
                    button(
                        tk,
                        "wd-proof-file",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("connections:explorer.loadProof"),
                        true,
                    )
                    .on_press(import_proof),
                );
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
                    if m.qr.take().is_some() || m.scan.take().is_some() {
                        return;
                    }
                    f.saved = None;
                    m.reviewed = None;
                    m.challenge = None;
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
    fn message_psbt_exchange_never_routes_to_payment_and_drops_stale_files() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        a.route = crate::app::Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        scene_address(&mut a, 1);
        let token = Selection::current(&a).unwrap();
        a.wallets.detail.draft.as_mut().unwrap().serial += 1;
        assert!(Selection::current(&a).as_ref() != Some(&token));
        let token = Selection::current(&a).unwrap();
        let mut raw = b"psbt\xff".to_vec();
        raw.extend(0..=255);
        state(&mut a).challenge = Some(STANDARD.encode(&raw));
        for ur in [false, true] {
            display_request(&mut a, ur);
            assert!(Selection::current(&a).is_none());
            let qr = state(&mut a).qr.take().unwrap();
            let mut reader = airgap::Collector::default();
            let mut response = None;
            for part in qr.parts {
                response = reader.push(&part, airgap::Purpose::Payment).unwrap();
            }
            assert_eq!(response.as_ref(), Some(&raw));
        }
        state(&mut a).reviewed = Some("a different message".into());
        assert!(Selection::current(&a).as_ref() != Some(&token));
        a.sent.clear();
        accept_response(&mut a, Some(raw.clone()));
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, pro::POLICY);
        assert_eq!(a.sent[0].1["signature"], STANDARD.encode(raw));
        assert!(state(&mut a).verified.is_none());
        assert!(Selection::current(&a).is_none());
    }
    #[test]
    fn verified_message_file_selection_expires_on_change_or_masking() {
        let mut a = crate::wallets::detail::menu::test_wallet();
        a.prefs.experimental_pro = true;
        scene_address(&mut a, 1);
        state(&mut a).verified = Some("test-proof".into());
        let token = Selection::review(&a).unwrap();
        assert!(Selection::current(&a).is_none());
        state(&mut a).verified = None;
        assert!(Selection::review(&a).as_ref() != Some(&token));
        state(&mut a).verified = Some("test-proof".into());
        a.prefs.privacy = Privacy::HideAll;
        assert!(Selection::review(&a).is_none());
    }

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
