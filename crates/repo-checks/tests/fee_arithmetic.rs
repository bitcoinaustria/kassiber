//! One definition of principal, fee, wallet movement, and priced quantity:
//! product sources must use `kassiber_pydecimal::RowAmounts` or the shared
//! SQL builders in `crates/pydecimal/src/amounts.rs` instead of writing
//! ad-hoc arithmetic on `amount_includes_fee`.

use std::fs;
use std::path::{Path, PathBuf};

use kassiber_repo_checks::root;

/// Paths exempted from the check:
/// - `crates/pydecimal/src/amounts.rs` is the one shared definition.
/// - `file_import`, `inbox`, and `kassiber-desktop/src/wallets/add` are outside
///   the current consolidation pass (tracked separately).
/// - `semantics.rs` holds one-time migrations of existing books, which keep the
///   rule they shipped with.
const ALLOWED_PREFIXES: &[&str] = &[
    "crates/pydecimal/src/amounts.rs",
    "crates/store/src/semantics.rs",
    "crates/wallets/src/file_import.rs",
    "crates/wallets/src/file_import/",
    "crates/wallets/src/inbox/",
    "crates/kassiber-desktop/src/wallets/add/",
];

fn product_sources(dir: &Path, out: &mut Vec<PathBuf>) {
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

fn is_allowed(rel: &str) -> bool {
    ALLOWED_PREFIXES
        .iter()
        .any(|prefix| rel == *prefix || rel.starts_with(prefix))
}

/// Returns true if a short code window around `amount_includes_fee` performs
/// ad-hoc principal or wallet-debit arithmetic rather than delegating to
/// `RowAmounts` / the shared SQL helpers.
fn looks_like_fee_arithmetic(window: &str) -> bool {
    // Delegation to the shared definition is always fine.
    if window.contains("RowAmounts::from_row")
        || window.contains("principal_msat_sql")
        || window.contains("wallet_debit_msat_sql")
        || window.contains("wallet_delta_msat_sql")
        || window.contains("priced_msat_sql")
    {
        return false;
    }
    let lower = window.to_ascii_lowercase();
    // SQL CASE expressions computing principal or debit directly on the flag.
    let sql_case = lower.contains("case when")
        && (lower.contains("then 0 else")
            || lower.contains("then t.fee else")
            || lower.contains("then fee else")
            || lower.contains("amount -")
            || lower.contains("amount-")
            || lower.contains("-amount"));
    // Rust branches subtracting or adding `fee` based on `amount_includes_fee`.
    let rust_arith = lower.contains("amount - fee")
        || lower.contains("amount - &fee")
        || lower.contains("&amount - &fee")
        || lower.contains("amount -= fee")
        || lower.contains("amount -= &fee")
        || lower.contains("principal -= ")
        || lower.contains("observed - fee")
        || lower.contains("result -= amount")
        || lower.contains("amount + fee")
        || lower.contains("-amount - fee")
        || lower.contains(" - if included {");
    sql_case || rust_arith
}

#[test]
fn product_sources_use_shared_fee_decomposition() {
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
        let rel = source
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if is_allowed(&rel) {
            continue;
        }
        let text = fs::read_to_string(source).expect("read source");
        let lines: Vec<&str> = text.lines().collect();
        let prod_end = lines
            .iter()
            .position(|l| l.trim() == "#[cfg(test)]")
            .unwrap_or(lines.len());
        let prod = &lines[..prod_end];
        for (idx, line) in prod.iter().enumerate() {
            if !line.contains("amount_includes_fee") {
                continue;
            }
            let start = idx.saturating_sub(2);
            let end = (idx + 6).min(prod.len());
            let window = prod[start..end].join("\n");
            if looks_like_fee_arithmetic(&window) {
                hits.push(format!("{rel}:{}: {}", idx + 1, line.trim()));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "Use kassiber_pydecimal::RowAmounts or *_msat_sql instead of ad-hoc arithmetic on amount_includes_fee:\n{}",
        hits.join("\n")
    );
}

#[test]
fn fee_arithmetic_detector_catches_adhoc_rust_and_sql() {
    assert!(looks_like_fee_arithmetic(
        "if direction == \"outbound\" && truth(&row[\"amount_includes_fee\"]) { amount - fee }"
    ));
    assert!(looks_like_fee_arithmetic(
        "CASE WHEN direction = 'outbound' AND COALESCE(amount_includes_fee, 0) != 0 THEN amount - fee ELSE amount END"
    ));
    assert!(looks_like_fee_arithmetic(
        "CASE WHEN direction = 'outbound' THEN -amount - CASE WHEN COALESCE(amount_includes_fee, 0) != 0 THEN 0 ELSE fee END ELSE amount END"
    ));
    assert!(!looks_like_fee_arithmetic(
        "RowAmounts::from_row(&dir, amount, fee, truth(&row[\"amount_includes_fee\"]))"
    ));
}
