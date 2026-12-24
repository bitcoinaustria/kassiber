//! Checks one file with a Kassiber Proof for the desktop: the proof, the
//! release behind it and the figures in the report. No book, no paths and no
//! user data in errors. The process ends after one file.
use std::io::{Read, Write};
use std::process::ExitCode;

fn check(mut input: impl Read) -> Option<serde_json::Value> {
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
    let companion = (!companion.is_empty()).then_some(&companion[..]);
    kassiber_reports::report_design::replay::verify(&original, companion).ok()
}

pub fn serve() -> ExitCode {
    let Some(result) = check(std::io::stdin().lock()) else {
        return ExitCode::FAILURE;
    };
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
            assert!(check(frame).is_none());
        }
    }
}
