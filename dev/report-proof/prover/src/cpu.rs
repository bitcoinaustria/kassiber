use super::{program, Digest, Result, INPUT_LIMIT};
use kassiber_verify::{ledger, ledger_pdf};
use risc0_zkvm::{Executor, ExecutorEnv, LocalProver, Prover, ProverOpts};

fn checked(user: &[u8]) -> Result<(Vec<u8>, Digest)> {
    let (elf, id) = program(user)?;
    if id.to_string() != ledger::LOCAL_IMAGE.trim() {
        return Err("guest differs from pinned calculation program");
    }
    Ok((elf, id))
}

fn environment(request: &[u8]) -> Result<ExecutorEnv<'static>> {
    if request.is_empty() || request.len() > INPUT_LIMIT {
        return Err("invalid ledger size");
    }
    ExecutorEnv::builder()
        .stderr(std::io::sink())
        .stdout(std::io::sink())
        .write_slice(&(request.len() as u32).to_le_bytes())
        .write_slice(request)
        .session_limit(Some(128 * 1024 * 1024))
        .build()
        .map_err(|_| "local prover unavailable")
}

pub fn measure(user: &[u8], request: &[u8]) -> Result<u64> {
    let (elf, _) = checked(user)?;
    let session = LocalProver::new("local")
        .execute(environment(request)?, &elf)
        .map_err(|_| "ledger refused")?;
    if session.journal.bytes.is_empty() {
        return Err("empty calculation");
    }
    Ok(session.cycles())
}

pub fn prove(user: &[u8], request: &[u8], manifest: &[u8], signature: &[u8]) -> Result<Vec<u8>> {
    let (elf, id) = checked(user)?;
    if !manifest.is_empty() || !signature.is_empty() {
        ledger::verify_release(id, manifest, signature)?;
    }
    let generate = || {
        let receipt = LocalProver::new("local")
            .prove_with_opts(environment(request)?, &elf, &ProverOpts::succinct())
            .map_err(|_| "ledger refused or local proof failed")?
            .receipt;
        ledger::pack(&receipt, id, manifest, signature)
    };
    // RISC Zero calls large generated C++ functions from parallel iterators.
    // Rust workers request their own stack independently of the PE default.
    // Scope the larger stacks to this proof, even if the global pool is live.
    #[cfg(windows)]
    return rayon::ThreadPoolBuilder::new()
        .stack_size(16 * 1024 * 1024)
        .build()
        .map_err(|_| "local proof workers unavailable")?
        .install(generate);
    #[cfg(not(windows))]
    generate()
}

pub fn pdf(user: &[u8], request: &[u8], manifest: &[u8], signature: &[u8]) -> Result<Vec<u8>> {
    ledger_pdf::create(&prove(user, request, manifest, signature)?)
}

/// Whether a proof made now would name a signed release of `version`. This only
/// looks for the files: the signature is checked when the proof is made.
pub fn has_release(version: &str) -> bool {
    release_files(version).is_ok_and(|(manifest, _)| !manifest.is_empty())
}

/// The owner signs the manifest after the binaries are built. A portable
/// install can carry it and its detached signature next to the executable.
pub fn release_files(version: &str) -> Result<(Vec<u8>, Vec<u8>)> {
    use std::io::Read;
    let invalid = || "Cannot read the signed calculation release files";
    let exe = std::env::current_exe().map_err(|_| invalid())?;
    let name = format!("kassiber-{}-manifest.txt", version);
    let paths = [
        exe.with_file_name(&name),
        exe.with_file_name(format!("{name}.sig")),
    ];
    if paths.iter().all(|p| {
        p.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    }) {
        // Sealed applications cannot add files next to their executable.
        // Never start an update or include unrelated cache fields in a proof.
        let cached = kassiber_paths::Context::from_env()
            .ok()
            .and_then(|ctx| kassiber_paths::release_cache::find(&ctx, &name));
        let Some(m) = cached else {
            return Ok((vec![], vec![]));
        };
        return release_pair(
            version,
            m.manifest.into_bytes(),
            m.manifest_signature.into_bytes(),
        );
    }
    let small = |path: &std::path::Path, max: u64| {
        let meta = path.symlink_metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > max {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|_| invalid())?
            .take(max + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        if bytes.len() as u64 != meta.len() {
            return Err(invalid());
        }
        Ok(bytes)
    };
    release_pair(version, small(&paths[0], 65536)?, small(&paths[1], 4096)?)
}

// A matching file name is only a lookup hint. prove() separately checks
// the pinned signature and program image before it starts computation.
fn release_pair(
    version: &str,
    manifest: Vec<u8>,
    signature: Vec<u8>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    if signature.is_empty()
        || manifest.len() > 65536
        || signature.len() > 4096
        || std::str::from_utf8(&manifest)
            .ok()
            .and_then(|s| s.lines().nth(1))
            .and_then(|s| s.strip_prefix("# Version: "))
            != Some(version)
    {
        return Err("Invalid calculation release metadata");
    }
    Ok((manifest, signature))
}

/// Retain exactly the bytes consumed by the ordinary QR writer. No second
/// filesystem pass and no reopening the book to assemble the witness.
#[derive(Default)]
pub struct Files {
    data: Vec<u8>,
    start: usize,
}

impl Files {
    pub fn update(&mut self, chunk: &[u8]) -> Result<()> {
        if chunk.len() > INPUT_LIMIT - self.data.len() {
            return Err("export exceeds the local proof limit");
        }
        self.data.extend(chunk);
        Ok(())
    }
    pub fn end_file(&mut self, path: &str) -> Result<()> {
        let size = self.data.len() - self.start;
        if path.len() + 8 > INPUT_LIMIT - self.data.len() {
            return Err("export exceeds the local proof limit");
        }
        let header = [
            &(path.len() as u32).to_le_bytes()[..],
            path.as_bytes(),
            &(size as u32).to_le_bytes(),
        ]
        .concat();
        self.data.splice(self.start..self.start, header);
        self.start = self.data.len();
        Ok(())
    }
    fn frame(self, code: &str, calculation: &[u8]) -> Result<Vec<u8>> {
        const MAGIC: &[u8] = b"KEXPORT1\n";
        let prefix = MAGIC.len() + 8 + code.len() + calculation.len();
        if self.start != self.data.len() || prefix > INPUT_LIMIT - self.data.len() {
            return Err("incomplete or oversized export proof");
        }
        // A calculated export has one file with an empty path (8-byte header).
        // RISC Zero copies unaligned SHA blocks. Align the file with trailing
        // JSON whitespace in the private ledger only. Keep the absent-ledger
        // sentinel empty and accept near-limit requests without padding.
        let aligned = prefix.next_multiple_of(4);
        let pad = if !calculation.is_empty() && aligned <= INPUT_LIMIT - self.data.len() {
            aligned - prefix
        } else {
            0
        };
        let mut input = Vec::with_capacity(prefix + pad + self.data.len());
        input.extend(MAGIC);
        input.extend((code.len() as u32).to_le_bytes());
        input.extend(code.as_bytes());
        input.extend(((calculation.len() + pad) as u32).to_le_bytes());
        input.extend(calculation);
        input.resize(prefix + pad, b' ');
        input.extend(self.data);
        Ok(input)
    }

    pub fn receipt(self, code: &str, calculation: &[u8], version: &str) -> Result<Vec<u8>> {
        let input = self.frame(code, calculation)?;
        let (manifest, sig) = release_files(version)?;
        prove(super::EMBEDDED, &input, &manifest, &sig)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_alignment_preserves_the_code_file_and_empty_ledger() {
        for ledger in [b"".as_slice(), b"{}", b"{ }", b"{  }", b"{   }"] {
            let mut files = Files::default();
            files.update(b"report").unwrap();
            files.end_file("").unwrap();
            let frame = files.frame("code", ledger).unwrap();
            assert_eq!(&frame[..17], b"KEXPORT1\n\x04\0\0\0code");
            let len = u32::from_le_bytes(frame[17..21].try_into().unwrap()) as usize;
            assert_eq!(&frame[21..21 + ledger.len()], ledger);
            assert!(frame[21 + ledger.len()..21 + len]
                .iter()
                .all(|b| *b == b' '));
            assert_eq!(&frame[21 + len..], b"\0\0\0\0\x06\0\0\0report");
            if ledger.is_empty() {
                assert_eq!(len, 0);
            } else {
                assert_eq!((21 + len + 8) % 4, 0);
                assert!(len - ledger.len() < 4);
            }
        }
    }

    #[test]
    fn alignment_never_reduces_the_input_limit() {
        let mut files = Files::default();
        files.update(&vec![0; INPUT_LIMIT - 23 - 8]).unwrap();
        files.end_file("").unwrap();
        assert_eq!(files.frame("code", b"{}").unwrap().len(), INPUT_LIMIT);
    }

    #[test]
    fn release_identity_must_match_before_using_local_metadata() {
        let manifest = b"# Kassiber release manifest v1\n# Version: 1.0.0\n".to_vec();
        assert!(release_pair("2.0.0", manifest.clone(), vec![1]).is_err());
        assert!(release_pair("1.0.0", manifest.clone(), vec![]).is_err());
        let (raw, sig) = release_pair("1.0.0", manifest, vec![1]).unwrap();
        assert!(ledger::verify_release(Digest::from_bytes([7; 32]), &raw, &sig).is_err());
    }
}
