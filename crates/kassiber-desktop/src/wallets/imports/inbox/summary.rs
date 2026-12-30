//! One receipt for every provider and matched table. A stored transaction
//! can still be excluded from balances. Only the core knows what counts.
use super::{Item, Need, State, batch::Status};
use crate::i18n::{t, tc};

impl Item {
    pub(super) fn informational(&self) -> bool {
        self.status == "duplicate" || matches!(self.reason.as_str(), "empty" | "no_movements")
    }

    pub(super) fn blocked(&self, need: Need) -> bool {
        (need == Need::Rows && !self.correctable() && !self.can_skip)
            || (need == Need::Companion && self.format == "bitfinex_csv")
    }
}

#[derive(Default)]
pub(super) struct Summary {
    pub title: String,
    pub detail: String,
    pub questions: usize,
    pub held: usize,
    pub failed: usize,
}

impl State {
    pub(super) fn summary(&self) -> Summary {
        let total = self.total();
        let entries = self.results.values().flatten();
        // A price-only file updates existing transactions. Include these
        // once, and never infer a price count from ordinary updates.
        let prices: usize = entries
            .clone()
            .filter(|e| e.prices())
            .map(|e| e.counts.updated)
            .sum();
        let excluded: usize = entries.clone().map(|e| e.excluded).sum();
        let held = entries.map(|e| e.held).sum::<usize>();
        let mut failed = 0;
        let mut known = total.skipped;
        let questions = self.questions();
        for item in self.preview.iter().flat_map(|p| &p.files) {
            if !item.candidate() {
                failed += usize::from(!item.informational());
                continue;
            }
            match self.status(item) {
                Status::Needs(need, _) if item.blocked(need) => {
                    failed += 1;
                }
                // After a lost reply only report what the new plan can prove.
                Status::Planned(e) if e.idle() => known += e.counts.skipped,
                _ => {}
            }
        }
        let mut parts = Vec::new();
        if total.imported > 0 {
            let key = if held > 0 || excluded > 0 {
                "connections:inbox.saved"
            } else {
                "connections:inbox.importedCount"
            };
            parts.push(tc(key, total.imported, &[]));
        }
        if total.updated > prices {
            parts.push(tc("connections:inbox.updated", total.updated - prices, &[]));
        }
        if prices > 0 {
            parts.push(tc("connections:inbox.pricesAdded", prices, &[]));
        }
        if parts.is_empty() && self.results.values().any(Option::is_none) {
            parts.push(t("connections:inbox.imported"));
        }
        if known > 0 {
            parts.push(tc("connections:inbox.inBook", known, &[]));
        }
        if excluded > 0 {
            parts.push(tc("connections:inbox.excluded", excluded, &[]));
        }
        let left = self.left();
        if left > 0 && self.planning.is_none() {
            let key = if self.all_undone() {
                "connections:inbox.undoneFiles"
            } else {
                "connections:inbox.left"
            };
            parts.push(tc(key, left, &[]));
        }
        let title = if !parts.is_empty() {
            parts.remove(0)
        } else if questions + held > 0 || !self.earlier.is_empty() {
            t("connections:inbox.needInput")
        } else if failed > 0 || self.failed.is_some() {
            t("connections:inbox.stopped")
        } else if self.planning.is_some() {
            t("connections:inbox.busy")
        } else {
            t("connections:inbox.nothing")
        };
        Summary {
            title,
            detail: parts.join(" · "),
            questions,
            held: held + self.earlier.len(),
            failed,
        }
    }
}
