//! The check code beside an export, read back as the public verifier does.
use kassiber_envelope::{dict, get, s, truthy};
use kassiber_pyjson::Value;
use kassiber_reports::{report_design, verify_qr};
use kassiber_store::{rusqlite::Connection, Book};
use kassiber_verify::{decode_qr, export::ExportCheck};
use std::{fs, path::Path};

fn with_book(test: impl FnOnce(&Connection, &Path)) {
    let root = tempfile::tempdir().unwrap();
    let book = Book::create(&root.path().join("data"), None).unwrap();
    let conn = book.connection();
    conn.execute_batch(include_str!("data/book.sql")).unwrap();
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    test(conn, &out.canonicalize().unwrap());
}

fn attach(conn: &Connection, command: &str, args: &Value, mut result: Value) -> serde_json::Value {
    let before = result.clone();
    verify_qr::attach(conn, command, args, &mut result);
    let Value::Dict(fields) = &result else {
        panic!()
    };
    let rest = fields.iter().filter(|(k, _)| *k != "verify_qr".into());
    assert!(Value::Dict(rest.cloned().collect()) == before, "only adds");
    get(&result, "verify_qr").map_or(serde_json::Value::Null, kassiber_custody::codec::to_json)
}

fn scan(png: &Path) -> String {
    let decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(png).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Grayscale);
    decode_qr(info.width as usize, info.height as usize, &pixels).unwrap()
}

fn compare(code: &str, members: &[(&str, &[u8])]) -> Result<String, &'static str> {
    let mut check = ExportCheck::parse(code)?;
    for (name, bytes) in members {
        check.update(bytes);
        check.end_file(name)?;
    }
    check.finish()
}

fn file(path: &Path) -> Value {
    dict([("file", s(path.to_string_lossy().into_owned()))])
}
fn folder(path: &Path) -> Value {
    dict([("dir", s(path.to_string_lossy().into_owned()))])
}
fn none() -> Value {
    dict::<&str>([])
}

#[test]
fn every_country_and_format_gets_a_code_the_public_verifier_accepts() {
    with_book(|conn, out| {
        let version = kassiber_store::version::current();
        let commit = report_design::build_commit().unwrap_or("");
        let mut next = 0;
        for country in kassiber_tax_countries::codes() {
            conn.execute("UPDATE profiles SET tax_country=?", [country])
                .unwrap();
            // Each country takes the next two of the eight.
            let turn = next;
            next += 2;
            for (command, suffix, kind) in [
                ("reports.export-pdf", "pdf", "full-report"),
                ("reports.export-csv", "zip", "full-report"),
                ("ui.reports.export_xlsx", "xlsx", "full-report"),
                ("reports.export-summary-pdf", "pdf", "summary-report"),
                ("ui.reports.export_exit_tax_xlsx", "xlsx", "exit-tax"),
                ("ui.reports.export_wealth_csv", "zip", "wealth-statement"),
                ("reports.export-year-handoff", "xlsx", "year-handoff"),
                (
                    "ui.reports.export_capital_gains_csv",
                    "csv",
                    "capital-gains",
                ),
            ]
            .into_iter()
            .cycle()
            .skip(turn)
            .take(2)
            {
                let path = out.join(format!("Max Mustermann {country} {command}.{suffix}"));
                let bytes = [b"\0\xff Max Mustermann 12345 ", suffix.as_bytes()].concat();
                fs::write(&path, &bytes).unwrap();
                let code = attach(conn, command, &none(), file(&path));
                assert_eq!(code["status"], "created", "{code}");
                assert_eq!(code["country"], country);
                assert_eq!(code["report_type"], kind);
                assert!(code.get("warnings").is_none(), "{code}");
                let image = Path::new(code["file"].as_str().unwrap());
                assert_eq!(image.parent(), Some(out), "beside, never inside");
                let text = scan(image);
                // Mode, salt, public labels and a digest. Nothing else fits.
                let labels = format!("{country}|{kind}|{version}|{commit}");
                assert_eq!(ExportCheck::parse(&text).unwrap().labels(), labels);
                let payload = (17 + labels.len() + 32) * 4;
                assert_eq!(text.len(), "KFILE1.".len() + payload.div_ceil(3));
                assert_eq!(compare(&text, &[("", &bytes)]).unwrap(), text);
                let mut changed = bytes.clone();
                changed[3] ^= 1;
                assert!(compare(&text, &[("", &changed)]).is_err());
                assert_eq!(fs::read(&path).unwrap(), bytes, "the export is untouched");
            }
        }
    });
}

#[test]
fn neutral_exports_name_no_country_and_drafts_name_themselves() {
    with_book(|conn, out| {
        conn.execute("UPDATE profiles SET tax_country='at'", [])
            .unwrap();
        let path = out.join("x");
        fs::write(&path, b"x").unwrap();
        for (command, kind) in [
            ("transactions.export", "transactions"),
            ("ui.transactions.export_platform_csv", "transactions"),
            ("ui.source_funds.export_pdf", "source-of-funds"),
            (
                "reports.export-source-funds-bundle",
                "source-of-funds-bundle",
            ),
            (
                "reports.export-lightning-profitability-csv",
                "lightning-profitability",
            ),
            (
                "reports.export-commercial-subledger-csv",
                "commercial-subledger",
            ),
        ] {
            let code = attach(conn, command, &none(), file(&path));
            assert_eq!(
                (code["country"].as_str(), code["report_type"].as_str()),
                (Some(""), Some(kind))
            );
        }
        let with = |key: &str, item: Value| {
            let mut result = file(&path);
            kassiber_envelope::set(&mut result, key, item);
            result
        };
        let yes = || Value::Bool(true);
        let warning = Value::List(vec![s("Draft list: Reports require fresh journals.")]);
        for (command, args, result, kind) in [
            (
                "reports.export-austrian",
                dict([("draft", yes())]),
                file(&path),
                "e1kv-draft",
            ),
            (
                "reports.export-wealth-pdf",
                none(),
                with("is_draft", yes()),
                "wealth-statement-draft",
            ),
            (
                "reports.export-exit-tax-pdf",
                none(),
                with("missing_rates", yes()),
                "exit-tax-draft",
            ),
            (
                "transactions.export",
                none(),
                with("warnings", warning),
                "transactions-draft",
            ),
        ] {
            assert_eq!(attach(conn, command, &args, result)["report_type"], kind);
        }
        // An assistant sees the outcome without a path.
        let mut result = file(&path);
        verify_qr::attach(conn, "reports.export-pdf", &none(), &mut result);
        assert!(truthy(get(&result, "verify_qr").unwrap()));
    });
}

#[test]
fn folders_cover_every_exported_member_from_outside() {
    with_book(|conn, out| {
        // The Austrian CSV folder lists its files.
        let csv = out.join("csv");
        fs::create_dir(&csv).unwrap();
        for name in ["a.csv", "manifest.json"] {
            fs::write(csv.join(name), name).unwrap();
        }
        let listed = || {
            let mut result = folder(&csv);
            let files = ["a.csv", "manifest.json"].map(|n| file(&csv.join(n)));
            kassiber_envelope::set(&mut result, "files", Value::List(files.into()));
            result
        };
        let members: [(&str, &[u8]); 2] =
            [("a.csv", b"a.csv"), ("manifest.json", b"manifest.json")];
        let command = "reports.export-austrian-e1kv-csv";
        let code = attach(conn, command, &none(), listed());
        assert_eq!(code["covers"], "folder");
        let image = out.join("csv.verify-qr.png");
        assert_eq!(code["file"].as_str(), image.to_str());
        compare(&scan(&image), &members).unwrap();
        assert!(compare(&scan(&image), &members[..1]).is_err());
        assert_eq!(csv.read_dir().unwrap().count(), 2, "nothing written inside");

        // Writing again keeps the earlier code and says what it belongs to;
        // a foreign file is reported, and never read.
        fs::write(csv.join("private.txt"), b"unrelated").unwrap();
        let first = fs::read(&image).unwrap();
        let code = attach(conn, command, &none(), listed());
        assert_eq!(fs::read(&image).unwrap(), first);
        let second = out.join("csv.verify-qr-2.png");
        assert_eq!(code["file"].as_str(), second.to_str());
        assert_eq!(code["warnings"].as_array().unwrap().len(), 2, "{code}");
        compare(&scan(&second), &members).unwrap();

        // The audit package owns its folder: nested files all count.
        let audit = out.join("audit");
        fs::create_dir_all(audit.join("evidence")).unwrap();
        fs::write(audit.join("manifest.json"), b"{}").unwrap();
        fs::write(audit.join("evidence/Beleg ä.pdf"), b"%PDF").unwrap();
        let command = "ui.reports.export_audit_package";
        let code = attach(conn, command, &none(), folder(&audit));
        assert_eq!(code["report_type"], "audit-package");
        let text = scan(Path::new(code["file"].as_str().unwrap()));
        compare(
            &text,
            &[("evidence/Beleg ä.pdf", b"%PDF"), ("manifest.json", b"{}")],
        )
        .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&csv, audit.join("evidence/link")).unwrap();
            let code = attach(conn, command, &none(), folder(&audit));
            assert_eq!(code["status"], "failed");
            assert_eq!(code["reason"], "unsupported");
        }
    });
}

#[test]
fn a_code_that_cannot_be_made_is_reported_and_leaves_the_export() {
    with_book(|conn, out| {
        let command = "reports.export-pdf";
        let path = out.join("report.pdf");
        fs::write(&path, b"report").unwrap();
        let off = dict([(verify_qr::OPT_OUT, Value::Bool(true))]);
        let code = attach(conn, command, &off, file(&path));
        assert_eq!(
            (&code["status"], &code["reason"]),
            (&"skipped".into(), &"disabled".into())
        );
        for target in ["/dev/stdout", "/proc/self/fd/1"] {
            let code = attach(conn, command, &file(Path::new(target)), file(&path));
            assert_eq!(code["reason"], "non_regular_target");
        }
        let code = attach(conn, command, &none(), file(&out.join("gone.pdf")));
        assert_eq!(
            (&code["status"], &code["reason"]),
            (&"failed".into(), &"unreadable".into())
        );
        // A name with no room for the suffix.
        let long = out.join("r".repeat(250));
        fs::write(&long, b"report").unwrap();
        let code = attach(conn, command, &none(), file(&long));
        assert_eq!(
            (&code["status"], &code["reason"]),
            (&"failed".into(), &"not_saved".into())
        );
        assert!(!code.to_string().contains("rrrr"), "no path in the message");
        assert_eq!(fs::read(&long).unwrap(), b"report");
        // Reads and terminal answers have nothing to cover.
        for command in [
            "reports.summary",
            "ui.reports.wealth_preview",
            "reports.cross-check",
        ] {
            assert!(attach(conn, command, &file(&path), file(&path)).is_null());
        }
        assert_eq!(out.read_dir().unwrap().count(), 2, "no code, no leftovers");
    });
}
