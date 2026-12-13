//! Local queue. Only the daemon can reconstitute a review from a saved item.
use super::super::signers;
use super::*;
use crate::i18n::tr;
use crate::ui::{button::icon_button, ic};

#[derive(Default)]
pub(in crate::wallets::detail) struct State {
    pub(in crate::wallets::detail) saved: Option<Value>,
    pub(super) pending: Option<(Ticket, Action)>,
    pub(super) removing: bool,
    pub(super) slider: slider::State,
    failed: bool,
}
impl State {
    /// Keep a count-only projection even when reopening an older draft.
    /// Names, fingerprints and partial PSBTs belong to the transaction.
    pub(in crate::wallets::detail) fn set_saved(&mut self, r: &Value) {
        self.saved = r["revision"].as_str().map(|revision| {
            let count = r["signed_count"]
                .as_u64()
                .or_else(|| r["signed_by"].as_array().map(|v| v.len() as u64));
            let mut item = json!({"revision":revision, "signed_count":count});
            for key in [
                "required",
                "amount_sat",
                "recipient",
                "recipient_count",
                "extra_fee_sat",
                "observed",
            ] {
                if let Some(value) = r.get(key) {
                    item[key] = value.clone();
                }
            }
            if let Some(bump) = r.get("fee_bump") {
                item["fee_bump"] = json!({"txid":bump["txid"],"method":bump["method"]});
            }
            item
        });
    }

    pub(super) fn revision(&self) -> Value {
        self.saved
            .as_ref()
            .map(|r| r["revision"].clone())
            .unwrap_or_default()
    }
}
pub(super) enum Action {
    Save(u64),
    Resume,
    Discard,
}

pub(super) fn send(a: &mut App, args: Value, action: Action) {
    if !signers::visible(a) || a.wallets.detail.queue.pending.is_some() {
        return;
    }
    let ticket = a.send_ticket(pro::SIGNERS, args, TAG);
    let queue = &mut a.wallets.detail.queue;
    queue.pending = Some((ticket, action));
    queue.removing = false;
    queue.slider = slider::State::default();
    queue.failed = false;
}
fn resume(a: &mut App) {
    let d = &a.wallets.detail;
    if d.draft.is_some() || d.queue.saved.is_none() {
        return;
    }
    send(
        a,
        json!({"wallet":d.wallet,"action":"resume","revision":d.queue.revision()}),
        Action::Resume,
    );
}
pub(super) fn discard(a: &mut App) {
    let d = &a.wallets.detail;
    if !(d.queue.removing && d.queue.slider.completed())
        && !d.draft.as_ref().is_some_and(|f| f.outcome == Some(true))
    {
        return;
    }
    send(
        a,
        json!({"wallet":d.wallet,"action":"discard","revision":d.queue.revision()}),
        Action::Discard,
    );
}

pub(super) fn restore(review: &Value, serial: u64) -> Option<Form> {
    let points = review["outpoints"].as_array()?;
    let amounts = review["input_values_sat"].as_array()?;
    if points.len() != amounts.len()
        || !(1..=MAX_INPUTS).contains(&points.len())
        || !review["review_id"].is_string()
        || review["confirmation"].is_string()
    {
        return None;
    }
    let selected = points
        .iter()
        .zip(amounts)
        .map(|(op, value)| Some((op.as_str()?.to_owned(), value.as_u64()?)))
        .collect::<Option<std::collections::BTreeMap<_, _>>>()?;
    if selected.len() != points.len() {
        return None;
    }
    let form = Form {
        serial,
        selected,
        resumed_signers: review["signed_by"].clone(),
        review: Some(review.clone()),
        payment: intent::Payment::restore(review)?,
        graph: crate::txdetail::graph::Proposal::from_review(review),
        ..Default::default()
    };
    if form.payment.bump.is_some() && (!same_inputs(&form, review) || form.graph.is_none()) {
        return None;
    }
    Some(form)
}

pub(super) fn on_reply(a: &mut App, r: &Reply) -> bool {
    if !a
        .wallets
        .detail
        .queue
        .pending
        .as_ref()
        .is_some_and(|(t, _)| t.answers(a))
    {
        return false;
    }
    if !signers::visible(a) {
        a.wallets.detail.queue = State::default();
        return true;
    }
    let d = &mut a.wallets.detail;
    let Some((_, action)) = d.queue.pending.take() else {
        return false;
    };
    if r.error.is_none() && r.data["wallet"] == d.wallet {
        match action {
            Action::Save(serial) if r.data["queued"]["revision"].is_string() => {
                d.queue.set_saved(&r.data["queued"]);
                if d.draft.as_ref().is_some_and(|f| f.serial == serial) {
                    d.draft = None;
                }
                crate::txdetail::proposal_changed(a);
                return true;
            }
            Action::Resume if d.draft.is_none() => {
                d.dialogs += 1;
                d.draft = restore(&r.data, d.dialogs);
                if d.draft.is_some() {
                    return true;
                }
            }
            Action::Discard if r.data["discarded"] == true => {
                d.queue = State::default();
                crate::txdetail::proposal_changed(a);
                return true;
            }
            _ => {}
        }
    }
    if let Action::Save(serial) = action
        && let Some(f) = &mut d.draft
        && f.serial == serial
    {
        f.error = Some(t("connections:draft.queueFailed"));
    }
    d.queue.failed = true;
    true
}

pub(in crate::wallets::detail) fn panel(a: &App, tk: &Tk) -> Option<El> {
    let q = &a.wallets.detail.queue;
    let r = q.saved.as_ref()?;
    let signed = r["signed_count"].as_u64()? as usize;
    let k = r["required"].as_u64()? as usize;
    if !(1..=15).contains(&k) || signed >= k {
        return None;
    }
    let mut panel = ui::card(tk).padding(tk.r(1.)).gap(tk.r(0.5));
    let mut header = row()
        .w_full()
        .gap(tk.r(0.65))
        .center_y()
        .flex_wrap()
        .child(ic(&I::FILE_TEXT, tk.r(1.1), tk.warn.text))
        .child(
            text(if let Some(source) = r.get("fee_bump") {
                format!(
                    "{} · {}",
                    super::accelerate::method(source),
                    t("connections:workspace.savedProposal")
                )
            } else {
                t("connections:workspace.savedProposal")
            })
            .font(tk.tsm(600.))
            .color(tk.fg),
        )
        .child(pro::view::meter(tk, signed, k))
        .child(
            text(tr(
                "connections:workspace.savedCount",
                &[
                    ("signed", &signed.to_string()),
                    ("required", &k.to_string()),
                ],
            ))
            .font(tk.txs(500.))
            .color(tk.muted_fg),
        )
        .child(rune::el().grow(1.))
        .child(
            text(if let Some(n) = r["extra_fee_sat"].as_u64() {
                format!("+ {}", sats(n))
            } else {
                sats(r["amount_sat"].as_u64()?)
            })
            .font(tk.tbase(600.))
            .color(tk.fg),
        );
    if q.pending.is_some() {
        header = header.child(ui::helper(tk, &t("connections:draft.pending")));
    } else if !q.removing {
        header = header
            .child(
                button(
                    tk,
                    "wd-resume",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::ARROW_RIGHT),
                    &t("connections:draft.resume"),
                    true,
                )
                .on_press(resume),
            )
            .child(
                icon_button(
                    tk,
                    "wd-remove-request",
                    Variant::Ghost,
                    tk.r(2.),
                    &I::TRASH_2,
                    tk.r(1.),
                    t("connections:draft.removeQueued"),
                )
                .on_press(|a: &mut App| a.wallets.detail.queue.removing = true),
            );
    }
    panel = panel.child(header).child(
        if let Some(txid) = r["fee_bump"]["txid"].as_str() {
            text(format!("{} · {txid}", t("connections:bump.original")))
        } else if let Some(count) = r["recipient_count"].as_u64().filter(|n| *n > 1) {
            text(tr(
                "connections:draft.payeeCount",
                &[("count", &count.to_string())],
            ))
        } else {
            crate::ui::address::text(r["recipient"].as_str()?)
        }
        .wrap()
        .w_full()
        .font(tk.txs(400.).mono())
        .color(tk.muted_fg),
    );
    if r["observed"] == true {
        panel = panel.child(
            ui::helper(tk, &t("connections:workspace.savedObserved")).key("wd-queued-observed"),
        );
    }
    if q.failed {
        panel = panel.child(crate::ui::error_line(
            tk,
            t("connections:draft.queueFailed"),
        ));
    }
    if q.removing {
        panel = panel
            .child(ui::helper(tk, &t("connections:draft.queueWarning")))
            .child(
                ui::dialog_footer(
                    tk,
                    vec![
                        button(
                            tk,
                            "wd-keep",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("common:actions.cancel"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            a.wallets.detail.queue.removing = false;
                            a.wallets.detail.queue.slider = slider::State::default();
                        }),
                        slider::control(a, tk, slider::Target::Remove),
                    ],
                )
                .flex_wrap(),
            );
    }
    Some(panel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };

    #[test]
    fn late_save_reply_does_not_close_a_new_dialog() {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        let (id, ticket) = inject_ticket(&mut a, pro::SIGNERS, TAG);
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.queue.pending = Some((ticket, Action::Save(1)));
        d.draft = Some(Form {
            serial: 2,
            ..Default::default()
        });
        answer(
            &mut a,
            &id,
            pro::SIGNERS,
            json!({"wallet":"w","queued":{"revision":"saved"}}),
        );
        a.pump();
        assert_eq!(a.wallets.detail.queue.revision(), "saved");
        assert_eq!(a.wallets.detail.draft.as_ref().unwrap().serial, 2);
    }
    #[test]
    fn queue_keeps_no_signer_identity_and_still_warns_on_a_changed_key() {
        let mut a = quiet_app();
        let mut r = json!({"revision":"x","wallet":"w","review_id":"r","outpoints":["a:0"],
            "input_values_sat":[1234],"recipient":"demo","amount_sat":1000,"sat_vb":1,
            "required":2,"signed_by":["deadbeef"],"names":{"deadbeef":"Finance"},
            "fingerprints":["deadbeef"],"psbt":[1,2,3]});
        let d = &mut a.wallets.detail;
        d.queue.set_saved(&r);
        assert_eq!(
            d.queue.saved.as_ref().unwrap(),
            &json!({"revision":"x","signed_count":1,"required":2,"recipient":"demo","amount_sat":1000})
        );
        d.draft = Some(restore(&r, 1).unwrap());
        leave(&mut a, Leave::Close);
        assert!(a.wallets.detail.draft.is_none());
        a.wallets.detail.draft = Some(restore(&r, 2).unwrap());
        r["signed_by"] = json!(["bb00cc11"]);
        a.wallets.detail.draft.as_mut().unwrap().review = Some(r);
        leave(&mut a, Leave::Close);
        assert!(a.wallets.detail.draft.as_ref().unwrap().leaving.is_some());
    }

    #[test]
    fn resume_always_returns_to_review_without_authorizing_signing() {
        for masked in [false, true] {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.prefs.privacy = if masked {
                Privacy::HideAll
            } else {
                Privacy::Normal
            };
            let (id, ticket) = inject_ticket(&mut a, pro::SIGNERS, TAG);
            let d = &mut a.wallets.detail;
            d.generation = a.book_generation;
            d.wallet = "w".to_string();
            d.queue.saved = Some(json!({"revision":"x"}));
            d.queue.pending = Some((ticket, Action::Resume));
            answer(
                &mut a,
                &id,
                pro::SIGNERS,
                json!({"wallet":"w","review_id":"r","outpoints":["a:0"],"input_values_sat":[1234],
                "recipient":"demo","amount_sat":1000,"sat_vb":1,"signed_by":["deadbeef"]}),
            );
            a.pump();
            assert!(a.read(pro::SIGNERS).is_none());
            if masked {
                assert!(a.wallets.detail.draft.is_none());
                continue;
            }
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.selected["a:0"], 1234);
            assert_eq!(f.step(), 1);
            assert!(f.slider.idle() && f.pending.is_none() && f.usb.is_none());
        }
    }
}
