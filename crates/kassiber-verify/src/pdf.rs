//! An embedded comparison, independent of PDF parsers. Only the issuer needs
//! to know how to add a content stream. The verifier never interprets a PDF.
//! Compare the whole file except a fixed-size slot, then check every byte of
//! that slot against the canonical QR encoding of the independently given code.
use crate::{
    export::{qr_modules, ExportCheck},
    payload, Result,
};
use std::fmt::Write;

pub const SLOT: usize = 4096;
pub const VECTOR_SLOT: usize = 32768;
const INVALID: &str = "invalid embedded PDF comparison";

#[derive(Clone, Copy)]
struct Format {
    prefix: &'static str,
    mark: &'static str,
    domain: &'static [u8],
    size: usize,
}
const BITMAP: Format = Format {
    prefix: "KPDF1.",
    mark: "%KassiberPDF1 ",
    domain: b"Kassiber/pdf-check/1\0",
    size: SLOT,
};
const VECTOR: Format = Format {
    prefix: "KPDF2.",
    mark: "%KassiberPDF2 ",
    domain: b"Kassiber/pdf-check/2\0",
    size: VECTOR_SLOT,
};

pub fn is_pdf_code(code: &str) -> bool {
    payload(code).is_ok_and(|s| s.starts_with(BITMAP.prefix) || s.starts_with(VECTOR.prefix))
}

fn parsed(code: &str) -> Result<ExportCheck> {
    let raw = payload(code)?;
    let encoded = raw
        .strip_prefix(BITMAP.prefix)
        .or_else(|| raw.strip_prefix(VECTOR.prefix))
        .ok_or(INVALID)?;
    let check = ExportCheck::parse(&format!("KFILE1.{encoded}"))?;
    if check.folder() {
        return Err(INVALID);
    }
    Ok(check)
}
pub fn pdf_labels(code: &str) -> Result<String> {
    Ok(parsed(code)?.labels())
}

fn position(bytes: &[u8]) -> Result<(usize, Format)> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(INVALID);
    }
    for format in [BITMAP, VECTOR] {
        let Some(end) = bytes.len().checked_sub(format.size) else {
            continue;
        };
        let start = end.saturating_sub(2048);
        if let Some(offset) = bytes[start..end + format.mark.len()]
            .windows(format.mark.len())
            .rposition(|s| s == format.mark.as_bytes())
        {
            return Ok((start + offset, format));
        }
    }
    Err(INVALID)
}

/// Size to reserve when reproducing a PDF after its proof has been removed.
pub fn slot_size(bytes: &[u8]) -> Result<usize> {
    Ok(position(bytes)?.1.size)
}

/// Extract only. A code found in the document is not an independent reference.
pub fn embedded_code(bytes: &[u8]) -> Result<String> {
    #[cfg(feature = "proof")]
    if crate::carried::is_export_pdf(bytes) {
        return embedded_code(&crate::carried::open_pdf(bytes)?.0);
    }
    let (at, format) = position(bytes)?;
    let line = bytes[at + format.mark.len()..at + format.size]
        .split(|b| *b == b'\n')
        .next()
        .ok_or(INVALID)?;
    let code = std::str::from_utf8(line).map_err(|_| INVALID)?;
    if !code.starts_with(format.prefix) {
        return Err(INVALID);
    }
    parsed(code)?;
    Ok(code.to_owned())
}

fn digest(mut check: ExportCheck, bytes: &[u8], at: usize, format: Format) -> Result<String> {
    let tail = bytes
        .get(at..)
        .and_then(|b| b.get(format.size..))
        .ok_or(INVALID)?;
    check.update(format.domain);
    check.update(&(at as u64).to_be_bytes());
    check.update(&bytes[..at]);
    check.update(tail);
    check.end_file("")?;
    Ok(check.finish()?.replacen("KFILE1.", format.prefix, 1))
}

// Fixed placements in points from the lower left of the portrait A4 page: the
// file check and the Kassiber Proof page. The exact QR encoder, padding and
// PDF syntax are part of KPDF1.
const PLACES: [&str; 2] = ["180 0 0 180 207.64 398", "180 0 0 180 207.64 333"];

fn stream(code: &str, place: &str) -> Result<Vec<u8>> {
    let modules = qr_modules(code)?;
    let width = modules.len().isqrt();
    let side = width + 8;
    let stride = side.div_ceil(8);
    let mut pixels = vec![255u8; stride * side];
    for (i, dark) in modules.iter().enumerate() {
        if *dark != 0 {
            let (x, y) = (4 + i % width, 4 + i / width);
            pixels[y * stride + x / 8] &= !(128 >> (x % 8));
        }
    }
    let mut body = format!("%KassiberPDF1 {code}\n/Artifact BMC\nq {place} cm\nBI /W {side} /H {side} /BPC 1 /CS /G /F /AHx ID\n");
    for byte in pixels {
        write!(body, "{byte:02X}").unwrap();
    }
    body.push_str(">\nEI\nQ\nEMC\n");
    if body.len() > SLOT {
        return Err(INVALID);
    }
    let mut out = body.into_bytes();
    out.resize(SLOT, b' ');
    Ok(out)
}

/// A single filled path prevents hairlines between neighbouring dark
/// modules. Draw in module coordinates, down from the top left of the
/// 180 pt square, with four white modules on each side.
fn vector_stream(code: &str) -> Result<Vec<u8>> {
    let modules = qr_modules(code)?;
    let width = modules.len().isqrt();
    let side = width + 8;
    let scale = 180_000_000 / side;
    let scale = format!("{}.{:06}", scale / 1_000_000, scale % 1_000_000);
    let mut body = format!("%KassiberPDF2 {code}\n/Artifact BMC\nq {scale} 0 0 -{scale} 207.64 513 cm\n1 g 0 0 {side} {side} re f\n0 g\n");
    for (y, row) in modules.chunks(width).enumerate() {
        let mut x = 4;
        for run in row.chunk_by(|a, b| a == b) {
            if run[0] != 0 {
                writeln!(body, "{x} {} {} 1 re", y + 4, run.len()).unwrap();
            }
            x += run.len();
        }
    }
    body.push_str("f\nQ\nEMC\n");
    if body.len() > VECTOR_SLOT {
        return Err(INVALID);
    }
    let mut out = body.into_bytes();
    out.resize(VECTOR_SLOT, b' ');
    Ok(out)
}

/// Fill a KPDF1 stream. Its bytes stay fixed for existing readers.
pub fn fill_slot(bytes: &mut [u8], at: usize, issuer: ExportCheck, proof: bool) -> Result<()> {
    if issuer.folder()
        || !bytes.starts_with(b"%PDF-")
        || bytes.len().saturating_sub(at) > SLOT + 2048
    {
        return Err(INVALID);
    }
    let code = digest(issuer, bytes, at, BITMAP)?;
    bytes[at..at + SLOT].copy_from_slice(&stream(&code, PLACES[usize::from(proof)])?);
    Ok(())
}

/// New proof pages reserve a KPDF2 vector stream.
pub fn fill_proof_slot(bytes: &mut [u8], at: usize, issuer: ExportCheck) -> Result<()> {
    if issuer.folder()
        || !bytes.starts_with(b"%PDF-")
        || bytes.len().saturating_sub(at) > VECTOR_SLOT + 2048
    {
        return Err(INVALID);
    }
    let code = digest(issuer, bytes, at, VECTOR)?;
    bytes[at..at + VECTOR_SLOT].copy_from_slice(&vector_stream(&code)?);
    Ok(())
}
pub fn compare_pdf(code: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(feature = "proof")]
    if crate::carried::is_export_pdf(bytes) {
        return compare_pdf(code, &crate::carried::open_pdf(bytes)?.0);
    }
    let (at, format) = position(bytes)?;
    if !payload(code)?.starts_with(format.prefix) {
        return Err(INVALID);
    }
    let canonical = digest(parsed(code)?, bytes, at, format)?;
    if format.size == VECTOR_SLOT {
        return (bytes[at..at + VECTOR_SLOT] == vector_stream(&canonical)?)
            .then_some(())
            .ok_or(INVALID);
    }
    for place in PLACES {
        if bytes[at..at + SLOT] == stream(&canonical, place)? {
            return Ok(());
        }
    }
    Err(INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vector_proof_binds_every_run_the_margin_and_padding() {
        let longest = format!("generic|{}|{}|abcdef0", "a".repeat(64), "1".repeat(48));
        for labels in ["|||", "gb|full-report|1.0|abcdef0", &longest] {
            let mut bytes = vec![b' '; VECTOR_SLOT + 80];
            bytes[..5].copy_from_slice(b"%PDF-");
            let issuer = ExportCheck::create(false, &[42; 16], labels).unwrap();
            fill_proof_slot(&mut bytes, 60, issuer).unwrap();
            let code = embedded_code(&bytes).unwrap();
            assert!(code.starts_with("KPDF2."));
            assert_eq!(pdf_labels(&code).unwrap(), labels);
            assert_eq!(slot_size(&bytes).unwrap(), VECTOR_SLOT);
            compare_pdf(&format!("{}{code}", crate::VERIFY_LINK), &bytes).unwrap();
            assert!(compare_pdf(&code.replace("KPDF2.", "KPDF1."), &bytes).is_err());
            let body = std::str::from_utf8(&bytes[60..60 + VECTOR_SLOT]).unwrap();
            assert!(!body.contains("BI /W"));
            let first = body.find("4 4 7 1 re\n").unwrap() + 60;
            for i in [8, 60, first, first + 4, VECTOR_SLOT, VECTOR_SLOT + 70] {
                bytes[i] ^= 1;
                assert!(compare_pdf(&code, &bytes).is_err());
                bytes[i] ^= 1;
            }
        }
    }

    #[test]
    fn binds_content_code_pixels_padding_offsets_and_trailer() {
        let mut bytes = vec![b' '; SLOT + 80];
        bytes[..5].copy_from_slice(b"%PDF-");
        let issuer =
            |nonce| ExportCheck::create(false, &[nonce; 16], "jp|full|1.2|0123456").unwrap();
        fill_slot(&mut bytes, 60, issuer(1), false).unwrap();
        let code = embedded_code(&bytes).unwrap();
        compare_pdf(&format!("{}{code}", crate::VERIFY_LINK), &bytes).unwrap();
        assert_eq!(pdf_labels(&code).unwrap(), "jp|full|1.2|0123456");
        for i in [8, 60, 90, 370, SLOT, SLOT + 70] {
            bytes[i] ^= 1;
            assert!(compare_pdf(&code, &bytes).is_err());
            bytes[i] ^= 1;
        }
        for n in [0, 5, 60, 61, 100, SLOT, SLOT + 59, SLOT + 60] {
            assert!(compare_pdf(&code, &bytes[..n]).is_err());
        }
        fill_slot(&mut bytes, 60, issuer(2), true).unwrap();
        assert!(compare_pdf(&code, &bytes).is_err());
        assert!(compare_pdf(&embedded_code(&bytes).unwrap(), &bytes).is_ok());
    }
}
