//! The age envelope authenticates the whole archive, including the live
//! key set. Each slot has a separately disposable random data key. The
//! ciphertext chain deliberately excludes those keys so erasure preserves it.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305,
};
use zeroize::Zeroize;

const V3: &str = "kassiber.extension.records.v3";

#[derive(Serialize, Deserialize)]
struct Key([u8; 32]);
impl Drop for Key {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    nonce: [u8; 24],
    ciphertext: String,
    key: Option<Key>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Log {
    slots: Vec<Slot>,
    head: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored<L> {
    format: String,
    history_id: String,
    package: String,
    schema: Schema,
    predecessors: Vec<Origin>,
    log: L,
}

fn next(previous: &str, slot: &Slot) -> Result<String> {
    digest(&(V3, previous, slot.nonce, &slot.ciphertext))
}

impl Archive {
    fn genesis(&self) -> Result<String> {
        // A compatible copy retains the original event sequence.
        let root = self
            .predecessors
            .first()
            .map_or(&self.history_id, |o| &o.history_id);
        digest(&(V3, root))
    }

    pub(super) fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.starts_with(br#"{"format":"kassiber.extension.records.v2","#) {
            let old: Self = serde_json::from_slice(bytes).map_err(|_| READ)?;
            if !old.erased.is_empty() || Zeroizing::new(encode(&old)?).as_slice() != bytes {
                return Err(READ);
            }
            return Ok(old);
        }
        let stored: Stored<Log> = serde_json::from_slice(bytes).map_err(|_| READ)?;
        if stored.format != V3
            || stored.log.slots.len() > 100_000
            || Zeroizing::new(encode(&stored)?).as_slice() != bytes
        {
            return Err(READ);
        }
        let mut h = Self {
            format: FORMAT.into(),
            history_id: stored.history_id,
            package: stored.package,
            schema: stored.schema,
            predecessors: stored.predecessors,
            log: stored.log,
            records: vec![],
            erased: vec![],
        };
        let mut previous = h.genesis()?;
        for (index, slot) in h.log.slots.iter().enumerate() {
            if let Some(key) = &slot.key {
                let ciphertext = STANDARD.decode(&slot.ciphertext).map_err(|_| READ)?;
                let clear = Zeroizing::new(
                    XChaCha20Poly1305::new((&key.0).into())
                        .decrypt(
                            (&slot.nonce).into(),
                            Payload {
                                msg: &ciphertext,
                                aad: previous.as_bytes(),
                            },
                        )
                        .map_err(|_| READ)?,
                );
                let record: Record = serde_json::from_slice(&clear).map_err(|_| READ)?;
                if Zeroizing::new(encode(&record)?) != clear {
                    return Err(READ);
                }
                h.records.push(record);
            } else {
                h.erased.push(index + 1);
            }
            previous = next(&previous, slot)?;
        }
        if previous != h.log.head {
            return Err(READ);
        }
        Ok(h)
    }

    // Only the suffix is new. Existing opaque slots, including tombstones,
    // are copied unchanged on append, upgrade or erase.
    fn protect(&mut self) -> Result<()> {
        if self.log.slots.is_empty() {
            self.log.head = self.genesis()?;
        }
        if self.records.len() + self.erased.len() > 100_000 {
            return Err(LIMIT);
        }
        let live = self
            .log
            .slots
            .len()
            .checked_sub(self.erased.len())
            .ok_or(READ)?;
        for r in self.records.get(live..).ok_or(READ)? {
            let mut key = Key([0; 32]);
            let mut nonce = [0; 24];
            getrandom::fill(&mut key.0).map_err(|_| READ)?;
            getrandom::fill(&mut nonce).map_err(|_| READ)?;
            let data = Zeroizing::new(encode(r)?);
            let ciphertext = XChaCha20Poly1305::new((&key.0).into())
                .encrypt(
                    (&nonce).into(),
                    Payload {
                        msg: &data,
                        aad: self.log.head.as_bytes(),
                    },
                )
                .map_err(|_| READ)?;
            let slot = Slot {
                nonce,
                ciphertext: STANDARD.encode(ciphertext),
                key: Some(key),
            };
            self.log.head = next(&self.log.head, &slot)?;
            self.log.slots.push(slot);
        }
        Ok(())
    }

    pub(super) fn seal(&mut self, secret: &str) -> Result<Vec<u8>> {
        self.protect()?;
        let stored = Stored {
            format: V3.into(),
            history_id: self.history_id.clone(),
            package: self.package.clone(),
            schema: self.schema.clone(),
            predecessors: self.predecessors.clone(),
            log: &self.log,
        };
        let plain = Zeroizing::new(encode(&stored)?);
        if plain.len() > 96 * MIB || Zeroizing::new(encode(self)?).len() > 32 * MIB {
            return Err(LIMIT);
        }
        kassiber_backup::seal_with_passphrase(&plain, secret).map_err(|_| "Cannot encrypt history")
    }

    fn remove_group(&mut self, key: &str) -> Result<()> {
        self.protect()?;
        let mut records = std::mem::take(&mut self.records).into_iter();
        self.erased.clear();
        for (index, slot) in self.log.slots.iter_mut().enumerate() {
            if slot.key.is_some() {
                let record = records.next().ok_or(READ)?;
                if record.key()? == key {
                    slot.key = None;
                } else {
                    self.records.push(record);
                }
            }
            if slot.key.is_none() {
                self.erased.push(index + 1);
            }
        }
        if records.next().is_some() {
            return Err(READ);
        }
        schema::check(&self.schema, &self.records)
    }
}

/// A root and every referencing child are one deletion unit. A partial
/// deletion could leave orphan receipts or a misleading settlement balance.
pub fn erase(source: &Path, key: &str, secret: &str, approval: Option<&str>) -> Result<Value> {
    let source = path(source)?;
    let sealed = journal::current(&source)?.ok_or(READ)?;
    let mut h = Archive::unlock(&sealed, secret)?;
    let affected: Vec<_> = h.records.iter().filter(|r| r.key() == Ok(key)).collect();
    if affected.is_empty() {
        return Err("No active record with this key");
    }
    let mut view = serde_json::json!({
        "source":source,"history_id":h.history_id,"package":h.package,"key":key,
        "affected":affected,"count":affected.len(),"erased":false,
        "older_copies_unchanged":true
    });
    let token = digest(&("erase.v1", sha256(&sealed), &view))?;
    match approval {
        None => view["approval"] = token.into(),
        Some(value) if value == token => {
            h.remove_group(key)?;
            let encrypted = h.seal(secret)?;
            journal::save(&source, Some(&sealed), &encrypted)?;
            // Never echo erased fields in the completion reply.
            view = serde_json::json!({"erased":true,"count":view["count"],"history_id":h.history_id,"chain_head":h.log.head});
        }
        _ => return Err(STALE),
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::guest;
    use std::fs;
    const SECRET: &str = "disposable";

    fn disk(path: &Path) -> Stored<Log> {
        serde_json::from_slice(
            &kassiber_backup::open_with_passphrase(&fs::read(path).unwrap(), SECRET).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn legacy_copy_converts_and_erasure_destroys_only_selected_keys() {
        kassiber_backup::with_test_work_factor(8, || {
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path().join("old.age");
            let ext = guest(
                include_str!("../../../../extensions/invoicing/extension.json"),
                serde_json::json!({}),
            );
            let bill = schema::parse(include_bytes!(
                "../../../../extensions/invoicing/issue.json"
            ))
            .unwrap();
            let mut other = bill.clone();
            other["customer"] = "Other".into();
            other["key"] = "other".into();
            other["number"] = "other-1".into();
            let receipt = schema::parse(include_bytes!(
                "../../../../extensions/invoicing/partial.json"
            ))
            .unwrap();
            let record = |action: &str, data| Record {
                action: action.into(),
                data,
                author: ext.digest.clone(),
            };
            let raw = Archive {
                format: FORMAT.into(),
                package: ext.digest.clone(),
                schema: ext.manifest.records.unwrap(),
                history_id: identity().unwrap(),
                predecessors: vec![],
                records: vec![
                    record("issue", bill),
                    record("issue", other),
                    record("receive", receipt),
                ],
                log: Log::default(),
                erased: vec![],
            };
            let v2 = kassiber_backup::seal_with_passphrase(&encode(&raw).unwrap(), SECRET).unwrap();
            fs::write(&state, &v2).unwrap();
            let preview = || erase(&state, "E7WY9QN3", SECRET, None).unwrap();
            let first = preview();
            assert_eq!(first["count"], 2);
            assert_eq!(fs::read(&state).unwrap(), v2);
            let mut converted = recover(&state, SECRET).unwrap();
            fs::write(&state, converted.seal(SECRET).unwrap()).unwrap();
            let before = disk(&state);
            assert!(erase(&state, "E7WY9QN3", SECRET, first["approval"].as_str()).is_err());
            let proposal = preview();
            assert!(erase(&state, "other", SECRET, proposal["approval"].as_str()).is_err());
            let done = erase(&state, "E7WY9QN3", SECRET, proposal["approval"].as_str()).unwrap();
            assert!(done.get("affected").is_none());
            assert!(erase(&state, "E7WY9QN3", SECRET, None).is_err());
            let mut after = disk(&state);
            assert_eq!(after.log.head, before.log.head);
            for (i, (a, b)) in after.log.slots.iter().zip(&before.log.slots).enumerate() {
                assert_eq!(a.ciphertext, b.ciphertext);
                assert!(b.key.is_some());
                assert_eq!(a.key.is_some(), i == 1);
            }
            let restored = recover(&state, SECRET).unwrap();
            assert_eq!(restored.erased, [1, 3]);
            assert_eq!(restored.records.len(), 1);
            assert_eq!(restored.records[0].key(), Ok("other"));
            let export = serde_json::to_string(&restored).unwrap();
            assert!(
                !export.contains("Orchard")
                    && !export.contains("receipt-1")
                    && !export.contains("ciphertext")
            );
            after.log.slots[2].ciphertext.push('A');
            assert!(Archive::decode(&encode(&after).unwrap()).is_err());
        });
    }
}
