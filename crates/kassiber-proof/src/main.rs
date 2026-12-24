//! `kassiber-proof` makes and checks proofs. Input and output are pipes: a
//! list of fields, each after its length as four little-endian bytes. Nothing
//! private reaches a file, an argument or an error text.
use std::{
    env,
    io::{Read, Write},
    panic,
    path::Path,
    process::ExitCode,
};
#[cfg(not(target_family = "wasm"))]
use std::{fs, thread};

use kassiber_proof::{program::Loaded, verify::Schedules, Result};

const LIMIT: u64 = 32 * 1024 * 1024;

fn input() -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|_| "no input")?;
    Ok(bytes)
}

fn fields<const N: usize>() -> Result<[Vec<u8>; N]> {
    let bytes = input()?;
    let mut rest = &bytes[..];
    let mut fields = Vec::with_capacity(N);
    for _ in 0..N {
        let (length, tail) = rest.split_at_checked(4).ok_or("damaged input")?;
        let length = u32::from_le_bytes([length[0], length[1], length[2], length[3]]) as usize;
        let (field, tail) = tail.split_at_checked(length).ok_or("damaged input")?;
        fields.push(field.to_vec());
        rest = tail;
    }
    fields
        .try_into()
        .ok()
        .filter(|_| rest.is_empty())
        .ok_or_else(|| "damaged input".into())
}

/// The tables of this proof version, built into the program.
fn schedules() -> Result<Schedules> {
    // A browser hands them over as files of its own.
    #[cfg(target_family = "wasm")]
    return Schedules::open(Path::new("/tables"));
    #[cfg(not(target_family = "wasm"))]
    {
        let folder = tempfile::tempdir().map_err(|_| "no temporary folder")?;
        for (name, bytes) in kassiber_proof::TABLES {
            fs::write(folder.path().join(name), bytes).map_err(|_| "no temporary folder")?;
        }
        Schedules::open(folder.path())
    }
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

/// Checks a whole file: a PDF that carries a proof, or a proof on its own.
fn verify() -> Result<()> {
    use kassiber_verify::{carried, proof::Proof};
    let bytes = input()?;
    let (proof, file) = if bytes.starts_with(b"%PDF-") {
        (carried::open_pdf(&bytes)?.1, true)
    } else {
        (Proof::parse(&bytes)?, false)
    };
    let tables = schedules()?;
    let mut claims = proof.verify(|name, elf, public, output, proof| {
        tables.check(&Loaded::new(name, elf)?, public, output, proof)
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
        #[cfg(feature = "prove")]
        ["prove"] => prove(),
        #[cfg(feature = "prove")]
        ["programs"] => programs(),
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
