use super::super::paths::{self, Hint};
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Cell {
    pub(super) col: usize,
    pub(super) lane: usize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) from: Cell,
    pub(super) to: Cell,
    pub(super) hint: Option<Hint>,
}
impl Link {
    pub(super) fn other(self, here: Cell) -> Cell {
        if here == self.from {
            self.to
        } else {
            self.from
        }
    }
    pub(super) fn label(self) -> Option<String> {
        match self.hint? {
            Hint::Suggested => Some(t("transactions:timeline.suggested")),
            Hint::Possible(n) => Some(tc("transactions:timeline.possible", n, &[])),
        }
    }
}

impl Board<'_> {
    // Only the recorded fee of a BTC transfer is in sats here. A spread
    // between legs or a suggested route is not evidence of a fee.
    pub(super) fn annotation(&self, link: Link) -> Option<String> {
        if self.hide {
            return None;
        }
        if link.hint.is_some() {
            return link.label();
        }
        let id = self.preview(&self.columns[link.from.col].lanes[&link.from.lane]);
        let pair = self.ui.timeline.rows(self.ui)[id].pair.as_ref()?;
        if pair["type"] != "transfer" || pair["outAsset"] != "BTC" || pair["inAsset"] != "BTC" {
            return None;
        }
        let fee = pair["feeSat"].as_number()?;
        (fee.as_f64()? > 0.).then(|| {
            let raw = fee.to_string();
            let sats = crate::format::decimal_input(raw.strip_suffix(".0").unwrap_or(&raw));
            tr(
                "transactions:table.pairedTransfer.fee",
                &[("amount", &format!("{sats} sats"))],
            )
        })
    }

    pub(super) fn links(&self) -> BTreeMap<Cell, Link> {
        let rows = self.ui.timeline.rows(self.ui);
        let mut singles = BTreeMap::new();
        let mut links = BTreeMap::new();
        for (col, column) in self.columns.iter().enumerate() {
            for (&lane, activity) in &column.lanes {
                let id = self.preview(activity);
                let r = &rows[id];
                let here = Cell { col, lane };
                if r.excluded {
                    continue;
                }
                if let Some(pair) = &r.pair {
                    if !matches!(pair["type"].as_str(), Some("transfer" | "swap")) {
                        continue;
                    }
                    let [Some(a), Some(b)] = r.wallet_legs() else {
                        continue;
                    };
                    if a == b || a != self.index.wallets[lane] {
                        continue;
                    }
                    let Ok(other) = self.index.wallets.binary_search_by(|s| s.as_str().cmp(b))
                    else {
                        continue;
                    };
                    if column
                        .lanes
                        .get(&other)
                        .is_some_and(|cell| self.preview(cell) == id)
                    {
                        let to = Cell { col, lane: other };
                        let link = Link {
                            from: here,
                            to,
                            hint: None,
                        };
                        links.insert(here, link);
                        links.insert(to, link);
                    }
                } else if !self.hide && r.tx_type != "Fee" && !r.wallet.trim().is_empty() {
                    singles
                        .entry(r.id.as_str())
                        .and_modify(|v| *v = None)
                        .or_insert(Some((here, r.amount_sat)));
                }
            }
        }
        if !self.hide {
            for (out, input, hint) in paths::hints(self.ui) {
                let (Some(&Some((from, a))), Some(&Some((to, b)))) =
                    (singles.get(out), singles.get(input))
                else {
                    continue;
                };
                if from.lane != to.lane && a < 0. && b > 0. {
                    let link = Link {
                        from,
                        to,
                        hint: Some(hint),
                    };
                    links.insert(from, link);
                    links.insert(to, link);
                }
            }
        }
        links
    }

    pub(super) fn leg(&self, cell: Cell) -> (String, String) {
        let id = self.preview(&self.columns[cell.col].lanes[&cell.lane]);
        let r = &self.ui.timeline.rows(self.ui)[id];
        (
            self.wallet(cell.lane),
            amount(r, Some(&self.index.wallets[cell.lane])),
        )
    }
}
