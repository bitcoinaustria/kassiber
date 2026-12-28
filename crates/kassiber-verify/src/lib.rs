//! File codes and the Kassiber Proof format. Build fields in a code are
//! statements by the sender, not signer evidence.
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

#[cfg(all(feature = "proof", feature = "qr"))]
pub mod carried;
#[cfg(feature = "proof")]
pub mod chain;
#[cfg(feature = "proof")]
pub mod disclosure;
pub mod export;
#[cfg(all(feature = "proof", not(target_family = "wasm")))]
pub mod helper;
#[cfg(all(feature = "proof", not(target_family = "wasm")))]
pub mod local;
#[cfg(feature = "qr")]
pub mod pdf;
#[cfg(feature = "proof")]
pub mod proof;

pub type Result<T> = std::result::Result<T, &'static str>;
/// Everything after the # stays in the browser. The link has no version: the
/// code and the proof in the file each start with theirs.
pub const VERIFY_LINK: &str = "https://kassiber.app/verify/#";

/// Never navigate or resolve a scanned URL. Only the canonical transport
/// and the original offline payloads are supported.
fn payload(text: &str) -> Result<&str> {
    let data = text.strip_prefix(VERIFY_LINK).unwrap_or(text);
    if data.len() > 512
        || !["KFILE1.", "KPDF1.", "KPDF2."]
            .iter()
            .any(|prefix| data.starts_with(prefix))
    {
        return Err("unsupported Kassiber code");
    }
    Ok(data)
}

/// Decode a single QR on a bounded grayscale image.
#[cfg(feature = "scan")]
pub fn decode_qr(width: usize, height: usize, pixels: &[u8]) -> Result<String> {
    if !(21..=4096).contains(&width)
        || !(21..=4096).contains(&height)
        || width * height != pixels.len()
        || pixels.len() > 4_194_304
    {
        return Err("unsupported image dimensions");
    }
    let mut scanner = quircs::Quirc::default();
    let mut codes = scanner.identify(width, height, pixels);
    let first = codes
        .next()
        .ok_or("no QR found")?
        .map_err(|_| "invalid QR")?;
    if codes.next().is_some() {
        return Err("select a single QR");
    }
    let decoded = first.decode().map_err(|_| "unreadable QR")?;
    let text = std::str::from_utf8(&decoded.payload).map_err(|_| "invalid QR text")?;
    Ok(payload(text)?.to_owned())
}
