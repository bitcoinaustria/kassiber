//! Explicit one-time transfer from the former per-device store. Never create
//! a file here. Keep the original unless the book acknowledges the entire log.
use super::*;
use crate::persist::file;
use std::{fs, path::PathBuf};

fn path(_state: &State, account: &str) -> Option<PathBuf> {
    if !id(account) {
        return None;
    }
    #[cfg(test)]
    if let Some(dir) = &_state.fixture {
        return Some(dir.join(account));
    }
    crate::persist::legacy_wallet_history_path(account)
}

pub(super) fn read(s: &State, account: &str) -> Option<Log> {
    let p = path(s, account)?;
    if !fs::symlink_metadata(&p).ok()?.is_file() {
        return None;
    }
    let log: Log = serde_json::from_value(file::read(&p)?).ok()?;
    (log.valid(account) && log.imported == 0).then_some(log)
}

pub(super) fn migrate(a: &mut App) {
    let s = &a.wallets.detail.local;
    if bound(a).is_none() || s.log.is_some() {
        return;
    }
    let Some(source) = s.legacy.clone() else {
        return;
    };
    if read(s, &s.account).as_ref() != Some(&source) {
        failed(a);
        return;
    }
    send(
        a,
        Edit::Import(source.clone()),
        Purpose::Import(Box::new(source)),
    );
}

fn remove_original(s: &State, source: &Log) -> Option<()> {
    let p = path(s, &source.account)?;
    // Every legacy writer takes this same lock. Do not recreate it.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(p.parent()?.join(".wallet-checks.lock"))
        .ok()?;
    lock.try_lock().ok()?;
    if &read(s, &source.account)? != source {
        return None;
    }
    fs::remove_file(p).ok()
}

pub(super) fn finish(a: &mut App, source: Log) {
    let s = &a.wallets.detail.local;
    let Some(log) = &s.log else { return };
    let mut expected = source.clone();
    expected.imported = source.events.len();
    let time = log.events.last().map_or(0, |e| e.utc);
    if expected.observe(&s.policy, time).is_none() || &expected != log {
        failed(a);
        return;
    }
    if remove_original(s, &source).is_none() {
        a.toast(ToastTone::Warning, &label("legacyKept"), None, None);
    }
}
