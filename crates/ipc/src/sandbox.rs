//! OS restrictions for a single-threaded, pipe-only computation worker.
//! Call before reading the first byte of untrusted input.
use std::io;

mod allocation;
pub use allocation::WorkerAllocator;

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    target_endian = "little",
    target_pointer_width = "64"
))]
mod linux {
    use std::{io, mem::offset_of};

    #[cfg(target_arch = "x86_64")]
    const AUDIT_ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const AUDIT_ARCH: u32 = 0xc00000b7;

    fn instruction(code: u32, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter {
            code: code as u16,
            k,
            jt,
            jf,
        }
    }

    fn filter() -> Vec<libc::sock_filter> {
        let load = |offset: usize| {
            instruction(
                libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
                offset as u32,
                0,
                0,
            )
        };
        let eq =
            |value, skip| instruction(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, value, 0, skip);
        let ret = |action| instruction(libc::BPF_RET | libc::BPF_K, action, 0, 0);
        let allow = ret(libc::SECCOMP_RET_ALLOW);
        let deny = ret(libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);
        let arg = |i: usize| load(offset_of!(libc::seccomp_data, args) + 8 * i);

        // seccomp_data is native endian. Check the ABI before interpreting
        // numbers. The x32 ABI's high bit never matches the allowlist.
        let mut code = vec![
            load(offset_of!(libc::seccomp_data, arch)),
            instruction(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                AUDIT_ARCH,
                1,
                0,
            ),
            ret(libc::SECCOMP_RET_KILL_PROCESS),
            load(offset_of!(libc::seccomp_data, nr)),
        ];
        for (number, fd) in [(libc::SYS_read, 0), (libc::SYS_write, 1)] {
            code.extend([eq(number as u32, 4), arg(0), eq(fd, 1), allow, deny]);
        }
        let bit = |mask| instruction(libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K, mask, 0, 1);
        // Wasmi and Boa interpret code. The allocator needs anonymous, non-executable
        // memory only. Do not admit file-backed mappings or executable pages.
        code.extend([
            eq(libc::SYS_mmap as u32, 7),
            arg(2),
            bit(libc::PROT_EXEC as u32),
            deny,
            arg(3),
            bit(libc::MAP_ANONYMOUS as u32),
            allow,
            deny,
            eq(libc::SYS_mprotect as u32, 4),
            arg(2),
            bit(libc::PROT_EXEC as u32),
            deny,
            allow,
        ]);
        for number in [
            libc::SYS_brk,
            libc::SYS_munmap,
            libc::SYS_mremap,
            libc::SYS_madvise,
            libc::SYS_futex,
            libc::SYS_getrandom,
            libc::SYS_rt_sigreturn,
            libc::SYS_exit,
            libc::SYS_exit_group,
        ] {
            code.extend([eq(number as u32, 1), allow]);
        }
        code.push(deny);
        code
    }

    pub(super) fn restrict() -> io::Result<()> {
        let mut code = filter();
        let program = libc::sock_fprog {
            len: code.len() as u16,
            filter: code.as_mut_ptr(),
        };
        // SAFETY: single-threaded worker. The kernel copies the live filter
        // during prctl. The limits are valid and no pointers are retained.
        unsafe {
            for (resource, limit) in [
                (libc::RLIMIT_CPU, 8),
                (libc::RLIMIT_AS, 768 * 1024 * 1024),
                (libc::RLIMIT_CORE, 0),
            ] {
                let mut limits = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(resource, &mut limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
                limits.rlim_max = limits.rlim_max.min(limit);
                limits.rlim_cur = limits.rlim_cur.min(limits.rlim_max);
                if libc::setrlimit(resource, &limits) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
pub(crate) mod windows;

/// Fail closed if this platform cannot restrict native worker code.
pub fn restrict_worker() -> io::Result<()> {
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64"),
        target_endian = "little",
        target_pointer_width = "64"
    ))]
    {
        linux::restrict()
    }
    #[cfg(all(
        target_os = "linux",
        not(all(
            any(target_arch = "x86_64", target_arch = "aarch64"),
            target_endian = "little",
            target_pointer_width = "64"
        ))
    ))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
    #[cfg(target_os = "macos")]
    {
        macos::restrict()
    }
    #[cfg(windows)]
    {
        windows::restrict()
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Execute the exact worker built into the Linux binary. CLOEXEC drops the
/// descriptor on exec and seals prevent modification between spawn and exec.
#[cfg(target_os = "linux")]
pub fn worker_image(image: &[u8]) -> io::Result<std::fs::File> {
    use std::{io::Write, os::fd::FromRawFd};
    let create = |flags| {
        // SAFETY: the name is NUL-terminated. File takes the descriptor once.
        unsafe { libc::memfd_create(c"kassiber-oi".as_ptr(), flags) }
    };
    // vm.memfd_noexec=1 requires explicit executable intent. Older kernels
    // reject the flag with EINVAL. Never retry a policy denial.
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    let mut fd = create(flags | libc::MFD_EXEC);
    if fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        fd = create(flags);
    }
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: checked above. File closes the descriptor even on error.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(image)?;
    let seals = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    // SAFETY: the live descriptor accepts the integer F_ADD_SEALS argument.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    target_endian = "little",
    target_pointer_width = "64"
))]
mod tests {
    use crate::process::{ChildCommand, Stdio};

    #[test]
    fn native_worker_cannot_open_files_or_query_parent() {
        const MARKER: &str = "KASSIBER_IPC_RESTRICTED_TEST_CHILD";
        if std::env::var_os(MARKER).is_some() {
            // Run in a disposable copy because seccomp is irreversible.
            std::fs::File::open("/dev/null").unwrap();
            super::restrict_worker().unwrap();
            let denied = std::fs::File::open("/dev/null").unwrap_err();
            assert_eq!(denied.raw_os_error(), Some(libc::EPERM));
            // SAFETY: getppid takes no arguments or pointers.
            assert_eq!(unsafe { libc::getppid() }, -1);
            std::process::exit(42);
        }
        let mut command = ChildCommand::new(std::env::current_exe().unwrap());
        command
            .env_clear()
            .env(MARKER, "1")
            .stdio_only()
            .stdin(Stdio::Null)
            .stdout(Stdio::Null)
            .args([
                "--exact",
                "sandbox::tests::native_worker_cannot_open_files_or_query_parent",
            ]);
        assert_eq!(command.spawn().unwrap().wait().unwrap().code(), Some(42));
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod platform_tests {
    use crate::process::{ChildCommand, Stdio};
    use std::io::{Read, Write};

    #[test]
    fn private_file_denied_and_worker_pipes_survive() {
        const MARKER: &str = "KASSIBER_RESTRICTION_FIXTURE";
        #[cfg(windows)]
        const PRIVATE: &str = "KASSIBER_RESTRICTION_PRIVATE";
        if let Some(path) = std::env::var_os(MARKER) {
            super::restrict_worker().unwrap();
            #[cfg(windows)]
            assert!(std::env::var_os(PRIVATE).is_none());
            let mut input = [0; 4];
            std::io::stdin().read_exact(&mut input).unwrap();
            assert_eq!(&input, b"ping");
            assert_eq!(
                std::fs::read(path).unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
            std::io::stdout().write_all(b"pong").unwrap();
            std::io::stdout().flush().unwrap();
            std::process::exit(42);
        }
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private");
        std::fs::write(&private, b"fixture").unwrap();
        assert_eq!(std::fs::read(&private).unwrap(), b"fixture");
        let mut command = ChildCommand::new(std::env::current_exe().unwrap());
        command
            .env_clear()
            .stdio_only()
            .stdin(Stdio::Pipe)
            .stdout(Stdio::Pipe)
            .stderr(Stdio::Null)
            .args([
                "--exact",
                "sandbox::platform_tests::private_file_denied_and_worker_pipes_survive",
                "--nocapture",
            ]);
        #[cfg(windows)]
        command.env(PRIVATE, "excluded").app_container();
        command.env(MARKER, &private);
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(b"ping").unwrap();
        let mut output = vec![];
        child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(42));
        assert!(output.ends_with(b"pong"));
    }
}
