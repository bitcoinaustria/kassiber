//! Frozen single-price overrides in desktop_journals and review_sessions.
//! Compare the local guard separately from the original Python audit bytes.
use crate::support::{path, text, Desk, TableMask};
use kassiber_pyjson::Value;

pub fn legacy_diff(table: &str, columns: &[String], values: &mut [String]) {
    if table == "transaction_edit_fields" {
        let column = |key| columns.iter().position(|c| c == key).unwrap();
        let field = &values[column("field")];
        if field.starts_with("\"fiat_") || field.starts_with("\"pricing_") {
            values[column("diff_json")] = "\"{}\"".into();
        }
    }
}

pub fn run(desk: &mut Desk, requests: &[String], id: &str, mask: TableMask) -> Vec<Value> {
    let prices = "SELECT e.transaction_id, f.event_id, f.diff_json FROM transaction_edit_fields f
        LEFT JOIN transaction_edit_events e ON e.id=f.event_id
        WHERE f.field GLOB 'fiat_*' OR f.field GLOB 'pricing_*'";
    assert!(!desk
        .connection()
        .prepare(prices)
        .unwrap()
        .exists([])
        .unwrap());
    let previous = desk.table_mask.replace(mask);
    let rows = desk.raw_session("ui.journals.quarantine.resolve", requests, true);
    desk.table_mask = previous;
    let response = rows.last().unwrap();
    assert_eq!(
        path(response, &["data", "action"]).and_then(text),
        Some("price_override")
    );
    let event = path(response, &["data", "resolution", "history_event_id"])
        .and_then(text)
        .unwrap();
    let current = desk.ask(
        "ui.transactions.resolve",
        &format!(r#"{{"query":"{id}","include_pricing_revision":true}}"#),
    );
    assert_eq!(
        path(&current, &["data", "transaction", "id"]).and_then(text),
        Some(id)
    );
    let revision = path(&current, &["data", "transaction", "pricingRevision"])
        .and_then(text)
        .unwrap();
    let expected = format!(r#"{{"pricing_revision_after":"{revision}"}}"#);
    let db = desk.connection();
    let mut stmt = db.prepare(prices).unwrap();
    let mut fields = stmt.query([]).unwrap();
    let mut checked = 0;
    while let Some(row) = fields.next().unwrap() {
        assert_eq!(row.get::<_, String>(0).unwrap(), id);
        assert_eq!(row.get::<_, String>(1).unwrap(), event);
        assert_eq!(row.get::<_, String>(2).unwrap(), expected);
        checked += 1;
    }
    assert!(checked > 0);
    rows
}
