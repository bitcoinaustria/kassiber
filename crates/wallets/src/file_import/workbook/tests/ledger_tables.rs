//! A ledger table imported from where it is in the file
//! (`ledger::Table`): another sheet, below a title, with rows that are not
//! entries. The assistant's own handlers (`kassiber_ai::file_analysis`,
//! `kassiber_ai::chat_imports`) run over a real book, so the selection is
//! followed from the tool arguments to the stored rows and the run record.
use super::{chat_state, written};
use crate::file_import::analysis;
use crate::file_import::attachment::{plan_or_apply, AttachmentImport, Identities};
use crate::file_import::ledger::{self, ColumnMap, Table};
use crate::file_import::tests::{fixture, scalar};
use kassiber_ai::chat_imports::import_attachment_for_ai;
use kassiber_ai::executor::{denial_for, model_copy, Book as AiBook, Maintenance};
use kassiber_ai::file_analysis::analyze_attached_file;
use kassiber_ai::redact::floor_blanked_keys;
use kassiber_ai::ToolError;
use kassiber_envelope::{dict, get, s};
use kassiber_pyjson::Value as Py;
use kassiber_store::rusqlite::Connection;
use kassiber_test_support::xlsx::journal_workbook;
use serde_json::{json, Value as Json};

/// A book that answers the two chat tools the way the daemon's does
/// (`kassiber_daemon::onboarding::analyze_source`, `RealStore`).
struct Chat<'a> {
    conn: &'a Connection,
}
impl AiBook for Chat<'_> {
    fn database_in_scope(&mut self, _: &str) -> Result<bool, ToolError> {
        Ok(true)
    }
    fn context(&mut self) -> Result<(Py, Py), ToolError> {
        Ok((s("ws"), s("p")))
    }
    fn maintain_for_read(&mut self, _: bool) -> Result<Maintenance, ToolError> {
        unreachable!("an import plan refreshes nothing")
    }
    fn read(&mut self, kind: &str, _: &Py, _: &'static str) -> Result<Py, ToolError> {
        unreachable!("{kind} is not read here")
    }
    fn active_profile(&mut self) -> Result<String, ToolError> {
        Ok("p".into())
    }
    fn analyze_file(&mut self, source: &str, arguments: &Py) -> Result<Py, ToolError> {
        let mapping = match get(arguments, "column_map") {
            Some(map @ Py::Dict(_)) => Some(ColumnMap::from_python(map)?),
            _ => None,
        };
        let table = Table::from_python(arguments)?;
        Ok(analysis::analyze_table(
            source,
            mapping.as_ref(),
            5,
            &table,
        )?)
    }
    fn attachment_import(
        &mut self,
        source: &str,
        request: &Py,
        expected: Option<&Py>,
    ) -> Result<Py, ToolError> {
        Ok(plan_or_apply(
            self.conn,
            AttachmentImport {
                profile_id: "p",
                source_file: source,
                request,
                expected,
            },
            &Identities::default(),
        )?)
    }
}

fn args(value: Json) -> Py {
    kassiber_pytext::loads(&value.to_string()).unwrap()
}
fn shown(value: &Py) -> Json {
    serde_json::from_str(&kassiber_pyjson::dumps(value, &Default::default()).unwrap()).unwrap()
}

/// One tool call as the model reads it: the result, with nothing blanked by
/// the secret floor, or the refusal's code.
fn call(
    conn: &Connection,
    state: &Py,
    tool: &str,
    arguments: Json,
) -> Result<Json, (String, Json)> {
    let mut book = Chat { conn };
    let arguments = args(arguments);
    let result = match tool {
        "analyze" => analyze_attached_file(&arguments, state, &mut book),
        "plan" => import_attachment_for_ai(&mut book, state, &arguments, false),
        "apply" => import_attachment_for_ai(&mut book, state, &arguments, true),
        other => unreachable!("{other}"),
    };
    match result {
        Ok(payload) => {
            assert_eq!(floor_blanked_keys(&payload), Vec::<String>::new(), "{tool}");
            // The model's bytes: no value blanked on the way either.
            let copy = model_copy(&dict([("ok", Py::Bool(true)), ("data", payload.clone())]));
            assert!(!copy.contains("<redacted>"), "{tool}: {copy}");
            Ok(shown(&payload))
        }
        Err(error) => {
            let denial = denial_for(error, None);
            assert_eq!(floor_blanked_keys(&denial), Vec::<String>::new());
            let denial = shown(&denial);
            Err((
                denial["reason"].as_str().unwrap_or_default().to_owned(),
                denial,
            ))
        }
    }
}

/// The stored rows of the book: time, direction and amount in msat.
fn stored(conn: &Connection) -> Vec<(String, String, i64)> {
    conn.prepare("SELECT occurred_at,direction,amount FROM transactions ORDER BY occurred_at")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn approved(mut request: Json, plan: &Json) -> Json {
    request
        .as_object_mut()
        .unwrap()
        .extend(plan["apply_with"].as_object().unwrap().clone());
    request
}

fn blocker_codes(plan: &Json) -> Vec<&str> {
    plan["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|blocker| blocker["code"].as_str().unwrap())
        .collect()
}

#[test]
fn a_ledger_on_the_second_sheet_below_a_title_is_imported_where_it_is() {
    let conn = fixture();
    let (_temp, path) = written("Buchhaltung Mustermann.xlsx", &journal_workbook());
    let full = chat_state(&path, "spreadsheet", true);

    // As the file is read without a selection: the cover sheet. The model
    // is told which sheets hold tables and where to read instead.
    let first = call(&conn, &full, "analyze", json!({})).unwrap();
    assert_eq!(first["confident"], false, "{first}");
    assert_eq!(first.get("table"), None);
    assert_eq!(
        first["tables_guess"],
        json!([
            {"sheet": 2, "sheet_name": "Buchungen", "range": "A3:D8", "columns_row": 3,
             "data_rows": 3, "ledger_columns": true},
            {"sheet": 3, "sheet_name": "Kopie", "range": "A3:D8", "columns_row": 3,
             "data_rows": 3, "ledger_columns": true},
        ])
    );
    assert_eq!(
        first["table_guess"],
        json!({"sheet": 2, "columns_row": 3, "basis": "ledger_columns"})
    );
    assert_eq!(first["next_step"]["action"], "select_table");
    assert_eq!(first["next_step"]["sheet_guess"], 2);
    assert_eq!(first["next_step"]["columns_row_guess"], 3);
    // Nothing is classed where the header was not recognized.
    assert_eq!(first.get("non_entry_rows_guess"), None);
    let plan = call(&conn, &full, "plan", json!({"wallet": "Source"})).unwrap();
    assert_eq!(
        blocker_codes(&plan),
        ["columns_not_recognized", "row_kinds_from_amount_sign"]
    );
    let blocker = &plan["blockers"][0];
    assert_eq!(blocker["remediation"]["action"], "select_table");
    assert_eq!(blocker["remediation"]["sheet_guess"], 2);
    assert_eq!(blocker["remediation"]["columns_row_guess"], 3);
    assert!(blocker["remediation"].get("desktop_only").is_none());

    // The sheet alone: its first row is the title, not the labels.
    let titled = call(&conn, &full, "analyze", json!({"sheet": "Buchungen"})).unwrap();
    assert_eq!(titled["first_row_is_preamble"], true, "{titled}");
    assert_eq!(titled["next_step"]["action"], "pass_columns_row");
    assert_eq!(titled["next_step"]["columns_row_guess"], 3);
    let reason = titled["next_step"]["reason"].as_str().unwrap();
    assert!(reason.contains("columns_row") && reason.contains("guesses"));
    assert!(!reason.contains("Delete") && !reason.contains("re-export"));
    let plan = call(
        &conn,
        &full,
        "plan",
        json!({"wallet": "Source", "sheet": 2}),
    )
    .unwrap();
    assert_eq!(
        blocker_codes(&plan),
        ["header_is_preamble", "row_kinds_from_amount_sign"]
    );
    let blocker = &plan["blockers"][0];
    assert_eq!(blocker["remediation"]["action"], "pass_columns_row");
    assert_eq!(blocker["remediation"]["field"], "columns_row");
    assert_eq!(blocker["remediation"]["columns_row_guess"], 3);
    assert!(blocker["remediation"].get("desktop_only").is_none());
    let message = blocker["message"].as_str().unwrap();
    assert!(message.contains("row 3 of sheet 2") && message.contains("a guess"));

    // The table where it is. Its subtotal and total are named, left out of
    // the counts, and wait for a decision.
    let table = json!({"sheet": 2, "columns_row": 3});
    let analyzed = call(&conn, &full, "analyze", table.clone()).unwrap();
    assert_eq!(
        analyzed["columns"],
        json!(["Datum", "Typ", "Betrag", "Notiz"])
    );
    assert_eq!(analyzed["first_row_is_preamble"], false);
    assert_eq!(analyzed["confident"], true);
    assert_eq!(
        (
            &analyzed["rows_read"],
            &analyzed["mapped"],
            &analyzed["errors"]
        ),
        (&json!(3), &json!(3), &json!(0)),
        "{analyzed}"
    );
    assert_eq!(
        analyzed["table"],
        json!({"sheet": 2, "sheet_name": "Buchungen", "columns_row": 3, "last_row": 8,
            "selected": {"sheet": 2, "columns_row": 3, "last_row": null, "non_entry_rows": null}})
    );
    assert_eq!(
        analyzed["non_entry_rows_guess"],
        json!({"count": 2, "decision": null, "classes": [
            {"class": "subtotal", "count": 1, "rows": [6]},
            {"class": "total", "count": 1, "rows": [8]},
        ]})
    );
    assert_eq!(analyzed["next_step"]["action"], "decide_non_entry_rows");
    assert_eq!(analyzed.get("tables_guess"), None);

    let mut request = json!({"wallet": "Source", "sheet": 2, "columns_row": 3});
    let undecided = call(&conn, &full, "plan", request.clone()).unwrap();
    assert_eq!(blocker_codes(&undecided), ["non_entry_rows_undecided"]);
    let blocker = &undecided["blockers"][0];
    let message = blocker["message"].as_str().unwrap();
    assert!(
        message.starts_with(
            "2 row(s) of the table do not look like entries (subtotal: row 6; total: row 8)."
        ),
        "{message}"
    );
    assert!(message.contains("ui_chat_files_inspect"));
    assert_eq!(blocker["remediation"]["field"], "non_entry_rows");
    assert_eq!(undecided["rows"]["to_import"], 0);

    // Said to be entries, they are read like every row, and rejected here.
    request["non_entry_rows"] = json!("import");
    let imported = call(&conn, &full, "plan", request.clone()).unwrap();
    assert_eq!(blocker_codes(&imported), ["rows_rejected"]);
    assert_eq!(imported["rows"]["in_file"], 5);

    // Skipped: the plan is the three entries.
    request["non_entry_rows"] = json!("skip");
    let plan = call(&conn, &full, "plan", request.clone()).unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(
        plan["rows"],
        json!({"in_file": 3, "to_import": 3, "already_present": 0, "would_update_existing": 0})
    );
    assert_eq!(plan["table"]["selected"]["non_entry_rows"], "skip");
    assert_eq!(plan["non_entry_rows"]["decision"], "skip");
    assert_eq!(plan["non_entry_rows"]["count"], 2);
    assert!(plan["warnings"]
        .as_array()
        .unwrap()
        .contains(&json!("non_entry_rows_skipped")));
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);

    // The digest binds the selection: the same approval does not apply to
    // the identical table on another sheet, to another last row, or without
    // the decision about the rows that are not entries.
    let approval = approved(request.clone(), &plan);
    for (drift, reason) in [
        (json!({"sheet": 3}), "import_plan_stale"),
        (json!({"sheet": "Kopie"}), "import_plan_stale"),
        (json!({"last_row": 8}), "import_plan_stale"),
        (json!({"last_row": 7}), "import_plan_stale"),
        (json!({"non_entry_rows": null}), "import_plan_blocked"),
        (json!({"columns_row": null}), "import_plan_blocked"),
        // The cover sheet has no row 3.
        (json!({"sheet": null}), "validation"),
    ] {
        let mut drifted = approval.clone();
        for (key, value) in drift.as_object().unwrap() {
            drifted[key] = value.clone();
        }
        let (refusal, denial) = call(&conn, &full, "apply", drifted).unwrap_err();
        assert_eq!(refusal, reason, "{drift}: {denial}");
        assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 0);
    }

    // The approved plan applies: exactly the entry rows are in the book.
    let applied = call(&conn, &full, "apply", approval).unwrap();
    assert_eq!(applied["applied"], true, "{applied}");
    assert_eq!(applied["rows"]["to_import"], 3);
    assert_eq!(
        stored(&conn),
        [
            (
                "2025-01-02T00:00:00Z".to_owned(),
                "inbound".to_owned(),
                1_000_000_000
            ),
            (
                "2025-01-15T00:00:00Z".to_owned(),
                "inbound".to_owned(),
                2_000_000_000
            ),
            (
                "2025-02-01T00:00:00Z".to_owned(),
                "outbound".to_owned(),
                500_000_000
            ),
        ]
    );
    // The run records what was read, beside the column map it had none of.
    let run: String = conn
        .query_row("SELECT column_map_json FROM import_batches", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        run,
        r#"{"source_table": {"columns_row": 3, "last_row": null, "non_entry_rows": "skip", "sheet": 2}}"#
    );
    assert_eq!(
        scalar(&conn, "SELECT count(*) FROM import_batch_transactions"),
        3
    );
    // Planned again, every row is already there.
    let again = call(&conn, &full, "plan", request).unwrap();
    assert_eq!(blocker_codes(&again), ["nothing_to_import"]);
}

/// A restricted provider reads the same structure by number: no sheet name,
/// no cell value, no file name; the labels of a real columns row are shown.
#[test]
fn a_restricted_provider_selects_the_table_by_number_and_reads_no_name() {
    let conn = fixture();
    let (_temp, path) = written("Buchhaltung Mustermann.xlsx", &journal_workbook());
    let restricted = chat_state(&path, "spreadsheet", false);
    let names = ["Buchungen", "Deckblatt", "Kopie"];
    let withheld = |value: &Json| {
        let text = value.to_string();
        for private in names.into_iter().chain([
            "Mustermann",
            "Hauptwallet",
            "Erster Kauf",
            "2025-01-02",
            "0.01",
        ]) {
            assert!(!text.contains(private), "{private} in {text}");
        }
    };
    let first = call(&conn, &restricted, "analyze", json!({})).unwrap();
    // No sheet is named. The cover sheet's first row is shown by the header
    // rule this analysis always had: a row of plain words reads as labels.
    let text = first.to_string();
    for name in names {
        assert!(!text.contains(name), "{name} in {text}");
    }
    assert_eq!(first["columns"], json!(["Kunde Mustermann GmbH"]));
    assert_eq!(first["cell_values_withheld"], true);
    assert_eq!(
        first["tables_guess"][0],
        json!({"sheet": 2, "range": "A3:D8", "columns_row": 3, "data_rows": 3,
            "ledger_columns": true, "sheet_name_withheld": true})
    );
    assert_eq!(first["next_step"]["action"], "select_table");
    assert_eq!(first["next_step"]["sheet_guess"], 2);

    let request =
        json!({"wallet": "Source", "sheet": 2, "columns_row": 3, "non_entry_rows": "skip"});
    let analyzed = call(&conn, &restricted, "analyze", request.clone()).unwrap();
    withheld(&analyzed);
    assert_eq!(
        analyzed["columns"],
        json!(["Datum", "Typ", "Betrag", "Notiz"])
    );
    assert_eq!(analyzed["columns_withheld"], 0);
    assert_eq!(
        analyzed["table"],
        json!({"sheet": 2, "columns_row": 3, "last_row": 8, "sheet_name_withheld": true,
            "selected": {"sheet": 2, "columns_row": 3, "last_row": null, "non_entry_rows": "skip"}})
    );
    assert_eq!(
        analyzed["non_entry_rows_guess"]["classes"][1]["rows"],
        json!([8])
    );
    assert_eq!(analyzed["next_step"]["action"], "import");

    let plan = call(&conn, &restricted, "plan", request.clone()).unwrap();
    withheld(&plan);
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(plan["cell_values_withheld"], true);
    assert_eq!(plan["table"]["sheet_name_withheld"], true);
    assert_eq!(plan["table"].get("sheet_name"), None);
    assert_eq!(plan["non_entry_rows"]["count"], 2);
    // The digest is over the plan as computed, name included: a restricted
    // provider's approval applies.
    let approved = approved(request, &plan);
    let applied = call(&conn, &restricted, "apply", approved).unwrap();
    withheld(&applied);
    assert_eq!(applied["applied"], true);
    assert_eq!(scalar(&conn, "SELECT count(*) FROM transactions"), 3);
}

/// A delimited export that opens with a title: `columns_row` reads it where
/// the labels are, with the caller's column map.
#[test]
fn a_skipped_subtotal_keeps_the_dated_adjustment_and_source_line_numbers() {
    let csv = "Report\nDate,Type,Amount,Note\n20250102,Deposit,0.01,Opening balance adjustment\nSubtotal,,20250102,\n2025-01-03,Deposit,oops,\n";
    let (_temp, path) = written("rows.csv", csv.as_bytes());
    let table = Table {
        columns_row: Some(2),
        non_entry_rows: Some(ledger::NonEntryRows::Skip),
        ..Table::default()
    };
    let preview = shown(&ledger::preview_table(&path, None, 10, &table).unwrap());
    assert_eq!(preview["non_entry_rows_guess"]["count"], 1, "{preview}");
    assert_eq!(preview["problems"][0]["row"], 5, "{preview}");
    let (_temp, custom) = written("mapped.csv", csv.replace("Date,", "When paid,").as_bytes());
    let map = ColumnMap::from_json(
        &json!({"date":"When paid","type":"Type","amount":"Amount","note":"Note"}),
    );
    let mapped = shown(&ledger::preview_table(&custom, Some(&map), 10, &table).unwrap());
    assert_eq!(
        mapped["non_entry_rows_guess"],
        preview["non_entry_rows_guess"]
    );
    assert!(ledger::load_table(&path, None, &table)
        .err()
        .unwrap()
        .message
        .contains("row 5"));
}

#[test]
fn a_csv_with_a_preamble_is_imported_through_columns_row() {
    let conn = fixture();
    let csv = "Kontoauszug Hauptwallet\nZeitraum 2025\nDatum,Art der Buchung,Stueck,Notiz\n\
        2025-01-02,Kauf,0.01,a\n2025-01-15,Verkauf,0.005,b\n";
    let (_temp, path) = written("auszug.csv", csv.as_bytes());
    let full = chat_state(&path, "delimited", true);
    let first = call(&conn, &full, "analyze", json!({})).unwrap();
    assert_eq!(first["first_row_is_preamble"], true, "{first}");
    assert_eq!(first["next_step"]["action"], "pass_columns_row");
    assert_eq!(first["next_step"]["sheet_guess"], 1);
    assert_eq!(first["next_step"]["columns_row_guess"], 3);
    // A delimited file's one sheet has no name to show.
    assert_eq!(first["tables_guess"][0].get("sheet_name"), None);
    let map =
        json!({"date": "Datum", "type": "Art der Buchung", "amount": "Stueck", "note": "Notiz"});
    // A map of the real labels cannot work while the title is the header.
    let (refusal, _) = call(
        &conn,
        &full,
        "plan",
        json!({"wallet": "Source", "column_map": map}),
    )
    .unwrap_err();
    assert_eq!(refusal, "column_not_in_file");
    let request = json!({"wallet": "Source", "column_map": map, "columns_row": 3});
    // A wrong name is answered with the labels of the row that was read,
    // for a restricted provider too: its own analysis of that table shows
    // them, where the file's first row would be withheld.
    for access in [true, false] {
        let mut wrong = request.clone();
        wrong["column_map"]["amount"] = json!("Menge");
        let (refusal, denial) = call(
            &conn,
            &chat_state(&path, "delimited", access),
            "plan",
            wrong,
        )
        .unwrap_err();
        assert_eq!(refusal, "column_not_in_file");
        assert_eq!(
            denial["details"]["columns"],
            json!(["Datum", "Art der Buchung", "Stueck", "Notiz"]),
            "full_access={access}: {denial}"
        );
    }
    let plan = call(&conn, &full, "plan", request.clone()).unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(plan["rows"]["to_import"], 2);
    assert_eq!(plan["table"]["sheet"], 1);
    assert_eq!(plan["table"]["sheet_name"], Json::Null);
    assert_eq!(plan.get("non_entry_rows"), None);
    let approved = approved(request, &plan);
    let applied = call(&conn, &full, "apply", approved).unwrap();
    assert_eq!(applied["applied"], true, "{applied}");
    assert_eq!(
        stored(&conn),
        [
            (
                "2025-01-02T00:00:00Z".to_owned(),
                "inbound".to_owned(),
                1_000_000_000
            ),
            (
                "2025-01-15T00:00:00Z".to_owned(),
                "outbound".to_owned(),
                500_000_000
            ),
        ]
    );
    // The run keeps the map and the selection together.
    let run: String = conn
        .query_row("SELECT column_map_json FROM import_batches", [], |r| {
            r.get(0)
        })
        .unwrap();
    let run: Json = serde_json::from_str(&run).unwrap();
    assert_eq!(run["date"], "Datum");
    assert_eq!(
        run["source_table"],
        json!({"sheet": null, "columns_row": 3, "last_row": null, "non_entry_rows": null})
    );
    // A sheet other than the one a delimited file is, is refused.
    let (refusal, denial) = call(&conn, &full, "analyze", json!({"sheet": 2})).unwrap_err();
    assert_eq!(refusal, "validation", "{denial}");
}

#[test]
fn an_attachment_without_send_fees_cannot_acquire_a_model_suggested_fee_reading() {
    for (fee, needs_choice) in [
        (None, false),
        (Some(""), false),
        (Some("0"), false),
        (Some("0.00001"), true),
    ] {
        let csv = match fee {
            None => "Date,Type,Amount,Asset,Note\n2025-05-01,Deposit,0.01012345,BTC,First\n2025-05-02,Withdrawal,0.0007,BTC,Second\n".to_owned(),
            Some(fee) => format!("Date,Type,Amount,Asset,Fee,Note\n2025-05-01,Deposit,0.01012345,BTC,,First\n2025-05-02,Withdrawal,0.0007,BTC,{fee},Second\n"),
        };
        let (_temp, path) = written("history.csv", csv.as_bytes());
        let state = chat_state(&path, "delimited", true);
        for choice in [true, false] {
            let conn = fixture();
            if !choice {
                assert_eq!(
                    conn.execute(
                        "UPDATE wallets SET config_json=? WHERE label='Source'",
                        [r#"{"source_format":"generic_ledger","source_amount_includes_fee":true}"#]
                    )
                    .unwrap(),
                    1
                );
            }
            let bare = call(&conn, &state, "plan", json!({"wallet":"Source"})).unwrap();
            let request = json!({"wallet":"Source","amount_includes_fee":choice});
            let plan = call(&conn, &state, "plan", request.clone()).unwrap();
            assert_eq!(plan["ready"], true, "{plan}");
            if needs_choice {
                assert!(blocker_codes(&bare).contains(&"fee_convention_unconfirmed"));
                assert_eq!(plan["amount_includes_fee"], choice);
            } else {
                assert_eq!(plan["amount_includes_fee"], Json::Null);
                assert_eq!(plan["plan_digest"], bare["plan_digest"]);
            }
            assert!(stored(&conn).is_empty());
            call(&conn, &state, "apply", approved(request, &plan)).unwrap();
            assert_eq!(
                scalar(
                    &conn,
                    "SELECT amount_includes_fee FROM transactions WHERE direction='outbound'"
                ),
                i64::from(needs_choice && choice)
            );
            if !needs_choice {
                assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM transactions WHERE instr(raw_json, '_kassiber_amount_includes_fee') > 0"), 0);
            }
        }
    }
}

#[test]
fn units_in_skipped_subtotals_do_not_block_the_reviewed_table() {
    let csv = "Date,Type,Amount,Extra\n2025-01-02,Deposit,0.01,\nSubtotal,,0.01,BTC\n";
    let (_temp, path) = written("subtotal.csv", csv.as_bytes());
    let state = chat_state(&path, "delimited", true);
    let conn = fixture();
    let mut request = json!({"wallet":"Source","non_entry_rows":"import"});
    let refused = call(&conn, &state, "plan", request.clone()).unwrap();
    assert!(
        blocker_codes(&refused).contains(&"asset_column_unmapped"),
        "{refused}"
    );
    request["non_entry_rows"] = json!("skip");
    let plan = call(&conn, &state, "plan", request.clone()).unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    assert_eq!(plan["non_entry_rows"]["count"], 1);
    call(&conn, &state, "apply", approved(request, &plan)).unwrap();
    assert_eq!(scalar(&conn, "SELECT COUNT(*) FROM transactions"), 1);
}

#[test]
fn omitted_amount_units_do_not_turn_twelve_sats_into_twelve_btc() {
    let csv = "MovementUTC,EntryCategory,CoinQuantity,TokenSymbol,LocalNote\n\
        2025-05-01,Deposit,12,SATS,canary-a\n\
        2025-05-02,Withdrawal,0.0007,BTC,canary-b\n";
    let (_temp, path) = written("units.csv", csv.as_bytes());
    let map = json!({"date":"MovementUTC","type":"EntryCategory","amount":"CoinQuantity"});
    let mapping = ColumnMap::from_python(&args(map.clone())).unwrap();
    let direct = shown(&analysis::analyze(&path, Some(&mapping), 5).unwrap());
    assert_eq!(direct["next_step"]["action"], "map_asset_column");
    assert_eq!(direct["mapped"], 0);
    assert_eq!(direct["preview"], json!([]));
    let refused = ledger::load(&path, Some(&mapping)).err().unwrap();
    assert_eq!(refused.code, "asset_column_unmapped");
    let conn = fixture();
    for full in [false, true] {
        let state = chat_state(&path, "delimited", full);
        let analysis = call(&conn, &state, "analyze", json!({"column_map":map})).unwrap();
        assert_eq!(analysis["asset_column_unmapped"], true);
        let blocked = call(
            &conn,
            &state,
            "plan",
            json!({"wallet":"Source","column_map":map}),
        )
        .unwrap();
        assert_eq!(blocked["ready"], false);
        assert_eq!(blocked["blockers"][0]["code"], "asset_column_unmapped");
        assert!(stored(&conn).is_empty());
    }
    let mut fixed = map;
    fixed["asset"] = json!("TokenSymbol");
    let state = chat_state(&path, "delimited", true);
    let partial = call(
        &conn,
        &state,
        "plan",
        json!({"wallet":"Source","column_map":fixed}),
    )
    .unwrap();
    assert_eq!(partial["unused_column_numbers"], json!([5]));
    fixed["note"] = json!("LocalNote");
    let request = json!({"wallet":"Source","column_map":fixed});
    let plan = call(&conn, &state, "plan", request.clone()).unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    assert!(plan.get("unused_column_numbers").is_none());
    call(&conn, &state, "apply", approved(request, &plan)).unwrap();
    let rows = stored(&conn);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].2, 12_000);
    assert_eq!(rows[1].2, 70_000_000);
}

#[test]
fn unit_checks_distinguish_asset_columns_from_other_uses_of_a_currency_code() {
    let map = json!({"date":"Date","amount":"Amount","type":"Type"});
    let mapping = ColumnMap::from_python(&args(map)).unwrap();
    for (column, value, blocked) in [
        ("Asset", "ETH", true),
        ("Units of transfer", "L-BTC", true),
        ("Note", "BTC", false),
        ("Fee Asset", "BTC", false),
        ("Description", "SATS", false),
    ] {
        let csv = format!("Date,Type,Amount,{column}\n2025-05-01,Deposit,1,{value}\n");
        let (_temp, path) = written("units.csv", csv.as_bytes());
        let result = shown(&analysis::analyze(&path, Some(&mapping), 0).unwrap());
        assert_eq!(
            result.get("asset_column_unmapped").is_some(),
            blocked,
            "{column} {result}"
        );
    }
}

#[test]
fn rejected_rows_identify_the_check_without_echoing_file_values() {
    let csv =
        "Date,Type,Received Amount,Received Asset,Sent Amount,Sent Asset,Fee Amount,Fee Asset\n\
        2025-02-01,Deposit,0.2,BTC,,,,\n\
        2025-02-30,Deposit,0.3,BTC,,,,\n\
        2025-02-04,canary-invalid_date,0.4,BTC,,,,\n\
        2025-02-05,Withdrawal,0.5,BTC,,,,\n\
        2025-02-06,Withdrawal,,,0.6,BTC,1,EUR\n\
        2025-02-07,Deposit,canary-amount,BTC,,,,\n";
    let (_temp, path) = written("issues.csv", csv.as_bytes());
    let data = shown(&analysis::analyze_table(&path, None, 0, &Table::default()).unwrap());
    assert_eq!(data["mapped"], 1, "{data}");
    assert_eq!(data["errors"], 5);
    assert_eq!(
        data["row_issues"],
        json!([
            {"row":3,"issue":"invalid_date"},
            {"row":4,"issue":"unknown_type"},
            {"row":5,"issue":"type_direction_mismatch"},
            {"row":6,"issue":"fee_currency_mismatch"},
            {"row":7,"issue":"invalid_amount"}
        ])
    );
}

#[test]
fn row_issues_use_sheet_coordinates_even_with_no_sample() {
    let csv = "Date,Type,Amount,Asset,Fee,Note\n2025-01-02,Deposit,0.01,BTC,0,a\n\n2025-01-15,Withdrawal,0.005,BTC,0.0001,b\n";
    let (_temp, path) = written("issues.csv", csv.as_bytes());
    let analysis = shown(&analysis::analyze_table(&path, None, 0, &Table::default()).unwrap());
    assert_eq!(analysis["preview"], json!([]));
    assert_eq!(
        analysis["row_issues"],
        json!([{"row":4,"issue":"outbound_fee_convention"}])
    );
    assert_eq!(analysis["issues_truncated"], false);
    assert_eq!(analysis["rows_needing_fee_answer"], 1);
    assert_eq!(analysis["rows_parsed_without_fee_question"], 1);
    let csv = format!(
        "Title\nDate,Type,Amount,Asset,Fee\n{}",
        "2025-01-15,Withdrawal,0.005,BTC,0.0001\n".repeat(26)
    );
    let (_temp, path) = written("titled.csv", csv.as_bytes());
    let table = Table::from_python(&args(json!({"columns_row":2}))).unwrap();
    let analysis = shown(&analysis::analyze_table(&path, None, 1, &table).unwrap());
    assert_eq!(analysis["row_issues"].as_array().unwrap().len(), 25);
    assert_eq!(analysis["row_issues"][24]["row"], 27);
    assert_eq!(analysis["issues_truncated"], true);
    assert_eq!(analysis["sends_with_fee"], 26);
    assert_eq!(analysis["rows_needing_fee_answer"], 26);
    assert_eq!(analysis["rows_parsed_without_fee_question"], 0);
}

/// Without a selection nothing changes: the importer's own analysis and
/// import read the file as before, and add no key.
#[test]
fn nothing_selected_reads_the_file_as_before() {
    let conn = fixture();
    let csv = "Date,Type,Amount,Note\n2025-01-02,Buy,0.01,a\n2025-01-15,Sell,0.005,b\n";
    let (_temp, path) = written("plain.csv", csv.as_bytes());
    let importer = analysis::analyze(&path, None, 5).unwrap();
    let chat = analysis::analyze_table(&path, None, 5, &Table::default()).unwrap();
    assert_eq!(importer, chat);
    let plan = call(
        &conn,
        &chat_state(&path, "delimited", true),
        "plan",
        json!({"wallet": "Source"}),
    )
    .unwrap();
    assert_eq!(plan["ready"], true, "{plan}");
    for added in ["table", "non_entry_rows"] {
        assert_eq!(plan.get(added), None, "{added}");
    }
    // The importer's own preview of a titled sheet keeps its fields: the
    // layout is the assistant's.
    let (_temp, path) = written("Buchhaltung.xlsx", &journal_workbook());
    let preview = shown(&ledger::preview(&path, None, 5).unwrap());
    for added in [
        "table",
        "tables_guess",
        "table_guess",
        "non_entry_rows_guess",
    ] {
        assert_eq!(preview.get(added), None, "{added}");
    }
    let importer = shown(&analysis::analyze(&path, None, 5).unwrap());
    assert_eq!(importer["next_step"]["action"], "supply_column_map");
    assert_eq!(importer.get("tables_guess"), None);
}

/// What a selection cannot name is refused before anything is read as money.
#[test]
fn a_selection_that_names_nothing_is_refused() {
    let (_temp, path) = written("Buchhaltung.xlsx", &journal_workbook());
    let preview =
        |value| ledger::preview_table(&path, None, 5, &Table::from_python(&args(value)).unwrap());
    for (selection, message) in [
        (json!({"sheet": 4}), "No such sheet in this workbook"),
        (
            json!({"sheet": "Journal"}),
            "No such sheet in this workbook",
        ),
        (
            json!({"sheet": 2, "columns_row": 40}),
            "columns_row 40 is an empty row",
        ),
    ] {
        let error = preview(selection.clone()).unwrap_err();
        assert_eq!(error.code, "validation", "{selection}");
        assert_eq!(error.message, message, "{selection}");
    }
    // A name is matched exactly, then without case, then as a number.
    for sheet in [json!("Buchungen"), json!(" buchungen "), json!("2")] {
        let preview = shown(&preview(json!({"sheet": sheet, "columns_row": 3})).unwrap());
        assert_eq!(preview["table"]["sheet"], 2, "{sheet}");
    }
    // `last_row` ends the table: the rows below it are not read.
    let preview = shown(&preview(json!({"sheet": 2, "columns_row": 3, "last_row": 5})).unwrap());
    assert_eq!(preview["rows_read"], 2);
    assert_eq!(preview["table"]["last_row"], 5);
    assert_eq!(preview.get("non_entry_rows_guess"), None);
}
