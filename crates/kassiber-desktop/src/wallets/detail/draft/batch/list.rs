//! Bound rendering and text controls to one page, even for thousands of outputs.
use super::*;
use crate::ui::{button::icon_button, ic};

pub(super) fn summary(tk: &Tk, p: &Payee, index: usize, btc: bool) -> El {
    let raw = p.address.text.trim();
    let dest = address::ungroup(raw).unwrap_or_else(|| raw.to_owned());
    let mut name = col().min_w(0.).w(0.).grow(1.).gap(tk.r(0.13));
    let label = p.label.text.trim();
    if !label.is_empty() {
        name = name.child(
            text(label.to_owned())
                .font(tk.tsm(550.))
                .color(tk.fg)
                .truncate()
                .w_full(),
        );
    }
    let display = if dest.is_empty() {
        t("connections:draft.recipient")
    } else {
        address::short(&dest)
    };
    name = name.child(
        text(display)
            .font(tk.txs(450.).mono())
            .color(tk.muted_fg)
            .truncate()
            .w_full(),
    );
    let value = intent::amount(&p.amount.text, btc).map_or_else(|| "—".into(), sats);
    row()
        .w_full()
        .gap(tk.r(0.48))
        .center_y()
        .py(tk.r(0.36))
        .help(address::grouped(&dest))
        .child(
            text(format!("#{}", index + 1))
                .font(tk.txs(450.).mono())
                .color(tk.muted_fg),
        )
        .child(name)
        .child(text(value).font(tk.tsm(550.).mono()).color(tk.fg))
}

fn navigate(a: &mut App, upload: bool, page: usize) {
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.fiat.is_some() {
        return;
    }
    if upload {
        if let Some(u) = &mut f.batch.upload {
            u.page = page;
        }
    } else {
        f.batch.page = page;
        f.batch.editing = None;
    }
}

pub(super) fn pager(tk: &Tk, page: usize, len: usize, upload: bool) -> El {
    if len <= PAGE {
        return rune::el();
    }
    let last = (len - 1) / PAGE;
    let page = page.min(last);
    let mut nav = row().center_y().gap(tk.r(0.28));
    for (prev, icon, label) in [
        (true, &I::CHEVRON_LEFT, "common:actions.back"),
        (false, &I::CHEVRON_RIGHT, "common:actions.next"),
    ] {
        if !prev {
            nav = nav.child(
                text(format!("{} / {}", page + 1, last + 1))
                    .font(tk.txs(500.).mono())
                    .color(tk.muted_fg),
            );
        }
        let mut b = icon_button(
            tk,
            format!("wd-batch-page-{prev}"),
            Variant::Ghost,
            tk.r(1.85),
            icon,
            tk.r(1.),
            t(label),
        );
        let dest = if prev {
            page.checked_sub(1)
        } else {
            (page < last).then_some(page + 1)
        };
        if let Some(dest) = dest {
            b = b.on_press(move |a: &mut App| navigate(a, upload, dest));
        } else {
            b = b.disabled(true).focusable(false).opacity(0.4);
        }
        nav = nav.child(b);
    }
    nav
}

pub(in crate::wallets::detail::draft) struct Window {
    pub indices: Vec<usize>,
    matches: usize,
    page: usize,
}

pub(in crate::wallets::detail::draft) fn window(f: &Form, len: usize) -> Window {
    let query = f.batch.search.text.trim().to_lowercase();
    let page = f.batch.page.min(len.saturating_sub(1) / PAGE);
    if query.is_empty() {
        return Window {
            indices: if f.review.is_some() {
                (0..len).collect()
            } else {
                (page * PAGE..((page + 1) * PAGE).min(len)).collect()
            },
            matches: len,
            page,
        };
    }
    if let Some(number) = query
        .strip_prefix('#')
        .and_then(|v| v.parse::<usize>().ok())
    {
        let index = number.checked_sub(1).filter(|i| *i < len);
        return Window {
            indices: index.into_iter().collect(),
            matches: usize::from(index.is_some()),
            page: 0,
        };
    }
    let raw = query.split_whitespace().collect::<String>();
    let matching = f
        .payment
        .payees
        .iter()
        .enumerate()
        .take(len)
        .filter_map(|(i, r)| {
            let found = r.label.text.to_lowercase().contains(&query)
                || r.address.text.to_ascii_lowercase().contains(&raw)
                || r.amount.text.contains(&raw);
            found.then_some(i)
        })
        .collect::<Vec<_>>();
    let matches = matching.len();
    let page = page.min(matches.saturating_sub(1) / PAGE);
    Window {
        indices: if f.review.is_some() {
            matching
        } else {
            matching.into_iter().skip(page * PAGE).take(PAGE).collect()
        },
        matches,
        page,
    }
}

pub(in crate::wallets::detail::draft) fn controls(tk: &Tk, f: &Form, w: &Window, len: usize) -> El {
    let mut controls = col().w_full().gap(tk.r(0.42));
    if len <= PAGE && f.batch.search.text.is_empty() {
        return controls;
    }
    let label = t("connections:draft.batchSearch");
    let search = ui::field_frame(tk, "wd-batch-search")
        .w_full()
        .h(tk.r(2.25))
        .center_y()
        .px(tk.r(0.75))
        .gap(tk.r(0.55))
        .child(ic(&I::SEARCH, tk.r(1.), tk.muted_fg))
        .child(
            rune::text_input(&f.batch.search, tk.tsm(450.))
                .single_line()
                .key("wd-batch-search-field")
                .min_w(0.)
                .grow(1.)
                .color(tk.fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .label(label.clone())
                .placeholder(label, tk.muted_fg)
                .on_edit_opt(|a: &mut App| Some(&mut a.wallets.detail.draft.as_mut()?.batch.search))
                .on_input_change(|a: &mut App, _| {
                    if let Some(f) = &mut a.wallets.detail.draft {
                        f.batch.page = 0;
                        f.batch.editing = None;
                    }
                }),
        );
    controls = controls.child(
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(search.w(0.).min_w(0.).grow(1.))
            .children(
                f.review
                    .is_none()
                    .then(|| pager(tk, w.page, w.matches, false)),
            ),
    );
    if !f.batch.search.text.is_empty() {
        let n = |v| crate::format::count_in(v, crate::i18n::lang());
        let matches = tr(
            "connections:draft.filtered",
            &[("matched", &n(w.matches)), ("total", &n(len))],
        );
        controls = controls.child(ui::helper(tk, &matches));
    }
    controls
}

fn export(a: &mut App, tx: &mut Tx) {
    if !quote::composing(a) {
        return;
    }
    let generation = a.book_generation;
    let wallet = a.wallets.detail.wallet.clone();
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    let serial = f.serial;
    let Some(bytes) = csv(&f.payment) else {
        f.error = Some(t("connections:draft.csvIncomplete"));
        return;
    };
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some("recipients.csv".into()),
            ..Default::default()
        },
        move |a: &mut App, result, _| {
            if generation != a.book_generation
                || a.wallets.detail.wallet != wallet
                || !quote::composing(a)
            {
                return;
            }
            let Some(f) = &mut a.wallets.detail.draft else {
                return;
            };
            if f.serial != serial
                || f.fiat.is_some()
                || f.payment.max
                || csv(&f.payment).as_ref() != Some(&bytes)
            {
                return;
            }
            match result {
                Ok(None) => {}
                Ok(Some(ref path)) if write_new(path, &bytes).is_ok() => a.toast(
                    ToastTone::Success,
                    &t("connections:draft.saved"),
                    None,
                    None,
                ),
                _ => f.error = Some(t("connections:draft.csvWriteError")),
            }
        },
    );
}

pub(in crate::wallets::detail::draft) fn compose_list(a: &App, tk: &Tk, f: &Form) -> El {
    let mut pane = col().w_full().gap(tk.r(0.35));
    let len = f.payment.payees.len();
    let view = window(f, len);
    if f.fiat.is_none() {
        let total = quote::subtotal(f).map(sats).unwrap_or_else(|| "—".into());
        pane = pane.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .py(tk.r(0.35))
                .child(ic(&I::ARROW_UP_RIGHT, tk.r(1.15), tk.chart_btc))
                .child(workspace::heading(tk, &count(len)).w(0.).grow(1.))
                .child(
                    text(total)
                        .key("wd-batch-subtotal")
                        .font(tk.tbase(600.).mono())
                        .color(tk.fg),
                ),
        );
        if len > PAGE || !f.batch.search.text.is_empty() {
            pane = pane.child(controls(tk, f, &view, len));
        }
    }
    let mut active = None;
    for i in view.indices {
        let p = &f.payment.payees[i];
        let id = p.id;
        let editing = f.batch.editing == Some(id);
        let mut item = col().w_full().key(format!("output:payee-{i}"));
        if editing {
            item = item.child(compose::payee(a, tk, f, p, i));
            if f.fiat.is_none() {
                item = item.child(
                    row().w_full().justify_end().py(tk.r(0.3)).child(
                        button(
                            tk,
                            "wd-batch-finish",
                            Variant::Outline,
                            Size::Xs,
                            Some(&I::CHECK),
                            &t("connections:draft.finishRow"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            if let Some(f) = &mut a.wallets.detail.draft {
                                f.batch.editing = None;
                            }
                        }),
                    ),
                );
            }
            active = Some(item);
            continue;
        } else if f.fiat.is_none() {
            let name = format!(
                "{} {} · {}",
                t("connections:draft.payTo"),
                i + 1,
                address::grouped(&p.address.text)
            );
            item = item.child(
                row()
                    .key(format!("wd-batch-edit-{id}"))
                    .role("button")
                    .focusable(true)
                    .label(name)
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.55))
                    .px(tk.r(0.35))
                    .hover(tk.accent)
                    .radius(tk.r(0.35))
                    .child(summary(tk, p, i, f.payment.btc).grow(1.).w(0.))
                    .child(ic(&I::PENCIL, tk.r(0.9), tk.muted_fg))
                    .on_press(move |a: &mut App, tx: &mut Tx| {
                        if quote::composing(a)
                            && let Some(f) = &mut a.wallets.detail.draft
                            && f.fiat.is_none()
                            && f.payment.payees.get(i).is_some_and(|p| p.id == id)
                        {
                            f.batch.focus(i, id);
                            tx.scroll_into_view(format!("wd-payee-{id}"));
                        }
                    }),
            );
        } else {
            continue;
        }
        pane = pane.child(workspace::divider(tk)).child(item);
    }
    // Anchor the edited output above paging and filters, even while choosing a rate.
    if let Some(item) = active {
        if f.fiat.is_some() {
            return item;
        }
        return col().w_full().gap(tk.r(0.65)).child(item).child(pane);
    }
    pane
}

pub(in crate::wallets::detail::draft) fn export_button(tk: &Tk) -> El {
    button(
        tk,
        "wd-batch-export",
        Variant::Ghost,
        Size::Xs,
        Some(&I::FILE_DOWN),
        "CSV",
        true,
    )
    .help(t("connections:draft.exportRows"))
    .on_press(export)
}
