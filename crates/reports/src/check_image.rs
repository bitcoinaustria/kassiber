//! Issue a check code and draw it. Shared as source with the desktop, which
//! saves one previewed document itself (see crates/kassiber-desktop/src/main.rs).
//! Call it when a file is saved, never for a preview.
use kassiber_verify::{export::ExportCheck, VERIFY_LINK};

const MODULE: usize = 10;
const MARGIN: usize = 4;

#[cfg(test)]
thread_local! {
    /// Codes started on this thread, so tests can show a preview makes none.
    pub static ISSUED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A fresh comparison with its own random salt.
pub fn issuer(folder: bool, labels: &str) -> Result<ExportCheck, &'static str> {
    #[cfg(test)]
    ISSUED.with(|n| n.set(n.get() + 1));
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| "the system's random source is unavailable")?;
    ExportCheck::create(folder, &nonce, labels)
}

/// Proving builds recompute the code over the actual file bytes inside
/// RISC Zero. The ordinary streaming path retains no file contents.
pub struct Issuer {
    check: ExportCheck,
    #[cfg(feature = "ledger-proof")]
    files: Option<kassiber_ledger_prover::Files>,
}
pub fn proving() -> bool {
    #[cfg(feature = "ledger-proof")]
    return !kassiber_ledger_prover::EMBEDDED.is_empty();
    #[cfg(not(feature = "ledger-proof"))]
    false
}
impl Issuer {
    pub fn new(folder: bool, labels: &str, prove: bool) -> Result<Self, &'static str> {
        let _ = prove;
        Ok(Self {
            check: issuer(folder, labels)?,
            #[cfg(feature = "ledger-proof")]
            files: prove.then(kassiber_ledger_prover::Files::default),
        })
    }
    pub fn update(&mut self, chunk: &[u8]) -> Result<(), &'static str> {
        #[cfg(feature = "ledger-proof")]
        if let Some(files) = &mut self.files {
            files.update(chunk)?;
        }
        self.check.update(chunk);
        Ok(())
    }
    pub fn end_file(&mut self, path: &str) -> Result<(), &'static str> {
        self.check.end_file(path)?;
        #[cfg(feature = "ledger-proof")]
        if let Some(files) = &mut self.files {
            files.end_file(path)?;
        }
        Ok(())
    }
    pub fn finish(self, calculation: &[u8]) -> Result<(String, Option<Vec<u8>>), &'static str> {
        let labels = self.check.labels();
        let code = self.check.finish()?;
        let _ = (labels.as_str(), calculation);
        #[cfg(feature = "ledger-proof")]
        if let Some(files) = self.files {
            let version = labels.split('|').nth(2).ok_or("missing build version")?;
            let proof = files.receipt(&code, calculation, version)?;
            return Ok((code, Some(proof)));
        }
        if !calculation.is_empty() {
            return Err("calculation proof unavailable");
        }
        Ok((code, None))
    }
}

/// The image for a finished comparison: black and white, with the quiet zone
/// scanners need.
pub fn image(check: Issuer) -> Result<Vec<u8>, &'static str> {
    let (code, proof) = check.finish(&[])?;
    render(&code, proof)
}

pub fn render(code: &str, proof: Option<Vec<u8>>) -> Result<Vec<u8>, &'static str> {
    let modules = kassiber_verify::export::qr_modules(&format!("{VERIFY_LINK}{code}"))?;
    let width = modules.len().isqrt();
    let side = (width + 2 * MARGIN) * MODULE;
    // Each row starts with its filter byte, none.
    let stride = side + 1;
    let mut rows = vec![255u8; stride * side];
    for row in rows.chunks_mut(stride) {
        row[0] = 0;
    }
    for (i, _) in modules.iter().enumerate().filter(|(_, dark)| **dark == 1) {
        let x = (i % width + MARGIN) * MODULE + 1;
        let y = (i / width + MARGIN) * MODULE;
        for row in y..y + MODULE {
            rows[row * stride + x..][..MODULE].fill(0);
        }
    }
    let side = (side as u32).to_be_bytes();
    // Eight-bit grayscale, not interlaced.
    let header = [&side[..], &side, &[8, 0, 0, 0, 0]].concat();
    let pixels = miniz_oxide::deflate::compress_to_vec_zlib(&rows, 9);
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunks = vec![(b"IHDR", header)];
    if let Some(proof) = proof {
        chunks.push((b"kaPR", proof));
    }
    chunks.extend([(b"IDAT", pixels), (b"IEND", vec![])]);
    for (kind, data) in chunks {
        let body = [&kind[..], &data].concat();
        png.extend((data.len() as u32).to_be_bytes());
        png.extend(&body);
        png.extend(crc(&body).to_be_bytes());
    }
    Ok(png)
}

/// One document already in memory, for the file it was just saved as.
pub fn for_bytes(bytes: &[u8], labels: &str, prove: bool) -> Result<Vec<u8>, &'static str> {
    if prove && !proving() {
        return Err("local proof unavailable");
    }
    let mut check = Issuer::new(false, labels, prove)?;
    check.update(bytes)?;
    check.end_file("")?;
    image(check)
}

/// The CRC-32 every PNG chunk carries.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |c, _| {
            (c >> 1) ^ (0xEDB8_8320 * (c & 1))
        })
    })
}
