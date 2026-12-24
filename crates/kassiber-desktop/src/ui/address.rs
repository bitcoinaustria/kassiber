//! Address presentation only. Keep the original string for lookups, selection,
//! the clipboard, QR payloads, exports and every request to the daemon.
use crate::wallets::add::libs::address_list::looks_like_bitcoin_address;
use rune::{El, TextEdit};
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

fn separator(c: char) -> bool {
    matches!(c, '\n' | ',' | ';' | '|')
}

/// A pasted list may also hold transaction IDs, keys or notes. Only complete addresses are
/// grouped. A very long list stays plain: this runs on every frame.
pub fn list_ranges(input: &str) -> impl Iterator<Item = (Range<usize>, String)> + '_ {
    let input = if input.len() > 20_000 { "" } else { input };
    input
        .split(|c: char| c.is_whitespace() || separator(c))
        .filter(|token| looks_like_bitcoin_address(token))
        .flat_map(move |token| {
            // The tokens are slices of `input`.
            ranges(token, token.as_ptr() as usize - input.as_ptr() as usize)
        })
}

/// Joins an address that was pasted in groups. The groups must fill a whole entry and form a
/// valid address, so space-separated addresses and other text stay as they are.
pub fn join_groups(edit: &mut TextEdit) {
    if edit.is_composing() {
        return;
    }
    let mut joined = String::with_capacity(edit.text.len());
    for field in edit.text.split_inclusive(separator) {
        let entry = field.trim_end_matches(separator).trim();
        let raw: String = entry.split_whitespace().collect();
        if raw.len() < entry.len() && looks_like_bitcoin_address(&raw) {
            joined.push_str(&field.replacen(entry, &raw, 1));
        } else {
            joined.push_str(field);
        }
    }
    edit.amend_text(joined);
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &str = "1BoatSLRHtKNngkdXEeobR76b53LETtpyT";
    const SEGWIT: &str = "bcrt1qw508d6qejxtdg4y5r3zarvary0c5xw7kygt080";

    #[test]
    fn groups_keep_case_and_align_the_checksum() {
        assert_eq!(
            grouped(LEGACY),
            "1Boa tSLR HtKN ngkd XEeo bR76 b53L ETtp yT"
        );
        assert_eq!(short(LEGACY), "1Boa tSLR HtKN…b53L ETtp yT");
        for other in ["bitcoin:bc1qxxxx", "ab cd", "é☀", "—"] {
            assert_eq!(grouped(other), other);
            assert_eq!(short(other), other);
        }
    }

    #[test]
    fn a_grouped_paste_becomes_the_address_and_other_text_stays() {
        let txid = "ab".repeat(32);
        let rest = format!("{txid};{LEGACY} {SEGWIT}\nBc1q 0011 notvalid");
        let mut edit = TextEdit::new(format!(
            "☀, {}\r\n{}|{rest}",
            grouped(LEGACY),
            grouped(SEGWIT)
        ));
        join_groups(&mut edit);
        assert_eq!(edit.text, format!("☀, {LEGACY}\r\n{SEGWIT}|{rest}"));

        let shown = list_ranges(&edit.text).collect::<Vec<_>>();
        edit.set_replacements(shown);
        assert_eq!(
            edit.display_plain(),
            format!(
                "☀, {}\r\n{}|{txid};{} {}\nBc1q 0011 notvalid",
                grouped(LEGACY),
                grouped(SEGWIT),
                grouped(LEGACY),
                grouped(SEGWIT)
            )
        );
        edit.set_selection(0, edit.text.len());
        assert_eq!(edit.selected(), edit.text);
    }
}
