#[path = "../reports/build_commit.rs"]
mod build_commit;

fn main() {
    // Windows gives the main thread a 1 MB stack, where macOS and Linux give 8 MB, and the app
    // runs its whole UI there: opening the window, layout, and every event. Link the same 8 MB
    // so Windows doesn't run on an eighth of the stack the other platforms are tested with
    // (#1009: the app overflowed it before the first frame). Only the binary's reserved size
    // changes; the memory is committed as the stack grows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon();
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:8388608"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608"),
            _ => {}
        }
    }

    build_commit::stamp();
}

// Use the SDK resource compiler on Windows and LLVM's equivalent for cross builds.
fn windows_icon() {
    use std::{env, path::PathBuf, process::Command};
    println!("cargo:rerun-if-changed=packaging/icons/icon.ico");
    println!("cargo:rerun-if-env-changed=RC");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("kassiber.rc");
    std::fs::write(&rc, "1 ICON \"packaging/icons/icon.ico\"\n").unwrap();
    let gnu = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu");
    let dest = out.join(if gnu { "icon.o" } else { "icon.res" });
    let tool = env::var_os("RC").map(PathBuf::from).unwrap_or_else(|| {
        if gnu {
            return "windres".into();
        }
        if !cfg!(windows) {
            return "llvm-rc".into();
        }
        // Cargo can locate MSVC even outside a Developer Command Prompt.
        let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
            .join("Windows Kits/10/bin");
        std::fs::read_dir(kits)
            .into_iter()
            .flatten()
            .flatten()
            .map(|d| d.path().join("x64/rc.exe"))
            .filter(|p| p.is_file())
            .max()
            .unwrap_or_else(|| "rc.exe".into())
    });
    let mut compiler = Command::new(tool);
    if gnu {
        compiler.arg(&rc).args(["-O", "coff", "-o"]).arg(&dest);
    } else {
        compiler.arg("/fo").arg(&dest).arg(&rc);
    }
    let result = compiler
        .status()
        .expect("Windows resource compiler (set RC or install the Windows SDK)");
    assert!(result.success(), "embedding Kassiber icon failed");
    println!("cargo:rustc-link-arg-bins={}", dest.display());
}
