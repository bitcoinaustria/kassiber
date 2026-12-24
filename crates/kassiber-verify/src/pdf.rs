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
const MARK: &[u8] = b"%KassiberPDF1 ";
const DOMAIN: &[u8] = b"Kassiber/pdf-check/1\0";
const INVALID: &str = "invalid embedded PDF comparison";

fn parsed(code: &str) -> Result<ExportCheck> {
    let encoded = payload(code)?.strip_prefix("KPDF1.").ok_or(INVALID)?;
    let check = ExportCheck::parse(&format!("KFILE1.{encoded}"))?;
    if check.folder() {
        return Err(INVALID);
    }
    Ok(check)
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn pdf_labels(code: &str) -> Result<String> {
    Ok(parsed(code)?.labels())
}

fn position(bytes: &[u8]) -> Result<usize> {
    let start = bytes.len().saturating_sub(SLOT + 2048);
    let at = bytes[start..]
        .windows(MARK.len())
        .rposition(|s| s == MARK)
        .ok_or(INVALID)?
        + start;
    if !bytes.starts_with(b"%PDF-") || bytes.len() - at < SLOT {
        return Err(INVALID);
    }
    Ok(at)
}

/// Extract only. A code found in the document is not an independent reference.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn embedded_code(bytes: &[u8]) -> Result<String> {
    #[cfg(feature = "proof")]
    if crate::carried::is_export_pdf(bytes) {
        return embedded_code(&crate::carried::open_pdf(bytes)?.0);
    }
    let at = position(bytes)?;
    let line = bytes[at + MARK.len()..at + SLOT]
        .split(|b| *b == b'\n')
        .next()
        .ok_or(INVALID)?;
    let code = std::str::from_utf8(line).map_err(|_| INVALID)?;
    parsed(code)?;
    Ok(code.to_owned())
}

fn digest(mut check: ExportCheck, bytes: &[u8], at: usize) -> Result<String> {
    let tail = bytes.get(at..).and_then(|b| b.get(SLOT..)).ok_or(INVALID)?;
    check.update(DOMAIN);
    check.update(&(at as u64).to_be_bytes());
    check.update(&bytes[..at]);
    check.update(tail);
    check.end_file("")?;
    Ok(check.finish()?.replacen("KFILE1.", "KPDF1.", 1))
}

// Fixed placements in points from the lower left of the portrait A4 page: the
// file check and the Kassiber Proof page. The exact QR encoder, padding and
// PDF syntax are part of KPDF1.
const PLACES: [&str; 2] = ["180 0 0 180 207.64 398", "120 0 0 120 43.6 62"];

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

/// Fill a reserved stream in the final PDF. Use a fresh single-file issuer.
pub fn fill_slot(bytes: &mut [u8], at: usize, issuer: ExportCheck, proof: bool) -> Result<()> {
    if issuer.folder()
        || !bytes.starts_with(b"%PDF-")
        || bytes.len().saturating_sub(at) > SLOT + 2048
    {
        return Err(INVALID);
    }
    let code = digest(issuer, bytes, at)?;
    bytes[at..at + SLOT].copy_from_slice(&stream(&code, PLACES[usize::from(proof)])?);
    Ok(())
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn compare_pdf(code: &str, bytes: &[u8]) -> Result<()> {
    #[cfg(feature = "proof")]
    if crate::carried::is_export_pdf(bytes) {
        return compare_pdf(code, &crate::carried::open_pdf(bytes)?.0);
    }
    let at = position(bytes)?;
    let canonical = digest(parsed(code)?, bytes, at)?;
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
