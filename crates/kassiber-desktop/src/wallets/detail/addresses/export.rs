//! Read a single local snapshot. A signed export retains the exact reviewed
//! bytes until the matching address proof has been verified.
use super::*;
use crate::ui::button::{Size, button};
use crate::wallets::detail;
use std::path::Path;

pub(in crate::wallets::detail) const TAG: &str = "wallets.detail.address_export";

#[derive(Default)]
pub(in crate::wallets::detail) struct State {
    branch: usize,
    from: TextEdit,
    to: TextEdit,
    sign: bool,
    serial: u64,
    ticket: Option<Ticket>,
    error: Option<String>,
    prepared: Option<Prepared>,
    choosing: bool,
}

pub(in crate::wallets::detail) struct Prepared {
    serial: u64,
    name: String,
    bytes: String,
    #[cfg(feature = "pro")]
    pub(in crate::wallets::detail) location: Value,
    #[cfg(feature = "pro")]
    pub(in crate::wallets::detail) message: String,
}

fn range(s: &State) -> Option<(u32, u32)> {
    let first = parse_index(&s.from.text)?;
    let count = parse_index(&s.to.text)?.checked_sub(first)? + 1;
    (count <= 1000).then_some((first, count))
}

fn can_sign(a: &App) -> bool {
    let d = &a.wallets.detail;
    cfg!(feature = "pro")
        && a.prefs.experimental_pro
        && d.watch_script.is_none()
        && !d.taproot
        && matches!(
            d.policy,
            signers::Policy::Ready {
                total: 1,
                required: 1
            }
        )
}

pub(in crate::wallets::detail) fn open(a: &mut App) {
    if !active(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    let s = &mut d.addresses;
    let Some(start) = target(s) else { return };
    let Some(branch) = s
        .pages
        .iter()
        .position(|p| p.page.is_some() && p.start == start)
    else {
        return;
    };
    if s.due.is_some() || s.export.is_some() {
        return;
    }
    d.dialogs += 1;
    s.export = Some(Box::new(State {
        serial: d.dialogs,
        branch,
        from: TextEdit::new(start.to_string()),
        to: TextEdit::new((start + 249).min(LIMIT - 1).to_string()),
        ..Default::default()
    }));
}

fn close(a: &mut App) {
    a.wallets.detail.addresses.export = None;
}

fn request(a: &mut App) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(s) = &d.addresses.export else { return };
    if s.ticket.is_some() || s.prepared.is_some() || (s.sign && !can_sign(a)) {
        return;
    }
    let Some((first, count)) = range(s) else {
        return;
    };
    let args = json!({"wallet":d.wallet,"action":"address_export","address_page":{"branch":s.branch,"index":first,"count":count}});
    let ticket = a.send_ticket(INSPECTION, args, TAG);
    if let Some(s) = &mut a.wallets.detail.addresses.export {
        s.ticket = Some(ticket);
        s.error = None;
    }
}

fn prepare(s: &State, v: &Value, wallet: &str, branch: usize) -> Option<Prepared> {
    let (first, count) = range(s)?;
    if !valid_rows(v, wallet, branch, first, count) {
        return None;
    }
    let last = first + count - 1;
    let branch_name = if branch == 0 { "receive" } else { "change" };
    let bytes = csv(v, count as usize)?;
    #[cfg(feature = "pro")]
    let message = {
        use bitcoin::hashes::{Hash, sha256};
        let hash = sha256::Hash::hash(bytes.as_bytes());
        let network = v["network"].as_str()?;
        format!("Kassiber address CSV | {network} | {branch_name} {first}-{last} | SHA256: {hash}")
    };
    Some(Prepared {
        serial: s.serial,
        name: format!("bitcoin-{branch_name}-{first}-{last}.csv"),
        bytes,
        #[cfg(feature = "pro")]
        location: json!({"branch":branch,"index":first,"address":v["rows"][0]["address"],"network":v["network"]}),
        #[cfg(feature = "pro")]
        message,
    })
}

pub(in crate::wallets::detail) fn reply(a: &mut App, r: &Reply) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(s) = &d.addresses.export else { return };
    if !s.ticket.as_ref().is_some_and(|ticket| ticket.answers(a)) {
        return;
    }
    let valid = r.error.is_none()
        && r.kind == INSPECTION
        && (!s.sign || can_sign(a))
        && d.addresses.pages[s.branch]
            .page
            .as_ref()
            .is_some_and(|p| p["network"] == r.data["network"]);
    let prepared = valid
        .then(|| prepare(s, &r.data, &d.wallet, s.branch))
        .flatten();
    let Some(s) = &mut a.wallets.detail.addresses.export else {
        return;
    };
    s.ticket = None;
    let Some(file) = prepared else {
        s.error = Some(t("connections:explorer.changed"));
        return;
    };
    if s.sign {
        #[cfg(feature = "pro")]
        {
            close(a);
            detail::draft::sign_export(a, file);
        }
    } else {
        s.prepared = Some(file);
    }
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let Some(s) = a.wallets.detail.addresses.export.as_mut() else {
        return false;
    };
    if s.choosing {
        return false;
    }
    let Some(file) = &s.prepared else {
        return false;
    };
    s.choosing = true;
    let serial = file.serial;
    let name = file.name.clone();
    choose(a, tx, serial, name, None);
    true
}

fn write(path: &Path, file: &Prepared, signature: Option<&str>) -> Result<(), &'static str> {
    let mut sidecar = path.as_os_str().to_os_string();
    sidecar.push(".sig");
    let failed = "connections:draft.writeError";
    if signature.is_some() && Path::new(&sidecar).try_exists().unwrap_or(true) {
        return Err(failed);
    }
    detail::write_new(path, file.bytes.as_bytes()).map_err(|_| failed)?;
    if let Some(proof) = signature {
        detail::write_new(Path::new(&sidecar), proof.as_bytes())
            .map_err(|_| "connections:explorer.partial")?;
    }
    Ok(())
}

#[cfg(feature = "pro")]
pub(in crate::wallets::detail) fn save_signed(a: &mut App, tx: &mut Tx) {
    if !active(a) || !can_sign(a) {
        return;
    }
    let Some((file, proof)) = detail::draft::verified_export(a) else {
        return;
    };
    let address = file.location["address"].as_str().unwrap_or_default();
    let signature = detail::draft::signed_message(&file.message, address, proof);
    choose(a, tx, file.serial, file.name.clone(), Some(signature));
}

fn choose(a: &App, tx: &mut Tx, serial: u64, name: String, signature: Option<String>) {
    let token = (a.book_generation, a.wallets.detail.wallet.clone(), serial);
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some(name),
            ..Default::default()
        },
        move |a: &mut App, result, tx: &mut Tx| {
            let d = &a.wallets.detail;
            if !active(a) || token.0 != a.book_generation || token.1 != d.wallet {
                return;
            }
            let file = if signature.is_some() {
                #[cfg(feature = "pro")]
                {
                    detail::draft::verified_export(a)
                        .filter(|_| can_sign(a))
                        .map(|(f, _)| f)
                }
                #[cfg(not(feature = "pro"))]
                {
                    None
                }
            } else {
                d.addresses
                    .export
                    .as_ref()
                    .and_then(|s| s.prepared.as_ref())
            };
            let Some(file) = file.filter(|f| f.serial == token.2) else {
                return;
            };
            let outcome = match result {
                Ok(Some(path)) => Some(write(&path, file, signature.as_deref()).map(|()| path)),
                Ok(None) => None,
                Err(_) => Some(Err("connections:draft.writeError")),
            };
            if signature.is_none() {
                close(a);
            }
            match outcome {
                Some(Ok(path)) => {
                    #[cfg(feature = "pro")]
                    if signature.is_some() {
                        detail::draft::close(a);
                    }
                    use detail::files::{self, Kind};
                    files::saved(
                        a,
                        &path,
                        if signature.is_some() {
                            Kind::SignedAddresses
                        } else {
                            Kind::Addresses
                        },
                    );
                    tx.scroll_into_view_in("app-main", "wd-saved");
                }
                Some(Err(key)) => a.toast(ToastTone::Error, &t(key), None, None),
                None => {}
            }
        },
    );
}

fn state(a: &mut App) -> &mut State {
    a.wallets
        .detail
        .addresses
        .export
        .get_or_insert_with(Default::default)
}

pub(in crate::wallets::detail) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(s) = &a.wallets.detail.addresses.export else {
        return;
    };
    if !active(a) {
        return;
    }
    let title = t("connections:explorer.export");
    let mut body = col()
        .w_full()
        .gap(tk.r(0.9))
        .child(ui::dialog_header(tk, &title, ""));
    let busy = s.ticket.is_some() || s.prepared.is_some();
    let mut buttons = vec![
        button(
            tk,
            "wa-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(close),
    ];
    if busy {
        body = body
            .child(ui::helper(tk, &t("connections:draft.loadingAddress")).key("wa-export-loading"));
    } else {
        let tabs = [
            "connections:explorer.deposit",
            "connections:explorer.change",
        ]
        .into_iter()
        .enumerate()
        .map(|(branch, label)| {
            let tab = crate::ui::segment(
                tk,
                &format!("wa-export-{branch}"),
                t(label),
                s.branch == branch,
            );
            if a.wallets.detail.addresses.pages[branch].page.is_none() {
                tab.disabled(true)
            } else {
                tab.on_press(move |a: &mut App| state(a).branch = branch)
            }
        })
        .collect();
        body = body.child(crate::ui::segmented(tk, tabs));
        let field = |key: &str, label: &str, value: &TextEdit, access: ui::EditFn| {
            let label = t(label);
            col()
                .w(0.)
                .grow(1.)
                .gap(tk.r(0.35))
                .child(ui::label(tk, &label))
                .child(ui::input(tk, key, value, &label, "", access, false))
        };
        body = body.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(field(
                    "wa-from",
                    "connections:explorer.from",
                    &s.from,
                    |a| &mut state(a).from,
                ))
                .child(field("wa-to", "connections:explorer.to", &s.to, |a| {
                    &mut state(a).to
                })),
        );
        if let Some((_, count)) = range(s) {
            body = body.child(ui::helper(
                tk,
                &tr("connections:explorer.count", &[("n", &count.to_string())]),
            ));
        } else {
            body = body.child(crate::ui::error_line(
                tk,
                t("connections:explorer.rangeError"),
            ));
        }
        let sign = t("connections:explorer.sign");
        let supported = can_sign(a);
        let hint = if supported {
            "connections:explorer.signHint"
        } else if matches!(
            a.wallets.detail.policy,
            signers::Policy::Ready { total: 2.., .. }
        ) {
            "connections:explorer.multisig"
        } else {
            "connections:explorer.signRequires"
        };
        body = body
            .child(ui::checkbox_row(
                tk,
                "wa-sign",
                s.sign,
                supported,
                &sign,
                col()
                    .min_w(0.)
                    .grow(1.)
                    .gap(tk.r(0.25))
                    .child(ui::label(tk, &sign))
                    .child(ui::helper(tk, &t(hint))),
                |a| {
                    let s = state(a);
                    s.sign = !s.sign;
                },
            ))
            .child(ui::helper(tk, &t("connections:explorer.disclosure")));
        if let Some(e) = &s.error {
            body = body.child(crate::ui::error_line(tk, e));
        }
        let enabled = range(s).is_some() && (!s.sign || supported);
        let mut b = button(
            tk,
            "wa-continue",
            Variant::Default,
            Size::Sm,
            None,
            &t(if s.sign {
                "common:actions.next"
            } else {
                "common:actions.save"
            }),
            enabled,
        );
        if enabled {
            b = b.on_press(request);
        }
        buttons.push(b);
    }
    body = body.child(
        ui::dialog_footer(tk, buttons)
            .key("wa-export-actions")
            .flex_wrap(),
    );
    ui::dialog(
        a,
        tk,
        layer,
        "wa-export",
        tk.r(29.),
        &title,
        body.key(if busy {
            "wa-export-progress"
        } else {
            "wa-export-options"
        }),
        close,
    );
}

#[cfg(all(test, feature = "pro"))]
pub(in crate::wallets::detail) fn test_export(location: &Value) -> Prepared {
    let v = json!({"wallet":"w","network":"signet","branch":0,"start":12,"rows":[{"index":12,
        "address":location["address"],"outputs":1,"coins":1,"balance_sat":12000}]});
    prepare(
        &State {
            from: TextEdit::new("12"),
            to: TextEdit::new("12"),
            sign: true,
            ..Default::default()
        },
        &v,
        "w",
        0,
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket};

    #[test]
    fn bounded_inclusive_range_and_immutable_csv() {
        let mut a = detail::menu::test_wallet();
        scene(&mut a);
        open(&mut a);
        let mut page = a.wallets.detail.addresses.pages[1].page.clone().unwrap();
        let s = state(&mut a);
        assert_eq!(range(s), Some((0, 250)));
        s.from = TextEdit::new("10");
        for (to, expected) in [
            ("9", None),
            ("10", Some((10, 1))),
            ("1009", Some((10, 1000))),
            ("1010", None),
            ("2147483648", None),
        ] {
            s.to = TextEdit::new(to);
            assert_eq!(range(s), expected);
        }
        s.from = TextEdit::new("0");
        s.to = TextEdit::new("49");
        let file = prepare(s, &page, "w", 1).unwrap();
        assert_eq!(file.name, "bitcoin-change-0-49.csv");
        assert_eq!(file.bytes.lines().count(), 51);
        assert!(prepare(s, &page, "w", 0).is_none());
        page["rows"][3]["balance_sat"] = json!(7);
        #[cfg(feature = "pro")]
        {
            use bitcoin::hashes::{Hash, sha256};
            assert!(
                file.message
                    .ends_with(&sha256::Hash::hash(file.bytes.as_bytes()).to_string())
            );
            assert_ne!(file.message, prepare(s, &page, "w", 1).unwrap().message);
            assert_eq!(file.location["address"], page["rows"][0]["address"]);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&file.name);
        let sig = dir.path().join(format!("{}.sig", file.name));
        std::fs::write(&sig, "existing").unwrap();
        assert!(write(&path, &file, Some("proof")).is_err());
        assert!(!path.exists());
        let signed = dir.path().join("signed.csv");
        write(&signed, &file, Some("proof")).unwrap();
        assert_eq!(std::fs::read(&signed).unwrap(), file.bytes.as_bytes());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("signed.csv.sig")).unwrap(),
            "proof"
        );
        assert!(write(&signed, &file, None).is_err());
    }

    #[test]
    fn cancelled_export_cannot_open_a_picker_after_reopening() {
        let mut a = detail::menu::test_wallet();
        scene(&mut a);
        open(&mut a);
        let data = a.wallets.detail.addresses.pages[0].page.clone().unwrap();
        let (id, ticket) = inject_ticket(&mut a, INSPECTION, TAG);
        state(&mut a).ticket = Some(ticket);
        close(&mut a);
        open(&mut a);
        state(&mut a).to = TextEdit::new("49");
        answer(&mut a, &id, INSPECTION, data);
        a.pump();
        assert!(state(&mut a).prepared.is_none());
        assert!(a.read(INSPECTION).is_none());
        a.wallets.detail.policy = signers::Policy::Ready {
            total: 2,
            required: 2,
        };
        a.prefs.experimental_pro = true;
        assert!(!can_sign(&a));
        state(&mut a).sign = true;
        request(&mut a);
        assert!(state(&mut a).ticket.is_none());
    }

    #[test]
    fn typing_searches_both_lists_without_resetting_the_query() {
        let mut a = detail::menu::test_wallet();
        scene(&mut a);
        let mut tx = Tx::default();
        a.wallets.detail.addresses.input = TextEdit::new("#42");
        search(&mut a);
        a.wallets.detail.addresses.due = Some(Instant::now() - std::time::Duration::from_millis(1));
        assert!(super::super::poll(&mut a, &mut tx));
        assert_eq!(
            a.sent.last().unwrap().1["address_page"],
            json!({"branch":1,"index":42,"count":50})
        );
        assert_eq!(
            a.sent[0].1["address_page"],
            json!({"branch":0,"index":42,"count":50})
        );
        assert_eq!(a.wallets.detail.addresses.input.text, "#42");
        detail::overview::select(&mut a, Tab::Overview);
        super::super::open(&mut a);
        assert_eq!(a.sent.last().unwrap().1["address_page"]["index"], 42);
        a.wallets.detail.addresses.input = TextEdit::default();
        a.wallets.detail.addresses.due = Some(Instant::now() - std::time::Duration::from_millis(1));
        assert!(super::super::poll(&mut a, &mut tx));
        assert_eq!(a.sent.last().unwrap().1["address_page"]["index"], 0);
    }
}
