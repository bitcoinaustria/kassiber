//! Local acceleration choices for the currently visible Bitcoin observation.
//! Only a press on Speed up requests options. The display poll only invalidates them.
use super::{Open, Tab};
use crate::{
    app::{App, Reply, Ticket},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
    },
    wallets::{self, detail::accelerate_transaction},
};
use rune::{El, row, text};
use serde_json::{Value, json};

pub(super) const TAG: &str = "txd.bump";
const KIND: &str = "ui.wallets.draft";

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    source: Value,
    ticket: Option<Ticket>,
    data: Value,
    message: Option<&'static str>,
}

fn active(a: &App, o: &Open) -> bool {
    o.tab == Tab::Details && o.visible_in_book(a)
}

fn identity(a: &App, o: &Open) -> Option<Value> {
    let r = o.record.as_ref()?;
    if !a.prefs.experimental_pro
        || !active(a, o)
        || super::off_chain(r)
        || wallets::focused(a)
        || r["conf"].as_f64() != Some(0.)
        || r["queueStatus"] == "failed"
        || super::draft::direction(r) == super::draft::Direction::Receive
        || r["rbf"] == false
    {
        return None;
    }
    let (id, txid) = wallets::bitcoin_identity(r)?;
    Some(json!({"row":id,"txid":txid}))
}

pub(super) fn poll(a: &mut App) -> bool {
    let Some(o) = a.detail.open.as_deref() else {
        return false;
    };
    if o.bump.source.is_null()
        || (o.bump.generation == a.book_generation
            && identity(a, o).as_ref() == Some(&o.bump.source))
    {
        return false;
    }
    a.detail.open.as_mut().unwrap().bump = State::default();
    true
}

fn toggle(a: &mut App, serial: u64, source: &Value) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if o.serial != serial || o.saving || identity(a, o).as_ref() != Some(source) {
        return;
    }
    if !o.bump.source.is_null() {
        a.detail.open.as_mut().unwrap().bump = State::default();
        return;
    }
    let ticket = a.send_ticket(KIND, json!({"fee_bump":source}), TAG);
    a.detail.open.as_mut().unwrap().bump = State {
        generation: a.book_generation,
        source: source.clone(),
        ticket: Some(ticket),
        ..Default::default()
    };
}

pub(super) fn action(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let source = identity(a, o)?;
    let serial = o.serial;
    let open = o.bump.source == source && o.bump.generation == a.book_generation;
    Some(
        ui::button::icon_button(
            tk,
            "txd-bump-toggle",
            Variant::Ghost,
            tk.r(1.7),
            &I::GAUGE,
            tk.r(1.05),
            t("connections:bump.title"),
        )
        .disabled(o.saving)
        .expanded(open)
        .on_press(move |a: &mut App| toggle(a, serial, &source)),
    )
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if !o.bump.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    let serial = o.serial;
    let current = !o.saving
        && o.bump.generation == a.book_generation
        && identity(a, o).as_ref() == Some(&o.bump.source);
    let s = &mut a.detail.open.as_mut().unwrap().bump;
    s.ticket = None;
    if !current {
        *s = State::default();
        return;
    }
    if r.kind == KIND
        && r.error.is_none()
        && r.data["fee_bump"] == s.source
        && r.data["wallet"].is_string()
        && r.data["network"].is_string()
        && r.data.get("cancel").is_none()
        && r.data.get("psbt").is_none()
        && r.data.get("review_id").is_none()
        && r.data["parent_vbytes"]
            .as_u64()
            .is_some_and(|n| (1..=100_000).contains(&n))
        && r.data["parent_fee_sat"].is_u64()
        && r.data["outputs"].is_array()
    {
        if !r.data["rbf"].is_object() {
            s.message = Some("connections:bump.noOptions");
        } else {
            s.data = r.data.clone();
            if replaceable(&s.data) && available(&s.data["rbf"]) {
                begin(a, serial, false);
            }
        }
    } else if r.error_detail["code"] == "draft_queued" {
        s.message = Some("connections:bump.queued");
    } else {
        s.message = Some("connections:bump.noOptions");
    }
}

fn current(a: &App, serial: u64) -> Option<&State> {
    let o = a.detail.open.as_deref()?;
    let s = &o.bump;
    (o.serial == serial
        && s.generation == a.book_generation
        && identity(a, o).as_ref() == Some(&s.source)
        && s.data["fee_bump"] == s.source
        && !o.saving)
        .then_some(s)
}

fn replaceable(v: &Value) -> bool {
    v["rbf"]["change_sat"].is_u64() || v["rbf"]["can_add"] == true
}

fn available(option: &Value) -> bool {
    option.is_object() && option.get("reserved_by").is_none()
}
fn reserved(tk: &Tk, option: &Value, label: &str) -> Option<El> {
    let ids = option.get("reserved_by")?;
    let mut list = rune::col().w_full().gap(tk.r(0.35)).child(
        text(format!(
            "{} · {}",
            t(label),
            t("connections:advanced.reserved")
        ))
        .font(tk.tsm(500.))
        .color(tk.warn.text)
        .wrap()
        .w_full(),
    );
    for id in ids
        .as_array()
        .into_iter()
        .flatten()
        .take(64)
        .filter_map(|s| s.as_str()?.parse::<bitcoin::Txid>().ok())
    {
        list = list.child(
            text(id.to_string())
                .font(tk.txs(440.).mono())
                .color(tk.muted_fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    Some(list)
}

fn begin(a: &mut App, serial: u64, cancel: bool) {
    let Some(s) = current(a, serial).filter(|s| available(&s.data["rbf"])) else {
        return;
    };
    let mut data = s.data.clone();
    if cancel {
        data["cancel"] = json!(true);
    }
    let opened = accelerate_transaction(a, &data, None);
    if let Some(o) = &mut a.detail.open
        && o.serial == serial
    {
        if opened {
            o.bump = State::default();
        } else {
            o.bump.message = Some("connections:bump.busy");
        }
    }
}

pub(super) fn view(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let serial = o.serial;
    let s = &o.bump;
    if s.generation != a.book_generation || identity(a, o).as_ref() != Some(&s.source) {
        return None;
    }
    let mut panel = rune::col().w_full().key("txd-accelerate").gap(tk.r(0.65));
    if s.ticket.is_some() {
        return Some(
            panel.child(
                text(t("connections:bump.checking"))
                    .font(tk.tsm(440.))
                    .color(tk.muted_fg)
                    .role("status"),
            ),
        );
    }
    if let Some(key) = s.message {
        panel = panel.child(
            row()
                .w_full()
                .gap(tk.r(0.55))
                .center_y()
                .child(ui::ic(&I::INFO, tk.r(1.), tk.muted_fg))
                .child(
                    text(t(key))
                        .font(tk.tsm(440.))
                        .color(tk.muted_fg)
                        .wrap()
                        .w(0.)
                        .grow(1.),
                ),
        );
        return Some(panel);
    }
    let s = current(a, serial)?;
    let v = &s.data;
    if !available(&v["rbf"]) {
        return Some(panel.children(reserved(tk, &v["rbf"], "connections:bump.replace")));
    }
    // Some parents can only be cancelled. A speed-up must never
    // silently replace the recipient with our own wallet.
    if !replaceable(v) {
        let actions = row().w_full().center_y().gap(tk.r(0.4)).flex_wrap().child(
            text(t("connections:bump.noOptions"))
                .font(tk.tsm(440.))
                .color(tk.muted_fg)
                .wrap()
                .grow(1.)
                .min_w(0.),
        );
        let actions = actions.child(
            button(
                tk,
                "txd-rbf-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("connections:advanced.cancel"),
                true,
            )
            .help(t("connections:advanced.cancelHelp"))
            .on_press(move |a: &mut App| begin(a, serial, true)),
        );
        return Some(panel.child(actions));
    }
    None
}

pub(super) fn scene(a: &mut App) {
    let Some(o) = a.detail.open.as_deref_mut() else {
        return;
    };
    let Some(r) = &mut o.record else {
        return;
    };
    r["conf"] = json!(0);
    r["queueStatus"] = json!("pending");
    let Some((id, txid)) = wallets::bitcoin_identity(r) else {
        return;
    };
    let source = json!({"row":id,"txid":txid});
    let data = json!({"fee_bump":source,"wallet":"scene","network":r["network"],"parent_vbytes":276,
        "parent_fee_sat":r["feeSat"].as_u64().unwrap_or(553),"rbf":{"change_sat":29447},
        "outputs":[{"change":true,"amount_sat":29447,"vout":1}]});
    o.bump = State {
        source,
        data,
        generation: a.book_generation,
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{
            Privacy, Route,
            tests::{answer, inject_ticket, quiet_app},
        },
        txdetail::Tab,
    };
    fn app() -> App {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.locked = false;
        a.onboarding.identity = Some(Default::default());
        a.route = Route("/transactions".into());
        a.prefs.privacy = Privacy::Normal;
        for (kind, data) in [
            (
                "ui.profiles.snapshot",
                json!({"activeProfileId":"p","activeWorkspaceId":"space"}),
            ),
            (
                "ui.overview.snapshot",
                json!({"connections":[{"id":"w","kind":"descriptor","network":"signet","label":"Treasury"}]}),
            ),
        ] {
            a.reads.insert(
                kind.to_owned(),
                Reply {
                    kind: kind.to_owned(),
                    data,
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
        }
        let mut o = Open::new("row", Tab::Details, vec![]);
        o.scope = Some(a.expected_scope());
        o.generation = Some(a.book_generation);
        o.loading = false;
        o.record = Some(
            json!({"id":"row","chain":"bitcoin","asset":"BTC","amountSat":-21000,"externalId":"ab".repeat(32),"conf":0}),
        );
        a.detail.open = Some(Box::new(o));
        a
    }
    fn inject(a: &mut App) -> (String, Value) {
        let source = identity(a, a.detail.open.as_deref().unwrap()).unwrap();
        let data = json!({"wallet":"w","network":"signet","fee_bump":source,"parent_fee_sat":125,"parent_vbytes":144,
            "rbf":{"input_values_sat":[22000],"outpoints":[format!("{}:1","ac".repeat(32))],
                "recipient_count":1,"amount_sat":21000,"change_sat":875,
                "recipients":[{"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","amount_sat":21000}]},
            "outputs":[{"vout":0,"amount_sat":21000,"address":"tb1qtest"},{"vout":2,"amount_sat":35000,"address":"tb1qother"}]});
        let (id, ticket) = inject_ticket(a, KIND, TAG);
        a.detail.open.as_mut().unwrap().bump = State {
            generation: a.book_generation,
            source,
            ticket: Some(ticket),
            ..Default::default()
        };
        (id, data)
    }
    #[test]
    fn only_a_current_unconfirmed_bitcoin_record_requests_local_options() {
        for case in [
            "incoming",
            "incoming_swap",
            "outgoing",
            "no_signal",
            "watch-only",
            "confirmed",
            "switched",
            "liquid",
            "broken",
            "hidden",
            "failed",
            "locked",
            "loading",
        ] {
            let mut a = app();
            let o = a.detail.open.as_deref_mut().unwrap();
            let r = o.record.as_mut().unwrap();
            match case {
                "incoming" => r["amountSat"] = json!(14200),
                "incoming_swap" => {
                    r["amountSat"] = json!(14200);
                    r["type"] = json!("Swap");
                }
                "no_signal" => r["rbf"] = json!(false),
                "watch-only" => a.prefs.experimental_pro = false,
                "confirmed" => r["conf"] = json!(1),
                "switched" => a.book_generation += 1,
                "liquid" => r["chain"] = json!("liquid"),
                "broken" => r["externalId"] = json!("other"),
                "failed" => r["queueStatus"] = json!("failed"),
                "hidden" => a.prefs.privacy = Privacy::HideAmounts,
                "locked" => a.locked = true,
                "loading" => o.loading = true,
                _ => {}
            }
            let eligible = case == "outgoing";
            let serial = o.serial;
            let source = json!({"row":"row","txid":"ab".repeat(32)});
            assert!(!poll(&mut a));
            assert!(a.pending.is_empty());
            assert_eq!(
                action(&a, &a.tk(), a.detail.open.as_deref().unwrap()).is_some(),
                eligible,
                "{case}"
            );
            toggle(&mut a, serial, &source);
            assert!(!poll(&mut a));
            assert_eq!(a.pending.len(), usize::from(eligible));
            assert!(a.pending.values().all(|(_, kind, _)| kind == KIND));
        }
    }

    #[test]
    fn a_queue_change_closes_options_and_discards_the_old_reply() {
        let mut a = app();
        let (old_id, data) = inject(&mut a);
        let serial = a.detail.open.as_ref().unwrap().serial;
        crate::txdetail::proposal_changed(&mut a);
        assert!(!poll(&mut a));
        toggle(&mut a, serial, &data["fee_bump"]);
        crate::app::tests::drop_answers(&mut a);
        let new_id = a
            .pending
            .iter()
            .find(|(id, (_, kind, _))| *id != &old_id && kind == KIND)
            .unwrap()
            .0
            .clone();
        answer(&mut a, &old_id, KIND, data.clone());
        a.pump();
        assert!(current(&a, serial).is_none());
        answer(&mut a, &new_id, KIND, data);
        a.pump();
        assert!(wallets::focused(&a));
        assert_eq!(a.route.path(), "/connections/w");
        assert!(a.read(KIND).is_none());
        crate::txdetail::proposal_changed(&mut a);
        assert!(current(&a, serial).is_none());
        assert!(!poll(&mut a));
    }

    #[test]
    fn closing_while_loading_ignores_the_reply_and_reopening_checks_again() {
        let mut a = app();
        let (id, data) = inject(&mut a);
        let serial = a.detail.open.as_ref().unwrap().serial;
        toggle(&mut a, serial, &data["fee_bump"]);
        answer(&mut a, &id, KIND, data.clone());
        a.pump();
        assert!(!poll(&mut a));
        assert!(view(&a, &a.tk(), a.detail.open.as_deref().unwrap()).is_none());
        toggle(&mut a, serial, &data["fee_bump"]);
        assert!(a.detail.open.as_ref().unwrap().bump.ticket.is_some());
        a.prefs.experimental_pro = false;
        assert!(poll(&mut a));
        assert!(a.detail.open.as_ref().unwrap().bump.ticket.is_none());
    }

    #[test]
    fn stale_options_never_navigate_or_replace_a_different_form() {
        for case in [
            "match",
            "wallet",
            "book",
            "scope",
            "lock",
            "hidden",
            "new_tab",
            "id",
            "txid",
            "unexpected_psbt",
            "unexpected_cancel",
            "saving",
            "cancel_only",
            "reserved",
            "confirmed",
        ] {
            let mut a = app();
            let (id, mut data) = inject(&mut a);
            let o = a.detail.open.as_mut().unwrap();
            let serial = o.serial;
            match case {
                "wallet" => data["wallet"] = json!("other"),
                "book" => a.book_generation += 1,
                "scope" => o.scope = None,
                "lock" => a.locked = true,
                "hidden" => a.prefs.privacy = Privacy::HideAll,
                "new_tab" => o.bump = State::default(),
                "id" => o.record.as_mut().unwrap()["id"] = json!("other"),
                "txid" => data["fee_bump"]["txid"] = json!("de".repeat(32)),
                "unexpected_cancel" => data["cancel"] = json!(true),
                "cancel_only" => data["rbf"]["change_sat"] = Value::Null,
                "saving" => o.saving = true,
                "unexpected_psbt" => data["psbt"] = json!([1]),
                "reserved" => data["rbf"]["reserved_by"] = json!(["aa".repeat(32)]),
                "confirmed" => o.record.as_mut().unwrap()["conf"] = json!(1),
                _ => {}
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            assert!(a.read(KIND).is_none());
            if case != "match" {
                assert_eq!(a.route.path(), "/transactions", "{case}");
            }
            assert_eq!(wallets::focused(&a), case == "match", "{case}");
            assert_eq!(a.detail.open.as_ref().unwrap().serial, serial);
            if case == "match" {
                assert_eq!(a.route.path(), "/connections/w");
                assert!(a.pending.values().all(|(_, kind, _)| !matches!(
                    kind.as_str(),
                    "ui.backends.query" | "ui.wallets.signatures" | "ui.wallets.broadcast"
                )));
            }
        }
    }
}
