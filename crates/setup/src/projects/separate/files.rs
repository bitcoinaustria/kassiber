//! Only live, uniquely owned files. No directory copy, URL reads or symlinks.
use super::*;
use std::io::{Read, Write};

pub(super) struct Files {
    dir: PathBuf,
    items: Vec<(String, u64, String)>,
}
fn mismatch() -> AppError {
    AppError::new(
        "move_files",
        "An attachment is missing, shared, or could not be verified.",
    )
}

impl Files {
    pub fn inventory(db: &Connection, profile: &str) -> Result<Self> {
        let mut items = Vec::new();
        let mut stmt = db
            .prepare(
                "SELECT id,stored_relpath,size_bytes,sha256,attachment_type,
               (SELECT count(*) FROM attachments b WHERE b.stored_relpath=a.stored_relpath)
             FROM attachments a WHERE profile_id=?
               AND (attachment_type<>'url' OR coalesce(stored_relpath,'')<>'')",
            )
            .map_err(sql_error)?;
        let mut files = stmt.query([profile]).map_err(sql_error)?;
        while let Some(file) = files.next().map_err(sql_error)? {
            let id: String = file.get(0).map_err(|_| mismatch())?;
            if file
                .get::<_, Option<String>>(1)
                .map_err(|_| mismatch())?
                .is_none()
                && kassiber_store::evidence::attachment(db, profile, &id)
                    .map_err(|_| mismatch())?
                    .is_some()
            {
                continue;
            }
            let relative: String = file.get(1).map_err(|_| mismatch())?;
            let name = relative
                .strip_prefix(&format!("{profile}/"))
                .ok_or_else(mismatch)?;
            if uuid::Uuid::parse_str(profile).is_err()
                || uuid::Uuid::parse_str(&id).is_err()
                || !name.starts_with(&format!("{id}-"))
                || name.contains(['/', '\\', ':', '\0'])
                || file.get::<_, String>(4).map_err(sql_error)? != "file"
                || file.get::<_, i64>(5).map_err(sql_error)? != 1
            {
                return Err(mismatch());
            }
            items.push((
                name.to_owned(),
                u64::try_from(file.get::<_, i64>(2).map_err(|_| mismatch())?)
                    .map_err(|_| mismatch())?,
                file.get(3).map_err(|_| mismatch())?,
            ));
        }
        Ok(Self {
            dir: Path::new("attachments").join(profile),
            items,
        })
    }

    pub fn count(&self) -> usize {
        self.items.len()
    }

    pub fn verify(&self, project: &Path) -> Result<()> {
        for (name, size, hash) in &self.items {
            self.stream(project, name, *size, hash, None)?;
        }
        Ok(())
    }

    pub fn copy(&self, project: &Path, stage: &Path) -> Result<()> {
        if self.items.is_empty() {
            return Ok(());
        }
        let dir = stage.join(&self.dir);
        fs::create_dir(&dir).map_err(io)?;
        for (name, size, hash) in &self.items {
            let mut opts = fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut out = opts
                .create_new(true)
                .write(true)
                .open(dir.join(name))
                .map_err(io)?;
            self.stream(project, name, *size, hash, Some(&mut out))?;
            out.sync_all().map_err(io)?;
        }
        self.verify(stage)
    }
    fn stream(
        &self,
        project: &Path,
        name: &str,
        size: u64,
        hash: &str,
        mut out: Option<&mut fs::File>,
    ) -> Result<()> {
        for dir in [project.join("attachments"), project.join(&self.dir)] {
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err(mismatch());
            }
        }
        let path = project.join(&self.dir).join(name);
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == size)
        {
            return Err(mismatch());
        }
        let mut input = kassiber_paths::document::open_regular(&path).map_err(|_| mismatch())?;
        let mut h = Sha256::new();
        let mut buf = vec![0; 65536];
        let mut len = 0u64;
        loop {
            let n = input.read(&mut buf).map_err(|_| mismatch())?;
            if n == 0 {
                break;
            }
            len += n as u64;
            if len > size {
                return Err(mismatch());
            }
            h.update(&buf[..n]);
            if let Some(f) = out.as_mut() {
                f.write_all(&buf[..n]).map_err(io)?;
            }
        }
        if len != size || hex(&h.finalize()) != hash {
            return Err(mismatch());
        }
        Ok(())
    }

    // Only after the database commit. A cleanup error is not a failed move.
    pub fn cleanup(&self, project: &Path) -> Result<()> {
        for (name, size, hash) in &self.items {
            self.stream(project, name, *size, hash, None)?;
            fs::remove_file(project.join(&self.dir).join(name)).map_err(io)?;
        }
        Ok(())
    }
}
