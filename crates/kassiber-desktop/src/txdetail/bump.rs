//! Local acceleration choices for the currently visible Bitcoin observation.
//! No backend questions and no proposal are issued from this display read.
use super::{Open, signatures::active, widgets::surface_inset};
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
    },
    wallets::{
        self,
        detail::{accelerate_transaction, sats},
    },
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
    output: usize,
    message: Option<&'static str>,
}

fn identity(a: &App, o: &Open) -> Option<Value> {
    let r = o.record.as_ref()?;
    if !a.prefs.experimental_pro
        || !active(a, o)
        || wallets::focused(a)
        || r["conf"].as_f64() != Some(0.)
        || r["queueStatus"] == "failed"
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
    let Some(source) = identity(a, o) else {
        if !o.bump.source.is_null() {
            a.detail.open.as_mut().unwrap().bump = State::default();
            return true;
        }
        return false;
    };
    if o.bump.source == source && o.bump.generation == a.book_generation {
        return false;
    }
    let ticket = a.send_ticket(KIND, json!({"fee_bump":source}), TAG);
    if let Some(o) = a.detail.open.as_mut() {
        o.bump = State {
            generation: a.book_generation,
            source,
            ticket: Some(ticket),
            ..Default::default()
        };
    }
    true
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if !o.bump.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    let current =
        o.bump.generation == a.book_generation && identity(a, o).as_ref() == Some(&o.bump.source);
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
        && r.data.get("psbt").is_none()
        && r.data.get("review_id").is_none()
        && r.data["parent_vbytes"]
            .as_u64()
            .is_some_and(|n| (1..=100_000).contains(&n))
        && r.data["parent_fee_sat"].is_u64()
        && r.data["outputs"].is_array()
    {
        s.data = r.data.clone();
    } else if r.error_detail["code"] == "draft_queued" {
        s.message = Some("connections:bump.queued");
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

fn begin(a: &mut App, serial: u64, vout: Option<u32>) {
    let Some(s) = current(a, serial) else {
        return;
    };
    let valid = match vout {
        None => s.data["rbf"].is_object(),
        Some(n) => s.data["outputs"][s.output]["vout"] == n,
    };
    if !valid {
        return;
    }
    let data = s.data.clone();
    if !accelerate_transaction(a, &data, vout)
        && let Some(o) = &mut a.detail.open
    {
        o.bump.message = Some("connections:bump.busy");
    }
}

pub(super) fn view(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let serial = o.serial;
    let s = &o.bump;
    if s.generation != a.book_generation || identity(a, o).as_ref() != Some(&s.source) {
        return None;
    }
    let mut panel = surface_inset(tk)
        .key("txd-accelerate")
        .padding(tk.r(0.85))
        .gap(tk.r(0.65));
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
        if s.data.is_null() {
            return Some(panel);
        }
    }
    let s = current(a, serial)?;
    let v = &s.data;
    let outputs = v["outputs"].as_array()?;
    let replace =
        v["rbf"].is_object() && (v["rbf"]["change_sat"].is_u64() || v["rbf"]["can_add"] == true);
    if !v["rbf"].is_object() && outputs.is_empty() {
        return None;
    }
    let size = v["parent_vbytes"].as_u64()?;
    let fee = v["parent_fee_sat"].as_u64()?;
    let value = sats(fee);
    let tenths = fee
        .checked_mul(10)?
        .checked_add(size / 2)?
        .checked_div(size)?;
    let rate = crate::format::decimal_input(&format!("{}.{:01}", tenths / 10, tenths % 10));
    panel = panel.child(
        row()
            .w_full()
            .gap(tk.r(0.45))
            .flex_wrap()
            .center_y()
            .child(ui::ic(&I::GAUGE, tk.r(1.05), tk.chart_btc))
            .child(
                text(t("connections:bump.title"))
                    .role("heading")
                    .font(tk.tsm(610.))
                    .color(tk.fg),
            )
            .child(rune::el().grow(1.))
            .child(
                text(format!("{value} · {size} vB · {rate} sat/vB"))
                    .font(tk.txs(480.).mono())
                    .color(tk.muted_fg),
            ),
    );
    let mut actions = row().w_full().center_y().gap(tk.r(0.4)).flex_wrap();
    if replace {
        actions = actions.child(
            button(
                tk,
                "txd-rbf",
                Variant::Outline,
                Size::Sm,
                Some(&I::REFRESH_CW),
                &t("connections:bump.replace"),
                true,
            )
            .help(t("connections:bump.replaceHelp"))
            .on_press(move |a: &mut App| begin(a, serial, None)),
        );
    }
    if v["rbf"].is_object() {
        actions = actions.child(
            button(
                tk,
                "txd-cancel",
                Variant::Ghost,
                Size::Sm,
                None,
                &t("connections:advanced.cancel"),
                true,
            )
            .help(t("connections:advanced.cancelHelp"))
            .on_press(move |a: &mut App| {
                if let Some(s) = current(a, serial).filter(|s| s.data["rbf"].is_object()) {
                    let mut data = s.data.clone();
                    data["cancel"] = json!(true);
                    if !accelerate_transaction(a, &data, None)
                        && let Some(o) = &mut a.detail.open
                    {
                        o.bump.message = Some("connections:bump.busy");
                    }
                }
            }),
        );
    }
    if let Some(coin) = outputs.get(s.output) {
        let vout = u32::try_from(coin["vout"].as_u64()?).ok()?;
        actions = actions.child(
            button(
                tk,
                "txd-cpfp",
                Variant::Outline,
                Size::Sm,
                Some(&I::GIT_BRANCH),
                &t("connections:bump.child"),
                true,
            )
            .help(t("connections:bump.childHelp"))
            .on_press(move |a: &mut App| begin(a, serial, Some(vout))),
        );
        if outputs.len() > 1 {
            let at = s.output;
            let len = outputs.len();
            let label = tr(
                "connections:bump.output",
                &[
                    ("n", &vout.to_string()),
                    ("amount", &sats(coin["amount_sat"].as_u64()?)),
                ],
            );
            let mut select = row()
                .w_full()
                .center_y()
                .gap(tk.r(0.4))
                .flex_wrap()
                .child(text(label).font(tk.txs(500.)).color(tk.fg))
                .child(rune::el().grow(1.));
            for (step, icon, key) in [
                (-1, &I::CHEVRON_LEFT, "common:actions.back"),
                (1, &I::CHEVRON_RIGHT, "common:actions.next"),
            ] {
                if step > 0 {
                    select = select.child(
                        text(format!("{} / {len}", at + 1))
                            .font(tk.txs(400.))
                            .color(tk.muted_fg),
                    );
                }
                let mut nav = ui::button::icon_button(
                    tk,
                    format!("txd-cpfp-{step}"),
                    Variant::Ghost,
                    tk.r(1.75),
                    icon,
                    tk.r(1.),
                    t(key),
                );
                if let Some(next) = at.checked_add_signed(step).filter(|n| *n < len) {
                    nav = nav.on_press(move |a: &mut App| {
                        if current(a, serial).is_some_and(|s| {
                            s.output == at && s.data["outputs"][at]["vout"] == vout
                        }) && let Some(o) = &mut a.detail.open
                        {
                            o.bump.output = next;
                        }
                    });
                } else {
                    nav = nav.disabled(true).focusable(false).opacity(0.42);
                }
                select = select.child(nav);
            }
            panel = panel.child(select).child(
                ui::address::text(coin["address"].as_str()?)
                    .wrap()
                    .w_full()
                    .font(tk.txs(460.).mono())
                    .color(tk.muted_fg),
            );
        }
    }
    Some(panel.child(actions))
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
            json!({"id":"row","chain":"bitcoin","asset":"BTC","amountSat":21000,"externalId":"ab".repeat(32),"conf":0}),
        );
        a.detail.open = Some(Box::new(o));
        a
    }
    fn inject(a: &mut App) -> (String, Value) {
        let source = identity(a, a.detail.open.as_deref().unwrap()).unwrap();
        let data = json!({"wallet":"w","network":"signet","fee_bump":source,"parent_fee_sat":125,"parent_vbytes":144,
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
            "outgoing",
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
                "outgoing" => r["amountSat"] = json!(-14200),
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
            let eligible = matches!(case, "incoming" | "outgoing");
            assert_eq!(poll(&mut a), eligible, "{case}");
            assert!(!poll(&mut a));
            assert_eq!(a.pending.len(), usize::from(eligible));
            assert!(a.pending.values().all(|(_, kind, _)| kind == KIND));
        }
    }

    #[test]
    fn a_queue_change_refreshes_an_open_transaction_and_discards_the_old_reply() {
        let mut a = app();
        let (old_id, data) = inject(&mut a);
        let serial = a.detail.open.as_ref().unwrap().serial;
        crate::txdetail::proposal_changed(&mut a);
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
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
        assert!(current(&a, serial).is_some());
        assert!(a.read(KIND).is_none());
        crate::txdetail::proposal_changed(&mut a);
        assert!(current(&a, serial).is_none());
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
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
                "unexpected_psbt" => data["psbt"] = json!([1]),
                "confirmed" => o.record.as_mut().unwrap()["conf"] = json!(1),
                _ => {}
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            assert!(a.read(KIND).is_none());
            begin(&mut a, serial + 1, Some(0));
            begin(&mut a, serial, Some(2));
            assert_eq!(a.route.path(), "/transactions");
            begin(&mut a, serial, Some(0));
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
