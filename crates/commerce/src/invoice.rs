//! Canonical invoice terms and exact settlement arithmetic.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub description: String,
    pub quantity: u32,
    pub unit_price: String,
    pub vat_bps: u16,
}
impl Line {
    pub fn totals(&self, currency: &str) -> Check<(u64, u64)> {
        text(&self.description)?;
        require(self.quantity > 0 && self.vat_bps <= 10000)?;
        let subtotal = amount(&self.unit_price, currency)?
            .checked_mul(self.quantity.into())
            .ok_or(Failure::Overflow)?;
        let vat = u128::from(subtotal) * u128::from(self.vat_bps);
        if !vat.is_multiple_of(10000) {
            return Err(Failure::Precision);
        }
        Ok((subtotal, (vat / 10000) as u64))
    }
}
fn text(s: &str) -> Check<()> {
    require(
        !s.trim().is_empty()
            && s.len() <= 1024
            && !s.chars().any(|c| {
                c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            }),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invoice {
    pub key: String,
    pub number: String,
    pub seller: String,
    pub customer: String,
    pub issued: String,
    pub due: String,
    pub currency: String,
    pub lines: Vec<Line>,
    #[serde(with = "integer")]
    pub due_msat: u64,
    pub payment_instructions: String,
}
impl Invoice {
    pub fn sale(&self) -> Check<Sale> {
        key(&self.number)?;
        text(&self.seller)?;
        text(&self.customer)?;
        text(&self.payment_instructions)?;
        date(&self.due)?;
        require(self.issued <= self.due && (1..=100).contains(&self.lines.len()))?;
        let mut sale = Sale {
            schema: SCHEMA.into(),
            key: self.key.clone(),
            issued: self.issued.clone(),
            currency: self.currency.clone(),
            net_units: 0,
            vat_units: 0,
            due_msat: self.due_msat,
            receipts: vec![],
            voided: None,
        };
        for line in &self.lines {
            let (subtotal, vat) = line.totals(&self.currency)?;
            sale.net_units = sale
                .net_units
                .checked_add(subtotal)
                .ok_or(Failure::Overflow)?;
            sale.vat_units = sale.vat_units.checked_add(vat).ok_or(Failure::Overflow)?;
        }
        sale.validate()?;
        Ok(sale)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payment {
    pub key: String,
    pub date: String,
    pub reference: String,
    #[serde(with = "integer")]
    pub msat: u64,
    pub reviewed: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Void {
    pub key: String,
    pub date: String,
}
