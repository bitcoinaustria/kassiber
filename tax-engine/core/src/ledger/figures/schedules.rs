//! Read the completed journal in the calendar used by the printed schedule.
//! The proof binds the selected layer in scope. Verification also checks
//! the public engine policy against the registry for that country.
use super::*;
use crate::ledger::{request::Row, response::RealizedOut};
use crate::time::Timestamp;
use kassiber_tax_countries::{calendar, calendar::Date};

pub(super) struct Entry<'a> {
    pub row: &'a Row,
    pub date: Date,
    pub us: i64,
    pub wallet: &'a str,
    pub qty: Decimal,
    pub kind: EntryType,
    pub value: Decimal,
    pub realized: Option<&'a RealizedOut>,
}
impl Entry<'_> {
    pub fn taxable(&self) -> bool {
        !self.row.taxability_off || !matches!(self.kind, EntryType::Income | EntryType::Disposal)
    }
    pub fn sale(&self) -> EngineResult<&RealizedOut> {
        self.realized.ok_or_else(invalid)
    }
}

pub(super) fn sparse(d: &Decimal) -> EngineResult<String> {
    if d.is_zero() {
        Ok("–".into())
    } else {
        fiat(d)
    }
}

pub(super) fn optional(d: Option<&Decimal>) -> EngineResult<String> {
    d.map(fiat).unwrap_or_else(|| Ok("—".into()))
}

pub(super) fn project(
    input: &LedgerRequest,
    result: &LedgerResponse,
    display: &Display,
    out: &mut Figures,
) -> EngineResult<()> {
    use kassiber_tax_countries::{DUBLIN, LONDON, MADRID, TOKYO, ZURICH};
    let zone = match display.country.as_str() {
        "gb" => LONDON,
        "ie" => DUBLIN,
        "es" => MADRID,
        "jp" => TOKYO,
        "ch" => ZURICH,
        _ => return Ok(()),
    };
    let zone = calendar::zone(zone).ok_or_else(invalid)?;
    let mut dates = BTreeMap::new();
    for row in &input.rows {
        let us = Timestamp::from_input(&row.ts.input())?.us;
        dates.insert(
            &row.id,
            (row, us, zone.local_date(us).map_err(|_| invalid())?),
        );
    }
    let at = |id: &String| dates.get(id).copied().ok_or_else(invalid);
    let mut entries = Vec::new();
    for item in &result.entries {
        let (id, kind, wallet, qty, value, realized) = match item {
            EntryOut::Acquisition(e) => (
                &e.row,
                e.entry_type,
                &e.wallet,
                e.quantity.0.clone(),
                e.fiat_value.0.clone(),
                None,
            ),
            EntryOut::Realized(e) => (
                &e.row,
                e.entry_type,
                &e.wallet,
                e.quantity.0.clone(),
                e.proceeds.0.clone(),
                Some(e),
            ),
            EntryOut::TransferLeg(e) if display.country == "ch" => {
                let audit = result.intra_audit.get(e.audit).ok_or_else(invalid)?;
                let pair = input.intra_pairs.get(audit.pair).ok_or_else(invalid)?;
                let outbound = e.entry_type == EntryType::TransferOut;
                let row = at(if outbound { &pair.out } else { &pair.inbound })?.0;
                let wallet = input
                    .wallets
                    .iter()
                    .find(|w| w.id == row.wallet_id)
                    .and_then(|w| w.label.as_ref())
                    .ok_or_else(invalid)?;
                (
                    &pair.out,
                    e.entry_type,
                    wallet,
                    if outbound {
                        num::neg(&audit.sent.0)?
                    } else {
                        audit.received.0.clone()
                    },
                    num::zero(),
                    None,
                )
            }
            EntryOut::TransferLeg(_) => continue,
        };
        let (row, us, date) = at(id)?;
        entries.push(Entry {
            row,
            us,
            date,
            kind,
            wallet,
            qty,
            value,
            realized,
        });
    }
    entries.sort_by_key(|e| (e.us, &e.row.anchor));
    let acquired = |id: &String| Ok(at(id)?.2);
    match display.country.as_str() {
        "gb" => gb::project(&entries, &acquired, display, out),
        "ie" => ie::project(&entries, display, out),
        "es" => es::project(input, &entries, display, out),
        "jp" => jp::project(input, &entries, display, out),
        "ch" => ch::project(&entries, &acquired, display, out),
        _ => Err(invalid()),
    }
}
