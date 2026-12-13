//! A full-width subpage of Reports. The selected sale and the simulation
//! share one opening's book context, but neither edits the filing profile.
use super::*;
use crate::reports::ledger::common as lc;

pub(crate) fn open(a: &mut App) {
    sale::open_report(a);
    if form(a).sale.is_some() {
        show_tab(a, Tab::Scenarios);
    }
}

fn panel(tk: &Tk, content: El) -> El {
    crate::ui::surface(tk)
        .w_full()
        .min_w(0.0)
        .padding(tk.card_pad())
        .child(content)
}

pub(crate) fn page(app: &App, cx: &rune::Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let f = &app.reports.books.form;
    let state = f.sale.as_ref()?;
    if f.tab == Tab::Sale {
        return None;
    }
    let width = lc::avail(
        cx,
        "rep-optimisation-page",
        lc::page_w(app, cx, tk) + 2.0 * tk.page_pad(),
    ) - 2.0 * tk.page_pad();
    let split = width >= tk.r(58.0);
    let mut page = lc::shell(tk).key("rep-optimisation-page");
    let back = button(
        tk,
        "rep-optimisation-back",
        Variant::Link,
        Size::Sm,
        Some(&I::ARROW_LEFT),
        &sale::label("reports"),
        true,
    )
    .on_press(sale::close);
    let title = if f.tab == Tab::History {
        t("onboarding:books.settings.comparison.timeline")
    } else {
        sale::label("advanced")
    };
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .flex_wrap()
        .child(back);
    if f.base.is_some() {
        bar = bar.child(
            sale::nav(tk, f.tab, sale::from_sale(state))
                .grow(1.0)
                .w(0.0)
                .justify_end(),
        );
    }
    page = page.child(bar).child(
        col()
            .w_full()
            .gap(tk.r(0.375))
            .child(
                text(title)
                    .font(tk.tlg(600.0))
                    .color(tk.fg)
                    .wrap()
                    .role("heading")
                    .level(1),
            )
            .children(
                (f.tab == Tab::Scenarios)
                    .then(|| note(tk, &t("onboarding:books.settings.comparison.lead"))),
            ),
    );
    let Some(base) = &f.base else {
        return Some(page.child(if let Some(e) = &f.load_error {
            col()
                .w_full()
                .items_start()
                .gap(tk.r(0.75))
                .child(error_box(tk, e))
                .child(
                    button(
                        tk,
                        "rep-optimisation-retry",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(open),
                )
        } else {
            lc::inline_status(tk, t("common:state.loading"))
        }));
    };
    let hidden = app.prefs.hide_sensitive();
    let c = &f.comparison;
    if f.tab == Tab::History {
        return Some(
            page.child(
                panel(tk, comparison::history(tk, base, hidden, c.busy()))
                    .key("rep-optimisation-history"),
            ),
        );
    }
    if base.tax_country == "at" {
        page = page.child(note(tk, &t("onboarding:books.settings.comparison.austria")));
    }
    let current = comparison::current(c, base);
    let left_w = tk.r(21.5);
    let right_w = if split {
        width - left_w - tk.card_gap()
    } else {
        width
    };
    let summary = || comparison::panel(tk, c, base, hidden, right_w >= tk.r(36.0), split);
    if !split && current {
        return Some(page.child(panel(tk, summary()).key("rep-optimisation-summary")));
    }
    let controls = panel(
        tk,
        comparison::view(app, tk, layer, base, !split && width >= tk.r(40.0)),
    )
    .key("rep-optimisation-rules");
    if !split {
        return Some(page.child(controls));
    }
    let right = if current {
        summary()
    } else if c.busy() {
        lc::inline_status(tk, t("common:state.loading"))
    } else {
        col()
            .w_full()
            .gap(tk.r(0.625))
            .child(
                text(sale::label("ready"))
                    .font(tk.tbase(600.0))
                    .color(tk.fg)
                    .wrap(),
            )
            .child(note(tk, &sale::label("readyHint")))
    };
    Some(
        page.child(
            row()
                .key("rep-optimisation-columns")
                .w_full()
                .items_start()
                .gap(tk.card_gap())
                .child(col().w(left_w).min_w(left_w).child(controls))
                .child(panel(tk, right).grow(1.0).w(0.0)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opening_the_page_without_a_book_cannot_send_a_comparison() {
        let mut a = crate::app::tests::quiet_app();
        open(&mut a);
        assert!(a.pending.is_empty());
        assert!(form(&mut a).sale.is_none());
    }
}
