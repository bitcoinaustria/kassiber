//! Lookups in the generated CPython Unicode tables.

use crate::unicode_tables::{ALPHA, DECIMAL_RUNS, NOT_PRINTABLE, SPACE, UNICODE_VERSION};

/// `chr(point).isalpha()` (letters only, excluding combining marks).
pub fn is_alpha(point: u32) -> bool {
    find(ALPHA, point).is_some()
}

fn find(table: &[(u32, u32)], point: u32) -> Option<(u32, u32)> {
    let index = table.partition_point(|&(_, end)| end < point);
    table
        .get(index)
        .copied()
        .filter(|&(start, _)| start <= point)
}

/// The Unicode version the tables describe (CPython 3.11's `unidata_version`).
pub fn unicode_version() -> &'static str {
    UNICODE_VERSION
}

/// `chr(point).isspace()`.
pub fn is_space(point: u32) -> bool {
    find(SPACE, point).is_some()
}

/// `chr(point).isprintable()`. Surrogates are not printable.
pub fn is_printable(point: u32) -> bool {
    find(NOT_PRINTABLE, point).is_none()
}

/// `unicodedata.decimal(chr(point))`, or `None` for a non-digit.
pub fn decimal_value(point: u32) -> Option<u32> {
    find(DECIMAL_RUNS, point).map(|(start, _)| (point - start) % 10)
}
