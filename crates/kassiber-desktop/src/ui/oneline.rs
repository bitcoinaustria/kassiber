//! One line of text that never overflows its box: it is cut with "…" where the cut keeps the
//! most meaning, and (opt-in) shows its whole text while the pointer rests on it.
//!
//! Pick the cut by what the text is:
//!
//! - [`Cut::Middle`] for names and identifiers whose both ends identify them: file names
//!   (`kassiber-rep…111434.pdf` keeps the extension), paths, transaction ids, txids,
//!   addresses, URLs, model ids.
//! - [`Cut::End`] for prose: labels, titles, descriptions, where the start says what it is.
//! - [`Cut::Head`] only where the end matters most (the last component of a breadcrumb-like
//!   value).
//! - [`Cut::of`] when the same slot shows either kind (a chip that names a wallet or an id).
//!
//! ```ignore
//! use crate::ui::oneline::{Cut, line, revealed};
//! row().min_w(0.0).child(line(label, Cut::End).font(tk.txs(500.0)).color(tk.fg));
//! col().shrink().child(revealed(&file.name, Cut::Middle).font(tk.txs(500.0)));
//! ```
//!
//! The cut needs room to happen. Rune's truncations let the text itself shrink below its
//! width, but every element between it and the box that bounds it must be allowed to narrow
//! too. A child of a row takes `.shrink()` (flex-shrink 1 and `min_w(0.0)`): `min_w(0.0)` alone
//! does not let it narrow, since children do not shrink by default. A child of a column is
//! stretched to the column's width and needs only `min_w(0.0)`. A wrapper column inside a row
//! without `.shrink()` is the usual reason a "truncated" text still spills out of its card (the
//! assistant's attachment card did this).
//!
//! The hover reveal ([`revealed`]) is Rune's expansion tooltip
//! ([`El::help_when_truncated`]): the whole text after the system's hover delay, only while
//! the text is actually cut, as AppKit shows a cut table cell. It draws no motion, so Reduce
//! Motion has nothing to stop. Copying and the accessibility text always keep the whole string.

use rune::{El, text};

/// Where a line too long for its box is cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// "Report readiness for 20…": prose, labels and titles.
    End,
    /// "kassiber-rep…111434.pdf": file names, paths, ids, txids, addresses, URLs, model ids.
    Middle,
    /// "…2025-full-accounting.pdf": only where the end alone identifies the value.
    #[allow(
        dead_code,
        reason = "no surface needs the start cut yet; part of the shared rule"
    )]
    Head,
}

impl Cut {
    /// The cut for a string whose kind is not known in advance: an identifier (a file name, a
    /// path, a URL, an id or hash, a model id) cuts in the middle, anything else at the end.
    pub fn of(s: &str) -> Cut {
        if is_identifier(s) {
            Cut::Middle
        } else {
            Cut::End
        }
    }
}

/// Whether `s` reads as a name or identifier rather than prose: a URL, a file name with an
/// extension, or one long word made of letters, digits and the separators ids use.
fn is_identifier(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    if s.contains("://") || has_extension(s) {
        return true;
    }
    if s.chars().any(char::is_whitespace) {
        return false;
    }
    let separated = s.contains(['/', '\\', ':', '.', '_', '-', '@']);
    let digits = s.chars().filter(char::is_ascii_digit).count();
    s.chars().count() >= 12 && (separated || digits >= 4)
}

/// `name.ext`: a short extension with a letter in it after a stem with a letter in it
/// ("report 2025.pdf", "ledger.csv", not "Version 1.5" or "v0.22.78").
fn has_extension(s: &str) -> bool {
    let Some((stem, ext)) = s.rsplit_once('.') else {
        return false;
    };
    (1..=5).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic())
        && stem.chars().any(char::is_alphabetic)
        && !stem.ends_with(char::is_whitespace)
}

/// Cuts `el` (a [`text`]) to one line as `cut` says. The text may then shrink below its
/// width; its flex parents must allow shrinking too (see the module notes).
pub fn cut(el: El, cut: Cut) -> El {
    match cut {
        Cut::End => el.truncate(),
        Cut::Middle => el.truncate_middle(),
        Cut::Head => el.truncate_head(),
    }
}

/// `s` as one line cut by `cut`. Style it as any [`text`].
pub fn line(s: impl Into<String>, how: Cut) -> El {
    cut(text(s.into()), how)
}

/// [`line`] that shows its whole text on hover while it is cut (the hover reveal). Use it
/// where the hidden part matters to tell items apart, such as attachment file names and ids.
pub fn revealed(s: impl Into<String>, how: Cut) -> El {
    let s = s.into();
    line(s.clone(), how).help_when_truncated(s)
}

/// [`revealed`] for a value the privacy modes mask ([`crate::ui::sensitive`]): while `hidden`
/// it is blurred and has no hover, so the reveal never shows what the blur hides.
pub fn revealed_sensitive(
    s: impl Into<String>,
    how: Cut,
    style: rune::TextStyle,
    color: rune::Color,
    hidden: bool,
) -> El {
    let s = s.into();
    let e = cut(crate::ui::sensitive(s.clone(), style, color, hidden), how);
    if hidden { e } else { e.help_when_truncated(s) }
}

/// Lays out an element on its own, for tests of what a line shows and reveals.
#[cfg(test)]
pub(crate) mod probe {
    use std::rc::Rc;

    use rune::{App as RuneApp, AppSpec, Cx, El, Env, col};

    #[derive(Default)]
    struct Probe {
        width: f32,
        build: Option<Rc<dyn Fn() -> El>>,
    }

    fn view(s: &Probe, _: &mut Cx<Probe>) -> El {
        let inner = s.build.as_ref().map_or_else(rune::el, |b| b());
        // The column stands in for the window: a popup mounted inside it caps its width at
        // the column, as it caps at `kit-root` in the app.
        col().child(
            col()
                .key(crate::ui::popup::WINDOW_KEY)
                .w(s.width)
                .min_w(0.0)
                .child(inner),
        )
    }

    /// The laid-out elements of `build`'s element in a column `width` points wide.
    pub(crate) fn elements(width: f32, build: impl Fn() -> El + 'static) -> Vec<rune::ElementInfo> {
        let spec = AppSpec::new("probe", (900.0, 200.0), Probe::default, view);
        let mut rt = RuneApp::new(spec).headless_runtime((900.0, 200.0), Env::new(true, 1.0));
        rt.state = Probe {
            width,
            build: Some(Rc::new(build)),
        };
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        rt.elements()
    }

    /// Every hover text among `els`.
    pub(crate) fn hovers(els: &[rune::ElementInfo]) -> Vec<String> {
        els.iter().filter_map(|e| e.help.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cut sensitive line reveals its whole text on hover, but not while hidden.
    #[test]
    fn a_hidden_line_has_no_hover() {
        let id = "3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a";
        let build = move |hidden: bool| {
            move || {
                revealed_sensitive(
                    id,
                    Cut::Middle,
                    rune::TextStyle::new(12.0, 400.0),
                    rune::Color::WHITE,
                    hidden,
                )
            }
        };
        assert_eq!(
            probe::hovers(&probe::elements(120.0, build(false))),
            [id.to_owned()]
        );
        assert!(probe::hovers(&probe::elements(120.0, build(true))).is_empty());
    }

    #[test]
    fn names_and_ids_cut_in_the_middle() {
        for s in [
            "kassiber-report-austria-2025-full-accounting-export-2026-12-04-111434.pdf",
            "Bitpanda Kontoauszug Jänner bis Dezember 2025.csv",
            "receipt.png",
            "IMG 2041.JPG",
            "https://kassiber.org/docs/austrian-handoff",
            "bc1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh",
            "3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a",
            "tx-2025-0311-kraken",
            "hf.co/unsloth/Qwen3.6-35B-A3B-Instruct-GGUF:UD-Q4_K_XL",
            "qwen3.6:35b-instruct",
            "/Users/someone/Documents/exports",
        ] {
            assert_eq!(Cut::of(s), Cut::Middle, "{s}");
        }
    }

    #[test]
    fn prose_cuts_at_the_end() {
        for s in [
            "",
            "Report readiness for 2025",
            "Transaction · 2026-11-03 · Kraken withdrawal to cold storage",
            "Kassiber v0.22.78",
            "Version 1.5",
            "Overview",
            "Transactions",
            "Stays with this chat",
            "Kontoauszüge",
        ] {
            assert_eq!(Cut::of(s), Cut::End, "{s}");
        }
    }
}
