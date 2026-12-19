//! One local request at a time covers the account’s scroll window.
//! No names, descriptors, key identifiers or PSBT bytes are cached here.
use super::{App, Conn, El, INSPECTION, RECENT_LIMIT, Reply, Tab, Tk, signers};
use crate::{
    app::Ticket,
    i18n::{t, tr},
    ui::ic,
    wallets::{payment_identity, signer_view},
};
use rune::row;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const TAG: &str = "wallets.detail.proofs";

#[derive(Default)]
pub(super) struct State {
    preview: Option<bool>,
    first: usize,
    more: bool,
    checked: BTreeMap<String, String>,
    ticket: Option<Ticket>,
    // Only the active local request may add markers to the bounded window.
    requested: BTreeMap<String, String>,
    data: BTreeMap<String, Status>,
}
impl State {
    pub(super) fn shift(&mut self, rows: &[Value], start: usize) {
        let visible = rows
            .iter()
            .filter_map(payment_identity)
            .collect::<BTreeMap<_, _>>();
        self.data
            .retain(|id, status| visible.get(id.as_str()) == Some(&status.txid));
        self.ticket = None;
        self.requested.clear();
        self.preview = None;
        self.first = start;
        self.checked
            .retain(|id, txid| visible.get(id.as_str()) == Some(txid));
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Status {
    txid: String,
    source: String,
    verified: usize,
    required: usize,
}

pub(super) fn poll(a: &mut App, c: &Conn) -> bool {
    let d = &a.wallets.detail;
    if !signers::available(a, c)
        || !matches!(d.tab, Tab::Overview | Tab::Transactions)
        || signers::inline(a)
    {
        return false;
    }
    let preview = d.tab == Tab::Overview;
    if d.proofs.preview == Some(preview) && (d.proofs.ticket.is_some() || !d.proofs.more) {
        return false;
    }
    let Some(rows) = d.txs.ready() else {
        return false;
    };
    let rows = if preview { &d.recent } else { rows };
    // Prioritize the newly visible chunk. If scrolling overtook an
    // outstanding read, also schedule its surviving rows with a fresh ticket.
    let first = if preview {
        0
    } else {
        d.proofs.first.min(rows.len())
    };
    let mut missing = rows[first..]
        .iter()
        .filter_map(payment_identity)
        .filter(|(id, txid)| d.proofs.checked.get(*id) != Some(txid));
    let requested: BTreeMap<_, _> = missing
        .by_ref()
        .take(RECENT_LIMIT)
        .map(|(id, txid)| (id.to_owned(), txid))
        .collect();
    let more = missing.next().is_some()
        || rows[..first]
            .iter()
            .filter_map(payment_identity)
            .any(|(id, txid)| d.proofs.checked.get(id) != Some(&txid));
    let args =
        json!({"action":"statuses","wallet":d.wallet,"rows":requested.keys().collect::<Vec<_>>()});
    let ticket = (!requested.is_empty()).then(|| a.send_ticket(INSPECTION, args, TAG));
    let state = &mut a.wallets.detail.proofs;
    state.preview = Some(preview);
    state.ticket = ticket;
    state.requested = requested;
    state.more = more;
    if !preview {
        state.first = 0;
    }
    true
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let d = &a.wallets.detail;
    if !d.proofs.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    let valid = signers::visible(a)
        && r.error.is_none()
        && r.data["wallet"] == d.wallet
        && r.data["rows"]
            .as_object()
            .is_some_and(|v| v.len() <= RECENT_LIMIT);
    let s = &mut a.wallets.detail.proofs;
    s.ticket = None;
    if valid
        && let Ok(rows) = serde_json::from_value::<BTreeMap<String, Status>>(r.data["rows"].clone())
    {
        s.data.extend(
            rows.into_iter()
                .filter(|(id, status)| s.requested.get(id) == Some(&status.txid)),
        );
        s.checked.append(&mut s.requested);
    } else {
        s.more = false;
    }
    s.requested.clear();
}

/// The row's accessible status and its noninteractive visual marker.
pub(super) fn marker(a: &App, tk: &Tk, record: &Value) -> Option<(String, El)> {
    let d = &a.wallets.detail;
    let signers::Policy::Ready { required, .. } = d.policy else {
        return None;
    };
    if !signers::visible(a) || d.proofs.preview != Some(d.tab == Tab::Overview) {
        return None;
    }
    let (id, txid) = payment_identity(record)?;
    let status = d.proofs.data.get(id)?;
    if status.txid != txid || status.required != required {
        return None;
    }
    let n = status.verified;
    let (source, icon, color) = signer_view::proof_style(tk, &status.source, n, required)?;
    let count = tr(
        "connections:workspace.verifiedCount",
        &[
            ("count", &n.to_string()),
            ("required", &required.to_string()),
        ],
    );
    let label = format!(
        "{} · {} · {count}",
        t("connections:workspace.signatures"),
        t(source)
    );
    Some((
        label.clone(),
        row()
            .gap(tk.r(0.23))
            .center_y()
            .a11y_hidden()
            .help(label)
            .child(ic(icon, tk.r(1.), color)),
    ))
}

pub(super) fn scene(a: &mut App) {
    scene_markers(a, false);
}
pub(super) fn scene_markers(a: &mut App, partial_first: bool) {
    let d = &mut a.wallets.detail;
    d.tab = Tab::Transactions;
    let Some(rows) = d.txs.ready() else {
        return;
    };
    let mut data = BTreeMap::new();
    for (n, (id, txid)) in rows.iter().filter_map(payment_identity).take(4).enumerate() {
        let partial = n == usize::from(!partial_first);
        data.insert(
            id.to_owned(),
            Status {
                txid,
                source: if partial { "psbt" } else { "witness" }.into(),
                verified: if partial { 1 } else { 2 },
                required: 2,
            },
        );
    }
    d.proofs = State {
        preview: Some(false),
        data,
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, inject_ticket, quiet_app},
    };
    #[test]
    fn markers_require_the_same_account_transaction_page_and_policy() {
        for case in [
            "match",
            "hidden",
            "lock",
            "page",
            "replaced",
            "another",
            "threshold",
            "mismatch",
            "incoming",
            "partial",
            "malformed",
            "refresh",
        ] {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.prefs.privacy = Privacy::Normal;
            let txid = "ab".repeat(32);
            let mut record = json!({"id":"row","chain":"bitcoin","asset":"BTC","amountSat":-199,"externalId":txid});
            let (id, ticket) = inject_ticket(&mut a, INSPECTION, TAG);
            let d = &mut a.wallets.detail;
            d.wallet = "w".into();
            d.tab = Tab::Transactions;
            d.generation = a.book_generation;
            d.policy = signers::Policy::Ready {
                required: 2,
                total: 3,
            };
            d.proofs = State {
                preview: Some(false),
                ticket: Some(ticket),
                requested: BTreeMap::from([("row".into(), txid.clone())]),
                ..Default::default()
            };
            let mut payload = json!({"wallet":"w","rows":{"row":{"txid":txid,"source":"witness","verified":2,"required":2}}});
            match case {
                "hidden" => a.prefs.privacy = Privacy::HideAll,
                "lock" => a.locked = true,
                "page" => d.proofs = State::default(),
                "replaced" => a.route = Route("/connections/other".into()),
                "another" => payload["wallet"] = json!("other"),
                "threshold" => payload["rows"]["row"]["required"] = json!(3),
                "mismatch" => record["externalId"] = json!("ff".repeat(32)),
                "incoming" => record["amountSat"] = json!(999),
                "malformed" => payload["rows"]["row"]["verified"] = json!(1),
                "partial" => {
                    payload["rows"]["row"]["verified"] = json!(1);
                    payload["rows"]["row"]["source"] = json!("psbt");
                }
                "refresh" => a.book_generation += 1,
                _ => {}
            }
            answer(&mut a, &id, INSPECTION, payload);
            a.pump();
            assert!(a.read(INSPECTION).is_none());
            assert_eq!(
                marker(&a, &a.tk(), &record).is_some(),
                matches!(case, "match" | "partial"),
                "{case}"
            );
        }
    }
}
