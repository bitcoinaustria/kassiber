//! Comparison hints for separate validated exports. A timestamp is never an ID.
//! Only complete receipts from the same reader can reconcile repeated
//! movements in one slot without individual review.
use super::super::{
    dec, exchange_api, history::HistoryVenue, integer_or_zero, repeat, string,
    synthetic_csv_identity, Decimal, Fields, Format,
};
use super::same::near;
use super::Normal;
use kassiber_pydecimal::RowAmounts;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Reference {
    source: String,
    pub(super) id: String,
    asset: String,
    direction: String,
    role: &'static str,
}

// Reports from Bitfinex can use the same number for unrelated records.
fn bitfinex_prefix(kind: &str) -> Option<&'static str> {
    match kind {
        "buy" | "sell" => Some("bitfinex:trade:"),
        "deposit" | "withdrawal" => Some("bitfinex:movement:"),
        "lending_interest" => Some("bitfinex:ledger:"),
        _ => None,
    }
}

// Only undo decorations added by the matching native reader. Original IDs
// can themselves contain colons, prefixes and text like ":fee".
fn native_reference(format: &str, kind: &str, direction: &str, external: String) -> String {
    let prefix = match (format, kind) {
        ("bitpanda_csv", _) => Some("bitpanda:csv:"),
        ("kraken_csv", _) => {
            return external
                .strip_prefix("kraken:")
                .unwrap_or(&external)
                .to_owned()
        }
        ("bitvavo_csv", _) => Some("bitvavo:"),
        ("bitstamp_csv", _) => Some("bitstamp:"),
        ("bitcoinde_csv", "buy" | "sell") => Some("bitcoinde:"),
        ("bitfinex_csv", _) => bitfinex_prefix(kind),
        // Keep synthetic IDs such as Binance history and Bitcoin.de movements intact.
        _ => None,
    };
    let suffix = match (kind, direction) {
        // Each Bitpanda leg is a row with its own ID.
        ("swap", _) if format == "bitpanda_csv" => "",
        ("swap", "inbound") => ":in",
        ("swap", "outbound") => ":out",
        ("fee", "outbound") => ":fee",
        _ => "",
    };
    let Some(id) = prefix
        .and_then(|p| external.strip_prefix(p))
        .and_then(|s| s.strip_suffix(suffix))
    else {
        return external;
    };
    if format == "bitstamp_csv" {
        // Bitstamp pads its decimal transaction numbers to 20 digits.
        return id
            .parse::<u128>()
            .map(|n| n.to_string())
            .unwrap_or(external);
    }
    id.to_owned()
}

impl Reference {
    /// A chain transaction rather than a provider's record.
    pub(super) fn chain(&self) -> bool {
        self.source.is_empty()
    }
}

/// What one stored or incoming movement says, in every reader's own words
/// reduced to the same terms.
pub(super) struct Terms {
    venue: Option<HistoryVenue>,
    pub source: String,
    account: String,
    pub reference: String,
    pub kind: String,
    amount: i64,
    fee: i64,
    inclusive: bool,
    currency: String,
    value: Option<Decimal>,
}

/// Time, asset and direction.
pub(super) type Slot = (String, String, String);

pub(super) fn slot(fields: &Fields) -> Slot {
    (
        string(fields, "occurred_at"),
        string(fields, "asset"),
        string(fields, "direction"),
    )
}

impl Terms {
    /// `format` names the reader (`bitstamp_csv`), or for a synced wallet its
    /// kind in the same form. `None`: a value that is no number.
    pub(super) fn of(format: &str, fields: &Fields) -> Option<Self> {
        let account = Format::from_source_format(format)
            .map(|reader| repeat::account(reader, fields))
            .unwrap_or_default();
        Self::with_account(format, fields, account)
    }

    /// [`Self::of`] a row the plan has read.
    pub(super) fn read(format: Format, row: &Normal) -> Option<Self> {
        Self::with_account(format.name(), &row.record.fields, row.account.clone())
    }

    fn with_account(format: &str, fields: &Fields, account: String) -> Option<Self> {
        let fiat = string(fields, "fiat_value_exact");
        let value = if fiat.is_empty() {
            None
        } else {
            Some(dec(&fiat).ok()?)
        };
        let source = match format {
            "cointracking_csv" | "blockpit_csv" => match string(fields, "counterparty")
                .trim()
                .to_lowercase()
                .as_str()
            {
                "cointracking" | "blockpit" => String::new(),
                name => name.to_owned(),
            },
            // A table names no source, so nothing in it is surely one's own.
            "generic_ledger" => String::new(),
            name if name.starts_with("history_") => {
                string(fields, "counterparty").trim().to_lowercase()
            }
            "bitcoinde_csv" => "bitcoin.de".into(),
            "binance_history_csv" | "binance_supplemental_csv" => "binance".into(),
            _ => format.trim_end_matches("_csv").into(),
        };
        let kind = string(fields, "kind");
        let reference = match format {
            name if name.starts_with("history_") => {
                string(fields, "pricing_external_ref").trim().to_owned()
            }
            "cointracking_csv" | "blockpit_csv" => {
                string(fields, "pricing_external_ref").trim().to_owned()
            }
            _ => {
                let external = string(fields, "external_id");
                // An id made of the row's own content is no provider's id.
                let made = exchange_api::derived_id(&external)
                    || synthetic_csv_identity(&external, &string(fields, "raw_json")).is_some();
                if made {
                    String::new()
                } else {
                    native_reference(format, &kind, &string(fields, "direction"), external)
                }
            }
        };
        Some(Self {
            venue: HistoryVenue::of(fields),
            source,
            account,
            reference,
            kind,
            amount: integer_or_zero(fields.get("amount")),
            fee: integer_or_zero(fields.get("fee")),
            inclusive: integer_or_zero(fields.get("amount_includes_fee")) != 0,
            // The book fills a missing currency with its own; without a value
            // it says nothing.
            currency: value
                .as_ref()
                .map(|_| string(fields, "fiat_currency"))
                .unwrap_or_default(),
            value,
        })
    }

    /// The provider's ID for this leg, or a shared chain transaction ID.
    pub(super) fn identity(&self, slot: &Slot) -> Option<Reference> {
        if self.reference.is_empty() {
            return None;
        }
        // A chain hash identifies the transaction across sources, not an individual output.
        let chain = exchange_api::chain_hash(&self.reference);
        if self.source.is_empty() && !chain {
            return None;
        }
        Some(Reference {
            source: if chain {
                String::new()
            } else {
                self.source.clone()
            },
            id: if chain {
                self.reference.to_lowercase()
            } else {
                self.reference.clone()
            },
            asset: slot.1.clone(),
            direction: slot.2.clone(),
            role: match (self.source.as_str(), self.kind.as_str()) {
                _ if chain => "",
                ("bitfinex", kind) => bitfinex_prefix(kind).unwrap_or_default(),
                ("bitstamp" | "bitvavo", "fee") => "fee",
                // Bitvavo uses the same transaction ID for the principal
                // even if another export describes a buy as a swap.
                ("bitstamp", "swap") => "swap",
                _ => "",
            },
        })
    }

    /// Two wallets can each receive an equal output of the same transaction.
    pub(super) fn ambiguous_receipt(&self, other: &Self, slot: &Slot) -> bool {
        slot.2 == "inbound"
            && exchange_api::chain_hash(&self.reference)
            && self.reference.eq_ignore_ascii_case(&other.reference)
            && (self.source != other.source
                || self.account.is_empty()
                || self.account != other.account)
    }

    /// Both describe the movement identically as far as both describe it.
    pub(super) fn matches(&self, other: &Terms) -> bool {
        let mut comparison = Comparison::default();
        comparison.compare(Some(self), Some(other));
        comparison.conflicts == 0
    }

    /// The same provider lists the two under different ids or accounts.
    pub(super) fn separate(&self, other: &Terms) -> bool {
        let differ = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a != b;
        HistoryVenue::distinct(self.venue.as_ref(), other.venue.as_ref())
            || self.source == other.source
                && !self.source.is_empty()
                && (differ(&self.reference, &other.reference)
                    || differ(&self.account, &other.account))
    }

    /// The same coins, whether an amount includes its fee or not and whatever
    /// price or label each source gave them.
    pub(super) fn same_quantity(&self, other: &Terms) -> bool {
        // Equal principal alone cannot settle two different withdrawal fees.
        // Match the fee and principal exactly across gross and net exports.
        if self.kind == "withdrawal"
            && other.kind == "withdrawal"
            && (self.fee > 0 || other.fee > 0)
        {
            let parts = |t: &Terms| {
                RowAmounts::from_row(
                    "outbound",
                    i128::from(t.amount),
                    i128::from(t.fee),
                    t.inclusive,
                )
            };
            return parts(self) == parts(other);
        }
        let debit = |t: &Terms| t.amount + if t.inclusive { 0 } else { t.fee };
        let principal = |t: &Terms| t.amount - if t.inclusive { t.fee } else { 0 };
        if self.amount == 0 || other.amount == 0 {
            // A fee-only row is its fee.
            return debit(self) == debit(other);
        }
        near(&[self.amount], &[other.amount])
            || near(&[debit(self)], &[debit(other)])
            || near(&[principal(self)], &[principal(other)])
    }
}

#[derive(Default)]
struct Comparison {
    matches: usize,
    conflicts: usize,
    reasons: BTreeSet<&'static str>,
}

impl Comparison {
    fn compare(&mut self, a: Option<&Terms>, b: Option<&Terms>) {
        let (Some(a), Some(b)) = (a, b) else {
            self.conflicts += 1;
            self.reasons.insert("multiple_records");
            return;
        };
        // A provider id or venue may disprove an economic match. Never
        // use it alone as proof that two observations are identical.
        let mut conflict = false;
        for (different, reason) in [
            (
                HistoryVenue::distinct(a.venue.as_ref(), b.venue.as_ref())
                    || (!a.source.is_empty() && !b.source.is_empty() && a.source != b.source)
                    || (!a.account.is_empty() && !b.account.is_empty() && a.account != b.account),
                "source",
            ),
            (
                !a.reference.is_empty() && !b.reference.is_empty() && a.reference != b.reference,
                "reference",
            ),
            (a.kind != b.kind, "kind"),
            (a.amount != b.amount, "amount"),
            (a.fee != b.fee || a.inclusive != b.inclusive, "fee"),
            (a.currency != b.currency, "currency"),
            (a.value != b.value, "execution_value"),
        ] {
            if different {
                conflict = true;
                self.reasons.insert(reason);
            }
        }
        if conflict {
            self.conflicts += 1;
        } else {
            self.matches += 1;
        }
    }
}

/// Bounds on the comparison the preview shows. A plan checks every row it
/// imports against the book by itself.
const MAX_RECORDS: usize = 200_000;
const MAX_COMPARISONS: usize = 400_000;
const MAX_PAIRS: usize = 8_192;

type Occurrences = BTreeMap<repeat::Proof, usize>;
type Evidence = BTreeMap<String, Occurrences>;

pub(super) struct Observations(Vec<(Slot, Terms)>, Evidence);

#[derive(Default)]
pub(super) struct Index {
    versions: BTreeMap<usize, Evidence>,
    // None marks multiple records from that source. Never greedily pair them.
    slots: BTreeMap<Slot, BTreeMap<usize, Option<Terms>>>,
    // Preserve references even where multiple records share a slot.
    references: BTreeMap<Reference, Vec<(String, usize)>>,
    sizes: BTreeMap<usize, usize>,
    rows: usize,
}

impl Index {
    fn limited(&self, deadline: Instant) -> bool {
        self.rows >= MAX_RECORDS || Instant::now() >= deadline
    }

    /// Normalizes an export's rows for the comparison. Refused with a fixed
    /// reason when an amount is finer than the book stores.
    pub(super) fn inspect(
        &mut self,
        format: &str,
        records: &[Normal],
        deadline: Instant,
    ) -> Result<(Value, Observations), &'static str> {
        let reader = Format::from_source_format(format).ok_or("other")?;
        let mut observations = Vec::new();
        let mut evidence = BTreeMap::<String, Occurrences>::new();
        for row in records {
            if self.limited(deadline) {
                return Err("limit");
            }
            self.rows += 1;
            let record = &row.record;
            if !repeat::precise(record) {
                return Err("amount");
            }
            let fields = &record.fields;
            let slot = slot(fields);
            let terms = Terms::read(reader, row).ok_or("price")?;
            if let Some(key) = row.proof {
                *evidence
                    .entry(slot.0.clone())
                    .or_default()
                    .entry(key)
                    .or_default() += 1;
            }
            observations.push((slot, terms));
        }
        // Dates are normalized in UTC. Count distinct assets without echoing
        // potentially identifying provider symbols or token contracts.
        let days = observations
            .iter()
            .filter_map(|((at, _, _), _)| at.get(..10));
        let first = days.clone().min().ok_or("date")?;
        let last = days.max().ok_or("date")?;
        let assets = observations
            .iter()
            .map(|((_, asset, _), _)| asset)
            .collect::<BTreeSet<_>>()
            .len();
        let coverage = json!({"first_date": first, "last_date": last, "asset_count": assets});
        Ok((coverage, Observations(observations, evidence)))
    }

    pub(super) fn include(
        &mut self,
        file: usize,
        Observations(observations, evidence): Observations,
    ) {
        self.sizes.insert(file, observations.len());
        if evidence.values().flat_map(|at| at.values()).sum::<usize>() == observations.len() {
            self.versions.insert(file, evidence);
        }
        for (slot, terms) in observations {
            if let Some(key) = terms.identity(&slot) {
                self.references
                    .entry(key)
                    .or_default()
                    .push((slot.0.clone(), file));
            }
            self.slots
                .entry(slot)
                .or_default()
                .entry(file)
                .and_modify(|previous| *previous = None)
                .or_insert(Some(terms));
        }
    }

    // A changed timestamp can hide a correction from the time-slot
    // comparison. Never propose both versions of the same provider leg.
    fn shifted_references(&self) -> BTreeSet<usize> {
        self.references
            .values()
            .filter(|entries| entries.windows(2).any(|p| p[0].0 != p[1].0))
            .flat_map(|entries| entries.iter().map(|(_, index)| *index))
            .collect()
    }

    pub(super) fn annotate(&self, files: &mut [Value], complete: bool) -> bool {
        let mut pairs = BTreeMap::<(usize, usize), Comparison>::new();
        let mut budget = MAX_COMPARISONS;
        for group in self.slots.values() {
            for (&left, a) in group {
                for (&right, b) in group.range((left + 1)..) {
                    if budget == 0 || pairs.len() >= MAX_PAIRS {
                        return false;
                    }
                    budget -= 1;
                    pairs
                        .entry((left, right))
                        .or_default()
                        .compare(a.as_ref(), b.as_ref());
                }
            }
        }
        if complete {
            self.suggest(&pairs, files);
        }
        for (
            (left, right),
            Comparison {
                matches,
                conflicts,
                reasons,
            },
        ) in pairs
        {
            for (file, other) in [(left, right), (right, left)] {
                let entries = files[file - 1]["overlaps"].take();
                let mut entries = match entries {
                    Value::Array(values) => values,
                    _ => Vec::new(),
                };
                let mut summary = json!({"index":other,"matches":matches,"conflicts":conflicts});
                if !reasons.is_empty() {
                    summary["reasons"] = json!(reasons);
                }
                entries.push(summary);
                files[file - 1]["overlaps"] = Value::Array(entries);
            }
        }
        true
    }

    // For different versions of the same provider export, compare full rows,
    // never just amounts. At each shared instant all legs have to agree.
    // Repeated identical rows keep the largest count in any one file. A
    // different fee, counterparty, provider ID or partial swap breaks the group.
    fn versions(&self, group: &[usize], files: &mut [Value]) -> bool {
        let format = &files[group[0] - 1]["format"];
        let mut union: BTreeMap<&str, Occurrences> = BTreeMap::new();
        for &i in group {
            if files[i - 1]["format"] != *format {
                return false;
            }
            let Some(entries) = self.versions.get(&i) else {
                return false;
            };
            for (at, rows) in entries {
                let largest = union.entry(at).or_default();
                for (&key, &n) in rows {
                    let prior = largest.entry(key).or_default();
                    *prior = n.max(*prior);
                }
            }
        }
        let count = union.values().flat_map(|rows| rows.values()).sum::<usize>();
        if let Some(&covers) = group.iter().filter(|i| self.sizes[i] == count).min() {
            for &i in group {
                files[i - 1]["suggested_source"] = json!(covers);
            }
        } else {
            // Without a complete superset, require every shared instant to
            // have the same records. Only their multiplicity may vary and
            // some file must actually show the full set at that instant.
            let mut covered = BTreeSet::new();
            for &i in group {
                for (at, rows) in &self.versions[&i] {
                    let all = &union[at.as_str()];
                    if !rows.keys().eq(all.keys()) {
                        return false;
                    }
                    if rows == all {
                        covered.insert(at);
                    }
                }
            }
            if covered.len() != union.len() {
                return false;
            }
            // The folder plan must simulate all versions together, in this
            // order, to show disjoint counts and one shared destination.
            for &i in group {
                files[i - 1]["export_group"] = json!(group);
            }
        }
        true
    }

    // Prefer a strict superset. Otherwise recommend whole files only when
    // unique observations force a disjoint cover. Count normalized legs.
    // This is a preview hint, never permission to discard or merge records.
    fn suggest(&self, pairs: &BTreeMap<(usize, usize), Comparison>, files: &mut [Value]) {
        let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
        let shifted = self.shifted_references();
        let mut ambiguous = BTreeSet::new();
        for (&(a, b), pair) in pairs {
            neighbors.entry(a).or_default().push(b);
            neighbors.entry(b).or_default().push(a);
            if pair.conflicts != 0 {
                ambiguous.extend([a, b]);
            }
        }
        let mut mandatory = BTreeSet::new();
        for group in self.slots.values() {
            if group.len() == 1 {
                mandatory.extend(group.keys().copied());
            }
            ambiguous.extend(
                group
                    .iter()
                    .filter_map(|(&i, terms)| terms.is_none().then_some(i)),
            );
        }
        let mut seen = BTreeSet::new();
        for &root in neighbors.keys() {
            if seen.contains(&root) {
                continue;
            }
            let mut pending = vec![root];
            let mut group = Vec::new();
            while let Some(file) = pending.pop() {
                if seen.insert(file) {
                    group.push(file);
                    pending.extend(&neighbors[&file]);
                }
            }
            group.sort_unstable();
            if group.iter().any(|i| shifted.contains(i)) || self.versions(&group, files) {
                continue;
            }
            if group.iter().any(|i| ambiguous.contains(i)) {
                continue;
            }
            let Some(&best) = group.iter().max_by_key(|i| self.sizes[i]) else {
                continue;
            };
            // A failed full-record comparison of one reader must not
            // become a covering-file suggestion on weaker evidence.
            let mixed_readers = group
                .iter()
                .any(|&i| files[i - 1]["format"] != files[best - 1]["format"]);
            if mixed_readers
                && group.iter().all(|&i| {
                    i == best
                        || (self.sizes[&i] < self.sizes[&best]
                            && pairs
                                .get(&(i.min(best), i.max(best)))
                                .is_some_and(|p| p.matches == self.sizes[&i]))
                })
            {
                for i in group {
                    files[i - 1]["suggested_source"] = json!(best);
                }
                continue;
            }

            // Only choose files which contain a movement found nowhere
            // else in the group. Every other source must be fully matched
            // by those files, which must not overlap one another.
            let chosen: BTreeSet<_> = group
                .iter()
                .copied()
                .filter(|i| mandatory.contains(i))
                .collect();
            if chosen.len() < 2
                || !group.iter().all(|i| {
                    let mut covered = 0;
                    for &j in &neighbors[i] {
                        if chosen.contains(&j) {
                            if chosen.contains(i) {
                                return false;
                            }
                            covered += pairs[&((*i).min(j), (*i).max(j))].matches;
                        }
                    }
                    chosen.contains(i) || covered == self.sizes[i]
                })
            {
                continue;
            }
            // Do not suggest splitting a swap or fee across two sources
            // even if all of its legs occur separately in the selection.
            let mut by_time = BTreeMap::new();
            if self.slots.iter().any(|((at, _, _), entries)| {
                entries
                    .keys()
                    .filter(|i| chosen.contains(i))
                    .any(|&i| by_time.insert(at, i).is_some_and(|previous| previous != i))
            }) {
                continue;
            }
            for i in group {
                files[i - 1]["suggested_sources"] = json!(chosen);
            }
        }
    }
}

#[test]
fn reference_normalization_only_removes_mapper_decorations() {
    for (format, kind, id) in [
        (
            "binance_history_csv",
            "buy",
            "binance:csv:time:Spot:EUR-BTC",
        ),
        ("bitcoinde_csv", "deposit", "bitcoinde:time:0:100"),
        (
            "ledgerlive_csv",
            "deposit",
            "ledgerlive:time:inbound:BTC:1:0",
        ),
    ] {
        assert_eq!(native_reference(format, kind, "inbound", id.into()), id);
    }
    assert_eq!(
        native_reference("bitvavo_csv", "buy", "inbound", "bitvavo:id:in".into()),
        "id:in"
    );
    assert_eq!(
        native_reference(
            "bitstamp_csv",
            "fee",
            "outbound",
            "bitstamp:00000000000000000042:fee".into()
        ),
        "42"
    );
}
