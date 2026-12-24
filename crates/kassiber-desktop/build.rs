#[path = "../reports/build_commit.rs"]
mod build_commit;

fn main() {
    // The UI overflows Windows' default 1 MiB before the first frame (#1009).
    // RISC Zero's C++ workers inherit this reserve when proving a confirmation
    // in the desktop process. Windows commits memory only as the stack grows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let stack = if cfg!(feature = "ledger-proof") {
            16 * 1024 * 1024
        } else {
            8 * 1024 * 1024
        };
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:{stack}"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,{stack}"),
            _ => {}
        }
    }

    build_commit::stamp();
}
