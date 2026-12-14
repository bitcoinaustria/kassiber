//! Typed, portable histories. Only the host sees the envelope, source path,
//! passphrase, provenance and unrelated records. A grant lasts one invocation.
use crate::{
    journal,
    sdk::{
        self,
        records::{Projection, Schema},
        Event, Input, Journal, Output, Scope,
    },
    sha256, Extension, Preview, Result, MIB,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;
mod schema;
pub(crate) use schema::validate_manifest;
mod delivery;
mod print;
mod upgrade;
mod vault;
pub use delivery::{export_recovery, Share};
pub use upgrade::Upgrade;
pub use vault::{erase, erase_for_desktop};

const FORMAT: &str = "kassiber.extension.records.v2";
const BAD: &str = "Invalid record, duplicate identifier or missing parent";
const READ: &str = "Cannot unlock this typed history or package changed";
const STALE: &str = "History, grant, destination or proposal changed. Preview again";
const LIMIT: &str = "Typed history exceeds its size limit";
const MAX_SLOTS: usize = 100_000;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    action: String,
    author: String,
    data: Value,
}
impl Record {
    fn key(&self) -> Result<&str> {
        self.data["key"].as_str().ok_or(BAD)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Origin {
    history_id: String,
    package: String,
    revision: String,
    schema_version: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    format: String,
    history_id: String,
    package: String,
    schema: Schema,
    predecessors: Vec<Origin>,
    records: Vec<Record>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    erased: Vec<usize>,
    #[serde(skip)]
    log: vault::Log,
}

fn pin(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn identity() -> Result<String> {
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| "Cannot create history identity")?;
    Ok(sha256(&random))
}

fn path(p: &Path) -> Result<PathBuf> {
    let name = p.file_name().ok_or(READ)?;
    if name.eq_ignore_ascii_case(journal::LOCK_NAME) {
        return Err(READ);
    }
    let dir = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file = dir.canonicalize().map_err(|_| READ)?.join(name);
    if !file.to_str().is_some_and(|s| crate::plain(s, 4096)) {
        return Err(READ);
    }
    Ok(file)
}

fn encode(t: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(t).map_err(|_| BAD)
}
fn digest(t: &impl Serialize) -> Result<String> {
    Ok(sha256(&encode(t)?))
}

impl Archive {
    fn unlock(sealed: &[u8], secret: &str) -> Result<Self> {
        if secret.trim().is_empty() {
            return Err(READ);
        }
        let plain = Zeroizing::new(
            kassiber_backup::open_with_passphrase(sealed, secret).map_err(|_| READ)?,
        );
        if plain.len() > 96 * MIB {
            return Err(LIMIT);
        }
        let h = Self::decode(&plain)?;
        let authors = h
            .predecessors
            .iter()
            .map(|o| o.package.as_str())
            .collect::<std::collections::HashSet<_>>();
        if h.format != FORMAT
            || !pin(&h.history_id)
            || !pin(&h.package)
            || h.predecessors
                .iter()
                .any(|o| !pin(&o.history_id) || !pin(&o.package) || !pin(&o.revision))
            || h.records
                .iter()
                .any(|r| r.author != h.package && !authors.contains(r.author.as_str()))
            || Zeroizing::new(encode(&h)?).len() > 32 * MIB
        {
            return Err(READ);
        }
        schema::check(&h.schema, &h.records)?;
        Ok(h)
    }
    fn project(&self, grant: &Projection, key: Option<&str>) -> Result<Vec<Event>> {
        if grant.all != key.is_none() {
            return Err(BAD);
        }
        let mut history = vec![];
        let mut size = 0;
        for r in &self.records {
            if key.is_some_and(|k| r.key() != Ok(k)) {
                continue;
            }
            let mut fields = serde_json::Map::new();
            for pair in &grant.fields {
                let (ty, field) = pair.split_once('.').ok_or(BAD)?;
                if ty == r.action {
                    fields.insert(field.to_owned(), r.data[field].clone());
                }
            }
            if !fields.is_empty() {
                let event = Event::new(&r.action, &encode(&fields)?);
                size += event.data.len() + event.action.len() + 24;
                if size > 3 * MIB {
                    return Err("Narrow the record grant to fit the worker request limit");
                }
                history.push(event);
            }
        }
        Ok(history)
    }
}

/// No module is loaded, even if the package has been removed.
pub fn recover(source: &Path, secret: &str) -> Result<Archive> {
    let sealed = journal::current(&path(source)?)?.ok_or(READ)?;
    Archive::unlock(&sealed, secret)
}

pub struct Invocation<'a> {
    pub name: &'a str,
    pub state: &'a Path,
    pub input: Option<journal::Source<'a>>,
    pub grant: Option<&'a str>,
    pub approval: Option<&'a str>,
}

#[derive(Serialize)]
pub struct Review<'a> {
    #[serde(flatten)]
    pub preview: Preview<'a>,
    pub destination: PathBuf,
    pub history_id: Option<String>,
    pub events: usize,
    pub disclosed_records: usize,
    pub proposed: Option<Record>,
    pub approval: Option<String>,
    pub applied: bool,
}

/// Enforce the caller's choice on the same read used for the preview and commit.
#[derive(Clone, Copy)]
pub enum HistoryMode {
    Open,
    Create,
    /// CLI paths can denote either. The approval digest binds the observed state.
    OpenOrCreate,
}

impl Invocation<'_> {
    pub fn execute<'a>(self, ext: &'a Extension, secret: &str) -> Result<Review<'a>> {
        self.execute_in(ext, secret, HistoryMode::OpenOrCreate)
    }

    pub fn execute_in<'a>(
        self,
        ext: &'a Extension,
        secret: &str,
        mode: HistoryMode,
    ) -> Result<Review<'a>> {
        let a = ext.action(self.name, Scope::Journal)?;
        if self.name == "probe" {
            return Err("Reserved for synthetic upgrade checks");
        }
        let append = a.outputs.contains(&Output::Append);
        let schema = ext.manifest.records.as_ref().ok_or(READ)?;
        let read = schema.read(self.name);
        if secret.trim().is_empty() || (!append && self.approval.is_some()) {
            return Err(READ);
        }
        if read.map(Projection::grant).as_deref() != self.grant {
            return Err("Supply exactly the declared record scope and fields for this action");
        }
        let dest = path(self.state)?;
        let sealed = journal::current(&dest)?;
        if matches!(
            (mode, sealed.is_some()),
            (HistoryMode::Create, true) | (HistoryMode::Open, false)
        ) {
            return Err(STALE);
        }
        let mut h = match &sealed {
            Some(data) => Archive::unlock(data, secret)?,
            None if append => Archive {
                format: FORMAT.into(),
                // Reserve the full ID width when checking capacity before preview.
                // Mint the actual identity only after approval.
                history_id: "0".repeat(64),
                package: ext.digest.clone(),
                schema: schema.clone(),
                predecessors: vec![],
                records: vec![],
                erased: vec![],
                log: Default::default(),
            },
            None => return Err(READ),
        };
        if h.package != ext.digest || h.schema != *schema {
            return Err(READ);
        }
        let input = self.input.map(|i| i.read()).transpose()?;
        let input_hash = input.as_deref().map(sha256);
        let proposed = if append {
            let data = schema::parse(input.as_deref().ok_or(BAD)?)?;
            h.records.push(Record {
                author: ext.digest.clone(),
                action: a.name.clone(),
                data,
            });
            schema::check(schema, &h.records)?;
            h.check_capacity()?;
            h.records.pop()
        } else {
            None
        };
        let command = proposed
            .as_ref()
            .map(|r| encode(&r.data))
            .transpose()?
            .or(input);
        let history = if let Some(p) = read {
            let selector;
            let key = if p.all {
                None
            } else if let Some(record) = &proposed {
                Some(record.key()?)
            } else {
                selector = schema::parse(command.as_deref().ok_or(BAD)?)?;
                if selector.as_object().is_none_or(|m| m.len() != 1) {
                    return Err(BAD);
                }
                let k = selector["key"].as_str().ok_or(BAD)?;
                if !h.records.iter().any(|r| r.key() == Ok(k)) {
                    return Err(BAD);
                }
                Some(k)
            };
            h.project(p, key)?
        } else {
            vec![]
        };
        let count = history.len();
        let request = Input::Journal(Journal {
            history,
            command: command.map(|bytes| Event::new(self.name, &bytes).data),
        });
        let preview = ext.run_authorized(self.name, request)?;
        let mut view = Review {
            preview,
            destination: dest,
            history_id: sealed.as_ref().map(|_| h.history_id.clone()),
            events: h.records.len(),
            proposed,
            disclosed_records: count,
            approval: None,
            applied: false,
        };
        if append {
            let token = digest(&(
                FORMAT,
                sealed.as_deref().map(sha256),
                input_hash,
                self.grant,
                &view,
            ))?;
            match self.approval {
                None => view.approval = Some(token),
                Some(value) if value == token => {
                    if sealed.is_none() {
                        h.history_id = identity()?;
                    }
                    h.records.push(view.proposed.take().ok_or(BAD)?);
                    journal::save(&view.destination, sealed.as_deref(), &h.seal(secret)?)?;
                    view.history_id = Some(h.history_id);
                    view.proposed = h.records.pop();
                    view.events += 1;
                    view.applied = true;
                }
                Some(_) => return Err(STALE),
            }
        }
        Ok(view)
    }
}

#[cfg(test)]
mod tests;
