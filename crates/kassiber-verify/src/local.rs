//! Only a recipient-selected path can be read. Paths in a receipt never
//! reach the filesystem. File paths and contents stay out of error text.
use crate::{export::ExportCheck, ledger, Result};
use std::io::Read;
use std::path::Path;

pub struct ExportProof {
    json: String,
    check: ExportCheck,
}

impl ExportProof {
    pub fn from_receipt(bytes: &[u8]) -> Result<Self> {
        let json = ledger::verify_export(bytes)?;
        let value: serde_json::Value = serde_json::from_str(&json).map_err(|_| "invalid proof")?;
        let check = ExportCheck::parse(value["report"]["code"].as_str().ok_or("missing code")?)?;
        Ok(Self { json, check })
    }
    pub fn folder(&self) -> bool {
        self.check.folder()
    }
    pub fn compare(mut self, path: &Path) -> Result<String> {
        let mut left = 16 * 1024 * 1024;
        let mut entries = 100_000;
        self.add(path, "", 0, &mut left, &mut entries)?;
        self.check.finish()?;
        Ok(self.json)
    }
    fn add(
        &mut self,
        path: &Path,
        name: &str,
        depth: usize,
        left: &mut u64,
        entries: &mut usize,
    ) -> Result<()> {
        let failed = |_: std::io::Error| "cannot read export";
        let meta = path.symlink_metadata().map_err(failed)?;
        if depth > 64 || name.len() > 4096 || (depth == 0 && self.folder() != meta.is_dir()) {
            return Err("invalid export path");
        }
        if meta.is_dir() {
            for item in path.read_dir().map_err(failed)? {
                *entries = entries.checked_sub(1).ok_or("too many entries")?;
                let item = item.map_err(failed)?;
                let leaf = item
                    .file_name()
                    .into_string()
                    .map_err(|_| "invalid file name")?;
                let child = if name.is_empty() {
                    leaf
                } else {
                    format!("{name}/{leaf}")
                };
                self.add(&item.path(), &child, depth + 1, left, entries)?;
            }
        } else if meta.is_file() && meta.len() <= *left {
            let mut reader = std::fs::File::open(path).map_err(failed)?.take(*left + 1);
            let mut buffer = vec![0; 65536];
            loop {
                let n = reader.read(&mut buffer).map_err(failed)?;
                if n == 0 {
                    break;
                }
                *left = left.checked_sub(n as u64).ok_or("export too large")?;
                self.check.update(&buffer[..n]);
            }
            self.check.end_file(name)?;
        } else {
            return Err("unsupported export entry");
        }
        Ok(())
    }
}
