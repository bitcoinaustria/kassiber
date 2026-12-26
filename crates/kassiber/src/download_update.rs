//! One desktop request over a private pipe, before book initialization.
//! No URL, credentials, destination path or install command in the protocol.
use kassiber_release::download::{download, Failure, Progress};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Write};
use std::process::ExitCode;

fn run() -> Result<(), Failure> {
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .take(1024)
        .read_line(&mut line)
        .map_err(|_| Failure::Offer)?;
    if !line.ends_with('\n') {
        return Err(Failure::Offer);
    }
    let [version, artifact]: [String; 2] =
        serde_json::from_str(&line).map_err(|_| Failure::Offer)?;
    // The parent holds the writer until the worker exits. A closed pipe
    // (including desktop exit) ends the transfer even during a blocked read.
    std::thread::spawn(|| {
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(1);
    });
    let send =
        |value: Value| writeln!(std::io::stdout().lock(), "{value}").map_err(|_| Failure::Storage);
    let stage = std::env::var_os("KASSIBER_DOWNLOAD_STAGING")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(Failure::Storage)?;
    let hash = download(
        &kassiber_paths::Context::from_env().map_err(|_| Failure::Storage)?,
        crate::version::current(),
        &version,
        &artifact,
        &stage,
        |event| {
            send(match event {
                Progress::Bytes(received, total) => json!({"received": received, "total": total}),
                Progress::Verifying => json!({"verifying": true}),
            })
        },
    )?;
    send(json!({"sha256":hash}))
}

pub fn serve() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            let code = match reason {
                Failure::Offer => "offer",
                Failure::Storage => "storage",
                Failure::Network => "network",
                Failure::Mismatch => "mismatch",
                Failure::Offline => "offline",
            };
            let _ = writeln!(std::io::stdout().lock(), "{}", json!({"error":code}));
            ExitCode::FAILURE
        }
    }
}
