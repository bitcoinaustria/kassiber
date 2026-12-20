//! Local receipts for records without a chain graph. The centre mark identifies the
//! operation. It represents neither UTXOs nor a Lightning route.
use rune::{Color, El, Shape, ShapeGradient, col, row, text};
use serde_json::Value;

use super::Ctx;
use super::data::{Payload, TxInfo};
use crate::custody::{
    link_model::msat_from_sats,
    model::{msat_asset, msat_sats},
};
use crate::format;
use crate::i18n::t;
use crate::icons as I;
use crate::ui::ic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Buy,
    Sell,
    Lightning,
}

pub struct Receipt<'a> {
    kind: Kind,
    tx: &'a TxInfo,
}

fn field<'a>(r: &'a Value, k: &str) -> Option<&'a str> {
    r.get(k)?.as_str().map(str::trim).filter(|s| !s.is_empty())
}

pub fn for_row<'a>(record: &Value, p: &'a Payload) -> Option<Receipt<'a>> {
    if p.support_level != "graphless"
        || p.swap_route.is_some()
        || !super::warnings::nothing_to_show(Some(p), false, None)
    {
        return None;
    }
    let tx = p.transaction.as_ref()?;
    // The list can carry a default Bitcoin chain and a 64-digit payment hash.
    if record["paymentMethod"] == "Lightning" {
        return Some(Receipt {
            kind: Kind::Lightning,
            tx,
        });
    }
    if [
        tx.txid.as_deref(),
        field(record, "explorerId"),
        field(record, "externalId").or_else(|| field(record, "id")),
    ]
    .into_iter()
    .flatten()
    .any(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return None;
    }
    let kind = match field(record, "kindOverride")
        .or_else(|| field(record, "kind"))
        .or_else(|| field(record, "type"))?
        .to_ascii_lowercase()
        .as_str()
    {
        "buy" => Kind::Buy,
        "sell" | "sale" => Kind::Sell,
        _ => return None,
    };
    Some(Receipt { kind, tx })
}

// A valuation or a manually entered price is not evidence of what changed hands.
fn execution(record: &Value) -> Option<String> {
    let currency = field(record, "fiatCurrency")?;
    if record["pricingSourceKind"] != "exchange_execution"
        || record["pricingQuality"] != "exact"
        || currency.len() != 3
        || !currency.bytes().all(|b| b.is_ascii_uppercase())
    {
        return None;
    }
    let value = record["eur"].as_f64()?.abs();
    Some(format::fiat(value, currency))
}

struct Side {
    label: String,
    value: String,
}

// The wallet and amount exchange sides with the direction. No counterparty, path,
// confirmation status or fee is inferred from a hash, label or market rate.
struct Details {
    sides: [Side; 2],
    fee: Option<String>,
}

impl Receipt<'_> {
    fn details(&self, record: &Value, hide: bool) -> Details {
        let tx = self.tx;
        let asset = tx
            .asset
            .as_deref()
            .or_else(|| field(record, "asset"))
            .unwrap_or("BTC");
        let amount = tx
            .amount_msat
            .map(i128::from)
            .or_else(|| msat_from_sats(&record["amountSat"]))
            .map(i128::abs);
        let fee = tx
            .fee_msat
            .map(i128::from)
            .or_else(|| msat_from_sats(&record["feeSat"]));
        let shown = |s: String| {
            if hide {
                t("transactions:graph.hidden")
            } else {
                s
            }
        };
        let amount_text = |n| {
            if self.kind == Kind::Lightning && asset == "BTC" {
                msat_sats(n)
            } else {
                msat_asset(n, asset, false)
            }
        };
        // Phoenix debits can already include the fee. Preserve the observed amount,
        // never add or subtract the fee. A standalone fee is the only amount.
        let only_fee = self.kind == Kind::Lightning
            && fee.is_some_and(|v| v > 0)
            && (amount == Some(0)
                || (amount == fee
                    && matches!(
                        field(record, "kind"),
                        Some("fee_bumping" | "liquidity_purchase" | "fee")
                    )));
        let value = shown(
            if only_fee { fee } else { amount }
                .map(amount_text)
                .unwrap_or_else(|| t("transactions:details.unknown")),
        );
        let sides = match self.kind {
            Kind::Lightning => {
                let wallet = tx
                    .wallet
                    .label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .or_else(|| field(record, "account"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("transactions:fallback.unassignedWallet"));
                let wallet = Side {
                    label: t("transactions:recordFlow.wallet"),
                    value: shown(wallet),
                };
                let label = match tx.direction.as_deref() {
                    _ if only_fee => "transactions:recordFlow.reportedFee",
                    Some("inbound") => "transactions:flow.incoming",
                    Some("outbound") => "transactions:flow.outgoing",
                    _ => "transactions:recordFlow.amount",
                };
                let payment = Side {
                    label: t(label),
                    value,
                };
                if tx.direction.as_deref() == Some("inbound") {
                    [payment, wallet]
                } else {
                    [wallet, payment]
                }
            }
            Kind::Buy | Kind::Sell => {
                let sell = self.kind == Kind::Sell;
                let asset_side = Side {
                    label: t(if sell {
                        "transactions:recordFlow.sold"
                    } else {
                        "transactions:recordFlow.bought"
                    }),
                    value,
                };
                let cash = Side {
                    label: t("transactions:recordFlow.reportedValue"),
                    value: shown(
                        execution(record)
                            .unwrap_or_else(|| t("transactions:recordFlow.valueMissing")),
                    ),
                };
                if sell {
                    [asset_side, cash]
                } else {
                    [cash, asset_side]
                }
            }
        };
        let fee = fee
            .filter(|v| !hide && !only_fee && *v != 0)
            .map(amount_text);
        Details { sides, fee }
    }
}

/// A pair of continuous, tapered highlights around the operation's mark.
fn bridge(c: &Ctx, kind: Kind, width: f32) -> El {
    let tk = c.tk;
    let violet = rune::color::hex(if tk.dark { "#bf95ff" } else { "#7944bf" }).unwrap();
    let (left, right) = match kind {
        Kind::Buy => (tk.sky.solid, tk.chart_btc),
        Kind::Sell => (tk.chart_btc, tk.sky.solid),
        Kind::Lightning => (violet, violet),
    };
    let span = ((width - tk.r(21.)) * 0.5).clamp(tk.r(1.25), tk.r(13.));
    let wing = |color: Color, reverse: bool| {
        let h = tk.r(2.5);
        let x = |u: f32| span * if reverse { 1. - u } else { u };
        let mut shape = Shape::new();
        for edge in [-1., 1.] {
            let at = |i: i32, outside: bool| {
                let u = i as f32 / 32.;
                let taper = (1. - u).powi(2);
                let band = if outside {
                    0.07 + 0.38 * taper
                } else {
                    0.025 + 0.11 * taper
                };
                [x(u), h * (0.5 + edge * band)]
            };
            let path: Vec<_> = (0..=32)
                .map(|i| at(i, true))
                .chain((0..=32).rev().map(|i| at(i, false)))
                .collect();
            shape = shape.fill_gradient(
                path,
                ShapeGradient::linear(
                    [x(0.), 0.],
                    [x(1.), 0.],
                    [
                        (0., color.alpha(0.)),
                        (0.55, color.alpha(0.28)),
                        (1., color.alpha(0.85)),
                    ],
                ),
            );
        }
        rune::canvas(shape).size(span, h)
    };
    let mark = if kind == Kind::Lightning {
        crate::logos::fitted_at(
            c.app,
            2.,
            crate::logos::RailLogo::Lightning.logo(tk.dark),
            tk.r(1.75),
            tk.r(2.),
        )
    } else {
        ic(&I::ARROW_LEFT_RIGHT, tk.r(1.25), tk.fg)
    };
    row()
        .center_y()
        .gap(tk.r(0.375))
        .child(wing(left, false))
        .child(mark)
        .child(wing(right, true))
        .a11y_hidden()
}

pub fn flow(c: &Ctx, record: &Value, receipt: Receipt, width: f32) -> El {
    let tk = c.tk;
    let Details { sides: [a, b], fee } = receipt.details(record, c.hide);
    let side = |s: Side, right: bool| {
        let col = col().grow(1.).w(0.).min_w(0.).gap(tk.r(0.25));
        let col = if right { col.items_end() } else { col };
        col.child(text(s.label).font(tk.txs(400.)).color(tk.muted_fg).wrap())
            .child(
                text(s.value)
                    .font(tk.tbase(500.).features("'tnum' 1"))
                    .color(tk.fg)
                    .wrap_anywhere(),
            )
    };
    let mut out = col()
        .key(format!("graph-record-flow{}", c.sfx))
        .w_full()
        .min_w(0.)
        .gap(tk.r(0.625))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .py(tk.r(0.5))
                .child(side(a, false))
                .child(bridge(c, receipt.kind, width))
                .child(side(b, true)),
        );
    if let Some(fee) = fee {
        out = out.child(row().w_full().h(1.).fill(tk.border)).child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gaps(tk.r(0.75), tk.r(0.25))
                .child(
                    text(t("transactions:recordFlow.reportedFee"))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg),
                )
                .child(
                    text(fee)
                        .font(tk.txs(500.).features("'tnum' 1"))
                        .color(tk.fg)
                        .wrap_anywhere(),
                ),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_reported_execution_prices_the_fiat_leg() {
        let p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "amountMsat":1_000_000_001_i64,"asset":"BTC","wallet":{"label":"Venue"}
        }}))
        .unwrap();
        let mut r = json!({"kind":"buy","paymentMethod":"Exchange","fiatCurrency":"EUR",
            "pricingSourceKind":"exchange_execution","pricingQuality":"exact","eur":1001.0,"rate":100100.0});
        let receipt = for_row(&r, &p).unwrap();
        let d = receipt.details(&r, false);
        assert_eq!(d.sides[0].value, format::fiat(1001.0, "EUR"));
        assert_eq!(d.sides[1].value, "0.01000000001 BTC");
        assert!(
            receipt
                .details(&r, true)
                .sides
                .iter()
                .all(|side| side.value == t("transactions:graph.hidden"))
        );
        r["eur"] = Value::Null;
        assert!(execution(&r).is_none());
        r["eur"] = json!(1001.);
        r["kindOverride"] = json!("sell");
        for (src, quality, currency) in [
            ("manual", "exact", "EUR"),
            ("exchange_execution", "estimated", "EUR"),
            ("exchange_execution", "exact", ""),
        ] {
            r["pricingSourceKind"] = json!(src);
            r["pricingQuality"] = json!(quality);
            r["fiatCurrency"] = json!(currency);
            let d = for_row(&r, &p).unwrap().details(&r, false);
            assert_eq!(d.sides[1].value, t("transactions:recordFlow.valueMissing"));
        }
        r["explorerId"] = json!("af".repeat(32));
        assert!(for_row(&r, &p).is_none());
    }

    #[test]
    fn lightning_uses_local_direction_and_exact_fees_only_for_its_own_receipt() {
        let hash = "ab".repeat(32);
        let r = json!({"paymentMethod":"Lightning","explorerId":hash,"chain":"bitcoin","amountSat":999});
        let mut p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "txid":hash,"direction":"outbound","amountMsat":45_000_017,"feeMsat":123,
            "asset":"BTC","wallet":{"label":"Private wallet"}
        }}))
        .unwrap();
        let receipt = for_row(&r, &p).unwrap();
        let d = receipt.details(&r, false);
        assert_eq!(d.sides[0].value, "Private wallet");
        assert_eq!(d.sides[1].value, msat_sats(45_000_017));
        assert_eq!(d.fee, Some(msat_sats(123)));
        let private = receipt.details(&r, true);
        assert!(private.fee.is_none());
        assert!(
            private
                .sides
                .iter()
                .all(|s| s.value == t("transactions:graph.hidden"))
        );
        p.transaction.as_mut().unwrap().direction = Some("inbound".into());
        assert_eq!(
            for_row(&r, &p).unwrap().details(&r, false).sides[0].value,
            msat_sats(45_000_017)
        );
        let tx = p.transaction.as_mut().unwrap();
        tx.direction = Some("outbound".into());
        tx.amount_msat = Some(0);
        let d = for_row(&r, &p).unwrap().details(&r, false);
        assert_eq!(d.sides[1].value, msat_sats(123));
        assert_eq!(d.sides[1].label, t("transactions:recordFlow.reportedFee"));
        assert!(d.fee.is_none());
        let mut phoenix = r.clone();
        phoenix["kind"] = json!("liquidity_purchase");
        p.transaction.as_mut().unwrap().amount_msat = Some(123);
        let debit = for_row(&phoenix, &p).unwrap().details(&phoenix, false);
        assert_eq!(debit.sides[1].value, msat_sats(123));
        assert!(debit.fee.is_none());
        p.support_level = "full".into();
        assert!(for_row(&r, &p).is_none());
        p.support_level = "graphless".into();
        p.swap_route = Some(Default::default());
        assert!(for_row(&r, &p).is_none());
    }
}
