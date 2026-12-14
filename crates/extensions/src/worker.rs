//! One operation per process. The parent owns capability checks, credentials,
//! storage, hashing and all interpretation of guest replies. Only Wasm bytes
//! and the selected serialized request cross the two anonymous pipes.
use super::{engine, Result, ABI, INVALID, MAX_MODULE, MIB, TRAP};
use kassiber_ipc::process::{ChildCommand, Stdio};
use std::io::{Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub const FLAG: &str = "--extension-worker";
const UNAVAILABLE: &str = "Extension worker failed or isolation is unavailable";
const TIMEOUT: &str = "Extension worker exceeded its deadline";
const MAX_REQUEST: usize = 3 * MIB;
const MAX_REPLY: usize = 2 * MIB;

// No worker-provided diagnostic strings are forwarded to the CLI.
const ERRORS: &[&str] = &[
    ABI,
    INVALID,
    TRAP,
    "Extension start functions are forbidden",
    "Extension imports are forbidden",
    "Extension reply exceeds 2 MiB",
];

/// Internal binary entry point. Empty request means inspection only.
pub fn serve() -> ExitCode {
    if kassiber_ipc::sandbox::restrict_worker().is_err() {
        return ExitCode::FAILURE;
    }
    let mut input = std::io::stdin().lock();
    let mut header = [0; 4];
    if input.read_exact(&mut header).is_err() {
        return ExitCode::FAILURE;
    }
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 || size > MAX_MODULE {
        return ExitCode::FAILURE;
    }
    let mut module = vec![0; size];
    let mut request = Vec::new();
    if input.read_exact(&mut module).is_err()
        || input
            .take(MAX_REQUEST as u64 + 1)
            .read_to_end(&mut request)
            .is_err()
        || request.len() > MAX_REQUEST
    {
        return ExitCode::FAILURE;
    }
    match engine::evaluate(&module, &request) {
        Ok(bytes) => {
            let mut out = std::io::stdout().lock();
            if out.write_all(&bytes).and_then(|_| out.flush()).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => ERRORS
            .iter()
            .position(|m| *m == message)
            .map(|index| ExitCode::from(index as u8 + 10))
            .unwrap_or(ExitCode::FAILURE),
    }
}

// Unit tests of the ABI use hand-assembled modules in the test harness.
// Binary-level tests exercise the production transport and OS restrictions.
#[cfg(test)]
pub(super) fn exchange(module: &[u8], request: &[u8]) -> Result<Vec<u8>> {
    engine::evaluate(module, request)
}

#[cfg(not(test))]
pub(super) use isolated as exchange;

#[cfg_attr(test, allow(dead_code))]
pub(super) fn isolated(module: &[u8], request: &[u8]) -> Result<Vec<u8>> {
    // On Linux execute the running image, even across a package replacement.
    #[cfg(target_os = "linux")]
    let program = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let program = std::env::current_exe().map_err(|_| UNAVAILABLE)?;
    let mut command = ChildCommand::new(&program);
    command
        .arg(FLAG)
        .env_clear()
        .stdio_only()
        .stdin(Stdio::Pipe)
        .stdout(Stdio::Pipe)
        .stderr(Stdio::Null);
    #[cfg(unix)]
    command.current_dir("/");
    #[cfg(windows)]
    command
        .app_container()
        .current_dir(program.parent().ok_or(UNAVAILABLE)?);
    let mut child = command.spawn().map_err(|_| UNAVAILABLE)?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let limit = if request.is_empty() { 65536 } else { MAX_REPLY };
    // Bound the entire exchange, including a stalled write or a guest that
    // produces too much output. Always reap before joining the pipe thread.
    std::thread::scope(|scope| {
        let io =
            std::thread::Builder::new().spawn_scoped(scope, move || -> std::io::Result<Vec<u8>> {
                input.write_all(&(module.len() as u32).to_be_bytes())?;
                input.write_all(module)?;
                input.write_all(request)?;
                drop(input);
                let mut reply = Vec::new();
                output.take(limit as u64 + 1).read_to_end(&mut reply)?;
                Ok(reply)
            });
        let deadline = Instant::now() + Duration::from_secs(15);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if io.is_ok() && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if Instant::now() >= deadline {
                        TIMEOUT
                    } else {
                        UNAVAILABLE
                    });
                }
            }
        };
        let reply = io
            .map_err(|_| UNAVAILABLE)?
            .join()
            .map_err(|_| UNAVAILABLE)?
            .map_err(|_| UNAVAILABLE)?;
        if !status.success() {
            return Err(status
                .code()
                .and_then(|n| usize::try_from(n).ok()?.checked_sub(10))
                .and_then(|i| ERRORS.get(i))
                .copied()
                .unwrap_or(UNAVAILABLE));
        }
        if reply.len() > limit {
            return Err(UNAVAILABLE);
        }
        Ok(reply)
    })
}
