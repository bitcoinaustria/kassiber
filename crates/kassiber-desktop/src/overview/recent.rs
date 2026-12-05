//! `RecentTransactionsTable.tsx`: the newest transactions, two lines each, as many whole rows as
//! the widget's size holds (three at Medium, up to eight at Large).

use rune::{Color, El, Icon, TextStyle, col, row, text};

use crate::app::{App, Currency};
use crate::format;
use crate::i18n::t;
use crate::icons as I;
use crate::model::{self, Flow, RecentRow, RowTitle, Snapshot, TxStatus};
use crate::theme::Tk;
use crate::ui::oneline::{Cut, revealed_sensitive};
use crate::ui::{hairline, ic, sensitive};

use super::grid::frame::{self, Slot};
use super::grid::model::{Size, WidgetId};

fn h(s: &str) -> Color {
    rune::color::hex(s).expect("hex")
}

/// (fill, ink, ring) of a Tailwind tint chip: `bg-x-50 text-x-700 ring-x-600/20`, dark
/// `bg-x-900/25 text-x-300 ring-x-400/20`.
#[derive(Clone, Copy)]
pub(super) struct Chip {
    pub bg: Color,
    pub fg: Color,
    pub ring: Color,
}

pub(super) fn flow_chip(tk: &Tk, f: Flow) -> Chip {
    let (l50, l700, ring_l, d900, d_alpha, d300, ring_d) = match f {
        Flow::Incoming => (
            "#ecfdf5",
            "#047857",
            h("#059669").alpha(0.20),
            "#064e3b",
            0.25,
            "#6ee7b7",
            h("#34d399").alpha(0.2),
        ),
        Flow::Outgoing => (
            "#fef2f2",
            "#b91c1c",
            h("#dc2626").alpha(0.15),
            "#7f1d1d",
            0.25,
            "#fca5a5",
            h("#f87171").alpha(0.2),
        ),
        Flow::Transfer => (
            "#fafafa",
            "#3f3f46",
            h("#71717a").alpha(0.20),
            "#27272a",
            0.70,
            "#d4d4d8",
            h("#a1a1aa").alpha(0.2),
        ),
        Flow::Swap => (
            "#f0f9ff",
            "#0369a1",
            h("#0284c7").alpha(0.20),
            "#0c4a6e",
            0.25,
            "#7dd3fc",
            h("#38bdf8").alpha(0.2),
        ),
    };
    if tk.dark {
        Chip {
            bg: h(d900).alpha(d_alpha),
            fg: h(d300),
            ring: ring_d,
        }
    } else {
        Chip {
            bg: h(l50),
            fg: h(l700),
            ring: ring_l,
        }
    }
}

/// `statusStyles`.
pub(super) fn status_chip(tk: &Tk, s: TxStatus) -> Chip {
    let (l50, l700, ring_l, d900, d400) = match s {
        TxStatus::Confirmed => (
            "#ecfdf5",
            "#047857",
            h("#059669").alpha(0.2),
            "#064e3b",
            "#34d399",
        ),
        TxStatus::Pending => (
            "#fffbeb",
            "#b45309",
            h("#d97706").alpha(0.2),
            "#78350f",
            "#fbbf24",
        ),
        TxStatus::Review => (
            "#eff6ff",
            "#1d4ed8",
            h("#1d4ed8").alpha(0.1),
            "#1e3a8a",
            "#60a5fa",
        ),
        TxStatus::Failed => (
            "#fef2f2",
            "#b91c1c",
            h("#dc2626").alpha(0.1),
            "#7f1d1d",
            "#f87171",
        ),
    };
    if tk.dark {
        Chip {
            bg: h(d900).alpha(0.3),
            fg: h(d400),
            ring: h(d400).alpha(0.2),
        }
    } else {
        Chip {
            bg: h(l50),
            fg: h(l700),
            ring: ring_l,
        }
    }
}

pub(super) fn flow_icon(f: Flow) -> &'static Icon {
    match f {
        Flow::Incoming => &I::ARROW_DOWN_RIGHT,
        Flow::Outgoing => &I::ARROW_UP_RIGHT,
        Flow::Transfer | Flow::Swap => &I::ARROW_LEFT_RIGHT,
    }
}

/// The amount ink: emerald in, red out, muted otherwise.
pub(super) fn amount_ink(tk: &Tk, f: Flow) -> Color {
    match (f, tk.dark) {
        (Flow::Incoming, false) => h("#047857"),
        (Flow::Incoming, true) => h("#6ee7b7"),
        (Flow::Outgoing, false) => h("#b91c1c"),
        (Flow::Outgoing, true) => h("#fca5a5"),
        _ => tk.muted_fg,
    }
}

/// The primary and secondary amount of a row in the current display currency.
pub(super) fn amounts(app: &App, s: &Snapshot, r: &RecentRow) -> (String, String) {
    let cur = r.fiat_currency.clone().unwrap_or_else(|| s.fiat_currency());
    match app.prefs.currency {
        Currency::Btc => (
            format::btc(r.amount_btc, 8, true),
            r.amount_fiat
                .map(|v| format::fiat(v.abs(), &cur))
                .unwrap_or_else(|| t("common:state.unpriced")),
        ),
        Currency::Fiat => (
            r.amount_fiat
                .map(|v| format::signed_fiat(v, &cur))
                .unwrap_or_else(|| t("common:state.unpriced")),
            format::btc(r.amount_btc, 8, false),
        ),
    }
}

fn row_el(app: &App, tk: &Tk, s: &Snapshot, r: &RecentRow, i: usize, slot: &Slot) -> El {
    let hide = app.prefs.hide_sensitive();
    let chip = flow_chip(tk, r.flow);
    let counterparty = counterparty_label(r);
    let type_label = super::l10n::type_label(&r.type_label, r.flow);
    // `leading-tight` (1.25) on both columns: 13 px lines are 16.25 pt, `text-2xs` 12.49 pt.
    let small = TextStyle::new(tk.r(0.694), 400.0).lh(tk.r(0.694) * 1.25);
    let line1 = TextStyle::new(13.0, 500.0).lh(13.0 * 1.25);
    let mut meta = row()
        .min_w(0.0)
        .mt(tk.r(0.125))
        .gap(tk.r(0.375))
        .center_y()
        .child(
            text(r.date.clone())
                .font(small.features("'tnum' 1"))
                .color(tk.muted_fg),
        )
        .child(text("·").font(small).color(tk.muted_fg))
        .child(
            text(if r.extra_tags > 0 {
                format!("{type_label} +{}", r.extra_tags)
            } else {
                type_label.clone()
            })
            .font(small)
            .color(tk.muted_fg)
            .truncate()
            .min_w(0.0),
        );
    if r.status != TxStatus::Confirmed {
        let sc = status_chip(tk, r.status);
        meta = meta.child(
            row().child(
                text(super::l10n::status(r.status))
                    .font(TextStyle {
                        weight: 500.0,
                        ..small
                    })
                    .color(sc.fg),
            ),
        );
    }
    let (primary, secondary) = amounts(app, s, r);
    let toggle_label = t(if app.prefs.currency == Currency::Btc {
        "chrome:currencyToggleText.showFiat"
    } else {
        "chrome:currencyToggleText.showBitcoin"
    });
    // CurrencyToggleText: the amount names the control; the switch is its description/title.
    let amount = sensitive(
        primary.clone(),
        TextStyle::new(13.0, 600.0)
            .lh(13.0 * 1.25)
            .features("'tnum' 1"),
        amount_ink(tk, r.flow),
        hide,
    )
    .key(slot.key(format!("recent-amount-{}", r.id)))
    .role("button")
    // Blurred, not masked: the name stays the amount, as the web's span text does.
    .label(primary)
    .description(toggle_label.clone())
    .help(toggle_label)
    .focusable(true);
    let amount = super::grid::press(amount, WidgetId::Recent, slot.pv, |a| {
        a.prefs.currency = if a.prefs.currency == Currency::Btc {
            Currency::Fiat
        } else {
            Currency::Btc
        };
    });
    let href = format!("/transactions?tx={}", r.id);
    // The rows share the slot's height; the tile's padding is their inset.
    let line = row()
        .key(slot.key(format!("recent-row-{i}")))
        .w_full()
        .min_w(0.0)
        .grow(1.0)
        .h(0.0)
        .gap(tk.r(0.625))
        .center_y()
        .role("link")
        .label(format!("{counterparty} {}", r.date))
        .focusable(true)
        .focus_ring(2.0, 2.0, tk.ring);
    super::grid::press(line, WidgetId::Recent, slot.pv, move |a| a.navigate(&href))
        .child(
            // `size-6` (1.5 rem) with a `size-3.5` glyph.
            row()
                .size(tk.r(1.5), tk.r(1.5))
                .center()
                .radius(tk.r(0.375))
                .fill(chip.bg)
                .border(1.0, chip.ring)
                .a11y_hidden()
                .child(ic(flow_icon(r.flow), tk.r(0.875), chip.fg)),
        )
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(counterparty_el(tk, &r.title, line1, hide))
                .child(meta),
        )
        .child(col().items_end().pl(tk.r(0.5)).child(amount).child(
            sensitive(secondary, small.features("'tnum' 1"), tk.muted_fg, hide).mt(tk.r(0.125)),
        ))
}

/// A row's title text: its wallet or counterparty, a transfer's "from -> to", or the
/// translated "Unassigned" placeholder when it has neither.
pub fn counterparty_label(r: &RecentRow) -> String {
    match &r.title {
        RowTitle::Name(name) => name.clone(),
        RowTitle::Transfer { from, to } => format!("{from} -> {to}"),
        RowTitle::Unassigned => t("overview:recentTx.unassigned"),
    }
}

/// A row's title: a wallet name, a transfer's "from -> to", or the translated "Unassigned"
/// placeholder. Wallet names often differ only at the end ("Cold Storage 2024"), so each name
/// keeps both ends; the placeholder is prose and cuts at its end. A name is one name even when
/// it contains " -> "; only a transfer, named apart by its pair, shows two. A transfer cuts
/// each side on its own so the arrow and the destination stay in view. A cut name shows in
/// full on hover, and a transfer shows its whole "from -> to" on hover anywhere over its
/// title, so it is reachable even when one side has no width left. Neither while amounts and
/// names are hidden.
pub fn counterparty_el(tk: &Tk, title: &RowTitle, style: TextStyle, hide: bool) -> El {
    let cut = |s: String, how: Cut| revealed_sensitive(s, how, style, tk.fg, hide).min_w(0.0);
    let (from, to) = match title {
        RowTitle::Name(name) => return cut(name.clone(), Cut::Middle),
        RowTitle::Unassigned => return cut(t("overview:recentTx.unassigned"), Cut::End),
        RowTitle::Transfer { from, to } => (from.as_str(), to.as_str()),
    };
    // Flex shrinks both sides by their widths, which also cut a short name beside a long
    // one. A short side (a typical wallet name) keeps its width, and the other side gets only
    // the space left over. With no room even for the short side, the other side is already
    // empty and the short side is cut as well. The other side grows no wider than its own
    // text, so spare width stays after the destination instead of pushing the arrow away from
    // the source.
    const SHORT: usize = 24;
    let (f, t) = (from.chars().count(), to.chars().count());
    let keep_from = f <= SHORT && t > f;
    let keep_to = t <= SHORT && f >= t;
    // The sides carry no hover of their own: the title's hover shows both.
    let side = |s: &str, other_kept: bool| {
        let e = crate::ui::sensitive(s.to_owned(), style, tk.fg, hide);
        let e = crate::ui::oneline::cut(e, Cut::Middle).min_w(0.0);
        if other_kept {
            e.grow(1.0).max_w(text_w(s, style))
        } else {
            e.shrink()
        }
    };
    // No wider than its names, so its hover covers the title and not the space after.
    let gap = tk.r(0.25);
    let whole = text_w(from, style) + text_w("->", style) + text_w(to, style) + 2.0 * gap + 1.0;
    let title = row()
        .min_w(0.0)
        .max_w(whole)
        .gap(gap)
        .child(side(from, keep_to))
        .child(text("->").font(style).color(tk.fg))
        .child(side(to, keep_from));
    if hide {
        title
    } else {
        title.help(format!("{from} -> {to}"))
    }
}

/// The width `s` takes on one line in `style`, rounded up so it is never cut at that width.
fn text_w(s: &str, style: TextStyle) -> f32 {
    rune::text::measure(s, &[], style, None).0.ceil()
}

/// A row's height: the taller of the 21.6 pt glyph tile and the two text lines, with breathing room.
fn row_h(tk: &Tk) -> f32 {
    2.0 * tk.r(0.375) + (13.0 * 1.25 + tk.r(0.125) + tk.r(0.694) * 1.25).max(tk.r(1.5))
}

/// The list for the slot: only whole rows, spread over its height.
pub fn body(app: &App, tk: &Tk, s: &Snapshot, slot: &Slot) -> El {
    let rows = model::recent_rows(s);
    if rows.is_empty() {
        return frame::empty(tk, slot.key("recent-empty"), t("overview:recentTx.empty"));
    }
    let cap = if slot.size == Size::Medium { 3 } else { 8 };
    let fits = (((slot.h + 1.0) / (row_h(tk) + 1.0)) + 1e-6)
        .floor()
        .max(1.0) as usize;
    let shown = rows.len().min(cap).min(fits);
    let mut list = col()
        .key(slot.key("recent-list"))
        .w_full()
        .h_full()
        .min_h(0.0);
    for (i, r) in rows.iter().take(shown).enumerate() {
        if i > 0 {
            list = list.child(hairline(tk.border.alpha(tk.border.a * 0.6)));
        }
        list = list.child(row_el(app, tk, s, r, i, slot));
    }
    // Fewer transactions than rows: they keep a row's height at the top.
    if shown < cap.min(fits) {
        list = list.child(rune::el().grow((cap.min(fits) - shown) as f32).h(0.0));
    }
    list
}

#[cfg(test)]
mod tests {
    use rune::TextStyle;

    use super::counterparty_el;
    use crate::model::RowTitle;
    use crate::theme::Tk;
    use crate::ui::oneline::probe;

    /// A transfer's title from "from -> to" (split at the first arrow).
    fn transfer(name: &str) -> RowTitle {
        let (from, to) = name.split_once(" -> ").unwrap();
        RowTitle::Transfer {
            from: from.into(),
            to: to.into(),
        }
    }

    /// The laid-out elements of a title `width` wide, as in a row: the title sits in a column
    /// the width of what the row leaves it.
    fn elements(width: f32, title: RowTitle, hide: bool) -> Vec<rune::ElementInfo> {
        probe::elements(width, move || {
            counterparty_el(
                &Tk::new(true, 1.0),
                &title,
                TextStyle::new(13.0, 500.0),
                hide,
            )
        })
    }

    /// The [x, width] of the shown texts, left to right.
    fn texts(width: f32, title: RowTitle) -> Vec<(String, f32, f32)> {
        let mut t: Vec<_> = elements(width, title, false)
            .into_iter()
            .filter_map(|e| Some((e.text?, e.rect[0], e.rect[2])))
            .collect();
        t.sort_by(|a, b| a.1.total_cmp(&b.1));
        t
    }

    /// A wallet named "Unassigned" is a name (cut in the middle); a transaction with neither a
    /// wallet nor a counterparty is the translated placeholder (prose, cut at its end).
    #[test]
    fn a_wallet_named_unassigned_is_not_the_placeholder() {
        use crate::model::{Snapshot, Tx, recent_rows};
        let s = Snapshot {
            txs: vec![
                Tx {
                    id: "a".into(),
                    account: "Unassigned".into(),
                    ..Tx::default()
                },
                Tx {
                    id: "b".into(),
                    ..Tx::default()
                },
            ],
            ..Snapshot::default()
        };
        let rows = recent_rows(&s);
        let named = rows.iter().find(|r| r.id == "a").unwrap();
        let none = rows.iter().find(|r| r.id == "b").unwrap();
        assert_eq!(named.title, RowTitle::Name("Unassigned".into()));
        assert_eq!(super::counterparty_label(named), "Unassigned");
        assert_eq!(none.title, RowTitle::Unassigned);
        assert_eq!(
            super::counterparty_label(none),
            crate::i18n::t("overview:recentTx.unassigned")
        );
    }

    /// A wallet named "A -> B" with no pair is one name: one text, cut in the middle, with
    /// the whole name on hover. A paired transfer from a wallet whose name holds the arrow
    /// splits where its pair does, keeps that source whole and cuts the long destination.
    #[test]
    fn a_wallet_named_with_an_arrow_is_one_name() {
        use crate::model::{Pair, Snapshot, Tx, recent_rows};
        const ARROWED: &str = "Cold -> Storage";
        const LONG: &str = "Family Foundation Treasury Multisig Vault Spending";
        let s = Snapshot {
            txs: vec![
                Tx {
                    id: "plain".into(),
                    account: format!("{ARROWED} -> {LONG}"),
                    ..Tx::default()
                },
                Tx {
                    id: "paired".into(),
                    account: format!("{ARROWED} -> {LONG}"),
                    pair: Some(Pair {
                        out_wallet: ARROWED.into(),
                        in_wallet: LONG.into(),
                        ..Pair::default()
                    }),
                    ..Tx::default()
                },
            ],
            ..Snapshot::default()
        };
        let rows = recent_rows(&s);
        let plain = rows.iter().find(|r| r.id == "plain").unwrap();
        let paired = rows.iter().find(|r| r.id == "paired").unwrap();
        let whole = format!("{ARROWED} -> {LONG}");
        assert_eq!(plain.title, RowTitle::Name(whole.clone()));
        assert_eq!(super::counterparty_label(plain), whole);
        assert_eq!(
            paired.title,
            RowTitle::Transfer {
                from: ARROWED.into(),
                to: LONG.into()
            }
        );
        assert_eq!(super::counterparty_label(paired), whole);

        let els = elements(200.0, plain.title.clone(), false);
        let shown: Vec<_> = els.iter().filter_map(|e| e.text.as_deref()).collect();
        assert_eq!(shown, [whole.as_str()], "one name, not two sides");
        assert_eq!(probe::hovers(&els), std::slice::from_ref(&whole));

        let t = texts(200.0, paired.title.clone());
        let names: Vec<_> = t.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(names, [ARROWED, "->", LONG], "{t:?}");
        let w = rune::text::measure(ARROWED, &[], TextStyle::new(13.0, 500.0), None).0;
        assert!(t[0].2 >= w - 0.5, "the source stays whole: {t:?}");
        assert!(t[2].1 + t[2].2 <= 200.5, "the destination is cut: {t:?}");
        let els = elements(200.0, paired.title.clone(), false);
        assert_eq!(probe::hovers(&els), [whole]);
    }

    /// With room to spare, the arrow sits right after the source, however the two names'
    /// lengths compare: the spare width stays after the destination.
    #[test]
    fn a_transfer_keeps_its_arrow_beside_the_source() {
        for name in ["Vault Spending -> Bank", "Bank -> Vault Spending"] {
            let t = texts(700.0, transfer(name));
            assert_eq!(t.len(), 3, "{name}: {t:?}");
            assert!(
                t.iter().all(|x| x.2 > 10.0),
                "{name}: nothing is cut: {t:?}"
            );
            let (from, arrow) = (&t[0], &t[1]);
            assert_eq!(arrow.0, "->");
            let gap = arrow.1 - (from.1 + from.2);
            assert!((0.0..8.0).contains(&gap), "{name}: {t:?}");
            assert!(
                t[2].1 + t[2].2 < 400.0,
                "{name}: the destination ends early: {t:?}"
            );
        }
    }

    /// Without room, the longer name is cut and the shorter one, the arrow and both ends of
    /// the row stay inside it.
    #[test]
    fn a_narrow_transfer_cuts_the_longer_name() {
        let name = "Family Foundation Treasury Multisig Vault Spending -> Bank";
        let t = texts(160.0, transfer(name));
        assert_eq!(t.len(), 3, "{t:?}");
        let end = t[2].1 + t[2].2;
        assert!(end <= 160.5, "{t:?}");
        assert!(t[0].2 < 120.0, "the source is cut: {t:?}");
    }

    /// A source so wide it leaves the destination no width still shows the whole transfer on
    /// hover over its title, in either direction; with names hidden, nothing shows on hover.
    #[test]
    fn a_transfer_title_reveals_both_names_but_not_while_hidden() {
        for name in [
            "WWWWWWWWWWWWWWWWWWWWWWWW -> Family Foundation Treasury Multisig Vault Spending",
            "Family Foundation Treasury Multisig Vault Spending -> WWWWWWWWWWWWWWWWWWWWWWWW",
        ] {
            let els = elements(160.0, transfer(name), false);
            let help: Vec<_> = els.iter().filter(|e| e.help.is_some()).collect();
            assert_eq!(help.len(), 1, "{name}: {help:?}");
            let h = help[0];
            assert_eq!(h.help.as_deref(), Some(name));
            assert!(h.text.is_none(), "the hover is the title's, not one side's");
            let arrow = els
                .iter()
                .find(|e| e.text.as_deref() == Some("->"))
                .unwrap();
            assert!(
                h.rect[0] <= arrow.rect[0]
                    && arrow.rect[0] + arrow.rect[2] <= h.rect[0] + h.rect[2],
                "{name}: the hover covers the title: {:?} vs {:?}",
                h.rect,
                arrow.rect
            );
            let hidden = elements(160.0, transfer(name), true);
            assert!(hidden.iter().all(|e| e.help.is_none()), "{name}");
        }
        // With room to spare, the hover ends with the destination, not at the row's end.
        let els = elements(700.0, transfer("Vault Spending -> Bank"), false);
        let h = els.iter().find(|e| e.help.is_some()).unwrap();
        let end = els
            .iter()
            .filter(|e| e.text.is_some())
            .map(|e| e.rect[0] + e.rect[2])
            .fold(0.0, f32::max);
        assert!(h.rect[0] + h.rect[2] <= end + 4.0, "{:?} vs {end}", h.rect);
    }
}
