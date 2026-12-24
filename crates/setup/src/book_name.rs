//! Also compiled by the desktop so setup can give feedback before creating a set.

/// See custody's ledger_request/config.rs. Book names become report configuration
/// tokens, where delimiters and percent interpolation have special meaning.
pub fn supported(label: &str) -> bool {
    !label.contains(['\n', '\r', '#', ',', ':', ';', '=', '[', ']', '%'])
}
