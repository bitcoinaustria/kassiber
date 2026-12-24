//! Virtual transaction rows keep their keys when the oldest/newest chunk
//! scrolls out of the three-chunk window. A page may be shorter than the
//! request limit even when the daemon has another cursor.
use super::{App, Conn, El, Read, Reply, Tab, Tk, json, t, ui};
use crate::{
    app::Ticket,
    ui::button::{Size, Variant, button},
};

#[derive(Default)]
pub(super) struct State {
    inventory: usize,
    // Older daemons silently return the first sample on every request.
    // Keep this separate from transient failures and other tabs' retries.
    missing_coin_page: bool,
    pub(super) recent: Vec<serde_json::Value>,
    // The breakdown still describes the initial sample. Only the table grows.
    pub(super) extra: Vec<serde_json::Value>,
    cursors: Vec<String>,
    sizes: std::collections::VecDeque<usize>,
    skipped: usize,
    transaction_total: Option<u64>,
    retry_forward: bool,
    pending: Option<(Ticket, Tab, bool)>,
    failed: Option<Tab>,
}
impl State {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub(super) fn can_load_coins(&self) -> bool {
        !self.busy() && !self.missing_coin_page && self.failed != Some(Tab::Coins)
    }
    pub(super) fn skipped(&self) -> usize {
        self.skipped
    }
    pub(super) fn transaction_count(&self, c: &Conn, loaded: usize) -> f64 {
        let reached = (self.skipped + loaded) as f64;
        self.transaction_total
            .map(|n| n as f64)
            .or(c.transaction_count)
            .unwrap_or(reached)
            .max(reached)
    }
    pub(super) fn cancel(&mut self) {
        self.pending = None;
        self.failed = None;
    }
    pub(super) fn reset_transactions(&mut self, rows: &[serde_json::Value], total: Option<u64>) {
        self.skipped = 0;
        self.transaction_total = total;
        self.recent = rows.iter().take(super::txs::PREVIEW).cloned().collect();
        self.sizes.clear();
        self.cursors.clear();
        if self.failed == Some(Tab::Transactions) {
            self.failed = None;
        }
    }
    pub(super) fn reset_coins(&mut self) {
        self.extra.clear();
        self.inventory = 0;
        self.missing_coin_page = false;
        if self.failed == Some(Tab::Coins) {
            self.failed = None;
        }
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
    if tab == Tab::Coins && pages.missing_coin_page {
        return Some(
            ui::strip(tk)
                .key("wd-coin-compatibility")
                .child(ui::helper(tk, &t("connections:detail.coinPageUnsupported"))),
        );
    }
    let forward = pages.retry_forward;
    (pages.failed == Some(tab)).then(|| {
        ui::strip(tk)
            .child(ui::helper(tk, &t("connections:detail.pageFailed")))
            .child(
                button(
                    tk,
                    "wd-retry",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.retry"),
                    pages.pending.is_none(),
                )
                .on_press(move |a: &mut App| navigate(a, tab, forward)),
            )
    })
}

fn navigate(a: &mut App, tab: Tab, forward: bool) {
    let d = &a.wallets.detail;
    if a.locked
        || super::switching_book(a)
        || d.tab != tab
        || (tab == Tab::Transactions
            && (d.tx_first.is_some() || d.tx_interrupted || d.tx_fetch.is_some()))
        || (tab == Tab::Coins && (!d.page_reads.is_empty() || d.pages.missing_coin_page))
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
    let active = super::super::route_id(a);
    let d = &mut a.wallets.detail;
    let Some((_, tab, forward)) = d.pages.pending.take() else {
        return;
    };
    d.pages.failed = Some(tab);
    d.pages.retry_forward = forward;
    if r.error.is_some()
        || a.locked
        || active.as_deref() != Some(&d.wallet)
        || d.generation != a.book_generation
    {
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
            if r.kind != "ui.wallets.utxos" || !forward || r.data["wallet"]["id"] != d.wallet {
                return;
            }
            if r.data.get("inventory_page").is_none() && r.data["support"]["supported"] != false {
                d.pages.missing_coin_page = true;
                d.pages.failed = None;
                return;
            }
            let loaded = first.len() + d.pages.extra.len();
            let mut ids = std::collections::HashSet::new();
            if r.data["inventory_page"].as_u64() != Some(d.pages.inventory as u64 + 1)
                || r.data["wallet"] != inv["wallet"]
                || r.data["freshness"] != inv["freshness"]
                || r.data["totals"] != inv["totals"]
                || r.data["summary"]["count"] != inv["summary"]["count"]
                || r.data["summary"]["row_limit"] != inv["summary"]["row_limit"]
                || next.is_empty()
                || inv["summary"]["row_limit"].as_u64().is_none_or(|limit| {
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
                // Coins picked from another inventory must not reach a payment.
                d.selected.clear();
                return;
            }
            d.pages.inventory += 1;
            d.pages.extra.extend_from_slice(next);
            d.utxo_visible += super::coins::PAGE;
        }
        Tab::Transactions => {
            if r.kind != "ui.transactions.list" || r.data["filters"]["wallet"] != d.wallet {
                return;
            }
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
                if next.as_ref() == Some(cursor)
                    || next.as_ref().is_some_and(|s| pages.cursors.contains(s))
                    || (r.data["hasMore"] == true && next.is_none())
                {
                    return;
                }
                pages.cursors.push(cursor.clone());
                d.tx_cursor = next;
                pages.sizes.push_back(chunk.len());
                rows.extend_from_slice(chunk);
                if pages.sizes.len() > 3 {
                    let drop = pages.sizes.pop_front().unwrap();
                    pages.skipped += drop;
                    rows.drain(..drop);
                }
            } else {
                if next.as_ref() != pages.cursors.iter().rev().nth(pages.sizes.len() - 1) {
                    return;
                }
                let Some(skipped) = pages.skipped.checked_sub(chunk.len()) else {
                    return;
                };
                pages.skipped = skipped;
                pages.sizes.push_front(chunk.len());
                rows.splice(0..0, chunk.iter().cloned());
                if pages.sizes.len() > 3 {
                    let drop = pages.sizes.pop_back().unwrap();
                    rows.truncate(rows.len() - drop);
                    d.tx_cursor = pages.cursors.pop();
                }
            }
            if let Some(total) = r.data["total"].as_u64() {
                pages.transaction_total = Some(total);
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

pub(super) fn more_coins(a: &mut App) -> bool {
    let d = &a.wallets.detail;
    if d.tab != Tab::Coins || !d.pages.can_load_coins() {
        return false;
    }
    let Some(inv) = d.utxos.ready() else {
        return false;
    };
    if let (Some(limit), Some(total)) = (
        inv["summary"]["row_limit"].as_u64(),
        inv["summary"]["count"].as_u64(),
    ) && limit > 0
        && (d.pages.inventory as u64 + 1).saturating_mul(limit) < total
    {
        navigate(a, Tab::Coins, true);
        return a.wallets.detail.pages.busy();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Route,
        tests::{answer, answer_error, drop_answers, inject_ticket, quiet_app},
    };

    fn book(tab: Tab) -> App {
        let mut a = quiet_app();
        a.route = Route("/connections/w".into());
        a.locked = false;
        let d = &mut a.wallets.detail;
        d.wallet = "w".into();
        d.generation = a.book_generation;
        d.tab = tab;
        a
    }

    fn chunk(i: usize) -> serde_json::Value {
        let rows = (0..100)
            .map(|j| json!({"id":format!("tx-{}",100*i+j)}))
            .collect::<Vec<_>>();
        json!({"filters":{"wallet":"w"},"txs":rows,"hasMore":true,"nextCursor":format!("c{i}")})
    }

    fn deliver(a: &mut App, forward: bool, data: serde_json::Value) {
        let tab = a.wallets.detail.tab;
        let kind = if tab == Tab::Coins {
            "ui.wallets.utxos"
        } else {
            "ui.transactions.list"
        };
        let (id, ticket) = inject_ticket(a, kind, "wallets.detail.page");
        a.wallets.detail.pages.pending = Some((ticket, tab, forward));
        answer(a, &id, kind, data);
        a.pump();
    }

    #[test]
    fn back_and_forward_keep_three_pages_and_the_overview_keeps_the_latest_four() {
        let mut a = book(Tab::Transactions);
        let (id, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.txs");
        a.wallets.detail.tx_first = Some(ticket);
        answer(&mut a, &id, "ui.transactions.list", chunk(0));
        a.pump();
        for i in 1..=100 {
            deliver(&mut a, true, chunk(i));
            let d = &a.wallets.detail;
            let rows = d.txs.ready().unwrap();
            assert!(rows.len() <= 300);
            assert_eq!(rows[rows.len() - 100]["id"], format!("tx-{}", i * 100));
            assert_eq!(d.pages.skipped() + rows.len(), (i + 1) * 100);
            assert_eq!(d.pages.recent.len(), 4);
            assert_eq!(d.pages.recent[0]["id"], "tx-0");
        }
        let mut wrong = chunk(97);
        wrong["nextCursor"] = json!("c95");
        deliver(&mut a, false, wrong);
        assert!(a.wallets.detail.pages.failed == Some(Tab::Transactions));
        deliver(&mut a, false, chunk(97));
        let d = &a.wallets.detail;
        assert_eq!(d.txs.ready().unwrap()[0]["id"], "tx-9700");
        assert_eq!(d.tx_cursor.as_deref(), Some("c99"));
        deliver(&mut a, true, chunk(100));
        assert_eq!(a.wallets.detail.txs.ready().unwrap()[0]["id"], "tx-9800");
    }

    #[test]
    fn next_page_replaces_the_pending_signature_read_before_a_late_answer() {
        use super::super::{INSPECTION, proofs, roster};
        use crate::app::Privacy;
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
        d.policy = roster::Policy::Ready {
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
            json!({"filters":{"wallet":"w"},"txs":(100..145).map(row).collect::<Vec<_>>(),"hasMore":false}),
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
    fn short_nonterminal_pages_count_only_the_rows_actually_evicted() {
        let mut a = book(Tab::Transactions);
        let c = Conn::parse(&json!({"id":"w","transactionCount":300}));
        let mut first = chunk(0);
        first["txs"].as_array_mut().unwrap().truncate(80);
        first["total"] = json!(490);
        let (id, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.txs");
        a.wallets.detail.tx_first = Some(ticket);
        answer(&mut a, &id, "ui.transactions.list", first.clone());
        a.pump();
        for i in 1..=4 {
            deliver(&mut a, true, chunk(i));
        }
        let pages = &a.wallets.detail.pages;
        assert_eq!(pages.skipped(), 180);
        assert_eq!(pages.transaction_count(&c, 300), 490.);
        deliver(&mut a, false, chunk(1));
        assert_eq!(a.wallets.detail.pages.skipped(), 80);
        deliver(&mut a, false, first);
        assert_eq!(a.wallets.detail.pages.skipped(), 0);
        deliver(&mut a, true, chunk(3));
        assert_eq!(a.wallets.detail.pages.skipped(), 80);
    }

    #[test]
    fn foreign_replayed_or_superseded_pages_never_replace_committed_rows() {
        for case in ["book", "wallet", "cursor", "duplicate", "refresh", "leave"] {
            let mut a = book(Tab::Transactions);
            let d = &mut a.wallets.detail;
            d.txs = Read::Ready(vec![json!({"id":"first"})]);
            d.tx_cursor = Some("c0".into());
            let mut page = chunk(1);
            let (id, ticket) = inject_ticket(&mut a, "ui.transactions.list", "wallets.detail.page");
            a.wallets.detail.pages.pending = Some((ticket, Tab::Transactions, true));
            match case {
                "book" => a.book_generation += 1,
                "wallet" => page["filters"]["wallet"] = json!("x"),
                "cursor" => page["nextCursor"] = json!("c0"),
                "duplicate" => page["txs"][0]["id"] = json!("first"),
                "refresh" => a.wallets.detail.invalidate_page_reads(),
                "leave" => a.wallets.detail.leave(),
                _ => unreachable!(),
            }
            answer(&mut a, &id, "ui.transactions.list", page);
            a.pump();
            assert_eq!(a.wallets.detail.txs.ready().unwrap().len(), 1, "{case}");
            assert_eq!(a.wallets.detail.tx_cursor.as_deref(), Some("c0"));
        }
    }

    #[test]
    fn only_a_missing_coin_page_acknowledgment_replaces_retry_with_upgrade_guidance() {
        let mut a = book(Tab::Coins);
        let first = json!({"wallet":{"id":"w"},"summary":{"count":3,"row_limit":2},
            "utxos":[{"outpoint":"a"},{"outpoint":"b"}],"support":{"supported":true}});
        a.wallets.detail.utxos = Read::Ready(first.clone());
        assert!(more_coins(&mut a));
        let id = a.pending.keys().next().unwrap().clone();
        drop_answers(&mut a);
        answer_error(
            &mut a,
            &id,
            json!({"code":"internal_error","message":"Interrupted"}),
        );
        a.pump();
        assert!(a.wallets.detail.pages.failed == Some(Tab::Coins));
        assert!(!a.wallets.detail.pages.missing_coin_page);
        navigate(&mut a, Tab::Coins, true);
        let id = a.pending.keys().next().unwrap().clone();
        drop_answers(&mut a);
        answer(&mut a, &id, "ui.wallets.utxos", first.clone());
        a.pump();
        assert!(a.wallets.detail.pages.failed.is_none());
        assert!(a.wallets.detail.pages.missing_coin_page);
        assert_eq!(a.wallets.detail.utxos.ready(), Some(&first));
        assert!(a.wallets.detail.pages.extra.is_empty());
        a.sent.clear();
        assert!(!more_coins(&mut a));
        navigate(&mut a, Tab::Coins, true);
        assert!(a.sent.is_empty());
        a.wallets.detail.pages.reset_coins();
        assert!(more_coins(&mut a));
    }

    #[test]
    fn coin_pages_must_continue_the_same_inventory_without_duplicate_outputs() {
        let mut a = book(Tab::Coins);
        let initial = json!({"wallet":{"id":"w"},"freshness":{"last_seen_at":"today"},"summary":{"count":3,"row_limit":2},"totals":[1],"utxos":[{"outpoint":"a"},{"outpoint":"b"}]});
        a.wallets.detail.utxos = Read::Ready(initial.clone());
        let mut next = initial.clone();
        next["utxos"] = json!([{"outpoint":"c"}]);
        // Even a disjoint sample can be page zero after a refresh on a
        // daemon that ignored the requested page.
        deliver(&mut a, true, next.clone());
        assert!(a.wallets.detail.pages.extra.is_empty());
        assert!(a.wallets.detail.pages.missing_coin_page);
        a.wallets.detail.pages.reset_coins();
        for page in [json!(0), json!(2), json!("1")] {
            next["inventory_page"] = page;
            deliver(&mut a, true, next.clone());
            assert!(a.wallets.detail.pages.extra.is_empty());
            assert!(a.wallets.detail.pages.failed == Some(Tab::Coins));
        }
        next["inventory_page"] = json!(1);
        for field in ["freshness", "summary", "wallet", "totals", "utxos"] {
            let mut bad = next.clone();
            bad[field] = json!([{"outpoint":"a"}]);
            deliver(&mut a, true, bad);
            assert!(a.wallets.detail.pages.extra.is_empty(), "{field}");
        }
        deliver(&mut a, true, next);
        assert_eq!(a.wallets.detail.pages.extra[0]["outpoint"], "c");
        assert_eq!(a.wallets.detail.utxos.ready(), Some(&initial));
    }

    #[test]
    fn coin_paging_retains_selection_only_for_the_same_inventory() {
        for changed in [false, true] {
            let mut a = book(Tab::Coins);
            let initial = json!({"wallet":{"id":"w"},"freshness":{"active_count":3},
                "summary":{"count":3,"row_limit":2},"totals":[1],
                "utxos":[{"outpoint":"a:0"},{"outpoint":"b:0"}]});
            a.wallets.detail.utxos = Read::Ready(initial.clone());
            a.wallets.detail.selected.insert("a:0".into(), 123);
            let mut next = initial;
            next["inventory_page"] = json!(1);
            next["utxos"] = json!([{"outpoint":"c:0"}]);
            if changed {
                next["freshness"]["active_count"] = json!(2);
            }
            deliver(&mut a, true, next);
            assert_eq!(a.wallets.detail.selected.is_empty(), changed);
            assert_eq!(a.wallets.detail.pages.extra.is_empty(), changed);
        }
    }
}
