//! Where Bitcoin Core keeps its data folder, and which cookie files belong to
//! one. Also handles the local comparison of saved Core routes. No network I/O.
use super::{
    canonicalize, canonicalize_allow_missing, core_storage::local_path, Context, Platform,
};
use std::path::{Path, PathBuf};

/// Compare Core routes as shown in the backend list, without ever including
/// proxy credentials. Reject hidden URL components instead of allowing a
/// different RPC path or query to inherit a selection.
pub fn status_route(url: &str, proxy: &str) -> Option<(String, String)> {
    fn location(raw: &str, proxy: bool) -> Option<String> {
        if raw.contains(['\\', '?', '#']) || raw.chars().any(char::is_control) {
            return None;
        }
        let (scheme, rest) = match raw.split_once("://") {
            Some((scheme, rest)) => (format!("{}://", scheme.to_ascii_lowercase()), rest),
            None if proxy => (String::new(), raw),
            None => return None,
        };
        let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (prefix, host) = match authority.rsplit_once('@') {
            Some((_, host)) if proxy => ("redacted@", host),
            Some(_) => return None,
            None => ("", authority),
        };
        if host.is_empty() || host.contains('%') || (proxy && !matches!(path, "" | "/")) {
            return None;
        }
        let path = if proxy { "" } else { path };
        Some(format!(
            "{scheme}{prefix}{}{path}",
            host.to_ascii_lowercase()
        ))
    }
    let proxy = if proxy.is_empty() {
        String::new()
    } else {
        location(proxy, true)?
    };
    Some((location(url, false)?, proxy))
}

impl Context {
    /// Core's default data folders on this platform (`GetDefaultDataDir`), then
    /// `~/.bitcoin`, which many users link or configure everywhere.
    pub fn bitcoin_core_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        match self.platform {
            Platform::Macos => {
                dirs.push(self.home.join("Library/Application Support/Bitcoin"));
            }
            Platform::Windows => {
                // Core still uses the roaming folder where it already exists.
                for (name, fallback) in [("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")] {
                    dirs.push(
                        self.env_path(name)
                            .filter(|p| p.is_absolute())
                            .unwrap_or_else(|| self.home.join("AppData").join(fallback))
                            .join("Bitcoin"),
                    );
                }
            }
            Platform::Linux => {}
        }
        dirs.push(self.home.join(".bitcoin"));
        dirs
    }

    /// The folders a local node search reads: the one the user picked, or the
    /// defaults. A folder reached through two paths is searched once.
    pub fn bitcoin_core_search(&self, picked: Option<&Path>) -> Option<Vec<PathBuf>> {
        if let Some(picked) = picked {
            return (local_path(picked) && picked.is_dir()).then(|| vec![picked.to_owned()]);
        }
        let mut seen = Vec::new();
        let mut dirs = self.bitcoin_core_dirs();
        dirs.retain(|dir| {
            let real = canonicalize(dir).unwrap_or_else(|_| dir.clone());
            let new = !seen.contains(&real);
            seen.push(real);
            new
        });
        Some(dirs)
    }

    /// Whether `path` is a node's RPC cookie: a `.cookie` under a default data
    /// folder, or beside a node's block data in any other one. The desktop sends
    /// a cookie's content to the backend URL, so no other file may pass.
    pub fn is_bitcoin_core_cookie(&self, path: &Path) -> bool {
        let Ok(path) = canonicalize_allow_missing(path) else {
            return false;
        };
        path.file_name().is_some_and(|name| name == ".cookie")
            && (self
                .bitcoin_core_dirs()
                .iter()
                .any(|dir| canonicalize_allow_missing(dir).is_ok_and(|dir| path.starts_with(dir)))
                || path.parent().is_some_and(is_data_dir))
    }
}

/// Whether `dir` holds a node's data for one network. Either folder may be a
/// link to another drive.
pub fn is_data_dir(dir: &Path) -> bool {
    ["blocks", "chainstate"]
        .iter()
        .all(|name| dir.join(name).is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, fs};

    fn context(platform: Platform, home: &Path) -> Context {
        Context {
            platform,
            home: home.to_owned(),
            environ: BTreeMap::new(),
        }
    }

    #[test]
    fn each_platform_starts_with_cores_own_default_folder() {
        let home = Path::new("/home/user");
        let dirs = |platform| context(platform, home).bitcoin_core_dirs();
        assert_eq!(dirs(Platform::Linux), [home.join(".bitcoin")]);
        assert_eq!(
            dirs(Platform::Macos),
            [
                home.join("Library/Application Support/Bitcoin"),
                home.join(".bitcoin")
            ]
        );
        assert_eq!(
            dirs(Platform::Windows),
            [
                home.join("AppData/Roaming/Bitcoin"),
                home.join("AppData/Local/Bitcoin"),
                home.join(".bitcoin")
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_default_folder_is_searched_once() {
        let temp = tempfile::tempdir().unwrap();
        let home = canonicalize(temp.path()).unwrap();
        let context = context(Platform::Macos, &home);
        let real = home.join("Library/Application Support/Bitcoin");
        fs::create_dir_all(&real).unwrap();
        assert_eq!(context.bitcoin_core_search(None).unwrap().len(), 2);
        std::os::unix::fs::symlink(&real, home.join(".bitcoin")).unwrap();
        assert_eq!(context.bitcoin_core_search(None).unwrap(), [real]);
        assert_eq!(context.bitcoin_core_search(Some(&home)).unwrap(), [home]);
        for bad in ["relative", "/missing/folder", "//server/share"] {
            assert!(context.bitcoin_core_search(Some(Path::new(bad))).is_none());
        }
    }

    #[test]
    fn only_a_cookie_beside_node_data_passes_outside_the_default_folders() {
        let temp = tempfile::tempdir().unwrap();
        let home = canonicalize(temp.path()).unwrap();
        let context = context(Platform::Macos, &home);
        // A stopped node has no cookie; its default folder still qualifies.
        assert!(context.is_bitcoin_core_cookie(&home.join(".bitcoin/.cookie")));
        assert!(context.is_bitcoin_core_cookie(
            &home.join("Library/Application Support/Bitcoin/regtest/.cookie")
        ));
        assert!(!context.is_bitcoin_core_cookie(&home.join(".bitcoin/wallet.dat")));
        let drive = home.join("drive");
        fs::create_dir_all(drive.join("blocks")).unwrap();
        assert!(!context.is_bitcoin_core_cookie(&drive.join(".cookie")));
        fs::create_dir_all(drive.join("chainstate")).unwrap();
        assert!(context.is_bitcoin_core_cookie(&drive.join(".cookie")));
        assert!(!context.is_bitcoin_core_cookie(&drive.join("secret")));
        #[cfg(unix)]
        {
            fs::write(home.join("secret"), "x").unwrap();
            std::os::unix::fs::symlink(home.join("secret"), drive.join(".cookie")).unwrap();
            assert!(!context.is_bitcoin_core_cookie(&drive.join(".cookie")));
        }
    }
}
