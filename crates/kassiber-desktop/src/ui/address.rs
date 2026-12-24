//! Address presentation only. Keep the original string for lookups, selection,
//! the clipboard, QR payloads, exports and every request to the daemon.
use rune::{El, TextEdit};
use std::ops::Range;

pub mod explorer;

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

fn bitcoin_address(token: &str) -> bool {
    (14..=90).contains(&token.len())
        && plain(token)
        && token
            .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
            .is_ok()
}

/// Mixed input can also contain transaction IDs, keys or other references.
/// Only decorate complete addresses, preserving every separator and offset.
pub fn list_ranges(input: &str) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    input
        .split_inclusive(|c: char| c.is_whitespace() || matches!(c, ',' | ';'))
        .scan(0usize, |pos, part| {
            let start = *pos;
            *pos += part.len();
            Some((
                start,
                part.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';')),
            ))
        })
        .filter(|(_, token)| bitcoin_address(token))
        .flat_map(|(start, token)| ranges(token, start))
}

/// A grouped paste in a list must fill a whole entry and have a valid
/// checksum. Do not join space-separated addresses or rewrite other tokens.
pub fn normalize_list(edit: &mut TextEdit) {
    if edit.is_composing() || !edit.text.contains(' ') {
        return;
    }
    let mut result = String::new();
    let mut copied = 0;
    let mut pos = 0;
    for field in edit.text.split_inclusive(['\n', ',', ';']) {
        let entry = field.trim_end_matches(['\n', ',', ';']);
        if let Some(raw) = ungroup(entry).filter(|v| bitcoin_address(v)) {
            let begin = pos + entry.len() - entry.trim_start().len();
            result.push_str(&edit.text[copied..begin]);
            result.push_str(&raw);
            copied = begin + entry.trim().len();
        }
        pos += field.len();
    }
    if copied > 0 {
        result.push_str(&edit.text[copied..]);
        edit.amend_text(result);
    }
}

/// Undo exactly our display convention on paste. Anything else, including
/// multiple addresses, is left intact for the existing validation to reject.
pub fn ungroup(value: &str) -> Option<String> {
    let v = value.trim();
    if v.len() > 188 || !v.contains(' ') {
        return None;
    }
    let raw = v.replace(' ', "");
    (plain(&raw) && grouped(&raw) == v).then_some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pasted_list_distinguishes_addresses_from_identifiers_and_separate_entries() {
        let v = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
        let other = "ab".repeat(32);
        let formatted = grouped(v);
        let mut edit = TextEdit::new(format!(
            "☀, {formatted}\r\n{other};{v} {v}\nBc1q 0011 notvalid"
        ));
        normalize_list(&mut edit);
        let canonical = format!("☀, {v}\r\n{other};{v} {v}\nBc1q 0011 notvalid");
        assert_eq!(edit.text, canonical);
        let spaces = list_ranges(&edit.text).collect::<Vec<_>>();
        edit.set_replacements(spaces);
        assert_eq!(
            edit.display_plain(),
            format!("☀, {formatted}\r\n{other};{formatted} {formatted}\nBc1q 0011 notvalid")
        );
        edit.set_selection(0, canonical.len());
        assert_eq!(edit.selected(), canonical);
    }
    #[test]
    fn exact_groups_keep_case_and_align_the_checksum() {
        let v = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
        assert_eq!(grouped(v), "1Boa tSLR HtKN ngkd XEeo bR76 b53L ETtp yT");
        assert_eq!(short(v), "1Boa tSLR HtKN…b53L ETtp yT");
        for raw in [
            v,
            "tb1qfm23zk48yz7zwm4jwwry7gvtrzmvj6r8tcc9ux",
            "bc1qwyqt0w69pkfwf0q3js6nth3pjkmrm5u8qmshlq9l5ryylt3uenksnh56u8",
        ] {
            assert_eq!(ungroup(&grouped(raw)).as_deref(), Some(raw));
            assert_eq!(ungroup(raw), None);
        }
        for x in [
            "bitcoin:bc1qxxxx",
            "ab cd",
            "bc1q  1234",
            "abcd\nxyz1",
            "é☀",
            "—",
        ] {
            assert_eq!(ungroup(x), None);
            assert_eq!(short(x), x);
        }
        assert_eq!(ungroup(&format!("{v} {v}")), None);
    }
}
