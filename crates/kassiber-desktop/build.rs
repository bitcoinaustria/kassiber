#[path = "../reports/build_commit.rs"]
mod build_commit;

fn main() {
    // The UI overflows Windows' default 1 MiB before the first frame (#1009).
    // Windows commits memory only as the stack grows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let stack = 8 * 1024 * 1024;
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:{stack}"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,{stack}"),
            _ => {}
        }
    }

    build_commit::stamp();
}
