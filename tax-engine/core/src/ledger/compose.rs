//! Composition (design §4.8): one computed asset's part of the journal
//! ledger, as the adapter composes it from the lot engine's results
//! (`_append_rp2_journal_entries`, `_accumulate_asset_holdings`, and
//! `_build_tax_summary_rows`, `tests/tax_oracle/adapter.py:1388-1666`; the
//! fragment values of `kassiber/core/engines/explanation.py`):
//!
//! - an acquisition per visible lot, in lot order, at its effective basis,
//!   with its unit cost;
//! - the realized entries: the gain/loss fragments grouped by their taxable
//!   event and holding period, in the order each group first appears, each
//!   the sum of its fragments from `Decimal("0")`. An earn receipt is
//!   income, a move whose fee is taxable is a transfer fee, a fee-only spend
//!   is a fee, and everything else a disposal. A fee or transfer fee
//!   realizes no gain (its proceeds are its basis), and every realized
//!   quantity but income's is negated. On an Austrian book every fragment,
//!   fees and income included, has the lot engine's category, which the
//!   row's overrides may replace or clear (`adapter.py:1453-1471`); the
//!   first fragment whose classification failed fails the composition.
//!   Fragments group by their category and consumed regime, so one event
//!   can give several entries. Outflow descriptions retain the consumed
//!   regime before overrides; fees drop their category after that split
//!   (A map §9.9);
//! - the two legs of each move the walk booked, in audit order;
//! - holdings: each positive balance of a wallet with a label, valued at
//!   the open lots' average basis;
//! - the tax summary: the yearly totals without fees and moves, by year,
//!   type, and holding period.
//!
//! Every sum and product is CPython's, one 32-digit step each, and every
//! comparison exact, as the adapter computes them on plain `Decimal`s. The
//! reader (`kassiber/core/engines/ledger_response.py`) adds what is not tax
//! logic: ids, wallet and account references, times, floats, and each
//! fragment's row facts, and an Austrian category's Kennzahl.

use std::collections::{HashMap, HashSet};

use crate::decimal::Decimal;
use crate::entry::{Detail, Entry, TransactionType};
use crate::error::{EngineError, EngineResult};
use crate::manifest::{EntryType, NON_REPORTABLE_CATEGORY_OVERRIDES};
use crate::model::{AssetOutput, Dec, EntryKind, GainLossOut, GiftLosses};
use crate::num;
use crate::par;

use super::request::{Country, Row};
use super::response::{
    AcquisitionOut, AuditOut, EntryOut, FragmentEvent, FragmentLot, FragmentOut, HoldingOut,
    RealizedOut, SummaryOut, TransferLegOut,
};
use super::run::Book;
use super::walk::BuiltEntries;

/// One asset's journal entries, holdings, and tax-summary rows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Composed {
    pub entries: Vec<EntryOut>,
    pub holdings: Vec<HoldingOut>,
    pub tax_summary: Vec<SummaryOut>,
}

/// One computed asset: the walk's entries, the lot engine's results, and
/// the asset's audit rows, which start at `first_audit` in the response.
pub(crate) struct ComputedAsset<'c> {
    pub entries: &'c BuiltEntries,
    pub output: &'c AssetOutput,
    pub audit: &'c [AuditOut],
    pub first_audit: usize,
}

/// Composes one computed asset, failing where the adapter's composition
/// does: its entries, then its holdings.
pub(crate) fn compose(book: &Book, asset: &ComputedAsset) -> EngineResult<Composed> {
    let composer = Composer::new(book, asset);
    let mut entries = composer.acquisitions()?;
    entries.extend(composer.realized()?);
    entries.extend(composer.transfer_legs());
    let holdings = composer.holdings()?;
    Ok(Composed {
        entries,
        holdings,
        tax_summary: composer.tax_summary(),
    })
}

/// Items per worker when composition runs concurrently.
const PARALLEL_CHUNK: usize = 256;

fn internal(message: &str) -> EngineError {
    EngineError::runtime(format!("Internal error: {message}"))
}

/// The wallet label an entry's journal rows are booked to (`_wallet_for`):
/// the account an acquisition or disposal names, a move's source.
fn wallet_label(entry: &Entry) -> &str {
    match &entry.detail {
        Detail::In { exchange, .. } | Detail::Out { exchange, .. } => exchange,
        Detail::Intra { from_exchange, .. } => from_exchange,
    }
}

/// An entry's description: its notes. The walk composes notes for every
/// entry, and they are never empty (an event's text falls back to its row
/// id, a move's to `Transfer <from> -> <to>`), so the adapter's fallback to
/// the row's description is never taken.
fn description(entry: &Entry) -> EngineResult<String> {
    if entry.notes.is_empty() {
        return Err(internal("an entry without notes"));
    }
    Ok(entry.notes.clone())
}

/// The category an Austrian fragment reports after its row's overrides
/// (`adapter.py:1458-1470`): with taxability off, a non-reportable override
/// is kept and anything else clears the category; the override `none`
/// clears it too; any other override replaces it.
fn overridden(row: &Row, category: String) -> Option<String> {
    let chosen = row.category_override.as_deref();
    match chosen {
        Some(chosen)
            if row.taxability_off && NON_REPORTABLE_CATEGORY_OVERRIDES.contains(&chosen) =>
        {
            Some(chosen.to_owned())
        }
        _ if row.taxability_off => None,
        Some("none") => None,
        Some(chosen) => Some(chosen.to_owned()),
        None => Some(category),
    }
}

/// One realized entry while its fragments are summed.
struct Realized {
    entry_type: EntryType,
    row: String,
    wallet: String,
    asset: String,
    description: String,
    long_term: bool,
    /// The Austrian category after the overrides.
    at_category: Option<String>,
    consumed_regime: Option<&'static str>,
    quantity: Decimal,
    cost_basis: Decimal,
    proceeds: Decimal,
    gain_loss: Decimal,
    /// The fragments' expenses, when any has them.
    expenses: Option<Decimal>,
    sale: bool,
    /// The event is a gift or donation.
    gift: bool,
    /// Why the event's value is not its price.
    valuation: Option<&'static str>,
    fragments: Vec<FragmentOut>,
}

/// An entry the walk built, and the row whose time it has.
#[derive(Clone, Copy)]
struct Built<'c> {
    entry: &'c Entry,
    row: usize,
}

struct Composer<'c, 'a> {
    book: &'c Book<'a>,
    asset: &'c ComputedAsset<'c>,
    /// The walk's entries by row number (unique within an asset).
    by_number: HashMap<i64, Built<'c>>,
    /// Each visible lot's effective basis, by row number.
    basis: HashMap<i64, &'c Decimal>,
}

impl<'c, 'a> Composer<'c, 'a> {
    fn new(book: &'c Book<'a>, asset: &'c ComputedAsset<'c>) -> Self {
        let by_number = asset
            .entries
            .entries
            .iter()
            .zip(&asset.entries.built)
            .map(|(entry, built)| {
                let built = Built {
                    entry,
                    row: built.row,
                };
                (entry.row, built)
            })
            .collect();
        let output = asset.output;
        let basis = output
            .in_transactions
            .iter()
            .zip(&output.in_fiat_in_with_fee)
            .map(|(row, basis)| (*row, &basis.0))
            .collect();
        Composer {
            book,
            asset,
            by_number,
            basis,
        }
    }

    fn entry(&self, number: i64, kind: EntryKind) -> EngineResult<Built<'c>> {
        match self.by_number.get(&number) {
            Some(&built) if built.entry.kind == kind => Ok(built),
            _ => Err(internal("the lot engine returned an unknown entry")),
        }
    }

    fn row_id(&self, built: Built) -> String {
        self.book.rows[built.row].id.clone()
    }

    /// A lot's effective basis (`get_in_transaction_fiat_in_with_fee`): the
    /// lot engine's, else the lot's own.
    fn lot_basis(&self, lot: &'c Entry) -> EngineResult<&'c Decimal> {
        match self.basis.get(&lot.row) {
            Some(basis) => Ok(basis),
            None => lot
                .fiat_in_with_fee()
                .ok_or_else(|| internal("a lot is not an acquisition")),
        }
    }

    /// An Austrian fragment's category (`_classify_at_disposal`): the lot
    /// engine's, or the failure it recorded for it, raised here.
    fn classify(gain_loss: &GainLossOut) -> EngineResult<String> {
        if let Some(error) = &gain_loss.at_category_error {
            return Err(EngineError::new(error.class, error.message.clone()));
        }
        gain_loss.at_category.clone().ok_or_else(|| {
            EngineError::runtime(
                "Internal error: the engine returned no Austrian category for this gain/loss",
            )
        })
    }

    /// An entry's `crypto_fee` and `fiat_fee`, as `check_entry` derives
    /// them: every kind stores both.
    fn fees(entry: &Entry) -> (&Decimal, &Decimal) {
        match &entry.detail {
            Detail::In {
                crypto_fee,
                fiat_fee,
                ..
            }
            | Detail::Out {
                crypto_fee,
                fiat_fee,
                ..
            }
            | Detail::Intra {
                crypto_fee,
                fiat_fee,
                ..
            } => (crypto_fee, fiat_fee),
        }
    }

    fn crypto_in(lot: &Entry) -> EngineResult<&Decimal> {
        lot.crypto_in()
            .ok_or_else(|| internal("a lot is not an acquisition"))
    }

    /// An acquisition per visible lot, in lot order. Each is its lot's own,
    /// so they are composed concurrently and taken in lot order, up to the
    /// first failure.
    fn acquisitions(&self) -> EngineResult<Vec<EntryOut>> {
        let output = self.asset.output;
        let lots: Vec<(i64, &Dec)> = output
            .in_transactions
            .iter()
            .copied()
            .zip(&output.in_fiat_in_with_fee)
            .collect();
        par::map(&lots, PARALLEL_CHUNK, |&(number, basis)| {
            self.acquisition(number, basis)
        })
        .into_iter()
        .map(par::unwrap)
        .collect()
    }

    /// The acquisition of the lot `number`, at its effective basis.
    fn acquisition(&self, number: i64, basis: &Dec) -> EngineResult<EntryOut> {
        let built = self.entry(number, EntryKind::In)?;
        let lot = built.entry;
        let quantity = Self::crypto_in(lot)?;
        let unit_cost = num::div(&basis.0, quantity)?;
        Ok(EntryOut::Acquisition(AcquisitionOut {
            entry_type: EntryType::Acquisition,
            row: self.row_id(built),
            wallet: wallet_label(lot).to_owned(),
            asset: lot.asset.clone(),
            quantity: Dec(quantity.clone()),
            fiat_value: basis.clone(),
            unit_cost: Dec(unit_cost),
            description: description(lot)?,
        }))
    }

    /// The fragment's values and the facts of its event and lot.
    fn fragment(&self, gain_loss: &GainLossOut, event: Built<'c>) -> EngineResult<FragmentOut> {
        let lot = match gain_loss.lot {
            None => None,
            Some(number) => {
                let built = self.entry(number, EntryKind::In)?;
                let (crypto_fee, fiat_fee) = Self::fees(built.entry);
                Some(FragmentLot {
                    row: self.row_id(built),
                    spot_price: Dec(built.entry.spot_price.clone()),
                    fiat_fee: Dec(fiat_fee.clone()),
                    crypto_fee: Dec(crypto_fee.clone()),
                    basis: Dec(self.lot_basis(built.entry)?.clone()),
                    crypto_in: Dec(Self::crypto_in(built.entry)?.clone()),
                })
            }
        };
        let (crypto_fee, fiat_fee) = Self::fees(event.entry);
        Ok(FragmentOut {
            crypto_amount: gain_loss.crypto_amount.clone(),
            cost_basis: gain_loss.fiat_cost_basis.clone(),
            proceeds: gain_loss.proceeds.clone(),
            gain_loss: gain_loss.fiat_gain.clone(),
            unit_basis_override: gain_loss.unit_cost_basis_override.clone(),
            expenses: gain_loss.expenses.clone(),
            event: FragmentEvent {
                row: self.row_id(event),
                spot_price: Dec(event.entry.spot_price.clone()),
                fiat_fee: Dec(fiat_fee.clone()),
                crypto_fee: Dec(crypto_fee.clone()),
            },
            lot,
        })
    }

    /// The realized entries, in the order their groups first appear.
    fn realized(&self) -> EngineResult<Vec<EntryOut>> {
        // The moves the walk booked, by their out leg (`audit_by_rp2_id`).
        let audited: HashSet<&str> = self
            .asset
            .audit
            .iter()
            .map(|audit| self.book.request.intra_pairs[audit.pair].out.as_str())
            .collect();
        let austrian = matches!(self.book.request.policy.country, Country::At { .. });
        // By taxable event (row number), holding period, and on an Austrian
        // book category, in the order they first appear.
        let mut groups: Vec<Realized> = Vec::new();
        let mut positions = HashMap::new();
        // Each fragment depends only on its own gain/loss row, so the
        // fragments are built concurrently and each is taken where the loop
        // builds it.
        let gain_losses = &self.asset.output.gain_losses;
        let fragments = par::map(gain_losses, PARALLEL_CHUNK, |gain_loss| {
            let event = self.entry(gain_loss.event.row, gain_loss.event.kind)?;
            self.fragment(gain_loss, event)
        });
        for (gain_loss, fragment) in gain_losses.iter().zip(fragments) {
            let event = self.entry(gain_loss.event.row, gain_loss.event.kind)?;
            let entry = event.entry;
            let kind = entry.transaction_type;
            let booked_move = audited.contains(entry.unique_id.as_str());
            let entry_type = if kind.is_earn() {
                EntryType::Income
            } else if booked_move && kind == TransactionType::Move {
                EntryType::TransferFee
            } else if kind == TransactionType::Fee {
                EntryType::Fee
            } else {
                EntryType::Disposal
            };
            let mut consumed_regime = None;
            let at_category = if austrian {
                let category = Self::classify(gain_loss)?;
                if entry_type != EntryType::Income {
                    consumed_regime = Some(if category.starts_with("alt") {
                        "alt"
                    } else {
                        "neu"
                    });
                }
                // The overrides of the event's row (an event's own, a
                // move's out leg).
                overridden(&self.book.rows[event.row], category)
            } else {
                None
            };
            let key = (
                entry.row,
                gain_loss.long_term,
                at_category.clone(),
                consumed_regime,
            );
            let position = match positions.get(&key) {
                Some(&position) => position,
                None => {
                    positions.insert(key, groups.len());
                    groups.push(Realized {
                        entry_type,
                        row: self.row_id(event),
                        wallet: wallet_label(entry).to_owned(),
                        asset: entry.asset.clone(),
                        description: description(entry)?,
                        long_term: gain_loss.long_term,
                        at_category,
                        consumed_regime,
                        quantity: num::zero(),
                        cost_basis: num::zero(),
                        proceeds: num::zero(),
                        gain_loss: num::zero(),
                        expenses: None,
                        sale: kind == TransactionType::Sell,
                        gift: matches!(kind, TransactionType::Gift | TransactionType::Donate),
                        valuation: entry.country.valuation,
                        fragments: Vec::new(),
                    });
                    groups.len() - 1
                }
            };
            let fragment = par::unwrap(fragment)?;
            let group = &mut groups[position];
            group.fragments.push(fragment);
            group.quantity = num::add(&group.quantity, &gain_loss.crypto_amount.0)?;
            group.cost_basis = num::add(&group.cost_basis, &gain_loss.fiat_cost_basis.0)?;
            group.proceeds = num::add(&group.proceeds, &gain_loss.proceeds.0)?;
            group.gain_loss = num::add(&group.gain_loss, &gain_loss.fiat_gain.0)?;
            if let Some(expenses) = &gain_loss.expenses {
                let sum = group.expenses.take().unwrap_or_else(num::zero);
                group.expenses = Some(num::add(&sum, &expenses.0)?);
            }
        }
        groups
            .into_iter()
            .map(|group| {
                // Fees reduce the balance and its basis but realize nothing,
                // and report no category, unless the country disposes of
                // fee units at their value.
                let fee = matches!(group.entry_type, EntryType::Fee | EntryType::TransferFee)
                    && !self.book.country.fee_units().realize();
                let (proceeds, gain_loss, at_category) = if fee {
                    (group.cost_basis.clone(), num::zero(), None)
                } else {
                    (group.proceeds, group.gain_loss, group.at_category)
                };
                // A country may count no loss on a gift: the loss is reported
                // and marked.
                let loss_deductible = (group.gift
                    && self.book.country.gifts().losses == GiftLosses::NotDeductible
                    && gain_loss < num::zero())
                .then_some(false);
                let quantity = if group.entry_type == EntryType::Income {
                    group.quantity
                } else {
                    num::neg(&group.quantity)?
                };
                Ok(EntryOut::Realized(RealizedOut {
                    entry_type: group.entry_type,
                    is_sale: group.sale,
                    row: group.row,
                    wallet: group.wallet,
                    asset: group.asset,
                    quantity: Dec(quantity),
                    proceeds: Dec(proceeds),
                    cost_basis: Dec(group.cost_basis),
                    gain_loss: Dec(gain_loss),
                    description: if let Some(regime) = group.consumed_regime {
                        std::iter::once(format!("at_regime={regime}"))
                            .chain(
                                group
                                    .description
                                    .split(|c: char| {
                                        c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
                                    })
                                    .filter(|t| !t.is_empty())
                                    .filter(|token| !token.starts_with("at_regime="))
                                    .map(str::to_owned),
                            )
                            .collect::<Vec<_>>()
                            .join(" ")
                    } else {
                        group.description
                    },
                    at_category,
                    capital_gains_type: if group.long_term { "long" } else { "short" },
                    expenses: group.expenses.map(Dec),
                    loss_deductible,
                    valuation: group.valuation,
                    fragments: group.fragments,
                }))
            })
            .collect()
    }

    /// The out and in leg of each booked move, in audit order.
    fn transfer_legs(&self) -> Vec<EntryOut> {
        (0..self.asset.audit.len())
            .flat_map(|index| {
                let audit = self.asset.first_audit + index;
                [EntryType::TransferOut, EntryType::TransferIn]
                    .map(|entry_type| EntryOut::TransferLeg(TransferLegOut { entry_type, audit }))
            })
            .collect()
    }

    /// Each positive balance of a labelled wallet, at the open lots' average
    /// basis (`_accumulate_asset_holdings`).
    fn holdings(&self) -> EngineResult<Vec<HoldingOut>> {
        let output = self.asset.output;
        if let Some(wallets) = &output.wallet_holdings {
            // The wallet pool scope knows each wallet's own lots: their basis,
            // not an allocation at the asset's average.
            return Ok(self.labelled(wallets.iter().map(|wallet| {
                (
                    wallet.exchange.as_str(),
                    wallet.quantity.0.clone(),
                    wallet.cost_basis.0.clone(),
                )
            })));
        }
        let one = Decimal::from(1u8);
        let mut total_quantity = num::zero();
        let mut total_cost_basis = num::zero();
        for position in &output.open_positions {
            let remaining = num::sub(&one, &position.sold_percentage.0)?;
            if remaining <= num::zero() {
                continue;
            }
            let lot = self.entry(position.row, EntryKind::In)?.entry;
            let quantity = num::mul(Self::crypto_in(lot)?, &remaining)?;
            total_quantity = num::add(&total_quantity, &quantity)?;
            let cost_basis = num::mul(&position.fiat_in_with_fee.0, &remaining)?;
            total_cost_basis = num::add(&total_cost_basis, &cost_basis)?;
        }
        if total_quantity <= num::zero() {
            return Ok(Vec::new());
        }
        let average = num::div(&total_cost_basis, &total_quantity)?;
        // The reader books by label (`wallet_refs_by_label`): a balance of
        // a wallet without a label is skipped.
        let labels: HashSet<&str> = self
            .book
            .request
            .wallets
            .iter()
            .filter_map(|wallet| wallet.label.as_deref())
            .filter(|label| !label.is_empty())
            .collect();
        let mut holdings = Vec::new();
        for balance in &output.balances {
            if !labels.contains(balance.exchange.as_str()) {
                continue;
            }
            let quantity = &balance.final_balance.0;
            if *quantity <= num::zero() {
                continue;
            }
            holdings.push(HoldingOut {
                asset: output.asset.clone(),
                wallet: balance.exchange.clone(),
                quantity: Dec(quantity.clone()),
                cost_basis: Dec(num::mul(quantity, &average)?),
            });
        }
        Ok(holdings)
    }

    /// Holdings of labelled wallets with a positive quantity, in the given
    /// order.
    fn labelled<'w>(
        &self,
        wallets: impl Iterator<Item = (&'w str, Decimal, Decimal)>,
    ) -> Vec<HoldingOut> {
        let labels: HashSet<&str> = self
            .book
            .request
            .wallets
            .iter()
            .filter_map(|wallet| wallet.label.as_deref())
            .filter(|label| !label.is_empty())
            .collect();
        wallets
            .filter(|(wallet, quantity, _)| labels.contains(wallet) && *quantity > num::zero())
            .map(|(wallet, quantity, cost_basis)| HoldingOut {
                asset: self.asset.output.asset.clone(),
                wallet: wallet.to_owned(),
                quantity: Dec(quantity),
                cost_basis: Dec(cost_basis),
            })
            .collect()
    }

    /// The yearly totals without fees and moves, by year, type, and holding
    /// period (`_build_tax_summary_rows`). A country that disposes of fee
    /// units at their value keeps its fee and move rows.
    fn tax_summary(&self) -> Vec<SummaryOut> {
        let output = self.asset.output;
        let fees = self.book.country.fee_units().realize();
        let mut rows: Vec<SummaryOut> = output
            .yearly
            .iter()
            .filter(|yearly| fees || !matches!(yearly.transaction_type, "fee" | "move"))
            .map(|yearly| SummaryOut {
                year: yearly.year,
                asset: output.asset.clone(),
                transaction_type: yearly.transaction_type,
                long_term: yearly.long_term,
                quantity: yearly.crypto_amount.clone(),
                proceeds: yearly.fiat_amount.clone(),
                cost_basis: yearly.fiat_cost_basis.clone(),
                gain_loss: yearly.fiat_gain_loss.clone(),
                expenses: yearly.expenses.clone(),
            })
            .collect();
        rows.sort_by_key(|row| (row.year, row.transaction_type, row.long_term));
        rows
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::ledger::request::LedgerRequest;
    use crate::ledger::response::{EntryOut, PARALLEL_ITEMS};
    use crate::ledger::run::ledger;
    use crate::time::CivilDate;

    // Small books through the whole pipeline. Every expectation is
    // what the oracle gives for the same rows (a projection built with
    // `tests/tax_ledger_generator.py`'s `projected` and `direct`, compared
    // with `tests/tax_engine_compare.py`: production equals the oracle on
    // each); the row texts here are the row ids instead.

    /// A parsed timestamp at midnight UTC on `date` (`YYYY-MM-DD`).
    fn ts(date: &str) -> Value {
        let days = CivilDate::parse(date).expect("a date").to_days();
        let year: i32 = date[..4].parse().expect("a year");
        json!({
            "raw": format!("{date}T00:00:00Z"),
            "us": days * 86_400 * 1_000_000,
            "offset_s": 0,
            "date": date,
            "year": year,
            "vienna_date": date,
            "display": format!("{date} 00:00:00+00:00"),
            "iso": format!("{date}T00:00:00+00:00"),
        })
    }

    /// A BTC row priced at 40000, whose id is its transaction (anchor)
    /// unless `fields` says otherwise.
    fn row(
        id: &str,
        wallet: &str,
        direction: &str,
        date: &str,
        amount: u64,
        fields: Value,
    ) -> Value {
        let mut row = json!({
            "id": format!("custody-tax:{id}"),
            "anchor": id,
            "asset": "BTC",
            "wallet_id": wallet,
            "direction": direction,
            "ts": ts(date),
            "cutoff_instant": {"us": ts(date)["us"]},
            "amount_msat": amount,
            "fee_msat": 0,
            "rate": "40000E0",
            "value": null,
            "coarse": false,
            "kind": if direction == "inbound" { "buy" } else { "sell" },
            "text": id,
            "regime_override": null,
            "category_override": null,
            "taxability_off": false,
            "privacy_hop": false,
            "hold": null,
            "chain_order": null,
        });
        for (key, value) in fields.as_object().expect("fields") {
            row[key] = value.clone();
        }
        row
    }

    /// The two legs of a move of `amount` from `from` to `to`.
    fn legs(id: &str, from: &str, to: &str, date: &str, amount: u64, fields: Value) -> [Value; 2] {
        let mut out = row(
            &format!("{id}-out"),
            from,
            "outbound",
            date,
            amount,
            fields.clone(),
        );
        let mut inbound = row(&format!("{id}-in"), to, "inbound", date, amount, fields);
        for leg in [&mut out, &mut inbound] {
            leg["anchor"] = json!(id);
            leg["kind"] = json!("transfer");
        }
        inbound["fee_msat"] = json!(0);
        [out, inbound]
    }

    fn pair(id: &str) -> Value {
        json!({
            "out": format!("custody-tax:{id}-out"),
            "in": format!("custody-tax:{id}-in"),
            "source": "reviewed_custody_component",
            "group_id": null,
        })
    }

    fn request(method: Value, label: &str, rows: Vec<Value>, pairs: Vec<Value>) -> LedgerRequest {
        book_request(
            json!({"kind": "generic", "long_term_days": 365}),
            method,
            label,
            rows,
            pairs,
        )
    }

    fn austrian(method: &str, rows: Vec<Value>, pairs: Vec<Value>) -> LedgerRequest {
        book_request(json!({"kind": "at"}), json!(method), method, rows, pairs)
    }

    fn book_request(
        country: Value,
        method: Value,
        label: &str,
        rows: Vec<Value>,
        pairs: Vec<Value>,
    ) -> LedgerRequest {
        serde_json::from_value(json!({
            "schema_version": 2,
            "operation": "ledger",
            "policy": {
                "country": country,
                "method": method,
                "method_label": label,
                "require_coarse_review": false,
            },
            "config": {
                "assets": ["BTC", "LBTC"],
                "exchanges": ["Cold", "Exchange", "Hot", "Liquid"],
                "holders": ["Default"],
            },
            "holder": "Default",
            "wallets": [
                {"id": "A", "label": "Cold"},
                {"id": "B", "label": "Hot"},
                {"id": "C", "label": "Exchange"},
                {"id": "L", "label": "Liquid"},
            ],
            "rows": rows,
            "intra_pairs": pairs,
            "cross_asset_pairs": [],
        }))
        .expect("a request")
    }

    #[test]
    fn replay_respects_global_order_and_country_boundaries() {
        let q = 100_000_000_000;
        let mut rows = vec![
            row(
                "low",
                "A",
                "inbound",
                "2024-01-01",
                q,
                json!({"rate":"20000E0"}),
            ),
            row(
                "high",
                "A",
                "inbound",
                "2024-02-01",
                q,
                json!({"rate":"80000E0"}),
            ),
            row(
                "sold",
                "A",
                "outbound",
                "2024-03-01",
                q,
                json!({"rate":"100000E0"}),
            ),
        ];
        rows.extend(legs(
            "m",
            "A",
            "B",
            "2024-03-01",
            q / 2,
            json!({"fee_msat":q/10}),
        ));
        let base = request(json!("fifo"), "FIFO", rows, vec![pair("m")]);
        let schedule =
            serde_json::from_value(json!({"name":"future","from_year":{"2027":"hifo"}})).unwrap();
        let preview = crate::scenarios::replay(&base, &schedule).unwrap();
        assert_eq!(
            serde_json::to_value(preview.ledger.entries).unwrap(),
            run(&base)["entries"]
        );
        let us = book_request(
            json!({"kind":"us"}),
            json!("fifo"),
            "FIFO",
            vec![
                row("buy", "A", "inbound", "2024-01-01", q, json!({})),
                row("sell", "A", "outbound", "2025-01-01", q, json!({})),
            ],
            vec![],
        );
        assert!(crate::scenarios::replay(&us, &schedule).is_err());
        let at = austrian(
            "moving_average_at",
            vec![
                row("buy", "A", "inbound", "2024-01-01", q, json!({})),
                row(
                    "swap-out",
                    "A",
                    "outbound",
                    "2024-02-01",
                    q,
                    json!({"text":"at_swap_link=swap"}),
                ),
                row(
                    "swap-in",
                    "L",
                    "inbound",
                    "2024-02-01",
                    q,
                    json!({"asset":"LBTC","text":"at_swap_link=swap"}),
                ),
            ],
            vec![],
        );
        let wallet = serde_json::from_value(json!({"name":"local","pool":"wallet"})).unwrap();
        assert!(ledger(&at).is_ok());
        assert!(crate::scenarios::replay(&at, &wallet).is_err());
    }

    #[test]
    fn variants_replay_identical_inputs_with_wallet_elections_and_calendar_rules() {
        let q = 100_000_000_000;
        let rows = vec![
            row(
                "low",
                "A",
                "inbound",
                "2024-01-01",
                q,
                json!({"rate":"20000E0"}),
            ),
            row(
                "high",
                "B",
                "inbound",
                "2024-02-01",
                q,
                json!({"rate":"80000E0"}),
            ),
            row(
                "sale",
                "B",
                "outbound",
                "2024-03-01",
                q,
                json!({"rate":"100000E0"}),
            ),
            row(
                "replacement",
                "A",
                "inbound",
                "2024-03-12",
                q,
                json!({"rate":"65000E0"}),
            ),
        ];
        let base = request(json!("fifo"), "FIFO", rows.clone(), vec![]);
        let at = austrian("moving_average_at", rows.clone(), vec![]);
        let simulate = |input: &LedgerRequest, mut rules: Value| {
            rules["name"] = json!("plan");
            crate::scenarios::replay(input, &serde_json::from_value(rules).unwrap())
                .map(|s| s.ledger)
        };
        let gain = |r: &LedgerRequest, v| {
            let out = simulate(r, v).unwrap();
            assert!(out.quarantines.is_empty());
            out.tax_summary[0]
                .gain_loss
                .0
                .to_fixed_places(2, crate::decimal::Rounding::HalfEven)
                .unwrap()
        };
        assert_eq!(gain(&base, json!({})), "80000.00");
        assert_eq!(gain(&base, json!({"pool":"wallet"})), "20000.00");
        assert_eq!(
            gain(&base, json!({"pool":"wallet","groups":[["A","B"]]})),
            "80000.00"
        );
        assert_eq!(
            gain(&base, json!({"from_year":{"2024":"hifo"}})),
            "20000.00"
        );
        assert_eq!(gain(&base, json!({"periodic_average":true})), "45000.00");
        assert_eq!(gain(&base, json!({"matching_days":10})), "50000.00");
        assert_eq!(gain(&base, json!({"matching_days":11})), "35000.00");
        let pick = json!({"specific":{"custody-tax:sale":[{"lot":"custody-tax:high","msat":q}]}});
        assert_eq!(gain(&base, pick.clone()), "20000.00");
        let mut wrong = pick;
        wrong["specific"]["custody-tax:sale"][0]["msat"] = json!(q - 1);
        assert!(simulate(&base, wrong).is_err());
        assert!(simulate(&base,json!({"pool":"wallet","specific":{"custody-tax:sale":[{"lot":"custody-tax:low","msat":q}]}})).is_err());
        assert!(simulate(&base, json!({"pool":"wallet","groups":[["A","A"]]})).is_err());
        assert_eq!(gain(&at, json!({})), "50000.00");
        assert_eq!(gain(&at, json!({"pool":"wallet"})), "20000.00");
        let mut rows = rows;
        let mut legs = legs("m", "A", "B", "2024-02-11", q / 2, json!({}));
        legs[0]["fee_msat"] = json!(q / 100);
        rows.extend(legs);
        let moved = austrian("moving_average_at", rows, vec![pair("m")]);
        let result = simulate(&moved, json!({"pool":"wallet"})).unwrap();
        assert_eq!(
            result.tax_summary[0].gain_loss.0,
            crate::decimal::Decimal::from(40000)
        );
    }

    #[test]
    fn assumed_tax_ranks_net_gains_after_a_split_sale_fee() {
        let q = 100_000_000_000;
        let base = request(
            json!("fifo"),
            "FIFO",
            vec![
                row(
                    "long",
                    "A",
                    "inbound",
                    "2022-01-01",
                    q + q / 5,
                    json!({"rate":"50E0"}),
                ),
                row(
                    "short",
                    "A",
                    "inbound",
                    "2024-12-01",
                    q,
                    json!({"rate":"80E0"}),
                ),
                row(
                    "sale",
                    "A",
                    "outbound",
                    "2024-12-20",
                    q,
                    json!({"rate":"100E0","fee_msat":q/5}),
                ),
            ],
            vec![],
        );
        let rules = serde_json::from_value(json!({"name":"net","fee_units":"disposal_before_sale",
            "minimize_tax":{"long":1000,"short":4000}}))
        .unwrap();
        let plan = crate::scenarios::replay(&base, &rules).unwrap();
        let sale = plan
            .ledger
            .entries
            .iter()
            .find_map(|e| match e {
                EntryOut::Realized(d) if d.is_sale => Some(d),
                _ => None,
            })
            .unwrap();
        assert_eq!(sale.cost_basis.0, crate::decimal::Decimal::from(80));
        assert_eq!(
            sale.expenses.as_ref().unwrap().0,
            crate::decimal::Decimal::from(20)
        );
        assert!(sale.gain_loss.0.is_zero());
    }

    #[test]
    fn a_report_adds_up_taxable_sales_and_gives_paid_fees_apart() {
        let q = 100_000_000_000;
        let sale = |id, date, fields| row(id, "A", "outbound", date, q / 5, fields);
        let rows = |market: &str| {
            vec![
                row("buy", "A", "inbound", "2022-03-01", q, json!({})),
                sale("old", "2023-05-01", json!({"rate": market})),
                sale(
                    "sold",
                    "2024-05-01",
                    json!({"rate": market, "fee_msat": q / 10}),
                ),
                sale(
                    "mine",
                    "2024-06-01",
                    json!({"rate": market, "taxability_off": true}),
                ),
            ]
        };
        let years = |request: LedgerRequest| {
            let response = ledger(&request).ok().unwrap();
            let years = crate::ledger::realized::realized(&request, &response).unwrap();
            let plain = |dec: &crate::model::Dec| dec.0.to_string().parse::<f64>().unwrap();
            years
                .iter()
                .map(|y| {
                    (
                        y.year,
                        plain(&y.proceeds),
                        plain(&y.gain_loss),
                        y.fees.as_ref().map(plain),
                    )
                })
                .collect::<Vec<_>>()
        };
        // Bought at 40000, sold at 60000. The fee of a tenth costs the sale
        // 6000 and realizes 2000 of its own.
        let country = json!({"kind": "rules", "timezone": "Europe/London",
            "holding": "more_than_one_year", "fee_units": "disposal_before_sale"});
        let fifo = json!("fifo");
        assert_eq!(
            years(book_request(
                country,
                fifo.clone(),
                "FIFO",
                rows("60000E0"),
                vec![]
            )),
            [
                (2023, 12_000., 4_000., None),
                (2024, 12_000., -2_000., Some(2_000.)),
            ]
        );
        // Elsewhere a fee realizes nothing.
        assert_eq!(
            years(request(fifo, "FIFO", rows("60000E0"), vec![]))[1].3,
            None
        );
        // New Year in Vienna comes an hour early.
        let mut late = rows("60000E0");
        late[2]["ts"]["vienna_date"] = json!("2025-01-01");
        let all = years(austrian("moving_average_at", late, vec![]));
        assert_eq!(all.iter().map(|y| y.0).collect::<Vec<_>>(), [2023, 2025]);
    }

    #[test]
    fn a_tax_form_states_its_own_figures_and_nothing_else() {
        let q = 100_000_000_000;
        let year = |request: LedgerRequest, year: i32| {
            let response = ledger(&request).ok().unwrap();
            let years = crate::ledger::realized::realized(&request, &response).unwrap();
            let form = years.into_iter().find(|y| y.year == year)?.form?;
            Some(json!(form
                .iter()
                .map(|(field, amount)| (*field, amount.0.to_string().parse::<f64>().unwrap()))
                .collect::<std::collections::BTreeMap<_, _>>()))
        };
        let sell = |id, date, amount, fields| row(id, "A", "outbound", date, amount, fields);
        let taxed = |rate: &str| json!({"rate": rate});
        let rows = |old: &str| {
            vec![
                row("old", "B", "inbound", old, q, json!({})),
                row("buy", "A", "inbound", "2024-01-10", q, json!({})),
                // Two gains of half a cent, each rounded up before it is added.
                sell("up", "2024-02-01", q / 2, taxed("4000001E-2")),
                sell("up2", "2024-02-02", q / 10, taxed("4000005E-2")),
                sell("down", "2024-03-01", q / 10, taxed("30000E0")),
                sell(
                    "mine",
                    "2024-03-02",
                    q / 10,
                    json!({"taxability_off": true}),
                ),
                row(
                    "earn",
                    "A",
                    "inbound",
                    "2024-04-01",
                    q / 4,
                    json!({"kind": "staking"}),
                ),
            ]
        };
        let at = || austrian("moving_average_at", rows("2024-01-05"), vec![]);
        assert_eq!(
            year(at(), 2024).unwrap(),
            json!({"172": 10_000.0, "174": 0.02, "176": 1000.0, "801": 0.0})
        );
        // A proof returns one year's form alone, and no form for a document
        // that prints none.
        let answer = |year| {
            let (request, response) = (at(), ledger(&at()).ok().unwrap());
            let years = crate::ledger::realized::realized(&request, &response).unwrap();
            crate::ledger::realized::answer(&request, years, year).unwrap()
        };
        let one = answer(Some(2024));
        assert_eq!(one.as_array().unwrap().len(), 1);
        assert_eq!(one[0].as_object().unwrap().len(), 2, "{one}");
        assert_eq!(answer(Some(2023)), json!([]));
        assert!(answer(None)[0].get("form").is_none());

        // The crypto fields begin with 2022.
        let early = vec![
            row("buy", "A", "inbound", "2021-04-01", q, json!({})),
            sell("sale", "2021-05-01", q, taxed("50000E0")),
        ];
        assert_eq!(
            year(austrian("moving_average_at", early, vec![]), 2021).unwrap(),
            json!({"801": 0.0})
        );

        // Germany: what a year or longer held is not stated, a paid fee is.
        let country = json!({"kind": "rules", "timezone": "Europe/Berlin",
            "holding": "more_than_one_year", "fee_units": "disposal_before_sale"});
        let mut book = rows("2022-01-01");
        book.push(row(
            "held",
            "B",
            "outbound",
            "2024-05-01",
            q / 2,
            taxed("90000E0"),
        ));
        book.push(row(
            "paid",
            "A",
            "outbound",
            "2024-06-01",
            q / 10,
            json!({"rate": "60000E0", "fee_msat": q / 100}),
        ));
        book.push(row(
            "block",
            "A",
            "inbound",
            "2024-07-01",
            q / 10,
            json!({"kind": "mining"}),
        ));
        let mut german = book_request(country.clone(), json!("fifo"), "FIFO", book.clone(), vec![]);
        german.policy.pool_scope = serde_json::from_value(json!("wallet")).unwrap();
        let form = year(german, 2024).unwrap();
        assert_eq!(
            (&form["services"], &form["mining"]),
            (&json!(10_000.0), &json!(4000.0))
        );
        // 20000.005 + 4000.005 + 3000 + 6000, and the fee's own 600.
        assert_eq!(form["proceeds"], 33_600.01);
        assert_eq!(form["expenses"], 600.0);
        let sum = |keys: [&str; 3]| keys.map(|key| form[key].as_f64().unwrap());
        let [proceeds, cost, expenses] = sum(["proceeds", "cost_basis", "expenses"]);
        assert!((proceeds - cost - expenses - form["gain_loss"].as_f64().unwrap()).abs() < 1e-6);

        // No other country's proof says anything about a form.
        for other in [
            json!({"kind": "generic", "long_term_days": 365}),
            json!({"kind": "us"}),
        ] {
            let request = book_request(other, json!("fifo"), "FIFO", rows("2022-01-01"), vec![]);
            assert_eq!(year(request, 2024), None);
        }
    }

    #[test]
    fn planning_models_conserve_cost_and_reject_incomplete_elections() {
        let q = 100_000_000_000;
        let buy =
            |id, date, amount, price| row(id, "A", "inbound", date, amount, json!({"rate":price}));
        let sale = |id, date, price| row(id, "A", "outbound", date, q, json!({"rate":price}));
        let base = request(
            json!("fifo"),
            "FIFO",
            vec![
                buy("a", "2023-01-01", q, "80000E0"),
                sale("s", "2024-12-20", "60000E0"),
                buy("b", "2025-01-01", q, "65000E0"),
                sale("t", "2025-04-01", "90000E0"),
            ],
            vec![],
        );
        let run = |input: &LedgerRequest, mut rules: Value| {
            rules["name"] = json!("plan");
            crate::scenarios::replay(input, &serde_json::from_value(rules).unwrap())
        };
        let adj = run(&base, json!({"defer_loss_days":12}))
            .unwrap()
            .adjustments;
        assert_eq!(adj[0].year, 2024);
        assert!(adj[0].gain.is_zero());
        assert_eq!(adj[0].replacements, ["custody-tax:b"]);
        assert_eq!(adj[1].gain, crate::decimal::Decimal::from(5000));
        assert_eq!(adj[1].basis, crate::decimal::Decimal::from(85000));
        assert!(run(&base, json!({"defer_loss_days":11}))
            .unwrap()
            .adjustments[0]
            .gain_delta
            .is_zero());
        assert!(run(&base, json!({"defer_loss_days":366})).is_err());

        let base = request(
            json!("fifo"),
            "FIFO",
            vec![
                buy("a", "2022-01-01", q, "20000E0"),
                buy("b", "2024-12-01", q, "80000E0"),
                sale("s", "2024-12-20", "100000E0"),
                sale("t", "2025-04-01", "90000E0"),
            ],
            vec![],
        );
        let adj = run(
            &base,
            json!({"portfolio_values":{"custody-tax:s":"200000","custody-tax:t":"90000"}}),
        )
        .unwrap()
        .adjustments;
        assert_eq!(adj[0].basis, crate::decimal::Decimal::from(50000));
        assert_eq!(adj[1].gain, crate::decimal::Decimal::from(40000));
        assert!(run(
            &base,
            json!({"portfolio_values":{"custody-tax:s":"200000"}})
        )
        .is_err());
        let selected = |long| {
            let plan = run(&base, json!({"minimize_tax":{"long":long,"short":4000}})).unwrap();
            let EntryOut::Realized(d) = &plan.ledger.entries[2] else {
                panic!()
            };
            d.cost_basis.0.clone()
        };
        assert_eq!(selected(0), crate::decimal::Decimal::from(20000));
        assert_eq!(selected(3000), crate::decimal::Decimal::from(80000));
        let mut moves = legs("m", "A", "B", "2024-02-11", q, json!({}));
        moves[0]["fee_msat"] = json!(11);
        let mut rows = vec![buy("a", "2022-01-01", q * 3, "20000E0")];
        rows.extend(moves);
        let mut pay = sale("payment", "2024-02-11", "30000E0");
        pay["anchor"] = json!("m");
        rows.push(pay);
        let mut p = pair("m");
        p["source"] = json!("ownership_derived");
        let mixed = request(json!("fifo"), "FIFO", rows, vec![p]);
        let result = run(&mixed, json!({"split_mixed_fees":true})).unwrap();
        assert_eq!(result.ledger.intra_audit[0].fee_msat, 5);
        assert!(result.ledger.quarantines.is_empty());
        assert_eq!(mixed.rows[1].fee_msat, 11);
    }

    /// The ledger response as JSON, or the failure as its document.
    fn run(request: &LedgerRequest) -> Value {
        match ledger(request) {
            Ok(response) => serde_json::to_value(response).expect("serializes"),
            Err(error) => json!({"error": serde_json::to_value(error).expect("serializes")}),
        }
    }

    #[test]
    fn long_lists_are_written_as_serde_writes_them() {
        // Enough buys, sales, unpriced sales and moves that every long list
        // is written in chunks (the unit-test threshold is short).
        let day = |offset: i64| {
            let date =
                CivilDate::from_days(CivilDate::parse("2020-01-01").unwrap().to_days() + offset);
            format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
        };
        let mut rows = Vec::new();
        let mut pairs = Vec::new();
        for i in 0..80 {
            let date = day(i);
            rows.push(row(
                &format!("buy{i}"),
                "A",
                "inbound",
                &date,
                300_000_000,
                json!({}),
            ));
            rows.push(row(
                &format!("sell{i}"),
                "A",
                "outbound",
                &date,
                100_000_000,
                json!({}),
            ));
            rows.push(row(
                &format!("unpriced{i}"),
                "A",
                "outbound",
                &date,
                1_000,
                json!({"rate": null}),
            ));
            let id = format!("m{i}");
            let [out, inbound] = legs(&id, "A", "B", &date, 50_000_000, json!({}));
            rows.extend([out, inbound]);
            pairs.push(pair(&id));
        }
        let response = ledger(&request(json!("fifo"), "FIFO", rows, pairs)).expect("a ledger");
        assert!(
            response.entries.len() >= 2 * PARALLEL_ITEMS,
            "{}",
            response.entries.len()
        );
        assert!(
            response.quarantines.len() >= PARALLEL_ITEMS,
            "{}",
            response.quarantines.len()
        );
        assert!(
            response.intra_audit.len() >= PARALLEL_ITEMS,
            "{}",
            response.intra_audit.len()
        );
        assert_eq!(
            response.to_json().expect("serializes"),
            serde_json::to_string(&response).expect("serializes")
        );
    }

    /// A FIFO book over two years: a long-held lot, a purchase at a value,
    /// staking income, a sale across both holding periods, and a fee-only
    /// spend.
    fn fifo_book() -> Value {
        run(&request(
            json!("fifo"),
            "FIFO",
            vec![
                row(
                    "old",
                    "A",
                    "inbound",
                    "2022-01-01",
                    100_000_000_000,
                    json!({"rate": "30000E0"}),
                ),
                row(
                    "sale23",
                    "A",
                    "outbound",
                    "2023-06-01",
                    20_000_000_000,
                    json!({"rate": "35000E0"}),
                ),
                row(
                    "new",
                    "A",
                    "inbound",
                    "2024-01-01",
                    300_000_000_000,
                    json!({"rate": null, "value": "100000E0"}),
                ),
                row(
                    "earn",
                    "A",
                    "inbound",
                    "2024-02-01",
                    10_000_000_000,
                    json!({"kind": "staking"}),
                ),
                row(
                    "sell",
                    "A",
                    "outbound",
                    "2024-03-01",
                    150_000_000_000,
                    json!({"fee_msat": 100_000_000, "rate": "50000E0"}),
                ),
                row(
                    "feeonly",
                    "A",
                    "outbound",
                    "2024-03-02",
                    0,
                    json!({"fee_msat": 10_000_000, "rate": "50000E0", "kind": "withdrawal"}),
                ),
            ],
            vec![],
        ))
    }

    /// Two BTC moves (one with a fee, one without) and an LBTC move with a
    /// fee, each asset bought first.
    fn moves_book() -> Value {
        let [m1_out, m1_in] = legs("m1", "A", "B", "2024-02-01", 50_000_000_000, json!({}));
        let [m2_out, m2_in] = legs("m2", "B", "C", "2024-03-01", 20_000_000_000, json!({}));
        let [lm_out, lm_in] = legs(
            "lm",
            "L",
            "C",
            "2024-04-01",
            5_000_000_000,
            json!({"asset": "LBTC"}),
        );
        let mut m1_out = m1_out;
        m1_out["fee_msat"] = json!(10_000_000);
        let mut lm_out = lm_out;
        lm_out["fee_msat"] = json!(1_000_000);
        run(&request(
            json!("fifo"),
            "FIFO",
            vec![
                row(
                    "buy",
                    "A",
                    "inbound",
                    "2024-01-01",
                    100_000_000_000,
                    json!({}),
                ),
                m1_out,
                m1_in,
                m2_out,
                m2_in,
                row(
                    "lbuy",
                    "L",
                    "inbound",
                    "2024-01-01",
                    10_000_000_000,
                    json!({"asset": "LBTC"}),
                ),
                lm_out,
                lm_in,
            ],
            vec![pair("m1"), pair("m2"), pair("lm")],
        ))
    }

    /// A moving-average book: two purchases in two wallets, then sales that
    /// empty the first lot and one wallet.
    fn moving_average_book() -> Value {
        run(&request(
            json!("moving_average"),
            "MOVING_AVERAGE",
            vec![
                row(
                    "b1",
                    "A",
                    "inbound",
                    "2024-01-01",
                    100_000_000_000,
                    json!({"rate": "30000E0"}),
                ),
                row(
                    "b2",
                    "B",
                    "inbound",
                    "2024-01-02",
                    200_000_000_000,
                    json!({"rate": "45000E0"}),
                ),
                row(
                    "s1",
                    "A",
                    "outbound",
                    "2024-02-01",
                    60_000_000_000,
                    json!({"rate": "50000E0"}),
                ),
                row(
                    "s2",
                    "B",
                    "outbound",
                    "2024-03-01",
                    200_000_000_000,
                    json!({"rate": "55000E0"}),
                ),
            ],
            vec![],
        ))
    }

    /// `(type, row, quantity, proceeds, cost basis, gain, holding period)`
    /// of each realized entry; `(type, row, quantity, value, unit cost)` of
    /// each acquisition; `(type, audit row)` of each transfer leg.
    fn summary(response: &Value) -> Vec<Value> {
        response["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| {
                let row = entry["row"]
                    .as_str()
                    .map(|id| id.trim_start_matches("custody-tax:"));
                match entry["entry_type"].as_str().expect("type") {
                    "acquisition" => json!([
                        "acquisition",
                        row,
                        entry["quantity"],
                        entry["fiat_value"],
                        entry["unit_cost"]
                    ]),
                    "transfer_out" | "transfer_in" => json!([entry["entry_type"], entry["audit"]]),
                    other => json!([
                        other,
                        row,
                        entry["quantity"],
                        entry["proceeds"],
                        entry["cost_basis"],
                        entry["gain_loss"],
                        entry["capital_gains_type"]
                    ]),
                }
            })
            .collect()
    }

    #[test]
    fn mixed_disposal_keeps_its_row_and_splits_the_wallets_fee_and_proceeds() {
        let request = austrian(
            "moving_average_at",
            vec![
                row(
                    "old",
                    "A",
                    "inbound",
                    "2019-01-01",
                    100_000_000_000,
                    json!({}),
                ),
                row(
                    "other",
                    "B",
                    "inbound",
                    "2021-03-02",
                    100_000_000_000,
                    json!({}),
                ),
                row("new", "A", "inbound", "2021-03-03", 35_514_000, json!({})),
                row(
                    "sale",
                    "A",
                    "outbound",
                    "2022-03-09",
                    906_518_000,
                    json!({"fee_msat":3_071_000, "rate":"50000E0"}),
                ),
            ],
            vec![],
        );
        let response = run(&request);
        let entries = response["entries"].as_array().unwrap();
        let slices: Vec<_> = entries
            .iter()
            .filter(|e| e["row"] == "custody-tax:sale")
            .collect();
        assert_eq!(slices.len(), 2);
        for (entry, regime, gross, fee, proceeds) in [
            (
                slices[0],
                "neu_gain",
                "-0.00035514",
                "0.00000119904",
                "17.697048",
            ),
            (
                slices[1],
                "alt_taxfree",
                "-0.00874075",
                "0.00002951096",
                "435.561952",
            ),
        ] {
            assert_eq!(
                entry["description"]
                    .as_str()
                    .unwrap()
                    .contains("at_regime_basis=wahlrecht"),
                regime == "neu_gain"
            );
            assert_eq!(entry["at_category"], regime);
            let value = |v: &Value| {
                v.as_str()
                    .unwrap()
                    .parse::<crate::decimal::Decimal>()
                    .unwrap()
            };
            assert_eq!(value(&entry["quantity"]), gross.parse().unwrap());
            assert_eq!(value(&entry["proceeds"]), proceeds.parse().unwrap());
            let event = &entry["fragments"][0]["event"];
            assert_eq!(event["row"], entry["row"]);
            assert_eq!(value(&event["crypto_fee"]), fee.parse().unwrap());
        }
        let mut alt_first = request.clone();
        alt_first.policy.country = crate::ledger::request::Country::At {
            disposal_order: Some(crate::ledger::request::DisposalOrder::TaxFreeFirst),
        };
        let response = run(&alt_first);
        let sales: Vec<_> = response["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["row"] == "custody-tax:sale")
            .collect();
        assert_eq!(sales.len(), 1);
        assert_eq!(sales[0]["at_category"], "alt_taxfree");
        assert!(sales[0]["description"]
            .as_str()
            .unwrap()
            .contains("at_regime_basis=wahlrecht"));
        assert_eq!(
            sales[0]["quantity"]
                .as_str()
                .unwrap()
                .parse::<crate::decimal::Decimal>()
                .unwrap(),
            "-0.00909589".parse().unwrap()
        );
        let mut reviewed = request;
        reviewed.rows[3].regime_override = Some(crate::ledger::request::Regime::Neu);
        let result = run(&reviewed);
        assert!(result["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["entry_type"] == "acquisition"));
        assert_eq!(result["quarantines"].as_array().unwrap().len(), 1);
        assert_eq!(result["quarantines"][0]["row"], "custody-tax:sale");
        assert_eq!(result["quarantines"][0]["reason"], "insufficient_lots");
    }

    #[test]
    fn acquisitions_come_in_lot_order_at_their_basis_with_their_unit_cost() {
        let response = fifo_book();
        let entries = summary(&response);
        assert_eq!(
            entries[..3],
            [
                json!(["acquisition", "old", "1E0", "30000E0", "30000E0"]),
                // 100000 / 3, one 32-digit division.
                json!([
                    "acquisition",
                    "new",
                    "3E0",
                    "100000E0",
                    "33333333333333333333333333333333E-27"
                ]),
                json!(["acquisition", "earn", "1E-1", "40000E-1", "40000E0"]),
            ]
        );
        let first = &response["entries"][0];
        assert_eq!(first["wallet"], "Cold");
        assert_eq!(first["asset"], "BTC");
        assert_eq!(first["description"], "old");
    }

    #[test]
    fn realized_entries_sum_their_fragments_by_event_and_holding_period() {
        let response = fifo_book();
        assert_eq!(
            summary(&response)[3..],
            [
                json!(["disposal", "sale23", "-2E-1", "70000E-1", "60000E-1", "10000E-1", "long"]),
                // Income keeps its sign.
                json!(["income", "earn", "1E-1", "40000E-1", "0E0", "40000E-1", "short"]),
                // One sale across a long-held and a recent lot: two entries,
                // in the order the lot engine matched them.
                json!([
                    "disposal",
                    "sell",
                    "-8E-1",
                    "39973351099267155229846768820786E-27",
                    "240000E-1",
                    "15973351099267155229846768820786E-27",
                    "long"
                ]),
                json!([
                    "disposal",
                    "sell",
                    "-701E-3",
                    "35026648900732844770153231179214E-27",
                    "23366666666666666666666666666667E-27",
                    "11659982234066178103486564512547E-27",
                    "short"
                ]),
                // A fee-only spend realizes nothing: its proceeds are its
                // basis, and its gain is zero.
                json!([
                    "fee",
                    "feeonly",
                    "-1E-4",
                    "33333333333333333333333333333333E-31",
                    "33333333333333333333333333333333E-31",
                    "0E0",
                    "short"
                ]),
            ]
        );
        // The moving average's two fragments of one sale sum from zero.
        let average = moving_average_book();
        assert_eq!(
            summary(&average)[3],
            json!([
                "disposal",
                "s2",
                "-20E-1",
                "1100000E-1",
                "800000E-1",
                "300000E-1",
                "short"
            ])
        );
        assert_eq!(
            average["entries"][3]["fragments"].as_array().unwrap().len(),
            2
        );
    }

    #[test]
    fn fragments_carry_their_values_and_their_event_and_lot() {
        let response = fifo_book();
        let sale = &response["entries"][6];
        assert_eq!(sale["at_category"], Value::Null);
        assert_eq!(
            sale["fragments"],
            json!([{
                "crypto_amount": "701E-3",
                "cost_basis": "23366666666666666666666666666667E-27",
                "proceeds": "35026648900732844770153231179214E-27",
                "gain_loss": "11659982234066178103486564512547E-27",
                "unit_basis_override": null,
                "event": {
                    "row": "custody-tax:sell",
                    "spot_price": "50000E0",
                    "fiat_fee": "50000E-3",
                    "crypto_fee": "1E-3",
                },
                "lot": {
                    "row": "custody-tax:new",
                    "spot_price": "33333333333333333333333333333333E-27",
                    "fiat_fee": "0E0",
                    "crypto_fee": "0E0",
                    "basis": "100000E0",
                    "crypto_in": "3E0",
                },
            }])
        );
        // Income has no lot; a moving average names its unit basis.
        assert_eq!(response["entries"][4]["fragments"][0]["lot"], Value::Null);
        let average = moving_average_book();
        assert_eq!(
            average["entries"][2]["fragments"][0]["unit_basis_override"],
            "40000E0"
        );
    }

    #[test]
    fn a_taxable_move_fee_is_a_transfer_fee_and_each_move_books_two_legs() {
        let response = moves_book();
        assert_eq!(
            summary(&response),
            [
                json!(["acquisition", "buy", "1E0", "40000E0", "40000E0"]),
                // Only the move with a fee has a taxable event.
                json!([
                    "transfer_fee",
                    "m1-out",
                    "-1E-4",
                    "40000E-4",
                    "40000E-4",
                    "0E0",
                    "short"
                ]),
                json!(["transfer_out", 0]),
                json!(["transfer_in", 0]),
                json!(["transfer_out", 1]),
                json!(["transfer_in", 1]),
                json!(["acquisition", "lbuy", "1E-1", "40000E-1", "40000E0"]),
                json!([
                    "transfer_fee",
                    "lm-out",
                    "-1E-5",
                    "40000E-5",
                    "40000E-5",
                    "0E0",
                    "short"
                ]),
                // The second asset's legs name its own audit row.
                json!(["transfer_out", 2]),
                json!(["transfer_in", 2]),
            ]
        );
        // A move's fee leaves the wallet that sent it.
        let fee_wallets: Vec<&Value> = response["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["entry_type"] == "transfer_fee")
            .map(|entry| &entry["wallet"])
            .collect();
        assert_eq!(fee_wallets, [&json!("Cold"), &json!("Liquid")]);
        assert_eq!(response["intra_audit"].as_array().unwrap().len(), 3);
        assert_eq!(response["tax_summary"], json!([]));
    }

    #[test]
    fn holdings_value_positive_balances_at_the_open_lots_average_basis() {
        let holdings = |response: &Value| -> Vec<Value> {
            response["holdings"]
                .as_array()
                .expect("holdings")
                .iter()
                .map(|holding| {
                    json!([
                        holding["asset"],
                        holding["wallet"],
                        holding["quantity"],
                        holding["cost_basis"]
                    ])
                })
                .collect()
        };
        // In balance order, per asset.
        assert_eq!(
            holdings(&moves_book()),
            [
                json!(["BTC", "Cold", "4999E-4", "199960000E-4"]),
                json!(["BTC", "Exchange", "2E-1", "80000E-1"]),
                json!(["BTC", "Hot", "3E-1", "120000E-1"]),
                json!(["LBTC", "Exchange", "5E-2", "200000E-2"]),
                json!(["LBTC", "Liquid", "4999E-5", "199960000E-5"]),
            ]
        );
        // The sold-out lot adds nothing, the pool's open basis values the
        // rest, and the emptied wallet holds nothing.
        assert_eq!(
            holdings(&moving_average_book()),
            [json!(["BTC", "Cold", "4E-1", "160000E-1"])]
        );
        assert_eq!(
            holdings(&fifo_book()),
            [json!([
                "BTC",
                "Cold",
                "23989E-4",
                "80630000000000000000000000000000E-27"
            ])]
        );
    }

    #[test]
    fn wallet_scope_holdings_carry_each_wallets_own_lots() {
        // A US book on the wallet scope: two buys in Cold at different
        // prices, the first one moved to Hot. Each wallet's holding is its
        // own lot's basis, not the average (40000 and 50000 per BTC).
        let mut rows = vec![
            row(
                "b1",
                "A",
                "inbound",
                "2025-01-02",
                100_000_000_000,
                json!({}),
            ),
            row(
                "b2",
                "A",
                "inbound",
                "2025-01-03",
                100_000_000_000,
                json!({"rate": "50000E0"}),
            ),
        ];
        rows.extend(legs(
            "m1",
            "A",
            "B",
            "2025-02-01",
            100_000_000_000,
            json!({}),
        ));
        let mut request = book_request(
            json!({"kind": "us"}),
            json!("fifo"),
            "FIFO",
            rows,
            vec![pair("m1")],
        );
        request.policy.pool_scope = crate::model::PoolScope::Wallet;
        let response = run(&request);
        let holdings: Vec<Value> = response["holdings"]
            .as_array()
            .unwrap_or_else(|| panic!("{response}"))
            .iter()
            .map(|h| json!([h["wallet"], h["quantity"], h["cost_basis"]]))
            .collect();
        assert_eq!(
            holdings,
            [
                json!(["Cold", "1E0", "50000E0"]),
                json!(["Hot", "1E0", "40000E0"])
            ]
        );
    }

    #[test]
    fn the_tax_summary_drops_fees_and_moves_and_sorts_by_year_type_and_holding_period() {
        let rows: Vec<Value> = fifo_book()["tax_summary"]
            .as_array()
            .expect("summary")
            .iter()
            .map(|row| {
                json!([
                    row["year"],
                    row["asset"],
                    row["transaction_type"],
                    row["long_term"],
                    row["quantity"],
                    row["proceeds"],
                    row["cost_basis"],
                    row["gain_loss"]
                ])
            })
            .collect();
        assert_eq!(
            rows,
            [
                json!([2023, "BTC", "sell", true, "2E-1", "70000E-1", "60000E-1", "10000E-1"]),
                json!([
                    2024,
                    "BTC",
                    "sell",
                    false,
                    "701E-3",
                    "35026648900732844770153231179214E-27",
                    "23366666666666666666666666666667E-27",
                    "11659982234066178103486564512547E-27"
                ]),
                json!([
                    2024,
                    "BTC",
                    "sell",
                    true,
                    "8E-1",
                    "39973351099267155229846768820786E-27",
                    "240000E-1",
                    "15973351099267155229846768820786E-27"
                ]),
                json!([2024, "BTC", "staking", false, "1E-1", "40000E-1", "0E0", "40000E-1"]),
            ]
        );
    }

    /// `(type, row, category)` of each realized entry.
    fn categories(response: &Value) -> Vec<Value> {
        response["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .filter(|entry| entry.get("at_category").is_some())
            .map(|entry| {
                let row = entry["row"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches("custody-tax:");
                json!([entry["entry_type"], row, entry["at_category"]])
            })
            .collect()
    }

    /// An Austrian book: Alt and Neu lots, staking, a sale, a fee-only spend
    /// across the last Alt and the first Neu, and sales whose rows carry
    /// reviewed category and taxability overrides.
    fn austrian_book(method: &str) -> Value {
        let sale = |id: &str, date: &str, amount: u64, fields: Value| {
            let mut sale = row(
                id,
                "A",
                "outbound",
                date,
                amount,
                json!({"rate": "20000E0"}),
            );
            for (key, value) in fields.as_object().expect("fields") {
                sale[key] = value.clone();
            }
            sale
        };
        run(&austrian(
            method,
            vec![
                row(
                    "alt",
                    "A",
                    "inbound",
                    "2020-06-01",
                    100_000_000_000,
                    json!({"rate": "8000E0"}),
                ),
                row(
                    "neu",
                    "A",
                    "inbound",
                    "2022-01-01",
                    100_000_000_000,
                    json!({}),
                ),
                row(
                    "earn",
                    "A",
                    "inbound",
                    "2022-02-01",
                    10_000_000_000,
                    json!({"kind": "staking"}),
                ),
                sale("sale1", "2023-01-01", 90_000_000_000, json!({})),
                sale(
                    "feeonly",
                    "2023-02-01",
                    0,
                    json!({"fee_msat": 20_000_000_000_u64, "kind": "withdrawal"}),
                ),
                sale(
                    "swap-said",
                    "2023-03-01",
                    20_000_000_000,
                    json!({"category_override": "neu_swap", "taxability_off": true}),
                ),
                sale(
                    "cleared",
                    "2023-03-02",
                    10_000_000_000,
                    json!({"category_override": "none"}),
                ),
                sale(
                    "off",
                    "2023-03-03",
                    10_000_000_000,
                    json!({"category_override": "neu_gain", "taxability_off": true}),
                ),
                sale(
                    "chosen",
                    "2023-03-04",
                    10_000_000_000,
                    json!({"category_override": "alt_spekulation"}),
                ),
            ],
            vec![],
        ))
    }

    #[test]
    fn consumed_regimes_split_before_disposal_overrides_and_fee_clearing() {
        for kind in ["sell", "fee"] {
            for category in [None, Some("alt_taxfree"), Some("neu_gain"), Some("none")] {
                for taxability in [false, true] {
                    let fee = kind == "fee";
                    let response = run(&austrian(
                        "fifo",
                        vec![
                            row(
                                "alt",
                                "A",
                                "inbound",
                                "2020-01-01",
                                10_000_000_000,
                                json!({"rate":"8000E0"}),
                            ),
                            row(
                                "neu",
                                "A",
                                "inbound",
                                "2022-01-01",
                                50_000_000_000,
                                json!({}),
                            ),
                            row(
                                "mixed",
                                "A",
                                "outbound",
                                "2024-01-01",
                                if fee { 0 } else { 30_000_000_000 },
                                json!({
                                    "fee_msat":if fee {30_000_000_000_u64} else {0},"kind":kind,
                                    "category_override":category,"taxability_off":taxability,
                                    "text":"old\u{1c}at_regime=neu at_regime=alt description",
                                }),
                            ),
                        ],
                        vec![],
                    ));
                    let out: Vec<_> = response["entries"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|r| r["entry_type"] == if fee { "fee" } else { "disposal" })
                        .collect();
                    assert_eq!(out.len(), 2, "{kind} {category:?} {taxability}");
                    assert_eq!(out[0]["quantity"], "-1E-1");
                    assert_eq!(out[1]["quantity"], "-2E-1");
                    assert_eq!(
                        out[0]["cost_basis"]
                            .as_str()
                            .unwrap()
                            .parse::<crate::decimal::Decimal>()
                            .unwrap(),
                        "800".parse().unwrap()
                    );
                    assert_eq!(
                        out[1]["cost_basis"]
                            .as_str()
                            .unwrap()
                            .parse::<crate::decimal::Decimal>()
                            .unwrap(),
                        "8000".parse().unwrap()
                    );
                    for (entry, regime) in out.iter().zip(["alt", "neu"]) {
                        let description = entry["description"].as_str().unwrap();
                        assert!(description.starts_with(&format!("at_regime={regime} ")));
                        assert_eq!(description.matches("at_regime=").count(), 1);
                        if fee {
                            assert_eq!(entry["at_category"], Value::Null);
                            assert_eq!(
                                entry["gain_loss"]
                                    .as_str()
                                    .unwrap()
                                    .parse::<crate::decimal::Decimal>()
                                    .unwrap(),
                                "0".parse().unwrap()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn austrian_categories_follow_the_overrides_and_split_entries() {
        // The oracle gives the same (scratch replay on RP2, WI-9 log).
        let fifo = austrian_book("fifo");
        assert_eq!(
            categories(&fifo),
            vec![
                json!(["income", "earn", "income_capital_yield"]),
                json!(["disposal", "sale1", "alt_taxfree"]),
                // One fee across an Alt and a Neu lot: two entries, split by
                // category, which a fee then drops.
                json!(["fee", "feeonly", null]),
                json!(["fee", "feeonly", null]),
                // Taxability off keeps a non-reportable override.
                json!(["disposal", "swap-said", "neu_swap"]),
                // `none` clears the category, and so does taxability off
                // with any other override.
                json!(["disposal", "cleared", null]),
                json!(["disposal", "off", null]),
                // Any other override replaces it.
                json!(["disposal", "chosen", "alt_spekulation"]),
            ]
        );
        let fees: Vec<&Value> = fifo["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["entry_type"] == "fee")
            .map(|entry| &entry["quantity"])
            .collect();
        assert_eq!(fees, [&json!("-1E-1"), &json!("-1E-1")]);
        // Under the moving average one Neu pool takes the fee whole.
        let average = austrian_book("moving_average_at");
        assert_eq!(
            categories(&average)[1],
            json!(["disposal", "sale1", "neu_loss"])
        );
        assert_eq!(categories(&average)[2], json!(["fee", "feeonly", null]));
        // Two Neubestand lots on opposite sides of the sale price still
        // require distinct realized categories within the same consumed regime.
        let mixed_gain = run(&austrian(
            "fifo",
            vec![
                row(
                    "cheap",
                    "A",
                    "inbound",
                    "2022-01-01",
                    10_000_000_000,
                    json!({"rate":"8000E0"}),
                ),
                row(
                    "expensive",
                    "A",
                    "inbound",
                    "2022-02-01",
                    10_000_000_000,
                    json!({"rate":"40000E0"}),
                ),
                row(
                    "sale",
                    "A",
                    "outbound",
                    "2024-01-01",
                    20_000_000_000,
                    json!({"rate":"20000E0"}),
                ),
            ],
            vec![],
        ));
        assert_eq!(
            categories(&mixed_gain),
            vec![
                json!(["disposal", "sale", "neu_gain"]),
                json!(["disposal", "sale", "neu_loss"])
            ]
        );
        // A generic book reports no category at all.
        assert!(categories(&fifo_book())
            .iter()
            .all(|entry| entry[2].is_null()));
    }
}
