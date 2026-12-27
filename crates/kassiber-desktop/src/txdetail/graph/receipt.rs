//! Local receipts for records without a chain graph. The pixels between the values
//! represent neither UTXOs, VTXOs nor a payment route.
use rune::{El, col, row, text};
use serde_json::Value;

use super::data::{Payload, TxInfo};
use super::{Ctx, bridge};
use crate::custody::{
    link_model::msat_from_sats,
    model::{msat_asset, msat_sats},
};
use crate::format;
use crate::i18n::t;
use crate::logos::RailLogo;
use crate::ui::pixels;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Buy,
    Sell,
    Lightning,
    Ark,
    /// A deposit, withdrawal or other movement an exchange reported.
    Exchange,
}

impl Kind {
    /// A payment off the chain, whose amounts are in sats.
    fn payment(self) -> bool {
        matches!(self, Kind::Lightning | Kind::Ark)
    }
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
    if let Some(kind) = match record["paymentMethod"].as_str() {
        Some("Lightning") => Some(Kind::Lightning),
        Some("Ark") => Some(Kind::Ark),
        _ => None,
    } {
        return Some(Receipt { kind, tx });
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
        _ if super::model::is_exchange(tx.wallet.kind.as_deref()) => Kind::Exchange,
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
            if self.kind.payment() && asset == "BTC" {
                msat_sats(n)
            } else {
                msat_asset(n, asset, false)
            }
        };
        // Phoenix debits can already include the fee. Preserve the observed amount,
        // never add or subtract the fee. A standalone fee is the only amount.
        let only_fee = !matches!(self.kind, Kind::Buy | Kind::Sell)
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
            Kind::Lightning | Kind::Ark | Kind::Exchange => {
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

fn connector(c: &Ctx, receipt: &Receipt, width: f32, record: &Value) -> El {
    let tk = c.tk;
    let payment = |rail: RailLogo| ([pixels::rail(tk, rail); 2], Some(rail.logo(tk.dark)));
    // The exchange's own logo. A trade on another platform keeps the plain strip.
    let venue = || {
        let kind = receipt.tx.wallet.kind.as_deref()?;
        crate::wallets::common::exchange_logo(tk, kind)
    };
    let (money, coins) = (tk.sky.solid, tk.chart_btc);
    let inbound = receipt.tx.direction.as_deref() == Some("inbound");
    let (colors, logo) = match receipt.kind {
        Kind::Buy => ([money, coins], venue()),
        Kind::Sell => ([coins, money], venue()),
        // The amount on one side, the exchange account on the other.
        Kind::Exchange if inbound => ([coins, money], venue()),
        Kind::Exchange => ([money, coins], venue()),
        Kind::Lightning => payment(RailLogo::Lightning),
        // The wallet's own implementation when it is known, else the protocol.
        Kind::Ark => payment(
            receipt
                .tx
                .wallet
                .id
                .as_deref()
                .and_then(|id| crate::wallets::common::wallet_plugin(c.app, id))
                .unwrap_or(RailLogo::Ark),
        ),
    };
    let strip = bridge::Strip::Receipt(logo);
    let frame = record["id"]
        .as_str()
        .and_then(|id| bridge::frame(c.app, id, bridge::Kind::Receipt));
    bridge::pixels(c, colors, strip, width - tk.r(18.), frame)
        .key(format!("graph-receipt-bridge{}", c.sfx))
        .a11y_hidden()
}

pub fn flow(c: &Ctx, record: &Value, mut receipt: Receipt, width: f32) -> El {
    // A trade-like source label cannot turn a marked loan into a sale or a purchase.
    if matches!(receipt.kind, Kind::Buy | Kind::Sell)
        && field(record, "id")
            .and_then(|id| crate::txdetail::tabs::loan_of(c.app, id))
            .is_some()
    {
        receipt.kind = Kind::Exchange;
    }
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
                    .align(if right {
                        rune::Align::End
                    } else {
                        rune::Align::Start
                    })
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
                .child(connector(c, &receipt, width, record))
                .child(side(b, true)),
        );
    if let Some(fee) = fee {
        out = out.child(row().w_full().h(1.).fill(tk.border)).child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .flex_wrap()
                .gaps(tk.r(0.25), tk.r(0.75))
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

    #[test]
    fn an_ark_payment_has_the_same_receipt_and_a_renewal_shows_only_its_fee() {
        // The row's ID is a VTXO, and an imported row can look like an on-chain transaction.
        let r = json!({"paymentMethod":"Ark","explorerId":"cd".repeat(32),"chain":"bitcoin","kind":"income"});
        let mut p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "direction":"inbound","amountMsat":6_000_500,"feeMsat":0,"asset":"BTC",
            "wallet":{"label":"Shop Bark"}
        }}))
        .unwrap();
        let receipt = for_row(&r, &p).unwrap();
        assert_eq!(receipt.kind, Kind::Ark);
        let d = receipt.details(&r, false);
        assert_eq!(d.sides[0].value, msat_sats(6_000_500));
        assert_eq!(d.sides[1].value, "Shop Bark");
        assert!(d.fee.is_none());
        let tx = p.transaction.as_mut().unwrap();
        (tx.direction, tx.amount_msat, tx.fee_msat) = (Some("outbound".into()), Some(0), Some(150));
        let d = for_row(&r, &p).unwrap().details(&r, false);
        assert_eq!(d.sides[1].label, t("transactions:recordFlow.reportedFee"));
        assert_eq!(d.sides[1].value, msat_sats(150));
        assert!(d.fee.is_none());
    }

    #[test]
    fn an_exchange_movement_gets_a_receipt_only_when_no_chain_graph_could_exist() {
        let mut r = json!({"paymentMethod":"Exchange","kind":"withdrawal","externalId":"wd-1"});
        let mut p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "direction":"outbound","amountMsat":100_000_000,"feeMsat":1_000_000,"asset":"BTC",
            "wallet":{"label":"Strike","kind":"strike"}
        }}))
        .unwrap();
        let receipt = for_row(&r, &p).unwrap();
        assert_eq!(receipt.kind, Kind::Exchange);
        let d = receipt.details(&r, false);
        assert_eq!(d.sides[0].value, "Strike");
        assert_eq!(d.sides[1].value, msat_asset(100_000_000, "BTC", false));
        assert_eq!(d.fee, Some(msat_asset(1_000_000, "BTC", false)));
        // Its transaction can be looked up and drawn, so the panel offers that instead.
        r["explorerId"] = json!("ef".repeat(32));
        assert!(for_row(&r, &p).is_none());
        r["explorerId"] = Value::Null;
        p.transaction.as_mut().unwrap().wallet.kind = Some("descriptor".into());
        assert!(for_row(&r, &p).is_none());
    }

    #[test]
    fn a_record_with_a_chain_graph_never_gets_a_receipt() {
        let p = Payload::parse(&json!({"supportLevel":"full","outputs":[{"id":"o"}],
            "transaction":{"direction":"inbound","amountMsat":1_000,"asset":"BTC",
            "wallet":{"kind":"strike"}}}))
        .unwrap();
        assert!(p.drawable());
        for method in ["Lightning", "Ark", "Exchange", "On-chain"] {
            for kind in ["buy", "sell", "deposit"] {
                let r = json!({"paymentMethod":method,"kind":kind});
                assert!(for_row(&r, &p).is_none(), "{method} {kind}");
            }
        }
    }
}
