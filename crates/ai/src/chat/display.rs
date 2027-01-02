//! Local financial results are separate from assistant text, including on replay.
//! Only the worker can redeem an edit reference, against its original ranking.
use crate::projections::only;
use crate::pyval::{field, int, pop, text};
use kassiber_envelope::{dict, get, s, set, AppError};
use kassiber_pyjson::Value;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

use super::{private, rank};

pub(super) const GUIDE: &str = "\nUse display_locally=true to show figures directly to the user. Request details only for analysis. Never guess or repeat hidden values. Use edit_reference as the transaction for a requested edit. Keep internal references out of prose.";

pub(super) fn offer(definition: &mut Value) {
    let Some(name) = text(field(definition, "name")) else {
        return;
    };
    if !matches!(
        name.as_str(),
        "ui_transactions_list" | "ui_transactions_search" | "ui_transactions_extremes"
    ) {
        return;
    }
    super::parameter(definition, "display_locally", dict([
        ("type",s("boolean")),
        ("description",s("Show exact figures locally for view=summary or extremes. A unique limit=1 extreme can return an edit_reference."))
    ]), &[]);
}

pub(super) fn requested(name: &str, args: &mut Value, minimized: bool) -> Result<bool, AppError> {
    if !matches!(
        name,
        "ui.transactions.list" | "ui.transactions.search" | "ui.transactions.extremes"
    ) {
        return Ok(false);
    }
    let supported = name == "ui.transactions.extremes" || get(args, "view") == Some(&s("summary"));
    if get(args, "display_locally").is_none() {
        return Ok(minimized && supported);
    }
    let view = pop(args, "display_locally");
    match view {
        Value::Bool(false) => Ok(false),
        Value::Bool(true) if supported => Ok(true),
        _ => Err(AppError::new(
            "validation",
            "Use display_locally=true only with extremes or view=summary.",
        )),
    }
}

#[derive(Default)]
pub(super) struct Display {
    results: Vec<Value>,
    edit: Option<(String, Value)>,
    names: RandomState,
    issued: u64,
}

fn sat_text(msat: i64) -> Value {
    let value = i128::from(msat).abs();
    let mut digits = format!("{}.{:03}", value / 1000, value % 1000);
    digits.truncate(digits.trim_end_matches('0').trim_end_matches('.').len());
    s(digits)
}

pub(super) fn ranked_row(row: &Value) -> Value {
    let mut shown = only(
        row,
        &[
            "occurredAt",
            "timeUnknown",
            "asset",
            "principal",
            "direction",
            "account",
        ],
    );
    if get(row, "timeUnknown") == Some(&Value::Bool(true)) {
        pop(&mut shown, "occurredAt");
    }
    if get(row, "asset") == Some(&s("BTC")) {
        if let Some(n) = int(field(row, "principalMsat")) {
            set(&mut shown, "sats", sat_text(n));
        }
    }
    shown
}

impl Display {
    /// Keep a managed report's basename in local history, including when
    /// the provider omits it from the answer. Never save a path or arguments.
    pub(super) fn report(&mut self, result: &Value) {
        let data = field(field(result, "envelope"), "data");
        if get(result, "ok") != Some(&Value::Bool(true))
            || get(data, "saved_locally") != Some(&Value::Bool(true))
        {
            return;
        }
        self.report_link(data);
        if let Some(Value::List(artifacts)) = get(data, "artifacts") {
            for artifact in artifacts {
                self.report_link(artifact);
            }
        }
    }

    pub(super) fn report_link(&mut self, data: &Value) {
        if let Some(name) = text(field(data, "filename")).filter(|n| {
            n.starts_with("kassiber-")
                && n.len() <= 255
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        }) {
            self.results.push(dict([("report_filename", s(name))]));
        }
    }

    pub(super) fn chart(&mut self, chart: Value) {
        self.results.push(dict([("chart", chart)]));
    }

    pub(super) fn computation(&mut self, output: String, wallets: Vec<Value>) {
        self.results.push(dict([
            ("calculation", s(output)),
            ("wallets", Value::List(wallets)),
        ]));
    }
    pub(super) fn attach(&self, provenance: &mut Value) {
        if !self.results.is_empty() {
            set(
                provenance,
                "local_results",
                Value::List(self.results.clone()),
            );
        }
    }

    pub(super) fn resolve(&mut self, state: &Value, args: &mut Value) -> Result<bool, AppError> {
        let Some(token) = text(field(args, "transaction")).filter(|v| v.starts_with("rank-"))
        else {
            return Ok(false);
        };
        let invalid = || {
            AppError::new(
                "rank_required",
                "Use a fresh unique local ranking and its exact unused edit_reference.",
            )
        };
        let (expected, selected) = self.edit.as_ref().ok_or_else(invalid)?;
        if expected != &token || rank::selection(state) != Some(selected) {
            return Err(invalid());
        }
        set(args, "transaction", field(selected, "id").clone());
        self.edit = None;
        Ok(true)
    }

    pub(super) fn output(
        &mut self,
        name: &str,
        args: &Value,
        result: &Value,
        state: &Value,
    ) -> String {
        crate::executor::model_copy(&self.project(name, args, result, state).unwrap_or_else(|| {
            dict([
                ("ok", Value::Bool(false)),
                ("reason", s("local_display_unavailable")),
                (
                    "next_step",
                    s("Check filters and narrow the result. No figures were displayed."),
                ),
            ])
        }))
    }

    fn project(
        &mut self,
        name: &str,
        args: &Value,
        result: &Value,
        state: &Value,
    ) -> Option<Value> {
        if get(result, "ok") != Some(&Value::Bool(true)) || self.results.len() >= 12 {
            return None;
        }
        let mut reply = dict([
            ("ok", Value::Bool(true)),
            ("displayed_locally", Value::Bool(true)),
            ("details_withheld", Value::Bool(true)),
        ]);
        let mut card = only(
            args,
            &[
                "wallet",
                "since",
                "until",
                "asset",
                "direction",
                "kind",
                "flow",
                "query",
                "query_field",
            ],
        );
        if name == "ui.transactions.extremes" {
            let data = get(get(result, "envelope")?, "data")?;
            let mut shown = 0;
            let mut tied = false;
            for side in ["largest", "smallest"] {
                if get(args, "which").is_some_and(|v| v != &s(side) && v != &s("both")) {
                    continue;
                }
                let Some(Value::List(rows)) = get(data, side) else {
                    continue;
                };
                let tie = get(data, &format!("{side}Tied")) == Some(&Value::Bool(true));
                tied |= tie;
                let rows = if tie && rank::side(name, args) == Some(side) {
                    if get(data, "more_tied") == Some(&Value::Bool(true)) {
                        set(&mut card, "more_tied", Value::Bool(true));
                        set(&mut reply, "more_tied", Value::Bool(true));
                    }
                    match get(state, rank::LOCAL_TIES) {
                        Some(Value::List(choices)) => choices.clone(),
                        _ => rows.iter().map(ranked_row).collect(),
                    }
                } else {
                    rows.iter().map(ranked_row).collect()
                };
                shown += rows.len();
                set(&mut card, side, Value::List(rows));
                set(&mut card, &format!("{side}Tied"), Value::Bool(tie));
            }
            if shown > 50 || (get(&card, "largest").is_none() && get(&card, "smallest").is_none()) {
                return None;
            }
            set(&mut reply, "rows_shown", Value::from(shown));
            set(&mut reply, "first_tied", Value::Bool(tied));
            self.edit = None;
            if shown == 1 && !tied && rank::side(name, args).is_some() {
                if let Some(selection) = rank::selection(state).filter(|v| {
                    get(v, "tied") == Some(&Value::Bool(false)) && text(field(v, "id")).is_some()
                }) {
                    self.issued += 1;
                    let token = format!("rank-{:016x}", self.names.hash_one(self.issued));
                    self.edit = Some((token.clone(), selection.clone()));
                    set(&mut reply, "edit_reference", s(token));
                }
            }
        } else {
            let totals = private::totals(name, result)?;
            let Value::List(groups) = get(&totals, "groups")? else {
                return None;
            };
            if groups.len() > 50 {
                return None;
            }
            set(&mut card, "groups", Value::List(groups.clone()));
            set(&mut reply, "total", get(&totals, "total")?.clone());
        }
        if crate::planner::model_json(&card).len() > 16384 {
            self.edit = None;
            return None;
        }
        if !self.results.contains(&card) {
            self.results.push(card);
        }
        Some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_saved_report_basename_enters_local_history() {
        let mut display = Display::default();
        let name = "kassiber-wealth-2026-12-31-minimal-20270102-120000.pdf";
        for (ok, saved, filename) in [
            (false, true, name),
            (true, false, name),
            (true, true, "kassiber-../other.pdf"),
            (true, true, r"kassiber-..\private.pdf"),
            (true, true, name),
        ] {
            let data = dict([
                ("filename", s(filename)),
                ("file", s("/private/path")),
                ("saved_locally", Value::Bool(saved)),
            ]);
            display.report(&dict([
                ("ok", Value::Bool(ok)),
                ("envelope", dict([("data", data)])),
            ]));
        }
        assert_eq!(display.results, vec![dict([("report_filename", s(name))])]);
    }

    #[test]
    fn exact_satoshis_and_unknown_time() {
        for (n, expected) in [
            (0, "0"),
            (1, "0.001"),
            (10, "0.01"),
            (1090, "1.09"),
            (10000, "10"),
        ] {
            assert_eq!(sat_text(n), s(expected));
        }
        let row = ranked_row(&dict([
            ("timeUnknown", Value::Bool(true)),
            ("occurredAt", s("placeholder")),
        ]));
        assert!(get(&row, "occurredAt").is_none());
    }

    #[test]
    fn display_is_not_a_disclosure_or_authority_for_another_turn() {
        let mut args = dict([("view", s("summary"))]);
        assert!(requested("ui.transactions.list", &mut args, true).unwrap());
        assert!(!requested("ui.transactions.list", &mut args, false).unwrap());
        set(&mut args, "display_locally", Value::Bool(true));
        set(&mut args, "view", s("observations"));
        assert!(requested("ui.transactions.list", &mut args, true).is_err());
        let mut display = Display::default();
        let mut args = dict([("transaction", s("rank-1"))]);
        let state = dict([("ranked_observation", dict([("id", s("different"))]))]);
        assert!(display.resolve(&state, &mut args).is_err());
        display.edit = Some(("rank-1".into(), dict([("id", s("original"))])));
        assert!(display.resolve(&state, &mut args).is_err());
    }
}
