//! Financial rows for a full PDF. Both the native preflight and the Jolt
//! guest derive these from the completed ledger. Only a digest of what is
//! actually printed leaves the guest. The recipient reads the tables again.
pub mod ch;
pub mod es;
pub mod gb;
pub mod germany;
pub mod ie;
pub mod jp;
mod schedules;
pub mod us;
use super::request::LedgerRequest;
use super::response::{EntryOut, LedgerResponse};
use crate::austria::AtCategory;
use crate::decimal::{Decimal, Rounding};
use crate::error::{EngineError, EngineResult};
use crate::manifest::EntryType;
use crate::model::Dec;
use crate::num;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Additional private operands. Account assignments, custody labels and
/// quotes are book inputs. None is a calculated balance or a tax result.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Display {
    pub country: String,
    pub swiss: Option<ch::Private>,
    pub currency: String,
    pub private: bool,
    pub accounts: BTreeMap<String, String>,
    pub platforms: Vec<String>,
    pub prices: BTreeMap<String, Dec>,
    pub observations: Vec<Observation>,
    /// Closing month and the available local quotes at each month end.
    pub months: BTreeMap<String, BTreeMap<String, Dec>>,
}

/// Observations precede custody adjustments. In particular a received
/// payment can record a fee which the recipient did not pay. This input
/// drives the flow tables only and never enters the tax calculation.
#[derive(Serialize, Deserialize)]
pub struct Observation {
    pub date: String,
    pub wallet_id: String,
    pub asset: String,
    pub direction: super::request::Direction,
    pub amount: u64,
    pub fee: u64,
    pub includes_fee: bool,
}

/// Sorted multisets preserve repeated rows, including identical redacted
/// ones. Totals have separate keys and cannot stand in for entries.
#[derive(Default, Debug, Serialize)]
pub struct Figures(pub BTreeMap<String, Vec<Vec<String>>>);

impl Figures {
    pub fn push(&mut self, table: &str, row: Vec<String>) {
        self.0.entry(table.into()).or_default().push(row);
    }

    pub fn encode(&mut self) -> serde_json::Result<Vec<u8>> {
        for rows in self.0.values_mut() {
            rows.sort_unstable();
        }
        serde_json::to_vec(&("Kassiber PDF financial rows 2", &self.0))
    }
}

fn table_value(
    table: &kassiber_tax_countries::years::Schedule,
    date: kassiber_tax_countries::calendar::Date,
) -> EngineResult<Result<Decimal, kassiber_tax_countries::years::Lookup>> {
    use kassiber_tax_countries::years::Lookup;
    match table.at(date) {
        Lookup::Value(raw) => Ok(Ok(raw.parse()?)),
        status => Ok(Err(status)),
    }
}

fn invalid() -> EngineError {
    EngineError::request("inconsistent financial inputs")
}

fn fixed(d: &Decimal, places: u32) -> EngineResult<String> {
    let n = d.to_fixed_places(places, Rounding::HalfEven)?;
    Ok(
        if n.starts_with('-') && n.bytes().all(|c| matches!(c, b'0' | b'.' | b'-')) {
            n[1..].into()
        } else {
            n
        },
    )
}

fn fiat(d: &Decimal) -> EngineResult<String> {
    fixed(d, 2)
}

fn bitcoin(asset: &str) -> bool {
    matches!(
        asset.trim().to_ascii_uppercase().as_str(),
        "BTC" | "LBTC" | "L-BTC"
    )
}

fn units(asset: &str, d: &Decimal) -> EngineResult<String> {
    if bitcoin(asset) {
        return fixed(d, 8);
    }
    let mut n = fixed(d, 11)?;
    while n.ends_with('0') && n.split_once('.').is_some_and(|(_, f)| f.len() > 8) {
        n.pop();
    }
    Ok(n)
}

fn raw(asset: &str, n: u128, sparse: bool) -> EngineResult<String> {
    if sparse && n == 0 {
        return Ok("–".into());
    }
    units(
        asset,
        &num::div(&Decimal::from(n), &Decimal::from(100_000_000_000u64))?,
    )
}

impl Display {
    fn wallet(&self, name: &str) -> String {
        if !self.private {
            name.into()
        } else if self.platforms.iter().any(|label| label == name) {
            "platform".into()
        } else {
            "self".into()
        }
    }
}

struct Sales {
    count: usize,
    amounts: [Decimal; 3],
}

impl Sales {
    fn add(&mut self, entry: &super::response::RealizedOut) -> EngineResult<()> {
        self.count += 1;
        for (sum, n) in
            self.amounts
                .iter_mut()
                .zip([&entry.proceeds, &entry.cost_basis, &entry.gain_loss])
        {
            *sum = num::add(sum, &n.0)?;
        }
        Ok(())
    }

    fn cells(&self) -> EngineResult<Vec<String>> {
        self.amounts.iter().map(fiat).collect()
    }
}

struct Balance {
    quantity: Decimal,
    basis: Decimal,
}

impl Balance {
    fn add(&mut self, quantity: &Decimal, basis: &Decimal) -> EngineResult<()> {
        self.quantity = num::add(&self.quantity, quantity)?;
        self.basis = num::add(&self.basis, basis)?;
        Ok(())
    }

    fn value(&self, asset: &str, prices: &BTreeMap<String, Dec>) -> EngineResult<Option<Decimal>> {
        match prices.get(asset) {
            Some(price) if price.0.is_positive() => Ok(Some(num::mul(&self.quantity, &price.0)?)),
            Some(_) => Err(invalid()),
            None if bitcoin(asset) => Ok(Some(num::zero())),
            None => Ok(None),
        }
    }
}

fn valuation(basis: &Decimal, market: Option<&Decimal>) -> EngineResult<Vec<String>> {
    let mut cells = vec![fiat(basis)?];
    match market {
        Some(n) => cells.extend([fiat(n)?, fiat(&num::sub(n, basis)?)?]),
        None => cells.extend(["—".into(), "—".into()]),
    }
    Ok(cells)
}

fn holdings(result: &LedgerResponse, display: &Display, out: &mut Figures) -> EngineResult<()> {
    let mut wallets = BTreeMap::<_, Balance>::new();
    for h in &result.holdings {
        wallets
            .entry((&h.wallet, &h.asset))
            .or_default()
            .add(&h.quantity.0, &h.cost_basis.0)?;
    }
    let mut accounts = BTreeMap::<_, Balance>::new();
    let mut basis = num::zero();
    let mut market = Some(num::zero());
    for ((wallet, asset), held) in wallets {
        if !held.quantity.is_positive() {
            continue;
        }
        let account = display.accounts.get(wallet).ok_or_else(invalid)?;
        accounts
            .entry((account, asset))
            .or_default()
            .add(&held.quantity, &held.basis)?;
        let value = held.value(asset, &display.prices)?;
        basis = num::add(&basis, &held.basis)?;
        market = match (market, &value) {
            (Some(sum), Some(n)) => Some(num::add(&sum, n)?),
            _ => None,
        };
        let mut row = vec![display.wallet(wallet)];
        if !display.private {
            row.push(account.clone());
        }
        row.extend([
            asset.clone(),
            units(asset, &held.quantity)?,
            fiat(&num::div(&held.basis, &held.quantity)?)?,
        ]);
        row.extend(valuation(&held.basis, value.as_ref())?);
        out.push("holdings_by_wallet", row);
    }
    for ((account, asset), held) in &accounts {
        let mut row = vec![
            if display.private {
                String::new()
            } else {
                (*account).clone()
            },
            (*asset).clone(),
            units(asset, &held.quantity)?,
        ];
        row.extend(valuation(
            &held.basis,
            held.value(asset, &display.prices)?.as_ref(),
        )?);
        out.push("holdings_by_account", row);
    }
    let totals = valuation(&basis, market.as_ref())?;
    if !accounts.is_empty() {
        out.push("holdings_by_account.total", totals.clone());
    }
    out.push("holdings", totals);
    Ok(())
}

#[derive(Default)]
struct Flow {
    counts: [usize; 2],
    amounts: [u128; 3],
}

fn flows(input: &LedgerRequest, display: &Display, out: &mut Figures) -> EngineResult<()> {
    let wallets: BTreeMap<_, _> = input
        .wallets
        .iter()
        .map(|w| (&w.id, w.label.as_deref()))
        .collect();
    let mut groups = BTreeMap::<_, Flow>::new();
    for row in &display.observations {
        let name = wallets
            .get(&row.wallet_id)
            .copied()
            .flatten()
            .ok_or_else(invalid)?;
        let asset = &row.asset;
        let side = usize::from(!row.direction.is_inbound());
        let direction = ["inbound", "outbound"][side];
        let amounts = crate::decimal::RowAmounts::from_row(
            direction,
            i128::from(row.amount),
            i128::from(row.fee),
            row.includes_fee,
        );
        let principal = u128::try_from(amounts.principal).map_err(|_| invalid())?;
        for key in [(None, asset), (Some(name), asset)] {
            let flow = groups.entry(key).or_default();
            flow.counts[side] += 1;
            flow.amounts[side] += principal;
            flow.amounts[2] += u128::from(row.fee);
        }
        out.push(
            "transactions",
            vec![
                row.date.clone(),
                display.wallet(name),
                direction.into(),
                asset.clone(),
                raw(asset, principal, false)?,
                raw(asset, row.fee.into(), true)?,
            ],
        );
    }
    for ((wallet, asset), flow) in groups {
        let mut row = vec![];
        if let Some(name) = wallet {
            row.push(display.wallet(name));
        }
        row.push(asset.clone());
        if !display.private {
            row.push((flow.counts[0] + flow.counts[1]).to_string());
        }
        row.extend(flow.counts.map(|n| n.to_string()));
        for (i, n) in flow.amounts.into_iter().enumerate() {
            row.push(raw(asset, n, i == 2)?);
        }
        out.push(
            if wallet.is_some() {
                "flows_by_wallet"
            } else {
                "flows_by_asset"
            },
            row,
        );
    }
    Ok(())
}

/// Project the same successful run used for the annual answers.
pub fn calculate(
    input: &LedgerRequest,
    result: &LedgerResponse,
    display: &Display,
) -> EngineResult<Figures> {
    let mut out = Figures::default();
    out.push(
        "scope",
        vec![
            display.country.clone(),
            display.currency.clone(),
            display.private.to_string(),
        ],
    );
    let rows: BTreeMap<_, _> = input.rows.iter().map(|r| (&r.id, r)).collect();
    if rows.len() != input.rows.len() {
        return Err(invalid());
    }
    let mut groups = BTreeMap::<_, Sales>::new();
    let mut sales = Sales::default();
    let mut all = Sales::default();
    let mut income = num::zero();
    let mut changes = BTreeMap::<_, Balance>::new();
    for entry in &result.entries {
        let (id, asset, quantity, basis) = match entry {
            EntryOut::Acquisition(e) => (
                &e.row,
                &e.asset,
                e.quantity.0.clone(),
                e.fiat_value.0.clone(),
            ),
            EntryOut::TransferLeg(e) => {
                let audit = result.intra_audit.get(e.audit).ok_or_else(invalid)?;
                let pair = input.intra_pairs.get(audit.pair).ok_or_else(invalid)?;
                let asset = &rows.get(&pair.out).ok_or_else(invalid)?.asset;
                let q = if e.entry_type == EntryType::TransferOut {
                    num::neg(&audit.sent.0)?
                } else {
                    audit.received.0.clone()
                };
                (&pair.out, asset, q, num::zero())
            }
            EntryOut::Realized(e) => {
                let row = rows.get(&e.row).ok_or_else(invalid)?;
                let receipt = e.entry_type == EntryType::Income;
                if (receipt || e.entry_type == EntryType::Disposal)
                    && !row.taxability_off
                    && e.at_category.as_deref() != Some(AtCategory::NeuSwap.as_str())
                {
                    all.add(e)?;
                    let mut line = vec![
                        row.ts.raw().get(..10).ok_or_else(invalid)?.into(),
                        display.wallet(&e.wallet),
                        e.asset.clone(),
                        units(&e.asset, &e.quantity.0.abs(&num::CTX)?)?,
                        fiat(&e.proceeds.0)?,
                    ];
                    if receipt {
                        income = num::add(&income, &e.proceeds.0)?;
                        out.push("income", line);
                    } else {
                        sales.add(e)?;
                        groups.entry((&e.wallet, &e.asset)).or_default().add(e)?;
                        line.extend([fiat(&e.cost_basis.0)?, fiat(&e.gain_loss.0)?]);
                        out.push("all_disposals", line);
                    }
                }
                // Income already has an acquisition. The outgoing transfer
                // leg includes the fee's quantity but carries no basis.
                if receipt {
                    continue;
                }
                let q = if e.entry_type == EntryType::TransferFee {
                    num::zero()
                } else {
                    e.quantity.0.clone()
                };
                (&e.row, &e.asset, q, num::neg(&e.cost_basis.0)?)
            }
        };
        let ts = crate::time::Timestamp::from_input(&rows.get(id).ok_or_else(invalid)?.ts.input())?;
        let month = crate::time::utc_date(ts.us).iso()[..7].to_string();
        changes
            .entry((month, asset))
            .or_default()
            .add(&quantity, &basis)?;
    }
    out.push("realized", all.cells()?);
    if out.0.contains_key("income") {
        out.push("income.total", vec![fiat(&income)?]);
    }
    for ((wallet, asset), group) in groups {
        let mut row = vec![
            display.wallet(wallet),
            asset.clone(),
            group.count.to_string(),
        ];
        row.extend(group.cells()?);
        out.push("disposals_by_wallet", row);
    }
    if sales.count != 0 {
        let mut row = vec![sales.count.to_string()];
        row.extend(sales.cells()?);
        out.push("disposals_by_wallet.total", row);
    }
    // History covers each month from the first movement through the
    // report month, even when a zero balance leaves no printed row.
    let first = &changes.keys().next().ok_or_else(invalid)?.0;
    for (expected, month) in (month_index(first)?..).zip(display.months.keys()) {
        if month_index(month)? != expected {
            return Err(invalid());
        }
    }
    let (closing, _) = display.months.last_key_value().ok_or_else(invalid)?;
    out.push("history_end", vec![closing.clone()]);
    let mut changes = changes.into_iter().peekable();
    let mut held = BTreeMap::<_, Balance>::new();
    for (month, prices) in &display.months {
        while changes.peek().is_some_and(|((date, _), _)| date <= month) {
            let ((_, asset), delta) = changes.next().ok_or_else(invalid)?;
            held.entry(asset)
                .or_default()
                .add(&delta.quantity, &delta.basis)?;
        }
        for (asset, balance) in &held {
            if !balance.quantity.is_zero() {
                let value = balance
                    .value(asset, prices)?
                    .as_ref()
                    .map(fiat)
                    .transpose()?;
                out.push(
                    "balance_history",
                    vec![
                        month.clone(),
                        (*asset).clone(),
                        units(asset, &balance.quantity)?,
                        fiat(&balance.basis)?,
                        value.unwrap_or_else(|| "—".into()),
                    ],
                );
            }
        }
    }
    holdings(result, display, &mut out)?;
    flows(input, display, &mut out)?;
    germany::project(input, result, display, &mut out)?;
    us::project(input, result, display, &mut out)?;
    schedules::project(input, result, display, &mut out)?;
    Ok(out)
}

fn month_index(month: &str) -> EngineResult<i32> {
    let date = crate::time::CivilDate::parse(&format!("{month}-01")).ok_or_else(invalid)?;
    Ok(date.year * 12 + date.month as i32)
}

impl Default for Balance {
    fn default() -> Self {
        Self {
            quantity: num::zero(),
            basis: num::zero(),
        }
    }
}

impl Default for Sales {
    fn default() -> Self {
        Self {
            count: 0,
            amounts: std::array::from_fn(|_| num::zero()),
        }
    }
}
