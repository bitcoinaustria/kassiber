//! The standard build stays watch-only. Both builds keep spending keys
//! external. The Pro daemon has one explicitly confirmed Electrum submit
//! path. Test modules may name restricted methods to prove a refusal.

use std::fs;
use std::path::Path;

use kassiber_repo_checks::root;

/// Calls and crates that sign or publish a transaction.
const BROADCAST: &str = "blockchain.transaction.broadcast";
const SUBMIT: &str = "submit_payment";
const SPENDING_MARKERS: [&str; 10] = [
    "sendrawtransaction",
    BROADCAST,
    SUBMIT,
    "broadcast_tx",
    "submitpackage",
    "sign_psbt",
    "SignOptions",
    "finalize_psbt",
    "SwSigner",
    "lwk_signer",
];

// Scope the two reviewed sites to the exact guarded item. A second call,
// a missing feature gate or moving the literal into the generic method
// allowlist all fail, even in the same source file.
fn reviewed_pro_site(path: &Path, text: &str, marker: &str) -> bool {
    let (declaration, end, required) = if path == Path::new("crates/chain/src/electrum.rs")
        && matches!(marker, BROADCAST | SUBMIT)
    {
        (
            "#[cfg(feature = \"pro\")]\n    pub fn submit_payment(mut self, raw: String, deadline: Instant) -> Result<Value> {",
            "\n    }",
            [".authorize(self.backend.request.clone(), self.consent.clone())", "self.batch_chunk(", "(\"blockchain.transaction.broadcast\".into(), json!([raw]))"],
        )
    } else if path == Path::new("crates/wallets/src/draft/signatures.rs") && marker == SUBMIT {
        (
            "#[cfg(feature = \"pro\")]\npub fn broadcast(",
            "\n}",
            [
                "if args[\"confirm\"] != \"SEND\" || !args[\"signed\"].is_null()",
                "args[\"confirmation\"] != commitment(&b, &tx, &review)",
                "client.submit_payment(bitcoin::consensus::encode::serialize_hex(&tx), deadline)?",
            ],
        )
    } else {
        return false;
    };
    let Some((_, rest)) = text.split_once(declaration) else {
        return false;
    };
    let Some((body, _)) = rest.split_once(end) else {
        return false;
    };
    text.matches(marker).count() == 1 && required.iter().all(|s| body.contains(s))
}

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
fn only_the_pro_daemon_can_submit_an_externally_signed_payment() {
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
        let text = fs::read_to_string(source)
            .expect("read source")
            .replace("\r\n", "\n");
        let path = source.strip_prefix(&root).unwrap();
        for marker in SPENDING_MARKERS {
            if text.contains(marker) && !reviewed_pro_site(path, &text, marker) {
                hits.push(format!("{}: {marker}", path.display()));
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
        "Unreviewed signing or transaction submission in product code:\n{}",
        hits.join("\n")
    );
}

#[test]
fn submission_requires_both_pro_gates_and_exactly_one_confirmed_path() {
    for (name, marker, guard) in [
        ("crates/chain/src/electrum.rs", BROADCAST, ".authorize("),
        (
            "crates/wallets/src/draft/signatures.rs",
            SUBMIT,
            "args[\"confirm\"]",
        ),
    ] {
        let path = Path::new(name);
        let source = fs::read_to_string(root().join(path))
            .unwrap()
            .replace("\r\n", "\n");
        assert!(reviewed_pro_site(path, &source, marker));
        assert!(!reviewed_pro_site(Path::new("other.rs"), &source, marker));
        for changed in [
            source.replace("#[cfg(feature = \"pro\")]", ""),
            source.replace(guard, "other"),
            format!("{source}\n{marker}"),
        ] {
            assert!(!reviewed_pro_site(path, &changed, marker));
        }
    }
}
