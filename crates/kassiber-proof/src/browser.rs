//! What the page kassiber.app/verify/1 asks of its module besides `verify`.
//! It handles codes without a proof the same way the desktop does.
use kassiber_verify::{export::ExportCheck, pdf};
use serde_json::{json, Value};
use std::io::Read;

use crate::Result;

/// The grey pixels of a picture to the code in it.
pub fn scan(width: &str, height: &str, pixels: &[u8]) -> Result<String> {
    let size = |text: &str| text.parse().map_err(|_| "no picture");
    Ok(kassiber_verify::decode_qr(
        size(width)?,
        size(height)?,
        pixels,
    )?)
}

/// What the sender wrote into a code. None of it is proven.
pub fn labels(code: &str) -> Result<Value> {
    let pdf = code.starts_with("KPDF1.");
    let (folder, labels) = if pdf {
        (false, pdf::pdf_labels(code)?)
    } else {
        let check = ExportCheck::parse(code)?;
        (check.folder(), check.labels())
    };
    let labels: Vec<&str> = labels.split('|').collect();
    Ok(json!({
        "pdf": pdf,
        "folder": folder,
        "country": labels[0],
        "kind": labels[1],
        "version": labels[2],
        "commit": labels[3],
    }))
}

fn number<const N: usize>(input: &mut impl Read) -> Result<Option<[u8; N]>> {
    let mut bytes = [0; N];
    let mut first = [0];
    if input.read(&mut first).map_err(|_| "no input")? == 0 {
        return Ok(None);
    }
    bytes[0] = first[0];
    input
        .read_exact(&mut bytes[1..])
        .map_err(|_| "damaged input")?;
    Ok(Some(bytes))
}

/// Compares files with a code. Each comes as the length of its path, the
/// path, its size and its bytes, so a file of any size needs little memory.
pub fn compare(code: &str, input: &mut impl Read) -> Result<()> {
    const CHANGED: &str = "the file does not match";
    let whole = code.starts_with("KPDF1.");
    let mut check = (!whole).then(|| ExportCheck::parse(code)).transpose()?;
    let mut document = Vec::new();
    let mut files = 0;
    while let Some(length) = number::<4>(input)? {
        files += 1;
        let mut path = vec![0; (u32::from_le_bytes(length) as usize).min(4097)];
        input.read_exact(&mut path).map_err(|_| "damaged input")?;
        let path = String::from_utf8(path).map_err(|_| "damaged input")?;
        let size = number::<8>(input)?.ok_or("damaged input")?;
        let mut file = input.take(u64::from_le_bytes(size));
        match &mut check {
            None => {
                file.read_to_end(&mut document).map_err(|_| "no input")?;
            }
            Some(check) => {
                let mut part = vec![0; 1 << 20];
                loop {
                    match file.read(&mut part).map_err(|_| "no input")? {
                        0 => break,
                        n => check.update(&part[..n]),
                    }
                }
                check.end_file(&path).map_err(|_| CHANGED)?;
            }
        }
        if file.limit() != 0 {
            return Err("damaged input".into());
        }
    }
    match check {
        Some(check) => check.finish().map(|_| ()),
        None if files == 1 => pdf::compare_pdf(code, &document),
        None => Err(CHANGED),
    }
    .map_err(|_| CHANGED.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(path: &str, bytes: &[u8]) -> Vec<u8> {
        let mut out = (path.len() as u32).to_le_bytes().to_vec();
        out.extend(path.as_bytes());
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(bytes);
        out
    }

    #[test]
    fn a_folder_matches_only_with_every_file_in_place() {
        let mut check =
            ExportCheck::create(true, &[7; 16], "at|full-report|1.2.3|0123abc").unwrap();
        for (path, bytes) in [("a.csv", &b"one"[..]), ("b/c.csv", b"")] {
            check.update(bytes);
            check.end_file(path).unwrap();
        }
        let code = check.finish().unwrap();
        let shown = labels(&code).unwrap();
        assert_eq!(
            (&shown["folder"], &shown["country"]),
            (&json!(true), &json!("at"))
        );
        let whole = [frame("b/c.csv", b""), frame("a.csv", b"one")].concat();
        assert_eq!(compare(&code, &mut &whole[..]), Ok(()));
        for wrong in [
            frame("a.csv", b"one"),
            [frame("b/c.csv", b""), frame("a.csv", b"two")].concat(),
            whole[..whole.len() - 1].to_vec(),
            vec![],
        ] {
            assert!(compare(&code, &mut &wrong[..]).is_err());
        }
    }
}
