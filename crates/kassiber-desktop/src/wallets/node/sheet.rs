//! One channel: its liquidity, what it earned and cost, and what the node said about it at the
//! last Refresh.

use rune::{Color, El, Shadow, Tx, col, row, text};

use super::model as m;
use super::overview::bar;
use super::result::{Channel, State};
use super::view::{detail_row, dv, dv_sens, hidden, mono, sens};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::Variant;
use crate::ui::ic;

fn heading(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.tsm(600.0))
        .color(tk.fg)
        .role("heading")
}

/// The right sheet (`sm:max-w-md`, popover fill, `border-l`) under the title bar, over a
/// `bg-background/60 backdrop-blur-xs` overlay.
///
/// `covered`: the node was synced within the chosen period, so its fees are known.
pub fn mount(
    app: &App,
    tk: &Tk,
    ch: &Channel,
    live: Option<&m::Channel>,
    covered: bool,
    layer: &mut Vec<El>,
) {
    let hide = hidden(app);
    let close = |a: &mut App| a.wallets.node.open_channel = None;
    let state = match live {
        Some(live) => m::state_label(&live.state),
        None if ch.state == State::Closed => t("connections:node.channelState.closed"),
        None if ch.state == State::Closing => t("connections:node.channelState.pendingClose"),
        None if ch.connected => t("connections:node.channelState.active"),
        None => t("connections:node.overview.offlineChannel"),
    };
    let mut about = vec![state];
    if ch.by_peer {
        about.push(t("connections:node.result.openedByPeer"));
    }
    if live.is_some_and(|live| live.is_private) {
        about.push(t("connections:node.channelDetail.private"));
    }
    let head = col()
        .w_full()
        .px(tk.r(1.25))
        .pt(tk.r(1.1))
        .pr(tk.r(3.5))
        .gap(tk.r(0.2))
        .child(
            text(ch.name(hide).to_owned())
                .font(tk.tlg(600.0))
                .color(tk.fg)
                .truncate()
                .role("heading"),
        )
        .child(
            text(about.join(" · "))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );

    let section = |heading_text: String, rows: Vec<El>| {
        col()
            .w_full()
            .gap(tk.r(0.625))
            .pt(tk.r(1.1))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .child(heading(tk, &heading_text))
            .children(rows)
    };
    let dr = |key: &str, value: El, copy: Option<String>| {
        let label = t(&format!("connections:node.channelDetail.{key}"));
        detail_row(app, tk, &format!("sheet-{key}"), &label, value, copy)
    };
    let mut body = col().w_full().px(tk.r(1.25)).pb(tk.r(1.5)).gap(tk.r(1.1));
    if let (Some(send), Some(receive)) = (ch.send, ch.receive) {
        let side = |key: &str, msat: i64, ink: Color| {
            col()
                .gap(tk.r(0.1))
                .child(
                    text(t(&format!("connections:node.overview.{key}")))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                )
                .child(sens(
                    m::btc(msat),
                    tk.tbase(600.0).features("'tnum' 1"),
                    ink,
                    hide,
                ))
        };
        body = body.child(
            col()
                .w_full()
                .gap(tk.r(0.6))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(side("canSend", send, tk.fg))
                        .child(side("canReceive", receive, tk.fg).items_end()),
                )
                .child(bar(app, tk, tk.r(0.625), ch)),
        );
    }

    // The same period as the overview's chart.
    let range = app.wallets.node.result.range;
    let fee = |key: &str, value: String, ink: Color| {
        let label = t(&format!("connections:node.result.{key}"));
        let value = sens(value, tk.tsm(400.0).features("'tnum' 1"), ink, hide);
        detail_row(app, tk, &format!("sheet-{key}"), &label, value, None)
    };
    let mut fees = vec![fee("earned", m::btc_signed(ch.fees.earned), tk.fg)];
    for (key, paid) in [
        ("rebalancing", ch.fees.rebalance),
        ("mining", ch.fees.onchain),
    ] {
        if paid != 0 {
            fees.push(fee(key, m::btc_signed(-paid), tk.fg));
        }
    }
    if ch.fees.unknown > 0 && ch.fees.onchain == 0 {
        let unknown = t("connections:node.result.unknownFee");
        fees.push(fee("mining", unknown, tk.warn.text));
    }
    let ink = match ch.fees.result {
        n if n > 0 => m::ink_emerald(tk),
        0 => tk.fg,
        _ => m::ink_red(tk),
    };
    fees.push(fee("result", m::btc_signed(ch.fees.result), ink));
    if !covered {
        fees = vec![super::overview::note(
            tk,
            t("connections:node.result.notCovered"),
        )];
    }
    body = body.child(section(
        format!(
            "{} · {}",
            t("connections:node.result.title"),
            t(&format!("connections:node.result.range.{}", range.key()))
        ),
        fees,
    ));

    let mut facts = vec![
        dr(
            "shortChannelId",
            dv_sens(tk, ch.short.clone(), true, hide),
            Some(ch.short.clone()),
        ),
        dr(
            "size",
            dv_sens(tk, m::btc(ch.size_sat * 1000), false, hide),
            None,
        ),
    ];
    if let Some(at) = &ch.opened_at {
        facts.push(dr("opened", dv(tk, m::short_date(Some(at)), false), None));
    }
    if let Some(live) = live {
        if let Some(at) = &live.closed_at {
            let kind = m::close_kind_label(live.close_kind.as_deref());
            let closed = format!("{} · {kind}", m::short_date(Some(at)));
            facts.push(dr("closed", dv(tk, closed, false), None));
        }
        // Either part may be zero, which the snapshot leaves out.
        if live.fee_rate_ppm.or(live.base_fee_msat).is_some() {
            let value = tr(
                "connections:node.channelDetail.feePolicyValue",
                &[
                    ("rate", &m::count(live.fee_rate_ppm.unwrap_or(0.0))),
                    ("base", &m::count(live.base_fee_msat.unwrap_or(0.0))),
                ],
            );
            facts.push(dr("feePolicy", dv(tk, value, false), None));
        }
        if let Some(n) = live.htlc_count.filter(|n| *n > 0.0) {
            facts.push(dr("inFlightHtlcs", dv(tk, m::count(n), false), None));
        }
        if let Some(key) = &live.peer_pubkey {
            facts.push(dr(
                "publicKey",
                dv_sens(tk, key.clone(), true, hide),
                Some(key.clone()),
            ));
        }
        if let Some(outpoint) = &live.funding_outpoint {
            facts.push(dr("fundingOutpoint", funding(tk, outpoint, hide), None));
        }
    }
    body = body.child(section(t("connections:node.channelDetail.channel"), facts));

    let win_w = if app.shell.window_w > 0.0 {
        app.shell.window_w
    } else {
        1440.0
    };
    let width = (win_w - tk.r(3.0)).min(if win_w >= 640.0 { tk.r(28.0) } else { f32::MAX });
    // The shared ghost close, centred where the sheet's 1 rem X sat.
    let close_btn = crate::ui::button::icon_button(
        tk,
        "node-sheet-close",
        Variant::Ghost,
        tk.r(1.75),
        &I::X,
        tk.r(1.0),
        t("common:actions.close"),
    )
    .absolute(width - tk.r(2.375) - 1.0, tk.r(0.625))
    .on_press(close);
    let rim = if tk.dark {
        Color::WHITE.alpha(0.06)
    } else {
        Color::BLACK.alpha(0.04)
    };
    let panel = col()
        .key("node-channel-sheet")
        .role("dialog")
        .label(ch.name(hide).to_owned())
        .w(width)
        .fill(tk.popover)
        .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
        .border_layout()
        .box_shadow(Shadow {
            y: 10.0,
            blur: 15.0,
            spread: -3.0,
            color: Color::BLACK.alpha(0.05),
            ..Default::default()
        })
        .box_shadow(Shadow {
            y: if tk.dark { -1.0 } else { 1.0 },
            color: rim,
            inset: true,
            ..Default::default()
        })
        .transition(crate::shell::sheet_enter(tk))
        .modal(true, close)
        .child(
            col()
                .key("node-sheet-scroll")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(col().w_full().gap(tk.r(1.0)).child(head).child(body)),
        )
        .child(close_btn);
    layer.push(
        crate::shell::sheet_backdrop(tk, "node-sheet-overlay")
            .on_press(close)
            .a11y_hidden(),
    );
    // Its own layer root, pinned right below the title bar, so it slides in and out itself.
    layer.push(panel.pin(
        None,
        Some(crate::shell::window_top_inset()),
        Some(0.0),
        Some(0.0),
    ));
}

/// The funding output, with the transaction in a block explorer. Opens the system browser on
/// press: a user action.
fn funding(tk: &Tk, outpoint: &str, hide: bool) -> El {
    let mut value = row().grow(1.0).gap(tk.r(0.25)).center_y().min_w(0.0).child(
        sens(outpoint, mono(tk, 0.75, 1.0, 400.0), tk.fg, hide)
            .truncate()
            .grow(1.0)
            .min_w(0.0),
    );
    if let Some(href) = m::explorer_href(Some(outpoint)) {
        let label = t("connections:node.channelDetail.openFundingTx");
        value = value.child(
            row()
                .key("node-sheet-explorer")
                .role("link")
                .label(label.clone())
                .help(label)
                .focusable(true)
                .on_press(move |_: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url(&href);
                })
                .child(ic(&I::EXTERNAL_LINK, tk.r(0.75), tk.muted_fg)),
        );
    }
    value
}
