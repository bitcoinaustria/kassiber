//! Standalone integration for third parties. Keep private requests on stdin.
#![forbid(unsafe_code)]
use kassiber_ledger_prover::program;
use kassiber_verify::{carried, ledger, ledger_pdf, local::ExportProof, Result};
use std::io::Read;

fn read(path: &str, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "cannot open file")?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read file")?;
    if bytes.len() > max {
        return Err("file too large");
    }
    Ok(bytes)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [cmd, path, extra @ ..] = args.as_slice() else {
        return Err("expected verify FILE or record|measure|prove|pdf GUEST [MANIFEST SIGNATURE]");
    };
    if cmd == "verify" && extra.len() <= 1 {
        let bytes = read(path, 20 * ledger::MAX_BYTES)?;
        let result = if let [original] = extra {
            let proof = if bytes.starts_with(ledger::MAGIC) {
                bytes
            } else {
                carried::export_png_receipt(&bytes)?
            };
            ExportProof::from_receipt(&proof)?.compare(std::path::Path::new(original))?
        } else if carried::is_export_pdf(&bytes) {
            carried::verify_export_pdf(&bytes)?
        } else if bytes.starts_with(ledger::MAGIC) {
            ledger::verify_ledger(&bytes)?
        } else {
            ledger_pdf::verify_ledger_pdf(&bytes)?
        };
        println!("{result}");
        return Ok(());
    }
    if cmd == "record" && extra.is_empty() {
        let guest = read(path, 16 * 1024 * 1024)?;
        print!("{}", ledger::program_record(program(&guest)?.1));
        return Ok(());
    }
    #[cfg(not(feature = "cpu"))]
    return Err("this build supports only verify FILE and record GUEST");
    #[cfg(feature = "cpu")]
    generate(cmd, path, extra)
}

#[cfg(feature = "cpu")]
fn generate(cmd: &str, path: &str, extra: &[String]) -> Result<()> {
    use kassiber_ledger_prover::{measure, prove, INPUT_LIMIT};
    use std::io::Write;
    if !matches!(cmd, "measure" | "prove" | "pdf") || (cmd == "measure" && !extra.is_empty()) {
        return Err("expected measure GUEST or prove|pdf GUEST [MANIFEST SIGNATURE]");
    }
    let guest = read(path, 16 * 1024 * 1024)?;
    let (manifest, sig) = match extra {
        [] => (vec![], vec![]),
        [manifest, sig] => {
            let pair = (read(manifest, 64 * 1024)?, read(sig, 4096)?);
            if pair.0.is_empty() || pair.1.is_empty() {
                return Err("empty manifest or signature");
            }
            pair
        }
        _ => return Err("expected manifest and detached signature"),
    };
    let mut request = Vec::new();
    std::io::stdin()
        .take(INPUT_LIMIT as u64 + 1)
        .read_to_end(&mut request)
        .map_err(|_| "missing input")?;
    if cmd == "measure" {
        println!("{}", measure(&guest, &request)?);
        return Ok(());
    }
    let packed = prove(&guest, &request, &manifest, &sig)?;
    let out = if cmd == "pdf" {
        ledger_pdf::create(&packed)?
    } else {
        packed
    };
    std::io::stdout()
        .write_all(&out)
        .map_err(|_| "write failed")
}
