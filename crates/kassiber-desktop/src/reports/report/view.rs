//! The Reports page (`ReportOverview` / `ReportsView`): the readiness header with the tax-year
//! select, the metric strip, then the breakdown with expandable rules
//! beside the Files panel.

use rune::{Color, Cx, El, col, row, text};
use serde_json::Value;

use super::model::{self, Completeness, CoreReadiness, Glyph, Region, Report, Tone};
use super::widgets::{arrow_link, card, info_note, select_menu, tnum, toggle};
use super::{Popup, country, files};
use crate::app::{App, Load};
use crate::format;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::reports::ledger::common::{self as lc, Col, ColW, avail, column_widths, tw};
use crate::theme::Tk;
use crate::ui::button::{self as w, Size, Variant};
use crate::ui::table::{EDGE, PX};
use crate::ui::{ic, motion, sensitive, surface};
use crate::wallets::coverage;

pub(super) fn hexc(s: &str) -> Color {
    rune::color::hex(s).unwrap_or(Color::WHITE)
}

/// emerald / red text (`600`/`400` on the metric, `700`/`300` in the breakdown).
pub(super) fn gain_ink(tk: &Tk, v: f64, strong: bool) -> Color {
    let (pos, neg) = match (strong, tk.dark) {
        (true, false) => ("#059669", "#dc2626"),
        (true, true) => ("#34d399", "#f87171"),
        (false, false) => ("#047857", "#b91c1c"),
        (false, true) => ("#6ee7b7", "#fca5a5"),
    };
    if v > 0.0 {
        hexc(pos)
    } else if v < 0.0 {
        hexc(neg)
    } else if strong {
        tk.fg
    } else {
        tk.muted_fg
    }
}

/// `completeness` from the overview read; None (unknown) when it failed, `pending` while loading.
fn completeness(app: &App) -> (Option<Completeness>, bool) {
    match &app.overview {
        Load::Ready(s) => {
            let c = &s.fiat.completeness;
            (
                Some(Completeness {
                    cost_basis_complete: c.cost_basis_complete,
                    reasons: c.reasons.clone(),
                    missing_prices: c.missing_price_count.max(0.0) as usize,
                }),
                false,
            )
        }
        Load::Loading | Load::Idle => (None, true),
        Load::Failed(_) => (None, false),
    }
}

/// The core's report-readiness verdict from the page's `ui.report.blockers` read.
fn core_readiness(app: &App) -> CoreReadiness {
    match &app.reports.report.blockers {
        Load::Ready(d) => CoreReadiness::parse(d),
        Load::Idle | Load::Loading => CoreReadiness::Checking,
        Load::Failed(_) => CoreReadiness::Unavailable,
    }
}

/// The page's content width (`@container/reports`).
fn page_width(app: &App, cx: &Cx<App>, tk: &Tk) -> f32 {
    avail(
        cx,
        "rep-page",
        lc::page_w(app, cx, tk) + 2.0 * tk.page_pad(),
    ) - 2.0 * tk.page_pad()
}

pub fn page(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.reports.report;
    let data = match ui.current() {
        None | Some(Load::Idle) | Some(Load::Loading) => {
            return motion::late(lc::screen_skeleton(tk, tk.r(12.0), false).key("rep-loading"));
        }
        Some(Load::Failed(e)) => return unavailable(tk, e),
        Some(Load::Ready(d)) => d,
    };
    let report = Report::parse(data);
    if let Some(y) = ui.year
        && report.year != y
    {
        return unavailable(
            tk,
            &tr(
                "reports:page.yearMismatch",
                &[
                    ("returned", &report.year.to_string()),
                    ("year", &y.to_string()),
                ],
            ),
        );
    }
    let year = ui.year.unwrap_or(report.year);
    let width = page_width(app, cx, tk);
    let hidden = app.prefs.hide_sensitive();
    let (comp, pending) = completeness(app);
    let core = core_readiness(app);
    let readiness = model::readiness(
        &report,
        report.row_count,
        year,
        comp.as_ref(),
        pending,
        blocking_source_count(app),
        &core,
        &crate::wallets::checks::readiness_diffs(app),
    );
    // Sources that do not reach the period end make the figures provisional, as an unknown
    // coverage read does.
    let provisional = model::provisional(&report, comp.as_ref(), pending)
        || coverage_provisional(app.reports.report.coverage.as_ref().map(|(_, l, _)| l));
    let mut page = motion::outlast(lc::shell(tk).key("rep-page"))
        .child(header(app, cx, tk, layer, &report, year));
    // Coverage and readiness can still change the height of the page.
    // Keep the returned payment confirmation above those moving rows.
    if let Some(pdf) = &ui.funds_pdf {
        page = page.child(super::print::saved_card(app, tk, pdf, layer, "rep", &[]));
    }
    if let Some((glyph, ink)) = readiness_signal(tk, &readiness) {
        use super::blockers::{Action, notice};
        let action = readiness
            .collateral
            .map(Action::Collateral)
            .or_else(|| readiness.href.map(Action::Route));
        page = page.child(notice(
            tk,
            "rep-readiness",
            &readiness.title,
            &readiness.detail,
            action,
            Some(crate::ui::ic(glyph, tk.r(1.), ink.unwrap_or(tk.muted_fg))),
        ));
    }
    page = page.child(metrics(app, cx, tk, &report, hidden, provisional));
    if let Some(n) = coverage_notice(app, tk) {
        // Gone with its year: fading, it would stand over the tables that move up.
        page = page.child(n.transition(rune::Transition::none()));
    }
    let figures = breakdown(app, cx, tk, layer, &report, year, hidden, width)
        .children(crate::reports::plan::section(app, tk, &report, year))
        .child(rules(tk, &report, ui.show_rules));
    let figures = match customers(tk, &report, year, hidden) {
        Some(customers) => col()
            .w_full()
            .min_w(0.)
            .gap(tk.card_gap())
            .child(figures)
            .child(customers),
        None => figures,
    };
    let exports = files::panel(app, cx, tk, layer, &report, year);
    // Keep the export choices near the figures even in a single column.
    // Leave room for saved-file actions in the two-column layout.
    let export_width = tk.r(28.);
    // Another year's tables are other tables: they change at once under the figures that roll.
    let of_year = |part: &str, e: El| {
        e.key(format!("rep-{part}-{year}"))
            .transition(rune::Transition::none())
            .mount_whole()
    };
    if width >= tk.r(69.) {
        page.child(of_year(
            "tables",
            row()
                .w_full()
                .gap(tk.card_gap())
                .items_start()
                .child(figures.grow(1.).w(0.))
                .child(col().w(export_width).min_w(export_width).child(exports)),
        ))
    } else {
        let whole = |e: El| col().w_full().min_w(0.).child(e);
        page.child(of_year("tables", whole(figures)))
            .child(of_year("exports", whole(exports)))
    }
}

pub(super) fn unavailable(tk: &Tk, message: &str) -> El {
    // `screenPanelClassName` + `kb-surface p-(--kb-card-padding)`.
    col()
        .key("rep-page")
        .w_full()
        .padding(tk.page_pad())
        .fill(tk.background)
        .child(
            surface(tk)
                .w_full()
                .padding(tk.card_pad())
                .gap(tk.r(0.25))
                .role("alert")
                .child(
                    text(t("reports:page.unavailable"))
                        .font(tk.tbase(600.0))
                        .color(tk.fg),
                )
                .child(
                    text(message.to_owned())
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .w_full(),
                ),
        )
}

// ---- Header ---------------------------------------------------------------------------------

/// The readiness state's glyph and signal colour (None while the book is ready: the page then
/// says nothing about it, as the sibling pages do).
fn readiness_signal(tk: &Tk, r: &model::Readiness) -> Option<(&'static rune::Icon, Option<Color>)> {
    let glyph = match r.glyph {
        Glyph::WalletCards => &I::WALLET_CARDS,
        Glyph::RefreshCw => &I::REFRESH_CW,
        Glyph::ShieldAlert => &I::SHIELD_ALERT,
        Glyph::Loader => &I::LOADER_CIRCLE,
        Glyph::Alert => &I::TRIANGLE_ALERT,
        Glyph::Check => &I::CIRCLE_CHECK,
    };
    match r.tone {
        Tone::Good => None,
        Tone::Warning => Some((glyph, Some(tk.warn.solid))),
        Tone::Alert => Some((glyph, Some(tk.alert.solid))),
        Tone::Neutral => Some((glyph, None)),
    }
}

/// The page header in the sibling pages' pattern (Journals, Transfers): the period select on
/// the left, the running export's status beside it and a link to the book-wide simulation.
fn header(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>, report: &Report, year: i32) -> El {
    let locked = app.reports.report.active.is_some();
    let open = app.reports.report.popup == Some(Popup::Year);
    // A toolbar menu, so a button with its chevron after the label (docs/buttons.md); it keeps
    // the select's semantics: named "Tax year", valued by the period.
    let period = report.period_of(year);
    let trigger =
        crate::ui::button::trigger(tk, "rep-year", Some(&I::CALENDAR_DAYS), &period, !locked)
            .role("combobox")
            .label(t("reports:page.taxYear"))
            .a11y_value(period.clone());
    let trigger = if locked {
        trigger
    } else {
        crate::ui::popup::trigger(
            trigger,
            crate::ui::popup::Kind::Listbox,
            open,
            |a: &mut App| toggle(a, Popup::Year),
        )
    };
    if open {
        let w = cx
            .layout_size("rep-year")
            .map(|[w, _]| w)
            .unwrap_or(tk.r(9.0));
        let years = report
            .years(year)
            .into_iter()
            .map(|y| (y.to_string(), report.year_label(y), false))
            .collect();
        select_menu(
            tk,
            layer,
            "rep-year",
            w,
            years,
            &year.to_string(),
            true,
            |a: &mut App, v: &str| {
                if let Ok(y) = v.parse::<i32>() {
                    super::set_year(a, y);
                }
            },
        );
    }
    let mut left = row().min_w(0.0).gap(tk.r(0.75)).center_y().child(trigger);
    if locked {
        left = left.child(lc::inline_status(tk, t("reports:page.exporting")));
    }
    let settings = w::button(
        tk,
        "rep-book-settings",
        Variant::Outline,
        Size::Sm,
        Some(&I::SLIDERS_HORIZONTAL),
        &t("settings:nav.section.book.label"),
        !locked,
    )
    .on_press(|a: &mut App| crate::settings::open_section(a, "book"));
    let optimisation = w::button(
        tk,
        "rep-optimisation",
        Variant::Outline,
        Size::Sm,
        Some(&I::FLASK_CONICAL),
        &t("reports:sale.advanced"),
        !locked,
    )
    .on_press(crate::reports::books::settings::optimisation::open);
    let actions = row()
        .gap(tk.r(0.5))
        .center_y()
        .flex_wrap()
        .child(optimisation)
        .child(settings);
    if page_width(app, cx, tk) < tk.r(40.0) {
        col()
            .w_full()
            .gap(tk.r(0.5))
            .child(left)
            .child(actions.w_full())
    } else {
        lc::page_header(tk, left, Some(actions))
    }
}

// ---- Stat tiles -----------------------------------------------------------------------------

/// The tiles below the full-width readiness notice show proceeds, cost basis,
/// gain or loss and, for Austrian books, the indicative tax. "Provisional"
/// marks figures that a held row or a gap can still change.
fn metrics(app: &App, cx: &Cx<App>, tk: &Tk, r: &Report, hidden: bool, provisional: bool) -> El {
    use crate::overview::grid::stat::{Stat, row_of};
    let cur = &r.fiat;
    let money = |v: f64| format::fiat(v, cur);
    let amber = hexc(if tk.dark { "#fcd34d" } else { "#b45309" });
    let provisional_label = t("reports:metrics.provisional");
    let provisional_help = t("reports:metrics.provisionalHelp");
    let mut stats = Vec::new();
    // An open planned sale joins the figures, and each one it changes says so.
    let plan = crate::reports::plan::added(app, r.year);
    let with_plan = t("reports:plan.with");
    let planned = |s: Stat, of: fn(&crate::reports::plan::Added) -> f64, basis: bool| match &plan {
        // A provisional figure stays one with a planned sale on top.
        Some(plan) if of(plan).abs() >= 0.005 && basis && provisional => s.line_with(
            format!("{provisional_label} · {with_plan}"),
            Some(amber),
            false,
        ),
        Some(plan) if of(plan).abs() >= 0.005 => s.line_with(
            with_plan.clone(),
            Some(crate::reports::ledger::exit_tax::inks(tk).gain_text),
            false,
        ),
        _ => s,
    };
    let plus =
        |v: f64, of: fn(&crate::reports::plan::Added) -> f64| v + plan.as_ref().map_or(0.0, of);
    // The line under a basis figure: "Provisional" (a signal) or what the figure covers.
    let basis_line = |s: Stat, quiet: String| {
        if provisional {
            s.line_with(provisional_label.clone(), Some(amber), false)
                .help(provisional_help.clone())
        } else {
            s.line(quiet)
        }
    };
    stats.push(planned(
        Stat::new(
            "rep-metric-0",
            &I::BANKNOTE,
            t("transactions:tax.proceeds"),
            money(plus(r.proceeds, |plan| plan.proceeds)),
        )
        .sensitive(true)
        .line(tr(
            "reports:metrics.disposalsIn",
            &[("year", &r.year_label(r.year))],
        )),
        |plan| plan.proceeds,
        false,
    ));
    stats.push(planned(
        basis_line(
            Stat::new(
                "rep-metric-1",
                &I::COINS,
                t("transactions:tax.costBasis"),
                money(plus(r.cost, |plan| plan.basis)),
            )
            .sensitive(true),
            model::method_short(&r.method),
        ),
        |plan| plan.basis,
        true,
    ));
    let mut parts = vec![];
    // The amounts in the line, which the tile never cuts.
    let mut amounts = vec![];
    if r.income > 0.0 {
        let amount = if hidden {
            "—".into()
        } else {
            money(r.income)
        };
        parts.push(tr("reports:metrics.income", &[("amount", &amount)]));
        amounts.push(amount);
    }
    let tf = r.tax_free_gain();
    if tf.abs() >= 0.005 {
        let amount = if hidden {
            "—".into()
        } else {
            model::signed_fiat(tf, cur)
        };
        parts.push(tr("reports:metrics.taxFree", &[("amount", &amount)]));
        amounts.push(amount);
    }
    let includes = if parts.is_empty() {
        t("reports:metrics.realised")
    } else {
        tr("reports:metrics.includes", &[("parts", &parts.join(" · "))])
    };
    let result_label = t("reports:country.overall");
    let total = plus(r.gain, |plan| plan.gain);
    let mut gain = Stat::new(
        "rep-metric-2",
        &I::TRENDING_UP,
        result_label.clone(),
        model::signed_fiat(total, cur),
    )
    .sensitive(true);
    if total.abs() >= 0.005 {
        gain = gain.ink(gain_ink(tk, total, true));
    }
    let action = t("reports:sale.open");
    gain = if provisional {
        gain.line_with(
            format!("{provisional_label} · {action}"),
            Some(amber),
            false,
        )
        .help(format!("{provisional_help} {includes}."))
    } else if parts.is_empty() {
        gain.line(format!("{action}  ↗"))
    } else {
        gain.line(format!("{action} · {includes}"))
            .line_keep_whole(amounts)
    };
    stats.push(planned(gain, |plan| plan.gain, true).button(
        format!("{result_label} · {action}"),
        crate::reports::books::settings::sale::open_report,
    ));
    if let Some((amount, progressive, _)) = &r.tax {
        let value = amount
            .map(|c| money(plus(c / 100.0, |plan| plan.tax.unwrap_or(0.0))))
            .unwrap_or_else(|| "—".into());
        let sub = t(if (progressive / 100.0).abs() >= 0.005 {
            "reports:metrics.taxSubWithout801"
        } else {
            "reports:metrics.taxSub"
        });
        let rate = model::tax_rate(r.tax_rate.as_deref());
        // Keep the rate and provisional state legible on a four-tile row.
        // A partial formula could suggest a different tax base.
        let compact = !rate.is_empty() && avail(cx, "rep-metric-3", tk.r(16.)) < tk.r(14.);
        let mut s = Stat::new(
            "rep-metric-3",
            &I::LANDMARK,
            if compact {
                t("reports:metrics.taxEstimate")
            } else if rate.is_empty() {
                t("assistant:review.tax.indicative")
            } else {
                tr("reports:metrics.indicativeTaxRate", &[("rate", &rate)])
            },
            value,
        )
        .keep_whole(rate.clone())
        .sensitive(amount.is_some());
        let mut detail = if compact { rate } else { sub };
        if plan.as_ref().is_some_and(|plan| plan.tax.is_none()) {
            detail = format!("{} · {detail}", t("reports:plan.without"));
        }
        s = if provisional {
            s.line_with(
                format!("{provisional_label} · {detail}"),
                Some(amber),
                false,
            )
        } else {
            s.line(detail)
        };
        stats.push(planned(s, |plan| plan.tax.unwrap_or(0.0), true));
    }
    row_of(
        app,
        cx,
        tk,
        "rep-metrics",
        t("reports:metrics.label"),
        stats,
    )
}

// ---- Breakdown ------------------------------------------------------------------------------

pub(super) fn transactions_link(tk: &Tk, key: String, row_: &model::BreakdownRow) -> El {
    let count = format::count(row_.transaction_count);
    let Some(href) = row_.href.clone() else {
        return text(count).font(tnum(tk.tsm(400.0))).color(tk.muted_fg);
    };
    let label = tr(
        if row_.exact {
            "reports:breakdown.showExact"
        } else {
            "reports:breakdown.showYear"
        },
        &[("n", &count)],
    );
    let name = format!(
        "{}{}: {label}",
        row_.code
            .as_ref()
            .map(|c| format!("{c} "))
            .unwrap_or_default(),
        row_.label
    );
    crate::ui::button::button_trailing(
        tk,
        key,
        Variant::Link,
        Size::Sm,
        None,
        &count,
        &I::ARROW_UP_RIGHT,
        true,
    )
    .role("link")
    .label(name)
    .help(label)
    .on_press(move |a: &mut App| a.navigate(&href))
}

/// The year's revenue from customers, beside the crypto fields that do not contain it.
fn customers(tk: &Tk, r: &Report, year: i32, hidden: bool) -> Option<El> {
    let rows = model::customers(r, year);
    if rows.is_empty() || r.needs_journals {
        return None;
    }
    let title = t("reports:customers.title");
    let line = || {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .px(tk.r(EDGE))
            .py(tk.r(0.625))
            .border_sides([1., 0., 0., 0.], tk.border)
            .border_layout()
    };
    let money = |v: f64, weight: f32| {
        let shown = format::fiat(v, &r.fiat);
        sensitive(shown, tnum(tk.tsm(weight)), tk.fg, hidden)
    };
    let mut card = card(tk, "rep-customers")
        .role("region")
        .label(title.clone())
        .child(lc::card_head(tk, title, None, None));
    for source in &rows {
        let ink = if source.attention {
            tk.warn.solid
        } else {
            tk.fg
        };
        let mut item = line()
            .child(
                text(source.label.clone())
                    .font(tk.tsm(400.))
                    .color(ink)
                    .grow(1.)
                    .w(0.)
                    .min_w(0.)
                    .wrap(),
            )
            .child(transactions_link(
                tk,
                format!("rep-{}-link", source.key),
                source,
            ));
        // One width for the amounts keeps the counts beside them in a column.
        let amount = source.amount.map(|amount| money(amount, 500.));
        item = item.child(row().min_w(tk.r(6.5)).justify_end().children(amount));
        card = card.child(item);
    }
    if let Some(revenue) = r.customers["netEur"].as_f64() {
        card = card.child(
            line()
                .child(
                    text(t("reports:customers.revenue"))
                        .font(tk.tsm(600.))
                        .color(tk.fg)
                        .grow(1.),
                )
                .child(money(revenue, 600.)),
        );
    }
    let note = if r.region() == Region::At {
        "reports:customers.noteAt"
    } else {
        "reports:customers.note"
    };
    Some(
        card.child(
            line().child(
                text(t(note))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .w_full()
                    .wrap(),
            ),
        ),
    )
}

#[allow(clippy::too_many_arguments)]
fn breakdown(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    r: &Report,
    year: i32,
    hidden: bool,
    width: f32,
) -> El {
    let austrian = r.region() == Region::At;
    let groups = model::breakdown(r);
    let cur = &r.fiat;
    let title = country::title(r);
    let head = lc::card_head(
        tk,
        title.clone(),
        None,
        Some(arrow_link(
            tk,
            "rep-year-link",
            &tr(
                "reports:breakdown.yearLink",
                &[("year", &r.year_label(year))],
            ),
            r.transactions_href(year, &[]),
        )),
    );
    let open = app.reports.report.show_journal_breakdown;
    let mut card = card(tk, "rep-breakdown")
        .role("region")
        .label(title.clone())
        .child(head);
    if !austrian || groups.is_empty() || r.needs_journals {
        card = card.child(country::summary(tk, r, &groups, hidden));
    }
    if groups.is_empty() || (austrian && r.needs_journals) {
        return card;
    }
    let label = t(if austrian {
        "reports:country.atDetails"
    } else {
        "reports:country.details"
    });
    card = card.child(
        country::disclosure(tk, "rep-journal-details", open, label).on_press(|a: &mut App| {
            let ui = &mut a.reports.report;
            ui.show_journal_breakdown = !ui.show_journal_breakdown;
        }),
    );
    if !open {
        // Keep the disclosure above both versions so it stays under the pointer.
        return if austrian {
            card.child(country::summary(tk, r, &groups, hidden))
        } else {
            card
        };
    }
    let sm = |s: &str| tw(s, tnum(tk.tsm(400.0)));
    let smm = |s: &str| tw(s, tnum(tk.tsm(500.0)));
    let available = avail(cx, "rep-breakdown", width) - 2.0;
    let wide_cols = available >= tk.r(32.0);
    // Columns and the widest cell per column (padding added below).
    let h_transactions = t("reports:breakdown.column.transactions");
    let h_kind = t("reports:breakdown.column.kind");
    let h_gain = t("common:field.amount");
    let (cols, heads): (Vec<Col>, Vec<String>) = if austrian {
        (
            vec![
                Col {
                    w: ColW::Fixed(0.0),
                    right: false,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: false,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
            ],
            vec![
                t("reports:breakdown.column.field"),
                t("reports:breakdown.column.description"),
                h_transactions,
                t("common:field.amount"),
            ],
        )
    } else if wide_cols {
        (
            vec![
                Col {
                    w: ColW::Auto(0.0),
                    right: false,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
            ],
            vec![
                h_kind,
                h_transactions,
                t("reports:country.proceeds"),
                t("reports:country.cost"),
                h_gain,
            ],
        )
    } else {
        (
            vec![
                Col {
                    w: ColW::Auto(0.0),
                    right: false,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
                Col {
                    w: ColW::Auto(0.0),
                    right: true,
                },
            ],
            vec![h_kind, h_transactions, h_gain],
        )
    };
    let n = cols.len();
    let pad = |i: usize| {
        if i == 0 || i == n - 1 {
            tk.r(PX) + tk.r(EDGE)
        } else {
            2.0 * tk.r(PX)
        }
    };
    let mut content: Vec<f32> = heads.iter().map(|h| tw(h, tk.tsm(500.0))).collect();
    let amount_s =
        |row_: &model::BreakdownRow| row_.display_amount(cur).unwrap_or_else(|| "—".into());
    for g in &groups {
        for row_ in &g.rows {
            let link_w = sm(&format::count(row_.transaction_count))
                + if row_.href.is_some() {
                    tk.r(0.875)
                } else {
                    0.0
                };
            let cells: Vec<f32> = if austrian {
                vec![
                    smm(row_.code.as_deref().unwrap_or("")),
                    0.0,
                    link_w,
                    smm(&amount_s(row_)),
                ]
            } else if wide_cols {
                let inc = row_.key == "income";
                vec![
                    sm(&row_.label),
                    link_w,
                    sm(&if inc {
                        "—".into()
                    } else {
                        format::fiat(row_.proceeds, cur)
                    }),
                    sm(&if inc {
                        "—".into()
                    } else {
                        format::fiat(row_.cost, cur)
                    }),
                    smm(&model::signed_fiat(row_.amount.unwrap_or(0.0), cur)),
                ]
            } else {
                vec![
                    sm(&row_.label),
                    link_w,
                    smm(&model::signed_fiat(row_.amount.unwrap_or(0.0), cur)),
                ]
            };
            for (i, w) in cells.into_iter().enumerate() {
                content[i] = content[i].max(w);
            }
        }
    }
    let padded: Vec<f32> = content
        .iter()
        .enumerate()
        .map(|(i, w)| w + pad(i))
        .collect();
    // shadcn's `overflow-x-auto` container: the columns share the card's width, and below their
    // widest cells the table keeps them and scrolls sideways.
    let least: f32 = padded
        .iter()
        .enumerate()
        .filter(|(i, _)| !(austrian && *i == 1))
        .map(|(_, w)| *w)
        .sum::<f32>()
        + if austrian {
            2.0 * tk.r(PX) + tk.r(9.)
        } else {
            0.0
        };
    let (table_w, overflow) = crate::ui::table::fit(available, least);
    let widths = if austrian {
        // Preserve the financial columns and give the remaining space to the description.
        let mut widths = padded;
        widths[1] += table_w - widths.iter().sum::<f32>();
        widths
    } else {
        column_widths(&cols, &padded, table_w)
    };
    let cell = |i: usize, h: f32, content: El| {
        let mut b = row()
            .w(widths[i])
            .min_w(widths[i])
            .min_h(h)
            .center_y()
            .pl(if i == 0 { tk.r(EDGE) } else { tk.r(PX) })
            .pr(if i == n - 1 { tk.r(EDGE) } else { tk.r(PX) });
        if cols[i].right {
            b = b.justify_end();
        }
        b.child(content)
    };
    let mut head_row = crate::ui::table::head(tk);
    for (i, h) in heads.iter().enumerate() {
        head_row = head_row.child(cell(
            i,
            tk.r(crate::ui::table::HEAD_H),
            crate::ui::table::th_text(tk, h.clone()),
        ));
    }
    let mut body = col().w_full();
    let total: usize = groups
        .iter()
        .map(|g| g.rows.len() + usize::from(!g.title.is_empty()))
        .sum();
    let mut idx = 0;
    let row_h = tk.r(1.25) + tk.r(1.0) + 1.0;
    let border = |r: El, idx: usize| {
        if idx + 1 < total {
            r.border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .border_layout()
        } else {
            r
        }
    };
    for g in &groups {
        if !g.title.is_empty() {
            let r = row()
                .w_full()
                .px(tk.r(EDGE))
                .py(tk.r(0.375))
                .fill(tk.muted.alpha(0.4))
                .role("rowheader")
                .child(text(g.title.clone()).font(tk.txs(500.0)).color(tk.muted_fg));
            body = body.child(border(r, idx));
            idx += 1;
        }
        for row_ in &g.rows {
            let key = format!("rep-row-{}", row_.key);
            let mut r = row().w_full().hover(tk.muted.alpha(0.35));
            if austrian {
                let empty = row_.transaction_count == 0 && row_.amount.unwrap_or(0.0).abs() < 0.005;
                let ink = if row_.attention && !empty {
                    hexc(if tk.dark { "#fbbf24" } else { "#b45309" })
                } else if empty || !g.reported {
                    tk.muted_fg
                } else {
                    tk.fg
                };
                // Long field names must stay inside their column even when
                // the export controls share this row of cards.
                let mut desc = row()
                    .w_full()
                    .py(tk.r(0.5))
                    .gap(tk.r(0.375))
                    .center_y()
                    .child(
                        text(row_.label.clone())
                            .font(tk.tsm(400.0))
                            .color(ink)
                            .w(0.0)
                            .grow(1.)
                            .wrap(),
                    );
                if let Some(note) = &row_.note
                    && let Some(n) = info_note(
                        app,
                        tk,
                        layer,
                        &format!("{key}-note"),
                        &tr("reports:breakdown.about", &[("label", &row_.label)]),
                        std::slice::from_ref(note),
                    )
                {
                    desc = desc.child(n);
                }
                let amount = row_.display_amount(cur);
                let amount_font = tnum(tk.tsm(if g.reported { 500.0 } else { 400.0 }));
                r = r
                    .child(cell(
                        0,
                        row_h,
                        text(row_.code.clone().unwrap_or_default())
                            .font(tnum(tk.tsm(500.0)))
                            .color(ink),
                    ))
                    .child(cell(1, row_h, desc))
                    .child(cell(
                        2,
                        row_h,
                        transactions_link(tk, format!("{key}-link"), row_),
                    ))
                    .child(cell(
                        3,
                        row_h,
                        if let Some(amount) = amount {
                            sensitive(amount, amount_font, ink, hidden)
                        } else {
                            text("—").font(amount_font).color(ink)
                        },
                    ));
            } else {
                let inc = row_.key == "income";
                let gain = row_.amount.unwrap_or(0.0);
                let money = |v: f64| {
                    if inc {
                        "—".to_owned()
                    } else {
                        format::fiat(v, cur)
                    }
                };
                let muted = |s: String| {
                    if inc {
                        text(s).font(tnum(tk.tsm(400.0))).color(tk.muted_fg)
                    } else {
                        sensitive(s, tnum(tk.tsm(400.0)), tk.muted_fg, hidden)
                    }
                };
                let mut i = 0;
                r = r.child(cell(
                    i,
                    row_h,
                    text(row_.label.clone()).font(tk.tsm(400.0)).color(tk.fg),
                ));
                i += 1;
                r = r.child(cell(
                    i,
                    row_h,
                    transactions_link(tk, format!("{key}-link"), row_),
                ));
                i += 1;
                if wide_cols {
                    r = r.child(cell(i, row_h, muted(money(row_.proceeds))));
                    i += 1;
                    r = r.child(cell(i, row_h, muted(money(row_.cost))));
                    i += 1;
                }
                r = r.child(cell(
                    i,
                    row_h,
                    sensitive(
                        model::signed_fiat(gain, cur),
                        tnum(tk.tsm(500.0)),
                        gain_ink(tk, gain, false),
                        hidden,
                    ),
                ));
            }
            body = body.child(border(r.key(key), idx));
            idx += 1;
        }
    }
    let grid = col().w(table_w).role("table").child(head_row).child(body);
    card.child(crate::ui::table::hscroll_if(
        "rep-breakdown-scroll",
        title,
        overflow,
        grid,
    ))
}

// ---- Rules ----------------------------------------------------------------------------------

fn rules(tk: &Tk, r: &Report, open: bool) -> El {
    let title = t("reports:rules.title");
    let summary = r.rules_summary();
    let trigger = country::disclosure(tk, "rep-rules", open, title.clone())
        .label(format!("{title} · {summary}"))
        .child(
            row().grow(1.).min_w(0.).w(0.).justify_end().child(
                text(summary)
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .shrink()
                    .wrap(),
            ),
        )
        .on_press(|a: &mut App| {
            let ui = &mut a.reports.report;
            ui.show_rules = !ui.show_rules;
        });
    let section = col().w_full().child(trigger);
    if !open {
        return section;
    }
    let rate = model::tax_rate(r.tax_rate.as_deref());
    let facts: Vec<(String, String)> = if r.region() == Region::At {
        vec![
            (t("reports:rules.method"), model::method_label(&r.method)),
            (
                t("reports:rules.tax"),
                if !r.e1kv_applies() {
                    tr(
                        "reports:rules.taxBeforeE1kv",
                        &[("year", &model::E1KV_FIRST_TAX_YEAR.to_string())],
                    )
                } else if rate.is_empty() {
                    t("reports:rules.taxE1kv")
                } else {
                    tr("reports:rules.taxE1kvRate", &[("rate", &rate)])
                },
            ),
            (
                t("reports:rules.altbestand"),
                t("reports:rules.altbestandRule"),
            ),
            (t("reports:rules.taxYear"), t("reports:rules.taxYearAt")),
        ]
    } else {
        let mut v = vec![(t("reports:rules.method"), model::method_label(&r.method))];
        v.extend(r.holding_rule());
        v.push((t("reports:rules.tax"), t("reports:rules.noRate")));
        v.push((t("reports:rules.taxYear"), r.tax_year_rule()));
        v
    };
    let mut dl = col()
        .w_full()
        .px(tk.r(EDGE))
        .pt(tk.r(0.25))
        .pb(tk.r(0.75))
        .gap(tk.r(0.5));
    for (label, value) in facts {
        dl = dl.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .items_start()
                .child(
                    text(label)
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .w(tk.r(7.5))
                        .min_w(tk.r(7.5)),
                )
                .child(
                    text(value)
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0),
                ),
        );
    }
    if let Some((_, _, notes)) = &r.tax
        && !notes.is_empty()
    {
        dl = dl.child(
            text(t("reports:rules.notes"))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .mt(tk.r(0.375)),
        );
        for note in notes {
            dl = dl.child(
                text(note.clone())
                    .font(tk.tsm(400.))
                    .color(tk.muted_fg)
                    .w_full()
                    .wrap(),
            );
        }
    }
    dl = dl.child(row().w_full().justify_end().child(arrow_link(
        tk,
        "rep-books-link",
        &t("reports:rules.changeInSettings"),
        "/settings/book".into(),
    )));
    section.child(dl)
}

/// `useBlockingSourceCount` (lib/reportBlockers.ts): the bell's `source.refresh-failed`
/// conditions of blocking priority, i.e. the sources in the freshness snapshot that block
/// reports, one per source identity (`source_key`, else its label).
fn blocking_source_count(app: &App) -> usize {
    let Some(sources) = app
        .read("ui.freshness.status")
        .and_then(|f| f["sources"].as_array())
    else {
        return 0;
    };
    let mut seen = std::collections::BTreeSet::new();
    for s in sources {
        let identity = s["source_key"]
            .as_str()
            .filter(|k| !k.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                s["source_label"]
                    .as_str()
                    .filter(|l| !l.is_empty())
                    .map(|l| format!("label:{l}"))
            });
        if let Some(id) = identity.filter(|_| s["blocking_reports"] == true) {
            seen.insert(id);
        }
    }
    seen.len()
}

/// The same set as the period filter on Wallets & sources. A missing
/// result must not be interpreted as an empty list.
fn sources_behind(load: Option<&Load<Value>>) -> Option<Vec<&Value>> {
    let Some(Load::Ready(report)) = load else {
        return None;
    };
    Some(
        report["sources"]
            .as_array()?
            .iter()
            .filter(|s| coverage::needs_action(Some(s)))
            .collect(),
    )
}

fn coverage_provisional(load: Option<&Load<Value>>) -> bool {
    sources_behind(load).is_none_or(|b| !b.is_empty())
}

/// Only show a shared cutoff when it really explains every affected source.
/// A failed sync or a missing initial import can also require attention.
fn shared_cutoff(sources: &[&Value]) -> Option<String> {
    let day = coverage::day(sources.first()?["covered_through"].as_str())?;
    if sources.iter().all(|s| {
        coverage::state(s) == "behind"
            && s["covered_through"].as_str().and_then(|v| v.get(..10)) == Some(day.as_str())
    }) {
        coverage::format_day(Some(&day))
    } else {
        None
    }
}

/// Keep the reason beside the provisional figures. The filtered list
/// provides the individual dates and links to the affected wallets.
fn coverage_notice(app: &App, tk: &Tk) -> Option<El> {
    let (period, load, _) = app.reports.report.coverage.as_ref()?;
    if matches!(load, Load::Idle | Load::Loading) {
        return Some(lc::inline_status(
            tk,
            t("connections:coverage.report.loading"),
        ));
    }
    let affected = sources_behind(Some(load));
    let message = match &affected {
        Some(sources) if sources.is_empty() => return None,
        Some(sources) => {
            let end = coverage::format_day(Some(period)).unwrap_or_else(|| period.clone());
            if let Some(through) = shared_cutoff(sources) {
                tc(
                    "connections:coverage.report.through",
                    sources.len(),
                    &[("through", &through), ("end", &end)],
                )
            } else {
                tc(
                    "connections:coverage.report.incomplete",
                    sources.len(),
                    &[("end", &end)],
                )
            }
        }
        None => t("connections:coverage.report.unavailable"),
    };
    let mut line = row()
        .key("rep-coverage-notice")
        .w_full()
        .center_y()
        .gap(tk.r(0.625))
        .child(ic(&I::TRIANGLE_ALERT, tk.r(0.875), tk.warn.solid).a11y_hidden())
        .child(
            text(message)
                .role("status")
                .live_region(rune::LiveRegion::Polite)
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .shrink()
                .wrap(),
        );
    if affected.is_some() {
        line = line.child(arrow_link(
            tk,
            "rep-coverage-open",
            &t("connections:coverage.report.action"),
            coverage::search_route(true, Some(period)),
        ));
    }
    Some(line)
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_common_coverage_gap_gets_a_date() {
        let live = json!({"freshness_state":"behind", "covered_through":"2026-12-07T16:30:00Z"});
        let file = json!({"freshness_state":"behind", "covered_through":"2026-12-07"});
        let expected = coverage::format_day(Some("2026-12-07")).unwrap();
        assert_eq!(shared_cutoff(&[&live, &file]), Some(expected));
        for other in [
            json!({"freshness_state":"behind", "covered_through":"2026-12-06"}),
            json!({"freshness_state":"behind"}),
            json!({"freshness_state":"sync_failed", "covered_through":"2026-12-07"}),
            json!({"freshness_state":"never_imported"}),
        ] {
            assert_eq!(shared_cutoff(&[&live, &other]), None);
        }
    }

    #[test]
    fn unknown_or_behind_coverage_makes_reports_provisional() {
        assert!(coverage_provisional(None));
        assert!(coverage_provisional(Some(&Load::Loading)));
        assert!(coverage_provisional(Some(&Load::Failed("x".into()))));
        assert!(coverage_provisional(Some(&Load::Ready(json!({})))));
        let ok = Load::Ready(json!({"sources": [{"needs_action": false}]}));
        assert!(!coverage_provisional(Some(&ok)));
        let behind = Load::Ready(json!({"sources": [{"needs_action": true}]}));
        assert!(coverage_provisional(Some(&behind)));
        // 2026-11-17T00:00:00Z: a past year ends on its last day, the running one today.
        let now = 1_794_873_600.0;
        assert_eq!(super::super::report_period_end(2025, now), "2025-12-31");
        assert_eq!(super::super::report_period_end(2026, now), "2026-11-17");
    }
}
