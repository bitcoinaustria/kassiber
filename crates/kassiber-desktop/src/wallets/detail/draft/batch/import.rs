use super::*;
use crate::ui::{segment, segmented};

pub(super) struct Upload {
    serial: u64,
    text: TextEdit,
    raw: Option<String>,
    ready: Option<Result<Imported, Fault>>,
    // Computed once per source or unit change, never during rendering.
    combined: Option<Result<u64, Fault>>,
    pub(super) replace: bool,
    pub(super) btc: bool,
    pub(super) page: usize,
}

fn active(a: &mut App) -> Option<&mut Upload> {
    if !payment_scope(a) || !payment_active(a) {
        return None;
    }
    a.wallets.detail.draft.as_mut()?.batch.upload.as_mut()
}

pub(in crate::wallets::detail::draft) fn scene(f: &mut Form, importing: bool) {
    use bitcoin::{Address, Network, ScriptBuf, WPubkeyHash, hashes::Hash};
    use std::fmt::Write;
    let mut data = "address,amount_sat,label\n".to_string();
    for i in 1..=128u8 {
        let script = ScriptBuf::new_p2wpkh(&WPubkeyHash::from_byte_array([i; 20]));
        let addr = Address::from_script(&script, Network::Signet).unwrap();
        writeln!(data, "{addr},{},INV-{i:04}", 880 + u32::from(i) * 4).unwrap();
    }
    let list = parse(&data, false, Network::Signet).unwrap();
    if importing {
        f.payment = intent::Payment::default();
        f.batch.upload = Some(Upload {
            serial: 1,
            raw: Some(data),
            ready: Some(Ok(list)),
            text: TextEdit::default(),
            page: 0,
            btc: false,
            combined: None,
            replace: false,
        });
    } else {
        f.payment.replace_rows(list.rows);
        f.batch.table = true;
    }
}

pub(in crate::wallets::detail::draft) fn begin(a: &mut App, tx: &mut Tx) {
    if !quote::composing(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.fiat.is_some() || f.payment.max {
        return;
    }
    f.batch.next_upload += 1;
    f.batch.upload = Some(Upload {
        serial: f.batch.next_upload,
        text: TextEdit::default(),
        raw: None,
        ready: None,
        combined: None,
        replace: false,
        btc: f.payment.btc,
        page: 0,
    });
    f.quote = quote::Quote::default();
    f.error = None;
    tx.focus("wd-batch-data", false);
}

pub(in crate::wallets::detail::draft) fn back(a: &mut App) -> bool {
    a.wallets
        .detail
        .draft
        .as_mut()
        .is_some_and(|f| f.batch.upload.take().is_some())
}

fn has_rows(p: &intent::Payment) -> bool {
    p.payees.len() > 1
        || p.payees.iter().any(|r| {
            [&r.address, &r.amount, &r.label]
                .iter()
                .any(|v| !v.text.trim().is_empty())
        })
}

fn check(a: &mut App) {
    let wallet_network = network(a);
    if !payment_scope(a) || !payment_active(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    let Some(upload) = &mut f.batch.upload else {
        return;
    };
    let text = upload.raw.as_deref().unwrap_or(&upload.text.text);
    upload.page = 0;
    upload.combined = None;
    upload.replace = false;
    upload.ready = Some(if let Some(wallet_network) = wallet_network {
        let parsed = parse(text, upload.btc, wallet_network);
        if let Ok(rows) = &parsed
            && has_rows(&f.payment)
        {
            upload.combined = Some(combined_total(&f.payment, rows, wallet_network));
        }
        parsed
    } else {
        Err(Fault {
            key: "connections:draft.stale",
            row: 0,
        })
    });
}

pub(super) fn stage(a: &mut App, content: Option<String>) {
    let Some(upload) = active(a) else {
        return;
    };
    upload.text = TextEdit::default();
    if let Some(data) = content.filter(|d| d.len() <= MAX_FILE) {
        upload.raw = Some(data);
        check(a);
    } else {
        upload.raw = None;
        upload.ready = Some(Err(Fault {
            key: "connections:draft.csvSize",
            row: 0,
        }));
    }
}

fn pick(a: &mut App, tx: &mut Tx) {
    let generation = a.book_generation;
    let wallet = a.wallets.detail.wallet.clone();
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    let Some(up) = &f.batch.upload else {
        return;
    };
    let token = (f.serial, up.serial);
    tx.open_file(
        rune::FileDialogOptions::default(),
        move |a: &mut App, result, _| {
            if generation != a.book_generation
                || a.wallets.detail.wallet != wallet
                || !payment_scope(a)
                || !payment_active(a)
                || a.wallets
                    .detail
                    .draft
                    .as_ref()
                    .and_then(|f| Some((f.serial, f.batch.upload.as_ref()?.serial)))
                    != Some(token)
            {
                return;
            }
            match result {
                Ok(Some(path)) => stage(
                    a,
                    pro::read_file(&path, MAX_FILE as u64).and_then(|v| String::from_utf8(v).ok()),
                ),
                Ok(None) => {}
                Err(_) => stage(a, None),
            }
        },
    );
}

pub(super) fn apply(a: &mut App) {
    if !payment_scope(a) || !payment_active(a) {
        return;
    }
    let Some(wallet_network) = network(a) else {
        return;
    };
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.pending.is_some() || f.review.is_some() || f.fiat.is_some() {
        return;
    }
    let Some(upload) = &mut f.batch.upload else {
        return;
    };
    let Some(Ok(list)) = &upload.ready else {
        return;
    };
    let append = !upload.replace && has_rows(&f.payment);
    if append {
        let Some(Ok(expected)) = upload.combined else {
            return;
        };
        if combined_total(&f.payment, list, wallet_network).ok() != Some(expected)
            || !f.payment.switch(upload.btc)
        {
            return;
        }
    }
    let Some(Ok(list)) = upload.ready.take() else {
        return;
    };
    f.payment.btc = upload.btc;
    let mut rows = if append {
        std::mem::take(&mut f.payment.payees)
    } else {
        Vec::new()
    };
    rows.extend(list.rows);
    f.payment.replace_rows(rows);
    f.batch.upload = None;
    f.batch.table = true;
    f.batch.reset_page();
    f.error = None;
    f.quote = quote::Quote::default();
}

pub(in crate::wallets::detail::draft) fn import_view(
    _a: &App,
    tk: &Tk,
    f: &Form,
    layout: workspace::Layout,
    buttons: &mut Vec<El>,
) -> El {
    let Some(upload) = &f.batch.upload else {
        return rune::el();
    };
    let valid = upload.ready.as_ref().and_then(|x| x.as_ref().ok());
    let modes = segmented(
        tk,
        [false, true]
            .into_iter()
            .map(|btc| {
                let unit = if btc { "BTC" } else { "sat" };
                segment(
                    tk,
                    &format!("wd-batch-{unit}"),
                    unit.to_owned(),
                    upload.btc == btc,
                )
                .on_press(move |a: &mut App| {
                    if let Some(upload) = active(a) {
                        upload.btc = btc;
                        if upload.raw.is_some() || !upload.text.text.trim().is_empty() {
                            check(a);
                        }
                    }
                })
            })
            .collect(),
    );
    let mut entry = ui::card(tk)
        .padding(tk.r(1.05))
        .gap(tk.r(0.85))
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(tk.r(0.4))
                .flex_wrap()
                .child(crate::ui::ic(&I::FILE_UP, tk.r(1.12), tk.chart_btc))
                .child(
                    workspace::heading(tk, &t("connections:draft.csvRows"))
                        .w(0.)
                        .grow(1.),
                )
                .child(modes),
        )
        .child(ui::helper(tk, &t("connections:draft.csvGuide")));
    if upload.raw.is_some() {
        entry = entry.child(
            row().w_full().child(
                button(
                    tk,
                    "wd-paste-again",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::CLIPBOARD_LIST),
                    &t("connections:draft.pasteAgain"),
                    true,
                )
                .on_press(|a: &mut App, tx: &mut Tx| {
                    if let Some(u) = active(a) {
                        u.raw = None;
                        u.ready = None;
                        u.page = 0;
                        tx.focus("wd-batch-data", false);
                    }
                }),
            ),
        );
    } else {
        let field = rune::text_input(&upload.text, tk.tsm(450.).mono())
            .key("wd-batch-data")
            .w_full()
            .min_h(tk.r(10.))
            .wrap()
            .padding(tk.r(0.75))
            .color(tk.fg)
            .caret(tk.fg, tk.primary.alpha(0.3))
            .label(t("connections:draft.csvRows"))
            .placeholder(
                format!(
                    "address,amount_{},label",
                    if upload.btc { "btc" } else { "sat" }
                ),
                tk.muted_fg,
            )
            .on_edit_opt(|a: &mut App| Some(&mut active(a)?.text))
            .on_input_paste(|a: &mut App, data, _| {
                let s = data.text();
                if s.contains(['\n', '\r', '\t', ',', ';']) || s.len() > 4096 {
                    stage(a, (s.len() <= MAX_FILE).then(|| s.to_owned()));
                    return true;
                }
                false
            })
            .on_input_change(|a: &mut App, _| {
                if let Some(u) = active(a)
                    && u.raw.is_none()
                {
                    u.ready = None;
                    crate::ui::address::normalize_list(&mut u.text);
                }
            })
            .replace_ranges(address::list_ranges(&upload.text.text));
        entry = entry.child(
            ui::field_frame(tk, "wd-paste-frame")
                .clip_rounded(tk.r(0.4))
                .child(
                    col()
                        .w_full()
                        .key("wd-paste-scroll")
                        .max_h(tk.r(15.))
                        .scroll(rune::ScrollSpec {
                            stick_bottom: false,
                        })
                        .child(field),
                ),
        );
    }
    let mut source = row().w_full().center_y().flex_wrap().gap(tk.r(0.7)).child(
        button(
            tk,
            "wd-batch-file",
            Variant::Outline,
            Size::Sm,
            Some(&I::FILE_UP),
            &t("connections:draft.csvFile"),
            true,
        )
        .on_press(pick),
    );
    if upload.raw.is_none() && !upload.text.text.trim().is_empty() {
        source = source.child(
            button(
                tk,
                "wd-batch-check",
                Variant::Default,
                Size::Sm,
                None,
                &t("connections:draft.csvCheck"),
                true,
            )
            .on_press(check),
        );
    }
    entry = entry
        .child(source)
        .child(ui::helper(tk, &t("connections:draft.csvLabels")));
    let mut preview = ui::card(tk).padding(tk.r(1.05)).gap(tk.r(0.65));
    let mut enabled = valid.is_some();
    let mut apply_key = "connections:draft.csvApply";
    if let Some(rows) = valid {
        preview = preview.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .flex_wrap()
                .child(crate::ui::ic(&I::CHECK, tk.r(1.12), tk.good.text))
                .child(
                    workspace::heading(tk, &count(rows.rows.len()))
                        .w(0.)
                        .grow(1.),
                )
                .child(
                    text(sats(rows.total))
                        .font(tk.tbase(600.).mono())
                        .color(tk.fg),
                ),
        );
        let page = upload.page.min((rows.rows.len() - 1) / PAGE);
        for (i, p) in rows.rows.iter().enumerate().skip(page * PAGE).take(PAGE) {
            preview = preview
                .child(workspace::divider(tk))
                .child(list::summary(tk, p, i, upload.btc));
        }
        preview = preview.child(list::pager(tk, page, rows.rows.len(), true));
        if let Some(merged) = &upload.combined {
            entry = entry.child(workspace::divider(tk)).child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.45))
                    .flex_wrap()
                    .child(
                        text(count(f.payment.payees.len()))
                            .font(tk.tsm(500.))
                            .color(tk.fg)
                            .grow(1.),
                    )
                    .child(segmented(
                        tk,
                        [false, true]
                            .into_iter()
                            .map(|replace| {
                                let label = if replace {
                                    "connections:draft.csvOverwrite"
                                } else {
                                    "connections:draft.csvAppend"
                                };
                                segment(
                                    tk,
                                    if replace {
                                        "wd-batch-overwrite"
                                    } else {
                                        "wd-batch-append"
                                    },
                                    t(label),
                                    upload.replace == replace,
                                )
                                .on_press(move |a: &mut App| {
                                    if let Some(u) = active(a) {
                                        u.replace = replace;
                                    }
                                })
                            })
                            .collect(),
                    )),
            );
            if upload.replace {
                apply_key = "connections:draft.csvOverwrite";
                entry = entry.child(
                    text(t("connections:draft.csvReplace"))
                        .font(tk.tsm(500.))
                        .color(tk.warn.text)
                        .wrap()
                        .w_full(),
                );
            } else {
                apply_key = "connections:draft.csvAppend";
                match merged {
                    Ok(total) => {
                        entry = entry.child(ui::detail_row(
                            tk,
                            &count(rows.rows.len() + f.payment.payees.len()),
                            &sats(*total),
                            ui::Val::Number,
                            None,
                        ))
                    }
                    Err(error) => {
                        enabled = false;
                        entry = entry.child(crate::ui::error_line(tk, error.message()));
                    }
                }
            }
        }
    } else if let Some(Err(problem)) = &upload.ready {
        preview = preview.child(crate::ui::error_line(tk, problem.message()));
    } else {
        preview = preview
            .child(workspace::heading(tk, &t("connections:draft.csvExample")))
            .child(workspace::divider(tk));
        for (addr, value, name) in [
            ("… 7xr4 he03", 42500, "INV-001"),
            ("… w63c rr5j", 81900, "INV-002"),
            ("… 0fs7 s4rc", 15000, "INV-003"),
        ] {
            let display = if upload.btc {
                format!("{} BTC", intent::btc(value))
            } else {
                sats(value)
            };
            preview = preview.child(
                row()
                    .w_full()
                    .gap(tk.r(0.55))
                    .center_y()
                    .flex_wrap()
                    .child(text(addr).font(tk.txs(500.).mono()).color(tk.muted_fg))
                    .child(
                        text(display)
                            .font(tk.tsm(550.).mono())
                            .color(tk.fg)
                            .grow(1.),
                    )
                    .child(text(name).font(tk.txs(500.)).color(tk.muted_fg)),
            );
        }
        preview = preview
            .child(workspace::divider(tk))
            .child(ui::helper(tk, &t("connections:draft.csvPreview")));
    }
    buttons.push(
        button(
            tk,
            "wd-batch-back",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.back"),
            true,
        )
        .on_press(|a: &mut App| {
            back(a);
        }),
    );
    let mut apply_btn = button(
        tk,
        "wd-batch-apply",
        Variant::Default,
        Size::Sm,
        Some(&I::CHECK),
        &t(apply_key),
        enabled,
    );
    if enabled {
        apply_btn = apply_btn.on_press(apply);
    }
    buttons.push(apply_btn);
    layout.columns(tk, entry, preview)
}
