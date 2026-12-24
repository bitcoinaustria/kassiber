//! The contract every exchange importer shares
//! (docs/reference/exchange-contract.md). An exchange
//! is a transport for its API and/or a parser for its file exports, each
//! reading the provider's rows into [`Event`]s, plus the table of what its
//! row types mean. Everything after that is done here, once: which events
//! the wallet's asset scope keeps, the tally of those it leaves out, and the
//! records the coordinator stores.
//!
//! The asset scope is a pure filter over the same events. An event that moves
//! Bitcoin is mapped the same way in every scope; an event that moves no
//! Bitcoin is left out and counted before its type is interpreted, so a type
//! Kassiber does not map in another coin never stops a Bitcoin wallet.
use super::*;
use assets::{Class, Scope, Tally};
use kassiber_transactions::merchant_evidence;

pub(super) mod registry;
#[cfg(test)]
mod tests;
pub(super) use registry::{Descriptor, Reads};

/// One asset amount an event moves.
pub(super) struct Leg {
    /// The canonical code (`BTC`, `ETH`, `EUR`).
    pub asset: String,
    /// As the provider states it; the record stores its absolute value.
    pub amount: PriceNumber,
}

/// What an event is, from the exchange's own table of its row types.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A deposit, withdrawal or reward of its one leg, stored as this kind.
    Movement(&'static str),
    /// A buy (the leg arrives) or sell (it leaves), priced by the event.
    Trade,
    /// One leg of a crypto-to-crypto swap, unpriced; both legs carry the
    /// same reference (`swap_ref`), so the import pairs them and the
    /// profile's country decides the tax treatment.
    Swap(PyStr),
    /// A fee paid in a third asset (BEST, BNB, KCS): its own outbound row of
    /// that asset, a fee-only spend ([`assets::fee_only`]).
    Fee,
}

/// One provider transaction, from its API or its file export.
pub(super) struct Event {
    /// The record's identity: `<exchange>:<the provider's id>`, or the id
    /// an existing book already stores for it.
    pub external_id: PyStr,
    pub occurred_at: Option<PyStr>,
    pub kind: Kind,
    /// What left the account besides the fee.
    pub sent: Option<Leg>,
    /// What reached the account.
    pub received: Option<Leg>,
    /// The fee, in the moving leg's asset.
    pub fee: PriceNumber,
    /// The exact execution value the provider states for a trade.
    pub pricing: Option<Pricing>,
    /// `None`: "<provider> <kind>".
    pub description: Option<PyStr>,
    /// The provider's evidence, stored as the record's `raw_json`.
    pub raw: Py,
    /// The Lightning payment this event settled, where the provider names
    /// it (docs/reference/exchange-contract.md#payment-hash).
    pub payment_hash: Option<PaymentHash>,
}

/// A Lightning payment hash an exchange states for an event: stored in the
/// record's typed `payment_hash` with the `importer` source, so custody links
/// it to the other side's Lightning row. The sync refuses one whose invoice
/// names another network than the book's ([`Mapped::networks`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PaymentHash {
    /// 64 lowercase hex digits.
    pub hash: String,
    /// The network the invoice it was read from names (`main`, `test`,
    /// `signet`, `regtest`, `simnet`), or `None` when the provider stated
    /// the hash itself.
    pub network: Option<&'static str>,
}

impl Event {
    /// An event whose one leg arrives (`inbound`) or leaves, without a fee,
    /// time, price, description or evidence; set those with struct update.
    pub fn one(
        external_id: PyStr,
        kind: Kind,
        inbound: bool,
        asset: String,
        amount: PriceNumber,
    ) -> Self {
        let leg = Some(Leg { asset, amount });
        let (sent, received) = if inbound { (None, leg) } else { (leg, None) };
        Self {
            external_id,
            occurred_at: None,
            kind,
            sent,
            received,
            fee: PriceNumber::Finite(Decimal::zero()),
            pricing: None,
            description: None,
            raw: Py::Null,
            payment_hash: None,
        }
    }
}

/// The provider's own BTC balance, read in the same consented sync after its
/// history, or why it is unknown.
pub(super) struct Balance {
    /// Whole msat, or why the provider's figure cannot be read exactly.
    pub msat: Result<i64, &'static str>,
    /// UTC ISO-8601 time the balance refers to.
    pub as_of: String,
    /// Which balance it is (`spot_available_plus_reserved`); documented per
    /// exchange.
    pub scope: &'static str,
}
impl Balance {
    /// `reported_balance`: the provider's figure, when it is known.
    pub fn reported(&self) -> Option<Py> {
        let msat = *self.msat.as_ref().ok()?;
        Some(dict([
            ("asset", s("BTC")),
            ("amount_msat", Py::from(msat)),
            ("as_of", s(self.as_of.as_str())),
            ("scope", s(self.scope)),
        ]))
    }
}

impl Event {
    /// The event of an exchange's built record entry: its `kind` text as the
    /// event's kind (`buy`/`sell` a trade, `fee` a third-asset fee).
    pub fn from_entry(entry: Entry) -> Self {
        let kind = match entry.kind {
            "buy" | "sell" => Kind::Trade,
            "fee" => Kind::Fee,
            kind => Kind::Movement(kind),
        };
        let (amount, fee) = match kind {
            // The entry already holds the fee-only shape; the event holds
            // the quantity.
            Kind::Fee => (entry.fee, PriceNumber::Finite(Decimal::zero())),
            _ => (entry.amount, entry.fee),
        };
        Self {
            occurred_at: entry.occurred_at,
            fee,
            pricing: entry.pricing,
            description: entry.description,
            raw: entry.raw,
            ..Self::one(entry.external_id, kind, entry.inbound, entry.asset, amount)
        }
    }
}

/// What one import or sync of an exchange produced.
pub(super) struct Mapped {
    pub records: Vec<Py>,
    /// The rows left out by asset, for the envelope's `assets`.
    pub tally: Tally,
    /// The exchange's own counts of left-out events, where it reports them.
    pub skipped: Option<Py>,
    /// Record ids the provider's own history shows never took effect (a
    /// withdrawal it cancelled): a sync refuses while the wallet still counts
    /// one an earlier sync stored ([`Mapper::void`]).
    pub voided: Vec<PyStr>,
    /// The record id and invoice network of every payment hash read from an
    /// invoice, which the sync checks against the book's network.
    pub networks: Vec<(PyStr, &'static str)>,
    /// The merchant evidence the sync read (Coinos invoices), stored with
    /// the rows; `None` where the exchange reads none.
    pub merchant: Option<merchant_evidence::Batch>,
}

/// Turns one exchange's events into records under one wallet's asset scope.
/// A parser asks [`Mapper::admit`] with an event's assets before it reads
/// anything else of the event, then hands every admitted event to
/// [`Mapper::push`], in the order the records are stored.
pub(super) struct Mapper {
    exchange: &'static Descriptor,
    /// Which assets this source reads (the exchange's API, or one export).
    reads: Reads,
    scope: Scope,
    /// The wallet's label, for hints that name the scope command.
    wallet: String,
    records: Vec<Py>,
    tally: Tally,
    unread: BTreeMap<String, i64>,
    fiat_only: i64,
    other: i64,
    internal: i64,
    /// The exchange's own `skipped` counts, where they are not the shared
    /// three (Bitfinex counts canceled and unfinished movements).
    counted: Option<Py>,
    /// Whether the fetch may read the provider's funding evidence (Kraken's
    /// funding status, Bitstamp's crypto transactions): only inside the
    /// user-triggered sync, never in the desktop's setup preview.
    enriches: bool,
    /// Why the setup preview can offer only the Bitcoin mapping.
    pub(super) crypto_refused: Option<AppError>,
    voided: Vec<PyStr>,
    networks: Vec<(PyStr, &'static str)>,
    merchant: Option<merchant_evidence::Batch>,
}

impl Mapper {
    pub fn new(exchange: &'static Descriptor, scope: Scope, wallet: &str) -> Self {
        Self::reading(exchange, exchange.reads, scope, wallet)
    }

    /// A mapper for one of the exchange's sources that reads `reads`.
    pub fn reading(
        exchange: &'static Descriptor,
        reads: Reads,
        scope: Scope,
        wallet: &str,
    ) -> Self {
        Self {
            exchange,
            reads,
            scope,
            wallet: wallet.to_owned(),
            records: vec![],
            tally: Tally::default(),
            unread: BTreeMap::new(),
            fiat_only: 0,
            other: 0,
            internal: 0,
            counted: None,
            enriches: true,
            crypto_refused: None,
            voided: vec![],
            networks: vec![],
            merchant: None,
        }
    }

    /// The desktop's setup preview: the fetch reads the histories only,
    /// none of the funding evidence a sync adds.
    pub fn previewing(mut self) -> Self {
        self.enriches = false;
        self
    }

    /// Whether the fetch may read funding evidence (see [`Self::previewing`]).
    pub fn enriches(&self) -> bool {
        self.enriches
    }

    /// Only a setup preview may try the Bitcoin mapping after a validation
    /// refusal. Reuse this action's already fetched history, dropping every
    /// partial tally and row. Network and protocol failures never fall back.
    pub fn map_history<T>(
        &mut self,
        map: impl Fn(&mut Self) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        match map(self) {
            Err(error)
                if !self.enriches && self.scope == Scope::Crypto && error.code == "validation" =>
            {
                *self = Self::new(self.exchange, Scope::Bitcoin, &self.wallet).previewing();
                self.crypto_refused = Some(error);
                map(self)
            }
            result => result,
        }
    }

    /// Whether an event moving `assets` (canonical codes; blank codes are
    /// ignored) is mapped. Bitcoin always is. An event without Bitcoin is
    /// kept only when the exchange reads every asset and the wallet's scope
    /// is `crypto`; otherwise it is counted once per asset (fiat is never a
    /// holding) and left out.
    pub fn admit(&mut self, assets: &[&str]) -> bool {
        let classed: Vec<(&str, Class)> = assets
            .iter()
            .map(|code| (*code, assets::class(code)))
            .collect();
        self.admit_classed(&classed)
    }

    /// [`Self::admit`] with the provider's own class for each asset (a stock
    /// or metal is `Excluded`, counted and never kept).
    pub fn admit_classed(&mut self, assets: &[(&str, Class)]) -> bool {
        let mut classed: Vec<(&str, Class)> = assets
            .iter()
            .copied()
            .filter(|(code, _)| !code.is_empty())
            .collect();
        classed.sort_unstable_by(|a, b| a.0.cmp(b.0));
        classed.dedup_by(|a, b| a.0 == b.0);
        let (codes, classes): (Vec<&str>, Vec<Class>) = classed.into_iter().unzip();
        if classes.contains(&Class::Bitcoin) {
            return true;
        }
        if codes.is_empty() {
            return false;
        }
        if classes.iter().all(|class| *class == Class::Fiat) {
            self.fiat_only += 1;
            self.tally.leave("fiat_only", 1);
            return false;
        }
        // Kept when the scope keeps one of its crypto assets. An excluded
        // asset (a stock) is counted; traded against a kept crypto asset,
        // that leg is a disposal the exchange's parser must refuse.
        let mut kept = false;
        for (code, class) in codes.iter().zip(&classes) {
            match class {
                Class::Crypto if self.reads == Reads::BitcoinOnly => {
                    *self.unread.entry((*code).to_owned()).or_default() += 1;
                }
                Class::Crypto => kept |= self.tally.admit(self.scope, code, *class),
                Class::Excluded => {
                    self.tally.admit(self.scope, code, *class);
                }
                _ => {}
            }
        }
        if !kept {
            self.other += 1;
            self.tally.leave("unsupported_asset", 1);
        }
        kept
    }

    /// Whether a leg of an event already admitted is kept: Bitcoin always,
    /// another crypto asset as [`Self::admit`] keeps it; a leg left out (a
    /// third-asset fee in a `bitcoin` wallet) is counted.
    pub fn keeps(&mut self, code: &str, class: Class) -> bool {
        match class {
            Class::Crypto if self.reads == Reads::BitcoinOnly => {
                *self.unread.entry(code.to_owned()).or_default() += 1;
                false
            }
            class => self.tally.admit(self.scope, code, class),
        }
    }

    /// Names, in the envelope's `next_step`, a history the exchange's
    /// importer does not read.
    pub fn notice(&mut self, text: String) {
        self.tally.notice(text);
    }

    /// Counts BTC deposits and withdrawals left out because they moved on
    /// another network, where BTC is a token (`assets.other_network`).
    pub fn other_network(&mut self, rows: i64) {
        self.tally.other_network(self.exchange.provider, rows);
    }

    /// Sets the envelope's `skipped` to the exchange's own counts.
    pub fn counted(&mut self, counts: Py) {
        self.counted = Some(counts);
    }

    /// The wallet's asset scope.
    pub fn scope(&self) -> Scope {
        self.scope
    }

    /// The command that sets this wallet's scope to `crypto`.
    pub fn keep_command(&self) -> String {
        assets::keep_command(&self.wallet)
    }

    /// Counts an event left out whose assets the exchange does not name:
    /// fiat only, or another asset.
    pub fn leave(&mut self, fiat: bool) {
        match fiat {
            true => self.fiat_only += 1,
            false => self.other += 1,
        }
        let reason = if fiat {
            "fiat_only"
        } else {
            "unsupported_asset"
        };
        self.tally.leave(reason, 1);
    }

    /// Counts source rows an export's reader does not book, for reasons
    /// other than their asset (`assets::Tally::leave`).
    pub fn left_out(&mut self, reason: &'static str, rows: usize) {
        self.tally.leave(reason, rows as i64);
    }

    /// Maps one admitted event to its record.
    pub fn push(&mut self, event: Event) -> Result<(), AppError> {
        let Event {
            external_id,
            occurred_at,
            kind,
            sent,
            received,
            fee,
            pricing,
            description,
            raw,
            payment_hash,
        } = event;
        let (inbound, leg) = match (received, sent) {
            (Some(leg), None) => (true, leg),
            (None, Some(leg)) => (false, leg),
            _ => {
                return Err(AppError::new(
                    "internal_error",
                    "An exchange event without exactly one moving leg",
                ))
            }
        };
        let (kind, reference) = match kind {
            Kind::Movement(kind) => (kind, None),
            Kind::Trade if inbound => ("buy", None),
            Kind::Trade => ("sell", None),
            Kind::Swap(reference) => ("swap", Some(reference)),
            Kind::Fee if inbound => {
                return Err(AppError::new("internal_error", "An incoming fee row"))
            }
            Kind::Fee => ("fee", None),
        };
        let (amount, fee) = match kind {
            "fee" => assets::fee_only(leg.amount),
            _ => (leg.amount, fee),
        };
        if let Some(PaymentHash {
            network: Some(network),
            ..
        }) = &payment_hash
        {
            self.networks.push((external_id.clone(), network));
        }
        let mut record = record(Entry {
            provider: self.exchange.provider,
            external_id,
            occurred_at,
            inbound,
            asset: leg.asset,
            amount,
            fee,
            kind,
            raw,
            description,
            pricing,
        })?;
        if let Some(reference) = reference {
            kassiber_envelope::set(&mut record, "swap_ref", Py::Str(reference));
        }
        if let Some(PaymentHash { hash, .. }) = payment_hash {
            // The source Strike's importer writes; custody trusts it only
            // from a source that provably wrote it (`payment_hash_provenance`).
            kassiber_envelope::set(&mut record, "payment_hash", s(hash));
            kassiber_envelope::set(&mut record, "payment_hash_source", s("importer"));
        }
        self.records.push(record);
        Ok(())
    }

    /// Counts a move between the user's own balances on the exchange, or a
    /// provider entry and its reversal: the account's holdings do not
    /// change, so nothing is stored.
    pub fn internal(&mut self) {
        self.internal += 1;
        self.tally.leave("zero", 1);
    }

    /// Names a record id the provider's history shows never took effect (a
    /// withdrawal it cancelled), so a sync refuses while the wallet still
    /// counts the row an earlier sync stored under it.
    pub fn void(&mut self, external_id: PyStr) {
        self.voided.push(external_id);
    }

    /// Merchant evidence the fetch read, stored with the rows in the same
    /// write ([`merchant_evidence::store`]); evidence only, never a row.
    pub fn merchant(&mut self, batch: merchant_evidence::Batch) {
        let kept = self.merchant.get_or_insert_with(Default::default);
        kept.records.extend(batch.records);
        kept.skipped += batch.skipped;
        kept.unavailable |= batch.unavailable;
        kept.warnings.extend(batch.warnings);
    }

    pub fn finish(mut self) -> Mapped {
        self.tally.unread(self.exchange.provider, &self.unread);
        let counts = [self.fiat_only, self.other, self.internal];
        let skipped = self.counted.or(self.exchange.skipped.map(|keys| {
            dict(
                keys.iter()
                    .zip(counts)
                    .map(|(key, count)| (*key, Py::from(count)))
                    .collect::<Vec<_>>(),
            )
        }));
        Mapped {
            records: self.records,
            tally: self.tally,
            skipped,
            voided: self.voided,
            networks: self.networks,
            merchant: self.merchant,
        }
    }
}

/// `Date` and `Time` (`YYYY-MM-DD`, `HH:MM:SS[.fff]`), wall time in `zone`,
/// as Unix milliseconds: the one wall-time reader of every exchange export
/// (Bitvavo in Europe/Amsterdam or UTC, Bitcoin.de in Europe/Berlin). A wall time the clock change skips or repeats has
/// no single instant and is refused.
pub(super) fn wall_time(zone: &str, date: &str, clock: &str) -> Result<i64, String> {
    use kassiber_pytext::zone::{civil_from_days, days_from_civil, Zone};
    let zone = match zone {
        "Europe/Amsterdam" => Zone::eu("Europe/Amsterdam", 3600),
        "Europe/Berlin" => Zone::eu("Europe/Berlin", 3600),
        "UTC" | "Etc/UTC" => Zone::utc("UTC"),
        _ => {
            let zone: String = zone.chars().take(40).collect();
            return Err(format!(
                "time zone '{zone}'; Kassiber reads exchange exports in Europe/Amsterdam, Europe/Berlin or UTC"
            ));
        }
    };
    let bad = || "a Date or Time Kassiber cannot read".to_owned();
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let fields = |text: &str, separator: char, widths: [usize; 3]| -> Option<[i64; 3]> {
        let parts: Vec<&str> = text.split(separator).collect();
        let ok = parts.len() == 3
            && parts
                .iter()
                .zip(widths)
                .all(|(p, w)| p.len() == w && digits(p));
        ok.then(|| [0, 1, 2].map(|i| parts[i].parse().unwrap_or(-1)))
    };
    let (whole, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    let ([year, month, day], [hour, minute, second]) = (
        fields(date, '-', [4, 2, 2]).ok_or_else(bad)?,
        fields(whole, ':', [2, 2, 2]).ok_or_else(bad)?,
    );
    let days = days_from_civil(year, month, day);
    // The EU summer-time rule read here holds since 1996.
    if !digits(fraction)
        || year < 1996
        || civil_from_days(days) != (year, month, day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(bad());
    }
    // The fraction to whole milliseconds (`.5` is 500, `.473` 473).
    let millis: i64 = format!("{:0<3}", &fraction[..fraction.len().min(3)])
        .parse()
        .map_err(|_| bad())?;
    let local = days * 86_400 + hour * 3600 + minute * 60 + second;
    match (
        zone.local_offset_fold(local, false),
        zone.local_offset_fold(local, true),
    ) {
        (Some(a), Some(b)) if a == b => Ok((local - a) * 1_000 + millis),
        _ => Err("a wall time the summer-time change skips or repeats".into()),
    }
}
