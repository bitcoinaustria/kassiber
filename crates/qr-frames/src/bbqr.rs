//! BBQR: `B$`, the encoding, the file type, the total and the index in base 36, the payload.

use crate::{Format, Frame, Refusal, EXPORT_LIMIT};

const HEADER: usize = 8;
const BASE32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Encoding {
    Hex,
    Base32,
    /// Base32 of raw DEFLATE.
    Deflate,
}

pub(crate) fn matches(text: &str) -> bool {
    text.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("B$"))
}

pub(crate) fn parse(text: String) -> Result<Frame, Refusal> {
    let Some([b'B', b'$', encoding, kind, numbers @ ..]) = text.as_bytes().first_chunk::<HEADER>()
    else {
        return Err(Refusal::Unreadable);
    };
    // Text and JSON name themselves. Coordinators also send descriptors as binary, which then
    // has to read as text.
    if !matches!(kind, b'U' | b'J' | b'B') {
        return Err(Refusal::NotAWallet);
    }
    let encoding = match encoding {
        b'H' => Encoding::Hex,
        b'2' => Encoding::Base32,
        b'Z' => Encoding::Deflate,
        _ => return Err(Refusal::Unreadable),
    };
    let digit = |b: u8| char::from(b).to_digit(36).ok_or(Refusal::Unreadable);
    let pair = |a, b| Ok((digit(a)? * 36 + digit(b)?) as usize);
    let total = pair(numbers[0], numbers[1])?;
    let number = pair(numbers[2], numbers[3])?;
    if number >= total {
        return Err(Refusal::Unreadable);
    }
    Ok(Frame {
        format: Format::Bbqr(encoding, *kind),
        number,
        total,
        text,
    })
}

/// The bytes of a complete set, given in order.
pub(crate) fn decode<'a>(
    encoding: Encoding,
    frames: impl Iterator<Item = &'a str>,
) -> Result<Vec<u8>, Refusal> {
    let payload: String = frames.map(|f| &f[HEADER..]).collect();
    let bytes = match encoding {
        Encoding::Hex => digits(&payload, b"0123456789ABCDEF", 4),
        Encoding::Base32 | Encoding::Deflate => digits(&payload, BASE32, 5),
    }
    .ok_or(Refusal::Unreadable)?;
    if encoding != Encoding::Deflate {
        return Ok(bytes);
    }
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, TINFLStatus};
    decompress_to_vec_with_limit(&bytes, EXPORT_LIMIT).map_err(|e| match e.status {
        TINFLStatus::HasMoreOutput => Refusal::TooLarge,
        _ => Refusal::Unreadable,
    })
}

/// Packs digits of `bits` bits each. What is left over at the end has to be zero padding.
fn digits(text: &str, alphabet: &[u8], bits: u32) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * bits as usize / 8);
    let (mut buffer, mut held) = (0u32, 0);
    for byte in text.bytes() {
        let digit = alphabet.iter().position(|a| *a == byte)?;
        buffer = buffer << bits | digit as u32;
        held += bits;
        if held >= 8 {
            held -= 8;
            out.push((buffer >> held) as u8);
            buffer &= (1 << held) - 1;
        }
    }
    (held < bits && buffer == 0).then_some(out)
}
