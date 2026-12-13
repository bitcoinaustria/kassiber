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
    a.wallets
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
    let key = if f.batch.importing() {
        "wd-batch-editor"
    } else if f.leaving.is_some() {
        "wd-leave"
    } else if f.scan.is_some() {
        "wd-scan"
    } else if f.exporting {
        "wd-export"
    } else if f.target.is_some() {
        "wd-hardware"
    } else {
        ["wd-compose", "wd-review", "wd-sign", "wd-broadcast"][step]
    };
    let layout = Layout::transaction(a, cx, tk);
    let mut actions = vec![];
    let pending = f.pending.is_some() || f.usb.is_some() || d.queue.pending.is_some();
    let mut content = col().w_full().gap(tk.r(0.9));
    if let Some(error) = &f.error {
        content = content.child(crate::ui::error_line(tk, error));
    }
    if let Some(review) = &f.review {
        let summary = diagram::receipt(a, cx, tk, review, f.graph.as_ref(), f);
        let receipt = diagram::details(a, tk, review, f, summary);
        let side = if pending {
            progress(tk, f)
        } else {
            controls(a, tk, layout, f, review, &mut actions)
        };
        let transient = step == 2 || has_panel(f) || pending;
        let side = if step == 3 && !transient {
            col()
                .w_full()
                .gap(tk.r(0.95))
                .child(
                    ui::card(tk)
                        .padding(tk.r(1.1))
                        .child(diagram::approvals(tk, review, false)),
                )
                .child(side)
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
        content = content.child(progress(tk, f));
    } else {
        fiat::mount(a, tk, layer, f);
        content = content.child(compose::form(a, cx, tk, layout, f, &mut actions));
    }
    Some(
        Page {
            key,
            title: if f.batch.importing() {
                t("connections:draft.batch")
            } else if step == 0
                && let Some(b) = &f.payment.bump
            {
                t(if b.child() {
                    "connections:bump.cpfpTitle"
                } else {
                    "connections:bump.rbfTitle"
                })
            } else {
                t(TITLES[step])
            },
            wallet: &wallet.label,
            network,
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
        .render(tk, layout),
    )
}

fn progress(tk: &Tk, f: &Form) -> El {
    if let Some(job) = &f.usb {
        return job.status(tk);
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
            .child(diagram::approvals(tk, r, false));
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
        exchange::menu(tk, f, &mut items, actions);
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
            actions.push(queue_button(tk));
        }
        let primary = if let Some(fp) = &f.target {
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
            side.child(diagram::approvals(tk, r, true))
        };
        return col()
            .w_full()
            .gap(tk.r(if layout.split { 1.5 } else { 1. }))
            .child(primary)
            .child(external(tk, layout.compact_row(tk)));
    }
    if f.step() != 3 {
        side = side.child(diagram::approvals(tk, r, false));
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
    if a.wallets.detail.queue.saved.is_none() {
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
    if f.step() < 3 {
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
        .on_press(open_export),
    );
    side = side.child(workspace::divider(tk));
    if !f.signing {
        actions.push(
            button(
                tk,
                "wd-draft-finalize",
                Variant::Default,
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &t("connections:draft.finalize"),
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
        f.exporting = true;
        f.slider = slider::State::default();
        f.error = None;
    }
}

fn external(tk: &Tk, compact: bool) -> El {
    let transfer = |id: &str, icon, title, sub| {
        let tile = pro::view::tile(tk, id, icon, &t(title), &t(sub), false);
        if compact {
            tile
        } else {
            tile.w_full().grow(0.)
        }
    };
    let actions = if compact { row() } else { col() };
    col()
        .w_full()
        .gap(tk.r(0.7))
        .child(workspace::heading(
            tk,
            &t("connections:draft.externalTitle"),
        ))
        .child(ui::helper(tk, &t("connections:draft.externalHint")))
        .child(
            actions
                .w_full()
                .gap(tk.r(0.62))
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
                ),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .center_y()
                .gap(tk.r(0.6))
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
                ),
        )
}

fn return_button(tk: &Tk, key: &str) -> El {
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
        assert!(layer.is_empty());
        rune_kit::root(col().w_full().h_full().key("sh-root").child(page), layer)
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
            let mut rt = rune::App::new(rune::AppSpec::new("wallet-payment", size, payment, view))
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
                if step == 3 {
                    let rect = els
                        .iter()
                        .find(|e| e.key.as_deref() == Some("wd-submit-destination"))
                        .unwrap()
                        .rect;
                    assert!(rect[1] > 0. && rect[1] + rect[3] <= size.1 + 1.);
                }
                assert!(!has("wd-confirm"));
                assert_eq!(has("wallet-task-progress"), size.0 >= rt.state.tk().r(57.));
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
