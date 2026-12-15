//! No capabilities or shared package SID. A process
//! launched outside the AppContainer must never accept a worker request.
use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
};
use windows_sys::Win32::{
    Security::{
        FreeSid, GetTokenInformation,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        TokenIsAppContainer, SECURITY_CAPABILITIES, TOKEN_QUERY,
    },
    System::{JobObjects::*, Threading::*},
};

/// Retained by the parent until it closes the worker process handle.
pub(crate) struct Profile(Vec<u16>);

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: this NUL-terminated name belongs to a profile we created.
        // Never reuse it, even if Windows cannot remove it during cleanup.
        let result = unsafe { DeleteAppContainerProfile(self.0.as_ptr()) };
        #[cfg(test)]
        if !std::thread::panicking() {
            assert!(result >= 0, "DeleteAppContainerProfile failed: {result:#x}");
        }
        #[cfg(not(test))]
        let _ = result;
    }
}

pub(crate) struct Container {
    pub(crate) profile: Profile,
    caps: Capabilities,
}

struct Capabilities(SECURITY_CAPABILITIES);

impl Container {
    pub(crate) fn new() -> io::Result<Self> {
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| io::ErrorKind::Other)?;
        let name = crate::windows::wide(std::ffi::OsStr::new(&format!(
            "Kassiber.Worker.{:032x}",
            u128::from_le_bytes(random)
        )));
        let mut caps = SECURITY_CAPABILITIES::default();
        // Deriving a SID alone does not provision the package for launch.
        // SAFETY: the three strings are live NUL-terminated UTF-16 buffers,
        // the capability count is zero and the SID output is writable.
        let result = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                ptr::null(),
                0,
                &mut caps.AppContainerSid,
            )
        };
        if result < 0 {
            // Includes name collisions. Never adopt or delete another profile.
            return Err(io::Error::other(format!(
                "CreateAppContainerProfile failed: {result:#x}"
            )));
        }
        let profile = Profile(name);
        if caps.AppContainerSid.is_null() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            profile,
            caps: Capabilities(caps),
        })
    }
    pub(crate) fn attach(&self, list: LPPROC_THREAD_ATTRIBUTE_LIST) -> io::Result<()> {
        // SAFETY: the initialized list has space for this attribute and
        // the caller retains both list and self through process creation.
        if unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                ptr::from_ref(&self.caps.0).cast(),
                size_of::<SECURITY_CAPABILITIES>(),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
impl Drop for Capabilities {
    fn drop(&mut self) {
        // SAFETY: CreateAppContainerProfile allocated this SID.
        unsafe {
            FreeSid(self.0.AppContainerSid);
        }
    }
}

pub(super) fn restrict() -> io::Result<()> {
    // SAFETY: token and job handles are checked before adoption. The kernel
    // copies each policy structure synchronously. All buffers match the
    // requested information class and remain live for the duration of use.
    unsafe {
        let process = GetCurrentProcess();
        let mut token = ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        let mut isolated = 0u32;
        let mut len = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            ptr::from_mut(&mut isolated).cast(),
            4,
            &mut len,
        ) == 0
            || isolated != 1
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_PROCESS_MEMORY
            | JOB_OBJECT_LIMIT_PROCESS_TIME;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.BasicLimitInformation.PerProcessUserTimeLimit = 80_000_000;
        limits.ProcessMemoryLimit = 768 * 1024 * 1024;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(job.as_raw_handle(), process) == 0
        {
            return Err(io::Error::last_os_error());
        }
        // Both policies have one DWORD with bit zero enabling prohibition.
        let prohibit = 1u32;
        for policy in [ProcessDynamicCodePolicy, ProcessSystemCallDisablePolicy] {
            if SetProcessMitigationPolicy(policy, ptr::from_ref(&prohibit).cast(), size_of::<u32>())
                == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        // Membership and limits survive closing the last job handle while
        // the worker is alive. No mutable job handle remains in the worker.
    }
    Ok(())
}
