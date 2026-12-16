//! Virtual transaction rows keep their keys when the oldest/newest chunk
//! scrolls out of the three-chunk window. Only cursor strings survive eviction.
use super::{App, Conn, El, Read, Reply, Tab, Tk, json, t, ui};
use crate::{
    app::Ticket,
    ui::button::{Size, Variant, button},
};

#[derive(Default)]
pub(super) struct State {
    inventory: usize,
    // These are display rows only. Keep the payment inventory unchanged.
    pub(super) extra: Vec<serde_json::Value>,
    cursors: Vec<String>,
    sizes: std::collections::VecDeque<usize>,
    retry_forward: bool,
    pending: Option<(Ticket, Tab, bool)>,
    failed: Option<Tab>,
}
impl State {
    pub(super) fn skipped(&self) -> usize {
        (self.cursors.len() + 1).saturating_sub(self.sizes.len().max(1)) * super::RECENT_LIMIT
    }
    pub(super) fn without_request(self) -> Self {
        Self {
            pending: None,
            failed: None,
            ..self
        }
    }
}

/// A horizontal-only scroll would report the entire table as visible to
/// Rune. Keep the outer viewport for wide windows and bound both axes when
/// the table needs its own horizontal scrollbar.
pub(super) fn viewport(a: &App, tk: &Tk, key: &str, label: String, overflow: bool, grid: El) -> El {
    if !overflow {
        return grid;
    }
    crate::ui::table::region(
        rune::col()
            .w_full()
            .min_w(0.)
            .max_h((a.shell.window_h - tk.r(17.)).max(tk.r(18.)))
            .scroll_xy()
            .child(grid),
        key,
        label,
        true,
        true,
    )
}

pub(super) fn windowed(app: &App, c: &Conn) -> bool {
    super::overview::active(c) || !app.wallets.detail.pages.cursors.is_empty()
}

pub(super) fn visible(a: &mut App, range: std::ops::Range<usize>) -> bool {
    let d = &a.wallets.detail;
    if d.tab != Tab::Transactions
        || d.pages.pending.is_some()
        || d.pages.failed == Some(Tab::Transactions)
        || range.is_empty()
    {
        return false;
    }
    let n = d.txs.ready().map_or(0, Vec::len);
    if range.end + 8 >= n && d.tx_cursor.is_some() {
        navigate(a, Tab::Transactions, true);
    } else if range.start <= 8 && d.pages.cursors.len() >= d.pages.sizes.len().max(1) {
        navigate(a, Tab::Transactions, false);
    }
    a.wallets.detail.pages.pending.is_some()
}

pub(super) fn retry(a: &App, tk: &Tk, tab: Tab) -> Option<El> {
    let pages = &a.wallets.detail.pages;
    let forward = pages.retry_forward;
    (pages.failed == Some(tab)).then(|| {
        ui::strip(tk)
            .child(ui::helper(tk, &t("connections:workspace.pageFailed")))
            .child(
                button(
                    tk,
                    "wd-retry",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:accounts.reload"),
                    pages.pending.is_none(),
                )
                .on_press(move |a: &mut App| navigate(a, tab, forward)),
            )
    })
}

fn navigate(a: &mut App, tab: Tab, forward: bool) {
    let d = &a.wallets.detail;
    if a.locked
        || d.pages.pending.is_some()
        || d.generation != a.book_generation
        || super::super::route_id(a).as_deref() != Some(&d.wallet)
    {
        return;
    }
    let (kind, args) = match tab {
        Tab::Coins => {
            let Some(page) = d
                .pages
                .inventory
                .checked_add_signed(if forward { 1 } else { -1 })
            else {
                return;
            };
            (
                "ui.wallets.utxos",
                json!({"wallet":d.wallet,"inventory_page":page}),
            )
        }
        Tab::Transactions => {
            let mut args = json!({"wallet":d.wallet,"limit":super::RECENT_LIMIT});
            let cursor = if forward {
                let Some(cursor) = &d.tx_cursor else { return };
                Some(cursor)
            } else {
                if d.pages.cursors.len() < d.pages.sizes.len().max(1) {
                    return;
                }
                d.pages.cursors.iter().rev().nth(d.pages.sizes.len())
            };
            if let Some(cursor) = cursor {
                args["cursor"] = json!(cursor)
            }
            ("ui.transactions.list", args)
        }
        Tab::Overview | Tab::Details | Tab::Addresses => return,
    };
    let ticket = a.send_ticket(kind, args, "wallets.detail.page");
    a.wallets.detail.pages.pending = Some((ticket, tab, forward));
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    if !a
        .wallets
        .detail
        .pages
        .pending
        .as_ref()
        .is_some_and(|(ticket, _, _)| ticket.answers(a))
    {
        return;
    }
    let d = &mut a.wallets.detail;
    let Some((_, tab, forward)) = d.pages.pending.take() else {
        return;
    };
    d.pages.failed = Some(tab);
    d.pages.retry_forward = forward;
    if r.error.is_some() || d.generation != a.book_generation {
        return;
    }
    match tab {
        Tab::Coins => {
            let Some(inv) = d.utxos.ready() else { return };
            let Some(first) = inv["utxos"].as_array() else {
                return;
            };
            let Some(next) = r.data["utxos"].as_array() else {
                return;
            };
            let loaded = first.len() + d.pages.extra.len();
            let mut ids = std::collections::HashSet::new();
            if !forward
                || r.data["wallet"]["id"] != d.wallet
                || r.data["wallet"] != inv["wallet"]
                || r.data["freshness"] != inv["freshness"]
                || r.data["totals"] != inv["totals"]
                || r.data["summary"]["count"] != inv["summary"]["count"]
                || r.data["summary"]["row_limit"] != inv["summary"]["row_limit"]
                || next.is_empty()
                || inv["summary"]["row_limit"].as_u64().is_some_and(|limit| {
                    let remaining = inv["summary"]["count"]
                        .as_u64()
                        .unwrap_or_default()
                        .saturating_sub(loaded as u64);
                    loaded as u64 != (d.pages.inventory as u64 + 1).saturating_mul(limit)
                        || next.len() as u64 != limit.min(remaining)
                })
                || !first.iter().chain(&d.pages.extra).chain(next).all(|r| {
                    r["outpoint"]
                        .as_str()
                        .is_some_and(|v| !v.is_empty() && ids.insert(v))
                })
            {
                d.selected.clear();
                return;
            }
            d.pages.inventory += 1;
            d.pages.extra.extend_from_slice(next);
            d.utxo_visible += super::coins::PAGE;
        }
        Tab::Transactions => {
            let Some(chunk) = r.data["txs"]
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= super::RECENT_LIMIT)
            else {
                return;
            };
            let Read::Ready(rows) = &mut d.txs else {
                return;
            };
            let mut ids = std::collections::HashSet::new();
            if rows
                .iter()
                .chain(chunk)
                .any(|r| r["id"].is_null() || !ids.insert(&r["id"]))
            {
                return;
            }
            let pages = &mut d.pages;
            if pages.sizes.is_empty() {
                pages.sizes.push_back(rows.len());
            }
            let next = super::next_cursor(r);
            if forward {
                let Some(cursor) = &d.tx_cursor else {
                    return;
                };
                if next.as_ref() == Some(cursor) {
                    return;
                }
                pages.cursors.push(cursor.clone());
                d.tx_cursor = next;
                pages.sizes.push_back(chunk.len());
                rows.extend_from_slice(chunk);
                if pages.sizes.len() > 3 {
                    let drop = pages.sizes.pop_front().unwrap();
                    rows.drain(..drop);
                }
            } else {
                if next.as_ref() != pages.cursors.iter().rev().nth(pages.sizes.len() - 1) {
                    return;
                }
                pages.sizes.push_front(chunk.len());
                rows.splice(0..0, chunk.iter().cloned());
                if pages.sizes.len() > 3 {
                    let drop = pages.sizes.pop_back().unwrap();
                    rows.truncate(rows.len() - drop);
                    d.tx_cursor = pages.cursors.pop();
                }
            }
            d.proofs
                .shift(rows, if forward { rows.len() - chunk.len() } else { 0 });
        }
        Tab::Overview | Tab::Details | Tab::Addresses => return,
    }
    d.pages.failed = None;
}

/// Only after a palette jump, continue through the local inventory until
/// the matching display row is loaded. Never add anything to coin selection.
pub(super) fn seek_coin(a: &mut App) {
    let d = &a.wallets.detail;
    if d.tab != Tab::Coins || a.locked || a.prefs.hide_sensitive() {
        return;
    }
    let Some(point) = &d.focused_coin else { return };
    let Some(inv) = d.utxos.ready() else { return };
    if !inv["utxos"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(&d.pages.extra)
        .any(|row| row["outpoint"] == *point)
    {
        more_coins(a);
    }
}

pub(super) fn more_coins(a: &mut App) {
    let d = &a.wallets.detail;
    if d.tab != Tab::Coins || d.pages.failed == Some(Tab::Coins) || d.pages.pending.is_some() {
        return;
    }
    let Some(inv) = d.utxos.ready() else {
        return;
    };
    if let (Some(limit), Some(total)) = (
        inv["summary"]["row_limit"].as_u64(),
        inv["summary"]["count"].as_u64(),
    ) && limit > 0
        && (d.pages.inventory as u64 + 1).saturating_mul(limit) < total
    {
        navigate(a, Tab::Coins, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};

    #[test]
    fn many_transaction_pages_keep_a_bounded_window() {
        let mut a = quiet_app();
        a.wallets.detail.generation = a.book_generation;
        let (initial, _ticket) =
            inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.txs");
        answer(
            &mut a,
            &initial,
            "ui.transactions.list",
            json!({"txs":[{"id":1},{"id":2},{"id":3},{"id":4},{"id":5}],"hasMore":true,"nextCursor":"c0"}),
        );
        a.pump();
        assert_eq!(a.wallets.detail.recent.len(), 4);
        for i in 1..=100 {
            let (id, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.page");
            a.wallets.detail.pages.pending = Some((ticket, Tab::Transactions, true));
            let rows = (0..100).map(|j| json!({"id":100*i+j})).collect::<Vec<_>>();
            answer(
                &mut a,
                &id,
                "ui.transactions.list",
                json!({"txs":rows,"hasMore":true,"nextCursor":format!("c{i}")}),
            );
            a.pump();
            let d = &a.wallets.detail;
            let rows = d.txs.ready().unwrap();
            assert!(rows.len() <= 300);
            assert_eq!(rows[rows.len() - 100]["id"], 100 * i);
            assert_eq!(d.pages.cursors.len(), i);
            assert_eq!(d.recent[0]["id"], 1);
        }
        let (id, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.page");
        a.wallets.detail.pages.pending = Some((ticket, Tab::Transactions, false));
        let rows = (9700..9800).map(|id| json!({"id":id})).collect::<Vec<_>>();
        answer(
            &mut a,
            &id,
            "ui.transactions.list",
            json!({"txs":rows,"hasMore":true,"nextCursor":"c97"}),
        );
        a.pump();
        let d = &a.wallets.detail;
        assert_eq!(d.txs.ready().unwrap()[0]["id"], 9700);
        assert_eq!(d.tx_cursor.as_deref(), Some("c99"));
    }

    #[test]
    fn next_page_replaces_the_pending_signature_read_before_a_late_answer() {
        use super::super::{INSPECTION, proofs, signers};
        use crate::app::{Privacy, Route, tests::drop_answers};
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.prefs.privacy = Privacy::Normal;
        let c = Conn {
            kind: "descriptor".into(),
            id: "w".into(),
            chain: Some("bitcoin".into()),
            ..Default::default()
        };
        let row = |i: usize| json!({"id":i.to_string(),"chain":"bitcoin","asset":"BTC","amountSat":-199,"externalId":format!("{i:064x}")});
        let d = &mut a.wallets.detail;
        d.wallet = "w".into();
        d.tab = Tab::Transactions;
        d.generation = a.book_generation;
        d.policy = signers::Policy::Ready {
            required: 2,
            total: 3,
        };
        d.txs = Read::Ready((0..100).map(row).collect());
        d.tx_cursor = Some("p1".into());
        assert!(proofs::poll(&mut a, &c));
        let old = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == proofs::TAG)
            .unwrap()
            .0
            .clone();
        drop_answers(&mut a);
        let (page, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.page");
        a.wallets.detail.pages.pending = Some((ticket, Tab::Transactions, true));
        answer(
            &mut a,
            &page,
            "ui.transactions.list",
            json!({"txs":(100..145).map(row).collect::<Vec<_>>(),"hasMore":false}),
        );
        a.pump();
        assert!(proofs::poll(&mut a, &c));
        assert!(!proofs::poll(&mut a, &c));
        let current = a
            .pending
            .iter()
            .find(|(id, (tag, _, _))| *tag == proofs::TAG && **id != old)
            .unwrap()
            .0
            .clone();
        drop_answers(&mut a);
        let status = |i: usize| json!({"txid":format!("{i:064x}"),"source":"witness","verified":2,"required":2});
        answer(
            &mut a,
            &old,
            INSPECTION,
            json!({"wallet":"w","rows":{"0":status(0)}}),
        );
        a.pump();
        assert!(proofs::marker(&a, &a.tk(), &row(0)).is_none());
        answer(
            &mut a,
            &current,
            INSPECTION,
            json!({"wallet":"w","rows":{"0":status(0),"144":status(144)}}),
        );
        a.pump();
        assert!(proofs::marker(&a, &a.tk(), &row(0)).is_none());
        assert!(proofs::marker(&a, &a.tk(), &row(144)).is_some());
        // The surviving rows whose earlier request was cancelled are retried.
        assert!(proofs::poll(&mut a, &c));
        assert!(!proofs::poll(&mut a, &c));
    }

    #[test]
    fn coin_paging_retains_selection_only_for_the_same_inventory() {
        let mut a = quiet_app();
        let d = &mut a.wallets.detail;
        d.generation = a.book_generation;
        d.wallet = "w".into();
        d.selected.insert("a:0".into(), 123);
        d.utxos = Read::Ready(
            json!({"wallet":{"id":"w"},"summary":{"count":1200},"freshness":{"active_count":1200},"utxos":[{"outpoint":"a:0"}]}),
        );
        for count in [1200, 1199] {
            let (id, ticket) = inject_ticket(&mut a, "ui.wallets.utxos", "wallets.detail.page");
            a.wallets.detail.pages.pending = Some((ticket, Tab::Coins, true));
            answer(
                &mut a,
                &id,
                "ui.wallets.utxos",
                json!({"wallet":{"id":"w"},"summary":{"count":count},"freshness":{"active_count":count},"utxos":[{"outpoint":"b:0"}]}),
            );
            a.pump();
            assert_eq!(a.wallets.detail.pages.inventory, 1);
            assert_eq!(a.wallets.detail.selected.is_empty(), count != 1200);
            assert_eq!(
                a.wallets.detail.pages.failed,
                (count != 1200).then_some(Tab::Coins)
            );
        }
    }
}
