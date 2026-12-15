//! An explicit local export of the final witness transaction. Only keep
//! the bytes while the signed transaction is expanded in the broadcast view.
use super::*;
pub(super) use crate::transaction_hex::Preview;
fn active(a: &App) -> Option<&Form> {
    if !payment_scope(a) || !payment_active(a) || a.wallets.detail.queue.pending.is_some() {
        return None;
    }
    a.wallets.detail.draft.as_ref().filter(|f| {
        f.step() == 3
            && f.pending.is_none()
            && f.usb.is_none()
            && f.outcome.is_none()
            && !has_panel(f)
    })
}

fn current(a: &mut App, serial: u64) -> Option<&mut Preview> {
    active(a).filter(|f| f.serial == serial)?;
    a.wallets.detail.draft.as_mut()?.transaction_hex.as_mut()
}

fn toggle(a: &mut App, serial: u64) {
    if active(a).is_none_or(|f| f.serial != serial) {
        return;
    }
    if let Some(f) = &mut a.wallets.detail.draft
        && f.transaction_hex.take().is_none()
    {
        request(a, Action::Save(Destination::PreviewTransaction));
    }
}

pub(super) fn show(a: &mut App, review: &Value) {
    if active(a).is_none() {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };

    f.transaction_hex =
        validated(review).and_then(|(hex, tx)| Preview::new(hex, &tx, &review["network"]));
    if f.transaction_hex.is_none() {
        f.error = Some(t("connections:draft.writeError"));
    }
}

pub(super) fn validated(review: &Value) -> Option<(&str, bitcoin::Transaction)> {
    if review["transaction_hex"].as_str()?.len()
        > 2 * bitcoin::Transaction::MAX_STANDARD_WEIGHT.to_wu() as usize
    {
        return None;
    }
    let (hex, tx) = crate::transaction_hex::decode(review)?;
    tx.input
        .iter()
        .all(|i| !i.witness.is_empty())
        .then_some((hex, tx))
}

pub(super) fn view(tk: &Tk, f: &Form) -> El {
    let serial = f.serial;
    let disclosure = compose::disclosure(
        tk,
        "wd-tx-hex",
        &t("connections:draft.raw"),
        "",
        f.transaction_hex.is_some(),
    )
    .on_press(move |a: &mut App| toggle(a, serial));
    let Some(preview) = &f.transaction_hex else {
        return disclosure;
    };

    col()
        .w_full()
        .gap(tk.r(0.5))
        .child(disclosure)
        .child(crate::transaction_hex::view(
            tk,
            preview,
            serial,
            current,
            |a, tx| save(a, tx, Format::Transaction),
            Some(ui::helper(tk, &t("connections:draft.rawHelp"))),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers};
    use bitcoin::{Transaction, consensus::encode::serialize_hex};
    use page::tests::{offline, payment, view as payment_view};

    const KIND: &str = "ui.wallets.signatures";

    fn signed(a: &mut App, outputs: usize) -> Value {
        offline(a);
        scene(a, 3);
        let r = a
            .wallets
            .detail
            .draft
            .as_mut()
            .unwrap()
            .review
            .as_mut()
            .unwrap();
        let mut tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn {
                previous_output: r["outpoints"][0].as_str().unwrap().parse().unwrap(),
                ..Default::default()
            }],
            output: vec![
                bitcoin::TxOut {
                    value: bitcoin::Amount::from_sat(1000),
                    script_pubkey: bitcoin::ScriptBuf::new(),
                };
                outputs
            ],
        };
        // Transport fixture only. Quorum and script verification run in the daemon.
        tx.input[0].witness.push([1u8; 64]);
        r["txid"] = json!(tx.compute_txid().to_string());
        r["wallet"] = json!("w");
        r["psbt"] = json!(b"psbt\xffexample".as_slice());
        let mut reply = r.clone();
        reply.as_object_mut().unwrap().remove("confirmation");
        reply["transaction_hex"] = json!(serialize_hex(&tx));
        reply
    }

    fn respond(a: &mut App, data: Value) {
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == KIND)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        answer(a, &id, KIND, data);
        a.pump();
        assert!(!a.reads.contains_key(KIND));
    }

    #[test]
    fn only_the_current_final_transaction_can_be_expanded() {
        let mut a = payment();
        a.sent.clear();
        toggle(&mut a, 0);
        assert!(a.sent.is_empty());
        for case in [
            "txid",
            "review_id",
            "wallet",
            "network",
            "signed_by",
            "outpoints",
            "transaction_hex",
            "different_bytes",
            "unsigned",
            "valid",
        ] {
            let mut reply = signed(&mut a, 1);
            let original = reply["transaction_hex"].clone();
            toggle(&mut a, 1);
            assert!(a.sent.is_empty());
            toggle(&mut a, 0);
            assert_eq!(a.sent.len(), 1);
            let (kind, args) = &a.sent[0];
            assert_eq!(kind, KIND);
            assert_eq!(args["export_tx"], true);
            assert_eq!(args["txid"], reply["txid"]);
            assert!(args["confirm"].is_null() && args["signed"].is_null());
            match case {
                "valid" => {}
                "unsigned" | "different_bytes" => {
                    let mut tx: Transaction =
                        bitcoin::consensus::encode::deserialize_hex(original.as_str().unwrap())
                            .unwrap();
                    if case == "unsigned" {
                        tx.input[0].witness.clear();
                        assert_eq!(reply["txid"], tx.compute_txid().to_string());
                    } else {
                        tx.output[0].value = bitcoin::Amount::from_sat(999);
                    }
                    reply["transaction_hex"] = json!(serialize_hex(&tx));
                }
                field => reply[field] = json!("wrong"),
            }
            respond(&mut a, reply);
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.step(), 3);
            assert!(!f.sending && !f.slider.completed() && f.copy_pending.is_none());
            assert_eq!(f.error.is_none(), case == "valid", "{case}");
            assert_eq!(f.transaction_hex.is_some(), case == "valid", "{case}");
            if let Some(p) = &f.transaction_hex {
                assert_eq!(original, p.hex.as_str());
                toggle(&mut a, 0);
                assert!(
                    a.wallets
                        .detail
                        .draft
                        .as_ref()
                        .unwrap()
                        .transaction_hex
                        .is_none()
                );
            }
            assert!(
                a.sent
                    .iter()
                    .all(|(kind, _)| kind != "ui.wallets.broadcast")
            );
            a.sent.clear();
        }
    }

    #[test]
    fn preview_is_opt_in_and_keeps_the_complete_hex_across_pages() {
        let size = (1440., 1050.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "signed-hex",
            size,
            payment,
            payment_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        let mut reply = Value::Null;
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            reply = signed(a, 140);
        });
        let copies = crate::osleaks::clipboard::recorded().len();
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert!(
            !rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("wd-copy-hex"))
        );
        rt.click("wd-tx-hex");
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("wd-transaction-id"))
        );
        rt.update(|a, _| respond(a, reply.clone()));
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        for k in ["wd-copy-hex", "wd-save-hex", "wd-send", "wd-hex-next"] {
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(k)),
                "{k}"
            );
        }
        let hover = |rt: &mut rune::Runtime<App>, key| {
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.frame(1. / 60.);
            rt.frame(0.25);
            rt.help_tooltip()
                .unwrap_or_else(|| panic!("no help for {key} at {x},{y}"))
                .0
                .to_owned()
        };
        let tip = hover(&mut rt, "wd-hex-field-9");
        assert!(tip.contains(&sats(1000)) && tip.contains("49–56"), "{tip}");
        rt.click("wd-hex-field-9");
        rt.pointer_leave();
        rt.frame(1. / 60.);
        assert_eq!(current(&mut rt.state, 0).unwrap().selected, Some(9));
        rt.click("wd-hex-next");
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let p = rt
            .state
            .wallets
            .detail
            .draft
            .as_ref()
            .unwrap()
            .transaction_hex
            .as_ref()
            .unwrap();
        assert_eq!(p.page, 1);
        assert_eq!(p.selected, None);
        assert_eq!(reply["transaction_hex"], p.hex.as_str());
        // Output 108 starts three bytes before this page. Its tooltip must
        // describe the entire little-endian value at its original offset.
        let tip = hover(&mut rt, "wd-hex-field-225");
        assert!(
            tip.contains("#108") && tip.contains("1021–1028") && tip.contains(&sats(1000)),
            "{tip}"
        );
        assert_eq!(crate::osleaks::clipboard::recorded().len(), copies);
        rt.click("wd-copy-hex");
        assert_eq!(crate::osleaks::clipboard::recorded().len(), copies + 1);
        assert!(
            rt.state
                .sent
                .iter()
                .all(|(kind, _)| kind != "ui.wallets.broadcast")
        );
    }
}
