#[path = "../reports/build_commit.rs"]
mod build_commit;

fn main() {
    // Direct cargo runs have no .app bundle to supply the camera usage string.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=packaging/macos/Info.plist.in");
        let plist = include_str!("packaging/macos/Info.plist.in");
        let key = "<key>NSCameraUsageDescription</key>";
        let (_, rest) = plist.split_once(key).expect("camera usage description");
        let (value, _) = rest.split_once("</string>").expect("camera usage string");
        let out =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("camera.plist");
        std::fs::write(&out,format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>{key}{value}</string></dict></plist>"#)).unwrap();
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            out.display()
        );
    }
    // Windows gives the main thread a 1 MB stack, where macOS and Linux give 8 MB, and the app
    // runs its whole UI there: opening the window, layout, and every event. Link the same 8 MB
    // so Windows doesn't run on an eighth of the stack the other platforms are tested with
    // (#1009: the app overflowed it before the first frame). Only the binary's reserved size
    // changes; the memory is committed as the stack grows.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:8388608"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608"),
            _ => {}
        }
    }

    build_commit::stamp();
}
