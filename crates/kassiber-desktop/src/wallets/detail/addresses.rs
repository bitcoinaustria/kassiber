//! Private, bounded BDK address pages. The save picker is bound to the exact
//! page that opened it. An address page is never a payment authorization.
use super::{
    App, El, I, INSPECTION, Reply, Tab, TextEdit, Tk, Tx, Value, col, json, row, signers, t, text,
    tr, ui,
};
use crate::{
    app::{Ticket, ToastTone},
    ui::button::Variant,
};
use std::fmt::Write as _;

pub(super) const TAG: &str = "wallets.detail.addresses";
const SIZE: u32 = 50;
const LIMIT: u32 = 1 << 31;

pub(super) type State = [BranchPage; 2];

#[derive(Default)]
pub(super) struct BranchPage {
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
    load(a, 1, 0);
}

fn load(a: &mut App, branch: usize, start: u32) {
    if !active(a) || branch > 1 || start >= LIMIT {
        return;
    }
    let args = json!({"wallet":a.wallets.detail.wallet,"action":"addresses","address_page":{"branch":branch,"index":start,"count":SIZE}});
    let ticket = a.send_ticket(INSPECTION, args, TAG);
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    d.addresses[branch] = BranchPage {
        start,
        input: TextEdit::new(start.to_string()),
        pending: Some(ticket),
        serial: d.dialogs,
        ..Default::default()
    };
}

fn more(a: &mut App, branch: usize) {
    let d = &a.wallets.detail;
    let s = &d.addresses[branch];
    if !active(a) || s.pending.is_some() || s.error.is_some() {
        return;
    }
    let Some(rows) = s.page.as_ref().and_then(|v| v["rows"].as_array()) else {
        return;
    };
    let index = s.start + rows.len() as u32;
    if index >= LIMIT {
        return;
    }
    let args = json!({"wallet":d.wallet,"action":"addresses","address_page":{"branch":branch,"index":index,"count":SIZE}});
    let ticket = a.send_ticket(INSPECTION, args, TAG);
    a.wallets.detail.addresses[branch].pending = Some(ticket);
}

fn jump(a: &mut App, branch: usize) {
    let s = &mut a.wallets.detail.addresses[branch];
    let input = s.input.text.trim();
    if input.bytes().all(|b| b.is_ascii_digit())
        && let Ok(start) = input.parse::<u32>()
        && start < LIMIT
    {
        load(a, branch, start);
    } else {
        s.error = Some(t("connections:explorer.invalid"));
    }
}

fn valid_page(v: &Value, wallet: &str, branch: usize, start: u32) -> bool {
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
    if !active(a) {
        return;
    }
    let Some(branch) = a.wallets.detail.addresses.iter().position(|page| {
        page.pending
            .as_ref()
            .is_some_and(|ticket| ticket.answers(a))
    }) else {
        return;
    };
    let d = &mut a.wallets.detail;
    let s = &mut d.addresses[branch];
    s.pending = None;
    let index = s.start
        + s.page
            .as_ref()
            .and_then(|v| v["rows"].as_array())
            .map_or(0, |v| v.len() as u32);
    if r.error.is_some() || index >= LIMIT || !valid_page(&r.data, &d.wallet, branch, index) {
        s.error = Some(t("connections:explorer.unavailable"));
        return;
    }
    if let Some(page) = &mut s.page {
        if page["tip"] != r.data["tip"] || page["network"] != r.data["network"] {
            s.error = Some(t("connections:explorer.changed"));
            return;
        }
        if let (Some(rows), Some(next)) = (page["rows"].as_array_mut(), r.data["rows"].as_array()) {
            rows.extend_from_slice(next);
        }
    } else {
        s.page = Some(r.data.clone());
    }
}

fn csv(v: &Value, count: usize) -> Option<String> {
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
    for r in v["rows"].as_array()?.get(..count)? {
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

fn save(a: &mut App, tx: &mut Tx, branch: usize) {
    if !active(a) {
        return;
    }
    let d = &a.wallets.detail;
    let s = &d.addresses[branch];
    let Some(page) = s.page.as_ref() else { return };
    let token = (a.book_generation, d.wallet.clone(), s.serial);
    let Some(count) = page["rows"].as_array().map(Vec::len) else {
        return;
    };
    let branch_name = if branch == 0 { "receive" } else { "change" };
    let end = page["rows"]
        .as_array()
        .and_then(|r| r.last())
        .map(|r| r["index"].to_string())
        .unwrap_or_default();
    let name = format!("bitcoin-{branch_name}-{}-{end}.csv", s.start);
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
                || token.2 != d.addresses[branch].serial
            {
                return;
            }
            let saved = match result {
                Ok(None) => return,
                Ok(Some(path)) => d.addresses[branch]
                    .page
                    .as_ref()
                    .and_then(|v| csv(v, count))
                    .is_some_and(|data| super::write_new(&path, data.as_bytes()).is_ok()),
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
                a.wallets.detail.addresses[branch].error = Some(t("connections:draft.writeError"));
            }
        },
    );
}

#[cfg(feature = "pro")]
fn inspect(a: &mut App, branch: usize, serial: u64, offset: usize) {
    if !active(a) {
        return;
    }
    let s = &a.wallets.detail.addresses[branch];
    if serial != s.serial {
        return;
    }
    let Some(v) = &s.page else { return };
    let Some(r) = v["rows"].get(offset) else {
        return;
    };
    let location =
        json!({"branch":branch,"index":r["index"],"network":v["network"],"address":r["address"]});
    super::draft::inspect(a, location);
}

pub(super) fn panel(a: &App, tk: &Tk, width: f32) -> El {
    if !active(a) {
        return rune::el();
    }
    let height = ((crate::shell::window_h(a) - tk.r(26.)) * 0.5).clamp(tk.r(5.), tk.r(35.));
    col()
        .w_full()
        .gap(tk.r(0.85))
        .child(branch_panel(
            a,
            tk,
            width,
            height,
            0,
            "connections:explorer.deposit",
        ))
        .child(branch_panel(
            a,
            tk,
            width,
            height,
            1,
            "connections:explorer.change",
        ))
        .child(ui::helper(tk, &t("connections:explorer.privacy")))
}

fn branch_panel(a: &App, tk: &Tk, width: f32, height: f32, branch: usize, label: &str) -> El {
    let s = &a.wallets.detail.addresses[branch];
    let mut tools = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(ui::card_title(tk, &t(label)))
        .child(rune::el().grow(1.))
        .child(
            text(t("connections:explorer.index"))
                .font(tk.txs(500.))
                .color(tk.muted_fg),
        )
        .child(row().w(tk.r(6.5)).child(ui::input_submit(
            tk,
            &format!("wa-index-{branch}"),
            &s.input,
            &t("connections:explorer.index"),
            "0",
            move |a| &mut a.wallets.detail.addresses[branch].input,
            false,
            move |a| jump(a, branch),
        )))
        .child(
            crate::ui::button::icon_button(
                tk,
                &format!("wa-jump-{branch}"),
                Variant::Outline,
                tk.r(2.1),
                &I::ARROW_RIGHT,
                tk.r(1.),
                t("connections:explorer.jump"),
            )
            .on_press(move |a: &mut App| jump(a, branch)),
        );
    if s.page.is_some() {
        tools = tools.child(
            crate::ui::button::icon_button(
                tk,
                &format!("wa-csv-{branch}"),
                Variant::Ghost,
                tk.r(2.1),
                &I::FILE_DOWN,
                tk.r(1.1),
                t("connections:explorer.export"),
            )
            .on_press(move |a: &mut App, tx: &mut Tx| save(a, tx, branch)),
        );
    }
    let mut card = col()
        .key(format!("wa-branch-{branch}"))
        .role("region")
        .label(t(label))
        .w_full()
        .gap(tk.r(0.35))
        .child(tools);
    if let Some(e) = &s.error {
        card = card.child(ui::strip(tk).child(crate::ui::error_line(tk, e)));
    }
    let wide = width >= tk.r(47.);
    let caption = |s: &str| text(t(s)).font(tk.txs(500.)).color(tk.muted_fg);
    let mut head = ui::strip(tk)
        .py(tk.r(0.8))
        .child(caption("connections:explorer.index").w(tk.r(3.75)))
        .child(caption("connections:explorer.address").grow(1.));
    if wide {
        head = head
            .child(caption("connections:explorer.activity").w(tk.r(8.)))
            .child(
                row()
                    .w(tk.r(9.))
                    .justify_end()
                    .child(caption("connections:explorer.balance")),
            )
            .child(rune::el().w(tk.r(1.75)));
    }
    let Some(page) = &s.page else {
        let mut placeholder = col().h(height).w_full().clip_y();
        if s.pending.is_some() {
            for _ in 0..(height / tk.r(3.2)).ceil() as usize {
                placeholder = placeholder.child(
                    ui::strip(tk)
                        .h(tk.r(3.2))
                        .child(ui::skeleton(tk, Some(tk.r(2.)), tk.r(0.7)))
                        .child(ui::skeleton(tk, Some(tk.r(13.)), tk.r(0.7))),
                );
            }
        }
        return card
            .child(ui::card(tk).child(head).child(placeholder))
            .child(rune::el().h(tk.r(1.)));
    };
    let Some(rows) = page["rows"].as_array() else {
        return card;
    };
    let start = s.start;
    let end = start + rows.len() as u32;
    let serial = s.serial;
    let funded = rows
        .iter()
        .filter(|r| r["balance_sat"].as_u64().unwrap_or_default() > 0)
        .count();
    let seen = rows.iter().filter(|r| r["outputs"] != 0).count();
    let nav = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.8))
        .flex_wrap()
        .child(
            text(format!("#{start}–{}", end - 1))
                .font(tk.txs(500.).mono())
                .color(tk.muted_fg),
        )
        .child(
            text(tr(
                "connections:explorer.observed",
                &[("n", &seen.to_string())],
            ))
            .font(tk.txs(450.))
            .color(tk.muted_fg),
        )
        .child(
            text(tr(
                "connections:explorer.funded",
                &[("n", &funded.to_string())],
            ))
            .font(tk.txs(500.))
            .color(if funded > 0 {
                tk.good.text
            } else {
                tk.muted_fg
            }),
        )
        .child(rune::el().grow(1.))
        .child(
            text(tr(
                "connections:explorer.tip",
                &[("height", &page["tip"].to_string())],
            ))
            .font(tk.txs(400.))
            .color(tk.muted_fg),
        );
    let theme = tk.clone();
    let count = rows.len();
    let list = col()
        .key(format!("wa-list-{serial}"))
        .w_full()
        .h(height)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .key(format!("wa-addresses-{branch}"))
                .w_full()
                .growth(rune::GrowthSpec::default())
                .virtual_rows(
                    count,
                    tk.r(3.2),
                    move |_: &App, i| std::borrow::Cow::Owned(format!("wa-{serial}-{i}")),
                    move |a: &App, i| {
                        let Some(r) = a.wallets.detail.addresses[branch]
                            .page
                            .as_ref()
                            .and_then(|v| v["rows"].get(i))
                        else {
                            return rune::el();
                        };
                        address_row(a, &theme, wide, branch, serial, i, r)
                    },
                )
                .virtual_rows_version((serial, count, wide))
                .on_visible_rows(move |a: &mut App, range: std::ops::Range<usize>| {
                    if range.end + 5 < count
                        || a.wallets.detail.addresses[branch].serial != serial
                        || end >= LIMIT
                        || a.wallets.detail.addresses[branch].pending.is_some()
                    {
                        return false;
                    }
                    more(a, branch);
                    a.wallets.detail.addresses[branch].pending.is_some()
                }),
        );
    card.child(ui::card(tk).child(head).child(list)).child(nav)
}

fn address_row(
    a: &App,
    tk: &Tk,
    wide: bool,
    branch: usize,
    serial: u64,
    i: usize,
    r: &Value,
) -> El {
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
    let line = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .px(tk.r(1.))
        .py(tk.r(0.85))
        .key(format!("wa-row-{branch}-{index}"))
        .border_sides([0., 0., 1., 0.], tk.border.alpha(tk.border.a * 0.55));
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
        text(format!("#{index}"))
            .font(tk.txs(500.).mono())
            .color(tk.muted_fg)
            .w(tk.r(3.75)),
    );
    let mut middle = col().grow(1.).w(0.).min_w(0.).gap(tk.r(0.27)).child(
        crate::ui::address::text(addr)
            .font(rune::TextStyle::new(tk.r(0.81), 450.).mono().lh(tk.r(1.2)))
            .color(if r["outputs"] == 0 {
                tk.muted_fg
            } else {
                tk.fg
            })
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
                    .w(tk.r(8.)),
            )
            .child(row().w(tk.r(9.)).justify_end().child(
                text(amount).font(tk.tsm(550.).mono()).color(if sat > 0 {
                    tk.fg
                } else {
                    tk.muted_fg
                }),
            ));
    }
    #[cfg(feature = "pro")]
    if a.prefs.experimental_pro {
        return line
            .child(row().w(tk.r(1.75)).center().child(crate::ui::ic(
                &I::CHEVRON_RIGHT,
                tk.r(0.85),
                tk.muted_fg,
            )))
            .on_press(move |a: &mut App| inspect(a, branch, serial, i));
    }
    let key = format!("wa-copy-{serial}-{i}");
    line.child(ui::copy_button(
        tk,
        &key,
        addr,
        None,
        true,
        a.wallets.detail.is_copied(&key, a.clock),
    ))
}

pub(super) fn scene(a: &mut App) {
    let d = &mut a.wallets.detail;
    d.tab = Tab::Addresses;
    if let super::Read::Ready(inv) = &mut d.utxos {
        inv["freshness"]["active_count"] = json!(5);
        inv["summary"]["count"] = json!(5);
    }
    for branch in 0..2 {
        let rows = (0..SIZE).map(|i| {
            #[cfg(feature = "pro")]
            let addr = {
                let script = bitcoin::ScriptBuf::from_bytes(vec![0x6a, branch as u8, i as u8]);
                bitcoin::Address::p2wsh(&script, bitcoin::Network::Regtest).to_string()
            };
            #[cfg(not(feature = "pro"))]
            let addr = format!("bcrt1qdemo{branch}{i:04}");
            let sat = match (branch, i) {
                (0, 0) => 1_500_000,
                (0, 2) => 960_000,
                (0, 4) => 790_000,
                (1, 1) => 365_000,
                (1, 3) => 138_389,
                _ => 0,
            };
            json!({"index":i,"address":addr,"outputs":u8::from(i<8),"coins":u8::from(sat>0),"balance_sat":sat})
        }).collect::<Vec<_>>();
        d.dialogs += 1;
        d.addresses[branch] = BranchPage {
            serial: d.dialogs,
            input: TextEdit::new("0"),
            page: Some(
                json!({"wallet":d.wallet,"network":"regtest","branch":branch,"start":0,"tip":937112,"rows":rows}),
            ),
            ..Default::default()
        };
    }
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
            scene(&mut a);
            let mut replies = Vec::new();
            for branch in 0..2 {
                let data = a.wallets.detail.addresses[branch].page.take().unwrap();
                let (id, ticket) = inject_ticket(&mut a, INSPECTION, TAG);
                a.wallets.detail.addresses[branch].pending = Some(ticket);
                replies.push((id, data));
            }
            if closed {
                clear(&mut a);
            }
            for (id, data) in replies.into_iter().rev() {
                answer(&mut a, &id, INSPECTION, data);
                a.pump();
            }
            for (branch, state) in a.wallets.detail.addresses.iter().enumerate() {
                assert!(state.pending.is_none());
                assert!(state.error.is_none());
                assert_eq!(
                    state.page.as_ref().map(|p| &p["branch"]),
                    (!closed).then_some(&json!(branch))
                );
            }
            assert!(a.read(INSPECTION).is_none());
        }
    }

    #[test]
    fn scroll_extends_only_the_same_branch_and_tip_and_keeps_csv_scope() {
        use crate::app::{
            Privacy, Route,
            tests::{answer, inject_ticket},
        };
        for changed in [false, true] {
            let mut a = quiet_app();
            a.route = Route("/connections/w".into());
            a.prefs.privacy = Privacy::Normal;
            a.wallets.detail.wallet = "w".into();
            a.wallets.detail.generation = a.book_generation;
            scene(&mut a);
            let mut data = a.wallets.detail.addresses[0].page.clone().unwrap();
            let original = csv(&data, 50).unwrap();
            data["start"] = json!(50);
            for (n, item) in data["rows"].as_array_mut().unwrap().iter_mut().enumerate() {
                item["index"] = json!(50 + n);
            }
            if changed {
                data["tip"] = json!(937113);
            }
            let (id, ticket) = inject_ticket(&mut a, INSPECTION, TAG);
            a.wallets.detail.addresses[0].pending = Some(ticket);
            answer(&mut a, &id, INSPECTION, data);
            a.pump();
            let state = &a.wallets.detail.addresses[0];
            let page = state.page.as_ref().unwrap();
            assert_eq!(state.error.is_some(), changed);
            assert_eq!(
                page["rows"].as_array().unwrap().len(),
                if changed { 50 } else { 100 }
            );
            assert_eq!(csv(page, 50).unwrap(), original);
        }
    }

    #[test]
    fn csv_uses_only_the_requested_branch_and_integer_sats() {
        let mut a = quiet_app();
        a.wallets.detail.wallet = "w".into();
        scene(&mut a);
        let mut page = a.wallets.detail.addresses[1].page.take().unwrap();
        assert!(valid_page(&page, "w", 1, 0));
        assert!(!valid_page(&page, "w", 0, 0));
        assert!(!valid_page(&page, "w", 1, 50));
        assert!(!valid_page(&page, "other", 1, 0));
        let data = csv(&page, SIZE as usize).unwrap();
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
        assert!(csv(&page, 1).is_none());
    }
}
