//! Comparison hints for separate validated exports. A timestamp is never an ID.
//! Only complete receipts from the same reader can reconcile repeated
//! movements in one slot without individual review.
use super::super::{csv, dec, integer_or_zero, normalize, repeat, string, Decimal, Format};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Reference {
    source: String,
    id: String,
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

struct Terms {
    source: String,
    account: String,
    reference: String,
    kind: String,
    amount: i64,
    fee: i64,
    inclusive: bool,
    currency: String,
    value: Option<Decimal>,
}

type Slot = (String, String, String);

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
                (!a.source.is_empty() && !b.source.is_empty() && a.source != b.source)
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
    pub(super) fn limited(&self, deadline: Instant) -> bool {
        self.rows >= 40_000 || Instant::now() >= deadline
    }

    pub(super) fn inspect(
        &mut self,
        format: &str,
        rows: &[csv::Row],
        deadline: Instant,
        mut checked: Option<&mut Vec<super::target::Checked>>,
    ) -> Option<(Value, Observations)> {
        let reader = Format::from_source_format(format)?;
        let mut observations = Vec::new();
        let mut evidence = BTreeMap::<String, Occurrences>::new();
        for row in rows {
            if self.limited(deadline) {
                return None;
            }
            self.rows += 1;
            let record = normalize(row).ok()?;
            if !repeat::precise(&record) {
                return None;
            }
            let fields = &record.fields;
            let asset = string(fields, "asset");
            let slot = (
                string(fields, "occurred_at"),
                asset,
                string(fields, "direction"),
            );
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
                "bitcoinde_csv" => "bitcoin.de".into(),
                "binance_history_csv" => "binance".into(),
                _ => format.trim_end_matches("_csv").into(),
            };
            let kind = string(fields, "kind");
            let reference = match format {
                "cointracking_csv" | "blockpit_csv" => row.data["pricing_external_ref"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                _ => native_reference(format, &kind, &slot.2, string(fields, "external_id")),
            };
            let terms = Terms {
                source,
                account: repeat::account(reader, fields),
                reference,
                kind,
                amount: integer_or_zero(fields.get("amount")),
                fee: integer_or_zero(fields.get("fee")),
                inclusive: integer_or_zero(fields.get("amount_includes_fee")) != 0,
                currency: string(fields, "fiat_currency"),
                value,
            };
            let proof = repeat::proof(reader, fields);
            if let Some(key) = proof {
                *evidence
                    .entry(slot.0.clone())
                    .or_default()
                    .entry(key)
                    .or_default() += 1;
            }
            if let Some(selected) = &mut checked {
                selected.push(super::target::Checked { record, proof });
            }
            observations.push((slot, terms));
        }
        // Dates are normalized in UTC. Count distinct assets without echoing
        // potentially identifying provider symbols or token contracts.
        let days = observations
            .iter()
            .filter_map(|((at, _, _), _)| at.get(..10));
        let first = days.clone().min()?;
        let last = days.max()?;
        let assets = observations
            .iter()
            .map(|((_, asset, _), _)| asset)
            .collect::<BTreeSet<_>>()
            .len();
        let coverage = json!({"first_date": first, "last_date": last, "asset_count": assets});
        Some((coverage, Observations(observations, evidence)))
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
            if !terms.source.is_empty() && !terms.reference.is_empty() {
                let key = Reference {
                    source: terms.source.clone(),
                    id: terms.reference.clone(),
                    asset: slot.1.clone(),
                    direction: slot.2.clone(),
                    role: match (terms.source.as_str(), terms.kind.as_str()) {
                        ("bitfinex", kind) => bitfinex_prefix(kind).unwrap_or_default(),
                        ("bitstamp" | "bitvavo", "fee") => "fee",
                        // Bitvavo uses the same transaction ID for the principal
                        // even if another export describes a buy as a swap.
                        ("bitstamp", "swap") => "swap",
                        _ => "",
                    },
                };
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

    // A movement in a different wallet can be a prior migration. Matching
    // dates alone never select a target, but they can require a closer look.
    pub(super) fn book_conflicts(
        &self,
        conn: &super::super::Connection,
        profile: &str,
        targets: &BTreeMap<usize, String>,
    ) -> Result<BTreeSet<usize>, kassiber_envelope::AppError> {
        use crate::database_error;
        let mut conflicts = self.shifted_references();
        let mut statement = conn
            .prepare(
                "SELECT occurred_at,asset,direction,wallet_id FROM transactions
             WHERE profile_id=?1 AND COALESCE(excluded,0)=0",
            )
            .map_err(database_error)?;
        let mut rows = statement.query([profile]).map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let at = (
                row.get(0).map_err(database_error)?,
                row.get(1).map_err(database_error)?,
                row.get(2).map_err(database_error)?,
            );
            if let Some(group) = self.slots.get(&at) {
                let owner: String = row.get(3).map_err(database_error)?;
                conflicts.extend(
                    group
                        .keys()
                        .filter(|i| targets.get(i) != Some(&owner))
                        .copied(),
                );
            }
        }
        Ok(conflicts)
    }

    pub(super) fn annotate(&self, files: &mut [Value], complete: bool) -> bool {
        let mut pairs = BTreeMap::<(usize, usize), Comparison>::new();
        let mut budget = 40_000usize;
        for group in self.slots.values() {
            for (&left, a) in group {
                for (&right, b) in group.range((left + 1)..) {
                    if budget == 0 || pairs.len() >= 2048 {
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
