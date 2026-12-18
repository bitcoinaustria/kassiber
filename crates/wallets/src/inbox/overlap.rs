//! Comparison hints for separate validated exports. A timestamp is never an ID.
//! Repeated movements in the same slot require review even when values agree.
use super::super::{csv, dec, integer_or_zero, normalize, string, Decimal};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

#[derive(PartialEq)]
struct Terms {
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
        if a == b {
            self.matches += 1;
            return;
        }
        self.conflicts += 1;
        for (different, reason) in [
            (a.kind != b.kind, "kind"),
            (a.amount != b.amount, "amount"),
            (a.fee != b.fee || a.inclusive != b.inclusive, "fee"),
            (a.currency != b.currency, "currency"),
            (a.value != b.value, "execution_value"),
        ] {
            if different {
                self.reasons.insert(reason);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Index {
    // None marks multiple records from that source. Never greedily pair them.
    slots: BTreeMap<Slot, BTreeMap<usize, Option<Terms>>>,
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
            let fields = record.fields;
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
            let terms = Terms {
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
            self.slots
                .entry(slot)
                .or_default()
                .entry(file)
                .and_modify(|previous| *previous = None)
                .or_insert(Some(terms));
        }
        Some(coverage)
    }

    pub(super) fn annotate(self, files: &mut [Value], complete: bool) -> bool {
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

    // Recommend a starting point only when one file strictly covers every
    // other member of the overlap group. Equal-size exports, partial chains
    // and conflicting terms stay open. Count normalized legs, not CSV lines.
    // This is a preview hint, never permission to discard or merge records.
    fn suggest(&self, pairs: &BTreeMap<(usize, usize), Comparison>, files: &mut [Value]) {
        let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
        let mut ambiguous = BTreeSet::new();
        for (&(a, b), pair) in pairs {
            neighbors.entry(a).or_default().push(b);
            neighbors.entry(b).or_default().push(a);
            if pair.conflicts != 0 {
                ambiguous.extend([a, b]);
            }
        }
        for group in self.slots.values() {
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
            }
        }
    }
}
