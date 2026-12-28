//! An on-demand page of the local balance walk. The journal decides what
//! counts and which rows need attention, even on a filtered or later page.

use super::{amount, answers, line, str_of};
use crate::app::{App, Privacy, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button},
    ic, table,
};
use crate::wallets::detail::{Read, ui::amber};
use rune::{El, col, row, text};
use serde_json::{Value, json};

const PAGE: usize = 8;
const KIND: &str = "ui.wallets.checkpoints.activity";
const TAG: &str = "wallets.checks.activity";

pub(in crate::wallets) struct Activity {
    offset: usize,
    issues_only: bool,
    ticket: Option<Ticket>,
    read: Read<Value>,
}

pub(super) fn request(app: &mut App, offset: usize, issues_only: bool) {
    let card = &app.wallets.checks.card;
    let args = json!({"wallet": card.wallet, "asset": card.asset, "limit": PAGE,
                      "offset": offset, "issues_only": issues_only});
    let ticket = app.send_ticket(KIND, args, TAG);
    app.wallets.checks.card.activity = Some(Activity {
        offset,
        issues_only,
        ticket: Some(ticket),
        read: Read::Loading,
    });
}

fn toggle(app: &mut App) {
    if app.wallets.checks.card.activity.take().is_none() {
        request(app, 0, false);
    }
}

pub(super) fn receive(app: &mut App, reply: &Reply) {
    let card = &app.wallets.checks.card;
    let Some(page) = &card.activity else { return };
    if card.generation != app.book_generation || !answers(app, page.ticket.as_ref()) {
        return;
    }
    let data = &reply.data;
    let valid = reply.error.is_none()
        && data["wallet_id"] == card.wallet
        && data["asset"] == card.asset
        && data["rows"].is_array();
    if valid && page.offset > 0 && data["rows"].as_array().is_some_and(Vec::is_empty) {
        // The last page may have disappeared after a journal refresh.
        request(app, 0, page.issues_only);
        return;
    }
    if let Some(page) = &mut app.wallets.checks.card.activity {
        page.ticket = None;
        page.read = if valid {
            Read::Ready(data.clone())
        } else {
            Read::Failed(String::new())
        };
    }
}

pub(super) fn view(app: &App, tk: &Tk) -> El {
    let page = app.wallets.checks.card.activity.as_ref();
    let mut body = col()
        .w_full()
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .border_sides([1., 0., 0., 0.], tk.border)
        .border_layout();
    let toggle = button(
        tk,
        "wd-balance-toggle",
        Variant::Ghost,
        Size::Xs,
        Some(if page.is_some() {
            &I::CHEVRON_DOWN
        } else {
            &I::CHEVRON_RIGHT
        }),
        &t("connections:balanceChecks.activity.title"),
        true,
    )
    .expanded(page.is_some())
    .on_press(toggle);
    let mut header = row()
        .w_full()
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(toggle);
    if let Some(page) = page
        && let Some(data) = page.read.ready()
    {
        let n = data["issue_count"].as_u64().unwrap_or_default();
        if n > 0 || page.issues_only {
            let only = page.issues_only;
            let filter = if only {
                t("connections:balanceChecks.activity.all")
            } else {
                tr(
                    "connections:balanceChecks.activity.issues",
                    &[("n", &n.to_string())],
                )
            };
            header = header.child(
                button(
                    tk,
                    "wd-balance-issues",
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::SLIDERS_HORIZONTAL),
                    &filter,
                    true,
                )
                .on_press(move |a: &mut App| request(a, 0, !only)),
            );
        }
    }
    body = body.child(header);
    let Some(page) = page else { return body };
    let data = match &page.read {
        Read::Ready(data) => data,
        Read::Loading => return body.child(line(tk, t("common:state.loading")).role("status")),
        Read::Failed(_) => {
            return body.child(
                row()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(
                        line(tk, t("connections:balanceChecks.activity.failed"))
                            .w(0.)
                            .grow(1.)
                            .role("status"),
                    )
                    .child(
                        button(
                            tk,
                            "wd-balance-retry",
                            Variant::Outline,
                            Size::Xs,
                            None,
                            &t("common:actions.retry"),
                            true,
                        )
                        .on_press(|a: &mut App| request(a, 0, false)),
                    ),
            );
        }
    };
    body = body.key("wd-balance-page").on_mount(|_: &mut App, tx| {
        tx.scroll_into_view_in("app-main", "wd-balance-page");
    });
    if matches!(data["journals"].as_str(), Some("stale" | "not_processed")) {
        body = body.child(line(tk, t("connections:balanceChecks.activity.stale")).role("status"));
    }
    let show = |v: &Value| {
        amount(
            v.as_str(),
            str_of(data, "asset"),
            false,
            app.prefs.hide_sensitive(),
        )
    };
    body = body.child(line(
        tk,
        tr(
            "connections:balanceChecks.activity.closing",
            &[("balance", &show(&data["book_balance_btc"]))],
        ),
    ));
    if let Some(value) = data["postings_without_row_btc"].as_str()
        && value != "0.00000000"
    {
        body = body.child(line(
            tk,
            tr(
                "connections:balanceChecks.activity.other",
                &[("value", &show(&data["postings_without_row_btc"]))],
            ),
        ));
    }
    let rows = data["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if rows.is_empty() {
        return body.child(line(
            tk,
            t(if page.issues_only {
                "connections:balanceChecks.activity.clear"
            } else {
                "connections:balanceChecks.activity.empty"
            }),
        ));
    }
    for (i, tx) in rows.iter().enumerate() {
        body = body.child(entry(app, tk, tx, i, i + 1 == rows.len()));
    }
    let only = page.issues_only;
    let total = data[if only { "issue_count" } else { "row_count" }]
        .as_u64()
        .unwrap_or_default() as usize;
    if total > PAGE {
        let offset = page.offset;
        let nav = |key: &str, label: &str, target: Option<usize>| {
            let b = button(
                tk,
                key,
                Variant::Outline,
                Size::Xs,
                None,
                &t(label),
                target.is_some(),
            );
            if let Some(next) = target {
                b.on_press(move |a: &mut App| request(a, next, only))
            } else {
                b
            }
        };
        body = body.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(nav(
                    "wd-balance-prev",
                    "connections:inbox.previous",
                    offset.checked_sub(PAGE),
                ))
                .child(
                    text(tr(
                        "connections:inbox.page",
                        &[
                            ("page", &(offset / PAGE + 1).to_string()),
                            ("total", &total.div_ceil(PAGE).to_string()),
                        ],
                    ))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
                )
                .child(nav(
                    "wd-balance-next",
                    "common:actions.next",
                    (offset + PAGE < total).then_some(offset + PAGE),
                )),
        );
    }
    body
}

fn entry(app: &App, tk: &Tk, tx: &Value, i: usize, last: bool) -> El {
    let hidden = app.prefs.hide_sensitive();
    let asset = app.wallets.checks.card.asset;
    let date = if app.prefs.privacy == Privacy::HideAll {
        crate::theme::MASK.to_owned()
    } else if let Some(at) = tx["at"].as_str() {
        // The wallet transaction list and the detail panel show UTC minutes.
        crate::format::short_date(Some(at))
    } else {
        t("connections:balanceChecks.activity.undated")
    };
    let status = t(&format!(
        "connections:balanceChecks.activity.{}",
        str_of(tx, "status")
    ));
    let counted = tx["counted_btc"].as_str();
    let change = amount(counted, asset, counted != Some("0.00000000"), hidden);
    let balance = amount(tx["book_balance_btc"].as_str(), asset, false, hidden);
    let mut warnings = Vec::new();
    if str_of(tx, "book_balance_btc").starts_with('-') {
        warnings.push(t("connections:balanceChecks.activity.negative"));
    }
    if let Some(value) = tx["left_out_btc"].as_str() {
        warnings.push(tr(
            "connections:balanceChecks.activity.missing",
            &[("value", &amount(Some(value), asset, true, hidden))],
        ));
    }
    let note = warnings.join(" · ");
    let label = tr(
        "connections:balanceChecks.activity.open",
        &[
            ("date", &date),
            ("status", &status),
            ("change", &change),
            ("balance", &balance),
            ("note", &note),
        ],
    );
    let id = str_of(tx, "transaction_id").to_owned();
    let mut left = col()
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .gap(tk.r(0.125))
        .child(text(date).font(tk.txs(500.)).color(tk.fg).wrap().w_full())
        .child(line(tk, status));
    if !note.is_empty() {
        left = left.child(line(tk, note).color(amber(tk).2));
    }
    let values = col()
        .items_end()
        .gap(tk.r(0.125))
        .child(
            text(balance)
                .font(tk.tsm(500.).features("'tnum' 1"))
                .color(tk.fg),
        )
        .child(
            text(tr(
                "connections:balanceChecks.activity.change",
                &[("value", &change)],
            ))
            .font(tk.txs(400.).features("'tnum' 1"))
            .color(tk.muted_fg),
        );
    table::interactive(table::tr(tk, last), tk, false)
        .key(format!("wd-balance-row-{i}"))
        .role("button")
        .label(label)
        .focusable(true)
        .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"))
        .gap(tk.r(0.5))
        .py(tk.r(0.5))
        .child(left)
        .child(values)
        .child(ic(&I::CHEVRON_RIGHT, tk.r(0.875), tk.muted_fg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers, quiet_app};

    fn book() -> App {
        let mut a = quiet_app();
        a.locked = false;
        a.prefs.lang = crate::i18n::Lang::En;
        let card = &mut a.wallets.checks.card;
        card.wallet = "liquid".into();
        card.asset = "LBTC";
        card.generation = a.book_generation;
        a
    }

    fn result() -> Value {
        json!({"wallet_id":"liquid","asset":"LBTC","journals":"stale","issue_count":1,
        "row_count":26,"book_balance_btc":"7.99000000","rows":[{
            "transaction_id":"tx-private","at":"2026-02-01T10:00:00Z",
            "status":"quarantined","counted_btc":"-0.12340001",
            "book_balance_btc":"-0.12340001","left_out_btc":"0.00000000001"
        }]})
    }

    fn pending(a: &mut App) -> String {
        drop_answers(a);
        a.pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone()
    }

    #[test]
    fn balance_link_reads_the_selected_asset_once() {
        use crate::wallets::{checks, conn};
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.reads.insert(
            "ui.overview.snapshot".into(),
            crate::scene_reply(
                json!({"connections":[
                    {"id":"liquid","kind":"descriptor","chain":"liquid"},
                    {"id":"node","kind":"core-ln"}
                ]}),
                None,
            ),
        );
        for (wallet, asset) in [("liquid", "LBTC"), ("node", "BTC")] {
            a.navigate(&format!("/connections/{wallet}?balance=running"));
            let c = conn::find(&a, wallet).unwrap();
            if !c.is_node() {
                checks::read_card(&mut a, wallet);
            }
            checks::poll(&mut a, &c);
            checks::poll(&mut a, &c);
            assert_eq!(a.sent.last().unwrap().1["asset"], asset);
        }
        assert_eq!(a.sent.iter().filter(|(k, _)| k == KIND).count(), 2);
        assert!(a.sent.iter().all(|(k, _)| !matches!(
            k.as_str(),
            "ui.connections.node.snapshot" | "ui.wallets.sync"
        )));
    }

    #[test]
    fn closing_or_replacing_the_view_discards_the_old_page() {
        let mut a = book();
        toggle(&mut a);
        let id = pending(&mut a);
        toggle(&mut a);
        answer(&mut a, &id, KIND, result());
        a.pump();
        assert!(a.wallets.checks.card.activity.is_none());
        request(&mut a, PAGE, true);
        let id = pending(&mut a);
        let mut other = result();
        other["wallet_id"] = json!("other");
        answer(&mut a, &id, KIND, other);
        a.pump();
        assert!(matches!(
            a.wallets.checks.card.activity.as_ref().unwrap().read,
            Read::Failed(_)
        ));
        a.book_generation += 1;
        super::super::read_card(&mut a, "liquid");
        assert!(a.wallets.checks.card.activity.is_none());
    }

    #[test]
    fn running_balance_is_on_demand_masked_and_opens_the_transaction() {
        assert!(crate::kinds::is_read(KIND));
        let size = (460., 560.);
        let spec = rune::AppSpec::new("activity", size, book, |a, _| {
            crate::i18n::set_lang(a.prefs.lang);
            rune_kit::root(view(a, &a.tk()), vec![])
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.frame(1. / 60.);
        assert!(rt.state.sent.iter().all(|(k, _)| k != KIND));
        rt.click("wd-balance-toggle");
        rt.update(|a, _| {
            assert_eq!(
                a.sent.last(),
                Some(&(
                    KIND.into(),
                    json!({
                        "wallet":"liquid","asset":"LBTC","offset":0,"limit":PAGE,"issues_only":false
                    })
                ))
            );
            let id = pending(a);
            answer(a, &id, KIND, result());
            a.pump();
        });
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(
            tree.contains("Negative balance")
                && tree.contains("2026-02-01 10:00")
                && tree.contains("+0.00000000001 LBTC"),
            "{tree}"
        );
        assert!(rt.find("wd-balance-next").is_some());
        rt.update(|a, _| a.prefs.privacy = Privacy::HideAll);
        rt.frame(1. / 60.);
        let hidden = rt.accessibility_json().to_string();
        for secret in ["tx-private", "12340001", "7.990", "00000000001", "2026"] {
            assert!(!hidden.contains(secret), "{hidden}");
        }
        rt.click("wd-balance-issues");
        rt.update(|a, _| {
            let sent = &a.sent.last().unwrap().1;
            assert_eq!(sent["issues_only"], true);
            assert_eq!(sent["offset"], 0);
            let id = pending(a);
            answer(a, &id, KIND, result());
            a.pump();
        });
        rt.frame(1. / 60.);
        assert!(rt.find("wd-balance-next").is_none());
        rt.click("wd-balance-row-0");
        // The resolver has not yet replied, so the panel has a query but no record.
        assert_eq!(rt.state.detail.open.as_ref().unwrap().query, "tx-private");
        assert!(
            rt.state.sent.iter().any(|(k, args)| {
                k == "ui.transactions.resolve" && args["query"] == "tx-private"
            })
        );
    }
}
