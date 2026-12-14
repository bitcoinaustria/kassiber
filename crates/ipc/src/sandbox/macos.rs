//! Apply Seatbelt before accepting worker input. Already-open anonymous
//! pipes and anonymous memory suffice for the interpreter.
use std::{
    ffi::{c_char, c_int},
    io, ptr,
};
unsafe extern "C" {
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

pub(super) fn restrict() -> io::Result<()> {
    let profile = c"(version 1) (deny default (with no-log))";
    let mut error = ptr::null_mut();
    // SAFETY: limits and the error out-parameter are live here. The static
    // profile is NUL-terminated. Only the sandbox API frees its own error.
    unsafe {
        for (resource, limit) in [
            (libc::RLIMIT_CPU, 8),
            (libc::RLIMIT_CORE, 0),
            (libc::RLIMIT_FSIZE, 0),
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
        let status = sandbox_init(profile.as_ptr(), 0, &mut error);
        if !error.is_null() {
            sandbox_free_error(error);
        }
        if status != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(())
}
