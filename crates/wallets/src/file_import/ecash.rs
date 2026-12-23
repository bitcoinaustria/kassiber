//! A Cashu token is money: whoever reads it can spend it. Kassiber is
//! watch-only, so no token may reach the book, and an import keeps each row
//! as evidence.
use sha2::{Digest, Sha256};
use std::fmt::Write;

/// The serialized token formats, V3 and V4 (NUT-00), are this and a version.
const PREFIX: &str = "cashu";
const VERSIONS: [char; 2] = ['A', 'B'];
/// Shorter runs are words or labels; the smallest real token is far longer.
const MIN_BODY: usize = 24;

/// `text` with each token replaced by a fingerprint of it, or `None` when it
/// holds none. The same token always gives the same fingerprint, so importing
/// a file again still finds its rows.
pub(super) fn without_tokens(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    let mut found = false;
    while let Some(start) = rest.find(PREFIX) {
        let (before, token) = rest.split_at(start);
        out.push_str(before);
        let body = token[PREFIX.len()..]
            .strip_prefix(VERSIONS)
            .map_or(0, |body| {
                body.bytes()
                    .take_while(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'=' | b'+' | b'/')
                    })
                    .count()
            });
        if body < MIN_BODY {
            out.push_str(PREFIX);
            rest = &token[PREFIX.len()..];
            continue;
        }
        let (token, after) = token.split_at(PREFIX.len() + 1 + body);
        found = true;
        out.push_str("ecash-token-removed:");
        for byte in &Sha256::digest(token.as_bytes())[..8] {
            let _ = write!(out, "{byte:02x}");
        }
        rest = after;
    }
    out.push_str(rest);
    found.then_some(out)
}

/// [`without_tokens`] for stored JSON, whose text may spell a token with
/// `\u` escapes. It is rewritten only when it holds one.
pub(super) fn json_without_tokens(raw: &str) -> Option<String> {
    let plain = raw
        .contains("\\u")
        .then(|| kassiber_pytext::loads(raw).ok())
        .flatten()
        .and_then(|value| super::generic_json::dump(&value).ok());
    plain
        .and_then(|plain| without_tokens(&plain))
        .or_else(|| without_tokens(raw))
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
        // Escapes hide nothing from the stored evidence, and no token means no rewrite.
        let escaped = format!(r#"[{{"x": "\u0063ashu\u0042{}"}}]"#, "o".repeat(60));
        let safe = json_without_tokens(&escaped).unwrap();
        assert!(
            safe.contains("ecash-token-removed:") && !safe.contains("oooo"),
            "{safe}"
        );
        assert_eq!(json_without_tokens(r#"["\u0063ashuApp"]"#), None);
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
