//! Passphrase mode uses the same age library family as pyrage. Recipient mode
//! retains Python's PATH discovery and exact age/rage invocation. This is a
//! fixed reviewed child, never a shell, plugin, provider, or Python fallback.
use crate::{io_error, Result};
use kassiber_envelope::{py_str, s, AppError};
use kassiber_pyjson::Value;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(crate) enum Backend {
    Passphrase,
    Binary { path: PathBuf, flavor: &'static str },
}
impl Backend {
    pub fn flavor(&self) -> &'static str {
        match self {
            // Historical wire field: denotes the in-process age format used
            // by the reference, not the name of a Rust dependency.
            Self::Passphrase => "pyrage",
            Self::Binary { flavor, .. } => flavor,
        }
    }
}

pub(crate) fn backend(passphrase: bool) -> Result<Backend> {
    if passphrase {
        return Ok(Backend::Passphrase);
    }
    let paths = std::env::var_os("PATH").unwrap_or_else(|| {
        if cfg!(windows) {
            ".;C:\\bin".into()
        } else {
            "/bin:/usr/bin".into()
        }
    });
    for flavor in ["age", "rage"] {
        let extensions: Vec<String> = if cfg!(windows) {
            std::env::var("PATHEXT")
                .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WS;.MSC".into())
                .split(';')
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect()
        } else {
            vec![String::new()]
        };
        for directory in std::env::split_paths(&paths) {
            for extension in &extensions {
                let path = directory.join(format!("{flavor}{extension}"));
                if !path.is_file() {
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if !fs::metadata(&path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
                        continue;
                    }
                }
                return Ok(Backend::Binary { path, flavor });
            }
        }
    }
    Err(AppError::new(
        "age_unavailable",
        "recipient-mode backups require an age or rage binary",
    )
    .with_hint("Install `age` or `rage` on PATH, or use a passphrase-mode backup."))
}

fn run(path: &Path, args: &[String], source: &Path, destination: &File) -> Result<()> {
    let status = std::process::Command::new(path)
        .args(args)
        .stdin(File::open(source).map_err(io_error)?)
        .stdout(destination.try_clone().map_err(io_error)?)
        .status()
        .map_err(io_error)?;
    if status.success() {
        return Ok(());
    }
    let command = py_str(&Value::List(
        std::iter::once(s(path.to_string_lossy().as_ref()))
            .chain(args.iter().map(|x| s(x.as_str())))
            .collect(),
    ));
    Err(AppError::new(
        "internal_error",
        format!(
            "Command '{command}' returned non-zero exit status {}.",
            status.code().unwrap_or(-1)
        ),
    ))
}

pub(crate) fn encrypt(
    backend: &Backend,
    source: &Path,
    destination: &mut File,
    passphrase: Option<&str>,
    recipients: Option<&[String]>,
) -> Result<()> {
    match backend {
        Backend::Passphrase => {
            let encryptor =
                age::Encryptor::with_user_passphrase(passphrase.expect("mode").to_owned().into());
            let mut writer = encryptor.wrap_output(destination).map_err(io_error)?;
            io::copy(&mut File::open(source).map_err(io_error)?, &mut writer).map_err(io_error)?;
            writer.finish().map_err(io_error)?;
            Ok(())
        }
        Backend::Binary { path, .. } => {
            let args = recipients
                .unwrap_or_default()
                .iter()
                .flat_map(|r| ["--recipient".to_owned(), r.clone()])
                .collect::<Vec<_>>();
            run(path, &args, source, destination)
        }
    }
}

/// The highest scrypt work factor (log2 N) a passphrase backup may demand:
/// 2^22 KiB, 4 GiB of memory. age's own limit is this machine's one-second
/// work factor plus four, so a slow or busy machine could refuse a backup a
/// fast one wrote; a fixed ceiling opens it anywhere that can afford it,
/// while a file demanding more still fails closed before any work.
pub(crate) const MAX_PASSPHRASE_WORK_FACTOR: u8 = 22;

pub(crate) fn decrypt(
    backend: &Backend,
    source: &Path,
    destination: &mut File,
    passphrase: Option<&str>,
    identity: Option<&Path>,
) -> Result<()> {
    decrypt_capped(
        backend,
        source,
        destination,
        passphrase,
        identity,
        MAX_PASSPHRASE_WORK_FACTOR,
    )
}

fn decrypt_capped(
    backend: &Backend,
    source: &Path,
    destination: &mut File,
    passphrase: Option<&str>,
    identity: Option<&Path>,
    max_work_factor: u8,
) -> Result<()> {
    match backend {
        Backend::Passphrase => {
            let fail = |e: age::DecryptError| {
                let reason = match e {
                    // Never through age's Display: it shifts by `required -
                    // target`, and `target` (this machine's calibration) can
                    // exceed what the file requires, which panics.
                    age::DecryptError::ExcessiveWork { required, .. } => format!(
                        "the backup demands scrypt work factor {required}, above the \
                         {max_work_factor} Kassiber accepts"
                    ),
                    other => other.to_string(),
                };
                AppError::new(
                    "age_decrypt_failed",
                    format!("age passphrase decryption failed: {reason}"),
                )
            };
            let decryptor =
                age::Decryptor::new(File::open(source).map_err(io_error)?).map_err(fail)?;
            let mut identity =
                age::scrypt::Identity::new(passphrase.expect("mode").to_owned().into());
            identity.set_max_work_factor(max_work_factor);
            let mut reader = decryptor
                .decrypt(std::iter::once(&identity as &dyn age::Identity))
                .map_err(fail)?;
            io::copy(&mut reader, destination).map_err(|e| {
                AppError::new(
                    "age_decrypt_failed",
                    format!("age passphrase decryption failed: {e}"),
                )
            })?;
            destination.flush().map_err(io_error)?;
            Ok(())
        }
        Backend::Binary { path, .. } => run(
            path,
            &[
                "--decrypt".into(),
                "--identity".into(),
                identity.expect("mode").to_string_lossy().into_owned(),
            ],
            source,
            destination,
        ),
    }
}

#[cfg(feature = "test-hooks")]
std::thread_local! {
    static TEST_WORK_FACTOR: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// Test-only override for the scrypt work factor used by [`seal_with_passphrase`]
/// on the current thread. Compiled out of product builds (`test-hooks` only).
#[cfg(feature = "test-hooks")]
pub fn with_test_work_factor<R>(log_n: u8, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<u8>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_WORK_FACTOR.with(|slot| slot.set(self.0));
        }
    }
    let previous = TEST_WORK_FACTOR.with(|slot| slot.replace(Some(log_n)));
    let _guard = Reset(previous);
    f()
}

/// Seal `plaintext` in the backups' age passphrase envelope, entirely in
/// memory: no plaintext copy reaches a file.
pub fn seal_with_passphrase(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    #[cfg(feature = "test-hooks")]
    if let Some(log_n) = TEST_WORK_FACTOR.with(std::cell::Cell::get) {
        let mut recipient = age::scrypt::Recipient::new(passphrase.to_owned().into());
        recipient.set_work_factor(log_n);
        let encryptor =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(io_error)?;
        let mut sealed = Vec::new();
        let mut writer = encryptor.wrap_output(&mut sealed).map_err(io_error)?;
        writer.write_all(plaintext).map_err(io_error)?;
        writer.finish().map_err(io_error)?;
        return Ok(sealed);
    }
    let encryptor = age::Encryptor::with_user_passphrase(passphrase.to_owned().into());
    let mut sealed = Vec::new();
    let mut writer = encryptor.wrap_output(&mut sealed).map_err(io_error)?;
    writer.write_all(plaintext).map_err(io_error)?;
    writer.finish().map_err(io_error)?;
    Ok(sealed)
}

/// Open an envelope `seal_with_passphrase` (or a passphrase backup) wrote,
/// in memory, under the backups' scrypt work-factor ceiling.
pub fn open_with_passphrase(sealed: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    open_capped(sealed, passphrase, MAX_PASSPHRASE_WORK_FACTOR)
}

fn open_capped(sealed: &[u8], passphrase: &str, max_work_factor: u8) -> Result<Vec<u8>> {
    use std::io::Read;
    let fail = |e: age::DecryptError| {
        let reason = match e {
            age::DecryptError::ExcessiveWork { required, .. } => format!(
                "the file demands scrypt work factor {required}, above the \
                 {max_work_factor} Kassiber accepts"
            ),
            other => other.to_string(),
        };
        AppError::new(
            "age_decrypt_failed",
            format!("age passphrase decryption failed: {reason}"),
        )
    };
    let decryptor = age::Decryptor::new(sealed).map_err(fail)?;
    let mut identity = age::scrypt::Identity::new(passphrase.to_owned().into());
    identity.set_max_work_factor(max_work_factor);
    let mut reader = decryptor
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(fail)?;
    let mut plaintext = Vec::new();
    reader.read_to_end(&mut plaintext).map_err(|e| {
        AppError::new(
            "age_decrypt_failed",
            format!("age passphrase decryption failed: {e}"),
        )
    })?;
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Seek, Write};

    #[test]
    fn memory_envelopes_round_trip_and_refuse_a_wrong_passphrase_or_excess_work() {
        let mut recipient = age::scrypt::Recipient::new("memory-passphrase".to_owned().into());
        recipient.set_work_factor(10);
        let encryptor =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .unwrap();
        let mut sealed = Vec::new();
        let mut writer = encryptor.wrap_output(&mut sealed).unwrap();
        writer.write_all(b"bundle bytes").unwrap();
        writer.finish().unwrap();
        assert!(!sealed.windows(6).any(|w| w == b"bundle"));
        assert_eq!(
            open_with_passphrase(&sealed, "memory-passphrase").unwrap(),
            b"bundle bytes"
        );
        let wrong = open_with_passphrase(&sealed, "other-passphrase").unwrap_err();
        assert_eq!(wrong.code, "age_decrypt_failed");
        let heavy = open_capped(&sealed, "memory-passphrase", 9).unwrap_err();
        assert!(
            heavy.message.contains("work factor 10"),
            "{}",
            heavy.message
        );
    }

    /// A passphrase-encrypted file demanding work factor `log_n`.
    fn encrypted(dir: &Path, log_n: u8) -> std::path::PathBuf {
        let mut recipient = age::scrypt::Recipient::new("backup-test-passphrase".to_owned().into());
        recipient.set_work_factor(log_n);
        let encryptor =
            age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .unwrap();
        let path = dir.join(format!("payload-{log_n}.age"));
        let mut writer = encryptor.wrap_output(File::create(&path).unwrap()).unwrap();
        writer.write_all(b"book bytes").unwrap();
        writer.finish().unwrap();
        path
    }

    fn open(source: &Path, cap: u8) -> (Result<()>, Vec<u8>) {
        let mut destination = tempfile::tempfile().unwrap();
        let result = decrypt_capped(
            &Backend::Passphrase,
            source,
            &mut destination,
            Some("backup-test-passphrase"),
            None,
            cap,
        );
        let mut written = Vec::new();
        destination.rewind().unwrap();
        destination.read_to_end(&mut written).unwrap();
        (result, written)
    }

    #[test]
    fn a_backup_above_the_work_factor_ceiling_fails_closed_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let source = encrypted(dir.path(), 12);
        let (result, written) = open(&source, 11);
        let error = result.unwrap_err();
        assert_eq!(error.code, "age_decrypt_failed");
        assert_eq!(
            error.message,
            "age passphrase decryption failed: the backup demands scrypt work factor 12, \
             above the 11 Kassiber accepts"
        );
        assert!(written.is_empty());
        let (result, written) = open(&source, 12);
        result.unwrap();
        assert_eq!(written, b"book bytes");
    }

    // The recorded backups use work factor 19; any machine opens them.
    const _: () = assert!(MAX_PASSPHRASE_WORK_FACTOR >= 19);
}
