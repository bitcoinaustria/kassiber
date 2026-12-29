//! The `kassiber` binary: the CLI, `kassiber daemon`, the operator broker and
//! the AI provider broker (plan 21, R1; plan 23).
//!
//! It arms the egress gate before anything else, so a test environment
//! that sets `KASSIBER_TEST_NO_EGRESS` on a build without the attempt
//! observer stops with exit code 78 instead of running unguarded.

use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;

use kassiber_cli::{run, Environment, Streams};
use kassiber_net::{Gate, Ledger, Offline};
use kassiber_runtime::store::BookStore;
use kassiber_runtime::BuildInfo;
mod broker;
mod download_update;
mod real_store;
mod verify_report;
mod version;

fn build() -> BuildInfo {
    BuildInfo {
        version: version::current(),
        channel: option_env!("KASSIBER_BUILD_CHANNEL"),
        commit: option_env!("KASSIBER_BUILD_COMMIT"),
    }
}

/// Production always uses the real, fail-closed storage adapter.
#[cfg(not(feature = "test-harness"))]
fn store() -> Arc<dyn BookStore> {
    Arc::new(real_store::RealStore::default())
}

/// Test builds run against the in-memory store when
/// `KASSIBER_RUST_TEST_FAKE_STORE` holds its JSON configuration.
#[cfg(feature = "test-harness")]
fn store() -> Arc<dyn BookStore> {
    use kassiber_runtime::fake::{FakeConfig, FakeStore};
    match std::env::var("KASSIBER_RUST_TEST_FAKE_STORE") {
        Ok(config) => match kassiber_pytext::loads(&config) {
            Ok(config) => Arc::new(FakeStore::new(FakeConfig::from_value(&config))),
            Err(error) => {
                eprintln!("KASSIBER_RUST_TEST_FAKE_STORE is not valid JSON: {error}");
                std::process::exit(78);
            }
        },
        Err(_) => Arc::new(real_store::RealStore::default()),
    }
}

fn main() -> ExitCode {
    // Arm the process-wide attempt observer before dispatch. Service clients
    // supply their own fresh offline preference reader and exact-action grant.
    let _gate = Gate::new(|| Offline::Unavailable, Ledger::process());
    // Worker entry points run before SQLite and book initialization.
    let mut args = std::env::args_os().skip(1);
    if let (Some(flag), None) = (args.next(), args.next()) {
        if flag == "--download-update-worker" {
            return download_update::serve();
        }
        if flag == "--verify-report-worker" {
            return verify_report::serve();
        }
        if flag == kassiber_wallets::public_reader::WORKER_FLAG {
            return kassiber_wallets::public_reader::serve_wallet_reader();
        }
        if flag == kassiber_extensions::worker::FLAG {
            return kassiber_extensions::worker::serve();
        }
        if flag == "--node-session" || flag == "--node-login" {
            return if kassiber_node::serve(flag == "--node-login") {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    }
    // Test builds only: a recorded session's SQLite seed (no-op otherwise).
    kassiber_store::seed_test_prng();
    // Test builds only: a recorded session's version, refused before any
    // work when malformed (the package version otherwise).
    version::current();
    // SQLite's one-time initialization, finished here before the broker,
    // daemon or job threads open their first connections (SQLCipher's
    // `sqlcipher_export` is registered at the end of it).
    kassiber_store::initialize();
    // BIP329 label matching reads the derived ownership index, which lives
    // above the metadata service it serves.
    kassiber_wallets::identify::register_bip329_ownership();
    // Book opens migrate legacy custody reviews through the custody layer,
    // which lives above the store that runs the compatibility pass.
    kassiber_transfers::legacy_migration::install();
    kassiber_backup::checkpoint::install_upgrade_protection();

    let mut argv = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(argument) => argv.push(argument),
            Err(_) => {
                // Python would carry undecodable bytes as surrogate escapes;
                // a path or name the port cannot represent is refused.
                eprintln!("kassiber: error: command-line arguments must be valid UTF-8");
                return ExitCode::from(2);
            }
        }
    }
    if argv == ["--operator-broker-server"] {
        return ExitCode::from(u8::try_from(broker::serve(build())).unwrap_or(1));
    }
    // The AI provider broker (plan 23), which the daemon starts per CLI-provider
    // request, and the MCP server a provider CLI starts for Kassiber's tools.
    if argv == ["--provider-broker"] {
        return ExitCode::from(u8::try_from(kassiber_provider_broker::serve()).unwrap_or(1));
    }
    if let [flag, socket, manifest] = argv.as_slice() {
        if flag == "--provider-broker-mcp" {
            let code = kassiber_provider_broker::serve_mcp(socket, manifest);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
    }
    let stdin = std::io::stdin();
    let streams = Streams {
        stdin_is_tty: stdin.is_terminal(),
        stdin: Box::new(stdin),
        stdout_is_tty: std::io::stdout().is_terminal(),
        stdout: Box::new(std::io::stdout()),
        stderr_is_tty: std::io::stderr().is_terminal(),
        stderr: Box::new(std::io::stderr()),
    };
    let code = run(
        &argv,
        &Environment::from_process(),
        store(),
        build(),
        streams,
    );
    ExitCode::from(exit_status(code))
}

/// `sys.exit(code)`: POSIX keeps the low byte, so a brokered child killed
/// by signal 9 that still printed its envelope exits 247 here as in Python.
fn exit_status(code: i32) -> u8 {
    if cfg!(unix) {
        (code & 0xff) as u8
    } else {
        u8::try_from(code).unwrap_or(1)
    }
}
