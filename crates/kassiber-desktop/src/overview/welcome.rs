//! Show a row only for status, connection or layout actions.

use rune::{El, row, text};

use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::model::{self, ReadinessIcon, Snapshot, ToneKind};
use crate::theme::Tk;
use crate::ui::{ic, neutral_tone};

pub fn view(app: &App, tk: &Tk, s: &Snapshot, width: f32) -> Option<El> {
    let review = app.badges.as_ref().map(|b| b.total());
    // Blocking sources come from the shell's notification conditions; a failed book refresh
    // is the one this app tracks.
    let blocking = usize::from(app.shell.sync_failed);
    let r = model::readiness(s, blocking);
    let (r_title, r_detail) = super::l10n::readiness(&r, s, review, blocking);
    let tone = match r.tone {
        ToneKind::Good => tk.good,
        ToneKind::Warning => tk.warn,
        ToneKind::Alert => tk.alert,
        ToneKind::Neutral => neutral_tone(tk),
    };
    let glyph = match r.icon {
        ReadinessIcon::Plus => &I::PLUS,
        ReadinessIcon::WalletCards => &I::WALLET_CARDS,
        ReadinessIcon::RefreshCw => &I::REFRESH_CW,
        ReadinessIcon::ShieldAlert => &I::SHIELD_ALERT,
        ReadinessIcon::CheckCircle => &I::CIRCLE_CHECK,
    };
    // `sm` and up: one row; below it the button drops its label and the block stacks.
    let narrow = width < tk.r(40.0);
    let mut left = row()
        .key("readiness-row")
        .gap(tk.r(0.75))
        .center_y()
        .grow(1.0)
        .min_w(0.0);
    // Only what needs doing is shown (ready, or a sync running, shows just the last sync): a
    // quiet line in the tone's ink with its icon, a link or button to the fix.
    let attention = !r.connect_source && !matches!(r.tone, ToneKind::Good | ToneKind::Neutral);
    if r.connect_source && crate::onboarding::node::has_next_action(app) {
        left = left.child(
            text(t("onboarding:node.firstWallet"))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .truncate(),
        );
    } else if r.connect_source {
        left = left.child(
            text(r_detail)
                .font(if narrow { tk.txs(400.0) } else { tk.tsm(400.0) })
                .color(tk.muted_fg)
                .truncate(),
        );
    } else if attention {
        let busy = r.reprocess && app.busy.processing;
        let title = if busy {
            t("overview:welcome.reprocessingJournals")
        } else {
            r_title.clone()
        };
        let glyph_el = if busy {
            crate::ui::loading(tk.r(0.875), tone.text)
        } else {
            ic(glyph, tk.r(0.875), tone.text)
        };
        let mut p = row()
            .key("readiness")
            .gap(tk.r(0.375))
            .center_y()
            .hover_group()
            .child(glyph_el)
            .child(
                text(title.clone())
                    .font(tk.tsm(500.0))
                    .color(tone.text)
                    .group_opacity(1.0, 0.8),
            )
            .help(r_detail.clone());
        if r.reprocess {
            p = p
                .role("button")
                .label(title)
                .focusable(!busy)
                .disabled(busy);
            if !busy {
                p = p.on_press(|s: &mut App| s.process_journals());
            }
        } else if let Some(href) = r.href {
            p = p
                .role("link")
                .label(title)
                .focusable(true)
                .on_press(move |s: &mut App| s.navigate(href));
        }
        left = left.child(p).child(
            text(r_detail)
                .font(if narrow { tk.txs(400.0) } else { tk.tsm(400.0) })
                .color(tk.muted_fg)
                .truncate(),
        );
    } else if app.demo.active.is_none()
        && let Some(sync) = crate::wallets::list::sync_line(app, tk)
    {
        left = left.child(sync);
    } else if !app.ov.edit.on {
        return None;
    }

    let action = if app.ov.edit.on {
        Some(super::grid::edit_actions(tk, narrow))
    } else if r.connect_source && app.demo.active.is_none() {
        Some(first_source(app, tk, narrow))
    } else {
        None
    };
    Some(
        row()
            .key("welcome")
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .justify_between()
            .child(left)
            .children(action),
    )
}

fn first_source(app: &App, tk: &Tk, narrow: bool) -> El {
    use crate::ui::button::{Size, Variant, button as btn, icon_button};
    let aria = t("overview:welcome.addConnectionAria");
    // The node banner owns the next action while it is visible.
    let variant = if crate::onboarding::node::has_next_action(app) {
        Variant::Outline
    } else {
        Variant::Default
    };
    if narrow {
        icon_button(
            tk,
            "add-connection",
            variant,
            tk.r(2.0),
            &I::PLUS,
            tk.r(1.0),
            aria,
        )
    } else {
        btn(
            tk,
            "add-connection",
            variant,
            Size::Sm,
            Some(&I::PLUS),
            &t("overview:welcome.addConnection"),
            true,
        )
        .label(aria)
    }
    .on_press(super::open_add_connection)
}

/// A fresh local book has no widgets to populate yet. Keep all source-specific
/// setup, search and filtering in the same picker that populated books use.
pub fn choose_source(tk: &Tk, width: f32, height: f32) -> El {
    use crate::ui::button::{Size, Variant, button};
    use crate::wallets::add;
    let search = t("onboarding:local.search");
    let field = row()
        .key("first-search")
        .role("button")
        .label(search.clone())
        .focusable(true)
        .w_full()
        .min_h(tk.r(3.))
        .px(tk.r(1.))
        .center_y()
        .gap(tk.r(0.75))
        .radius(tk.r(0.75))
        .fill(tk.card)
        .border(1., tk.input)
        .hover(tk.row_hover)
        .child(ic(&I::SEARCH, tk.r(1.125), tk.muted_fg))
        .child(
            text(search)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .min_w(0.)
                .wrap(),
        )
        .on_press(open_wallets);
    let mut list = rune::col().w_full().gap(tk.r(0.125));
    for (id, icon, label, action) in [
        (
            "wallets",
            &I::WALLET,
            "onboarding:local.wallet",
            open_wallets as fn(&mut App),
        ),
        (
            "exchanges",
            &I::DATABASE,
            "onboarding:local.exchange",
            open_exchanges,
        ),
        (
            "files",
            &I::FILE_UP,
            "onboarding:local.files",
            add::open_files,
        ),
    ] {
        let title = t(label);
        list = list.child(
            row()
                .key(format!("first-{id}"))
                .w_full()
                .px(tk.r(1.))
                .min_h(tk.r(3.))
                .gap(tk.r(0.875))
                .center_y()
                .radius(tk.r(0.625))
                .hover(tk.row_hover)
                .role("button")
                .focusable(true)
                .label(title.clone())
                .on_press(action)
                .child(ic(icon, tk.r(1.125), tk.muted_fg))
                .child(
                    text(title)
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .grow(1.)
                        .min_w(0.)
                        .wrap(),
                )
                .child(ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg)),
        );
    }
    let body = rune::col()
        .key("first-source")
        .w_full()
        .max_w(tk.r(30.))
        .gap(tk.r(1.25))
        .child(
            text(t("onboarding:local.title"))
                .font(
                    rune::TextStyle::new(tk.r(if width < 440. { 1.375 } else { 1.75 }), 600.)
                        .lh(tk.r(2.2))
                        .tracking(-0.6),
                )
                .color(tk.fg)
                .role("heading")
                .level(2)
                .wrap(),
        )
        .child(field)
        .child(list)
        .child(
            row()
                .w_full()
                .justify_center()
                .pt(tk.r(0.75))
                .border_sides([1., 0., 0., 0.], tk.border)
                .child(
                    button(
                        tk,
                        "first-later",
                        Variant::Ghost,
                        Size::Sm,
                        None,
                        &t("onboarding:local.explore"),
                        true,
                    )
                    .on_press(|a: &mut App| a.ov.first_source = false),
                ),
        );
    // app-main already scrolls. A second scroll view has no intrinsic height here.
    rune::col()
        .w_full()
        .min_h(height.max(0.))
        .center()
        .child(body)
}

fn open_wallets(app: &mut App) {
    crate::wallets::add::open(app, None);
}

fn open_exchanges(app: &mut App) {
    crate::wallets::add::open(app, None);
    app.ov.add_category = Some("exchanges");
    app.ov.add_selected =
        crate::wallets::add::source_for_category("exchanges", false).map(|s| s.id);
}
