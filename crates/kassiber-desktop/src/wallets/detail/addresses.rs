//! Private, bounded BDK address pages. The lists hold their own scroll positions and tickets.
pub(super) mod export;
pub(super) mod exposure;
use super::{App, El, I, Reply, Tab, TextEdit, Tk, Tx, Value, col, json, row, t, text, tr, ui};
use crate::{
    app::Ticket,
    i18n::tc,
    ui::{address::explorer, button::Variant, table},
};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

const KIND: &str = "ui.wallets.addresses";
pub(super) const TAG: &str = "wallets.detail.addresses";
const SIZE: u32 = 50;
const LIMIT: u32 = 1 << 31;

#[derive(Default)]
pub(super) struct State {
    pages: [BranchPage; 2],
    focused_branch: usize,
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
        a.shell.table_expanded = false;
        d.tab = Tab::Transactions;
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
    open_at(a, a.wallets.detail.address_index);
}
/// Opens the browser at `index` in both branches.
pub(super) fn open_at(a: &mut App, index: Option<u32>) {
    if !visible(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    d.roster = None;
    d.selected.clear();
    d.focused_coin = None;
    d.tab = Tab::Addresses;
    a.shell.table_expanded = false;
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
        return export::poll(a, tx);
    }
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
        s.error = Some(t("connections:explorer.changed"));
        return;
    }
    if let Some(page) = &mut s.page {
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

#[cfg(feature = "pro")]
fn inspect(a: &mut App, branch: usize, serial: u64, offset: usize) {
    if !active(a) {
        return;
    }
    let s = &a.wallets.detail.addresses.pages[branch];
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
    let s = &a.wallets.detail.addresses;
    if s.pages
        .iter()
        .all(|p| p.page.is_none() && p.error.is_some())
    {
        return crate::ui::error_line(tk, t("connections:explorer.unavailable"));
    }
    let expanded = a.shell.table_expanded;
    let available = crate::shell::window_h(a);
    let height = if expanded {
        (available - tk.r(19.5)).max(tk.r(8.))
    } else {
        ((available - tk.r(26.)) * 0.5).clamp(tk.r(5.), tk.r(35.))
    };
    let ready =
        s.due.is_none() && target(s).is_some() && s.pages.iter().any(|page| page.page.is_some());
    let compact = s.exposure.is_some() && width < tk.r(43.);
    let mut b = if compact {
        crate::ui::button::icon_button(
            tk,
            "wa-csv",
            Variant::Outline,
            tk.r(2.),
            &I::FILE_DOWN,
            tk.r(1.),
            t("connections:explorer.export"),
        )
        .disabled(!ready)
    } else {
        crate::ui::button::button(
            tk,
            "wa-csv",
            Variant::Outline,
            crate::ui::button::Size::Sm,
            Some(&I::FILE_DOWN),
            &t("connections:explorer.export"),
            ready,
        )
    };
    if ready {
        b = b.on_press(export::open);
    }
    let mut tools = row().w_full().center_y().gap(tk.r(0.5)).flex_wrap().child(
        crate::ui::fields::search_input(
            tk,
            crate::ui::fields::clearable_search(
                &s.input,
                |a: &mut App| &mut a.wallets.detail.addresses.input,
                Some(search),
            )
            .placeholder(t("connections:explorer.search"))
            .label(t("connections:explorer.search")),
        )
        .key("wa-index")
        .w(tk.r(if compact { 8.5 } else { 11. })),
    );
    if target(s).is_none() {
        tools = tools.child(crate::ui::error_line(tk, t("connections:explorer.invalid")));
    }
    let tools = exposure::tools(a, tk, tools.child(rune::el().grow(1.))).child(b);
    let mut panel = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(tools)
        .children(exposure::notice(a, tk));
    for branch in 0..2 {
        if !expanded || s.focused_branch == branch {
            panel = panel.child(branch_panel(a, tk, width, height, branch));
        }
    }
    panel.child(ui::helper(tk, &t("connections:explorer.privacy")))
}

fn branch_panel(a: &App, tk: &Tk, width: f32, height: f32, branch: usize) -> El {
    let s = &a.wallets.detail.addresses.pages[branch];
    let expanded = a.shell.table_expanded;
    let (label, icon) = if branch == 0 {
        (t("connections:explorer.deposit"), &I::ARROW_DOWN_LEFT)
    } else {
        (t("connections:explorer.change"), &I::REPEAT_2)
    };
    let mut card = table::frame(tk, expanded)
        .key(format!("wa-branch-{branch}"))
        .role("region")
        .label(label.clone())
        .w_full();
    let rows = s.page.as_ref().and_then(|page| page["rows"].as_array());
    let start = s.start;
    let end = start + rows.map_or(0, |rows| rows.len() as u32);
    let range = if end > start {
        format!("#{start}–{}", end - 1)
    } else {
        String::new()
    };
    let mut header = explorer::toolbar(
        tk,
        expanded,
        crate::ui::ic(icon, tk.r(0.875), tk.muted_fg),
        label.clone(),
        range.clone(),
        format!("{label} {range}"),
    );
    if let (Some(rows), Some(page)) = (rows, s.page.as_ref()) {
        let funded = rows
            .iter()
            .filter(|r| r["balance_sat"].as_u64().unwrap_or_default() > 0)
            .count();
        let seen = rows.iter().filter(|r| r["outputs"] != 0).count();
        header = header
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
    } else {
        header = header.child(rune::el().grow(1.));
    }
    let report = a.wallets.detail.addresses.exposure.as_ref();
    let filter = report.map(|s| s.filter).unwrap_or_default();
    if filter != exposure::Filter::All
        && s.pending.is_none()
        && s.error.is_none()
        && end < LIMIT
        && rows.is_some()
    {
        header = header.child(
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
    let expand = table::expand_control(tk, &format!("wa-expand-{branch}"), expanded).on_press(
        move |a: &mut App, tx: &mut Tx| {
            if active(a) {
                a.wallets.detail.addresses.focused_branch = branch;
                table::toggle_expanded(a, tx);
            }
        },
    );
    card = card.child(header.child(expand));
    if let Some(e) = &s.error {
        card = card.child(ui::strip(tk).child(crate::ui::error_line(tk, e)));
        if s.page.is_none() {
            return card;
        }
    }
    let Some(rows) = rows else {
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
        return card.child(placeholder);
    };
    let serial = s.serial;
    let wide = if report.is_some_and(|s| s.ready()) {
        width >= tk.r(51.)
    } else {
        explorer::wide(tk, width)
    };
    let theme = tk.clone();
    let offsets = report.and_then(|report| report.offsets(s, rows));
    let count = offsets.as_ref().map_or(rows.len(), Vec::len);
    if count == 0 {
        return card.child(
            col().w_full().h(height.min(tk.r(4.))).center().child(
                text(t("keyExposure:explorer.none"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            ),
        );
    }
    let revision = report.map(|s| s.revision);
    let list = col()
        .key(format!("wa-list-{serial}-{filter:?}"))
        .role("list")
        .label(label)
        .border_sides([1., 0., 0., 0.], tk.border)
        .w_full()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    // A few filtered matches need only their actual height, including labels.
    if filter != exposure::Filter::All && count <= 12 {
        let list = list.max_h(height).children(
            offsets
                .unwrap_or_default()
                .into_iter()
                .map(|i| address_row(a, tk, width, branch, serial, i, &rows[i])),
        );
        return card.child(list);
    }
    let list = list.h(height).child(
        col()
            .key(format!("wa-addresses-{branch}"))
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                count,
                tk.r(if wide { 2.55 } else { 3.75 }),
                move |_: &App, i| std::borrow::Cow::Owned(format!("wa-{serial}-{filter:?}-{i}")),
                move |a: &App, i| {
                    let i = offsets.as_ref().map_or(i, |indices| indices[i]);
                    let Some(r) = a.wallets.detail.addresses.pages[branch]
                        .page
                        .as_ref()
                        .and_then(|v| v["rows"].get(i))
                    else {
                        return rune::el();
                    };
                    address_row(a, &theme, width, branch, serial, i, r)
                },
            )
            .virtual_rows_version((serial, count, width.to_bits(), revision, filter))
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
    card.child(list)
}

fn address_row(
    a: &App,
    tk: &Tk,
    width: f32,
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
        super::sats(sat)
    };
    #[cfg(feature = "pro")]
    let inspectable = a.prefs.experimental_pro && a.wallets.detail.watch_script.is_none();
    #[cfg(not(feature = "pro"))]
    let inspectable = false;
    #[cfg(feature = "pro")]
    let meta = a.wallets.detail.queue.workspace["address"]
        .get(format!("{branch}/{index}"))
        .filter(|entry| a.prefs.experimental_pro && entry["address"] == addr)
        .and_then(|entry| entry["label"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    #[cfg(not(feature = "pro"))]
    let meta = None;
    let extra = exposure::indicator(a, tk, branch, serial, i, r, width);
    let wide = if extra.is_some() {
        width >= tk.r(51.)
    } else {
        explorer::wide(tk, width)
    };
    let ink = if r["outputs"] == 0 {
        tk.muted_fg
    } else {
        tk.fg
    };
    // Full grouped addresses where they fit. In compact rows keep the full
    // value on hover and always pass the original bytes to the row action.
    let grouped = crate::ui::address::grouped(addr);
    let address = if wide
        && width >= tk.r(if extra.is_some() { 44. } else { 34. } + grouped.len() as f32 * 0.54)
    {
        crate::ui::address::text(addr)
            .font(tk.tsm(500.).mono())
            .color(ink)
            .wrap()
            .w_full()
    } else {
        explorer::compact(tk, addr, ink, false).label(grouped.clone())
    };
    let size = tk.r(0.625);
    let marker = rune::el().size(size, size).min_w(size).radius(tk.r(0.1875));
    let marker = if r["outputs"] == 0 {
        marker.border(1., tk.muted_fg.alpha(0.6)).border_layout()
    } else {
        marker.fill(if sat > 0 {
            tk.good.text
        } else {
            tk.muted_fg.alpha(0.6)
        })
    };
    let summary = explorer::Row {
        index: Some(format!("#{index}")),
        address,
        meta,
        marker,
        status: status.clone(),
        amount: text(amount.clone())
            .font(tk.tsm(500.).features("'tnum' 1"))
            .color(if sat > 0 { tk.fg } else { tk.muted_fg })
            .single_line(),
        disclosure: inspectable.then_some(false),
    }
    .with_column(tk, wide, extra, |summary| {
        let summary = summary.key(format!("wa-row-{branch}-{index}"));
        #[cfg(feature = "pro")]
        if inspectable {
            return summary
                .label(format!(
                    "{branch} / {index} · {grouped} · {status} · {amount}"
                ))
                .on_press(move |a: &mut App| inspect(a, branch, serial, i));
        }
        summary
    });
    let copy = (!inspectable).then(|| {
        let key = format!("wa-copy-{serial}-{i}");
        ui::copy_button(
            tk,
            &key,
            addr,
            None,
            true,
            a.wallets.detail.is_copied(&key, a.clock),
        )
    });
    let line = explorer::line(tk, summary, copy)
        .role("listitem")
        .border_sides([0., 0., 1., 0.], tk.border.alpha(tk.border.a * 0.55));
    if i == 0
        && parse_index(&a.wallets.detail.addresses.input.text)
            == r["index"].as_u64().map(|n| n as u32)
    {
        line.fill(tk.accent)
    } else {
        line
    }
}

pub(super) fn scene(a: &mut App) {
    let d = &mut a.wallets.detail;
    // The demo's Spending wallet watches one address. Give the synthetic branch pages a matching
    // connection, network and balance in the in-memory scene snapshot.
    if let Some(c) = a
        .reads
        .get_mut("ui.overview.snapshot")
        .and_then(|r| r.data["connections"].as_array_mut())
        .and_then(|rows| rows.iter_mut().find(|c| c["id"] == d.wallet))
    {
        c["kind"] = json!("descriptor");
        c["network"] = json!("regtest");
        c["balance"] = json!(0.03753389);
    }
    if let super::Read::Ready(wallets) = &mut d.wallets
        && let Some(w) = wallets.iter_mut().find(|w| w["id"] == d.wallet)
    {
        w["network"] = json!("regtest");
    }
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
    fn expanding_a_branch_preserves_the_page_and_respects_privacy() {
        use crate::app::{Privacy, Route};
        let size = (1120., 820.);
        let spec = rune::AppSpec::new("Addresses", size, quiet_app, |app: &App, _| {
            panel(app, &app.tk(), 1120.)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, _| {
            a.prefs.privacy = Privacy::Normal;
            a.prefs.experimental_pro = false;
            a.route = Route("/connections/w".into());
            a.wallets.detail.wallet = "w".into();
            a.wallets.detail.generation = a.book_generation;
            scene(a);
            a.wallets.detail.addresses.input = TextEdit::new("#0");
        });
        let pages = rt
            .state
            .wallets
            .detail
            .addresses
            .pages
            .each_ref()
            .map(|p| p.serial);
        for branch in [1, 0] {
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            assert!(rt.find("wa-expand-0").is_some() && rt.find("wa-expand-1").is_some());
            rt.click(&format!("wa-expand-{branch}"));
            rt.frame(1. / 60.);
            assert!(rt.state.shell.table_expanded);
            assert!(rt.find(&format!("wa-expand-{}", 1 - branch)).is_none());
            assert!(rt.find(&format!("wa-copy-{}-0", pages[branch])).is_some());
            let state = &rt.state.wallets.detail.addresses;
            assert_eq!(state.input.text, "#0");
            assert_eq!(state.pages.each_ref().map(|p| p.serial), pages);
            assert!(rt.state.pending.is_empty());
            if branch == 1 {
                rt.update(|a, tx| {
                    let escape = rune::KeyEvent {
                        key: rune::Key::Escape,
                        mods: Default::default(),
                    };
                    assert!(crate::on_key_app(a, &escape, tx));
                });
            } else {
                rt.update(|a, _| {
                    a.prefs.privacy = Privacy::HideAmounts;
                    assert!(!active(a));
                    clear(a);
                });
                rt.frame(1. / 60.);
                assert!(rt.find("wa-expand-0").is_none());
                assert!(
                    rt.state
                        .wallets
                        .detail
                        .addresses
                        .pages
                        .iter()
                        .all(|p| p.page.is_none())
                );
            }
            assert!(!rt.state.shell.table_expanded);
        }
    }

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
