//! Yearly averages over the shared local prices.
use super::*;
use kassiber_transactions::local_price::ctx;
pub(super) use kassiber_transactions::local_price::{
    fixed, instant, number, premium, ratio, rounded, units, worth, Cache, Quote,
};

pub(super) fn delta(a: &Decimal, b: &Decimal) -> Option<String> {
    a.sub(b, &ctx()).ok().as_ref().map(fixed)
}

pub(super) fn benchmark(quote: &Quote) -> Json {
    json!({"rate":fixed(&quote.rate),"timestamp":quote.timestamp,"source":quote.source,"granularity":quote.granularity})
}

#[derive(Default)]
struct Group {
    count: usize,
    estimates: usize,
    priced: i64,
    sum: Option<Decimal>,
}

/// Compare like denominators only. Average unrounded individual rates.
#[derive(Default)]
pub(super) struct Annual(BTreeMap<[String; 5], Group>);
impl Annual {
    pub fn add(&mut self, event: &Json, percent: Option<Decimal>) {
        let Some(year) = field(event, "occurred_at").get(..4) else {
            return;
        };
        let key = [
            year,
            field(event, "provider"),
            field(event, "kind"),
            field(event, "asset"),
            field(event, "currency"),
        ]
        .map(str::to_owned);
        let g = self.0.entry(key).or_default();
        g.count += 1;
        if event["estimated"] == true {
            g.estimates += 1;
            return;
        }
        if let Some(n) = percent {
            let sum = g.sum.get_or_insert_with(Decimal::zero);
            *sum = sum.add(&n, &ctx()).expect("bounded premiums");
            g.priced += 1;
        }
    }
    pub fn finish(self) -> Vec<Json> {
        self.0.into_iter().rev().map(|([year,provider,kind,asset,currency],g)|{
            let avg=g.sum.and_then(|sum|ratio(&sum,&Decimal::from(g.priced))).as_ref().map(rounded);
            json!({"year":year,"provider":provider,"kind":kind,"asset":asset,"currency":currency,
                "count":g.count,"estimated_count":g.estimates,"priced_count":g.priced,"average_premium_percent":avg})
        }).collect()
    }
}
