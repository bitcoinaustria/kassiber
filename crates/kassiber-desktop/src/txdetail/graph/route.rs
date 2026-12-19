//! The route in the transaction summary or graph: how this transaction is tied to another of the
//! owner's wallets, read from the graph read's `swapRoute`
//! (`crates/journals/src/transaction_graph.rs::swap_route`). Wallets read in payment order.
//! Hover the pixel link for provenance and fees. Other links keep their own caption.
//!
//! * **One transaction** (both legs carry the same txid and asset): a move the chain itself
//!   shows. From → To with the amount once, the network fee and the network. No legs to pick:
//!   both are the same transaction, whose graph is below.
//! * **Swap** (`routeKind` swap: a different asset or network, e.g. a peg-out): the sent and
//!   the received leg, each its own transaction, the time between, the swap type and the
//!   recorded swap fee.
//! * **Linked across transactions** (same asset, different txids): two transactions joined
//!   by a link, with a dashed node between them because nothing in this book connects them
//!   (a wallet that isn't connected, an exchange), the time between and the difference.
//!
//! Every route says who made the link: the owner (manual, bulk or rule; a custody assertion,
//! said so behind its info mark) or journal processing from wallet or chain evidence (its
//! reason). When both legs are real transactions, the wallets pick whose graph is drawn below.

use rune::{Color, El, col, row, text};
use rune_kit::Placement;
use serde_json::Value;

use super::Ctx;
use super::data::{Leg, LegKey, SwapRoute};
use super::model::{self, RouteKind};
use super::route_strings as S;
use crate::app::App;
use crate::custody::model::{Rail, lineage_evidence_key, move_type, rail_for_leg};
use crate::format;
use crate::i18n::{has, t, tr};
use crate::icons as I;
use crate::ui::table::{LEAD, rail_logo};
use crate::ui::{ic, sensitive};

/// ASCII arrows in daemon text ("Swap LBTC -> BTC") drawn as the arrow glyph.
pub fn arrows(s: &str) -> String {
    s.replace(" -> ", " → ").replace(" => ", " → ")
}

/// Which of the three shapes a route is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    /// Both legs are one on-chain transaction (same txid, same asset).
    SameTransaction,
    /// A different asset or network on each side, two transactions.
    Swap,
    /// The same asset in two different transactions, joined by a link.
    Linked,
}

fn norm(s: Option<&str>) -> String {
    s.unwrap_or("").trim().to_lowercase()
}

pub fn case(r: &SwapRoute) -> Case {
    if model::route_kind(r) == RouteKind::Swap {
        return Case::Swap;
    }
    let (a, b) = (
        norm(r.out_leg.txid.as_deref()),
        norm(r.in_leg.txid.as_deref()),
    );
    let same_asset = norm(r.out_leg.asset.as_deref()) == norm(r.in_leg.asset.as_deref());
    if !a.is_empty() && a == b && same_asset {
        Case::SameTransaction
    } else {
        Case::Linked
    }
}

/// Whether the owner made this link (by hand, with the bulk exact suggestions or by a rule).
pub fn owner_made(r: &SwapRoute) -> bool {
    matches!(
        r.pair_source.as_deref(),
        Some("manual" | "bulk_exact" | "bulk_selected" | "rule_auto")
    )
}

/// Who linked it and when: the Transfers page's own "How it was linked" sentences.
fn provenance(r: &SwapRoute) -> String {
    let date = crate::custody::link_model::date_part(r.created_at.as_deref());
    match r.pair_source.as_deref() {
        Some("manual") => tr("review:transfersPage.unlink.howYou", &[("date", &date)]),
        Some("bulk_exact" | "bulk_selected") => {
            tr("review:transfersPage.unlink.howBulk", &[("date", &date)])
        }
        Some("rule_auto") => tr("review:transfersPage.unlink.howRule", &[("date", &date)]),
        _ => {
            let reason = t(lineage_evidence_key(r.kind.as_deref().unwrap_or(""), ""));
            tr(
                "review:transfersPage.unlink.howAutomatic",
                &[("reason", &reason)],
            )
        }
    }
}

fn rail(leg: &Leg) -> Rail {
    rail_for_leg(leg.asset.as_deref(), leg.wallet.kind.as_deref())
}

fn rail_logo_of(c: &Ctx, rail: Rail) -> crate::logos::RailLogo {
    let _ = c;
    match rail {
        Rail::Onchain => crate::logos::RailLogo::Onchain,
        Rail::Lightning => crate::logos::RailLogo::Lightning,
        Rail::Liquid => crate::logos::RailLogo::Liquid,
    }
}

/// The leg's network as the card names it (`Liquid`, `Bitcoin`, else its rail).
fn network(leg: &Leg) -> String {
    leg.network
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| t(&format!("review:transfersPage.rail.{}", rail(leg).key())))
}

pub(super) fn wallet(leg: &Leg) -> String {
    leg.wallet
        .label
        .clone()
        .filter(|w| !w.trim().is_empty())
        .unwrap_or_else(|| t("transactions:graph.swapRouteUnknownLeg"))
}

fn btc(v: f64) -> String {
    format::btc(v, 8, false)
}

/// Whether an asset is bitcoin (on any network), so its amount takes the ₿ sign.
fn is_bitcoin(asset: Option<&str>) -> bool {
    matches!(norm(asset).as_str(), "" | "btc" | "lbtc" | "l-btc")
}

/// A leg pill's amount: `₿ 0.042` for bitcoin, the bare number for another asset (its code
/// follows).
fn amount_text(v: f64, asset: Option<&str>) -> String {
    if is_bitcoin(asset) {
        btc(v)
    } else {
        btc(v).trim_start_matches("₿ ").to_owned()
    }
}

/// A txid (64 hex) shortened as the Transactions table does, else None.
fn txid(leg: &Leg) -> Option<String> {
    leg.txid
        .clone()
        .filter(|x| x.len() == 64 && x.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|x| format::compact_id(&x))
}

fn seconds_between(r: &SwapRoute) -> Option<f64> {
    let a = format::parse_ts(r.out_leg.occurred_at.as_deref()?)?;
    let b = format::parse_ts(r.in_leg.occurred_at.as_deref()?)?;
    Some(b - a)
}

/// "From → To" in `avail` points: one line when both names fit, else the two stacked, the
/// second after a corner arrow (the Transfers table's route stack), each name then cut keeping
/// the end that tells wallets apart, the whole name on hover. It never runs past its box.
#[allow(clippy::too_many_arguments)]
pub fn pair_names(
    from: &str,
    to: &str,
    style: rune::TextStyle,
    color: Color,
    arrow: f32,
    gap: f32,
    hidden: bool,
    avail: f32,
) -> El {
    let measure = |s: &str| rune::text::measure(s, &[], style, None).0.ceil();
    let (wf, wt) = (measure(from), measure(to));
    let fit = |s: &str, w: f32| {
        crate::custody::kit::wallet_name_fit(s, style, color, hidden, w.max(style.size * 2.5))
    };
    let label = if hidden {
        t("common:state.hidden")
    } else {
        format!("{from} → {to}")
    };
    if wf + wt + arrow + 2.0 * gap <= avail {
        return row()
            .min_w(0.0)
            .gap(gap)
            .center_y()
            .label(label)
            .child(fit(from, wf))
            .child(ic(&I::ARROW_RIGHT, arrow, color.alpha(0.8)).a11y_hidden())
            .child(fit(to, wt));
    }
    col()
        .w_full()
        .min_w(0.0)
        .label(label)
        .child(row().w_full().min_w(0.0).child(fit(from, avail)))
        .child(
            row()
                .w_full()
                .min_w(0.0)
                .gap(gap)
                .center_y()
                .child(ic(&I::CORNER_DOWN_RIGHT, arrow, color.alpha(0.8)).a11y_hidden())
                .child(fit(to, avail - arrow - gap)),
        )
}

/// The 1.5 rem leading slot with the rail's logo; an exchange account's building instead.
fn lead(c: &Ctx, leg: &Leg) -> El {
    let tk = c.tk;
    let slot = row().size(tk.r(LEAD), tk.r(LEAD)).center();
    if model::is_exchange(leg.wallet.kind.as_deref()) {
        return slot.child(ic(&I::BUILDING_2, tk.r(1.0), tk.muted_fg).a11y_hidden());
    }
    slot.child(rail_logo(
        c.app,
        tk,
        rail_logo_of(c, rail(leg)),
        &network(leg),
    ))
}

fn fee_percent(fee: f64, base: Option<f64>) -> Option<String> {
    let b = base.filter(|b| *b != 0.0)?;
    let pct = fee.abs() / b.abs() * 100.0;
    let prec = if pct < 0.1 {
        3
    } else if pct < 1.0 {
        2
    } else {
        1
    };
    Some(format!("{pct:.prec$}%"))
}

/// The swap's recorded fee as a pill that flips between the amount and its share of the send.
/// Stays its own control: a value that reads at the size of the text around it and blurs in the
/// privacy modes; it takes the soft button fill.
/// The swap's fee as a share of what left, with the amount.
fn fee_text(c: &Ctx, r: &SwapRoute) -> Option<String> {
    let fee = r.swap_fee_btc?;
    let base = r
        .out_full_amount_btc
        .or(r.out_amount_btc)
        .or(r.out_leg.amount_btc);
    let shown = if c.hide {
        t("transactions:graph.hidden")
    } else {
        match fee_percent(fee, base) {
            Some(rel) => format!("{rel} ({})", btc(fee)),
            None => btc(fee),
        }
    };
    Some(tr("transactions:graph.swapRouteFee", &[("fee", &shown)]))
}

fn policy_label(r: &SwapRoute) -> Option<String> {
    let p = r.policy.as_deref()?;
    let key = format!("transactions:graph.policy.{p}");
    Some(if has(&key) { t(&key) } else { p.to_owned() })
}

/// The pair id Unlink removes: the record's own pair (as the Linked tab's Unpair), else the
/// route's.
fn pair_id(record: &Value, r: &SwapRoute) -> Option<String> {
    record["pair"]["id"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| r.id.clone())
        .filter(|x| !x.is_empty())
}

/// Unlink is offered where the Linked tab offers Unpair, and only for a link the owner made
/// (an automatic link is undone on the Transfers page, with its own preview).
fn can_unlink(app: &App, record: &Value, r: &SwapRoute) -> bool {
    if !owner_made(r) || c_busy(app) {
        return false;
    }
    crate::txdetail::host_loans(app)
        || crate::txdetail::review_host(app).is_some()
            && crate::review::sheet_can_unpair(app, record)
}

fn c_busy(app: &App) -> bool {
    app.detail.open.as_ref().is_some_and(|o| o.busy.unpair)
}

fn close_menu(a: &mut App) {
    a.graph.route_menu = false;
}

/// The ⋯ trigger and, while open, its menu.
fn menu(c: &Ctx, record: &Value, r: &SwapRoute, from: &str, to: &str, layer: &mut Vec<El>) -> El {
    let tk = c.tk;
    let anchor = format!("graph-route-menu{}", c.sfx);
    let open = c.app.graph.route_menu && c.sfx.is_empty();
    let route_name = format!("{from} → {to}");
    let label = tr(
        "review:transfersPage.linked.actions.label",
        &[("route", &route_name)],
    );
    let trigger = crate::ui::button::icon_button(
        tk,
        anchor.clone(),
        crate::ui::button::Variant::Ghost,
        tk.r(1.75),
        &I::ELLIPSIS,
        tk.r(1.0),
        label,
    )
    .expanded(open)
    .on_press(|a: &mut App| a.graph.route_menu = !a.graph.route_menu);
    if open && let Some(pid) = pair_id(record, r) {
        let entries = vec![crate::custody::kit::Entry::item(
            "graph-route-unlink",
            Some(&I::UNLINK),
            t("review:swap.paired.unpair"),
            move |a: &mut App| crate::txdetail::actions::unpair(a, &pid),
        )];
        crate::custody::kit::menu(
            tk,
            layer,
            &format!("{anchor}-content"),
            &anchor,
            Placement::BottomEnd,
            None,
            entries,
            close_menu,
        );
    }
    trigger
}

/// A wallet name as assistive technology reads it: masked while sensitive values are hidden,
/// as `sensitive()` masks its label.
fn shown_name(c: &Ctx, name: &str) -> String {
    if c.hide {
        crate::i18n::t("transactions:graph.hidden")
    } else {
        name.to_owned()
    }
}

/// An exchange summary has one chain graph and no selectable side.
fn leg_pill(
    c: &Ctx,
    key: String,
    label: &str,
    leg: &Leg,
    amount: Option<f64>,
    max_name: f32,
) -> El {
    let tk = c.tk;
    let help = leg_help(c, label, leg, false);
    let h = tk.r(2.0);
    let mut p = row()
        .key(key)
        .min_w(0.0)
        .shrink()
        .h(h)
        .pl(tk.r(0.25))
        .pr(tk.r(0.75))
        .gap(tk.r(0.375))
        .center_y()
        .radius(h / 2.0)
        .label(format!("{label}: {}", shown_name(c, &wallet(leg))))
        .help(help)
        .child(lead(c, leg))
        .child(crate::custody::kit::wallet_name_fit(
            &wallet(leg),
            tk.tsm(500.0),
            tk.fg,
            c.hide,
            max_name,
        ));
    if let Some(a) = amount {
        p = p.child(
            sensitive(
                amount_text(a, leg.asset.as_deref()),
                tk.tsm(600.0).features("'tnum' 1"),
                tk.fg,
                c.hide,
            )
            .single_line(),
        );
    }
    if !is_bitcoin(leg.asset.as_deref())
        && let Some(asset) = &leg.asset
    {
        p = p.child(
            text(asset.clone())
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .single_line(),
        );
    }
    p.border(1.0, tk.border)
}

fn route_amount(value: f64, asset: Option<&str>) -> String {
    match asset.map(str::trim).filter(|s| !s.is_empty()) {
        Some(code) => format!("{:.8} {code}", value.abs()),
        None => btc(value),
    }
}

fn leg_help(c: &Ctx, label: &str, leg: &Leg, switch: bool) -> String {
    let mut about = vec![format!("{label} · {}", network(leg))];
    if let Some(d) = leg.occurred_at.as_deref().filter(|d| !d.is_empty()) {
        about.push(crate::custody::link_model::date_time(Some(d)));
    }
    if let Some(x) = txid(leg).filter(|_| !c.hide) {
        about.push(x);
    }
    let mut help = about.join(" · ");
    if switch {
        help = format!("{help}\n{}", S::show_graph());
    }
    help
}

/// The wallet identifies the graph. The amount belongs to this leg only.
fn route_leg(c: &Ctx, side: LegKey, leg: &Leg, amount: Option<f64>, selected: Option<bool>) -> El {
    let tk = c.tk;
    let (key, role) = match side {
        LegKey::Out => ("out", t("review:transfersPage.leg.sent")),
        LegKey::In => ("in", t("review:transfersPage.leg.received")),
    };
    let name = shown_name(c, &wallet(leg));
    let mut info = col()
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.125))
        .child(sensitive(name.clone(), tk.tsm(500.), tk.fg, c.hide).truncate_middle());
    if let Some(a) = amount {
        info = info.child(
            sensitive(
                route_amount(a, leg.asset.as_deref()),
                tk.txs(400.).features("'tnum' 1"),
                tk.muted_fg,
                c.hide,
            )
            .wrap(),
        );
    }
    let mut option = row()
        .key(format!("graph-route-{key}{}", c.sfx))
        .center_y()
        .min_w(0.)
        .px(tk.r(0.625))
        .py(tk.r(0.5))
        .gap(tk.r(0.5))
        .radius(tk.r(0.5))
        .label(format!("{role}: {name}"))
        .help(leg_help(c, &role, leg, selected == Some(false)))
        .child(lead(c, leg))
        .child(info);
    if let Some(active) = selected {
        option = option
            .role("radio")
            .focusable(true)
            .checked(active)
            .focus_selected(active)
            .hover(tk.fg.alpha(0.06));
        if active {
            option = option
                .fill(crate::ui::button::soft_fill(tk))
                .child(ic(&I::CHECK, tk.r(0.875), tk.fg).a11y_hidden());
        }
    }
    option
}

/// The book has no recorded intermediate transaction between these linked sides.
fn gap_marker(c: &Ctx) -> El {
    let tk = c.tk;
    row()
        .key(format!("graph-route-gap{}", c.sfx))
        .size(tk.r(1.25), tk.r(1.25))
        .center()
        .role("img")
        .label(S::not_recorded())
        .help(format!("{}\n{}", S::not_recorded(), S::not_recorded_help()))
        .child(ic(&I::CIRCLE_DASHED, tk.r(0.875), tk.muted_fg))
}

/// What a leg pill takes besides its name: padding, border, logo, gaps, amount and asset.
fn pill_fixed(c: &Ctx, amount: Option<f64>, asset: Option<&str>) -> f32 {
    let tk = c.tk;
    let m = |s: &str, style: rune::TextStyle| rune::text::measure(s, &[], style, None).0.ceil();
    let mut w = tk.r(0.25) + tk.r(0.75) + 2.0 + tk.r(LEAD);
    if let Some(a) = amount {
        w += tk.r(0.375) + m(&amount_text(a, asset), tk.tsm(600.0).features("'tnum' 1"));
    }
    if let Some(x) = asset {
        w += tk.r(0.375) + m(x, tk.txs(400.0));
    }
    w + tk.r(0.375)
}

/// How two names `wo`, `wi` share `names` px on one line: each its whole width when both fit.
/// None otherwise: the legs stack, so each name gets a line's width and is cut only when it
/// is longer than that.
fn split_names(names: f32, wo: f32, wi: f32) -> Option<(f32, f32)> {
    (wo + wi <= names).then_some((wo, wi))
}

/// The second line: the kind of link with its icon, and its details behind an info mark (an
/// amber warning mark when one of them needs a look).
fn title_line(
    c: &Ctx,
    glyph: &'static rune::Icon,
    title: String,
    notes: &[String],
    warn: bool,
) -> El {
    let tk = c.tk;
    let mut line = row()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.375))
        .center_y()
        .child(ic(glyph, tk.r(0.75), tk.sky.solid).a11y_hidden())
        .child(
            text(title.clone())
                .font(tk.txs(500.0))
                .color(tk.fg)
                .single_line()
                .truncate()
                .min_w(0.0),
        );
    if !notes.is_empty() {
        let body = notes.join("\n");
        let mark = if warn {
            let (_, fg, _) = crate::ui::table::tone(tk, crate::ui::table::Tone::Warning);
            row()
                .size(tk.r(1.0), tk.r(1.0))
                .center()
                .radius(tk.r(0.375))
                .role("button")
                .label(title)
                .help(body)
                .child(ic(&I::TRIANGLE_ALERT, tk.r(0.75), fg))
        } else {
            crate::txdetail::widgets::hint_named(tk, title, body, tk.muted_fg)
        };
        line = line.child(mark.key(format!("graph-route-details{}", c.sfx)));
    }
    line
}

/// The network colours meet in a short, dithered strip. A single block of
/// pixels lights up towards the selected wallet, independent of payment direction.
fn swap_bridge(c: &Ctx, route: &SwapRoute, stacked: bool, pulse: Option<(LegKey, u8)>) -> El {
    let tk = c.tk;
    let color = |leg: &Leg| match rail(leg) {
        Rail::Onchain => tk.chart_btc,
        Rail::Liquid => rune::color::hex(if tk.dark { "#32ded6" } else { "#008783" }).unwrap(),
        Rail::Lightning => rune::color::hex(if tk.dark { "#bf95ff" } else { "#7944bf" }).unwrap(),
    };
    let colors = [color(&route.out_leg), color(&route.in_leg)];
    let progress = pulse.map_or(0., |(_, frame)| {
        f32::from(frame) / f32::from(super::SWAP_FRAMES - 1)
    });
    let energy = (std::f32::consts::PI * progress).sin().max(0.);
    let reverse = matches!(pulse, Some((LegKey::Out, _)));
    let head = progress * 1.4 - 0.2;
    let pitch = tk.r(if stacked { 0.1875 } else { 0.25 });
    let (length, breadth) = (17. * pitch, 7. * pitch);
    let mut shape = rune::Shape::new();
    for x in 0..17 {
        let u = x as f32 / 16.;
        let travel = if reverse { 1. - u } else { u };
        let light = (-((travel - head) / 0.17).powi(2)).exp() * energy;
        for y in 0i32..7 {
            let row = (y - 3).abs();
            let seed = ((x * 13 + y * 7 + x * y * 3) % 17) as f32 / 17.;
            let base = match row {
                0 => 0.72,
                1 if seed < 0.65 => 0.34,
                _ => 0.,
            };
            let flare = light * (1. - row as f32 * 0.17) * (1. + seed);
            let alpha = (base + flare).min(1.);
            if alpha < 0.09 {
                continue;
            }
            let color = colors[usize::from(u + (seed - 0.5) * 0.3 > 0.5)];
            let ink = color.mix(if tk.dark { Color::WHITE } else { tk.fg }, 0.76 * light);
            let (a, b) = ((x as f32 + 0.5) * pitch, (y as f32 + 0.5) * pitch);
            let (a, b) = if stacked { (b, a) } else { (a, b) };
            let r = pitch * (0.34 + 0.1 * light);
            shape = shape.fill(
                vec![
                    [a - r, b - r],
                    [a + r, b - r],
                    [a + r, b + r],
                    [a - r, b + r],
                ],
                ink.alpha(alpha),
            );
        }
    }
    let (w, h) = if stacked {
        (breadth, length)
    } else {
        (length, breadth)
    };
    rune::canvas(shape).key("graph-swap-bridge").size(w, h)
}

/// Keep the two sides aligned even when their names have very different lengths.
pub fn card(
    c: &Ctx,
    record: &Value,
    r: &SwapRoute,
    leg: Option<LegKey>,
    on_select: impl Fn(&mut App, LegKey) + Clone + 'static,
    layer: &mut Vec<El>,
    width: f32,
) -> El {
    let tk = c.tk;
    let width = if width > 0.0 { width } else { tk.r(28.0) };
    let shape = case(r);
    let (from, to) = (wallet(&r.out_leg), wallet(&r.in_leg));
    // What left the sending wallet (the whole row), what the link carries of it, what arrived.
    let out_full = r
        .out_full_amount_btc
        .or(r.out_amount_btc)
        .or(r.out_leg.amount_btc);
    let out_linked = r.out_amount_btc.or(r.out_leg.amount_btc).or(out_full);
    let in_amount = r.in_leg.amount_btc;
    let selectable = |k: LegKey| !r.leg(k).reference().is_empty();
    let pick = (shape != Case::SameTransaction
        && selectable(LegKey::Out)
        && selectable(LegKey::In))
    .then(|| {
        leg.unwrap_or(match r.current_leg.as_deref() {
            Some("in") => LegKey::In,
            _ => LegKey::Out,
        })
    });

    let option = |key, amount| {
        let p = route_leg(c, key, r.leg(key), amount, pick.map(|k| k == key));
        if pick.is_some() {
            let f = on_select.clone();
            p.on_press(move |a: &mut App| f(a, key))
        } else {
            p
        }
    };
    // One transaction: the amount once, on the receiving side.
    let out_shown = if shape == Case::SameTransaction {
        None
    } else {
        out_full
    };
    let in_shown = if shape == Case::SameTransaction {
        in_amount.or(out_full)
    } else {
        in_amount
    };
    let unlink = can_unlink(c.app, record, r);
    let (glyph, title): (&'static rune::Icon, String) = match (shape, model::route_kind(r)) {
        (Case::SameTransaction, _) => (
            &I::ARROW_RIGHT_LEFT,
            t("review:transfersPage.linked.how.sameTransaction"),
        ),
        (Case::Swap, _) => (&I::ARROW_RIGHT_LEFT, t("transactions:graph.swapRouteTitle")),
        (_, RouteKind::Coinjoin) => (&I::LINK_2, t("transactions:graph.coinjoinRouteTitle")),
        _ if owner_made(r) => (&I::LINK_2, t("transactions:graph.transferRouteTitle")),
        _ => (&I::LINK_2, t("review:transfersPage.details.title")),
    };
    // The details of the link (fee, an unlinked rest, any difference, the time between, the
    // policy, who made it) are behind the info mark after the title, not a line of their own;
    // a part that needs a look turns the mark amber.
    let mut notes: Vec<String> = vec![];
    let mut warn = false;
    let shown = |v: f64, sign: bool| {
        if c.hide {
            t("transactions:graph.hidden")
        } else {
            format::btc(v, 8, sign)
        }
    };
    match shape {
        Case::SameTransaction => {
            if let Some(f) = r.out_leg.fee_btc.filter(|f| *f > 0.0) {
                notes.push(format!(
                    "{} {}",
                    t("transactions:details.networkFee"),
                    shown(f, false)
                ));
            }
            notes.push(network(&r.out_leg));
        }
        Case::Swap => {
            let ty = move_type(r.kind.as_deref(), rail(&r.out_leg), rail(&r.in_leg));
            notes.push(t(&format!("review:transfersPage.type.{ty}")));
            if let Some(f) = fee_text(c, r) {
                notes.push(f);
            }
        }
        Case::Linked => {
            // Never absorbed: a fee the link records, the part of the send it leaves unlinked,
            // and any other difference between what it carries and what arrived.
            if let Some(f) = r.swap_fee_btc.filter(|f| *f != 0.0) {
                notes.push(format!(
                    "{}: {}",
                    t("review:transfersPage.unlink.feeTitle"),
                    shown(f, false)
                ));
            }
            if let (Some(full), Some(linked)) = (out_full, out_linked) {
                let left = full - linked;
                if left > 0.5e-8 {
                    warn = true;
                    notes.insert(
                        0,
                        tr(
                            "review:transfersPage.linked.rest",
                            &[("left", &shown(left, false))],
                        ),
                    );
                }
            }
            if let (Some(linked), Some(i)) = (out_linked, in_amount) {
                let diff = linked - i - r.swap_fee_btc.unwrap_or(0.0);
                if diff.abs() > 0.5e-8 {
                    notes.push(format!(
                        "{}: {}",
                        t("review:transfersPage.link.differenceTitle"),
                        shown(diff, diff < 0.0)
                    ));
                }
            }
        }
    }
    if shape != Case::SameTransaction
        && let Some(secs) = seconds_between(r).filter(|s| *s > 0.0)
    {
        notes.push(S::later(secs));
    }
    if shape != Case::SameTransaction
        && let Some(p) = policy_label(r)
    {
        notes.push(p);
    }
    notes.push(provenance(r));
    if owner_made(r) {
        notes.push(String::new());
        notes.push(S::owner_caveat());
    }
    let stacked = width < tk.r(if unlink { 27. } else { 25. });
    let mut route = col()
        .key(format!("graph-route{}", c.sfx))
        .w_full()
        .min_w(0.)
        .gap(tk.r(0.5));
    let mut middle = row().center().gap(tk.r(0.25));
    if shape == Case::Swap {
        let bridge = swap_bridge(
            c,
            r,
            stacked,
            super::swap_frame(c.app, record["id"].as_str().unwrap_or_default()),
        );
        middle = middle.child(
            row()
                .center()
                .key(format!("graph-route-details{}", c.sfx))
                .role("img")
                .label(title.clone())
                .help(format!("{title}\n{}", notes.join("\n")))
                .child(bridge.a11y_hidden()),
        );
    } else {
        if shape == Case::Linked {
            middle = middle.child(gap_marker(c));
        }
        route = route.child(title_line(c, glyph, title, &notes, warn));
        middle = middle.child(ic(
            if stacked {
                &I::ARROW_DOWN
            } else {
                &I::ARROW_RIGHT
            },
            tk.r(0.875),
            tk.muted_fg,
        ));
    }
    let out = option(LegKey::Out, out_shown);
    let receipt = option(LegKey::In, in_shown);
    let mut legs = if stacked {
        col()
            .child(out.w_full())
            .child(middle.w_full())
            .child(receipt.w_full())
    } else {
        row()
            .center_y()
            .gap(tk.r(0.25))
            .child(out.w(0.).grow(1.))
            .child(middle)
            .child(receipt.w(0.).grow(1.))
    }
    .key(format!("graph-route-legs{}", c.sfx))
    .max_w(tk.r(41.))
    .min_w(0.)
    .grow(1.);
    if pick.is_some() {
        legs = legs.role("radiogroup").label(S::graph_of()).focus_group();
    }
    let mut line = row().w_full().min_w(0.).gap(tk.r(0.5)).center().child(legs);
    if unlink {
        line = line.child(menu(
            c,
            record,
            r,
            &shown_name(c, &from),
            &shown_name(c, &to),
            layer,
        ));
    }
    route.child(line)
}

/// An exchange deposit or withdrawal (ExchangeTransferSummary.tsx), in the route's two lines:
/// the exchange account and the on-chain wallet as pills, then the direction, the exchange's
/// fee, the blockchain transaction (drawn below) and the exchange's reference.
pub fn exchange_card(
    c: &Ctx,
    r: &SwapRoute,
    direction: &str,
    exchange_leg: LegKey,
    chain_leg: LegKey,
    width: f32,
) -> El {
    let tk = c.tk;
    let width = if width > 0.0 { width } else { tk.r(28.0) };
    let hidden = t("transactions:graph.hidden");
    let (chain, exchange) = (r.leg(chain_leg), r.leg(exchange_leg));
    let role = |k: LegKey| {
        t(if k == exchange_leg {
            "transactions:exchangeTransfer.account"
        } else {
            "transactions:exchangeTransfer.wallet"
        })
    };
    let asset_of = |l: &Leg| {
        l.asset
            .clone()
            .filter(|a| !a.is_empty() && !is_bitcoin(Some(a)))
    };
    let pill = |k: LegKey, max_name: f32| {
        let l = r.leg(k);
        let side = if k == LegKey::Out { "out" } else { "in" };
        leg_pill(
            c,
            format!("graph-exchange-{side}{}", c.sfx),
            &role(k),
            l,
            l.amount_btc,
            max_name,
        )
    };
    let name_w = |l: &Leg| {
        rune::text::measure(&wallet(l), &[], tk.tsm(500.0), None)
            .0
            .ceil()
    };
    let fixed = |l: &Leg| pill_fixed(c, l.amount_btc, asset_of(l).as_deref());
    let names = width - fixed(&r.out_leg) - fixed(&r.in_leg) - tk.r(1.125) - 2.0 * tk.r(0.375);
    let legs = match split_names(names, name_w(&r.out_leg), name_w(&r.in_leg)) {
        Some((max_out, max_in)) => row()
            .center_y()
            .gap(tk.r(0.375))
            .child(pill(LegKey::Out, max_out))
            .child(ic(&I::ARROW_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden())
            .child(pill(LegKey::In, max_in)),
        None => {
            let corner = tk.r(0.875) + tk.r(0.375);
            let room = |l: &Leg, lead_w: f32| (width - lead_w - fixed(l)).max(tk.r(4.0));
            col()
                .gap(tk.r(0.375))
                .child(
                    row()
                        .min_w(0.0)
                        .child(pill(LegKey::Out, room(&r.out_leg, 0.0))),
                )
                .child(
                    row()
                        .min_w(0.0)
                        .gap(tk.r(0.375))
                        .center_y()
                        .child(ic(&I::CORNER_DOWN_RIGHT, tk.r(0.875), tk.muted_fg).a11y_hidden())
                        .child(pill(LegKey::In, room(&r.in_leg, corner))),
                )
        }
    }
    .key(format!("graph-exchange-legs{}", c.sfx))
    .min_w(0.0)
    .shrink()
    .role("group")
    .label(format!(
        "{} → {}",
        shown_name(c, &wallet(&r.out_leg)),
        shown_name(c, &wallet(&r.in_leg))
    ));

    // The exchange's fee, the blockchain transaction (drawn below) and the exchange's
    // reference are behind the info mark after the title.
    let mut notes: Vec<String> = vec![];
    if let Some(fee) = exchange.fee_btc.filter(|f| f.is_finite() && *f > 0.0) {
        let asset = exchange.asset.clone().unwrap_or_else(|| "BTC".into());
        let v = if c.hide {
            hidden.clone()
        } else {
            format!(
                "{} {asset}",
                format::btc(fee, 8, false).trim_start_matches("₿ ")
            )
        };
        notes.push(format!("{}: {v}", t("transactions:exchangeTransfer.fee")));
    }
    let full_txid = chain
        .txid
        .clone()
        .filter(|x| x.len() == 64 && x.chars().all(|c| c.is_ascii_hexdigit()));
    if let Some(x) = &full_txid {
        let v = if c.hide { hidden.clone() } else { x.clone() };
        notes.push(format!(
            "{} {v}",
            t("transactions:exchangeTransfer.chainRecord")
        ));
    }
    let reference = exchange
        .external_id
        .clone()
        .map(|s| s.trim().to_owned())
        .filter(|s| {
            !s.is_empty() && Some(s.to_lowercase()) != full_txid.as_ref().map(|x| x.to_lowercase())
        });
    if let Some(reference) = reference {
        let v = if c.hide { hidden } else { reference };
        notes.push(format!(
            "{}: {v}",
            t("transactions:exchangeTransfer.reference")
        ));
    }
    let title = t(&format!("transactions:exchangeTransfer.{direction}"));

    // Keyed as the route card: the panel measures the route's width under this key.
    col()
        .key(format!("graph-route{}", c.sfx))
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .child(legs)
        .child(title_line(c, &I::BUILDING_2, title, &notes, false))
}
