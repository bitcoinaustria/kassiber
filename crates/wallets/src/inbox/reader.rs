//! Only a typed public policy leaves this one-shot reader. Private fields
//! are skipped by the JSON parser, never decoded as keys or recovery words.
use kassiber_ipc::process::{ChildCommand, Stdio};
use serde::de::IgnoredAny;
use serde::Deserialize;
use std::io::{Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const WORKER_FLAG: &str = "--wallet-public-recovery";
const LIMIT: usize = 65536;

// Restrict the simple descriptor envelope to one policy. In particular,
// never silently pick one branch out of a multi-account wallet.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    descriptor: &'a str,
    change_descriptor: Option<&'a str>,
    seed: Option<IgnoredAny>,
    xprv: Option<IgnoredAny>,
    private_key: Option<IgnoredAny>,
    mnemonic: Option<IgnoredAny>,
    #[serde(rename = "label")]
    _label: Option<IgnoredAny>,
    #[serde(rename = "passphrase")]
    _passphrase: Option<IgnoredAny>,
}

struct Electrum<'a> {
    wallet_type: &'a str,
    keystore: Keystore<'a>,
}

// Electrum may also include arbitrary transaction history and contacts.
// Skip those in place and reject extra policy sources, including xN/
// cosigners, before selecting the one standard account.
impl<'de> Deserialize<'de> for Electrum<'de> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{Error, MapAccess, Visitor};
        struct Wallet;
        impl<'de> Visitor<'de> for Wallet {
            type Value = Electrum<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("one Electrum account")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut wallet_type = None;
                let mut keystore = None;
                while let Some(field) = map.next_key::<&str>()? {
                    match field {
                        "wallet_type" if wallet_type.is_none() => {
                            wallet_type = Some(map.next_value()?)
                        }
                        "keystore" if keystore.is_none() => keystore = Some(map.next_value()?),
                        "wallet_type" | "keystore" | "xpub" | "accounts" | "policyType"
                        | "descriptor" | "descriptors" | "keystores" | "extendedPublicKeys"
                        | "change_descriptor" => return Err(M::Error::custom("mixed policies")),
                        key if key.starts_with('x') && key.ends_with('/') => {
                            return Err(M::Error::custom("extra cosigner"))
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(Electrum {
                    wallet_type: wallet_type
                        .ok_or_else(|| M::Error::missing_field("wallet_type"))?,
                    keystore: keystore.ok_or_else(|| M::Error::missing_field("keystore"))?,
                })
            }
        }
        d.deserialize_map(Wallet)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keystore<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    xpub: &'a str,
    derivation: Option<&'a str>,
    root_fingerprint: Option<&'a str>,
    #[serde(rename = "xprv")]
    _xprv: Option<IgnoredAny>,
    #[serde(rename = "seed")]
    _seed: Option<IgnoredAny>,
    #[serde(rename = "passphrase")]
    _passphrase: Option<IgnoredAny>,
    #[serde(rename = "pw_hash_version")]
    _version: Option<IgnoredAny>,
    #[serde(rename = "seed_type")]
    _seed_type: Option<IgnoredAny>,
    #[serde(rename = "label")]
    _label: Option<IgnoredAny>,
}

fn electrum_policy(wallet: Electrum<'_>) -> Option<String> {
    use bitcoin::bip32::{DerivationPath, Fingerprint, Xpub};
    let k = wallet.keystore;
    if wallet.wallet_type != "standard" || k.kind != "bip32" || !(100..=120).contains(&k.xpub.len())
    {
        return None;
    }
    // Electrum encodes the script in the extended public key version.
    // Never infer it from a filename, an address or a derivation path.
    let mut raw = bitcoin::base58::decode_check(k.xpub).ok()?;
    if raw.len() != 78 {
        return None;
    }
    let version = u32::from_be_bytes(raw[..4].try_into().ok()?);
    let (main, script) = match version {
        0x0488b21e => (true, "pkh"),
        0x043587cf => (false, "pkh"),
        0x049d7cb2 => (true, "sh-wpkh"),
        0x044a5262 => (false, "sh-wpkh"),
        0x04b24746 => (true, "wpkh"),
        0x045f1cf6 => (false, "wpkh"),
        _ => return None,
    };
    raw[..4].copy_from_slice(&if main { 0x0488b21eu32 } else { 0x043587cfu32 }.to_be_bytes());
    let xpub = Xpub::decode(&raw).ok()?;
    let origin = match (k.root_fingerprint, k.derivation) {
        (None, None) => String::new(),
        (Some(fp), Some(path)) => {
            if fp.len() != 8 || path.len() > 3072 {
                return None;
            }
            let fp = fp.parse::<Fingerprint>().ok()?;
            let path = path.parse::<DerivationPath>().ok()?;
            if path.len() != usize::from(xpub.depth)
                || path
                    .as_ref()
                    .last()
                    .is_some_and(|last| last != &xpub.child_number)
            {
                return None;
            }
            if path.is_empty() {
                if fp != xpub.fingerprint() {
                    return None;
                }
                format!("[{fp}]")
            } else {
                format!("[{fp}/{path}]")
            }
        }
        _ => return None,
    };
    let key = format!("{origin}{xpub}/<0;1>/*");
    Some(match script {
        "sh-wpkh" => format!("sh(wpkh({key}))"),
        _ => format!("{script}({key})"),
    })
}

fn project(bytes: &[u8]) -> Option<String> {
    let source = if let Ok(wallet) = serde_json::from_slice::<Envelope>(bytes) {
        if wallet.seed.is_none()
            && wallet.xprv.is_none()
            && wallet.mnemonic.is_none()
            && wallet.private_key.is_none()
        {
            return None;
        }
        if wallet.descriptor.len() + wallet.change_descriptor.map_or(0, str::len) > LIMIT
            || wallet.descriptor.contains(['\n', '\r'])
            || wallet.descriptor.trim_start().starts_with('#')
        {
            return None;
        }
        match wallet.change_descriptor {
            Some(change) => {
                crate::interchange::check_pair(wallet.descriptor, change).ok()?;
                format!("{}\n{change}", wallet.descriptor)
            }
            None => wallet.descriptor.to_owned(),
        }
    } else {
        electrum_policy(serde_json::from_slice::<Electrum>(bytes).ok()?)?
    };
    super::detect::public_export(&source)
}

pub fn serve_wallet_reader() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    if kassiber_ipc::sandbox::restrict_worker().is_err() {
        return ExitCode::FAILURE;
    }
    let mut input = std::io::stdin().lock();
    let mut size = [0; 4];
    if input.read_exact(&mut size).is_err() {
        return ExitCode::FAILURE;
    }
    let len = u32::from_be_bytes(size) as usize;
    if !(1..=super::MAX_FILE as usize).contains(&len) {
        return ExitCode::FAILURE;
    }
    let mut bytes = Zeroizing::new(vec![0; len]);
    if input.read_exact(&mut bytes).is_err() || input.read(&mut [0]).ok() != Some(0) {
        return ExitCode::FAILURE;
    }
    let Some(public) = project(&bytes) else {
        return ExitCode::FAILURE;
    };
    drop(bytes);
    let mut out = std::io::stdout().lock();
    if public.len() > LIMIT
        || out
            .write_all(public.as_bytes())
            .and_then(|_| out.flush())
            .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg_attr(test, allow(dead_code))]
fn isolated(bytes: &[u8]) -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    let program = std::path::PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let program = std::env::current_exe().ok()?;
    let mut command = ChildCommand::new(&program);
    command
        .arg(WORKER_FLAG)
        .env_clear()
        .stdio_only()
        .stdin(Stdio::Pipe)
        .stdout(Stdio::Pipe)
        .stderr(Stdio::Null);
    #[cfg(unix)]
    command.current_dir("/");
    #[cfg(windows)]
    command.app_container().current_dir(program.parent()?);
    let mut child = command.spawn().ok()?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    std::thread::scope(|scope| {
        let io =
            std::thread::Builder::new().spawn_scoped(scope, move || -> std::io::Result<Vec<u8>> {
                input.write_all(&(bytes.len() as u32).to_be_bytes())?;
                input.write_all(bytes)?;
                drop(input);
                let mut reply = Vec::new();
                output.take(LIMIT as u64 + 1).read_to_end(&mut reply)?;
                Ok(reply)
            });
        let until = Instant::now() + Duration::from_secs(5);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if io.is_ok() && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        };
        let reply = io.ok()?.join().ok()?.ok()?;
        (status.success() && reply.len() <= LIMIT).then_some(reply)
    })
}

pub(super) fn read(bytes: &[u8]) -> Option<String> {
    #[cfg(test)]
    let reply = project(bytes)?.into_bytes();
    #[cfg(not(test))]
    let reply = isolated(bytes)?;
    // No diagnostics, surrounding text, comments or extra records from a
    // worker can reach the form. Reparse and require canonical serialization.
    if reply.len() > LIMIT {
        return None;
    }
    let text = std::str::from_utf8(&reply).ok()?;
    let checked = super::detect::public_export(text)?;
    (checked == text).then_some(checked)
}
