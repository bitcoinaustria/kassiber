//! The public records BC-UR carries: `crypto-output` (BCR-2020-010), `crypto-hdkey`
//! (BCR-2020-007) and `crypto-account` (BCR-2020-015), written out as descriptors.
//! A private key is refused by name; anything these standards do not describe is unreadable.

use bitcoin::bip32::{ChildNumber, Xpub};
use bitcoin::secp256k1::PublicKey;
use minicbor::{data::Type, Decoder};

use crate::Refusal;

type Result<T> = std::result::Result<T, Refusal>;

const HARDENED: u32 = 1 << 31;
/// The tags of `crypto-hdkey` and of its later name, `hdkey`.
const HD_KEY: u64 = 303;
const HD_KEY_V2: u64 = 40303;
/// Bitcoin Core's limit for one multisig script.
const MAX_COSIGNERS: u64 = 20;

fn bad<E>(_: E) -> Refusal {
    Refusal::Unreadable
}

fn whole<T>(cbor: &[u8], read: impl FnOnce(&mut Decoder) -> Result<T>) -> Result<T> {
    let mut d = Decoder::new(cbor);
    let value = read(&mut d)?;
    if d.position() != cbor.len() {
        return Err(Refusal::Unreadable);
    }
    Ok(value)
}

fn tag(d: &mut Decoder) -> Result<u64> {
    d.tag().map(|t| t.as_u64()).map_err(bad)
}

/// A definite-length map's fields. Each may appear once.
fn fields(d: &mut Decoder, mut field: impl FnMut(&mut Decoder, u8) -> Result<()>) -> Result<()> {
    let mut seen = 0u32;
    for _ in 0..d.map().map_err(bad)?.ok_or(Refusal::Unreadable)? {
        let key = d.u8().map_err(bad)?;
        let bit = 1u32.checked_shl(key.into()).ok_or(Refusal::Unreadable)?;
        if seen & bit != 0 {
            return Err(Refusal::Unreadable);
        }
        seen |= bit;
        field(d, key)?;
    }
    Ok(())
}

/// `ur:bytes`: one byte string.
pub(crate) fn bytes(cbor: &[u8]) -> Result<Vec<u8>> {
    whole(cbor, |d| d.bytes().map(<[u8]>::to_vec).map_err(bad))
}

pub(crate) fn output(cbor: &[u8]) -> Result<String> {
    whole(cbor, |d| script(d, None))?.ok_or(Refusal::Cosigner)
}

/// One key on its own. Its path names the script; without a standard path the import asks.
pub(crate) fn key(cbor: &[u8]) -> Result<String> {
    let key = whole(cbor, |d| {
        if d.datatype().ok() == Some(Type::Tag) && !matches!(tag(d)?, HD_KEY | HD_KEY_V2) {
            return Err(Refusal::Unreadable);
        }
        hd_key(d, None)
    })?;
    let path: Vec<Option<u32>> = key.path.iter().map(|n| n.checked_sub(HARDENED)).collect();
    let text = key.text();
    match path[..] {
        [Some(44), Some(_), Some(_)] => Ok(format!("pkh({text})")),
        [Some(49), Some(_), Some(_)] => Ok(format!("sh(wpkh({text}))")),
        [Some(84), Some(_), Some(_)] => Ok(format!("wpkh({text})")),
        [Some(86), Some(_), Some(_)] => Ok(format!("tr({text})")),
        [Some(45 | 48), ..] => Err(Refusal::Cosigner),
        _ if key.children.is_some() => Err(Refusal::Unreadable),
        _ => key.xpub.map(|x| x.to_string()).ok_or(Refusal::Unreadable),
    }
}

/// An account in every script its device offers. Multisig keys are left out: on their own they
/// are no wallet.
pub(crate) fn account(cbor: &[u8]) -> Result<String> {
    let outputs = whole(cbor, |d| {
        let (mut root, mut outputs) = (None, Vec::new());
        fields(d, |d, field| match field {
            1 => {
                root = Some(d.u32().map_err(bad)?);
                Ok(())
            }
            // The fingerprint comes first, and every key without its own needs it.
            2 if root.is_some() => {
                let n = d.array().map_err(bad)?.ok_or(Refusal::Unreadable)?;
                if !(1..=32).contains(&n) {
                    return Err(Refusal::Unreadable);
                }
                for _ in 0..n {
                    outputs.extend(script(d, root)?);
                }
                Ok(())
            }
            _ => Err(Refusal::Unreadable),
        })?;
        Ok(outputs)
    })?;
    match &outputs[..] {
        [] => Err(Refusal::Cosigner),
        [one] => Ok(one.clone()),
        // Descriptors use no character that JSON escapes.
        many => Ok(format!(
            "{{\"descriptors\":[{}]}}",
            many.iter()
                .map(|d| format!("{{\"desc\":\"{d}\"}}"))
                .collect::<Vec<_>>()
                .join(",")
        )),
    }
}

/// A script as a descriptor, or None when it is only one participant's multisig key.
fn script(d: &mut Decoder, root: Option<u32>) -> Result<Option<String>> {
    let mut kind = tag(d)?;
    if kind == 308 {
        kind = tag(d)?;
    }
    let wrap = |name: &str, inner: Option<String>| inner.map(|s| format!("{name}({s})"));
    match kind {
        400 => {
            let kind = tag(d)?;
            let inner = match kind {
                404 => Some(format!("wpkh({})", any_key(d, root)?)),
                401 => {
                    let kind = tag(d)?;
                    wrap("wsh", multisig(d, kind, root)?)
                }
                _ => multisig(d, kind, root)?,
            };
            Ok(wrap("sh", inner))
        }
        401 => {
            let kind = tag(d)?;
            Ok(wrap("wsh", multisig(d, kind, root)?))
        }
        403 => Ok(Some(format!("pkh({})", any_key(d, root)?))),
        404 => Ok(Some(format!("wpkh({})", any_key(d, root)?))),
        409 => Ok(Some(format!("tr({})", any_key(d, root)?))),
        _ => Err(Refusal::NotAWallet),
    }
}

fn multisig(d: &mut Decoder, kind: u64, root: Option<u32>) -> Result<Option<String>> {
    let name = match kind {
        406 => "multi",
        407 => "sortedmulti",
        410 => {
            any_key(d, root)?;
            return Ok(None);
        }
        // The same, from devices that do not write the `cosigner` tag.
        HD_KEY | HD_KEY_V2 => {
            hd_key(d, root)?;
            return Ok(None);
        }
        _ => return Err(Refusal::NotAWallet),
    };
    let (mut threshold, mut keys) = (0, Vec::new());
    fields(d, |d, field| match field {
        1 => {
            threshold = d.u32().map_err(bad)?;
            Ok(())
        }
        2 => {
            let n = d.array().map_err(bad)?.ok_or(Refusal::Unreadable)?;
            if n > MAX_COSIGNERS {
                return Err(Refusal::Unreadable);
            }
            for _ in 0..n {
                keys.push(any_key(d, root)?);
            }
            Ok(())
        }
        _ => Err(Refusal::Unreadable),
    })?;
    if threshold == 0 || threshold as usize > keys.len() {
        return Err(Refusal::Unreadable);
    }
    Ok(Some(format!("{name}({threshold},{})", keys.join(","))))
}

fn any_key(d: &mut Decoder, root: Option<u32>) -> Result<String> {
    match tag(d)? {
        HD_KEY | HD_KEY_V2 => Ok(hd_key(d, root)?.text()),
        306 | 40306 => plain_key(d),
        _ => Err(Refusal::Unreadable),
    }
}

/// `crypto-eckey` (BCR-2020-008): one fixed key without children.
fn plain_key(d: &mut Decoder) -> Result<String> {
    let mut key = None;
    fields(d, |d, field| match field {
        1 if d.u32().map_err(bad)? == 0 => Ok(()),
        2 => public(d),
        3 => {
            key = Some(point(d)?);
            Ok(())
        }
        _ => Err(Refusal::Unreadable),
    })?;
    key.map(|k| k.to_string()).ok_or(Refusal::Unreadable)
}

fn public(d: &mut Decoder) -> Result<()> {
    match d.bool() {
        Ok(false) => Ok(()),
        Ok(true) => Err(Refusal::PrivateKey),
        Err(_) => Err(Refusal::Unreadable),
    }
}

fn point(d: &mut Decoder) -> Result<PublicKey> {
    let bytes = d.bytes().map_err(bad)?;
    // 32 bytes, or 33 with a zero in front, is how both records hold a private key.
    if bytes.len() == 32 || bytes.len() == 33 && bytes[0] == 0 {
        return Err(Refusal::PrivateKey);
    }
    if bytes.len() != 33 {
        return Err(Refusal::Unreadable);
    }
    PublicKey::from_slice(bytes).map_err(bad)
}

struct HdKey {
    public_key: PublicKey,
    xpub: Option<Xpub>,
    fingerprint: Option<u32>,
    path: Vec<u32>,
    children: Option<String>,
}

impl HdKey {
    /// The key as a descriptor writes it, with receive and change branches for an account that
    /// names no children.
    fn text(&self) -> String {
        let origin = match (self.fingerprint, &self.path[..]) {
            (Some(fp), path) if !path.is_empty() => {
                let steps: String = path
                    .iter()
                    .map(|n| match n.checked_sub(HARDENED) {
                        Some(n) => format!("/{n}h"),
                        None => format!("/{n}"),
                    })
                    .collect();
                format!("[{fp:08x}{steps}]")
            }
            _ => String::new(),
        };
        match &self.xpub {
            Some(x) => format!(
                "{origin}{x}{}",
                self.children.as_deref().unwrap_or("/<0;1>/*")
            ),
            None => format!("{origin}{}", self.public_key),
        }
    }
}

fn hd_key(d: &mut Decoder, root: Option<u32>) -> Result<HdKey> {
    let (mut key, mut chain, mut network, mut parent) = (None, None, None, None);
    let (mut origin, mut children) = (Keypath::default(), None);
    fields(d, |d, field| {
        match field {
            // A master key record is always private.
            1 | 2 => public(d)?,
            3 => key = Some(point(d)?),
            4 => {
                let bytes = d.bytes().map_err(bad)?;
                chain = Some(<[u8; 32]>::try_from(bytes).map_err(bad)?);
            }
            5 => {
                if !matches!(tag(d)?, 305 | 40305) {
                    return Err(Refusal::Unreadable);
                }
                fields(d, |d, field| match (field, d.u32().map_err(bad)?) {
                    (1, 0) => Ok(()),
                    (1, _) => Err(Refusal::NotAWallet),
                    (2, n @ 0..=1) => {
                        network = Some(n);
                        Ok(())
                    }
                    _ => Err(Refusal::Unreadable),
                })?;
            }
            6 => origin = keypath(d)?,
            7 => {
                // An account names whole accounts. Some devices still add `0/*` here, which
                // would drop the change addresses.
                let path = keypath(d)?;
                if root.is_none() {
                    children = Some(path);
                }
            }
            8 => parent = Some(d.u32().map_err(bad)?),
            9 | 10 => {
                d.str().map_err(bad)?;
            }
            _ => return Err(Refusal::Unreadable),
        }
        Ok(())
    })?;
    let public_key = key.ok_or(Refusal::Unreadable)?;
    let path = origin.fixed()?;
    // The second step of a standard path is the coin, and `use-info` may leave it out.
    const STANDARD: [u32; 5] = [44, 48, 49, 84, 86];
    if let [purpose, coin, ..] = path[..] {
        if STANDARD.contains(&(purpose ^ HARDENED)) && !matches!(coin ^ HARDENED, 0 | 1) {
            return Err(Refusal::NotAWallet);
        }
    }
    let children = children.map(|c: Keypath| c.derivation()).transpose()?;
    let xpub = match chain {
        None if children.is_some() => return Err(Refusal::Unreadable),
        None => None,
        Some(chain) => {
            let depth = origin.depth.unwrap_or(path.len() as u8);
            // Some devices leave the network out and let the path's coin type say it.
            let test = network.map_or(path.get(1) == Some(&(HARDENED + 1)), |n| n == 1);
            let parent = parent
                .or(origin.fingerprint.filter(|_| depth == 1))
                .unwrap_or_default();
            Some(Xpub {
                network: if test {
                    bitcoin::NetworkKind::Test
                } else {
                    bitcoin::NetworkKind::Main
                },
                depth,
                parent_fingerprint: parent.to_be_bytes().into(),
                child_number: ChildNumber::from(path.last().copied().unwrap_or_default()),
                public_key,
                chain_code: chain.into(),
            })
        }
    };
    Ok(HdKey {
        public_key,
        xpub,
        // A key's own fingerprint counts before its account's (BCR-2020-015).
        fingerprint: origin.fingerprint.or(root),
        path,
        children,
    })
}

#[derive(Default)]
struct Keypath {
    steps: Vec<Step>,
    fingerprint: Option<u32>,
    depth: Option<u8>,
}

enum Step {
    Child(u32),
    /// One child for receiving, one for change.
    Pair(u32, u32),
    Any,
}

impl Keypath {
    fn fixed(&self) -> Result<Vec<u32>> {
        self.steps
            .iter()
            .map(|s| match s {
                Step::Child(n) => Ok(*n),
                _ => Err(Refusal::Unreadable),
            })
            .collect()
    }

    /// What follows the key in a descriptor. A public key has no hardened children.
    fn derivation(&self) -> Result<String> {
        let mut out = String::new();
        for step in &self.steps {
            match step {
                Step::Child(n) | Step::Pair(n, _) | Step::Pair(_, n) if *n >= HARDENED => {
                    return Err(Refusal::Unreadable)
                }
                Step::Child(n) => out.push_str(&format!("/{n}")),
                Step::Pair(a, b) => out.push_str(&format!("/<{a};{b}>")),
                Step::Any => out.push_str("/*"),
            }
        }
        Ok(out)
    }
}

fn keypath(d: &mut Decoder) -> Result<Keypath> {
    if !matches!(tag(d)?, 304 | 40304) {
        return Err(Refusal::Unreadable);
    }
    let mut path = Keypath::default();
    fields(d, |d, field| {
        match field {
            1 => {
                let end = d.array().map_err(bad)?.ok_or(Refusal::Unreadable)?;
                if end > 20 {
                    return Err(Refusal::Unreadable);
                }
                let mut at = 0;
                while at < end {
                    if d.datatype().map_err(bad)? != Type::Array {
                        path.steps.push(Step::Child(child(d)?));
                        at += 2;
                        continue;
                    }
                    match d.array().map_err(bad)? {
                        Some(0) => {
                            if d.bool().map_err(bad)? {
                                return Err(Refusal::Unreadable);
                            }
                            path.steps.push(Step::Any);
                            at += 2;
                        }
                        Some(4) => {
                            path.steps.push(Step::Pair(child(d)?, child(d)?));
                            at += 1;
                        }
                        _ => return Err(Refusal::Unreadable),
                    }
                }
                if at != end {
                    return Err(Refusal::Unreadable);
                }
            }
            2 => path.fingerprint = Some(d.u32().map_err(bad)?),
            3 => path.depth = Some(d.u8().map_err(bad)?),
            _ => return Err(Refusal::Unreadable),
        }
        Ok(())
    })?;
    Ok(path)
}

fn child(d: &mut Decoder) -> Result<u32> {
    let n = d.u32().map_err(bad)?;
    if n >= HARDENED {
        return Err(Refusal::Unreadable);
    }
    Ok(n + if d.bool().map_err(bad)? { HARDENED } else { 0 })
}
