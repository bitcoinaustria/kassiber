//! Raw Bitcoin observations are opt-in and scoped to the visible row.
//! Nothing is read on mount or kept in a parked panel.
use super::Open;
use crate::{
    app::{App, Reply, Ticket, ToastTone},
    i18n::t,
    icons as I,
    theme::Tk,
    transaction_hex::{self, Preview},
    ui, wallets,
};
use rune::{El, Tx, col, row, text};
use serde_json::json;

pub(super) const TAG: &str = "txd.hex";
const KIND: &str = "ui.wallets.inspection";

#[derive(PartialEq, Eq, Clone)]
struct Source {
    panel: u64,
    generation: u64,
    row: String,
    txid: String,
    network: String,
}

pub(super) struct State {
    source: Source,
    // Each expansion has its own identity, including native save callbacks.
    serial: u64,
    pending: Option<Ticket>,
    from_electrum: bool,
    preview: Option<Preview>,
    error: Option<&'static str>,
}

fn source(a: &App, o: &Open) -> Option<Source> {
    if o.tab != super::Tab::Details {
        return None;
    }
    export_source(a, o)
}

fn export_source(a: &App, o: &Open) -> Option<Source> {
    if !o.visible_in_book(a) || !crate::assistant::detail_in_view(a) || super::graph::focus_shown(a)
    {
        return None;
    }
    let record = o.record.as_ref()?;
    let (row, txid) = wallets::bitcoin_identity(record)?;
    let network = record["network"].as_str()?;
    bitcoin::Network::from_core_arg(network).ok()?;
    Some(Source {
        panel: o.serial,
        generation: a.book_generation,
        row: row.to_owned(),
        txid,
        network: network.to_owned(),
    })
}

pub(super) fn poll(a: &mut App) -> bool {
    let Some(o) = a.detail.open.as_deref() else {
        return false;
    };
    if o.hex
        .as_ref()
        .is_some_and(|s| source(a, o).as_ref() != Some(&s.source))
    {
        a.detail.open.as_mut().unwrap().hex = None;
        return true;
    }
    false
}

pub(super) fn available(a: &App, o: &Open) -> bool {
    export_source(a, o).is_some()
}

/// An explicit choice in Export opens the same preview as the Details disclosure.
pub(super) fn show(a: &mut App, tx: &mut Tx) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    let Some(target) = export_source(a, o) else {
        return;
    };
    let expanded = o.hex.as_ref().is_some_and(|s| s.source == target);
    a.detail.open.as_mut().unwrap().tab = super::Tab::Details;
    if !expanded {
        a.detail.open.as_mut().unwrap().hex = None;
        toggle(a, &target);
    }
    tx.scroll_center_in("txd-scroll", "txd-hex");
}

pub(super) fn lookup_enabled(a: &App) -> bool {
    a.graph.auto_source.is_some()
        && a.graph.auto_enabled
        && super::graph::auto::allowed_here()
        && !super::graph::sources::offline(a)
}

fn toggle(a: &mut App, target: &Source) {
    if a.detail.open.as_deref().and_then(|o| source(a, o)).as_ref() != Some(target) {
        return;
    }
    if a.detail.open.as_mut().unwrap().hex.take().is_some() {
        return;
    }
    let mut args = json!({"action":"transaction_hex","row":target.row,"txid":target.txid});
    if lookup_enabled(a) {
        args["lookup"] = json!("wallet_electrum");
    }
    let ticket = a.send_ticket(KIND, args, TAG);
    a.detail.open.as_mut().unwrap().hex = Some(State {
        source: target.clone(),
        serial: super::NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        pending: Some(ticket),
        from_electrum: false,
        preview: None,
        error: None,
    });
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    if poll(a) {
        return;
    }
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if !o
        .hex
        .as_ref()
        .and_then(|s| s.pending.as_ref())
        .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    let state = a.detail.open.as_mut().unwrap().hex.as_mut().unwrap();
    state.pending = None;
    let data = &r.data;
    let target = &state.source;
    if r.kind == KIND && r.error.is_none() && data["supported"] == false {
        state.error = Some(if data["reason"] == "electrum_failed" {
            "connections:txHex.electrumFailed"
        } else {
            "connections:txHex.unavailable"
        });
    } else if r.kind == KIND
        && r.error.is_none()
        && data["supported"] == true
        && data["row"] == target.row
        && data["network"] == target.network
        && data["txid"] == target.txid
        && let Some((hex, tx)) = transaction_hex::decode(data)
        && data["wtxid"] == tx.compute_wtxid().to_string()
        && let Some(preview) = Preview::new(hex, &tx, &data["network"])
    {
        state.from_electrum = data["source"] == "wallet_electrum";
        state.preview = Some(preview);
    } else {
        state.error = Some("connections:txHex.failed");
    }
}

fn current(a: &mut App, serial: u64) -> Option<&mut Preview> {
    let o = a.detail.open.as_deref()?;
    let s = o.hex.as_ref()?;
    if serial != s.serial || source(a, o).as_ref() != Some(&s.source) {
        return None;
    }
    a.detail.open.as_mut()?.hex.as_mut()?.preview.as_mut()
}

fn save(a: &mut App, tx: &mut Tx) {
    let Some(s) = a.detail.open.as_ref().and_then(|o| o.hex.as_ref()) else {
        return;
    };
    let serial = s.serial;
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some(format!("{}.hex", s.source.txid)),
            ..Default::default()
        },
        move |a: &mut App, result, _: &mut Tx| {
            let Some(p) = current(a, serial) else { return };
            let saved = match result {
                Ok(None) => return,
                Ok(Some(path)) => wallets::detail::write_new(&path, p.hex.as_bytes()).is_ok(),
                Err(_) => false,
            };
            a.detail.open.as_mut().unwrap().hex.as_mut().unwrap().error =
                (!saved).then_some("connections:draft.writeError");
            if saved {
                a.toast(
                    ToastTone::Success,
                    &t("connections:draft.saved"),
                    None,
                    None,
                );
            }
        },
    );
}

pub(super) fn view(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let target = source(a, o)?;
    let state = o.hex.as_ref().filter(|s| s.source == target);
    let title = t("connections:txHex.title");
    let toggle = row()
        .key("txd-hex")
        .w_full()
        .min_h(tk.r(1.9))
        .center_y()
        .gap(tk.r(0.45))
        .role("button")
        .label(title.clone())
        .expanded(state.is_some())
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_highlight(tk.accent)
        .hover(tk.accent)
        .radius(tk.r(0.35))
        .child(ui::ic(
            if state.is_some() {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(1.),
            tk.muted_fg,
        ))
        .child(text(title).font(tk.tsm(500.)).color(tk.muted_fg))
        .on_press(move |a: &mut App| toggle(a, &target));
    let toggle = if state.is_none() && lookup_enabled(a) {
        toggle.help(t("connections:txHex.lookupHelp"))
    } else {
        toggle
    };
    let Some(state) = state else {
        return Some(toggle);
    };
    let mut body = col().w_full().gap(tk.r(0.5)).child(toggle);
    if state.pending.is_some() {
        body = body.child(ui::loading(tk.r(1.), tk.muted_fg));
    }
    if let Some(key) = state.error {
        body = body.child(
            text(t(key))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    if let Some(p) = &state.preview {
        if state.from_electrum {
            body = body.child(
                text(t("connections:txHex.electrumSource"))
                    .key("txd-hex-electrum")
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        body = body.child(transaction_hex::view(
            tk,
            p,
            state.serial,
            current,
            save,
            None,
        ));
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{
            Privacy,
            tests::{answer, drop_answers, quiet_app},
        },
        txdetail::Tab,
    };
    use serde_json::Value;

    fn data() -> Value {
        let tx = bitcoin::Transaction {
            version: bitcoin::transaction::Version::ONE,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn {
                script_sig: bitcoin::ScriptBuf::from_bytes(vec![1, 42]),
                ..Default::default()
            }],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(1234),
                script_pubkey: bitcoin::ScriptBuf::new(),
            }],
        };
        json!({"row":"row","network":"signet","supported":true,"txid":tx.compute_txid().to_string(),
            "wtxid":tx.compute_wtxid().to_string(),"transaction_hex":bitcoin::consensus::encode::serialize_hex(&tx)})
    }

    fn app() -> App {
        let mut a = quiet_app();
        a.locked = false;
        a.prefs.privacy = Privacy::Normal;
        a.route = crate::app::Route("/transactions".into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeProfileId":"p","activeWorkspaceId":"space"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        let mut o = Open::new("row", Tab::Details, vec![]);
        o.scope = Some(a.expected_scope());
        o.generation = Some(a.book_generation);
        o.loading = false;
        o.record = Some(
            json!({"id":"row","asset":"BTC","chain":"bitcoin","network":"signet","externalId":data()["txid"],"amountSat":1234,"conf":7}),
        );
        a.detail.open = Some(Box::new(o));
        a.prefs.right_panel_open = true;
        crate::assistant::set_front(&mut a, crate::assistant::Front::Detail);
        a.sent.clear();
        a
    }

    fn respond(a: &mut App, data: Value) {
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        drop_answers(a);
        answer(a, &id, KIND, data);
        a.pump();
        assert!(!a.reads.contains_key(KIND));
    }

    #[test]
    fn a_lightning_payment_hash_is_not_a_raw_bitcoin_transaction() {
        let mut a = app();
        assert!(available(&a, a.detail.open.as_ref().unwrap()));
        a.detail.open.as_mut().unwrap().record.as_mut().unwrap()["paymentMethod"] =
            json!("Lightning");
        assert!(!available(&a, a.detail.open.as_ref().unwrap()));
        assert!(a.sent.is_empty());
    }

    #[test]
    fn details_are_collapsed_until_requested_and_decode_legacy_inputs() {
        let size = (390., 810.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "tx-hex",
            size,
            app,
            |a: &App, _: &mut rune::Cx<App>| {
                let o = a.detail.open.as_deref().unwrap();
                crate::txdetail::tabs::details(a, &a.tk(), o, o.record.as_ref().unwrap(), 390.)
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert!(rt.state.sent.is_empty() && rt.find("wd-hex-bytes").is_none());
        rt.click("txd-hex");
        assert_eq!(rt.state.sent.len(), 1);
        assert_eq!(rt.state.sent[0].0, KIND);
        assert_eq!(rt.state.sent[0].1["action"], "transaction_hex");
        rt.update(|a, _| respond(a, data()));
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert!(rt.find("wd-copy-hex").is_some() && rt.find("wd-save-hex").is_some());
        assert!(rt.find("wd-send").is_none());
        let (x, y) = rt.find("wd-hex-field-1").unwrap();
        rt.pointer_move(x, y);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        let tip = rt.help_tooltip().unwrap().0;
        assert!(
            tip.contains(&t("connections:txHex.inputs")) && tip.contains("Byte 4"),
            "{tip}"
        );
        rt.click("wd-hex-field-1");
        rt.frame(1. / 60.);
        let serial = rt
            .state
            .detail
            .open
            .as_ref()
            .unwrap()
            .hex
            .as_ref()
            .unwrap()
            .serial;
        assert_eq!(current(&mut rt.state, serial).unwrap().selected, Some(1));
        rt.click("txd-hex");
        assert!(current(&mut rt.state, serial).is_none());
        assert_eq!(rt.state.sent.len(), 1);
    }

    #[test]
    fn only_expansion_with_lookup_enabled_can_request_missing_bytes() {
        for (on, offline) in [(false, false), (true, true), (true, false)] {
            let mut a = app();
            a.graph.auto_source = Some(None);
            a.graph.auto_enabled = on;
            a.reads.insert(
                "ui.network.offline".into(),
                Reply {
                    kind: "ui.network.offline".into(),
                    data: json!({"offline":offline}),
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            );
            let target = source(&a, a.detail.open.as_ref().unwrap()).unwrap();
            assert!(!poll(&mut a) && a.sent.is_empty());
            toggle(&mut a, &target);
            assert_eq!(a.sent.len(), 1);
            let requested = on && !offline && super::super::graph::auto::allowed_here();
            assert_eq!(a.sent[0].1["lookup"] == "wallet_electrum", requested);
            let mut reply = data();
            if requested {
                reply["source"] = json!("wallet_electrum");
            }
            respond(&mut a, reply);
            let state = a.detail.open.as_ref().unwrap().hex.as_ref().unwrap();
            assert_eq!(state.from_electrum, requested);
            assert!(state.preview.is_some());
            toggle(&mut a, &target);
            assert!(a.detail.open.as_ref().unwrap().hex.is_none());
            assert_eq!(a.sent.len(), 1);
        }
    }

    #[test]
    fn hidden_stale_and_mismatched_results_never_expose_hex() {
        for case in [
            "hidden",
            "close",
            "other",
            "scope",
            "generation",
            "tab",
            "network",
            "row",
            "txid",
            "wtxid",
            "transaction_hex",
            "unavailable",
        ] {
            let mut a = app();
            let target = source(&a, a.detail.open.as_ref().unwrap()).unwrap();
            toggle(&mut a, &target);
            let mut result = data();
            let o = a.detail.open.as_mut().unwrap();
            match case {
                "hidden" => a.prefs.privacy = Privacy::HideAmounts,
                "close" => toggle(&mut a, &target),
                "other" => o.record.as_mut().unwrap()["id"] = json!("another"),
                "scope" => o.scope = None,
                "generation" => a.book_generation += 1,
                "tab" => o.tab = Tab::Classify,
                "unavailable" => result = json!({"supported":false}),
                field => result[field] = json!("changed"),
            }
            respond(&mut a, result);
            let state = a.detail.open.as_ref().unwrap().hex.as_ref();
            assert!(state.is_none_or(|s| s.preview.is_none()), "{case}");
            if case == "unavailable" {
                assert_eq!(state.unwrap().error, Some("connections:txHex.unavailable"));
            }
        }
    }
}
