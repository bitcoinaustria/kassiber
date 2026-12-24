//! BC-UR (BCR-2020-005): `ur:<type>/<words>`, or `ur:<type>/<n>-<count>/<words>` for one frame
//! of an animation. Frames past `count` mix several fragments, so a missed frame does not mean
//! waiting for the next round.

use std::collections::BTreeMap;

use crate::{export, registry, Refusal, EXPORT_LIMIT, FRAME_LIMIT};

const MAX_FRAGMENTS: usize = 1024;

pub fn is_ur(text: &str) -> bool {
    text.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("ur:"))
}

/// Whether a BC-UR code is one frame of several.
pub fn is_animated(text: &str) -> bool {
    text.matches('/').count() > 1
}

/// The record types a public wallet comes in. Everything else is refused at its first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Bytes,
    Output,
    Key,
    Account,
}

impl Kind {
    fn of(name: &str) -> Result<Self, Refusal> {
        Ok(match name {
            "bytes" => Self::Bytes,
            "crypto-output" => Self::Output,
            "crypto-hdkey" | "hdkey" => Self::Key,
            "crypto-account" => Self::Account,
            "crypto-seed" | "seed" | "crypto-bip39" | "crypto-sskr" | "sskr" | "crypto-eckey"
            | "eckey" => return Err(Refusal::PrivateKey),
            _ => return Err(Refusal::NotAWallet),
        })
    }

    fn decode(self, cbor: &[u8]) -> Result<String, Refusal> {
        if cbor.len() > EXPORT_LIMIT {
            return Err(Refusal::TooLarge);
        }
        match self {
            Self::Bytes => {
                let mut d = minicbor::Decoder::new(cbor);
                let bytes = d.bytes().map_err(|_| Refusal::Unreadable)?;
                if d.position() != cbor.len() {
                    return Err(Refusal::Unreadable);
                }
                export(bytes.to_vec())
            }
            Self::Output => registry::output(cbor),
            Self::Key => registry::key(cbor),
            Self::Account => registry::account(cbor),
        }
    }
}

/// Collects the frames of one animation, in any order and with repeats.
#[derive(Default)]
pub struct Collector {
    /// What every frame of this animation shares: its type and fragment count (0: a single code).
    header: Option<(String, usize)>,
    /// Every frame taken so far, by its number.
    seen: BTreeMap<usize, String>,
    decoder: ::ur::Decoder,
}

impl Collector {
    /// Fragments known so far and in total, once an animation has begun.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let (_, total) = self.header.as_ref().filter(|(_, total)| *total > 0)?;
        Some((
            self.decoder.resolved_fragment_count().unwrap_or_default(),
            *total,
        ))
    }

    /// Takes one frame; the export's text once it is complete.
    pub fn push(&mut self, frame: &str) -> Result<Option<String>, Refusal> {
        let frame = frame.trim();
        if !is_ur(frame) {
            // A code of another kind in the middle of an animation.
            return Err(if self.header.is_some() {
                Refusal::Mixed
            } else {
                Refusal::Unreadable
            });
        }
        // A single code never needs more than its export; checked before any decoding.
        if frame.len() > 2 * EXPORT_LIMIT + 64 {
            return Err(Refusal::TooLarge);
        }
        if !frame.is_ascii() {
            return Err(Refusal::Unreadable);
        }
        let frame = frame.to_ascii_lowercase();
        let (name, rest) = frame[3..].split_once('/').ok_or(Refusal::Unreadable)?;
        let kind = Kind::of(name)?;
        let (number, total) = match rest.split_once('/') {
            None => (0, 0),
            Some((sequence, words)) => sequence_of(sequence, words)?,
        };
        let header = (name.to_owned(), total);
        if *self.header.get_or_insert_with(|| header.clone()) != header {
            return Err(Refusal::Mixed);
        }
        if total == 0 {
            let (_, cbor) = ::ur::decode(&frame).map_err(|_| Refusal::Unreadable)?;
            return kind.decode(&cbor).map(Some);
        }
        if let Some(old) = self.seen.get(&number) {
            // Another export can have the same type and fragment count.
            return if *old == frame {
                Ok(None)
            } else {
                Err(Refusal::Mixed)
            };
        }
        // An animation that needs this many frames will not finish. With the size check on every
        // frame, the bound also caps memory.
        if self.seen.len() >= 4 * total + 64 {
            return Err(Refusal::Unreadable);
        }
        use ::ur::fountain::Error::InconsistentPart;
        self.decoder.receive(&frame).map_err(|e| match e {
            ::ur::ur::Error::Fountain(InconsistentPart) => Refusal::Mixed,
            _ => Refusal::Unreadable,
        })?;
        self.seen.insert(number, frame);
        match self.decoder.message() {
            Ok(Some(cbor)) => kind.decode(&cbor).map(Some),
            Ok(None) => Ok(None),
            Err(_) => Err(Refusal::Unreadable),
        }
    }
}

/// `<n>-<count>`, with the size the whole animation would have checked up front.
fn sequence_of(sequence: &str, words: &str) -> Result<(usize, usize), Refusal> {
    if sequence.len() + words.len() > FRAME_LIMIT {
        return Err(Refusal::TooLarge);
    }
    let (number, total) = sequence.split_once('-').ok_or(Refusal::Unreadable)?;
    let parse = |v: &str| v.parse::<u32>().map_err(|_| Refusal::Unreadable);
    let (number, total) = (parse(number)? as usize, parse(total)? as usize);
    if number == 0 || total == 0 {
        return Err(Refusal::Unreadable);
    }
    // Two letters a byte, less the part's own header and checksum.
    let fragment = (words.len() / 2).saturating_sub(32);
    if total > MAX_FRAGMENTS || fragment * total > EXPORT_LIMIT {
        return Err(Refusal::TooLarge);
    }
    Ok((number, total))
}
