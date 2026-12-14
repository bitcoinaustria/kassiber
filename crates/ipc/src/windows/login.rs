//! One optional, visible Startup Apps entry for the current Windows user.
//! The caller cannot select a registry key, executable or argument.
use super::wide;
use std::{
    ffi::OsStr,
    io,
    path::{Component, Path, Prefix},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::{
        Console::FreeConsole,
        Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_SZ,
        },
    },
};

const RUN: *const u16 = windows_sys::w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: *const u16 = windows_sys::w!("Kassiber Bitcoin Core");

pub struct CoreLogin(String);

impl CoreLogin {
    pub fn current() -> io::Result<Self> {
        Self::for_executable(&std::env::current_exe()?)
    }

    fn for_executable(path: &Path) -> io::Result<Self> {
        let path = path.to_str().ok_or(io::ErrorKind::InvalidInput)?;
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        let exe = Path::new(path);
        let Some(Component::Prefix(prefix)) = exe.components().next() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if !matches!(prefix.kind(), Prefix::Disk(_))
            || !exe.is_absolute()
            || path.contains('"')
            || path.chars().any(char::is_control)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let command = format!("\"{path}\" --node-login");
        // Windows limits Run command lines to 260 characters.
        if command.encode_utf16().count() >= 260 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self(command))
    }

    pub fn command(&self) -> &str {
        &self.0
    }

    pub fn registered(&self) -> io::Result<bool> {
        let mut data = [0u16; 261];
        let mut bytes = std::mem::size_of_val(&data) as u32;
        // SAFETY: NUL-terminated constants and an initialized, byte-sized
        // output buffer. Only a literal REG_SZ is accepted.
        let code = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                RRF_RT_REG_SZ,
                ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match code {
            ERROR_FILE_NOT_FOUND => Ok(false),
            ERROR_SUCCESS
                if data.get(..bytes as usize / 2) == Some(wide(OsStr::new(&self.0)).as_slice()) =>
            {
                Ok(true)
            }
            ERROR_SUCCESS => Err(io::ErrorKind::AlreadyExists.into()),
            _ => Err(io::Error::from_raw_os_error(code as i32)),
        }
    }

    pub fn set(&self, enable: bool) -> io::Result<()> {
        if self.registered()? == enable {
            return Ok(());
        }
        let code = if enable {
            let value = wide(OsStr::new(&self.0));
            // SAFETY: value lives through the call and includes the required NUL.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    RUN,
                    NAME,
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            }
        } else {
            // SAFETY: fixed NUL-terminated names, only after an exact match.
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
        };
        if code != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        Ok(())
    }
}

/// A sign-in launch of the CLI should not keep a console window open.
pub fn release_login_console() {
    // SAFETY: no parameters or borrowed resources. Only affects this process.
    unsafe {
        FreeConsole();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_the_current_executable_as_a_single_argument() {
        for path in [
            r"C:\Programme & Bücher\kassiber.exe",
            r"\\?\C:\Programme & Bücher\kassiber.exe",
        ] {
            let item = CoreLogin::for_executable(Path::new(path)).unwrap();
            assert_eq!(
                item.command(),
                r#""C:\Programme & Bücher\kassiber.exe" --node-login"#
            );
        }
    }

    #[test]
    fn refuses_unsupported_login_commands_without_registry_access() {
        for path in [
            "kassiber.exe",
            r"C:kassiber.exe",
            r"\\server\share\kassiber.exe",
            r"\\?\UNC\server\share\kassiber.exe",
            "C:\\bad\nline.exe",
            "C:\\bad\"quote.exe",
            &format!(r"C:\{}\kassiber.exe", "x".repeat(240)),
        ] {
            assert!(CoreLogin::for_executable(Path::new(path)).is_err());
        }
    }
}
