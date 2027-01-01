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

#[cfg(feature = "prove")]
use kassiber_proof::program::Loaded;
use kassiber_proof::{
    verify::{Schedules, Verifier},
    Result,
};

const LIMIT: u64 = 128 * 1024 * 1024;

/// Run before starting worker threads or reading the private input pipe.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn disable_core_dumps() -> rustix::io::Result<()> {
    use rustix::process::{self, Resource, Rlimit};
    process::setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    // Linux ignores RLIMIT_CORE when piping a dump to a collector.
    #[cfg(target_os = "linux")]
    process::set_dumpable_behavior(process::DumpableBehavior::NotDumpable)?;
    Ok(())
}

fn input() -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|_| "no input")?;
    Ok(bytes)
}

fn read_fields<const N: usize>(mut input: impl Read, left: &mut u64) -> Result<[Vec<u8>; N]> {
    let mut fields = Vec::with_capacity(N);
    for _ in 0..N {
        let mut length = [0; 4];
        input.read_exact(&mut length).map_err(|_| "damaged input")?;
        let length = u64::from(u32::from_le_bytes(length));
        *left = left.checked_sub(length).ok_or("damaged input")?;
        let mut field = Vec::new();
        let read = input.by_ref().take(length).read_to_end(&mut field);
        if read.map_err(|_| "damaged input")? as u64 != length {
            return Err("damaged input".into());
        }
        fields.push(field);
    }
    fields.try_into().map_err(|_| "damaged input".into())
}

#[test]
fn early_program_name_counts_against_the_same_pipe_limit() {
    let mut pipe = &b"\x06\0\0\0report\x01\0\0\0a\x02\0\0\0bc"[..];
    let mut left = 8;
    let [name] = read_fields(&mut pipe, &mut left).unwrap();
    assert_eq!(name, b"report");
    let rest = pipe;
    assert!(read_fields::<2>(&mut pipe, &mut left).is_err());
    assert_eq!(pipe, b"bc");
    let mut left = 3;
    let [public, private] = read_fields(rest, &mut left).unwrap();
    assert_eq!((public, private, left), (b"a".to_vec(), b"bc".to_vec(), 0));
    left = 3;
    assert!(read_fields::<2>(&rest[..rest.len() - 1], &mut left).is_err());
}

/// Kassiber keeps the pipe open until it has the answer. Start watching for
/// disconnect only after reading all frames, so the watcher cannot steal input.
fn fields<const N: usize>(mut left: u64) -> Result<[Vec<u8>; N]> {
    let fields = read_fields(std::io::stdin().lock(), &mut left)?;
    #[cfg(not(target_family = "wasm"))]
    thread::spawn(|| {
        let _ = std::io::stdin().lock().read(&mut [0]);
        std::process::exit(1);
    });
    Ok(fields)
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

/// Only an export's own checker preloads a program. Recipients can also
/// check approved programs from other releases and always use the supplied ELF.
fn check(prepared: Option<(Verifier, &[u8])>) -> Result<()> {
    let [name, elf, public, output, proof] = fields(LIMIT)?;
    let name = String::from_utf8(name).map_err(|_| "damaged input")?;
    let vm = match prepared {
        Some((vm, expected)) if name == vm.name() && elf == expected => vm,
        Some(_) => return Err("wrong proof program".into()),
        None => Verifier::from_elf(&name, &elf)?,
    };
    vm.check(&schedules()?, &public, &output, &proof)?;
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
        Verifier::from_elf(name, elf)?.check(&schedules()?, public, output, proof)
    })?;
    claims["file"] = file.into();
    answer(format!("{claims}\n").as_bytes())
}

#[cfg(feature = "prove")]
fn built_in(name: &str) -> Result<&'static [u8]> {
    kassiber_proof::PROGRAMS
        .into_iter()
        .find(|(known, elf)| *known == name && !elf.is_empty())
        .map(|(_, elf)| elf)
        .ok_or_else(|| "this build has no proof programs".into())
}

#[cfg(feature = "prove")]
fn prove() -> Result<()> {
    // The parent can send the public program name before rendering. Keep
    // the same aggregate input limit and the same three frames on the wire.
    let mut left = LIMIT;
    let [name] = read_fields(std::io::stdin().lock(), &mut left)?;
    let name = String::from_utf8(name).map_err(|_| "damaged input")?;
    let elf = built_in(&name)?;
    let loaded = Loaded::new(&name, elf)?;
    let [public, private] = fields(left)?;
    let proved = loaded.prove_once(&schedules()?, &public, &private)?;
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
        ["check"] => check(None),
        #[cfg(feature = "prove")]
        ["check-report"] => {
            let elf = built_in("report")?;
            let verifier = Verifier::from_elf("report", elf)?;
            check(Some((verifier, elf)))
        }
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
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if disable_core_dumps().is_err() {
        eprintln!(
            "kassiber-proof: {}",
            kassiber_verify::helper::DUMP_PROTECTION_FAILED
        );
        return ExitCode::FAILURE;
    }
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

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[test]
fn helper_disables_core_dumps() {
    use rustix::process::{self, Resource};
    // Lowering a hard limit is irreversible. Isolate it from other tests.
    const CHILD: &str = "KASSIBER_TEST_CORE_LIMIT";
    if env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(env::current_exe().unwrap())
            .args(["--exact", "helper_disables_core_dumps"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    disable_core_dumps().unwrap();
    let limit = process::getrlimit(Resource::Core);
    assert_eq!((limit.current, limit.maximum), (Some(0), Some(0)));
    #[cfg(target_os = "linux")]
    assert_eq!(
        process::dumpable_behavior().unwrap(),
        process::DumpableBehavior::NotDumpable
    );
}
