//! Resolve a destination from another configured descriptor only on request.
use super::*;
use crate::wallets::{
    accounts,
    conn::{self, Conn},
};

#[derive(Default)]
pub(super) struct State {
    pub(super) open: Option<u64>,
    pub(super) search: TextEdit,
    pub(super) pending: Option<Lookup>,
}
pub(super) struct Lookup {
    ticket: Ticket,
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
            ticket,
            row: 0,
            previous: String::new(),
            target: c.id,
            network,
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
        && v.get("accounts").is_none()
        && v.get("policy").is_none()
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
        if valid && let Some(address) = v["address"].as_str() {
            dest.address = TextEdit::new(address);
            dest.validated.clear();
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
    if let Some(request) = invoice::panel(tk, f, id, raw, &network) {
        return col().w_full().gap(tk.r(0.4)).child(field).child(request);
    }
    if !open {
        return field;
    }
    let mut list = ui::card(tk).padding(tk.r(0.4)).gap(tk.r(0.25));
    let query = f.own.search.text.to_lowercase();
    if peers.len() > 5 {
        let label = t("connections:advanced.search");
        list = list.child(
            ui::field_frame(tk, "wd-find-wallet")
                .h(tk.r(2.25))
                .center_y()
                .pl(tk.r(0.75))
                .child(crate::ui::ic(&I::SEARCH, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(
                    rune::text_input(&f.own.search, tk.tsm(450.))
                        .single_line()
                        .pl(tk.r(0.5))
                        .pr(tk.r(0.75))
                        .grow(1.)
                        .min_w(0.)
                        .key("wd-find-wallet-field")
                        .label(label.clone())
                        .placeholder(label, tk.muted_fg)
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
            let label = match accounts::parent(a, &c.id) {
                Some((group, account)) => {
                    format!("{} · {} · {}", group.label, c.label, account.policy())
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
            answer(&mut a, &id, pro::POLICY, data);
            a.pump();
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(f.own.pending.is_none());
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
