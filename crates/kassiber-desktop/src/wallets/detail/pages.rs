//! Keep one inventory and transaction page, plus the four latest rows for
//! the overview. Cursors and explicit coin selections survive paging.
use super::{App, Conn, El, Read, Reply, Tab, Tk, coins, count, json, row, t, text, tr, txs, ui};
use crate::{
    app::Ticket,
    ui::button::{Size, Variant, button},
};

#[derive(Default)]
pub(super) struct State {
    inventory: usize,
    cursors: Vec<String>,
    pending: Option<(Ticket, Tab, bool)>,
    failed: Option<Tab>,
}
impl State {
    pub(super) fn without_request(self) -> Self {
        Self {
            pending: None,
            failed: None,
            ..self
        }
    }
}

pub(super) fn use_pages(app: &App, c: &Conn) -> bool {
    super::overview::active(c) || !app.wallets.detail.pages.cursors.is_empty()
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
                if d.pages.cursors.is_empty() {
                    return;
                }
                d.pages.cursors.iter().rev().nth(1)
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
    if r.error.is_some() || d.generation != a.book_generation {
        return;
    }
    match tab {
        Tab::Coins => {
            let Some(inv) = d.utxos.ready() else { return };
            if r.data["wallet"]["id"] != d.wallet
                || r.data["freshness"] != inv["freshness"]
                || r.data["summary"]["count"] != inv["summary"]["count"]
                || r.data["utxos"].as_array().is_none_or(Vec::is_empty)
            {
                d.selected.clear();
                return;
            }
            d.pages.inventory =
                d.pages
                    .inventory
                    .saturating_add_signed(if forward { 1 } else { -1 });
            d.utxo_visible = coins::PAGE;
            d.utxos = Read::Ready(r.data.clone());
        }
        Tab::Transactions => {
            let Some(rows) = r.data["txs"].as_array().filter(|v| !v.is_empty()) else {
                return;
            };
            if forward {
                let Some(cursor) = d.tx_cursor.take() else {
                    return;
                };
                d.pages.cursors.push(cursor);
            } else {
                d.pages.cursors.pop();
            }
            d.tx_cursor = super::next_cursor(r);
            d.tx_visible = txs::PAGE;
            d.txs = Read::Ready(rows.clone());
            d.proofs = Default::default();
        }
        Tab::Overview | Tab::Details | Tab::Addresses => return,
    }
    d.pages.failed = None;
}

pub(super) fn controls(a: &App, tk: &Tk, tab: Tab) -> Option<El> {
    let d = &a.wallets.detail;
    let (prev, next, label) = match tab {
        Tab::Coins => {
            let inv = d.utxos.ready()?;
            let total = inv["summary"]["count"].as_u64()?;
            let limit = inv["summary"]["row_limit"].as_u64()?;
            let start = d.pages.inventory as u64 * limit;
            let end = start + inv["utxos"].as_array()?.len() as u64;
            (
                start > 0,
                end < total,
                tr(
                    "connections:draft.inventoryRange",
                    &[
                        ("start", &count((start + 1) as f64)),
                        ("end", &count(end as f64)),
                        ("total", &count(total as f64)),
                    ],
                ),
            )
        }
        Tab::Transactions => {
            let page = d.pages.cursors.len();
            (
                page > 0,
                d.tx_cursor.is_some(),
                tr(
                    "connections:workspace.transactionPage",
                    &[("page", &count((page + 1) as f64))],
                ),
            )
        }
        Tab::Overview | Tab::Details | Tab::Addresses => return None,
    };
    if !prev && !next {
        return None;
    }
    let mut bar = ui::strip(tk)
        .flex_wrap()
        .child(
            text(if d.pages.failed == Some(tab) {
                t("connections:workspace.pageFailed")
            } else {
                label
            })
            .font(tk.txs(400.))
            .color(tk.muted_fg)
            .wrap()
            .shrink(),
        )
        .child(row().grow(1.));
    for (forward, enabled, key) in [(false, prev, "back"), (true, next, "next")] {
        let enabled = enabled && d.pages.pending.is_none();
        let b = button(
            tk,
            format!("wd-page-{key}"),
            Variant::Outline,
            Size::Xs,
            None,
            &t(&format!("common:actions.{key}")),
            enabled,
        );
        bar = bar.child(if enabled {
            b.on_press(move |a: &mut App| navigate(a, tab, forward))
        } else {
            b
        });
    }
    Some(bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};

    #[test]
    fn many_transaction_pages_keep_only_the_current_rows() {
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
            assert_eq!(d.txs.ready().unwrap().len(), 100);
            assert_eq!(d.txs.ready().unwrap()[0]["id"], 100 * i);
            assert_eq!(d.pages.cursors.len(), i);
            assert_eq!(d.recent[0]["id"], 1);
        }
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
