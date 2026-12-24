//! Shared, wrapping report status and scoped navigation to the affected entry.
use super::model::CoreReadiness;
use crate::app::App;
use crate::i18n::t;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button},
    surface,
};
use rune::{El, col, row, text};

pub(crate) enum Action {
    Collateral(String),
    Route(&'static str),
}

pub(crate) fn notice(
    tk: &Tk,
    key: &str,
    title: &str,
    detail: &str,
    action: Option<Action>,
    icon: Option<El>,
) -> El {
    let mut body = col().grow(1.).w(0.).min_w(0.).gap(tk.r(0.25));
    if !title.is_empty() {
        body = body.child(
            text(title.to_owned())
                .font(tk.tsm(600.))
                .color(tk.fg)
                .wrap()
                .w_full(),
        );
    }
    body = body.child(
        text(detail.to_owned())
            .font(tk.tsm(400.))
            .color(tk.fg)
            .wrap()
            .w_full(),
    );
    let bar = surface(tk)
        .key(key.to_owned())
        .w_full()
        .padding(tk.r(0.75))
        .role("status");
    let mut line = row().w_full().gap(tk.r(0.75)).center_y();
    if let Some(icon) = icon {
        line = line.child(icon);
    }
    line = line.child(body);
    if let Some(action) = action {
        let label = match &action {
            Action::Collateral(_) => t("reports:readiness.openTransaction"),
            Action::Route("/review") => t("reports:readiness.openReview"),
            Action::Route(_) => t("reports:readiness.open"),
        };
        line = line.child(
            button(
                tk,
                format!("{key}-open"),
                Variant::Outline,
                Size::Sm,
                None,
                &label,
                true,
            )
            .on_press(move |app: &mut App| match &action {
                Action::Route(path) => app.navigate(path),
                Action::Collateral(id) => {
                    if app.locked || app.switching() {
                        return;
                    }
                    app.navigate("/transactions");
                    if app.route.path() == "/transactions" {
                        crate::transactions::open_detail(app, id, "classify");
                        crate::txdetail::collateral::start(app);
                    }
                }
            }),
        );
    }
    bar.child(line)
}

pub(crate) fn inbox(tk: &Tk, state: &CoreReadiness) -> Option<El> {
    let detail = match state {
        // Review places progress according to whether there is work on screen.
        CoreReadiness::Ready | CoreReadiness::Checking => return None,
        CoreReadiness::Unavailable => "reports:readiness.coreUnknown.detail",
        CoreReadiness::Blocked(items) if items.is_empty() => "reports:readiness.coreBlocked.detail",
        // Keep the full set of reasons together. Transaction-specific fixes still
        // get their own button beside the corresponding blocker below.
        CoreReadiness::Blocked(items) if items.iter().all(|b| b.transaction_id.is_none()) => {
            let reasons = items
                .iter()
                .map(|b| b.message())
                .collect::<Vec<_>>()
                .join(" ");
            return Some(notice(
                tk,
                "rv-report",
                &t("reports:readiness.coreBlocked.title"),
                &reasons,
                None,
                None,
            ));
        }
        CoreReadiness::Blocked(items) => {
            return Some(
                col()
                    .key("rv-report")
                    .w_full()
                    .gap(tk.r(0.5))
                    .child(
                        text(t("reports:readiness.coreBlocked.title"))
                            .font(tk.tsm(600.))
                            .color(tk.fg)
                            .role("heading")
                            .level(2),
                    )
                    .children(items.iter().enumerate().map(|(i, b)| {
                        notice(
                            tk,
                            &format!("rv-report-{i}"),
                            "",
                            &b.message(),
                            b.transaction_id.clone().map(Action::Collateral),
                            None,
                        )
                    })),
            );
        }
    };
    Some(notice(tk, "rv-report", "", &t(detail), None, None))
}

#[cfg(all(test, feature = "tooling"))]
#[test]
fn inbox_opens_only_the_affected_collateral_entry_for_review() {
    let size = (720., 400.);
    let desktop = rune::App::new(rune::AppSpec::<App> {
        fonts: crate::FONTS,
        families: (crate::sans_stack(), crate::MONO),
        setup: Some(crate::setup),
        ..rune::AppSpec::new(
            "Kassiber",
            size,
            || {
                let mut app = crate::app::tests::quiet_app();
                app.onboarding.identity = Some(Default::default());
                app.locked = false;
                app.route = crate::app::Route("/review".into());
                app.review.rv.readiness = CoreReadiness::parse(&serde_json::json!({
                    "ready":false,"blockers":[
                        {"id":"sync_failed","transaction_id":"unrelated"},
                        {"id":"loan_return_unresolved","transaction_id":"back","group_count":2}
                    ]
                }));
                app
            },
            |app, _| inbox(&app.tk(), &app.review.rv.readiness).unwrap(),
        )
    });
    let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(1. / 60.);
    assert!(rt.find("rv-report-0-open").is_none());
    let (x, y) = rt.find("rv-report-1-open").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1. / 60.);
    assert_eq!(rt.state.route.path(), "/transactions");
    let detail = rt.state.detail.open.as_ref().unwrap();
    assert_eq!(detail.query, "back");
    assert_eq!(detail.tab, crate::txdetail::Tab::Classify);
    assert!(detail.collateral_first);
    assert!(
        !rt.state
            .sent
            .iter()
            .any(|(kind, _)| kind == "ui.loans.apply")
    );
}
