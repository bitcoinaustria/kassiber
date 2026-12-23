//! A deterministic PDF for the KLEDGER1 journal. The Rust verifier renders
//! it again and compares every byte. Never execute or parse received PDF code.
use crate::{export::ExportCheck, ledger, pdf, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Write;

const HEADER: &[u8] = b"%PDF-1.7\n%KassiberLedger1\n1 0 obj\n<< /Type /EmbeddedFile /Length ";
const BEGIN: &[u8] = b" >>\nstream\n";
const INVALID: &str = "invalid calculation PDF";

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn is_ledger_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(HEADER)
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn verify_ledger_pdf(bytes: &[u8]) -> Result<String> {
    let rest = bytes.strip_prefix(HEADER).ok_or(INVALID)?;
    let n = rest
        .iter()
        .take(8)
        .position(|b| *b == b' ')
        .ok_or(INVALID)?;
    let len = std::str::from_utf8(&rest[..n])
        .map_err(|_| INVALID)?
        .parse::<usize>()
        .map_err(|_| INVALID)?;
    if len > ledger::MAX_BYTES {
        return Err(INVALID);
    }
    let packed = rest[n..]
        .strip_prefix(BEGIN)
        .and_then(|b| b.get(..len))
        .ok_or(INVALID)?;
    let verified = ledger::verify_ledger(packed)?;
    if render(packed, &verified)? != bytes {
        return Err(INVALID);
    }
    Ok(verified)
}

pub fn create(packed: &[u8]) -> Result<Vec<u8>> {
    render(packed, &ledger::verify_ledger(packed)?)
}

// Exact decimal notation, with no floating point conversion.
fn number(value: &Value) -> Result<String> {
    let text = value.as_str().ok_or(INVALID)?;
    let (mantissa, exp) = text.split_once('E').unwrap_or((text, "0"));
    let e = exp.parse::<i32>().map_err(|_| INVALID)?;
    let digits = mantissa.trim_start_matches('-');
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID);
    }
    if !(-24..=24).contains(&e) || digits.len() > 24 {
        return Ok(text.to_owned());
    }
    let mut result = String::from(if mantissa.starts_with('-') { "-" } else { "" });
    let point = digits.len() as i32 + e;
    if point <= 0 {
        result.push_str("0.");
        result.push_str(&"0".repeat((-point) as usize));
        result.push_str(digits);
    } else if e < 0 {
        let (whole, part) = digits.split_at(point as usize);
        result.push_str(whole);
        result.push('.');
        result.push_str(part);
    } else {
        result.push_str(digits);
        result.push_str(&"0".repeat(e as usize));
    }
    Ok(if result.len() > 24 {
        text.to_owned()
    } else {
        result
    })
}

struct Page(Vec<u8>);
impl Page {
    fn new() -> Self {
        Self(b"0.96 0.60 0.17 rg 44 788 26 5 re f\n".to_vec())
    }
    fn text(&mut self, x: u32, y: u32, font: u8, size: u32, text: &str) -> Result<()> {
        // Only printable ASCII, no PDF string delimiters or escapes. Refuse
        // unsupported or overlong values rather than truncating an amount.
        if !text
            .bytes()
            .all(|b| (32..=126).contains(&b) && !b"()\\".contains(&b))
            || text.len() as u32 * size * 6 > (553 - x) * 10
        {
            return Err("unsupported calculation PDF text");
        }
        writeln!(
            self.0,
            "0.1 0.11 0.13 rg BT /F{font} {size} Tf {x} {y} Td ({text}) Tj ET"
        )
        .unwrap();
        Ok(())
    }
    fn rule(&mut self, y: u32) {
        writeln!(self.0, "0.85 g 44 {y} 507 1 re f").unwrap();
    }
}

fn label<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or(INVALID)
}

fn pages(data: &Value) -> Result<Vec<Page>> {
    let report = &data["report"];
    let rows = report["summary"].as_array().ok_or(INVALID)?;
    let mut pages = vec![];
    for (index, chunk) in rows.chunks(6).enumerate() {
        let mut p = Page::new();
        p.text(82, 786, 2, 11, "Kassiber")?;
        p.text(44, 735, 2, 26, "Calculation summary")?;
        p.text(
            44,
            707,
            1,
            11,
            &format!(
                "Policy {}    /    Method {}    /    Pool {}",
                label(&report["policy"], "kind")?,
                label(report, "method")?,
                label(report, "pool_scope")?
            ),
        )?;
        p.text(
            44,
            687,
            1,
            10,
            "Amounts use the input ledger's units. Currency and source records are unverified.",
        )?;
        for (i, r) in chunk.iter().enumerate() {
            let y = 664 - i as u32 * 96;
            p.rule(y);
            p.text(
                44,
                y - 22,
                2,
                12,
                &format!(
                    "{}   /   {}   /   {}   /   {}",
                    r["year"],
                    label(r, "asset")?,
                    label(r, "transaction_type")?,
                    if r["long_term"] == true {
                        "Long term"
                    } else {
                        "Short term"
                    }
                ),
            )?;
            for (j, (title, key)) in [
                ("Quantity", "quantity"),
                ("Proceeds", "proceeds"),
                ("Cost basis", "cost_basis"),
                ("Gain or loss", "gain_loss"),
            ]
            .iter()
            .enumerate()
            {
                let x = 44 + (j % 2) as u32 * 258;
                let top = y - 43 - (j / 2) as u32 * 18;
                p.text(x, top, 1, 10, title)?;
                let amount = number(&r[key])?;
                if amount.len() > 30 {
                    return Err("amount too wide for PDF");
                }
                p.text(x + 76, top, 3, 9, &amount)?;
            }
            if !r["expenses"].is_null() {
                p.text(
                    44,
                    y - 80,
                    3,
                    9,
                    &format!("Expenses deducted   {}", number(&r["expenses"])?),
                )?;
            }
        }
        p.rule(74);
        p.text(
            44,
            50,
            1,
            10,
            &format!(
                "Check this PDF at kassiber.app/verify      /      Page {} of {}",
                index + 1,
                rows.len().div_ceil(6) + 1
            ),
        )?;
        pages.push(p);
    }
    let mut p = Page::new();
    p.text(82, 786, 2, 11, "Kassiber")?;
    p.text(44, 735, 2, 26, "Verify this calculation")?;
    p.text(
        44,
        696,
        1,
        12,
        "Open kassiber.app/verify or scan the code, then choose this PDF.",
    )?;
    p.text(
        44,
        674,
        1,
        12,
        "Your device checks the proof and reconstructs every page locally.",
    )?;
    p.text(236, 372, 2, 11, "kassiber.app/verify")?;
    p.rule(334);
    let release = &data["release"];
    if release.is_null() {
        p.text(
            44,
            301,
            2,
            13,
            "Development program   /   No signed release",
        )?;
    } else {
        p.text(
            44,
            301,
            2,
            13,
            &format!(
                "Signed program   /   Kassiber {}",
                label(release, "version")?
            ),
        )?;
        p.text(
            44,
            279,
            3,
            10,
            &format!("Commit   {}", label(release, "commit")?),
        )?;
        p.text(
            44,
            260,
            3,
            10,
            &format!("Key      {}", label(release, "key")?),
        )?;
    }
    p.text(
        44,
        237,
        3,
        10,
        &format!("Image    {}", label(data, "image")?),
    )?;
    p.text(
        44,
        218,
        3,
        10,
        &format!(
            "Engine   {}    /    KLEDGER1    /    RISC Zero",
            label(report, "engine")?
        ),
    )?;
    p.rule(184);
    p.text(44, 150, 2, 13, "What the proof covers")?;
    p.text(
        44,
        126,
        1,
        11,
        "The program calculated the displayed summary from private ledger inputs.",
    )?;
    p.text(
        44,
        106,
        1,
        11,
        "It cannot confirm the sender or the accuracy and completeness of inputs.",
    )?;
    p.text(
        44,
        86,
        1,
        11,
        "Verify the file before relying on any printed claim or release details.",
    )?;
    pages.push(p);
    Ok(pages)
}

fn render(packed: &[u8], verified: &str) -> Result<Vec<u8>> {
    let data: Value = serde_json::from_str(verified).map_err(|_| INVALID)?;
    let pages = pages(&data)?;
    let mut out = HEADER.to_vec();
    let mut offsets = vec![HEADER.len() - b"1 0 obj\n<< /Type /EmbeddedFile /Length ".len()];
    write!(out, "{}", packed.len()).unwrap();
    out.extend(BEGIN);
    out.extend(packed);
    out.extend(b"\nendstream\nendobj\n");
    let mut obj = |out: &mut Vec<u8>| {
        offsets.push(out.len());
        writeln!(out, "{} 0 obj", offsets.len()).unwrap();
    };
    obj(&mut out);
    out.extend(b"<< /Type /Catalog /Pages 3 0 R /Names << /EmbeddedFiles << /Names [(Calculation.kproof) << /Type /Filespec /F (Calculation.kproof) /EF << /F 1 0 R >> >>] >> >> >>\nendobj\n");
    obj(&mut out);
    write!(out, "<< /Type /Pages /Count {} /Kids [", pages.len()).unwrap();
    for i in 0..pages.len() {
        write!(out, "{} 0 R ", 7 + i * 2).unwrap()
    }
    out.extend(b"] >>\nendobj\n");
    for font in ["Helvetica", "Helvetica-Bold", "Courier"] {
        obj(&mut out);
        writeln!(
            out,
            "<< /Type /Font /Subtype /Type1 /BaseFont /{font} >>\nendobj"
        )
        .unwrap();
    }
    let mut slot = 0;
    for (i, p) in pages.iter().enumerate() {
        let last = i + 1 == pages.len();
        obj(&mut out);
        writeln!(out,"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R /F2 5 0 R /F3 6 0 R >> >> /Contents {} 0 R >>\nendobj",8+2*i).unwrap();
        obj(&mut out);
        writeln!(
            out,
            "<< /Length {} >>\nstream",
            p.0.len() + if last { pdf::SLOT } else { 0 }
        )
        .unwrap();
        out.extend(&p.0);
        if last {
            slot = out.len();
            out.resize(slot + pdf::SLOT, b' ')
        }
        out.extend(b"\nendstream\nendobj\n");
    }
    let start = out.len();
    let size = offsets.len() + 1;
    writeln!(out, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(out, "{offset:010} 00000 n ").unwrap()
    }
    write!(
        out,
        "trailer\n<< /Size {size} /Root 2 0 R >>\nstartxref\n{start}\n%%EOF"
    )
    .unwrap();
    let nonce = Sha256::digest(packed);
    pdf::fill_slot(
        &mut out,
        slot,
        ExportCheck::create(false, &nonce[..16], "|ledger-proof||")?,
    )?;
    Ok(out)
}

#[cfg(test)]
pub(super) fn check_test_release(bundle: &[u8], verified: &str, fingerprint: &str) {
    let bytes = render(bundle, verified).unwrap();
    let visible = String::from_utf8_lossy(&bytes[HEADER.len() + BEGIN.len() + bundle.len()..]);
    assert!(visible.contains("(Signed program   /   Kassiber 2.4.0-alpha.7) Tj"));
    assert!(visible.contains(&format!("(Commit   {}) Tj", "a".repeat(40))));
    assert!(visible.contains(&format!("(Key      {fingerprint}) Tj")));
    let code = pdf::embedded_code(&bytes).unwrap();
    pdf::compare_pdf(&code, &bytes).unwrap();
    // The test signature must never turn into a production result.
    assert!(verify_ledger_pdf(&bytes).is_err());
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &[u8] = include_bytes!("../testdata/ledger.kproof");

    #[test]
    fn replays_a_real_receipt_and_binds_displayed_figures() {
        let pdf = create(SAMPLE).unwrap();
        let data = verify_ledger_pdf(&pdf).unwrap();
        let info: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(
            info["report"]["summary"][0]["gain_loss"],
            "12345678900000E-12"
        );
        assert!(info["release"].is_null());
        let code = pdf::embedded_code(&pdf).unwrap();
        pdf::compare_pdf(&code, &pdf).unwrap();
        let mut edited = pdf.clone();
        let pos = edited
            .windows(8)
            .position(|part| part == b"12.34567")
            .unwrap();
        edited[pos] = b'9';
        // Even a freshly replaced ordinary QR can never grant calculation status.
        let slot = edited
            .windows(14)
            .rposition(|part| part == b"%KassiberPDF1 ")
            .unwrap();
        pdf::fill_slot(
            &mut edited,
            slot,
            ExportCheck::create(false, &[3; 16], "|ledger-proof||").unwrap(),
        )
        .unwrap();
        pdf::compare_pdf(&pdf::embedded_code(&edited).unwrap(), &edited).unwrap();
        assert!(verify_ledger_pdf(&edited).is_err());
        let mut appended = pdf;
        appended.extend(b"\n% second revision");
        assert!(verify_ledger_pdf(&appended).is_err());
    }

    #[test]
    fn rejects_modified_image_journal_seal_and_truncation() {
        let amount = SAMPLE
            .windows(11)
            .position(|v| v == b"12345678900")
            .unwrap();
        for pos in [0, 8, 12, 44, 48, amount, SAMPLE.len() / 2] {
            let mut corrupted = SAMPLE.to_vec();
            corrupted[pos] ^= 1;
            assert!(
                ledger::verify_ledger(&corrupted).is_err(),
                "accepted change at {pos}"
            );
        }
        for n in [0, 8, 12, 43, 44, 48, 52, 54, 500, SAMPLE.len() - 1] {
            assert!(ledger::verify_ledger(&SAMPLE[..n]).is_err());
        }
        assert!(ledger::verify_ledger(&[SAMPLE, b"x"].concat()).is_err());
        assert!(ledger::verify_ledger(&vec![0; ledger::MAX_BYTES + 1]).is_err());
    }
}
