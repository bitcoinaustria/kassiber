//! Local comparisons of exported bytes and, with `kz174`, experimental sum
//! proofs. Build fields are statements by the sender, not signer evidence.
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

#[cfg(all(feature = "ledger", feature = "qr"))]
pub mod carried;
#[cfg(feature = "kz174")]
mod circuit;
pub mod export;
#[cfg(feature = "kz174")]
mod kz174;
#[cfg(feature = "ledger")]
pub mod ledger;
#[cfg(all(feature = "ledger", feature = "qr"))]
pub mod ledger_pdf;
#[cfg(all(feature = "ledger", not(target_arch = "wasm32")))]
pub mod local;
#[cfg(feature = "qr")]
pub mod pdf;
#[cfg(feature = "prove")]
pub mod prove;

#[cfg(feature = "kz174")]
pub use circuit::ROWS;
#[cfg(feature = "kz174")]
pub use kz174::*;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const VERIFY_LINK: &str = "https://kassiber.app/verify/#";

/// Never navigate or resolve a scanned URL. Only the canonical transport
/// and the original offline payloads are supported.
fn payload(text: &str) -> Result<&str> {
    let data = text.strip_prefix(VERIFY_LINK).unwrap_or(text);
    if data.len() > 512
        || !(data.starts_with("KZ174.")
            || data.starts_with("KFILE1.")
            || data.starts_with("KPDF1."))
    {
        return Err("unsupported Kassiber code");
    }
    Ok(data)
}

/// Decode a single QR on a bounded grayscale image.
#[cfg(feature = "scan")]
#[cfg_attr(feature = "web", wasm_bindgen::prelude::wasm_bindgen)]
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
