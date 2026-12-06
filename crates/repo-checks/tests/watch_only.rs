//! The watch-only boundary: product sources hold no spending, signing or
//! broadcasting call. Test modules (`tests.rs`, `tests/`) may name these to
//! prove a refusal; product code may not.

use std::fs;
use std::path::Path;

use kassiber_repo_checks::root;

/// Calls and crates that sign or publish a transaction.
const SPENDING_MARKERS: [&str; 9] = [
    "sendrawtransaction",
    "blockchain.transaction.broadcast",
    "broadcast_tx",
    "submitpackage",
    "sign_psbt",
    "SignOptions",
    "finalize_psbt",
    "SwSigner",
    "lwk_signer",
];

fn product_sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "target" {
                product_sources(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.starts_with("test_") {
            out.push(path);
        }
    }
}

#[test]
fn product_sources_never_sign_or_broadcast() {
    let root = root();
    let mut sources = Vec::new();
    for parent in ["crates", "tax-engine"] {
        for entry in fs::read_dir(root.join(parent))
            .expect("crate dirs")
            .flatten()
        {
            product_sources(&entry.path().join("src"), &mut sources);
        }
    }
    assert!(
        sources.len() > 100,
        "found only {} product sources",
        sources.len()
    );
    let mut hits = Vec::new();
    for source in &sources {
        let text = fs::read_to_string(source).expect("read source");
        for marker in SPENDING_MARKERS {
            if text.contains(marker) {
                hits.push(format!(
                    "{}: {marker}",
                    source.strip_prefix(&root).unwrap().display()
                ));
            }
        }
    }
    for manifest in ["Cargo.lock", "crates/kassiber-desktop/Cargo.lock"] {
        let lock = fs::read_to_string(root.join(manifest)).expect("lockfile");
        if lock.contains("name = \"lwk_signer\"") {
            hits.push(format!("{manifest}: lwk_signer"));
        }
    }
    assert!(
        hits.is_empty(),
        "Kassiber is watch-only: no spending keys, signing or broadcasting in product code:\n{}",
        hits.join("\n")
    );
}
