//! Optional, read-only hints. Only transaction IDs can associate observations.
//! A graph path does not turn two separate transactions into a reviewed pair.
use super::{ListState, TxUi};
use crate::app::{App, Reply, Ticket};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Paths {
    scope: Value,
    book: u64,
    list: u64,
    ticket: Option<Ticket>,
    rows: Vec<Value>,
    /// The payments of the detours that no other rule counts as a gap.
    pub(super) open: Vec<String>,
}

pub(super) fn eligible(a: &App) -> bool {
    a.route.path() == "/transactions"
        && a.txs.timeline.open
        && !a.txs.expanded
        && !a.locked
        && !a.switching()
        && !a.busy.syncing
        && !a.prefs.hide_sensitive()
        && !a.txs.refreshing
        && a.txs.list == ListState::Ready
        && !a.txs.list_key.is_empty()
        && !a.txs.rows.is_empty()
}

impl Paths {
    fn current(&self, a: &App) -> bool {
        self.book == a.book_generation
            && self.list == a.txs.generation
            && self.scope == a.expected_scope()
    }
}

pub(in crate::transactions) fn poll(a: &mut App) -> bool {
    if !eligible(a) {
        return a.txs.timeline.paths.take().is_some();
    }
    if a.txs.timeline.paths.as_ref().is_some_and(|p| p.current(a)) {
        return false;
    }
    let scope = a.expected_scope();
    if !["workspace_id", "profile_id"]
        .iter()
        .all(|k| scope[k].as_str().is_some_and(|id| !id.is_empty()))
    {
        return a.txs.timeline.paths.take().is_some();
    }
    let ticket = a.send_ticket(
        "ui.transfers.list",
        json!({
            "economics":true, "timeline_paths":true, "expected_scope":scope
        }),
        "txs.timeline.paths",
    );
    // Keep what is drawn until the new answer, unless another book opened.
    let (rows, open) = a
        .txs
        .timeline
        .paths
        .take()
        .filter(|p| p.scope == scope)
        .map(|p| (p.rows, p.open))
        .unwrap_or_default();
    a.txs.timeline.paths = Some(Paths {
        scope,
        book: a.book_generation,
        list: a.txs.generation,
        ticket: Some(ticket),
        rows,
        open,
    });
    true
}

pub(in crate::transactions) fn reply(a: &mut App, r: &Reply) {
    if !eligible(a)
        || !a
            .txs
            .timeline
            .paths
            .as_ref()
            .is_some_and(|p| p.current(a) && p.ticket.as_ref().is_some_and(|t| t.answers(a)))
    {
        return;
    }
    let p = a.txs.timeline.paths.as_mut().unwrap();
    p.ticket = None;
    p.rows.clear();
    // Keep an empty result on errors, older daemons and incomplete searches.
    if r.error.is_none()
        && r.data["limited"] == false
        && let Some(rows) = r.data["paths"].as_array()
    {
        p.rows.clone_from(rows);
    }
    let open = detours(&a.txs).into_iter().filter(|d| !d.counted);
    let open = open.map(|d| d.out).take(500).collect();
    a.txs.timeline.paths.as_mut().unwrap().open = open;
}

/// Coins that left for an unknown script and came back over observed spends.
/// The way itself is proven. Whose wallet held them in between is not.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Detour {
    pub out: String,
    pub input: String,
    pub hops: usize,
    pub gap: String,
    pub left: String,
    pub back: String,
    /// Lost on the way, in sats.
    pub cost: f64,
    /// Whether the exchange rule already counts the payment.
    pub counted: bool,
}

/// The detours that still need an explanation. Two ways sharing an end would
/// need a decision between them, so neither is offered.
pub(super) fn detours(ui: &TxUi) -> Vec<Detour> {
    let Some(paths) = ui.timeline.paths.as_ref() else {
        return vec![];
    };
    let used = |key: &str, id: &str| {
        paths
            .rows
            .iter()
            .filter(|p| p[key].as_str() == Some(id))
            .count()
    };
    paths
        .rows
        .iter()
        .filter_map(|p| {
            let (out, input) = (p["out_id"].as_str()?, p["in_id"].as_str()?);
            let asks = p["asks"].as_str()?;
            if used("out_id", out) != 1 || used("in_id", input) != 1 {
                return None;
            }
            Some(Detour {
                out: out.into(),
                input: input.into(),
                hops: p["hops"].as_u64()? as usize,
                gap: p["gap_id"].as_str()?.into(),
                left: p["out_at"].as_str()?.into(),
                back: p["in_at"].as_str()?.into(),
                cost: p["difference_msat"].as_str()?.parse::<f64>().ok()? / 1000.,
                counted: asks == "missing",
            })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hint {
    /// Two unexplained payments that fit only each other.
    Match,
    Suggested,
    Possible(usize),
}

// Check competition before filtering by viewport. An alternative outside the
// current window must still suppress an ambiguous arrow inside it.
pub(super) fn hints(ui: &TxUi) -> Vec<(&str, &str, Hint)> {
    if ui.dash_failed || !ui.dash_queue.is_empty() || ui.refreshing {
        return vec![];
    }
    let mut proposals = HashMap::new();
    let mut blocked = HashSet::new();
    for (out, input) in ui.candidates.proposals() {
        proposals.insert((out, input), Hint::Suggested);
    }
    if let Some(paths) = &ui.timeline.paths
        && paths.list == ui.generation
        && paths.ticket.is_none()
    {
        for p in &paths.rows {
            let (Some(out), Some(input)) = (p["out_id"].as_str(), p["in_id"].as_str()) else {
                continue;
            };
            if p["competing"] != false {
                blocked.extend([out, input]);
            } else if let Some(hops @ 1..=3) = p["hops"].as_u64() {
                proposals.insert((out, input), Hint::Possible(hops as usize));
            }
        }
    }
    let mut seen = HashSet::new();
    for &(out, input) in proposals.keys() {
        for id in [out, input] {
            if !seen.insert(id) {
                blocked.insert(id);
            }
        }
    }
    proposals
        .into_iter()
        .filter_map(|((out, input), kind)| {
            (!out.is_empty()
                && !input.is_empty()
                && !blocked.contains(out)
                && !blocked.contains(input))
            .then_some((out, input, kind))
        })
        .collect()
}

pub(in crate::transactions) fn scene(a: &mut App) {
    super::scene(a, false);
    let book = a.book_generation;
    let scope = a.expected_scope();
    let fiat = super::super::fiat_mode(a);
    let ui = &mut a.txs;
    for row in [
        json!({"id":"proposed-send","account":"Kraken","amountSat":-975000,"asset":"BTC","date":"2025-03-08 12:45","conf":1}),
        json!({"id":"proposed-recv","account":"Vault","amountSat":974000,"asset":"BTC","date":"2025-03-08 13:15","conf":1}),
        json!({"id":"trace-send","account":"Bitstamp","amountSat":-2500000,"asset":"BTC","date":"2025-04-04 01:45","conf":1}),
        json!({"id":"trace-recv","account":"Sparrow","amountSat":2497000,"asset":"BTC","date":"2025-06-02 14:31","conf":1}),
    ] {
        let row = super::Row::parse(&row);
        ui.row_ids.insert(row.id.clone());
        ui.rows.push(row);
    }
    ui.total = ui.rows.len();
    ui.candidates = super::super::model::Candidates::from_dashboard(&[
        json!({"out_id":"proposed-send","in_id":"proposed-recv","candidate_type":"transfer"}),
    ]);
    ui.timeline.paths = Some(Paths {
        scope,
        book,
        list: ui.generation,
        ticket: None,
        open: vec![],
        rows: vec![json!({"out_id":"trace-send","in_id":"trace-recv","competing":false,"hops":2})],
    });
    ui.invalidate_wallet_labels();
    ui.refilter(fiat);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{
            Privacy, Route,
            tests::{answer, drop_answers, quiet_app},
        },
        transactions::model::{Candidates, Row},
    };

    #[test]
    fn paths_are_ticketed_once_per_book_and_list_and_never_resolve_competing_evidence() {
        let mut a = quiet_app();
        a.route = Route("/transactions".into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        a.txs.timeline.open = true;
        a.txs.rows.push(Row::parse(&json!({"id":"send"})));
        a.txs.list = ListState::Ready;
        a.txs.list_key = "{}".into();
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(!poll(&mut a));
        a.prefs.privacy = Privacy::Normal;
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
        let id = |a: &App| {
            a.pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "txs.timeline.paths")
                .unwrap()
                .0
                .clone()
        };
        let data = json!({"input_version":10,"limited":false,"paths":[
            {"out_id":"send","in_id":"recv","competing":false,"hops":2},
            {"out_id":"other","in_id":"alt","competing":true,"hops":1}
        ]});
        let first = id(&a);
        a.book_generation += 1;
        drop_answers(&mut a);
        answer(&mut a, &first, "ui.transfers.list", data.clone());
        a.pump();
        assert!(hints(&a.txs).is_empty());
        assert!(poll(&mut a));
        let next = id(&a);
        drop_answers(&mut a);
        answer(&mut a, &next, "ui.transfers.list", data);
        a.pump();
        assert!(a.read("ui.transfers.list").is_none());
        assert!(!poll(&mut a));
        assert_eq!(hints(&a.txs), vec![("send", "recv", Hint::Possible(2))]);
        a.txs.candidates =
            Candidates::from_dashboard(&[json!({"out_id":"send","in_id":"another"})]);
        assert!(hints(&a.txs).is_empty());
        a.txs.candidates = Candidates::default();
        a.txs.generation += 1;
        assert!(hints(&a.txs).is_empty());
        assert!(poll(&mut a));
        let last = id(&a);
        drop_answers(&mut a);
        answer(
            &mut a,
            &last,
            "ui.transfers.list",
            json!({"limited":true,"paths":[{"out_id":"send","in_id":"recv","competing":false,"hops":1}]}),
        );
        a.pump();
        assert!(hints(&a.txs).is_empty());
        assert!(!poll(&mut a));
    }
}
