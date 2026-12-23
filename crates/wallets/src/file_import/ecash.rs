//! A Cashu token is money: whoever reads it can spend it. Kassiber is
//! watch-only, so no token may reach the book. Some exports hold one (Numo
//! writes an ecash withdrawal's token into its activity CSV), and an import
//! keeps each row as evidence.
use sha2::{Digest, Sha256};
use std::fmt::Write;

/// The serialized token formats, V3 and V4 (NUT-00).
const PREFIXES: [&str; 2] = ["cashuA", "cashuB"];
/// Shorter runs are words or labels; the smallest real token is far longer.
const MIN_BODY: usize = 24;

/// `text` with each token replaced by a fingerprint of it, or `None` when it
/// holds none. The same token always gives the same fingerprint, so importing
/// a file again still finds its rows.
pub(super) fn without_tokens(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    let mut found = false;
    while let Some(start) = PREFIXES.iter().filter_map(|p| rest.find(p)).min() {
        let (before, token) = rest.split_at(start);
        out.push_str(before);
        let prefix = PREFIXES[0].len();
        let body = token[prefix..]
            .bytes()
            .take_while(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=' | b'+' | b'/')
            })
            .count();
        let (token, after) = token.split_at(prefix + body);
        if body < MIN_BODY {
            out.push_str(token);
        } else {
            found = true;
            out.push_str("ecash-token-removed:");
            for byte in &Sha256::digest(token.as_bytes())[..8] {
                let _ = write!(out, "{byte:02x}");
            }
        }
        rest = after;
    }
    out.push_str(rest);
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_leave_only_a_stable_fingerprint() {
        let token = |c: char| format!("cashuB{}", c.to_string().repeat(60));
        let (a, b) = (token('o'), token('p'));
        let text = format!(r#"{{"Invoice":"cashu:{a}","note":"{b}, then {a}"}}"#);
        let safe = without_tokens(&text).unwrap();
        assert!(!safe.contains(&a) && !safe.contains(&b), "{safe}");
        assert_eq!(safe.matches("ecash-token-removed:").count(), 3, "{safe}");
        assert_eq!(without_tokens(&text).unwrap(), safe);
        assert_ne!(without_tokens(&a), without_tokens(&b));
        assert!(without_tokens(&format!("cashuA{}", "x-_=".repeat(9))).is_some());
        // Nothing to remove: requests ask for money, they do not hold any.
        for harmless in [
            "",
            "cashuB",
            "cashuApp kiosk",
            "creqApWF0gaNhdGVub3N0cmFheKlucHJvZmlsZQ",
        ] {
            assert_eq!(without_tokens(harmless), None, "{harmless}");
        }
    }
}
