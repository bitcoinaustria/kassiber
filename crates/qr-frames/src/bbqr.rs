//! BBQR frames (`B$` + encoding + file type + base-36 total and index + payload): HEX, Base32,
//! or Base32 + raw DEFLATE with a 1 KB window.

const BBQR_PREFIX: &str = "B$";
const BBQR_HEADER_LENGTH: usize = 8;
const BASE32_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// One frame, taken apart.
pub struct Frame {
    pub total: u32,
    pub index: u32,
    pub encoding: char,
    pub file_type: char,
    payload: String,
}

fn base36_pair(v: &str) -> Option<u32> {
    (v.len() == 2
        && v.bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()))
    .then(|| u32::from_str_radix(v, 36).ok())
    .flatten()
}

pub fn parse(value: &str) -> Option<Frame> {
    let t = value.trim().to_uppercase();
    if !t.starts_with(BBQR_PREFIX)
        || t.chars().count() < BBQR_HEADER_LENGTH
        || !t.is_char_boundary(BBQR_HEADER_LENGTH)
    {
        return None;
    }
    let total = base36_pair(t.get(4..6)?)?;
    let index = base36_pair(t.get(6..8)?)?;
    if total < 1 || index >= total {
        return None;
    }
    let mut c = t.chars();
    let encoding = c.nth(2)?;
    let file_type = c.next()?;
    Some(Frame {
        total,
        index,
        encoding,
        file_type,
        payload: t[BBQR_HEADER_LENGTH..].to_owned(),
    })
}

fn decode_hex(v: &str) -> Result<Vec<u8>, String> {
    let err = || "Could not decode BBQR HEX payload.".to_owned();
    if !v.len().is_multiple_of(2)
        || !v
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    {
        return Err(err());
    }
    (0..v.len() / 2)
        .map(|i| u8::from_str_radix(&v[i * 2..i * 2 + 2], 16).map_err(|_| err()))
        .collect()
}

fn decode_base32(v: &str) -> Result<Vec<u8>, String> {
    let err = || "Could not decode BBQR Base32 payload.".to_owned();
    let mut out = Vec::with_capacity(v.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for ch in v.bytes() {
        let n = BASE32_ALPHABET
            .iter()
            .position(|&a| a == ch)
            .ok_or_else(err)? as u32;
        buffer = ((buffer << 5) | n) & 0xffff;
        bits += 5;
        while bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if bits > 0 && buffer & ((1 << bits) - 1) != 0 {
        return Err("Could not decode BBQR Base32 padding bits.".into());
    }
    Ok(out)
}

/// The file type and bytes of a complete set: the frames joined in index order, then decoded per the first's encoding.
pub fn decode(parts: &[&str]) -> Result<(char, Vec<u8>), String> {
    let mut frames = Vec::with_capacity(parts.len());
    for p in parts {
        frames.push(parse(p).ok_or("Could not decode malformed BBQR frames.")?);
    }
    let first = frames
        .first()
        .ok_or("The scanned BBQR payload was empty.")?;
    let (encoding, file_type) = (first.encoding, first.file_type);
    frames.sort_by_key(|f| f.index);
    let payload: String = frames.iter().map(|f| f.payload.as_str()).collect();
    let raw = match encoding {
        'H' => decode_hex(&payload)?,
        '2' => decode_base32(&payload)?,
        'Z' => miniz_oxide::inflate::decompress_to_vec_with_limit(
            &decode_base32(&payload)?,
            1024 * 1024,
        )
        .map_err(|_| "invalid stored block lengths".to_owned())?,
        other => return Err(format!("BBQR encoding {other} is not supported.")),
    };
    Ok((file_type, raw))
}
