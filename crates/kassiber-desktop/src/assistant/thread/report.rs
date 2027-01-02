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
    if name.starts_with("kassiber-workspace-") {
        super::super::workspace::open_receipt(app, name);
        return;
    }
    if let Some(path) = path(app, name) {
        if crate::assistant::pdf::previewable(name) {
            crate::assistant::pdf::open(app, name, path);
        } else {
            crate::toastopen::managed_action(app, path, crate::toastopen::Act::Open);
        }
    }
}

pub(in crate::assistant) fn action(app: &mut App, name: &str, act: crate::toastopen::Act) {
    if let Some(path) = path(app, name) {
        crate::toastopen::managed_action(app, path, act);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::{model, stream};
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
    fn click_saved_report_in_followup_rechecks_the_book_and_file() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("exports/reports");
        std::fs::create_dir_all(&folder).unwrap();
        let pdf = folder.join(FILE);
        std::fs::write(&pdf, b"fixture").unwrap();
        let canonical = pdf.canonicalize().unwrap();
        let size = (420., 640.);
        let spec = rune::AppSpec::new("Assistant", size, chat::tests::ready_app, |app, cx| {
            let mut layer = vec![];
            let p = super::super::view(app, cx, &app.tk(), false, &mut layer);
            rune_kit::root(rune::col().w_full().h_full().child(p), layer)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let a = &mut rt.state;
        a.daemon = crate::daemon::Supervisor::new(crate::daemon::Launch {
            data_root: Some(root.path().join("data")),
            explicit_root: false,
            bin_flag: None,
            binary: "kassiber".into(),
            env: vec![],
        });
        a.assistant.book = chat::book_now(a);
        a.assistant.messages = model::stored_messages(&json!({"messages":[
            {"role":"assistant","content":"Saved", "provenance":{"local_results":[{"report_filename":FILE}]}},
            {"role":"user","content":"Which report?"},
            {"role":"assistant","content":format!("Keep `{FILE}`.")}
        ]}));
        let opens = || {
            crate::toastopen::recorded()
                .iter()
                .filter(|args| {
                    args.last()
                        .is_some_and(|p| std::path::Path::new(p) == canonical)
                })
                .count()
        };
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        assert_eq!(opens(), 0);
        let [x, y, _, _] = rt
            .elements()
            .into_iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Keep ") && s.contains(FILE))
            })
            .unwrap()
            .rect;
        rt.pointer_move(x + 62., y + 10.);
        rt.pointer_down(x + 62., y + 10.);
        rt.pointer_up(x + 62., y + 10.);
        rt.frame(1. / 60.);
        assert_eq!(opens(), 0);
        assert!(crate::assistant::pdf::active(&rt.state));
        rt.secondary_down(x + 62., y + 10.);
        rt.secondary_up(x + 62., y + 10.);
        rt.frame(1. / 60.);
        rt.frame(0.25);
        assert_eq!(opens(), 0);
        assert!(crate::assistant::pdf::active(&rt.state));
        assert!(rt.find("asst-link-open").is_some());
        assert!(rt.find("asst-link-copy").is_none());
        let (mx, my) = rt.find("asst-link-reveal").unwrap();
        rt.pointer_move(mx, my);
        rt.pointer_down(mx, my);
        rt.pointer_up(mx, my);
        rt.frame(1. / 60.);
        let expected = crate::toastopen::commands(
            crate::persist::file::Os::current(),
            crate::toastopen::Act::Reveal,
            &canonical,
            false,
        )[0]
        .argv();
        assert!(crate::toastopen::recorded().contains(&expected));
        let prior = opens();
        let a = &mut rt.state;
        a.assistant.book = Some(("other".into(), "book".into()));
        open(a, FILE);
        action(a, FILE, crate::toastopen::Act::Reveal);
        assert_eq!(opens(), prior);
        a.assistant.book = chat::book_now(a);
        for bad in [
            "../other.pdf",
            "kassiber-../other.pdf",
            "kassiber-x.pdf.exe",
            r"kassiber-x\other.pdf",
            "kassiber-x:stream.pdf",
        ] {
            assert!(!crate::reports::report::report_basename(bad));
        }
        std::fs::remove_file(&pdf).unwrap();
        open(a, FILE);
        assert_eq!(opens(), prior);
        assert!(!a.toasts.is_empty());
        #[cfg(unix)]
        {
            let other = folder.join("kassiber-other.pdf");
            std::fs::write(&other, b"other").unwrap();
            std::os::unix::fs::symlink(&other, &pdf).unwrap();
            assert!(crate::reports::report::named_export(a, FILE).is_none());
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
