//! Only a verified, current challenge can offer a local receipt. Never persist proof bytes.
use super::*;
use crate::wallets::{marks, usb};

#[derive(Default)]
pub(super) struct State {
    fp: String,
    challenge: Value,
    proof: TextEdit,
    usb: Option<usb::Job>,
    device: Option<usb::Device>,
    verifying: bool,
    verified: bool,
    checked_at: u64,
    from_usb: bool,
    saved: bool,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn day() -> u64 {
    now() / 86400
}

// Separate wallet-policy and key hashes let the overview find due checks
// without asking for signer identities or loading the signature history.
fn prefix(a: &App, policy: &str) -> Option<String> {
    let hash = marks::key(a, &a.wallets.detail.wallet, &format!("check/{policy}"))?;
    Some(hash[..32].into())
}
fn key(a: &App, h: &History, fp: &str) -> Option<String> {
    let policy = h.data["policy"].as_str()?;
    let hash = marks::key(a, &a.wallets.detail.wallet, &format!("check/{policy}/{fp}"))?;
    Some(prefix(a, policy)? + &hash[32..])
}
fn date(value: &str) -> Option<u64> {
    value.strip_prefix("check:")?.parse().ok()
}
pub(in crate::wallets::detail) fn due(a: &App) -> bool {
    if !a.prefs.experimental_pro || !visible(a) {
        return false;
    }
    let Some(prefix) = a
        .wallets
        .detail
        .reminder_policy
        .as_deref()
        .and_then(|v| prefix(a, v))
    else {
        return false;
    };
    let now = day();
    a.prefs
        .wallet_options
        .range(prefix.clone()..)
        .take_while(|(k, _)| k.starts_with(&prefix))
        .any(|(_, v)| date(v).is_some_and(|n| n <= now))
}
fn reminder(a: &mut App, renew: bool) {
    if !visible(a) || !a.prefs.experimental_pro {
        return;
    }
    let Some(h) = &a.wallets.detail.signers else {
        return;
    };
    let Some(s) = &h.health else { return };
    let Some(k) = key(a, h, &s.fp) else { return };
    let old = a.prefs.wallet_options.get(&k).cloned();
    if renew && (!s.verified || old.is_none()) {
        return;
    }
    if !renew && old.is_some() {
        a.prefs.wallet_options.remove(&k);
    } else {
        a.prefs
            .wallet_options
            .insert(k.clone(), format!("check:{}", day() + 90));
    }
    if !crate::persist::save_wallet_options(a) {
        if let Some(old) = old {
            a.prefs.wallet_options.insert(k, old);
        } else {
            a.prefs.wallet_options.remove(&k);
        }
        a.toast(
            crate::app::ToastTone::Warning,
            &t("connections:safety.saveFailed"),
            None,
            None,
        );
    }
}

fn back(a: &mut App) {
    if let Some(h) = &mut a.wallets.detail.signers
        && h.health.take().is_some()
    {
        h.pending = None;
        h.error = None;
    }
}
pub(super) fn open(a: &mut App, fp: &str) {
    if !visible(a) || !a.prefs.experimental_pro {
        return;
    }
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    if !h.inline
        || !h.managing
        || h.pending.is_some()
        || h.health.is_some()
        || h.export
        || h.editing.is_some()
        || !h.data["names"][fp].is_string()
    {
        return;
    }
    h.health = Some(State {
        fp: fp.into(),
        ..Default::default()
    });
    let args = json!({"action":"health","policy":h.data["policy"],"fingerprint":fp});
    request(a, args);
}
fn submit(a: &mut App, device: Option<usb::Device>) {
    if !visible(a) || !a.prefs.experimental_pro {
        return;
    }
    let Some(h) = &mut a.wallets.detail.signers else {
        return;
    };
    let Some(s) = &mut h.health else { return };
    if h.pending.is_some() || s.usb.is_some() || s.verified || !s.challenge["nonce"].is_string() {
        return;
    }
    let mut args = json!({"action":"health","policy":h.data["policy"],"fingerprint":s.fp,"nonce":s.challenge["nonce"]});
    if let Some(model) = device {
        if s.challenge["usb"] != true || !matches!(model, usb::Device::BitBox | usb::Device::Trezor)
        {
            return;
        }
        s.device = Some(model);
        args["device"] = json!(true);
    } else {
        let proof = s.proof.text.trim();
        if proof.len() != 88 {
            return;
        }
        s.verifying = true;
        args["signature"] = json!(proof);
    }
    request(a, args);
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    if !a.prefs.experimental_pro || !visible(a) {
        close(a);
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(h) = &mut d.signers else { return };
    let Some(s) = &mut h.health else { return };
    let v = &r.data;
    let device = s.device.take();
    let checking = std::mem::take(&mut s.verifying);
    if r.kind == SIGNERS
        && r.error.is_none()
        && v["wallet"] == d.wallet
        && v["policy"] == h.data["policy"]
        && v["fingerprint"] == s.fp
        && v["nonce"]
            .as_str()
            .is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        if s.challenge.is_null()
            && v["path"].is_string()
            && v["message"].is_string()
            && !checking
            && device.is_none()
        {
            s.challenge =
                json!({"nonce":v["nonce"],"path":v["path"],"message":v["message"],"usb":v["usb"]});
            return;
        }
        if s.challenge["nonce"] == v["nonce"] {
            if checking && v["verified"] == true {
                s.verified = true;
                s.checked_at = now();
                // Keep the proof in this panel only until explicit save or close.
                reminder(a, true);
                return;
            }
            if let Some(model) = device
                && let Some(receive) = usb::Receive::from_review(&v["device"], model)
                && let Some(network) = v["device"]["network"].as_str()
                && let Some(msg) = s.challenge["message"].as_str()
            {
                s.usb = Some(usb::Job::start(
                    model,
                    network,
                    usb::Action::Message(receive, msg.to_owned()),
                ));
                return;
            }
        }
    }
    s.from_usb = false;
    h.error = Some(t(if s.challenge.is_null() {
        "connections:safety.unsupported"
    } else {
        "connections:safety.failed"
    }));
}

pub(super) fn poll(a: &mut App, tx: &mut rune::Tx) -> bool {
    if !a.prefs.experimental_pro || !visible(a) {
        close(a);
        return true;
    }
    let Some(h) = &mut a.wallets.detail.signers else {
        return false;
    };
    let Some(s) = &mut h.health else { return false };
    let Some(job) = &mut s.usb else { return false };
    let (changed, output) = job.poll(tx);
    if let Some(output) = output {
        s.usb = None;
        match output {
            usb::Output::Proof(proof) if proof.len() == 88 => {
                s.proof = TextEdit::new(&proof);
                s.from_usb = true;
                submit(a, None);
            }
            _ => h.error = Some(t("connections:pro.usbError")),
        }
        return true;
    }
    changed
}

fn remember(a: &mut App) {
    if !a.prefs.experimental_pro || !visible(a) {
        return;
    }
    let Some(s) = a
        .wallets
        .detail
        .signers
        .as_ref()
        .and_then(|h| h.health.as_ref())
    else {
        return;
    };
    if !s.verified || s.saved || s.checked_at == 0 {
        return;
    }
    let Some(nonce) = s.challenge["nonce"].as_str() else {
        return;
    };
    let (fp, usb, time, nonce, proof) = (
        s.fp.clone(),
        s.from_usb,
        s.checked_at,
        nonce.to_owned(),
        s.proof.text.trim().to_owned(),
    );
    local::signer(a, &fp, usb, time, nonce, proof);
}

pub(in crate::wallets::detail) fn recorded(a: &mut App, nonce: &str) {
    if let Some(s) = a
        .wallets
        .detail
        .signers
        .as_mut()
        .and_then(|h| h.health.as_mut())
        && s.verified
        && s.challenge["nonce"] == nonce
    {
        s.saved = true;
        s.proof = TextEdit::default();
    }
}

pub(super) fn entry(a: &App, tk: &Tk, h: &History, fp: &str) -> El {
    let due = key(a, h, fp)
        .and_then(|k| date(a.prefs.wallet_options.get(&k)?))
        .is_some_and(|n| n <= day());
    let id = fp.to_owned();
    let title = t(if due {
        "connections:safety.due"
    } else {
        "connections:safety.test"
    });
    crate::ui::icon_button(
        tk,
        &format!("health-{fp}"),
        if due { &I::CLOCK } else { &I::SHIELD_CHECK },
        &format!("{title} · {fp}"),
    )
    .on_press(move |a: &mut App| open(a, &id))
}

pub(super) fn panel(a: &App, tk: &Tk, h: &History, s: &State) -> El {
    let mut card = ui::card(tk)
        .key("wd-health")
        .padding(tk.card_pad())
        .gap(tk.r(0.85))
        .w_full()
        .max_w(tk.r(42.))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.55))
                .child(
                    crate::ui::icon_button(
                        tk,
                        "health-back",
                        &I::ARROW_LEFT,
                        &t("common:actions.back"),
                    )
                    .on_press(back),
                )
                .child(ui::card_title(tk, &t("connections:safety.test"))),
        )
        .child(row().w_full().child(view::signer(
            tk,
            &s.fp,
            h.data["names"][&s.fp].as_str().unwrap_or_default(),
            s.verified,
        )));
    if let Some(path) = s.challenge["path"].as_str() {
        card = card.child(ui::detail_row(
            tk,
            &t("connections:draft.derivation"),
            path,
            ui::Val::Name,
            None,
        ));
    }
    if s.verified {
        card = card.child(
            text(t("connections:safety.success"))
                .font(tk.tsm(550.))
                .color(ui::emerald_text(tk))
                .w_full()
                .wrap(),
        );
        if s.saved {
            card = card.child(ui::helper(tk, &t("connections:localChecks.saved")));
        } else if s.checked_at > 0 && h.data["identity"]["account"].is_string() {
            card = card.child(ui::helper(tk, &local::storage(a))).child(
                action(tk, "remember-signer", "connections:localChecks.saveSigner")
                    .on_press(remember),
            );
        }
    } else if h.pending.is_some() || s.usb.is_some() {
        card = card.child(ui::helper(tk, &t("connections:pro.checking")));
    } else if let Some(msg) = s.challenge["message"].as_str() {
        let copied = a
            .wallets
            .detail
            .copied
            .as_ref()
            .is_some_and(|(k, _)| k == "health-copy");
        card = card
            .child(ui::helper(tk, &t("connections:safety.instructions")))
            .child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(
                        text(msg.to_owned())
                            .font(tk.tsm(450.).mono())
                            .color(tk.fg)
                            .wrap_anywhere()
                            .w(0.)
                            .grow(1.),
                    )
                    .child(ui::copy_button(tk, "health-copy", msg, None, true, copied)),
            );
        if s.challenge["usb"] == true {
            card = card.child(
                row().w_full().gap(tk.r(0.5)).flex_wrap().children(
                    [usb::Device::Trezor, usb::Device::BitBox]
                        .into_iter()
                        .map(|model| {
                            button(
                                tk,
                                format!("health-{}", model.source()),
                                Variant::Outline,
                                Size::Sm,
                                None,
                                model.label(),
                                true,
                            )
                            .on_press(move |a: &mut App| submit(a, Some(model)))
                        }),
                ),
            );
        }
        let label = t("connections:explorer.external");
        let enabled = s.proof.text.trim().len() == 88;
        let mut verify = button(
            tk,
            "health-verify",
            Variant::Default,
            Size::Sm,
            None,
            &t("connections:explorer.verify"),
            enabled,
        );
        if enabled {
            verify = verify.on_press(|a: &mut App| submit(a, None));
        }
        card = card.child(ui::label(tk, &label)).child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.55))
                .child(
                    ui::input(
                        tk,
                        "health-proof",
                        &s.proof,
                        &label,
                        "Base64",
                        |a| {
                            &mut a
                                .wallets
                                .detail
                                .signers
                                .get_or_insert_with(Default::default)
                                .health
                                .get_or_insert_with(Default::default)
                                .proof
                        },
                        false,
                    )
                    .w(0.)
                    .grow(1.),
                )
                .child(verify),
        );
    }
    if let Some(err) = &h.error {
        card = card.child(crate::ui::error_line(tk, err));
    }
    if let Some(k) = key(a, h, &s.fp)
        && !s.challenge.is_null()
    {
        let on = a.prefs.wallet_options.contains_key(&k);
        let label = t("connections:safety.reminder");
        card = card
            .child(crate::wallets::workspace::divider(tk))
            .child(ui::checkbox_row(
                tk,
                "health-reminder",
                on,
                true,
                &label,
                ui::helper(tk, &label).w(0.).grow(1.),
                |a| reminder(a, false),
            ));
    }
    card
}

pub(in crate::wallets::detail) fn scene(a: &mut App) {
    super::scene_manage(a, false);
    if let Some(h) = &mut a.wallets.detail.signers {
        h.data["policy"] = json!("ad5f169a".repeat(8));
        h.health = Some(State {
            fp: "c7d82f40".into(),
            challenge: json!({"path":"m/48'/1'/0'/2'/0/0","message":format!("Kassiber signer test only | regtest | {} | c7d82f40 | {}","ad5f169a".repeat(8),"dbac1578".repeat(4))}),
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod checks {
    use super::super::tests::{history, pending};
    use super::*;
    use crate::app::tests::answer;
    #[test]
    fn only_a_verified_challenge_can_save_one_receipt() {
        let mut a = history();
        local::fixture(&mut a);
        let fp = "aa0000bb";
        open(&mut a, fp);
        let id = pending(&mut a);
        let mut v = json!({"wallet":"w","policy":"a".repeat(64),"fingerprint":fp,"nonce":"b".repeat(32),"path":"m/84'/1'/0'/0/0","message":"private challenge"});
        answer(&mut a, &id, SIGNERS, v.clone());
        a.pump();
        remember(&mut a);
        let h = a.wallets.detail.signers.as_mut().unwrap();
        h.health.as_mut().unwrap().proof = TextEdit::new("x".repeat(88));
        submit(&mut a, None);
        let id = pending(&mut a);
        v["verified"] = json!(true);
        answer(&mut a, &id, SIGNERS, v);
        a.pump();
        assert!(local::sent(&a).is_empty());
        a.prefs.privacy = crate::app::Privacy::HideAll;
        remember(&mut a);
        assert!(local::sent(&a).is_empty());
        a.prefs.privacy = crate::app::Privacy::Normal;
        remember(&mut a);
        remember(&mut a);
        let edits = local::sent(&a);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0]["edit"]["Signer"]["nonce"], "b".repeat(32));
        assert!(
            !a.wallets
                .detail
                .signers
                .as_ref()
                .unwrap()
                .health
                .as_ref()
                .unwrap()
                .saved
        );
        let utc = edits[0]["edit"]["Signer"]["utc"].as_u64().unwrap();
        local::answer_check(
            &mut a,
            json!({"Bip137Signer":{"key":"d".repeat(64),"usb":false}}),
            utc,
        );
        let s = a
            .wallets
            .detail
            .signers
            .as_ref()
            .unwrap()
            .health
            .as_ref()
            .unwrap();
        assert!(s.saved);
        assert!(s.proof.text.is_empty());
    }
    #[test]
    fn local_reminder_is_scoped_and_only_a_current_proof_renews_it() {
        for case in ["match", "nonce", "back", "lock", "disabled"] {
            let mut a = history();
            a.shell.book = Some("test book".into());
            a.wallets.detail.reminder_policy = Some("original".into());
            let fp = "aa0000bb";
            open(&mut a, fp);
            let id = pending(&mut a);
            let mut v = json!({"wallet":"w","policy":"original","fingerprint":fp,"nonce":"b".repeat(32),"path":"m/48'/1'/0'/2'/0/0","message":"test"});
            answer(&mut a, &id, SIGNERS, v.clone());
            a.pump();
            assert!(a.prefs.wallet_options.is_empty());
            reminder(&mut a, false);
            let h = a.wallets.detail.signers.as_ref().unwrap();
            let k = key(&a, h, fp).unwrap();
            assert_eq!(k.len(), 64);
            assert_ne!(k, key(&a, h, "ff0000aa").unwrap());
            assert!(!due(&a));
            a.prefs.wallet_options.insert(k.clone(), "check:1".into());
            assert!(due(&a));
            a.shell.book = Some("other".into());
            assert!(!due(&a));
            a.shell.book = Some("test book".into());
            let h = a.wallets.detail.signers.as_mut().unwrap();
            h.health.as_mut().unwrap().proof = TextEdit::new("x".repeat(88));
            submit(&mut a, None);
            let id = pending(&mut a);
            v["verified"] = json!(true);
            match case {
                "nonce" => v["nonce"] = json!("c".repeat(32)),
                "back" => back(&mut a),
                "lock" => a.locked = true,
                "disabled" => a.prefs.experimental_pro = false,
                _ => {}
            }
            answer(&mut a, &id, SIGNERS, v);
            a.pump();
            assert_eq!(a.prefs.wallet_options[&k] == "check:1", case != "match");
            assert!(!a.reads.contains_key(SIGNERS));
            if case == "match" {
                assert!(!due(&a));
                reminder(&mut a, false);
                assert!(a.prefs.wallet_options.is_empty());
            }
        }
    }
}
