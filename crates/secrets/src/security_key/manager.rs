//! A key change is a short-lived, ordered ceremony. The only persisted
//! state before commit is the authenticator's own new credential. We keep
//! the existing v1 unlock format, including its stock SQLCipher recovery.
use super::*;
use backup::BACKUP;
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305,
};
use fido_device::Slot;
use sha2::{Digest, Sha256};

const LABELS: &str = "labels_v1";
pub(super) const PREVIOUS: &str = "previous_v1";

fn changed() -> AppError {
    AppError::new(
        "security_key_changed",
        "Check the registered keys before continuing.",
    )
}
fn conflict() -> Error {
    Error::new(ErrorKind::Validation, "Security key settings changed.")
}
fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes)
        .map_err(|_| AppError::new("internal_error", "OS randomness unavailable"))?;
    Ok(bytes)
}
fn factor(session: &str) -> Result<&str> {
    session
        .split_once(':')
        .filter(|_| protected(session))
        .map(|(code, _)| code)
        .ok_or_else(invalid)
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub date: String,
}

fn name(raw: &str, others: impl Iterator<Item = String>) -> Result<String> {
    let candidate = raw.trim();
    if candidate.is_empty() || candidate.chars().count()>32 ||
        candidate.chars().any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{200b}'..='\u{200f}'|'\u{061c}'|'\u{feff}')) ||
        others.into_iter().any(|n| n.to_lowercase()==candidate.to_lowercase()) {
        return Err(AppError::new("security_key_name","Choose a unique name of up to 32 characters."));
    }
    Ok(candidate.to_owned())
}

// Public registration files travel separately from the book. Authenticate
// display labels against the entire registration and encrypt them at rest.
// A passphrase-only change must leave these labels usable.
fn cipher(code: &str) -> XChaCha20Poly1305 {
    let key = Zeroizing::new(<[u8; 32]>::from(
        Sha256::new()
            .chain_update(b"kassiber.fido2.labels.v1")
            .chain_update(code.as_bytes())
            .finalize(),
    ));
    XChaCha20Poly1305::new((&*key).into())
}
fn associated(v: &Value) -> Result<Vec<u8>> {
    let mut public = v.clone();
    let obj = public.as_object_mut().ok_or_else(invalid)?;
    obj.remove(LABELS);
    obj.remove(PREVIOUS);
    serde_json::to_vec(&public).map_err(|_| invalid())
}
fn seal(v: &mut Value, code: &str, labels: &[Label]) -> Result<()> {
    let nonce = random::<24>()?;
    let data = Zeroizing::new(
        serde_json::to_vec(
            &labels
                .iter()
                .map(|l| (&l.name, &l.date))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| invalid())?,
    );
    let encrypted = cipher(code)
        .encrypt(
            (&nonce).into(),
            Payload {
                msg: &data,
                aad: &associated(v)?,
            },
        )
        .map_err(|_| invalid())?;
    v[LABELS] = json!({"nonce":nonce,"data":encrypted});
    Ok(())
}
fn labels(v: &Value, code: &str) -> Result<Vec<Label>> {
    let count = 1 + usize::from(v.get(BACKUP).is_some());
    if v.get(LABELS).is_none() {
        return Ok(vec![Label::default(); count]);
    }
    let nonce: [u8; 24] =
        serde_json::from_value(v[LABELS]["nonce"].clone()).map_err(|_| invalid())?;
    let bytes: Vec<u8> =
        serde_json::from_value(v[LABELS]["data"].clone()).map_err(|_| invalid())?;
    let plain = Zeroizing::new(
        cipher(code)
            .decrypt(
                (&nonce).into(),
                Payload {
                    msg: &bytes,
                    aad: &associated(v)?,
                },
            )
            .map_err(|_| invalid())?,
    );
    let list: Vec<(String, String)> = serde_json::from_slice(&plain).map_err(|_| invalid())?;
    if list.len() != count {
        return Err(invalid());
    }
    Ok(list
        .into_iter()
        .map(|(name, date)| Label { name, date })
        .collect())
}

/// A settings snapshot is never a substitute for checking the typed factors
/// against the open database. A pending generation is resolved only using
/// the already verified session. No write or device access on display.
pub struct Inventory {
    original: Option<Value>,
    pending: Option<Value>,
    live: Value,
    pub labels: Vec<Label>,
}

impl Inventory {
    pub fn load(root: &Path, session: &str) -> Result<Self> {
        let map = kassiber_paths::load_settings(&settings(root).map_err(storage_error)?)
            .map_err(storage_error)?;
        let original = map.get(SETTING).cloned();
        let pending = map.get(PENDING).cloned();
        let mut live = Value::Null;
        let mut names = vec![];
        if protected(session) {
            let code = factor(session)?;
            if let Some(value) = original.as_ref().or(pending.as_ref()) {
                let mut candidate = value.clone();
                let previous = candidate.as_object_mut().and_then(|o| o.remove(PREVIOUS));
                if let Some(old) = previous {
                    // New rotations always authenticate their labels. A
                    // legacy registration may have no labels at all.
                    if candidate.get(LABELS).is_none() || labels(&candidate, code).is_err() {
                        candidate = old;
                    }
                }
                if let Ok(list) = labels(&candidate, code) {
                    if Registration::from_json(&candidate).is_ok()
                        && candidate
                            .get(BACKUP)
                            .is_none_or(|b| Registration::credential(b).is_ok())
                    {
                        names = list;
                        live = candidate;
                    }
                }
            }
        }
        Ok(Self {
            original,
            pending,
            live,
            labels: names,
        })
    }
    pub fn revision(&self) -> String {
        Sha256::digest(json!([self.original, self.pending]).to_string())
            .iter()
            .fold(String::new(), |mut out, b| {
                write!(out, "{b:02x}").unwrap();
                out
            })
    }
    fn credential(&self, index: usize) -> Result<Vec<u8>> {
        match index {
            0 => Registration::credential(&self.live),
            1 => Registration::credential(&self.live[BACKUP]),
            _ => Err(invalid()),
        }
    }
    pub fn verify(
        &self,
        pass: &str,
        method: Verification<'_>,
        required: Option<usize>,
    ) -> Result<(Passphrase, usize)> {
        let mut found = 0;
        let key = backup::unlock_with(&self.live, pass, |first, second, salt| {
            let (slot, secret) = match required {
                Some(0) => (
                    Slot::Primary,
                    fido_device::derive_one_of(method, first, None, salt)
                        .map_err(storage_error)?
                        .1,
                ),
                Some(1) => (
                    Slot::Backup,
                    fido_device::derive_one_of(method, second.ok_or_else(invalid)?, None, salt)
                        .map_err(storage_error)?
                        .1,
                ),
                None => fido_device::derive_one_of(method, first, second, salt)
                    .map_err(storage_error)?,
                _ => return Err(invalid()),
            };
            found = usize::from(slot == Slot::Backup);
            Ok((slot, secret))
        })?;
        Ok((key, found))
    }
    pub fn rename(mut self, root: &Path, session: &str, index: usize, raw: &str) -> Result<()> {
        let label = name(
            raw,
            self.labels
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, l)| l.name.clone()),
        )?;
        self.labels.get_mut(index).ok_or_else(invalid)?.name = label;
        let mut updated = self.live.clone();
        seal(&mut updated, factor(session)?, &self.labels)?;
        self.replace(
            &settings(root).map_err(storage_error)?,
            Some(&updated),
            false,
        )
        .map_err(storage_error)
    }
    fn replace(
        &self,
        file: &Path,
        next: Option<&Value>,
        staging: bool,
    ) -> kassiber_paths::Result<()> {
        layout::mutate_settings(file, |map| {
            if map.get(SETTING) != self.original.as_ref()
                || map.get(PENDING) != self.pending.as_ref()
            {
                return Err(conflict());
            }
            map.remove(SETTING);
            map.remove(PENDING);
            if staging {
                if let Some(staged) = self.staged(next) {
                    map.insert(PENDING.into(), staged);
                }
                map.insert("operator_unlock_mode".into(), json!("manual"));
                map.remove("cli_remembered_unlock");
                map.remove("cli_remembered_unlock_enrollment");
                map.insert("cli_legacy_unlock_quarantined".into(), json!(true));
            } else if let Some(v) = next {
                map.insert(SETTING.into(), v.clone());
            }
            Ok(())
        })
    }
    fn staged(&self, next: Option<&Value>) -> Option<Value> {
        let mut v = next.cloned().unwrap_or_else(|| self.live.clone());
        if next.is_some() && !self.live.is_null() {
            v[PREVIOUS] = self.live.clone();
        }
        (!v.is_null()).then_some(v)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    Enable,
    Add,
    Replace(usize),
    Remove(usize),
    Recover,
    Rotate,
    Disable,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Retain(usize),
    Enroll,
    Test,
    Confirm,
    Review,
}

pub struct Plan {
    before: Inventory,
    change: Change,
    retained: Vec<usize>,
    step: Step,
    salt: [u8; 32],
    next: Value,
    code: Zeroizing<String>,
    labels: Vec<Label>,
}

impl Plan {
    pub fn begin(before: Inventory, change: Change, session: &str) -> Result<Self> {
        let count = before.labels.len();
        if protected(session) == (change == Change::Enable) {
            return Err(changed());
        }
        let retained = match change {
            Change::Enable | Change::Recover | Change::Disable => vec![],
            Change::Add if count == 1 => vec![0],
            Change::Replace(i) if i < count => (0..count).filter(|n| *n != i).collect(),
            Change::Remove(i) if count == 2 && i < count => vec![1 - i],
            Change::Rotate if count > 0 => (0..count).collect(),
            _ => return Err(changed()),
        };
        let mut next = Value::Null;
        let mut labels = vec![];
        let mut code = Zeroizing::new(String::new());
        let mut salt = random()?;
        let step = if change == Change::Add {
            next = before.live.clone();
            labels = before.labels.clone();
            code.push_str(factor(session)?);
            salt = Registration::from_json(&next)?.salt;
            Step::Enroll
        } else if change == Change::Disable {
            Step::Review
        } else if let Some(&first) = retained.first() {
            Step::Retain(first)
        } else {
            Step::Enroll
        };
        Ok(Self {
            before,
            change,
            retained,
            step,
            salt,
            next,
            code,
            labels,
        })
    }
    fn required(&self) -> Option<usize> {
        self.retained.first().copied()
    }
    pub fn accepts_recovery(&self) -> bool {
        matches!(self.change, Change::Disable | Change::Recover | Change::Add)
            || matches!(self.change, Change::Replace(_)) && self.retained.is_empty()
    }
    pub fn change(&self) -> Change {
        self.change
    }
    pub fn step(&self) -> Step {
        self.step
    }
    pub fn check(&self, current: &Inventory) -> Result<()> {
        if self.before.original != current.original
            || self.before.pending != current.pending
            || self.before.live != current.live
        {
            return Err(changed());
        }
        Ok(())
    }
    pub fn verify(&self, pass: &str, method: Verification<'_>) -> Result<Passphrase> {
        if matches!(self.change, Change::Recover | Change::Enable) {
            return Err(invalid());
        }
        Ok(self.before.verify(pass, method, self.required())?.0)
    }
    fn append(&mut self, credential: Vec<u8>, secret: &[u8; 32], label: Label) -> Result<()> {
        if self.labels.is_empty() {
            self.next = Registration {
                credential,
                salt: self.salt,
            }
            .public();
            self.code = encode(secret);
        } else {
            let primary = Registration::from_json(&self.next)?;
            if self.labels.len() != 1 || primary.credential == credential {
                return Err(invalid());
            }
            self.next[BACKUP] = backup::wrap(&primary, &credential, secret, &self.code)?;
        }
        self.labels.push(label);
        Ok(())
    }
    /// Use a fresh salt even for a retained credential. A previous recovery
    /// code must never serve as the wrapping key for a new generation.
    pub fn retain(&mut self, method: Verification<'_>, session: &str) -> Result<()> {
        let Step::Retain(i) = self.step else {
            return Err(invalid());
        };
        if !self.labels.is_empty() {
            let (_, pass) = session.split_once(':').ok_or_else(invalid)?;
            if self.before.verify(pass, method, Some(i))?.0.expose() != session {
                return Err(invalid());
            }
        }
        let credential = self.before.credential(i)?;
        let (_, secret) = fido_device::derive_one_of(method, &credential, None, &self.salt)
            .map_err(storage_error)?;
        self.accept_retained(i, &secret, session)
    }
    fn accept_retained(&mut self, i: usize, secret: &[u8; 32], session: &str) -> Result<()> {
        if self.step != Step::Retain(i) || *encode(secret) == factor(session)? {
            return Err(invalid());
        }
        self.append(
            self.before.credential(i)?,
            secret,
            self.before.labels[i].clone(),
        )?;
        self.step = if let Some(&next) = self.retained.get(self.labels.len()) {
            Step::Retain(next)
        } else if matches!(self.change, Change::Replace(_)) {
            Step::Enroll
        } else {
            Step::Confirm
        };
        Ok(())
    }
    pub fn enroll(&mut self, method: Verification<'_>, raw: &str, date: &str) -> Result<()> {
        if self.step != Step::Enroll {
            return Err(invalid());
        }
        let label = Label {
            name: name(raw, self.before.labels.iter().map(|l| l.name.clone()))?,
            date: date.to_owned(),
        };
        let mut exclude = (0..self.before.labels.len())
            .map(|i| self.before.credential(i))
            .collect::<Result<Vec<_>>>()?;
        if self.required() == Some(1) {
            exclude.swap(0, 1);
        }
        let refs = exclude.iter().map(Vec::as_slice).collect::<Vec<_>>();
        let (credential, secret) =
            fido_device::enroll_excluding(method, &refs, &self.salt).map_err(storage_error)?;
        self.accept_enrolled(credential, &secret, label)
    }
    fn accept_enrolled(
        &mut self,
        credential: Vec<u8>,
        secret: &[u8; 32],
        label: Label,
    ) -> Result<()> {
        if self.step != Step::Enroll {
            return Err(invalid());
        }
        self.append(credential, secret, label)?;
        self.step = Step::Test;
        Ok(())
    }
    pub fn test(&mut self, method: Verification<'_>) -> Result<()> {
        self.test_with(|a, b, salt| {
            fido_device::derive_one_of(method, a, b, salt).map_err(storage_error)
        })
    }
    fn test_with(
        &mut self,
        derive: impl FnOnce(&[u8], Option<&[u8]>, &[u8; 32]) -> Result<(Slot, Zeroizing<[u8; 32]>)>,
    ) -> Result<()> {
        if self.step != Step::Test {
            return Err(invalid());
        }
        let mut slot = 0;
        let key = backup::unlock_with(&self.next, "verification", |a, b, salt| {
            let (selected, secret) = derive(a, b, salt)?;
            slot = usize::from(selected == Slot::Backup);
            Ok((selected, secret))
        })?;
        if slot + 1 != self.labels.len() || factor(key.expose())? != self.code.as_str() {
            return Err(invalid());
        }
        self.step = if self.change == Change::Add {
            Step::Review
        } else {
            Step::Confirm
        };
        Ok(())
    }
    pub fn recovery_code(&self) -> Option<&str> {
        (self.step == Step::Confirm).then_some(self.code.as_str())
    }
    pub fn confirm(&mut self, code: &str) -> Result<()> {
        if self.step != Step::Confirm || !valid(code) || self.code.as_str() != code {
            return Err(invalid());
        }
        self.step = Step::Review;
        Ok(())
    }
    pub fn next_key(&self, session: &str) -> Result<Passphrase> {
        if self.step != Step::Review || self.change == Change::Disable {
            return Err(invalid());
        }
        let pass = if protected(session) {
            session.split_once(':').ok_or_else(invalid)?.1
        } else {
            session
        };
        let key = recovery(pass, &self.code)?;
        if (key.expose() == session) != (self.change == Change::Add) {
            return Err(invalid());
        }
        Ok(key)
    }
    pub fn commit(self, root: &Path, current: &str, next: &str) -> Result<()> {
        self.commit_under(
            &OwnerNamespace::system().map_err(storage_error)?,
            root,
            current,
            next,
            Some(OwnerKind::Desktop),
        )
    }
    fn commit_under(
        mut self,
        ns: &OwnerNamespace,
        root: &Path,
        current: &str,
        next: &str,
        owner: Option<OwnerKind>,
    ) -> Result<()> {
        if self.step != Step::Review {
            return Err(invalid());
        }
        let file = settings(root).map_err(storage_error)?;
        let public = if self.change == Change::Disable {
            if protected(next) || next.is_empty() {
                return Err(invalid());
            }
            None
        } else {
            if self.next_key(current)?.expose() != next {
                return Err(invalid());
            }
            seal(&mut self.next, &self.code, &self.labels)?;
            Some(&self.next)
        };
        if self.change == Change::Add {
            return self
                .before
                .replace(&file, public, false)
                .map_err(storage_error);
        }
        encryption::rekey_with_metadata(
            ns,
            root,
            current,
            next,
            owner,
            || {
                policy::invalidate(ns, root)?;
                self.before.replace(&file, public, true)
            },
            || {
                layout::mutate_settings(&file, |map| {
                    if map.contains_key(SETTING)
                        || map.get(PENDING) != self.before.staged(public).as_ref()
                    {
                        return Err(conflict());
                    }
                    map.remove(PENDING);
                    if let Some(v) = public {
                        map.insert(SETTING.into(), v.clone());
                    }
                    Ok(())
                })
            },
        )
        .map_err(storage_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_store::{verify_passphrase, Book};

    const PASS: &str = "demo books: test only";
    fn begin(root: &Path, change: Change, current: &str) -> Plan {
        Plan::begin(Inventory::load(root, current).unwrap(), change, current).unwrap()
    }
    fn device(plan: &mut Plan, id: u8, secret: u8) {
        plan.accept_enrolled(
            vec![id; 96],
            &[secret; 32],
            Label {
                name: format!("Key {id}"),
                date: "2026-01-02".into(),
            },
        )
        .unwrap();
        assert_eq!(plan.step(), Step::Test);
        assert!(plan.next_key(PASS).is_err());
        assert!(plan
            .test_with(|_, _, _| Ok((Slot::Primary, Zeroizing::new([99; 32]))))
            .is_err());
        if plan.labels.len() == 2 {
            assert!(plan
                .test_with(|_, _, _| Ok((Slot::Backup, Zeroizing::new([99; 32]))))
                .is_err());
        }
        let salt = plan.salt;
        plan.test_with(|primary, backup, actual| {
            assert_eq!(actual, &salt);
            assert_eq!(backup.unwrap_or(primary), [id; 96]);
            Ok((
                if backup.is_some() {
                    Slot::Backup
                } else {
                    Slot::Primary
                },
                Zeroizing::new([secret; 32]),
            ))
        })
        .unwrap();
    }
    fn finish(mut plan: Plan, ns: &OwnerNamespace, root: &Path, current: &str) -> Passphrase {
        if plan.change != Change::Add {
            assert_eq!(plan.step(), Step::Confirm);
            assert!(plan.confirm(&encode(&[99; 32])).is_err());
            assert!(plan.next_key(current).is_err());
            let saved = plan.recovery_code().unwrap().to_owned();
            plan.confirm(&saved).unwrap();
            assert!(plan.recovery_code().is_none());
        }
        let next = plan.next_key(current).unwrap();
        plan.commit_under(ns, root, current, next.expose(), None)
            .unwrap();
        assert!(verify_passphrase(root, next.expose()).unwrap());
        if next.expose() != current {
            assert!(!verify_passphrase(root, current).unwrap());
        }
        assert!(!verify_passphrase(root, PASS).unwrap());
        next
    }
    fn unlock(value: &Value, slot: Slot, secret: u8) -> Passphrase {
        backup::unlock_with(value, PASS, |_, _, _| {
            Ok((slot, Zeroizing::new([secret; 32])))
        })
        .unwrap()
    }

    #[test]
    fn replace_at_capacity_then_remove_either_device_rotates_the_database() {
        for outgoing in [0, 1] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("data");
            let ns = OwnerNamespace::isolated(tmp.path().join("owner"));
            drop(Book::create(&root, Some(PASS)).unwrap());
            let mut first = begin(&root, Change::Enable, PASS);
            device(&mut first, 1, 11);
            let current = finish(first, &ns, &root, PASS);
            let old = current.expose();
            assert!(
                Plan::begin(Inventory::load(&root, old).unwrap(), Change::Remove(0), old).is_err()
            );
            let mut add = begin(&root, Change::Add, old);
            assert!(add.accepts_recovery());
            device(&mut add, 2, 12);
            assert_eq!(finish(add, &ns, &root, old).expose(), old);
            let pair = Inventory::load(&root, old).unwrap();
            for (slot, secret) in [(Slot::Primary, 11), (Slot::Backup, 12)] {
                assert_eq!(unlock(&pair.live, slot, secret).expose(), old);
            }
            assert!(Plan::begin(Inventory::load(&root, old).unwrap(), Change::Add, old).is_err());
            let copy = tmp.path().join("copy");
            std::fs::create_dir(&copy).unwrap();
            encryption::backup_encrypted(
                &root.join("kassiber.sqlite3"),
                &copy.join("kassiber.sqlite3"),
                old,
            )
            .unwrap();
            let mut replace = begin(&root, Change::Replace(outgoing), old);
            assert!(!replace.accepts_recovery());
            assert_eq!(replace.required(), Some(1 - outgoing));
            assert_ne!(
                replace.salt,
                Registration::from_json(&pair.live).unwrap().salt
            );
            assert!(replace.accept_retained(outgoing, &[13; 32], old).is_err());
            assert!(replace
                .accept_retained(1 - outgoing, &[11; 32], old)
                .is_err());
            replace
                .accept_retained(1 - outgoing, &[13; 32], old)
                .unwrap();
            device(&mut replace, 3, 14);
            assert!(verify_passphrase(&root, old).unwrap());
            let rotated = finish(replace, &ns, &root, old);
            let current = rotated.expose();
            assert!(verify_passphrase(&copy, old).unwrap());
            assert!(!verify_passphrase(&copy, current).unwrap());
            for (slot, secret) in [(Slot::Primary, 11), (Slot::Backup, 12)] {
                assert!(
                    !verify_passphrase(&root, unlock(&pair.live, slot, secret).expose()).unwrap()
                );
            }
            let published = Inventory::load(&root, current).unwrap();
            assert_eq!(
                published.credential(0).unwrap(),
                pair.credential(1 - outgoing).unwrap()
            );
            assert_eq!(published.credential(1).unwrap(), [3; 96]);
            for (slot, secret) in [(Slot::Primary, 13), (Slot::Backup, 14)] {
                assert_eq!(unlock(&published.live, slot, secret).expose(), current);
            }
            let mut rotate = begin(&root, Change::Rotate, current);
            rotate.accept_retained(0, &[15; 32], current).unwrap();
            assert_eq!(rotate.step(), Step::Retain(1));
            assert!(rotate.recovery_code().is_none());
            rotate.accept_retained(1, &[16; 32], current).unwrap();
            let updated = finish(rotate, &ns, &root, current);
            let current = updated.expose();
            let mut remove = begin(&root, Change::Remove(outgoing), current);
            assert!(!remove.accepts_recovery());
            remove
                .accept_retained(1 - outgoing, &[17; 32], current)
                .unwrap();
            let single = finish(remove, &ns, &root, current);
            assert!(!has_backup(&root));
            let mut recover = begin(&root, Change::Recover, single.expose());
            assert!(recover.accepts_recovery());
            device(&mut recover, 4, 18);
            let final_key = finish(recover, &ns, &root, single.expose());
            let disable = begin(&root, Change::Disable, final_key.expose());
            disable
                .commit_under(
                    &ns,
                    &root,
                    final_key.expose(),
                    "different test passphrase",
                    None,
                )
                .unwrap();
            assert!(!configured(&root));
            assert!(verify_passphrase(&root, "different test passphrase").unwrap());
            assert!(!verify_passphrase(&root, final_key.expose()).unwrap());
        }
    }

    #[test]
    fn interrupted_rotation_selects_the_matching_registration_and_rejects_stale_approval() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let file = settings(root).unwrap();
        let old = recovery(PASS, &encode(&[7; 32])).unwrap();
        let new = recovery(PASS, &encode(&[8; 32])).unwrap();
        let legacy = Registration {
            credential: vec![4; 96],
            salt: [5; 32],
        }
        .public();
        layout::mutate_settings(&file, |map| {
            map.insert(SETTING.into(), legacy.clone());
            Ok(())
        })
        .unwrap();
        let mut next = Registration {
            credential: vec![5; 96],
            salt: [6; 32],
        }
        .public();
        seal(
            &mut next,
            &encode(&[8; 32]),
            &[Label {
                name: "Replacement".into(),
                date: "2026-01-02".into(),
            }],
        )
        .unwrap();
        let stale = begin(root, Change::Rotate, old.expose());
        stale.before.replace(&file, Some(&next), true).unwrap();
        assert!(rotating(root));
        let before = Inventory::load(root, old.expose()).unwrap();
        let after = Inventory::load(root, new.expose()).unwrap();
        assert_eq!(before.live, legacy);
        assert_eq!(after.live, next);
        assert!(stale.check(&after).is_err());
        assert!(stale.before.replace(&file, None, false).is_err());
        after.rename(root, new.expose(), 0, "Travel").unwrap();
        assert!(!pending(root));
        let renamed = Inventory::load(root, new.expose()).unwrap();
        assert_eq!(renamed.labels[0].name, "Travel");
        assert_eq!(renamed.labels[0].date, "2026-01-02");
        for bad in [
            "",
            "\u{202e}reversed",
            "Key\nname",
            &"A".repeat(33),
            " TRAVEL ",
        ] {
            assert!(name(bad, ["Travel".into()].into_iter()).is_err());
        }
        let data = std::fs::read_to_string(&file).unwrap();
        assert!(
            !data.contains("Travel")
                && !data.contains("2026-01-02")
                && !data.contains(PASS)
                && !data.contains(&*encode(&[8; 32]))
        );
        let mut edited = renamed.live;
        edited["credential"][0] = json!(45);
        assert!(labels(&edited, &encode(&[8; 32])).is_err());
    }
}

// Existing format and recovery tests inject public registration fixtures,
// using the same snapshot checks and database writes as the real manager.
#[cfg(test)]
pub(super) mod fixtures {
    use super::*;
    pub(crate) fn rotate(
        ns: &OwnerNamespace,
        root: &Path,
        current: &str,
        next: &str,
        add: Option<&Registration>,
        owner: Option<OwnerKind>,
    ) -> Result<()> {
        let change = if add.is_some() {
            Change::Enable
        } else {
            Change::Disable
        };
        let mut plan = Plan::begin(Inventory::load(root, current)?, change, current)?;
        if let Some(reg) = add {
            plan.salt = reg.salt;
            plan.next = reg.public();
            plan.labels.push(Label::default());
            plan.code.push_str(factor(next)?);
            plan.step = Step::Confirm;
            plan.confirm(factor(next)?)?;
        }
        plan.commit_under(ns, root, current, next, owner)
    }
    fn set(file: &Path, reg: Option<&Registration>, staging: bool) -> kassiber_paths::Result<()> {
        let map = kassiber_paths::load_settings(file)?;
        let original = map.get(SETTING).cloned();
        let pending = map.get(PENDING).cloned();
        let live = original
            .as_ref()
            .or(pending.as_ref())
            .cloned()
            .unwrap_or(Value::Null);
        let inventory = Inventory {
            original,
            pending,
            live,
            labels: vec![],
        };
        inventory.replace(file, reg.map(Registration::public).as_ref(), staging)
    }
    pub(crate) fn stage(file: &Path, reg: Option<&Registration>) -> kassiber_paths::Result<()> {
        set(file, reg, true)
    }
    pub(crate) fn publish(file: &Path, reg: Option<&Registration>) -> kassiber_paths::Result<()> {
        set(file, reg, false)
    }
    pub(crate) fn add_with(
        root: &Path,
        current: &str,
        enroll: impl FnOnce(&Registration) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>)>,
    ) -> Result<()> {
        let inventory = Inventory::load(root, current)?;
        if inventory.pending.is_some() {
            return Err(changed());
        }
        let mut plan = Plan::begin(inventory, Change::Add, current)?;
        let (credential, secret) = enroll(&Registration::from_json(&plan.before.live)?)?;
        plan.accept_enrolled(credential, &secret, Label::default())?;
        plan.test_with(|_, _, _| Ok((Slot::Backup, secret)))?;
        plan.commit_under(
            &OwnerNamespace::isolated(root.join("owners")),
            root,
            current,
            current,
            None,
        )
    }
}
