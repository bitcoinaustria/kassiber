//! Kassiber Proof 1: the file format, its claims and the release behind it.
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

pub const VERSION: u32 = 1;
pub const MAGIC: &[u8] = b"KASSIBER PROOF 1\n";
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PROGRAM: usize = 16 * 1024 * 1024;
/// The programs and the block list this build of Kassiber knows.
pub const PROGRAMS: &str = include_str!("../data/programs-v1.txt");
const FAMILY: &[u8] = b"KASSIBER PROOF ";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILAm3bbSbPI3QCjLFDrMPP1vGhqt3O3BieWJhTGToVBy kassiber-release";
const INVALID: &str = "invalid Kassiber Proof";
const UNSIGNED: &str = "unknown program or invalid release signature";
pub const NEWER: &str = "this Kassiber Proof is newer than this checker";

/// What a proof claims. Every word of it is bound into the proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Statement {
    /// Kassiber's tax engine produced these totals for the document `code`.
    Report { code: String, year: Option<i32> },
    /// Confirmed transactions lead to the deposit named in the document.
    Funds {
        code: String,
        chain: Chain,
        deposit: String,
        vout: u32,
    },
    /// The holder of confirmed coins signed `message` with their keys.
    Owned { message: String, chain: Chain },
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

fn varint(out: &mut Vec<u8>, mut n: u64) {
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
            Self::Funds { .. } => "funds",
            Self::Owned { .. } => "owned",
        }
    }

    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Report { code, .. } | Self::Funds { code, .. } => Some(code),
            Self::Owned { .. } => None,
        }
    }

    fn chain(&self) -> Option<&Chain> {
        match self {
            Self::Report { .. } => None,
            Self::Funds { chain, .. } | Self::Owned { chain, .. } => Some(chain),
        }
    }

    /// The program's public input. It starts with a hash of the whole
    /// statement, so no word can change afterwards.
    pub fn input(&self) -> Result<Vec<u8>> {
        let mut out = Sha256::new()
            .chain_update(MAGIC)
            .chain_update(self.text()?)
            .finalize()
            .to_vec();
        match self {
            Self::Report { year: None, .. } => out.push(0),
            Self::Report { year: Some(y), .. } => {
                out.push(1);
                varint(&mut out, u64::from(((y << 1) ^ (y >> 31)) as u32));
            }
            Self::Funds {
                chain,
                deposit,
                vout,
                ..
            } => {
                chain.encode(&mut out)?;
                out.extend(hash(deposit)?);
                varint(&mut out, u64::from(*vout));
            }
            Self::Owned { message, chain } => {
                chain.encode(&mut out)?;
                out.extend(message_digest(message)?);
            }
        }
        Ok(out)
    }

    /// What the program returned, in words the reader can use.
    fn result(&self, output: &[u8]) -> Result<Value> {
        let mut rest = output;
        let mut next = || number(&mut rest);
        let value = match self {
            Self::Report { year, .. } => {
                let length = usize::try_from(next()?).map_err(|_| INVALID)?;
                let (text, tail) = rest.split_at_checked(length).ok_or(INVALID)?;
                rest = tail;
                let totals: Value = serde_json::from_slice(text).map_err(|_| INVALID)?;
                if !totals["summary"].is_array() || totals["year"] != json!(year) {
                    return Err(INVALID);
                }
                totals
            }
            Self::Funds { .. } => {
                let (transactions, origins, stated) = (next()?, next()?, next()?);
                let (open, since, sats) = (next()?, next()?, next()?);
                json!({"transactions": transactions, "origins": origins, "stated": stated, "open": open,
                    "since": if since == 0 { Value::Null } else { json!(since) }, "sats": sats})
            }
            Self::Owned { .. } => json!({"sats": next()?}),
        };
        if rest.iter().any(|b| *b != 0) {
            return Err(INVALID);
        }
        Ok(value)
    }
}

/// The hash wallets sign for a text message.
pub fn message_digest(message: &str) -> Result<[u8; 32]> {
    if message.is_empty() || message.len() > 200 || message.chars().any(char::is_control) {
        return Err("the message must be one line of at most 200 bytes");
    }
    let first = Sha256::new()
        .chain_update(b"\x18Bitcoin Signed Message:\n")
        .chain_update([message.len() as u8])
        .chain_update(message)
        .finalize();
    Ok(Sha256::digest(first).into())
}

/// The programs of one release and the block list it carries. The release
/// manifest signs this text.
pub struct Programs<'a>(pub &'a str);

impl Programs<'_> {
    fn line(&self, name: &str) -> Option<Vec<&str>> {
        let mut lines = self.0.lines();
        if lines.next().map(str::as_bytes) != MAGIC.strip_suffix(b"\n") {
            return None;
        }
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
    /// The program that ran. It travels with the proof, so a checker needs
    /// nothing from the release it came with but the signature.
    pub program: Vec<u8>,
    pub programs: String,
    pub manifest: Vec<u8>,
    pub signature: Vec<u8>,
    pub output: Vec<u8>,
    pub proof: Vec<u8>,
}

impl Proof {
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = MAGIC.to_vec();
        for field in [
            self.statement.text()?.as_bytes(),
            &miniz_oxide::deflate::compress_to_vec(&self.program, 9),
            self.programs.as_bytes(),
            &self.manifest,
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
        let Some(mut rest) = bytes.strip_prefix(MAGIC) else {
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
            program: miniz_oxide::inflate::decompress_to_vec_with_limit(&field()?, MAX_PROGRAM)
                .map_err(|_| INVALID)?,
            programs: text(field()?)?,
            manifest: field()?,
            signature: field()?,
            output: field()?,
            proof: field()?,
        };
        // One proof has one encoding: nothing can hide beside the claims.
        if !rest.is_empty() || proof.statement.text()? != statement {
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
        let mut check = ExportCheck::parse(self.statement.code().ok_or(INVALID)?)?;
        check.update(bytes);
        check.end_file("")?;
        check.finish().map(|_| ())
    }

    /// The signed release that approved the program, or null for the
    /// programs of this very build before their release is signed.
    fn release(&self, key: &str) -> Result<Value> {
        let release = if self.manifest.is_empty() && self.signature.is_empty() {
            if self.programs != PROGRAMS {
                return Err(UNSIGNED);
            }
            Value::Null
        } else {
            release(key, &self.programs, &self.manifest, &self.signature)?
        };
        let programs = Programs(&self.programs);
        if !programs.approves(self.statement.program(), &self.program) {
            return Err(UNSIGNED);
        }
        if let Some(chain) = self.statement.chain() {
            // Any other network is a test network, and the result says so.
            if chain.network == "mainnet" && programs.chain("mainnet").as_ref() != Some(chain) {
                return Err("unknown block list");
            }
        }
        Ok(release)
    }

    /// Checks release and claims, then runs `mathematics` on the program's
    /// name and code, its public input, its output and the proof.
    pub fn verify(&self, mathematics: impl Mathematics) -> std::result::Result<Value, String> {
        self.verify_with(KEY, mathematics)
    }

    fn verify_with(
        &self,
        key: &str,
        mathematics: impl Mathematics,
    ) -> std::result::Result<Value, String> {
        let release = self.release(key)?;
        let result = self.result()?;
        mathematics(
            self.statement.program(),
            &self.program,
            &self.statement.input()?,
            &self.output,
            &self.proof,
        )?;
        Ok(json!({
            "version": VERSION,
            "claim": self.statement,
            "result": result,
            "release": release,
        }))
    }
}

/// Checks a release before an expensive proof starts. The finished proof
/// repeats this check on its own.
pub fn verify_release(programs: &str, manifest: &[u8], signature: &[u8]) -> Result<()> {
    release(KEY, programs, manifest, signature).map(|_| ())
}

fn release(key: &str, programs: &str, manifest: &[u8], signature: &[u8]) -> Result<Value> {
    if manifest.len() > 64 * 1024 || signature.len() > 4096 || programs.len() > 4096 {
        return Err(UNSIGNED);
    }
    let signer = PublicKey::from_openssh(key).map_err(|_| UNSIGNED)?;
    let signature = SshSig::from_pem(signature).map_err(|_| UNSIGNED)?;
    signer
        .verify("kassiber-release", manifest, &signature)
        .map_err(|_| UNSIGNED)?;
    let mut lines = std::str::from_utf8(manifest).map_err(|_| UNSIGNED)?.lines();
    if lines.next() != Some("# Kassiber release manifest v1") {
        return Err(UNSIGNED);
    }
    let version = lines
        .next()
        .and_then(|v| v.strip_prefix("# Version: "))
        .ok_or(UNSIGNED)?;
    if version.is_empty()
        || version.len() > 80
        || !version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
    {
        return Err(UNSIGNED);
    }
    let expected = format!("{:x}", Sha256::digest(programs));
    let mut commit = None;
    for line in lines {
        let (hash, name) = line.split_once("  ").ok_or(UNSIGNED)?;
        let Some(revision) = name
            .strip_prefix("kassiber-proof-v1-")
            .and_then(|name| name.strip_suffix(".txt"))
        else {
            continue;
        };
        if commit.is_some()
            || hash != expected
            || revision.len() != 40
            || !revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(UNSIGNED);
        }
        commit = Some(revision);
    }
    Ok(json!({"version":version,"commit":commit.ok_or(UNSIGNED)?,
        "key":signer.fingerprint(ssh_key::HashAlg::Sha256).to_string()}))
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
            manifest: vec![],
            signature: vec![],
            output,
            proof: b"mathematics".to_vec(),
        }
    }

    fn owned(network: &str) -> Proof {
        let mut chain = Programs(PROGRAMS).chain("mainnet").unwrap();
        chain.network = network.into();
        let message = "For Example Bank, 2026-12-24".into();
        proof(Statement::Owned { message, chain }, vec![0xeb, 0x17, 0])
    }

    /// Signs a release of these programs the way the release process does.
    fn release_of(
        key: &PrivateKey,
        programs: &str,
        change: impl Fn(String) -> String,
    ) -> (Vec<u8>, Vec<u8>) {
        let manifest = change(format!(
            "# Kassiber release manifest v1\n# Version: 2.4.0-alpha.7\n{:x}  kassiber-proof-v1-{}.txt\n",
            Sha256::digest(programs),
            "a".repeat(40),
        ));
        let signature = key
            .sign("kassiber-release", HashAlg::Sha512, manifest.as_bytes())
            .unwrap()
            .to_pem(LineEnding::LF)
            .unwrap();
        (manifest.into_bytes(), signature.into_bytes())
    }

    fn fine(_: &str, _: &[u8], _: &[u8], _: &[u8], _: &[u8]) -> std::result::Result<(), String> {
        Ok(())
    }

    #[test]
    fn only_a_signed_release_of_these_programs_counts() {
        assert_eq!(
            KEY,
            include_str!("../../../packaging/release/kassiber-release.pub").trim()
        );
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[23; 32]));
        let public = key.public_key().to_openssh().unwrap();
        let mut signed = owned("mainnet");
        // Unsigned programs count only while they are this build's own.
        assert!(signed.verify_with(&public, fine).is_err());
        (signed.manifest, signed.signature) = release_of(&key, &signed.programs, |text| text);
        let claims = signed.verify_with(&public, fine).unwrap();
        assert_eq!(claims["release"]["version"], "2.4.0-alpha.7");
        assert_eq!(claims["release"]["commit"], "a".repeat(40));
        assert_eq!(claims["result"]["sats"], 3051);
        assert!(
            signed.verify(fine).is_err(),
            "the test key signs no release"
        );

        for change in [
            |text: String| text.replace("kassiber-proof-v1-", "kassiber-cli-"),
            |text: String| {
                let line = text.lines().last().unwrap().to_owned();
                format!("{text}{line}\n")
            },
            |text: String| text.replace("release manifest v1", "release manifest v2"),
        ] {
            (signed.manifest, signed.signature) = release_of(&key, &signed.programs, change);
            assert!(signed.verify_with(&public, fine).is_err());
        }
        (signed.manifest, signed.signature) = release_of(&key, &signed.programs, |text| text);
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
    fn a_proof_has_one_encoding_and_a_newer_one_says_so() {
        let proof = owned("regtest");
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
        newer[MAGIC.len() - 2] = b'2';
        assert_eq!(Proof::parse(&newer).err(), Some(NEWER));
    }

    #[test]
    fn every_word_of_a_statement_reaches_the_program() {
        let first = owned("mainnet").statement.input().unwrap();
        let mut other = owned("mainnet");
        let Statement::Owned { message, .. } = &mut other.statement else {
            unreachable!()
        };
        message.push('!');
        let second = other.statement.input().unwrap();
        assert_ne!(first[..32], second[..32]);
        assert_ne!(first[96..], second[96..]);
        let report = |year| {
            Statement::Report {
                code: "x".into(),
                year,
            }
            .input()
            .unwrap()
        };
        // postcard's Option<i32>: a flag, then a zigzag varint.
        assert_eq!(report(None)[32..], [0]);
        assert_eq!(report(Some(2026))[32..], [1, 0xd4, 0x1f]);
        for bad in ["", "two\nlines", &"x".repeat(201)] {
            assert!(message_digest(bad).is_err());
        }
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
    }

    #[test]
    fn another_block_list_is_refused_on_the_real_network() {
        let key = PrivateKey::from(Ed25519Keypair::from_seed(&[23; 32]));
        let public = key.public_key().to_openssh().unwrap();
        for (network, fits) in [("mainnet", false), ("regtest", true)] {
            let mut proof = owned(network);
            let Statement::Owned { chain, .. } = &mut proof.statement else {
                unreachable!()
            };
            chain.root = "11".repeat(32);
            (proof.manifest, proof.signature) = release_of(&key, &proof.programs, |text| text);
            assert_eq!(proof.verify_with(&public, fine).is_ok(), fits);
        }
    }
}
