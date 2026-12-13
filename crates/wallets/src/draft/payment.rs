//! Local payment intent. BDK owns input selection, construction, drain and fee
//! calculation. A suggestion can be promoted only by reviewing explicit inputs.
use super::{insufficient, invalid, number, stale, Result};
use bdk_wallet::{
    coin_selection::{LargestFirstCoinSelection, OldestFirstCoinSelection},
    TxOrdering, Wallet,
};
use bitcoin::{Address, Amount, FeeRate, Network, OutPoint, Psbt, Sequence, TxOut};
use serde_json::{json, Value};
use std::collections::BTreeSet;

// A native P2WPKH output alone takes 31 vbytes. The signed weight and
// transport checks below decide how many outputs actually fit.
pub(super) const MAX_PAYEES: usize = 100_000 / 31;
pub(super) const MAX_INPUTS: usize = 128;
pub(super) const DEFAULT_BUDGET: u64 = 10_000;
pub(super) const MAX_BATCH_FEE: u64 = 10_000_000;
pub(super) fn too_large() -> super::AppError {
    super::AppError::new(
        "draft_too_large",
        "Split this payment. The signed transaction or PSBT exceeds the supported size.",
    )
}
fn over_budget() -> super::AppError {
    super::AppError::new(
        "draft_fee_limit",
        "The fee exceeds your chosen payment budget.",
    )
}
const MAX_CANDIDATES: usize = 500;

pub(super) enum Selection {
    Manual,
    Largest,
    Oldest,
}

impl Selection {
    pub fn parse(args: &Value) -> Result<(Self, Vec<OutPoint>)> {
        let outpoint = |v: &Value| {
            v.as_str()
                .filter(|s| s.len() <= 80)
                .and_then(|s| s.parse::<OutPoint>().ok())
                .ok_or_else(invalid)
        };
        let mut points = Vec::new();
        let selection = if args.get("candidates").is_some() || args.get("selection").is_some() {
            if ["outpoint", "additional", "review_id", "send_max"]
                .iter()
                .any(|k| args.get(k).is_some())
            {
                return Err(invalid());
            }
            let candidates = args["candidates"]
                .as_array()
                .filter(|v| (1..=MAX_CANDIDATES).contains(&v.len()))
                .ok_or_else(invalid)?;
            for v in candidates {
                points.push(outpoint(v)?);
            }
            match args["selection"].as_str() {
                Some("largest") => Self::Largest,
                Some("oldest") => Self::Oldest,
                _ => return Err(invalid()),
            }
        } else {
            points.push(outpoint(&args["outpoint"])?);
            if let Some(extra) = args.get("additional") {
                for v in extra
                    .as_array()
                    .filter(|v| v.len() < MAX_INPUTS)
                    .ok_or_else(invalid)?
                {
                    points.push(outpoint(v)?);
                }
            }
            Self::Manual
        };
        if points.iter().collect::<BTreeSet<_>>().len() != points.len() {
            return Err(invalid());
        }
        Ok((selection, points))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Fee {
    Rate(u64), // tenths of a sat/vB, exactly 25 sat/kwu each
    Absolute(Amount),
}

impl Fee {
    pub(super) fn parse(args: &Value, budget: u64) -> Result<Self> {
        match (args.get("sat_vb"), args.get("fee_sat")) {
            (None, Some(_)) => Ok(Self::Absolute(Amount::from_sat(number(
                args, "fee_sat", budget,
            )?))),
            (Some(Value::String(raw)), None) => {
                let (whole, fraction) = match raw.split_once('.') {
                    Some((s, f)) if f.len() == 1 && f.as_bytes()[0].is_ascii_digit() => {
                        (s, u64::from(f.as_bytes()[0] - b'0'))
                    }
                    Some(_) => return Err(invalid()),
                    None => (raw.as_str(), 0),
                };
                if whole.len() > 3 || !whole.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(invalid());
                }
                let rate = whole.parse::<u64>().map_err(|_| invalid())? * 10 + fraction;
                if !(10..=1000).contains(&rate) {
                    return Err(invalid());
                }
                Ok(Self::Rate(rate))
            }
            _ => Err(invalid()),
        }
    }
}

pub(super) struct Payment {
    payees: Vec<(Address, Amount)>,
    max: bool,
    fee: Fee,
    budget: u64,
    rbf: bool,
}

impl Payment {
    pub(super) fn bump(
        payees: Vec<(Address, Amount)>,
        child: bool,
        fee: Amount,
        budget: u64,
    ) -> Self {
        Self {
            payees,
            max: child,
            fee: Fee::Absolute(fee),
            budget,
            rbf: true,
        }
    }

    pub fn parse(args: &Value, network: Network) -> Result<Self> {
        let max = match args.get("send_max") {
            Some(Value::Bool(true)) => true,
            None => false,
            _ => return Err(invalid()),
        };
        let rows = if let Some(payees) = args.get("recipients") {
            if max || args.get("recipient").is_some() || args.get("amount_sat").is_some() {
                return Err(invalid());
            }
            let v = payees
                .as_array()
                .filter(|v| (2..=MAX_PAYEES).contains(&v.len()))
                .ok_or_else(invalid)?;
            if v.iter().any(|r| r.as_object().is_none_or(|o| o.len() != 2)) {
                return Err(invalid());
            }
            v.as_slice()
        } else {
            std::slice::from_ref(args)
        };
        let budget = if args.get("batch_fee_limit_sat").is_some() {
            if rows.len() < 2 {
                return Err(invalid());
            }
            number(args, "batch_fee_limit_sat", MAX_BATCH_FEE)?
        } else {
            DEFAULT_BUDGET
        };
        let mut payees = Vec::with_capacity(rows.len());
        let mut unique = BTreeSet::new();
        let mut total = Amount::ZERO;
        for row in rows {
            let address = row["recipient"]
                .as_str()
                .filter(|s| s.len() <= 128)
                .and_then(|s| s.parse::<Address<_>>().ok())
                .and_then(|a| a.require_network(network).ok())
                .filter(Address::is_spend_standard)
                .ok_or_else(invalid)?;
            let script = address.script_pubkey();
            if !unique.insert(script.clone()) {
                return Err(invalid());
            }
            let amount = if max {
                if row.get("amount_sat").is_some() {
                    return Err(invalid());
                }
                Amount::ZERO
            } else {
                let amount =
                    Amount::from_sat(number(row, "amount_sat", Amount::MAX_MONEY.to_sat())?);
                if amount < script.minimal_non_dust() {
                    return Err(insufficient());
                }
                amount
            };
            total = total
                .checked_add(amount)
                .filter(|n| *n <= Amount::MAX_MONEY)
                .ok_or_else(invalid)?;
            payees.push((address, amount));
        }
        let rbf = match args.get("rbf") {
            None => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(invalid()),
        };
        Ok(Self {
            payees,
            max,
            fee: Fee::parse(args, budget)?,
            budget,
            rbf,
        })
    }

    /// Suggestions have no review authority. Restrict BDK to the exact pool
    /// shown by this wallet or address. Check the actual selection again below.
    pub fn create(
        &self,
        wallet: &mut Wallet,
        points: &[OutPoint],
        change: &Address,
        selection: &Selection,
    ) -> Result<Psbt> {
        if self.payees.iter().any(|(a, _)| a == change) {
            return Err(insufficient());
        }
        let excluded = if matches!(selection, Selection::Manual) {
            Vec::new()
        } else {
            let pool: BTreeSet<_> = points.iter().copied().collect();
            wallet
                .list_unspent()
                .filter_map(|u| (!pool.contains(&u.outpoint)).then_some(u.outpoint))
                .collect()
        };
        let mut b = wallet.build_tx();
        if matches!(selection, Selection::Manual) {
            b.add_utxos(points)
                .map_err(|_| stale())?
                .manually_selected_only();
        } else {
            b.unspendable(excluded).exclude_unconfirmed();
        }
        if self.max {
            b.drain_to(self.payees[0].0.script_pubkey());
        } else {
            for (addr, amount) in &self.payees {
                b.add_recipient(addr.script_pubkey(), *amount);
            }
            b.drain_to(change.script_pubkey());
        }
        match self.fee {
            Fee::Rate(rate) => b.fee_rate(FeeRate::from_sat_per_kwu(rate * 25)),
            Fee::Absolute(amount) => b.fee_absolute(amount),
        };
        if !self.rbf {
            b.set_exact_sequence(Sequence::ENABLE_LOCKTIME_NO_RBF);
        }
        b.ordering(TxOrdering::Untouched);
        match selection {
            Selection::Manual => b.finish(),
            Selection::Largest => b.coin_selection(LargestFirstCoinSelection).finish(),
            Selection::Oldest => b.coin_selection(OldestFirstCoinSelection).finish(),
        }
        .map_err(|_| insufficient())
    }

    /// Validate every script, order, value and fee independently of the builder.
    /// No dust remainder may silently become an extra miner fee.
    pub fn inspect(
        &self,
        psbt: &Psbt,
        change: &Address,
        total: Amount,
        vsize: u64,
    ) -> Result<Value> {
        let tx = &psbt.unsigned_tx;
        if vsize > bitcoin::Transaction::MAX_STANDARD_WEIGHT.to_vbytes_floor()
            || tx.input.len() > MAX_INPUTS
        {
            return Err(too_large());
        }
        if tx.input.is_empty()
            || tx.input.iter().any(|i| i.sequence.is_rbf() != self.rbf)
            || !psbt.xpub.is_empty()
        {
            return Err(stale());
        }
        if tx.output.len() != self.payees.len() + usize::from(!self.max) {
            return Err(insufficient());
        }
        let mut paid = Amount::ZERO;
        let mut destinations = Vec::new();
        for (
            (addr, expected),
            TxOut {
                script_pubkey,
                value,
            },
        ) in self.payees.iter().zip(&tx.output)
        {
            if *script_pubkey != addr.script_pubkey()
                || (!self.max && value != expected)
                || *value < script_pubkey.minimal_non_dust()
            {
                return Err(stale());
            }
            paid = paid.checked_add(*value).ok_or_else(stale)?;
            destinations.push(json!({"recipient":addr.to_string(),"amount_sat":value.to_sat()}));
        }
        let remainder = if self.max {
            Amount::ZERO
        } else {
            let out = tx.output.last().ok_or_else(stale)?;
            if out.script_pubkey != change.script_pubkey()
                || out.value < out.script_pubkey.minimal_non_dust()
            {
                return Err(stale());
            }
            out.value
        };
        let fee = psbt.fee().map_err(|_| stale())?;
        if paid.checked_add(remainder).and_then(|n| n.checked_add(fee)) != Some(total) {
            return Err(stale());
        }
        if fee.to_sat() > self.budget && self.payees.len() > 1 {
            return Err(over_budget());
        }
        if fee == Amount::ZERO
            || fee.to_sat() > self.budget
            || fee.to_sat() > paid.to_sat() / 10
            || fee.to_sat() > vsize * 100
        {
            return Err(insufficient());
        }
        let mut data = json!({
            "amount_sat":paid.to_sat(), "change_sat":remainder.to_sat(), "fee_sat":fee.to_sat(),
            "recipient":null, "change":null, "sat_vb":null
        });
        if self.budget != DEFAULT_BUDGET {
            data["batch_fee_limit_sat"] = json!(self.budget);
        }
        if self.max {
            data["send_max"] = json!(true);
        } else {
            data["change"] = json!(change.to_string());
        }
        if destinations.len() == 1 {
            data["recipient"] = destinations[0]["recipient"].take();
        } else {
            data["recipients"] = json!(destinations);
        }
        match self.fee {
            Fee::Rate(n) if n % 10 == 0 => data["sat_vb"] = json!(n / 10),
            Fee::Rate(n) => data["rate_tenths"] = json!(n),
            Fee::Absolute(exact) => {
                if exact != fee || !(vsize..=100 * vsize).contains(&exact.to_sat()) {
                    return Err(insufficient());
                }
                data["absolute_fee"] = json!(true);
            }
        }
        Ok(data)
    }
}

/// The maximum signed size for the supported native SegWit policies.
/// rust-bitcoin's unsigned weight omits marker/flag and the empty witness
/// counts. Miniscript supplies the satisfaction delta per descriptor.
pub(super) fn max_vbytes(wallet: &Wallet, psbt: &Psbt) -> Result<u64> {
    let tx = &psbt.unsigned_tx;
    if tx.input.len() != psbt.inputs.len() {
        return Err(stale());
    }
    let mut wu = tx.weight().to_wu() + 2;
    for (input, metadata) in tx.input.iter().zip(&psbt.inputs) {
        // An RBF replacement deliberately reuses spent outputs. Ownership
        // and spendability are checked separately for each construction mode.
        let output = wallet
            .tx_graph()
            .get_txout(input.previous_output)
            .ok_or_else(stale)?;
        if metadata.witness_utxo.as_ref() != Some(output) {
            return Err(stale());
        }
        let (branch, _) = wallet
            .derivation_of_spk(output.script_pubkey.clone())
            .ok_or_else(stale)?;
        let weight = wallet
            .public_descriptor(branch)
            .max_weight_to_satisfy()
            .map_err(|_| stale())?;
        wu += 1 + weight.to_wu();
    }
    Ok(bitcoin::Weight::from_wu(wu).to_vbytes_ceil())
}
