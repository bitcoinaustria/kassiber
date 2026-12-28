//! Carries a Kassiber Proof inside a PDF or beside its QR image.
use crate::{
    pdf,
    proof::{Proof, MAX_BYTES},
    Result,
};
use base64::{engine::general_purpose::STANDARD, Engine};

const INVALID: &str = "invalid Kassiber Proof";
const MARK: &[u8] = b"\n%KassiberProof1\n";
const END: &[u8] = b"\n%EndKassiberProof1";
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
pub fn insert_pdf(pdf: &[u8], proof: &[u8]) -> Result<Vec<u8>> {
    if !pdf.starts_with(b"%PDF-") || proof.len() > MAX_BYTES || is_export_pdf(pdf) {
        return Err(INVALID);
    }
    let at = trailer(pdf)?;
    let mut out = pdf[..at].to_vec();
    out.extend(MARK);
    for line in STANDARD.encode(proof).as_bytes().chunks(220) {
        out.push(b'%');
        out.extend(line);
        out.push(b'\n');
    }
    out.extend(END);
    out.extend(&pdf[at..]);
    Ok(out)
}
pub fn is_export_pdf(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-") && trailer(bytes).is_ok_and(|at| bytes[..at].ends_with(END))
}

/// Takes a PDF apart: the document the proof names, checked against its own
/// code and QR page, and the proof. The mathematics are still unchecked.
pub fn open_pdf(bytes: &[u8]) -> Result<(Vec<u8>, Proof)> {
    let end = trailer(bytes)?;
    let rest = bytes[..end].strip_suffix(END).ok_or(INVALID)?;
    let start = rest.len().saturating_sub(2 * MAX_BYTES);
    let at = start + last(&rest[start..], MARK).ok_or(INVALID)?;
    let mut encoded = Vec::new();
    for line in rest[at + MARK.len()..]
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
    {
        encoded.extend(line.strip_prefix(b"%").ok_or(INVALID)?);
    }
    let carried = STANDARD.decode(encoded).map_err(|_| INVALID)?;
    let base = [&bytes[..at], &bytes[end..]].concat();
    if insert_pdf(&base, &carried)? != bytes {
        return Err(INVALID);
    }
    let proof = Proof::parse(&carried)?;
    proof.matches(&base)?;
    // A totals-only workbook proof must never be treated as a v2 full PDF.
    if proof.version()? >= 2
        && matches!(
            proof.statement,
            crate::proof::Statement::Report { year: None, .. }
        )
    {
        let result = proof.result()?;
        serde_json::from_value::<[u8; 32]>(result["figures"].clone()).map_err(|_| INVALID)?;
    }
    let code = pdf::embedded_code(&base)?;
    pdf::compare_pdf(&code, &base)?;
    Ok((base, proof))
}

/// A private ancillary PNG chunk follows IHDR. The QR pixels may be
/// recompressed by third parties. Always compare the decoded QR separately.
pub fn png_proof(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(PNG) || bytes.get(37..41) != Some(b"kaPR") {
        return Ok(vec![]);
    }
    let len = u32::from_be_bytes(bytes[33..37].try_into().unwrap()) as usize;
    if len == 0 || len > MAX_BYTES {
        return Err(INVALID);
    }
    let proof = bytes.get(41..41 + len).ok_or(INVALID)?;
    let crc = bytes.get(41 + len..45 + len).ok_or(INVALID)?;
    if png_crc(&bytes[37..41 + len]).to_be_bytes() != crc {
        return Err(INVALID);
    }
    Ok(proof.to_vec())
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

    #[test]
    fn a_pdf_gives_back_exactly_what_was_put_in() {
        let plain = b"%PDF-1.7\nbody\nstartxref\n0\n%%EOF";
        let pdf = insert_pdf(plain, b"proof bytes").unwrap();
        assert!(is_export_pdf(&pdf));
        assert!(!is_export_pdf(plain));
        // Only one proof fits, and only a real one opens.
        assert!(insert_pdf(&pdf, b"second").is_err());
        assert!(open_pdf(&pdf).is_err());
    }

    #[test]
    fn png_chunk_rejects_truncation_and_changes() {
        const PROOF: &[u8] = b"KASSIBER PROOF 1\nexample";
        let mut png = PNG.to_vec();
        png.resize(33, 0);
        png.extend((PROOF.len() as u32).to_be_bytes());
        png.extend(b"kaPR");
        png.extend(PROOF);
        assert!(png_proof(&png).is_err());
        png.extend(png_crc(&png[37..]).to_be_bytes());
        assert_eq!(png_proof(&png).unwrap(), PROOF);
        png[50] ^= 1;
        assert!(png_proof(&png).is_err());
    }
}
