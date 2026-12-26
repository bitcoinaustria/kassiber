//! What a workbook names on chain: transaction ids, addresses, Lightning
//! invoices, blocks and links, each with every place it was found.
//!
//! Validation is `identify`'s. A link's raw target stays in this module: the
//! model-facing views name a link by its reference, its class and its host,
//! never by its text, because a path or a query string can be a credential.
//! Nothing is fetched.
use super::{structure, Cell, CellKind, Hyperlink, Range, Workbook};
use crate::identify;
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::OnceLock;

/// Leading zero bits past which a bare 64-hex value reads as a block hash:
/// every mainnet block has at least this many, and a transaction id has them
/// once in four billion.
const BLOCK_ZERO_BITS: usize = 32;
const BLOCK_SEGMENTS: [&str; 7] = [
    "block",
    "blocks",
    "block-hash",
    "blockhash",
    "block_hash",
    "blockheader",
    "block-header",
];
const HEIGHT_SEGMENTS: [&str; 7] = [
    "block",
    "blocks",
    "block-height",
    "blockheight",
    "block_height",
    "height",
    "block-index",
];
const TRANSACTION_SEGMENTS: [&str; 8] = [
    "tx",
    "txs",
    "txid",
    "transaction",
    "transactions",
    "rawtx",
    "tx-hash",
    "txhash",
];
/// Path endings that make a link a document rather than a page.
const DOCUMENT_EXTENSIONS: [&str; 24] = [
    "pdf", "png", "jpg", "jpeg", "gif", "webp", "tif", "tiff", "bmp", "heic", "svg", "doc", "docx",
    "odt", "rtf", "xls", "xlsx", "xlsm", "ods", "csv", "txt", "xml", "eml", "zip",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    CellText,
    LinkTarget,
    Formula,
    Comment,
}
impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CellText => "cell_text",
            Self::LinkTarget => "link_target",
            Self::Formula => "formula",
            Self::Comment => "comment",
        }
    }
}

/// Where an artefact was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// 1-based, as `Sheet::index`.
    pub sheet_index: usize,
    pub range: Range,
    pub via: Via,
    /// The reference of the link it was read out of, if it came from one.
    pub link: Option<String>,
    /// That link's host.
    pub host: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Txid {
    pub txid: String,
    pub sources: Vec<Source>,
}

/// What a validated address is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddressKind {
    /// `bitcoin` or `liquid`.
    pub chain: &'static str,
    /// `main`, `test` (testnet and signet share their prefixes) or `regtest`.
    pub network: &'static str,
    /// `p2pkh`, `p2sh`, `p2wpkh`, `p2wsh`, `p2tr`, `witness_unknown` or
    /// `unknown`.
    pub script_type: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub address: String,
    pub kind: AddressKind,
    pub sources: Vec<Source>,
}

/// A BOLT11 invoice by what it names; the invoice itself is not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invoice {
    pub payment_hash: String,
    pub network: &'static str,
    /// `identify::display_invoice`: a short stand-in.
    pub shown: String,
    pub sources: Vec<Source>,
}

/// A block by hash or by height, as a link or a cell names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub hash: Option<String>,
    pub height: Option<u64>,
    pub sources: Vec<Source>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkClass {
    ExplorerTx,
    ExplorerAddress,
    ExplorerBlock,
    Document,
    Web,
    /// Not a web address: a mail link or a path without a document ending.
    Other,
}
impl LinkClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExplorerTx => "explorer_tx",
            Self::ExplorerAddress => "explorer_address",
            Self::ExplorerBlock => "explorer_block",
            Self::Document => "document",
            Self::Web => "web",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    /// `L1`, `L2` … in sheet, row, column order of first appearance: the same
    /// file always gives the same references.
    pub reference: String,
    pub class: LinkClass,
    pub host: Option<String>,
    /// The document ending of the path, lowercase, without its dot.
    pub extension: Option<String>,
    pub has_query: bool,
    /// The text shown for the link, unless that text is itself a link.
    pub display: Option<String>,
    target: String,
    pub sources: Vec<Source>,
}
impl Link {
    /// The raw target. Not for model-facing output.
    pub fn target(&self) -> &str {
        &self.target
    }
}

/// Something written like an address or an invoice that does not validate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalid {
    /// `address` or `lightning_invoice`.
    pub kind: &'static str,
    pub text: String,
    pub reason: &'static str,
    pub sources: Vec<Source>,
}

#[derive(Default)]
pub struct Artifacts {
    pub txids: Vec<Txid>,
    pub addresses: Vec<Address>,
    pub invoices: Vec<Invoice>,
    pub blocks: Vec<Block>,
    pub links: Vec<Link>,
    pub invalid: Vec<Invalid>,
    /// Watch-only key material: extended public keys and descriptors
    /// (`keys`). Its text never reaches a model-facing view.
    pub keys: Vec<super::keys::Key>,
    /// Signing material, counted and masked, never kept.
    pub signing: Vec<super::keys::Signing>,
    /// The text of each signing find and what it is masked as.
    secrets: Vec<(String, &'static str)>,
    /// `(sheet, row, column)` of cells that form a word list.
    pub(super) masked_cells: std::collections::BTreeSet<(usize, usize, usize)>,
    by_target: BTreeMap<String, usize>,
    relative_targets: Option<Result<regex::Regex, ()>>,
}
impl Artifacts {
    /// Everything `workbook` names, de-duplicated, in order of first
    /// appearance.
    pub fn extract(workbook: &Workbook) -> Self {
        let mut scan = Scan::default();
        // A relative target can appear in another cell or in the display text.
        // Match before token extraction and truncation. Fail closed if too large.
        let relative: std::collections::BTreeSet<_> = workbook
            .sheets
            .iter()
            .flat_map(|s| &s.hyperlinks)
            .filter_map(|l| l.target.as_deref())
            .map(kassiber_pytext::strip)
            .filter(|s| !s.is_empty() && !s.contains("://"))
            .chain(workbook.sheets.iter().flat_map(|sheet| {
                sheet.private_link_cells.iter().filter_map(|&(r, c)| {
                    let part = kassiber_pytext::strip(&sheet.cell(r, c)?.text);
                    // A small numeric operand (e.g. invoice line 1) is private
                    // at its source, not a substring of every date and amount.
                    (!part.is_empty()
                        && !(part.len() < 8 && part.bytes().all(|b| b.is_ascii_digit())))
                    .then_some(part)
                })
            }))
            .collect();
        if !relative.is_empty() {
            scan.out.relative_targets = Some(
                if relative.iter().map(|s| s.len()).sum::<usize>() > 256 * 1024 {
                    Err(())
                } else {
                    let pattern = relative
                        .iter()
                        .rev()
                        .map(|s| regex::escape(s))
                        .collect::<Vec<_>>()
                        .join("|");
                    regex::Regex::new(&pattern).map_err(|_| ())
                },
            );
        }
        for sheet in &workbook.sheets {
            let mut events: Vec<(usize, usize, u8, Event)> = vec![];
            for (row, cells) in &sheet.rows {
                for (column, cell) in cells {
                    events.push((*row, *column, 0, Event::Cell(cell)));
                }
            }
            for link in &sheet.hyperlinks {
                events.push((
                    link.range.first_row,
                    link.range.first_column,
                    if link.formula { 1 } else { 2 },
                    Event::Link(link),
                ));
            }
            for comment in &sheet.comments {
                events.push((comment.row, comment.column, 3, Event::Text(&comment.text)));
            }
            events.sort_by_key(|(row, column, phase, _)| (*row, *column, *phase));
            for (row, column, _, event) in events {
                let at = |via| Source {
                    sheet_index: sheet.index,
                    range: Range::cell(row, column),
                    via,
                    link: None,
                    host: None,
                };
                match event {
                    Event::Cell(cell) => {
                        if cell.kind == CellKind::Text {
                            let labelled = sheet
                                .structure
                                .label(row, column)
                                .is_some_and(structure::address_label);
                            scan.text(&cell.text, &at(Via::CellText), labelled, true);
                        }
                        // A formula's string literals; its links come from
                        // the sheet's link list.
                        if let Some(formula) = &cell.formula {
                            let link = super::link_expression(formula);
                            for literal in formula.split('"').skip(1).step_by(2) {
                                if link {
                                    scan.keys.text(literal, &at(Via::Formula));
                                } else {
                                    scan.text(literal, &at(Via::Formula), false, false);
                                }
                            }
                        }
                    }
                    Event::Link(link) => {
                        if let Some(target) = &link.target {
                            let via = if link.formula {
                                Via::Formula
                            } else {
                                Via::LinkTarget
                            };
                            let source = Source {
                                range: link.range,
                                ..at(via)
                            };
                            scan.link(target, &source, Some(&link.display));
                        }
                    }
                    Event::Text(text) => scan.text(text, &at(Via::Comment), false, true),
                }
            }
            scan.keys.word_cells(sheet);
        }
        let mut out = scan.out;
        out.keys = scan.keys.keys;
        out.signing = scan.keys.signing;
        out.secrets = scan.keys.secrets;
        out.masked_cells = scan.keys.masked_cells;
        out
    }
    /// Whether the workbook holds material that can spend bitcoin, in a cell,
    /// a sheet name, a comment, a link or spread over adjoining cells.
    /// `spends` judges one text.
    pub(crate) fn holds_signing_material(
        &self,
        workbook: &Workbook,
        spends: impl Fn(&str) -> bool,
    ) -> bool {
        self.signing
            .iter()
            .any(|found| found.kind != "bip39_word_list")
            || workbook.sheets.iter().any(|sheet| {
                let mut spread = String::new();
                for (sheet_index, row, column) in &self.masked_cells {
                    if *sheet_index == sheet.index {
                        if let Some(cell) = sheet.cell(*row, *column) {
                            spread.push_str(&cell.text);
                            spread.push(' ');
                        }
                    }
                }
                super::keys::recovery_phrase(&spread)
                    || spends(&sheet.name)
                    || sheet.comments.iter().any(|comment| {
                        spends(&comment.text) || comment.by.as_deref().is_some_and(&spends)
                    })
                    || sheet.hyperlinks.iter().any(|link| {
                        [&link.target, &link.location]
                            .into_iter()
                            .flatten()
                            .any(|text| spends(text))
                            || spends(&link.display)
                    })
                    || sheet
                        .rows
                        .values()
                        .flat_map(|row| row.values())
                        .any(|cell| {
                            spends(&cell.text) || cell.formula.as_deref().is_some_and(&spends)
                        })
            })
    }
    /// Copies and ledger imports retain original bytes or unmasked text.
    /// Include non-cell text that does not participate in key matching.
    pub(crate) fn contains_wallet_material(&self, workbook: &Workbook) -> bool {
        let sensitive = |text: &str| !super::keys::scan(text).is_empty();
        !self.signing.is_empty()
            || !self.keys.is_empty()
            || workbook.sheets.iter().any(|sheet| {
                sensitive(&sheet.name)
                    || sheet.comments.iter().any(|comment| {
                        sensitive(&comment.text) || comment.by.as_deref().is_some_and(sensitive)
                    })
                    || sheet.hyperlinks.iter().any(|link| {
                        link.target.as_deref().is_some_and(sensitive)
                            || link.location.as_deref().is_some_and(sensitive)
                            || sensitive(&link.display)
                    })
                    || sheet
                        .rows
                        .values()
                        .flat_map(|row| row.values())
                        .any(|cell| {
                            cell.formula.as_deref().is_some_and(sensitive)
                                || cell.number_format.as_deref().is_some_and(sensitive)
                                || sensitive(&cell.text)
                        })
            })
    }

    /// The key `reference` (`K3`) names.
    pub fn key(&self, reference: &str) -> Option<&super::keys::Key> {
        let ordinal: usize = reference.strip_prefix('K')?.parse().ok()?;
        self.keys
            .get(ordinal.checked_sub(1)?)
            .filter(|key| key.reference == reference)
    }
    /// `text` with the signing material this file holds masked: the secret
    /// floor does not know a test-network WIF key or a word list.
    pub fn without_secrets(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (secret, placeholder) in &self.secrets {
            if out.contains(secret.as_str()) {
                out = out.replace(secret.as_str(), placeholder);
            }
        }
        out
    }
    /// Whether the cell is part of a word list split across cells.
    pub fn masked_cell(&self, sheet_index: usize, row: usize, column: usize) -> bool {
        self.masked_cells.contains(&(sheet_index, row, column))
    }
    pub fn link(&self, reference: &str) -> Option<&Link> {
        let ordinal: usize = reference.strip_prefix('L')?.parse().ok()?;
        self.links
            .get(ordinal.checked_sub(1)?)
            .filter(|link| link.reference == reference)
    }
    /// The raw target of a link, by its reference. Not for model-facing
    /// output.
    pub fn link_target(&self, reference: &str) -> Option<&str> {
        self.link(reference).map(Link::target)
    }
    pub(super) fn has_relative(&self, text: &str) -> bool {
        match &self.relative_targets {
            None => false,
            Some(Ok(re)) => re.is_match(text),
            Some(Err(_)) => true,
        }
    }
    pub(super) fn mask_relative(&self, text: &str) -> String {
        match &self.relative_targets {
            None => text.to_owned(),
            Some(Ok(re)) => re
                .replace_all(text, |m: &regex::Captures<'_>| {
                    self.link_reference(&m[0]).map_or_else(
                        || "[withheld]".into(),
                        |reference| format!("[link {reference}]"),
                    )
                })
                .into_owned(),
            Some(Err(_)) => "[withheld]".into(),
        }
    }
    /// The reference of the link whose raw target is `target`.
    pub fn link_reference(&self, target: &str) -> Option<&str> {
        self.by_target
            .get(target)
            .map(|at| self.links[*at].reference.as_str())
    }
}

enum Event<'a> {
    Cell(&'a Cell),
    Link(&'a Hyperlink),
    Text(&'a str),
}

fn pattern(cell: &'static OnceLock<regex::Regex>, source: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(source).expect("static pattern"))
}

/// Where the web-style addresses (`scheme://…`) of `text` are.
pub(super) fn url_spans(text: &str) -> Vec<(usize, usize)> {
    static CELL: OnceLock<regex::Regex> = OnceLock::new();
    if !text.contains("://") {
        return vec![];
    }
    pattern(&CELL, r#"[A-Za-z][A-Za-z0-9+.\-]{1,15}://[^\s<>"']+"#)
        .find_iter(text)
        .map(|found| {
            let trimmed = found
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
            (found.start(), found.start() + trimmed.len())
        })
        .collect()
}

pub(super) fn without_urls(text: &str, spans: &[(usize, usize)]) -> String {
    let mut rest = text.as_bytes().to_vec();
    for &(start, end) in spans {
        rest[start..end].fill(b' ');
    }
    String::from_utf8(rest).expect("only complete URL spans were replaced")
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && identify::txid_token(text)
}
pub(super) fn zero_bits(hash: &str) -> usize {
    let mut bits = 0;
    for digit in hash.chars().map(|c| c.to_digit(16).unwrap_or(0)) {
        if digit == 0 {
            bits += 4;
        } else {
            return bits + digit.leading_zeros() as usize - 28;
        }
    }
    bits
}

fn script_type(script: &str) -> &'static str {
    match (script.len(), script) {
        (44, s) if s.starts_with("0014") => "p2wpkh",
        (68, s) if s.starts_with("0020") => "p2wsh",
        (68, s) if s.starts_with("5120") => "p2tr",
        (50, s) if s.starts_with("76a914") => "p2pkh",
        (46, s) if s.starts_with("a914") => "p2sh",
        (_, s) if s.starts_with('5') || s.starts_with("60") => "witness_unknown",
        _ => "unknown",
    }
}

/// What `text` is, if it is a valid address: Bitcoin through
/// `identify::address_script`, Liquid segwit through its own decoder.
pub fn address(text: &str) -> Option<AddressKind> {
    if !(14..=150).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| lower.starts_with(p));
    if identify::detect_chain(text) == "liquid" {
        let script = elements_miniscript::elements::Address::from_str(text)
            .ok()?
            .script_pubkey();
        let script: String = script
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        return Some(AddressKind {
            chain: "liquid",
            network: if starts(&["lq1", "ex1"]) {
                "main"
            } else if starts(&["tlq1", "tex1"]) {
                "test"
            } else {
                "regtest"
            },
            script_type: script_type(&script),
        });
    }
    let bech32 = identify::detect_chain(text) == "bitcoin";
    // Base58 is tried only for what is shaped like it: a checksum over every
    // word of a sheet would be wasted work.
    if !bech32 && !((25..=35).contains(&text.len()) && text.starts_with(['1', '3', 'm', 'n', '2']))
    {
        return None;
    }
    let script = identify::address_script(text)?;
    Some(AddressKind {
        chain: "bitcoin",
        network: if bech32 {
            if lower.starts_with("bc1") {
                "main"
            } else if lower.starts_with("bcrt1") {
                "regtest"
            } else {
                "test"
            }
        } else if text.starts_with(['1', '3']) {
            "main"
        } else {
            "test"
        },
        script_type: script_type(&script),
    })
}

struct Target<'a> {
    web: bool,
    host: Option<String>,
    path: &'a str,
    query: Option<&'a str>,
}
/// The parts of a link target. Anything without `scheme://` is a path.
fn target(raw: &str) -> Target<'_> {
    let rest = raw.split('#').next().unwrap_or_default();
    let (rest, query) = match rest.split_once('?') {
        Some((rest, query)) => (rest, Some(query)),
        None => (rest, None),
    };
    let Some((scheme, after)) = rest.split_once("://").filter(|(scheme, _)| {
        !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    }) else {
        return Target {
            web: false,
            host: None,
            path: rest,
            query,
        };
    };
    let (authority, path) = match after.find('/') {
        Some(at) => after.split_at(at),
        None => (after, ""),
    };
    // Credentials in the authority are never part of the host.
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    };
    let host = if super::keys::scan(host).is_empty() {
        host.trim_end_matches('.').to_lowercase()
    } else {
        String::new()
    };
    let named = !host.is_empty()
        && host.chars().count() <= 253
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || ".-_[]:".contains(c));
    Target {
        web: ["http", "https"].contains(&scheme.to_ascii_lowercase().as_str()),
        host: named.then_some(host),
        path,
        query,
    }
}

// Even a route named /tx/ can carry a private access token on a document host.
fn explorer_identifiers(parts: &Target<'_>) -> Vec<Found> {
    if !parts.web
        || !matches!(
            parts.host.as_deref(),
            Some(
                "mempool.space"
                    | "blockstream.info"
                    | "blockchair.com"
                    | "blockchain.info"
                    | "www.blockchain.com"
            )
        )
    {
        return vec![];
    }
    // (the segment or query name before it, the value)
    let mut segments: Vec<(String, &str)> = vec![];
    let mut before = String::new();
    for segment in parts.path.split('/').filter(|s| !s.is_empty()) {
        segments.push((before, segment));
        before = segment.to_ascii_lowercase();
    }
    for pair in parts
        .query
        .into_iter()
        .flat_map(|query| query.split('&'))
        .filter(|pair| !pair.is_empty())
    {
        let (name, value) = pair.split_once('=').unwrap_or(("", pair));
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "txid" | "transaction" | "tx" | "address" | "block"
        ) {
            segments.push((name.to_ascii_lowercase(), value));
        }
    }
    // A share token can itself look like a transaction id. Ignore fragments.
    let mut found = vec![];
    for (before, segment) in &segments {
        // `<txid>:<output>` names the transaction.
        let value = match segment.split_once(':') {
            Some((id, output)) if hex64(id) && output.bytes().all(|b| b.is_ascii_digit()) => id,
            _ => segment,
        };
        // Opaque share ids and API tokens are often 64 hex digits.
        // Only a named explorer field gives a hash its meaning.
        if hex64(value)
            && !TRANSACTION_SEGMENTS.contains(&before.as_str())
            && !BLOCK_SEGMENTS.contains(&before.as_str())
        {
            continue;
        }
        if !value.is_empty()
            && value.len() <= 8
            && value.bytes().all(|b| b.is_ascii_digit())
            && HEIGHT_SEGMENTS.contains(&before.as_str())
        {
            found.push(Found::Block(None, value.parse().ok()));
        } else if (hex64(value)
            || matches!(before.as_str(), "address" | "addr" | "addresses")
                && address(value).is_some())
            && value.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            found.extend(token(value, Some(before.as_str())));
        }
    }
    found
}

pub(super) fn public_link_values(url: &str) -> std::collections::BTreeSet<String> {
    explorer_identifiers(&target(url))
        .into_iter()
        .filter_map(|item| match item {
            Found::Txid(id) | Found::Block(Some(id), _) | Found::Address(id, _) => Some(id),
            _ => None,
        })
        .collect()
}

pub(super) enum Found {
    Txid(String),
    Block(Option<String>, Option<u64>),
    Address(String, AddressKind),
    Invoice(String, &'static str, String),
    Invalid(&'static str, String, &'static str),
}

/// What one run of letters and digits is. `after` is the path segment or
/// query name before it, inside a link.
pub(super) fn token(run: &str, after: Option<&str>) -> Option<Found> {
    if hex64(run) {
        let hash = run.to_ascii_lowercase();
        if hash.bytes().all(|b| b == b'0') {
            return None;
        }
        let block = after.is_some_and(|name| BLOCK_SEGMENTS.contains(&name))
            || zero_bits(&hash) >= BLOCK_ZERO_BITS
                && !after.is_some_and(|name| TRANSACTION_SEGMENTS.contains(&name));
        return Some(if block {
            Found::Block(Some(hash), None)
        } else {
            Found::Txid(hash)
        });
    }
    if run.len() >= 20 && identify::bolt11(run) {
        let shown = identify::display_invoice(run);
        return Some(match identify::decode_invoice(run) {
            Some(invoice) => Found::Invoice(invoice.payment_hash, invoice.network, shown),
            None => Found::Invalid("lightning_invoice", shown, "not_a_valid_lightning_invoice"),
        });
    }
    if let Some(kind) = address(run) {
        return Some(Found::Address(identify::address_key(run), kind));
    }
    // Written as a segwit address, but the checksum or the program is wrong.
    let lower = run.to_ascii_lowercase();
    let chain = identify::detect_chain(run);
    let segwit = chain == "bitcoin" && run.len() >= 14 || chain == "liquid" && run.len() >= 40;
    (segwit
        && lower
            .split_once('1')
            .is_some_and(|(_, data)| data.len() >= 8))
    .then(|| Found::Invalid("address", run.to_owned(), "checksum_or_format_invalid"))
}

fn runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|run| run.len() >= 14)
}

#[derive(Default)]
struct Scan {
    out: Artifacts,
    txids: BTreeMap<String, usize>,
    addresses: BTreeMap<String, usize>,
    invoices: BTreeMap<String, usize>,
    blocks: BTreeMap<String, usize>,
    invalid: BTreeMap<(&'static str, String), usize>,
    keys: super::keys::Found,
}
fn note(sources: &mut Vec<Source>, source: &Source) {
    if sources.last() != Some(source) {
        sources.push(source.clone());
    }
}
impl Scan {
    fn found(&mut self, found: Found, source: &Source) {
        match found {
            Found::Txid(txid) => {
                let at = *self.txids.entry(txid.clone()).or_insert_with(|| {
                    self.out.txids.push(Txid {
                        txid,
                        sources: vec![],
                    });
                    self.out.txids.len() - 1
                });
                note(&mut self.out.txids[at].sources, source);
            }
            Found::Block(hash, height) => {
                let key = hash
                    .clone()
                    .unwrap_or_else(|| format!("height:{}", height.unwrap_or_default()));
                let at = *self.blocks.entry(key).or_insert_with(|| {
                    self.out.blocks.push(Block {
                        hash,
                        height,
                        sources: vec![],
                    });
                    self.out.blocks.len() - 1
                });
                note(&mut self.out.blocks[at].sources, source);
            }
            Found::Address(address, kind) => {
                let at = *self.addresses.entry(address.clone()).or_insert_with(|| {
                    self.out.addresses.push(Address {
                        address,
                        kind,
                        sources: vec![],
                    });
                    self.out.addresses.len() - 1
                });
                note(&mut self.out.addresses[at].sources, source);
            }
            Found::Invoice(payment_hash, network, shown) => {
                let at = *self
                    .invoices
                    .entry(payment_hash.clone())
                    .or_insert_with(|| {
                        self.out.invoices.push(Invoice {
                            payment_hash,
                            network,
                            shown,
                            sources: vec![],
                        });
                        self.out.invoices.len() - 1
                    });
                note(&mut self.out.invoices[at].sources, source);
            }
            Found::Invalid(kind, text, reason) => {
                let at = *self.invalid.entry((kind, text.clone())).or_insert_with(|| {
                    self.out.invalid.push(Invalid {
                        kind,
                        text,
                        reason,
                        sources: vec![],
                    });
                    self.out.invalid.len() - 1
                });
                note(&mut self.out.invalid[at].sources, source);
            }
        }
    }

    /// Free text: its links, then every run of letters and digits outside
    /// them. `labelled` says the cell sits under an address label, where a
    /// single unrecognised value is reported as an invalid address.
    fn text(&mut self, text: &str, source: &Source, labelled: bool, links: bool) {
        if text.len() < 14 {
            return;
        }
        let spans = url_spans(text);
        let mut rest = without_urls(text, &spans);
        if links {
            for &(start, end) in &spans {
                self.link(&text[start..end], source, None);
            }
        }
        let mut recognised = !spans.is_empty();
        // Keys and signing material first: their parts are not addresses.
        if let Some(blanked) = self.keys.text(&rest, source) {
            rest = blanked;
            recognised = true;
        }
        if self.out.relative_targets.is_some() {
            let masked = self.out.mask_relative(&rest);
            recognised |= masked != rest;
            rest = masked;
        }
        for run in runs(&rest) {
            if let Some(found) = token(run, None) {
                recognised = true;
                self.found(found, source);
            }
        }
        let whole = kassiber_pytext::strip(text);
        if labelled
            && !recognised
            && whole.len() >= 20
            && whole.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            self.found(
                Found::Invalid("address", whole.to_owned(), "not_a_valid_address"),
                source,
            );
        }
    }

    /// A link target: the link itself, and identifiers in its path or named explorer parameters.
    fn link(&mut self, raw: &str, source: &Source, display: Option<&str>) {
        let raw = kassiber_pytext::strip(raw);
        if raw.is_empty() {
            return;
        }
        let mut parts = target(raw);
        let found = explorer_identifiers(&parts);
        if parts
            .host
            .as_deref()
            .is_some_and(|host| self.out.has_relative(host))
        {
            parts.host = None;
        }
        let extension = parts
            .path
            .rsplit('/')
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .map(|(_, extension)| extension.to_ascii_lowercase())
            .filter(|extension| DOCUMENT_EXTENSIONS.contains(&extension.as_str()));
        let any = |test: fn(&Found) -> bool| found.iter().any(test);
        let class = if any(|f| matches!(f, Found::Txid(_))) {
            LinkClass::ExplorerTx
        } else if any(|f| matches!(f, Found::Address(..))) {
            LinkClass::ExplorerAddress
        } else if any(|f| matches!(f, Found::Block(..))) {
            LinkClass::ExplorerBlock
        } else if extension.is_some() {
            LinkClass::Document
        } else if parts.web {
            LinkClass::Web
        } else {
            LinkClass::Other
        };
        let at = match self.out.by_target.get(raw) {
            Some(at) => *at,
            None => {
                let at = self.out.links.len();
                self.out.by_target.insert(raw.to_owned(), at);
                self.out.links.push(Link {
                    reference: format!("L{}", at + 1),
                    class,
                    host: parts.host.clone(),
                    extension,
                    has_query: parts.query.is_some(),
                    display: None,
                    target: raw.to_owned(),
                    sources: vec![],
                });
                at
            }
        };
        let link = &mut self.out.links[at];
        if link.display.is_none() {
            link.display = display
                .map(kassiber_pytext::strip)
                .filter(|text| !text.is_empty() && url_spans(text).is_empty())
                .map(str::to_owned);
        }
        note(&mut link.sources, source);
        let inside = Source {
            link: Some(link.reference.clone()),
            host: parts.host,
            ..source.clone()
        };
        for found in found {
            // A link that fails to validate is still only a link.
            if !matches!(found, Found::Invalid(..)) {
                self.found(found, &inside);
            }
        }
    }
}
