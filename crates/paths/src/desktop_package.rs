//! Release filenames shared by the updater and the desktop installer handoff.
//! Only the portable Linux file is download-only.
pub const APP_IMAGE: &str = "kassiber-linux-x64.AppImage";
pub const DEB: &str = "kassiber-linux-x64.deb";
pub const RPM: &str = "kassiber-linux-x64.rpm";
pub const MSI: &str = "kassiber-windows-x64.msi";
pub const EXE: &str = "kassiber-windows-x64.exe";
pub const DMG: &str = "kassiber-macos-arm64.dmg";

pub fn installers() -> &'static [&'static str] {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => &[DMG],
        ("windows", "x86_64") => &[MSI, EXE],
        ("linux", "x86_64") => &[DEB, RPM],
        _ => &[],
    }
}

pub fn downloadable(name: &str) -> bool {
    installers().contains(&name)
        || (cfg!(all(target_os = "linux", target_arch = "x86_64")) && name == APP_IMAGE)
}
