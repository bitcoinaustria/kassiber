//! Release pins are part of the signed Kassiber build. The download server
//! supplies neither an executable path nor the digest used to approve it.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use tempfile::NamedTempFile;

pub const VERSION: &str = "32.1";
struct Release {
    suffix: &'static str,
    bytes: usize,
    archive: &'static str,
    executable: &'static str,
}
const LINUX: Release = Release {
    suffix: "x86_64-linux-gnu.tar.gz",
    bytes: 93921790,
    archive: "61545c17c3120fb7412f896d248b11993af04ec8817aad3649c55b2afb044963",
    executable: "580ac61190154da31aac3f82d13c4254ef453d70e1bf2c39d338dac5129c92ac",
};
const MAC: Release = Release {
    suffix: "arm64-apple-darwin.tar.gz",
    bytes: 68425550,
    archive: "cd3dcdacb4ff861e862b2d7df4786ecef66472e2468dca1673a70dd761e064e7",
    executable: "58f9e3b5b8cf0cecd268cc6bf02993f3244e1a93fe8d67949ced6b52c2fdd9fb",
};
const WINDOWS: Release = Release {
    suffix: "win64.zip",
    bytes: 56344806,
    archive: "b5b0c2cd007d69e96880907c79f9ae19ae82728f95fc8c923b4a07dab795b45d",
    executable: "426dfb6b61e092285670d6fb0639cdeb4f216603f13fe04538e661fa0a6817e2",
};

pub(super) fn supported() -> bool {
    release().is_ok()
}

fn release() -> Result<Release> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok(LINUX),
        ("macos", "aarch64") => Ok(MAC),
        ("windows", "x86_64") => Ok(WINDOWS),
        _ => Err("unsupported"),
    }
}

pub fn binary(root: &Path) -> PathBuf {
    root.join(format!(
        "bitcoind-{VERSION}{}",
        std::env::consts::EXE_SUFFIX
    ))
}

pub(super) fn hash(reader: impl Read) -> Result<String> {
    let mut sha = Sha256::new();
    let mut reader = reader.take(128 * 1024 * 1024 + 1);
    let mut buffer = [0; 65536];
    loop {
        let n = reader.read(&mut buffer).map_err(|_| "storage")?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn extract(archive: &mut fs::File, pin: &Release, out: &mut fs::File) -> io::Result<()> {
    let path = format!("bitcoin-{VERSION}/bin/bitcoind");
    if pin.suffix.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(archive)?;
        let file = zip.by_name(&format!("{path}.exe"))?;
        io::copy(&mut file.take(128 * 1024 * 1024), out)?;
        return Ok(());
    }
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for e in tar.entries()? {
        let e = e?;
        if e.header().entry_type().is_file() && e.path()?.as_ref() == Path::new(&path) {
            io::copy(&mut e.take(128 * 1024 * 1024), out)?;
            return Ok(());
        }
    }
    Err(io::ErrorKind::InvalidData.into())
}

fn download(root: &Path, pin: &Release, job: &Job) -> Result<fs::File> {
    let url = format!(
        "https://bitcoincore.org/bin/bitcoin-core-{VERSION}/bitcoin-{VERSION}-{}",
        pin.suffix
    );
    let request = Request::new(
        Subsystem::Sync,
        Endpoint::new("bitcoincore.org", 443).unwrap(),
        TlsTrust::python_default().map_err(|_| "download")?,
    );
    let route = job.route(job.network.external(request)?)?;
    fetch(root, job, &url, route, pin.bytes, "downloading")
}

fn download_options(bytes: usize) -> HttpOptions {
    // Both archives can take hours over a slow link. Keep the transport's
    // per-operation timeout, without a deadline for the whole transfer.
    HttpOptions {
        max_response_bytes: bytes,
        ..Default::default()
    }
}

pub(super) fn fetch(
    root: &Path,
    job: &Job,
    url: &str,
    route: Route,
    bytes: usize,
    stage: &'static str,
) -> Result<fs::File> {
    let mut stream = HttpRequest::new("GET", url)
        .map_err(|_| "download")?
        .cancellable(&job.cancel)
        .open(route, download_options(bytes))
        .map_err(|_| "download")?;
    if stream.status != 200 {
        return Err("download");
    }
    let mut archive = tempfile::tempfile_in(root).map_err(|_| "storage")?;
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        job.check()?;
        let n = stream.read_body(&mut buffer).map_err(|_| "download")?;
        if n == 0 {
            break;
        }
        archive.write_all(&buffer[..n]).map_err(|_| "storage")?;
        total += n;
        job.set(stage, total * 100 / bytes);
    }
    if total != bytes {
        return Err("verification");
    }
    Ok(archive)
}

fn publish(root: &Path, pin: &Release, mut archive: fs::File) -> Result<()> {
    use std::io::Seek;
    archive.rewind().map_err(|_| "storage")?;
    if hash(&archive)? != pin.archive {
        return Err("verification");
    }
    archive.rewind().map_err(|_| "storage")?;
    let mut staged = NamedTempFile::new_in(root).map_err(|_| "storage")?;
    extract(&mut archive, pin, staged.as_file_mut()).map_err(|_| "verification")?;
    staged.rewind().map_err(|_| "storage")?;
    if hash(&staged)? != pin.executable {
        return Err("verification");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))
            .map_err(|_| "storage")?;
    }
    staged
        .persist_noclobber(binary(root))
        .map_err(|_| "storage")?;
    Ok(())
}

pub fn prepare(root: &Path, job: &Job, download_allowed: bool) -> Result<PathBuf> {
    let pin = release()?;
    let path = binary(root);
    if !path.try_exists().map_err(|_| "storage")? {
        if !download_allowed {
            return Err("missing");
        }
        job.set("downloading", 0);
        let archive = download(root, &pin, job)?;
        job.set("verifying", 0);
        publish(root, &pin, archive)?;
    }
    job.set("verifying", 0);
    if !path.symlink_metadata().is_ok_and(|m| m.is_file())
        || hash(fs::File::open(&path).map_err(|_| "storage")?)? != pin.executable
    {
        return Err("verification");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_reads_can_outlast_the_idle_timeout_but_stalls_fail() {
        use kassiber_net::test_support::{Reply, ScriptedProvider};
        let server = ScriptedProvider::new().unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        server.queue(
            "GET",
            "archive",
            vec![Reply::fed("application/octet-stream", receive)],
        );
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
        let job = Job::new(gate, Network::Direct);
        let route = job
            .route(Request::new(
                Subsystem::Sync,
                Endpoint::new("127.0.0.1", server.port()).unwrap(),
                TlsTrust::Plaintext,
            ))
            .unwrap();
        let mut options = download_options(1024);
        assert_eq!(options.deadline, None);
        assert_eq!(options.timeout, Duration::from_secs(30));
        options.timeout = Duration::from_millis(500);
        let mut stream = HttpRequest::new("GET", &format!("{}/archive", server.base_url()))
            .unwrap()
            .cancellable(&job.cancel)
            .open(route, options)
            .unwrap();
        assert_eq!(stream.status, 200);
        let sender = thread::spawn(move || {
            for byte in 0..7 {
                thread::sleep(Duration::from_millis(100));
                send.send(vec![byte]).unwrap();
            }
            send
        });
        let mut buf = [0; 1];
        for byte in 0..7 {
            assert_eq!(stream.read_body(&mut buf).unwrap(), 1);
            assert_eq!(buf, [byte]);
        }
        // Keep the response open, with no more bytes and no EOF.
        let _sender = sender.join().unwrap();
        assert!(matches!(
            stream.read_body(&mut buf),
            Err(kassiber_net::Error::Io(e))
                if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
        ));
    }

    #[test]
    fn installer_never_resolves_or_retries_directly_when_socks_refuses() {
        let (port, server) = kassiber_net::test_support::socks_greeting(false).unwrap();
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
        let job = Job::new(gate, Network::Tor(port));
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(download(dir.path(), &LINUX, &job).unwrap_err(), "download");
        server.join().unwrap();
        assert!(job
            .gate
            .ledger()
            .retained()
            .records
            .iter()
            .all(|r| r.host == "127.0.0.1" && r.port == port && r.via_proxy));
    }
    #[test]
    fn rejects_corruption_before_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let mut bad = tempfile::tempfile().unwrap();
        bad.write_all(b"not an archive").unwrap();
        assert_eq!(publish(dir.path(), &LINUX, bad), Err("verification"));
        assert!(!binary(dir.path()).exists());
    }
    #[test]
    #[ignore = "set KASSIBER_CORE_ARCHIVES to a directory of official pinned Core archives"]
    fn verify_release_archives() {
        let root = PathBuf::from(std::env::var_os("KASSIBER_CORE_ARCHIVES").unwrap());
        for pin in [LINUX, MAC, WINDOWS] {
            let dir = tempfile::tempdir().unwrap();
            let archive =
                fs::File::open(root.join(format!("bitcoin-{VERSION}-{}", pin.suffix))).unwrap();
            assert_eq!(archive.metadata().unwrap().len(), pin.bytes as u64);
            publish(dir.path(), &pin, archive).unwrap();
        }
    }
}
