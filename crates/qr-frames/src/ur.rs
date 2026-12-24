//! BC-UR (BCR-2020-005): `ur:<type>/<words>`, or `ur:<type>/<n>-<count>/<words>` for one frame
//! of an animation. Frames past `count` mix several fragments, so a missed frame does not mean
//! waiting for the next round.

use crate::{export, registry, Format, Frame, Refusal};

/// The record types a public wallet comes in. Everything else is refused at its first frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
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

    pub(crate) fn decode(self, cbor: &[u8]) -> Result<String, Refusal> {
        match self {
            Self::Bytes => registry::bytes(cbor).and_then(export),
            Self::Output => registry::output(cbor),
            Self::Key => registry::key(cbor),
            Self::Account => registry::account(cbor),
        }
    }
}

pub(crate) fn matches(text: &str) -> bool {
    text.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("ur:"))
}

pub(crate) fn parse(text: String) -> Result<Frame, Refusal> {
    let mut parts = text[3..].splitn(3, '/');
    let kind = Kind::of(parts.next().unwrap_or_default())?;
    let (number, total) = match (parts.next(), parts.next()) {
        (Some(sequence), Some(_)) => {
            let (number, total) = sequence.split_once('-').ok_or(Refusal::Unreadable)?;
            let parse = |v: &str| v.parse::<u32>().map_err(|_| Refusal::Unreadable);
            (parse(number)? as usize, parse(total)? as usize)
        }
        (Some(_), None) => (1, 1),
        _ => return Err(Refusal::Unreadable),
    };
    if number == 0 || total == 0 {
        return Err(Refusal::Unreadable);
    }
    Ok(Frame {
        format: Format::Ur(kind),
        number,
        total,
        text,
    })
}

/// Adds a frame; the whole record once nothing is missing.
pub(crate) fn receive(
    fountain: &mut ::ur::Decoder,
    frame: &str,
) -> Result<Option<Vec<u8>>, Refusal> {
    use ::ur::ur::{Error, Kind};
    let (kind, record) = ::ur::decode(frame).map_err(|_| Refusal::Unreadable)?;
    if kind == Kind::SinglePart {
        return Ok(Some(record));
    }
    fountain.receive(frame).map_err(|e| match e {
        Error::Fountain(::ur::fountain::Error::InconsistentPart) => Refusal::Mixed,
        _ => Refusal::Unreadable,
    })?;
    fountain.message().map_err(|_| Refusal::Unreadable)
}
