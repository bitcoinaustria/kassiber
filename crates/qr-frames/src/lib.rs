//! Public wallet exports a device shows as one QR code or as a sequence of them: BBQR and
//! BC-UR. The desktop's camera feeds frames as it reads them; the sandboxed export reader
//! decodes a file that holds them. Everything here is pure computation on bounded input.
//!
//! The result is ordinary export text (a descriptor, a Core-style descriptor list, or what a
//! coordinator wrote), never a verdict: the import review parses and checks it like any paste.

mod bbqr;
mod registry;
mod ur;

use std::collections::BTreeMap;

/// The longest text a QR code holds (version 40, alphanumeric).
const FRAME_LIMIT: usize = 4296;
/// The most frames either format can count to (BBQR's two base-36 digits).
const MAX_FRAMES: usize = 36 * 36 - 1;
/// The largest export a sequence may carry.
const EXPORT_LIMIT: usize = 64 * 1024;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// With the file type, so that a text and a JSON export never join.
    Bbqr(bbqr::Encoding, u8),
    Ur(ur::Kind),
}

struct Frame {
    format: Format,
    number: usize,
    total: usize,
    /// In the format's one letter case, so equal frames compare equal.
    text: String,
}

impl Frame {
    fn parse(text: &str) -> Result<Self, Refusal> {
        let text = text.trim();
        if text.len() > FRAME_LIMIT {
            return Err(Refusal::TooLarge);
        }
        let frame = if !text.is_ascii() {
            return Err(Refusal::Unreadable);
        } else if ur::matches(text) {
            ur::parse(text.to_ascii_lowercase())?
        } else {
            bbqr::parse(text.to_ascii_uppercase())?
        };
        // At least half a byte a letter, less the frame's own header and checksum.
        let part = (text.len() / 2).saturating_sub(40);
        if frame.total > MAX_FRAMES || part * frame.total > EXPORT_LIMIT {
            return Err(Refusal::TooLarge);
        }
        Ok(frame)
    }
}

/// Whether a text starts as a BBQR or BC-UR frame.
pub fn is_frame(text: &str) -> bool {
    let text = text.trim_start();
    ur::matches(text) || bbqr::matches(text)
}

/// Whether a text is one frame of several.
pub fn is_animated(text: &str) -> bool {
    Frame::parse(text).is_ok_and(|f| f.total > 1)
}

/// Collects the frames of one export, in any order and with repeats.
#[derive(Default)]
pub struct Collector {
    /// What every frame of this export shares: its format and frame count.
    shared: Option<(Format, usize)>,
    /// The frames taken so far, by number.
    frames: BTreeMap<usize, String>,
    fountain: ::ur::Decoder,
}

impl Collector {
    /// Parts known and in total, once an export of several frames has begun.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let (format, total) = self.shared.filter(|(_, total)| *total > 1)?;
        let known = match format {
            Format::Bbqr(..) => self.frames.len(),
            Format::Ur(_) => self.fountain.resolved_fragment_count().unwrap_or_default(),
        };
        Some((known, total))
    }

    /// Takes one frame; the export's text once it is complete. A refusal starts over, so the
    /// next frame may belong to the right export.
    pub fn push(&mut self, text: &str) -> Result<Option<String>, Refusal> {
        let result = self.take(text);
        if result.is_err() {
            *self = Self::default();
        }
        result
    }

    fn take(&mut self, text: &str) -> Result<Option<String>, Refusal> {
        if self.shared.is_some() && !is_frame(text) {
            return Err(Refusal::Mixed);
        }
        let frame = Frame::parse(text)?;
        let shared = (frame.format, frame.total);
        if *self.shared.get_or_insert(shared) != shared {
            return Err(Refusal::Mixed);
        }
        // Another export can share the format and the count, but not the frame of one number.
        if let Some(old) = self.frames.get(&frame.number) {
            return if *old == frame.text {
                Ok(None)
            } else {
                Err(Refusal::Mixed)
            };
        }
        // BC-UR numbers its frames without end. Keep only so many: a finished export needs no
        // more, and one that needs more will not finish.
        if self.frames.len() >= 4 * frame.total + 64 {
            return if self.fountain.complete() {
                Ok(None)
            } else {
                Err(Refusal::Unreadable)
            };
        }
        self.frames.insert(frame.number, frame.text);
        match frame.format {
            Format::Ur(kind) => ur::receive(&mut self.fountain, &self.frames[&frame.number])?
                .map(|cbor| kind.decode(&cbor))
                .transpose(),
            Format::Bbqr(..) if self.frames.len() < frame.total => Ok(None),
            Format::Bbqr(encoding, _) => {
                let frames = self.frames.values().map(String::as_str);
                bbqr::decode(encoding, frames).and_then(export).map(Some)
            }
        }
    }
}

/// Decodes a complete capture: one frame per line, in any order, repeats allowed.
pub fn read(text: &str) -> Result<String, Refusal> {
    let mut frames = Collector::default();
    let mut export = Err(Refusal::Incomplete);
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if let Some(text) = frames.push(line)? {
            export = Ok(text);
        }
    }
    export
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
