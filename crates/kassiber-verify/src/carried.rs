//! Transport a KEXPORT1 receipt in a report or its companion. The artifact
//! check and a possible calculation in the same journal are distinct claims.
use crate::{export::ExportCheck, ledger, pdf, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;

const INVALID: &str = "invalid export proof";
const MARK: &[u8] = b"\n%KassiberExport1\n";
const END: &[u8] = b"\n%EndKassiberExport1";
const XREF: &[u8] = b"\nstartxref\n";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn last(input: &[u8], needle: &[u8]) -> Option<usize> {
    input.windows(needle.len()).rposition(|w| w == needle)
}

fn trailer(pdf: &[u8]) -> Result<usize> {
    let n = pdf.len().saturating_sub(96);
    last(&pdf[n..], XREF).map(|p| p + n).ok_or(INVALID)
}

/// Add only PDF comments after the last trailer dictionary. All object
/// offsets and the final startxref pointer stay unchanged. Exact wrapping
/// is part of the wire format, so no extra data can hide in the comments.
pub fn insert_pdf(pdf: &[u8], receipt: &[u8]) -> Result<Vec<u8>> {
    if !pdf.starts_with(b"%PDF-") || receipt.len() > ledger::MAX_BYTES || is_export_pdf(pdf) {
        return Err(INVALID);
    }
    let at = trailer(pdf)?;
    let mut out = pdf[..at].to_vec();
    out.extend(MARK);
    for line in STANDARD.encode(receipt).as_bytes().chunks(220) {
        out.push(b'%');
        out.extend(line);
        out.push(b'\n');
    }
    out.extend(END);
    out.extend(&pdf[at..]);
    Ok(out)
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn is_export_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-") && trailer(bytes).is_ok_and(|at| bytes[..at].ends_with(END))
}

/// Return the exact receipt-covered bytes for a format-specific checker.
pub fn checked_pdf(bytes: &[u8]) -> Result<(Vec<u8>, String)> {
    let end = trailer(bytes)?;
    let rest = bytes[..end].strip_suffix(END).ok_or(INVALID)?;
    let start = rest.len().saturating_sub(2 * ledger::MAX_BYTES);
    let at = start + last(&rest[start..], MARK).ok_or(INVALID)?;
    let mut encoded = Vec::new();
    for line in rest[at + MARK.len()..]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
    {
        encoded.extend(line.strip_prefix(b"%").ok_or(INVALID)?);
    }
    let proof = STANDARD.decode(encoded).map_err(|_| INVALID)?;
    let base = [&bytes[..at], &bytes[end..]].concat();
    if insert_pdf(&base, &proof)? != bytes {
        return Err(INVALID);
    }
    let json = ledger::verify_export(&proof)?;
    let v: Value = serde_json::from_str(&json).map_err(|_| INVALID)?;
    let mut check = ExportCheck::parse(v["report"]["code"].as_str().ok_or(INVALID)?)?;
    check.update(&base);
    check.end_file("")?;
    check.finish()?;
    let code = pdf::embedded_code(&base)?;
    pdf::compare_pdf(&code, &base)?;
    Ok((base, json))
}

#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn verify_export_pdf(bytes: &[u8]) -> Result<String> {
    checked_pdf(bytes).map(|(_, json)| json)
}

/// A private ancillary PNG chunk follows IHDR. The QR pixels may be
/// recompressed by third parties. Always compare the decoded QR separately.
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
pub fn export_png_receipt(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(PNG) || bytes.get(37..41) != Some(b"kaPR") {
        return Ok(vec![]);
    }
    let len = u32::from_be_bytes(bytes[33..37].try_into().unwrap()) as usize;
    if len == 0 || len > ledger::MAX_BYTES {
        return Err(INVALID);
    }
    let receipt = bytes.get(41..41 + len).ok_or(INVALID)?;
    let crc = bytes.get(41 + len..45 + len).ok_or(INVALID)?;
    if png_crc(&bytes[37..41 + len]).to_be_bytes() != crc {
        return Err(INVALID);
    }
    Ok(receipt.to_vec())
}

pub fn png_crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| {
            (c >> 1) ^ (0xEDB8_8320 * (c & 1))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const RECEIPT: &[u8] = include_bytes!("../testdata/export.kproof");

    #[test]
    fn export_receipt_requires_the_real_artifact() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
        let proof = || crate::local::ExportProof::from_receipt(RECEIPT).unwrap();
        assert!(!proof().folder());
        let json = proof().compare(&path.join("export.csv")).unwrap();
        let data: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(data["report"]["format"], "KEXPORT1");
        assert!(data["report"]["calculation"].is_null());
        assert!(data["release"].is_null());
        assert!(proof().compare(&path.join("export.kproof")).is_err());
        assert!(ledger::verify_ledger(RECEIPT).is_err());
        assert!(ledger::verify_export(include_bytes!("../testdata/ledger.kproof")).is_err());
        let pdf = insert_pdf(b"%PDF-1.7\nstartxref\n0\n%%EOF", RECEIPT).unwrap();
        assert!(is_export_pdf(&pdf));
        assert!(verify_export_pdf(&pdf).is_err());
    }

    #[test]
    fn current_and_previous_export_images_remain_distinct_and_unsigned() {
        let current =
            ledger::verify_export(include_bytes!("../testdata/export-current.kproof")).unwrap();
        let data: Value = serde_json::from_str(&current).unwrap();
        assert_eq!(data["image"], ledger::LOCAL_IMAGE.trim());
        assert!(data["release"].is_null());
        let old: Value = serde_json::from_str(&ledger::verify_export(RECEIPT).unwrap()).unwrap();
        assert_ne!(old["image"], data["image"]);
        assert_eq!(old["report"], data["report"]);
    }

    #[test]
    fn png_chunk_rejects_truncation_and_changes() {
        let mut png = PNG.to_vec();
        png.resize(33, 0);
        png.extend((RECEIPT.len() as u32).to_be_bytes());
        png.extend(b"kaPR");
        png.extend(RECEIPT);
        assert!(export_png_receipt(&png).is_err());
        png.extend(png_crc(&png[37..]).to_be_bytes());
        assert_eq!(export_png_receipt(&png).unwrap(), RECEIPT);
        png[50] ^= 1;
        assert!(export_png_receipt(&png).is_err());
    }
}
