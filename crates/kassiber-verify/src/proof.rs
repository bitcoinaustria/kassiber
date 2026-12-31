//! Kassiber Proof: the file format, its claims and who approved its program.
//!
//! This module never checks the mathematics. [`Proof::verify`] hands that to
//! the caller, which runs the `kassiber-proof` program. The number rises when
//! a proof covers something new or its mathematics change, not with every
//! release of Kassiber.
use crate::{export::ExportCheck, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use ssh_key::{PublicKey, SshSig};

pub const VERSION: u32 = 2;
pub const MAGIC: &[u8] = b"KASSIBER PROOF 2\n";
const V1: &[u8] = b"KASSIBER PROOF 1\n";
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PROGRAM: usize = 16 * 1024 * 1024;
/// The programs and the block list this build of Kassiber knows, and their
/// signature with the release key. It is empty while they are not approved.
pub const PROGRAMS: &str = include_str!("../data/programs-v2.txt");
const V1_PROGRAMS: &str = include_str!("../data/programs-v1.txt");
pub const SIGNATURE: &[u8] = include_bytes!("../data/programs-v2.txt.sig");
const FAMILY: &[u8] = b"KASSIBER PROOF ";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILAm3bbSbPI3QCjLFDrMPP1vGhqt3O3BieWJhTGToVBy kassiber-release";
const INVALID: &str = "invalid Kassiber Proof";
const UNKNOWN: &str = "unknown program or invalid signature";
/// What the file code of Austria's tax form calls it.
pub const FORM: &str = "e1kv";
/// Keeps this signature apart from the one under a release manifest.
const PURPOSE: &str = "kassiber-proof";
pub const NEWER: &str = "this Kassiber Proof is newer than this checker";

/// What a proof claims. Every word of it is bound into the proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Statement {
    /// Kassiber's tax engine produced these totals for the document `code`:
    /// those of every year, or the tax form of one `year`.
    Report {
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        year: Option<u16>,
    },
    /// Confirmed transactions lead to the deposit named in the document.
    Funds {
        code: String,
        chain: Chain,
        deposit: String,
        vout: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signed: Option<Signed>,
    },
    /// Evidence on the selected path. The program reports which kinds of
    /// evidence it found. No assertion of ownership or holding period.
    Continuity {
        code: String,
        chain: Chain,
        deposit: String,
        vout: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<String>,
    },
}

/// Facts about spent outputs, without revealing the number of wallets,
/// their policies or which input matched which key. The first four flags
/// each mean "at least one". A partial multisig is never a quorum.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalletEvidence {
    pub signed: bool,
    pub derived_only: bool,
    pub partial_multisig: bool,
    pub unmatched: bool,
    pub endpoints_signed: bool,
}

/// These levels apply to individual findings, never to people or a whole
/// wallet. They are derived by the checker, not supplied by the sender.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLevel {
    Verified,
    Corroborated,
    Declared,
    Unknown,
}

/// The value, date and counts are already public in the checked statement
/// and result. Keep the assessment free of names and per-wallet details.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryFact {
    TransactionsAndDeposit,
    EndpointSignatures,
    WalletSignatures,
    PartialMultisig,
    UnsignedMatch,
    SourceExplanation,
    StatedLinks,
    UnmatchedOutput,
    UntracedInputs,
    SigningTime,
    IdentityAndContinuity,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct HistoryRow {
    pub level: EvidenceLevel,
    pub facts: Vec<HistoryFact>,
}

impl WalletEvidence {
    /// One interpretation for the offline checker, the desktop and the PDF.
    /// Even complete key coverage leaves the source of funds and identity
    /// outside this proof. A threshold applies to a single wallet policy.
    pub fn assessment(self, stated: u64, open: u64) -> Vec<HistoryRow> {
        use EvidenceLevel::*;
        use HistoryFact::*;
        let mut verified = vec![TransactionsAndDeposit];
        if self.endpoints_signed {
            verified.push(EndpointSignatures);
        } else if self.signed {
            verified.push(WalletSignatures);
        }
        let mut corroborated = vec![];
        if self.derived_only {
            corroborated.push(UnsignedMatch);
        }
        if self.partial_multisig {
            corroborated.push(PartialMultisig);
        }
        let mut declared = vec![SourceExplanation];
        if stated != 0 {
            declared.push(StatedLinks);
        }
        let mut unknown = vec![];
        if self.unmatched {
            unknown.push(UnmatchedOutput);
        }
        if open != 0 {
            unknown.push(UntracedInputs);
        }
        if self.signed || self.partial_multisig {
            unknown.push(SigningTime);
        }
        unknown.push(IdentityAndContinuity);
        [
            (Verified, verified),
            (Corroborated, corroborated),
            (Declared, declared),
            (Unknown, unknown),
        ]
        .into_iter()
        .filter(|(_, facts)| !facts.is_empty())
        .map(|(level, facts)| HistoryRow { level, facts })
        .collect()
    }

    fn read(mask: u64, dated: bool, gaps: bool) -> Result<Self> {
        let evidence = Self {
            signed: mask & 1 != 0,
            derived_only: mask & 2 != 0,
            partial_multisig: mask & 4 != 0,
            unmatched: mask & 8 != 0,
            endpoints_signed: mask & 16 != 0,
        };
        if mask > 31 || !evidence.consistent(dated, gaps) {
            return Err(INVALID);
        }
        Ok(evidence)
    }

    /// The date belongs to a message signed by at least one key. A gap
    /// anywhere rules out the stronger statement about both ends.
    pub fn consistent(self, dated: bool, gaps: bool) -> bool {
        (self.signed || self.derived_only || self.partial_multisig)
            && dated == (self.signed || self.partial_multisig)
            && (!self.endpoints_signed || (self.signed && !self.unmatched && !gaps))
    }
}

/// Bind each key's message to the whole outpoint, network and purpose. A
/// signature for this request can never stand in for the dated holding claim.
pub fn history_message(network: &str, deposit: &str, vout: u32, on: &str) -> Result<String> {
    day(on)?;
    if !matches!(
        network,
        "mainnet" | "signet" | "test" | "testnet4" | "regtest"
    ) {
        return Err(INVALID);
    }
    let mut id = hash(deposit)?;
    id.reverse();
    Ok(format!(
        "Kassiber wallet history {on}, {network} deposit {}:{vout}",
        hex(&id)
    ))
}

/// Every coin of a path was paid to a wallet that signed the [`message`] of
/// the day `on`, the last one before the day `before` began anywhere on earth.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub on: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// What a wallet signs on the day `on` for the `deposit`, given in wire order.
/// Checkers build this text themselves: a sender's own words could claim
/// anything beside a valid proof.
pub fn message(deposit: &str, on: &str) -> Result<String> {
    day(on)?;
    let id: Vec<u8> = hash(deposit)?.into_iter().rev().take(6).collect();
    Ok(format!("Kassiber Proof {on}, deposit {}", hex(&id)))
}

/// The hash wallets sign for a text of one line.
pub fn message_digest(message: &str) -> [u8; 32] {
    let first = Sha256::new()
        .chain_update(b"\x18Bitcoin Signed Message:\n")
        .chain_update([message.len() as u8])
        .chain_update(message)
        .finalize();
    Sha256::digest(first).into()
}

/// When the day `date` begins in the first time zone, as a block time. The
/// day starts 14 hours before it does in UTC, and a block's clock may run two
/// hours late.
pub fn deadline(date: &str) -> Result<u32> {
    let seconds = day(date)? * 86_400 - 16 * 3_600;
    u32::try_from(seconds).map_err(|_| "invalid date")
}

/// The days from 1 January 1970 to `date`, which looks like 2021-03-01.
fn day(date: &str) -> Result<i64> {
    const DAY: &str = "invalid date";
    let part = |range: std::ops::Range<usize>| {
        let digits = date.get(range).ok_or(DAY)?;
        if !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            return Err(DAY);
        }
        digits.parse::<i64>().map_err(|_| DAY)
    };
    let (year, month, day) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let dashes = date.len() == 10 && date.as_bytes()[4] == b'-' && date.as_bytes()[7] == b'-';
    if !dashes || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
        return Err(DAY);
    }
    // Days since 1970, with years that start in March.
    let (y, m) = (year - i64::from(month < 3), (month + 9) % 12);
    Ok(365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 719_469)
}

/// The blocks a proof may use: all of a list the checker knows, and later
/// ones that carry the work `target` asks for. All hashes are in wire order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub network: String,
    /// Number of listed blocks, from the first one on.
    pub blocks: u32,
    pub root: String,
    pub target: String,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 bytes from exactly 64 lowercase digits.
pub fn hash(text: &str) -> Result<[u8; 32]> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        _ => Err(INVALID),
    };
    let text: &[u8; 64] = text.as_bytes().try_into().map_err(|_| INVALID)?;
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(text.chunks(2)) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Ok(out)
}

pub(crate) fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n > 0x7f {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn number(input: &mut &[u8]) -> Result<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let (first, rest) = input.split_first().ok_or(INVALID)?;
        *input = rest;
        let part = u64::from(first & 0x7f);
        if shift == 63 && part > 1 {
            return Err(INVALID);
        }
        n |= part << shift;
        if first & 0x80 == 0 {
            return Ok(n);
        }
    }
    Err(INVALID)
}

impl Chain {
    fn encode(&self, out: &mut Vec<u8>) -> Result<()> {
        out.extend(hash(&self.root)?);
        out.extend(hash(&self.target)?);
        Ok(())
    }
}

impl Statement {
    fn text(&self) -> Result<String> {
        serde_json::to_string(self).map_err(|_| INVALID)
    }

    pub fn program(&self) -> &'static str {
        match self {
            Self::Report { .. } => "report",
            Self::Funds { .. } | Self::Continuity { .. } => "funds",
        }
    }

    pub fn code(&self) -> &str {
        match self {
            Self::Report { code, .. }
            | Self::Funds { code, .. }
            | Self::Continuity { code, .. } => code,
        }
    }

    fn chain(&self) -> Option<&Chain> {
        match self {
            Self::Report { .. } => None,
            Self::Funds { chain, .. } | Self::Continuity { chain, .. } => Some(chain),
        }
    }

    /// The program's public input. It starts with a hash of the whole
    /// statement, so no word can change afterwards.
    pub fn input(&self) -> Result<Vec<u8>> {
        self.input_for(Programs(PROGRAMS))
    }

    fn input_for(&self, programs: Programs<'_>) -> Result<Vec<u8>> {
        let magic = programs.magic()?;
        let mut out = Sha256::new()
            .chain_update(magic)
            .chain_update(self.text()?)
            .finalize()
            .to_vec();
        match self {
            // The year 0 stands for all of them.
            Self::Report { year, .. } => varint(&mut out, year.unwrap_or(0).into()),
            Self::Funds {
                chain,
                deposit,
                vout,
                ..
            }
            | Self::Continuity {
                chain,
                deposit,
                vout,
                ..
            } => {
                chain.encode(&mut out)?;
                out.extend(hash(deposit)?);
                varint(&mut out, u64::from(*vout));
                let history = matches!(self, Self::Continuity { .. });
                let (digest, before) = match self {
                    Self::Funds {
                        signed: Some(Signed { on, before }),
                        ..
                    } => (
                        message_digest(&message(deposit, on)?),
                        before.as_deref().map(deadline).transpose()?.unwrap_or(0),
                    ),
                    Self::Continuity { on: Some(on), .. } => (
                        message_digest(&history_message(&chain.network, deposit, *vout, on)?),
                        0,
                    ),
                    _ => ([0; 32], 0),
                };
                out.extend(digest);
                varint(&mut out, before.into());
                // The first v2 list updated only the report program. Its
                // funds program still reads the v1 layout, with no mode.
                if magic == MAGIC && programs.line("funds") != Programs(V1_PROGRAMS).line("funds") {
                    out.push(u8::from(history));
                } else if history {
                    return Err(INVALID);
                }
            }
        }
        Ok(out)
    }

    /// What the program returned, in words the reader can use.
    fn result(&self, output: &[u8]) -> Result<Value> {
        let mut rest = output;
        let mut next = || number(&mut rest);
        let value = match self {
            Self::Report { .. } => {
                let length = usize::try_from(next()?).map_err(|_| INVALID)?;
                let (text, tail) = rest.split_at_checked(length).ok_or(INVALID)?;
                rest = tail;
                let totals: Value = serde_json::from_slice(text).map_err(|_| INVALID)?;
                if totals["years"].as_array().is_none_or(Vec::is_empty) {
                    return Err(INVALID);
                }
                totals
            }
            Self::Funds { .. } | Self::Continuity { .. } => {
                let (transactions, origins, stated) = (next()?, next()?, next()?);
                let (open, since, sats) = (next()?, next()?, next()?);
                let mut facts = json!({"transactions": transactions, "origins": origins, "stated": stated, "open": open,
                    "since": if since == 0 { Value::Null } else { json!(since) }, "sats": sats});
                if let Self::Continuity { on, .. } = self {
                    let evidence =
                        WalletEvidence::read(next()?, on.is_some(), stated != 0 || open != 0)?;
                    facts["wallet_evidence"] = json!(evidence);
                    facts["assessment"] = json!(evidence.assessment(stated, open));
                }
                facts
            }
        };
        if rest.iter().any(|b| *b != 0) {
            return Err(INVALID);
        }
        Ok(value)
    }
}

/// The approved programs and the block list they may use. The signature
/// covers this text.
pub struct Programs<'a>(pub &'a str);

impl Programs<'_> {
    fn magic(&self) -> Result<&'static [u8]> {
        [MAGIC, V1]
            .into_iter()
            .find(|prefix| self.0.as_bytes().starts_with(prefix))
            .ok_or(INVALID)
    }

    fn line(&self, name: &str) -> Option<Vec<&str>> {
        let mut lines = self.0.lines();
        self.magic().ok()?;
        lines.next()?;
        lines
            .map(|line| line.split(' ').collect::<Vec<_>>())
            .find(|words| words[0] == name)
            .map(|words| words[1..].to_vec())
    }

    /// The listed blocks of `network`. Only the real one is ever listed.
    pub fn chain(&self, network: &str) -> Option<Chain> {
        let words = self.line(network)?;
        let [blocks, root, target] = words[..] else {
            return None;
        };
        Some(Chain {
            network: network.into(),
            blocks: blocks.parse().ok()?,
            root: root.into(),
            target: target.into(),
        })
    }

    fn approves(&self, name: &str, program: &[u8]) -> bool {
        let id = format!("{:x}", Sha256::digest(program));
        self.line(name).is_some_and(|ids| ids == [id.as_str()])
    }
}

/// The check of the mathematics, which this crate leaves to its caller.
pub trait Mathematics:
    FnOnce(&str, &[u8], &[u8], &[u8], &[u8]) -> std::result::Result<(), String>
{
}
impl<F> Mathematics for F where
    F: FnOnce(&str, &[u8], &[u8], &[u8], &[u8]) -> std::result::Result<(), String>
{
}

pub struct Proof {
    pub statement: Statement,
    /// The program that ran. It travels with the proof, and so does the
    /// signed list that approves it: a checker needs nothing but the key.
    pub program: Vec<u8>,
    pub programs: String,
    pub signature: Vec<u8>,
    pub output: Vec<u8>,
    pub proof: Vec<u8>,
}

/// The program field must contain exactly one complete raw DEFLATE stream.
/// The high-level decoder does not report how many input bytes it consumed.
fn read_program(mut input: &[u8]) -> Result<Vec<u8>> {
    use miniz_oxide::inflate::{
        core::{
            decompress, inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF, DecompressorOxide,
        },
        TINFLStatus,
    };
    let mut decoder = Box::<DecompressorOxide>::default();
    let mut program = vec![0; input.len().clamp(4096, MAX_PROGRAM)];
    let mut offset = 0;
    loop {
        let (status, read, written) = decompress(
            &mut decoder,
            input,
            &mut program,
            offset,
            TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
        );
        input = &input[read..];
        offset += written;
        match status {
            TINFLStatus::Done if input.is_empty() => {
                program.truncate(offset);
                return Ok(program);
            }
            TINFLStatus::HasMoreOutput if program.len() < MAX_PROGRAM => {
                program.resize((program.len() * 2).min(MAX_PROGRAM), 0);
            }
            _ => return Err(INVALID),
        }
    }
}

impl Proof {
    /// An existing proof keeps its original version's statement binding.
    pub fn input(&self) -> Result<Vec<u8>> {
        self.statement.input_for(Programs(&self.programs))
    }

    pub fn version(&self) -> Result<u32> {
        Ok(if Programs(&self.programs).magic()? == V1 {
            1
        } else {
            VERSION
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Programs(&self.programs).magic()?.to_vec();
        for field in [
            self.statement.text()?.as_bytes(),
            &miniz_oxide::deflate::compress_to_vec(&self.program, 9),
            self.programs.as_bytes(),
            &self.signature,
            &self.output,
            &self.proof,
        ] {
            let length = u32::try_from(field.len()).map_err(|_| INVALID)?;
            out.extend(length.to_le_bytes());
            out.extend(field);
        }
        if out.len() > MAX_BYTES {
            return Err("the proof is too large");
        }
        Ok(out)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(INVALID);
        }
        let Some(mut rest) = bytes.strip_prefix(MAGIC).or_else(|| bytes.strip_prefix(V1)) else {
            return Err(if bytes.starts_with(FAMILY) {
                NEWER
            } else {
                INVALID
            });
        };
        let mut field = || -> Result<Vec<u8>> {
            let (length, tail) = rest.split_at_checked(4).ok_or(INVALID)?;
            let length = u32::from_le_bytes(length.try_into().map_err(|_| INVALID)?) as usize;
            let (part, tail) = tail.split_at_checked(length).ok_or(INVALID)?;
            rest = tail;
            Ok(part.to_vec())
        };
        let text = |bytes| String::from_utf8(bytes).map_err(|_| INVALID);
        let statement = text(field()?)?;
        let proof = Self {
            statement: serde_json::from_str(&statement).map_err(|_| INVALID)?,
            program: read_program(&field()?)?,
            programs: text(field()?)?,
            signature: field()?,
            output: field()?,
            proof: field()?,
        };
        // One proof has one encoding: nothing can hide beside the claims.
        if !rest.is_empty()
            || proof.statement.text()? != statement
            || !bytes.starts_with(Programs(&proof.programs).magic()?)
        {
            return Err(INVALID);
        }
        Ok(proof)
    }

    /// What the program returned. Worth nothing before [`Self::verify`].
    pub fn result(&self) -> Result<Value> {
        self.statement.result(&self.output)
    }

    /// Whether this proof belongs to the file whose bytes went into `check`.
    pub fn matches(&self, bytes: &[u8]) -> Result<()> {
        let mut check = ExportCheck::parse(self.statement.code())?;
        check.update(bytes);
        check.end_file("")?;
        check.finish().map(|_| ())
    }

    /// The key that approved the program, or null for the programs of this
    /// very build while nobody has signed them.
    fn approved(&self, key: &str) -> Result<Value> {
        let signer = if self.signature.is_empty() {
            if self.programs != PROGRAMS {
                return Err(UNKNOWN);
            }
            Value::Null
        } else {
            signer(key, &self.programs, &self.signature)?.into()
        };
        let programs = Programs(&self.programs);
        if !programs.approves(self.statement.program(), &self.program) {
            return Err(UNKNOWN);
        }
        if let Some(chain) = self.statement.chain() {
            // Any other network is a test network, and the result says so.
            if chain.network == "mainnet" && programs.chain("mainnet").as_ref() != Some(chain) {
                return Err("unknown block list");
            }
        }
        Ok(signer)
    }

    /// Checks approval and claims, then runs `mathematics` on the program's
    /// name and code, its public input, its output and the proof.
    pub fn verify(&self, mathematics: impl Mathematics) -> std::result::Result<Value, String> {
        self.verify_with(KEY, mathematics)
    }

    fn verify_with(
        &self,
        key: &str,
        mathematics: impl Mathematics,
    ) -> std::result::Result<Value, String> {
        let signer = self.approved(key)?;
        let result = self.result()?;
        if let Statement::Report { code, year } = &self.statement {
            let labels = ExportCheck::parse(code)?.labels();
            let mut labels = labels.split('|');
            let country = labels.next().unwrap_or_default();
            if !fits_country(country, &result["policy"]) {
                return Err("the proof is not valid for this country".into());
            }
            // A form covers one year and a full report all of them.
            if year.is_some() != (labels.next() == Some(FORM)) {
                return Err("the proof is not valid for this report".into());
            }
        }
        mathematics(
            self.statement.program(),
            &self.program,
            &self.input()?,
            &self.output,
            &self.proof,
        )?;
        Ok(json!({
            "version": self.version()?,
            "claim": self.statement,
            "result": result,
            "signed_by": signer,
        }))
    }
}

/// The fingerprint of `key` if it signed `programs`.
fn signer(key: &str, programs: &str, signature: &[u8]) -> Result<String> {
    if signature.len() > 4096 || programs.len() > 4096 {
        return Err(UNKNOWN);
    }
    let key = PublicKey::from_openssh(key).map_err(|_| UNKNOWN)?;
    let signature = SshSig::from_pem(signature).map_err(|_| UNKNOWN)?;
    key.verify(PURPOSE, programs.as_bytes(), &signature)
        .map_err(|_| UNKNOWN)?;
    Ok(key.fingerprint(ssh_key::HashAlg::Sha256).to_string())
}

/// Whether a report made for `country` could have been calculated with
/// `policy`, the rules the program returned. Only what a book can choose
/// itself may differ from the country's own rules.
pub fn fits_country(country: &str, policy: &Value) -> bool {
    use kassiber_tax_countries::{lookup, Rules};
    let Some(entry) = lookup(country) else {
        return false;
    };
    let mut free = vec![];
    if !entry.zones.is_empty() {
        free.push("timezone");
    }
    if entry.tax_year_editable {
        free.push("tax_year_start");
    }
    let mut expected = match (entry.engine_country(), entry.rules) {
        (Some(Ok(rules)), _) => rules,
        (None, Rules::Austria) => {
            free.push("disposal_order");
            json!({"kind": "at"})
        }
        (None, Rules::UnitedStates) => json!({"kind": "us"}),
        (None, Rules::Generic) => {
            free.push("long_term_days");
            json!({"kind": "generic"})
        }
        _ => return false,
    };
    let mut used = policy.clone();
    for rules in [&mut used, &mut expected] {
        if let Some(rules) = rules.as_object_mut() {
            rules.retain(|name, _| !free.contains(&name.as_str()));
        }
    }
    used == expected
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssh_key::{private::Ed25519Keypair, HashAlg, LineEnding, PrivateKey};

    fn proof(statement: Statement, output: Vec<u8>) -> Proof {
        let program = b"a program".to_vec();
        let list = Programs(PROGRAMS).chain("mainnet").unwrap();
        Proof {
            programs: format!(
                "KASSIBER PROOF 1\n{} {:x}\nmainnet {} {} {}\n",
                statement.program(),
                Sha256::digest(&program),
                list.blocks,
                list.root,
                list.target,
            ),
            statement,
            program,
            signature: vec![],
            output,
            proof: b"mathematics".to_vec(),
        }
    }

    fn funds(network: &str) -> Proof {
        let mut chain = Programs(PROGRAMS).chain("mainnet").unwrap();
        chain.network = network.into();
        let statement = Statement::Funds {
            code: "KFILE1.example".into(),
            chain,
            deposit: "ab".repeat(32),
            vout: 3,
            signed: None,
        };
        proof(statement, vec![5, 2, 1, 0, 0xe3, 0x0f, 0x80, 1, 0, 0])
    }

    fn key() -> (PrivateKey, String) {
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[23; 32]));
        let public = key.public_key().to_openssh().unwrap();
        (key, public)
    }

    /// Signs a list the way the release process does.
    fn signature(key: &PrivateKey, purpose: &str, programs: &str) -> Vec<u8> {
        key.sign(purpose, HashAlg::Sha512, programs.as_bytes())
            .unwrap()
            .to_pem(LineEnding::LF)
            .unwrap()
            .into_bytes()
    }

    fn fine(_: &str, _: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> std::result::Result<(), String> {
        Ok(())
    }

    #[test]
    fn only_programs_the_release_key_signed_count() {
        assert_eq!(
            KEY,
            include_str!("../../../packaging/release/kassiber-release.pub").trim()
        );
        let (key, public) = key();
        let mut signed = funds("mainnet");
        // Unsigned programs count only while they are this build's own.
        assert!(signed.verify_with(&public, fine).is_err());
        signed.signature = signature(&key, PURPOSE, &signed.programs);
        let claims = signed.verify_with(&public, fine).unwrap();
        assert!(claims["signed_by"].as_str().unwrap().starts_with("SHA256:"));
        assert_eq!(claims["result"]["sats"], 128);
        assert!(
            signed.verify(fine).is_err(),
            "the test key approves nothing"
        );
        // A signature under a release manifest approves no program.
        signed.signature = signature(&key, "kassiber-release", &signed.programs);
        assert!(signed.verify_with(&public, fine).is_err());

        signed.signature = signature(&key, PURPOSE, &signed.programs);
        signed.program.push(0);
        assert!(
            signed.verify_with(&public, fine).is_err(),
            "another program"
        );
        signed.program.pop();
        signed.programs.push('\n');
        assert!(signed.verify_with(&public, fine).is_err(), "another list");
    }

    #[test]
    fn a_proof_belongs_to_one_file() {
        let mut check = ExportCheck::create(false, &[7; 16], "at|full-report||").unwrap();
        check.update(b"file");
        check.end_file("").unwrap();
        let code = check.finish().unwrap();
        let proof = proof(Statement::Report { code, year: None }, vec![]);
        proof.matches(b"file").unwrap();
        for other in [&b"File"[..], b"file ", b""] {
            assert!(proof.matches(other).is_err());
        }
    }

    /// Every package carries the signature of its own list, or none yet.
    #[test]
    fn the_built_in_signature_fits_the_built_in_list() {
        assert!(SIGNATURE.is_empty() || signer(KEY, PROGRAMS, SIGNATURE).is_ok());
    }

    #[test]
    fn a_proof_with_other_rules_than_the_report_is_refused() {
        let (key, public) = key();
        let mut check = ExportCheck::create(false, &[7; 16], "at|full-report||").unwrap();
        check.update(b"file");
        check.end_file("").unwrap();
        let code = check.finish().unwrap();
        for (policy, fits) in [
            (r#"{"kind":"at"}"#, true),
            (r#"{"kind":"us"}"#, false),
            ("null", false),
        ] {
            let text = format!(r#"{{"policy":{policy},"years":[{{"year":2024}}]}}"#);
            let output = [&[text.len() as u8], text.as_bytes()].concat();
            let statement = Statement::Report {
                code: code.clone(),
                year: None,
            };
            let mut proof = proof(statement, output);
            proof.signature = signature(&key, PURPOSE, &proof.programs);
            assert_eq!(proof.verify_with(&public, fine).is_ok(), fits, "{policy}");
        }
    }

    #[test]
    fn only_a_tax_form_is_proven_for_one_year() {
        let (key, public) = key();
        for (labels, year, fits) in [
            ("at|e1kv|2024|", Some(2024), true),
            ("at|e1kv|2024|", None, false),
            ("at|full-report||", None, true),
            ("at|full-report||", Some(2024), false),
        ] {
            let mut check = ExportCheck::create(false, &[7; 16], labels).unwrap();
            check.update(b"file");
            check.end_file("").unwrap();
            let code = check.finish().unwrap();
            let text = r#"{"policy":{"kind":"at"},"years":[{"year":2024}]}"#;
            let output = [&[text.len() as u8], text.as_bytes()].concat();
            let mut proof = proof(Statement::Report { code, year }, output);
            proof.signature = signature(&key, PURPOSE, &proof.programs);
            let checked = proof.verify_with(&public, fine);
            assert_eq!(checked.is_ok(), fits, "{labels} {year:?}");
        }
    }

    #[test]
    fn a_report_names_the_country_whose_rules_calculated_it() {
        for entry in kassiber_tax_countries::COUNTRIES {
            let own = match entry.engine_country() {
                Some(rules) => rules.unwrap(),
                None => match entry.code {
                    "at" => json!({"kind": "at", "disposal_order": "taxable_first"}),
                    "us" => json!({"kind": "us"}),
                    _ => json!({"kind": "generic", "long_term_days": 365}),
                },
            };
            assert!(fits_country(entry.code, &own), "{}", entry.code);
            let mut other = own.clone();
            other["holding"] = json!("whenever");
            assert!(!fits_country(entry.code, &other), "{}", entry.code);
        }
        assert!(!fits_country(
            "at",
            &json!({"kind": "generic", "long_term_days": 0})
        ));
        assert!(!fits_country("zz", &json!({"kind": "generic"})));
        assert!(!fits_country("at", &Value::Null));
    }

    #[test]
    fn a_proof_has_one_encoding_and_a_newer_one_says_so() {
        let proof = funds("regtest");
        let bytes = proof.to_bytes().unwrap();
        let again = Proof::parse(&bytes).unwrap();
        assert_eq!(again.statement, proof.statement);
        assert_eq!(again.program, proof.program);
        assert_eq!(again.to_bytes().unwrap(), bytes);
        assert!(Proof::parse(&[&bytes[..], b"x"].concat()).is_err());
        for cut in [0, MAGIC.len(), bytes.len() / 2, bytes.len() - 1] {
            assert!(Proof::parse(&bytes[..cut]).is_err());
        }
        // The same words in another order are not the same statement.
        let spaced = String::from_utf8_lossy(&bytes[..200]).replace("\"kind\"", " \"kind\"");
        assert!(Proof::parse(spaced.as_bytes()).is_err());
        let mut newer = bytes.clone();
        newer[MAGIC.len() - 2] = b'3';
        assert_eq!(Proof::parse(&newer).err(), Some(NEWER));
    }

    #[test]
    fn program_field_ends_with_the_compressed_stream() {
        for list in [V1, MAGIC] {
            let mut proof = funds("regtest");
            proof.programs = String::from_utf8(list.to_vec()).unwrap();
            proof.program = vec![42; 80_000];
            let mut bytes = proof.to_bytes().unwrap();
            assert_eq!(Proof::parse(&bytes).unwrap().program, proof.program);
            let start = list.len() + 4 + proof.statement.text().unwrap().len();
            let length = u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap());
            bytes.insert(start + 4 + length as usize, 0);
            bytes[start..start + 4].copy_from_slice(&(length + 1).to_le_bytes());
            assert_eq!(Proof::parse(&bytes).err(), Some(INVALID));
        }
    }

    #[test]
    fn program_expansion_stays_bounded() {
        let program = vec![0; MAX_PROGRAM + 1];
        let compressed = |len| miniz_oxide::deflate::compress_to_vec(&program[..len], 1);
        assert_eq!(
            read_program(&compressed(MAX_PROGRAM)).unwrap().len(),
            MAX_PROGRAM
        );
        assert_eq!(read_program(&compressed(MAX_PROGRAM + 1)), Err(INVALID));
        let mut truncated = compressed(8_000);
        truncated.pop();
        assert_eq!(read_program(&truncated), Err(INVALID));
    }

    #[test]
    fn signed_version_and_binding_cannot_be_relabelled() {
        let mut old = funds("regtest");
        let mut bytes = old.to_bytes().unwrap();
        assert_eq!(old.version().unwrap(), 1);
        assert_ne!(old.input().unwrap(), old.statement.input().unwrap());
        bytes[MAGIC.len() - 2] = b'2';
        assert_eq!(Proof::parse(&bytes).err(), Some(INVALID));
        old.programs = PROGRAMS.into();
        assert_eq!(old.version().unwrap(), 2);
        assert_eq!(old.input().unwrap(), old.statement.input().unwrap());
    }

    #[test]
    fn first_v2_funds_program_keeps_the_v2_binding_without_a_mode_byte() {
        let mut old = funds("regtest");
        let v1 = old.input().unwrap();
        let current = old.statement.input().unwrap();
        // Recreate the list from before wallet matches were introduced.
        old.programs = PROGRAMS.replace(
            Programs(PROGRAMS).line("funds").unwrap()[0],
            Programs(V1_PROGRAMS).line("funds").unwrap()[0],
        );
        let old = Proof::parse(&old.to_bytes().unwrap()).unwrap();
        let input = old.input().unwrap();
        assert_eq!(&input[..32], &current[..32]);
        assert_eq!(&input[32..], &v1[32..]);
        assert_eq!(current.strip_suffix(&[0]), Some(input.as_slice()));
        assert_eq!(old.approved(KEY), Err(UNKNOWN));

        let history = Statement::Continuity {
            code: "x".into(),
            chain: old.statement.chain().unwrap().clone(),
            deposit: "ab".repeat(32),
            vout: 3,
            on: None,
        };
        assert_eq!(history.input_for(Programs(&old.programs)), Err(INVALID));
    }

    #[test]
    fn every_word_of_a_statement_reaches_the_program() {
        let first = funds("mainnet").statement;
        let input = |statement: &Statement| statement.input().unwrap();
        let changed = |change: &dyn Fn(&mut String, &mut String, &mut u32)| {
            let mut other = first.clone();
            let Statement::Funds {
                code,
                deposit,
                vout,
                ..
            } = &mut other
            else {
                unreachable!()
            };
            change(code, deposit, vout);
            input(&other)
        };
        for other in [
            changed(&|code, _, _| code.push('!')),
            changed(&|_, deposit, _| deposit.replace_range(..1, "0")),
            changed(&|_, _, vout| *vout += 1),
        ] {
            assert_ne!(input(&first)[..32], other[..32]);
        }
        // The program also reads the deposit and its output on their own.
        assert_eq!(
            input(&first)[96..],
            [&[0xab; 32][..], &[3], &[0; 34]].concat()
        );
        // A report's program reads the year, and 0 stands for all of them.
        let report = |year| {
            input(&Statement::Report {
                code: "x".into(),
                year,
            })
        };
        assert_eq!(report(None)[32..], [0]);
        assert_eq!(report(Some(2024))[32..], [0xe8, 0x0f]);
        assert_ne!(report(None)[..32], report(Some(2024))[..32]);
    }

    #[test]
    fn a_signature_and_its_date_reach_the_program() {
        // Calculated once more with Python's hashlib.
        let known = "9ce428d58e8e4caf619dc6fc7b2c2c28f0561654d1f80f322c038ad5e67ff8a6";
        assert_eq!(message_digest("test"), hash(known).unwrap());
        let mut statement = funds("regtest").statement;
        let Statement::Funds {
            signed, deposit, ..
        } = &mut statement
        else {
            unreachable!()
        };
        *deposit = format!("{}123456789abc", "00".repeat(26));
        *signed = Some(Signed {
            on: "2026-12-25".into(),
            before: Some("2021-03-01".into()),
        });
        // Explorers show the bytes of an id in reverse.
        let text = "Kassiber Proof 2026-12-25, deposit bc9a78563412";
        assert_eq!(message(deposit, "2026-12-25").unwrap(), text);
        let input = statement.input().unwrap();
        assert_eq!(input[129..161], message_digest(text));
        // 28 February 2021, 08:00 UTC.
        assert_eq!(number(&mut &input[161..]).unwrap(), 1_614_499_200);
        for (date, time) in [
            ("1970-01-02", 28_800),
            ("2024-02-29", 1_709_107_200),
            ("2024-03-01", 1_709_193_600),
            ("2000-12-31", 978_163_200),
        ] {
            assert_eq!(deadline(date).unwrap(), time, "{date}");
        }
        assert!(deadline("1970-01-01").is_err());
        for date in [
            "2023-02-29",
            "2021-3-1",
            "2021-13-01",
            "2021-00-01",
            "2021-04-31",
            "2021/03/01",
            "+021-03-01",
            "2021-03-01 ",
            "approved",
        ] {
            assert!(deadline(date).is_err(), "{date}");
            let Statement::Funds { signed, .. } = &mut statement else {
                unreachable!()
            };
            signed.as_mut().unwrap().on = date.into();
            assert!(statement.input().is_err(), "{date}");
        }
    }

    #[test]
    fn history_has_its_own_message_and_cannot_relabel_a_strict_or_v1_proof() {
        let day = "2026-12-29";
        let deposit = format!("01{}", "00".repeat(31));
        let text = history_message("mainnet", &deposit, 1, day).unwrap();
        assert!(text.contains(&format!("{}01:1", "00".repeat(31))));
        for other in [
            message(&deposit, day).unwrap(),
            history_message("signet", &deposit, 1, day).unwrap(),
            history_message("mainnet", &deposit, 0, day).unwrap(),
            history_message("mainnet", &"00".repeat(32), 1, day).unwrap(),
        ] {
            assert_ne!(other, text);
        }
        assert!(history_message("mainnet extra", &deposit, 1, day).is_err());
        let claim = Statement::Continuity {
            code: "x".into(),
            chain: Programs(PROGRAMS).chain("mainnet").unwrap(),
            deposit,
            vout: 1,
            on: Some(day.into()),
        };
        assert!(claim.input_for(Programs(V1_PROGRAMS)).is_err());
        let public = claim.input().unwrap();
        assert_eq!(&public[129..161], &message_digest(&text));
        assert_eq!(&public[161..], &[0, 1]);
        let facts = |mask, stated, open| claim.result(&[4, 1, stated, open, 0xe3, 0x0f, 50, mask]);
        assert_eq!(
            facts(19, 0, 0).unwrap()["wallet_evidence"],
            json!({"signed":true,"derived_only":true,"partial_multisig":false,"unmatched":false,"endpoints_signed":true})
        );
        for mask in [0, 2, 8, 16, 20, 25, 32, 63] {
            assert!(facts(mask, 0, 0).is_err());
        }
        assert!(facts(19, 1, 0).is_err());
        assert!(facts(19, 0, 1).is_err());
        assert_eq!(
            facts(19, 0, 0).unwrap()["assessment"],
            json!([
                {"level":"verified","facts":["transactions_and_deposit","endpoint_signatures"]},
                {"level":"corroborated","facts":["unsigned_match"]},
                {"level":"declared","facts":["source_explanation"]},
                {"level":"unknown","facts":["signing_time","identity_and_continuity"]},
            ])
        );
        assert_eq!(
            facts(12, 1, 2).unwrap()["assessment"],
            json!([
                {"level":"verified","facts":["transactions_and_deposit"]},
                {"level":"corroborated","facts":["partial_multisig"]},
                {"level":"declared","facts":["source_explanation","stated_links"]},
                {"level":"unknown","facts":["unmatched_output","untraced_inputs","signing_time","identity_and_continuity"]},
            ])
        );
        let mut no_message = claim;
        if let Statement::Continuity { on, .. } = &mut no_message {
            *on = None;
        }
        assert!(no_message.result(&[4, 1, 0, 0, 0xe3, 0x0f, 50, 1]).is_err());
        assert!(no_message.result(&[4, 1, 0, 0, 0xe3, 0x0f, 50, 2]).is_ok());
    }

    #[test]
    fn a_result_is_read_to_its_end() {
        let chain = Programs(PROGRAMS).chain("mainnet").unwrap();
        let funds = |output: &[u8]| {
            let statement = Statement::Funds {
                code: "x".into(),
                chain: chain.clone(),
                deposit: "00".repeat(32),
                vout: 0,
                signed: None,
            };
            proof(statement, output.to_vec()).result()
        };
        let result = funds(&[5, 2, 1, 0, 0xe3, 0x0f, 0x80, 1, 0, 0]).unwrap();
        assert_eq!(
            result,
            json!({"transactions":5,"origins":2,"stated":1,"open":0,"since":2019,"sats":128})
        );
        assert!(funds(&[5, 2, 1, 0, 0xe3, 0x0f, 0x80, 1, 7]).is_err());
        assert!(funds(&[5, 2]).is_err());
        assert!(funds(&[0xff; 12]).is_err());
        let report = |text: &str| {
            let output = [&[text.len() as u8], text.as_bytes()].concat();
            let statement = Statement::Report {
                code: "x".into(),
                year: None,
            };
            proof(statement, output).result()
        };
        assert!(report(r#"{"years":[{"year":2024}]}"#).is_ok());
        assert!(report(r#"{"years":[]}"#).is_err());
        assert!(report(r#"{"summary":[1]}"#).is_err());
    }

    #[test]
    fn another_block_list_is_refused_on_the_real_network() {
        let (key, public) = key();
        for (network, fits) in [("mainnet", false), ("regtest", true)] {
            let mut proof = funds(network);
            let Statement::Funds { chain, .. } = &mut proof.statement else {
                unreachable!()
            };
            chain.root = "11".repeat(32);
            proof.signature = signature(&key, PURPOSE, &proof.programs);
            assert_eq!(proof.verify_with(&public, fine).is_ok(), fits);
        }
    }
}
