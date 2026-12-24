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
        return Ok((vec![], vec![]));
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
    Ok((small(&paths[0], 65536)?, small(&paths[1], 4096)?))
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
    pub fn receipt(self, code: &str, calculation: &[u8], version: &str) -> Result<Vec<u8>> {
        if self.start != self.data.len()
            || calculation.len() + code.len() + 17 > INPUT_LIMIT - self.data.len()
        {
            return Err("incomplete or oversized export proof");
        }
        let mut input = b"KEXPORT1\n".to_vec();
        for field in [code.as_bytes(), calculation] {
            input.extend((field.len() as u32).to_le_bytes());
            input.extend(field);
        }
        input.extend(self.data);
        let (manifest, sig) = release_files(version)?;
        prove(super::EMBEDDED, &input, &manifest, &sig)
    }
}
