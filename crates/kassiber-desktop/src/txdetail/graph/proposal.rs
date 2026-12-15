//! An ephemeral, local graph of the daemon's exact BDK outputs. This path
//! never opens a transaction, populates the record cache or starts a lookup.
use super::{Ctx, Payload, View, data::Node, glass, model, view};
use crate::{app::App, theme::Tk};
use rune::{Cx, El};
use serde_json::Value;
use std::rc::Rc;

pub(crate) struct Proposal(Rc<glass::Scene>);

// A preview gets significantly less height than the full transaction detail.
// Fold the long sides independently and leave a dedicated leg for change.
const PREVIEW_ROWS: usize = 11;

fn fold(nodes: &mut Vec<Node>, side: model::Side) {
    if nodes.len() > PREVIEW_ROWS {
        *nodes = model::compact(nodes, side, PREVIEW_ROWS)
            .into_iter()
            .map(|r| r.node)
            .collect();
    }
}

impl Proposal {
    pub fn folded(&self) -> bool {
        self.0.ribbons.iter().any(|r| r.overflow)
    }

    pub fn from_review(r: &Value) -> Option<Self> {
        let points = r["outpoints"].as_array()?;
        let values = r["input_values_sat"].as_array()?;
        if points.is_empty() || points.len() != values.len() {
            return None;
        }
        let mut payload = Payload::default();
        let mut total = 0u64;
        for (i, (op, value)) in points.iter().zip(values).enumerate() {
            let sats = value.as_u64()?;
            total = total.checked_add(sats)?;
            let mut input = node(format!("coin-{i}"), "input", sats, true);
            input.outpoint = Some(op.as_str()?.to_owned());
            payload.inputs.push(input);
        }
        if total != r["input_sat"].as_u64()? {
            return None;
        }
        let mut paid = 0u64;
        let dests = r["recipients"]
            .as_array()
            .map_or_else(|| std::slice::from_ref(r), Vec::as_slice);
        for (i, dest) in dests.iter().enumerate() {
            let sats = dest["amount_sat"].as_u64()?;
            paid = paid.checked_add(sats)?;
            let index = if r["self_spend"]["index"] == 0 { 1 } else { i };
            let owned = r["wallet_outputs"][index] == true;
            let mut out = node(
                format!("payee-{i}"),
                if owned { "owned_destination" } else { "output" },
                sats,
                owned,
            );
            out.address = Some(dest["recipient"].as_str()?.to_owned());
            payload.outputs.push(out);
        }
        if paid != r["amount_sat"].as_u64()? {
            return None;
        }
        if let Some(own) = r.get("self_spend") {
            let index = usize::try_from(own["index"].as_u64()?).ok()?;
            if index > 1
                || dests.len() != 1
                || r["wallet_outputs"][index] != true
                || own["amount_sat"] != paid
            {
                return None;
            }
            let mut out = node("self-spend".into(), "owned_destination", paid, true);
            out.address = Some(own["address"].as_str()?.to_owned());
            payload.outputs.insert(index, out);
            paid = paid.checked_add(paid)?;
        }
        let change = r["change_sat"].as_u64()?;
        let fee = r["fee_sat"].as_u64()?;
        if paid.checked_add(change)?.checked_add(fee)? != total {
            return None;
        }
        fold(&mut payload.inputs, model::Side::Input);
        fold(&mut payload.outputs, model::Side::Output);
        if change != 0 {
            let mut out = node("change".into(), "change", change, true);
            out.address = Some(r["change"].as_str()?.to_owned());
            payload.outputs.push(out);
        }
        let mut miner = node("fee".into(), "fee", fee, false);
        miner.label = Some(super::model::role_label(Some("fee")));
        payload.fee = Some(miner);
        // Keep address-bearing rows in the open form only, outside the detail cache.
        Some(Self(Rc::new(glass::layout(&payload, false))))
    }

    pub fn view(&self, app: &App, cx: &Cx<App>, tk: &Tk) -> El {
        if app.locked || app.prefs.hide_sensitive() {
            return rune::el();
        }
        let c = Ctx {
            sfx: "-payment",
            app,
            tk,
            hide: false,
            fiat: None,
            priced: false,
            quarantine: None,
        };
        view::drawing(&c, cx, self.0.clone(), View::Preview)
    }
}

fn node(id: String, role: &str, sats: u64, owned: bool) -> Node {
    Node {
        id,
        // All valid monetary Bitcoin amounts fit exactly in the drawing's f64.
        // No payment or fee calculation reads these drawing weights.
        value_sats: Some(sats as f64),
        value_state: Some("known".into()),
        role: Some(role.into()),
        ownership: owned.then(|| "owned".into()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn large_preview_keeps_change_and_fees_separate_and_conserves_both_sides() {
        let r = json!({"outpoints":vec!["outpoint";128],"input_values_sat":vec![25000;128],
            "input_sat":3200000,"fee_sat":50000,"change_sat":150000,"change":"internal",
            "amount_sat":3000000,"recipients":vec![json!({"amount_sat":1000,"recipient":"payee"});3000]});
        let p = Proposal::from_review(&r).unwrap();
        assert!(p.folded());
        assert_eq!(p.0.blocks.len(), PREVIEW_ROWS * 2 + 1);
        for (key, count, value) in [
            ("input:input-overflow", 118., 2_950_000.),
            ("output:output-overflow", 2990., 2_990_000.),
        ] {
            let row = &p.0.rows[key];
            assert_eq!(row.node.overflow_count, Some(count));
            assert_eq!(row.node.value_sats, Some(value));
            assert!(!p.0.selectable(key));
        }
        assert!(p.0.selectable("output:change"));
        assert_eq!(p.0.rows["output:change"].node.value_sats, Some(150_000.));
        assert!(p.0.ribbons.iter().any(|r| r.fee));
    }

    #[test]
    fn fee_is_a_ribbon_only_and_sweeps_have_no_change_block() {
        let mut r = json!({"outpoints":["first","second"],"input_values_sat":[800,1200],"input_sat":2000,
            "amount_sat":1600,"fee_sat":400,"recipient":"destination","change_sat":0});
        let p = Proposal::from_review(&r).unwrap();
        assert_eq!(p.0.blocks.len(), 3);
        assert!(p.0.ribbons.iter().any(|r| r.fee));
        assert_eq!(
            p.0.rows["output:payee-0"].node.address.as_deref(),
            Some("destination")
        );
        assert!(!p.0.rows.contains_key("output:change"));
        r["change_sat"] = json!(100);
        assert!(Proposal::from_review(&r).is_none());
        r["change"] = json!("internal");
        r["fee_sat"] = json!(300);
        r["recipients"] =
            json!([{"amount_sat":600,"recipient":"one"},{"amount_sat":1000,"recipient":"two"}]);
        let p = Proposal::from_review(&r).unwrap();
        assert_eq!(p.0.blocks.len(), 5);
        assert_eq!(
            p.0.rows["output:payee-1"].node.address.as_deref(),
            Some("two")
        );
        assert!(
            p.0.blocks
                .iter()
                .any(|b| b.part == "output:change" && b.owned)
        );
        r["input_values_sat"] = json!([2000]);
        assert!(Proposal::from_review(&r).is_none());
    }
}
