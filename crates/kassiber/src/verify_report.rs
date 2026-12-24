//! Local desktop replay. No book, paths, command dispatch or user data in errors.
//! The child exits after one frame, and the parent enforces a wall-clock limit.
use std::io::{Read, Write};
use std::process::ExitCode;

fn check(mut input: impl Read) -> Option<serde_json::Value> {
    use kassiber_reports::report_design::replay;
    let mut len = [0; 4];
    input.read_exact(&mut len).ok()?;
    let size = u32::from_le_bytes(len) as usize;
    if size > 1024 * 1024 {
        return None;
    }
    let mut receipt = vec![0; size];
    input.read_exact(&mut receipt).ok()?;
    // The guest accepts 16 MiB including the witness. Allow room for
    // the embedded PDF receipt and its printable encoding.
    const MAX: u64 = 20 * 1024 * 1024;
    let mut original = Vec::new();
    if input.take(MAX + 1).read_to_end(&mut original).ok()? as u64 > MAX {
        return None;
    }
    let verified = if receipt.is_empty() {
        replay::verify_pdf(&original)
    } else {
        replay::verify_file(&receipt, &original)
    }
    .ok()?;
    let mut data: serde_json::Value = serde_json::from_str(&verified).ok()?;
    Some(data.get_mut("checked")?.take())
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
    fn file_only_frame_cannot_authorize_totals_or_another_file() {
        let receipt = include_bytes!("../../kassiber-verify/testdata/export-current.kproof");
        let mut frame = (receipt.len() as u32).to_le_bytes().to_vec();
        frame.extend(receipt);
        frame.extend(include_bytes!("../../kassiber-verify/testdata/export.csv"));
        let checked = check(frame.as_slice()).unwrap();
        assert_eq!(checked["file"], true);
        assert_eq!(checked["calculated_fields"], serde_json::json!([]));
        frame.push(b'!');
        assert!(check(frame.as_slice()).is_none());
    }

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
