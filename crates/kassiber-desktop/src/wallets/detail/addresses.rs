//! Private, bounded BDK address pages. The save picker is bound to the exact
//! page that opened it. An address page is never a payment authorization.
use super::{
    App, El, I, INSPECTION, Reply, Tab, TextEdit, Tk, Tx, Value, col, json, row, signers, t, text,
    tr, ui,
};
use crate::{
    app::{Ticket, ToastTone},
    ui::button::{Size, Variant, button},
};
use std::fmt::Write as _;

pub(super) const TAG: &str = "wallets.detail.addresses";
const SIZE: u32 = 50;
const LIMIT: u32 = 1 << 31;

#[derive(Default)]
pub(super) struct State {
    branch: u32,
    start: u32,
    input: TextEdit,
    page: Option<Value>,
    pending: Option<Ticket>,
    error: Option<String>,
    serial: u64,
}

pub(super) fn clear(a: &mut App) {
    let d = &mut a.wallets.detail;
    d.addresses = State::default();
    if d.tab == Tab::Addresses {
        d.tab = Tab::Transactions;
    }
}

fn active(a: &App) -> bool {
    signers::visible(a) && a.wallets.detail.tab == Tab::Addresses
}

pub(super) fn open(a: &mut App) {
    if !signers::visible(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    d.signers = None;
    d.selected.clear();
    d.tab = Tab::Addresses;
    load(a, 0, 0);
}

fn load(a: &mut App, branch: u32, start: u32) {
    if !active(a) || branch > 1 || start >= LIMIT {
        return;
    }
    let args = json!({"wallet":a.wallets.detail.wallet,"action":"addresses","address_page":{"branch":branch,"index":start,"count":SIZE}});
    let ticket = a.send_ticket(INSPECTION, args, TAG);
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    d.addresses = State {
        branch,
        start,
        input: TextEdit::new(start.to_string()),
        pending: Some(ticket),
        serial: d.dialogs,
        ..Default::default()
    };
}

fn jump(a: &mut App) {
    let s = &mut a.wallets.detail.addresses;
    let input = s.input.text.trim();
    if input.bytes().all(|b| b.is_ascii_digit())
        && let Ok(start) = input.parse::<u32>()
        && start < LIMIT
    {
        let branch = s.branch;
        load(a, branch, start);
    } else {
        s.error = Some(t("connections:explorer.invalid"));
    }
}

fn valid_page(v: &Value, wallet: &str, branch: u32, start: u32) -> bool {
    v["wallet"] == wallet
        && v["branch"] == branch
        && v["start"] == start
        && matches!(
            v["network"].as_str(),
            Some("main" | "signet" | "regtest" | "test" | "testnet4")
        )
        && v["rows"].as_array().is_some_and(|rows| {
            rows.len() == SIZE.min(LIMIT - start) as usize
                && rows.iter().enumerate().all(|(i, r)| {
                    r["index"] == start + i as u32
                        && r["address"].as_str().is_some_and(|x| {
                            (14..=90).contains(&x.len())
                                && x.bytes().all(|b| b.is_ascii_alphanumeric())
                        })
                        && ["outputs", "coins", "balance_sat"]
                            .iter()
                            .all(|k| r[*k].is_u64())
                })
        })
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    if !active(a)
        || !a
            .wallets
            .detail
            .addresses
            .pending
            .as_ref()
            .is_some_and(|t| t.answers(a))
    {
        return;
    }
    let d = &mut a.wallets.detail;
    let s = &mut d.addresses;
    s.pending = None;
    if r.error.is_none() && valid_page(&r.data, &d.wallet, s.branch, s.start) {
        s.page = Some(r.data.clone());
    } else {
        s.error = Some(t("connections:explorer.unavailable"));
    }
}

fn csv(v: &Value) -> Option<String> {
    let network = v["network"].as_str()?;
    let branch = v["branch"].as_u64()?;
    let name = match branch {
        0 => "receive",
        1 => "change",
        _ => return None,
    };
    let mut data = String::from(
        "network,branch,branch_index,index,address,observed_outputs,unspent_outputs,balance_sat\r\n",
    );
    for r in v["rows"].as_array()? {
        let addr = r["address"].as_str()?;
        if !addr.bytes().all(|c| c.is_ascii_alphanumeric())
            || !network.bytes().all(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        write!(
            data,
            "{network},{name},{branch},{},{addr},{},{},{}\r\n",
            r["index"].as_u64()?,
            r["outputs"].as_u64()?,
            r["coins"].as_u64()?,
            r["balance_sat"].as_u64()?
        )
        .ok()?;
    }
    Some(data)
}

fn save(a: &mut App, tx: &mut Tx) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let s = &d.addresses;
    let Some(page) = s.page.as_ref() else { return };
    let token = (a.book_generation, d.wallet.clone(), s.serial);
    let branch = if s.branch == 0 { "receive" } else { "change" };
    let end = page["rows"]
        .as_array()
        .and_then(|r| r.last())
        .map(|r| r["index"].to_string())
        .unwrap_or_default();
    let name = format!("bitcoin-{branch}-{}-{end}.csv", s.start);
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some(name),
            ..Default::default()
        },
        move |a: &mut App, result, _tx: &mut Tx| {
            let d = &a.wallets.detail;
            if !active(a)
                || token.0 != a.book_generation
                || token.1 != d.wallet
                || token.2 != d.addresses.serial
            {
                return;
            }
            let Some(page) = &d.addresses.page else {
                return;
            };
            let saved = match result {
                Ok(None) => return,
                Ok(Some(path)) => {
                    csv(page).is_some_and(|data| super::write_new(&path, data.as_bytes()).is_ok())
                }
                Err(_) => false,
            };
            if saved {
                a.toast(
                    ToastTone::Success,
                    &t("connections:draft.saved"),
                    None,
                    None,
                );
            } else {
                a.wallets.detail.addresses.error = Some(t("connections:draft.writeError"));
            }
        },
    );
}

#[cfg(feature = "pro")]
fn inspect(a: &mut App, serial: u64, offset: usize) {
    if !active(a) {
        return;
    }
    let s = &a.wallets.detail.addresses;
    if serial != s.serial {
        return;
    }
    let Some(v) = &s.page else { return };
    let Some(r) = v["rows"].get(offset) else {
        return;
    };
    let location =
        json!({"branch":s.branch,"index":r["index"],"network":v["network"],"address":r["address"]});
    super::draft::inspect(a, location);
}

pub(super) fn panel(a: &App, tk: &Tk, width: f32) -> El {
    if !active(a) {
        return rune::el();
    }
    let s = &a.wallets.detail.addresses;
    let mut tabs = Vec::new();
    for (branch, label) in [
        (0, "connections:explorer.deposit"),
        (1, "connections:explorer.change"),
    ] {
        tabs.push(
            crate::ui::segment(tk, &format!("wa-{branch}"), t(label), s.branch == branch)
                .on_press(move |a: &mut App| load(a, branch, 0)),
        );
    }
    let mut tools = ui::strip(tk)
        .flex_wrap()
        .child(crate::ui::segmented(tk, tabs))
        .child(rune::el().grow(1.))
        .child(
            text(t("connections:explorer.index"))
                .font(tk.txs(500.))
                .color(tk.muted_fg),
        )
        .child(row().w(tk.r(7.)).child(ui::input_submit(
            tk,
            "wa-index",
            &s.input,
            &t("connections:explorer.index"),
            "0",
            |a| &mut a.wallets.detail.addresses.input,
            false,
            jump,
        )))
        .child(
            button(
                tk,
                "wa-jump",
                Variant::Outline,
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &t("connections:explorer.jump"),
                true,
            )
            .on_press(jump),
        );
    if s.page.is_some() {
        tools = tools.child(
            button(
                tk,
                "wa-csv",
                Variant::Outline,
                Size::Sm,
                Some(&I::FILE_DOWN),
                &t("connections:explorer.export"),
                true,
            )
            .on_press(save),
        );
    }
    let mut card = ui::card(tk).child(tools);
    if let Some(e) = &s.error {
        card = card.child(ui::strip(tk).child(crate::ui::error_line(tk, e)));
    }
    let Some(page) = &s.page else {
        if s.pending.is_some() {
            card = card
                .child(ui::strip(tk).child(ui::helper(tk, &t("connections:draft.loadingAddress"))));
        }
        return card;
    };
    let Some(rows) = page["rows"].as_array() else {
        return card;
    };
    let start = s.start;
    let branch = s.branch;
    let end = start + rows.len() as u32;
    let serial = s.serial;
    let mut nav = ui::strip(tk)
        .flex_wrap()
        .child(
            text(format!("{} / {}–{}", branch, start, end - 1))
                .font(tk.tsm(600.).mono())
                .color(tk.fg),
        )
        .child(
            text(tr(
                "connections:explorer.tip",
                &[("height", &page["tip"].to_string())],
            ))
            .font(tk.txs(400.))
            .color(tk.muted_fg),
        )
        .child(rune::el().grow(1.));
    for (label, key, to) in [
        (
            "common:actions.back",
            "wa-prev",
            (start > 0).then(|| start.saturating_sub(SIZE)),
        ),
        (
            "common:actions.next",
            "wa-next",
            (end < LIMIT).then_some(end),
        ),
    ] {
        let mut b = button(
            tk,
            key,
            Variant::Ghost,
            Size::Xs,
            None,
            &t(label),
            to.is_some(),
        );
        if let Some(index) = to {
            b = b.on_press(move |a: &mut App| load(a, branch, index));
        }
        nav = nav.child(b);
    }
    let wide = width >= tk.r(47.);
    let caption = |s: &str| text(t(s)).font(tk.txs(500.)).color(tk.muted_fg);
    let mut head = ui::strip(tk)
        .child(caption("connections:explorer.index").w(tk.r(5.5)))
        .child(caption("connections:explorer.address").grow(1.));
    if wide {
        head = head
            .child(caption("connections:explorer.activity").w(tk.r(9.)))
            .child(caption("connections:explorer.balance").w(tk.r(9.5)));
    }
    let mut list = col()
        .key(format!("wa-list-{serial}"))
        .w_full()
        .max_h(tk.r(28.))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    for (i, r) in rows.iter().enumerate() {
        let index = r["index"].to_string();
        let addr = r["address"].as_str().unwrap_or_default();
        let sat = r["balance_sat"].as_u64().unwrap_or_default();
        let status = if r["outputs"] == 0 {
            t("connections:explorer.unseen")
        } else if r["coins"] == 0 {
            t("connections:explorer.spent")
        } else {
            format!("{} UTXO", r["coins"])
        };
        let amount = if r["outputs"] == 0 {
            "—".to_string()
        } else {
            super::sats(sat)
        };
        let line = ui::strip(tk).key(format!("wa-row-{index}"));
        #[cfg(feature = "pro")]
        let line = if a.prefs.experimental_pro {
            line.role("button")
                .focusable(true)
                .label(format!(
                    "{branch} / {index} · {} · {status} · {amount}",
                    crate::ui::address::grouped(addr)
                ))
                .hover(tk.accent)
        } else {
            line
        };
        let mut line = line.child(
            text(index)
                .font(tk.txs(500.).mono())
                .color(tk.muted_fg)
                .w(tk.r(5.5)),
        );
        let mut middle = col().grow(1.).w(0.).min_w(0.).gap(tk.r(0.27)).child(
            crate::ui::address::text(addr)
                .font(tk.txs(500.).mono())
                .color(tk.fg)
                .wrap()
                .w_full(),
        );
        if !wide {
            middle = middle.child(
                text(format!("{status} · {amount}"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            );
        }
        line = line.child(middle);
        if wide {
            line = line
                .child(
                    text(status)
                        .font(tk.txs(500.))
                        .color(if sat > 0 { tk.good.text } else { tk.muted_fg })
                        .w(tk.r(9.)),
                )
                .child(
                    text(amount)
                        .font(tk.txs(500.).mono())
                        .color(tk.fg)
                        .w(tk.r(7.75)),
                );
        }
        if !a.prefs.experimental_pro {
            let key = format!("wa-copy-{i}");
            list = list.child(line.child(ui::copy_button(
                tk,
                &key,
                addr,
                None,
                true,
                a.wallets.detail.is_copied(&key, a.clock),
            )));
            continue;
        }
        #[cfg(feature = "pro")]
        {
            list = list.child(
                line.child(crate::ui::ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg))
                    .on_press(move |a: &mut App| inspect(a, serial, i)),
            );
        }
    }
    card.child(nav)
        .child(head)
        .child(list)
        .child(ui::strip(tk).child(ui::helper(tk, &t("connections:explorer.privacy"))))
}

pub(super) fn scene(a: &mut App, branch: u32) {
    let d = &mut a.wallets.detail;
    d.tab = Tab::Addresses;
    if let super::Read::Ready(inv) = &mut d.utxos {
        inv["freshness"]["active_count"] = json!(5);
        inv["summary"]["count"] = json!(5);
    }
    let rows=(0..SIZE).map(|i|{
        #[cfg(feature = "pro")]
let script=bitcoin::ScriptBuf::from_bytes(vec![0x6a,branch as u8,i as u8]);
        #[cfg(not(feature = "pro"))]
let addr=format!("bcrt1qdemo{branch}{i:04}");
        #[cfg(feature = "pro")]
let addr=bitcoin::Address::p2wsh(&script,bitcoin::Network::Regtest);
        let sat=match (branch,i) {(0,0)=>1_500_000,(0,2)=>960_000,(0,4)=>790_000,(1,1)=>365_000,(1,3)=>138_389,_=>0};
        json!({"index":i,"address":addr.to_string(),"outputs":u8::from(i<8),"coins":u8::from(sat>0),"balance_sat":sat})
    }).collect::<Vec<_>>();
    d.addresses = State {
        branch,
        input: TextEdit::new("0"),
        page: Some(
            json!({"wallet":d.wallet,"network":"regtest","branch":branch,"start":0,"tip":937112,"rows":rows}),
        ),
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    #[test]
    fn late_address_pages_do_not_repopulate_a_closed_tab_or_enter_shared_reads() {
        use crate::app::{
            Privacy, Route,
            tests::{answer, inject_ticket},
        };
        for closed in [true, false] {
            let mut a = quiet_app();
            a.prefs.privacy = Privacy::Normal;
            a.route = Route("/connections/w".into());
            a.wallets.detail.wallet = "w".into();
            a.wallets.detail.generation = a.book_generation;
            scene(&mut a, 0);
            let data = a.wallets.detail.addresses.page.take().unwrap();
            let (id, ticket) = inject_ticket(&mut a, INSPECTION, TAG);
            a.wallets.detail.addresses.pending = Some(ticket);
            if closed {
                clear(&mut a);
            }
            answer(&mut a, &id, INSPECTION, data);
            a.pump();
            assert_eq!(a.wallets.detail.addresses.page.is_none(), closed);
            assert!(a.read(INSPECTION).is_none());
        }
    }

    #[test]
    fn csv_uses_only_the_requested_branch_and_integer_sats() {
        let mut a = quiet_app();
        a.wallets.detail.wallet = "w".into();
        scene(&mut a, 1);
        let mut page = a.wallets.detail.addresses.page.take().unwrap();
        assert!(valid_page(&page, "w", 1, 0));
        assert!(!valid_page(&page, "w", 0, 0));
        assert!(!valid_page(&page, "w", 1, 50));
        assert!(!valid_page(&page, "other", 1, 0));
        let data = csv(&page).unwrap();
        assert_eq!(data.lines().count(), 51);
        assert!(data.lines().nth(2).unwrap().ends_with(",1,1,365000"));
        assert!(
            data.lines()
                .last()
                .unwrap()
                .starts_with("regtest,change,1,49,")
        );
        page["rows"].as_array_mut().unwrap().truncate(1);
        page["start"] = json!(LIMIT - 1);
        page["rows"][0]["index"] = json!(LIMIT - 1);
        assert!(valid_page(&page, "w", 1, LIMIT - 1));
        page["rows"][0]["address"] = json!("=malicious");
        assert!(!valid_page(&page, "w", 1, LIMIT - 1));
        assert!(csv(&page).is_none());
    }
}
