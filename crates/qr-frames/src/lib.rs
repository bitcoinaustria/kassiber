//! Public wallet exports a device shows as one QR code or as a sequence of them: BBQR and
//! BC-UR. The desktop's camera feeds frames as it reads them; the sandboxed export reader
//! decodes a file that holds them. Everything here is pure computation on bounded input.
//!
//! The result is ordinary export text (a descriptor, a Core-style descriptor list, or what a
//! coordinator wrote), never a verdict: the import review parses and checks it like any paste.

pub mod bbqr;
mod registry;
pub mod ur;

/// The longest text a QR code holds (version 40, alphanumeric).
pub const FRAME_LIMIT: usize = 4296;
/// The largest export a sequence may carry.
pub const EXPORT_LIMIT: usize = 64 * 1024;

/// Why a code or a sequence was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A type that is not a public Bitcoin wallet, such as a transaction.
    NotAWallet,
    PrivateKey,
    /// One participant's key of a multisig wallet, not the wallet.
    Cosigner,
    /// Frames of two different exports.
    Mixed,
    TooLarge,
    /// The sequence misses frames.
    Incomplete,
    Unreadable,
}

impl Refusal {
    const ALL: [(Self, &'static str); 7] = [
        (Self::NotAWallet, "not_a_wallet"),
        (Self::PrivateKey, "private_key"),
        (Self::Cosigner, "cosigner_key"),
        (Self::Mixed, "mixed_frames"),
        (Self::TooLarge, "too_large"),
        (Self::Incomplete, "missing_frames"),
        (Self::Unreadable, "unreadable"),
    ];

    /// The stable name a caller reports and translates.
    pub fn code(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(r, _)| *r == self)
            .expect("listed")
            .1
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, c)| *c == code).map(|(r, _)| *r)
    }
}

/// Whether a text starts as a BBQR or BC-UR frame.
pub fn is_frame(text: &str) -> bool {
    let text = text.trim_start();
    ur::is_ur(text) || is_bbqr(text)
}

fn is_bbqr(text: &str) -> bool {
    text.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("B$"))
}

/// Decodes a complete capture: one frame per line, in any order, repeats allowed.
pub fn read(text: &str) -> Result<String, Refusal> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if is_bbqr(text.trim_start()) {
        return read_bbqr(lines);
    }
    let mut frames = ur::Collector::default();
    let mut result = None;
    if let Some(first) = lines.next() {
        result = frames.push(first)?;
        for line in lines {
            // A finished export takes no second one: later lines may only repeat it.
            match frames.push(line)? {
                Some(text) if result.as_ref().is_some_and(|r| *r != text) => {
                    return Err(Refusal::Mixed)
                }
                Some(text) => result = Some(text),
                None => {}
            }
        }
    }
    result.ok_or(Refusal::Incomplete)
}

fn read_bbqr<'a>(lines: impl Iterator<Item = &'a str>) -> Result<String, Refusal> {
    let mut parts = std::collections::BTreeMap::new();
    let mut header = None;
    for line in lines {
        if line.len() > FRAME_LIMIT {
            return Err(Refusal::TooLarge);
        }
        let frame = bbqr::parse(line).ok_or(if is_bbqr(line) {
            Refusal::Unreadable
        } else {
            Refusal::Mixed
        })?;
        let this = (frame.total, frame.encoding, frame.file_type);
        if *header.get_or_insert(this) != this {
            return Err(Refusal::Mixed);
        }
        // Text (U) and JSON (J) name themselves. Coordinators also send descriptors as
        // binary (B), which must then read as text.
        if !matches!(frame.file_type, 'U' | 'J' | 'B') {
            return Err(Refusal::NotAWallet);
        }
        let line = line.to_ascii_uppercase();
        if parts
            .insert(frame.index, line.clone())
            .is_some_and(|old| old != line)
        {
            return Err(Refusal::Mixed);
        }
    }
    if header.is_none_or(|(total, ..)| parts.len() < total as usize) {
        return Err(Refusal::Incomplete);
    }
    let parts: Vec<&str> = parts.values().map(String::as_str).collect();
    let (_, bytes) = bbqr::decode(&parts).map_err(|_| Refusal::Unreadable)?;
    export(bytes)
}

/// The text of a decoded export.
fn export(bytes: Vec<u8>) -> Result<String, Refusal> {
    if bytes.len() > EXPORT_LIMIT {
        return Err(Refusal::TooLarge);
    }
    let text = String::from_utf8(bytes).map_err(|_| Refusal::NotAWallet)?;
    let text = text.trim();
    // An export cannot contain another sequence.
    if text.is_empty() || is_frame(text) {
        return Err(Refusal::NotAWallet);
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests;
