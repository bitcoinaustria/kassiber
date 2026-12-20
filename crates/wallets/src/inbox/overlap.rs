//! Comparison hints for separate validated exports. A timestamp is never an ID.
//! Repeated movements in the same slot require review even when values agree.
use super::super::{csv, dec, integer_or_zero, normalize, string, Decimal};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

type Reference = (String, String, String, String);

struct Terms {
    source: String,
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
                !a.source.is_empty() && !b.source.is_empty() && a.source != b.source,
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

#[derive(Default)]
pub(super) struct Index {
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

    pub(super) fn include(
        &mut self,
        file: usize,
        format: &str,
        rows: &[csv::Row],
        deadline: Instant,
    ) -> Option<Value> {
        let mut observations = Vec::new();
        for row in rows {
            if self.limited(deadline) {
                return None;
            }
            self.rows += 1;
            let record = normalize(row).ok()?;
            if record.deferred.is_some() || !record.binding_errors.is_empty() {
                return None;
            }
            // The older BTC import path can round to msat. A rounded
            // quantity must never decide that two exports are equivalent.
            let fields = record.fields;
            if string(&fields, "asset") == "BTC" {
                for (field, quantity) in [("amount", &record.amount), ("fee", &record.fee)] {
                    if super::assets::exact_units("BTC", field, quantity).ok()?
                        != integer_or_zero(fields.get(field))
                    {
                        return None;
                    }
                }
            }
            let slot = (
                string(&fields, "occurred_at"),
                string(&fields, "asset"),
                string(&fields, "direction"),
            );
            let fiat = string(&fields, "fiat_value_exact");
            let value = if fiat.is_empty() {
                None
            } else {
                Some(dec(&fiat).ok()?)
            };
            let source = match format {
                "cointracking_csv" | "blockpit_csv" => match string(&fields, "counterparty")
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
            let reference = match format {
                "cointracking_csv" | "blockpit_csv" => row.data["pricing_external_ref"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
                "bitstamp_csv" => {
                    let external = string(&fields, "external_id");
                    external
                        .strip_prefix("bitstamp:")
                        .and_then(|id| id.parse::<u64>().ok())
                        .map(|id| id.to_string())
                        .unwrap_or_default()
                }
                _ => string(&fields, "external_id"),
            };
            let terms = Terms {
                source,
                reference,
                kind: string(&fields, "kind"),
                amount: integer_or_zero(fields.get("amount")),
                fee: integer_or_zero(fields.get("fee")),
                inclusive: integer_or_zero(fields.get("amount_includes_fee")) != 0,
                currency: string(&fields, "fiat_currency"),
                value,
            };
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
        self.sizes.insert(file, observations.len());
        for (slot, terms) in observations {
            if !terms.source.is_empty() && !terms.reference.is_empty() {
                let key = (
                    terms.source.clone(),
                    terms.reference.clone(),
                    slot.1.clone(),
                    slot.2.clone(),
                );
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
        Some(coverage)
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

    // Prefer a strict superset. Otherwise recommend whole files only when
    // unique observations force a disjoint cover. Count normalized legs.
    // This is a preview hint, never permission to discard or merge records.
    fn suggest(&self, pairs: &BTreeMap<(usize, usize), Comparison>, files: &mut [Value]) {
        let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
        let mut ambiguous = self.shifted_references();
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
            if group.iter().any(|i| ambiguous.contains(i)) {
                continue;
            }
            let Some(&best) = group.iter().max_by_key(|i| self.sizes[i]) else {
                continue;
            };
            if group.iter().all(|&i| {
                i == best
                    || (self.sizes[&i] < self.sizes[&best]
                        && pairs
                            .get(&(i.min(best), i.max(best)))
                            .is_some_and(|p| p.matches == self.sizes[&i]))
            }) {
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
