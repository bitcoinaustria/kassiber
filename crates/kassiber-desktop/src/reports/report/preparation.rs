//! A ticket for exactly one review. The daemon keeps the verified bytes private.
use super::{App, Fmt, Reply, Value, can_prove, effective_year, form_request, json, print};
use crate::app::Ticket;

const TAG: &str = "reports.report.prepare_proof";

#[derive(PartialEq)]
struct Choice {
    generation: u64,
    scope: Value,
    kind: &'static str,
    options: Value,
}

enum State {
    Running(Ticket),
    Ready,
    Failed,
}

pub(super) struct Preparation {
    choice: Choice,
    id: String,
    state: State,
}

fn choice(app: &App) -> Option<Choice> {
    let ui = &app.reports.report;
    if !ui.include_proof
        || ui.active.is_some()
        || app.route.path() != "/reports"
        || app.locked
        || app.switching()
        || app.prefs.hide_sensitive()
        || super::waiting_for_journals(app)
    {
        return None;
    }
    let scope = app.expected_scope();
    if ["workspace_id", "profile_id"]
        .iter()
        .any(|k| scope[*k].as_str().is_none_or(str::is_empty))
    {
        return None;
    }
    let (kind, mut options) = match ui.dialog {
        Some(fmt @ (Fmt::Csv | Fmt::Xlsx)) if ui.valid_selection(fmt) => {
            form_request(app, fmt, effective_year(app)?, false)
        }
        _ => print::proof_options_for_save(app)?,
    };
    if !can_prove(ui, kind, false) {
        return None;
    }
    options["proof"] = json!(true);
    Some(Choice {
        generation: app.book_generation,
        scope,
        kind,
        options,
    })
}

fn discard(app: &mut App, id: &str) {
    app.send(
        "ui.reports.proof.cancel",
        json!({"id":id}),
        "reports.report.cancel_proof",
    );
}

pub(crate) fn cancel(app: &mut App) {
    if let Some(old) = app.reports.report.preparation.take()
        && !matches!(old.state, State::Failed)
    {
        discard(app, &old.id);
    }
}

pub(super) fn changed_book(app: &App) -> bool {
    app.reports.report.preparation.as_ref().is_some_and(|p| {
        p.choice.generation != app.book_generation || p.choice.scope != app.expected_scope()
    })
}

/// Retire the entire save action. Clearing the checkbox alone would let
/// a queued click silently export the same report without its proof.
pub(super) fn invalidate(app: &mut App) {
    super::files::dismiss(app);
    print::dismiss_report(app);
}

pub(crate) fn sync(app: &mut App) -> bool {
    if changed_book(app) {
        invalidate(app);
        return true;
    }
    let Some(next) = choice(app) else {
        let ui = &app.reports.report;
        if ui.preparation.is_none() {
            return false;
        }
        if ui.include_proof {
            invalidate(app);
        } else {
            cancel(app);
        }
        return true;
    };
    if app
        .reports
        .report
        .preparation
        .as_ref()
        .is_some_and(|p| p.choice == next)
    {
        return false;
    }
    cancel(app);
    let (id, ticket) = app.send_independent(
        "ui.reports.prepare_proof",
        json!({"export":next.kind, "options":next.options, "expected_scope":next.scope}),
        TAG,
    );
    app.reports.report.preparation = Some(Preparation {
        choice: next,
        id,
        state: State::Running(ticket),
    });
    true
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let Some(p) = &app.reports.report.preparation else {
        return;
    };
    if !matches!(&p.state, State::Running(ticket) if ticket.answers(app)) {
        return;
    }
    let next = if r.error.is_none() && r.data["ready"] == true {
        State::Ready
    } else {
        let id = p.id.clone();
        discard(app, &id);
        State::Failed
    };
    if let Some(p) = &mut app.reports.report.preparation {
        p.state = next;
    }
}

pub(super) fn status(app: &App) -> Option<&'static str> {
    Some(match app.reports.report.preparation.as_ref()?.state {
        State::Running(_) => "chrome:notifications.feedback.proofPreparing",
        State::Ready => "chrome:notifications.feedback.proofReady",
        State::Failed => "chrome:notifications.feedback.proofRetry",
    })
}

// A running job can be claimed too. A failed preparation retries through the
// normal proof export. Never send a stale ticket with different options.
pub(super) fn claim(app: &mut App, kind: &str, args: &mut Value) {
    let Some(p) = app.reports.report.preparation.take() else {
        return;
    };
    if matches!(p.state, State::Failed) {
        return;
    }
    if p.choice.kind == kind && p.choice.options == *args {
        args["proof_preview"] = json!(p.id);
    } else {
        discard(app, &p.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Load, Privacy, Route};

    fn dialog(fmt: Fmt) -> App {
        let mut app = crate::app::tests::quiet_app();
        app.route = Route("/reports".into());
        app.locked = false;
        app.prefs.privacy = Privacy::Normal;
        let ui = &mut app.reports.report;
        ui.year = Some(2026);
        ui.journal_entry_started = true;
        ui.dialog = Some(fmt);
        ui.blockers = Load::Ready(json!({"ready":true,"proof":true}));
        ui.reports.insert(
            2026,
            Load::Ready(json!({"year":2026,"jurisdictionCode":"DE"})),
        );
        let kind = "ui.profiles.snapshot";
        app.reads.insert(
            kind.into(),
            Reply {
                kind: kind.into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        assert!(!sync(&mut app));
        app.reports.report.include_proof = true;
        app
    }

    fn result(app: &mut App, id: &str, success: bool) {
        app.deliver_as(
            TAG,
            id,
            Reply {
                kind: "ui.reports.prepare_proof".into(),
                data: json!({"ready":success}),
                error: (!success).then(|| "proof_busy".into()),
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    }

    #[test]
    fn one_ticket_per_disclosure_and_save() {
        for fmt in [Fmt::Csv, Fmt::Xlsx] {
            let mut app = dialog(fmt);
            assert!(sync(&mut app));
            let old = app.reports.report.preparation.as_ref().unwrap().id.clone();
            assert!(!sync(&mut app));
            assert!(app.proving_export().is_none());
            app.reports.report.include_identifiers = true;
            assert!(sync(&mut app));
            assert_eq!(
                app.sent[app.sent.len() - 2],
                ("ui.reports.proof.cancel".into(), json!({"id":old}))
            );
            let id = app.reports.report.preparation.as_ref().unwrap().id.clone();
            assert_ne!(id, old);
            result(&mut app, &old, true);
            assert_eq!(
                status(&app),
                Some("chrome:notifications.feedback.proofPreparing")
            );
            if fmt == Fmt::Xlsx {
                result(&mut app, &id, true);
                assert_eq!(
                    status(&app),
                    Some("chrome:notifications.feedback.proofReady")
                );
            }
            super::super::export(&mut app, fmt);
            assert!(!sync(&mut app));
            let (_, args) = app.sent.last().unwrap();
            assert_eq!(args["proof_preview"], id);
            assert_eq!(args["proof"], true);
            assert_eq!(args["expected_scope"], app.expected_scope());
            assert!(args.get("privacy_mode").is_none());
            assert!(app.proving_export().is_some());
        }
    }

    #[test]
    fn dismissal_and_book_changes_disarm_the_choice() {
        for end in 0..6 {
            let mut app = dialog(Fmt::Csv);
            assert!(sync(&mut app));
            match end {
                0 => super::super::files::dismiss(&mut app),
                1 => app.book_generation += 1,
                2 => app.locked = true,
                3 => app.reports.report.include_proof = false,
                4 => app.reload_ui(),
                _ => crate::reports::on_leave(&mut app, "/reports"),
            }
            sync(&mut app);
            assert_eq!(app.sent.last().unwrap().0, "ui.reports.proof.cancel");
            assert!(!app.reports.report.include_proof);
            assert!(!sync(&mut app));
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_failed_book_switch_discards_the_old_daemons_preview() {
        let mut app = dialog(Fmt::Csv);
        app.daemon = crate::daemon::tests::supervisor("normal");
        assert!(sync(&mut app));
        let id = app.reports.report.preparation.as_ref().unwrap().id.clone();
        let pid = app.daemon.pid().unwrap();
        crate::app::switch_root(&mut app, Some("crash".into()), Vec::new(), |_, outcome| {
            assert!(outcome.is_err());
        });
        assert!(app.switching());
        assert_eq!(
            app.sent.last().unwrap(),
            &("ui.reports.proof.cancel".into(), json!({"id":id}))
        );
        let start = std::time::Instant::now();
        while app.switching() {
            assert!(start.elapsed() < std::time::Duration::from_secs(20));
            app.pump();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(app.daemon.pid(), Some(pid));
        assert!(app.reports.report.preparation.is_none());
    }

    #[test]
    fn save_cannot_race_a_refresh_or_a_lost_readiness_verdict() {
        for (refresh, poll) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut app = dialog(Fmt::Csv);
            assert!(sync(&mut app));
            if refresh {
                app.book_generation += 1;
            } else {
                app.reports.report.blockers = Load::Ready(json!({"ready":false,"proof":true}));
            }
            if poll {
                assert!(sync(&mut app));
            }
            super::super::export(&mut app, Fmt::Csv);
            assert!(app.reports.report.dialog.is_none());
            assert_eq!(app.sent.last().unwrap().0, "ui.reports.proof.cancel");
            assert!(app.reports.report.active.is_none());
            assert!(
                !app.sent
                    .iter()
                    .any(|(kind, _)| crate::kinds::is_export(kind))
            );
        }
    }

    #[test]
    fn failed_preparation_only_retries_on_save_and_still_requires_a_proof() {
        let mut app = dialog(Fmt::Csv);
        assert!(sync(&mut app));
        let id = app.reports.report.preparation.as_ref().unwrap().id.clone();
        result(&mut app, &id, false);
        assert_eq!(
            status(&app),
            Some("chrome:notifications.feedback.proofRetry")
        );
        assert!(!sync(&mut app));
        super::super::export(&mut app, Fmt::Csv);
        let (kind, args) = app.sent.last().unwrap();
        assert_eq!(kind, "ui.reports.export_csv");
        assert_eq!(args["proof"], true);
        assert!(args.get("proof_preview").is_none());
    }
}
