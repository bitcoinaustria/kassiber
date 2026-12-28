//! On-demand, offline inspection of one managed attachment. Never render HTML,
//! dereference a URL, open a provider, import rows or infer ownership.
use super::source_funds_statement::{eur, units};
use super::*;
use serde_json::{json, Value as J};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

pub const KIND: &str = "ui.source_funds.evidence.inspect";
const MAX: usize = 16 * 1024 * 1024;
fn invalid(message: &str) -> AppError {
    AppError::new("validation", message)
}
pub(super) fn kind(row: &Value) -> &'static str {
    match text(row, "original_filename")
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "eml" => "email",
        "pdf" => "pdf",
        "jpg" | "jpeg" | "png" => "image",
        "csv" | "tsv" => "table",
        "txt" => "text",
        _ => "file",
    }
}

// Fixed argv only. Pipe bytes rather than passing filenames or creating
// temporary files. Kill and reap on timeout, with bounded output.
fn run(
    tool: &str,
    args: &[&str],
    bytes: &[u8],
    limit: usize,
    deadline: Instant,
) -> Option<Vec<u8>> {
    if Instant::now() >= deadline {
        return None;
    }
    let program =
        kassiber_paths::document::search_dirs(&std::env::var_os("PATH").unwrap_or_default())
            .into_iter()
            .chain(kassiber_paths::tool_fallback_dirs())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)))
            .find(|p| {
                let Ok(meta) = p.metadata() else { return false };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if meta.permissions().mode() & 0o111 == 0 {
                        return false;
                    }
                }
                meta.is_file()
            })?;
    let mut child = kassiber_paths::document::reader(&program)
        .ok()?
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = input.write_all(bytes);
        });
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            output.take(limit as u64 + 1).read_to_end(&mut buf).ok()?;
            (buf.len() <= limit).then_some(buf)
        });
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        reader.join().ok()?
                    } else {
                        None
                    }
                }
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    })
}
fn image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[255, 216, 255])
}
fn ocr(bytes: &[u8], deadline: Instant) -> Option<String> {
    // Tesseract also accepts a text list of paths. Never forward text.
    if !image(bytes) {
        return None;
    }
    String::from_utf8(run(
        "tesseract",
        &["stdin", "stdout"],
        bytes,
        128 * 1024,
        deadline,
    )?)
    .ok()
}
fn document(bytes: &[u8], deadline: Instant) -> Option<String> {
    if !bytes.starts_with(b"%PDF-") {
        return ocr(bytes, deadline);
    }
    let info = run("pdfinfo", &["-"], bytes, 128 * 1024, deadline)?;
    inspected_pages(&info, |page| {
        let text = run(
            "pdftotext",
            &["-f", page, "-l", page, "-", "-"],
            bytes,
            128 * 1024,
            deadline,
        )
        .and_then(|b| String::from_utf8(b).ok());
        text.filter(|s| !s.trim().is_empty()).or_else(|| {
            run(
                "pdftoppm",
                &[
                    "-png",
                    "-singlefile",
                    "-scale-to",
                    "2000",
                    "-f",
                    page,
                    "-l",
                    page,
                    "-",
                ],
                bytes,
                MAX,
                deadline,
            )
            .and_then(|b| ocr(&b, deadline))
        })
    })
}

fn inspected_pages(info: &[u8], mut read: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let info = String::from_utf8_lossy(info);
    let mut counts = info.lines().filter_map(|line| line.strip_prefix("Pages:"));
    let count = counts.next()?.trim().parse::<usize>().ok()?;
    if count == 0 || counts.next().is_some() {
        return None;
    }
    let mut out = String::new();
    for page in ["1", "2", "3"].into_iter().take(count) {
        let text = read(page).filter(|s| !s.trim().is_empty())?;
        out.push_str(&text);
        out.push('\n');
    }
    Some(out)
}

fn extract(bytes: &[u8], kind: &str) -> Result<(String, J)> {
    extract_until(bytes, kind, Instant::now() + Duration::from_secs(15))
}

fn extract_until(bytes: &[u8], kind: &str, deadline: Instant) -> Result<(String, J)> {
    let mut local = json!({});
    let content = match kind {
        "email" => {
            let mail = mail_parser::MessageParser::default()
                .parse(bytes)
                .ok_or_else(|| invalid("Cannot read this email. Enter the details manually"))?;
            let date = mail
                .date()
                .filter(|v| v.is_valid())
                .map(|d| d.to_rfc3339())
                .unwrap_or_default();
            let sender = mail
                .from()
                .and_then(|v| v.first())
                .and_then(|a| a.address())
                .unwrap_or("");
            local = json!({"sender":sender.chars().take(200).collect::<String>(),"date":date,"parts":mail.attachments().len()});
            let mut out = format!(
                "{} {} {} {} ",
                sender,
                date.get(..10).unwrap_or(""),
                mail.subject().unwrap_or(""),
                mail.body_text(0).unwrap_or_default()
            );
            for part in mail.attachments().take(3) {
                if part.decoded_len() > MAX {
                    continue;
                }
                let data = part.decoded();
                if !image(&data) && !data.starts_with(b"%PDF-") {
                    continue;
                }
                if let Some(text) = document(&data, deadline).filter(|t| !t.trim().is_empty()) {
                    out.push_str(&text);
                    out.push('\n');
                } else {
                    return Err(invalid("Could not inspect an email attachment. Check the original documents manually before selecting a purchase"));
                }
            }
            Some(out)
        }
        "text" | "table" => std::str::from_utf8(bytes).ok().map(str::to_owned),
        "pdf" => Some(document(bytes, deadline).ok_or_else(|| invalid("Could not read all inspected PDF pages. Check the original manually before selecting a purchase"))?),
        "image" => document(bytes, deadline),
        _ => None,
    };
    let content = content.ok_or_else(|| {
        invalid("No readable text. Check local Poppler and Tesseract or enter details manually")
    })?;
    if content.chars().nth(256 * 1024).is_some() {
        return Err(invalid("Too much text to compare safely. Check the original manually before selecting a purchase"));
    }
    Ok((content, local))
}

#[derive(Default)]
struct Candidates {
    amounts: BTreeSet<i64>,
    btc: BTreeSet<i64>,
    dates: BTreeSet<String>,
    ambiguous_currency: bool,
}
// A single separator is decimal. Only discard grouping separators if
// both are present and the thousands groups are unambiguous.
fn numeric(raw: &str, scale: usize) -> Option<i64> {
    if raw.contains(',') && raw.contains('.') {
        let (whole, frac) = raw.rsplit_once([',', '.'])?;
        let grouping = if whole.contains(',') { ',' } else { '.' };
        if raw.as_bytes().get(whole.len()) == Some(&(grouping as u8)) {
            return None;
        }
        let mut groups = whole.split(grouping);
        if !(1..=3).contains(&groups.next()?.len()) || !groups.all(|g| g.len() == 3) {
            return None;
        }
        return units(&format!("{}.{frac}", whole.replace(grouping, "")), scale);
    }
    units(&raw.replace(',', "."), scale)
}
// A TSV currency cell can label the amount immediately before or after it.
// Only pair complete alternating runs. An unmatched label (EUR, 42, BTC)
// or amount (42, EUR, 43) makes the run ambiguous.
fn tsv_amounts(row: &str, out: &mut Candidates) {
    let cells: Vec<_> = row
        .split('\t')
        .map(|s| s.trim().trim_matches('"'))
        .collect();
    let currency = |s: &str| s.eq_ignore_ascii_case("EUR") || s.eq_ignore_ascii_case("BTC");
    let amount = |s: &str| s.len() <= 30 && (numeric(s, 11).is_some() || numeric(s, 2).is_some());
    for run in cells.chunk_by(|a, b| currency(a) && amount(b) || amount(a) && currency(b)) {
        let (pairs, remainder) = run.as_chunks::<2>();
        if !remainder.is_empty() {
            // A skipped currency run can conceal a conflicting amount even
            // when the rest of the receipt matches just one purchase.
            out.ambiguous_currency |= run.iter().any(|cell| currency(cell));
            continue;
        }
        for pair in pairs {
            let (unit, raw) = if currency(pair[0]) {
                (pair[0], pair[1])
            } else {
                (pair[1], pair[0])
            };
            let (values, scale) = if unit.eq_ignore_ascii_case("EUR") {
                (&mut out.amounts, 2)
            } else {
                (&mut out.btc, 11)
            };
            if let Some(n) = numeric(raw, scale) {
                values.insert(n);
            } else {
                out.ambiguous_currency = true;
            }
        }
    }
}

fn candidates(body: &str) -> Candidates {
    let mut out = Candidates::default();
    let normalized = body.replace('€', " EUR ");
    for row in normalized
        .split(['\n', '\r', ';'])
        .filter(|r| r.contains('\t'))
    {
        tsv_amounts(row, &mut out);
    }
    for field in normalized.split(['\n', '\r', '\t', ';']) {
        let tokens = field
            .split(|c: char| c.is_whitespace() || ";:()[]".contains(c))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        for (i, t) in tokens.iter().enumerate() {
            let t = t.trim_matches(['"', '\'', ',']);
            if t.len() > 30 || !t.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let mut date = t.to_string();
            let parts = t.split('.').collect::<Vec<_>>();
            if let [d, m, y] = parts.as_slice() {
                date = format!("{y}-{m}-{d}");
            }
            if date.len() == 10
                && kassiber_pytext::iso_datetime(&date).is_some_and(|v| v.date() == date)
            {
                out.dates.insert(date);
                continue;
            }
            let currency = |s: &str| {
                [
                    i.checked_sub(1).and_then(|n| tokens.get(n)),
                    tokens.get(i + 1),
                ]
                .into_iter()
                .flatten()
                .any(|v| v.eq_ignore_ascii_case(s))
            };
            if currency("EUR") && !currency("BTC") {
                if let Some(n) = numeric(t, 2) {
                    out.amounts.insert(n);
                }
            } else if currency("BTC") && !currency("EUR") {
                if let Some(n) = numeric(t, 11) {
                    out.btc.insert(n);
                }
            }
        }
    }
    out
}
fn signal(
    reasons: &mut Vec<&str>,
    conflicts: &mut Vec<&str>,
    key: &'static str,
    found: bool,
    unique: bool,
) {
    if found {
        reasons.push(key)
    } else if unique {
        conflicts.push(key)
    }
}
pub fn inspect(conn: &Connection, root: &Path, args: &Value, cli: bool) -> Result<Value> {
    let empty = dict::<&str>([]);
    let (_, profile) = kassiber_setup::references::scope(conn, if cli { args } else { &empty })?;
    let profile_id = text(&profile, "id");
    let id = text(args, "attachment_id");
    let review = source_funds_review::review_context(
        conn,
        &profile,
        &text(args, "target_transaction"),
        &dict([("evidence_grades", Value::Bool(true))]),
    )?;
    let row = artifact_csv::list(value(&review, "evidence"))
        .iter()
        .find(|r| text(r, "id") == id && source_funds_statement::file(r))
        .ok_or_else(|| invalid("Choose a managed file attached to this case"))?;
    let bytes =
        if let Some(bytes) = kassiber_transactions::attachments::sealed(conn, &profile_id, &id)? {
            bytes
        } else {
            let path = rows(
                conn,
                "SELECT stored_relpath FROM attachments WHERE profile_id=? AND id=?",
                [&profile_id, &id],
            )?
            .first()
            .and_then(|r| source_funds_bundle::stored(root, &text(r, "stored_relpath")))
            .filter(|p| p.is_file())
            .ok_or_else(|| invalid("Managed evidence is unavailable"))?;
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| f.take(MAX as u64 + 1).read_to_end(&mut bytes))
                .map_err(|_| invalid("Could not read managed evidence"))?;
            bytes
        };
    if bytes.len() > MAX {
        return Err(invalid("Local inspection is limited to 16 MiB per file"));
    }
    if format!("{:x}", Sha256::digest(&bytes)) != text(row, "sha256") {
        return Err(invalid("Managed evidence hash mismatch"));
    }
    let (body, mut local) = extract(&bytes, kind(row))?;
    let c = candidates(&body);
    local["eur"] = json!(c
        .amounts
        .iter()
        .take(12)
        .map(|v| eur(*v))
        .collect::<Vec<_>>());
    local["btc_msat"] = json!(c
        .btc
        .iter()
        .take(12)
        .map(i64::to_string)
        .collect::<Vec<_>>());
    local["dates"] = json!(c.dates.iter().take(12).collect::<Vec<_>>());
    let lower = body.to_ascii_lowercase();
    let mut matches = vec![];
    let nodes = artifact_csv::list(value(value(value(&review, "report"), "graph"), "nodes"));
    let multiple_values =
        c.ambiguous_currency || c.amounts.len() > 1 || c.btc.len() > 1 || c.dates.len() > 1;
    let mut suggestions = BTreeSet::new();
    for node in nodes.iter().take(200) {
        let mut reasons = vec![];
        let mut conflicts = vec![];
        let tx = text(node, "transaction_id");
        let purchase = text(node, "source_type") == "fiat_purchase";
        if !purchase && text(node, "node_type") != "transaction" {
            continue;
        }
        let date = text(
            node,
            if purchase {
                "acquired_at"
            } else {
                "occurred_at"
            },
        );
        if let Some(d) = date.get(..10) {
            signal(
                &mut reasons,
                &mut conflicts,
                "date",
                c.dates.contains(d),
                c.dates.len() == 1,
            );
        }
        if text(node, "asset") == "BTC" {
            signal(
                &mut reasons,
                &mut conflicts,
                "btc",
                c.btc.contains(&int(node, "amount_msat")),
                c.btc.len() == 1,
            );
        }
        if purchase && text(node, "fiat_currency") == "EUR" {
            let source = artifact_csv::list(value(value(&review, "requirements"), "purchases"))
                .iter()
                .find(|r| value(r, "source_id") == value(node, "source_id"));
            if let Some(n) = source.and_then(|r| units(&text(r, "eur"), 2)) {
                signal(
                    &mut reasons,
                    &mut conflicts,
                    "eur",
                    c.amounts.contains(&n),
                    c.amounts.len() == 1,
                );
            }
        }
        if !purchase {
            if text(row, "transaction_id") == tx {
                reasons.push("attached")
            }
            if let Some(r) = source_funds_report::transaction(conn, &profile_id, &tx)? {
                for (field, key) in [("wallet_kind", "provider"), ("external_id", "reference")] {
                    let needle = text(&r, field).to_ascii_lowercase();
                    if needle.len() >= 5 && lower.contains(&needle) {
                        reasons.push(key)
                    }
                }
            }
        }
        if purchase
            && !multiple_values
            && nodes.len() <= 200
            && conflicts.is_empty()
            && reasons.contains(&"date")
            && (reasons.contains(&"btc") || reasons.contains(&"eur"))
        {
            suggestions.insert(text(node, "source_id"));
        }
        if !reasons.is_empty() || purchase && !conflicts.is_empty() {
            matches.push(json!({"subject":if purchase{text(node,"source_id")}else{tx},"reasons":reasons,"conflicts":conflicts}));
        }
    }
    let suggested_purchase = if suggestions.len() == 1 {
        suggestions.pop_first()
    } else {
        None
    };
    kassiber_custody::codec::from_json(&json!({
        "attachment_id":id, "kind":kind(row), "matches":matches,
        "suggested_purchase":suggested_purchase, "local_candidates":local,
        "requires_confirmation":true, "multiple_values":multiple_values
    }))
    .map_err(|_| invalid("Unable to project evidence"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    #[ignore = "requires host document sandbox, Poppler and Tesseract with English data"]
    fn isolated_pdf_evidence_uses_stdin_for_text_and_ocr() {
        let pdf = include_bytes!("../../kassiber/tests/data/statement-10-pages.pdf");
        let deadline = Instant::now() + std::time::Duration::from_secs(15);
        let text = run(
            "pdftotext",
            &["-f", "1", "-l", "1", "-", "-"],
            pdf,
            128 * 1024,
            deadline,
        )
        .unwrap();
        assert!(!text.is_empty());
        let page = run(
            "pdftoppm",
            &["-png", "-singlefile", "-scale-to", "1200", "-"],
            pdf,
            MAX,
            deadline,
        )
        .unwrap();
        assert!(ocr(&page, deadline).is_some());
        // The statement fixture has no readable text on its opening pages.
        assert!(extract(pdf, "pdf").is_err());
        let render = |template| {
            kassiber_pdf::engine::render(kassiber_pdf::engine::Document {
                template,
                data: Value::Null,
                files: Vec::new(),
                created: kassiber_pdf::engine::Stamp::parse("2026-01-02T03:04:05Z").unwrap(),
            })
            .unwrap()
            .bytes
        };
        let readable = render("450 EUR #pagebreak() 600 EUR");
        let body = extract(&readable, "pdf").unwrap().0;
        assert!(body.contains("450") && body.contains("600"));
        let partial = render("450 EUR #pagebreak() #box(width: 1cm, height: 1cm)");
        assert!(extract(&partial, "pdf").is_err());
    }

    #[test]
    fn partial_pdf_text_cannot_supply_a_purchase_match() {
        let first = |page: &str| (page == "1").then(|| "2025-01-01 450.00 EUR".to_owned());
        assert!(inspected_pages(b"Pages: 1", first).is_some());
        assert!(inspected_pages(b"Pages: 2", first).is_none());
        assert!(inspected_pages(b"Pages: 2", |p| first(p).or_else(|| Some(" ".into()))).is_none());
        assert!(inspected_pages(b"Pages: 1\nPages: 2", first).is_none());
        assert!(inspected_pages(b"Pages: 10", |p| Some(p.into())).is_some_and(|s| s == "1\n2\n3\n"));
        assert!(extract(&vec![b'a'; 256 * 1024 + 1], "text").is_err());
    }

    #[test]
    fn receipt_fields_do_not_borrow_adjacent_currency_labels() {
        for body in [
            "2025-01-01\n450.00 EUR\n0.10000000 BTC",
            "2025-01-01\n450.00\tEUR\n0.10000000\tBTC",
            "2025-01-01\t450.00\tEUR\t0.10000000\tBTC",
            "2025-01-01\tEUR\t450.00\tBTC\t0.10000000",
        ] {
            let c = candidates(body);
            assert!(!c.ambiguous_currency, "{body}");
            assert_eq!(c.amounts, BTreeSet::from([45000]), "{body}");
            assert_eq!(c.btc, BTreeSet::from([10_000_000_000]), "{body}");
        }
        let c = candidates("450.00\tEUR\n455.00\tEUR");
        assert_eq!(c.amounts, BTreeSet::from([45000, 45500]));
        assert!(candidates("455.00\tEUR\t460.00").ambiguous_currency);
        assert!(candidates("BTC\t0.015\tEUR").ambiguous_currency);
        assert!(candidates("1.234\tEUR").ambiguous_currency);
        assert!(!candidates("2025-01-01\tReceipt\t450.00\tEUR").ambiguous_currency);
        for body in [
            "450.00\nEUR",
            "450.00\t\tEUR",
            "EUR\t42\tBTC",
            "42\tEUR\t43",
        ] {
            let c = candidates(body);
            assert!(c.amounts.is_empty() && c.btc.is_empty(), "{body}");
        }
    }

    #[test]
    fn mail_parts_are_decoded_offline_without_promoting_ambiguous_values() {
        let raw=b"From: ab@example.invalid\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=example\r\n\r\n--example\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: base64\r\n\r\nMS4wMDAsMDAgRVVS\r\n--example\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=untrusted\r\n\r\nnot an image\r\n--example--\r\n";
        let unreadable = std::str::from_utf8(raw)
            .unwrap()
            .replace("not an image", "%PDF-invalid");
        assert!(extract_until(unreadable.as_bytes(), "email", Instant::now()).is_err());
        let (body, meta) = extract(raw, "email").unwrap();
        assert_eq!(meta["parts"], 1);
        assert_eq!(candidates(&body).amounts, BTreeSet::from([100000]));
        for ambiguous in [
            "-10 EUR",
            "100.000 EUR",
            "1.00.00 EUR",
            "1.2,00 EUR",
            "id123 EUR",
            "1.000000000001 BTC",
            "EUR 42 BTC",
        ] {
            let c = candidates(ambiguous);
            assert!(c.amounts.is_empty() && c.btc.is_empty(), "{ambiguous}");
        }
        assert_eq!(
            candidates("1,000.00 EUR for 0.00000000001 BTC").btc,
            BTreeSet::from([1])
        );
        assert_eq!(candidates("1,000.00 EUR").amounts, BTreeSet::from([100000]));
    }
}
