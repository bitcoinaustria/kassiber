//! The recovery phrases the matcher's lighter screen lets through.
//!
//! `attachment::with_matched_table` takes a run of a few repeated list words
//! for a column of row types. A phrase can repeat words as well, but its
//! last word holds a checksum. That alone says
//! little: one in sixteen runs of twelve list words has a valid one, so a
//! long column of `Sell` and `Deposit` is full of them. A phrase stands for
//! itself: its words are not those around it.
use super::*;
use workbook::{keys, Sheet, Workbook};

const LENGTHS: [usize; 5] = [12, 15, 18, 21, 24];
/// A generated phrase never has fewer different words than this; a column of
/// types does, and `sell` twelve times even has a valid checksum.
const DIFFERENT: usize = 5;

/// Refuses a table with a phrase among the cells the lighter screen excuses.
pub(super) fn screen(path: &str) -> Result<(), AppError> {
    // Without a run of list words nothing was excused.
    if analysis::file_kind(path) == "delimited" && !keys::sensitive_delimited(path)? {
        return Ok(());
    }
    if Workbook::read(path)?.sheets.iter().any(hidden) {
        return Err(AppError::new(
            "workbook_contains_wallet_material",
            "This file appears to contain recovery words.",
        )
        .with_hint("Take them out of the file. Never keep recovery words in a table."));
    }
    Ok(())
}

fn hidden(sheet: &Sheet) -> bool {
    // Down the columns, across the rows, and over a block of cells either way.
    let down: BTreeMap<(usize, usize), Vec<String>> = keys::repeated_labels(sheet)
        .into_iter()
        .filter_map(|(row, column)| {
            let text = &sheet.cell(row, column)?.text;
            let words = text
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|word| !word.is_empty())
                .map(str::to_ascii_lowercase)
                .collect();
            Some(((column, row), words))
        })
        .collect();
    let across: BTreeMap<_, _> = down
        .iter()
        .map(|((column, row), words)| ((*row, *column), words.clone()))
        .collect();
    let found = |cells: &BTreeMap<(usize, usize), Vec<String>>| {
        // Lines of cells, and lines that touch as one block.
        let mut line: Vec<&str> = vec![];
        let mut block: Vec<&str> = vec![];
        let mut last: Option<(usize, usize)> = None;
        for (&(major, minor), words) in cells {
            let next = last == Some((major, minor.wrapping_sub(1)));
            if !next {
                if phrase(&line) {
                    return true;
                }
                line.clear();
                if last.is_some_and(|(before, _)| major > before + 1) {
                    if phrase(&block) {
                        return true;
                    }
                    block.clear();
                }
            }
            line.extend(words.iter().map(String::as_str));
            block.extend(words.iter().map(String::as_str));
            last = Some((major, minor));
        }
        phrase(&line) || phrase(&block)
    };
    found(&down) || found(&across)
}

/// Whether a run of words holds a phrase with a valid checksum whose words
/// appear nowhere else in the run but in further copies of it.
fn phrase(run: &[&str]) -> bool {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for word in run {
        *counts.entry(word).or_default() += 1;
    }
    LENGTHS.iter().any(|&length| {
        run.windows(length).enumerate().any(|(at, words)| {
            let own: BTreeSet<&str> = words.iter().copied().collect();
            if own.len() < DIFFERENT {
                return false;
            }
            let all: usize = own.iter().map(|word| counts[word]).sum();
            all.is_multiple_of(length)
                && run[at..].len() >= all
                && run[at..at + all].chunks(length).all(|copy| copy == words)
                && bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &words.join(" "))
                    .is_ok()
        })
    })
}
