use kassiber_extension_sdk::{ui::*, Input, Manifest};
use serde_json::json;

#[test]
fn the_page_fixture_matches_the_v1_form_wire_format() {
    let source = include_str!("../../extensions/tests/fixtures/pages.json");
    let manifest: Manifest = serde_json::from_str(source).unwrap();
    assert_eq!(
        json!(manifest),
        serde_json::from_str::<serde_json::Value>(source).unwrap()
    );
    let page = manifest
        .actions
        .iter()
        .find(|a| a.name == "convert")
        .unwrap()
        .page
        .as_ref()
        .unwrap();
    let form = Form::from([
        ("amount".into(), Answer::Text("0.00000000001".into())),
        ("label".into(), Answer::Text("Demo".into())),
        ("unit".into(), Answer::Text("BTC".into())),
        ("out".into(), Answer::Toggle(false)),
    ]);
    assert!(page
        .fields
        .iter()
        .all(|field| field.accepts(&form[&field.id])));
    let input = Input::from_form(&form);
    assert_eq!(input.form().unwrap(), form);
    assert_eq!(
        input.bytes().unwrap(),
        br#"{"amount":"0.00000000001","label":"Demo","out":false,"unit":"BTC"}"#
    );
    let schema: serde_json::Value =
        serde_json::from_str(include_str!("../manifest.schema.json")).unwrap();
    assert_eq!(
        schema["$defs"]["page"]["properties"]["fields"]["maxItems"],
        MAX_FIELDS
    );
}

#[test]
fn forms_reject_ambiguous_types_and_multiple_documents() {
    for s in [
        r#"{"amount":1}"#,
        r#"{"value":null}"#,
        r#"{"a":"1","\u0061":"2"}"#,
        r#"{} {}"#,
        r#"[]"#,
    ] {
        assert!(Input::file(s.as_bytes()).form().is_err(), "{s}");
    }
    assert!(Input::None.form().is_err());
}

#[test]
fn typed_history_manifest_and_field_grant_round_trip() {
    let source = include_str!("../../extensions/tests/fixtures/history.json");
    let m: Manifest = serde_json::from_str(source).unwrap();
    assert_eq!(
        json!(m),
        serde_json::from_str::<serde_json::Value>(source).unwrap()
    );
    let schema = m.records.unwrap();
    let grant = schema.read("status").unwrap().grant();
    assert!(grant.starts_with("selected:issue.key,"));
    assert!(grant.contains("receive.msat"));
    assert!(!grant.contains("customer"));
    assert!(schema.read("list").unwrap().grant().starts_with("all:"));
    assert!(schema.read("issue").is_none());
}
