use super::*;
use crate::tests::guest;
use serde_json::json;
use std::fs;

const MANIFEST: &str = include_str!("../../tests/fixtures/history.json");
const ISSUE: &[u8] = include_bytes!("../../tests/fixtures/issue.json");
const SELECT: &[u8] = include_bytes!("../../tests/fixtures/select.json");
const SECRET: &str = "test-only";

fn invoke<'a>(
    ext: &'a Extension,
    state: &Path,
    name: &str,
    mut bytes: &[u8],
    approval: Option<&str>,
) -> Result<Review<'a>> {
    let grant = ext
        .manifest
        .records
        .as_ref()
        .unwrap()
        .read(name)
        .map(Projection::grant);
    Invocation {
        name,
        state,
        input: Some(journal::Source::Stream(&mut bytes)),
        grant: grant.as_deref(),
        approval,
    }
    .execute(ext, SECRET)
}
fn append(ext: &Extension, state: &Path, name: &str, bytes: &[u8]) {
    let view = invoke(ext, state, name, bytes, None).unwrap();
    assert!(
        invoke(ext, state, name, bytes, view.approval.as_deref())
            .unwrap()
            .applied
    );
}

#[test]
fn rejects_ambiguous_commands_and_ungranted_records() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("test.age");
    let ext = guest(MANIFEST, json!({}));
    for bad in [
        r#"{"key":"a","\u006bey":"b"}"#,
        r#"{"rows":[{"n":1,"n":2}]}"#,
        r#"{"f":1.1}"#,
    ] {
        assert!(schema::parse(bad.as_bytes()).is_err());
    }
    for (field, v) in [
        ("due_msat", json!("0.000000000001")),
        ("issued", json!("2026-02-29")),
        ("extra", json!(true)),
        ("key", json!(false)),
    ] {
        let mut bill = schema::parse(ISSUE).unwrap();
        bill[field] = v;
        assert!(invoke(&ext, &state, "issue", &encode(&bill).unwrap(), None).is_err());
    }
    assert!(invoke(
        &ext,
        &state,
        "receive",
        include_bytes!("../../tests/fixtures/partial.json"),
        None
    )
    .is_err());
    let token = invoke(&ext, &state, "issue", ISSUE, None)
        .unwrap()
        .approval
        .unwrap();
    assert!(invoke(
        &ext,
        &dir.path().join("other.age"),
        "issue",
        ISSUE,
        Some(&token)
    )
    .is_err());
    assert!(path(&dir.path().join(".Kassiber-History.LOCK")).is_err());
    assert!(journal::execute(&ext, "list", &state, None, SECRET, None, false).is_err());
    let malicious = guest(MANIFEST, json!({"artifact":"QQ=="}));
    assert!(invoke(&malicious, &state, "issue", ISSUE, None).is_err());
    assert!(!state.exists());
}

#[test]
fn dotted_invoice_identifiers_survive_both_host_exports() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("history.age");
        let ext = guest(MANIFEST, json!({}));
        let mut bill = schema::parse(ISSUE).unwrap();
        let key = format!("invoice.{}", "1".repeat(88));
        bill["key"] = json!(key);
        bill["number"] = json!("2026.0042");
        bill["lines"][0]["description"] = json!("Design: phase 1");
        append(&ext, &state, "issue", &encode(&bill).unwrap());
        let preview = |format| {
            Share {
                source: &state,
                destination: &dir.path().join(format),
                key: &key,
                format,
                approval: None,
                confirmation: None,
            }
            .execute(SECRET)
            .unwrap()
        };
        let invoice = preview("invoice");
        let html = invoice["document"].as_str().unwrap();
        assert!(html.contains("2026.0042") && html.contains("Design: phase 1"));
        let sale: Value =
            serde_json::from_str(preview("sale")["document"].as_str().unwrap()).unwrap();
        assert_eq!(sale["key"], key);
        assert!(!dir.path().join("invoice").exists());
        assert!(!dir.path().join("sale").exists());
    });
}

#[test]
fn unrelated_records_do_not_change_requests_or_host_deliverables() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("history.age");
        let file = dir.path().join("invoice.html");
        let ext = guest(
            MANIFEST,
            json!({"tables":[{"title":"Guest text","columns":["Hello"],"rows":[]}]}),
        );
        append(&ext, &state, "issue", ISSUE);
        // Vary only the grant on an otherwise valid selected read.
        for grant in [
            None,
            Some("selected:issue.key"),
            Some("all:issue.key,receive.msat"),
        ] {
            let mut input = SELECT;
            let denied = Invocation {
                name: "status",
                state: &state,
                input: Some(journal::Source::Stream(&mut input)),
                grant,
                approval: None,
            }
            .execute(&ext, SECRET);
            assert!(denied.is_err());
        }
        let before = invoke(&ext, &state, "status", SELECT, None).unwrap();
        let h = recover(&state, SECRET).unwrap();
        let projected = h
            .project(h.schema.read("status").unwrap(), Some("E7WY9QN3"))
            .unwrap();
        let data = projected[0].json::<Value>().unwrap();
        for field in ["seller", "customer", "payment_instructions"] {
            assert!(data.get(field).is_none());
        }
        let share = |approval, confirmation| {
            Share {
                source: &state,
                destination: &file,
                key: "E7WY9QN3",
                format: "invoice",
                approval,
                confirmation,
            }
            .execute(SECRET)
        };
        let first = share(None, None).unwrap();
        let mut other = schema::parse(ISSUE).unwrap();
        other["key"] = json!("second");
        other["number"] = json!("second");
        other["customer"] = json!("Unrelated customer");
        append(&ext, &state, "issue", &encode(&other).unwrap());
        let after = invoke(&ext, &state, "status", SELECT, None).unwrap();
        assert_eq!(before.preview.request_sha256, after.preview.request_sha256);
        let second = share(None, None).unwrap();
        assert_eq!(first["document"], second["document"]);
        let html = second["document"].as_str().unwrap();
        for s in [
            "Guest text",
            "Unrelated customer",
            "<script",
            "<a ",
            "<img",
            "<svg",
        ] {
            assert!(!html.contains(s));
        }
        assert!(html.contains("0.01200000000 BTC"));
        let terms = dir.path().join("terms.json");
        fs::write(&terms, br#"{"due_msat":"1"}"#).unwrap();
        assert!(share(second["approval"].as_str(), Some(&terms)).is_err());
        assert!(!file.exists());
        fs::write(&terms, encode(&second["terms"]).unwrap()).unwrap();
        assert!(share(first["approval"].as_str(), Some(&terms)).is_err());
        share(second["approval"].as_str(), Some(&terms)).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), html);
        assert!(share(None, None).is_err());
        other["key"] = json!("third");
        other["number"] = json!("third");
        other["customer"] = json!("<img src='https://invalid'>");
        append(&ext, &state, "issue", &encode(&other).unwrap());
        assert!(Share {
            source: &state,
            destination: &dir.path().join("bad.html"),
            key: "third",
            format: "invoice",
            approval: None,
            confirmation: None
        }
        .execute(SECRET)
        .is_err());
    });
}

#[test]
fn live_slot_exhaustion_is_a_capacity_error_before_record_validation() {
    let schema = guest(MANIFEST, json!({})).manifest.records.unwrap();
    let records = (0..=MAX_SLOTS)
        .map(|_| Record {
            action: String::new(),
            author: String::new(),
            data: Value::Null,
        })
        .collect::<Vec<_>>();
    assert_eq!(schema::check(&schema, &records), Err(LIMIT));
    assert_eq!(schema::check(&schema, &records[..MAX_SLOTS]), Err(BAD));
}

#[test]
fn upgrade_cannot_offer_a_copy_that_exceeds_the_logical_limit() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.age");
        let destination = dir.path().join("copy.age");
        let ext = guest(MANIFEST, json!({}));
        let candidate = guest(MANIFEST, json!({"tables":[]}));
        append(&ext, &source, "issue", ISSUE);
        let mut archive = recover(&source, SECRET).unwrap();
        // Fill a valid v2 archive to the byte limit using bounded line items.
        // Even a same-schema copy needs room for its new predecessor.
        let mut template = archive.records.pop().unwrap().data;
        let mut line = template["lines"][0].take();
        line["description"] = json!("");
        template["lines"] = Value::Array(vec![line; 100]);
        for i in 0..320 {
            template["key"] = json!(i.to_string());
            template["number"] = json!(i.to_string());
            archive.records.push(Record {
                action: "issue".into(),
                author: ext.digest.clone(),
                data: template.clone(),
            });
        }
        let free = 32 * MIB - encode(&archive).unwrap().len();
        let lines = archive
            .records
            .iter_mut()
            .flat_map(|r| r.data["lines"].as_array_mut().unwrap());
        for (i, line) in lines.enumerate() {
            line["description"] = json!("x".repeat(free / 32_000 + usize::from(i < free % 32_000)));
        }
        let bytes = encode(&archive).unwrap();
        assert_eq!(bytes.len(), 32 * MIB);
        fs::write(
            &source,
            kassiber_backup::seal_with_passphrase(&bytes, SECRET).unwrap(),
        )
        .unwrap();
        let preview = |access| {
            Upgrade {
                source: &source,
                destination: &destination,
                candidate: &candidate,
                access,
                approval: None,
            }
            .execute(SECRET)
        };
        let first = preview(None).unwrap();
        assert_eq!(preview(first["access"].as_str()), Err(LIMIT));
        assert!(!destination.exists());
    });
}

#[test]
fn candidate_cannot_read_by_id_and_only_a_bound_copy_can_commit() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.age");
        let dest = dir.path().join("b.age");
        let ext = guest(MANIFEST, json!({}));
        let mut reordered: Value = serde_json::from_str(MANIFEST).unwrap();
        let fields = reordered["records"]["types"][0]["fields"]
            .as_array_mut()
            .unwrap();
        fields.reverse();
        for field in fields {
            if let Some(rows) = field
                .pointer_mut("/kind/rows/fields")
                .and_then(Value::as_array_mut)
            {
                rows.reverse();
            }
        }
        let candidate = guest(&reordered.to_string(), json!({"tables":[]}));
        append(&ext, &source, "issue", ISSUE);
        assert_ne!(candidate.digest, ext.digest);
        assert!(invoke(&candidate, &source, "status", SELECT, None).is_err());
        let original = fs::read(&source).unwrap();
        let run = |access, approval| {
            Upgrade {
                candidate: &candidate,
                source: &source,
                destination: &dest,
                access,
                approval,
            }
            .execute(SECRET)
        };
        let a = run(None, None).unwrap();
        assert!(!a.to_string().contains("Orchard"));
        assert!(run(Some("wrong"), None).is_err());
        let b = run(a["access"].as_str(), None).unwrap();
        assert_eq!(b["diff"]["copied"], 1);
        assert!(run(a["access"].as_str(), Some("wrong")).is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(!dest.exists());
        append(
            &ext,
            &source,
            "receive",
            include_bytes!("../../tests/fixtures/partial.json"),
        );
        assert!(run(a["access"].as_str(), b["approval"].as_str()).is_err());
        assert!(!dest.exists());
        let c = run(None, None).unwrap();
        assert_eq!(a["synthetic_request"], c["synthetic_request"]);
        let d = run(c["access"].as_str(), None).unwrap();
        let e = run(c["access"].as_str(), d["approval"].as_str()).unwrap();
        assert_ne!(e["history_id"], e["new_history_id"]);
        assert!(invoke(&ext, &source, "status", SELECT, None).is_ok());
        assert!(invoke(&candidate, &dest, "status", SELECT, None).is_ok());
        assert!(invoke(&ext, &dest, "status", SELECT, None).is_err());
        let restored = recover(&dest, SECRET).unwrap();
        assert_eq!(restored.predecessors[0].package, ext.digest);
        assert_eq!(restored.records[0].author, ext.digest);
    });
}

#[test]
fn erasure_survives_append_upgrade_and_a_second_erasure() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("original.age");
        let dest = dir.path().join("new.age");
        let ext = guest(MANIFEST, json!({}));
        let candidate = guest(MANIFEST, json!({"tables":[]}));
        let remove = |path: &Path, key: &str| {
            let view = erase(path, key, SECRET, None).unwrap();
            erase(path, key, SECRET, view["approval"].as_str()).unwrap();
        };
        append(&ext, &source, "issue", ISSUE);
        remove(&source, "E7WY9QN3");
        assert!(invoke(&ext, &source, "status", SELECT, None).is_err());
        let mut other = schema::parse(ISSUE).unwrap();
        other["key"] = json!("next");
        other["number"] = json!("next-invoice");
        other["customer"] = json!("Next customer");
        append(&ext, &source, "issue", &encode(&other).unwrap());
        let copy = |access, approval| {
            Upgrade {
                candidate: &candidate,
                source: &source,
                destination: &dest,
                access,
                approval,
            }
            .execute(SECRET)
            .unwrap()
        };
        let first = copy(None, None);
        let access = first["access"].as_str();
        let second = copy(access, None);
        assert_eq!(second["diff"]["copied"], 1);
        copy(access, second["approval"].as_str());
        let restored = recover(&dest, SECRET).unwrap();
        assert_eq!(restored.erased, [1]);
        assert_eq!(restored.records[0].data, other);
        assert!(invoke(&candidate, &dest, "status", SELECT, None).is_err());
        remove(&dest, "next");
        let empty = recover(&dest, SECRET).unwrap();
        assert_eq!(empty.erased, [1, 2]);
        assert!(empty.records.is_empty());
        assert_eq!(recover(&source, SECRET).unwrap().records.len(), 1);
    });
}

#[test]
fn portable_recovery_beyond_v1_limits_needs_no_guest() {
    kassiber_backup::with_test_work_factor(8, || {
        let dir = tempfile::tempdir().unwrap();
        let schema = serde_json::from_str::<sdk::Manifest>(MANIFEST)
            .unwrap()
            .records
            .unwrap();
        let mut h = Archive {
            format: FORMAT.into(),
            package: "a".repeat(64),
            history_id: identity().unwrap(),
            schema,
            predecessors: vec![],
            records: vec![],
            erased: vec![],
            log: Default::default(),
        };
        let template = schema::parse(ISSUE).unwrap();
        for i in 0..4100 {
            let mut data = template.clone();
            data["key"] = json!(i.to_string());
            data["number"] = json!(i.to_string());
            data["customer"] = json!("x".repeat(128));
            h.records.push(Record {
                author: h.package.clone(),
                action: "issue".into(),
                data,
            });
        }
        let backup = dir.path().join("backup.age");
        fs::write(&backup, h.seal(SECRET).unwrap()).unwrap();
        assert!(backup.metadata().unwrap().len() > 2 * MIB as u64);
        let copy = dir.path().join("restored.age");
        fs::copy(&backup, &copy).unwrap();
        let restored = recover(&copy, SECRET).unwrap();
        assert_eq!(digest(&h).unwrap(), digest(&restored).unwrap());
        assert_eq!(
            restored
                .project(restored.schema.read("status").unwrap(), Some("4099"))
                .unwrap()
                .len(),
            1
        );
    });
}
