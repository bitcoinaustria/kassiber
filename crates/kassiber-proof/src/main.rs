//! `kassiber-proof` makes and checks proofs. Input and output are pipes: a
//! list of fields, each after its length as four little-endian bytes. Nothing
//! private reaches a file, an argument or an error text.
#[cfg(feature = "prove")]
use std::path::Path;
#[cfg(not(target_family = "wasm"))]
use std::thread;
use std::{
    env, fs,
    io::{Read, Write},
    panic,
    process::ExitCode,
};

use kassiber_proof::{program::Loaded, verify::Schedules, Result};

const LIMIT: u64 = 128 * 1024 * 1024;

fn input() -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|_| "no input")?;
    Ok(bytes)
}

/// The fields Kassiber sends. It keeps the pipe open until it has the answer,
/// so the end of the pipe is the end of Kassiber: this program then stops too
/// and no private data stays in memory.
fn fields<const N: usize>() -> Result<[Vec<u8>; N]> {
    let mut input = std::io::stdin().lock();
    let mut left = LIMIT;
    let mut fields = Vec::with_capacity(N);
    for _ in 0..N {
        let mut length = [0; 4];
        input.read_exact(&mut length).map_err(|_| "damaged input")?;
        let length = u64::from(u32::from_le_bytes(length));
        left = left.checked_sub(length).ok_or("damaged input")?;
        let mut field = Vec::new();
        let read = input.by_ref().take(length).read_to_end(&mut field);
        if read.map_err(|_| "damaged input")? as u64 != length {
            return Err("damaged input".into());
        }
        fields.push(field);
    }
    drop(input);
    #[cfg(not(target_family = "wasm"))]
    thread::spawn(|| {
        let _ = std::io::stdin().lock().read(&mut [0]);
        std::process::exit(1);
    });
    fields.try_into().map_err(|_| "damaged input".into())
}

/// The tables of this proof version, built into the program. The proof system
/// reads them from a folder. In a browser that folder is only memory.
fn schedules() -> Result<Schedules> {
    let folder = if cfg!(target_family = "wasm") {
        tempfile::tempdir_in("/tmp")
    } else {
        tempfile::tempdir()
    };
    let folder = folder.map_err(|_| "no temporary folder")?;
    for (name, bytes) in kassiber_proof::TABLES {
        fs::write(folder.path().join(name), bytes).map_err(|_| "no temporary folder")?;
    }
    Schedules::open(folder.path())
}

fn answer(bytes: &[u8]) -> Result<()> {
    let mut out = std::io::stdout();
    out.write_all(bytes)
        .and_then(|()| out.flush())
        .map_err(|_| "no output".into())
}

fn check() -> Result<()> {
    let [name, elf, public, output, proof] = fields()?;
    let name = String::from_utf8(name).map_err(|_| "damaged input")?;
    schedules()?.check(&Loaded::new(&name, &elf)?, &public, &output, &proof)?;
    answer(b"valid\n")
}

/// Checks a whole file: a PDF or a QR image that carries a proof, or a proof
/// on its own. For a PDF without a proof it compares the code inside.
fn verify() -> Result<()> {
    use kassiber_verify::{carried, pdf, proof};
    const CHANGED: &str = "the file was changed";
    let bytes = input()?;
    let mut file = false;
    let proof = if carried::is_export_pdf(&bytes) {
        file = true;
        carried::open_pdf(&bytes)
            .map_err(|error| match error {
                proof::NEWER => proof::NEWER,
                _ => CHANGED,
            })?
            .1
    } else if bytes.starts_with(b"%PDF-") {
        let code = pdf::embedded_code(&bytes).map_err(|_| "the file has no code")?;
        pdf::compare_pdf(&code, &bytes).map_err(|_| CHANGED)?;
        return answer(format!("{{\"code\":\"{code}\"}}\n").as_bytes());
    } else if bytes.starts_with(b"\x89PNG") {
        match &carried::png_proof(&bytes).map_err(|_| CHANGED)?[..] {
            [] => return Err("the file has no proof".into()),
            carried => proof::Proof::parse(carried)?,
        }
    } else {
        proof::Proof::parse(&bytes)?
    };
    let mut claims = proof.verify(|name, elf, public, output, proof| {
        schedules()?.check(&Loaded::new(name, elf)?, public, output, proof)
    })?;
    claims["file"] = file.into();
    answer(format!("{claims}\n").as_bytes())
}

#[cfg(feature = "prove")]
fn prove() -> Result<()> {
    use kassiber_proof::PROGRAMS;
    let [name, public, private] = fields()?;
    let name = String::from_utf8(name).map_err(|_| "damaged input")?;
    let (_, elf) = PROGRAMS
        .iter()
        .find(|(known, elf)| *known == name && !elf.is_empty())
        .ok_or("this build has no proof programs")?;
    let proved = Loaded::new(&name, elf)?.prove(&schedules()?, &public, &private)?;
    let mut out = Vec::new();
    for field in [elf.to_vec(), proved.output, proved.proof] {
        out.extend((field.len() as u32).to_le_bytes());
        out.extend(field);
    }
    answer(&out)
}

/// Prints the signed description of the built-in programs.
#[cfg(feature = "prove")]
fn programs() -> Result<()> {
    answer(kassiber_proof::describe()?.as_bytes())
}

/// Rebuilds the list of known blocks for a new proof version.
#[cfg(feature = "prove")]
fn blocks() -> Result<()> {
    let (list, last) = kassiber_proof::blocks::list(&input()?)?;
    eprintln!("{last}");
    answer(&list)
}

/// `tables FOLDER PLAIN` writes the tables of a new proof version.
#[cfg(feature = "prove")]
fn tables(folder: &str, plain: &str) -> Result<()> {
    let loaded = kassiber_proof::PROGRAMS
        .iter()
        .map(|(name, elf)| Loaded::new(name, elf))
        .collect::<Result<Vec<_>>>()?;
    kassiber_proof::schedules::generate(Path::new(folder), Path::new(plain), &loaded)
}

fn run(args: &[&str]) -> Result<()> {
    match args {
        ["check"] => check(),
        ["verify"] => verify(),
        #[cfg(feature = "browser")]
        ["scan", width, height] => {
            answer(kassiber_proof::browser::scan(width, height, &input()?)?.as_bytes())
        }
        #[cfg(feature = "browser")]
        ["labels", code] => answer(
            kassiber_proof::browser::labels(code)?
                .to_string()
                .as_bytes(),
        ),
        #[cfg(feature = "browser")]
        ["compare", code] => {
            kassiber_proof::browser::compare(code, &mut std::io::stdin().lock())?;
            answer(b"match\n")
        }
        #[cfg(feature = "prove")]
        ["prove"] => prove(),
        #[cfg(feature = "prove")]
        ["programs"] => programs(),
        #[cfg(feature = "prove")]
        ["blocks"] => blocks(),
        #[cfg(feature = "prove")]
        ["tables", folder, plain] => tables(folder, plain),
        _ => Err("expected check, verify or prove".into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // The proof system may stop inside a library with a text of its own.
    panic::set_hook(Box::new(|_| {}));
    #[cfg(target_family = "wasm")]
    let done = run(&args);
    // It also recurses deeper than a default thread allows.
    #[cfg(not(target_family = "wasm"))]
    let done = thread::scope(|scope| {
        thread::Builder::new()
            .stack_size(128 << 20)
            .spawn_scoped(scope, || run(&args))
            .map_err(|_| "no thread".to_string())?
            .join()
            .unwrap_or_else(|_| Err("the proof system stopped".into()))
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("kassiber-proof: {reason}");
            ExitCode::FAILURE
        }
    }
}
