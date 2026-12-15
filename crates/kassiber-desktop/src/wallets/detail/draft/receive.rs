//! Offline receive and full-address comparison. Only a separate, explicit
//! device choice can request account material or start a USB job.
use super::*;
use crate::{i18n::tr, ui::ic, wallets::detail::signers};

#[derive(Default)]
pub(super) struct State {
    pub(super) index: Option<u64>,
    pub(super) location: Option<Value>,
    pub(super) checking: bool,
    pub(super) displayed: bool,
    pub(super) comparison: TextEdit,
}

pub(super) use crate::wallets::address_text::{Comparison, compare};
pub(super) fn valid(r: &Value) -> bool {
    use bitcoin::Network;
    let network = match r["network"].as_str() {
        Some("main") => Network::Bitcoin,
        Some("test") => Network::Testnet,
        Some("signet") => Network::Signet,
        Some("testnet4") => Network::Testnet4,
        Some("regtest") => Network::Regtest,
        _ => return false,
    };
    let Some(address) = r["address"].as_str() else {
        return false;
    };
    let Ok(a) = address
        .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
        .and_then(|a| a.require_network(network))
    else {
        return false;
    };
    a.to_string() == address
        && r["index"].as_u64().is_some_and(|n| n < 1 << 31)
        && matches!((r["total"].as_u64(),r["required"].as_u64()),(Some(n),Some(k)) if (1..=15).contains(&n) && (1..=n).contains(&k)
        && if n==1 && r["taproot"]==true{a.script_pubkey().is_p2tr() && r["device_display"]!=true}else if n == 1 { a.script_pubkey().is_p2wpkh() } else { a.script_pubkey().is_p2wsh() })
}

pub(super) fn device_button(a: &App, tk: &Tk, model: usb::Device, signing: bool) -> El {
    row()
        .key(format!("wd-display-{model:?}-{signing}"))
        .center()
        .grow(1.)
        .gap(tk.r(0.6))
        .py(tk.r(0.7))
        .px(tk.r(0.6))
        .radius(tk.r(0.55))
        .border(1., tk.border)
        .fill(tk.card)
        .hover(tk.accent)
        .role("button")
        .label(model.label())
        .focusable(true)
        .child(usb::logo(a, tk, model.source()))
        .child(text(model.label()).font(tk.tsm(500.)).color(tk.fg))
        .on_press(move |a: &mut App| display(a, model, signing))
}

fn display(a: &mut App, model: usb::Device, signing: bool) {
    if !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let Some(r) = &f.review else { return };
    if !f.receiving
        || f.receive.checking == signing
        || f.message.is_some() != signing
        || f.pending.is_some()
        || f.usb.is_some()
        || r["device_display"] != true
        || !model.can_display()
        || r["wallet"] != d.wallet
        || !valid(r)
    {
        return;
    }
    let mut args = json!({"wallet":d.wallet,"display_address":r["address"],"index":r["index"],"network":r["network"]});
    if let Some(location) = &f.receive.location {
        args["inspect"] = location.clone();
    } else if let Some(i) = f.receive.index {
        args["receive_index"] = json!(i);
    }
    if signing {
        let Some(m) = &f.message else { return };
        let Some(msg) = &m.reviewed else { return };
        if r["total"] != 1
            || r["inspected"] != true
            || f.receive.location.is_none()
            || !matches!(model, usb::Device::BitBox | usb::Device::Trezor)
            || m.verified.is_some()
        {
            return;
        }
        args["message"] = json!(msg);
    }
    let ticket = a.send_ticket(pro::POLICY, args, TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.device = Some(model);
        f.pending = Some(ticket);
        f.receive.displayed = false;
        f.error = None;
    }
}

pub(super) fn reply(f: &mut Form, r: &Reply, wallet: &str) {
    if f.message.is_some() && f.device.is_none() {
        message::verified(f, r, wallet);
        return;
    }
    let v = &r.data;
    let ok = r.error.is_none()
        && v["wallet"] == wallet
        && valid(v)
        && match &f.receive.location {
            Some(requested) => {
                v["inspected"] == true
                    && ["branch", "index", "address", "network"]
                        .iter()
                        .all(|k| v[*k] == requested[*k])
            }
            None => {
                v["inspected"] != true
                    && v["branch"] == 0
                    && f.receive.index.is_none_or(|i| v["index"] == i)
            }
        };
    if let Some(model) = f.device.take() {
        if ok
            && (f.receive.checking || f.message.is_some())
            && f.review.as_ref().is_some_and(|old| {
                [
                    "wallet",
                    "network",
                    "address",
                    "index",
                    "required",
                    "total",
                    "path",
                    "device_display",
                ]
                .iter()
                .all(|k| old[*k] == v[*k])
            })
            && let Some(check) = usb::Receive::from_review(v, model)
            && let Some(network) = v["network"].as_str()
        {
            let action = if let Some(m) = &f.message {
                let Some(msg) = &m.reviewed else { return };
                usb::Action::Message(check, msg.clone())
            } else {
                usb::Action::Display(check)
            };
            f.usb = Some(usb::Job::start(model, network, action));
        } else {
            f.review = None;
            f.receive = State::default();
            f.message = None;
            f.error = Some(t("connections:draft.receiveError"));
        }
    } else if ok && v.get("accounts").is_none() && v.get("policy").is_none() {
        f.review = Some(v.clone());
    } else {
        f.error = Some(t("connections:draft.receiveError"));
    }
}

fn next(a: &mut App) {
    if !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let Some(r) = &f.review else { return };
    let Some(i) = r["next_index"].as_u64() else {
        return;
    };
    if !f.receiving
        || f.receive.location.is_some()
        || f.receive.checking
        || f.pending.is_some()
        || f.usb.is_some()
        || r["wallet"] != d.wallet
        || !valid(r)
        || i <= r["index"].as_u64().unwrap_or(i)
        || i >= 1 << 31
    {
        return;
    }
    let ticket = a.send_ticket(
        pro::POLICY,
        json!({"wallet":d.wallet,"receive_index":i}),
        TAG,
    );
    if let Some(f) = &mut a.wallets.detail.draft {
        f.receive = State {
            index: Some(i),
            ..Default::default()
        };
        f.pending = Some(ticket);
        f.review = None;
        f.error = None;
    }
}

fn copy_target(tk: &Tk, key: &str, el: El) -> El {
    el.key(key.to_owned())
        .role("button")
        .label(t("connections:draft.copy"))
        .focusable(true)
        .focus_highlight(tk.accent)
        .on_press(copy)
}

fn copy(a: &mut App, tx: &mut Tx) {
    if signers::visible(a)
        && let Some(f) = a.wallets.detail.draft.as_ref()
        && f.receiving
        && !f.receive.checking
        && f.error.is_none()
        && let Some(r) = &f.review
        && r["wallet"] == a.wallets.detail.wallet
        && valid(r)
        && let Some(address) = r["address"].as_str()
    {
        crate::osleaks::clipboard::copy(a, tx, address);
        a.toast(
            ToastTone::Success,
            &t("connections:draft.addressCopied"),
            None,
            None,
        );
    }
}

pub(super) fn address_block(tk: &Tk, review: &Value, address: &str, check: Comparison) -> El {
    let (label, path) = if let Some(path) = review["path"].as_str() {
        (t("connections:draft.derivation"), path.to_owned())
    } else {
        (
            t("connections:draft.branch"),
            format!("{} / {}", review["branch"], review["index"]),
        )
    };
    ui::card(tk)
        .padding(tk.r(0.95))
        .gap(tk.r(0.65))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.4))
                .child(
                    text(t(if review["branch"] == 1 {
                        "connections:explorer.changeAddress"
                    } else {
                        "connections:draft.addressLabel"
                    }))
                    .font(tk.tsm(500.))
                    .color(tk.muted_fg),
                )
                .child(rune::el().grow(1.))
                .child(
                    text(format!("#{}", review["index"]))
                        .font(tk.txs(500.).mono())
                        .color(tk.muted_fg),
                ),
        )
        .child(crate::wallets::address_text::groups(tk, address, check))
        .child(rune::el().w_full().h(1.).fill(tk.border))
        .child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.4))
                .child(text(label).font(tk.txs(400.)).color(tk.muted_fg))
                .child(rune::el().grow(1.))
                .child(
                    text(path)
                        .font(tk.txs(500.).mono())
                        .color(tk.fg)
                        .wrap_anywhere()
                        .shrink(),
                ),
        )
}

fn check_panel(a: &App, tk: &Tk, f: &Form, review: &Value, address: &str) -> El {
    let mut view = col().w_full().gap(tk.r(0.7));
    if let Some(job) = &f.usb {
        return view.child(job.status(tk));
    }
    if f.pending.is_some() {
        return view.child(ui::helper(tk, &t("connections:draft.loadingAddress")));
    }
    if review["device_display"] == true {
        let multi = review["total"] != 1;
        view = view.child(ui::label(tk, &t("connections:draft.showDevice")));
        let mut devices = row().w_full().gap(tk.r(0.5)).flex_wrap();
        for model in [
            usb::Device::Ledger,
            usb::Device::BitBox,
            usb::Device::Trezor,
        ] {
            if !model.can_display() {
                continue;
            }
            devices = devices.child(device_button(a, tk, model, false));
        }
        view = view.child(devices);
        if multi {
            view = view.child(ui::helper(tk, &t("connections:draft.usbPrivacy")));
        }
        if f.receive.displayed {
            view = view.child(ui::helper(tk, &t("connections:draft.displayed")));
        }
    }
    if let Some(message) = &f.error {
        view = view.child(crate::ui::error_line(tk, message));
    }
    let label = t("connections:draft.compareInput");
    view = view.child(ui::label(tk, &label)).child(ui::address_input(
        tk,
        "wd-check-address",
        &f.receive.comparison,
        &label,
        |a| {
            &mut a
                .wallets
                .detail
                .draft
                .get_or_insert_with(Default::default)
                .receive
                .comparison
        },
    ));
    match compare(&f.receive.comparison.text, address) {
        Comparison::Equal => {
            view = view.child(
                row()
                    .center_y()
                    .gap(tk.r(0.4))
                    .child(ic(&I::CHECK, tk.r(1.), tk.good.text))
                    .child(
                        text(t("connections:draft.compareMatch"))
                            .font(tk.tsm(500.))
                            .color(tk.good.text)
                            .wrap()
                            .shrink(),
                    ),
            );
        }
        Comparison::Different => {
            return view.child(crate::ui::error_line(
                tk,
                t("connections:draft.compareMismatch"),
            ));
        }
        Comparison::Partial(count) => {
            return view.child(ui::helper(tk, &format!("{count} / {}", address.len())));
        }
        Comparison::Empty => {}
    }
    view.child(ui::dialog_footer(
        tk,
        vec![
            button(
                tk,
                "wd-show-qr",
                Variant::Outline,
                Size::Sm,
                Some(&I::SCAN_LINE),
                &t("connections:draft.showQR"),
                true,
            )
            .on_press(back),
        ],
    ))
}

fn can_pay(a: &App, r: &Value) -> bool {
    let d = &a.wallets.detail;
    !super::super::sync_running(a)
        && d.queue.pending.is_none()
        && d.utxos.ready().is_some_and(available)
        && spendable(r).any(|(op, _)| !d.queue.blocked(op))
}

fn select_action(a: &mut App, pay: bool) {
    if !signers::visible(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let Some(r) = &f.review else { return };
    if !f.receiving
        || f.receive.checking
        || f.receive.location.is_none()
        || f.message.is_some()
        || f.pending.is_some()
        || f.usb.is_some()
        || r["inspected"] != true
        || r["wallet"] != d.wallet
        || !valid(r)
    {
        return;
    }
    if pay && can_pay(a, r) {
        let source = Some(r.clone());
        let d = &mut a.wallets.detail;
        d.dialogs += 1;
        d.draft = Some(Form {
            serial: d.dialogs,
            source,
            choosing: true,
            ..Default::default()
        });
    } else if !pay
        && r["taproot"] != true
        && r["total"] == 1
        && let Some(f) = &mut a.wallets.detail.draft
    {
        f.message = Some(message::State::default());
        f.error = None;
    }
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, f: &Form) {
    if let Some(m) = &f.message {
        message::mount(a, tk, layer, f, m);
        return;
    }
    let title = t(if f.receive.checking {
        "connections:draft.checkAddress"
    } else if f.receive.location.is_some() {
        "connections:explorer.details"
    } else {
        "connections:draft.receive"
    });
    let mut content = col().w_full().gap(tk.r(0.95));
    let mut head = row()
        .w_full()
        .center_y()
        .pr(tk.r(1.65))
        .gap(tk.r(0.6))
        .flex_wrap()
        .child(
            text(title.clone())
                .font(tk.tlg(600.))
                .color(tk.fg)
                .role("heading"),
        )
        .child(rune::el().grow(1.));
    if let Some(r) = &f.review {
        let address = r["address"].as_str().unwrap_or_default();
        let kind = if r["taproot"] == true {
            "P2TR".to_owned()
        } else if r["total"] == 1 {
            "P2WPKH".to_owned()
        } else {
            format!(
                "P2WSH · {}",
                tr(
                    "connections:draft.quorum",
                    &[
                        ("k", &r["required"].to_string()),
                        ("n", &r["total"].to_string())
                    ]
                )
            )
        };
        head = head
            .child(text(kind).font(tk.txs(500.)).color(tk.muted_fg))
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.32))
                    .px(tk.r(0.55))
                    .py(tk.r(0.25))
                    .radius(tk.r(0.8))
                    .fill(tk.muted)
                    .child(ic(&I::BITCOIN, tk.r(0.95), tk.chart_btc))
                    .child(
                        text(r["network"].as_str().unwrap_or_default().to_owned())
                            .font(tk.txs(500.))
                            .color(tk.fg),
                    ),
            );
        content = content.child(head);
        if !f.receive.checking
            && let Some(qr) = exchange::Frames::address(tk, address)
        {
            content = content.child(row().w_full().center().child(copy_target(
                tk,
                "wd-copy-qr",
                col().child(qr),
            )));
        }
        let block = address_block(tk, r, address, compare(&f.receive.comparison.text, address));
        content = content.child(if f.receive.checking {
            block
        } else {
            copy_target(tk, "wd-copy-address", block)
        });
        if f.receive.checking {
            content = content
                .child(ui::helper(tk, &t("connections:draft.compareHint")))
                .child(check_panel(a, tk, f, r, address));
        } else {
            if f.receive.location.is_some() {
                let mut actions = row().w_full().gap(tk.r(0.5)).flex_wrap();
                if can_pay(a, r) {
                    actions = actions.child(
                        button(
                            tk,
                            "wd-address-coins",
                            Variant::Outline,
                            Size::Sm,
                            Some(&I::ARROW_UP_RIGHT),
                            &t("connections:explorer.coins"),
                            true,
                        )
                        .grow(1.)
                        .on_press(|a: &mut App| select_action(a, true)),
                    );
                }
                if r["total"] == 1 && r["taproot"] != true {
                    actions = actions.child(
                        button(
                            tk,
                            "wd-message",
                            Variant::Outline,
                            Size::Sm,
                            Some(&I::KEY_ROUND),
                            &t("connections:explorer.message"),
                            true,
                        )
                        .grow(1.)
                        .on_press(|a: &mut App| select_action(a, false)),
                    );
                }
                content = content.child(actions);
                if r["total"] != 1 {
                    content = content.child(ui::helper(tk, &t("connections:explorer.multisig")));
                }
            }
            if f.receive.location.is_none() && r["next_index"].is_u64() {
                content = content.child(
                    button(
                        tk,
                        "wd-next-address",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::ARROW_RIGHT),
                        &t("connections:draft.nextAddress"),
                        true,
                    )
                    .on_press(next),
                );
            }
            content = content
                .child(ui::helper(
                    tk,
                    &t(if r["branch"] == 1 {
                        "connections:explorer.changeWarning"
                    } else if f.receive.location.is_some() {
                        "connections:explorer.depositWarning"
                    } else {
                        "connections:draft.receiveHelp"
                    }),
                ))
                .child(
                    ui::dialog_footer(
                        tk,
                        vec![
                            button(
                                tk,
                                "wd-verify-address",
                                Variant::Outline,
                                Size::Sm,
                                Some(&I::SHIELD_CHECK),
                                &t("connections:draft.checkAddress"),
                                true,
                            )
                            .on_press(|a: &mut App| {
                                if let Some(f) = &mut a.wallets.detail.draft
                                    && f.receiving
                                {
                                    f.receive.checking = true;
                                }
                            }),
                            button(
                                tk,
                                "wd-copy-receive",
                                Variant::Default,
                                Size::Sm,
                                Some(&I::COPY),
                                &t("connections:draft.copy"),
                                true,
                            )
                            .on_press(copy),
                        ],
                    )
                    .flex_wrap(),
                );
        }
    } else {
        content = content.child(head).child(if let Some(e) = &f.error {
            crate::ui::error_line(tk, e)
        } else {
            ui::helper(tk, &t("connections:draft.loadingAddress"))
        });
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-receive-dialog",
        tk.r(34.),
        &title,
        content,
        close,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    fn review() -> Value {
        let address = bitcoin::Address::p2wsh(
            &bitcoin::ScriptBuf::from_bytes(vec![0x6a]),
            bitcoin::Network::Signet,
        );
        json!({"wallet":"w","address":address.to_string(),"network":"signet","index":12,
           "total":3,"required":2,"device_display":true})
    }

    #[test]
    fn stepped_address_rejects_an_old_reply() {
        let mut f = Form {
            receiving: true,
            ..Default::default()
        };
        f.receive.index = Some(13);
        let mut data = review();
        data["branch"] = json!(0);
        let r = Reply {
            kind: pro::POLICY.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        reply(&mut f, &r, "w");
        assert!(f.review.is_none() && f.error.is_some());
    }

    #[test]
    fn address_picker_is_scoped_and_never_preselects() {
        let mut a = quiet_app();
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.route = crate::app::Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        a.wallets.detail.utxos = crate::wallets::detail::Read::Ready(json!({
            "wallet":{"kind":"descriptor","backend":{"kind":"electrum"},"chain":"bitcoin","network":"signet"},
            "freshness":{"status":"current"},"utxos":[{"asset":"BTC","amount_sat":10000,"confirmation_status":"confirmed","outpoint":"other:0"}]}));
        scene_address(&mut a, 0);
        assert!(valid(
            a.wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .review
                .as_ref()
                .unwrap()
        ));
        select_action(&mut a, true);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(f.choosing && f.selected.is_empty() && f.review.is_none());
        let coins = spendable(f.source.as_ref().unwrap()).collect::<Vec<_>>();
        assert_eq!(coins.len(), 1);
        assert_ne!(coins[0].0, "other:0");
        assert_eq!(coins[0].1, 200000);
    }

    #[test]
    fn compare_all_groups_including_checksum() {
        let r = review();
        assert!(valid(&r));
        let addr = r["address"].as_str().unwrap();
        assert_eq!(compare(&addr.to_uppercase(), addr), Comparison::Equal);
        assert_eq!(
            compare(&format!("{} {}", &addr[..4], &addr[4..]), addr),
            Comparison::Equal
        );
        assert_eq!(compare(&addr[..32], addr), Comparison::Partial(32));
        assert_eq!(
            compare(&format!("TB{}", &addr[2..]), addr),
            Comparison::Different
        );
        assert_eq!(
            compare(&format!("bitcoin:{addr}"), addr),
            Comparison::Different
        );
        assert_eq!(
            compare(&format!("{}x", &addr[..addr.len() - 1]), addr),
            Comparison::Different
        );
    }

    #[test]
    fn stale_receive_does_not_open_a_device_or_keep_a_copy_target() {
        for (k, v) in [
            ("network", json!("main")),
            ("network", json!("test")),
            ("wallet", json!("other")),
            ("index", json!(13)),
            ("total", json!(1)),
        ] {
            let mut f = Form {
                receiving: true,
                review: Some(review()),
                device: Some(usb::Device::Ledger),
                ..Default::default()
            };
            f.receive.checking = true;
            let mut data = review();
            data[k] = v;
            let r = Reply {
                kind: pro::POLICY.into(),
                data,
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            };
            reply(&mut f, &r, "w");
            assert!(
                f.usb.is_none()
                    && f.device.is_none()
                    && f.review.is_none()
                    && f.error.is_some()
                    && !f.receive.checking
            );
        }
    }

    #[test]
    fn mismatched_input_cannot_return_to_the_qr_by_pressing_escape() {
        let mut a = quiet_app();
        scene_receive(&mut a, true, false);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        f.receive.comparison = TextEdit::new("other");
        assert!(has_panel(f));
        back(&mut a);
        assert!(a.wallets.detail.draft.is_none());
    }
}
