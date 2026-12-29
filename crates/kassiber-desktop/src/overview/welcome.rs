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
    // Keep the main action visible beside a dock, even at larger text scales.
    let narrow = width < tk.r(40.0);
    let attention = !r.connect_source && !matches!(r.tone, ToneKind::Good | ToneKind::Neutral);
    let mut left = if narrow && attention {
        rune::col().items_start()
    } else {
        row().center_y()
    }
    .key("readiness-row")
    .gap(tk.r(if narrow { 0.375 } else { 0.75 }))
    .grow(1.0)
    .min_w(0.0);
    // Only what needs doing is shown (ready, or a sync running, shows just the last sync): a
    // quiet line in the tone's ink with its icon, a link or button to the fix.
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
                .wrap(),
        );
    } else if r.reprocess && app.journals_in_hand() {
        left = left
            .child(crate::ui::loading(tk.r(0.875), tk.muted_fg))
            .child(
                text(t("overview:welcome.recalculating"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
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
                    .wrap()
                    .min_w(0.)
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
                .wrap(),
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
        (if narrow && app.ov.edit.on {
            rune::col().items_start()
        } else {
            row().center_y()
        })
        .key("welcome")
        .w_full()
        .gap(tk.r(0.75))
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

/// An empty book has nothing for the widgets to show. A node being set up keeps its own next step.
pub(super) fn wants_first_source(app: &App, s: &Snapshot) -> bool {
    s.needs_first_source()
        && !app.ov.skip_first_source
        && !app.ov.edit.on
        && app.demo.active.is_none()
        && !crate::onboarding::node::has_next_action(app)
}

/// File import goes straight to the system picker. Other sources need setup.
pub(super) fn choose_source(tk: &Tk, height: f32) -> El {
    use crate::ui::button::{Size, Variant, button};
    use rune::Tx;
    let search = t("overview:firstSource.search");
    let field = row()
        .key("first-search")
        .role("button")
        .label(search.clone())
        .focusable(true)
        .w_full()
        .min_h(tk.r(2.5))
        .px(tk.r(0.75))
        .center_y()
        .gap(tk.r(0.75))
        .radius(tk.r(0.625))
        .border(1., tk.input)
        .hover(tk.row_hover)
        .child(ic(&I::SEARCH, tk.r(1.), tk.muted_fg))
        .child(
            text(search)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .grow(1.)
                .min_w(0.)
                .wrap(),
        )
        .on_press(super::open_add_connection);
    let mut list = rune::col().w_full().gap(tk.r(0.125));
    for (id, icon, action) in [
        (
            "wallets",
            &I::WALLET,
            (|a, _| super::open_add_connection(a)) as fn(&mut App, &mut Tx),
        ),
        ("exchanges", &I::DATABASE, |a, _| open_exchanges(a)),
        ("files", &I::FILE_UP, crate::wallets::imports::pick_files),
    ] {
        let title = t(&format!("overview:firstSource.{id}"));
        list = list.child(
            row()
                .key(format!("first-{id}"))
                .w_full()
                .px(tk.r(0.75))
                .min_h(tk.r(2.75))
                .gap(tk.r(0.75))
                .center_y()
                .radius(tk.r(0.625))
                .hover(tk.row_hover)
                .role("button")
                .focusable(true)
                .label(title.clone())
                .on_press(action)
                .child(ic(icon, tk.r(1.), tk.muted_fg))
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
        .max_w(tk.r(28.))
        .gap(tk.r(1.))
        .child(
            text(t("overview:firstSource.title"))
                .font(tk.txl(600.))
                .color(tk.fg)
                .role("heading")
                .level(2)
                .wrap(),
        )
        .child(field)
        .child(list)
        .child(
            row().child(
                button(
                    tk,
                    "first-later",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("overview:firstSource.later"),
                    true,
                )
                .on_press(|a: &mut App| a.ov.skip_first_source = true),
            ),
        );
    // The page already scrolls, so the column only has to fill it.
    rune::col()
        .w_full()
        .min_h(height.max(0.))
        .center()
        .child(body)
}

fn open_exchanges(app: &mut App) {
    crate::wallets::add::open(app, None);
    app.ov.add_category = Some("exchanges");
    app.ov.add_selected =
        crate::wallets::add::source_for_category("exchanges", false).map(|s| s.id);
}
