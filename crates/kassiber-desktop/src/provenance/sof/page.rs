//! A transaction list and its report, with separate views for tracing and local save.

use rune::{Cx, El, col, row, text};

use super::kit::{self, amber};
use super::{Stage, model};
use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

/// The same page gutter as the transaction list and the other reports.
fn shell(tk: &Tk) -> El {
    col()
        .key("sof-page")
        .w_full()
        .min_w(0.0)
        .padding(tk.page_pad())
        .gap(tk.section_gap())
}

/// The dock and navigation can both change the space left for this page.
/// Start stacked until the shell has measured the viewport.
pub(super) fn content_width(cx: &Cx<App>, tk: &Tk) -> f32 {
    let [width, _] = cx.layout_size("app-main").unwrap_or_default();
    (width - 2. * tk.page_pad()).max(0.)
}

fn view_switch(tk: &Tk, stage: Stage) -> El {
    if stage == Stage::Export {
        return button(
            tk,
            "sof-edit",
            Variant::Outline,
            Size::Sm,
            Some(&I::PENCIL),
            &t("sourceFunds:journey.openPreview"),
            true,
        )
        .on_press(|a: &mut App| super::go_stage(a, Stage::Disclose));
    }
    let items = [
        (
            "sof-report",
            Stage::Disclose,
            "sourceFunds:journey.reportView",
        ),
        ("sof-trace", Stage::Trace, "sourceFunds:journey.traceTarget"),
    ]
    .into_iter()
    .map(|(key, view, label)| {
        crate::ui::segment(tk, key, t(label), view == stage)
            .on_press(move |a: &mut App| super::go_stage(a, view))
    })
    .collect();
    crate::ui::segmented(tk, items).label(t("sourceFunds:header.title"))
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    if let Some(view) = crate::reports::report::print::view(app, cx, tk, layer) {
        return view;
    }
    let sof = &app.provenance.sof;
    // The scope gate: no case before the canonical book scope is known.
    let ready = matches!(&sof.scope, Some(Ok(_))) && sof.case.is_some();
    if !ready {
        let msg = t(if matches!(&sof.scope, Some(Err(_))) {
            "sourceFunds:case.scopeError"
        } else {
            "sourceFunds:case.loading"
        });
        return shell(tk)
            .role("status")
            .child(text(msg).font(tk.tsm(400.0)).color(tk.fg));
    }
    let c = sof.case.as_ref().expect("case");
    let stage = super::stage(app);
    let mut page = shell(tk);
    if stage != Stage::Target {
        let loading = app.journals_updating() || c.path_load != super::PathLoad::Ready;
        // Only the matching picker row is safe to show while the old review is being replaced.
        let id = c.selected_target();
        let picked = c.pages.iter().find(|r| model::tx_ref(r) == id);
        let receipt = c.pages_receipts && picked.is_some_and(|r| model::tx_flow(r) != "swap");
        let tx = picked.or_else(|| {
            if loading {
                None
            } else {
                super::selected_tx(app)
            }
        });
        let report = (!loading).then(|| super::report(app)).flatten();
        let (title, wallet) = tx
            .map(|r| super::target::transaction_heading(r, receipt))
            .unwrap_or_else(|| {
                let name = report
                    .map(|r| model::s(&r["target"], "wallet"))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| t("sourceFunds:case.targetSection"));
                (name, None)
            });
        let date = tx.map(model::tx_date).unwrap_or_default();
        let title = match (wallet, tx) {
            _ if app.prefs.hide_sensitive() => t("sourceFunds:case.targetSection"),
            (Some(w), Some(r)) if !receipt => {
                let flow = t(&format!("sourceFunds:flow.{}", model::tx_flow(r)));
                format!("{flow} · {w} · {title}")
            }
            _ => title,
        };
        let title = if c.purpose == "planned_exchange_sale" {
            format!("{} · {title}", t("sourceFunds:purpose.planned.title"))
        } else {
            title
        };
        let status = status_key(app);
        let mut info = col().grow(1.0).w(0.0).min_w(0.0).gap(tk.r(0.25)).child(
            text(title.clone())
                .font(tk.txl(600.0).tracking(-0.4))
                .color(tk.fg)
                .truncate()
                .help_when_truncated(title)
                .role("heading")
                .level(1),
        );
        let mut meta = row().w_full().gap(tk.r(0.625)).center_y().flex_wrap();
        if !date.is_empty() {
            meta = meta.child(text(date).font(tk.tsm(400.0)).color(tk.muted_fg));
        }
        if stage != Stage::Export {
            meta = meta.child(
                button(
                    tk,
                    "sof-change",
                    Variant::Link,
                    Size::Xs,
                    Some(&I::ARROW_LEFT_RIGHT),
                    &t("sourceFunds:journey.changeTarget"),
                    true,
                )
                .on_press(|a: &mut App| super::go_stage(a, Stage::Target)),
            );
        }
        info = info.child(meta);
        if !loading && !matches!(status, "exportable" | "needsEvidence" | "loading") {
            info = info.child(
                text(t(&format!("sourceFunds:case.{status}")))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
        let narrow = content_width(cx, tk) < tk.r(49.);
        let mut strip = row().w_full().gap(tk.r(0.875)).center_y().child(info);
        let hidden = app.prefs.hide_sensitive();
        let amount = if let Some(r) = report {
            let target = &r["target"];
            Some(super::disclose::quantity(
                &target["required_amount_msat"],
                model::s(target, "asset"),
                hidden,
            ))
        } else if loading && c.amount.text.trim().is_empty() {
            tx.map(|r| {
                super::statement::number(&model::tx_signed_amount(r), hidden)
                    .trim_start_matches(['+', '-'])
                    .to_owned()
            })
        } else {
            None
        };
        if let Some(value) = amount {
            strip = strip.child(crate::ui::sensitive(
                value,
                kit::tnum(tk.tlg(600.0)),
                tk.fg,
                hidden,
            ));
        }
        let switch = view_switch(tk, stage);
        let header = if narrow {
            col()
                .w_full()
                .gap(tk.r(0.5))
                .items_start()
                .child(strip)
                .child(switch)
        } else {
            strip.child(switch)
        };
        page = page.child(
            header
                .pb(tk.r(0.875))
                .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
                .border_layout(),
        );
        if loading {
            let automatic = app.automatic_journals();
            page = page.child(crate::reports::ledger::common::inline_status(
                tk,
                t(if automatic || app.busy.processing {
                    "sourceFunds:journey.processing"
                } else {
                    "sourceFunds:journey.updatingPath"
                }),
            ));
            if automatic {
                page = page.child(
                    text(t("sourceFunds:journey.localRebuild"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                );
            }
            return page;
        }
    }
    if super::context(app).is_some_and(|c| c["scope_truncated"].as_bool() == Some(true)) {
        page = page.child(
            text(t("sourceFunds:case.scopeTruncated"))
                .font(tk.tsm(400.0))
                .color(kit::ink(tk, &amber()))
                .wrap()
                .role("status"),
        );
    }
    if !c.selected_target().is_empty() && sof.preview.error() {
        page = page.child(
            col()
                .w_full()
                .padding(tk.r(1.0))
                .gap(tk.r(0.5))
                .radius(tk.r(0.5))
                .border(1.0, tk.destructive.alpha(0.3))
                .border_layout()
                .role("alert")
                .child(
                    text(t("sourceFunds:journey.targetError"))
                        .font(tk.tsm(400.0))
                        .color(tk.fg)
                        .wrap(),
                )
                .child(
                    button(
                        tk,
                        "sof-retry",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("sourceFunds:journey.retry"),
                        true,
                    )
                    .on_press(super::retry_preview),
                ),
        );
    }
    if stage == Stage::Disclose {
        if let Some(file) = super::completed(app).filter(|done| !done.bundle && done.pdf.is_some())
        {
            page = page.child(saved_file(app, tk, file, layer));
        } else if c.completed.as_ref().is_some_and(|done| !done.bundle) {
            page = page.child(crate::ui::icon_note(
                tk,
                &I::CIRCLE_CHECK,
                tk.good.text,
                tk.good.text,
                t("reports:print.newVersionHint"),
            ));
        }
        if sof.diagram.error() {
            page = page.child(
                col()
                    .w_full()
                    .padding(tk.r(1.0))
                    .gap(tk.r(0.5))
                    .radius(tk.r(0.5))
                    .border(1.0, tk.border)
                    .border_layout()
                    .role("alert")
                    .child(
                        text(t("sourceFunds:journey.previewError"))
                            .font(tk.tsm(400.0))
                            .color(tk.fg)
                            .wrap(),
                    )
                    .child(
                        button(
                            tk,
                            "sof-retry-diagram",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("sourceFunds:journey.retry"),
                            true,
                        )
                        .on_press(super::retry_diagram),
                    ),
            );
        } else if sof.diagram.fetching() {
            page = page.child(
                text(t("sourceFunds:case.loading"))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .role("status"),
            );
        }
        if let Some(report) = super::report(app)
            && !super::exportable(app)
        {
            let only_gaps = super::model::only_history_gaps(report);
            page = page.child(
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .center_y()
                    .justify_between()
                    .flex_wrap()
                    .role("status")
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(tk.r(17.0))
                            .w(0.0)
                            .gap(tk.r(0.25))
                            .child(
                                text(t("sourceFunds:journey.locked"))
                                    .font(tk.tbase(600.0))
                                    .color(kit::ink(tk, &amber()))
                                    .role("heading")
                                    .level(2),
                            )
                            .child(
                                text(t(if only_gaps {
                                    "sourceFunds:journey.gapBlocked"
                                } else {
                                    "sourceFunds:case.exportBlocked"
                                }))
                                .font(tk.tsm(400.0))
                                .color(tk.fg)
                                .wrap()
                                .shrink(),
                            ),
                    )
                    .child(
                        button(
                            tk,
                            "sof-resolve",
                            Variant::Default,
                            Size::Sm,
                            None,
                            &t(if only_gaps {
                                "sourceFunds:journey.resolveGap"
                            } else {
                                "sourceFunds:journey.resolveQuestions"
                            }),
                            true,
                        )
                        .on_press(|a: &mut App| super::go_stage(a, Stage::Trace)),
                    ),
            );
        }
    }
    if super::export_error(app) {
        page = page.child(
            text(t("sourceFunds:case.exportError"))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .role("alert"),
        );
    }

    let body = match stage {
        Stage::Target => super::target::view(app, cx, tk, layer),
        Stage::Trace => super::trace::view(app, cx, tk, layer),
        Stage::Disclose => super::disclose::disclose(app, cx, tk, layer),
        Stage::Export => super::disclose::export(app, tk, layer),
    };
    page = page.child(
        col()
            .key(format!("sof-stage-{}", stage.id()))
            .w_full()
            .min_w(0.0)
            .role("region")
            .label(t(&format!("sourceFunds:journey.{}", stage.id())))
            .child(body),
    );

    page
}

pub(super) fn saved_file(app: &App, tk: &Tk, done: &super::Completed, layer: &mut Vec<El>) -> El {
    if let Some(pdf) = &done.pdf {
        if crate::reports::report::print::current_receipt(app).is_none() {
            return rune::el();
        }
        let ready = app
            .provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.exporting.is_none());
        let reports = button(
            tk,
            "sof-to-reports",
            Variant::Outline,
            Size::Sm,
            Some(&I::ARROW_LEFT),
            &t("sourceFunds:journey.toReports"),
            ready,
        );
        return col()
            .w_full()
            .gap(tk.r(0.625))
            .child(crate::reports::report::print::saved_card(
                app,
                tk,
                pdf,
                layer,
                "sof",
                &[],
            ))
            .child(row().w_full().justify_end().child(if ready {
                reports.on_press(crate::reports::report::print::return_with_funds_pdf)
            } else {
                reports
            }));
    }
    let status = col().w_full().items_end().gap(tk.r(0.5)).child(
        text(crate::i18n::tr(
            "sourceFunds:case.exported",
            &[("filename", &done.filename)],
        ))
        .shrink()
        .font(tk.tsm(400.0))
        .color(tk.fg)
        .wrap_anywhere()
        .role("status"),
    );
    if done.actions.is_empty() {
        return status;
    }
    status.child(crate::toastopen::buttons(tk, &done.actions, "sof-saved", None).w_full())
}

fn pdf_language(app: &App) -> Option<&'static str> {
    let language = super::context(app)?["pdf_language"].as_str()?;
    if language == crate::i18n::lang().base().code() {
        return None;
    }
    Some(match language {
        "de" => "sourceFunds:pdfGerman",
        "en" => "sourceFunds:pdfEnglish",
        "es" => "sourceFunds:pdfSpanish",
        "ja" => "sourceFunds:pdfJapanese",
        _ => return None,
    })
}

fn language_label(tk: &Tk, key: &str) -> El {
    text(t(key)).font(tk.txs(400.)).color(tk.muted_fg)
}

pub(super) fn proof_choice(app: &App, tk: &Tk, c: &super::Case, layer: &mut Vec<El>) -> Option<El> {
    if c.exporting.is_some() || !super::provable(app, c, false) {
        return None;
    }
    let choice = crate::verify_qr::choice(tk, "sof-proof", c.proof, super::matches::toggle_proof)?;
    let matches = super::matches::option(app, tk, c, layer);
    let controls = col().gap(tk.r(0.75)).child(choice).children(matches);
    if !c.proof || !super::current(app) {
        return Some(controls);
    }
    let Some(scope) = c.matches.disclosure(&super::selected_tx_id(app)) else {
        return Some(controls);
    };
    let preview = super::disclose::proof_preview(tk, c.edition, super::report(app)?, scope);
    Some(
        row()
            .w_full()
            .flex_wrap()
            .items_start()
            .gap(tk.section_gap())
            .child(controls.w(tk.r(26.)).grow(1.).shrink().min_w(0.))
            .child(preview.w(tk.r(26.)).grow(1.).shrink().min_w(0.)),
    )
}

pub(super) fn save_actions(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let c = app.provenance.sof.case.as_ref().expect("case");
    let mut page = col().w_full().gap(tk.r(0.75));
    if super::exportable(app) {
        let notice = super::disclose::gap_notice(app, tk);
        if let Some(notice) = notice {
            page = page.child(notice);
        }
        if let Some(language) = pdf_language(app) {
            page = page.child(
                row()
                    .w_full()
                    .justify_end()
                    .child(language_label(tk, language)),
            );
        }
        if super::inline_pdf(app) {
            let done = super::completed(app).filter(|d| !d.bundle);
            let ready = super::preview_ready(app) && !super::proof_waits(app);
            let enabled = ready && c.exporting.is_none();
            let label = match &c.exporting {
                Some((_, _, None)) => "sourceFunds:export.savingCase",
                Some(_) => "sourceFunds:case.rendering",
                None if done.is_some() => "reports:print.saveAgain",
                None => "sourceFunds:export.saveAndExport",
            };
            let mut save = button(
                tk,
                "sof-confirm-pdf",
                if done.is_some() {
                    Variant::Outline
                } else {
                    Variant::Default
                },
                Size::Sm,
                Some(&I::FILE_DOWN),
                &t(label),
                enabled,
            );
            if enabled {
                let shown = super::recipe_key(app);
                save = save.on_press(move |a: &mut App| super::confirm_pdf(a, &shown));
            }
            page = page.child(
                col()
                    .w_full()
                    .items_end()
                    .gap(tk.r(0.5))
                    .children(proof_choice(app, tk, c, layer))
                    .child(
                        row()
                            .w_full()
                            .gap(tk.r(0.75))
                            .flex_wrap()
                            .center_y()
                            .justify_end()
                            .child(crate::reports::report::print::sof_action(app, tk))
                            .child(save),
                    )
                    .child(
                        text(t("sourceFunds:review.localOnly"))
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            );
            if let Some(file) = done.filter(|file| file.pdf.is_none()) {
                page = page.child(saved_file(app, tk, file, layer));
            }
            return page;
        }
        page = page
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(tk.r(0.75))
                    .center_y()
                    .flex_wrap()
                    .pt(tk.r(0.5))
                    .child(crate::reports::report::print::sof_action(app, tk))
                    .child(forward_button(
                        tk,
                        &t("sourceFunds:journey.approvePreview"),
                        super::preview_ready(app),
                    )),
            )
            .child(
                row().w_full().justify_end().child(
                    text(t("sourceFunds:journey.reviewFirst"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink(),
                ),
            );
    }
    page
}

/// The primary button with its trailing arrow (`<Button>{label}<ArrowRight/></Button>`).
pub(super) fn forward_button(tk: &Tk, label: &str, enabled: bool) -> El {
    let b = crate::ui::button::button_trailing(
        tk,
        "sof-forward",
        Variant::Default,
        Size::Sm,
        None,
        label,
        &I::ARROW_RIGHT,
        enabled,
    );
    if enabled {
        b.on_press(super::forward)
    } else {
        b
    }
}

/// The case strip's status (`selectTarget`, `targetUnavailable`, …).
fn status_key(app: &App) -> &'static str {
    let sof = &app.provenance.sof;
    let Some(c) = &sof.case else {
        return "selectTarget";
    };
    if c.selected_target().is_empty() {
        "selectTarget"
    } else if sof.resolved.error()
        || (sof.resolved.success() && super::selected_tx_id(app).is_empty())
    {
        "targetUnavailable"
    } else if sof.preview.error() {
        "reviewUnavailable"
    } else if sof.preview.fetching() || super::report(app).is_none() {
        "loading"
    } else if super::exportable(app) {
        "exportable"
    } else {
        "needsEvidence"
    }
}
