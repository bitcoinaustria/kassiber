//! One foreground transfer for a particular signed desktop release. There is
//! no scheduler, configurable URL, installer launch or permission to update.
use crate::signed::{verify_download_auto, Inputs, SignedManifest};
use crate::update::{cached_manifest, fetch, is_newer, require_enabled, Build};
use crate::verify::{manifest_entries, manifest_version};
use kassiber_envelope::get;
use kassiber_net::{
    Consent, Endpoint, Gate, HttpOptions, HttpRequest, HttpStream, Ledger, Offline as Mode,
    Request, Subsystem, TlsTrust,
};
use kassiber_paths::{desktop_package, Context};
use kassiber_pyjson::Value;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LIMIT: usize = 1024 * 1024 * 1024;
const ASSETS: &str = "release-assets.githubusercontent.com";
const SOURCE: &str = "https://github.com/bitcoinaustria/kassiber/releases/download";
pub const PART: &str = "installer.part";

// Never pass through a server response, URL (including signed query), or local path.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Offer,
    Network,
    Storage,
    Mismatch,
}
use Failure::*;

pub enum Progress {
    Bytes(usize, Option<usize>),
    Verifying,
}

/// The signer is the one the release verifier actually authenticated.
#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub sha256: String,
    pub signer_fingerprint: String,
}

fn expected(
    signed: &SignedManifest,
    running: &str,
    version: &str,
    file: &str,
    refresh: impl FnOnce() -> Result<Option<SignedManifest>, Failure>,
) -> Result<String, Failure> {
    if !desktop_package::downloadable(file)
        || !is_newer(version, running)
        || manifest_version(&signed.name).as_deref().ok() != Some(version)
    {
        return Err(Offer);
    }
    let hash = manifest_entries(&signed.manifest, &signed.name, version)
        .map_err(|_| Offer)?
        .into_iter()
        .find_map(|(name, hash)| (name == file).then_some(hash))
        .ok_or(Offer)?;
    // The cache alone grants no authority. The ordinary update check returns
    // a manifest only for a currently offered, authenticated release. Compare
    // the signature too, so another signer cannot silently replace this offer.
    if refresh()?.as_ref() != Some(signed) {
        return Err(Offer);
    }
    Ok(hash)
}

fn allowed_redirect(location: &str) -> bool {
    location.starts_with(
        "https://release-assets.githubusercontent.com/github-production-release-asset/",
    ) && location
        .bytes()
        .all(|b| b.is_ascii_graphic() && b != b'\\' && b != b'#')
}

fn request(
    gate: &Gate,
    host: &str,
    url: &str,
    offset: usize,
    deadline: Instant,
) -> Result<HttpStream, Failure> {
    let request = Request::new(
        Subsystem::Update,
        Endpoint::new(host, 443).map_err(|_| Network)?,
        TlsTrust::python_default().map_err(|_| Network)?,
    );
    let consent = Consent::explicit_trigger(&request);
    let route = gate
        .authorize(request, Some(consent))
        .map_err(|_| Offline)?;
    let mut get = HttpRequest::new("GET", url)
        .and_then(|r| r.header("User-Agent", "Kassiber-Desktop"))
        .map_err(|_| Network)?;
    if offset > 0 {
        get = get
            .header("Range", &format!("bytes={offset}-"))
            .map_err(|_| Network)?;
    }
    get.open_single_hop(
        route,
        HttpOptions {
            timeout: Duration::from_secs(30),
            deadline: Some(deadline),
            max_response_bytes: LIMIT - offset,
            ..Default::default()
        },
    )
    .map_err(|_| Network)
}

fn open(gate: &Gate, url: &str, offset: usize, deadline: Instant) -> Result<HttpStream, Failure> {
    let head = request(gate, "github.com", url, offset, deadline)?;
    if !matches!(head.status, 302 | 307) {
        return Ok(head);
    }
    let location = head
        .header("location")
        .filter(|url| allowed_redirect(url))
        .ok_or(Network)?;
    request(gate, ASSETS, location, offset, deadline)
}

fn response_total(
    status: u16,
    offset: usize,
    length: Option<usize>,
    range: Option<&str>,
) -> Result<Option<usize>, Failure> {
    match (status, offset, range) {
        (200, 0, None) => Ok(length),
        (206, start, Some(value)) if start > 0 => {
            let total = value
                .split_once('/')
                .and_then(|(_, n)| n.parse::<usize>().ok())
                .ok_or(Network)?;
            if total <= start
                || total > LIMIT
                || length.is_some_and(|n| n != total - start)
                || value != format!("bytes {start}-{}/{total}", total - 1)
            {
                return Err(Network);
            }
            Ok(Some(total))
        }
        _ => Err(Network),
    }
}

/// Retry only an interrupted body, once, within the original request's budget.
/// A retry can only continue the same file. Never silently restart from byte zero.
fn transfer(
    mut connect: impl FnMut(usize) -> Result<HttpStream, Failure>,
    mut out: File,
    progress: &mut impl FnMut(Progress) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut received = 0;
    let mut buf = vec![0; 64 * 1024];
    let mut last = None;
    let mut expected_total = None;
    for attempt in 0..2 {
        let mut stream = connect(received)?;
        let length = stream
            .header("content-length")
            .map(str::parse)
            .transpose()
            .map_err(|_| Network)?;
        let total = response_total(
            stream.status,
            received,
            length,
            stream.header("content-range"),
        )?;
        if expected_total.is_some() && total != expected_total {
            return Err(Network);
        }
        expected_total = total;
        loop {
            let n = match stream.read_body(&mut buf) {
                Ok(0) if total.is_none_or(|size| size == received) && received > 0 => {
                    progress(Progress::Bytes(received, total))?;
                    return out.sync_all().map_err(|_| Storage);
                }
                Err(e) if attempt == 0 && received > 0 && e.is_disconnect() => break,
                Ok(0) | Err(_) => return Err(Network),
                Ok(n) => n,
            };
            received += n;
            if received > LIMIT || total.is_some_and(|size| received > size) {
                return Err(Network);
            }
            out.write_all(&buf[..n]).map_err(|_| Storage)?;
            if last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(200)) {
                progress(Progress::Bytes(received, total))?;
                last = Some(Instant::now());
            }
        }
    }
    Err(Network)
}

fn receipt(checked: &Value, version: &str, file: &str, hash: &str) -> Result<Receipt, Failure> {
    let field = |key| match get(checked, key) {
        Some(Value::Str(s)) => s.as_str(),
        _ => None,
    };
    if get(checked, "verified") != Some(&Value::Bool(true))
        || get(checked, "built_in_key") != Some(&Value::Bool(true))
        || field("artifact") != Some(file)
        || field("version") != Some(version)
        || field("sha256") != Some(hash)
    {
        return Err(Mismatch);
    }
    Ok(Receipt {
        sha256: hash.to_owned(),
        signer_fingerprint: field("signer_fingerprint").ok_or(Mismatch)?.to_owned(),
    })
}

/// The gate asks about offline mode only when a connection opens. Ask again
/// while the body arrives, so going offline also ends a running transfer.
fn while_online(
    offline: PathBuf,
    mut progress: impl FnMut(Progress) -> Result<(), Failure>,
) -> impl FnMut(Progress) -> Result<(), Failure> {
    move |event| {
        if kassiber_setup::offline::enabled(&offline) {
            return Err(Offline);
        }
        progress(event)
    }
}

/// The caller owns a fresh private staging directory. Only the desktop can
/// publish the verified file under its installer name, after a successful exit.
pub fn download(
    context: &Context,
    build: &Build<'_>,
    version: &str,
    file: &str,
    offer_id: &str,
    directory: &Path,
    progress: impl FnMut(Progress) -> Result<(), Failure>,
) -> Result<Receipt, Failure> {
    require_enabled(context, true).map_err(|_| Offline)?;
    if kassiber_net::no_egress() {
        return Err(Offline);
    }
    let signed = cached_manifest(context)
        .filter(|m| crate::update::offer_id(m) == offer_id)
        .ok_or(Offer)?;
    let hash = expected(&signed, build.version, version, file, || {
        let (_, _, authenticated) = fetch(context, build, true).map_err(|_| Network)?;
        Ok(authenticated)
    })?;
    let offline = kassiber_setup::offline::preference_path(context).map_err(|_| Offline)?;
    let mut progress = while_online(offline.clone(), progress);
    let gate = Gate::new(
        move || {
            if kassiber_setup::offline::enabled(&offline) {
                Mode::Offline
            } else {
                Mode::Online
            }
        },
        Ledger::process(),
    );
    let path = directory.join(PART);
    let out = File::create_new(&path).map_err(|_| Storage)?;
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let url = format!("{SOURCE}/v{version}/{file}");
    transfer(
        |offset| open(&gate, &url, offset, deadline),
        out,
        &mut progress,
    )?;
    progress(Progress::Verifying)?;
    // A later check may replace the cache before the user presses Install.
    for (name, data) in [
        (&signed.name, &signed.manifest),
        (&format!("{}.sig", signed.name), &signed.signature),
    ] {
        File::create_new(directory.join(name))
            .and_then(|mut f| f.write_all(data))
            .map_err(|_| Storage)?;
    }
    // Use the same built-in signer policy as offline verification, with
    // exactly this manifest. Never discover another file or fall back to cache.
    let checked = verify_download_auto(
        path.to_str().ok_or(Storage)?,
        Inputs {
            manifest: None,
            signature: None,
            public_key: None,
            fingerprint: None,
            discover_siblings: false,
            update_check: Some(signed),
        },
    )
    .map_err(|_| Mismatch)?;
    receipt(&checked, version, file, &hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_net::test_support::FakeElectrum;
    use std::fs;

    #[test]
    fn only_a_matching_newer_signed_desktop_asset_can_be_requested() {
        let signed = SignedManifest {
            name: "kassiber-1.0.0-alpha.2-manifest.txt".into(),
            manifest: include_bytes!(
                "../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt"
            )
            .to_vec(),
            signature: include_bytes!(
                "../tests/data/real_release/kassiber-1.0.0-alpha.2-manifest.txt.sig"
            )
            .to_vec(),
        };
        let version = "1.0.0-alpha.2";
        for forbidden in [
            "kassiber-cli-linux-x64.deb",
            "../kassiber-linux-x64.deb",
            "https://example.org",
        ] {
            assert_eq!(
                expected(&signed, "0.1.0", version, forbidden, || panic!(
                    "invalid package must not refresh"
                )),
                Err(Offer)
            );
        }
        for file in desktop_package::installers() {
            let current = || Ok(Some(signed.clone()));
            assert!(expected(&signed, "0.1.0", version, file, current).is_ok());
            assert_eq!(
                expected(&signed, version, version, file, || panic!("no refresh")),
                Err(Offer)
            );
            assert_eq!(
                expected(&signed, "0.1.0", "1.0.0", file, || panic!("no refresh")),
                Err(Offer)
            );
            assert_eq!(
                expected(&signed, "0.1.0", version, file, || Ok(None)),
                Err(Offer)
            );
            assert_eq!(
                expected(&signed, "0.1.0", version, file, || Err(Network)),
                Err(Network)
            );
            let mut tampered = signed.clone();
            tampered.signature.push(b' ');
            assert_ne!(
                crate::update::offer_id(&signed),
                crate::update::offer_id(&tampered)
            );
            assert_eq!(
                expected(&tampered, "0.1.0", version, file, current),
                Err(Offer)
            );
            tampered.manifest.push(b' ');
            assert_eq!(
                expected(&tampered, "0.1.0", version, file, current),
                Err(Offer)
            );
        }
    }

    #[test]
    fn rejects_other_redirects_and_misplaced_or_excessive_ranges() {
        assert!(allowed_redirect("https://release-assets.githubusercontent.com/github-production-release-asset/1/file?sig=test"));
        for host in [
            "release-assets.githubusercontent.com.evil.invalid",
            "release-assets.githubusercontent.com@localhost",
            "localhost",
            "github.com",
        ] {
            assert!(!allowed_redirect(&format!(
                "https://{host}/github-production-release-asset/1/file"
            )));
        }
        assert!(!allowed_redirect(
            "http://release-assets.githubusercontent.com/github-production-release-asset/1/file"
        ));
        for (status, range) in [
            (200, None),
            (206, Some("bytes 1-3/4")),
            (206, Some("bytes 2-3/5")),
            (206, Some("bytes 2-9999999998/9999999999")),
        ] {
            assert_eq!(response_total(status, 2, Some(2), range), Err(Network));
        }
    }

    #[test]
    fn going_offline_ends_a_running_transfer() {
        let body = "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nabcdef";
        let server = FakeElectrum::sessions(vec![vec![(5, body.into())]]).unwrap();
        let port = server.url().rsplit(':').next().unwrap().parse().unwrap();
        let dir = std::env::temp_dir().join(format!("kassiber-offline-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let offline = dir.join("offline.json");
        let mut told = 0;
        let gate = Gate::new(|| Mode::Online, Ledger::default());
        let result = transfer(
            |_| {
                let req = Request::new(
                    Subsystem::Update,
                    Endpoint::new("127.0.0.1", port).unwrap(),
                    TlsTrust::Plaintext,
                );
                let consent = Consent::explicit_trigger(&req);
                let route = gate.authorize(req, Some(consent)).unwrap();
                let opened = HttpRequest::new("GET", &format!("http://127.0.0.1:{port}/file"))
                    .unwrap()
                    .open_single_hop(route, HttpOptions::default())
                    .map_err(|_| Network);
                // The user turns offline mode on once the response is open.
                fs::write(&offline, r#"{"schema_version": 1, "enabled": true}"#).unwrap();
                opened
            },
            File::create_new(dir.join(PART)).unwrap(),
            &mut while_online(offline.clone(), |_| {
                told += 1;
                Ok(())
            }),
        );
        assert_eq!(result, Err(Offline));
        fs::write(&offline, r#"{"schema_version": 1, "enabled": false}"#).unwrap();
        assert!(while_online(offline, |_| Ok(()))(Progress::Verifying).is_ok());
        assert_eq!(told, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn truncated_body_resumes_at_received_bytes_and_reports_whole_file_progress() {
        let server=FakeElectrum::sessions(vec![
            vec![(5,"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nabc".into())],
            vec![(6,"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\n\r\ndef".into())],
        ]).unwrap();
        let port = server.url().rsplit(':').next().unwrap().parse().unwrap();
        let gate = Gate::new(|| Mode::Online, Ledger::default());
        let connect = |offset| {
            let req = Request::new(
                Subsystem::Update,
                Endpoint::new("127.0.0.1", port).unwrap(),
                TlsTrust::Plaintext,
            );
            let consent = Consent::explicit_trigger(&req);
            let route = gate.authorize(req, Some(consent)).unwrap();
            let mut http =
                HttpRequest::new("GET", &format!("http://127.0.0.1:{port}/file")).unwrap();
            if offset > 0 {
                http = http.header("Range", &format!("bytes={offset}-")).unwrap()
            }
            http.open_single_hop(route, HttpOptions::default())
                .map_err(|_| Network)
        };
        let path = std::env::temp_dir().join(format!("kassiber-part-test-{}", std::process::id()));
        let mut frames = vec![];
        transfer(connect, File::create_new(&path).unwrap(), &mut |event| {
            if let Progress::Bytes(n, total) = event {
                frames.push((n, total));
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abcdef");
        let hash = crate::verify::sha256_file(&path).unwrap();
        let checked = kassiber_envelope::dict([
            ("verified", Value::Bool(true)),
            ("built_in_key", Value::Bool(true)),
            ("signer_fingerprint", kassiber_envelope::s("SHA256:second")),
            ("artifact", kassiber_envelope::s("package")),
            ("version", kassiber_envelope::s("1.2.3")),
            ("sha256", kassiber_envelope::s(hash.as_str())),
        ]);
        assert_eq!(
            receipt(&checked, "1.2.3", "package", &"0".repeat(64)),
            Err(Mismatch)
        );
        assert_eq!(receipt(&checked, "1.2.3", "other", &hash), Err(Mismatch));
        assert_eq!(receipt(&checked, "1.2.4", "package", &hash), Err(Mismatch));
        assert_eq!(
            receipt(&checked, "1.2.3", "package", &hash)
                .unwrap()
                .signer_fingerprint,
            "SHA256:second"
        );
        fs::remove_file(&path).unwrap();
        assert!(server
            .requests()
            .iter()
            .any(|line| line.trim() == "Range: bytes=3-"));
        assert_eq!(frames.last(), Some(&(6, Some(6))));
    }
}
