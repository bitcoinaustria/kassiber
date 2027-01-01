//! Runs the `kassiber-proof` program that comes with Kassiber. The proof
//! system stays in that process: it can be stopped at any time, and its
//! memory is gone when it ends. Input and output are pipes, never files. The
//! input pipe stays open for as long as this process waits, so the program
//! also ends when Kassiber does.
use crate::proof::{Proof, Statement, PROGRAMS, SIGNATURE};
use serde_json::Value;
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
const NAME: &str = if cfg!(windows) {
    "kassiber-proof.exe"
} else {
    "kassiber-proof"
};
pub const MISSING: &str = "This build of Kassiber cannot make or check proofs";
pub const STOPPED: &str = "The proof was stopped";
pub const DUMP_PROTECTION_FAILED: &str = "Could not disable core dumps for the proof helper";
/// What the proof program answers, some seconds after the start, when a run
/// has more steps than the largest proof. That depends on the entries and on
/// the country's rules, so nobody can tell from their number alone.
pub const TOO_LARGE: &str = "too much data for one proof";
const SILENT: &str = "The proof program did not answer";
const CRASHED: &str = "The proof program stopped unexpectedly. It may need more memory.";

/// Whether `reason` says nothing about the proof itself: the check never came
/// to an end on this computer.
pub fn unfinished(reason: &str) -> bool {
    [
        MISSING,
        SILENT,
        CRASHED,
        DUMP_PROTECTION_FAILED,
        "no temporary folder",
        "no thread",
    ]
    .contains(&reason)
}

/// The program beside this executable, or beside the command-line tool a
/// desktop package carries.
pub fn find() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("KASSIBER_PROOF_BIN") {
        return Some(PathBuf::from(path)).filter(|path| path.is_file());
    }
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    let here = exe.parent()?;
    [
        here.to_path_buf(),
        // Linux packages: /usr/bin/kassiber-ui and /usr/lib/Kassiber/binaries.
        here.join("../lib/Kassiber/binaries"),
        // macOS: Contents/MacOS and Contents/Resources.
        here.join("../Resources/binaries/kassiber-cli"),
        // Windows: the installed app, and its copy for the command line.
        here.join("binaries"),
        here.join("../binaries"),
    ]
    .into_iter()
    .map(|folder| folder.join(NAME))
    .find(|path| path.is_file())
}

fn frame(out: &mut Vec<u8>, part: &[u8]) -> Result<()> {
    let length = u32::try_from(part.len()).map_err(|_| TOO_LARGE)?;
    out.extend(length.to_le_bytes());
    out.extend(part);
    Ok(())
}

fn frames<const N: usize>(mut bytes: &[u8]) -> Option<[Vec<u8>; N]> {
    let mut parts = Vec::with_capacity(N);
    for _ in 0..N {
        let (length, rest) = bytes.split_at_checked(4)?;
        let length = u32::from_le_bytes(length.try_into().ok()?) as usize;
        let (part, rest) = rest.split_at_checked(length)?;
        parts.push(part.to_vec());
        bytes = rest;
    }
    parts.try_into().ok().filter(|_| bytes.is_empty())
}

/// Ends the program with this value, whatever path is taken.
struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(program: &Path, task: &str) -> Result<Running> {
    let mut command = Command::new(program);
    command
        .arg(task)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in ["TMPDIR", "TEMP", "TMP", "SystemRoot"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    command.spawn().map(Running).map_err(|_| MISSING.into())
}

fn finish(mut child: Running, input: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    if stop() {
        return Err(STOPPED.into());
    }
    let lost = || SILENT.to_string();
    let mut stdin = child.0.stdin.take().ok_or_else(lost)?;
    let stdout = child.0.stdout.take().ok_or_else(lost)?;
    let stderr = child.0.stderr.take().ok_or_else(lost)?;
    // A program that stops early closes its input. Its answer says why. The
    // thread hands the open pipe back instead of closing it.
    let writer = thread::spawn(move || {
        let _ = stdin.write_all(&input);
        stdin
    });
    let collect = |pipe: Box<dyn Read + Send>, limit: u64| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.take(limit).read_to_end(&mut bytes);
            bytes
        })
    };
    let answer = collect(Box::new(stdout), 24 * 1024 * 1024);
    let reason = collect(Box::new(stderr), 4096);
    let status = loop {
        if stop() {
            return Err(STOPPED.into());
        }
        if let Some(status) = child.0.try_wait().map_err(|_| lost())? {
            break status;
        }
        thread::sleep(Duration::from_millis(20));
    };
    drop(writer.join());
    let answer = answer.join().map_err(|_| lost())?;
    if status.success() {
        return Ok(answer);
    }
    // The last line is the program's own short sentence. It never repeats
    // private input.
    let reason = reason.join().unwrap_or_default();
    let reason = String::from_utf8_lossy(&reason);
    let line = reason.lines().last().unwrap_or_default();
    Err(match line.strip_prefix("kassiber-proof: ") {
        Some(reason) => reason.to_string(),
        None => CRASHED.into(),
    })
}

/// Checks a proof and returns its claims.
pub fn verify(proof: &Proof) -> Result<Value> {
    let program = find().ok_or(MISSING)?;
    check(&program, proof, &|| false, None)
}

fn check(
    program: &Path,
    proof: &Proof,
    stop: &dyn Fn() -> bool,
    prepared: Option<Running>,
) -> Result<Value> {
    proof.verify(
        |name: &str, code: &[u8], public: &[u8], output: &[u8], proof: &[u8]| {
            let mut input = Vec::new();
            for part in [name.as_bytes(), code, public, output, proof] {
                frame(&mut input, part)?;
            }
            if stop() {
                return Err(STOPPED.into());
            }
            let checker = match prepared {
                Some(running) => running,
                None => start(program, "check")?,
            };
            match finish(checker, input, stop)?.as_slice() {
                b"valid\n" => Ok(()),
                _ => Err("the proof is not valid".into()),
            }
        },
    )
}

/// One export owns its prover. Dropping it before sending the ledger stops
/// and reaps it, including on a render error or a failed readiness check.
pub struct Prover {
    program: PathBuf,
    child: Running,
    name: &'static str,
}

impl Prover {
    /// Begin loading only the built-in report program while the file renders.
    pub fn report() -> Result<Self> {
        Self::new("report")
    }

    fn new(name: &'static str) -> Result<Self> {
        let program = find().ok_or(MISSING)?;
        let mut child = start(&program, "prove")?;
        let mut header = Vec::new();
        frame(&mut header, name.as_bytes())?;
        // A closed pipe can mean the child refused to run (e.g. dump
        // protection failed). Collect its error without sending a ledger.
        if let Err(error) = child.0.stdin.as_mut().ok_or(SILENT)?.write_all(&header) {
            if error.kind() == std::io::ErrorKind::BrokenPipe {
                finish(child, vec![], &|| false)?;
            }
            return Err(SILENT.into());
        }
        Ok(Self {
            program,
            child,
            name,
        })
    }

    pub fn prove(
        self,
        statement: Statement,
        private: &[u8],
        stop: &dyn Fn() -> bool,
    ) -> Result<Proof> {
        if stop() {
            return Err(STOPPED.into());
        }
        if self.name != statement.program() {
            return Err("wrong proof program".into());
        }
        let mut input = Vec::new();
        frame(&mut input, &statement.input()?)?;
        frame(&mut input, private)?;
        // The independent checker can prepare the public program during
        // proving. Nothing goes into its pipe until Proof::verify has
        // approved the returned program and checked the claims.
        let checker = (self.name == "report")
            .then(|| start(&self.program, "check-report"))
            .transpose()?;
        let answer = finish(self.child, input, stop)?;
        let [code, output, bytes] = frames(&answer).ok_or(SILENT)?;
        let proof = Proof {
            statement,
            program: code,
            programs: PROGRAMS.into(),
            signature: SIGNATURE.to_vec(),
            output,
            proof: bytes,
        };
        check(&self.program, &proof, stop, checker)?;
        Ok(proof)
    }
}

/// Makes a proof and checks it when there was no earlier preparation.
pub fn prove(statement: Statement, private: &[u8], stop: &dyn Fn() -> bool) -> Result<Proof> {
    if stop() {
        return Err(STOPPED.into());
    }
    Prover::new(statement.program())?.prove(statement, private, stop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_also_stops_the_self_check_before_launch() {
        let proof = Proof::parse(include_bytes!(
            "../../kassiber-proof/tests/data/funds-2026-12-25.proof"
        ))
        .unwrap();
        let missing = Path::new("");
        assert_eq!(check(missing, &proof, &|| true, None).unwrap_err(), STOPPED);
        assert_eq!(
            check(missing, &proof, &|| false, None).unwrap_err(),
            MISSING
        );
    }
}
