//! Compatible upgrades copy unchanged records. The candidate runs a probe
//! on synthetic keys only. Real data stays in the host even during staging.
use super::*;
use crate::sdk::records::{Field, Kind};
use serde_json::json;

// Validated field names are unique at each level. Object declaration order
// carries no meaning, including inside a collection of rows.
fn same_fields(a: &[Field], b: &[Field]) -> bool {
    a.len() == b.len()
        && a.iter().all(|field| {
            b.iter()
                .find(|f| f.name == field.name)
                .is_some_and(|other| match (&field.kind, &other.kind) {
                    (Kind::Rows { fields: x }, Kind::Rows { fields: y }) => same_fields(x, y),
                    (x, y) => x == y,
                })
        })
}

pub struct Upgrade<'a> {
    pub source: &'a Path,
    pub destination: &'a Path,
    pub candidate: &'a Extension,
    pub access: Option<&'a str>,
    pub approval: Option<&'a str>,
}

impl Upgrade<'_> {
    pub fn execute(self, secret: &str) -> Result<Value> {
        let source = path(self.source)?;
        let destination = path(self.destination)?;
        if journal::current(&destination)?.is_some() {
            return Err("Choose a new history path");
        }
        let ext = self.candidate;
        let schema = ext.manifest.records.as_ref().ok_or(BAD)?;
        let probe = schema
            .read("probe")
            .ok_or("Candidate must declare a synthetic probe")?;
        if !probe.all || probe.fields.iter().any(|f| !f.ends_with(".key")) {
            return Err(BAD);
        }
        let history = probe
            .fields
            .iter()
            .map(|f| Event::new(f.split_once('.').unwrap().0, br#"{"key":"synthetic"}"#))
            .collect();
        let reply = ext.run_authorized(
            "probe",
            Input::Journal(Journal {
                history,
                command: None,
            }),
        )?;
        let sealed = journal::current(&source)?.ok_or(READ)?;
        let mut h = Archive::unlock(&sealed, secret)?;
        if h.package == ext.digest || schema.version < h.schema.version {
            return Err("Expected a different package and compatible schema version");
        }
        let revision = sha256(&sealed);
        let mut view = json!({"source":source,"history_id":h.history_id,"from":h.package,"revision":revision,"destination":destination,"to":ext.digest,
            "old_schema":h.schema,"new_schema":schema,"synthetic_request":reply.request_sha256,
            "created":false});
        let access = digest(&("adopt.v1", &view))?;
        match self.access {
            None if self.approval.is_none() => {
                view["access"] = access.into();
                return Ok(view);
            }
            Some(value) if value == access => {}
            _ => return Err(STALE),
        }
        // Never reinterpret, omit or rewrite old fields. New record types,
        // new projections and additional uniqueness checks are allowed.
        for old in &h.schema.types {
            if !schema.types.iter().any(|t| {
                t.action == old.action
                    && same_fields(&t.fields, &old.fields)
                    && t.parent == old.parent
                    && old.unique.iter().all(|n| t.unique.contains(n))
            }) {
                return Err("Incompatible record type. Recover the original fields instead");
            }
        }
        schema::check(schema, &h.records)?;
        // The validated source ID reserves exactly the 64 bytes needed for
        // the new ID. Only mint it after approval, as for a first append.
        h.predecessors.push(Origin {
            history_id: h.history_id.clone(),
            package: h.package,
            revision,
            schema_version: h.schema.version,
        });
        h.package = ext.digest.clone();
        h.schema = schema.clone();
        h.check_capacity()?;
        view["diff"] = json!({"copied":h.records.len(),"changed":0,"removed":0,"records_sha256":digest(&h.records)?});
        let token = digest(&("create.v1", &access, &view))?;
        match self.approval {
            None => view["approval"] = token.into(),
            Some(value) if value == token => {
                h.history_id = identity()?;
                let encrypted = h.seal(secret)?;
                let _lock = journal::lock_current(&source, &sealed)?;
                journal::save(&destination, None, &encrypted)?;
                view["created"] = true.into();
                view["new_history_id"] = h.history_id.into();
            }
            _ => return Err(STALE),
        }
        Ok(view)
    }
}
