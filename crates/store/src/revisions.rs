//! Per-book provenance. Only explicit enrollment creates a key. The key stays
//! beside the live database, outside the DB and its backup/restore targets.
//! A copied book can continue the chain without impersonating the sender.
use crate::{optional, WriteLock};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rusqlite::{params, Connection, Error, OptionalExtension, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"Kassiber local history v1\n";
const PAGE: usize = 25;
fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    let mut result = String::new();
    for b in bytes.as_ref() {
        write!(&mut result, "{b:02x}").expect("String");
    }
    result
}
fn invalid<T>(_: T) -> Error {
    Error::InvalidQuery
}
fn exists(c: &Connection) -> Result<bool> {
    optional::present(c, optional::BOOK_REVISIONS).map_err(invalid)
}
fn scope(c: &Connection, profile: &str) -> Result<String> {
    c.query_row(
        "SELECT workspace_id FROM profiles WHERE id=?",
        [profile],
        |r| r.get(0),
    )
}
fn key(c: &Connection, workspace: &str, profile: &str, create: bool) -> Result<Option<SigningKey>> {
    let Some(dir) = c
        .path()
        .filter(|s| !s.is_empty())
        .and_then(|s| Path::new(s).parent())
    else {
        return if create {
            Err(Error::InvalidQuery)
        } else {
            Ok(None)
        };
    };
    let id = Sha256::digest(json!([workspace, profile]).to_string());
    let path = dir.join(format!(".book-history-{}.key", hex(id)));
    let mut secret = Zeroizing::new([0u8; 32]);
    match kassiber_paths::open_regular_nofollow(&path) {
        Ok(mut f) => {
            let meta = f.metadata().map_err(invalid)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.uid() != kassiber_paths::current_uid()
                    || meta.mode() & 0o077 != 0
                    || meta.nlink() != 1
                {
                    return Err(Error::InvalidQuery);
                }
            }
            let mut prefix = [0; MAGIC.len()];
            if meta.len() != (MAGIC.len() + 32) as u64 {
                return Err(Error::InvalidQuery);
            }
            f.read_exact(&mut prefix).map_err(invalid)?;
            if prefix != MAGIC {
                return Err(Error::InvalidQuery);
            }
            f.read_exact(&mut *secret).map_err(invalid)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if !create {
                return Ok(None);
            }
            getrandom::fill(&mut *secret).map_err(invalid)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(invalid)?;
            temp.write_all(MAGIC).map_err(invalid)?;
            temp.write_all(&*secret).map_err(invalid)?;
            temp.as_file().sync_all().map_err(invalid)?;
            temp.persist_noclobber(path).map_err(invalid)?;
        }
        Err(_) => return Err(Error::InvalidQuery),
    }
    Ok(Some(SigningKey::from_bytes(&secret)))
}

struct Revision {
    seq: i64,
    parent: String,
    digest: String,
    at: String,
    kind: String,
    subject: String,
    detail: String,
    device: Vec<u8>,
    alias: String,
    signature: Vec<u8>,
}
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && name.chars().count() <= 48
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
impl Revision {
    fn hash(&self, workspace: &str, profile: &str) -> [u8; 32] {
        let body = json!([
            "kassiber/book-revision/1",
            workspace,
            profile,
            self.seq,
            self.parent,
            self.at,
            self.kind,
            self.subject,
            self.detail,
            self.device,
            self.alias
        ]);
        Sha256::digest(body.to_string()).into()
    }
    fn read(r: &rusqlite::Row<'_>) -> Result<Self> {
        Ok(Self {
            seq: r.get("seq")?,
            parent: r.get("parent")?,
            digest: r.get("digest")?,
            at: r.get("changed_at")?,
            kind: r.get("kind")?,
            subject: r.get("subject")?,
            detail: r.get("detail")?,
            device: r.get("device")?,
            alias: r.get("alias")?,
            signature: r.get("signature")?,
        })
    }
    fn verify(&self, ws: &str, p: &str) -> Result<[u8; 32]> {
        let digest = self.hash(ws, p);
        if hex(digest) != self.digest || self.seq <= 0 || (self.seq == 1) != self.parent.is_empty()
        {
            return Err(Error::InvalidQuery);
        }
        if self.device.is_empty()
            && self.signature.is_empty()
            && self.alias.is_empty()
            && self.kind != "device"
        {
            return Ok(digest);
        }
        if !valid_name(&self.alias) {
            return Err(Error::InvalidQuery);
        }
        let pk = VerifyingKey::from_bytes(self.device.as_slice().try_into().map_err(invalid)?)
            .map_err(invalid)?;
        pk.verify_strict(
            self.digest.as_bytes(),
            &Signature::from_slice(&self.signature).map_err(invalid)?,
        )
        .map_err(invalid)?;
        Ok(digest)
    }
}
fn head(c: &Connection, p: &str) -> Result<Option<Revision>> {
    c.query_row(
        "SELECT * FROM book_revisions WHERE profile_id=? ORDER BY seq DESC LIMIT 1",
        [p],
        Revision::read,
    )
    .optional()
}
pub fn tracked(c: &Connection, p: &str) -> Result<bool> {
    Ok(exists(c)? && head(c, p)?.is_some())
}
fn identity(c: &Connection, ws: &str, p: &str) -> Result<Option<(SigningKey, String)>> {
    let Some(key) = key(c, ws, p, false)? else {
        return Ok(None);
    };
    let device = key.verifying_key().to_bytes();
    let entry = c.query_row(
        "SELECT * FROM book_revisions WHERE profile_id=? AND device=? AND kind='device' ORDER BY seq DESC LIMIT 1",
        params![p,device], Revision::read
    ).optional()?;
    let Some(entry) = entry else { return Ok(None) };
    entry.verify(ws, p)?;
    Ok(Some((key, entry.alias)))
}

/// The name is explicitly shared with recipients of this book, unlike a pairing nickname.
pub fn register(c: &Connection, p: &str, name: &str) -> Result<()> {
    if !valid_name(name) {
        return Err(Error::InvalidQuery);
    }
    let lock = WriteLock::begin(c, "register_revision_device")?;
    let ws = scope(c, p)?;
    optional::ensure(c, optional::BOOK_REVISIONS).map_err(invalid)?;
    let secret = key(c, &ws, p, true)?.ok_or(Error::InvalidQuery)?;
    append(c, p, "device", "", "", Some((secret, name.to_owned())))?;
    lock.commit()
}

fn append(
    c: &Connection,
    p: &str,
    kind: &str,
    subject: &str,
    detail: &str,
    enroll: Option<(SigningKey, String)>,
) -> Result<()> {
    if !exists(c)? {
        return Ok(());
    }
    let previous = head(c, p)?;
    if previous.is_none() && enroll.is_none() {
        return Ok(());
    }
    if c.is_autocommit() {
        return Err(Error::InvalidQuery);
    }
    let ws = scope(c, p)?;
    let (seq, parent) = match previous {
        Some(e) => {
            e.verify(&ws, p)?;
            (e.seq.checked_add(1).ok_or(Error::InvalidQuery)?, e.digest)
        }
        None => (1, String::new()),
    };
    if !optional::present(c, optional::REVISION_LOOKUP).map_err(invalid)? {
        optional::ensure(c, optional::REVISION_LOOKUP).map_err(invalid)?;
    }
    let signer = match enroll {
        Some(v) => Some(v),
        None => identity(c, &ws, p)?,
    };
    let mut e = Revision {
        seq,
        parent,
        digest: String::new(),
        at: c.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
        kind: kind.into(),
        subject: subject.into(),
        detail: detail.into(),
        device: vec![],
        alias: String::new(),
        signature: vec![],
    };
    if let Some((sk, alias)) = &signer {
        e.device = sk.verifying_key().to_bytes().to_vec();
        e.alias = alias.clone();
    }
    e.digest = hex(e.hash(&ws, p));
    if let Some((sk, _)) = signer {
        e.signature = sk.sign(e.digest.as_bytes()).to_bytes().to_vec();
    }
    c.execute("INSERT INTO book_revisions(profile_id,seq,parent,digest,changed_at,kind,subject,detail,device,alias,signature) VALUES (?,?,?,?,?,?,?,?,?,?,?)",params![p,e.seq,e.parent,e.digest,e.at,e.kind,e.subject,e.detail,e.device,e.alias,e.signature])?;
    Ok(())
}

fn edit_digest(c: &Connection, p: &str, id: &str) -> Result<Option<String>> {
    let mut q=c.prepare_cached("SELECT e.transaction_id,e.source,e.changed_at,e.reason,f.field,f.before_value,f.after_value,f.diff_json FROM transaction_edit_events e LEFT JOIN transaction_edit_fields f ON f.event_id=e.id WHERE e.profile_id=? AND e.id=? ORDER BY f.field,f.id")?;
    let mut rows = q.query(params![p, id])?;
    let mut hash = Sha256::new();
    let mut found = false;
    while let Some(row) = rows.next()? {
        found = true;
        if matches!(row.get_ref(4)?, rusqlite::types::ValueRef::Null) {
            return Err(Error::InvalidQuery);
        }
        for i in 0..8 {
            let v: Option<String> = row.get(i)?;
            hash.update((v.as_ref().map_or(u64::MAX, |s| s.len() as u64)).to_be_bytes());
            if let Some(v) = v {
                hash.update(v.as_bytes())
            }
        }
    }
    Ok(found.then(|| hex(hash.finalize())))
}
/// Verify the event used for undo, including when a newer revision is the head.
/// Older events predating enrollment still use the standard field checks.
pub fn verify_undo(c: &Connection, p: &str, id: &str) -> Result<()> {
    let entry = c.query_row(
        "SELECT * FROM book_revisions WHERE profile_id=? AND subject=? AND kind IN ('edit','revert')",
        params![p,id], Revision::read
    ).optional()?;
    if let Some(e) = entry {
        e.verify(&scope(c, p)?, p)?;
        if edit_digest(c, p, id)?.as_ref() != Some(&e.detail) {
            return Err(Error::InvalidQuery);
        }
    }
    Ok(())
}

pub fn edit(c: &Connection, p: &str, id: &str, revert: bool) -> Result<()> {
    if !exists(c)? {
        return Ok(());
    }
    let digest = edit_digest(c, p, id)?.ok_or(Error::InvalidQuery)?;
    append(
        c,
        p,
        if revert { "revert" } else { "edit" },
        id,
        &digest,
        None,
    )
}
pub fn connection(c: &Connection, p: &str, id: &str, action: &str, btcpay: bool) -> Result<()> {
    append(c, p, action, id, if btcpay { "BTCPay" } else { "" }, None)
}
pub fn file(c: &Connection, p: &str, batch: &str, rollback: bool) -> Result<()> {
    if !exists(c)? {
        return Ok(());
    }
    let detail: String = c.query_row(
        "SELECT source_format FROM import_batches WHERE profile_id=? AND id=?",
        params![p, batch],
        |r| r.get(0),
    )?;
    append(
        c,
        p,
        if rollback { "rollback" } else { "import" },
        batch,
        &detail,
        None,
    )
}

fn device_at(c: &Connection, p: &str, ws: &str, seq: i64) -> Result<Revision> {
    let d = c.query_row(
        "SELECT * FROM book_revisions WHERE profile_id=? AND seq=? AND kind='device'",
        params![p, seq],
        Revision::read,
    )?;
    d.verify(ws, p)?;
    Ok(d)
}

fn boundary(c: &Connection, p: &str, ws: &str, e: &Revision) -> Result<()> {
    if e.seq > 1 {
        let prior = c.query_row(
            "SELECT * FROM book_revisions WHERE profile_id=? AND seq=?",
            params![p, e.seq - 1],
            Revision::read,
        )?;
        prior.verify(ws, p)?;
        if prior.digest != e.parent {
            return Err(Error::InvalidQuery);
        }
    }
    Ok(())
}

/// The directory is a projection of signed registrations, never online presence.
/// Page by the full public key using a verified registration as the opaque cursor.
pub fn devices(c: &Connection, p: &str, after: Option<i64>, query: &str) -> Result<Value> {
    if !exists(c)? {
        return Ok(json!({"items":[]}));
    }
    let ws = scope(c, p)?;
    let cursor = after
        .map(|id| device_at(c, p, &ws, id))
        .transpose()?
        .map(|d| d.device)
        .unwrap_or_default();
    let mut q = c.prepare(
        "SELECT r.* FROM book_revisions r
        WHERE r.profile_id=?1 AND r.kind='device' AND r.device>?2
        AND r.seq=(SELECT x.seq FROM book_revisions x WHERE x.profile_id=?1
          AND x.kind='device' AND x.device=r.device ORDER BY x.seq DESC LIMIT 1)
        ORDER BY r.device",
    )?;
    let needle = query.trim().to_lowercase();
    let mut items = Vec::new();
    let mut next = None;
    for row in q.query_map(params![p, cursor], Revision::read)? {
        let d = row?;
        let key = &hex(Sha256::digest(&d.device))[..12];
        if !d.alias.to_lowercase().contains(&needle) && !key.contains(&needle) {
            continue;
        }
        d.verify(&ws, p)?;
        boundary(c, p, &ws, &d)?;
        if items.len() == PAGE {
            next = items
                .last()
                .and_then(|v: &Value| v["registration"].as_i64());
            break;
        }
        items.push(json!({"registration":d.seq,"alias":d.alias,"key":key}));
    }
    Ok(json!({"items":items,"next":next}))
}

/// Verify the visible page and its boundary. Full verification runs at restore preview.
pub fn page(c: &Connection, p: &str, before: i64) -> Result<Value> {
    filtered_page(c, p, before, None, None)
}
pub fn filtered_page(
    c: &Connection,
    p: &str,
    before: i64,
    device: Option<i64>,
    year: Option<&str>,
) -> Result<Value> {
    if !exists(c)? || head(c, p)?.is_none() {
        return Ok(json!({"items":[]}));
    }
    let ws = scope(c, p)?;
    let local = identity(c, &ws, p)?;
    let filtered = device.is_some() || year.is_some();
    let mut clause = String::new();
    let mut args = vec![rusqlite::types::Value::Text(p.into()), before.into()];
    if let Some(seq) = device {
        let d = device_at(c, p, &ws, seq)?;
        clause.push_str(" AND device=?");
        args.push(d.device.into());
    }
    if let Some(y) = year {
        if y.len() != 4 || !y.bytes().all(|n| n.is_ascii_digit()) {
            return Err(Error::InvalidQuery);
        }
        clause.push_str(" AND substr(changed_at,1,4)=?");
        args.push(y.to_string().into());
    }
    args.push(((PAGE + 1) as i64).into());
    let mut q=c.prepare(&format!("SELECT * FROM book_revisions WHERE profile_id=? AND seq<? {clause} ORDER BY seq DESC LIMIT ?"))?;
    let mut rows = q.query_map(rusqlite::params_from_iter(args), Revision::read)?;
    let mut items = vec![];
    let mut last: Option<Revision> = None;
    let mut next = None;
    for row in &mut rows {
        let e = row?;
        e.verify(&ws, p)?;
        if filtered {
            boundary(c, p, &ws, &e)?;
        }
        if let Some(prev) = &last {
            if !filtered && (prev.parent != e.digest || prev.seq - 1 != e.seq) {
                return Err(Error::InvalidQuery);
            }
            if items.len() == PAGE {
                next = Some(prev.seq);
                break;
            }
        }
        let mut item =
            json!({"seq":e.seq,"digest":e.digest,"at":e.at,"kind":e.kind,"alias":e.alias});
        if !e.device.is_empty() {
            item["key"] = json!(&hex(Sha256::digest(&e.device))[..12]);
        }
        match e.kind.as_str() {
            "edit" | "revert" => {
                if let Some(actual) = edit_digest(c, p, &e.subject)? {
                    if e.detail != actual {
                        return Err(Error::InvalidQuery);
                    }
                    let (tx, source, label): (String, String, Option<String>) = c.query_row(
                        "SELECT e.transaction_id,e.source,w.label FROM transaction_edit_events e
                         LEFT JOIN wallets w ON w.id=e.wallet_id AND w.profile_id=e.profile_id
                         WHERE e.profile_id=? AND e.id=?",
                        params![p, e.subject],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )?;
                    item["wallet_label"] = json!(label);
                    let mut fields = c.prepare_cached(
                        "SELECT field FROM transaction_edit_fields WHERE event_id=? ORDER BY field",
                    )?;
                    let names = fields
                        .query_map([&e.subject], |r| r.get::<_, String>(0))?
                        .collect::<Result<Vec<_>>>()?;
                    item["fields"] = json!(names);
                    item["transaction"] = json!(tx);
                    item["event"] = json!(e.subject);
                    item["source"] = json!(source);
                }
            }
            "import" | "rollback" => {
                item["format"] = json!(e.detail.chars().take(48).collect::<String>());
                if e.kind == "import" {
                    let active = c.query_row(
                        "SELECT w.id,w.label FROM import_batches b JOIN wallets w ON w.profile_id=b.profile_id AND w.id=b.wallet_id
                         WHERE b.profile_id=? AND b.id=? AND b.source_format=? AND EXISTS(SELECT 1 FROM import_batch_transactions WHERE batch_id=b.id)",
                        params![p,e.subject,e.detail], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))
                    ).optional()?;
                    if let Some((wallet, label)) = active {
                        item["wallet_label"] = json!(label);
                        item["wallet"] = json!(wallet);
                        item["batch"] = json!(e.subject);
                    }
                }
            }
            "add" | "update" | "remove" => {
                item["btcpay"] = json!(e.detail == "BTCPay");
                let label: Option<String> = c
                    .query_row(
                        "SELECT label FROM wallets WHERE profile_id=? AND id=?",
                        params![p, e.subject],
                        |r| r.get(0),
                    )
                    .optional()?;
                item["wallet_label"] = json!(label);
            }
            "device" => {}
            _ => return Err(Error::InvalidQuery),
        }
        items.push(item);
        last = Some(e);
    }
    if !filtered && next.is_none() && last.is_some_and(|e| e.seq != 1) {
        return Err(Error::InvalidQuery);
    }
    Ok(json!({"items":items,"local":local.map(|v|v.1),"next":next}))
}

#[derive(Default)]
pub struct Lineage(std::collections::BTreeMap<(String, String), Chain>);
#[derive(Default)]
struct Chain {
    label: String,
    hashes: Vec<[u8; 32]>,
}

/// Validate the complete chain in sequence order, independent of clock skew.
/// Some source rows may have been removed by a confirmed rollback or delete.
pub fn lineage(c: &Connection) -> Result<Lineage> {
    let mut chains = Lineage::default();
    if !exists(c)? {
        return Ok(chains);
    }
    let mut query=c.prepare("SELECT r.*,p.workspace_id,p.label FROM book_revisions r LEFT JOIN profiles p ON p.id=r.profile_id ORDER BY r.profile_id,r.seq")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let p: String = row.get("profile_id")?;
        let ws: String = row.get("workspace_id")?;
        let label: String = row.get("label")?;
        let e = Revision::read(row)?;
        let hash = e.verify(&ws, &p)?;
        if matches!(e.kind.as_str(), "edit" | "revert")
            && edit_digest(c, &p, &e.subject)?.is_some_and(|h| h != e.detail)
        {
            return Err(Error::InvalidQuery);
        }
        let hashes = &mut chains
            .0
            .entry((ws, p))
            .or_insert_with(|| Chain {
                label,
                hashes: vec![],
            })
            .hashes;
        if e.seq != hashes.len() as i64 + 1
            || e.parent != hashes.last().map(hex).unwrap_or_default()
        {
            return Err(Error::InvalidQuery);
        }
        hashes.push(hash);
    }
    Ok(chains)
}
pub struct Comparison {
    pub label: String,
    pub common: usize,
    pub local: usize,
    pub incoming: usize,
}
impl Lineage {
    pub fn compare(&self, incoming: &Self) -> Vec<Comparison> {
        let mut keys = std::collections::BTreeSet::new();
        keys.extend(self.0.keys());
        keys.extend(incoming.0.keys());
        keys.into_iter()
            .map(|k| {
                let a = self.0.get(k);
                let b = incoming.0.get(k);
                let label = a.or(b).expect("union").label.clone();
                let local = a.map(|v| v.hashes.as_slice()).unwrap_or_default();
                let remote = b.map(|v| v.hashes.as_slice()).unwrap_or_default();
                let common = local.iter().zip(remote).take_while(|(l, r)| l == r).count();
                Comparison {
                    label,
                    common,
                    local: local.len() - common,
                    incoming: remote.len() - common,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directory_and_history_seek_across_devices_and_years() {
        let root = tempfile::tempdir().unwrap();
        let book = crate::Book::create(root.path(), None).unwrap();
        let c = book.connection();
        c.execute_batch(
            "INSERT INTO workspaces VALUES('w','Workspace','2026');
            INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','w','Book','2026');",
        )
        .unwrap();
        let tx = crate::write_transaction(c).unwrap();
        optional::ensure(c, optional::BOOK_REVISIONS).unwrap();
        assert!(devices(c, "p", None, "").unwrap()["items"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(!optional::present(c, optional::REVISION_LOOKUP).unwrap());
        for i in 1..=57 {
            append(
                c,
                "p",
                "device",
                "",
                "",
                Some((SigningKey::from_bytes(&[i; 32]), format!("Host {i}"))),
            )
            .unwrap();
        }
        let sk = SigningKey::from_bytes(&[1; 32]);
        append(
            c,
            "p",
            "device",
            "",
            "",
            Some((sk.clone(), "Büro".to_string())),
        )
        .unwrap();
        let mut previous = head(c, "p").unwrap().unwrap().digest;
        let mut stmt = c
            .prepare("INSERT INTO book_revisions VALUES('p',?,?,?,?,'add','','',?,?,?)")
            .unwrap();
        for seq in 59..=5058 {
            let mut e = Revision {
                seq,
                parent: previous,
                digest: String::new(),
                kind: "add".into(),
                subject: String::new(),
                detail: String::new(),
                at: format!("{}-03-01T10:00:00Z", 2015 + (seq - 59) / 500),
                device: vec![],
                alias: String::new(),
                signature: vec![],
            };
            if seq % 10 == 0 {
                e.device = sk.verifying_key().to_bytes().to_vec();
                e.alias = "Büro".into();
            }
            e.digest = hex(e.hash("w", "p"));
            if !e.device.is_empty() {
                e.signature = sk.sign(e.digest.as_bytes()).to_bytes().to_vec();
            }
            stmt.execute(params![
                seq,
                e.parent,
                e.digest,
                e.at,
                e.device,
                e.alias,
                e.signature
            ])
            .unwrap();
            previous = e.digest;
        }
        drop(stmt);
        tx.commit().unwrap();
        crate::schema::verify(c).unwrap();
        let mut after = None;
        let mut keys = std::collections::HashSet::new();
        loop {
            let data = devices(c, "p", after, "").unwrap();
            let items = data["items"].as_array().unwrap();
            assert!(items.len() <= PAGE);
            for item in items {
                assert!(keys.insert(item["key"].as_str().unwrap().to_owned()));
            }
            after = data["next"].as_i64();
            if after.is_none() {
                break;
            }
        }
        assert_eq!(keys.len(), 57);
        let hit = devices(c, "p", None, "BÜRO").unwrap();
        assert_eq!(hit["items"][0]["registration"], 58);
        assert_eq!(
            devices(c, "p", None, hit["items"][0]["key"].as_str().unwrap()).unwrap(),
            hit
        );
        assert!(devices(c, "p", None, "Host 1").unwrap()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["alias"] != "Host 1"));
        let first = filtered_page(c, "p", i64::MAX, Some(58), Some("2017")).unwrap();
        let second = filtered_page(
            c,
            "p",
            first["next"].as_i64().unwrap(),
            Some(1),
            Some("2017"),
        )
        .unwrap();
        assert!(second["next"].is_null());
        for (page, start) in [(&first, 1550), (&second, 1300)] {
            let items = page["items"].as_array().unwrap();
            assert_eq!(items.len(), PAGE);
            for (i, item) in items.iter().enumerate() {
                assert_eq!(item["seq"], start - i * 10);
            }
        }
        assert!(filtered_page(c, "p", i64::MAX, None, Some("201%")).is_err());
        assert!(devices(c, "p", Some(60), "").is_err());
        c.execute(
            "UPDATE book_revisions SET digest='invalid' WHERE seq=1549",
            [],
        )
        .unwrap();
        assert!(filtered_page(c, "p", i64::MAX, Some(58), Some("2017")).is_err());
        assert!(page(c, "p", i64::MAX).is_ok());
        assert!(lineage(c).is_err());
        c.execute_batch("DROP INDEX idx_revision_by_year").unwrap();
        assert!(crate::schema::verify(c).is_err());
    }
}
