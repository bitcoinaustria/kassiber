//! Resolve a destination from another configured descriptor only on request.
use super::*;
use crate::wallets::{
    account_groups,
    conn::{self, Conn},
};

#[derive(Default)]
pub(super) struct State {
    pub(super) open: Option<u64>,
    pub(super) search: TextEdit,
    pub(super) pending: Option<Lookup>,
    pub(super) checking: Option<u64>,
    pub(super) displayed: bool,
}
pub(super) struct Lookup {
    ticket: Ticket,
    device: Option<usb::Device>,
    row: u64,
    previous: String,
    target: String,
    network: String,
}

fn targets(a: &App) -> Vec<Conn> {
    let Some(source) = super::super::current(a) else {
        return vec![];
    };
    conn::all(a)
        .into_iter()
        .filter(|c| {
            c.id != source.id
                && c.network.is_some()
                && c.network == source.network
                && c.kind == "descriptor"
                && !c.is_backend()
                && !c.is_node()
                && c.chain.as_deref().is_none_or(|v| v == "bitcoin")
                && (c.sync_source.as_deref().is_none_or(str::is_empty)
                    || c.sync_source == c.source_format)
                && !super::super::actions::is_deprecated(a, c)
        })
        .collect()
}

fn choose(a: &mut App, id: u64, target: &str) {
    if !quote::composing(a) {
        return;
    }
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    if f.own.open != Some(id) || f.own.pending.is_some() {
        return;
    }
    let Some(row) = f.payment.payees.iter().find(|r| r.id == id) else {
        return;
    };
    let previous = row.address.text.clone();
    let Some(network) = targets(a)
        .into_iter()
        .find(|c| c.id == target)
        .and_then(|c| c.network)
    else {
        return;
    };
    let ticket = a.send_ticket(pro::POLICY, json!({"wallet":target}), TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.own.open = None;
        f.error = None;
        f.own.pending = Some(Lookup {
            device: None,
            ticket,
            row: id,
            previous,
            target: target.to_owned(),
            network,
        });
    }
}

pub(super) fn consolidate(a: &mut App) {
    let Some(c) = super::super::current(a) else {
        return;
    };
    let Some(network) = c.network else {
        return;
    };
    if a.wallets
        .detail
        .draft
        .as_ref()
        .is_none_or(|f| f.selected.len() < 2)
    {
        return;
    }
    let ticket = a.send_ticket(pro::POLICY, json!({"wallet":c.id}), TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.own.pending = Some(Lookup {
            device: None,
            ticket,
            row: 0,
            previous: String::new(),
            target: c.id,
            network,
        });
    }
}
pub(super) fn matching(dest: &intent::Payee) -> Option<&Value> {
    let own = dest.own.as_ref()?;
    let raw = dest.address.text.trim();
    let normalized = crate::ui::address::ungroup(raw);
    (own["address"] == normalized.as_deref().unwrap_or(raw)).then_some(own)
}

pub(super) fn display(a: &mut App, model: usb::Device) {
    if !quote::composing(a) || !model.can_display() {
        return;
    }
    let Some(f) = &a.wallets.detail.draft else {
        return;
    };
    let Some(id) = f.own.checking else { return };
    let Some(row) = f.payment.payees.iter().find(|r| r.id == id) else {
        return;
    };
    let Some(v) = matching(row) else { return };
    let Some(peer) = targets(a)
        .into_iter()
        .find(|c| v["wallet"] == c.id && c.network.as_deref() == v["network"].as_str())
    else {
        return;
    };
    if f.own.pending.is_some()
        || f.usb.is_some()
        || v["device_display"] != true
        || !receive::valid(v)
    {
        return;
    }
    let previous = row.address.text.clone();
    let args = json!({"wallet":peer.id,"network":v["network"],"index":v["index"],"receive_index":v["index"],"display_address":v["address"]});
    let ticket = a.send_ticket(pro::POLICY, args, TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.error = None;
        f.own.displayed = false;
        f.own.pending = Some(Lookup {
            ticket,
            device: Some(model),
            row: id,
            previous,
            target: peer.id,
            network: peer.network.unwrap_or_default(),
        });
    }
}
pub(super) fn reply(a: &mut App, r: &Reply) -> bool {
    let Some(p) = a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.own.pending.as_ref())
        .filter(|p| p.ticket.answers(a))
    else {
        return false;
    };
    let v = &r.data;
    let consolidate = p.target == a.wallets.detail.wallet;
    let valid = quote::composing(a)
        && r.kind == pro::POLICY
        && r.error.is_none()
        && v["wallet"] == p.target
        && v["network"] == p.network
        && v["branch"] == 0
        && v["inspected"] != true
        && (p.device.is_some() || (v.get("accounts").is_none() && v.get("policy").is_none()))
        && receive::valid(v)
        && (consolidate
            || targets(a)
                .iter()
                .any(|c| c.id == p.target && c.network.as_ref() == Some(&p.network)));
    if let Some(f) = &mut a.wallets.detail.draft
        && let Some(p) = f.own.pending.take()
        && let Some(dest) = f.payment.row(p.row)
        && dest.address.text == p.previous
    {
        if let Some(model) = p.device {
            if valid
                && f.own.checking == Some(p.row)
                && f.usb.is_none()
                && matching(dest).is_some_and(|old| {
                    [
                        "wallet",
                        "network",
                        "address",
                        "branch",
                        "index",
                        "path",
                        "required",
                        "total",
                        "device_display",
                    ]
                    .iter()
                    .all(|key| old[*key] == v[*key])
                })
                && let Some(check) = usb::Receive::from_review(v, model)
            {
                f.usb = Some(usb::Job::start(
                    model,
                    &p.network,
                    usb::Action::Display(check),
                ));
            } else {
                f.error = Some(t("connections:draft.receiveError"));
            }
            return true;
        }
        if valid && let Some(address) = v["address"].as_str() {
            dest.address = TextEdit::new(address);
            dest.validated.clear();
            dest.own = Some(v.clone());
            f.own.open = None;
            f.own.checking = None;
            f.own.displayed = false;
            f.quote = Default::default();
            if consolidate
                && dest.amount.text.is_empty()
                && f.payment.payees.len() == 1
                && f.fiat.is_none()
            {
                f.payment.max = true;
            }
        } else {
            f.error = Some(t("connections:draft.receiveError"));
        }
    }
    true
}

pub(super) fn picker(a: &App, tk: &Tk, f: &Form, id: u64, field: El) -> El {
    let peers = targets(a);
    let Some(dest) = f.payment.payees.iter().find(|p| p.id == id) else {
        return field;
    };
    let network = super::super::current(a)
        .and_then(|c| c.network)
        .or_else(|| {
            Some(
                a.wallets.detail.utxos.ready()?["wallet"]["network"]
                    .as_str()?
                    .to_owned(),
            )
        })
        .unwrap_or_default();
    let raw = dest.address.text.trim();
    let loading = f.own.pending.as_ref().is_some_and(|p| p.row == id);
    let open = f.own.open == Some(id);
    let toggle = crate::ui::icon_button(
        tk,
        &format!("wd-own-{id}"),
        if open { &I::CHEVRON_UP } else { &I::WALLET },
        &t(if loading {
            "connections:draft.loadingAddress"
        } else {
            "connections:draft.ownWallet"
        }),
    )
    .disabled(f.own.pending.is_some())
    .on_press(move |a: &mut App| {
        if quote::composing(a)
            && let Some(f) = &mut a.wallets.detail.draft
            && f.own.pending.is_none()
        {
            f.own = State {
                open: (!open).then_some(id),
                ..Default::default()
            };
        }
    });
    let scan = crate::ui::icon_button(
        tk,
        &format!("wd-scan-address-{id}"),
        &I::SCAN_LINE,
        &t("connections:advanced.scan"),
    )
    .on_press(move |a: &mut App| {
        if quote::composing(a)
            && let Some(f) = &mut a.wallets.detail.draft
            && f.own.pending.is_none()
            && f.payment.row(id).is_some()
        {
            f.own.open = None;
            f.scan = Some(airgap::Scan::start());
            f.scan_recipient = Some(id);
        }
    });
    let field = field.center_y().child(
        row()
            .pr(tk.r(0.4))
            .center_y()
            .child(scan)
            .children((!peers.is_empty() || loading).then_some(toggle)),
    );
    if f.scan_recipient == Some(id)
        && let Some(scan) = &f.scan
    {
        return col()
            .w_full()
            .gap(tk.r(0.5))
            .child(field)
            .child(scan.panel(tk))
            .child(page::return_button(tk, "scan-address-back"));
    }
    if let Some(request) = invoice::panel(tk, f, id, raw, &network) {
        return col().w_full().gap(tk.r(0.4)).child(field).child(request);
    }
    if !open {
        if let Some(v) = matching(dest)
            && let Some(peer) = peers
                .iter()
                .find(|c| v["wallet"] == c.id && v["network"] == network)
        {
            let path = v["path"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} 0 / {}", t("connections:draft.branch"), v["index"]));
            let mut line = row().w_full().center_y().gap(tk.r(0.45)).child(
                text(format!("{} · {path}", peer.label))
                    .font(tk.tsm(500.).mono())
                    .color(tk.muted_fg)
                    .grow(1.)
                    .min_w(0.)
                    .wrap(),
            );
            let check = f.own.checking == Some(id);
            if v["device_display"] == true {
                line = line.child(
                    crate::ui::icon_button(
                        tk,
                        &format!("wd-own-check-{id}"),
                        &I::SHIELD_CHECK,
                        &t("connections:draft.showDevice"),
                    )
                    .disabled(f.own.pending.is_some())
                    .on_press(move |a: &mut App| {
                        if quote::composing(a)
                            && let Some(f) = &mut a.wallets.detail.draft
                            && f.own.pending.is_none()
                        {
                            f.own.checking = (!check).then_some(id);
                            f.own.displayed = false;
                        }
                    }),
                );
            }
            let mut content = col().w_full().gap(tk.r(0.4)).child(field).child(line);
            if check && v["device_display"] == true {
                if loading {
                    return content.child(ui::helper(tk, &t("connections:draft.loadingAddress")));
                }
                let mut devices = row().w_full().flex_wrap().gap(tk.r(0.5));
                for model in [
                    usb::Device::Ledger,
                    usb::Device::BitBox,
                    usb::Device::Trezor,
                ] {
                    if model.can_display() {
                        devices = devices.child(receive::device_button(a, tk, model, false));
                    }
                }
                content = content.child(devices);
                if v["total"] != 1 {
                    content = content.child(ui::helper(tk, &t("connections:draft.usbPrivacy")));
                }
                if f.own.displayed {
                    content = content.child(ui::helper(tk, &t("connections:draft.displayed")));
                }
            }
            return content;
        }
        return field;
    }
    let mut list = ui::card(tk).padding(tk.r(0.4)).gap(tk.r(0.25));
    let query = f.own.search.text.to_lowercase();
    if peers.len() > 5 {
        let label = t("connections:advanced.search");
        list = list.child(
            crate::ui::fields::search_frame(tk)
                .key("wd-find-wallet")
                .w_full()
                .child(
                    rune::text_input(&f.own.search, tk.tsm(500.))
                        .single_line()
                        .grow(1.)
                        .min_w(0.)
                        .key("wd-find-wallet-field")
                        .label(label.clone())
                        .placeholder(label, tk.sidebar_muted_fg)
                        .color(tk.fg)
                        .on_edit_opt(|a: &mut App| {
                            Some(&mut a.wallets.detail.draft.as_mut()?.own.search)
                        }),
                ),
        );
    }
    if !peers.is_empty() {
        list = list.child(
            col()
                .px(tk.r(0.7))
                .pt(tk.r(0.45))
                .child(ui::helper(tk, &t("connections:draft.ownWallet"))),
        );
        let mut found = false;
        for (i, c) in peers.into_iter().enumerate() {
            let label = match account_groups::parent(a, &c.id) {
                Some(group) => {
                    let policy = account_groups::details(a, &c.id).and_then(|d| d.policy());
                    [Some(group.label.clone()), Some(c.label), policy]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ")
                }
                None => c.label,
            };
            if !label.to_lowercase().contains(query.trim()) {
                continue;
            }
            let target = c.id;
            found = true;
            list = list.child(
                page::choice(tk, format!("wd-own-{id}-{i}"), &I::WALLET, &label, &network)
                    .on_press(move |a: &mut App| choose(a, id, &target)),
            );
        }
        if !found {
            list = list.child(ui::helper(tk, &t("connections:advanced.noWallet")));
        }
    }
    col().w_full().gap(tk.r(0.35)).child(field).child(
        col()
            .key(format!("wd-targets-{id}"))
            .w_full()
            .max_h(tk.r(20.))
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .child(list),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket};
    #[test]
    fn destination_is_local_same_network_and_does_not_overwrite_new_edits() {
        for case in ["ok", "edited", "wrong", "change"] {
            let mut a = super::super::page::tests::payment();
            super::super::scene(&mut a, 0);
            let rows = a.reads.get_mut("ui.overview.snapshot").unwrap().data["connections"]
                .as_array_mut()
                .unwrap();
            rows.extend([
                json!({"id":"peer","kind":"descriptor","network":"signet","label":"Peer"}),
                json!({"id":"wrong","kind":"descriptor","network":"test"}),
                json!({"id":"old","kind":"descriptor","network":"signet","deprecated":true}),
            ]);
            assert_eq!(targets(&a).len(), 1);
            let (id, ticket) = inject_ticket(&mut a, pro::POLICY, TAG);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            let dest = &mut f.payment.payees[0];
            dest.address = TextEdit::new(if case == "edited" { "new" } else { "" });
            f.own.pending = Some(Lookup {
                device: None,
                ticket,
                row: 0,
                previous: String::new(),
                target: "peer".into(),
                network: "signet".into(),
            });
            let address = "tb1qru0378clru0378clru0378clru0378clnfp0rf";
            let mut data = json!({"wallet":"peer","address":address,"network":"signet","branch":0,"index":4,"required":1,"total":1});
            if case == "wrong" {
                data["network"] = json!("test");
            }
            if case == "change" {
                data["branch"] = json!(1);
            }
            data["path"] = json!("m/84'/1'/0'/0/4");
            data["device_display"] = json!(true);
            answer(&mut a, &id, pro::POLICY, data.clone());
            a.pump();
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(f.own.pending.is_none());
            assert_eq!(matching(&f.payment.payees[0]).is_some(), case == "ok");
            assert!(f.usb.is_none());
            if case == "ok" {
                assert_eq!(
                    matching(&f.payment.payees[0]).unwrap()["path"],
                    data["path"]
                );
                let (id, ticket) = inject_ticket(&mut a, pro::POLICY, TAG);
                let f = a.wallets.detail.draft.as_mut().unwrap();
                f.own.checking = Some(0);
                f.own.pending = Some(Lookup {
                    ticket,
                    device: Some(usb::Device::Ledger),
                    target: "peer".into(),
                    row: 0,
                    previous: address.into(),
                    network: "signet".into(),
                });
                f.payment.payees[0].address = TextEdit::new("edited");
                answer(&mut a, &id, pro::POLICY, data);
                a.pump();
                let f = a.wallets.detail.draft.as_ref().unwrap();
                assert!(matching(&f.payment.payees[0]).is_none());
                assert!(f.usb.is_none() && f.own.pending.is_none() && !f.own.displayed);
                continue;
            }
            assert_eq!(
                f.payment.payees[0].address.text,
                match case {
                    "ok" => address,
                    "edited" => "new",
                    _ => "",
                }
            );
        }
    }
}
