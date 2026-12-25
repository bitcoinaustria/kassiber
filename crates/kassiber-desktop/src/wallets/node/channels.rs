//! The Channels tab: every channel the node had, with what it can move now and what it earned
//! and cost in the chosen period.

use rune::{Color, Cx, El, col, el, text};

use super::model as m;
use super::overview::bar;
use super::result::{Channel, Fees, Report, State};
use super::view::{ColSpec, scroll_table, sens, thead, trow};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::wallets::detail::ui::card;

const COLS: [ColSpec; 7] = [
    ColSpec::new(2.0, false),
    ColSpec::new(2.2, false),
    ColSpec::new(1.0, true),
    ColSpec::new(1.0, true),
    ColSpec::new(1.0, true),
    ColSpec::new(1.1, true),
    ColSpec::new(1.0, true),
];

/// An amount as it reads in a column, and nothing where nothing was earned or paid.
fn paid(msat: i64) -> String {
    match msat {
        0 => "–".into(),
        _ => m::btc_signed(msat),
    }
}

/// What opening and closing cost, and that a part of it is not known.
fn mining(tk: &Tk, fees: &Fees, hide: bool) -> El {
    let num = |value: String, ink: Color| sens(value, crate::ui::table::num_style(tk), ink, hide);
    let unknown = || t("connections:node.result.unknownFee");
    match (fees.onchain, fees.unknown) {
        (paid_fees, 0) => num(paid(-paid_fees), tk.muted_fg),
        (0, _) => num(unknown(), tk.warn.text),
        (paid_fees, _) => col()
            .items_end()
            .child(num(paid(-paid_fees), tk.muted_fg))
            .child(
                text(format!("+ {}", unknown()))
                    .font(tk.txs(400.0))
                    .color(tk.warn.text),
            ),
    }
}

/// The best result first, the closed channels after the open ones; then what no single
/// channel explains.
pub fn table(app: &App, cx: &Cx<App>, tk: &Tk, report: &Report) -> El {
    let hide = app.prefs.hide_sensitive();
    let labels = [
        "channel",
        "liquidity",
        "size",
        "earned",
        "rebalancing",
        "mining",
        "result",
    ]
    .map(|k| t(&format!("connections:node.result.{k}")));
    let mut table = col()
        .w_full()
        .role("table")
        .child(thead(tk, &COLS, &labels));
    let (open, closed): (Vec<&Channel>, Vec<&Channel>) =
        (report.channels.iter()).partition(|c| c.state != State::Closed);
    let rest = report.other.any();
    let n = open.len() + closed.len() + usize::from(rest);
    if n == 0 {
        table = table.child(crate::ui::table::empty_text(
            tk,
            t("connections:node.channels.empty"),
        ));
    }
    let num = |value: String, ink: Color| sens(value, crate::ui::table::num_style(tk), ink, hide);
    let row = |name: El, liquidity: El, size: El, fees: &Fees, last: bool| {
        let ink = match fees.result {
            0 => tk.muted_fg,
            n if n > 0 => m::ink_emerald(tk),
            _ => m::ink_red(tk),
        };
        let cells = vec![
            name,
            liquidity,
            size,
            num(
                paid(fees.earned),
                if fees.earned == 0 { tk.muted_fg } else { tk.fg },
            ),
            num(paid(-fees.rebalance), tk.muted_fg),
            mining(tk, fees, hide),
            num(paid(fees.result), ink),
        ];
        trow(tk, &COLS, cells, last)
    };
    for (i, ch) in open.into_iter().chain(closed).enumerate() {
        let id = ch.id.clone();
        table = table.child(
            row(
                name(tk, ch, hide),
                liquidity(app, tk, ch),
                num(m::btc(ch.size_sat * 1000), tk.muted_fg),
                &ch.fees,
                i + 1 == n,
            )
            .key(format!("node-channel-row-{}", ch.id))
            .hover(tk.row_hover)
            .on_press(move |a: &mut App| a.wallets.node.open_channel = Some(id.clone())),
        );
    }
    if rest {
        let label = text(t("connections:node.result.unattributed"))
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .wrap();
        table = table.child(row(label, el(), el(), &report.other, true));
    }
    card(tk).child(scroll_table(
        cx,
        tk,
        "node-channels-table",
        t("connections:node.channels.title"),
        tk.r(66.0),
        table,
    ))
}

fn liquidity(app: &App, tk: &Tk, ch: &Channel) -> El {
    let hide = app.prefs.hide_sensitive();
    let (Some(send), Some(receive)) = (ch.send, ch.receive) else {
        return text("–").font(tk.tsm(400.0)).color(tk.muted_fg);
    };
    let style = tk.txs(400.0).features("'tnum' 1");
    let amount = |msat: i64, ink: Color| sens(m::btc(msat), style, ink, hide);
    col()
        .w_full()
        .pt(tk.r(0.375))
        .pr(tk.r(1.0))
        .gap(tk.r(0.375))
        .child(bar(app, tk, tk.r(0.5), ch))
        .child(
            rune::row()
                .w_full()
                .justify_between()
                .child(amount(send, tk.fg))
                .child(amount(receive, tk.muted_fg)),
        )
}

fn name(tk: &Tk, ch: &Channel, hide: bool) -> El {
    let mut about = Vec::new();
    if ch.peer.is_some() && !hide {
        about.push(ch.short.clone());
    }
    if let Some(at) = &ch.opened_at {
        about.push(tr(
            "connections:node.result.since",
            &[("date", &crate::wallets::detail::hero::month_year(at))],
        ));
    }
    if ch.by_peer {
        about.push(t("connections:node.result.openedByPeer"));
    }
    match ch.state {
        State::Closed => about.push(t("connections:node.channelState.closed")),
        State::Closing => about.push(t("connections:node.channelState.pendingClose")),
        State::Open if !ch.connected => {
            about.push(t("connections:node.overview.offlineChannel"));
        }
        State::Open => {}
    }
    let id = ch.id.clone();
    col()
        .key(format!("node-channel-{}", ch.id))
        .min_w(0.0)
        .radius(tk.r(0.375))
        .role("button")
        .label(tr(
            "connections:node.channels.openDetail",
            &[("peer", ch.name(hide))],
        ))
        .focusable(true)
        .on_press(move |a: &mut App| a.wallets.node.open_channel = Some(id.clone()))
        .child(
            text(ch.name(hide).to_owned())
                .font(tk.tsm(500.0))
                .color(if ch.state == State::Open {
                    tk.fg
                } else {
                    tk.muted_fg
                })
                .truncate(),
        )
        .child(
            text(about.join(" · "))
                .font(tk.txs(400.0).features("'tnum' 1"))
                .color(tk.muted_fg)
                .truncate(),
        )
}
