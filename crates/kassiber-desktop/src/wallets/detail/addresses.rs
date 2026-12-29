//! Private, bounded BDK address pages. The lists hold their own scroll positions and tickets.
pub(super) mod export;
pub(super) mod exposure;
use super::{App, El, I, Reply, Tab, TextEdit, Tk, Tx, Value, col, json, row, t, text, tr, ui};
use crate::ui::oneline::{Cut, revealed};
use crate::{app::Ticket, i18n::tc, ui::button::Variant};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const KIND: &str = "ui.wallets.addresses";
pub(super) const TAG: &str = "wallets.detail.addresses";
const SIZE: u32 = 50;
const LIMIT: u32 = 1 << 31;

#[derive(Default)]
pub(super) struct State {
    pages: [BranchPage; 2],
    exposure: Option<exposure::State>,
    input: TextEdit,
    due: Option<Instant>,
    pub(super) export: Option<Box<export::State>>,
}

#[derive(Default)]
struct BranchPage {
    start: u32,
    page: Option<Value>,
    pending: Option<Ticket>,
    error: Option<String>,
    serial: u64,
}

pub(super) fn clear(a: &mut App) {
    let remember = active(a);
    let d = &mut a.wallets.detail;
    if remember {
        d.address_index = parse_index(&d.addresses.input.text);
    }
    d.addresses = State::default();
    if d.tab == Tab::Addresses {
        d.tab = Tab::Transactions;
    }
}

/// The book was read again under the open list: read the shown addresses again. The search, the
/// place and an open export stay.
pub(super) fn follow(a: &mut App) {
    if active(a) {
        a.wallets.detail.addresses.due = Some(Instant::now());
        exposure::refresh(a);
    } else {
        clear(a);
    }
}

fn visible(a: &App) -> bool {
    let d = &a.wallets.detail;
    !a.locked
        && !a.prefs.hide_sensitive()
        && !a.shell.settings_open
        && !a.ov.add_open
        && !super::switching_book(a)
        && d.generation == a.book_generation
        && crate::wallets::route_id(a).as_deref() == Some(&d.wallet)
}

pub(super) fn available(a: &App, c: &super::Conn) -> bool {
    visible(a) && c.id == a.wallets.detail.wallet && supported(a, c)
}

pub(super) fn supported(a: &App, c: &super::Conn) -> bool {
    c.kind == "descriptor"
        && super::wallet_chain(a, c) == "bitcoin"
        && !super::actions::is_deprecated(a, c)
}

fn active(a: &App) -> bool {
    visible(a) && a.wallets.detail.tab == Tab::Addresses
}

pub(super) fn open(a: &mut App) {
    let index = a.wallets.detail.address_index;
    if !visible(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    d.tab = Tab::Addresses;
    d.addresses = State::default();
    if let Some(i) = index {
        d.addresses.input = TextEdit::new(i.to_string());
    }
    load(a, 0, index.unwrap_or(0));
    load(a, 1, index.unwrap_or(0));
    if a.prefs.wallet_key_exposure {
        exposure::request(a);
    }
}

fn request(
    a: &mut App,
    branch: usize,
    index: u32,
    count: u32,
    export: bool,
    tag: &'static str,
) -> Ticket {
    let args = json!({"expected_scope":a.expected_scope(),"wallet":a.wallets.detail.wallet,
        "branch":branch,"index":index,"count":count,"export":export});
    a.send_ticket(KIND, args, tag)
}

fn load(a: &mut App, branch: usize, start: u32) {
    if !active(a) || branch > 1 || start >= LIMIT {
        return;
    }
    let ticket = request(a, branch, start, SIZE, false, TAG);
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    exposure::dismiss(&mut d.addresses);
    d.addresses.pages[branch] = BranchPage {
        start,
        pending: Some(ticket),
        serial: d.dialogs,
        ..Default::default()
    };
}

fn more(a: &mut App, branch: usize) {
    let d = &a.wallets.detail;
    let s = &d.addresses.pages[branch];
    if !active(a) || d.addresses.due.is_some() || s.pending.is_some() || s.error.is_some() {
        return;
    }
    let Some(rows) = s.page.as_ref().and_then(|v| v["rows"].as_array()) else {
        return;
    };
    let index = s.start + rows.len() as u32;
    if index >= LIMIT {
        return;
    }
    let ticket = request(a, branch, index, SIZE, false, TAG);
    a.wallets.detail.addresses.pages[branch].pending = Some(ticket);
}

fn parse_index(text: &str) -> Option<u32> {
    let digits = text.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|n| *n < LIMIT)
}

fn search(a: &mut App) {
    let s = &mut a.wallets.detail.addresses;
    s.due = Some(Instant::now() + Duration::from_millis(180));
}

fn target(s: &State) -> Option<u32> {
    if s.input.text.trim().is_empty() {
        Some(0)
    } else {
        parse_index(&s.input.text)
    }
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !active(a) {
        return false;
    }
    let s = &mut a.wallets.detail.addresses;
    if s.export.is_some() {
        let changed = export::poll(a, tx);
        // Only a file for a changed wallet waits for the list behind it.
        if !export::waits(a) {
            return changed;
        }
    }
    let s = &mut a.wallets.detail.addresses;
    let Some(due) = s.due else { return false };
    if let Some(wait) = due.checked_duration_since(Instant::now()) {
        tx.wake_after(wait);
        return false;
    }
    s.due = None;
    if let Some(start) = target(s) {
        load(a, 0, start);
        load(a, 1, start);
    }
    true
}

fn same_snapshot(page: &Value, other: &Value) -> bool {
    ["tip", "epoch", "network"]
        .iter()
        .all(|k| page[*k] == other[*k])
}

fn valid_page(v: &Value, wallet: &str, branch: usize, start: u32) -> bool {
    valid_rows(v, wallet, branch, start, SIZE.min(LIMIT - start))
}

fn valid_rows(v: &Value, wallet: &str, branch: usize, start: u32, count: u32) -> bool {
    v["wallet"] == wallet
        && v["tip"].is_u64()
        && v["epoch"].is_u64()
        && v["branch"] == branch
        && v["start"] == start
        && matches!(
            v["network"].as_str(),
            Some("main" | "signet" | "regtest" | "test" | "testnet4")
        )
        && v["rows"].as_array().is_some_and(|rows| {
            rows.len() == count as usize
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
    let Some(branch) = a.wallets.detail.addresses.pages.iter().position(|page| {
        page.pending
            .as_ref()
            .is_some_and(|ticket| ticket.answers(a))
    }) else {
        return;
    };
    let d = &mut a.wallets.detail;
    let changed = d
        .addresses
        .pages
        .iter()
        .filter_map(|p| p.page.as_ref())
        .any(|page| !same_snapshot(page, &r.data));
    let s = &mut d.addresses.pages[branch];
    s.pending = None;
    let index = s.start
        + s.page
            .as_ref()
            .and_then(|v| v["rows"].as_array())
            .map_or(0, |v| v.len() as u32);
    if r.kind != KIND
        || r.error.is_some()
        || index >= LIMIT
        || !valid_page(&r.data, &d.wallet, branch, index)
    {
        s.error = Some(t("connections:explorer.unavailable"));
        return;
    }
    if changed {
        // Pages of two states never mix: read both again as the wallet is now.
        d.addresses.due = Some(Instant::now());
        return;
    }
    if let Some(page) = &mut s.page {
        if let (Some(rows), Some(next)) = (page["rows"].as_array_mut(), r.data["rows"].as_array()) {
            rows.extend_from_slice(next);
        }
    } else {
        s.page = Some(r.data.clone());
    }
    super::labels::ask(a, &r.data["rows"]);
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

pub(super) fn panel(a: &App, tk: &Tk, width: f32) -> El {
    if !active(a) {
        return rune::el();
    }
    let s = &a.wallets.detail.addresses;
    if s.pages
        .iter()
        .all(|p| p.page.is_none() && p.error.is_some())
    {
        return crate::ui::error_line(tk, t("connections:explorer.unavailable"));
    }
    let height = ((crate::shell::window_h(a) - tk.r(28.5)) * 0.5).clamp(tk.r(5.), tk.r(35.));
    let ready =
        s.due.is_none() && target(s).is_some() && s.pages.iter().any(|page| page.page.is_some());
    let mut b = crate::ui::button::button(
        tk,
        "wa-csv",
        Variant::Outline,
        crate::ui::button::Size::Sm,
        Some(&I::FILE_DOWN),
        &t("connections:explorer.export"),
        ready,
    );
    if ready {
        b = b.on_press(export::open);
    }
    let label = t("connections:explorer.search");
    let mut field = row()
        .w(tk.r(12.))
        .h(tk.r(2.25))
        .center_y()
        .gap(tk.r(0.5))
        .px(tk.r(0.625))
        .radius(tk.r(0.5))
        .border(1., if s.input.focused { tk.fg } else { tk.border })
        .border_layout()
        .child(crate::ui::ic(&I::SEARCH, tk.r(0.95), tk.muted_fg))
        .child(
            rune::text_input(&s.input, tk.tsm(400.))
                .key("wa-index")
                .single_line()
                .label(label.clone())
                .placeholder(label, tk.muted_fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .grow(1.)
                .min_w(0.)
                .on_edit(|a: &mut App| &mut a.wallets.detail.addresses.input)
                .on_input_change(|a: &mut App, _: &mut Tx| search(a)),
        );
    if !s.input.text.is_empty() {
        field = field.child(
            crate::ui::button::icon_button(
                tk,
                "wa-clear",
                Variant::Ghost,
                tk.r(1.25),
                &I::X,
                tk.r(0.875),
                t("connections:manage.clearSearch"),
            )
            .on_press(|a: &mut App| {
                a.wallets.detail.addresses.input = Default::default();
                search(a);
            }),
        );
    }
    let mut tools = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(field);
    if target(s).is_none() {
        tools = tools.child(crate::ui::error_line(tk, t("connections:explorer.invalid")));
    }
    let check = crate::ui::button::button(
        tk,
        "wa-message",
        Variant::Ghost,
        crate::ui::button::Size::Sm,
        Some(&I::FILE_CHECK),
        &t("connections:message.open"),
        true,
    )
    .on_press(crate::shell::message_check::open);
    let tools = exposure::tools(a, tk, tools.child(rune::el().grow(1.)))
        .child(check)
        .child(b);
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(tools)
        .children(exposure::notice(a, tk))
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

/// The index column, in the header and the rows alike.
const INDEX_W: f32 = 5.5;

fn branch_panel(a: &App, tk: &Tk, width: f32, height: f32, branch: usize, label: &str) -> El {
    let s = &a.wallets.detail.addresses.pages[branch];
    let tools = ui::card_title(tk, &t(label));
    let mut card = col()
        .key(format!("wa-branch-{branch}"))
        .role("region")
        .label(t(label))
        .w_full()
        .gap(tk.r(0.375))
        .child(tools);
    if let Some(e) = &s.error {
        card = card.child(ui::strip(tk).child(crate::ui::error_line(tk, e)));
        if s.page.is_none() {
            return card;
        }
    }
    let report = a.wallets.detail.addresses.exposure.as_ref();
    let assessed = report.is_some_and(exposure::State::ready);
    let wide = width >= tk.r(if assessed { 60. } else { 47. });
    let caption = |s: &str| text(t(s)).font(tk.txs(500.)).color(tk.muted_fg);
    let mut head = ui::strip(tk)
        .py(tk.r(0.75))
        .child(caption("connections:explorer.index").w(tk.r(INDEX_W)))
        .child(caption("connections:explorer.address").grow(1.));
    if wide {
        head = head
            .child(caption("connections:explorer.activity").w(tk.r(8.)))
            .child(
                row()
                    .w(tk.r(9.))
                    .justify_end()
                    .child(caption("connections:explorer.balance")),
            );
        if assessed {
            head = head.child(caption("keyExposure:explorer.title").w(tk.r(12.)));
        }
        head = head.child(rune::el().w(tk.r(1.75)));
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
    let mut nav = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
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
    let filter = report.map(|s| s.filter).unwrap_or_default();
    let offsets = report.and_then(|report| report.offsets(s, rows));
    let count = offsets.as_ref().map_or(rows.len(), Vec::len);
    if offsets.is_some() && s.pending.is_none() && s.error.is_none() && end < LIMIT {
        nav = nav.child(
            crate::ui::button::button(
                tk,
                format!("wa-more-{branch}"),
                Variant::Ghost,
                crate::ui::button::Size::Xs,
                Some(&I::PLUS),
                &tr(
                    "keyExposure:explorer.more",
                    &[("n", &SIZE.min(LIMIT - end).to_string())],
                ),
                true,
            )
            .on_press(move |a: &mut App| more(a, branch)),
        );
    }
    if count == 0 {
        return card
            .child(ui::helper(tk, &t("keyExposure:explorer.none")))
            .child(nav);
    }
    let theme = tk.clone();
    let revision = (report.map(|s| s.revision), a.wallets.detail.labels.revision);
    let list = col()
        .key(format!("wa-list-{serial}-{filter:?}"))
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
                    move |_: &App, i| {
                        std::borrow::Cow::Owned(format!("wa-{serial}-{filter:?}-{i}"))
                    },
                    move |a: &App, i| {
                        let i = offsets.as_ref().map_or(i, |indices| indices[i]);
                        let Some(r) = a.wallets.detail.addresses.pages[branch]
                            .page
                            .as_ref()
                            .and_then(|v| v["rows"].get(i))
                        else {
                            return rune::el();
                        };
                        address_row(a, &theme, wide, branch, serial, i, r)
                    },
                )
                .virtual_rows_version((serial, count, wide, revision, filter))
                .on_visible_rows(move |a: &mut App, range: std::ops::Range<usize>| {
                    if filter != exposure::Filter::All
                        || range.end + 5 < count
                        || a.wallets.detail.addresses.pages[branch].serial != serial
                        || end >= LIMIT
                        || a.wallets.detail.addresses.pages[branch].pending.is_some()
                    {
                        return false;
                    }
                    more(a, branch);
                    a.wallets.detail.addresses.pages[branch].pending.is_some()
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
        tc(
            "connections:explorer.coins",
            r["coins"].as_u64().unwrap_or_default() as usize,
            &[],
        )
    };
    let amount = if r["outputs"] == 0 {
        "—".to_string()
    } else {
        let number = usize::try_from(sat)
            .map(crate::format::count)
            .unwrap_or_else(|_| sat.to_string());
        format!("{number} sat")
    };
    let line = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .px(tk.r(1.))
        .py(tk.r(0.875))
        .key(format!("wa-row-{branch}-{index}"))
        .border_sides([0., 0., 1., 0.], tk.border.alpha(tk.border.a * 0.55));
    let line = if i == 0
        && parse_index(&a.wallets.detail.addresses.input.text)
            == r["index"].as_u64().map(|n| n as u32)
    {
        line.fill(tk.accent)
    } else {
        line
    };
    let mut line = line.child(
        text(format!("#{index}"))
            .font(tk.txs(500.).mono())
            .color(tk.muted_fg)
            .w(tk.r(INDEX_W)),
    );
    let label = a.wallets.detail.labels.of(addr);
    let mut middle = col().grow(1.).w(0.).min_w(0.).gap(tk.r(0.25));
    if let Some(label) = label {
        middle = middle.child(
            revealed(label, Cut::End)
                .font(tk.tsm(500.))
                .color(tk.fg)
                .key(format!("wa-label-{branch}-{index}")),
        );
    }
    middle = middle.child(
        crate::ui::address::text(addr)
            .font(rune::TextStyle::new(tk.r(0.81), 450.).mono().lh(tk.r(1.2)))
            .color(if r["outputs"] == 0 || label.is_some() {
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
    let key = format!("wa-copy-{serial}-{i}");
    line = line.children(exposure::indicator(a, tk, branch, serial, i, r, wide));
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
    // The demo's Spending wallet watches one address. Give the synthetic
    // branch pages a matching connection in the in-memory scene snapshot.
    if let Some(wallet) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
        .and_then(|rows| rows.iter_mut().find(|r| r["id"] == d.wallet))
    {
        wallet["kind"] = json!("descriptor");
    }
    d.tab = Tab::Addresses;
    for branch in 0..2 {
        let rows = (0..SIZE).map(|i| {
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
        d.addresses.pages[branch] = BranchPage {
            serial: d.dialogs,
            page: Some(
                json!({"wallet":d.wallet,"network":"regtest","branch":branch,"start":0,"epoch":1,"tip":937112,"rows":rows}),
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
    fn search_accepts_the_displayed_index_and_rejects_hardened_or_signed_input() {
        assert_eq!(parse_index(" #42 "), Some(42));
        assert_eq!(parse_index("2147483647"), Some(LIMIT - 1));
        for text in ["2147483648", "-1", "+1", "#", "1.5"] {
            assert_eq!(parse_index(text), None);
        }
        assert_eq!(target(&State::default()), Some(0));
    }

    #[test]
    fn a_found_address_opens_its_wallet_at_that_index() {
        let mut a = quiet_app();
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.onboarding.identity = Some(Default::default());
        let book = json!({"connections":[
            {"id":"w","label":"Savings","kind":"descriptor","chain":"bitcoin"},
            {"id":"list","label":"Old addresses","kind":"address","chain":"bitcoin"}
        ]});
        let book = crate::scene_reply(book, None);
        a.reads.insert("ui.overview.snapshot".into(), book);
        super::super::open_address(&mut a, "w", Some(612));
        assert_eq!(a.route.path(), "/connections/w");
        assert_eq!(a.wallets.detail.tab, Tab::Addresses);
        assert_eq!(a.wallets.detail.addresses.input.text, "612");
        let starts = a.wallets.detail.addresses.pages.each_ref().map(|p| p.start);
        assert_eq!(starts, [612, 612]);
        assert!(
            a.sent
                .iter()
                .any(|(kind, args)| kind == KIND && args["index"] == 612)
        );
        // An address list has no such tab, a retired key no such index: the coins show the label.
        for (id, index) in [("list", Some(3)), ("w", None)] {
            super::super::open_address(&mut a, id, index);
            assert_eq!(a.wallets.detail.wallet, id);
            assert_eq!(a.wallets.detail.tab, Tab::Coins);
        }
    }

    #[test]
    fn hiding_sensitive_details_closes_the_browser_and_discards_an_export() {
        let mut a = quiet_app();
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.route = crate::app::Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        a.wallets.detail.generation = a.book_generation;
        let c = super::super::Conn::parse(&json!({"id":"w","kind":"descriptor","chain":"bitcoin"}));
        assert!(available(&a, &c));
        scene(&mut a);
        export::open(&mut a);
        assert!(a.wallets.detail.addresses.export.is_some());
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        assert!(!available(&a, &c));
        assert!(!active(&a));
        clear(&mut a);
        open(&mut a);
        assert_ne!(a.wallets.detail.tab, Tab::Addresses);
        assert!(a.wallets.detail.addresses.export.is_none());
        assert!(
            a.wallets
                .detail
                .addresses
                .pages
                .iter()
                .all(|p| p.page.is_none() && p.pending.is_none())
        );
    }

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
                let data = a.wallets.detail.addresses.pages[branch]
                    .page
                    .take()
                    .unwrap();
                let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
                a.wallets.detail.addresses.pages[branch].pending = Some(ticket);
                replies.push((id, data));
            }
            if closed {
                clear(&mut a);
            }
            for (id, data) in replies.into_iter().rev() {
                answer(&mut a, &id, KIND, data);
                a.pump();
            }
            for (branch, state) in a.wallets.detail.addresses.pages.iter().enumerate() {
                assert!(state.pending.is_none());
                assert!(state.error.is_none());
                assert_eq!(
                    state.page.as_ref().map(|p| &p["branch"]),
                    (!closed).then_some(&json!(branch))
                );
            }
            assert!(a.read(KIND).is_none());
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
            let mut data = a.wallets.detail.addresses.pages[0].page.clone().unwrap();
            let original = csv(&data, 50).unwrap();
            data["start"] = json!(50);
            for (n, item) in data["rows"].as_array_mut().unwrap().iter_mut().enumerate() {
                item["index"] = json!(50 + n);
            }
            if changed {
                data["tip"] = json!(937113);
            }
            let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
            a.wallets.detail.addresses.pages[0].pending = Some(ticket);
            answer(&mut a, &id, KIND, data);
            a.pump();
            let state = &a.wallets.detail.addresses.pages[0];
            let page = state.page.as_ref().unwrap();
            assert!(state.error.is_none());
            assert_eq!(a.wallets.detail.addresses.due.is_some(), changed);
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
        let mut page = a.wallets.detail.addresses.pages[1].page.take().unwrap();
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
