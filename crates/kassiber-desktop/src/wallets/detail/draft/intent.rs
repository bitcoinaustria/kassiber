//! Editable display units and stable recipient slots. The wire amount is
//! always integer sats. No float, no rounding, no fee or change calculation.
use super::*;
use bitcoin::{Amount, Denomination};
use std::collections::BTreeMap;

pub(super) const MAX_RECIPIENTS: usize = 100_000 / 31;
#[derive(Default)]
pub(super) struct Payee {
    pub id: u64,
    pub address: TextEdit,
    pub amount: TextEdit,
    // Display only. The accepted sat amount is fixed until manually changed.
    pub conversion: Option<Value>,
    pub label: TextEdit,
    pub own: Option<Value>,
    pub validated: String,
}

impl Payee {
    pub fn valid_address(&self) -> bool {
        (!self.validated.is_empty() && self.address.text == self.validated)
            || quote::valid_address(&self.address.text)
    }
}

pub(super) struct Payment {
    pub payees: Vec<Payee>,
    next_id: u64,
    pub btc: bool,
    pub max: bool,
    pub self_spend: bool,
    pub deduct: Option<u64>,
    pub rate: TextEdit,
    pub fixed: TextEdit,
    pub bump: Option<accelerate::Plan>,
    pub absolute: bool,
    pub no_rbf: bool,
    pub height: TextEdit,
}

impl Default for Payment {
    fn default() -> Self {
        Self {
            payees: vec![Payee::default()],
            next_id: 1,
            btc: false,
            max: false,
            self_spend: false,
            deduct: None,
            rate: TextEdit::new("2"),
            fixed: TextEdit::default(),
            bump: None,
            absolute: false,
            no_rbf: false,
            height: Default::default(),
        }
    }
}

pub(super) fn amount(raw: &str, btc: bool) -> Option<u64> {
    let v = raw.trim();
    if v.is_empty() || v.len() > 24 || !v.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let v = if btc {
        if !v
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b','))
            || v.ends_with(['.', ','])
        {
            return None;
        }
        if v.split_once(['.', ','])
            .is_some_and(|(_, dec)| dec.len() > 8)
        {
            return None;
        }
        Amount::from_str_in(&v.replace(',', "."), Denomination::Bitcoin).ok()?
    } else {
        if !v.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Amount::from_sat(v.parse().ok()?)
    };
    (v > Amount::ZERO && v <= Amount::MAX_MONEY).then_some(v.to_sat())
}

pub(super) fn btc(sat: u64) -> String {
    crate::format::decimal_input(&format!("{}.{:08}", sat / 100_000_000, sat % 100_000_000))
}

pub(super) fn tenths(input: &str) -> Option<u64> {
    let v = input.trim();
    let (whole, frac) = if let Some((w, f)) = v.split_once(['.', ',']) {
        if f.len() != 1 || !f.as_bytes()[0].is_ascii_digit() {
            return None;
        }
        (w, u64::from(f.as_bytes()[0] - b'0'))
    } else {
        (v, 0)
    };
    if whole.len() > 3 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = whole.parse::<u64>().ok()? * 10 + frac;
    (10..=1000).contains(&t).then_some(t)
}

pub(super) fn rate(t: u64) -> String {
    if t.is_multiple_of(10) {
        (t / 10).to_string()
    } else {
        format!("{}.{}", t / 10, t % 10)
    }
}

pub(super) fn localized_rate(t: u64) -> String {
    crate::format::decimal_input(&rate(t))
}

impl Payment {
    pub fn editable(&self) -> bool {
        self.bump.as_ref().is_none_or(accelerate::Plan::spend)
    }

    /// Switching the unit must never reinterpret the same digits. Keep a
    /// malformed field (and its unit) intact until the user fixes it.
    pub fn switch(&mut self, to_btc: bool) -> bool {
        if self.btc == to_btc {
            return true;
        }
        let converted = self
            .payees
            .iter()
            .map(|row| {
                if row.amount.text.trim().is_empty() {
                    return Some(String::new());
                }
                let n = amount(&row.amount.text, self.btc)?;
                Some(if to_btc { btc(n) } else { n.to_string() })
            })
            .collect::<Option<Vec<_>>>();
        let Some(values) = converted else {
            return false;
        };
        for (row, v) in self.payees.iter_mut().zip(values) {
            // Unit changes also clear undo history in the old denomination.
            row.amount = TextEdit::new(v);
        }
        self.btc = to_btc;
        true
    }

    pub fn append(&mut self) -> Option<u64> {
        if self.max || self.self_spend || self.payees.len() >= MAX_RECIPIENTS {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.payees.push(Payee {
            id,
            ..Default::default()
        });
        Some(id)
    }

    pub fn replace_rows(&mut self, rows: Vec<Payee>) {
        self.deduct = None;
        self.payees = rows;
        for row in &mut self.payees {
            row.id = self.next_id;
            self.next_id += 1;
        }
        self.max = false;
        self.self_spend = false;
    }

    pub fn remove(&mut self, id: u64) {
        if self.payees.len() > 1 {
            if self.deduct == Some(id) {
                self.deduct = None;
            }
            self.payees.retain(|d| d.id != id);
        }
    }

    pub fn row(&mut self, id: u64) -> Option<&mut Payee> {
        self.payees.iter_mut().find(|r| r.id == id)
    }

    pub fn max_fixed_sat(&self) -> u64 {
        if self.payees.len() > 1 {
            10_000_000
        } else {
            10_000
        }
    }

    /// Full amount entered, independent of filters or input selection.
    /// Max, incomplete rows and excess totals have no editable subtotal.
    pub fn subtotal(&self) -> Option<u64> {
        if self.max || self.payees.is_empty() {
            return None;
        }
        self.payees.iter().try_fold(0_u64, |sum, row| {
            sum.checked_add(amount(&row.amount.text, self.btc)?)
                .filter(|v| *v <= Amount::MAX_MONEY.to_sat())
        })
    }

    #[cfg(test)]
    pub fn complete(&self) -> bool {
        self.missing().is_none()
    }

    pub fn missing(&self) -> Option<&'static str> {
        let valid_fee = if self.absolute {
            amount(&self.fixed.text, false).is_some_and(|s| s <= self.max_fixed_sat())
        } else {
            tenths(&self.rate.text).is_some()
        };
        if !valid_fee {
            return Some("connections:draft.checkFee");
        }
        if let Some(b) = &self.bump
            && !b.spend()
        {
            return (!b.ready()).then_some("connections:draft.checkInputs");
        }
        if !self.height.text.trim().is_empty() && self.lock_height().is_none() {
            return Some("connections:advanced.badHeight");
        }
        if !(1..=MAX_RECIPIENTS).contains(&self.payees.len())
            || (self.max && self.payees.len() != 1)
        {
            return Some("connections:draft.checkInputs");
        }
        for p in &self.payees {
            if !p.valid_address() {
                return Some("connections:draft.addressHint");
            }
            if !self.max && amount(&p.amount.text, self.btc).is_none() {
                return Some("connections:draft.enterValue");
            }
        }
        None
    }

    pub fn lock_height(&self) -> Option<u32> {
        let s = self.height.text.trim();
        if s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u32>()
            .ok()
            .filter(|n| (1..500_000_000).contains(n))
    }
    /// The caller adds either a proposed candidate pool or a fixed set of
    /// inputs. Network, dust, fee and transaction policy stay in the daemon.
    pub fn fields(&self, wallet: &str) -> Option<Value> {
        if self.payees.is_empty()
            || self.payees.len() > MAX_RECIPIENTS
            || (self.max && self.payees.len() != 1)
        {
            return None;
        }
        let mut args = json!({"wallet":wallet});
        if self.absolute {
            let sat = amount(&self.fixed.text, false).filter(|n| *n <= self.max_fixed_sat())?;
            args["fee_sat"] = json!(sat.to_string());
        } else {
            args["sat_vb"] = json!(rate(tenths(&self.rate.text)?));
        }
        if let Some(b) = &self.bump {
            if b.wallet != wallet || !b.ready() {
                return None;
            }
            args["fee_bump"] = b.source.clone();
            if !b.spend() {
                return Some(args);
            }
            if self.payees.len() != 1 || self.no_rbf || !self.height.text.is_empty() {
                return None;
            }
        }
        if let Some(id) = self.deduct {
            if self.max {
                return None;
            }
            args["subtract_fee_from"] = json!(self.payees.iter().position(|row| row.id == id)?);
        }
        if !self.height.text.trim().is_empty() {
            args["lock_height"] = json!(self.lock_height()?);
        }
        if self.self_spend {
            if self.payees.len() != 1 || self.max || self.deduct.is_some() || self.bump.is_some() {
                return None;
            }
            args["self_spend"] = json!(true);
        }
        if self.no_rbf {
            args["rbf"] = json!(false);
        }
        let mut recipients = Vec::new();
        for row in &self.payees {
            let addr = row.address.text.trim();
            let raw = crate::ui::address::ungroup(addr);
            let address = raw.as_deref().unwrap_or(addr);
            if address.is_empty() || address.len() > 128 {
                return None;
            }
            let mut item = json!({"recipient":address});
            if !self.max {
                item["amount_sat"] = json!(amount(&row.amount.text, self.btc)?.to_string());
            }
            recipients.push(item);
        }
        if recipients.len() == 1 {
            args["recipient"] = recipients[0]["recipient"].take();
            if self.max {
                args["send_max"] = json!(true);
            } else {
                args["amount_sat"] = recipients[0]["amount_sat"].take();
            }
        } else {
            args["recipients"] = Value::Array(recipients);
        }
        Some(args)
    }

    pub fn request(&self, wallet: &str, selected: &BTreeMap<String, u64>) -> Option<Value> {
        let mut args = self.fields(wallet)?;
        if let Some(b) = &self.bump {
            return b.matches_selection(selected).then_some(args);
        }
        let mut points = selected.keys();
        args["outpoint"] = json!(points.next()?);
        if points.len() > 0 {
            args["additional"] = json!(points.collect::<Vec<_>>());
        }
        Some(args)
    }

    pub fn restore(review: &Value) -> Option<Self> {
        let mut payment = Self {
            max: review["send_max"] == true,
            self_spend: review["self_spend"].is_object(),
            no_rbf: review["rbf"] == false,
            height: TextEdit::new(
                review["lock_height"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            ),
            ..Default::default()
        };
        if review.get("fee_bump").is_some() {
            payment.bump = Some(accelerate::Plan::restore(review)?);
        }
        if review["absolute_fee"] == true {
            payment.absolute = true;
            payment.fixed = TextEdit::new(review["fee_sat"].as_u64()?.to_string());
        } else {
            let t = review["rate_tenths"]
                .as_u64()
                .or_else(|| review["sat_vb"].as_u64()?.checked_mul(10))?;
            payment.rate = TextEdit::new(localized_rate(t));
        }
        let rows = review["recipients"]
            .as_array()
            .map_or_else(|| std::slice::from_ref(review), Vec::as_slice);
        if rows.is_empty() || rows.len() > MAX_RECIPIENTS {
            return None;
        }
        for (i, dest) in rows.iter().enumerate() {
            if i != 0 {
                payment.append()?;
            }
            payment.payees[i].address = TextEdit::new(dest["recipient"].as_str()?);
            if !payment.max {
                let mut n = dest["amount_sat"].as_u64()?;
                if review["subtract_fee_from"] == i {
                    payment.deduct = Some(payment.payees[i].id);
                    n = n.checked_add(review["fee_sat"].as_u64()?)?;
                }
                payment.payees[i].amount = TextEdit::new(n.to_string());
            }
        }
        if review.get("subtract_fee_from").is_some() && payment.deduct.is_none() {
            return None;
        }
        Some(payment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn denominations_are_lossless_atomic_and_strict() {
        for sat in [1, 10, 101, 1234567, 100_000_000, Amount::MAX_MONEY.to_sat()] {
            assert_eq!(amount(&btc(sat), true), Some(sat));
        }
        for raw in [
            "1.0",
            "123 456",
            "+1",
            "-1",
            "1,0",
            "1e4",
            "0",
            "2100000000000001",
        ] {
            assert_eq!(amount(raw, false), None);
        }
        for raw in [
            "0,1.2",
            "1.000000001",
            "1.",
            "0.000000000",
            "21000000.00000001",
            "1e-8",
            ".1",
            "0",
        ] {
            assert_eq!(amount(raw, true), None);
        }
        let mut p = Payment::default();
        p.payees[0].amount = TextEdit::new("123456789");
        let second = p.append().unwrap();
        p.row(second).unwrap().amount = TextEdit::new("12.34");
        assert!(!p.switch(true));
        assert!(!p.btc);
        assert_eq!(p.payees[0].amount.text, "123456789");
        p.remove(second);
        assert!(p.switch(true));
        assert!(p.switch(false));
        assert_eq!(p.payees[0].amount.text, "123456789");
        assert_ne!(p.append(), Some(second));
        assert!(p.row(second).is_none());
        for v in ["2.0", "2,0", "2"] {
            assert_eq!(tenths(v), Some(20));
        }
        for v in ["2.01", "100.1", "0.1", "+5", "5.", "10e1", "1,0.0"] {
            assert_eq!(tenths(v), None);
        }
    }

    #[test]
    fn restore_self_spend_rebuilds_only_the_external_payment() {
        let r = json!({"recipient":"a","amount_sat":10000,"sat_vb":2,"self_spend":{"index":0,"amount_sat":10000,"address":"mine"}});
        let p = Payment::restore(&r).unwrap();
        assert_eq!(
            p.fields("w").unwrap(),
            json!({"wallet":"w","recipient":"a","amount_sat":"10000","sat_vb":"2","self_spend":true})
        );
    }
    #[test]
    fn deduct_restores_gross_and_follows_the_recipient() {
        let review = json!({"recipients":[{"recipient":"a","amount_sat":1000},{"recipient":"b","amount_sat":2000}],"fee_sat":210,"subtract_fee_from":1,"rate_tenths":23});
        let mut p = Payment::restore(&review).unwrap();
        assert_eq!(
            p.fields("w").unwrap()["recipients"][1]["amount_sat"],
            "2210"
        );
        p.remove(0);
        let args = p.fields("w").unwrap();
        assert_eq!(args["subtract_fee_from"], 0);
        assert_eq!(args["amount_sat"], "2210");
        p.append();
        p.remove(1);
        assert_eq!(p.deduct, None);
    }

    #[test]
    fn queue_rebuilds_every_payout_fee_mode_and_sequence_choice() {
        let inputs = BTreeMap::from([("abc:0".to_owned(), 10000)]);
        for r in [
            json!({"recipient":"a","send_max":true,"amount_sat":9800,"fee_sat":200,"absolute_fee":true,"rbf":false}),
            json!({"recipients":[{"recipient":"a","amount_sat":1000},{"recipient":"b","amount_sat":2000}],"rate_tenths":23}),
        ] {
            let p = Payment::restore(&r).unwrap();
            let args = p.request("w", &inputs).unwrap();
            if p.max {
                assert_eq!(
                    args,
                    json!({"wallet":"w","outpoint":"abc:0","recipient":"a","send_max":true,"fee_sat":"200","rbf":false})
                );
            } else {
                assert_eq!(
                    args,
                    json!({"wallet":"w","outpoint":"abc:0","recipients":[{"recipient":"a","amount_sat":"1000"},{"recipient":"b","amount_sat":"2000"}],"sat_vb":"2.3"})
                );
            }
        }
    }
}
