//! Checks one file with a Kassiber Proof for the desktop: the proof, who
//! approved its program and the figures in the report. No book, no paths and
//! no user data in errors. The process ends after one file.
use kassiber_reports::report_design::replay;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::ExitCode;

/// The claims, or `{"invalid": true}`. `{"unfinished": true}` says that this
/// computer could not finish the check, which is no word against the file.
fn check(input: impl Read) -> Value {
    let Some((original, companion)) = files(input) else {
        return json!({"invalid": true});
    };
    let companion = (!companion.is_empty()).then_some(&companion[..]);
    match replay::verify(&original, companion) {
        Ok(claims) => claims,
        Err(reason) if reason == replay::UNREADABLE_LAYOUT => {
            json!({"unfinished": true, "unreadable_layout": true})
        }
        Err(reason) if kassiber_verify::helper::unfinished(&reason) => json!({"unfinished": true}),
        Err(_) => json!({"invalid": true}),
    }
}

fn files(mut input: impl Read) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut len = [0; 4];
    input.read_exact(&mut len).ok()?;
    let size = u32::from_le_bytes(len) as usize;
    if size > kassiber_verify::proof::MAX_BYTES {
        return None;
    }
    let mut companion = vec![0; size];
    input.read_exact(&mut companion).ok()?;
    // Reports with many entries stay well below this.
    const MAX: u64 = 20 * 1024 * 1024;
    let mut original = Vec::new();
    if input.take(MAX + 1).read_to_end(&mut original).ok()? as u64 > MAX {
        return None;
    }
    Some((original, companion))
}

pub fn serve() -> ExitCode {
    let result = check(std::io::stdin().lock());
    if std::io::stdout()
        .lock()
        .write_all(result.to_string().as_bytes())
        .is_ok()
    {
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incomplete_excessive_or_unverified_frames() {
        for frame in [
            &[][..],
            &[0, 0, 0, 0],
            &[1, 0, 0, 0],
            &[1, 0, 16, 0],
            &[1, 0, 0, 0, 3, 4],
        ] {
            assert_eq!(check(frame), json!({"invalid": true}));
        }
    }
}
