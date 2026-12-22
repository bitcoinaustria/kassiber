//! The reviewed proposal stays on the page through signing, PSBT exchange
//! and submission. Only the action pane changes during an exchange.
use super::*;
use crate::{
    ui::ic,
    wallets::workspace::{self, Layout, Page},
};

const STEPS: [(&str, &rune::Icon); 4] = [
    ("connections:walletTask.payment", &I::SQUARE_PEN),
    ("connections:walletTask.review", &I::LIST_CHECKS),
    ("connections:walletTask.sign", &I::KEY_ROUND),
    ("connections:walletTask.broadcast", &I::ARROW_UP_RIGHT),
];
const TITLES: [&str; 4] = [
    "connections:draft.title",
    "connections:draft.reviewTitle",
    "connections:draft.signTitle",
    "connections:draft.broadcastTitle",
];

pub(in crate::wallets) fn payment_active(a: &App) -> bool {
    a.prefs.experimental_pro
        && a.wallets
            .detail
            .draft
            .as_ref()
            .is_some_and(|f| !f.receiving)
        && super::super::signers::visible(a)
        && super::super::current(a).is_some()
}

pub(in crate::wallets) fn payment_page(
    a: &App,
    cx: &rune::Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
) -> Option<El> {
    let d = &a.wallets.detail;
    let f = d.draft.as_ref().filter(|f| !f.receiving)?;
    if !super::super::signers::visible(a) {
        return None;
    }
    let wallet = super::super::current(a)?;
    let network = f
        .review
        .as_ref()
        .or(f.source.as_ref())
        .and_then(|r| r["network"].as_str())
        .or_else(|| f.payment.bump.as_ref().map(|b| b.network.as_str()))
        .or_else(|| d.utxos.ready()?.get("wallet")?.get("network")?.as_str())
        .or(wallet.network.as_deref())
        .unwrap_or_default();
    let step = f.step();
    let key = if f.peer.is_some() {
        "wd-peer"
    } else if f.batch.importing() {
        "wd-batch-editor"
    } else if f.leaving.is_some() {
        "wd-leave"
    } else if f.scan.is_some() && f.scan_recipient.is_none() {
        "wd-scan"
    } else if f.exporting {
        "wd-export"
    } else if f.target.is_some() {
        "wd-hardware"
    } else {
        ["wd-compose", "wd-review", "wd-sign", "wd-broadcast"][step]
    };
    let mut layout = Layout::transaction(a, cx, tk);
    if key == "wd-compose" && f.payment.editable() {
        layout = layout.composer(tk);
    }
    let mut preview = None;
    let mut actions = vec![];
    let pending = f.pending.is_some() || f.usb.is_some() || d.queue.pending.is_some();
    let mut content = col().w_full().gap(tk.r(0.9));
    if f.peer.is_none() && f.qr.is_none() && f.scan.is_none() && !f.exporting {
        content = content.children(files::card(
            a,
            tk,
            &[
                files::Kind::Payment,
                files::Kind::ReceiptPdf,
                files::Kind::Recipients,
            ],
        ));
    }
    if let Some(error) = &f.error {
        content = content.child(crate::ui::error_line(tk, error));
    }
    if let Some(panel) = &f.peer {
        actions.push(return_button(tk, "wd-peer-back"));
        let side = peer::view(a, tk, panel);
        content = content.child(if let Some(review) = &f.review {
            let summary = diagram::receipt(a, cx, tk, review, f.graph.as_ref(), f);
            let receipt = diagram::details(a, tk, review, f, summary, None);
            if layout.split {
                layout.columns(tk, receipt, side)
            } else {
                layout.columns(tk, side, receipt)
            }
        } else {
            row()
                .w_full()
                .justify_center()
                .child(side.max_w(tk.r(36.)).mt(tk.r(1.2)))
        });
    } else if f.opening {
        if pending {
            content = content.child(progress(a, tk, f));
        } else {
            actions.push(return_button(tk, "wd-open-back"));
            if let Some(scan) = &f.scan {
                content = content.child(scan.panel(tk));
            } else {
                let transfer = |id: &str, icon, title, sub| {
                    pro::view::tile(tk, id, icon, &t(title), &t(sub), false)
                        .w_full()
                        .grow(0.)
                };
                content = content.child(
                    row().w_full().justify_center().child(
                        col()
                            .w_full()
                            .max_w(tk.r(36.))
                            .gap(tk.r(0.8))
                            .mt(tk.r(1.2))
                            .child(workspace::heading(tk, &t("connections:advanced.open")))
                            .child(ui::helper(tk, &t("connections:advanced.externalHelp")))
                            .child(
                                transfer(
                                    "wd-open-file",
                                    &I::FILE_UP,
                                    "connections:pro.openFile",
                                    "connections:advanced.fileDetail",
                                )
                                .on_press(import),
                            )
                            .child(
                                transfer(
                                    "wd-open-qr",
                                    &I::SCAN_LINE,
                                    "connections:draft.qrInput",
                                    "connections:advanced.qrDetail",
                                )
                                .on_press(|a: &mut App| {
                                    if ImportBinding::current(a).is_some()
                                        && let Some(f) = &mut a.wallets.detail.draft
                                        && f.opening
                                    {
                                        f.scan = Some(airgap::Scan::start());
                                    }
                                }),
                            )
                            .child(
                                transfer(
                                    "wd-open-paste",
                                    &I::CLIPBOARD_LIST,
                                    "connections:advanced.paste",
                                    "connections:advanced.pasteDetail",
                                )
                                .on_press(paste_psbt),
                            )
                            .children(a.prefs.experimental_sharing.then(|| {
                                transfer(
                                    "wd-open-lan",
                                    &I::NETWORK,
                                    "connections:peer.receive",
                                    "connections:peer.local",
                                )
                                .on_press(peer::receive)
                            })),
                    ),
                );
            }
        }
    } else if let Some(review) = &f.review {
        let summary = diagram::receipt(a, cx, tk, review, f.graph.as_ref(), f);
        let mut recipients = None;
        let receipt = diagram::details(
            a,
            tk,
            review,
            f,
            summary,
            (step == 1 && layout.split && !pending && !has_panel(f)).then_some(&mut recipients),
        );
        // Keep the transaction ID and the footer in place during the local
        // hex check, particularly in the stacked layout.
        let checking_hex = matches!(f.destination, Some(Destination::PreviewTransaction));
        let side = if pending && !checking_hex {
            progress(a, tk, f)
        } else {
            controls(a, tk, layout, f, review, &mut actions)
        };
        let transient = step == 2 || has_panel(f) || (pending && !checking_hex);
        let side = if let Some(list) = recipients {
            col().w_full().gap(tk.r(1.)).child(list).child(side)
        } else {
            side
        };
        let panels = if !layout.split && transient {
            layout.columns(tk, side, receipt)
        } else {
            layout.columns(tk, receipt, side)
        };
        content = content.child(panels);
    } else if f.batch.importing() {
        content = content.child(batch::import_view(a, tk, f, layout, &mut actions));
    } else if pending {
        content = content.child(progress(a, tk, f));
    } else {
        fiat::mount(a, tk, layer, f);
        compose::mount_units(a, tk, layer, f);
        let (fields, side) = compose::form(a, cx, tk, layout, f, &mut actions);
        content = content.child(fields);
        preview = side;
    }
    Some(
        Page {
            key,
            title: if f.peer.is_some() && f.opening {
                t("connections:peer.receive")
            } else if f.batch.importing() {
                t("connections:draft.batch")
            } else if step == 0
                && let Some(b) = &f.payment.bump
                && !b.spend()
            {
                t(if b.source["method"] == "cancel" {
                    "connections:advanced.cancel"
                } else if b.child() {
                    "connections:bump.cpfpTitle"
                } else {
                    "connections:bump.rbfTitle"
                })
            } else {
                t(TITLES[step])
            },
            wallet: Some(
                text(wallet.label.clone())
                    .font(tk.tsm(600.))
                    .color(tk.fg)
                    .wrap_anywhere()
                    .w_full(),
            ),
            network,
            script: super::super::hero::script(a, &wallet),
            steps: &STEPS,
            step,
            content,
            actions,
            close: |a| {
                if !batch::back(a) {
                    leave(a, Leave::Close);
                }
            },
        }
        .render_with_preview(tk, layout, preview),
    )
}

fn progress(a: &App, tk: &Tk, f: &Form) -> El {
    if let Some(job) = &f.usb {
        if f.review.is_none()
            && let Some(id) = f.own.checking
            && let Some(v) = f
                .payment
                .payees
                .iter()
                .find(|r| r.id == id)
                .and_then(own::matching)
            && let Some(address) = v["address"].as_str()
        {
            return col()
                .w_full()
                .gap(tk.r(0.7))
                .child(receive::address_block(
                    tk,
                    v,
                    address,
                    receive::compare("", address),
                ))
                .child(job.status(a, tk));
        }
        return job.status(a, tk);
    }
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
        .child(
            ui::helper(
                tk,
                &t(if f.sending {
                    "connections:draft.sending"
                } else {
                    "connections:draft.pending"
                }),
            )
            .w(0.)
            .grow(1.),
        )
}

fn controls(a: &App, tk: &Tk, layout: Layout, f: &Form, r: &Value, actions: &mut Vec<El>) -> El {
    let mut side = ui::card(tk).padding(tk.r(1.)).gap(tk.r(0.85));
    if let Some(how) = f.leaving {
        actions.push(
            button(
                tk,
                "wd-stay",
                Variant::Outline,
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(back),
        );
        actions.push(slider::control(a, tk, slider::Target::Leave(how)));
        return side
            .child(workspace::heading(tk, &t("connections:walletTask.unsaved")))
            .child(ui::helper(
                tk,
                &t(if how == Leave::Edit {
                    "connections:draft.editWarning"
                } else {
                    "connections:walletTask.discard"
                }),
            ))
            .child(diagram::approvals(tk, r, false, f.signing));
    }
    if let Some(scan) = &f.scan {
        actions.push(return_button(tk, "scan-back"));
        actions.push(
            button(
                tk,
                "scan-file",
                Variant::Default,
                Size::Sm,
                Some(&I::FILE_UP),
                &t("connections:pro.openFile"),
                true,
            )
            .on_press(|a: &mut App, tx: &mut Tx| {
                back(a);
                import(a, tx)
            }),
        );
        return side
            .child(workspace::heading(tk, &t("connections:pro.scanPayment")))
            .child(scan.panel(tk));
    }
    if f.exporting {
        let mut items = vec![
            workspace::heading(tk, &t("connections:draft.save")),
            ui::helper(tk, &t("connections:draft.external")),
        ];
        actions.push(return_button(tk, "export-back"));
        exchange::menu(tk, f, a.prefs.experimental_sharing, &mut items, actions);
        return side.children(items);
    }
    if f.step() == 2 {
        if f.target.is_some() {
            actions.push(return_button(tk, "wd-key-back"));
        } else {
            actions.push(
                button(
                    tk,
                    "wd-back-review",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::ARROW_LEFT),
                    &t("connections:pro.back"),
                    true,
                )
                .on_press(previous),
            );
            actions.push(rune::el().grow(1.));
            if a.prefs.experimental_sharing {
                actions.push(
                    button(
                        tk,
                        "wd-request-signature",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::ARROW_UP_RIGHT),
                        &t("chrome:signing.request"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        open_export(a);
                        peer::send(a)
                    }),
                );
            }
            actions.push(queue_button(tk));
        }
        let primary = if r["taproot"] == true {
            side.child(diagram::approvals(tk, r, false, f.signing))
                .child(ui::helper(tk, &t("connections:advanced.taproot")))
        } else if let Some(fp) = &f.target {
            let name = r["names"][fp].as_str().unwrap_or_default();
            side.child(
                row()
                    .w_full()
                    .gap(tk.r(0.6))
                    .center_y()
                    .child(ic(&I::CABLE, tk.r(1.12), tk.chart_btc))
                    .child(
                        workspace::heading(tk, &t("connections:draft.usbSign"))
                            .grow(1.)
                            .w(0.),
                    ),
            )
            .child(workspace::divider(tk))
            .child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.4))
                    .child(pro::view::signer(tk, fp, name, false))
                    .child(
                        button(
                            tk,
                            "wd-other-signer",
                            Variant::Ghost,
                            Size::Xs,
                            None,
                            &t("connections:draft.changeKey"),
                            true,
                        )
                        .on_press(back),
                    ),
            )
            .child(if layout.wide_devices(tk) {
                usb::choices::<3>(a, tk, sign)
            } else {
                usb::choices::<2>(a, tk, sign)
            })
            .child(ui::helper(tk, &t("connections:draft.usbPrivacyNote")))
        } else {
            side.child(diagram::approvals(tk, r, true, true))
        };
        return col()
            .w_full()
            .gap(tk.r(if layout.split { 1.5 } else { 1. }))
            .child(primary)
            .child(external(tk, a.prefs.experimental_sharing));
    }
    side = side.child(diagram::approvals(tk, r, false, f.signing));
    if f.step() == 3 {
        side = side.child(workspace::divider(tk));
    }
    if let Some(txid) = r["txid"].as_str() {
        let copy = "wd-copy-txid";
        side = side.child(
            col()
                .w_full()
                .gap(tk.r(0.35))
                .key("wd-transaction-id")
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .child(ui::label(tk, &t("connections:draft.txid")))
                        .child(ui::copy_button(
                            tk,
                            copy,
                            txid,
                            None,
                            true,
                            a.wallets.detail.is_copied(copy, a.clock),
                        )),
                )
                .child(identifier(tk, txid)),
        );
    }
    if let Some(sent) = f.outcome {
        actions.push(
            button(
                tk,
                "wd-close-sent",
                Variant::Default,
                Size::Sm,
                None,
                &t("common:actions.close"),
                true,
            )
            .on_press(close),
        );
        return side.child(if sent {
            ui::helper(tk, &t("connections:draft.sent"))
        } else {
            crate::ui::error_line(tk, t("connections:draft.unknown"))
        });
    }
    if f.step() == 3 && r["txid"].is_string() {
        side = side.child(
            if matches!(f.destination, Some(Destination::PreviewTransaction)) {
                progress(a, tk, f)
            } else {
                transaction_hex::view(tk, f)
            },
        );
    }
    if f.saved_revision.is_null() && r["external"] != true {
        actions.push(
            button(
                tk,
                "wd-draft-edit",
                Variant::Outline,
                Size::Sm,
                Some(&I::PENCIL),
                &t("connections:draft.edit"),
                true,
            )
            .disabled(f.pending.is_some())
            .on_press(|a: &mut App| leave(a, Leave::Edit)),
        );
    }
    if f.step() == 3 {
        // Keep the actual broadcast destination beside the confirmation
        // even when a large transaction scrolls the summary out of view.
        let server = r["backend"].as_str().unwrap_or_default();
        let network = r["network"].as_str().unwrap_or_default();
        actions.push(
            row()
                .key("wd-submit-destination")
                .grow(1.)
                .w(0.)
                .min_w(tk.r(8.))
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(&I::SERVER, tk.r(1.05), tk.muted_fg))
                .child(
                    text(format!("{network} · {server}"))
                        .font(tk.tsm(550.))
                        .color(tk.fg)
                        .shrink()
                        .wrap_anywhere(),
                ),
        );
    } else {
        actions.push(rune::el().grow(1.));
    }
    if f.step() < 3 && !r["confirmation"].is_string() && !r["sync_partial"].is_array() {
        actions.push(queue_button(tk));
    }
    actions.push(
        button(
            tk,
            "wd-draft-save",
            Variant::Outline,
            Size::Sm,
            Some(&I::FILE_DOWN),
            &t("connections:draft.save"),
            true,
        )
        .disabled(f.pending.is_some())
        .on_press(open_export),
    );
    side = side.child(workspace::divider(tk));
    if r["waiting_height"] == true && r["confirmation"].is_string() {
        return side.child(ui::helper(tk, &t("connections:advanced.waitingHeight")));
    }
    if !f.signing {
        actions.push(
            button(
                tk,
                "wd-draft-finalize",
                Variant::Default,
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &t(if r["sync_partial"].is_array() {
                    "settings:devices.queueVerify"
                } else if r["confirmation"].is_string() {
                    "connections:advanced.reviewBroadcast"
                } else {
                    "connections:draft.finalize"
                }),
                true,
            )
            .on_press(begin_signing),
        );
        side.child(ui::helper(tk, &t("connections:draft.reviewHelp")))
    } else {
        actions.push(slider::control(a, tk, slider::Target::Broadcast));
        if crate::txdetail::graph::sources::offline(a) {
            side.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.55))
                    .child(ic(&I::WIFI_OFF, tk.r(1.), tk.warn.text))
                    .child(
                        text(t("connections:draft.offline"))
                            .font(tk.tsm(500.))
                            .color(tk.warn.text)
                            .grow(1.)
                            .w(0.)
                            .wrap(),
                    ),
            )
        } else {
            side.child(ui::helper(tk, &t("connections:draft.submitHelp")))
        }
    }
}

fn queue_button(tk: &Tk) -> El {
    button(
        tk,
        "wd-draft-queue",
        Variant::Outline,
        Size::Sm,
        Some(&I::CLOCK),
        &t("connections:draft.hold"),
        true,
    )
    .on_press(|a: &mut App| request(a, Action::Queue))
}

fn open_export(a: &mut App) {
    if !payment_scope(a) || !payment_active(a) {
        return;
    }
    if let Some(f) = &mut a.wallets.detail.draft
        && f.pending.is_none()
        && f.usb.is_none()
        && f.review.is_some()
        && f.leaving.is_none()
        && f.scan.is_none()
    {
        f.target = None;
        f.transaction_hex = None;
        f.exporting = true;
        f.more_formats = false;
        f.slider = slider::State::default();
        f.error = None;
    }
}

pub(super) fn choice(
    tk: &Tk,
    key: String,
    icon: &'static rune::Icon,
    title: &str,
    detail: &str,
) -> El {
    row()
        .w_full()
        .key(key)
        .role("button")
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .label(format!("{title} · {detail}"))
        .center_y()
        .gap(tk.r(0.7))
        .padding(tk.r(0.7))
        .radius(tk.r(0.5))
        .hover(tk.accent)
        .child(ic(icon, tk.r(1.15), tk.chart_btc))
        .child(
            text(title.to_owned())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .grow(1.)
                .w(0.)
                .wrap(),
        )
        .child(
            text(detail.to_owned())
                .font(tk.txs(450.).mono())
                .color(tk.muted_fg),
        )
        .child(ic(&I::CHEVRON_RIGHT, tk.r(0.95), tk.muted_fg))
}

fn external(tk: &Tk, sharing: bool) -> El {
    let transfer = |id: &str, icon, title, sub| {
        button(
            tk,
            id,
            Variant::Outline,
            Size::Sm,
            Some(icon),
            &t(title),
            true,
        )
        .help(t(sub))
    };
    col()
        .w_full()
        .gap(tk.r(0.7))
        .child(workspace::heading(
            tk,
            &t("connections:draft.externalTitle"),
        ))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(
                    transfer(
                        "wd-draft-save",
                        &I::FILE_DOWN,
                        "connections:draft.externalExport",
                        "connections:draft.externalFormats",
                    )
                    .on_press(open_export),
                )
                .child(
                    transfer(
                        "wd-import",
                        &I::FILE_UP,
                        "connections:draft.externalLoad",
                        "connections:draft.fromFile",
                    )
                    .on_press(|a: &mut App, tx: &mut Tx| {
                        back(a);
                        import(a, tx)
                    }),
                )
                .child(
                    button(
                        tk,
                        "wd-scan-qr",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::SCAN_LINE),
                        &t("connections:draft.qrInput"),
                        true,
                    )
                    .help("BBQr · BC-UR")
                    .on_press(|a: &mut App| {
                        back(a);
                        start_scan(a)
                    }),
                )
                .child(
                    button(
                        tk,
                        "wd-paste-psbt",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::CLIPBOARD_LIST),
                        &t("connections:draft.pastePsbt"),
                        true,
                    )
                    .help("Base64 · Hex")
                    .on_press(|a: &mut App, tx: &mut Tx| {
                        back(a);
                        paste_psbt(a, tx)
                    }),
                )
                .children(sharing.then(|| {
                    button(
                        tk,
                        "wd-receive-peer",
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::NETWORK),
                        &t("connections:peer.receive"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        back(a);
                        peer::receive(a)
                    })
                })),
        )
}

pub(super) fn return_button(tk: &Tk, key: &str) -> El {
    button(
        tk,
        key,
        Variant::Outline,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &t("connections:pro.back"),
        true,
    )
    .on_press(back)
}

fn start_scan(a: &mut App) {
    if payment_active(a)
        && let Some(f) = &mut a.wallets.detail.draft
        && f.step() == 2
        && !has_panel(f)
        && f.pending.is_none()
        && f.usb.is_none()
    {
        f.error = None;
        f.scan = Some(airgap::Scan::start());
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::app::{Privacy, Route, tests::quiet_app};

    pub(in crate::wallets::detail::draft) fn payment() -> App {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.experimental_sharing = true;
        a.locked = false;
        a.prefs.privacy = Privacy::Normal;
        a.back.push(Route("/transactions".into()));
        a.forward.push(Route("/overview".into()));
        a.route = Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        let snapshot = Reply {
            kind: "ui.overview.snapshot".into(),
            data: json!({"connections":[{"id":"w","kind":"descriptor","network":"signet","label":"Treasury"}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        a.overview =
            crate::app::Load::Ready(crate::model::Snapshot::parse(&snapshot.data).unwrap());
        a.reads.insert(snapshot.kind.clone(), snapshot);
        scene(&mut a, 2);
        a
    }

    pub(in crate::wallets::detail::draft) fn offline(a: &mut App) {
        let reply = Reply {
            kind: "ui.network.offline".into(),
            data: json!({"environment_blocked":true}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        a.reads.insert(reply.kind.clone(), reply);
    }

    #[test]
    fn switching_modes_refreshes_only_the_local_policy_and_drops_stale_pro_replies() {
        let mut a = payment();
        a.wallets.detail.draft = None;
        a.sent.clear();
        let change = crate::wallets::detail::mode_changed;
        a.prefs.experimental_pro = false;
        change(&mut a);
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].0, "ui.wallets.inspection");
        assert_eq!(a.sent[0].1["action"], "summary");
        super::super::start_payment(&mut a);
        assert!(a.wallets.detail.draft.is_none());
        a.prefs.experimental_pro = true;
        change(&mut a);
        assert_eq!(a.sent.len(), 2);
        assert_eq!(a.sent[1].0, "ui.wallets.policy");
        assert_eq!(a.sent[1].1["include_queue"], true);
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == "ui.wallets.policy")
            .unwrap()
            .0
            .clone();
        a.prefs.experimental_pro = false;
        change(&mut a);
        crate::app::tests::answer(
            &mut a,
            &id,
            "ui.wallets.policy",
            json!({"wallet":"w","required":2,"total":2,"queued":{"revision":"test"}}),
        );
        a.pump();
        assert!(a.wallets.detail.queue.saved.is_none());
    }

    #[test]
    fn transient_pages_do_not_walk_history_or_authorize_a_payment() {
        let mut a = payment();
        let state = |a: &App| a.wallets.detail.draft.as_ref().map(Form::step);
        for step in [4, 5, 7] {
            scene(&mut a, step);
            assert!(payment_active(&a));
            a.go_forward();
            a.go_back();
            assert_eq!(state(&a), Some(2));
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(!has_panel(f) && f.qr.is_none());
            assert_eq!(f.review.as_ref().unwrap()["signed_by"], json!(["c7d82f40"]));
        }
        a.go_back();
        assert_eq!(state(&a), Some(1));
        a.go_back();
        assert!(a.wallets.detail.draft.as_ref().unwrap().leaving == Some(Leave::Edit));
        a.go_back();
        assert_eq!(state(&a), Some(1));
        assert_eq!(a.route.path(), "/connections/w");
        assert_eq!((a.back.len(), a.forward.len()), (1, 1));
        scene(&mut a, 3);
        a.wallets.detail.draft.as_mut().unwrap().slider.advance();
        a.go_back();
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(f.leaving == Some(Leave::Close) && f.slider.idle());
        request(&mut a, Action::Broadcast);
        assert!(a.pending.is_empty());
        a.go_back();
        assert_eq!(state(&a), Some(3));
    }

    #[test]
    fn only_a_current_visible_payment_can_replace_the_wallet() {
        let mut a = payment();
        assert!(crate::wallets::focused(&a));
        a.locked = true;
        assert!(!payment_active(&a));
        a.locked = false;
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(!payment_active(&a));
        a.prefs.privacy = Privacy::Normal;
        a.wallets.detail.generation += 1;
        assert!(!payment_active(&a));
        a.wallets.detail.generation = a.book_generation;
        a.route = Route("/connections/other".into());
        assert!(!payment_active(&a));
        a.route = Route("/connections/w".into());
        scene_receive(&mut a, false, false);
        assert!(!payment_active(&a));
        scene(&mut a, 1);
        a.reads.clear();
        assert!(!payment_active(&a));
    }

    pub(in crate::wallets::detail::draft) fn view(a: &App, cx: &mut rune::Cx<App>) -> El {
        let mut layer = Vec::new();
        let tk = a.tk();
        let page = crate::wallets::view(a, cx, &tk, &mut layer);
        assert!(
            layer.is_empty()
                || a.wallets
                    .detail
                    .draft
                    .as_ref()
                    .is_some_and(|f| f.unit_menu.is_some()
                        || f.fiat.as_ref().is_some_and(|ed| ed.hours_open))
        );
        rune_kit::root(col().w_full().h_full().key("sh-root").child(page), layer)
    }

    pub(in crate::wallets::detail::draft) fn shell_view(a: &App, cx: &mut rune::Cx<App>) -> El {
        let tk = a.tk();
        let mut layer = vec![];
        let page = crate::wallets::view(a, cx, &tk, &mut layer);
        let root = crate::shell::view(a, cx, &tk, page, &mut layer);
        rune_kit::root(root, layer)
    }

    #[test]
    fn two_of_two_keeps_the_receipt_and_offers_both_signing_routes_before_quorum() {
        for size in [(800., 740.), (945., 810.), (1130., 840.), (1440., 962.)] {
            let mut rt = rune::App::new(rune::AppSpec::new("wallet-pair", size, payment, view))
                .headless_runtime(size, rune::Env::new(true, 1.));
            for signing in [false, true] {
                rt.update(|a, _| {
                    a.shell.window_w = size.0;
                    a.prefs.scale = 1.2;
                    scene(a, 1);
                    scene_pair(a, signing);
                    if !signing {
                        a.wallets.detail.draft.as_mut().unwrap().options_open = true;
                        a.wallets.detail.draft.as_mut().unwrap().graph_open = Some(true);
                    }
                });
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                let els = rt.elements();
                let rect = |key: &str| {
                    els.iter()
                        .find(|e| e.key.as_deref() == Some(key))
                        .map(|e| e.rect)
                };
                for key in [
                    "output:payee-0",
                    "output:change",
                    "wd-graph-toggle",
                    "wd-bdk-preview",
                ] {
                    assert!(rect(key).is_some(), "{size:?} {key} {signing}");
                }
                assert!(rect("wd-send").is_none() && rect("wd-submit-destination").is_none());
                assert!(rect("sign-4ba43603").is_none());
                assert_eq!(rect("sign-8dfc9b34").is_some(), signing);
                assert_eq!(rect("wd-signature-progress").is_some(), signing);
                assert_eq!(rect("wd-draft-review").is_some(), !signing);
                if signing {
                    let footer = rect("wallet-task-actions").unwrap();
                    for key in ["wd-draft-save", "wd-import"] {
                        let [x, y, w, h] = rect(key).unwrap();
                        assert!(
                            x > 0. && w > 0. && x + w <= size.0,
                            "{key} {size:?} {x} {w}"
                        );
                        assert!(
                            y > 0. && h > 0. && y + h <= footer[1] + 1.,
                            "{key} {size:?} {y} {h} {footer:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_editor_jumps_to_coins_without_selecting_or_submitting() {
        let size = (800., 740.);
        let mut rt = rune::App::new(rune::AppSpec::new("wallet-pick", size, payment, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            a.prefs.scale = 1.2;
            a.wallets.detail.utxos =
                crate::wallets::detail::Read::Ready(json!({"totals":[{}],"utxos":[
                    {"asset":"BTC","confirmation_status":"confirmed"},
                    {"asset":"BTC","confirmation_status":"confirmed"}
                ]}));
            scene(a, 1);
            scene_pair(a, false);
            a.wallets.detail.draft.as_mut().unwrap().selected.clear();
        });
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let rect = |rt: &rune::Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let [x, y, w, h] = rect(rt, key).unwrap();
            let (x, y) = (x + w / 2., y + h / 2.);
            assert!(y > 0. && y < size.1);
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            for _ in 0..12 {
                rt.frame(1. / 60.);
            }
        };
        assert!(rect(&rt, "wd-draft-review").is_none());
        click(&mut rt, "wd-find-coins");
        let form = rt.state.wallets.detail.draft.as_ref().unwrap();
        assert!(form.selected.is_empty() && form.review.is_none() && form.pending.is_none());
        click(&mut rt, "wd-coin-0");
        let form = rt.state.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(form.selected.len(), 1);
        assert!(rect(&rt, "wd-draft-review").is_some());
        assert!(rect(&rt, "wd-find-coins").is_none());
    }

    #[test]
    fn scrolling_a_batch_keeps_the_fee_confirmation_next_to_the_total() {
        let size = (1340., 720.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet-batch",
            size,
            payment,
            shell_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            a.prefs.nav_collapsed = true;
            scene(a, 1);
            scene_fees(a, "batch");
            a.wallets.detail.draft.as_mut().unwrap().fee_open = true;
        });
        let rect = |rt: &rune::Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"))
                .rect
        };
        for _ in 0..5 {
            rt.frame(1. / 60.);
        }
        let confirm = rect(&rt, "wd-review-fee");
        let debit = rect(&rt, "wd-debit");
        let fees = rect(&rt, "wd-fee-toggle");
        let [x, y, w, h] = rect(&rt, "wd-compose-body");
        assert!(confirm[0] >= x + w && confirm[1] + confirm[3] < size.1);
        assert!(confirm[0] + confirm[2] <= debit[0] + debit[2]);
        let sent = rt.state.sent.len();
        for _ in 0..15 {
            rt.wheel(x + w / 2., y + h / 2., -250.);
            rt.frame(1. / 60.);
        }
        assert!(rect(&rt, "wd-fee-toggle")[1] < fees[1]);
        assert_eq!(rect(&rt, "wd-review-fee"), confirm);
        assert_eq!(rect(&rt, "wd-debit"), debit);
        assert_eq!(rt.state.sent.len(), sent);
        let [x, y, w, h] = confirm;
        rt.pointer_move(x + w / 2., y + h / 2.);
        rt.pointer_down(x + w / 2., y + h / 2.);
        rt.pointer_up(x + w / 2., y + h / 2.);
        rt.frame(1. / 60.);
        let f = rt.state.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(f.pending_large_fee, Some(12630));
        assert!(!f.sending);
    }

    #[test]
    fn amount_frame_stays_put_across_units_and_automatic_modes_hide_coin_rows() {
        // One sidebar leaves room for the side summary at 1440 pt.
        for (size, side_summary) in [
            ((800., 740.), false),
            ((1200., 900.), false),
            ((1440., 1000.), true),
            ((1600., 1000.), true),
        ] {
            let mut rt =
                rune::App::new(rune::AppSpec::new("wallet-unit", size, payment, shell_view))
                    .headless_runtime(size, rune::Env::new(true, 1.));
            let mut frames = Vec::new();
            for step in [0, 1, 2] {
                rt.update(|a, _| {
                    a.shell.window_w = size.0;
                    scene(a, if step == 2 { 9 } else { 0 });
                    if step == 1 {
                        assert!(
                            a.wallets
                                .detail
                                .draft
                                .as_mut()
                                .unwrap()
                                .payment
                                .switch(true)
                        );
                    }
                });
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                let els = rt.elements();
                let rect = |key: &str| {
                    els.iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                        .map(|e| e.rect)
                };
                frames.push(rect("wd-draft-amount").unwrap());
                assert!(rect("wd-draft-recipient").unwrap()[1] < frames[step][1]);
                for key in [
                    "wd-mode-privacy",
                    "wd-coin-rows",
                    "wd-draft-rate",
                    "wd-graph-view",
                    "wd-rules",
                    "wd-deduct-0",
                ] {
                    assert!(rect(key).is_none(), "{key}");
                }
                for key in ["wd-unit-0", "wd-draft-review", "wd-scan-address-0"] {
                    assert!(rect(key).is_some(), "{key}");
                }
                assert_eq!(rect("wd-draft-cancel").is_some(), !side_summary);
                for key in [
                    "wd-options",
                    "wd-add-payee",
                    "wd-batch-open",
                    "wd-fee-toggle",
                ] {
                    assert_eq!(rect(key).is_some(), step != 2, "{key}");
                }
                for key in ["wd-graph-toggle", "wd-debit"] {
                    assert_eq!(rect(key).is_some(), step == 0, "{key}");
                }
                for key in ["wd-price-apply", "wd-price-cancel"] {
                    assert_eq!(rect(key).is_some(), step == 2, "{key}");
                }
                for key in ["wd-EUR-0", "wd-USD-0", "wd-BTC-0", "wd-sat-0"] {
                    assert!(rect(key).is_none());
                }
                assert_eq!(rect("wd-fiat-value-field").is_some(), step == 2);
            }
            assert_eq!(frames[0], frames[1]);
            assert_eq!(frames[0], frames[2]);
        }
    }

    #[test]
    fn wide_send_page_centres_the_columns_and_keeps_scan_inline() {
        let size = (2000., 1255.);
        let mut rt = rune::App::new(rune::AppSpec::new("wallet-send-wide", size, payment, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            offline(a);
            scene(a, 0);
        });
        for scan in [false, true] {
            if scan {
                rt.update(|a, _| {
                    let f = a.wallets.detail.draft.as_mut().unwrap();
                    f.scan_recipient = Some(0);
                    f.scan = Some(airgap::Scan::default());
                });
            }
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            let elements = rt.elements();
            let rect = |key: &str| {
                elements
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                    .map(|e| e.rect)
            };
            let main = rect("wd-columns").unwrap();
            let left = rect("wd-draft-recipient").unwrap();
            let right = rect("wd-debit").unwrap();
            assert!(
                ((left[0] - main[0]) - (main[0] + main[2] - right[0] - right[2])).abs() < 30.,
                "{main:?} {left:?} {right:?}"
            );
            assert!(rect("wd-fee-rbf").is_none());
            assert!(rect("wd-strategyPrivate").is_some());
            assert_eq!(rect("scan-address-back").is_some(), scan);
        }
    }

    #[test]
    fn amount_menu_only_offers_the_books_supported_currency() {
        let size = (1340., 920.);
        let mut rt = rune::App::new(rune::AppSpec::new("wallet-unit-menu", size, payment, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        for (currency, expected) in [
            ("usd", Some("USD")),
            ("GBP", None),
            ("EUR", Some("EUR")),
            ("loading", None),
        ] {
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                scene(a, 0);
                a.overview =
                    if currency == "loading" {
                        crate::app::Load::Loading
                    } else {
                        crate::app::Load::Ready(crate::model::Snapshot::parse(&json!({
                        "fiat":{"fiatCurrency":currency}, "marketRate":{"fiatCurrency":"EUR"}
                    })).unwrap())
                    };
                a.wallets.detail.draft.as_mut().unwrap().unit_menu = Some(0);
            });
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            let items = rt.elements();
            for code in ["sat", "BTC", "EUR", "USD", "GBP"] {
                let key = format!("wd-{code}-0");
                assert_eq!(
                    items
                        .iter()
                        .any(|e| !e.exiting && e.key.as_deref() == Some(&key)),
                    matches!(code, "sat" | "BTC") || expected == Some(code),
                    "{currency} {code}"
                );
            }
            assert!(rt.state.pending.is_empty());
        }
    }

    #[test]
    fn disclosures_and_fiat_clicks_do_not_submit_the_payment() {
        let size = (1340., 1020.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "wallet-options",
            size,
            payment,
            shell_view,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..6 {
                rt.frame(1. / 60.);
            }
        };
        let rect = |rt: &rune::Runtime<App>, key: &str| {
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
        };
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            let [x, y, w, h] = rect(rt, key).unwrap_or_else(|| panic!("missing {key}"));
            let (x, y) = (x + w / 2., y + h / 2.);
            assert!(y > 0. && y < size.1, "{key} at {y}");
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            settle(rt);
        };
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            a.prefs.nav_collapsed = true;
            offline(a);
            scene(a, 0);
        });
        settle(&mut rt);
        let sent = rt.state.sent.len();
        let amount = rect(&rt, "wd-draft-amount").unwrap();
        let debit = rect(&rt, "wd-debit").unwrap();
        assert!(debit[0] > amount[0] + amount[2]);
        assert!(rect(&rt, "wd-graph-view").is_none());
        let graph_toggle = rect(&rt, "wd-graph-toggle");
        let review = rect(&rt, "wd-draft-review");
        click(&mut rt, "wd-graph-toggle");
        assert!(rect(&rt, "wd-graph-view").is_some());
        assert_eq!(graph_toggle, rect(&rt, "wd-graph-toggle"));
        assert_eq!(rect(&rt, "wd-debit"), Some(debit));
        assert_eq!(rect(&rt, "wd-draft-review"), review);
        click(&mut rt, "wd-graph-toggle");
        assert!(rect(&rt, "wd-graph-view").is_none());
        for (toggle, keys) in [
            ("wd-options", &["wd-mode-privacy"][..]),
            ("wd-fee-toggle", &["wd-deduct-0", "wd-draft-rate"][..]),
        ] {
            let origin = rect(&rt, toggle).unwrap();
            click(&mut rt, toggle);
            assert_eq!(rect(&rt, toggle).unwrap(), origin);
            assert_eq!(rect(&rt, "wd-debit").unwrap(), debit);
            assert!(rect(&rt, "wd-coin-rows").is_none());
            for k in keys {
                assert!(rect(&rt, k).is_some(), "{k}");
            }
            click(&mut rt, toggle);
            for k in keys {
                assert!(rect(&rt, k).is_none(), "{k}");
            }
        }
        click(&mut rt, "wd-fee-toggle");
        click(&mut rt, "wd-deduct-0");
        assert!(rect(&rt, "wd-debit").is_none());
        assert!(rect(&rt, "wd-graph-view").is_none());
        click(&mut rt, "wd-fee-toggle");
        assert_eq!(
            rt.state
                .wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .payment
                .deduct,
            Some(0)
        );
        click(&mut rt, "wd-unit-0");
        assert!(rect(&rt, "wd-USD-0").is_none());
        click(&mut rt, "wd-EUR-0");
        click(&mut rt, "wd-draft-review");
        assert!(
            rt.state
                .wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .fiat
                .is_some()
        );
        assert_eq!(rect(&rt, "wd-draft-amount").unwrap(), amount);
        assert!(rect(&rt, "wd-fiat-bps-field").is_none());
        click(&mut rt, "wd-customize-price");
        assert!(rect(&rt, "wd-fiat-bps-field").is_none());
        click(&mut rt, "wd-adjust-rate");
        assert!(rect(&rt, "wd-fiat-bps-field").is_some());
        assert!(rect(&rt, "wd-fiat-time-field").is_none());
        click(&mut rt, "wd-fiat-then");
        assert!(rect(&rt, "wd-fiat-time-field").is_some());
        click(&mut rt, "wd-fiat-time");
        click(&mut rt, "wd-hour-2");
        assert!(rect(&rt, "wd-hour-2").is_none());
        click(&mut rt, "wd-price-cancel");
        for (key, expected) in [("wd-price-cancel", "125000"), ("wd-price-apply", "111111")] {
            rt.update(|a, _| scene(a, 9));
            settle(&mut rt);
            click(&mut rt, key);
            let f = rt.state.wallets.detail.draft.as_ref().unwrap();
            assert!(f.fiat.is_none() && f.review.is_none() && f.pending.is_none());
            assert_eq!(f.payment.payees[0].amount.text, expected);
            assert!(rect(&rt, "wd-draft-review").is_some());
        }
        assert_eq!(rt.state.sent.len(), sent);
    }

    #[test]
    fn entered_values_follow_the_theme_instead_of_defaulting_to_white() {
        use crate::app::ThemeMode;
        let size = (1440., 962.);
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            let mut rt = rune::App::new(rune::AppSpec::new("wallet-contrast", size, payment, view))
                .headless_runtime(size, rune::Env::new(true, 1.));
            for (step, keys) in [
                (
                    0,
                    &[
                        "wd-draft-amount-field-sat",
                        "wd-draft-recipient-field",
                        "wd-draft-rate-field",
                    ][..],
                ),
                (9, &["wd-fiat-value-field", "wd-fiat-time-field"][..]),
                (10, &["wd-draft-rate-field"][..]),
            ] {
                rt.update(|a, _| {
                    a.shell.window_w = size.0;
                    a.prefs.theme = theme;
                    scene(a, step);
                    a.wallets.detail.draft.as_mut().unwrap().fee_open = true;
                });
                for _ in 0..4 {
                    rt.frame(1. / 60.);
                }
                let els = rt.elements();
                for &key in keys {
                    let value = els
                        .iter()
                        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                        .unwrap_or_else(|| panic!("missing editor {key}"));
                    assert_eq!(value.text_color, Some(rt.state.tk().fg), "{key}");
                }
            }
        }
    }

    #[test]
    fn export_choices_keep_advanced_encodings_separate_and_reset_when_reopened() {
        let size = (950., 810.);
        let mut rt = rune::App::new(rune::AppSpec::new("wallet-formats", size, payment, view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.shell.window_w = size.0;
            scene(a, 4);
        });
        for expanded in [false, true, false] {
            rt.update(|a, _| {
                if expanded {
                    a.wallets.detail.draft.as_mut().unwrap().more_formats = true;
                } else {
                    back(a);
                    open_export(a);
                }
            });
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let has = |key: &str| {
                els.iter()
                    .any(|e| !e.exiting && e.key.as_deref() == Some(key))
            };
            for k in ["binary", "copyPsbt", "qr", "ur", "receipt", "more"] {
                assert!(has(&format!("export-{k}")), "{k}");
            }
            for k in ["v2", "base64", "hex"] {
                assert_eq!(has(&format!("export-{k}")), expanded);
            }
            assert!(!has("export-raw") && !has("wd-send"));
        }
    }

    #[test]
    fn export_feedback_does_not_cover_the_confirmation_control() {
        for size in [(800., 740.), (1440., 962.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-export",
                size,
                payment,
                crate::view_app,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = size.0;
                a.prefs.scale = 1.2;
                offline(a);
                scene(a, 3);
                a.toast(crate::app::ToastTone::Success, "Export", None, None);
            });
            for _ in 0..5 {
                rt.frame(1. / 60.);
            }
            let els = rt.elements();
            let rect = |k: &str| {
                els.iter()
                    .find(|e| e.key.as_deref() == Some(k))
                    .unwrap()
                    .rect
            };
            let stack = rect("sh-toasts");
            let footer = rect("wallet-task-actions");
            assert!(
                stack[3] > 0. && stack[1] + stack[3] < footer[1],
                "{size:?} {stack:?} {footer:?}"
            );
            assert!(rect("wd-send")[1] >= footer[1]);
        }
    }

    #[test]
    fn payment_pages_replace_the_detail_and_keep_actions_on_screen() {
        for size in [(800., 740.), (1040., 820.), (1130., 840.), (1440., 960.)] {
            let mut rt = rune::App::new(rune::AppSpec::new(
                "wallet-payment",
                size,
                payment,
                shell_view,
            ))
            .headless_runtime(size, rune::Env::new(true, 1.));
            for (step, button) in [
                (0, "wd-draft-review"),
                (1, "wd-draft-finalize"),
                (2, "wd-import"),
                (3, "wd-send"),
                (4, "export-binary"),
                (5, "export-pause"),
                (7, "usb-Ledger"),
                (8, "wd-stay"),
            ] {
                rt.update(|a, _| {
                    a.shell.window_w = size.0;
                    a.prefs.scale = 1.2;
                    scene(a, step);
                });
                for _ in 0..3 {
                    rt.frame(1. / 60.);
                }
                let els = rt.elements();
                let has = |key: &str| els.iter().any(|e| e.key.as_deref() == Some(key));
                assert!(has("wallet-workspace") && has(button), "{size:?} {button}");
                assert!(!has("wd-draft-dialog") && !has("wallet-detail"));
                assert_eq!(has("wd-send"), step == 3);
                assert_eq!(has("wd-submit-destination"), step == 3);
                assert_eq!(has("wd-tx-hex"), step == 3);
                if step == 3 {
                    let rings: Vec<_> = els
                        .iter()
                        .filter(|e| e.key.as_deref() == Some("wd-signature-progress"))
                        .collect();
                    assert_eq!(rings.len(), 1);
                    // On narrow layouts the signer card scrolls below the receipt.
                    // It must remain in the body, above the transaction ID.
                    let txid = els
                        .iter()
                        .find(|e| e.key.as_deref() == Some("wd-transaction-id"))
                        .unwrap();
                    assert!(rings[0].rect[1] + rings[0].rect[3] <= txid.rect[1]);
                    assert!(
                        rt.find("wallet-task-actions/wd-signature-progress")
                            .is_none()
                    );
                    let rect = els
                        .iter()
                        .find(|e| e.key.as_deref() == Some("wd-submit-destination"))
                        .unwrap()
                        .rect;
                    assert!(rect[1] > 0. && rect[1] + rect[3] <= size.1 + 1.);
                }
                assert!(!has("wd-confirm"));
                let tk = rt.state.tk();
                assert_eq!(has("wt-nav"), step == 0);
                assert_eq!(has("sh-sidebar"), step == 0);
                let width = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some("wallet-workspace"))
                    .unwrap()
                    .rect[2];
                assert_eq!(
                    has("wallet-task-progress"),
                    width >= tk.r(if step == 0 { 42. } else { 57. }),
                    "{size:?} step {step}"
                );
                if step == 7 {
                    let rect = |key: &str| {
                        els.iter()
                            .find(|e| e.key.as_deref() == Some(key))
                            .unwrap()
                            .rect
                    };
                    let ledger = rect("usb-Ledger");
                    assert!(ledger[2] >= rt.state.tk().r(8.));
                    assert!(rect("usb-BitBox")[1] >= ledger[1] + ledger[3]);
                    assert!(
                        has("usb-Trezor")
                            && has("wd-draft-save")
                            && has("wd-import")
                            && has("wd-paste-psbt")
                            && has("wd-scan-qr")
                    );
                }
                let rect = els
                    .iter()
                    .find(|e| e.key.as_deref() == Some("wallet-task-actions"))
                    .unwrap()
                    .rect;
                assert!(rect[1] > 0. && rect[3] > 0. && rect[1] + rect[3] <= size.1 + 1.);
            }
        }
    }
}

#[cfg(test)]
#[test]
fn payment_review_defers_manual_and_automatic_journal_work() {
    let mut a = tests::payment();
    let kind = "ui.profiles.snapshot";
    let id = crate::app::tests::inject(&mut a, kind, "app.profiles");
    crate::app::tests::answer(
        &mut a,
        &id,
        kind,
        json!({"activeWorkspaceId":"w", "activeProfileId":"p"}),
    );
    a.pump();
    a.sent.clear();
    a.process_journals();
    assert!(!a.check_report_journals());
    assert!(a.sent.is_empty());
    super::close(&mut a);
    assert!(a.check_report_journals());
    assert_eq!(a.sent[0].0, "ui.workspace.health");
}

#[cfg(test)]
#[test]
fn refresh_keeps_unfinished_review_and_runs_when_editor_closes() {
    let mut a = tests::payment();
    let before = a.book_generation;
    let review = a.wallets.detail.draft.as_ref().unwrap().review.clone();
    a.sent.clear();
    a.refresh_book(false);
    a.refresh_reads();
    a.pump();
    assert!(a.sent.is_empty());
    assert_eq!(a.book_generation, before);
    assert_eq!(a.wallets.detail.draft.as_ref().unwrap().review, review);
    super::close(&mut a);
    a.pump();
    assert!(a.refreshing_book());
    assert_eq!(a.sent[0].0, "status");
}
