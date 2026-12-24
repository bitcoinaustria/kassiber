//! Builds the proof programs in. Without `KASSIBER_PROOF_PROGRAMS`, the
//! folder `guests/build.sh` wrote, the result can only check.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=KASSIBER_PROOF_PROGRAMS");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let folder = env::var_os("KASSIBER_PROOF_PROGRAMS").map(PathBuf::from);
    for name in ["report", "funds", "owned"] {
        let file = format!("{name}.elf");
        let bytes = folder.as_ref().map_or_else(Vec::new, |folder| {
            let path = folder.join(&file);
            println!("cargo:rerun-if-changed={}", path.display());
            fs::read(path).expect("read a proof program")
        });
        fs::write(out.join(file), bytes).expect("copy a proof program");
    }
}
