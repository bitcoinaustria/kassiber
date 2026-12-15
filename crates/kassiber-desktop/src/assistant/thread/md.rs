//! ChatMarkdown.tsx: assistant answers as Markdown (the GFM subset models write: headings,
//! paragraphs, emphasis, inline code, links and autolinks, lists, block quotes, fenced code,
//! tables, rules), styled like the web's component map: `text-sm leading-relaxed
//! text-foreground/85`, headings from `text-lg` down, `bg-foreground/10` inline code, bordered
//! tables with a `bg-muted/70` head, and fenced code under a header with its language and a Copy
//! button. rune-kit's Markdown is behind a feature this crate's Cargo.toml doesn't enable, so the
//! parser is a small one of its own.
//!
//! Model output is untrusted: links open only on a press (http(s) in the system browser, app
//! routes in place), and images are never fetched: `![alt](src)` becomes the web's "Open image"
//! link, as ChatImageReference does.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use rune::{Color, El, Link, Span, TextStyle, Tx, col, el, rich, row, text};

use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;

/// How the text should read: the answer, or a reasoning pane (`text-xs leading-6 muted`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    Answer,
    Reasoning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cell {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Hash)]
pub enum Block {
    Heading(u8, String),
    Para(String),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    Code {
        lang: Option<String>,
        text: String,
    },
    Table {
        head: Vec<String>,
        align: Vec<Cell>,
        rows: Vec<Vec<String>>,
    },
    Rule,
}

fn fence_open(line: &str) -> Option<(char, usize, Option<String>)> {
    let t = line.trim_start_matches(' ');
    if line.len() - t.len() > 3 {
        return None;
    }
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    if n < 3 {
        return None;
    }
    let info = t[n..].trim();
    if c == '`' && info.contains('`') {
        return None;
    }
    Some((c, n, info.split_whitespace().next().map(str::to_owned)))
}

fn fence_close(line: &str, c: char, n: usize) -> bool {
    let t = line.trim_start_matches(' ');
    t.chars().take_while(|x| *x == c).count() >= n && t.trim_start_matches(c).trim().is_empty()
}

/// A work event inside a fenced block must not start a new Markdown document.
pub(super) fn inside_fence(text: &str) -> bool {
    if !text.contains("```") && !text.contains("~~~") {
        return false;
    }
    // Let the renderer decide where quotes and list items end, including nested ones.
    let mut open = false;
    parse_lines(&text.lines().collect::<Vec<_>>(), &mut open);
    open
}

fn heading(line: &str) -> Option<(u8, String)> {
    let t = line.trim_start_matches(' ');
    let n = t.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&n) && (t.len() == n || t[n..].starts_with(' ')) {
        Some((
            n as u8,
            t[n..].trim().trim_end_matches('#').trim().to_owned(),
        ))
    } else {
        None
    }
}

fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

/// A list marker: (ordered, number, content column).
fn list_marker(line: &str) -> Option<(bool, u64, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let t = &line[indent..];
    if let Some(c) = t.chars().next()
        && matches!(c, '-' | '*' | '+')
        && (t.len() == 1 || t[1..].starts_with(' '))
        && !is_rule(line)
    {
        return Some((false, 0, indent + 2.min(t.len())));
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) {
        let rest = &t[digits..];
        if (rest.starts_with(". ") || rest.starts_with(") ")) || rest == "." || rest == ")" {
            return Some((
                true,
                t[..digits].parse().unwrap_or(1),
                indent + digits + 2.min(rest.len()),
            ));
        }
    }
    None
}

fn split_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    let mut cells = vec![];
    let mut cur = String::new();
    let mut esc = false;
    let mut code = false;
    for ch in t.chars() {
        if esc {
            if ch != '|' {
                cur.push('\\');
            }
            cur.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == '`' {
            code = !code;
            cur.push(ch);
        } else if ch == '|' && !code {
            cells.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur.trim().to_owned());
    cells
}

fn table_align(line: &str) -> Option<Vec<Cell>> {
    if !line.contains('-') {
        return None;
    }
    let cells = split_row(line);
    cells
        .iter()
        .map(|c| {
            let c = c.trim();
            if c.is_empty() || !c.trim_matches(':').chars().all(|x| x == '-') || !c.contains('-') {
                return None;
            }
            Some(match (c.starts_with(':'), c.ends_with(':')) {
                (true, true) => Cell::Center,
                (false, true) => Cell::Right,
                _ => Cell::Left,
            })
        })
        .collect()
}

fn starts_block(line: &str, next: Option<&str>) -> bool {
    let t = line.trim_start();
    fence_open(line).is_some()
        || heading(line).is_some()
        || t.starts_with('>')
        || is_rule(line)
        || list_marker(line).is_some()
        || (line.contains('|') && next.and_then(table_align).is_some())
}

struct LineSlice<'a> {
    text: &'a str,
    end_after_nl: usize,
    terminated: bool,
}

fn split_lines(src: &str) -> Vec<LineSlice<'_>> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if let Some(rel) = bytes[start..].iter().position(|&b| b == b'\n') {
            let nl = start + rel;
            let text_end = if nl > start && bytes[nl - 1] == b'\r' {
                nl - 1
            } else {
                nl
            };
            out.push(LineSlice {
                text: &src[start..text_end],
                end_after_nl: nl + 1,
                terminated: true,
            });
            start = nl + 1;
        } else {
            out.push(LineSlice {
                text: &src[start..],
                end_after_nl: bytes.len(),
                terminated: false,
            });
            break;
        }
    }
    out
}

fn count_slots(b: &Block) -> usize {
    match b {
        Block::Code { .. } | Block::Table { .. } => 1,
        Block::Quote(inner) => inner.iter().map(count_slots).sum(),
        Block::List { items, .. } => items
            .iter()
            .flat_map(|item| item.iter())
            .map(count_slots)
            .sum(),
        Block::Heading(..) | Block::Para(_) | Block::Rule => 0,
    }
}

fn hash_block(b: &Block) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

struct ParsedBlock {
    block: Block,
    hash: u64,
    code_slots: usize,
}

#[derive(Default)]
struct DocCache {
    key: String,
    doc_rev: u64,
    last_content: String,
    frozen_end: usize,
    frozen_blocks: Vec<Arc<ParsedBlock>>,
    tail_blocks: Vec<Arc<ParsedBlock>>,
    #[cfg(test)]
    parsed_bytes: usize,
}

type TableRowMeasure = (Vec<String>, Vec<(f32, f32)>);

struct TableMeasure {
    style_key: (Look, u32, crate::i18n::Lang),
    head: Vec<String>,
    head_w: Vec<f32>,
    rows: Vec<TableRowMeasure>,
}

/// Incremental Markdown parse and table-measurement cache for one assistant thread.
#[derive(Default)]
pub(in crate::assistant) struct Cache {
    // Rune already keeps unchanged messages. Only the most recently rebuilt
    // answer needs its source text and parsed prefix for the next chunk.
    doc: DocCache,
    tables: HashMap<String, TableMeasure>,
    #[cfg(test)]
    table_cells_measured: usize,
}

impl Cache {
    fn blocks_for(&mut self, key: &str, content: &str) -> (u64, Vec<Arc<ParsedBlock>>) {
        let doc = &mut self.doc;
        if doc.key != key {
            *doc = DocCache {
                key: key.to_owned(),
                doc_rev: doc.doc_rev + 1,
                ..Default::default()
            };
        }
        if doc.last_content != content {
            let prefix_ok = content.len() >= doc.frozen_end
                && content.as_bytes()[..doc.frozen_end]
                    == doc.last_content.as_bytes()[..doc.frozen_end];
            if !prefix_ok {
                doc.doc_rev += 1;
                doc.frozen_end = 0;
                doc.frozen_blocks.clear();
                doc.tail_blocks.clear();
            }
            let tail_src = &content[doc.frozen_end..];
            #[cfg(test)]
            {
                doc.parsed_bytes += tail_src.len();
            }
            let (newly_frozen, advance_bytes, tail) = parse_incremental_tail(tail_src);
            doc.frozen_end += advance_bytes;
            doc.frozen_blocks.extend(newly_frozen);
            doc.tail_blocks = tail;
            if content.len() >= doc.last_content.len()
                && content.as_bytes()[..doc.last_content.len()] == *doc.last_content.as_bytes()
            {
                doc.last_content
                    .push_str(&content[doc.last_content.len()..]);
            } else {
                doc.last_content.clear();
                doc.last_content.push_str(content);
            }
        }
        let mut all = Vec::with_capacity(doc.frozen_blocks.len() + doc.tail_blocks.len());
        all.extend(doc.frozen_blocks.iter().cloned());
        all.extend(doc.tail_blocks.iter().cloned());
        (doc.doc_rev, all)
    }
}

/// Parses `src` into a frozen prefix (guaranteed immutable under any future suffix append)
/// and the mutable tail. Returns `(frozen, frozen_byte_len, tail)`.
fn parse_incremental_tail(src: &str) -> (Vec<Arc<ParsedBlock>>, usize, Vec<Arc<ParsedBlock>>) {
    let slices = split_lines(src);
    if slices.is_empty() {
        return (Vec::new(), 0, Vec::new());
    }
    let lines: Vec<&str> = slices.iter().map(|s| s.text).collect();
    let terminated_lines = slices.iter().filter(|s| s.terminated).count();
    let mut frozen = Vec::new();
    let mut tail = Vec::new();
    let mut frozen_bytes = 0usize;
    let mut still_freezing = true;
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let mut open_fence = false;
        let (block, next_i) = parse_one_block(&lines, i, &mut open_fence);
        let can_freeze = still_freezing
            && match &block {
                Block::Code { .. } => !open_fence && next_i <= terminated_lines,
                Block::Heading(..) | Block::Rule => next_i <= terminated_lines,
                Block::Quote(_) | Block::Table { .. } => next_i < terminated_lines,
                Block::Para(_) => {
                    (next_i < terminated_lines && lines[next_i].trim().is_empty())
                        || next_i + 2 <= terminated_lines
                }
                Block::List { .. } => next_i + 2 <= terminated_lines,
            };
        let parsed = Arc::new(ParsedBlock {
            hash: hash_block(&block),
            code_slots: count_slots(&block),
            block,
        });
        if can_freeze {
            frozen_bytes = slices[next_i - 1].end_after_nl;
            frozen.push(parsed);
        } else {
            still_freezing = false;
            tail.push(parsed);
        }
        i = next_i;
    }
    (frozen, frozen_bytes, tail)
}

/// Parses Markdown into blocks.
#[cfg(test)]
pub fn parse(src: &str) -> Vec<Block> {
    let lines: Vec<&str> = src.lines().collect();
    parse_lines(&lines, &mut false)
}

fn parse_lines(lines: &[&str], open: &mut bool) -> Vec<Block> {
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        *open = false;
        if lines[i].trim().is_empty() {
            i += 1;
            continue;
        }
        let (b, next_i) = parse_one_block(lines, i, open);
        out.push(b);
        i = next_i;
    }
    out
}

/// Parses one non-blank block starting at `lines[start]` and returns `(block, next_line_index)`.
fn parse_one_block(lines: &[&str], start: usize, open: &mut bool) -> (Block, usize) {
    let mut i = start;
    let line = lines[i];
    if let Some((c, n, lang)) = fence_open(line) {
        *open = true;
        let indent = line.len() - line.trim_start_matches(' ').len();
        let mut body = vec![];
        i += 1;
        while i < lines.len() {
            let l = lines[i];
            let t = l.trim_start_matches(' ');
            if fence_close(l, c, n) {
                *open = false;
                i += 1;
                break;
            }
            let strip = (l.len() - t.len()).min(indent);
            body.push(&l[strip..]);
            i += 1;
        }
        return (
            Block::Code {
                lang,
                text: body.join("\n"),
            },
            i,
        );
    }
    if let Some((level, text)) = heading(line) {
        return (Block::Heading(level, text), i + 1);
    }
    if is_rule(line) {
        return (Block::Rule, i + 1);
    }
    if line.trim_start().starts_with('>') {
        let mut inner = vec![];
        while i < lines.len() && !lines[i].trim().is_empty() {
            let t = lines[i].trim_start();
            let stripped = t
                .strip_prefix('>')
                .map(|r| r.strip_prefix(' ').unwrap_or(r))
                .unwrap_or(t);
            inner.push(stripped);
            i += 1;
        }
        return (Block::Quote(parse_lines(&inner, open)), i);
    }
    if line.contains('|')
        && let Some(align) = lines.get(i + 1).and_then(|l| table_align(l))
    {
        let head = split_row(line);
        if head.len() == align.len() {
            i += 2;
            let mut rows = vec![];
            while i < lines.len() && lines[i].contains('|') && !lines[i].trim().is_empty() {
                let mut r = split_row(lines[i]);
                r.resize(head.len(), String::new());
                rows.push(r);
                i += 1;
            }
            return (Block::Table { head, align, rows }, i);
        }
    }
    if let Some((ordered, list_start, _)) = list_marker(line) {
        let base = line.len() - line.trim_start_matches(' ').len();
        let mut items: Vec<Vec<String>> = vec![];
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() {
                // A blank line ends the list unless an indented continuation or another
                // item of the same list follows.
                let next = lines.get(i + 1).copied().unwrap_or("");
                let next_indent = next.len() - next.trim_start_matches(' ').len();
                if next.trim().is_empty()
                    || (next_indent <= base
                        && list_marker(next).is_none_or(|(o, _, _)| o != ordered))
                {
                    break;
                }
                if let Some(it) = items.last_mut() {
                    it.push(String::new())
                }
                i += 1;
                continue;
            }
            let indent = l.len() - l.trim_start_matches(' ').len();
            match list_marker(l) {
                Some((o, _, col)) if indent == base && o == ordered => {
                    items.push(vec![l.get(col..).unwrap_or("").to_owned()]);
                }
                Some(_) if indent == base => break,
                _ if indent > base => {
                    let strip = indent.min(base + 2).max(base + 1).min(indent);
                    let content = &l[strip..];
                    match items.last_mut() {
                        Some(it) => it.push(content.to_owned()),
                        None => break,
                    }
                }
                _ => {
                    // A lazy continuation of the item's paragraph.
                    if starts_block(l, lines.get(i + 1).copied()) {
                        break;
                    }
                    match items.last_mut() {
                        Some(it) => it.push(l.trim().to_owned()),
                        None => break,
                    }
                }
            }
            i += 1;
        }
        let items = items
            .iter()
            .map(|it| parse_lines(&it.iter().map(String::as_str).collect::<Vec<_>>(), open))
            .collect();
        return (
            Block::List {
                ordered,
                start: list_start,
                items,
            },
            i,
        );
    }
    let mut para = vec![];
    while i < lines.len()
        && !lines[i].trim().is_empty()
        && (para.is_empty() || !starts_block(lines[i], lines.get(i + 1).copied()))
    {
        para.push(lines[i]);
        i += 1;
    }
    // Hard breaks: two trailing spaces or a trailing backslash.
    let mut text = String::new();
    for (k, l) in para.iter().enumerate() {
        let hard = l.ends_with("  ") || l.ends_with('\\');
        let l = l.trim_start();
        let l = if hard {
            l.trim_end().trim_end_matches('\\')
        } else {
            l.trim_end()
        };
        text.push_str(l);
        if k + 1 < para.len() {
            text.push(if hard { '\n' } else { ' ' });
        }
    }
    (Block::Para(text), i)
}

/// Inline content: plain text with styled ranges and links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inline {
    pub text: String,
    /// (start, end, bold, italic, code, link).
    pub marks: Vec<(usize, usize, Mark)>,
    pub links: Vec<(usize, usize, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Strike,
}

fn find_closing(s: &str, from: usize, delim: &str) -> Option<usize> {
    let mut i = from;
    while let Some(off) = s[i..].find(delim) {
        let at = i + off;
        if at > from && !s[..at].ends_with('\\') && !s[..at].ends_with(' ') {
            return Some(at);
        }
        i = at + delim.len();
        if i >= s.len() {
            return None;
        }
    }
    None
}

/// Parses emphasis, code, strikethrough, links, images (as "Open image" links) and autolinks.
pub fn inline(src: &str) -> Inline {
    let mut out = Inline::default();
    inline_into(src, &mut out);
    out
}

fn inline_into(src: &str, out: &mut Inline) {
    let b = src.as_bytes();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        let c = b[i];
        if c == b'\\' && i + 1 < src.len() && b[i + 1].is_ascii_punctuation() {
            out.text.push(b[i + 1] as char);
            i += 2;
            continue;
        }
        if c == b'`' {
            let n = rest.chars().take_while(|x| *x == '`').count();
            let delim = "`".repeat(n);
            if let Some(end) = rest[n..].find(&delim) {
                let code = rest[n..n + end].trim();
                let s = out.text.len();
                out.text.push_str(code);
                out.marks.push((s, out.text.len(), Mark::Code));
                i += n + end + n;
                continue;
            }
        }
        let image = c == b'!' && rest.as_bytes().get(1) == Some(&b'[');
        if c == b'[' || image {
            let open = if image { 2 } else { 1 };
            if let Some(close) = rest[open..].find("](") {
                let label = &rest[open..open + close];
                if let Some(paren) = rest[open + close + 2..].find(')') {
                    let url = rest[open + close + 2..open + close + 2 + paren]
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_owned();
                    let start = out.text.len();
                    if image {
                        let name = if label.trim().is_empty() {
                            host_of(&url).unwrap_or_else(|| t("assistant:message.imageReference"))
                        } else {
                            label.to_owned()
                        };
                        if url.starts_with("http://") || url.starts_with("https://") {
                            out.text
                                .push_str(&tr("assistant:message.openImage", &[("name", &name)]));
                            out.links.push((start, out.text.len(), url));
                        } else {
                            // An unsupported reference stays text; rendering never fetches it.
                            out.text.push_str(&name);
                        }
                    } else {
                        inline_into(label, out);
                        out.links.push((start, out.text.len(), url));
                    }
                    i += open + close + 2 + paren + 1;
                    continue;
                }
            }
        }
        if c == b'<'
            && let Some(end) = rest.find('>')
        {
            let inner = &rest[1..end];
            if (inner.starts_with("http://") || inner.starts_with("https://"))
                && !inner.contains(' ')
            {
                let s = out.text.len();
                out.text.push_str(inner);
                out.links.push((s, out.text.len(), inner.to_owned()));
                i += end + 1;
                continue;
            }
        }
        if (rest.starts_with("https://") || rest.starts_with("http://"))
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
        {
            let mut end = rest
                .find(|ch: char| ch.is_whitespace() || ch == '<')
                .unwrap_or(rest.len());
            while end > 0 && rest[..end].ends_with(['.', ',', ';', ':', '!', '?', ')', '\'', '"']) {
                end -= 1;
            }
            let url = &rest[..end];
            let s = out.text.len();
            out.text.push_str(url);
            out.links.push((s, out.text.len(), url.to_owned()));
            i += end;
            continue;
        }
        for (delim, mark) in [
            ("**", Mark::Bold),
            ("__", Mark::Bold),
            ("~~", Mark::Strike),
            ("*", Mark::Italic),
            ("_", Mark::Italic),
        ] {
            if rest.starts_with(delim)
                && rest.len() > delim.len()
                && !rest[delim.len()..].starts_with(' ')
            {
                // `_` inside a word is not emphasis.
                if delim.starts_with('_') && i > 0 && b[i - 1].is_ascii_alphanumeric() {
                    continue;
                }
                if let Some(end) = find_closing(rest, delim.len(), delim) {
                    if delim.starts_with('_')
                        && rest
                            .as_bytes()
                            .get(end + delim.len())
                            .is_some_and(|x| x.is_ascii_alphanumeric())
                    {
                        continue;
                    }
                    let s = out.text.len();
                    inline_into(&rest[delim.len()..end], out);
                    out.marks.push((s, out.text.len(), mark));
                    i += end + delim.len();
                    break;
                }
            }
        }
        if i < src.len() && src[i..].as_ptr() == rest.as_ptr() {
            let ch = rest.chars().next().unwrap_or(' ');
            out.text.push(ch);
            i += ch.len_utf8();
        }
    }
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| host.to_owned())
}

/// A reasoning line's height (`text-xs` on an 18 pt line, as the work timeline's peek counts).
pub fn reasoning_line(tk: &Tk) -> f32 {
    tk.r(1.125)
}

/// Styles for one look.
#[derive(Clone, Copy)]
struct Styles {
    body: TextStyle,
    ink: Color,
    headings: [TextStyle; 4],
    /// Newlines a copy puts around a block's text: a blank line between blocks, one between
    /// a list's items.
    breaks: u8,
}

fn styles(tk: &Tk, look: Look) -> Styles {
    let heading = |rem: f32| TextStyle::new(tk.r(rem), 600.0).lh(tk.r(rem) * 1.375);
    match look {
        Look::Answer => Styles {
            body: tk.tsm(400.0).lh(tk.r(0.875) * 1.625),
            ink: tk.fg.alpha(0.85),
            headings: [heading(1.125), heading(1.0), heading(0.875), heading(0.875)],
            breaks: 2,
        },
        Look::Reasoning => Styles {
            body: tk.txs(400.0).lh(reasoning_line(tk)),
            ink: tk.muted_fg,
            headings: [heading(0.875), heading(0.875), heading(0.75), heading(0.75)],
            breaks: 2,
        },
    }
}

/// The longest unbreakable run (rem) a table column widens to fit; a longer one (a txid)
/// breaks inside its cell.
const MAX_WORD: f32 = 12.0;

/// The widest a column of a table that scrolls anyway grows to fit its text unwrapped (rem).
const SCROLL_COLUMN: f32 = 20.0;

/// Column widths for a table `avail` points wide, as a browser lays out an automatic table
/// (`min`: each column's narrowest, its longest word or its header; `max`: its unwrapped
/// width). When every column fits unwrapped, each takes that and the room left over spreads in
/// proportion to it (`min-w-full`). When not, each column takes its narrowest plus a share of
/// the remaining room in proportion to how much wider it wants to be, so a long description
/// wraps and a number column stays tight. Below the narrowest widths' sum the table scrolls
/// anyway, so squeezing buys nothing: each column takes its unwrapped width up to `cap`.
pub(crate) fn column_widths(min: &[f32], max: &[f32], avail: f32, cap: f32) -> Vec<f32> {
    let max: Vec<f32> = max.iter().zip(min).map(|(a, b)| a.max(*b)).collect();
    let sum_min: f32 = min.iter().sum();
    let sum_max: f32 = max.iter().sum();
    if sum_max <= avail {
        if sum_max <= 0.0 {
            return max;
        }
        let extra = avail - sum_max;
        return max.iter().map(|w| w + extra * w / sum_max).collect();
    }
    if sum_min >= avail {
        return max
            .iter()
            .zip(min)
            .map(|(hi, lo)| hi.min(cap).max(*lo))
            .collect();
    }
    let want = sum_max - sum_min;
    let room = avail - sum_min;
    min.iter()
        .zip(&max)
        .map(|(lo, hi)| lo + room * (hi - lo) / want)
        .collect()
}

/// Inline content's text and its styled spans (marks, then links), as [`inline_el`] draws them.
fn inline_parts(tk: &Tk, src: &str, style: TextStyle, ink: Color) -> (Inline, Vec<Span>) {
    let p = inline(src);
    let mut spans = vec![];
    for (s, e, m) in &p.marks {
        if s == e {
            continue;
        }
        spans.push(match m {
            Mark::Bold => Span::new(*s, *e).weight(600.0),
            Mark::Italic => Span::new(*s, *e).italic(),
            Mark::Strike => Span::new(*s, *e).color(ink.alpha(ink.a * 0.7)),
            Mark::Code => Span::new(*s, *e)
                .mono()
                .size(style.size * 0.85)
                .bg(tk.fg.alpha(0.10), style.size * 0.3),
        });
    }
    for (s, e, _) in &p.links {
        spans.push(
            Span::new(*s, *e)
                .weight(500.0)
                .color(tk.primary)
                .underline(tk.primary),
        );
    }
    (p, spans)
}

/// A paragraph-like run of inline content as one rich text element.
fn inline_el(tk: &Tk, src: &str, style: TextStyle, ink: Color) -> El {
    let (p, spans) = inline_parts(tk, src, style, ink);
    // A long id or hash with no break in it (a txid in backticks) breaks where it must rather
    // than running out of the message.
    let mut el = rich(p.text, spans)
        .font(style)
        .color(ink)
        .wrap_anywhere()
        .selectable(true);
    for (s, e, url) in p.links {
        el = el.link(Link::new(s..e, url.clone()).help(url));
    }
    el.on_link(|a: &mut App, url: &str, _tx: &mut Tx| open_link(a, url))
}

/// Renders `content`. `key` scopes the copy feedback of its code blocks.
pub fn view(app: &App, tk: &Tk, key: &str, content: &str, look: Look) -> El {
    // Unchanged messages reuse their whole subtree via the outer memo. When the active answer
    // grows, only the mutable tail is re-parsed and earlier frozen blocks reuse their nested
    // per-block memos (including table measurements) without rebuilding.
    let copied = app
        .assistant
        .thread
        .copied
        .as_ref()
        .filter(|(k, until)| {
            *until > app.clock
                && k.strip_prefix(key)
                    .is_some_and(|suffix| suffix.starts_with("-code-"))
        })
        .map(|(k, _)| k.as_str());
    let copied_idx = copied
        .and_then(|k| k.strip_prefix(key))
        .and_then(|s| s.strip_prefix("-code-"))
        .and_then(|n| n.parse::<usize>().ok());
    let lang = crate::i18n::lang();
    let version = (content, look, tk.dark, tk.rem.to_bits(), lang, copied);
    rune::memo(format!("asst-md-{key}"), version, || {
        let st = styles(tk, look);
        let (doc_rev, list) = app
            .assistant
            .thread
            .md_cache
            .borrow_mut()
            .blocks_for(key, content);
        let mut c = col().w_full().min_w(0.0);
        let mut slot_start = 0usize;
        for (i, parsed) in list.iter().enumerate() {
            let prev = i.checked_sub(1).map(|p| &list[p].block);
            let gap = block_gap(tk, prev, &parsed.block);
            let slots = parsed.code_slots;
            let block_copied =
                copied_idx.filter(|&idx| idx >= slot_start && idx < slot_start + slots);
            let block_version = (
                doc_rev,
                parsed.hash,
                slot_start,
                gap.to_bits(),
                look,
                tk.dark,
                tk.rem.to_bits(),
                lang,
                block_copied,
            );
            let start_idx = slot_start;
            let el = rune::memo(format!("b{i}"), block_version, || {
                let mut code_index = start_idx;
                let e = block(app, tk, key, &parsed.block, &st, look, &mut code_index);
                if matches!(parsed.block, Block::Code { .. }) {
                    // Preserve `code_block`'s own key inside the memo wrapper.
                    col().w_full().min_w(0.0).mt(gap).child(e)
                } else {
                    e.mt(gap)
                }
            });
            slot_start += slots;
            c = c.child(el);
        }
        // The blocks are one selection, as a web page's paragraphs: a drag or Cmd+A takes
        // the whole answer, not the paragraph under the pointer.
        c.selection_group(true)
    })
}

fn block_gap(tk: &Tk, prev: Option<&Block>, cur: &Block) -> f32 {
    let Some(prev) = prev else { return 0.0 };
    match cur {
        Block::Heading(1, _) => tk.r(1.5),
        Block::Heading(2, _) => tk.r(1.25),
        Block::Heading(..) => tk.r(1.0),
        Block::Code { .. } | Block::Table { .. } | Block::Quote(_) => tk.r(1.0),
        Block::Rule => tk.r(1.5),
        _ => match prev {
            Block::Heading(..) => tk.r(0.5),
            Block::Code { .. } | Block::Table { .. } | Block::Quote(_) => tk.r(1.0),
            Block::Rule => tk.r(1.5),
            _ => tk.r(0.75),
        },
    }
}

/// How a list item's blocks copy.
#[derive(Clone, Copy, Default)]
struct Item<'a> {
    /// What a copy puts before the first block's text: the item's marker.
    prefix: Option<&'a str>,
    /// The newlines a copy asks for before the first block and after the last: a list's first
    /// and last items keep the blank line around the list.
    outer: [u8; 2],
}

#[allow(clippy::too_many_arguments)]
fn blocks(
    app: &App,
    tk: &Tk,
    key: &str,
    list: &[Block],
    st: &Styles,
    look: Look,
    code_index: &mut usize,
    item: Item,
) -> El {
    let mut c = col().w_full().min_w(0.0);
    for (i, b) in list.iter().enumerate() {
        let gap = block_gap(tk, i.checked_sub(1).map(|p| &list[p]), b);
        let mut e = block(app, tk, key, b, st, look, code_index);
        if i == 0
            && let Some(p) = item.prefix
        {
            e = e.copy_prefix(p);
        }
        let before = if i == 0 { item.outer[0] } else { 0 };
        let after = if i + 1 == list.len() {
            item.outer[1]
        } else {
            0
        };
        if before.max(after) > st.breaks {
            e = e.copy_breaks(before.max(st.breaks), after.max(st.breaks));
        }
        c = c.child(e.mt(gap));
    }
    c
}

fn block(
    app: &App,
    tk: &Tk,
    key: &str,
    b: &Block,
    st: &Styles,
    look: Look,
    code_index: &mut usize,
) -> El {
    match b {
        Block::Heading(level, s) => {
            let style = st.headings[(*level as usize).clamp(1, 4) - 1];
            let ink = if *level >= 4 { tk.muted_fg } else { st.ink };
            inline_el(tk, s, style, ink)
                .copy_breaks(st.breaks, st.breaks)
                .role("heading")
                .w_full()
        }
        Block::Para(s) => inline_el(tk, s, st.body, st.ink)
            .copy_breaks(st.breaks, st.breaks)
            .w_full(),
        Block::Rule => el().w_full().h(1.0).fill(tk.border).a11y_hidden(),
        Block::Quote(inner) => col()
            .w_full()
            .pl(tk.r(1.0))
            .border_sides([0.0, 0.0, 0.0, 2.0], tk.border)
            .child(blocks(
                app,
                tk,
                key,
                inner,
                &Styles {
                    ink: tk.muted_fg,
                    ..*st
                },
                look,
                code_index,
                Item::default(),
            )),
        Block::List {
            ordered,
            start,
            items,
        } => {
            let mut l = col().w_full().gap(tk.r(0.375)).role("list");
            let item_st = Styles { breaks: 1, ..*st };
            for (n, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    format!("{}.", start + n as u64)
                } else {
                    "•".to_owned()
                };
                let copy_marker = format!("{marker} ");
                l = l.child(
                    row()
                        .w_full()
                        .role("listitem")
                        .child(
                            row().w(tk.r(1.25)).justify_end().pr(tk.r(0.375)).child(
                                text(marker)
                                    .font(st.body)
                                    .color(if *ordered { st.ink } else { tk.muted_fg })
                                    .a11y_hidden(),
                            ),
                        )
                        .child(col().grow(1.0).min_w(0.0).pl(tk.r(0.25)).child(blocks(
                            app,
                            tk,
                            key,
                            item,
                            &item_st,
                            look,
                            code_index,
                            Item {
                                prefix: Some(if *ordered { copy_marker.as_str() } else { "- " }),
                                outer: [
                                    if n == 0 { st.breaks } else { 0 },
                                    if n + 1 == items.len() { st.breaks } else { 0 },
                                ],
                            },
                        ))),
                );
            }
            l
        }
        Block::Code { lang, text: code } => {
            let index = *code_index;
            *code_index += 1;
            code_block(
                app,
                tk,
                &format!("{key}-code-{index}"),
                lang.as_deref(),
                code,
            )
        }
        Block::Table { head, align, rows } => {
            // `overflow-x-auto rounded-lg border` around a `min-w-full` auto table, sized as a
            // browser sizes one (`column_widths`): headers don't wrap and body cells wrap at
            // words, each column takes what its content asks, and the table scrolls sideways only
            // when even its narrowest columns are wider than the message.
            let head_style = TextStyle {
                weight: 500.0,
                ..st.body
            };
            let body_style = st.body.features("'tnum' 1");
            let pad = tk.r(1.5);
            let index = *code_index;
            *code_index += 1;
            let table_key = format!("{key}-table-{index}");
            let (min, max) = measure_table(
                app, tk, &table_key, look, head_style, body_style, head, rows, pad,
            );
            // The viewport's width as laid out (the border's inside); before the first layout,
            // the unwrapped widths, which the next frame corrects.
            let avail = crate::ui::table::viewport_w(&table_key).unwrap_or(max.iter().sum());
            let widths = column_widths(&min, &max, avail, tk.r(SCROLL_COLUMN) + pad);
            let table_w: f32 = widths.iter().sum();
            let cell = |s: &str, k: usize, header: bool| {
                let style = if header { head_style } else { body_style };
                let text_align = match align.get(k).copied().unwrap_or(Cell::Left) {
                    Cell::Right => rune::Align::End,
                    Cell::Center => rune::Align::Center,
                    Cell::Left => rune::Align::Start,
                };
                col()
                    .w(widths.get(k).copied().unwrap_or(0.0))
                    .px(tk.r(0.75))
                    .py(tk.r(0.5))
                    .child(inline_el(tk, s, style, tk.fg).w_full().align(text_align))
            };
            let mut hr = row().w_full().fill(tk.muted.alpha(0.7));
            for (k, h) in head.iter().enumerate() {
                hr = hr.child(cell(h, k, true));
            }
            let mut t = col().w(table_w).role("table").child(hr);
            for r in rows {
                let mut line = row().w_full().border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
                for (k, v) in r.iter().enumerate() {
                    line = line.child(cell(v, k, false));
                }
                t = t.child(line);
            }
            // The scroll region is named by its columns (the web's box has no name of its own).
            // Its edges fade while columns are hidden past them, so a cut-off table reads as one
            // that scrolls.
            let scroller = crate::ui::table::hscroll(&table_key, head.join(", "), table_w, t)
                .scroll_edge_fade(tk.r(1.5));
            col()
                .w_full()
                .min_w(0.0)
                .radius(tk.r(0.5))
                .border(1.0, tk.border)
                .border_layout()
                .clip_rounded(tk.r(0.5))
                .child(scroller)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn measure_table(
    app: &App,
    tk: &Tk,
    table_key: &str,
    look: Look,
    head_style: TextStyle,
    body_style: TextStyle,
    head: &[String],
    rows: &[Vec<String>],
    pad: f32,
) -> (Vec<f32>, Vec<f32>) {
    let style_key = (look, tk.rem.to_bits(), crate::i18n::lang());
    let mut cache = app.assistant.thread.md_cache.borrow_mut();
    if cache.tables.len() > 256 && !cache.tables.contains_key(table_key) {
        cache.tables.clear();
    }
    let entry = cache
        .tables
        .entry(table_key.to_owned())
        .or_insert_with(|| TableMeasure {
            style_key,
            head: Vec::new(),
            head_w: Vec::new(),
            rows: Vec::new(),
        });
    let mut measured = 0usize;
    if entry.style_key != style_key || entry.head != head {
        entry.style_key = style_key;
        entry.head = head.to_vec();
        entry.head_w = head
            .iter()
            .map(|h| {
                measured += 1;
                let (p, spans) = inline_parts(tk, h, head_style, tk.fg);
                rune::text::measure(&p.text, &spans, head_style, None).0
            })
            .collect();
        entry.rows.clear();
    }
    let cols = head.len();
    entry.rows.truncate(rows.len());
    for (r_idx, r) in rows.iter().enumerate() {
        let same = entry
            .rows
            .get(r_idx)
            .is_some_and(|(cached_row, _)| cached_row == r);
        if same {
            continue;
        }
        let dims: Vec<(f32, f32)> = r
            .iter()
            .take(cols)
            .map(|v| {
                measured += 1;
                let (p, spans) = inline_parts(tk, v, body_style, tk.fg);
                let widest = rune::text::measure(&p.text, &spans, body_style, None).0;
                // A word longer than `MAX_WORD` (a txid) breaks inside its cell rather
                // than widening the whole column.
                // Narrowest: its longest word. A space-separated word counts whole, as a
                // date is one (the shaper would break `2025-03-11` after a hyphen).
                let word = p
                    .text
                    .split_whitespace()
                    .map(|w| rune::text::measure(w, &[], body_style, None).0)
                    .fold(
                        rune::text::measure(&p.text, &spans, body_style, Some(0.0)).0,
                        f32::max,
                    )
                    .min(tk.r(MAX_WORD));
                (word, widest)
            })
            .collect();
        if r_idx < entry.rows.len() {
            entry.rows[r_idx] = (r.clone(), dims);
        } else {
            entry.rows.push((r.clone(), dims));
        }
    }
    let mut min = entry.head_w.clone();
    let mut max = entry.head_w.clone();
    for (_, dims) in &entry.rows {
        for (k, &(word, widest)) in dims.iter().enumerate().take(cols) {
            min[k] = min[k].max(word);
            max[k] = max[k].max(widest);
        }
    }
    #[cfg(test)]
    {
        cache.table_cells_measured += measured;
    }
    #[cfg(not(test))]
    let _ = measured;
    for w in &mut min {
        *w += pad;
    }
    for w in &mut max {
        *w += pad;
    }
    (min, max)
}

/// `ChatCodeBlock`: a header with the language (or "Code") and Copy, over the code.
fn code_block(app: &App, tk: &Tk, copy_key: &str, lang: Option<&str>, code: &str) -> El {
    let is_copied = app
        .assistant
        .thread
        .copied
        .as_ref()
        .is_some_and(|(k, until)| k == copy_key && *until > app.clock);
    let label = if is_copied {
        t("assistant:message.copied")
    } else {
        t("assistant:message.copy")
    };
    let source = code.to_owned();
    let ck = copy_key.to_owned();
    let header = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .pl(tk.r(0.75))
        .pr(tk.r(0.375))
        .py(tk.r(0.25))
        .fill(tk.muted.alpha(0.5))
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border.alpha(tk.border.a * 0.6))
        .child(
            text(
                lang.map(str::to_owned)
                    .unwrap_or_else(|| t("assistant:message.code"))
                    .to_uppercase(),
            )
            .font(tk.t2xs(400.0).mono().tracking(0.025 * tk.r(0.694)))
            .color(tk.muted_fg)
            .grow(1.0),
        )
        .child(
            crate::ui::button::button(
                tk,
                format!("{copy_key}-btn"),
                crate::ui::button::Variant::Ghost,
                crate::ui::button::Size::Xs,
                Some(if is_copied { &I::CHECK } else { &I::COPY }),
                &label,
                true,
            )
            .help(label.clone())
            .on_press(move |a: &mut App, tx: &mut Tx| {
                crate::osleaks::clipboard::copy(a, tx, source.clone());
                super::mark_copied(a, tx, &ck);
            }),
        );
    col()
        .key(copy_key.to_owned())
        .w_full()
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout()
        .fill(tk.muted.alpha(0.7))
        .clip_rounded(tk.r(0.5))
        .child(header)
        .child(
            row().w_full().scroll_x().padding(tk.r(0.75)).child(
                text(code.to_owned())
                    .font(tk.txs(400.0).mono().lh(tk.r(0.75) * 1.625))
                    .color(tk.fg)
                    .selectable(true)
                    .copy_breaks(2, 2),
            ),
        )
}

/// A link in model output, pressed: app routes navigate in place; web pages open in the
/// system browser (the user's explicit action, as the web's `target="_blank"`).
pub fn open_link(app: &mut App, url: &str) {
    let url = url.trim();
    if url.starts_with('/') && !url.starts_with("//") {
        let path = url.split(['?', '#']).next().unwrap_or("");
        if ["/overview", "/reports", "/transactions", "/review"].contains(&path) {
            app.navigate(url);
        }
    } else if url.starts_with("https://") || url.starts_with("http://") {
        crate::txdetail::open_external(url);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_marks_links_and_images() {
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let p = inline("a **bold** `code` [Reports](/reports) and https://example.org.");
        assert_eq!(p.text, "a bold code Reports and https://example.org.");
        assert!(p.marks.contains(&(2, 6, Mark::Bold)));
        assert!(p.marks.contains(&(7, 11, Mark::Code)));
        assert_eq!(
            p.links,
            vec![
                (12, 19, "/reports".into()),
                (24, 43, "https://example.org".into())
            ]
        );
        let img = inline("![chart](https://example.org/a.png)");
        assert_eq!(img.text, "Open image: chart");
        assert_eq!(img.links[0].2, "https://example.org/a.png");
        assert_eq!(inline("![x](file:///etc/passwd)").links, vec![]);
        assert_eq!(inline("snake_case_name").text, "snake_case_name");
        assert_eq!(inline("\\*not\\*").text, "*not*");
    }

    /// An answer's blocks are one selection: Cmd+A takes all of it, and the copy keeps its
    /// paragraphs apart and its list markers.
    #[test]
    fn an_answer_selects_and_copies_as_a_whole() {
        fn answer(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            rune::col().size(600.0, 400.0).child(view(
                app,
                &tk,
                "m",
                "First paragraph.\n\nSecond **one**.\n\n- alpha\n- beta\n\n1. one\n2. two\n\nLast.",
                Look::Answer,
            ))
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "answer",
            (600.0, 400.0),
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime((600.0, 400.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..rune::Mods::default()
            },
        });
        rt.frame(0.0);
        assert_eq!(
            rt.selected_text().as_deref(),
            Some("First paragraph.\n\nSecond one.\n\n- alpha\n- beta\n\n1. one\n2. two\n\nLast.")
        );
    }

    #[test]
    fn cached_answer_tracks_streamed_text_and_copy_expiry() {
        fn answer(app: &App, _: &mut rune::Cx<App>) -> El {
            let content = if app.clock == 0.0 { "first" } else { "updated" };
            view(
                app,
                &app.tk(),
                "m",
                &format!("{content}\n\n```\nsample\n```"),
                Look::Answer,
            )
        }
        let size = (600.0, 400.0);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "answer",
            size,
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime(size, rune::Env::new(true, 1.0));
        let shows = |rt: &rune::Runtime<App>, label: &str| {
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(label))
        };
        rt.update(|a, _| a.clock = 0.0);
        rt.frame(0.0);
        assert!(shows(&rt, "first"));
        rt.update(|a, _| a.clock = 1.0);
        rt.frame(0.0);
        assert!(shows(&rt, "updated"));
        assert!(!shows(&rt, "first"));
        rt.update(|a, _| a.assistant.thread.copied = Some(("m-code-0".into(), 2.0)));
        rt.frame(0.0);
        assert!(shows(&rt, &t("assistant:message.copied")));
        rt.update(|a, _| a.clock = 2.0);
        rt.frame(0.0);
        assert!(shows(&rt, &t("assistant:message.copy")));
    }

    #[test]
    fn columns_size_like_a_browser_table() {
        // Everything fits unwrapped: each column its width, the rest spread in proportion.
        assert_eq!(
            column_widths(&[10.0, 20.0], &[40.0, 60.0], 200.0, 300.0),
            vec![80.0, 120.0]
        );
        // Not all unwrapped: the room past the narrowest goes to the column that wants it.
        assert_eq!(
            column_widths(&[20.0, 50.0, 60.0], &[20.0, 400.0, 60.0], 300.0, 300.0),
            vec![20.0, 220.0, 60.0]
        );
        // Not even the narrowest fit: the table scrolls, each column unwrapped up to the cap.
        assert_eq!(
            column_widths(&[100.0, 120.0, 40.0], &[300.0, 120.0, 180.0], 150.0, 200.0),
            vec![200.0, 120.0, 180.0]
        );
        // A column can't want less than its narrowest.
        assert_eq!(column_widths(&[50.0], &[10.0], 40.0, 200.0), vec![50.0]);
    }

    const TABLES: &str = "| # | Date | Description | Amount |\n| ---: | --- | --- | ---: |\n| 1 | 2025-03-11 | Kraken withdrawal to cold storage, most likely the 0.2499 BTC that arrived two hours later after the exchange batched it with other withdrawals | 0.25 BTC |\n| 2 | 2025-04-02 | Peg-in to Liquid | 0.1 BTC |\n\n| Date | Wallet | Type | Amount (BTC) | Price (EUR) | Value (EUR) | Cost basis (EUR) | Gain (EUR) | Holding period | Notes |\n| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | --- | --- |\n| 2025-01-04 | Cold storage | Buy | 0.12000000 | 92,410.11 | 11,089.21 | 11,089.21 | 0.00 | Neu | DCA |\n| 2025-03-11 | Kraken | Withdrawal | 0.25000000 | 78,002.50 | 19,500.63 | 17,850.00 | 1,650.63 | Neu | matched to cold storage |\n\n| Txid | Vout | Amount |\n| --- | ---: | ---: |\n| `3f9a1c0b7e2d4a6f8b1c3e5d7f9a0b2c4d6e8f0a1b3c5d7e9f1a2b4c6d8e0f1a` | 0 | 0.01 BTC |";

    /// Lays out [`TABLES`] in a column `w` points wide: per table, its viewport's width, its own
    /// width, and per row the cells' rects with the rect of the text inside each.
    #[allow(clippy::type_complexity)]
    fn lay_out(w: f32) -> Vec<(f32, f32, Vec<Vec<([f32; 4], [f32; 4], String)>>)> {
        thread_local!(static W: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) });
        W.with(|c| c.set(w));
        fn answer(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            col()
                .size(W.with(|c| c.get()), 1600.0)
                .child(view(app, &tk, "t", TABLES, Look::Answer))
        }
        let mut rt = rune::App::new(rune::AppSpec::new(
            "tables",
            (w, 1600.0),
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime((w, 1600.0), rune::Env::new(true, 1.0));
        for _ in 0..4 {
            rt.frame(1.0 / 60.0);
        }
        let els = rt.elements();
        let kids = |i: usize| -> Vec<usize> {
            (0..els.len())
                .filter(|&j| els[j].parent == Some(i))
                .collect()
        };
        (0..els.len())
            .filter(|&i| els[i].role == "table")
            .map(|t| {
                let viewport = els[t].parent.map(|v| els[v].rect[2]).unwrap_or(0.0);
                let rows = kids(t)
                    .into_iter()
                    .map(|r| {
                        kids(r)
                            .into_iter()
                            .map(|c| {
                                let text = kids(c)[0];
                                (
                                    els[c].rect,
                                    els[text].rect,
                                    els[text].text.clone().unwrap_or_default(),
                                )
                            })
                            .collect()
                    })
                    .collect();
                (viewport, els[t].rect[2], rows)
            })
            .collect()
    }

    /// Cell text wraps inside its column instead of drawing over the next one, columns follow
    /// their content, and only a table wider than the message scrolls.
    #[test]
    fn table_cells_wrap_inside_columns_sized_to_their_content() {
        for w in [1100.0, 720.0, 340.0] {
            let tables = lay_out(w);
            assert_eq!(tables.len(), 3, "{w}");
            for (n, (_, _, rows)) in tables.iter().enumerate() {
                for cells in rows {
                    for (k, (cell, text, s)) in cells.iter().enumerate() {
                        assert!(
                            text[0] >= cell[0] - 0.5
                                && text[0] + text[2] <= cell[0] + cell[2] + 0.5,
                            "{w}: table {n}: {s:?} draws outside its cell: {text:?} in {cell:?}"
                        );
                        if let Some((next, _, _)) = cells.get(k + 1) {
                            assert!(cell[0] + cell[2] <= next[0] + 0.5, "{w}: cells overlap");
                        }
                    }
                }
            }
            // The long-description table: `#` stays tight and the description wraps.
            let (viewport, table_w, rows) = &tables[0];
            let [num, _, desc, _] = [0, 1, 2, 3].map(|k| rows[1][k].0[2]);
            assert!(num * 3.0 < desc, "{w}: # {num} vs description {desc}");
            let one_line = rows[2][0].1[3];
            assert!(
                rows[1][2].1[3] > one_line * 1.5,
                "{w}: the description wraps"
            );
            assert!(table_w <= viewport, "{w}: it fits, it doesn't scroll");
            // The ten-column table, whose headers don't wrap, fits a wide message and scrolls in
            // a narrower one.
            let (viewport, table_w, rows) = &tables[1];
            assert_eq!(
                table_w > viewport,
                w < 1000.0,
                "{w}: {table_w} in {viewport}"
            );
            // Its cells stay on one line: the dates don't break at their hyphens, and as it
            // scrolls anyway, its notes aren't squeezed into a tall row.
            for cells in &rows[1..] {
                for (_, text, s) in cells {
                    if table_w > viewport || s.starts_with("2025") {
                        assert!(text[3] < one_line * 1.5, "{w}: {s:?} wraps");
                    }
                }
            }
            // A txid breaks inside its cell rather than widening the table past the page.
            let (viewport, table_w, rows) = &tables[2];
            if w > 500.0 {
                assert!(table_w <= viewport, "{w}: {table_w} in {viewport}");
            } else {
                assert!(rows[1][0].1[3] > one_line * 1.5, "{w}: the txid breaks");
            }
        }
    }

    #[test]
    fn incremental_parse_matches_full_parse_across_arbitrary_chunk_boundaries() {
        let rich_doc = concat!(
            "# Summary\r\n",
            "\r\n",
            "Intro paragraph with `code` and a pipe | not a table.\r\n",
            "Second line of intro.\r\n",
            "\r\n",
            "| Date | Wallet | Amount |\r\n",
            "| --- | --- | ---: |\r\n",
            "| 2025-01-01 | Cold | 0.5 BTC |\r\n",
            "| 2025-02-01 | Hot | 0.1 BTC |\r\n",
            "Trailing line after table without blank line.\n",
            "\n",
            "```rust\n",
            "fn main() {\n",
            "    println!(\"```not a close\");\n",
            "}\n",
            "```\n",
            "\n",
            "~~~text\n",
            "tilde fence\n",
            "~~~\n",
            "\n",
            "- first item\n",
            "  lazy continuation\n",
            "\n",
            "  indented continuation paragraph\n",
            "\n",
            "- second item\n",
            "1. ordered switches list\n",
            "2. second ordered\n",
            "\n",
            "> quoted line one\n",
            "> quoted line two\n",
            "\n",
            "---\n",
            "\n",
            "Final paragraph with [Reports](/reports) and https://example.org.\n",
        );

        for step in [1usize, 3, 7, 19] {
            let mut cache = Cache::default();
            let mut end = 0usize;
            let mut chunk_count = 0usize;
            while end < rich_doc.len() {
                let mut next = (end + step).min(rich_doc.len());
                while next < rich_doc.len() && !rich_doc.is_char_boundary(next) {
                    next += 1;
                }
                end = next;
                chunk_count += 1;
                let prefix = &rich_doc[..end];
                let (_, cached) = cache.blocks_for("stream", prefix);
                let got: Vec<Block> = cached.iter().map(|b| b.block.clone()).collect();
                let expected = parse(prefix);
                assert_eq!(
                    got, expected,
                    "mismatch at step={step} end={end} prefix={prefix:?}"
                );
            }
            let doc = &cache.doc;
            // Full re-parsing on every chunk would parse roughly chunk_count * len / 2 bytes.
            // Freezing completed blocks keeps cumulative parsed bytes far below quadratic.
            let quadratic = rich_doc.len() * chunk_count / 2;
            assert!(
                doc.parsed_bytes * 4 < quadratic,
                "step={step}: parsed_bytes={} expected much less than quadratic={quadratic}",
                doc.parsed_bytes
            );
        }
    }

    #[test]
    fn growing_answer_preserves_table_measurements_selection_links_and_invalidation() {
        thread_local! {
            static DOC: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
            static WIDTH: std::cell::Cell<f32> = const { std::cell::Cell::new(720.0) };
        }
        fn answer(app: &App, _cx: &mut rune::Cx<App>) -> El {
            let tk = app.tk();
            let content = DOC.with(|d| d.borrow().clone());
            let w = WIDTH.with(|c| c.get());
            col().w_full().child(col().size(w, 1200.0).child(view(
                app,
                &tk,
                "stream",
                &content,
                Look::Answer,
            )))
        }

        let original_lang = crate::i18n::lang();
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "stream-md",
            (720.0, 1200.0),
            crate::app::tests::quiet_app,
            answer,
        ))
        .headless_runtime((720.0, 1200.0), rune::Env::new(true, 1.0));

        // Phase 1: stream a table row-by-row, then freeze it with trailing paragraphs and code blocks.
        let mut content = String::from(
            "## Portfolio\n\n| Date | Wallet | Amount |\n| --- | --- | ---: |\n| 2025-01-01 | Cold | 0.5 BTC |\n",
        );
        DOC.with(|d| *d.borrow_mut() = content.clone());
        rt.frame(0.0);
        rt.frame(0.0);
        let after_row1 = rt
            .state
            .assistant
            .thread
            .md_cache
            .borrow()
            .table_cells_measured;
        assert_eq!(after_row1, 6, "3 header cells + 3 body cells");

        // Appending a second row measures only the 3 new cells, not the header or row 1.
        content.push_str("| 2025-02-01 | Hot wallet with a long description that must wrap when the panel shrinks | 0.2 BTC |\n");
        DOC.with(|d| *d.borrow_mut() = content.clone());
        rt.update(|_, _| {});
        rt.frame(0.0);
        let after_row2 = rt
            .state
            .assistant
            .thread
            .md_cache
            .borrow()
            .table_cells_measured;
        assert_eq!(after_row2 - after_row1, 3);

        // Appending paragraphs, links, and two code blocks after the table must not remeasure it.
        let chunks = [
            "\nSee [Reports](/reports) for details.\n\n",
            "```rust\nlet a = 1;\n```\n\n",
            "```rust\nlet b = 2;\n```\n\n",
            "- alpha\n\n  continuation\n\n- beta\n",
        ];
        for chunk in chunks {
            content.push_str(chunk);
            DOC.with(|d| *d.borrow_mut() = content.clone());
            rt.update(|_, _| {});
            rt.frame(0.0);
        }
        let after_stream = rt
            .state
            .assistant
            .thread
            .md_cache
            .borrow()
            .table_cells_measured;
        assert_eq!(
            after_stream, after_row2,
            "frozen table must not be remeasured as later blocks stream"
        );

        // Resizing width reflows table columns without re-measuring cached cells.
        let table_width = |rt: &rune::Runtime<App>| {
            let els = rt.elements();
            let table = els.iter().find(|e| e.role == "table").unwrap();
            let viewport = els[table.parent.unwrap()].rect[2];
            assert!(
                table.rect[2] <= viewport + 0.5,
                "table {} in {viewport}",
                table.rect[2]
            );
            table.rect[2]
        };
        let wide = table_width(&rt);
        WIDTH.with(|c| c.set(420.0));
        rt.update(|_, _| {});
        rt.frame(0.0);
        rt.frame(0.0);
        let narrow = table_width(&rt);
        assert!(
            wide > 420.0 && narrow <= 420.0,
            "table resized from {wide} to {narrow}"
        );
        assert_eq!(
            rt.state
                .assistant
                .thread
                .md_cache
                .borrow()
                .table_cells_measured,
            after_stream,
            "width resize should reuse cached cell widths"
        );

        // Link navigation works on incrementally streamed paragraphs.
        rt.update(|a, _| {
            a.onboarding.identity = Some(crate::onboarding::model::Identity {
                name: "Test".into(),
                ..Default::default()
            });
            open_link(a, "/reports");
        });
        assert_eq!(rt.state.route.path(), "/reports");

        // Copy feedback on the second code block leaves the first code block untouched.
        rt.update(|a, _| {
            a.clock = 0.0;
            a.assistant.thread.copied = Some(("stream-code-2".into(), 5.0));
        });
        rt.frame(0.0);
        let copy_label = t("assistant:message.copy");
        let copied_label = t("assistant:message.copied");
        let copy_count = rt
            .elements()
            .iter()
            .filter(|e| e.text.as_deref() == Some(copy_label.as_str()))
            .count();
        let copied_count = rt
            .elements()
            .iter()
            .filter(|e| e.text.as_deref() == Some(copied_label.as_str()))
            .count();
        assert_eq!(copy_count, 1);
        assert_eq!(copied_count, 1);

        // Theme, scale, and language changes invalidate cleanly.
        let prev_measured = rt
            .state
            .assistant
            .thread
            .md_cache
            .borrow()
            .table_cells_measured;
        rt.update(|a, _| a.prefs.scale = 1.25);
        rt.frame(0.0);
        assert!(
            rt.state
                .assistant
                .thread
                .md_cache
                .borrow()
                .table_cells_measured
                > prev_measured,
            "scale change must remeasure table cells"
        );
        rt.update(|a, _| a.prefs.theme = crate::app::ThemeMode::Light);
        rt.frame(0.0);
        crate::i18n::set_lang(crate::i18n::Lang::De);
        rt.update(|_, _| {});
        rt.frame(0.0);
        let de_copy = t("assistant:message.copy");
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some(de_copy.as_str())),
            "language change must update code block labels"
        );
        crate::i18n::set_lang(original_lang);

        // Cmd+A selection after incremental streaming matches all streamed text.
        rt.key(rune::KeyEvent {
            key: rune::Key::Command('a'),
            mods: rune::Mods {
                cmd: true,
                ..rune::Mods::default()
            },
        });
        rt.frame(0.0);
        let selected = rt.selected_text().unwrap_or_default();
        assert!(selected.contains("Portfolio"));
        assert!(selected.contains("See Reports for details."));
        assert!(selected.contains("let a = 1;"));
        assert!(selected.contains("let b = 2;"));
        assert!(selected.contains("- alpha"));
        assert!(selected.contains("- beta"));
    }
}
