//! Only an explicit single selection can spend an unconfirmed coin. The
//! wallet snapshot provides a lookup key, never authorization or a fee.
use super::super::{State, Tab};
use super::*;

#[derive(PartialEq, Eq)]
pub(super) struct Selection {
    wallet: String,
    row: String,
    point: bitcoin::OutPoint,
    amount: u64,
}

pub(in crate::wallets::detail) fn candidate(r: &Value) -> bool {
    r["confirmation_status"] == "mempool"
        && r["asset"] == "BTC"
        && r["confirmations"] == 0
        && r["transaction_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        && r["amount_sat"].as_u64().is_some_and(|n| n > 0)
        && r["outpoint"]
            .as_str()
            .and_then(|op| op.parse::<bitcoin::OutPoint>().ok())
            .is_some_and(|point| point.txid.to_string() == r["txid"] && point.vout == r["vout"])
}

fn coins(d: &State) -> impl Iterator<Item = &Value> {
    d.utxos
        .ready()
        .and_then(|v| v["utxos"].as_array())
        .into_iter()
        .flatten()
        .chain(&d.pages.extra)
}

pub(in crate::wallets::detail) fn selected(d: &State) -> bool {
    d.selected.len() == 1
        && coins(d).any(|r| {
            r["confirmation_status"] == "mempool"
                && r["outpoint"]
                    .as_str()
                    .is_some_and(|p| d.selected.contains_key(p))
        })
}

impl Selection {
    fn current(a: &App) -> Option<Self> {
        let d = &a.wallets.detail;
        if !payment_scope(a)
            || d.tab != Tab::Coins
            || d.draft.is_some()
            || d.selected.len() != 1
            || !d.utxos.ready().is_some_and(available)
            || !super::super::current(a).is_some_and(|c| super::super::overview::eligible(a, &c))
        {
            return None;
        }
        let (op, amount) = d.selected.first_key_value()?;
        let r = coins(d).find(|r| r["outpoint"] == op.as_str())?;
        if !candidate(r) || r["amount_sat"] != *amount || d.queue.blocked(op) {
            return None;
        }
        Some(Self {
            wallet: d.wallet.clone(),
            row: r["transaction_id"].as_str()?.to_owned(),
            point: op.parse().ok()?,
            amount: *amount,
        })
    }

    fn source(&self) -> Value {
        json!({"row":self.row,"txid":self.point.txid.to_string()})
    }

    pub(super) fn finish(self, a: &mut App, r: &Reply) {
        if Self::current(a).as_ref() != Some(&self) {
            return;
        }
        let data = &r.data;
        if r.kind == KIND
            && r.error.is_none()
            && data["wallet"] == self.wallet
            && data["fee_bump"] == self.source()
            && data.get("review_id").is_none()
            && data.get("psbt").is_none()
            && data["outputs"]
                .as_array()
                .and_then(|v| v.iter().find(|coin| coin["vout"] == self.point.vout))
                .is_some_and(|coin| {
                    coin["amount_sat"] == self.amount && coin.get("reserved_by").is_none()
                })
            && accelerate::open(a, data, Some(self.point.vout))
        {
            a.wallets.detail.selected.clear();
        } else {
            a.toast(
                ToastTone::Warning,
                &t("connections:bump.unavailable"),
                None,
                None,
            );
        }
    }
}

pub(super) fn start(a: &mut App) {
    if let Some(selection) = Selection::current(a) {
        let ticket = a.send_ticket(KIND, json!({"fee_bump":selection.source()}), TAG);
        a.wallets.detail.queue.pending = Some((ticket, queue::Action::Spend(selection)));
    }
}

pub(super) fn confirmed_selection(d: &State) -> bool {
    let mut found = 0;
    for coin in coins(d) {
        if let Some(amount) = coin["outpoint"].as_str().and_then(|op| d.selected.get(op)) {
            if coin["asset"] != "BTC"
                || coin["confirmation_status"] != "confirmed"
                || coin["amount_sat"] != *amount
            {
                return false;
            }
            found += 1;
        }
    }
    found == d.selected.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::tests::{answer, drop_answers},
        wallets::detail::{Read, signers::Policy},
    };

    #[test]
    fn only_a_current_explicit_mempool_selection_opens_the_recipient_editor() {
        for case in [
            "match",
            "mixed",
            "switched",
            "held",
            "changed",
            "reserved",
            "hidden",
            "wrong_parent",
            "tab",
            "disabled",
            "opaque",
        ] {
            let mut a = page::tests::payment();
            a.onboarding.identity = Some(Default::default());
            close(&mut a);
            let d = &mut a.wallets.detail;
            d.tab = Tab::Coins;
            d.policy = Policy::Ready {
                required: 1,
                total: 1,
            };
            let txid = "93".repeat(32);
            let point = format!("{txid}:1");
            d.utxos = Read::Ready(
                json!({"wallet":{"kind":"descriptor","backend":{"kind":"electrum"},"chain":"bitcoin","network":"signet"},"freshness":{"status":"current"},"utxos":[{"asset":"BTC","confirmation_status":"confirmed","amount_sat":10000,"outpoint":"confirmed:0"}]}),
            );
            d.pages.extra = vec![
                json!({"asset":"BTC","confirmation_status":"mempool","amount_sat":29447,"outpoint":point,"transaction_id":"row","txid":txid,"vout":1,"confirmations":0}),
            ];
            d.selected.insert(point.clone(), 29447);
            match case {
                "mixed" => {
                    d.selected.insert("confirmed:0".into(), 10000);
                }
                "held" => d.queue.held = json!({point.clone():true}),
                "disabled" => a.prefs.experimental_pro = false,
                "opaque" => d.pages.extra[0]["transaction_id"] = json!(""),
                _ => {}
            }
            start_payment(&mut a);
            assert!(a.wallets.detail.draft.is_none());
            if matches!(case, "mixed" | "held" | "disabled" | "opaque") {
                assert!(a.pending.is_empty(), "{case}");
                continue;
            }
            let id = a
                .pending
                .iter()
                .find(|(_, (_, kind, _))| kind == KIND)
                .unwrap()
                .0
                .clone();
            drop_answers(&mut a);
            let mut data = json!({"wallet":"w","network":"signet","fee_bump":{"row":"row","txid":txid},"parent_vbytes":276,"parent_fee_sat":553,"outputs":[{"vout":1,"amount_sat":29447}]});
            match case {
                "switched" => a.book_generation += 1,
                "changed" => data["outputs"][0]["amount_sat"] = json!(12),
                "reserved" => data["outputs"][0]["reserved_by"] = json!([]),
                "hidden" => a.prefs.privacy = crate::app::Privacy::HideAll,
                "wrong_parent" => data["fee_bump"]["row"] = json!("another"),
                "tab" => a.wallets.detail.tab = Tab::Transactions,
                _ => {}
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            assert!(a.read(KIND).is_none());
            assert_eq!(a.wallets.detail.draft.is_some(), case == "match", "{case}");
            if let Some(f) = &a.wallets.detail.draft {
                assert!(f.payment.editable() && f.review.is_none() && f.automatic.is_none());
                assert_eq!(f.selected[&point], 29447);
                assert!(f.payment.payees[0].address.text.is_empty());
                assert!(a.pending.is_empty());
            }
        }
    }
}
