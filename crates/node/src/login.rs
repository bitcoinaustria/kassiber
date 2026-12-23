//! User-visible, per-user desktop login item. Never overwrite another entry.
//! Both the opt-in in private state and the exact installed entry must agree.
use super::*;
use kassiber_paths::read_small_regular_file;
#[cfg(not(windows))]
use kassiber_paths::{core_storage::local_path, Context, Platform};
use std::io::Write;

#[cfg(not(windows))]
const NAME: &str = "at.bitcoinaustria.kassiber-node";
const MARKER: &str = "login-enabled";

enum Item {
    #[cfg(not(windows))]
    File(PathBuf),
    #[cfg(windows)]
    Windows(kassiber_ipc::windows::login::CoreLogin),
}

struct Entry {
    item: Item,
    contents: String,
}

impl Entry {
    fn current() -> Result<Self> {
        #[cfg(windows)]
        {
            let item = kassiber_ipc::windows::login::CoreLogin::current().map_err(|_| "login")?;
            Ok(Self {
                contents: item.command().to_owned(),
                item: Item::Windows(item),
            })
        }
        #[cfg(not(windows))]
        Self::new(
            &Context::from_env().map_err(|_| "login")?,
            &std::env::current_exe().map_err(|_| "login")?,
        )
    }
    #[cfg(not(windows))]
    fn new(ctx: &Context, exe: &Path) -> Result<Self> {
        if !local_path(exe) || !local_path(&ctx.home) {
            return Err("login");
        }
        let exe = exe.to_str().ok_or("login")?;
        let (path, contents) = match ctx.platform {
            Platform::Linux => {
                let base = ctx
                    .environ
                    .get(std::ffi::OsStr::new("XDG_CONFIG_HOME"))
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| ctx.home.join(".config"));
                // Desktop Entry Exec has two escaping layers. Keep the executable
                // one quoted argument and reject paths needing field codes.
                if exe.contains(['%', '"', '\\', '`', '$', '=']) {
                    return Err("login");
                }
                (base.join("autostart").join(format!("{NAME}.desktop")),
                 format!("[Desktop Entry]\nType=Application\nName=Kassiber Bitcoin Core\nExec=\"{exe}\" --node-login\nTerminal=false\n"))
            }
            Platform::Macos => {
                let exe = exe
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                (
                    ctx.home
                        .join("Library/LaunchAgents")
                        .join(format!("{NAME}.plist")),
                    format!(
                        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{NAME}</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>--node-login</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
                    ),
                )
            }
            Platform::Windows => return Err("login"),
        };
        if !local_path(&path) {
            return Err("login");
        }
        Ok(Self {
            item: Item::File(path),
            contents,
        })
    }

    fn matches(&self, path: &Path) -> bool {
        read_small_regular_file(path, 16384).as_deref() == Some(self.contents.as_bytes())
    }
    fn registered(&self) -> bool {
        match &self.item {
            #[cfg(not(windows))]
            Item::File(path) => self.matches(path),
            #[cfg(windows)]
            Item::Windows(item) => item.registered().unwrap_or(false),
        }
    }

    fn register(&self, enable: bool) -> Result<()> {
        match &self.item {
            #[cfg(not(windows))]
            Item::File(path) => {
                if enable {
                    self.create(path)
                } else if self.matches(path) {
                    fs::remove_file(path).map_err(|_| "login")
                } else {
                    Ok(())
                }
            }
            #[cfg(windows)]
            Item::Windows(item) => item.set(enable).map_err(|_| "login"),
        }
    }

    fn stored(&self, root: &Path) -> bool {
        check_private(root).is_ok() && self.matches(&root.join(MARKER)) && self.registered()
    }
    fn create(&self, path: &Path) -> Result<()> {
        let dir = path.parent().ok_or("login")?;
        fs::create_dir_all(dir).map_err(|_| "login")?;
        let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| "login")?;
        file.write_all(self.contents.as_bytes())
            .map_err(|_| "login")?;
        file.persist_noclobber(path).map_err(|_| "login")?;
        Ok(())
    }
    fn set(&self, root: &Path, enable: bool) -> Result<()> {
        let marker = root.join(MARKER);
        if !enable {
            if !marker.try_exists().map_err(|_| "login")? {
                return Ok(());
            }
            check_private(root)?;
            fs::remove_file(marker).map_err(|_| "login")?;
            if self.registered() {
                self.register(false)?;
            }
            return Ok(());
        }
        private_dir(root)?;
        let existing = self.registered();
        if !existing {
            self.register(true)?;
        }
        if !self.matches(&marker) && self.create(&marker).is_err() {
            if !existing && self.registered() {
                let _ = self.register(false);
            }
            return Err("login");
        }
        if !self.stored(root) {
            return Err("login");
        }
        Ok(())
    }
}

pub fn available() -> bool {
    Entry::current().is_ok()
}
pub fn enabled(root: &Path) -> bool {
    Entry::current().is_ok_and(|entry| entry.stored(root))
}
/// Whether another Kassiber program registered the node: the app and the
/// terminal command are separate executables, and neither replaces the other's.
pub fn elsewhere(root: &Path) -> bool {
    root.join(MARKER).is_file() && !enabled(root)
}
pub fn set(root: &Path, enabled: bool) -> Result<()> {
    Entry::current()?.set(root, enabled)
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    #[test]
    fn registration_requires_consent_and_preserves_modified_items() {
        for platform in [Platform::Linux, Platform::Macos] {
            let tmp = tempfile::tempdir().unwrap();
            let home = kassiber_paths::canonicalize(tmp.path()).unwrap();
            let ctx = Context {
                platform,
                home: home.clone(),
                environ: Default::default(),
            };
            let root = home.join("node");
            let entry = Entry::new(&ctx, &home.join("A & B/kassiber")).unwrap();
            let Item::File(path) = &entry.item;
            assert!(!entry.stored(&root));
            assert!(!root.exists() && !path.exists());
            assert!(entry.contents.contains("--node-login"));
            assert!(entry.contents.contains(if platform == Platform::Linux {
                "A & B"
            } else {
                "A &amp; B"
            }));
            entry.set(&root, true).unwrap();
            assert!(entry.stored(&root));
            entry.set(&root, false).unwrap();
            assert!(!entry.stored(&root) && !path.exists());
            entry.set(&root, true).unwrap();
            fs::write(path, "user customized").unwrap();
            assert!(!entry.stored(&root));
            entry.set(&root, false).unwrap();
            assert!(entry.set(&root, true).is_err());
            assert_eq!(fs::read_to_string(path).unwrap(), "user customized");
            assert!(Entry::new(&ctx, &home.join("bad\nline")).is_err());
        }
    }
}
