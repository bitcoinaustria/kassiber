//! Reading a public account key from a connected hardware wallet, in front of
//! the import review. The device supplies a key; the review checks it like any
//! other export, and only its Save adds a wallet.
//! The transports live in `wallets::usb`, shared with setup and payments.
mod account;
mod view;

pub(super) use view::{found, panel, search_button};

use super::super::usb::{
    Action, Device, Job, Output, Problem,
    search::{self, Found},
};
use super::{Step, public, scanner, st, stm, submitting};
use crate::{
    app::{App, Reply, Ticket},
    i18n::tr,
};
use account::Account;
use rune::{TextEdit, Tx};
use serde_json::{Value, json};
use std::{sync::mpsc, time::Duration};

pub const TAG: &str = "wallets.add.usb";

pub struct State {
    search: Search,
    read: Read,
    script: String,
    account: TextEdit,
    editing: bool,
    error: Option<String>,
    /// A result that is not an error: a cancelled read.
    note: Option<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            search: Search::Idle,
            read: Read::Idle,
            script: "p2wpkh".into(),
            account: TextEdit::new("0"),
            editing: false,
            error: None,
            note: None,
        }
    }
}

enum Search {
    Idle,
    Running(mpsc::Receiver<Vec<Found>>),
    Done(Vec<Found>),
}

/// The book and form a read belongs to.
#[derive(PartialEq)]
struct Bound {
    model: Device,
    scope: Value,
    generation: u64,
    form: u64,
}

enum Read {
    Idle,
    /// Waiting for the book's network, which decides the account path.
    Network(Ticket, Bound),
    Device(Job, Account, Bound),
}

/// The device of the open import form.
pub(super) fn model(a: &App) -> Option<Device> {
    public::available(a)
        .then(|| st(a).import.brand.and_then(Device::of))
        .flatten()
}

pub(super) fn busy(a: &App) -> bool {
    !matches!(st(a).usb.read, Read::Idle)
}

/// The BitBox02 code to compare with the device.
pub(super) fn pairing(a: &App) -> Option<&str> {
    match &st(a).usb.read {
        Read::Device(job, ..) => job.code.as_deref(),
        _ => None,
    }
}

fn bound(a: &App) -> Option<Bound> {
    Some(Bound {
        model: model(a)?,
        scope: a.expected_scope(),
        generation: a.book_generation,
        form: st(a).form_gen,
    })
}

fn ready(a: &App) -> bool {
    let s = &st(a).usb;
    model(a).is_some()
        && !busy(a)
        && public::editable(a)
        && st(a).import.accounts.is_empty()
        && Account::new(&s.script, "main", &s.account.text).is_some()
}

/// Asks for the book's network, then reads the account.
fn start(a: &mut App) {
    if !ready(a) {
        return;
    }
    let Some(bound) = bound(a) else { return };
    public::reset(a);
    stm(a).form.wallet_material = TextEdit::default();
    let ticket = a.send_ticket("ui.networks.binding", json!({}), TAG);
    let s = &mut stm(a).usb;
    s.error = None;
    s.note = None;
    s.read = Read::Network(ticket, bound);
}

pub(super) fn answer(a: &mut App, r: &Reply) {
    if !matches!(&st(a).usb.read, Read::Network(ticket, _) if ticket.answers(a)) {
        return;
    }
    let Read::Network(_, was) = std::mem::replace(&mut stm(a).usb.read, Read::Idle) else {
        return;
    };
    if bound(a).as_ref() != Some(&was) {
        return;
    }
    // The import review reads an unbound book as mainnet too.
    let environment = match (&r.error, r.data["state"].as_str()) {
        (None, Some("unbound")) => Some("main"),
        (None, Some("bound")) => r.data["environment"].as_str(),
        _ => None,
    };
    let s = &mut stm(a).usb;
    match environment.and_then(|e| Account::new(&s.script, e, &s.account.text)) {
        Some(account) => {
            let action = Action::Read(vec![account.path()]);
            let job = Job::start(was.model, account.network(), action);
            s.read = Read::Device(job, account, was);
        }
        None => s.error = Some(Problem::Network.text(was.model)),
    }
}

/// Back, Escape and Cancel stop the read and keep the form. The device itself
/// may still show its request.
pub(super) fn cancel(a: &mut App) -> bool {
    let s = &mut stm(a).usb;
    match std::mem::replace(&mut s.read, Read::Idle) {
        Read::Idle => return false,
        Read::Network(..) => {}
        Read::Device(job, ..) => {
            s.note = Some(tr(
                "connections:usb.cancelled",
                &[("device", job.model.label())],
            ));
        }
    }
    true
}

fn searchable(a: &App) -> bool {
    a.ov.add_open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && !submitting(a)
        && st(a).step == Step::Source
        && st(a).hardware
}

fn find(a: &mut App) {
    if !searchable(a) || matches!(st(a).usb.search, Search::Running(_)) {
        return;
    }
    let (send, rx) = mpsc::channel();
    stm(a).usb.search = Search::Running(rx);
    std::thread::spawn(move || {
        let _ = send.send(search::devices());
    });
}

/// Whether the last search lists this catalog device above the grid.
pub(super) fn listed(a: &App, source: &str) -> bool {
    matches!(&st(a).usb.search, Search::Done(found) if found.iter().any(|f| f.model.source() == source))
}

/// The catalog dialog's height in rem: found devices move from the grid into
/// rows of their own above it.
pub(super) fn catalog_height(a: &App, columns: usize) -> f32 {
    const MODELS: usize = 7;
    let (rows, moved) = match &st(a).usb.search {
        Search::Done(found) => (found.len().max(1), found.len()),
        _ => (0, 0),
    };
    let grid = (MODELS - moved).div_ceil(columns);
    // The heading and search, the devices, and the row for other signers.
    20.9 + 5.7 * grid as f32 + 4.7 * rows as f32
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if !searchable(a) {
        if !matches!(st(a).usb.search, Search::Idle) {
            stm(a).usb.search = Search::Idle;
            changed = true;
        }
    } else if let Search::Running(rx) = &st(a).usb.search {
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => tx.wake_after(Duration::from_millis(80)),
            result => {
                stm(a).usb.search = Search::Done(result.unwrap_or_default());
                changed = true;
            }
        }
    }
    let was = match &st(a).usb.read {
        Read::Idle => return changed,
        Read::Network(_, b) | Read::Device(_, _, b) => b,
    };
    // Closing, locking, privacy mode, another book or another form end a read.
    if bound(a).as_ref() != Some(was) || scanner::is_open(a) {
        stm(a).usb.read = Read::Idle;
        return true;
    }
    let Read::Device(job, account, _) = &mut stm(a).usb.read else {
        return changed;
    };
    let model = job.model;
    let (news, result) = job.poll(tx);
    let Some(result) = result else {
        return changed || news;
    };
    let result = match result {
        Output::Accounts(fingerprint, keys) if keys.len() == 1 => {
            account.descriptor(fingerprint, keys[0])
        }
        Output::Failed(problem) => Err(problem),
        _ => Err(Problem::Other),
    };
    stm(a).usb.read = Read::Idle;
    match result {
        Ok(descriptor) => public::from_device(a, descriptor),
        Err(problem) => stm(a).usb.error = Some(problem.read_text(model)),
    }
    true
}

#[cfg(feature = "tooling")]
pub(super) fn scene_found(a: &mut App) {
    use search::State as Now;
    let found = |model, state| Found {
        model,
        count: 1,
        state,
    };
    stm(a).usb.search = Search::Done(vec![
        found(Device::Coldcard, Now::Connected),
        found(Device::Ledger, Now::App),
        found(Device::Trezor, Now::Locked),
    ]);
}

#[cfg(feature = "tooling")]
pub(super) fn scene_wait(a: &mut App) {
    if let Some(bound) = bound(a)
        && let Some(account) = Account::new("p2wpkh", "main", "0")
    {
        // The preview's device never answers.
        let job = Job::scene(bound.model, Some("WXYZ ABCD\nEFGH IJKL".into()));
        stm(a).usb.read = Read::Device(job, account, bound);
    }
}

#[cfg(all(test, feature = "tooling"))]
mod tests;
