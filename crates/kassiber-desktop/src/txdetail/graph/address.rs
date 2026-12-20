//! Address presentation only. Keep the original string for lookups, selection,
//! the clipboard, QR payloads, exports and every request to the daemon.
use rune::El;
use std::ops::Range;

pub const GROUP: usize = 4;

fn plain(value: &str) -> bool {
    value.len() <= 150 && value.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// For composed labels, accessibility text and hover details. Call only on
/// address fields, never on a key, transaction ID, label or descriptor.
pub fn grouped(value: &str) -> String {
    if !plain(value) {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len() + value.len() / GROUP);
    for (i, c) in value.bytes().enumerate() {
        if i > 0 && i % GROUP == 0 {
            out.push(' ');
        }
        out.push(char::from(c));
    }
    out
}

/// The tail starts on the same boundary as in the full address, including
/// the last short group. Only for compact tables that also reveal the full value.
pub fn short(value: &str) -> String {
    if !plain(value) || value.len() <= GROUP * 6 {
        return grouped(value);
    }
    let tail = (value.len() / GROUP - 2) * GROUP;
    format!(
        "{}…{}",
        grouped(&value[..3 * GROUP]),
        grouped(&value[tail..])
    )
}

/// Make each extra space part of the following glyph for caret movement.
/// Rune copies the authored bytes on both static text and editable fields.
pub fn spaced(element: El, value: &str) -> El {
    let raw = value.trim();
    if !plain(raw) {
        return element;
    }
    element.replace_ranges(ranges(raw, value.len() - value.trim_start().len()))
}

pub fn text(value: &str) -> El {
    spaced(rune::text(value.to_owned()), value)
}

fn ranges(value: &str, offset: usize) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    (GROUP..value.len())
        .step_by(GROUP)
        .map(move |i| (offset + i..offset + i + 1, format!(" {}", &value[i..i + 1])))
}
