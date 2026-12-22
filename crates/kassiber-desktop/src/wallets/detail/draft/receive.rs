//! Offline receive and full-address comparison. Only a separate, explicit
//! device choice can request account material or start a USB job.
use super::*;
use crate::{i18n::tr, ui::ic, wallets::detail::signers};

#[derive(Default)]
pub(super) struct State {
    pub(super) index: Option<u64>,
    pub(super) location: Option<Value>,
    pub(super) checking: bool,
    pub(super) label: TextEdit,
    pub(super) copied: bool,
    pub(super) zoomed: bool,
    pub(super) displayed: bool,
    pub(super) recorded: bool,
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
        && matches!((r["total"].as_u64(),r["required"].as_u64()),(Some(n),Some(k)) if (1..=16).contains(&n) && (1..=n).contains(&k)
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
    if !f.receiving && !signing {
        return own::display(a, model);
    }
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
    } else if let Some(i) = r["index"].as_u64() {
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
        f.receive.label = TextEdit::new(v["label"].as_str().unwrap_or_default());
        f.review = Some(v.clone());
    } else {
        f.error = Some(t(
            if r.error_detail["code"].as_str() == Some("receive_gap") {
                "connections:explorer.gap"
            } else {
                "connections:draft.receiveError"
            },
        ));
    }
}

fn save_label(a: &mut App) {
    if !payment_scope(a) {
        return;
    }
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    let Some(r) = &f.review else { return };
    if !f.receiving
        || f.receive.checking
        || f.pending.is_some()
        || f.usb.is_some()
        || !valid(r)
        || f.message.is_some()
    {
        return;
    }
    let label = f.receive.label.text.trim();
    if label.chars().count() > 120 || label == r["label"].as_str().unwrap_or_default() {
        return;
    }
    let subject = format!("{}/{}", r["branch"], r["index"]);
    organize::update(
        a,
        "address",
        json!([subject]),
        json!({"branch":r["branch"],"index":r["index"],"network":r["network"],"address":r["address"],"label":label}),
    );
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
        || d.queue.busy()
        || f.receive.label.text.trim() != r["label"].as_str().unwrap_or_default()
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
        .cursor(rune::Cursor::Pointer)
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
        if let Some(f) = &mut a.wallets.detail.draft {
            f.receive.copied = true;
        }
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

fn comparison_method(f: &Form) -> Option<bool> {
    let r = f.review.as_ref()?;
    if !f.receiving
        || !f.receive.checking
        || f.receive.recorded
        || f.error.is_some()
        || f.usb.is_some()
        || f.pending.is_some()
        || f.message.is_some()
        || !valid(r)
        || !r["account_id"].is_string()
    {
        return None;
    }
    match compare(&f.receive.comparison.text, r["address"].as_str()?) {
        Comparison::Equal => Some(false),
        Comparison::Empty if f.receive.displayed => Some(true),
        _ => None,
    }
}

fn remember(a: &mut App, device: bool) {
    if !a.prefs.experimental_pro || !signers::visible(a) {
        return;
    }
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    if comparison_method(f) != Some(device) {
        return;
    }
    let Some(review) = f.review.clone() else {
        return;
    };
    let serial = f.serial;
    super::super::local::address(a, &review, device, serial);
}

fn check_panel(a: &App, tk: &Tk, f: &Form, review: &Value, address: &str) -> El {
    let mut view = col().w_full().gap(tk.r(0.7));
    if let Some(job) = &f.usb {
        return view.child(job.status(a, tk));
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
    if let Some(device) = comparison_method(f) {
        view = view
            .child(ui::helper(tk, &super::super::local::storage(a)))
            .child(
                button(
                    tk,
                    "remember-address",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::SHIELD_CHECK),
                    &t(if device {
                        "connections:localChecks.saveDevice"
                    } else {
                        "connections:localChecks.saveManual"
                    }),
                    true,
                )
                .on_press(move |a: &mut App| remember(a, device)),
            );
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

// A bulk action must cover the entire list shown. Never release a held
// coin, a collection lock or a mixture of existing individual locks.
fn address_lock(q: &queue::State, r: &Value) -> Option<(bool, Vec<String>)> {
    if q.busy() || !q.workspace["revision"].is_i64() || r["more_coins"] == true {
        return None;
    }
    let mut points = Vec::new();
    let mut locked = None;
    for (op, _) in spendable(r) {
        let coin = &q.workspace["coin"][op];
        let current = coin["locked"] == true;
        if q.held.get(op).is_some()
            || q.workspace["collection"][coin["tag"].as_str().unwrap_or("")]["locked"] == true
            || locked.is_some_and(|was| was != current)
            || points.len() >= MAX_INPUTS
        {
            return None;
        }
        locked = Some(current);
        points.push(op.to_owned());
    }
    Some((!locked?, points))
}

fn change_lock(a: &mut App, lock: bool, points: &[String]) {
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    let Some(r) = &f.review else { return };
    if !payment_scope(a)
        || super::super::sync_running(a)
        || !f.receiving
        || f.receive.location.is_none()
        || f.pending.is_some()
        || f.message.is_some()
        || f.usb.is_some()
        || f.receive.checking
        || r["wallet"] != d.wallet
        || r["inspected"] != true
        || !valid(r)
        || !address_lock(&d.queue, r).is_some_and(|(to, now)| to == lock && now == points)
    {
        return;
    }
    organize::update(a, "coin", json!(points), json!({"locked":lock}));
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
        && r["total"] == 1
        && let Some(f) = &mut a.wallets.detail.draft
    {
        f.message = Some(message::State::default());
        f.error = None;
    }
}

pub(super) fn toggle_zoom(a: &mut App) {
    if let Some(f) = &mut a.wallets.detail.draft
        && f.receiving
        && !f.receive.checking
        && f.review.is_some()
        && f.message.is_none()
    {
        f.receive.zoomed = !f.receive.zoomed;
    }
}

// Inspecting an existing address (including change and message proofs)
// remains a dialog over the address table. Only Receive owns the workspace.
pub(in crate::wallets) fn receive_active(a: &App) -> bool {
    a.wallets
        .detail
        .draft
        .as_ref()
        .is_some_and(|f| f.receiving && f.receive.location.is_none() && f.message.is_none())
        && payment_scope(a)
        && super::super::current(a).is_some()
}

pub(in crate::wallets) fn receive_page(a: &App, cx: &rune::Cx<App>, tk: &Tk) -> Option<El> {
    use crate::wallets::workspace::{Layout, Page};
    if !receive_active(a) {
        return None;
    }
    let wallet = super::super::current(a)?;
    let f = a.wallets.detail.draft.as_ref()?;
    let network = f
        .review
        .as_ref()
        .and_then(|r| r["network"].as_str())
        .or(wallet.network.as_deref())
        .unwrap_or_default();
    let layout = Layout::transaction(a, cx, tk);
    let (content, actions) = address_content(a, tk, f, layout.width);
    Some(
        Page {
            key: "wd-receive",
            script: f.review.as_ref().map(address_kind),
            title: title(f),
            nav: super::super::task_views(a, tk, &wallet),
            wallet: super::super::task_wallet(a, tk, &wallet),
            network,
            steps: &[],
            step: 0,
            content,
            actions,
            close,
        }
        .render_with_preview(tk, layout, None),
    )
}

fn title(f: &Form) -> String {
    t(if f.receive.checking {
        "connections:draft.checkAddress"
    } else if f.receive.location.is_some() {
        "connections:explorer.details"
    } else {
        "connections:draft.receive"
    })
}

fn address_kind(r: &Value) -> String {
    if r["taproot"] == true {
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
    }
}

fn address_content(a: &App, tk: &Tk, f: &Form, width: f32) -> (El, Vec<El>) {
    let inspecting = f.receive.location.is_some();
    let mut footer = Vec::new();
    let mut content = col().w_full().gap(tk.r(0.95));
    let mut head = row().w_full().center_y().gap(tk.r(0.6)).flex_wrap();
    if inspecting {
        head = head
            .pr(tk.r(1.65))
            .child(
                text(title(f))
                    .font(tk.tlg(600.))
                    .color(tk.fg)
                    .role("heading"),
            )
            .child(rune::el().grow(1.));
    }
    if let Some(r) = &f.review {
        let address = r["address"].as_str().unwrap_or_default();
        let kind = address_kind(r);
        if inspecting {
            head = head
                .child(text(kind.clone()).font(tk.txs(500.)).color(tk.muted_fg))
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
        }
        content = content.children(super::super::local::address_status(a, tk, r));
        let block = address_block(tk, r, address, compare(&f.receive.comparison.text, address));
        if f.receive.checking {
            content = content.child(block);
            content = content
                .child(ui::helper(tk, &t("connections:draft.compareHint")))
                .child(check_panel(a, tk, f, r, address));
        } else {
            if let Some(error) = &f.error {
                content = content.child(crate::ui::error_line(tk, error));
            }
            let zoomed = f.receive.zoomed;
            let wide = width >= tk.r(52.);
            let mut detail = col().gap(tk.r(0.65));
            detail = if wide {
                detail.w(0.).grow(1.)
            } else {
                detail.w_full()
            };
            if inspecting && let Some(wallet) = super::super::current(a) {
                detail = detail.child(
                    text(wallet.label.clone())
                        .font(tk.tlg(600.))
                        .color(tk.fg)
                        .w_full()
                        .wrap_anywhere(),
                );
            }

            detail = detail.child(copy_target(tk, "wd-copy-address", block));
            let dirty = f.receive.label.text.trim() != r["label"].as_str().unwrap_or_default();
            if a.wallets.detail.queue.workspace["revision"].is_i64() {
                let name = t(if inspecting {
                    "connections:explorer.addressLabel"
                } else {
                    "connections:draft.receiveNote"
                });
                if !inspecting {
                    detail = detail.child(ui::label(tk, &name));
                }
                let input = rune::text_input(&f.receive.label, tk.tsm(400.))
                    .key("wd-address-label")
                    .single_line()
                    .grow(1.)
                    .min_w(0.)
                    .px(tk.r(0.7))
                    .color(tk.fg)
                    .label(name.clone())
                    .placeholder(if inspecting { name } else { String::new() }, tk.muted_fg)
                    .on_edit_opt(|a: &mut App| {
                        Some(&mut a.wallets.detail.draft.as_mut()?.receive.label)
                    })
                    .on_submit(|a: &mut App, _| save_label(a));
                let mut line = row().w_full().gap(tk.r(0.4)).center_y().child(
                    ui::field_frame(tk, "wd-label-frame")
                        .grow(1.)
                        .min_w(0.)
                        .h(tk.r(2.25))
                        .center_y()
                        .child(input),
                );
                if dirty {
                    let enabled = !a.wallets.detail.queue.busy()
                        && f.receive.label.text.trim().chars().count() <= 120;
                    let save = button(
                        tk,
                        "wd-label-save",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.save"),
                        enabled,
                    );
                    line = line.child(if enabled {
                        save.on_press(save_label)
                    } else {
                        save
                    });
                }
                detail = detail.child(line);
                if f.receive.label.text.trim().chars().count() > 120 {
                    detail = detail.child(crate::ui::error_line(
                        tk,
                        t("connections:draft.receiveNoteLimit"),
                    ));
                } else if !inspecting && r["label"].as_str().is_none_or(str::is_empty) {
                    detail = detail.child(ui::helper(tk, &t("connections:draft.receiveNoteHelp")));
                } else if r["branch"] == 0 && (dirty || r["label"].is_string()) {
                    detail = detail.child(ui::helper(tk, &t("connections:explorer.assigned")));
                }
            }
            let last = if r["pending"] == true {
                t("connections:explorer.pendingUse")
            } else if let Some(date) = r["last_used"].as_str() {
                tr(
                    "connections:explorer.lastUse",
                    &[("date", &crate::format::tx_date(date, true))],
                )
            } else {
                t("connections:explorer.unseen")
            };
            detail = detail.child(ui::helper(tk, &last));
            if f.receive.location.is_none()
                && r["next_index"].is_u64()
                && !dirty
                && !a.wallets.detail.queue.busy()
            {
                detail = detail.child(
                    row().child(
                        button(
                            tk,
                            "wd-next-address",
                            Variant::Ghost,
                            Size::Sm,
                            Some(&I::ARROW_RIGHT),
                            &t("connections:draft.nextAddress"),
                            true,
                        )
                        .on_press(next),
                    ),
                );
            }
            let mut body = if wide {
                row().center_y()
            } else {
                col().items_center()
            };
            let size = if zoomed {
                let w = width / tk.r(1.) - if wide { 32. } else { 6. };
                let h = crate::shell::window_h(a) / tk.r(1.) - if wide { 17. } else { 33. };
                w.min(h).clamp(21., 34.)
            } else if wide && !inspecting {
                19.
            } else {
                15.
            };
            if let Some(qr) = exchange::Frames::address_sized(tk, address, size) {
                let hint = t(if zoomed {
                    "connections:draft.shrinkQr"
                } else {
                    "connections:draft.enlargeQr"
                });
                body = body.child(
                    col()
                        .key("wd-zoom-qr")
                        .role("button")
                        .cursor(rune::Cursor::Pointer)
                        .focusable(true)
                        .focus_highlight(tk.accent)
                        .label(hint.clone())
                        .help(hint)
                        .expanded(zoomed)
                        .child(qr)
                        .on_press(toggle_zoom),
                );
            }
            content = content.child(
                body.key("wd-address-body")
                    .w_full()
                    .gap(tk.r(1.35))
                    .child(detail),
            );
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
                if !super::super::sync_running(a)
                    && let Some((lock, points)) = address_lock(&a.wallets.detail.queue, r)
                {
                    let label = t(if lock {
                        "connections:explorer.freezeCoins"
                    } else {
                        "connections:explorer.thawCoins"
                    });
                    actions = actions.child(
                        button(
                            tk,
                            "wd-address-lock",
                            Variant::Outline,
                            Size::Sm,
                            Some(if lock { &I::LOCK } else { &I::LOCK_OPEN }),
                            &format!("{label} ({})", points.len()),
                            true,
                        )
                        .on_press(move |a: &mut App| change_lock(a, lock, &points)),
                    );
                }
                if r["total"] == 1 {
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
            content = content
                .child(ui::helper(
                    tk,
                    &t(if r["branch"] == 1 {
                        "connections:explorer.changeWarning"
                    } else if f.receive.location.is_some() {
                        "connections:explorer.depositWarning"
                    } else if f.receive.copied {
                        "connections:safety.compare"
                    } else {
                        "connections:draft.receiveHelp"
                    }),
                ))
                .children(
                    (f.receive.copied && (f.receive.location.is_some() || r["branch"] == 1))
                        .then(|| ui::helper(tk, &t("connections:safety.compare"))),
                );
            footer = vec![
                button(
                    tk,
                    "wd-verify-address",
                    if f.receive.copied {
                        Variant::Default
                    } else {
                        Variant::Outline
                    },
                    Size::Sm,
                    Some(&I::SHIELD_CHECK),
                    &t("connections:draft.checkAddress"),
                    true,
                )
                .on_press(|a: &mut App| {
                    if let Some(f) = &mut a.wallets.detail.draft
                        && f.receiving
                    {
                        f.receive.zoomed = false;
                        f.receive.checking = true;
                        f.receive.recorded = false;
                        f.receive.displayed = false;
                        f.receive.comparison = TextEdit::default();
                    }
                }),
                button(
                    tk,
                    "wd-copy-receive",
                    if f.receive.copied {
                        Variant::Outline
                    } else {
                        Variant::Default
                    },
                    Size::Sm,
                    Some(&I::COPY),
                    &t("connections:draft.copy"),
                    true,
                )
                .on_press(copy),
            ];
        }
    } else {
        if inspecting {
            content = content.child(head);
        }
        content = content.child(if let Some(e) = &f.error {
            crate::ui::error_line(tk, e)
        } else {
            ui::helper(tk, &t("connections:draft.loadingAddress"))
        });
    }
    (content, footer)
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, f: &Form) {
    if let Some(m) = &f.message {
        message::mount(a, tk, layer, f, m);
        return;
    }
    let (mut content, actions) = address_content(a, tk, f, a.shell.window_w);
    if !actions.is_empty() {
        content = content.child(ui::dialog_footer(tk, actions).flex_wrap());
    }
    ui::dialog(
        a,
        tk,
        layer,
        "wd-receive-dialog",
        if f.receive.zoomed {
            tk.r(if a.shell.window_w >= tk.r(52.) {
                66.
            } else {
                39.
            })
        } else if !f.receive.checking && a.shell.window_w >= tk.r(52.) {
            tk.r(49.)
        } else {
            tk.r(34.)
        },
        &title(f),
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
    fn recording_requires_a_separate_confirmation_and_exact_current_address() {
        let mut a = page::tests::payment();
        scene_receive(&mut a, true, false);
        use super::super::super::local;
        local::fixture(&mut a);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        let v = f.review.as_mut().unwrap();
        v["account_id"] = json!("c".repeat(64));
        v["policy_id"] = json!("a".repeat(64));
        v["branch"] = json!(1);
        let addr = v["address"].as_str().unwrap().to_string();
        assert_eq!(comparison_method(f), None);
        f.receive.displayed = true;
        assert_eq!(comparison_method(f), Some(true));
        f.receive.comparison = TextEdit::new(&addr[..8]);
        assert_eq!(comparison_method(f), None);
        f.receive.comparison = TextEdit::new(&addr);
        assert_eq!(comparison_method(f), Some(false));
        remember(&mut a, true);
        assert!(local::sent(&a).is_empty());
        remember(&mut a, false);
        remember(&mut a, false);
        let edits = local::sent(&a);
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0]["edit"]["Address"]["branch"], 1);
        assert_eq!(edits[0]["edit"]["Address"]["index"], 12);
        assert!(!json!(edits).to_string().contains(&addr));
        assert!(!a.wallets.detail.draft.as_ref().unwrap().receive.recorded);
        let check = edits[0]["edit"].clone();
        local::answer_check(&mut a, check, 123);
        assert!(a.wallets.detail.draft.as_ref().unwrap().receive.recorded);
    }
    #[test]
    fn zoom_only_changes_the_presentation_of_the_current_address() {
        let mut a = quiet_app();
        scene_receive(&mut a, false, false);
        let before = a.wallets.detail.draft.as_ref().unwrap().review.clone();
        let calls = a.sent.len();
        toggle_zoom(&mut a);
        assert!(a.wallets.detail.draft.as_ref().unwrap().receive.zoomed);
        back(&mut a);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(!f.receive.zoomed);
        assert_eq!(f.review, before);
        assert_eq!(a.sent.len(), calls);
    }

    #[test]
    fn qr_click_enlarges_in_place_and_preserves_the_copy_button() {
        for size in [(860., 740.), (1440., 960.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "receive",
                size,
                page::tests::payment,
                page::tests::shell_view,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                a.shell.window_h = size.1;
                scene_receive(a, false, false);
            });
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            let rect = |rt: &rune::Runtime<App>, key: &str| {
                rt.elements()
                    .into_iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap()
                    .rect
            };
            assert!(
                rt.find("wallet-workspace").is_some() && rt.find("wd-receive-dialog").is_none()
            );
            assert!(
                rt.find("wallet-detail").is_none()
                    && rt.find("sh-sidebar").is_some()
                    && rt.find("wt-nav").is_some()
            );
            let qr = rect(&rt, "wd-zoom-qr");
            rt.click("wd-zoom-qr");
            rt.settle_all();
            for _ in 0..4 {
                rt.frame(1. / 60.);
            }
            assert!(rect(&rt, "wd-zoom-qr")[2] > qr[2]);
            let [_, y, _, h] = rect(&rt, "wd-copy-receive");
            assert!(y + h <= size.1, "{size:?} {y} {h}");
            let calls = rt.state.sent.len();
            rt.click("wd-copy-receive");
            rt.settle_all();
            let f = rt.state.wallets.detail.draft.as_ref().unwrap();
            assert!(f.receive.copied && !f.receive.checking && f.usb.is_none());
            assert_eq!(rt.state.sent.len(), calls);
            rt.click("wd-zoom-qr");
            rt.settle_all();
            assert!(
                !rt.state
                    .wallets
                    .detail
                    .draft
                    .as_ref()
                    .unwrap()
                    .receive
                    .zoomed
            );
        }
    }

    #[test]
    fn wallet_tabs_switch_pages_without_restarting_the_active_task() {
        let size = (1440., 900.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet navigation",
            size,
            page::tests::payment,
            page::tests::shell_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            a.prefs.ai_features = true;
            a.wallets.detail.policy = signers::Policy::Ready { required: 2, total: 3 };
            a.wallets.detail.utxos = crate::wallets::detail::Read::Ready(json!({
                "wallet":{"kind":"descriptor","backend":{"kind":"electrum"},"chain":"bitcoin","network":"signet"},
                "freshness":{"status":"current"},
                "utxos":[{"asset":"BTC","confirmation_status":"confirmed","amount_sat":10000,"outpoint":"coin:0"}]
            }));
            a.wallets.detail.draft = None;
            a.wallets.detail.tab = crate::wallets::detail::Tab::Coins;
            a.wallets.detail.selected.insert("coin:0".into(), 10000);
        });
        rt.settle_all();
        let rect = |rt: &rune::Runtime<App>, key: &str| {
            let elements = rt.elements();
            let found = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key));
            found.unwrap_or_else(|| panic!("missing {key}")).rect
        };
        rt.frame(1. / 60.);
        let views = rect(&rt, "wd-tab-details");
        let title = crate::wallets::navigation_title(&rt.state);
        // Send and Receive are views of the wallet: the same title, and the
        // tabs stay inside the page where they were.
        let in_place = |rt: &mut rune::Runtime<App>| {
            rt.frame(1. / 60.);
            assert_eq!(rect(rt, "wd-tab-details")[..2], views[..2]);
            let page = rect(rt, "app-main");
            assert!(views[0] > page[0] && views[1] > page[1]);
            assert_eq!(crate::wallets::navigation_title(&rt.state), title);
        };
        assert!(rt.find("wd-tab-send").is_none());
        rt.click("wd-tab-receive");
        rt.settle_all();
        assert!(receive_active(&rt.state));
        in_place(&mut rt);
        assert!(rt.state.wallets.detail.selected.is_empty());
        assert!(rt.find("wd-tab-send").is_some());
        rt.update(|a, _| scene_receive(a, false, false));
        rt.settle_all();
        let before = rt.state.sent.len();
        assert!(rt.find("sh-side-panel").is_none());
        rt.click("wd-tab-receive");
        rt.settle_all();
        assert!(rt.find("wd-copy-receive").is_some());
        rt.click("wd-tab-send");
        rt.settle_all();
        assert!(editing(&rt.state) && rt.find("wt-nav").is_some());
        in_place(&mut rt);
        assert!(
            rt.state
                .wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .selected
                .is_empty()
        );
        let serial = rt.state.wallets.detail.dialogs;
        rt.click("wd-tab-send");
        rt.settle_all();
        assert_eq!(serial, rt.state.wallets.detail.dialogs);
        rt.click("wd-tab-transactions");
        rt.settle_all();
        assert!(rt.state.wallets.detail.draft.is_none());
        assert!(rt.find("sh-side-panel").is_some());
        assert_eq!(
            rt.state.wallets.detail.tab,
            crate::wallets::detail::Tab::Transactions
        );
        assert_eq!(rt.state.route.path(), "/connections/w");
        assert_eq!(rt.state.sent.len(), before);
    }

    #[test]
    fn receive_keeps_the_wallet_and_history_and_never_treats_an_inspection_as_receive() {
        let mut a = page::tests::payment();
        scene_receive(&mut a, false, false);
        assert!(receive_active(&a) && crate::wallets::focused(&a));
        let before = (a.back.len(), a.forward.len());
        toggle_zoom(&mut a);
        a.go_back();
        assert!(receive_active(&a));
        a.go_back();
        assert!(a.wallets.detail.draft.is_none());
        assert_eq!(a.route.path(), "/connections/w");
        assert_eq!((a.back.len(), a.forward.len()), before);
        scene_address(&mut a, 0);
        assert!(!receive_active(&a) && !crate::wallets::focused(&a));
        scene_receive(&mut a, false, false);
        a.prefs.privacy = crate::app::Privacy::HideAll;
        assert!(!receive_active(&a));
    }

    #[test]
    fn note_is_explicit_bound_to_the_displayed_address_and_blocks_advancing_until_saved() {
        let mut a = page::tests::payment();
        scene_receive(&mut a, false, false);
        a.wallets.detail.queue.workspace = json!({"revision":5});
        let f = a.wallets.detail.draft.as_mut().unwrap();
        let address = f.review.as_ref().unwrap()["address"].clone();
        f.receive.label = TextEdit::new("x".repeat(121));
        a.sent.clear();
        save_label(&mut a);
        assert!(a.sent.is_empty());
        a.wallets.detail.draft.as_mut().unwrap().receive.label = TextEdit::new("  Invoice 44  ");
        next(&mut a);
        assert!(a.sent.is_empty());
        save_label(&mut a);
        assert_eq!(a.sent.len(), 1);
        let (kind, payload) = &a.sent[0];
        assert_eq!(kind, pro::SIGNERS);
        assert_eq!(payload["revision"], 5);
        assert_eq!(payload["wallet"], "w");
        assert_eq!(payload["subjects"], json!(["0/12"]));
        assert_eq!(payload["detail"]["label"], "Invoice 44");
        assert_eq!(payload["detail"]["address"], address);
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
    fn address_locks_exclude_partial_mixed_held_and_collection_locked_sets() {
        let mut q = queue::State::default();
        q.workspace = json!({"revision":0});
        let mut r = json!({"utxos":[{"asset":"BTC","amount_sat":1,"confirmation_status":"confirmed","outpoint":"a"},{"asset":"BTC","amount_sat":2,"confirmation_status":"confirmed","outpoint":"b"}]});
        assert_eq!(
            address_lock(&q, &r),
            Some((true, vec!["a".into(), "b".into()]))
        );
        q.workspace["coin"]["a"]["locked"] = json!(true);
        assert!(address_lock(&q, &r).is_none());
        q.workspace["coin"]["b"]["locked"] = json!(true);
        assert!(!address_lock(&q, &r).unwrap().0);
        r["more_coins"] = json!(true);
        assert!(address_lock(&q, &r).is_none());
        r["more_coins"] = json!(false);
        q.held = json!({"a":"draft"});
        assert!(address_lock(&q, &r).is_none());
        q.held = Value::Null;
        q.workspace["coin"]["a"]["tag"] = json!("reserve");
        q.workspace["collection"]["reserve"]["locked"] = json!(true);
        assert!(address_lock(&q, &r).is_none());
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
