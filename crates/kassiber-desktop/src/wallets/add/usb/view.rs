//! The search above the hardware catalog and the read card of a device's form.
use super::{
    super::{
        btcpay::form::{input, setup_field, xs},
        picker, setup, st, stm,
    },
    Account, Read, Search, cancel, find, model, pairing, prepare, ready,
    search::State as Now,
    start,
};
use crate::{
    app::App,
    i18n::{t, tr},
    icons as I,
    theme::Tk,
    ui::{
        button::{Size, Variant, button},
        ic,
    },
};
use rune::{Cx, El, col, row, text};

pub fn search_button(a: &App, tk: &Tk) -> El {
    let search = &st(a).usb.search;
    let (key, variant) = match search {
        Search::Idle => ("connections:usb.find", Variant::Default),
        Search::Running(_) => ("connections:usb.searching", Variant::Default),
        // A found device is the next step, not another search.
        Search::Done(found) if !found.is_empty() => ("connections:usb.findAgain", Variant::Outline),
        Search::Done(_) => ("connections:usb.findAgain", Variant::Default),
    };
    let idle = !matches!(search, Search::Running(_));
    let b = button(
        tk,
        "usb-find",
        variant,
        Size::Sm,
        Some(&I::CABLE),
        &t(key),
        idle,
    );
    if idle { b.on_press(find) } else { b }
}

/// The devices of the last search, or that there are none.
pub fn found(a: &App, cx: &Cx<App>, tk: &Tk) -> Option<El> {
    let Search::Done(found) = &st(a).usb.search else {
        return None;
    };
    if found.is_empty() {
        return Some(
            text(t("connections:usb.none"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .role("status")
                .wrap(),
        );
    }
    let mut list = col().w_full().gap(tk.r(0.5));
    for f in found {
        let device = f.model;
        let one = f.count == 1;
        let (key, ink) = match f.state {
            _ if !one => ("connections:usb.state.multiple", tk.warn.text),
            Now::Ready => ("connections:usb.state.ready", tk.good.text),
            Now::Connected => ("connections:usb.state.connected", tk.muted_fg),
            Now::Possible => ("connections:usb.state.possible", tk.muted_fg),
            Now::App => ("connections:usb.state.app", tk.warn.text),
            Now::Busy => ("connections:usb.state.busy", tk.warn.text),
        };
        let status = t(key);
        let mut item = row()
            .key(format!("usb-found-{}", device.source()))
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .padding(tk.r(0.875))
            .radius(tk.r(0.625))
            .border(1., tk.border)
            .border_layout()
            .child(picker::device_art(a, cx, tk, device.source()))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .min_w(0.)
                    .gap(tk.r(0.25))
                    .child(text(device.label()).font(tk.tsm(600.)).color(tk.fg))
                    .child(text(status.clone()).font(tk.txs(450.)).color(ink).wrap()),
            );
        if one {
            item = item
                .role("button")
                .focusable(true)
                .label(format!("{} · {status}", device.label()))
                .hover(tk.row_hover)
                .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                .on_press(move |a: &mut App| picker::open_device(a, device.source()));
        }
        list = list.child(item);
    }
    Some(list)
}

fn card(a: &App, cx: &Cx<App>, tk: &Tk, source: &str, about: El) -> El {
    col()
        .key("usb-card")
        .w_full()
        .gap(tk.r(0.875))
        .padding(tk.r(0.875))
        .radius(tk.r(0.625))
        .border(1., tk.border)
        .border_layout()
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .child(picker::device_art(a, cx, tk, source))
                .child(about.grow(1.).w(0.).min_w(0.)),
        )
}

/// The read card of a form whose device USB can read.
pub fn panel(a: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let device = model(a)?;
    let s = &st(a).usb;
    let about = |title: String, hint: String| {
        col()
            .gap(tk.r(0.25))
            .child(text(title).font(tk.tsm(600.)).color(tk.fg).role("heading"))
            .child(
                text(hint)
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .role("status")
                    .wrap(),
            )
    };
    if !matches!(s.read, Read::Idle) {
        let code = pairing(a);
        let looking = match &s.read {
            Read::Device(job, _) if code.is_none() => job.looking(),
            _ => None,
        };
        let hint = looking.unwrap_or_else(|| {
            t(if code.is_some() {
                "connections:usb.pair"
            } else {
                "connections:usb.wait"
            })
        });
        let mut waiting = about(device.label().into(), hint);
        if let Some(code) = code {
            waiting = waiting.child(
                text(code.to_owned())
                    .font(tk.tlg(600.).mono())
                    .color(tk.fg)
                    .wrap(),
            );
        }
        let card = card(a, cx, tk, device.source(), waiting);
        return Some(
            card.child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(crate::ui::loading(tk.r(1.2), tk.muted_fg))
                    .child(
                        button(
                            tk,
                            "usb-cancel",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("connections:usb.stop"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            cancel(a);
                        }),
                    ),
            ),
        );
    }
    let mut card = card(
        a,
        cx,
        tk,
        device.source(),
        about(t("connections:usb.title"), prepare(device)),
    );
    let name = t("connections:add.descriptor.scriptTypeLabel");
    let options = setup::script_options();
    card = card.child(setup_field(
        tk,
        &name,
        setup::native_select(
            a,
            tk,
            layer,
            "usb-script",
            &name,
            options,
            &s.script,
            true,
            |a: &mut App, v: &str| {
                let s = stm(a);
                s.usb.script = v.to_owned();
                s.select = None;
            },
        ),
        None,
        None,
    ));
    let number = t("connections:usb.accountNumber");
    let valid = Account::new(&s.script, "main", &s.account.text).is_some();
    if s.editing || !valid {
        card = card.child(setup_field(
            tk,
            &number,
            input(
                tk,
                "usb-account",
                &s.account,
                |a| &mut stm(a).usb.account,
                &number,
                None,
                false,
                |_| {},
            ),
            (!valid).then(|| t("connections:usb.accountInvalid")),
            None,
        ));
    }
    let read = button(
        tk,
        "usb-read",
        Variant::Default,
        Size::Sm,
        Some(&I::CABLE),
        &t("connections:usb.read"),
        ready(a),
    );
    let mut line = row().w_full().center_y().gap(tk.r(0.375));
    if !s.editing && valid {
        line = line
            .child(
                text(tr(
                    "connections:usb.account",
                    &[("n", s.account.text.trim())],
                ))
                .font(tk.tsm(400.))
                .color(tk.muted_fg),
            )
            .child(
                button(
                    tk,
                    "usb-account-edit",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t("common:actions.edit"),
                    true,
                )
                .label(format!("{number} · {}", t("common:actions.edit")))
                .on_press(|a: &mut App| stm(a).usb.editing = true),
            );
    }
    card = card.child(line.child(rune::el().grow(1.)).child(if ready(a) {
        read.on_press(start)
    } else {
        read
    }));
    if let Some(error) = &s.error {
        card = card.child(crate::ui::error_line(tk, error.clone()));
    } else if let Some(note) = &s.note {
        card = card.child(xs(tk, note.clone(), tk.muted_fg).role("status"));
    }
    Some(card)
}
