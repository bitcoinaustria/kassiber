//! `ui.profiles.delete` end to end through the daemon: the typed name is checked
//! against the book it names, the plaintext acknowledgement is required, and
//! only that book goes.
#![cfg(feature = "test-harness")]

mod support;

use kassiber_pyjson::Value;
use support::{path, text, Desk};

fn labels(desk: &Desk) -> Vec<String> {
    let snapshot = desk.ask("ui.profiles.snapshot", "{}");
    support::list(&snapshot, &["data", "workspaces"])
        .iter()
        .flat_map(|w| support::list(w, &["profiles"]))
        .filter_map(|p| path(p, &["name"]).and_then(text).map(str::to_owned))
        .collect()
}

#[test]
fn a_named_book_is_deleted_only_with_its_exact_name_and_the_acknowledgement() {
    let desk = Desk::new("book_delete");
    desk.change(
        "INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('second','w','Second','2026');",
    );
    let before = labels(&desk);
    assert!(before.contains(&"Second".to_owned()));
    let ask = |name: &str, ack: &str| {
        desk.ask(
            "ui.profiles.delete",
            &format!(
                r#"{{"profile_id":"second","confirm":"DELETE","confirm_profile":"{name}","auth_response":{{"plaintext_delete_ack":"{ack}"}}}}"#
            ),
        )
    };
    // The open book's name is not the named book's.
    let open = before.iter().find(|l| *l != "Second").unwrap();
    for (name, ack) in [(open.as_str(), "DELETE LOCAL DATA"), ("Second", "yes")] {
        assert_eq!(support::kind_of(&ask(name, ack)), "error", "{name} {ack}");
    }
    assert_eq!(labels(&desk), before);

    let done = ask("Second", "DELETE LOCAL DATA");
    assert_eq!(
        path(&done, &["data", "activeChanged"]),
        Some(&Value::Bool(false)),
        "{done:?}"
    );
    assert_eq!(
        labels(&desk),
        before
            .into_iter()
            .filter(|l| l != "Second")
            .collect::<Vec<_>>()
    );
}
