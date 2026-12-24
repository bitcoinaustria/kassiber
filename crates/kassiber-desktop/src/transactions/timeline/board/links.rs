use super::super::paths::{self, Hint};
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::transactions::timeline) struct Cell {
    pub(super) col: usize,
    pub(super) lane: usize,
}
/// A stretch in an unknown wallet, and where the coins came back if they did.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::transactions::timeline) struct Void {
    pub(super) from: Cell,
    pub(super) to: Option<Cell>,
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
            Hint::Match | Hint::Suggested => Some(t("transactions:timeline.suggested")),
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
        // Where it left, the cell can show another move of the same period.
        let pair = self.shown(link.to).pair.as_ref()?;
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

    /// The arrow of each cell, and the further arrows that leave a cell: to the
    /// other parts of a match, or for more moves out of one wallet and period.
    pub(super) fn links(&self) -> (BTreeMap<Cell, Link>, Vec<Link>) {
        let mut singles = BTreeMap::new();
        let mut links = BTreeMap::new();
        let mut matches = vec![];
        let mut more = vec![];
        let mut arrivals = vec![];
        for (col, column) in self.columns.iter().enumerate() {
            for &lane in column.lanes.keys() {
                let here = Cell { col, lane };
                let r = self.shown(here);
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
                    if a == b {
                        continue;
                    }
                    if a != self.index.wallets[lane] {
                        let source = self.index.wallets.binary_search_by(|s| s.as_str().cmp(a));
                        if let Ok(lane) = source {
                            let from = Cell { col, lane };
                            arrivals.push(Link {
                                from,
                                to: here,
                                hint: None,
                            });
                        }
                        continue;
                    }
                    let Ok(other) = self.index.wallets.binary_search_by(|s| s.as_str().cmp(b))
                    else {
                        continue;
                    };
                    let to = Cell { col, lane: other };
                    if column.lanes.contains_key(&other) && self.shown(to).id == r.id {
                        let link = Link {
                            from: here,
                            to,
                            hint: None,
                        };
                        links.insert(here, link);
                        links.insert(to, link);
                    }
                } else if !self.hide && r.tx_type != "Fee" && !r.wallet.trim().is_empty() {
                    if let Some(m) = r.matched.as_ref().filter(|m| m.sent.id == r.id) {
                        let parts = m.received.iter();
                        matches.extend(parts.map(|p| (r.id.as_str(), p.id.as_str(), Hint::Match)));
                    }
                    singles
                        .entry(r.id.as_str())
                        .and_modify(|v| *v = None)
                        .or_insert(Some((here, r.amount_sat)));
                }
            }
        }
        for link in arrivals {
            let leaves = |l: &Link| l.from == link.from;
            if !links.contains_key(&link.to) && links.get(&link.from).is_some_and(leaves) {
                more.push(link);
                links.insert(link.to, link);
            }
        }
        if !self.hide {
            // A match is the stricter finding, so it replaces a hint for the same payment.
            // A detour that still asks is drawn through the missing wallet instead.
            let detours = paths::detours(self.ui);
            let hints = paths::hints(self.ui)
                .into_iter()
                .filter(|(out, ..)| !detours.iter().any(|d| d.out == *out));
            for (out, input, hint) in hints.chain(matches) {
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
                    let split = links
                        .get(&from)
                        .is_some_and(|l: &Link| l.from == from && l.hint == Some(Hint::Match));
                    if split && hint == Hint::Match {
                        more.push(link);
                    } else {
                        links.insert(from, link);
                    }
                    links.insert(to, link);
                }
            }
        }
        (links, more)
    }

    /// Payments that left for a wallet the book does not seem to have.
    pub(in crate::transactions::timeline) fn find_voids(&self) -> Vec<Void> {
        if self.hide {
            return vec![];
        }
        let detours = paths::detours(self.ui);
        let cells = || {
            self.columns
                .iter()
                .enumerate()
                .flat_map(|(col, column)| column.lanes.keys().map(move |&lane| Cell { col, lane }))
        };
        cells()
            .filter_map(|from| {
                let r = self.shown(from);
                if !r.question || r.matched.is_some() || r.amount_sat >= 0. {
                    return None;
                }
                let detour = detours.iter().find(|d| d.out == r.id);
                if !r.missing && detour.is_none() {
                    return None;
                }
                let to = detour.and_then(|d| cells().find(|&c| self.shown(c).id == d.input));
                Some(Void { from, to })
            })
            .collect()
    }

    /// Wallet and amount at one end. A cell that stands for several moves shows
    /// only one of them, so the amount comes from where this one arrived.
    pub(super) fn leg(&self, link: Link, cell: Cell) -> (String, String) {
        let r = self.shown(if link.hint.is_none() { link.to } else { cell });
        (
            self.wallet(cell.lane),
            amount(r, Some(&self.index.wallets[cell.lane])),
        )
    }
}
