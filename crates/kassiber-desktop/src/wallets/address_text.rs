//! Read-only comparison of Bitcoin addresses during setup and receive.
//! A match says only that the supplied text is identical to the expected address.
use crate::{
    theme::Tk,
    ui::address::{GROUP, grouped},
};
use rune::{El, col, row, text};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Comparison {
    Empty,
    Partial(usize),
    Different,
    Equal,
}

// The daemon address is already validated. Accept either case of Bech32
// and optional grouping spaces, never a mixed-case string or a URI.
pub(super) fn compare(value: &str, address: &str) -> Comparison {
    let value = value.trim();
    if value.is_empty() {
        return Comparison::Empty;
    }
    if value.len() > 180 || !value.is_ascii() {
        return Comparison::Different;
    }
    let entry = value.replace(' ', "");
    // Base58 is case-sensitive, including for legacy and nested SegWit.
    let uppercase = if ["bc1", "tb1", "bcrt1"]
        .iter()
        .any(|hrp| address.starts_with(hrp))
    {
        address.to_ascii_uppercase()
    } else {
        address.to_owned()
    };
    if entry == address || entry == uppercase {
        Comparison::Equal
    } else if address.starts_with(&entry) || uppercase.starts_with(&entry) {
        Comparison::Partial(entry.len())
    } else {
        Comparison::Different
    }
}

pub(super) fn groups(tk: &Tk, address: &str, check: Comparison) -> El {
    let mut groups = col().w_full().gap(tk.r(0.48));
    let mut line = row().w_full().center_y().flex_wrap().gap(tk.r(0.62));
    let split = address.len().div_ceil(2 * GROUP);
    for (i, chunk) in address.as_bytes().chunks(GROUP).enumerate() {
        if i == split {
            groups = groups.child(line);
            line = row().w_full().center_y().flex_wrap().gap(tk.r(0.62));
        }
        let ink = match check {
            Comparison::Equal => tk.good.text,
            Comparison::Partial(n) if (i + 1) * GROUP <= n => tk.good.text,
            _ => tk.fg,
        };
        line = line.child(
            text(String::from_utf8_lossy(chunk).into_owned())
                .font(tk.tbase(600.).mono())
                .color(ink),
        );
    }
    groups.child(line).label(grouped(address))
}
