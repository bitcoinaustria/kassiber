//! Labels imported with another wallet's BIP329 file, for the addresses and coins this page
//! shows. A label only names a row: it never changes what the row says.
use std::collections::HashMap;

use serde_json::{Value, json};

use super::s;
use crate::app::{App, Reply, Ticket};

pub(crate) const KIND: &str = "ui.wallets.labels";
pub(super) const TAG: &str = "wallets.detail.labels";
/// The daemon's limit for one read.
const REFS: usize = 1000;

#[derive(Default)]
pub(super) struct State {
    known: HashMap<String, String>,
    asked: Vec<(Ticket, Vec<String>)>,
    /// Bumped with every answer, for the lists that build only the rows in view.
    pub(super) revision: u64,
}

impl State {
    pub(super) fn of(&self, reference: &str) -> Option<&str> {
        self.known.get(reference).map(String::as_str)
    }

    /// SYNTHETIC: a label for a scene or test.
    pub(super) fn name(&mut self, reference: &str, label: &str) {
        self.known.insert(reference.to_owned(), label.to_owned());
        self.revision += 1;
    }

    /// A coin's own label, else the one of its address.
    pub(super) fn coin(&self, r: &Value) -> Option<&str> {
        ["outpoint", "address"]
            .iter()
            .find_map(|k| self.of(s(r, k)?))
    }
}

/// Asks for the labels of `rows` by their address and outpoint. The rows never wait for it.
pub(super) fn ask(a: &mut App, rows: &Value) {
    let refs: Vec<String> = rows
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|r| [s(r, "address"), s(r, "outpoint")])
        .flatten()
        .map(str::to_owned)
        .collect();
    for refs in refs.chunks(REFS) {
        let args = json!({"expected_scope": a.expected_scope(), "refs": refs});
        let ticket = a.send_ticket(KIND, args, TAG);
        let asked = &mut a.wallets.detail.labels.asked;
        asked.push((ticket, refs.to_vec()));
    }
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let asked = &a.wallets.detail.labels.asked;
    let Some(i) = asked.iter().position(|(ticket, _)| ticket.answers(a)) else {
        return;
    };
    let labels = &mut a.wallets.detail.labels;
    let (_, refs) = labels.asked.swap_remove(i);
    let Some(rows) = r.data["labels"].as_array().filter(|_| r.error.is_none()) else {
        return;
    };
    // The answer is complete for what was asked: a label that is gone goes.
    for reference in &refs {
        labels.known.remove(reference);
    }
    for row in rows {
        if let (Some(reference), Some(label)) = (s(row, "ref"), s(row, "label")) {
            labels.known.insert(reference.to_owned(), label.to_owned());
        }
    }
    labels.revision += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};

    #[test]
    fn rows_ask_for_their_references_together() {
        let mut a = quiet_app();
        a.sent.clear();
        ask(&mut a, &json!([]));
        assert!(a.sent.is_empty());
        let rows = json!([{"address":"one","outpoint":"aa:0"},{"address":"two","outpoint":""}]);
        ask(&mut a, &rows);
        assert_eq!(a.sent.len(), 1);
        assert_eq!(a.sent[0].1["refs"], json!(["one", "aa:0", "two"]));
        assert!(a.sent[0].1.get("expected_scope").is_some());
    }

    #[test]
    fn an_answer_replaces_the_labels_it_was_asked_for() {
        let mut a = quiet_app();
        // Asks for both addresses and the coin; `left` first opens another wallet.
        let deliver = |a: &mut App, labels: Value, left: bool| {
            let (id, ticket) = inject_ticket(a, KIND, TAG);
            let refs = ["one", "aa:0", "two"].map(str::to_owned).to_vec();
            a.wallets.detail.labels.asked.push((ticket, refs));
            if left {
                super::super::reset_target(a, "other");
            }
            answer(a, &id, KIND, json!({ "labels": labels }));
            a.pump();
        };
        let coin = json!({"address":"one","outpoint":"aa:0"});
        let both = json!([{"ref":"one","label":"Rent"},{"ref":"aa:0","label":"Deposit"}]);
        deliver(&mut a, both, false);
        // The coin's own label wins over its address's.
        assert_eq!(a.wallets.detail.labels.coin(&coin), Some("Deposit"));
        assert_eq!(a.wallets.detail.labels.of("one"), Some("Rent"));
        assert!(a.read(KIND).is_none());
        // A label that is gone goes.
        deliver(&mut a, json!([{"ref":"two","label":"New"}]), false);
        assert_eq!(a.wallets.detail.labels.coin(&coin), None);
        assert_eq!(a.wallets.detail.labels.of("two"), Some("New"));
        // Another wallet keeps none of them and takes no late answer.
        deliver(&mut a, json!([{"ref":"one","label":"Late"}]), true);
        assert_eq!(a.wallets.detail.labels.of("one"), None);
        assert_eq!(a.wallets.detail.labels.of("two"), None);
    }
}
