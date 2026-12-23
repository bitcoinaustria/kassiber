//! Offline recipient tool. No book, daemon or network initialization.
#![forbid(unsafe_code)]
use kassiber_reports::report_design::replay;
use kassiber_verify::{carried, ledger, local::ExportProof, Result};
use std::{io::Read, path::Path};

fn read(path: &Path) -> Result<Vec<u8>> {
    let max = 20 * ledger::MAX_BYTES;
    let meta = path.symlink_metadata().map_err(|_| "cannot read file")?;
    if !meta.is_file() || meta.len() > max as u64 {
        return Err("expected a regular file within the verification limit");
    }
    let mut bytes = vec![];
    std::fs::File::open(path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "cannot read file")?;
    if bytes.len() > max {
        return Err("file too large");
    }
    Ok(bytes)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [pdf] => replay::verify_pdf(&read(Path::new(pdf))?)?,
        [companion, original] => {
            let bytes = read(Path::new(companion))?;
            let receipt = if bytes.starts_with(ledger::MAGIC) {
                bytes
            } else {
                carried::export_png_receipt(&bytes)?
            };
            let path = Path::new(original);
            if path.is_dir() {
                let json = ExportProof::from_receipt(&receipt)?.compare(path)?;
                let mut v: serde_json::Value =
                    serde_json::from_str(&json).map_err(|_| "invalid proof")?;
                if !v["report"]["calculation"].is_null() {
                    return Err("unexpected folder calculation");
                }
                v["checked"] =
                    serde_json::json!({"file":true,"pdf_render":false,"calculated_fields":[]});
                v.to_string()
            } else {
                replay::verify_file(&receipt, &read(path)?)?
            }
        }
        _ => return Err("expected REPORT.pdf or COMPANION.png|PROOF.kproof ORIGINAL"),
    };
    println!("{result}");
    Ok(())
}
