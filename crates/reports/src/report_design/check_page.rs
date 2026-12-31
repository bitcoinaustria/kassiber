//! The preview uses decorative artwork. Only the final export issues a code
//! after Typst has laid out the complete document, including page numbers.
use super::*;
use kassiber_verify::pdf::{fill_proof_slot, fill_slot, SLOT, VECTOR_SLOT};
use std::io::Write;

/// The document kind of Austria's tax form.
const FORM: &str = "austrian_e1kv";

pub(super) fn check_document(
    doc: &Document,
    preview: bool,
) -> Result<kassiber_pdf::engine::Document<'static>> {
    let mut input = print_document(doc)?;
    let fields = [
        "intro", "how", "open", "choose", "privacy", "limits", "version",
    ];
    let mut copy = obj(fields.map(|name| (name, s(doc.lang.t(&format!("check.{name}"))))));
    if preview {
        replace(&mut copy, "preview", s(doc.lang.t("check.preview")));
        replace(&mut copy, "intro", s(doc.lang.t("check.on_export")));
        input.files.push((
            "preview.png".into(),
            include_bytes!("../../../../docs/assets/kassiber-proof-preview.png").to_vec(),
        ));
    }
    replace(&mut input.data, "check", copy);
    Ok(input)
}

pub(super) fn preview_document(doc: &Document) -> Result<kassiber_pdf::engine::Document<'static>> {
    if build_version().is_none() {
        return print_document(doc);
    }
    check_document(doc, true)
}

pub(crate) fn export_pdf(doc: &Document, args: &Value) -> Result<(Vec<u8>, usize)> {
    if !truthy(value(args, "_comparison_page")) || build_version().is_none() {
        return pdf(doc);
    }
    let input = final_document(doc, args)?;
    let replay = if truthy(value(args, "_proof")) && doc.kind != "source_funds" {
        super::replay::encode(&input.data).map_err(|e| AppError::new("proof_failed", e))?
    } else {
        Vec::new()
    };
    render_export(doc, input, &replay, truthy(value(args, "_proof")))
}

pub(super) fn final_document(
    doc: &Document,
    args: &Value,
) -> Result<kassiber_pdf::engine::Document<'static>> {
    let mut input = check_document(doc, false)?;
    if truthy(value(args, "_proof")) {
        let mut copy = value(&input.data, "check").clone();
        let funds = doc.kind == "source_funds";
        let facts = get(args, "_proof_facts");
        let gaps = facts.is_some_and(|facts| {
            ["stated", "open"]
                .iter()
                .any(|gap| truthy(value(facts, gap)))
        });
        let claim = if gaps { "proof.gaps" } else { "proof.claim" };
        let history = facts.and_then(|facts| get(facts, "wallet_evidence"));
        let stated = facts.is_some_and(|facts| truthy(value(facts, "stated")));
        let before = facts.and_then(|facts| get(facts, "before"));
        let before = before.filter(|day| truthy(day)).map(py_str);
        let why = match (funds, stated) {
            (false, _) if doc.kind == FORM => "proof.form.why",
            (false, _) => "proof.report.why",
            (true, _) if history.is_some() => "proof.history.intro",
            (true, false) if before.is_some() => "proof.funds.own",
            (true, false) => "proof.funds.why",
            // The blockchain does not show that these lead to the deposit.
            (true, true) => "proof.funds.partly",
        };
        for (name, key) in [
            ("claim", claim),
            ("why", why),
            ("challenge", "proof.challenge"),
            ("verify", "proof.verify"),
        ] {
            let day = before.as_deref().map(|day| doc.lang.date(day));
            let text = doc.lang.t(key).replace("{date}", &day.unwrap_or_default());
            replace(&mut copy, name, s(text));
        }
        // A payment's own label may name a wallet. The page leaves it out.
        let below = if funds { "" } else { &doc.period };
        replace(&mut copy, "below", s(below));
        replace(&mut copy, "proof", Value::Bool(true));
        replace(&mut copy, "vector", Value::Bool(true));
        let deposit = facts.and_then(|facts| get(facts, "deposit"));
        if let (Some(facts), Some(flags)) = (facts, history) {
            let outpoint = format!(
                "{}:{}",
                text(facts, "deposit"),
                py_str(value(facts, "vout"))
            );
            replace(&mut copy, "deposit", s(outpoint));
            replace(&mut copy, "txid", s(doc.lang.t("proof.history.outpoint")));
            if text(facts, "network") != "mainnet" {
                replace(&mut copy, "claim", s(doc.lang.t("proof.history.test")));
            }
            replace(&mut copy, "history", wallet_history(doc, facts, flags)?);
        } else if let Some(deposit) = deposit {
            replace(&mut copy, "deposit", deposit.clone());
            replace(&mut copy, "txid", s(doc.lang.t("proof.funds.txid")));
        }
        let facts = facts.map(|facts| path(doc, facts)).or_else(|| totals(doc));
        replace(
            &mut copy,
            "facts",
            facts.unwrap_or_else(|| Value::List(vec![])),
        );
        replace(&mut input.data, "check", copy);
    }
    Ok(input)
}

/// State each kind of evidence that actually occurs. The page never receives
/// the individual key requests or wallet labels.
fn wallet_history(doc: &Document, facts: &Value, flags: &Value) -> Result<Value> {
    use kassiber_verify::proof::{EvidenceLevel, HistoryFact, WalletEvidence};
    let invalid = || AppError::new("proof_failed", "Inconsistent wallet history");
    let evidence: WalletEvidence =
        serde_json::from_value(kassiber_custody::codec::to_json(flags)).map_err(|_| invalid())?;
    let day = get(facts, "signed_on").filter(|day| truthy(day));
    let count = |key| {
        py_str(value(facts, key))
            .parse::<u64>()
            .map_err(|_| invalid())
    };
    let (stated, open) = (count("stated")?, count("open")?);
    if !evidence.consistent(day.is_some(), stated != 0 || open != 0)
        || truthy(value(facts, "before"))
    {
        return Err(invalid());
    }
    let date = day.map(|d| doc.lang.date(&py_str(d))).unwrap_or_default();
    let mut rows = Vec::new();
    for row in evidence.assessment(stated, open) {
        let title = match row.level {
            EvidenceLevel::Verified => "proof.history.verified",
            EvidenceLevel::Corroborated => "proof.history.corroborated",
            EvidenceLevel::Declared => "proof.history.declared",
            EvidenceLevel::Unknown => "proof.history.unknown",
        };
        let mut lines = Vec::new();
        for fact in row.facts {
            let key = match fact {
                HistoryFact::TransactionsAndDeposit => "proof.history.transactions",
                HistoryFact::EndpointSignatures => "proof.history.ends",
                HistoryFact::WalletSignatures => "proof.history.signed",
                HistoryFact::PartialMultisig => "proof.history.partial",
                HistoryFact::UnsignedMatch => "proof.history.derived",
                HistoryFact::SourceExplanation => "proof.history.source",
                HistoryFact::StatedLinks => "proof.history.stated",
                HistoryFact::UnmatchedOutput => "proof.history.unmatched",
                HistoryFact::UntracedInputs => "proof.history.open",
                HistoryFact::SigningTime => "proof.history.date",
                HistoryFact::IdentityAndContinuity => "proof.history.limits",
            };
            lines.push(doc.lang.t(key).replace("{date}", &date));
        }
        let space = if doc.country == "jp" { "" } else { " " };
        rows.push(obj([
            ("label", s(doc.lang.t(title))),
            ("text", s(lines.join(space))),
        ]));
    }
    Ok(Value::List(rows))
}

/// The figures of a source-of-funds proof.
fn path(doc: &Document, facts: &Value) -> Value {
    let number = |key| py_str(value(facts, key)).parse::<u64>().unwrap_or(0);
    let sats = number("sats");
    let btc = format!("{}.{:08}", sats / 100_000_000, sats % 100_000_000);
    let btc = btc.trim_end_matches('0').trim_end_matches('.');
    let places = btc.split_once('.').map_or(0, |(_, places)| places.len());
    let btc = btc.parse().unwrap_or_else(|_| Decimal::zero());
    let fact =
        |label: &str, shown: String| obj([("label", s(doc.lang.t(label))), ("value", s(shown))]);
    let mut out = vec![fact(
        "proof.funds.deposit",
        format!("{} BTC", doc.lang.number(&btc, places as _)),
    )];
    let day = |key| get(facts, key).filter(|day| truthy(day)).map(py_str);
    let held = day("before").zip(day("signed_on"));
    if let Some((before, on)) = &held {
        out.push(fact("proof.funds.held", doc.lang.date(before)));
        out.push(fact("proof.funds.signed", doc.lang.date(on)));
    }
    out.push(fact(
        "proof.funds.transactions",
        number("transactions").to_string(),
    ));
    let since = kassiber_rates::time::epoch(number("since") as i64);
    if let (None, Some(year)) = (held, since.as_deref().and_then(|time| time.get(..4))) {
        // The oldest coin. With a day for all of them this would only confuse.
        let label = if get(facts, "wallet_evidence").is_some() {
            "proof.history.oldest"
        } else {
            "proof.funds.since"
        };
        out.push(fact(label, year.to_owned()));
    }
    // Many beginnings, and what the blockchain does not show.
    for (count, least, label) in [
        ("origins", 2, "proof.funds.origins"),
        ("stated", 1, "proof.funds.stated"),
        ("open", 1, "proof.funds.open"),
    ] {
        if number(count) >= least {
            out.push(fact(label, number(count).to_string()));
        }
    }
    Value::List(out)
}

/// The figures a report proof covers, as the report itself prints them: three
/// totals, or every field of a tax form under its code.
fn totals(doc: &Document) -> Option<Value> {
    let printed = print_document(doc).ok()?;
    let summary = list(&printed.data, "sections")
        .iter()
        .find(|section| text(section, "id") == "summary")?
        .clone();
    let form = doc.kind == FORM;
    let items = list(list(&summary, "blocks").first()?, "items");
    let figures = items
        .get(if form { 0..items.len() } else { 3..6 })?
        .to_vec();
    Some(Value::List(
        figures
            .iter()
            .map(|item| {
                let mut label = text(item, "label");
                if form {
                    label += &format!(" ({})", text(item, "detail"));
                }
                obj([("label", s(label)), ("value", s(text(item, "value")))])
            })
            .collect(),
    ))
}

fn render_export(
    doc: &Document,
    input: kassiber_pdf::engine::Document<'static>,
    replay: &[u8],
    proof: bool,
) -> Result<(Vec<u8>, usize)> {
    let mut rendered = kassiber_pdf::engine::render(input)
        .map_err(|e| AppError::new("internal_error", format!("PDF rendering failed: {e}")))?;
    let labels = crate::verify_qr::page_labels(doc);
    let error = |e: &str| AppError::new("internal_error", format!("PDF comparison failed: {e}"));
    let check = crate::check_image::issuer(false, &labels).map_err(error)?;
    let size = if proof { VECTOR_SLOT } else { SLOT };
    let at = reserve(&mut rendered.bytes, replay, size)
        .ok_or_else(|| error("unexpected renderer format"))?;
    if proof {
        fill_proof_slot(&mut rendered.bytes, at, check)
    } else {
        fill_slot(&mut rendered.bytes, at, check, false)
    }
    .map_err(error)?;
    Ok((rendered.bytes, rendered.pages.len()))
}

// Only for the in-process Typst renderer's classic xref output. Append a PDF
// incremental update, preserving existing objects, tags, links and trailer.
// Refuse format drift before publication. No received PDF enters this code.
pub(super) fn reserve(pdf: &mut Vec<u8>, replay: &[u8], slot: usize) -> Option<usize> {
    let line = |b: &u8| b == &b'\n';
    let mut end = pdf.rsplit(line);
    if end.next()? != b"%%EOF" {
        return None;
    }
    let prev: usize = std::str::from_utf8(end.next()?).ok()?.parse().ok()?;
    if end.next()? != b"startxref" {
        return None;
    }
    let trailer = std::str::from_utf8(end.next()?)
        .ok()?
        .strip_prefix("<</Size ")?;
    let (size, trailer) = trailer.split_once('/')?;
    let size: usize = size.parse().ok()?;
    let mut xref = pdf.get(prev..)?.split(line);
    if xref.next()? != b"xref" || xref.next()? != format!("0 {size}").as_bytes() {
        return None;
    }
    let mut lines = pdf[..prev].rsplit(line);
    let page = std::str::from_utf8(lines.find(|s| s.starts_with(b"<</Type/Page/"))?).ok()?;
    let id: usize = std::str::from_utf8(lines.next()?)
        .ok()?
        .strip_suffix(" 0 obj")?
        .parse()
        .ok()?;
    let offset: usize = std::str::from_utf8(xref.nth(id)?.get(..10)?)
        .ok()?
        .parse()
        .ok()?;
    if id >= size
        || !pdf
            .get(offset..)?
            .starts_with(format!("{id} 0 obj\n{page}\nendobj").as_bytes())
        || !page.contains("/MediaBox[0 0 595.2756 841.8898]")
    {
        return None;
    }
    let (head, rest) = page.split_once("/Contents ")?;
    let (content, tail) = rest.split_once(" 0 R")?;
    let content: usize = content.parse().ok()?;
    let update = format!("\n{id} 0 obj\n{head}/Contents[{content} 0 R {size} 0 R]{tail}\nendobj\n");
    let trailer = format!("<</Size {}/Prev {prev}/{trailer}", size + 1);
    pdf.extend(replay);
    let page_offset = pdf.len() + 1;
    pdf.extend(update.as_bytes());
    let stream_offset = pdf.len();
    write!(pdf, "{size} 0 obj\n<</Length {slot}>>\nstream\n").ok()?;
    let at = pdf.len();
    pdf.resize(at + slot, b' ');
    pdf.extend(b"\nendstream\nendobj\n");
    let current = pdf.len();
    write!(pdf, "xref\n{id} 1\n{page_offset:010} 00000 n\r\n{size} 1\n{stream_offset:010} 00000 n\r\ntrailer\n{trailer}\nstartxref\n{current}\n%%EOF").ok()?;
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_verify::pdf::{compare_pdf, embedded_code, pdf_labels};

    #[test]
    fn preview_shows_the_localized_page_but_only_a_saved_report_gets_a_code() {
        for country in ["at", "de", "ch", "es", "jp", "gb"] {
            let mut doc = Document {
                kind: "summary",
                title: "Test".into(),
                kicker: String::new(),
                book: "Private".into(),
                period: "2025".into(),
                period_start: String::new(),
                period_end: String::new(),
                generated_at: "2026-03-05T00:00:00Z".into(),
                input_version: None,
                fiat: "EUR".into(),
                country: country.to_owned(),
                lang: Lang::for_country(country),
                watermark: None,
                privacy_mode: false,
                sections: Vec::new(),
            };
            doc.apply_draft(&[]);
            let plain = pdf(&doc).unwrap();
            let disabled = export_pdf(&doc, &dict::<&str>([])).unwrap();
            assert!(plain == disabled);
            assert!(embedded_code(&plain.0).is_err());
            let (mut bytes, count) =
                export_pdf(&doc, &dict([("_comparison_page", Value::Bool(true))])).unwrap();
            assert_eq!(count, plain.1 + 1);
            let pdf = String::from_utf8_lossy(&bytes);
            assert!(pdf.contains("/URI(https://kassiber.app/verify/)"));
            assert!(pdf.contains("/URI(https://github.com/bitcoinaustria/kassiber)"));
            for hidden in [false, true] {
                doc.privacy_mode = hidden;
                let args = dict([
                    ("_proof", Value::Bool(true)),
                    ("_comparison_page", Value::Bool(true)),
                ]);
                let input = final_document(&doc, &args).unwrap();
                assert_eq!(text(value(&input.data, "check"), "below"), "2025");
                let rendered = kassiber_pdf::engine::render(input).unwrap();
                assert!(rendered.off_page.is_empty());
                assert_eq!(rendered.pages.len(), count);
                let (proof_page, _) = export_pdf(&doc, &args).unwrap();
                let proof_code = embedded_code(&proof_page).unwrap();
                assert!(proof_code.starts_with("KPDF2."));
                compare_pdf(&proof_code, &proof_page).unwrap();
            }
            doc.privacy_mode = false;
            let preview = preview_document(&doc).unwrap();
            assert_eq!(
                text(value(&preview.data, "check"), "preview"),
                doc.lang.t("check.preview")
            );
            let (pages, sheets) = kassiber_pdf::engine::preview(preview, count).unwrap();
            assert_eq!(pages, count);
            assert_eq!(sheets[0].0, count);
            assert!(sheets[0].1.contains("data:image/png"));
            assert!(!sheets[0].1.contains("KPDF1."));
            assert!(!sheets[0].1.contains("KPDF2."));
            let code = embedded_code(&bytes).unwrap();
            assert!(pdf_labels(&code)
                .unwrap()
                .starts_with(&format!("{country}|summary-report-draft|")));
            compare_pdf(&code, &bytes).unwrap();
            bytes[40] ^= 1;
            assert!(compare_pdf(&code, &bytes).is_err());
            doc.kind = "source_funds";
            assert!(crate::verify_qr::page_labels(&doc).starts_with("|source-of-funds-draft|"));
        }
    }

    #[test]
    fn a_path_with_gaps_says_so_in_its_title_and_its_sentence() {
        let model = r#"{"profile":{"tax_country":"at","fiat_currency":"EUR","label":"Test","gains_algorithm":"fifo","tax_long_term_days":365},
            "generated_at":"2026-01-02T03:04:05Z","workspace":"Example"}"#;
        let mut doc = full(&kassiber_pytext::loads(model).unwrap());
        doc.kind = "source_funds";
        let page = |stated: i64, open: i64, origins: i64| {
            let count = |n: i64| Value::Int(n.into());
            let facts = dict([
                ("sats", count(1_000_000_000)),
                ("transactions", count(6)),
                ("since", count(1_231_731_025)),
                ("origins", count(origins)),
                ("stated", count(stated)),
                ("open", count(open)),
            ]);
            let args = dict([("_proof", Value::Bool(true)), ("_proof_facts", facts)]);
            let check = value(&final_document(&doc, &args).unwrap().data, "check").clone();
            let labels = list(&check, "facts").iter().map(|f| text(f, "label"));
            let why = text(&check, "why");
            (text(&check, "claim"), labels.collect::<Vec<_>>(), why)
        };
        let t = |key: &str| doc.lang.t(key).to_owned();
        // A day for every coin takes the place of the oldest one's year.
        let facts = dict([
            ("sats", Value::Int(1.into())),
            ("since", Value::Int(1_231_731_025.into())),
            ("before", s("2021-03-01")),
            ("signed_on", s("2026-12-25")),
        ]);
        let shown = path(&doc, &facts);
        let Value::List(shown) = &shown else {
            unreachable!()
        };
        let shown: Vec<_> = shown
            .iter()
            .map(|fact| (text(fact, "label"), text(fact, "value")))
            .collect();
        assert_eq!(
            shown[1..3],
            [
                ("Alle Startausgänge vor dem".into(), "01.03.2021".into()),
                ("Datum in der Nachricht".into(), "25.12.2026".into())
            ]
        );
        let (claim, labels, why) = page(0, 0, 1);
        assert_eq!((claim, labels.len()), (t("proof.claim"), 3));
        assert_eq!(why, t("proof.funds.why"));
        for (stated, open, label, sentence) in [
            (1, 0, "proof.funds.stated", "proof.funds.partly"),
            (0, 1, "proof.funds.open", "proof.funds.why"),
        ] {
            let (claim, labels, why) = page(stated, open, 2);
            assert_eq!(why, t(sentence));
            assert_eq!(claim, t("proof.gaps"));
            assert_eq!(labels[3..], [t("proof.funds.origins"), t(label)]);
        }
    }

    /// Exercise both the strongest endpoints claim and a longer mixed case.
    /// The QR slot is fixed, even when translated evidence wraps.
    #[test]
    fn wallet_history_fits_the_proof_page_and_preserves_every_limit() {
        let model = r#"{"report":{"target":{"asset":"BTC","amount":0.012},
            "report_options":{"omit_sections":["identifying_details"]},
            "report_context":{"tax_country":"at","fiat_currency":"EUR"}},
            "generated_at":"2026-01-02T03:04:05Z","workspace":"Example"}"#;
        let mut doc = source_funds(&kassiber_pytext::loads(model).unwrap());
        assert!(doc.privacy_mode);
        let txid = "f1".repeat(32);
        for country in ["at", "de", "ch", "es", "jp", "gb"] {
            doc.lang = Lang::for_country(country);
            doc.country = country.to_owned();
            let count = pdf(&doc).unwrap().1 + 1;
            for (name, gaps, signed) in [
                ("mixed", true, true),
                ("ends", false, true),
                ("match", false, false),
            ] {
                let flags = dict([
                    ("signed", Value::Bool(signed)),
                    ("derived_only", Value::Bool(true)),
                    ("partial_multisig", Value::Bool(signed)),
                    ("unmatched", Value::Bool(gaps)),
                    ("endpoints_signed", Value::Bool(signed && !gaps)),
                ]);
                let facts = dict([
                    ("wallet_evidence", flags),
                    ("network", s(if gaps { "signet" } else { "mainnet" })),
                    ("deposit", s(&txid)),
                    ("vout", Value::Int(1234.into())),
                    ("sats", Value::Int(1_234_567_890_123_456u64.into())),
                    ("transactions", Value::Int(64.into())),
                    ("since", Value::Int(1_231_731_025.into())),
                    ("origins", Value::Int(12.into())),
                    ("stated", Value::Int((if gaps { 5 } else { 0 }).into())),
                    ("open", Value::Int((if gaps { 23 } else { 0 }).into())),
                    (
                        "signed_on",
                        if signed { s("2026-12-29") } else { Value::Null },
                    ),
                ]);
                let args = dict([
                    ("_proof", Value::Bool(true)),
                    ("_comparison_page", Value::Bool(true)),
                    ("_proof_facts", facts),
                ]);
                let input = final_document(&doc, &args).unwrap();
                let check = value(&input.data, "check");
                assert_eq!(text(check, "deposit"), format!("{txid}:1234"));
                assert_eq!(
                    text(check, "claim") == doc.lang.t("proof.history.test"),
                    gaps
                );
                let rows = list(check, "history");
                assert_eq!(rows.len(), 4);
                for (row, key) in
                    rows.iter()
                        .zip(["verified", "corroborated", "declared", "unknown"])
                {
                    assert_eq!(
                        text(row, "label"),
                        doc.lang.t(&format!("proof.history.{key}"))
                    );
                }
                let lines: Vec<_> = rows.iter().map(|row| text(row, "text")).collect();
                for (key, expected) in [
                    ("proof.history.ends", signed && !gaps),
                    ("proof.history.signed", signed && gaps),
                    ("proof.history.partial", signed),
                    ("proof.history.unmatched", gaps),
                    ("proof.history.derived", true),
                    ("proof.history.source", true),
                    ("proof.history.stated", gaps),
                    ("proof.history.open", gaps),
                ] {
                    assert_eq!(
                        lines.iter().any(|line| line.contains(doc.lang.t(key))),
                        expected,
                        "{country} {name} {key}"
                    );
                }
                assert_eq!(lines.iter().any(|line| line.contains("2026")), signed);
                assert!(lines[3].contains(doc.lang.t("proof.history.limits")));
                let rendered = kassiber_pdf::engine::render(input).unwrap();
                assert!(
                    rendered.off_page.is_empty(),
                    "{country} {name} {:?}",
                    rendered.off_page
                );
                assert_eq!(rendered.pages.len(), count);
                if let Some(folder) = std::env::var_os("KASSIBER_PROOF_SAMPLE") {
                    let (pdf, _) = export_pdf(&doc, &args).unwrap();
                    let code = embedded_code(&pdf).unwrap();
                    compare_pdf(&code, &pdf).unwrap();
                    let path =
                        std::path::Path::new(&folder).join(format!("history-{country}-{name}.pdf"));
                    std::fs::write(path, pdf).unwrap();
                }
            }
        }
    }

    /// `KASSIBER_PROOF_SAMPLE=folder` writes one proof page to look at.
    #[test]
    fn a_full_report_prints_its_three_figures_on_the_proof_page() {
        let model = r#"{"profile":{"tax_country":"at","fiat_currency":"EUR","label":"Test","gains_algorithm":"fifo","tax_long_term_days":365},
            "generated_at":"2026-01-02T03:04:05Z","workspace":"Example",
            "rollups":{"realized":{"proceeds":26725.34,"cost_basis":18846.66,"gain_loss":7878.68}}}"#;
        let mut doc = full(&kassiber_pytext::loads(model).unwrap());
        doc.privacy_mode = true;
        let args = dict([
            ("_proof", Value::Bool(true)),
            ("_comparison_page", Value::Bool(true)),
        ]);
        let input = final_document(&doc, &args).unwrap();
        let facts = list(value(&input.data, "check"), "facts");
        let shown: Vec<_> = facts.iter().map(|fact| text(fact, "value")).collect();
        assert_eq!(shown, ["26.725,34", "18.846,66", "7.878,68"]);
        let (pdf, _) = export_pdf(&doc, &args).unwrap();
        if let Some(folder) = std::env::var_os("KASSIBER_PROOF_SAMPLE") {
            std::fs::write(std::path::Path::new(&folder).join("proof.pdf"), pdf).unwrap();
        }
    }
}
