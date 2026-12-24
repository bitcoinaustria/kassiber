//! The node page: its header, the tab strip, the node's recent forwards and the Details tab.
//! The first tab is `super::overview`, the channel table `super::channels`, a channel's own
//! sheet `super::sheet`.
//!
//! Breakpoints follow the web's viewport media queries (`sm` 640, `md` 768, `xl` 1280, `2xl`
//! 1536 px of window width).

use rune::{Color, Cx, El, Icon, TextStyle, col, row, text};

use super::Tab;
use super::model::{self as m, Forward, Node};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_busy};
use crate::ui::ic;
use crate::wallets::conn::{Conn, kind_label};
use crate::wallets::detail::ui::{card, strip};

/// Window width (viewport) for the web's media queries.
pub(super) fn vw(app: &App, cx: &Cx<App>) -> f32 {
    cx.layout_size("sh-root")
        .map(|[w, _]| w)
        .filter(|w| *w > 0.0)
        .unwrap_or(if app.shell.window_w > 0.0 {
            app.shell.window_w
        } else {
            1440.0
        })
}

pub(super) fn hidden(app: &App) -> bool {
    app.prefs.hide_sensitive()
}

/// Text the privacy modes blur (`.sensitive`).
pub(super) fn sens(s: impl Into<String>, style: TextStyle, color: Color, hide: bool) -> El {
    crate::ui::sensitive(s, style, color, hide)
}

pub(super) fn mono(tk: &Tk, size_rem: f32, line_rem: f32, w: f32) -> TextStyle {
    TextStyle::new(tk.r(size_rem), w)
        .lh(tk.r(line_rem))
        .mono()
        .features("'tnum' 1")
}

// ---- Buttons ---------------------------------------------------------------------------------

/// The Refresh button (`onSync`, egress on press), a secondary `Sm` button that spins while
/// busy. `wide` keeps the header button as wide as its longest label (Refresh / Refreshing), so
/// the header does not jump.
fn refresh_button(
    tk: &Tk,
    key: &str,
    c: &Conn,
    busy: bool,
    wide: bool,
    a11y: Option<String>,
) -> El {
    let label = if busy {
        t("connections:node.header.refreshing")
    } else {
        t("connections:node.header.refresh")
    };
    let mut b = button_busy(
        tk,
        key,
        Variant::Outline,
        Size::Sm,
        busy,
        Some(&I::REFRESH_CW),
        &label,
        !busy,
    );
    if wide {
        let w = [
            t("connections:node.header.refresh"),
            t("connections:node.header.refreshing"),
        ]
        .iter()
        .map(|s| rune::text::measure(s, &[], tk.tsm(500.0), None).0)
        .fold(0.0f32, f32::max);
        // The `Sm` metrics: px 0.75 with a glyph, the 0.875 rem glyph, gap 0.375, the label.
        b = b.w(w + tk.r(0.875) + tk.r(0.375) + 2.0 * tk.r(0.75) + 2.0);
    }
    if let Some(n) = a11y {
        b = b.label(n);
    }
    let id = c.id.clone();
    if busy {
        b
    } else {
        b.on_press(move |a: &mut App| super::sync(a, &id))
    }
}

/// The Transactions page, filtered to this wallet.
pub(super) fn transactions_route(c: &Conn) -> String {
    let encoded: String = c
        .label
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("/transactions?wallet={encoded}")
}

/// `DetailRow`: `flex items-center gap-3 text-sm`, the label `text-xs font-medium muted`, the
/// value right-aligned and truncated (`font-mono text-xs` when `mono`), a copy button for
/// string values with `copy`.
pub(super) fn detail_row(
    app: &App,
    tk: &Tk,
    key: &str,
    label: &str,
    value: El,
    copy: Option<String>,
) -> El {
    let mut r = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.75))
        .center_y()
        .child(
            text(label.to_owned())
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        )
        .child(row().grow(1.0).min_w(0.0).justify_end().child(value));
    if let Some(v) = copy {
        r = r.child(copy_button(app, tk, key, v));
    }
    r
}

pub(super) fn dv(tk: &Tk, s: impl Into<String>, mono_font: bool) -> El {
    let f = if mono_font {
        mono(tk, 0.75, 1.0, 400.0)
    } else {
        tk.tsm(400.0)
    };
    text(s.into()).font(f).color(tk.fg).truncate()
}

pub(super) fn dv_sens(tk: &Tk, s: impl Into<String>, mono_font: bool, hide: bool) -> El {
    let f = if mono_font {
        mono(tk, 0.75, 1.0, 400.0)
    } else {
        tk.tsm(400.0)
    };
    sens(s, f, tk.fg, hide).truncate()
}

/// `CopyButton` (outline `icon-xs`): `crate::ui::copy_button` keeping its check in
/// `wallets.node.copied`.
fn copy_button(app: &App, tk: &Tk, key: &str, value: String) -> El {
    let k = key.to_owned();
    crate::ui::copy_button(
        tk,
        format!("node-copy-{key}"),
        crate::ui::button::Variant::Outline,
        tk.r(1.75),
        t("chrome:copyButton.copy"),
        crate::ui::copied(&app.wallets.node.copied, key, app.clock),
        value,
        move |a, until| a.wallets.node.copied = Some((k.clone(), until)),
    )
}

/// `ConnectionAssetBadge size="md"` (LND's lightning-labs.svg on its violet tile included).
fn node_badge(app: &App, cx: &Cx<App>, tk: &Tk, c: &Conn) -> El {
    crate::wallets::common::asset_badge(app, cx, tk, c, None, true)
}

// ---- Page ------------------------------------------------------------------------------------

pub fn page(
    app: &App,
    cx: &mut Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    c: &Conn,
    node: Option<Node>,
) -> El {
    let st = &app.wallets.node;
    let busy = st.fetching;
    let sm = vw(app, cx) >= 640.0;
    // The balance checks (local reads; a node's balance warning leads here): a warning or one
    // quiet line above the tabs, every check on the Details tab, and the Add balance dialog.
    fn show_checks(a: &mut App) {
        a.wallets.node.tab = Tab::Details;
    }
    let checks = crate::wallets::checks::notice(app, tk, c, show_checks)
        .or_else(|| crate::wallets::checks::confirmed(app, tk, c, show_checks))
        .map(|r| {
            crate::wallets::detail::ui::card(tk)
                .key("node-checks")
                .child(r)
        });
    crate::wallets::checks::mount(app, tk, layer);
    let mut out = col()
        .key("wallets-node")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
        .child(header(app, cx, tk, c, node.as_ref(), busy, sm));
    if let Some(checks) = checks {
        out = out.child(checks);
    }
    if let Some(e) = &st.error {
        out = out.child(
            text(tr("connections:node.refreshFailed", &[("message", e)]))
                .font(tk.tsm(400.0))
                .color(m::ink_red(tk))
                .wrap(),
        );
    }
    if !st.unread.is_empty() {
        let methods = st.unread.join(", ");
        out = out.child(
            text(tr("connections:node.unread", &[("methods", &methods)]))
                .key("node-unread")
                .role("status")
                .font(tk.tsm(400.0))
                .color(tk.warn.text)
                .wrap(),
        );
    }
    out = out.child(tabs(tk, st.tab));
    let w = cx
        .layout_size("wallets-node")
        .map_or(tk.r(72.0), |[w, _]| w - 2.0 * tk.page_pad());
    let page_h = cx
        .layout_size("app-main")
        .map_or(app.shell.window_h, |[_, h]| h);
    let report = st.result.report.read.ready().and_then(Option::as_ref);
    let content = match st.tab {
        Tab::Overview => super::overview::view(app, tk, c, w, page_h),
        Tab::Channels => {
            let mut body = col().w_full().gap(tk.section_gap());
            body = match report {
                Some(report) => {
                    if !report.covered {
                        body = body.child(super::overview::note(
                            tk,
                            t("connections:node.result.notCovered"),
                        ));
                    }
                    body.child(super::channels::table(app, cx, tk, report))
                }
                None => body.child(super::overview::view(app, tk, c, w, page_h)),
            };
            if let Some(f) = node
                .as_ref()
                .and_then(|n| n.forwards.as_ref())
                .filter(|f| !f.is_empty())
            {
                body = body.child(forwards_card(app, cx, tk, sm, f));
            }
            body
        }
        Tab::Details => details(app, tk, w >= tk.r(60.0), c, node.as_ref()),
    };
    if let Some(ch) = (st.open_channel.as_ref()).and_then(|id| report?.channel(id)) {
        let live = node.as_ref().and_then(|n| n.channel(ch));
        super::sheet::mount(app, tk, ch, live, report.is_some_and(|r| r.covered), layer);
    }
    out.child(content.role("tabpanel").label(tab_label(st.tab)))
}

/// How long ago, in the UI's language.
fn ago(at: &str) -> Option<String> {
    crate::overview::l10n::relative(at, crate::format::now_secs())
}

/// `NodeHeader`.
fn header(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    c: &Conn,
    node: Option<&Node>,
    busy: bool,
    sm: bool,
) -> El {
    let back = crate::ui::button::icon_button(
        tk,
        "node-back",
        Variant::Ghost,
        tk.r(2.0),
        &I::ARROW_LEFT,
        tk.r(1.0),
        t("connections:node.header.backToWallets"),
    )
    .role("link")
    .on_press(|a: &mut App| a.navigate("/connections"));
    let dot = || {
        text("·")
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .a11y_hidden()
    };
    let mut sub = row()
        .mt(tk.r(0.25))
        .gap(tk.r(0.5))
        .center_y()
        .min_w(0.0)
        .child(
            text(kind_label(&c.kind))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate(),
        );
    if let Some(n) = node {
        if !n.alias.is_empty() && n.alias != c.label {
            sub = sub.child(dot()).child(
                text(n.alias.clone())
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .truncate(),
            );
        }
        if !n.network.is_empty() {
            sub = sub.child(dot()).child(
                text(n.network.clone())
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .truncate(),
            );
        }
    }
    if let Some(when) = c.last_sync_at.as_deref().and_then(ago) {
        sub = sub
            .child(dot())
            .child(text(when).font(tk.txs(400.0)).color(tk.muted_fg));
    }
    if c.status != "synced"
        && let Some(p) = crate::wallets::common::status_pill(tk, &c.status, true)
    {
        sub = sub.child(dot()).child(p);
    }
    let title_font = tk.tlg(600.0).lh(tk.r(1.4));
    let mut left = row()
        .min_w(0.0)
        .grow(1.0)
        .gap(tk.r(0.75))
        .center_y()
        .children((!crate::wallets::tree::allowed(app)).then_some(back));
    if sm {
        left = left.child(node_badge(app, cx, tk, c));
    }
    // The title bar already names the node.
    let title = (!crate::wallets::named_in_title(app, c))
        .then(|| crate::wallets::tree::title(tk, c.label.clone(), title_font));
    left = left.child(col().min_w(0.0).children(title).child(sub));
    let refresh_label = if busy {
        t("connections:node.header.refreshing")
    } else {
        t("connections:node.header.refresh")
    };
    let a11y = tr(
        "connections:node.header.refreshAction",
        &[("action", &refresh_label), ("label", &c.label)],
    );
    row()
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .justify_between()
        .child(left)
        .child(refresh_button(
            tk,
            "node-header-refresh",
            c,
            busy,
            true,
            Some(a11y),
        ))
}

fn tab_label(tab: Tab) -> String {
    t(&format!("connections:node.tabs.{}", tab.key()))
}

/// The wallet page's tab strip.
fn tabs(tk: &Tk, current: Tab) -> El {
    let items = Tab::ALL
        .into_iter()
        .map(|tab| {
            let on = tab == current;
            crate::ui::segment(tk, &format!("node-tab-{}", tab.key()), tab_label(tab), on)
                .role("tab")
                .a11y_selected(on)
                .focus_selected(on)
                .on_press(move |a: &mut App| super::open_tab(a, tab))
        })
        .collect();
    col()
        .key("node-tabs")
        .w_full()
        .items_start()
        .role("tablist")
        .label(t("connections:detail.tabs.label"))
        .focus_group()
        .child(crate::ui::segmented(tk, items).role("none"))
}

// ---- Tables ----------------------------------------------------------------------------------

/// A table column: relative width (grow) and alignment.
#[derive(Clone, Copy)]
pub(super) struct ColSpec {
    grow: f32,
    right: bool,
}

impl ColSpec {
    pub(super) const fn new(grow: f32, right: bool) -> Self {
        Self { grow, right }
    }
}

/// shadcn's `Table` container (`overflow-x-auto`) around an auto-layout table: the columns
/// share the card's width, and below `least` (about the cells' least widths) the table keeps
/// that width and scrolls sideways.
pub(super) fn scroll_table(
    cx: &Cx<App>,
    tk: &Tk,
    key: &str,
    label: String,
    least: f32,
    table: El,
) -> El {
    let fallback = cx
        .layout_size("wallets-node")
        .map(|[w, _]| w - 2.0 * tk.page_pad() - 2.0)
        .unwrap_or(least);
    let w = crate::ui::table::width(key, least, fallback);
    crate::ui::table::hscroll(key, label, least, table.w(w))
}

/// The header row: the table kit's band and labels.
/// A cell's left and right inset in rem: the outer ones line up with the cards' content.
fn edges(i: usize, n: usize) -> [f32; 2] {
    [
        if i == 0 { 1.0 } else { 0.5 },
        if i + 1 == n { 1.0 } else { 0.5 },
    ]
}

pub(super) fn thead(tk: &Tk, cols: &[ColSpec], labels: &[String]) -> El {
    let mut r = crate::ui::table::head(tk)
        .h(tk.r(crate::ui::table::HEAD_H))
        .center_y();
    for (i, (c, l)) in cols.iter().zip(labels).enumerate() {
        let [left, right] = edges(i, cols.len());
        let mut cell = row()
            .grow(c.grow)
            .w(0.0)
            .min_w(0.0)
            .pl(tk.r(left))
            .pr(tk.r(right))
            .center_y();
        if c.right {
            cell = cell.justify_end();
        }
        r = r.child(cell.child(crate::ui::table::th_text(tk, l.clone())));
    }
    r
}

/// A body row (the table kit's rule and hover), cells `p-2 align-top`.
pub(super) fn trow(tk: &Tk, cols: &[ColSpec], cells: Vec<El>, last: bool) -> El {
    let mut r = crate::ui::table::tr(tk, last).items_start();
    for (i, (c, e)) in cols.iter().zip(cells).enumerate() {
        let [left, right] = edges(i, cols.len());
        let mut cell = col()
            .grow(c.grow)
            .w(0.0)
            .min_w(0.0)
            .py(tk.r(0.5))
            .pl(tk.r(left))
            .pr(tk.r(right));
        if c.right {
            cell = cell.items_end();
        }
        r = r.child(cell.child(e));
    }
    r.role("row")
}

/// `ForwardsCard`.
fn forwards_card(app: &App, cx: &Cx<App>, tk: &Tk, sm: bool, forwards: &[Forward]) -> El {
    let hide = hidden(app);
    let mut sorted: Vec<&Forward> = forwards.iter().collect();
    sorted.sort_by(|a, b| {
        crate::format::parse_ts(&b.occurred_at)
            .unwrap_or(0.0)
            .total_cmp(&crate::format::parse_ts(&a.occurred_at).unwrap_or(0.0))
    });
    let cols = [
        ColSpec {
            grow: 1.0,
            right: false,
        },
        ColSpec {
            grow: 2.4,
            right: false,
        },
        ColSpec {
            grow: 1.0,
            right: true,
        },
        ColSpec {
            grow: 0.9,
            right: true,
        },
        ColSpec {
            grow: 1.1,
            right: true,
        },
    ];
    let labels = ["time", "route", "amount", "fee", "status"]
        .map(|k| t(&format!("connections:node.forwards.{k}")));
    let small = if sm { tk.txs(400.0) } else { tk.t2xs(400.0) };
    let mut table = col()
        .w_full()
        .role("table")
        .child(thead(tk, &cols, &labels));
    let n = sorted.len();
    for (i, f) in sorted.iter().enumerate() {
        let mut time = col().child(
            text(m::short_date(Some(&f.occurred_at)))
                .font(tk.tsm(400.0))
                .color(tk.fg),
        );
        if let Some(r) = ago(&f.occurred_at) {
            time = time.child(text(r).font(small).color(tk.muted_fg));
        }
        let leg = |glyph: &'static Icon, ink: Color, alias: &str, scid: &Option<String>| {
            let mut r = row()
                .gap(tk.r(0.375))
                .center_y()
                .min_w(0.0)
                .child(ic(glyph, tk.r(0.75), ink))
                .child(
                    text(alias.to_owned())
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .truncate(),
                );
            if let Some(s) = scid {
                r = r.child(sens(
                    s.clone(),
                    mono(tk, 0.694, 1.0, 400.0),
                    tk.muted_fg,
                    hide,
                ));
            }
            r
        };
        let route = col()
            .min_w(0.0)
            .gap(tk.r(0.125))
            .child(leg(
                &I::ARROW_DOWN_RIGHT,
                m::arrow_in(tk),
                &f.in_peer_alias,
                &f.in_short_channel_id,
            ))
            .child(leg(
                &I::ARROW_UP_RIGHT,
                m::arrow_out(tk),
                &f.out_peer_alias,
                &f.out_short_channel_id,
            ));
        let amount = sens(
            m::btc((f.amount_in_msat / 1000.0).round() as i64 * 1000),
            crate::ui::table::num_style(tk),
            tk.fg,
            hide,
        );
        let settled = f.status == "settled";
        let fee = sens(
            if settled && f.fee_msat > 0.0 {
                m::btc_signed(f.fee_msat as i64)
            } else {
                "—".into()
            },
            crate::ui::table::num_style(tk),
            if settled {
                m::ink_emerald(tk)
            } else {
                tk.muted_fg
            },
            hide,
        );
        let glyph: &'static Icon = match f.status.as_str() {
            "settled" => &I::ARROW_DOWN_RIGHT,
            "failed" => &I::CIRCLE_X,
            _ => &I::ARROW_UP_RIGHT,
        };
        let mut status = col().items_end().child(crate::ui::tag(
            tk,
            m::forward_ink(tk, &f.status),
            Some(glyph),
            m::forward_status_label(&f.status),
        ));
        if let Some(r) = &f.failure_reason {
            status = status.child(
                text(r.clone())
                    .font(small)
                    .color(tk.muted_fg)
                    .mt(tk.r(0.125)),
            );
        }
        table = table.child(trow(
            tk,
            &cols,
            vec![time, route, amount, fee, status],
            i + 1 == n,
        ));
    }
    let title = strip(tk).child(
        text(t("connections:node.forwards.title"))
            .font(tk.tsm(500.0))
            .color(tk.fg)
            .role("heading"),
    );
    let table = scroll_table(
        cx,
        tk,
        "node-forwards-table",
        t("connections:node.forwards.title"),
        tk.r(38.0),
        table,
    );
    card(tk).child(title).child(table)
}

/// Who the node is, and where the book stands with it.
fn details(app: &App, tk: &Tk, wide: bool, c: &Conn, n: Option<&Node>) -> El {
    let hide = hidden(app);
    let line = |key: &str, value: El, copy: Option<String>| {
        let label = t(&format!("connections:node.details.{key}"));
        detail_row(app, tk, key, &label, value, copy)
    };
    let block = |title: &str, rows: Vec<El>| {
        card(tk)
            .key(format!("node-details-{title}"))
            .child(
                strip(tk).child(
                    text(t(&format!("connections:node.details.{title}")))
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .role("heading"),
                ),
            )
            .child(
                col()
                    .w_full()
                    .padding(tk.r(1.0))
                    .gap(tk.r(0.75))
                    .children(rows),
            )
    };
    let mut node = Vec::new();
    if let Some(n) = n {
        let key = n.pubkey.clone();
        node.push(line("alias", dv(tk, n.alias.clone(), false), None));
        node.push(line(
            "publicKey",
            dv_sens(tk, key.clone(), true, hide),
            Some(key),
        ));
        node.push(line("network", dv(tk, n.network.clone(), false), None));
        if let Some(version) = &n.implementation_version {
            node.push(line("version", dv(tk, version.clone(), false), None));
        }
        if let Some(height) = n.block_height {
            node.push(line("blockHeight", dv(tk, m::count(height), false), None));
        }
    } else {
        node.push(
            text(t("connections:node.details.notRead"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let at = |at: &Option<String>| dv(tk, m::short_date(at.as_deref()), false);
    let mut book = vec![line("lastRefresh", at(&c.last_sync_at), None)];
    if c.last_transaction_at.is_some() {
        book.push(line("lastTransaction", at(&c.last_transaction_at), None));
    }
    if let Some(n) = c.transaction_count {
        book.push(line("transactions", dv(tk, m::count(n), false), None));
    }
    book.push(line(
        "kassiberId",
        dv(tk, c.id.clone(), true),
        Some(c.id.clone()),
    ));
    // Beside the balance checks, as on a wallet's Details tab.
    let about = col()
        .min_w(0.0)
        .gap(tk.section_gap())
        .child(block("node", node))
        .child(block("book", book));
    let checks = crate::wallets::checks::section(app, tk, c);
    if wide {
        row()
            .w_full()
            .gap(tk.section_gap())
            .items_start()
            .child(about.w(0.0).grow(1.0))
            .child(checks.w(0.0).grow(1.0))
    } else {
        col()
            .w_full()
            .gap(tk.section_gap())
            .child(about.w_full())
            .child(checks)
    }
}
