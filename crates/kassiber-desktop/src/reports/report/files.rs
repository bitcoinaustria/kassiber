//! Report exports, their disclosure controls and the last export result.

use rune::{Cx, El, col, el, row, text};

use super::model::{Region, Report};
use super::view::hexc;
use super::widgets::{card, select_menu, select_trigger, toggle};
use super::{AUDIT_PARTS, Fmt, Popup, Status, StatusTone};
use crate::app::App;
use crate::format;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::reports::ledger::common as lc;
use crate::reports::viewer::pane;
use crate::theme::Tk;
use crate::txdetail::widgets::{self as w, Size, Variant};
use crate::ui::ic;
use crate::ui::oneline::{Cut, revealed, revealed_sensitive};
use crate::ui::table::EDGE;
use rune_kit::Placement;

/// The default format identifies the report. Choosing another format only
/// changes the open dialog, never the default for the next visit.
impl Fmt {
    fn report(self) -> Self {
        match self {
            Self::Xlsx | Self::Csv => Self::Pdf,
            Self::WealthXlsx | Self::WealthCsv => Self::WealthPdf,
            other => other,
        }
    }

    pub(super) fn pdf_preview(self) -> bool {
        matches!(self, Self::Pdf | Self::WealthPdf | Self::SummaryPdf)
    }
}

fn file_row(
    tk: &Tk,
    key: &'static str,
    glyph: &'static rune::Icon,
    title: &str,
    detail: String,
    active: Option<Fmt>,
    report: Option<Fmt>,
) -> El {
    let enabled = active.is_none() || report.is_none();
    let loading = active.is_some_and(|f| Some(f.report()) == report);
    let mut line = row()
        .key(key)
        .role("button")
        .label(format!("{} · {detail}", t(title)))
        .focusable(enabled)
        .disabled(!enabled)
        .w_full()
        .min_h(tk.r(2.625))
        .px(tk.r(EDGE))
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .center_y()
        .hover_group()
        .child(
            ic(glyph, tk.r(1.125), tk.muted_fg)
                .group_color(tk.fg)
                .a11y_hidden(),
        )
        .child(
            text(t(title))
                .font(tk.tsm(500.))
                .color(tk.fg)
                .min_w(0.)
                .grow(1.)
                .wrap(),
        )
        .child(
            text(detail)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .shrink()
                .wrap(),
        )
        .child(
            ic(
                if loading {
                    &I::HOURGLASS
                } else if report.is_none() {
                    &I::ARROW_UP_RIGHT
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(1.),
                tk.muted_fg,
            )
            .group_color(tk.fg)
            .a11y_hidden(),
        );
    if enabled {
        line = line
            .hover(tk.accent)
            .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                if let Some(fmt) = report {
                    a.reports.report.popup = None;
                    a.reports.report.full_report = false;
                    a.reports.report.include_proof = false;
                    a.reports.report.dialog = Some(fmt);
                    a.reports.report.dialog_press = tx
                        .press_point()
                        .map(|p| (p.window_x, p.window_y, a.clock.max(tx.clock()) + 0.6));
                } else {
                    a.navigate("/source-of-funds");
                }
            });
    } else if !loading {
        line = line.opacity(0.5);
    }
    line
}

pub(super) fn escape(a: &mut App) {
    if a.reports.report.split.maximized {
        a.reports.report.split.maximized = false;
    } else {
        dismiss(a);
    }
}

pub(super) fn dismiss(a: &mut App) {
    if a.reports
        .report
        .dialog
        .is_some_and(|fmt| fmt != Fmt::AuditPackage)
        && !a.prefs.hide_sensitive()
    {
        a.reports.return_to_export = Some("rep-files");
    }
    a.reports.report.split.maximized = false;
    super::print::dismiss_inline(a);
    a.reports.report.tables = None;
    a.reports.report.popup = None;
    a.reports.report.dialog = None;
    a.reports.report.full_report = false;
    a.reports.report.include_proof = false;
    a.reports.report.dialog_press = None;
}

fn select_format(a: &mut App, choice: Fmt) {
    let ui = &mut a.reports.report;
    if ui.dialog != Some(choice) {
        ui.include_proof = false;
        ui.popup = None;
        ui.dialog = Some(choice);
    }
}

fn formats(fmt: Fmt) -> &'static [(Fmt, &'static str)] {
    match fmt.report() {
        Fmt::Pdf => &[(Fmt::Pdf, "PDF"), (Fmt::Xlsx, "XLSX"), (Fmt::Csv, "CSV")],
        Fmt::WealthPdf => &[
            (Fmt::WealthPdf, "PDF"),
            (Fmt::WealthXlsx, "XLSX"),
            (Fmt::WealthCsv, "CSV"),
        ],
        Fmt::SummaryPdf => &[(Fmt::SummaryPdf, "PDF")],
        Fmt::YearHandoff => &[(Fmt::YearHandoff, "XLSX")],
        _ => &[],
    }
}

fn format_tabs(tk: &Tk, fmt: Fmt) -> El {
    let choices = formats(fmt);
    if let [(_, name)] = choices {
        return text(*name)
            .font(tk.txs(500.))
            .color(tk.muted_fg)
            .pl(tk.r(0.375));
    }
    let tabs = crate::ui::segmented(
        tk,
        choices
            .iter()
            .enumerate()
            .map(|(i, &(choice, name))| {
                let selected = fmt == choice;
                crate::ui::segment(tk, &format!("rep-format-{name}"), name.into(), selected)
                    .role("tab")
                    .focusable(selected)
                    .on_press(move |a: &mut App| select_format(a, choice))
                    .on_key(move |a: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
                        let n = choices.len();
                        let next = match ev.key {
                            rune::Key::Left => (i + n - 1) % n,
                            rune::Key::Right => (i + 1) % n,
                            rune::Key::Home => 0,
                            rune::Key::End => n - 1,
                            _ => return false,
                        };
                        select_format(a, choices[next].0);
                        tx.focus(format!("rep-format-{}", choices[next].1), true);
                        true
                    })
            })
            .collect(),
    )
    .role("tablist")
    .label(t("reports:files.format"));
    row().min_w(0.).scroll_x().child(tabs)
}

/// Use the existing page heading for the open document. Keep the period
/// visible there only when its picker is out of sight.
pub(crate) fn document_title(app: &App) -> Option<String> {
    let ui = &app.reports.report;
    let fmt = ui.dialog?;
    if fmt == Fmt::AuditPackage || app.prefs.hide_sensitive() {
        return None;
    }
    let data = ui.current()?.ready()?;
    let year = super::effective_year(app)?;
    if data["year"] != year {
        return None;
    }
    let key = match fmt.report() {
        Fmt::Pdf => {
            if ui.full_report
                || super::model::region(data["jurisdictionCode"].as_str()?) != Region::At
            {
                return Some(t("reports:files.allYears"));
            }
            if data["e1kvApplies"] == false {
                return Some(t("reports:files.tax.title"));
            }
            "reports:files.tax.title"
        }
        Fmt::WealthPdf => "reports:files.wealth.title",
        Fmt::SummaryPdf => "reports:files.summary.title",
        Fmt::YearHandoff => "reports:files.handoff.title",
        _ => return None,
    };
    let title = t(key);
    if !ui.split.maximized {
        return Some(title);
    }
    let period = if fmt.report() == Fmt::WealthPdf {
        crate::reports::ledger::exit_tax::format_display(
            &super::resolved_wealth_date(ui, year),
            crate::i18n::lang(),
        )
    } else {
        super::model::period_label(data, year)
    };
    Some(format!("{title} · {period}"))
}

fn document_close(tk: &Tk) -> El {
    crate::ui::button::icon_button(
        tk,
        "rep-document-close",
        Variant::Ghost,
        tk.r(1.75),
        &I::X,
        tk.r(0.875),
        t("common:actions.close"),
    )
    .on_press(dismiss)
}

fn document_bar(
    tk: &Tk,
    fmt: Fmt,
    maximized: bool,
    action: El,
    tools: Option<El>,
    narrow: bool,
) -> El {
    let toggle = crate::ui::button::icon_button(
        tk,
        "rep-document-max",
        Variant::Ghost,
        tk.r(1.75),
        &I::SLIDERS_HORIZONTAL,
        tk.r(0.875),
        t(if maximized {
            "reports:files.restoreOptions"
        } else {
            "reports:files.hideOptions"
        }),
    )
    .expanded(!maximized)
    .on_press(|a: &mut App, tx: &mut rune::Tx| {
        tx.instant();
        let ui = &mut a.reports.report;
        ui.popup = None;
        ui.split.maximized = !ui.split.maximized;
    });
    let left = pane::bar(tk).child(toggle).child(format_tabs(tk, fmt));
    let actions = row()
        .center_y()
        .gap(tk.r(0.25))
        .shrink_by(0.)
        .child(action)
        .child(document_close(tk));
    let space = || el().grow(1.).min_w(0.);
    if narrow {
        col()
            .w_full()
            .shrink_by(0.)
            .child(left.child(space()).child(actions))
            .child(pane::bar(tk).justify_center().children(tools))
    } else {
        left.child(space())
            .children(tools)
            .child(space())
            .child(actions)
    }
}

fn export_actions(app: &App, tk: &Tk, fmt: Fmt, title: &str, enabled: bool) -> El {
    let saved = fmt.pdf_preview() && super::print::just_saved(app, title);
    if let Some(button) = super::print::inline_action(app, tk, enabled && !saved) {
        return button;
    }
    let enabled = enabled && !super::print::single_names(app);
    let label = if saved {
        "reports:print.done"
    } else if super::sheets::draft(app) {
        "reports:print.saveDraft"
    } else if fmt.pdf_preview() {
        "reports:print.save"
    } else {
        "reports:files.export"
    };
    let mut export = w::button(
        tk,
        "rep-export-confirm",
        Variant::Default,
        Size::Sm,
        Some(if saved { &I::CHECK } else { &I::DOWNLOAD }),
        &t(label),
        enabled && !saved,
    );
    if enabled && !saved {
        export = export.on_press(move |a: &mut App| {
            if a.reports.report.dialog == Some(fmt) {
                super::export(a, fmt);
                dismiss(a);
            }
        });
    }
    export
}

/// A checkbox row: `flex cursor-pointer items-center gap-2 rounded-md px-1 py-1 text-xs
/// hover:bg-muted`.
fn check_row(
    tk: &Tk,
    key: String,
    label: &str,
    trailing: Option<&str>,
    on: bool,
    toggle_: impl Fn(&mut App) + 'static,
) -> El {
    let mut r = row()
        .key(key)
        .w_full()
        .px(tk.r(0.25))
        .py(tk.r(0.25))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .hover(tk.muted)
        .role("checkbox")
        .checked(on)
        .label(label.to_owned())
        .focusable(true)
        .on_press(toggle_)
        .child(crate::ui::check_box(tk, on))
        .child(
            revealed(label, Cut::Middle)
                .font(tk.txs(400.0))
                .color(tk.fg)
                .grow(1.0)
                .min_w(0.0),
        );
    if let Some(tr) = trailing.filter(|s| !s.is_empty()) {
        r = r.child(text(tr.to_owned()).font(tk.t2xs(400.0)).color(tk.muted_fg));
    }
    r
}

/// The options' select-style dropdown trigger (`SelectTrigger` at `h-8`, `text-xs`): a leading
/// glyph, the value and a muted chevron, at one fixed width so the stacked fields line up.
fn field_trigger(
    tk: &Tk,
    key: &str,
    glyph: &'static rune::Icon,
    value: String,
    label: String,
    open: bool,
) -> El {
    let (fill, hover) = if tk.dark {
        (
            tk.input.alpha(tk.input.a * 0.3),
            tk.input.alpha(tk.input.a * 0.5),
        )
    } else {
        (tk.background, tk.accent)
    };
    row()
        .key(key.to_owned())
        .w(tk.r(9.5))
        .h(tk.r(2.0))
        .pl(tk.r(0.625))
        .pr(tk.r(0.5))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .border(1.0, if open { tk.ring } else { tk.input })
        .border_layout()
        .fill(fill)
        .hover(hover)
        .cursor(rune::Cursor::Pointer)
        .role("button")
        .label(label)
        .a11y_value(value.clone())
        .focusable(true)
        .child(ic(glyph, tk.r(0.875), tk.muted_fg))
        .child(
            text(value)
                .font(super::widgets::tnum(tk.txs(500.0)))
                .color(tk.fg)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(ic(
            if open {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            },
            tk.r(0.875),
            tk.muted_fg,
        ))
}

fn field_label(tk: &Tk, label: String) -> El {
    text(label)
        .font(tk.txs(500.))
        .color(tk.fg)
        .wrap()
        .shrink()
        .min_w(0.)
}

fn field_row(tk: &Tk, label: El, control: El) -> El {
    row()
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .justify_between()
        .child(label)
        .child(control.shrink_by(0.))
}

/// A switch line: a short name over a muted detail line, the switch on the right.
fn switch_row(
    tk: &Tk,
    key: &str,
    label: String,
    detail: String,
    on: bool,
    flip: impl Fn(&mut App) + 'static,
) -> El {
    row()
        .w_full()
        .gap(tk.r(0.75))
        .center_y()
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(tk.r(0.0625))
                .child(
                    text(label.clone())
                        .font(tk.txs(500.0))
                        .color(tk.fg)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(detail.clone())
                        .font(tk.t2xs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .w_full(),
                ),
        )
        .child(
            crate::ui::switch(tk, key, on, &label)
                .description(detail)
                .on_press(flip),
        )
}

/// Which wallet selection a checklist edits.
#[derive(Clone, Copy)]
enum Pick {
    Wealth,
    Summary,
}

impl Pick {
    fn get(self, a: &App) -> &Vec<String> {
        match self {
            Pick::Wealth => &a.reports.report.wealth.wallets,
            Pick::Summary => &a.reports.report.summary_wallets,
        }
    }
    fn get_mut(self, a: &mut App) -> &mut Vec<String> {
        match self {
            Pick::Wealth => &mut a.reports.report.wealth.wallets,
            Pick::Summary => &mut a.reports.report.summary_wallets,
        }
    }
    fn popup(self) -> Popup {
        match self {
            Pick::Wealth => Popup::WealthWallets,
            Pick::Summary => Popup::SummaryWallets,
        }
    }
    fn key(self) -> &'static str {
        match self {
            Pick::Wealth => "rep-wealth-wallets",
            Pick::Summary => "rep-wallets",
        }
    }
}

/// The wallet selection as one compact dropdown (`Alle (6) ▾`, `2 von 6 ▾`) whose menu is a
/// staged checklist. Only Apply replaces the preview and the export selection.
fn wallet_dropdown(app: &App, tk: &Tk, layer: &mut Vec<El>, pick: Pick, label: String) -> El {
    let ui = &app.reports.report;
    let wallets = ui.wallets.as_deref().unwrap_or(&[]);
    let sel = pick.get(app);
    let chosen = wallets.iter().filter(|w| sel.contains(&w.id)).count();
    let total = wallets.len();
    let value = if chosen >= total {
        tr(
            "reports:files.walletPicker.all",
            &[("count", &format::count(total))],
        )
    } else {
        tr(
            "reports:files.walletPicker.some",
            &[
                ("selected", &format::count(chosen)),
                ("total", &format::count(total)),
            ],
        )
    };
    let open = ui.popup == Some(pick.popup());
    let key = pick.key();
    let trigger = crate::ui::popup::trigger(
        field_trigger(
            tk,
            key,
            &I::WALLET,
            value,
            t("reports:files.walletPicker.choose"),
            open,
        ),
        crate::ui::popup::Kind::Menu,
        open,
        move |a: &mut App| {
            a.reports.report.wallet_draft = pick.get(a).clone();
            a.reports.report.wallet_filter = rune::TextEdit::new("");
            toggle(a, pick.popup());
        },
    );
    if open {
        let filter = ui.wallet_filter.text.trim().to_lowercase();
        let search = t("reports:files.walletPicker.search");
        let input = rune_kit::TextInput::new(&ui.wallet_filter)
            .label(search.clone())
            .placeholder(search)
            .leading_icon(&I::SEARCH)
            .leading_icon_size(tk.r(0.875))
            .height(tk.r(2.))
            .text_style(tk.tsm(400.))
            .on_edit(|a: &mut App| &mut a.reports.report.wallet_filter)
            .on_change(|_: &mut App, tx: &mut rune::Tx| {
                tx.scroll_to_instant("rep-pick-list", 0., 0.)
            })
            .build(&tk.kit())
            .key("rep-pick-search")
            .w_full();
        let selected = &ui.wallet_draft;
        let mut ids = Vec::new();
        let mut list = col()
            .key("rep-pick-list")
            .w_full()
            .max_h((crate::shell::window_h(app) - tk.r(15.)).clamp(tk.r(4.), tk.r(17.)))
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            });
        for (i, wallet) in wallets.iter().enumerate().filter(|(_, w)| {
            w.label.to_lowercase().contains(&filter) || w.chain.to_lowercase().contains(&filter)
        }) {
            let id = wallet.id.clone();
            ids.push(id.clone());
            list = list.child(check_row(
                tk,
                format!("rep-pick-{i}"),
                &wallet.label,
                Some(&wallet.chain),
                selected.contains(&id),
                move |a| {
                    let draft = &mut a.reports.report.wallet_draft;
                    if draft.contains(&id) {
                        draft.retain(|entry| *entry != id)
                    } else {
                        draft.push(id.clone())
                    }
                },
            ));
        }
        if ids.is_empty() {
            list = list.child(
                text(t("reports:files.walletPicker.empty"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .padding(tk.r(0.5)),
            );
        }
        let tools = row()
            .w_full()
            .center_y()
            .justify_between()
            .child(
                w::button(
                    tk,
                    "rep-pick-all",
                    Variant::Ghost,
                    Size::Xs,
                    None,
                    &t(if filter.is_empty() {
                        "reports:files.wealth.selectAll"
                    } else {
                        "reports:files.walletPicker.matches"
                    }),
                    !ids.is_empty(),
                )
                .on_press(move |a: &mut App| {
                    let draft = &mut a.reports.report.wallet_draft;
                    for id in &ids {
                        if !draft.contains(id) {
                            draft.push(id.clone());
                        }
                    }
                }),
            )
            .child(
                w::button(
                    tk,
                    "rep-pick-clear",
                    Variant::Ghost,
                    Size::Xs,
                    None,
                    &t("reports:files.walletPicker.clear"),
                    !selected.is_empty(),
                )
                .on_press(|a: &mut App| a.reports.report.wallet_draft.clear()),
            );
        let count = tr(
            "reports:files.walletPicker.some",
            &[
                ("selected", &format::count(selected.len())),
                ("total", &format::count(total)),
            ],
        );
        let footer = row()
            .w_full()
            .center_y()
            .justify_between()
            .child(text(count).font(tk.txs(500.)).color(tk.muted_fg))
            .child(
                w::button(
                    tk,
                    "rep-pick-apply",
                    Variant::Default,
                    Size::Sm,
                    None,
                    &t("reports:files.walletPicker.apply"),
                    !selected.is_empty(),
                )
                .on_press(move |a: &mut App| {
                    if !a.reports.report.wallet_draft.is_empty() {
                        let new = std::mem::take(&mut a.reports.report.wallet_draft);
                        *pick.get_mut(a) = new;
                        a.reports.report.popup = None;
                    }
                }),
            );
        let surface = crate::shell::glass(
            tk,
            col()
                .key("rep-pick-panel")
                .role("dialog")
                .label(label.clone())
                .w(tk
                    .r(22.)
                    .min(rune::memo::layout_size("sh-root").map_or(850., |[w, _]| w) - tk.r(2.)))
                .gap(tk.r(0.5))
                .padding(tk.r(0.75))
                .child(input)
                .child(tools)
                .child(list)
                .child(footer),
        )
        .modal(true, super::widgets::close)
        .focus_return(key);
        layer.push(rune_kit::scrim("rep-pick-scrim", super::widgets::close));
        layer.push(crate::shell::anchored(
            tk,
            surface,
            key,
            Placement::BottomEnd,
            4.,
        ));
    }
    field_row(tk, field_label(tk, label), trigger)
}

/// Open or close the cutoff calendar, starting on the selected date's month.
fn toggle_calendar(a: &mut App, year: i32) {
    let ui = &mut a.reports.report;
    if ui.popup == Some(Popup::WealthDate) {
        ui.popup = None;
    } else {
        let (y, m, _) =
            crate::reports::ledger::exit_tax::parse_iso(&super::resolved_wealth_date(ui, year));
        ui.wealth.month = (y, m);
        ui.wealth.cal_view = super::CalView::Days;
        ui.popup = Some(Popup::WealthDate);
    }
}

/// A 12-year page `[start, end]` covering `viewed` without dipping below Bitcoin's 2009 genesis
/// year unless the user stepped there explicitly.
fn year_page(viewed: i32, anchor: i32) -> (i32, i32) {
    let top = anchor.max(viewed);
    let offset = (top - viewed).div_euclid(12) * 12;
    let end = top - offset;
    let start = (end - 11).max(2009);
    (start, start + 11)
}

/// The cutoff calendar dropdown: scaling quick picks (`Heute` + `31. Dez. <shown year>`) on top,
/// independent Month ▾ and Year ▾ triggers in the header, and a fixed-height body switching
/// cleanly between days (6 weeks), 12 months, and 12 years at once.
fn wealth_calendar(app: &App, tk: &Tk, year: i32) -> El {
    use super::CalView;
    use crate::i18n::lang;
    use crate::reports::ledger::exit_tax::{
        days_in_month, first_weekday, format_display, months, months_short, parse_iso, weekdays,
    };
    let ui = &app.reports.report;
    let (vy, vm) = ui.wealth.month;
    let view = ui.wealth.cal_view;
    let resolved = super::resolved_wealth_date(ui, year);
    let selected = parse_iso(&resolved);
    let today = parse_iso("");
    let (yr_start, yr_end) = year_page(vy, today.0.max(year));
    let cell_w = tk.r(2.25);
    let gap = tk.r(0.25);
    let grid_w = cell_w * 7.0 + gap * 6.0;

    // Quick picks: two universal actions that scale to any multi-year history — Today, plus
    // 31 Dec of whichever year is currently viewed in the calendar.
    let chip_w = (grid_w - gap) / 2.0;
    let chip = |key: &str, label: String, iso: String| {
        crate::ui::chip(tk, key, &label, resolved == iso)
            .w(chip_w)
            .on_press(move |a: &mut App| {
                a.reports.report.wealth.as_of = iso.clone();
                a.reports.report.popup = None;
            })
    };
    let today_iso = super::today_iso();
    let viewed_ye = format!("{vy:04}-12-31");
    let presets = row()
        .w(grid_w)
        .gap(gap)
        .role("group")
        .label(t("reports:files.wealth.calendar.quickPicks"))
        .child(chip(
            "rep-wealth-preset-today",
            t("reports:files.wealth.today"),
            today_iso,
        ))
        .child(chip(
            "rep-wealth-preset-ye",
            tr("reports:files.wealth.yearEnd", &[("year", &vy.to_string())]),
            viewed_ye,
        ));

    // Header: ‹ [Month ▾] [Year ▾] › (or ‹ [2015–2026 ▾] › in the 12-year view).
    let step = move |a: &mut App, delta: i32| {
        let w = &mut a.reports.report.wealth;
        let (y, m) = w.month;
        match w.cal_view {
            CalView::Days => {
                let total = (y * 12 + m as i32 + delta).max(2009 * 12);
                w.month = (total.div_euclid(12), total.rem_euclid(12) as u32);
            }
            CalView::Months => {
                w.month = ((y + delta).max(2009), m);
            }
            CalView::Years => {
                w.month = ((y + delta * 12).max(2009), m);
            }
        }
    };
    let nav = |key: &str, glyph: &'static rune::Icon, label: String, delta: i32| {
        w::icon_button(
            tk,
            key.to_owned(),
            Variant::Ghost,
            tk.r(2.0),
            glyph,
            tk.r(1.0),
            label,
        )
        .on_press(move |a: &mut App| step(a, delta))
    };
    let (prev_label, next_label) = match view {
        CalView::Days => (
            t("reports:files.wealth.calendar.previousMonth"),
            t("reports:files.wealth.calendar.nextMonth"),
        ),
        CalView::Months => (
            t("reports:files.wealth.calendar.previousYear"),
            t("reports:files.wealth.calendar.nextYear"),
        ),
        CalView::Years => (
            t("reports:files.wealth.calendar.previousYears"),
            t("reports:files.wealth.calendar.nextYears"),
        ),
    };
    // Month ▾ / Year ▾: a toolbar button with its chevron, in the secondary fill while its grid
    // is open.
    let cap_pill =
        |key: &str, text_val: String, aria_label: String, active: bool, on_click: fn(&mut App)| {
            crate::ui::button::button_trailing(
                tk,
                key,
                if active {
                    Variant::Outline
                } else {
                    Variant::Ghost
                },
                Size::Sm,
                None,
                &text_val,
                if active {
                    &I::CHEVRON_UP
                } else {
                    &I::CHEVRON_DOWN
                },
                true,
            )
            .label(aria_label)
            .a11y_value(text_val.clone())
            .expanded(active)
            .on_press(on_click)
        };
    let center_ctrl = match view {
        CalView::Years => cap_pill(
            "rep-wealth-cal-year-range",
            format!("{yr_start}–{yr_end}"),
            t("reports:files.wealth.calendar.backToDays"),
            true,
            |a: &mut App| a.reports.report.wealth.cal_view = CalView::Days,
        ),
        CalView::Days | CalView::Months => row()
            .gap(tk.r(0.25))
            .center_y()
            .child(cap_pill(
                "rep-wealth-cal-month",
                months(lang())[vm as usize].to_owned(),
                if view == CalView::Months {
                    t("reports:files.wealth.calendar.backToDays")
                } else {
                    t("reports:files.wealth.calendar.chooseMonth")
                },
                view == CalView::Months,
                |a: &mut App| {
                    let w = &mut a.reports.report.wealth;
                    w.cal_view = if w.cal_view == CalView::Months {
                        CalView::Days
                    } else {
                        CalView::Months
                    };
                },
            ))
            .child(cap_pill(
                "rep-wealth-cal-year",
                vy.to_string(),
                t("reports:files.wealth.calendar.chooseYear"),
                false,
                |a: &mut App| a.reports.report.wealth.cal_view = CalView::Years,
            )),
    };
    let header = row()
        .w(grid_w)
        .center_y()
        .justify_between()
        .child(nav("rep-wealth-cal-prev", &I::CHEVRON_LEFT, prev_label, -1))
        .child(center_ctrl)
        .child(nav("rep-wealth-cal-next", &I::CHEVRON_RIGHT, next_label, 1));

    // The weekday row plus six weeks: the month and 12-year grids fill the exact same box.
    let weekday_h = tk.r(1.5);
    let body_h = weekday_h + cell_w * 6.0 + gap * 5.0;
    let body = match view {
        CalView::Months => {
            let mcell_w = (grid_w - gap * 2.0) / 3.0;
            let mcell_h = (body_h - gap * 3.0) / 4.0;
            let mut grid = col()
                .w(grid_w)
                .h(body_h)
                .gap(gap)
                .role("grid")
                .label(vy.to_string())
                .focus_group();
            for r in 0..4u32 {
                let mut line = row().gap(gap);
                for c in 0..3u32 {
                    let m = r * 3 + c;
                    let is_sel = (vy, m) == (selected.0, selected.1);
                    let is_now = (vy, m) == (today.0, today.1);
                    let mut b = row()
                        .key(format!("rep-wealth-month-{m}"))
                        .size(mcell_w, mcell_h)
                        .center()
                        .radius(tk.r(0.375))
                        .cursor(rune::Cursor::Pointer)
                        .role("button")
                        .label(format!("{} {vy}", months(lang())[m as usize]))
                        .checked(is_sel)
                        .focusable(true)
                        .focus_selected(is_sel || (!is_sel && m == vm))
                        .on_press(move |a: &mut App| {
                            let w = &mut a.reports.report.wealth;
                            w.month = (w.month.0, m);
                            w.cal_view = CalView::Days;
                        });
                    b = if is_sel {
                        b.fill(crate::ui::button::soft_fill(tk))
                    } else if is_now {
                        b.hover(tk.accent).border(1.0, tk.ring).border_layout()
                    } else {
                        b.hover(tk.accent)
                    };
                    line = line.child(
                        b.child(
                            text(months_short(lang())[m as usize])
                                .font(tk.tsm(if is_sel { 600.0 } else { 400.0 }))
                                .color(tk.fg),
                        ),
                    );
                }
                grid = grid.child(line);
            }
            grid
        }
        CalView::Years => {
            let ycell_w = (grid_w - gap * 2.0) / 3.0;
            let ycell_h = (body_h - gap * 3.0) / 4.0;
            let mut grid = col()
                .w(grid_w)
                .h(body_h)
                .gap(gap)
                .role("grid")
                .label(format!("{yr_start}–{yr_end}"))
                .focus_group();
            for r in 0..4i32 {
                let mut line = row().gap(gap);
                for c in 0..3i32 {
                    let y = yr_start + r * 3 + c;
                    let is_sel = y == selected.0;
                    let is_now = y == today.0;
                    let mut b = row()
                        .key(format!("rep-wealth-year-{y}"))
                        .size(ycell_w, ycell_h)
                        .center()
                        .radius(tk.r(0.375))
                        .cursor(rune::Cursor::Pointer)
                        .role("button")
                        .label(y.to_string())
                        .checked(is_sel)
                        .focusable(true)
                        .focus_selected(is_sel || (!is_sel && y == vy))
                        .on_press(move |a: &mut App| {
                            let w = &mut a.reports.report.wealth;
                            w.month = (y, w.month.1);
                            w.cal_view = CalView::Days;
                        });
                    b = if is_sel {
                        b.fill(crate::ui::button::soft_fill(tk))
                    } else if is_now {
                        b.hover(tk.accent).border(1.0, tk.ring).border_layout()
                    } else {
                        b.hover(tk.accent)
                    };
                    line = line.child(
                        b.child(
                            text(y.to_string())
                                .font(super::widgets::tnum(tk.tsm(if is_sel || is_now {
                                    600.0
                                } else {
                                    400.0
                                })))
                                .color(tk.fg),
                        ),
                    );
                }
                grid = grid.child(line);
            }
            grid
        }
        CalView::Days => {
            let weekday_row = row()
                .w(grid_w)
                .h(weekday_h)
                .gap(gap)
                .a11y_hidden()
                .children(weekdays(lang()).map(|d| {
                    row()
                        .w(cell_w)
                        .h(weekday_h)
                        .center()
                        .child(text(d).font(tk.txs(500.0)).color(tk.muted_fg))
                }));
            // Six full weeks: the neighbouring months' days fill the edges, muted but pickable.
            let first = first_weekday(vy, vm) as i32;
            let n = days_in_month(vy, vm) as i32;
            let (py, pm) = if vm == 0 { (vy - 1, 11) } else { (vy, vm - 1) };
            let (ny, nm) = if vm == 11 { (vy + 1, 0) } else { (vy, vm + 1) };
            let pn = days_in_month(py, pm) as i32;
            let mut weeks = col()
                .gap(gap)
                .role("grid")
                .label(format!("{} {vy}", months(lang())[vm as usize]))
                .focus_group();
            for wk in 0..6 {
                let mut week = row().gap(gap);
                for wd in 0..7 {
                    let off = wk * 7 + wd - first;
                    let (y, m, d, inside) = if off < 0 {
                        (py, pm, (pn + off + 1) as u32, false)
                    } else if off >= n {
                        (ny, nm, (off - n + 1) as u32, false)
                    } else {
                        (vy, vm, (off + 1) as u32, true)
                    };
                    let before_floor = y < 2009;
                    let iso = format!("{y:04}-{:02}-{d:02}", m + 1);
                    let is_sel = !before_floor && (y, m, d) == selected;
                    let is_today = !before_floor && (y, m, d) == today;
                    let ink = if is_sel || inside {
                        tk.fg
                    } else if before_floor {
                        tk.muted_fg.alpha(tk.muted_fg.a * 0.25)
                    } else {
                        tk.muted_fg.alpha(tk.muted_fg.a * 0.55)
                    };
                    let mut b = row()
                        .key(if inside {
                            format!("rep-wealth-day-{d}")
                        } else {
                            format!("rep-wealth-day-{iso}")
                        })
                        .size(cell_w, cell_w)
                        .center()
                        .radius(tk.r(0.375));
                    if before_floor {
                        b = b.a11y_hidden();
                    } else {
                        b = b
                            .cursor(rune::Cursor::Pointer)
                            .role("button")
                            .label(format_display(&iso, lang()))
                            .checked(is_sel)
                            .focusable(true)
                            .focus_selected(is_sel)
                            .on_press(move |a: &mut App| {
                                let ui = &mut a.reports.report;
                                ui.wealth.as_of = iso.clone();
                                ui.popup = None;
                            });
                        b = if is_sel {
                            b.fill(crate::ui::button::soft_fill(tk))
                        } else if is_today {
                            b.hover(tk.accent).border(1.0, tk.ring).border_layout()
                        } else {
                            b.hover(tk.accent)
                        };
                    }
                    week = week.child(
                        b.child(
                            text(d.to_string())
                                .font(super::widgets::tnum(tk.tsm(if is_sel || is_today {
                                    600.0
                                } else {
                                    400.0
                                })))
                                .color(ink),
                        ),
                    );
                }
                weeks = weeks.child(week);
            }
            col().w(grid_w).h(body_h).child(weekday_row).child(weeks)
        }
    };
    crate::shell::glass(
        tk,
        col()
            .key("rep-wealth-cal")
            .role("dialog")
            .label(t("reports:files.wealth.pickDate"))
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .child(presets)
            .child(el().w(grid_w).h(1.0).fill(tk.border).a11y_hidden())
            .child(header)
            .child(body),
    )
}

fn wealth_options(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    region: Region,
    year: i32,
    picker: bool,
) -> El {
    let ui = &app.reports.report;
    let resolved = super::resolved_wealth_date(ui, year);
    let shown_date =
        crate::reports::ledger::exit_tax::format_display(&resolved, crate::i18n::lang());
    let open = ui.popup == Some(Popup::WealthDate);
    let date_btn = field_trigger(
        tk,
        "rep-wealth-date",
        &I::CALENDAR_DAYS,
        shown_date,
        t("reports:files.wealth.pickDate"),
        open,
    )
    .expanded(open)
    .on_press(move |a: &mut App| toggle_calendar(a, year))
    .on_key(
        move |a: &mut App, ev: &rune::KeyEvent, _tx: &mut rune::Tx| {
            if open || ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
                return false;
            }
            if matches!(ev.key, rune::Key::Down) {
                toggle_calendar(a, year);
                return true;
            }
            false
        },
    );
    if open {
        layer.push(rune_kit::scrim("rep-wealth-date-scrim", |a: &mut App| {
            a.reports.report.popup = None
        }));
        let surf = wealth_calendar(app, tk, year)
            .modal(true, |a: &mut App| a.reports.report.popup = None)
            .focus_return("rep-wealth-date");
        layer.push(crate::shell::anchored(
            tk,
            surf,
            "rep-wealth-date",
            Placement::BottomEnd,
            4.0,
        ));
    }
    let mut fields = col().w_full().gap(tk.r(0.5)).child(field_row(
        tk,
        field_label(tk, t("reports:files.wealth.asOf")),
        date_btn,
    ));
    if picker {
        fields = fields.child(wallet_dropdown(
            app,
            tk,
            layer,
            Pick::Wealth,
            t("reports:files.wealth.wallets"),
        ));
    }
    let mut switches = col().w_full().gap(tk.r(0.625));
    if region == Region::At {
        switches = switches.child(switch_row(
            tk,
            "rep-wealth-regime",
            t("reports:files.wealth.includeRegime"),
            t("reports:files.wealth.includeRegimeDetail"),
            ui.wealth.include_regime,
            |a: &mut App| {
                a.reports.report.wealth.include_regime = !a.reports.report.wealth.include_regime
            },
        ));
    }
    switches = switches
        .child(switch_row(
            tk,
            "rep-wealth-valuation",
            t("reports:files.wealth.includeValuation"),
            t("reports:files.wealth.includeValuationDetail"),
            ui.wealth.include_valuation,
            |a: &mut App| {
                a.reports.report.wealth.include_valuation =
                    !a.reports.report.wealth.include_valuation
            },
        ))
        .child(switch_row(
            tk,
            "rep-wealth-breakdown",
            t("reports:files.wealth.includeWallets"),
            t(
                if !ui.include_identifiers && !super::print::single_names(app) {
                    "reports:files.wealth.includeWalletsPrivate"
                } else {
                    "reports:files.wealth.includeWalletsDetail"
                },
            ),
            ui.wealth.include_wallets,
            |a: &mut App| {
                a.reports.report.wealth.include_wallets = !a.reports.report.wealth.include_wallets
            },
        ));
    let rule = || el().w_full().h(1.0).fill(tk.border).a11y_hidden();
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(fields)
        .child(rule())
        .child(switches)
}

fn balances_switch(
    tk: &Tk,
    key: &str,
    detail: &str,
    on: bool,
    flip: impl Fn(&mut App) + 'static,
) -> El {
    let label = t("reports:files.summary.coverToggle");
    let hint = t(detail);
    let control = crate::ui::switch(tk, key, on, &label)
        .description(hint.clone())
        .on_press(flip);
    field_row(tk, field_label(tk, label).help(hint), control).h(tk.r(2.))
}

fn summary_options(app: &App, tk: &Tk, layer: &mut Vec<El>, picker: bool) -> El {
    let ui = &app.reports.report;
    let mut body = col().w_full().gap(tk.r(0.875));
    if picker {
        body = body.child(wallet_dropdown(
            app,
            tk,
            layer,
            Pick::Summary,
            t("reports:files.summary.wallets"),
        ));
    }
    body.child(balances_switch(
        tk,
        "rep-cover",
        "reports:files.snapshotDetail",
        !ui.no_cover,
        |a| a.reports.report.no_cover = !a.reports.report.no_cover,
    ))
}

fn audit_options(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.reports.report;
    let whole_book = t("reports:files.audit.wholeBook");
    let saved_case = t("reports:files.audit.savedCase");
    let scope_label = if ui.audit.case_scope {
        saved_case.as_str()
    } else {
        whole_book.as_str()
    };
    let open = app.reports.report.popup == Some(Popup::AuditScope);
    let scope = crate::ui::popup::trigger(
        select_trigger(
            tk,
            "rep-audit-scope",
            Some(&t("reports:files.audit.scopeLabel")),
            scope_label,
            false,
            true,
            open,
        ),
        crate::ui::popup::Kind::Listbox,
        open,
        |a: &mut App| toggle(a, Popup::AuditScope),
    );
    if open {
        let w = cx
            .layout_size("rep-audit-scope")
            .map(|[w, _]| w)
            .unwrap_or(tk.r(8.0));
        let options = vec![
            ("active_profile".to_owned(), whole_book.clone(), false),
            (
                "source_funds_case".to_owned(),
                saved_case.clone(),
                ui.cases.is_empty(),
            ),
        ];
        let current = if ui.audit.case_scope {
            "source_funds_case"
        } else {
            "active_profile"
        };
        select_menu(
            tk,
            layer,
            "rep-audit-scope",
            w,
            options,
            current,
            false,
            |a: &mut App, v: &str| super::set_case_scope(a, v == "source_funds_case"),
        );
    }
    let mut scope_box = col()
        .w_full()
        .gap(tk.r(0.375))
        .child(
            text(t("reports:files.audit.scope"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg),
        )
        .child(row().child(scope));
    if ui.audit.case_scope {
        let open = app.reports.report.popup == Some(Popup::AuditCase);
        let current = ui
            .cases
            .iter()
            .find(|(id, _)| *id == ui.audit.case_id)
            .map(|(_, l)| l.clone());
        let trigger = select_trigger(
            tk,
            "rep-audit-case",
            Some(&t("reports:files.audit.case")),
            &current
                .clone()
                .unwrap_or_else(|| t("reports:files.audit.chooseCase")),
            current.is_none(),
            true,
            open,
        );
        let trigger = crate::ui::popup::trigger(
            trigger,
            crate::ui::popup::Kind::Listbox,
            open,
            |a: &mut App| toggle(a, Popup::AuditCase),
        );
        if open {
            let w = cx
                .layout_size("rep-audit-case")
                .map(|[w, _]| w)
                .unwrap_or(tk.r(8.0));
            let options = ui
                .cases
                .iter()
                .map(|(id, l)| (id.clone(), l.clone(), false))
                .collect();
            select_menu(
                tk,
                layer,
                "rep-audit-case",
                w,
                options,
                &ui.audit.case_id,
                false,
                |a: &mut App, v: &str| a.reports.report.audit.case_id = v.to_owned(),
            );
        }
        scope_box = scope_box.child(row().child(trigger));
    }
    let mut list = col().w_full().gap(tk.r(0.125)).role("list");
    for (i, part) in AUDIT_PARTS.iter().enumerate() {
        let on = ui.audit.include[i];
        list = list.child(check_row(
            tk,
            format!("rep-audit-part-{i}"),
            &t(part),
            None,
            on,
            move |a: &mut App| {
                a.reports.report.audit.include[i] = !a.reports.report.audit.include[i]
            },
        ));
    }
    col().w_full().gap(tk.r(0.75)).child(scope_box).child(
        col()
            .w_full()
            .gap(tk.r(0.25))
            .child(
                text(t("reports:files.audit.include"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            )
            .child(list),
    )
}

/// `Intl.DateTimeFormat(locale, {dateStyle: "medium"})` for an ISO timestamp.
fn medium_date(s: &str) -> String {
    let Some(day) = format::Day::parse(s) else {
        return s.to_owned();
    };
    if crate::i18n::lang().is_german() {
        let iso = day.iso();
        format!("{}.{}.{}", &iso[8..10], &iso[5..7], &iso[0..4])
    } else {
        day.long()
    }
}

/// A quarantined row's id, cut in the middle to about twenty characters' width so both
/// ends stay visible. The text node holds the whole id, so copying it and its accessibility
/// value keep every character; the whole id also shows on hover while it is cut. While
/// sensitive details are hidden it is blurred and has no hover.
fn txid_el(tk: &Tk, id: &str, hidden: bool) -> El {
    revealed_sensitive(
        id,
        Cut::Middle,
        rune::TextStyle::new(tk.r(0.75), 400.0).mono(),
        tk.muted_fg,
        hidden,
    )
    .max_w(tk.r(TXID_MAX_REM))
    .shrink()
}

/// The quarantine id's width cap: about 20 monospace characters at 0.75 rem.
const TXID_MAX_REM: f32 = 9.0;

/// `QuarantineExportBlockNotice`.
fn quarantine_notice(tk: &Tk, q: &super::Quarantine, draft_fmt: Option<Fmt>, hidden: bool) -> El {
    let amber = hexc(if tk.dark { "#fbbf24" } else { "#d97706" });
    let mut c = col()
        .w_full()
        .padding(tk.r(1.0))
        .gap(tk.r(0.75))
        .radius(tk.r(0.5))
        .border(1.0, hexc("#f59e0b").alpha(0.4))
        .border_layout()
        .fill(hexc("#f59e0b").alpha(0.1))
        .role("alert")
        .child(
            row()
                .w_full()
                .gap(tk.r(0.625))
                .items_start()
                .child(ic(&I::SHIELD_ALERT, tk.r(1.0), amber).mt(tk.r(0.125)))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(
                            text(tc(
                                "transactions:dashboard.export.blocked.title",
                                q.count,
                                &[],
                            ))
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .wrap()
                            .w_full(),
                        )
                        .child(
                            text(t("transactions:dashboard.export.blocked.body"))
                                .font(tk.txs(400.0).lh(tk.r(1.25)))
                                .color(tk.muted_fg)
                                .wrap()
                                .w_full()
                                .mt(tk.r(0.125)),
                        ),
                )
                .child(crate::shell::transient::dismiss(
                    tk,
                    "rep-quarantine-dismiss",
                    tk.muted_fg,
                    |a: &mut App| a.reports.report.status = None,
                )),
        );
    let mut list = col().w_full().gap(tk.r(0.25));
    for tx in q.rows.iter().take(5) {
        let id = tx["transaction_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| tx["transaction_ref"].as_str())
            .unwrap_or("");
        list = list.child(
            row()
                .w_full()
                .px(tk.r(0.5))
                .py(tk.r(0.375))
                .gap(tk.r(0.75))
                .center_y()
                .radius(tk.r(0.375))
                .fill(tk.background.alpha(0.6))
                .child(
                    text(medium_date(tx["occurred_at"].as_str().unwrap_or("")))
                        .font(super::widgets::tnum(tk.txs(400.0)))
                        .color(tk.muted_fg),
                )
                .child(
                    row()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.5))
                        .child(
                            revealed(tx["wallet"].as_str().unwrap_or(""), Cut::Middle)
                                .font(tk.txs(500.0))
                                .color(tk.fg),
                        )
                        .child(txid_el(tk, id, hidden)),
                )
                .child(
                    text(tx["reason"].as_str().unwrap_or("").to_owned())
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    c = c.child(list);
    if q.count > 5 {
        c = c.child(
            text(tc(
                "transactions:dashboard.export.blocked.more",
                q.count - 5,
                &[],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
        );
    }
    let mut actions = col().w_full().gap(tk.r(0.5)).child(
        row().child(
            w::button(
                tk,
                "rep-review-quarantine",
                Variant::Outline,
                Size::Sm,
                Some(&I::ARROW_UP_RIGHT),
                &t("transactions:dashboard.export.blocked.review"),
                true,
            )
            .on_press(|a: &mut App| a.navigate("/review")),
        ),
    );
    if let Some(fmt) = draft_fmt {
        actions = actions.child(draft_actions(
            tk,
            fmt,
            hidden,
            "rep-export-draft-quarantine",
        ));
    }
    c.child(actions)
}

fn draft_actions(tk: &Tk, fmt: Fmt, hidden: bool, key: &'static str) -> El {
    let mut actions = row().center_y().gap(tk.r(0.25));
    if !hidden && matches!(fmt, Fmt::Pdf | Fmt::WealthPdf | Fmt::SummaryPdf) {
        actions = actions.child(
            crate::ui::button::icon_button(
                tk,
                format!("{key}-preview"),
                Variant::Ghost,
                tk.r(2.),
                &I::EYE,
                tk.r(1.),
                t("reports:print.open"),
            )
            .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                tx.instant();
                super::print::open(a, fmt, true);
            }),
        );
    }
    actions.child(
        w::button(
            tk,
            key,
            Variant::Outline,
            Size::Sm,
            Some(&I::DOWNLOAD),
            &t("reports:files.exportDraft"),
            true,
        )
        .help(t("reports:files.draftHint"))
        .on_press(move |a: &mut App| super::export_draft(a, fmt)),
    )
}

/// `ExportStatus`: the outcome strip under the header.
fn export_status(app: &App, tk: &Tk, s: &Status) -> El {
    let (fill, ink) = match s.tone {
        StatusTone::Error => (tk.destructive.alpha(0.1), tk.destructive),
        StatusTone::Warning => (
            hexc("#f59e0b").alpha(0.1),
            hexc(if tk.dark { "#fde68a" } else { "#92400e" }),
        ),
        StatusTone::Success => (
            hexc("#10b981").alpha(0.1),
            hexc(if tk.dark { "#a7f3d0" } else { "#065f46" }),
        ),
    };
    let glyph = if s.tone == StatusTone::Success {
        &I::CIRCLE_CHECK
    } else {
        &I::TRIANGLE_ALERT
    };
    let mut body = col().grow(1.0).w(0.0).min_w(0.0).child(
        text(s.message.clone())
            .font(tk.tsm(400.0))
            .color(ink)
            .wrap()
            .w_full(),
    );
    if !s.notes.is_empty() {
        body = body.child(col().w_full().mt(tk.r(0.25)).gap(tk.r(0.125)).children(
            s.notes.iter().map(|n| {
                text(n.clone())
                    .font(tk.txs(400.0))
                    .color(ink)
                    .wrap()
                    .w_full()
            }),
        ));
    }
    if let Some(p) = &s.path {
        body = body.child(
            text(p.clone())
                .font(rune::TextStyle::new(tk.r(0.75), 400.0).mono().lh(tk.r(1.0)))
                .color(ink.alpha(ink.a * 0.8))
                // A path's file name is at the end: keep both ends.
                .truncate_middle()
                .w_full()
                .mt(tk.r(0.25))
                .help(p.clone()),
        );
    }
    if let Some(action) = &s.recovery {
        let (key, route) = match action {
            super::Recovery::Sources(labels) => {
                if !app.prefs.hide_sensitive() && !labels.is_empty() {
                    body = body.child(
                        text(tr(
                            "reports:files.error.affected",
                            &[("labels", &labels.join(", "))],
                        ))
                        .font(tk.tsm(500.))
                        .wrap_anywhere()
                        .w_full(),
                    );
                }
                ("reports:files.error.sources", "/connections")
            }
            super::Recovery::Review => ("reports:files.error.review", "/review"),
        };
        body = body.child(
            row().mt(tk.r(0.5)).child(
                w::button(
                    tk,
                    "rep-recovery",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t(key),
                    true,
                )
                .on_press(move |a: &mut App| a.navigate(route)),
            ),
        );
    }
    if let Some(fmt) = s.can_export_draft {
        body = body.child(
            draft_actions(tk, fmt, app.prefs.hide_sensitive(), "rep-export-draft").mt(tk.r(0.5)),
        );
    }
    // `toastopen`: Show in Finder (and Open for a saved copy) as quiet text actions under the
    // path, so the narrow Files column keeps the message's width.
    if s.tone != StatusTone::Error && !s.actions.is_empty() {
        body = body.child(
            crate::toastopen::links(tk, &s.actions, |a| format!("rep-export-{}", a.id))
                .mt(tk.r(0.375)),
        );
    }
    // Open: only for a desktop-local path while the status is not an error.
    let openable = s.open_path.clone().filter(|p| {
        s.tone != StatusTone::Error
            && (p.starts_with('/') || p.get(1..3).is_some_and(|x| x == ":\\" || x == ":/"))
    });
    let mut strip = row()
        .key("rep-export-status")
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.625))
        .gap(tk.r(0.75))
        .items_start()
        .fill(fill)
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .role(if s.tone == StatusTone::Error {
            "alert"
        } else {
            "status"
        })
        .child(ic(glyph, tk.r(1.0), ink).mt(tk.r(0.125)))
        .child(body);
    if let Some(path) = openable {
        let b = w::button(
            tk,
            "rep-export-open",
            Variant::Outline,
            Size::Xs,
            Some(&I::EXTERNAL_LINK),
            &t("common:actions.open"),
            true,
        )
        .on_press(move |a: &mut App| super::open_export(a, &path));
        strip = strip.child(b);
    }
    let _ = app;
    // Owner request over the web: the strip can be dismissed (the next export or leaving the
    // page clears it too).
    strip.child(crate::shell::transient::dismiss(
        tk,
        "rep-export-status-dismiss",
        ink,
        |a: &mut App| a.reports.report.status = None,
    ))
}

fn disclosure_scope(app: &App, tk: &Tk, menus: &mut Vec<El>, allow_once: bool) -> El {
    let ui = &app.reports.report;
    let (active, value, note) = if ui.include_identifiers {
        (
            "visit",
            "reports:files.scopeVisit",
            Some("reports:print.privacyDirect"),
        )
    } else if super::print::single_names(app) {
        ("once", "reports:files.scopeOnce", None)
    } else {
        (
            "hidden",
            "reports:files.scopeOff",
            ui.hidden_by_preview
                .then_some("reports:print.hiddenByPreview"),
        )
    };
    let label = t("reports:files.nameScope");
    let hint = t("reports:files.privacyModeHint");
    let key = "rep-names";
    let open = ui.popup == Some(Popup::NameScope);
    let trigger = crate::ui::popup::trigger(
        select_trigger(tk, key, None, &t(value), false, true, open)
            .label(label.clone())
            .description(hint.clone())
            .w(tk.r(9.5)),
        crate::ui::popup::Kind::Listbox,
        open,
        |a: &mut App| toggle(a, Popup::NameScope),
    );
    if open {
        let mut choices = vec![("hidden".into(), t("reports:files.scopeOff"), false)];
        if allow_once {
            choices.push(("once".into(), t("reports:files.scopeOnce"), false));
        }
        choices.push(("visit".into(), t("reports:files.untilLeave"), false));
        select_menu(
            tk,
            menus,
            key,
            tk.r(15.),
            choices,
            active,
            false,
            move |a, choice| {
                if choice == active {
                    return;
                }
                if choice == "once" {
                    if a.reports.report.include_identifiers {
                        super::print::limit_to_pdf(a);
                    } else {
                        super::print::toggle_names(a);
                    }
                } else {
                    if super::print::single_names(a) {
                        super::print::toggle_names(a);
                    }
                    a.reports.report.include_identifiers = choice == "visit";
                    a.reports.report.hidden_by_preview = false;
                }
            },
        );
    }
    let mut caption = field_label(tk, label).help(hint);
    if active != "hidden" {
        caption = caption.color(tk.warn.text);
    }
    col()
        .key("rep-privacy-bar")
        .w_full()
        .gap(tk.r(0.375))
        .child(field_row(tk, caption, trigger))
        .children(note.map(|key| {
            text(t(key))
                .font(tk.txs(400.))
                .color(tk.warn.text)
                .wrap()
                .w_full()
        }))
}

fn period_picker(
    app: &App,
    tk: &Tk,
    menus: &mut Vec<El>,
    r: &Report,
    year: i32,
    offers_full: bool,
) -> El {
    let label = t("reports:page.taxYear");
    let open = app.reports.report.popup == Some(Popup::ExportYear);
    let key = "rep-export-year";
    let full = offers_full && app.reports.report.full_report;
    let value = if full {
        t("reports:files.allPeriod")
    } else {
        r.year_label(year)
    };
    let in_toolbar = offers_full && !full && !r.e1kv_applies();
    let control = if in_toolbar {
        crate::ui::button::trigger(tk, key, Some(&I::CALENDAR_DAYS), &value, true)
            .role("combobox")
            .a11y_value(value)
    } else {
        select_trigger(tk, key, None, &value, false, true, open).w(tk.r(9.5))
    };
    let trigger = crate::ui::popup::trigger(
        control.label(label.clone()),
        crate::ui::popup::Kind::Listbox,
        open,
        |a: &mut App| toggle(a, Popup::ExportYear),
    );
    if open {
        let mut options = r
            .years(year)
            .into_iter()
            .map(|y| (y.to_string(), r.year_label(y), false))
            .collect::<Vec<_>>();
        if offers_full {
            options.insert(0, ("all".into(), t("reports:files.fullScope"), false));
        }
        let current = if full {
            "all".to_owned()
        } else {
            year.to_string()
        };
        select_menu(
            tk,
            menus,
            key,
            tk.r(if offers_full { 14. } else { 9.5 }),
            options,
            &current,
            true,
            move |a, v| {
                let all = offers_full && v == "all";
                if all != full {
                    // Switching between the annual form and the full history
                    // changes the export itself, including its disclosure scope.
                    super::print::dismiss_inline(a);
                    let ui = &mut a.reports.report;
                    ui.full_report = all;
                    ui.include_proof = false;
                    ui.include_identifiers = false;
                }
                if let Ok(y) = v.parse() {
                    super::set_year(a, y);
                }
            },
        );
    }
    if in_toolbar {
        trigger
    } else {
        field_row(tk, field_label(tk, label), trigger)
    }
}

/// Before the Austrian form included crypto fields, changing format cannot
/// produce it. Keep the period editable and offer the same year's workbook.
fn unavailable_year(app: &App, tk: &Tk, layer: &mut Vec<El>, r: &Report, year: i32) -> El {
    let period = period_picker(app, tk, layer, r, year, true);
    let explanation = tr(
        "reports:files.tax.noKennzahlen",
        &[("year", &super::model::E1KV_FIRST_TAX_YEAR.to_string())],
    );
    let workbook = w::button(
        tk,
        "rep-open-handoff",
        Variant::Outline,
        Size::Sm,
        Some(&I::FILE_SPREADSHEET),
        &tr(
            "reports:files.tax.openHandoff",
            &[("year", &r.year_label(year))],
        ),
        true,
    )
    .on_press(|a: &mut App| {
        select_format(a, Fmt::YearHandoff);
        a.reports.report.split.maximized = false;
    });
    col()
        .key("rep-document-workspace")
        .w_full()
        .h_full()
        .child(
            pane::bar(tk)
                .child(period)
                .child(el().grow(1.))
                .child(document_close(tk)),
        )
        .child(
            col()
                .key("rep-unavailable-year")
                .w_full()
                .grow(1.)
                .center()
                .padding(tk.page_pad())
                .gap(tk.r(0.875))
                .child(
                    text(explanation)
                        .role("status")
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .wrap(),
                )
                .child(workbook),
        )
}

pub(super) fn proof_options(app: &App, tk: &Tk, kind: &str) -> Option<El> {
    let ui = &app.reports.report;
    if !super::can_prove(ui, kind, false) {
        return None;
    }
    let chosen = ui.include_proof;
    let label = t("chrome:notifications.feedback.includeProof");
    let option = row()
        .key("rep-include-proof")
        .px(tk.r(0.25))
        .py(tk.r(0.25))
        .gap(tk.r(0.5))
        .center_y()
        .radius(tk.r(0.375))
        .hover(tk.muted)
        .role("checkbox")
        .checked(chosen)
        .label(label.clone())
        .focusable(true)
        .on_press(move |a: &mut App| {
            a.reports.report.include_proof = !chosen;
        })
        .child(crate::ui::check_box(tk, chosen))
        .child(text(label.clone()).font(tk.txs(400.)).color(tk.fg));
    let unsigned = chosen.then(|| crate::verify_qr::unsigned_note(tk));
    Some(
        col()
            .w_full()
            .gap(tk.r(0.25))
            .child(
                row()
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(option)
                    .child(crate::verify_qr::info(tk, &label, "proofInfoReport")),
            )
            .children(unsigned.flatten()),
    )
}

pub(super) fn export_view(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    r: &Report,
    year: i32,
    fmt: Fmt,
) -> Option<El> {
    use crate::reports::books::kit;
    let ui = &app.reports.report;
    let offers_full = fmt.report() == Fmt::Pdf && r.region() == Region::At;
    if offers_full && !ui.full_report && !r.e1kv_applies() {
        return Some(unavailable_year(app, tk, layer, r, year));
    }
    let picker = ui.wallets.as_ref().is_some_and(|w| !w.is_empty());
    let y = r.year_label(year);
    let mut menus = Vec::new();
    let (title, detail, blocked, options) = match fmt {
        Fmt::Pdf | Fmt::Xlsx | Fmt::Csv => {
            let detail = if offers_full && !ui.full_report {
                tr("reports:files.tax.e1kv", &[("year", &y)])
            } else {
                t("reports:files.tax.everyYear")
            };
            ("reports:files.tax.title", detail, false, None)
        }
        Fmt::WealthPdf | Fmt::WealthXlsx | Fmt::WealthCsv => (
            "reports:files.wealth.title",
            String::new(),
            !ui.valid_selection(fmt),
            Some(wealth_options(
                app,
                tk,
                &mut menus,
                r.region(),
                year,
                picker,
            )),
        ),
        Fmt::SummaryPdf => (
            "reports:files.summary.title",
            tr("reports:files.summary.detail", &[("year", &y)]),
            !ui.valid_selection(fmt),
            Some(summary_options(app, tk, &mut menus, picker)),
        ),
        Fmt::YearHandoff => (
            "reports:files.handoff.title",
            tr("reports:files.handoff.detail", &[("year", &y)]),
            false,
            None,
        ),
        Fmt::AuditPackage => (
            "reports:files.audit.title",
            t("reports:files.audit.detail"),
            ui.audit.case_scope && ui.audit.case_id.is_empty(),
            Some(audit_options(app, cx, tk, &mut menus)),
        ),
    };
    let pdf = fmt.pdf_preview() && !app.prefs.hide_sensitive();
    let table = super::sheets::supported(fmt) && !app.prefs.hide_sensitive();
    let inline = table || pdf;
    let has_period = matches!(fmt, Fmt::SummaryPdf | Fmt::YearHandoff) || offers_full;
    let display = if fmt.report() == Fmt::Pdf && (r.region() != Region::At || ui.full_report) {
        "reports:files.allYears"
    } else {
        title
    };
    let mut content = col()
        .w_full()
        .gap(tk.r(if inline { 0.625 } else { 1. }))
        .children((!inline).then(|| {
            if detail.is_empty() {
                text(t(display))
                    .help(detail.clone())
                    .font(tk.tbase(600.))
                    .color(tk.fg)
                    .pr(tk.r(1.5))
                    .wrap()
            } else {
                kit::dialog_header(tk, &t(display), &detail)
            }
        }))
        .children(has_period.then(|| period_picker(app, tk, &mut menus, r, year, offers_full)))
        .children((!inline && formats(fmt).len() > 1).then(|| format_tabs(tk, fmt)))
        .children(options);
    let (kind, _) = super::form_request(app, fmt, year, false);
    content = content.children(proof_options(app, tk, kind));
    if !ui.valid_selection(fmt) {
        content = content.child(
            text(t(if ui.wallet_error {
                "reports:files.scopeError"
            } else if ui.wallet_request.is_some() || ui.wallets.is_none() {
                "reports:files.scopeLoading"
            } else {
                "reports:files.scopeLost"
            }))
            .font(tk.txs(500.))
            .color(tk.warn.text)
            .wrap()
            .w_full(),
        );
    }
    if fmt != Fmt::AuditPackage {
        content = content
            .child(disclosure_scope(app, tk, &mut menus, inline && pdf))
            .children(
                (fmt == Fmt::Pdf && offers_full && !ui.full_report).then(|| {
                    balances_switch(
                        tk,
                        "rep-austrian-holdings",
                        "reports:files.tax.holdingsDetail",
                        ui.austrian_holdings,
                        |a| {
                            a.reports.report.austrian_holdings = !a.reports.report.austrian_holdings
                        },
                    )
                }),
            )
            .children(super::print::inline_notice(app, tk));
    }
    if app.prefs.hide_sensitive() && fmt != Fmt::AuditPackage {
        content = content.child(crate::ui::icon_note(
            tk,
            &I::INFO,
            tk.muted_fg,
            tk.muted_fg,
            t("reports:files.previewHidden"),
        ));
    }
    let actions = export_actions(app, tk, fmt, title, !blocked && ui.active.is_none());
    use crate::shell;
    const KEY: &str = "rep-export-dialog";
    let [w, h] = rune::memo::layout_size("sh-root").unwrap_or([850., 800.]);
    let scroll = col()
        .key("rep-export-scroll")
        .w_full()
        .min_h(0.)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    let inner = col()
        .key("rep-fields")
        .w_full()
        .padding(tk.r(if inline { 0.875 } else { 1.25 }))
        .child(content);
    if !inline {
        let width = tk.r(30.).min(w - tk.r(2.));
        let height = (shell::dialog_max_h(tk, h) - 2.).clamp(tk.r(12.), tk.r(46.));
        let top = shell::dialog_top_centered(tk, h, KEY);
        let close = crate::ui::button::icon_button(
            tk,
            "rep-export-dialog-close",
            Variant::Ghost,
            tk.r(1.75),
            &I::X,
            tk.r(0.875),
            t("common:actions.close"),
        )
        .on_press(dismiss)
        .pin(None, Some(tk.r(0.75)), Some(tk.r(0.75)), None);
        let body = col()
            .key(KEY)
            .w(width)
            .on_hover(|_: &mut App| {})
            .child(
                scroll
                    .max_h(height)
                    .child(inner.child(actions.pt(tk.r(1.)))),
            )
            .child(close);
        let mut dialog = col()
            .key("rep-export-modal")
            .pin(Some(0.), Some(0.), Some(0.), Some(0.))
            .role("dialog")
            .label(t(title))
            .description(detail)
            .modal(false, dismiss)
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .child(
                shell::sheet_backdrop(tk, "rep-export-scrim")
                    .on_press(dismiss)
                    .role("none")
                    .focusable(false)
                    .label(t("common:actions.close"))
                    .a11y_hidden(),
            )
            .child(shell::centered(
                shell::glass_dialog(tk, body),
                w,
                width,
                top,
            ));
        if let Some((x, y, _)) = ui.dialog_press {
            dialog = dialog.child(
                el().key("rep-export-repeat")
                    .absolute(x - 6., y - 6.)
                    .size(12., 12.)
                    .a11y_hidden()
                    .on_hover(|_: &mut App| {}),
            );
        }
        layer.push(dialog);
        layer.extend(menus);
        return None;
    }
    let [width, height] = cx.layout_size("app-main").unwrap_or([w, h]);
    let maxed = ui.split.maximized;
    // Keep format and file actions together. Only the PDF controls wrap
    // when the pane is too narrow for the German labels at this UI scale.
    let narrow = pdf && width < tk.r(if formats(fmt).len() > 1 { 42. } else { 35. });
    let height = (height - tk.r(if narrow { 5. } else { 2.5 })).max(1.);
    let min = tk.r(17.);
    let max = (width - tk.r(25.)).min(tk.r(30.));
    let initial = tk.r(18.5);
    let stacked = max < min;
    let left = if maxed {
        0.
    } else if stacked {
        width
    } else {
        ui.split
            .ratio
            .map_or(initial, |ratio| (ratio * width).round())
            .clamp(min, max)
    };
    let form_h = if stacked && !maxed {
        let limit = (height * 0.45).floor();
        cx.layout_size("rep-fields")
            .map_or(limit, |[_, h]| h.min(limit))
    } else {
        height
    };
    let doc_w = if stacked { width } else { width - left };
    let doc_h = if stacked && !maxed {
        height - form_h
    } else {
        height
    };
    let mut body = if stacked { col() } else { row() };
    body = body
        .key("rep-document-panes")
        .size(width, height)
        .instant_changes()
        .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT);
    if !maxed {
        layer.extend(menus);
        let form = col()
            .key("rep-options")
            .size(left, form_h)
            .shrink_by(0.)
            .child(scroll.grow(1.).h(0.).child(inner));
        body = body.child(form);
    }
    let name = if has_period && !ui.full_report {
        format!("{} · {y}", t(display))
    } else if fmt.report() == Fmt::WealthPdf {
        let date = super::resolved_wealth_date(ui, year);
        format!(
            "{} · {}",
            t(display),
            crate::reports::ledger::exit_tax::format_display(&date, crate::i18n::lang())
        )
    } else {
        t(display)
    };
    let mut doc = col()
        .key("rep-document")
        .role("tabpanel")
        .label(name.clone())
        .size(doc_w, doc_h)
        .min_w(0.)
        .fill(tk.background);
    let mut paper_h = doc_h;
    if maxed {
        let grant = if ui.include_identifiers {
            Some("reports:print.named")
        } else if super::print::single_names(app) {
            Some("reports:print.namedOnce")
        } else {
            None
        };
        let notice = super::print::inline_notice(app, tk);
        if grant.is_some() || notice.is_some() {
            doc = doc.child(
                col()
                    .key("rep-document-status")
                    .w_full()
                    .px(tk.r(0.75))
                    .py(tk.r(0.25))
                    .children(grant.map(|key| text(t(key)).font(tk.txs(500.)).color(tk.warn.text)))
                    .children(notice),
            );
            paper_h -= cx
                .layout_size("rep-document-status")
                .map_or(tk.r(1.75), |[_, h]| h);
        }
    }
    let paper_h = paper_h.max(1.);
    let (preview, tools) = if table {
        (super::sheets::view(app, tk, &name, doc_w, paper_h), None)
    } else {
        let paper = super::print::inline_page(app, tk, doc_w, paper_h);
        (paper.body, paper.toolbar)
    };
    body = body.child(doc.child(preview));
    if !stacked && !maxed {
        body = body.child(
            pane::Divider {
                left,
                min,
                max,
                width,
                initial,
            }
            .handle(
                tk,
                "rep-document-resize",
                "reports:files.resizeOptions",
                |a| &mut a.reports.report.split,
            ),
        );
    }
    // Guard the opening double click without covering the rest of the pane.
    if let Some((x, y, _)) = ui.dialog_press {
        layer.push(
            el().key("rep-export-repeat")
                .absolute(x - 6., y - 6.)
                .size(12., 12.)
                .a11y_hidden()
                .on_hover(|_: &mut App| {}),
        );
    }
    Some(
        col()
            .key("rep-document-workspace")
            .w_full()
            .h_full()
            .instant_changes()
            .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .child(document_bar(tk, fmt, maxed, actions, tools, narrow))
            .child(body),
    )
}

pub fn panel(app: &App, tk: &Tk, layer: &mut Vec<El>, r: &Report, year: i32) -> El {
    let ui = &app.reports.report;
    let title = t("reports:files.title");
    // A grant can span multiple dialogs. Make it visible and revocable
    // even after closing the dialog that enabled it.
    let grant = ui.include_identifiers.then(|| {
        w::button(
            tk,
            "rep-revoke",
            Variant::Ghost,
            Size::Xs,
            Some(&I::EYE),
            &super::print::names_status(true),
            true,
        )
        .fill(tk.warn.bg)
        .child(ic(&I::X, tk.r(0.75), tk.warn.text).a11y_hidden())
        .label(t("reports:files.revoke"))
        .help(t("reports:files.revoke"))
        .on_press(|a: &mut App| {
            a.reports.report.include_identifiers = false;
            a.reports.report.hidden_by_preview = false;
        })
    });
    let action = if app.reports.comparison.is_some() {
        lc::inline_status(tk, t("chrome:notifications.feedback.comparingPdf"))
    } else {
        w::button(
            tk,
            "rep-compare-pdf",
            Variant::Ghost,
            Size::Xs,
            Some(&I::FILE_CHECK),
            &t("chrome:notifications.feedback.comparePdf"),
            true,
        )
        .help(t("chrome:notifications.feedback.comparePdfHelp"))
        .on_press(crate::reports::compare::pick)
    };
    let head = lc::card_head(tk, title.clone(), None, Some(action));
    let mut reports = card(tk, "rep-files")
        .role("region")
        .label(title)
        .child(head)
        .children(grant);
    match &ui.status {
        Some(s) if s.year == year => {
            reports = match &s.quarantine {
                Some(q) => reports.child(
                    col()
                        .w_full()
                        .padding(tk.r(0.75))
                        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                        .border_layout()
                        .child(quarantine_notice(
                            tk,
                            q,
                            s.can_export_draft,
                            app.prefs.hide_sensitive(),
                        )),
                ),
                None if s.pdf.is_some() => reports,
                None => reports.child(export_status(app, tk, s)),
            };
        }
        _ => {}
    }
    let rule = || el().w_full().h(1.).fill(tk.border).a11y_hidden();
    let mut entry = |key, title, icon, fmt, detail| {
        let display_title = if fmt == Fmt::Pdf && r.region() != Region::At {
            "reports:files.allYears"
        } else {
            title
        };
        let line = file_row(tk, key, icon, display_title, detail, ui.active, Some(fmt));
        if let Some(s) = ui.status.as_ref().filter(|s| s.year == year)
            && let Some(pdf) = super::print::current_receipt(app)
            && pdf.title == title
        {
            return super::print::file_entry(app, tk, pdf, layer, "rep", &s.notes, line);
        }
        line
    };
    let group = |label: &str| {
        text(t(label))
            .font(tk.txs(600.))
            .color(tk.muted_fg)
            .px(tk.r(EDGE))
            .pt(tk.r(0.75))
            .pb(tk.r(0.25))
            .role("heading")
            .level(3)
    };
    let period = r.year_label(year);
    let tax = if r.region() == Region::At {
        format!("{} · {period}", r.region_name())
    } else {
        t("reports:files.allPeriod")
    };
    let date = crate::reports::ledger::exit_tax::format_display(
        &super::resolved_wealth_date(ui, year),
        crate::i18n::lang(),
    );
    let list = col()
        .w_full()
        .child(group("reports:files.taxGroup"))
        .child(entry(
            "rep-file-tax",
            "reports:files.tax.title",
            &I::RECEIPT_TEXT,
            Fmt::Pdf,
            tax,
        ))
        .child(entry(
            "rep-file-handoff",
            "reports:files.handoff.title",
            &I::FILE_SPREADSHEET,
            Fmt::YearHandoff,
            format!("{period} · XLSX"),
        ))
        .child(rule())
        .child(group("reports:files.assetsGroup"))
        .child(entry(
            "rep-file-summary",
            "reports:files.summary.title",
            &I::FILE_TEXT,
            Fmt::SummaryPdf,
            format!("{period} · PDF"),
        ))
        .child(entry(
            "rep-file-wealth",
            "reports:files.wealth.title",
            &I::CHART_PIE,
            Fmt::WealthPdf,
            date,
        ))
        .child(rule())
        .child(group("reports:files.auditGroup"))
        .child(entry(
            "rep-file-audit",
            "reports:files.audit.title",
            &I::FILE_ARCHIVE,
            Fmt::AuditPackage,
            t("reports:files.bookOrCase"),
        ))
        .child(file_row(
            tk,
            "rep-open-sof",
            &I::FILE_SEARCH,
            "nav:book.sourceFunds",
            t("reports:files.singlePayment"),
            ui.active,
            None,
        ));
    reports.child(rule()).child(list)
}

#[cfg(test)]
mod proof_tests {
    use super::*;

    #[test]
    fn a_proof_is_only_offered_where_the_file_can_carry_one() {
        fn view(app: &App, _: &mut Cx<App>) -> El {
            let kind = if app.reports.report.full_report {
                "ui.reports.export_austrian_e1kv_pdf"
            } else {
                "ui.reports.export_austrian_e1kv_xlsx"
            };
            col()
                .size(400., 400.)
                .children(proof_options(app, &app.tk(), kind))
        }
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", (400., 400.), crate::app::tests::quiet_app, view)
        });
        let mut rt = desktop.headless_runtime((400., 400.), rune::Env::new(true, 1.));
        rt.update(|app, _| {
            app.reports.report.blockers =
                crate::app::Load::Ready(serde_json::json!({"ready":true, "proof":true}));
        });
        rt.frame(1. / 60.);
        assert!(rt.find("rep-include-proof").is_none());
        // The form has had fields for crypto assets since 2022.
        for (year, offered) in [(2021, false), (2022, true)] {
            rt.update(|app, _| {
                app.reports.report.full_report = true;
                app.reports.report.year = Some(year);
            });
            rt.frame(1. / 60.);
            assert_eq!(rt.find("rep-include-proof").is_some(), offered, "{year}");
        }
        rt.click("rep-include-proof");
        rt.frame(1. / 60.);
        assert!(rt.state.reports.report.include_proof);
    }
}

#[cfg(test)]
mod tests {
    use crate::theme::Tk;
    use crate::ui::oneline::probe::{elements, hovers};

    /// A quarantined row's cut id shows in full on hover, but not while sensitive details are
    /// hidden.
    #[test]
    fn a_hidden_quarantine_id_has_no_hover() {
        let id = "3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a";
        let el = |hidden: bool| move || super::txid_el(&Tk::new(true, 1.0), id, hidden);
        assert_eq!(hovers(&elements(400.0, el(false))), [id.to_owned()]);
        assert!(hovers(&elements(400.0, el(true))).is_empty());
    }
}
