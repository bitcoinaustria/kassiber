//! A book-wide view. The inbox and connection details share the same
//! server-generated preview and explicit confirmation.
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::{
    self,
    button::{Size, Variant, button},
};
use crate::wallets::detail;
use rune::{El, col, row, text};
use serde_json::{Value, json};

const PAGE: usize = 10;
const TAG: &str = "wallets.imports.history";

#[derive(Default)]
pub(super) struct History {
    scope: Option<Value>,
    ticket: Option<Ticket>,
    entries: Vec<Value>,
    failed: bool,
    more: bool,
}

fn request(app: &mut App) {
    let state = &app.wallets.imports.history;
    let scope = app.expected_scope();
    if state.scope.as_ref() != Some(&scope) {
        app.wallets.imports.history = History {
            scope: Some(scope),
            ..Default::default()
        };
    }
    let before = app
        .wallets
        .imports
        .history
        .entries
        .last()
        .map(|item| item["id"].clone());
    let ticket = app.send_ticket(
        "ui.imports.list",
        json!({"history":true,"limit":PAGE+1,"before":before}),
        TAG,
    );
    let state = &mut app.wallets.imports.history;
    state.ticket = Some(ticket);
    state.failed = false;
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) {
    let state = &app.wallets.imports.history;
    if tag == TAG {
        if state.scope.as_ref() != Some(&app.expected_scope())
            || !state.ticket.as_ref().is_some_and(|t| t.answers(app))
        {
            return;
        }
        let state = &mut app.wallets.imports.history;
        state.ticket = None;
        state.failed = r.error.is_some() || !r.data["history"].is_array();
        if let Some(items) = r.data["history"].as_array() {
            state.more = items.len() > PAGE;
            state.entries.extend(items.iter().take(PAGE).cloned());
        }
    } else if state.scope.is_some()
        && r.error.is_none()
        && (r.kind != "ui.imports.rollback" || r.data["applied"] == true)
        && matches!(
            r.kind.as_str(),
            "ui.wallets.inbox_apply"
                | "ui.wallets.inbox_undo"
                | "ui.imports.rollback"
                | "ui.wallets.import_file"
        )
    {
        // A refresh may close a ticket. Never leave stale undo actions visible.
        app.wallets.imports.history = History::default();
    }
}

fn source_line(source: &Value) -> String {
    let mut parts = Vec::new();
    for key in ["label", "filename"] {
        if let Some(name) = source[key].as_str().filter(|s| !s.is_empty()) {
            parts.push(name.replace(['\r', '\n'], " "));
        }
    }
    let day = |key: &str| source[key].as_str().and_then(|date| date.get(..10));
    if let Some(first) = day("first_row_at") {
        parts.push(match day("last_row_at") {
            Some(last) if first != last => format!("{first} – {last}"),
            _ => first.to_owned(),
        });
    }
    parts.join(" · ")
}

pub(super) fn view(app: &App, tk: &Tk) -> Option<El> {
    if detail::switching_book(app)
        || app.prefs.hide_sensitive()
        || app.wallets.imports.inbox.working()
    {
        return None;
    }
    let state = &app.wallets.imports.history;
    let open = state.scope.as_ref() == Some(&app.expected_scope());
    let label = if open {
        "connections:detail.imports.hideHistory"
    } else {
        "connections:detail.imports.history"
    };
    let toggle = button(
        tk,
        "imports-history-toggle",
        Variant::Ghost,
        Size::Sm,
        None,
        &t(label),
        true,
    )
    .on_press(move |app: &mut App| {
        if open {
            app.wallets.imports.history = History::default()
        } else {
            request(app)
        }
    });
    let mut body = col().w_full().max_w(tk.r(56.)).gap(tk.r(0.5)).child(toggle);
    if !app.encrypted {
        body = body.child(
            row().w_full().justify_center().child(
                text(t("connections:detail.imports.plainHistory"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            ),
        );
    }
    if !open {
        return Some(body);
    }
    let hint = |key| text(t(key)).font(tk.tsm(400.)).color(tk.muted_fg).wrap();
    if state.failed {
        return Some(
            body.child(hint("connections:detail.imports.historyFailed"))
                .child(
                    button(
                        tk,
                        "history-retry",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("common:actions.retry"),
                        true,
                    )
                    .on_press(request),
                ),
        );
    }
    if state.ticket.is_some() && state.entries.is_empty() {
        return Some(body.child(hint("connections:detail.imports.historyLoading")));
    }
    if state.entries.is_empty() {
        return Some(body.child(hint("connections:detail.imports.historyEmpty")));
    }
    let mut list = col()
        .w_full()
        .gap(tk.r(0.75))
        .padding(tk.card_pad())
        .child(hint("connections:detail.imports.undoOrder"));
    for (i, item) in state.entries.iter().enumerate() {
        let date = detail::date_label(item["imported_at"].as_str().unwrap_or_default());
        let summary = tr(
            "connections:detail.imports.historyCounts",
            &[
                ("runs", &item["runs"].to_string()),
                ("added", &item["inserted"].to_string()),
                ("updated", &item["modified"].to_string()),
            ],
        );
        let mut description = col()
            .min_w(0.)
            .shrink()
            .gap(tk.r(0.25))
            .child(text(date).font(tk.tsm(500.)).color(tk.fg))
            .child(text(summary).font(tk.txs(400.)).color(tk.muted_fg).wrap());
        if let Some(sources) = item["sources"].as_array().filter(|s| !s.is_empty()) {
            for source in sources {
                let label = source_line(source);
                if !label.is_empty() {
                    description =
                        description.child(text(label).font(tk.txs(400.)).color(tk.fg).wrap());
                }
            }
            let more =
                (item["runs"].as_u64().unwrap_or_default() as usize).saturating_sub(sources.len());
            if more > 0 {
                description = description.child(
                    text(tc("connections:detail.imports.moreFiles", more, &[]))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg),
                );
            }
        }
        let mut line = row()
            .w_full()
            .flex_wrap()
            .center_y()
            .justify_between()
            .gap(tk.r(0.5))
            .child(description);
        if let Some(at) = item["undone_at"].as_str() {
            line = line.child(
                text(tr(
                    "connections:detail.imports.undoneOn",
                    &[("date", &detail::date_label(at))],
                ))
                .font(tk.txs(400.))
                .color(tk.muted_fg),
            );
        } else if item["can_preview"] == true {
            let receipt = item.clone();
            line = line.child(
                button(
                    tk,
                    format!("imports-undo-{i}"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t("connections:detail.imports.previewWhole"),
                    true,
                )
                .on_press(move |app: &mut App| {
                    detail::actions::open_rollback(app, receipt.clone())
                }),
            );
        } else {
            line = line.child(hint(if item["coverage_only"] == true {
                "connections:detail.imports.coverageOnly"
            } else {
                "connections:detail.imports.noPreview"
            }));
        }
        list = list.child(line);
    }
    if state.more {
        list = list.child(
            button(
                tk,
                "history-more",
                Variant::Outline,
                Size::Sm,
                None,
                &t("connections:detail.imports.older"),
                state.ticket.is_none(),
            )
            .on_press(request),
        );
    }
    body = body.child(ui::surface(tk).w_full().child(list));
    Some(body)
}

pub(super) fn scene(app: &mut App) {
    crate::wallets::scene_route(app, "/imports");
    app.wallets.imports.history = History {
        scope: Some(app.expected_scope()),
        entries: vec![
            json!({"id":"whole:a","imported_at":"2026-03-02T13:45:00Z","inserted":54,"modified":3,"runs":2,"can_preview":true,"sources":[{"label":"Kraken","filename":"Kraken.csv","first_row_at":"2025-01-02","last_row_at":"2025-03-31"},{"label":"Bitpanda","filename":"Bitpanda.csv","first_row_at":"2025-02-01","last_row_at":"2025-02-01"}]}),
            json!({"id":"whole:b","imported_at":"2026-03-01T10:00:00Z","inserted":12,"modified":0,"runs":1,"undone_at":"2026-03-01T11:00:00Z"}),
        ],
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Route,
        tests::{answer, drop_answers, quiet_app},
    };

    #[test]
    fn history_shows_each_source_and_collapses_a_single_day() {
        let mut item = json!({"label":"Kraken","filename":"ledger.csv",
            "first_row_at":"2025-01-02T09:00:00Z","last_row_at":"2025-01-02T19:00:00Z"});
        assert_eq!(source_line(&item), "Kraken · ledger.csv · 2025-01-02");
        item["last_row_at"] = json!("2025-03-31T12:00:00Z");
        assert_eq!(
            source_line(&item),
            "Kraken · ledger.csv · 2025-01-02 – 2025-03-31"
        );
    }

    fn deliver(app: &mut App, kind: &str, data: Value) {
        let id = app
            .pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone();
        drop_answers(app);
        answer(app, &id, kind, data);
        app.pump();
    }

    #[test]
    fn history_keeps_its_page_through_a_preview_and_ignores_a_closed_request() {
        let mut app = quiet_app();
        app.route = Route("/imports".into());
        app.encrypted = false;
        app.locked = false;
        crate::shell::on_leave(&mut app);
        assert!(view(&app, &app.tk()).is_some());
        request(&mut app);
        let entries: Vec<_> = (0..=PAGE)
            .map(|i| json!({"id":format!("whole:{i}")}))
            .collect();
        deliver(&mut app, "ui.imports.list", json!({"history":entries}));
        assert_eq!(app.wallets.imports.history.entries.len(), PAGE);
        assert!(app.wallets.imports.history.more);
        detail::actions::open_rollback(&mut app, entries[0].clone());
        deliver(
            &mut app,
            "ui.imports.rollback",
            json!({"batch":entries[0], "applied":false, "plan_digest":"preview"}),
        );
        assert_eq!(app.wallets.imports.history.entries.len(), PAGE);
        assert!(app.wallets.detail.rollback.take().unwrap().plan.is_some());
        request(&mut app);
        assert_eq!(
            app.sent.last().unwrap().1["before"],
            entries[PAGE - 1]["id"]
        );
        super::super::leave(&mut app);
        deliver(
            &mut app,
            "ui.imports.list",
            json!({"history":[entries[PAGE]]}),
        );
        assert!(app.wallets.imports.history.entries.is_empty());
    }
}
