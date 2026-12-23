// The prover never opens a guest selected at runtime by a report or request.
fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=KASSIBER_LEDGER_ELF");
    if let Some(path) = std::env::var_os("KASSIBER_LEDGER_ELF") {
        println!(
            "cargo:rerun-if-changed={}",
            std::path::Path::new(&path).display()
        );
        std::fs::copy(path, out.join("ledger.elf")).expect("copy calculation guest");
    } else {
        // The standalone tool also builds without a prebuilt guest.
        std::fs::write(out.join("ledger.elf"), []).unwrap();
    }
}
