//! A model can mention a report, but only a successful export in this
//! conversation supplies its name. No file lookup until the user presses it.
use crate::app::{App, ToastTone};
use crate::assistant::{
    chat,
    model::{Msg, Role, ToolStatus},
};
use crate::i18n::t;

pub(in crate::assistant) fn names(m: &Msg) -> impl Iterator<Item = &str> {
    let saved = m
        .provenance
        .as_ref()
        .and_then(|p| p["local_results"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v["report_filename"].as_str());
    // During streaming and on cancellation there may be no terminal provenance.
    let live = m
        .tool_calls
        .iter()
        .filter_map(|call| {
            if call.name != "ui.reports.export" || call.status != ToolStatus::Done {
                return None;
            }
            let data = &call.result.as_ref()?["data"];
            if data["saved_locally"] != true {
                return None;
            }
            Some(data)
        })
        .flat_map(|data| {
            std::iter::once(data)
                .chain(data["artifacts"].as_array().into_iter().flatten())
                .filter_map(|item| item["filename"].as_str())
        });
    let mut seen = std::collections::HashSet::new();
    saved.chain(live).filter(move |name| {
        m.role == Role::Assistant
            && crate::reports::report::report_basename(name)
            && seen.insert(*name)
    })
}

pub(in crate::assistant) fn allowed(app: &App, name: &str) -> bool {
    !app.locked
        && !app.prefs.hide_sensitive()
        && app.assistant.book.is_some()
        && app.assistant.book == chat::book_now(app)
        && app
            .assistant
            .messages
            .iter()
            .flat_map(names)
            .any(|n| n == name)
}

fn path(app: &mut App, name: &str) -> Option<std::path::PathBuf> {
    if !allowed(app, name) {
        return None;
    }
    crate::reports::report::named_export(app, name).or_else(|| {
        app.toast(
            ToastTone::Error,
            &t("chrome:notifications.feedback.reportOpenFailed"),
            Some(t("chrome:notifications.action.savedFileNotFound")),
            Some("report-open"),
        );
        None
    })
}

pub(in crate::assistant) fn open(app: &mut App, name: &str) {
    if let Some(path) = path(app, name) {
        crate::reports::report::open_export(app, &path.to_string_lossy());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::stream;
    use serde_json::json;

    const FILE: &str = "kassiber-wealth-2026-12-31-minimal-20270102-120000.pdf";

    #[test]
    fn interrupted_batch_only_links_confirmed_managed_names() {
        let mut m = Msg::new("a", Role::Assistant, "");
        let xlsx = "kassiber-austrian-e1kv-2025-20261231-120000.xlsx";
        stream::apply_record(
            &mut m,
            &json!({"kind":"ai.chat.tool_call","data":{"call_id":"batch","name":"ui.reports.export"}}),
            false,
        );
        stream::apply_record(
            &mut m,
            &json!({"kind":"ai.chat.tool_result","data":{"call_id":"batch","ok":true,"envelope":{"data":{
                "saved_locally":true,"complete":false,"artifacts":[{"filename":FILE},{"filename":xlsx},{"filename":"../other.csv"}]
            }}}}),
            false,
        );
        assert_eq!(names(&m).collect::<Vec<_>>(), [FILE, xlsx]);
    }

    #[test]
    fn only_a_successful_export_supplies_a_live_report() {
        let mut m = Msg::new("a", Role::Assistant, FILE);
        assert!(names(&m).next().is_none());
        for (i, (name, ok, saved)) in [
            ("ui.reports.summary", true, true),
            ("ui.reports.export", false, true),
            ("ui.reports.export", true, false),
            ("ui.reports.export", true, true),
        ]
        .into_iter()
        .enumerate()
        {
            let id = i.to_string();
            stream::apply_record(
                &mut m,
                &json!({"kind":"ai.chat.tool_call","data":{"call_id":id,"name":name}}),
                false,
            );
            stream::apply_record(
                &mut m,
                &json!({"kind":"ai.chat.tool_result","data":{"call_id":id,"ok":ok,"envelope":{"data":{"filename":FILE,"saved_locally":saved}}}}),
                false,
            );
            assert_eq!(names(&m).next(), (i == 3).then_some(FILE));
        }
    }

    #[test]
    fn analysis_receipt_requires_the_original_book_and_a_managed_basename() {
        let mut a = chat::tests::ready_app();
        a.assistant.book = chat::book_now(&a);
        let mut m = Msg::new("a", Role::Assistant, "");
        let file = "kassiber-analysis-20261231-120000.csv";
        m.provenance = Some(
            json!({"local_results":[{"report_filename":file},{"report_filename":"../other.csv"}]}),
        );
        a.assistant.messages.push(m);
        assert!(allowed(&a, file));
        assert!(!allowed(&a, "../other.csv"));
        a.assistant.book = Some(("another".into(), "book".into()));
        assert!(!allowed(&a, file));
    }
}
