//! Each row describes the current draft. Only the open row mounts its editors.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Book,
    Country,
    Basis,
    Year,
    Holding,
    Review,
}
impl Panel {
    fn anchor(self) -> &'static str {
        match self {
            Self::Book => "bookName",
            Self::Country => "bookCountry",
            Self::Basis => "bookCostBasis",
            Self::Year => "bookTaxYear",
            Self::Holding => "bookHolding",
            Self::Review => "coarsePricingReview",
        }
    }

    pub(super) fn invalid(field: &str) -> Self {
        match field {
            "name" => Self::Book,
            "currency" => Self::Country,
            "age" => Self::Review,
            "days" => Self::Holding,
            _ => Self::Year,
        }
    }
}

const PANELS: [Panel; 6] = [
    Panel::Basis,
    Panel::Country,
    Panel::Year,
    Panel::Holding,
    Panel::Review,
    Panel::Book,
];

pub(crate) fn reveal(a: &mut App, anchor: &str) {
    if a.reports.books.submitting || a.reports.books.form.preview.is_some() {
        return;
    }
    a.reports.books.popup = None;
    form(a).panel = if anchor == "bitcoinRails" {
        Some(Panel::Review)
    } else {
        PANELS.into_iter().find(|p| p.anchor() == anchor)
    };
}

fn period(f: &Form, c: &Settings, switched: bool) -> String {
    let (start, zone) = if switched {
        (c.tax_year_start.clone(), &c.timezone)
    } else {
        let start = f
            .year
            .as_ref()
            .and_then(|y| sm::chosen_start(y, &c.presets, &f.custom.text).ok())
            .unwrap_or_default();
        (start, &f.zone)
    };
    if sm::parse_start(&start).is_none() {
        return format!("— · {zone}");
    }
    let span = tr(
        "onboarding:books.settings.taxYear.span",
        &[
            ("from", &model::start_label(&start)),
            ("to", &year_end(&start)),
        ],
    );
    format!("{span} · {zone}")
}

fn summary(app: &App, c: &Settings, panel: Panel, switched: bool) -> String {
    let f = &app.reports.books.form;
    match panel {
        Panel::Basis => {
            let mut pieces = vec![
                match f.method.to_ascii_uppercase().as_str() {
                    name @ ("FIFO" | "LIFO" | "HIFO" | "LOFO") => name.to_owned(),
                    _ => model::method_label(&f.method),
                },
                model::pool_scope_label(&f.pool),
            ];
            if c.disposal_orders.contains(&f.order) {
                pieces.push(value_text("disposal_order", &json!(f.order)));
            }
            pieces.join(" · ")
        }
        Panel::Country => format!(
            "{} · {}",
            model::region_label(&f.country),
            if c.fiat_currency_locked {
                &c.fiat_currency
            } else {
                &f.currency.text
            }
        ),
        Panel::Year => period(f, c, switched),
        Panel::Holding if c.long_term_days_editable && !switched => {
            if sm::parse_days(&f.days.text) == Some(0) {
                t("onboarding:books.settings.holding.default")
            } else {
                value_text("tax_long_term_days", &json!(f.days.text))
            }
        }
        Panel::Holding => holding_rule(f, c),
        Panel::Review
            if f.age
                .text
                .parse::<usize>()
                .is_ok_and(|n| n > 0 && n % 60 == 0) =>
        {
            tc(
                "onboarding:books.settings.hours",
                f.age.text.parse::<usize>().unwrap_or_default() / 60,
                &[],
            )
        }
        Panel::Review => tr(
            "onboarding:books.settings.reviewSummary",
            &[("minutes", &f.age.text)],
        ),
        Panel::Book => app.reports.books.name.text.clone(),
    }
}

pub(super) fn rows(app: &App, tk: &Tk, layer: &mut Vec<El>, c: &Settings, switched: bool) -> El {
    let b = &app.reports.books;
    let f = &b.form;
    let mut list = col().w_full().key("books-profile").gap(tk.r(1.375));
    for (heading, panels) in [
        ("tax", &[Panel::Book, Panel::Country, Panel::Year][..]),
        ("rules", &[Panel::Basis, Panel::Holding][..]),
        ("checks", &[Panel::Review][..]),
    ] {
        let mut box_rows = crate::settings::controls::group()
            .title(t(&format!("onboarding:books.settings.sections.{heading}")));
        for &panel in panels {
            let key = match panel {
                Panel::Book => "book",
                Panel::Country => "country",
                Panel::Basis => "costBasis",
                Panel::Year => "taxYear",
                Panel::Holding => "holding",
                Panel::Review => "review",
            };
            let title = t(&format!("onboarding:books.settings.sections.{key}"));
            let value = summary(app, c, panel, switched);
            let fixed = panel == Panel::Holding && !c.long_term_days_editable;
            let open = !fixed && f.panel == Some(panel);
            // A disclosure row keeps its current value readable when the field is folded.
            let narrow = app.shell.window_w > 0.0 && app.shell.window_w < tk.r(45.0);
            let labels = if narrow {
                col().gap(tk.r(0.25))
            } else {
                row().center_y().justify_between().gap(tk.r(1.0))
            };
            let mut head = row()
                .key(format!("books-profile-{key}"))
                .w_full()
                .center_y()
                .py(tk.r(1.0))
                .px(if f.page { 0. } else { tk.r(1.0) })
                .gap(tk.r(0.5))
                .child(
                    labels
                        .grow(1.0)
                        .min_w(0.0)
                        .a11y_hidden()
                        .child(text(title.clone()).font(tk.tsm(500.0)).color(tk.fg).wrap())
                        .child(
                            text(value.clone())
                                .font(tk.tsm(400.0))
                                .color(tk.muted_fg)
                                .wrap_anywhere()
                                .shrink(),
                        ),
                );
            if fixed {
                head = head.role("group").label(title).description(value);
            } else {
                head = head
                    .role("button")
                    .expanded(open)
                    .focusable(!b.submitting)
                    .disabled(b.submitting)
                    .label(title)
                    .description(value)
                    .hover(tk.row_hover)
                    .on_press(move |a: &mut App| {
                        if !a.reports.books.submitting {
                            a.reports.books.popup = None;
                            form(a).panel = (!open).then_some(panel);
                        }
                    })
                    .child(
                        ic(
                            if open {
                                &I::CHEVRON_DOWN
                            } else {
                                &I::CHEVRON_RIGHT
                            },
                            tk.r(1.0),
                            tk.muted_fg,
                        )
                        .a11y_hidden(),
                    );
            }
            let mut group = col()
                .key(format!("set-anchor-{}", panel.anchor()))
                .w_full()
                .child(head);
            if open {
                let editor = match panel {
                    Panel::Book => {
                        let label = t("onboarding:books.renameProfile.nameLabel");
                        input(
                            app,
                            tk,
                            "books-set-name",
                            &label,
                            &b.name,
                            None,
                            bad(app, "name"),
                            None,
                            |a| &mut a.reports.books.name,
                            "name",
                        )
                    }
                    Panel::Country => country_section(app, tk, layer, f, c),
                    Panel::Year => tax_year_section(app, tk, layer, f, c, switched),
                    Panel::Basis => cost_basis_section(app, tk, layer, f, c),
                    Panel::Holding => holding_section(app, tk, f, c, switched),
                    Panel::Review => review_section(app, tk, f),
                };
                group = group.child(
                    col()
                        .w_full()
                        .px(if f.page { 0. } else { tk.r(1.0) })
                        .pb(tk.r(1.0))
                        .child(editor),
                );
            }
            box_rows = box_rows.row(group);
        }
        list = list.child(box_rows.build(app, tk));
    }
    list
}

pub(super) fn settings_changed(app: &App, base: &Settings) -> bool {
    let b = &app.reports.books;
    let f = &b.form;
    let saved = seeded(base);
    f.country != saved.country
        || f.currency.text != saved.currency
        || f.method != saved.method
        || f.pool != saved.pool
        || f.order != saved.order
        || f.coarse != saved.coarse
        || f.rails != saved.rails
        || f.days.text != saved.days
        || f.age.text != base.max_rate_age.to_string()
        || f.zone != saved.zone
        || f.year.as_ref() != Some(&saved.year)
        || (f.year == Some(YearChoice::Custom) && f.custom.text != saved.custom)
}
