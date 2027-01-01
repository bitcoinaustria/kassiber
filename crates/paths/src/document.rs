//! Confinement for local document readers. The caller supplies the input
//! over stdin and consumes bounded stdout. Never mount a book or output
//! directory, expose the source path, or retry a failed launch unconfined.
use std::{
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Prefer the distribution package when it is on PATH. The Linux reader
/// namespace contains system libraries, not arbitrary package prefixes.
pub fn search_dirs(path: &std::ffi::OsStr) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<_> = std::env::split_paths(path)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    if cfg!(target_os = "linux") {
        dirs.sort_by_key(|dir| !matches!(dir.to_str(), Some("/usr/bin" | "/bin")));
    }
    dirs
}

/// Reject pipes even if a staged path changed between selection and use.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits());
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular document",
        ));
    }
    Ok(file)
}

/// Resolve a PATH entry before the reader changes its working directory.
pub fn candidate(directory: &Path, name: &str) -> Option<std::path::PathBuf> {
    if directory.as_os_str().is_empty() {
        return None;
    }
    std::path::absolute(directory.join(name)).ok()
}

pub fn reader(program: &Path) -> io::Result<Command> {
    if !program.is_absolute()
        || !matches!(
            program.file_name().and_then(|n| n.to_str()),
            Some("pdfinfo" | "pdftoppm" | "pdftotext" | "tesseract")
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unsupported document reader",
        ));
    }
    let mut command = isolated(program)?;
    command
        .current_dir("/")
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

/// Run a fixed local reader over pipes. Never pass a source path or allow
/// arguments chosen by the document. Stop if the requesting view closes.
pub fn run_reader(
    tool: &str,
    args: &[&str],
    bytes: &[u8],
    limit: usize,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    if cancelled() || Instant::now() >= deadline {
        return None;
    }
    let program = search_dirs(&std::env::var_os("PATH").unwrap_or_default())
        .into_iter()
        .chain(crate::tool_fallback_dirs())
        .filter(|p| p.is_absolute())
        .map(|p| p.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| {
            let Ok(meta) = p.metadata() else { return false };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            meta.is_file()
        })?;
    let mut child = reader(&program)
        .ok()?
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let output = child.stdout.take()?;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = input.write_all(bytes);
        });
        let reader = scope.spawn(move || {
            let mut buf = Vec::new();
            output
                .take((limit as u64).checked_add(1)?)
                .read_to_end(&mut buf)
                .ok()?;
            (buf.len() <= limit).then_some(buf)
        });
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        reader.join().ok()?
                    } else {
                        None
                    }
                }
                Ok(None) if !cancelled() && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(15))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
            }
        }
    })
}

#[cfg(target_os = "linux")]
fn isolated(program: &Path) -> io::Result<Command> {
    let mut command = Command::new("/usr/bin/bwrap");
    command.args([
        "--unshare-all",
        "--new-session",
        "--die-with-parent",
        "--clearenv",
        "--setenv",
        "OMP_THREAD_LIMIT",
        "1",
        "--chdir",
        "/",
        "--dev",
        "/dev",
    ]);
    for dir in [
        "/usr/lib",
        "/usr/lib64",
        "/lib",
        "/lib64",
        "/etc/fonts",
        "/usr/share/fonts",
        "/usr/share/fontconfig",
        "/usr/share/poppler",
        "/usr/share/tessdata",
        "/usr/share/tesseract/tessdata",
        "/usr/share/tesseract-ocr",
    ] {
        command.args(["--ro-bind-try", dir, dir]);
    }
    command
        .arg("--ro-bind")
        .arg(program)
        .args(["/reader", "--", "/reader"]);
    Ok(command)
}

#[cfg(target_os = "macos")]
fn isolated(program: &Path) -> io::Result<Command> {
    // Pass the canonical binary as a parameter, never interpolate a path into SBPL.
    // macOS 27's loader opens / as the anchor for openat and maps its shared
    // cache from the OS cryptex. Only the root itself needs that first open.
    // Homebrew links under opt point into the already allowed Cellar.
    const POLICY: &str = r#"(version 1)
        (deny default)
        (allow process-exec (literal (param "READER")))
        (allow file-read-data file-read-metadata (literal "/"))
        (allow file-read-metadata (subpath "/opt/homebrew/opt") (subpath "/usr/local/opt"))
        (allow file-read* file-map-executable
            (literal (param "READER")) (subpath "/System/Library") (subpath "/usr/lib")
            (subpath "/System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld")
            (subpath "/System/Cryptexes/OS/System/Library/dyld")
            (subpath "/opt/homebrew/Cellar") (subpath "/usr/local/Cellar")
            (subpath "/opt/local/lib") (subpath "/opt/local/share"))
        (allow sysctl-read)
        (allow file-read* (literal "/dev/null") (literal "/dev/urandom"))"#;
    let path = program.canonicalize()?;
    let mut param = std::ffi::OsString::from("READER=");
    param.push(&path);
    let mut command = Command::new("/usr/bin/sandbox-exec");
    command.arg("-D").arg(param).arg("-p").arg(POLICY).arg(path);
    Ok(command)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn isolated(_: &Path) -> io::Result<Command> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "No isolated document reader on this system",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relative_reader_directories_use_the_callers_working_directory() {
        assert_eq!(
            candidate(Path::new("tools"), "pdfinfo").unwrap(),
            std::env::current_dir().unwrap().join("tools/pdfinfo")
        );
        assert_eq!(candidate(Path::new(""), "pdfinfo"), None);
    }

    #[test]
    fn only_known_document_readers() {
        for name in ["pdftotext", "/usr/bin/something", "/bin/sh"] {
            assert!(reader(Path::new(name)).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_reader_can_consume_stdin_but_cannot_open_a_book_file() {
        let book = tempfile::tempdir().unwrap();
        let file = book.path().join("book.sqlite");
        std::fs::write(&file, b"private fixture").unwrap();
        // Exercise the sandbox directly with a system reader, independently
        // of optional Poppler installations and the public tool allowlist.
        let mut command = isolated(Path::new("/bin/cat")).unwrap();
        command.current_dir("/").env_clear();
        let piped = command
            .stdin(std::fs::File::open(&file).unwrap())
            .output()
            .unwrap();
        assert!(piped.status.success());
        assert_eq!(piped.stdout, b"private fixture");
        let by_path = command.stdin(Stdio::null()).arg(&file).output().unwrap();
        assert!(!by_path.status.success());
        assert!(by_path.stdout.is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_prefers_system_readers_only_when_on_path() {
        assert_eq!(
            search_dirs("/usr/local/bin:tools:/usr/bin".as_ref()),
            ["/usr/bin", "/usr/local/bin", "tools"].map(std::path::PathBuf::from)
        );
        assert_eq!(
            search_dirs("tools".as_ref()),
            [std::path::PathBuf::from("tools")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn opening_a_replaced_pick_does_not_wait_for_a_pipe_writer() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("pick.pdf");
        nix::unistd::mkfifo(&path, nix::sys::stat::Mode::S_IRUSR).unwrap();
        assert!(open_regular(&path).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fedora_ocr_language_data_is_optional_and_read_only() {
        let command = reader(Path::new("/usr/bin/tesseract")).unwrap();
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        let dir = "/usr/share/tesseract/tessdata";
        assert!(args
            .windows(3)
            .any(|args| args == ["--ro-bind-try", dir, dir]));
        assert!(!args.contains(&"/usr/share/tesseract"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_reader_uses_private_namespaces_and_only_system_resources() {
        let command = reader(Path::new("/usr/bin/pdfinfo")).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/bwrap");
        let args: Vec<_> = command.get_args().collect();
        assert!(args.contains(&std::ffi::OsStr::new("--unshare-all")));
        assert!(!args.contains(&std::ffi::OsStr::new("--bind")));
        assert_eq!(args.last().unwrap().to_str(), Some("/reader"));
    }
}
