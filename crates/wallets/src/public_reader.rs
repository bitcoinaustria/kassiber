//! One-shot Bitcoin export reader. Only canonical public policies cross the
//! worker boundary. No file names, book handles, environment or diagnostics.
use kassiber_ipc::process::{ChildCommand, Stdio};
use kassiber_qr_frames::{self as frames, Refusal};
use serde_json::json;
use std::io::{Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const WORKER_FLAG: &str = "--wallet-public-reader";
const LIMIT: usize = 65536;
const MAX_FILE: usize = 8 * 1024 * 1024;
/// Far above any export, including a watch-only wallet with its history, and
/// small enough to read once per network while a folder is previewed.
const FINGERPRINT_LIMIT: usize = 256 * 1024;
const NETWORKS: [&str; 5] = ["main", "test", "testnet4", "regtest", "signet"];

fn qr(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let gray = reader.decode().ok()?.into_luma8();
    let mut codes = quircs::Quirc::default();
    let mut iter = codes.identify(gray.width() as usize, gray.height() as usize, &gray);
    let code = iter.next()?.ok()?.decode().ok()?.payload;
    iter.next().is_none().then_some(code)
}

fn policies(text: &str, network: &str) -> Option<Vec<String>> {
    use crate::{descriptors as d, material};
    if text.len() > 1024 * 1024 {
        return None;
    }
    let text = text.trim();
    if text.starts_with("xpub") || text.starts_with("tpub") {
        if !(111..=112).contains(&text.len()) {
            return None;
        }
        // The script type remains an explicit choice in the form.
        let key = text.parse::<bitcoin::bip32::Xpub>().ok()?;
        return ((network == "main") == (key.network == bitcoin::NetworkKind::Main))
            .then(|| vec![key.to_string()]);
    }
    let configs = material::public_accounts(text, &json!({"network":network})).ok()?;
    if !(1..=16).contains(&configs.len()) {
        return None;
    }
    configs
        .into_iter()
        .map(|mut cfg| {
            cfg["network"] = json!(network);
            let descriptor = d::encode_public(&cfg)?;
            if cfg["descriptor_source"] == "bsms" {
                // Preserve explicit receive-only restrictions through save.
                let plan = d::load(&cfg).ok()??;
                let targets = plan.derive(Some(0), 0, 1).ok()?;
                let first = targets.first()?["address"].as_str()?;
                Some(format!(
                    "BSMS 1.0\n{descriptor}\nNo path restrictions\n{first}"
                ))
            } else if cfg["synthesize_change"] == false {
                // Reparse as a one-row Core export on both sides of the
                // worker boundary and at save. A bare /0/* infers change.
                Some(json!({"descriptors":[{"desc":descriptor}]}).to_string())
            } else {
                Some(descriptor)
            }
        })
        .collect()
}

/// Whether the import's own validator refuses this text as spending material.
fn holds_private_key(text: &str, network: &str) -> bool {
    crate::material::public_accounts(text, &json!({"network":network}))
        .is_err_and(|e| e.into_app().code == crate::descriptors::spending_error().code)
}

/// The worker's reply: a list of policies, or the reason for a refusal it can name.
fn project(bytes: &[u8], network: &str) -> Option<String> {
    let image;
    let bytes = if bytes.starts_with(b"\x89PNG") || bytes.starts_with(b"\xff\xd8") {
        image = Zeroizing::new(qr(bytes)?);
        &image[..]
    } else {
        bytes
    };
    let mut text = std::str::from_utf8(bytes).ok()?;
    let export;
    if frames::is_frame(text) {
        match frames::read(text) {
            Ok(decoded) => export = Zeroizing::new(decoded),
            Err(refusal) => return serde_json::to_string(refusal.code()).ok(),
        }
        text = &export;
    }
    if holds_private_key(text, network) {
        return serde_json::to_string(Refusal::PrivateKey.code()).ok();
    }
    serde_json::to_string(&policies(text, network)?).ok()
}

pub fn serve_wallet_reader() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    if kassiber_ipc::sandbox::restrict_worker().is_err() {
        return ExitCode::FAILURE;
    }
    let mut input = std::io::stdin().lock();
    let mut id = [0];
    if input.read_exact(&mut id).is_err() {
        return ExitCode::FAILURE;
    }
    let Some(network) = NETWORKS.get(id[0] as usize) else {
        return ExitCode::FAILURE;
    };
    let mut size = [0; 4];
    if input.read_exact(&mut size).is_err() {
        return ExitCode::FAILURE;
    }
    let len = u32::from_be_bytes(size) as usize;
    if !(1..=MAX_FILE).contains(&len) {
        return ExitCode::FAILURE;
    }
    let mut bytes = Zeroizing::new(vec![0; len]);
    if input.read_exact(&mut bytes).is_err() || input.read(&mut [0]).ok() != Some(0) {
        return ExitCode::FAILURE;
    }
    let Some(public) = project(&bytes, network) else {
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

fn isolated(bytes: &[u8], network: u8) -> Option<Vec<u8>> {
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
                input.write_all(&[network])?;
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

/// Reparse every worker output and require an exact canonical round trip.
/// The Smart Import handoff can use this on explicitly selected bytes.
/// The error names a private key, and what is wrong with captured QR code frames.
pub fn read(bytes: &[u8], network: &str) -> Result<Vec<String>, Option<Refusal>> {
    if !(1..=MAX_FILE).contains(&bytes.len()) {
        return Err(None);
    }
    let id = NETWORKS.iter().position(|n| *n == network).ok_or(None)?;
    let reply = isolated(bytes, id as u8).ok_or(None)?;
    let Ok(result) = serde_json::from_slice::<Vec<String>>(&reply) else {
        let code: String = serde_json::from_slice(&reply).map_err(|_| None)?;
        return Err(Refusal::from_code(&code));
    };
    if !(1..=16).contains(&result.len()) {
        return Err(None);
    }
    for text in &result {
        if policies(text, network).as_deref() != Some(std::slice::from_ref(text)) {
            return Err(None);
        }
    }
    Ok(result)
}

/// One hash per set of public accounts, whatever the file's layout or
/// comments, and the Bitcoin networks that read it: an export for another
/// network is not a copy, since a book may only read one of the two. `None`
/// for a file over the limit and for anything [`read`] would refuse, so files
/// with private keys have none. Unlike `read` this runs in this process.
pub(crate) fn fingerprint(text: &str) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    if text.len() > FINGERPRINT_LIMIT {
        return None;
    }
    let read: Vec<_> = NETWORKS
        .iter()
        .filter_map(|n| Some((n, policies(text, n)?)))
        .collect();
    (!read.is_empty()).then(|| Sha256::digest(json!(read).to_string()).into())
}

pub fn read_file(path: &std::path::Path, network: &str) -> Result<Vec<String>, Option<Refusal>> {
    if !kassiber_paths::core_storage::local_path(path) {
        return Err(None);
    }
    let file = kassiber_paths::open_regular_nofollow(path).map_err(|_| None)?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| None)?;
    read(&bytes, network)
}
#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";

    #[test]
    fn one_qr_per_image_and_the_same_policy_as_text() {
        use image::{GrayImage, ImageFormat, Luma};
        let text = format!("wpkh({KEY})");
        let code = qr_code::QrCode::new(&text).unwrap();
        let side = (code.width() as u32 + 8) * 6;
        let image = |copies, format| {
            let img = GrayImage::from_fn(side * copies, side, |x, y| {
                let i = (x % side / 6) as usize;
                let j = (y / 6) as usize;
                let inside = 4..4 + code.width();
                let ink = inside.contains(&i)
                    && inside.contains(&j)
                    && code[(i - 4, j - 4)] == qr_code::Color::Dark;
                Luma([if ink { 0 } else { 255 }])
            });
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, format).unwrap();
            out.into_inner()
        };
        let expected = project(text.as_bytes(), "main").unwrap();
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            assert_eq!(project(&image(1, format), "main").unwrap(), expected);
            assert!(project(&image(2, format), "main").is_none());
        }
    }
    #[test]
    fn captured_qr_frames_become_the_policies_they_carry() {
        let code = include_str!("../../qr-frames/src/vectors.txt")
            .lines()
            .find(|l| l.starts_with("ur:crypto-account/"))
            .unwrap();
        let data = project(code.as_bytes(), "main").unwrap();
        let accounts: Vec<String> = serde_json::from_str(&data).unwrap();
        // Single-key scripts only; the multisig keys in the same record are no wallets.
        let scripts = ["pkh(", "sh(wpkh(", "wpkh(", "tr("];
        assert_eq!(accounts.len(), scripts.len());
        for (account, script) in accounts.iter().zip(scripts) {
            assert!(account.starts_with(script), "{account}");
            assert_eq!(policies(account, "main").unwrap(), [account.as_str()]);
        }
        assert!(project(code.as_bytes(), "signet").is_none());
        let words = "abandon ".repeat(12);
        let seed: String = words.bytes().map(|b| format!("{b:02X}")).collect();
        let seed = format!("B$HU0100{seed}");
        for (frames, reason) in [
            ("B$HU020061", Refusal::Incomplete),
            ("ur:crypto-psbt/1-2/ae", Refusal::NotAWallet),
            (&seed, Refusal::PrivateKey),
            (&words, Refusal::PrivateKey),
        ] {
            let reply = project(frames.as_bytes(), "main").unwrap();
            assert_eq!(reply, format!("\"{}\"", reason.code()));
        }
    }

    #[test]
    fn nunchuk_bsms_verifies_the_external_address_before_adding_change() {
        use crate::{descriptors as d, material};
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/python_descriptors.json")).unwrap();
        let key = vectors["materials"][0]["material"].as_str().unwrap();
        let body = format!("wpkh([00000000/84'/0'/0']{key}/*)");
        let first = |desc: &str| {
            let plan = d::load(&json!({"descriptor":desc})).ok().unwrap().unwrap();
            plan.derive(Some(0), 0, 1).ok().unwrap()[0]["address"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let record = |desc: &str, address: &str| {
            let checksum = miniscript::descriptor::checksum::desc_checksum(desc).unwrap();
            format!("BSMS 1.0\n{desc}#{checksum}\nNo path restrictions\n{address}")
        };
        let external = first(&body.replace("/*", "/0/*"));
        let input = record(&body, &external);
        assert!(
            d::load(&json!({"descriptor":input})).is_err(),
            "never reinterpret stored raw records"
        );
        let unchecked = format!("BSMS 1.0\n{body}\nNo path restrictions\n{external}");
        assert!(policies(&unchecked, "main").is_none());
        let canonical = policies(&input, "main").expect("Nunchuk account");
        assert_eq!(policies(&canonical[0], "main").unwrap(), canonical);
        let expected = body.replace("/*", "/<0;1>/*");
        assert_eq!(
            canonical,
            policies(&record(&expected, &external), "main").unwrap()
        );
        assert!(crate::review_public(canonical, "main", None).is_ok());
        let literal = record(&body, &first(&body));
        let cfg = material::normalize(&literal, &json!({})).ok().unwrap();
        assert_eq!(d::load(&cfg).ok().unwrap().unwrap().branches.len(), 1);
        assert!(policies(&input.replace('#', "#x"), "main").is_none());
        assert!(policies(&input, "test").is_none());
        assert!(policies(&record(&body, &first(&body.replace("/*", "/1/*"))), "main").is_none());
        assert!(policies(&record(&body.replace("/*", "/1/*"), &external), "main").is_none());
        assert!(material::normalize(&input, &json!({"change_descriptor":body})).is_err());
    }

    #[test]
    fn bsms_receive_only_survives_review_and_cannot_take_a_change_override() {
        use crate::{descriptors as d, material};
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/python_descriptors.json")).unwrap();
        let key = vectors["materials"][0]["material"].as_str().unwrap();
        let desc = format!("wpkh({key}/0/*)");
        let cfg = json!({"descriptor":desc,"synthesize_change":false});
        let plan = d::load(&cfg).ok().unwrap().unwrap();
        let address = plan.derive(Some(0), 0, 1).ok().unwrap()[0]["address"]
            .as_str()
            .unwrap()
            .to_owned();
        let body = format!("BSMS 1.0\nwpkh({key}/**)\n/0/*\n{address}");
        let public = policies(&body, "main").unwrap();
        assert_eq!(policies(&public[0], "main").unwrap(), public);
        let normalized = material::normalize(&public[0], &json!({"network":"main"}))
            .ok()
            .unwrap();
        assert_eq!(
            d::load(&normalized).ok().unwrap().unwrap().branches.len(),
            1
        );
        assert!(material::normalize(
            &body,
            &json!({"change_descriptor":desc.replace("/0/","/1/")})
        )
        .is_err());
        assert!(policies(&body, "signet").is_none());
        assert!(material::normalize(&body, &json!({"chain":"elements","network":"main"})).is_err());
        assert!(policies(&format!("{body}x"), "main").is_none());
    }

    #[test]
    fn only_a_canonical_public_policy_leaves_the_reader() {
        let d = format!("wpkh({KEY})");
        let text = json!({"descriptor":d,"label":"PRIVATE_MARKER"}).to_string();
        let data = project(text.as_bytes(), "main").unwrap();
        assert!(!data.contains("PRIVATE_MARKER"));
        let encoded: Vec<String> = serde_json::from_str(&data).unwrap();
        assert_eq!(policies(&encoded[0], "main").unwrap(), encoded);
        for bad in [
            format!(r#"{{"descriptor":"{d}","descriptor":"{d}"}}"#),
            format!("{d}#incorrect"),
            format!("seed: do not use\n{d}"),
            json!({"descriptor":d,"keystore":{"seed":"PRIVATE_MARKER"}}).to_string(),
            json!({"descriptor":d,"privateKey":"PRIVATE_MARKER"}).to_string(),
            json!({"descriptor":d,"change_descriptor":false}).to_string(),
            json!({"descriptor":d,"xpub":"another account"}).to_string(),
            json!({"descriptor":d,"chain":"liquid"}).to_string(),
            json!({"descriptor":d,"network":"testnet4"}).to_string(),
            json!({"descriptor":d,"network":"signet"}).to_string(),
            json!({"descriptor":d,"network":"main","bitcoin_network":"signet"}).to_string(),
            json!({"descriptor":d,"note":"abandon ".repeat(12)}).to_string(),
        ] {
            assert!(policies(&bad, "main").is_none());
        }
    }
}
