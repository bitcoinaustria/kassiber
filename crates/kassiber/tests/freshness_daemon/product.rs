//! tests/test_rust_freshness_product.py: a product sync held at its first
//! history fetch while its source is paused.

use crate::live::{at, fetch, same, str_at, unpublished, Live};
use crate::session::{assert_same_rows, field};

#[test]
fn wallet_sync_refuses_a_reassigned_or_ambiguous_label_before_fetch() {
    let kind = "ui.wallets.sync_checked";
    for collision in [false, true] {
        let live = Live::new(
            "product",
            "test_product_source_controls_remain_available_during_fetch",
            "pause-ui.wallets.sync-esplora",
            0,
        );
        if collision {
            // The displayed wallet's label also names another wallet by ID.
            live.execute(
                "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at)
                 SELECT 'Cold',workspace_id,profile_id,'Second',kind,config_json,created_at
                 FROM wallets WHERE id='a'",
            );
        }
        let mut daemon = live.start(None);
        for (request, args) in [
            (
                "no-scope",
                r#"{"wallet":"Cold","expected_wallet_id":"a","process_journals":false}"#,
            ),
            (
                "no-id",
                r#"{"wallet":"Cold","expected_scope":{"workspace_id":"w","profile_id":"p"},"process_journals":false}"#,
            ),
            (
                "no-choice",
                r#"{"wallet":"Cold","expected_scope":{"workspace_id":"w","profile_id":"p"},"expected_wallet_id":"a"}"#,
            ),
        ] {
            daemon.send(kind, request, Some(args));
            let reply = daemon.until(request, Some(kind));
            assert_eq!(
                str_at(&reply, &["error", "code"]),
                "validation",
                "{reply:?}"
            );
        }
        let expected = if collision { "a" } else { "previous" };
        let args = format!(
            r#"{{"wallet":"Cold","expected_scope":{{"workspace_id":"w","profile_id":"p"}},"expected_wallet_id":"{expected}","process_journals":false}}"#
        );
        daemon.send(kind, "sync", Some(&args));
        let reply = daemon.until("sync", Some(kind));
        assert_eq!(str_at(&reply, &["error", "code"]), "stale_context");
        assert_eq!(live.count("SELECT count(*) FROM freshness_jobs"), 0);
        let writes = live.prepared.tape.with_extension("writes");
        assert!(!writes.exists() || std::fs::read(&writes).unwrap().is_empty());
        unpublished(&live);
        if !collision {
            daemon.send(kind, "retry", Some(&args.replace("previous", "a")));
            let retry = daemon.until("retry", Some(kind));
            assert_eq!(field(&retry, "kind"), kind, "{retry:?}");
            assert_eq!(
                at(&retry, &["data", "journals"]),
                &kassiber_pyjson::Value::Null
            );
            assert_eq!(live.count("SELECT count(*) FROM freshness_jobs"), 1);
            assert!(!std::fs::read(&writes).unwrap().is_empty());
        }
        daemon.finish();
        crate::live::no_extra_requests(&live);
    }
}

pub fn test_product_source_controls_remain_available_during_fetch() {
    let param = "pause-ui.wallets.sync-esplora";
    let kind = "ui.wallets.sync";
    let args = r#"{"process_journals": false}"#;
    let live = Live::new(
        "product",
        "test_product_source_controls_remain_available_during_fetch",
        param,
        0,
    );
    let mut daemon = live.start(Some(fetch(param)));
    daemon.send(kind, "sync", Some(args));
    live.wait_held();
    let before = crate::golden::snapshot(&live.prepared.book);
    daemon.send(
        "test.freshness.select",
        "busy",
        Some(&format!(r#"{{"kind": "{kind}", "args": {args}}}"#)),
    );
    assert_eq!(
        str_at(&daemon.until("busy", None), &["error", "code"]),
        "project_operation_in_progress"
    );
    daemon.send(kind, "competing", Some(args));
    assert_eq!(
        str_at(&daemon.until("competing", None), &["error", "code"]),
        "project_operation_in_progress"
    );
    crate::golden::assert_same_book(
        param,
        &crate::golden::snapshot(&live.prepared.book),
        &before,
    );
    let source_key: String = live
        .book()
        .query_row("SELECT source_key FROM freshness_jobs", [], |r| r.get(0))
        .unwrap();
    daemon.send(
        "ui.freshness.pause",
        "control",
        Some(&format!(r#"{{"source_key": "{source_key}"}}"#)),
    );
    assert_eq!(
        field(&daemon.until("control", None), "kind"),
        "ui.freshness.pause"
    );
    live.release();
    daemon.until("sync", Some(kind));
    // The sync's rows and events are the reference's (recorded where they
    // agreed).
    let session = &crate::golden::calls(&live.case)[0];
    let recorded: Vec<_> = crate::golden::list(crate::golden::value(session, "rows"))
        .iter()
        .filter(|row| field(row, "request_id") == "sync" || same(at(row, &["event"]), "true"))
        .cloned()
        .collect();
    let actual: Vec<_> = daemon
        .rows
        .iter()
        .filter(|row| field(row, "request_id") == "sync" || same(at(row, &["event"]), "true"))
        .cloned()
        .collect();
    assert_same_rows(param, &actual, &recorded);
    daemon.send(
        "ui.freshness.resume",
        "resume",
        Some(&format!(r#"{{"source_key": "{source_key}"}}"#)),
    );
    assert!(same(
        at(&daemon.until("resume", None), &["data", "result", "paused"]),
        "false"
    ));
    unpublished(&live);
    daemon.finish();
    crate::live::no_extra_requests(&live);
    crate::golden::assert_same_book(
        param,
        &crate::golden::snapshot(&live.prepared.book),
        crate::golden::value(session, "after"),
    );
}
