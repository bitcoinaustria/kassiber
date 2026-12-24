//! The preview uses decorative artwork. Only the final export issues a code
//! after Typst has laid out the complete document, including page numbers.
use super::*;
use kassiber_verify::pdf::{fill_slot, SLOT};
use std::io::Write;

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
    #[cfg(feature = "ledger-proof")]
    let replay = if truthy(value(args, "_proof_replay"))
        && !doc.privacy_mode
        && doc.kind != "source_funds"
    {
        super::replay::encode(&input.data).map_err(|e| AppError::new("proof_failed", e))?
    } else {
        Vec::new()
    };
    #[cfg(not(feature = "ledger-proof"))]
    let replay = Vec::new();
    render_export(doc, input, &replay)
}

fn final_document(doc: &Document, args: &Value) -> Result<kassiber_pdf::engine::Document<'static>> {
    let mut input = check_document(doc, false)?;
    if truthy(value(args, "_proof_replay")) {
        let mut copy = value(&input.data, "check").clone();
        let (intro, how) = if truthy(value(args, "_proof_totals")) {
            ("check.totals", "check.totals_how")
        } else {
            ("check.file", "check.file_how")
        };
        replace(&mut copy, "intro", s(doc.lang.t(intro)));
        replace(&mut copy, "how", s(doc.lang.t(how)));
        replace(&mut input.data, "check", copy);
    }
    Ok(input)
}

fn render_export(
    doc: &Document,
    input: kassiber_pdf::engine::Document<'static>,
    replay: &[u8],
) -> Result<(Vec<u8>, usize)> {
    let mut rendered = kassiber_pdf::engine::render(input)
        .map_err(|e| AppError::new("internal_error", format!("PDF rendering failed: {e}")))?;
    let labels = crate::verify_qr::page_labels(doc);
    let error = |e: &str| AppError::new("internal_error", format!("PDF comparison failed: {e}"));
    let check = crate::check_image::issuer(false, &labels).map_err(error)?;
    let at =
        reserve(&mut rendered.bytes, replay).ok_or_else(|| error("unexpected renderer format"))?;
    fill_slot(&mut rendered.bytes, at, check).map_err(error)?;
    Ok((rendered.bytes, rendered.pages.len()))
}

// Only for the in-process Typst renderer's classic xref output. Append a PDF
// incremental update, preserving existing objects, tags, links and trailer.
// Refuse format drift before publication. No received PDF enters this code.
pub(super) fn reserve(pdf: &mut Vec<u8>, replay: &[u8]) -> Option<usize> {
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
    write!(pdf, "{size} 0 obj\n<</Length {SLOT}>>\nstream\n").ok()?;
    let at = pdf.len();
    pdf.resize(at + SLOT, b' ');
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
            assert!(pdf.contains("/URI(https://kassiber.app/docs/verify)"));
            assert!(pdf.contains("/URI(https://github.com/bitcoinaustria/kassiber)"));
            for (totals, key) in [(false, "check.file"), (true, "check.totals")] {
                let args = dict([
                    ("_proof_replay", Value::Bool(true)),
                    ("_proof_totals", Value::Bool(totals)),
                ]);
                let input = final_document(&doc, &args).unwrap();
                assert_eq!(text(value(&input.data, "check"), "intro"), doc.lang.t(key));
                let rendered = kassiber_pdf::engine::render(input).unwrap();
                assert!(rendered.off_page.is_empty());
                assert_eq!(rendered.pages.len(), count);
            }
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
}
