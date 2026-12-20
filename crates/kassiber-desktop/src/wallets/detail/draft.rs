//! Every export, signing round and final send revalidates the original review.
mod accelerate;
mod batch;
pub(crate) use accelerate::open as accelerate_transaction;
mod coins;
mod comparison;
mod compose;
mod diagram;
pub(in crate::wallets) mod exchange;
mod fees;
mod fiat;
mod intent;
mod invoice;
pub(super) mod mempool;
mod message;
pub(super) mod organize;
mod own;
mod page;
mod peer;
pub(super) use peer::scene_peer;
mod quote;
pub(in crate::wallets) use page::{payment_active, payment_page};
pub(in crate::wallets) use receive::{receive_active, receive_page};
pub(super) mod queue;
mod receive;
mod safety;
mod slider;
mod transaction_hex;
use super::{files, ui};
pub(super) use super::{sats, write_new};
use crate::app::{App, Reply, Ticket, ToastTone};
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::wallets::airgap;
use crate::wallets::{pro, usb};
use exchange::{Destination, Format};
use rune::{El, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The transaction graph can reveal a destination outside the current page.
/// This only changes the local view, never selection or transaction data.
pub(crate) fn reveal_output(a: &mut App, index: usize) {
    if !payment_scope(a) || !payment_active(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.fiat.is_some() || f.batch.importing() {
        return;
    }
    if let Some(row) = f.payment.payees.get(index) {
        f.batch.focus(index, row.id);
    }
}

/// Navigate the exact input shown in the current graph. The review and the
/// selection have the same ordering. Reject an old frame after any edit.
pub(crate) fn reveal_input(a: &mut App, index: usize) -> Option<String> {
    if !payment_active(a) {
        return None;
    }
    let d = &mut a.wallets.detail;
    let f = d.draft.as_mut()?;
    if f.fiat.is_some() || f.batch.importing() || !f.graph_expanded() {
        return None;
    }
    let review = f
        .review
        .as_ref()
        .or_else(|| quote::current(f, &d.wallet)?.view.as_ref().map(|(r, _)| r))?;
    if index >= f.selected.len() || !same_inputs(f, review) {
        return None;
    }
    if f.review.is_some() || f.payment.bump.is_some() {
        f.details = true;
        f.review_page = index / coins::PER_PAGE;
        Some(format!("wd-review-coin-{index}"))
    } else {
        f.options_open = true;
        f.show_auto_inputs = f.automatic.is_some();
        f.choosing = false;
        f.page = index / coins::PER_PAGE;
        Some(format!("wd-selected-{index}"))
    }
}

pub(super) const TAG: &str = "wallets.detail.draft";
// Delivery is ordered within each tag. A slow fee server must not hold up
// the other estimate, local coin selection, a review or a signing round.
pub(super) const RATE_TAG: &str = "wallets.detail.fees";
pub(super) const POOL_TAG: &str = "wallets.detail.mempool";
const KIND: &str = "ui.wallets.draft";

#[derive(Default)]
pub(super) struct Form {
    serial: u64,
    pub(super) saved: Option<files::Receipt>,
    selected: std::collections::BTreeMap<String, u64>,
    source: Option<Value>,
    message: Option<message::State>,
    address_export: Option<Box<super::addresses::export::Prepared>>,
    choosing: bool,
    replacement: Option<Value>,
    before_max: Option<&'static str>,
    automatic: Option<&'static str>,
    show_auto_inputs: bool,
    fee_open: bool,
    unit_menu: Option<u64>,
    pool_open: bool,
    options_open: bool,
    own: own::State,
    page: usize,
    review_page: usize,
    payment: intent::Payment,
    graph: Option<crate::txdetail::graph::Proposal>,
    quote: quote::Quote,
    quote_serial: u64,
    pending_large_fee: Option<u64>,
    fees: fees::Estimates,
    fiat: Option<fiat::Editor>,
    batch: batch::State,
    pending: Option<Ticket>,
    review: Option<Value>,
    // Keep an exact baseline only while the saved transaction is open.
    // Equal signature counts do not imply the same keys signed.
    resumed_signers: Value,
    saved_revision: Value,
    destination: Option<Destination>,
    exporting: bool,
    peer: Option<peer::Panel>,
    more_formats: bool,
    clear_restriction: bool,
    transaction_hex: Option<transaction_hex::Preview>,
    copy_pending: Option<zeroize::Zeroizing<String>>,
    details: bool,
    graph_open: Option<bool>,
    qr: Option<exchange::Frames>,
    scan: Option<airgap::Scan>,
    scan_recipient: Option<u64>,
    opening: bool,
    privacy: Value,
    privacy_pending: Option<Ticket>,
    privacy_failed: bool,
    hints_open: bool,
    target: Option<String>,
    device: Option<usb::Device>,
    usb: Option<usb::Job>,
    slider: slider::State,
    receiving: bool,
    receive: receive::State,
    signing: bool,
    leaving: Option<Leave>,
    sending: bool,
    outcome: Option<bool>,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Leave {
    Close,
    Edit,
}

impl Form {
    fn graph_expanded(&self) -> bool {
        self.graph_open
            .unwrap_or_else(|| self.payment.bump.is_none() && self.step() == 1)
    }

    fn step(&self) -> usize {
        match &self.review {
            None => 0,
            Some(_) if !self.signing => 1,
            Some(r) if r["confirmation"].is_string() => 3,
            Some(_) => 2,
        }
    }
}

fn begin_signing(a: &mut App) {
    if !a.locked
        && !a.prefs.hide_sensitive()
        && a.wallets.detail.generation == a.book_generation
        && let Some(f) = &mut a.wallets.detail.draft
        && f.step() == 1
        && !f.receiving
        && f.pending.is_none()
        && f.usb.is_none()
    {
        f.signing = true;
        if let Some(partial) = f
            .review
            .as_mut()
            .and_then(|view| view.as_object_mut()?.remove("sync_partial"))
            .and_then(|v| exchange::bytes(&v))
        {
            request(a, Action::Import(partial));
        }
    }
}

fn edit(a: &mut App) {
    let d = &mut a.wallets.detail;
    if let Some(f) = &mut d.draft
        && f.pending.is_none()
        && f.usb.is_none()
        && f.outcome.is_none()
    {
        // Invalidate any outstanding native picker even if an identical review is rebuilt.
        d.dialogs += 1;
        f.serial = d.dialogs;
        f.saved = None;
        f.slider = slider::State::default();
        f.review = None;
        f.privacy = Value::Null;
        f.privacy_pending = None;
        f.privacy_failed = false;
        f.hints_open = false;
        f.graph = None;
        f.graph_open = None;
        f.quote = quote::Quote::default();
        f.exporting = false;
        f.transaction_hex = None;
        f.copy_pending = None;
        f.qr = None;
        f.target = None;
        f.details = false;
        f.review_page = 0;
        f.leaving = None;
        f.signing = false;
        f.error = None;
    }
}

fn read_psbt(path: &Path) -> Option<Vec<u8>> {
    exchange::decode(airgap::read(path, airgap::Purpose::Payment)?)
}

pub(super) fn available(inv: &Value) -> bool {
    let wallet = &inv["wallet"];
    wallet["kind"] == "descriptor"
        && wallet["backend"]["kind"] == "electrum"
        && wallet["chain"] == "bitcoin"
        && matches!(
            wallet["network"].as_str(),
            Some("main" | "signet" | "regtest" | "testnet4" | "test")
        )
        && inv["freshness"]["status"] == "current"
}

pub(super) fn inspect(a: &mut App, location: Value) {
    if !a.prefs.experimental_pro || !super::signers::visible(a) || a.wallets.detail.draft.is_some()
    {
        return;
    }
    let args = json!({"wallet":a.wallets.detail.wallet,"inspect":location});
    let ticket = a.send_ticket(pro::POLICY, args, TAG);
    a.wallets.detail.dialogs += 1;
    a.wallets.detail.draft = Some(Form {
        serial: a.wallets.detail.dialogs,
        receiving: true,
        pending: Some(ticket),
        receive: receive::State {
            location: Some(location),
            ..Default::default()
        },
        ..Default::default()
    });
}

pub(super) fn sign_export(a: &mut App, file: super::addresses::export::Prepared) {
    if a.wallets.detail.draft.is_some() {
        return;
    }
    inspect(a, file.location.clone());
    if let Some(f) = &mut a.wallets.detail.draft {
        f.address_export = Some(Box::new(file));
    }
}

pub(super) fn signed_message(message: &str, address: &str, proof: &str) -> String {
    format!(
        "-----BEGIN BITCOIN SIGNED MESSAGE-----\n{message}\n-----BEGIN BITCOIN SIGNATURE-----\n{address}\n{proof}\n-----END BITCOIN SIGNATURE-----\n"
    )
}

pub(super) fn verified_export(a: &App) -> Option<(&super::addresses::export::Prepared, &str)> {
    let f = a.wallets.detail.draft.as_ref()?;
    let file = f.address_export.as_deref()?;
    let m = f.message.as_ref()?;
    if m.reviewed.as_ref() != Some(&file.message)
        || f.receive.location.as_ref() != Some(&file.location)
    {
        return None;
    }
    Some((file, m.verified.as_deref()?))
}

pub(super) fn start_receive(a: &mut App) {
    if !a.prefs.experimental_pro
        || a.locked
        || a.prefs.hide_sensitive()
        || a.wallets.detail.generation != a.book_generation
        || a.wallets.detail.queue.pending.is_some()
        || a.wallets.detail.draft.is_some()
    {
        return;
    }
    // Receive leaves coin control. Only Send selected may consume those inputs.
    a.wallets.detail.selected.clear();
    a.wallets.detail.dialogs += 1;
    let args = json!({"wallet":a.wallets.detail.wallet});
    let ticket = a.send_ticket(pro::POLICY, args, TAG);
    a.wallets.detail.draft = Some(Form {
        serial: a.wallets.detail.dialogs,
        receiving: true,
        pending: Some(ticket),
        ..Default::default()
    });
}

pub(super) const MAX_INPUTS: usize = 128;

pub(super) fn start_payment(a: &mut App) {
    if !a.prefs.experimental_pro || super::sync_running(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    if a.locked
        || a.prefs.hide_sensitive()
        || d.generation != a.book_generation
        || d.draft.is_some()
        || d.queue.pending.is_some()
    {
        return;
    }
    // A changed inventory must never turn a selection into a different
    // transaction, including silently dropping one of the chosen inputs.
    if !d.selected.is_empty() {
        if !d.utxos.ready().is_some_and(available)
            || d.selected.len() > MAX_INPUTS
            || d.selected.keys().any(|op| d.queue.blocked(op))
        {
            return;
        }
        if mempool::selected(d) {
            mempool::start(a);
            return;
        }
        if !mempool::confirmed_selection(d) {
            return;
        }
    }
    d.dialogs += 1;
    d.draft = Some(Form {
        serial: d.dialogs,
        choosing: d.selected.is_empty(),
        automatic: d.selected.is_empty().then_some("largest"),
        selected: std::mem::take(&mut d.selected),
        ..Default::default()
    });
}

pub(super) fn send_selected(tk: &Tk) -> El {
    button(
        tk,
        "wd-send-selected",
        Variant::Default,
        Size::Sm,
        Some(&I::ARROW_UP_RIGHT),
        &t("connections:draft.action"),
        true,
    )
    .on_press(start_payment)
}

pub(super) fn has_panel(f: &Form) -> bool {
    (f.peer.is_some()
        || f.receive.zoomed
        || f.receive.checking
        || f.leaving.is_some()
        || f.message.is_some()
        || f.exporting
        || f.target.is_some()
        || f.scan.is_some()
        || f.opening)
        && f.pending.is_none()
        && f.usb.is_none()
}
pub(super) fn back(a: &mut App) {
    if peer::dismiss(a) {
        return;
    }
    if let Some(f) = &mut a.wallets.detail.draft {
        if f.leaving.take().is_some() {
            f.slider = slider::State::default();
            return;
        }
        f.scan = None;
        if f.scan_recipient.take().is_some() {
            return;
        }
        if f.opening {
            f.opening = false;
            f.error = None;
            return;
        }
        if f.receiving {
            if f.address_export.is_some() || f.pending.is_some() || f.usb.is_some() {
                close(a);
                return;
            }
            f.message = None;
            f.saved = None;
            f.receive.zoomed = false;
            let Some(r) = &f.review else {
                return;
            };
            match receive::compare(
                &f.receive.comparison.text,
                r["address"].as_str().unwrap_or_default(),
            ) {
                receive::Comparison::Empty | receive::Comparison::Equal => {
                    f.receive.checking = false
                }
                _ => {
                    close(a);
                    return;
                }
            }
            f.error = None;
            return;
        }
    }
    exchange::back(a);
}
pub(super) fn close(a: &mut App) {
    peer::dismiss(a);
    fiat::dismiss_calendar(a);
    a.wallets.detail.draft = None;
    a.wallets.detail.saved = None;
}

/// Never drop newly collected signatures on a single Back, Edit or Close.
/// A saved proposal can be reopened without losing its existing signatures.
fn leave(a: &mut App, how: Leave) {
    peer::dismiss(a);
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else { return };
    let unsaved = f.review.as_ref().is_some_and(|r| {
        r["signed_by"]
            .as_array()
            .is_some_and(|keys| !keys.is_empty())
            && (f.saved_revision.is_null() || f.resumed_signers != r["signed_by"])
    });
    if unsaved && f.outcome.is_none() && !f.sending {
        f.pending = None;
        f.usb = None;
        f.destination = None;
        f.device = None;
        f.slider = slider::State::default();
        f.leaving = Some(how);
        f.scan = None;
        f.target = None;
        f.qr = None;
        f.exporting = false;
        f.transaction_hex = None;
        f.copy_pending = None;
        f.error = None;
        return;
    }
    match how {
        Leave::Close => close(a),
        Leave::Edit => edit(a),
    }
}

pub(in crate::wallets) fn previous(a: &mut App) {
    if fiat::back(a) || batch::back(a) {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if has_panel(f) {
        back(a);
    } else if f.receiving {
        close(a);
    } else if f.pending.is_some() || f.usb.is_some() || f.outcome.is_some() {
        leave(a, Leave::Close);
    } else if f.step() == 2 {
        f.signing = false;
        f.error = None;
    } else if f.step() == 1
        && f.saved_revision.is_null()
        && f.review.as_ref().is_none_or(|v| v["external"] != true)
    {
        leave(a, Leave::Edit);
    } else {
        leave(a, Leave::Close);
    }
}

enum Action {
    Share,
    Review,
    Privacy,
    Note,
    Queue,
    Save(Destination),
    Sign(usb::Device),
    Import(Vec<u8>),
    Broadcast,
}

pub(super) fn editing(a: &App) -> bool {
    payment_active(a)
        && a.wallets.detail.draft.as_ref().is_some_and(|f| {
            f.review.is_none() && !f.receiving && f.pending.is_none() && f.leaving.is_none()
        })
}

fn payment_scope(a: &App) -> bool {
    let d = &a.wallets.detail;
    a.prefs.experimental_pro
        && !a.locked
        && !a.prefs.hide_sensitive()
        && d.generation == a.book_generation
        && crate::wallets::route_id(a).as_deref() == Some(&d.wallet)
}

fn source_matches(f: &Form, wallet: &str) -> bool {
    f.payment
        .bump
        .as_ref()
        .is_none_or(|b| b.wallet == wallet && b.matches_selection(&f.selected))
        && f.source.as_ref().is_none_or(|source| {
            source["wallet"] == wallet
                && f.selected.iter().all(|(op, value)| {
                    spendable(source).any(|(point, sat)| point == op && sat == *value)
                })
        })
}

fn same_inputs(f: &Form, review: &Value) -> bool {
    if let Some(bump) = &f.payment.bump {
        return bump.matches_review(review, &f.selected);
    }
    if review["external"] == true {
        let Some(old) = &f.review else {
            return false;
        };
        return old["external"] == true
            && old["outpoints"] == review["outpoints"]
            && old["input_values_sat"] == review["input_values_sat"]
            && old["review_id"] == review["review_id"];
    }
    !f.selected.is_empty()
        && review.get("fee_bump").is_none()
        && review["outpoints"] == json!(f.selected.keys().collect::<Vec<_>>())
        && review["input_values_sat"] == json!(f.selected.values().collect::<Vec<_>>())
}

fn request(a: &mut App, action: Action) {
    request_with_fee(a, action, None);
}

fn request_with_fee(a: &mut App, action: Action, confirmed_fee: Option<u64>) {
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    if !payment_scope(a)
        || f.peer.is_some() != matches!(action, Action::Share)
        || f.pending.is_some()
        || f.usb.is_some()
        || f.outcome.is_some()
        || f.leaving.is_some()
    {
        return;
    }
    if f.receiving
        || f.fiat.is_some()
        || f.batch.importing()
        || !source_matches(f, &d.wallet)
        || d.queue.pending.is_some()
    {
        return;
    }
    if matches!(action, Action::Review)
        && (f.scan.is_some()
            || f.own.pending.is_some()
            || f.automatic.is_some()
                && quote::current(f, &d.wallet).is_none_or(|q| q.view.is_none()))
    {
        return;
    }
    let Some(mut args) = f.payment.request(&d.wallet, &f.selected) else {
        return;
    };
    let mut kind = KIND;
    let mut pending_large_fee = None;
    if !matches!(action, Action::Review) {
        if (!f.signing
            && !matches!(
                action,
                Action::Share | Action::Save(_) | Action::Queue | Action::Privacy | Action::Note
            ))
            || f.receiving
            || (f.step() == 3 && matches!(action, Action::Import(_) | Action::Sign(_)))
        {
            return;
        }
        let Some(r) = &f.review else { return };
        let Some(id) = r["review_id"].as_str() else {
            return;
        };
        args["review_id"] = json!(id);
        if r["external"] == true {
            args["external"] = json!(true);
            if r["lock_time"] == 0 {
                args["zero_lock"] = json!(true);
            }
            let Some(points) = r["outpoints"].as_array().filter(|v| !v.is_empty()) else {
                return;
            };
            args["outpoint"] = points[0].clone();
            if points.len() > 1 {
                args["additional"] = json!(points[1..]);
            }
        }
        // A saved proposal may predate the exact-fee confirmation. Reproduce the
        // original digest-bound field, never an editor-wide allowance.
        if let Some(n) = r["batch_fee_limit_sat"].as_u64() {
            args["batch_fee_limit_sat"] = json!(n.to_string());
        }
        let mut more = json!({"proposal":args});
        if r["signed_by"].as_array().is_some_and(|s| !s.is_empty()) {
            let Some(bytes) = exchange::bytes(&r["psbt"]) else {
                return;
            };
            more["previous"] = exchange::wire(&bytes);
        }
        match &action {
            Action::Share => {
                peer::share(a, more);
                return;
            }
            Action::Note => {
                let Some(txid) = r["proposal_txid"].as_str() else {
                    return;
                };
                let mut detail = json!({"text":d.queue.tools.note.text});
                if r["change"].is_string() {
                    detail["change"] = json!(d.queue.tools.change.text);
                }
                queue::send(
                    a,
                    json!({"action":"organize","wallet":d.wallet,"revision":d.queue.workspace["revision"],"kind":"note","subjects":[txid],"proposal":args,"detail":detail}),
                    queue::Action::Organize,
                );
                return;
            }
            Action::Privacy => {
                if f.privacy_pending.is_some() || !f.privacy.is_null() || f.step() != 1 {
                    return;
                }
                kind = "ui.wallets.signatures";
                more["document"] = json!("privacy");
                args = more;
            }
            Action::Save(Destination::File(_, Format::Pdf)) => {
                kind = "ui.wallets.signatures";
                more["document"] = json!(if crate::i18n::lang() == crate::i18n::Lang::En {
                    "en"
                } else {
                    "de"
                });
                args = more;
            }
            Action::Queue => {
                if f.target.is_some()
                    || f.step() == 3
                    || r["sync_partial"].is_array()
                    || d.queue.pending.is_some()
                {
                    return;
                }
                more["action"] = json!("queue");
                more["wallet"] = json!(d.wallet);
                more["revision"] = f.saved_revision.clone();
                queue::send(a, more, queue::Action::Save(f.serial));
                return;
            }
            Action::Save(
                Destination::PreviewTransaction | Destination::File(_, Format::Transaction),
            ) => {
                if matches!(action, Action::Save(Destination::PreviewTransaction))
                    && (!payment_active(a) || has_panel(f))
                {
                    return;
                }
                if f.step() != 3 || !r["txid"].is_string() || more["previous"].is_null() {
                    return;
                }
                kind = "ui.wallets.signatures";
                more["txid"] = r["txid"].clone();
                more["export_tx"] = json!(true);
                args = more;
            }
            Action::Save(_) if more["previous"].is_null() => {}
            Action::Sign(_) | Action::Import(_) | Action::Save(_) => {
                kind = "ui.wallets.signatures";
                if let Action::Import(bytes) = &action {
                    more["signed"] = exchange::wire(bytes);
                }
                if matches!(action, Action::Sign(_)) {
                    if f.target.is_none() {
                        return;
                    }
                    more["hardware"] = json!(true);
                }
                args = more;
            }
            Action::Broadcast => {
                if r["waiting_height"] == true
                    || !f.slider.completed()
                    || has_panel(f)
                    || crate::txdetail::graph::sources::offline(a)
                    || !r["txid"].is_string()
                    || !r["confirmation"].is_string()
                    || more["previous"].is_null()
                {
                    return;
                }
                kind = "ui.wallets.broadcast";
                more["txid"] = r["txid"].clone();
                more["confirmation"] = r["confirmation"].clone();
                // The paired daemon keeps its explicit confirmation protocol.
                more["confirm"] = json!("SEND");
                args = more;
            }
            Action::Review => return,
        }
    } else if f.review.is_some() {
        return;
    } else if let Some(sat) = quote::large_fee(f, &d.wallet) {
        if confirmed_fee != Some(sat) {
            return;
        }
        args["batch_fee_limit_sat"] = json!(sat.to_string());
        pending_large_fee = Some(sat);
    }
    let ticket = a.send_ticket(kind, args, TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        if matches!(action, Action::Privacy) {
            f.privacy_pending = Some(ticket);
            f.privacy_failed = false;
            return;
        }
        f.transaction_hex = None;
        f.pending = Some(ticket);
        f.pending_large_fee = pending_large_fee;
        f.quote = quote::Quote::default();
        match action {
            Action::Sign(d) => f.device = Some(d),
            Action::Save(p) => f.destination = Some(p),
            Action::Broadcast => f.sending = true,
            _ => {}
        }
        f.slider = slider::State::default();
        f.error = None;
    }
}

fn choose_key(a: &mut App, fp: &str) {
    if a.locked || a.prefs.hide_sensitive() || a.wallets.detail.generation != a.book_generation {
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    if f.step() != 2 || f.usb.is_some() || f.pending.is_some() {
        return;
    }
    let Some(r) = &f.review else { return };
    if r["fingerprints"]
        .as_array()
        .is_some_and(|keys| keys.iter().any(|k| k == fp))
        && !r["signed_by"]
            .as_array()
            .is_some_and(|keys| keys.iter().any(|k| k == fp))
    {
        f.target = Some(fp.into());
        f.error = None;
    }
}
fn sign(a: &mut App, device: usb::Device) {
    request(a, Action::Sign(device));
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let Some(f) = &mut a.wallets.detail.draft else {
        return false;
    };
    if a.locked || a.prefs.hide_sensitive() || a.wallets.detail.generation != a.book_generation {
        close(a);
        return true;
    }
    if f.peer.is_some() {
        return peer::poll(a, tx);
    }
    if f.receiving && f.message.as_ref().is_some_and(message::exchanging) {
        return message::poll(a, tx).unwrap_or_default();
    }
    if safety::ready(f) && !a.demo.preview && a.demo.active.is_none() {
        return safety::start(a);
    }
    if let Some(value) = f.copy_pending.take() {
        // The daemon answered in a context without a Rune Tx. Only complete
        // the explicit copy in the same still-visible export view.
        if f.exporting
            && f.pending.is_none()
            && f.leaving.is_none()
            && payment_scope(a)
            && payment_active(a)
        {
            crate::osleaks::clipboard::copy(a, tx, value.to_string());
            exchange::back(a);
            a.toast(
                ToastTone::Success,
                &t("connections:draft.psbtCopied"),
                None,
                None,
            );
        }
        return true;
    }
    if let Some(scan) = &mut f.scan {
        if let Some(id) = f.scan_recipient {
            let (changed, data) = scan.poll(airgap::Purpose::Address);
            if let Some(bytes) = data {
                f.scan = None;
                f.scan_recipient = None;
                if let Ok(raw) = String::from_utf8(bytes)
                    && let Some(row) = f.payment.row(id)
                {
                    row.own = None;
                    row.address = TextEdit::new(raw);
                    row.validated.clear();
                }
            }
            return changed;
        }
        let (changed, bytes) = scan.poll(airgap::Purpose::Payment);
        if let Some(bytes) = bytes {
            f.scan = None;
            if f.opening {
                if let Some(token) = ImportBinding::current(a) {
                    token.finish(a, || exchange::decode(bytes));
                }
            } else if let Some(psbt) = exchange::decode(bytes) {
                request(a, Action::Import(psbt));
            } else {
                f.error = Some(t("connections:draft.badSignature"))
            }
        }
        return changed;
    }
    if let Some(qr) = &mut f.qr {
        return qr.poll(tx);
    }
    let Some(job) = &mut f.usb else {
        return if f.fiat.is_some() {
            fiat::poll(a, tx)
        } else {
            quote::poll(a, tx)
        };
    };
    let (changed, result) = job.poll(tx);
    if let Some(result) = result {
        f.usb = None;
        match result {
            usb::Output::Proof(proof) if f.receiving && f.message.is_some() => {
                message::verify(a, proof)
            }
            _ if f.message.is_some() => f.error = Some(t("connections:pro.usbError")),
            usb::Output::Displayed if f.own.checking.is_some() && f.review.is_none() => {
                f.own.displayed = true
            }
            usb::Output::Displayed if f.receiving => f.receive.displayed = true,
            _ if f.receiving => f.error = Some(t("connections:draft.displayFailed")),
            usb::Output::Signed(bytes) if bytes.len() <= 128 * 1024 => {
                request(a, Action::Import(bytes))
            }
            _ => f.error = Some(t("connections:draft.hardwareUnavailable")),
        }
    }
    changed
}

// A native picker and a clipboard read can both outlive the review that
// opened them. Accept results only for this exact step and signer set.
#[derive(PartialEq)]
struct ImportBinding {
    generation: u64,
    wallet: String,
    serial: u64,
    id: String,
    signed_by: Value,
}

impl ImportBinding {
    fn current(a: &App) -> Option<Self> {
        let d = &a.wallets.detail;
        let f = d.draft.as_ref()?;
        if !payment_scope(a)
            || !payment_active(a)
            || f.peer.is_some()
            || !(f.opening && f.step() == 0 && f.scan.is_none() || f.step() == 2 && !has_panel(f))
            || f.pending.is_some()
            || f.usb.is_some()
            || d.queue.pending.is_some()
            || f.outcome.is_some()
        {
            return None;
        }
        if f.opening {
            return Some(Self {
                generation: a.book_generation,
                wallet: d.wallet.clone(),
                serial: f.serial,
                id: String::new(),
                signed_by: Value::Null,
            });
        }
        let r = f.review.as_ref()?;
        Some(Self {
            generation: a.book_generation,
            wallet: d.wallet.clone(),
            serial: f.serial,
            id: r["review_id"].as_str()?.to_owned(),
            signed_by: r["signed_by"].clone(),
        })
    }

    fn finish(self, a: &mut App, read: impl FnOnce() -> Option<Vec<u8>>) {
        if Self::current(a).as_ref() != Some(&self) {
            return;
        }
        if let Some(bytes) = read() {
            if self.id.is_empty() {
                let ticket = a.send_ticket(
                    "ui.wallets.signatures",
                    json!({"wallet":self.wallet,"open":exchange::wire(&bytes)}),
                    TAG,
                );
                if let Some(f) = &mut a.wallets.detail.draft {
                    f.pending = Some(ticket);
                    f.error = None;
                }
            } else {
                request(a, Action::Import(bytes));
            }
        } else if let Some(f) = &mut a.wallets.detail.draft {
            f.error = Some(t("connections:draft.badSignature"));
        }
    }
}

fn paste_psbt(a: &mut App, tx: &mut Tx) {
    let Some(token) = ImportBinding::current(a) else {
        return;
    };
    tx.read_clipboard(move |a: &mut App, data, _| {
        token.finish(a, || exchange::decode_text(data.text()));
    });
}

fn import(a: &mut App, tx: &mut Tx) {
    let Some(token) = ImportBinding::current(a) else {
        return;
    };
    tx.open_file(
        rune::FileDialogOptions::default(),
        move |a: &mut App, result, _: &mut Tx| {
            if !matches!(result, Ok(None)) {
                token.finish(a, || {
                    result.ok().flatten().and_then(|path| read_psbt(&path))
                });
            }
        },
    );
}

fn save(a: &mut App, tx: &mut Tx, format: Format) {
    let Some(form) = &a.wallets.detail.draft else {
        return;
    };
    let Some(review) = &form.review else { return };
    let serial = form.serial;
    let generation = a.book_generation;
    let id = review["review_id"].clone();
    let signed = review["signed_by"].clone();
    tx.save_file(
        rune::FileDialogOptions {
            file_name: Some(format.filename().into()),
            ..Default::default()
        },
        move |a: &mut App, result, _tx: &mut Tx| {
            let Some(f) = &mut a.wallets.detail.draft else {
                return;
            };
            if generation != a.book_generation
                || f.serial != serial
                || f.review
                    .as_ref()
                    .is_none_or(|r| r["review_id"] != id || r["signed_by"] != signed)
            {
                return;
            }
            match result {
                Ok(Some(path)) => request(a, Action::Save(Destination::File(path, format))),
                Ok(None) => {}
                Err(_) => f.error = Some(t("connections:draft.writeError")),
            }
        },
    );
}

pub(super) fn recorded(a: &mut App, serial: u64, branch: u8, index: u32) {
    if let Some(f) = &mut a.wallets.detail.draft
        && f.serial == serial
        && f.receiving
        && f.receive.checking
        && f.review
            .as_ref()
            .is_some_and(|v| v["branch"] == branch && v["index"] == index)
    {
        f.receive.recorded = true;
    }
}

pub(super) fn on_reply(a: &mut App, r: &Reply) {
    if safety::reply(a, r)
        || peer::reply(a, r)
        || own::reply(a, r)
        || queue::on_reply(a, r)
        || fees::on_reply(a, r)
        || fiat::on_reply(a, r)
        || comparison::reply(a, r)
        || quote::on_reply(a, r)
    {
        return;
    }
    if !a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.pending.as_ref())
        .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    if a.locked
        || a.prefs.hide_sensitive()
        || a.wallets.detail.generation != a.book_generation
        || crate::wallets::route_id(a).as_deref() != Some(&a.wallets.detail.wallet)
    {
        close(a);
        return;
    }
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    f.pending = None;
    if f.receiving {
        receive::reply(f, r, &a.wallets.detail.wallet);
        if f.error.is_none()
            && f.message.is_none()
            && f.usb.is_none()
            && let Some(review) = &f.review
        {
            a.wallets.detail.local.bind(review);
        }
        if let Some(file) = &f.address_export
            && f.message.is_none()
            && let Some(review) = &f.review
        {
            if review["inspected"] == true
                && review["total"] == 1
                && review["taproot"] != true
                && f.receive.location.as_ref() == Some(&file.location)
            {
                f.message = Some(message::export_review(file.message.clone()));
            } else {
                f.review = None;
                f.error = Some(t("connections:explorer.failed"));
            }
        }
        if f.error.is_none() && f.message.is_none() {
            super::local::observe(a);
        }
        return;
    }
    if f.opening {
        if r.kind == "ui.wallets.signatures"
            && r.error.is_none()
            && r.data["wallet"] == a.wallets.detail.wallet
            && r.data["external"] == true
            && let Some(restored) = queue::restore(&r.data, f.serial)
            && restored.graph.is_some()
        {
            *f = restored;
        } else {
            f.error = Some(t("connections:advanced.externalFailed"));
        }
        return;
    }
    let path = f.destination.take();
    let device = f.device.take();
    let matches_review = f
        .review
        .as_ref()
        .is_none_or(|v| v["review_id"] == r.data["review_id"]);
    if matches!(
        path,
        Some(Destination::PreviewTransaction | Destination::File(_, Format::Transaction))
    ) && (r.kind != "ui.wallets.signatures"
        || r.error.is_some()
        || !same_inputs(f, &r.data)
        || f.step() != 3
        || !r.data["review_id"].is_string()
        || f.review.as_ref().is_none_or(|current| {
            ["review_id", "txid", "signed_by", "wallet", "network"]
                .iter()
                .any(|k| current[*k] != r.data[*k])
        }))
    {
        f.error = Some(t("connections:draft.writeError"));
        return;
    }
    if matches!(path, Some(Destination::File(_, Format::Pdf)))
        && (r.error.is_some() || !matches_review || !r.data["pdf"].is_string())
    {
        f.error = Some(t("connections:draft.writeError"));
        return;
    }
    if std::mem::take(&mut f.sending) {
        if r.error_detail["code"] == "network_egress_disabled" {
            f.error = Some(t("connections:draft.offline"));
            return;
        }
        let sent = matches_review
            && r.error.is_none()
            && r.data["broadcast"] == true
            && f.review
                .as_ref()
                .is_some_and(|v| v["txid"].is_string() && v["txid"] == r.data["txid"]);
        f.outcome = Some(sent);
        if sent {
            a.wallets
                .inbox
                .submitted(&a.wallets.detail.wallet, &r.data["txid"]);
        }
        if sent && !f.saved_revision.is_null() {
            queue::discard(a, None);
        }
        return;
    }
    // Coin selection may span pages. Never present a different value, even
    // if the daemon refreshed an earlier page between selection and review.
    let same_inputs = same_inputs(f, &r.data);
    let changed_fee = f
        .pending_large_fee
        .take()
        .is_some_and(|fee| r.data["fee_sat"] != fee || r.data["batch_fee_limit_sat"] != fee);
    if r.error.is_some()
        || changed_fee
        || r.data.get("fee_preview").is_some()
        || !same_inputs
        || !matches_review
        || r.data["review_id"].as_str().is_none()
    {
        if let Some(key) = match r.error_detail["code"].as_str() {
            Some("signature_invalid") => Some("connections:draft.badSignature"),
            Some("signature_mixed_keys") => Some("connections:proofs.mixedKeys"),
            _ => None,
        } {
            f.error = Some(t(key));
            return;
        }
        f.review = None;
        f.exporting = false;
        f.qr = None;
        f.target = None;
        f.details = false;
        f.signing = false;
        f.graph = None;
        f.error = Some(t(quote::error_key(r)));
        return;
    }
    if let Some(device) = device {
        let psbt = serde_json::from_value::<Vec<u8>>(r.data["psbt"].clone())
            .ok()
            .and_then(|b| bitcoin::Psbt::deserialize(&b).ok());
        if let (Some(psbt), Some(network_id), Some(policy), Some(fp), Some(required)) = (
            psbt,
            r.data["network"].as_str(),
            r.data["policy"].as_str(),
            f.target.as_ref().and_then(|v| v.parse().ok()),
            r.data["required"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok()),
        ) {
            f.usb = Some(usb::Job::start(
                device,
                network_id,
                usb::Action::Sign(psbt, policy.to_owned(), fp, required),
            ));
        } else {
            f.error = Some(t("connections:pro.usbError"));
        }
        return;
    }
    if let Some(destination) = path {
        if f.review.as_ref().is_some_and(|v| {
            v["review_id"] == r.data["review_id"]
                && (!v["txid"].is_string() || v["txid"] == r.data["txid"])
        }) {
            exchange::deliver(a, destination, &r.data);
        } else {
            f.error = Some(t("connections:draft.writeError"));
        }
    } else {
        f.target = None;
        f.graph = crate::txdetail::graph::Proposal::from_review(&r.data);
        f.slider = slider::State::default();
        f.batch.reset_page();
        if f.review.is_none() {
            f.graph_open = None;
        }
        let signatures = |v: &Value| v["signed_by"].as_array().map_or(0, Vec::len);
        if signatures(&r.data) > f.review.as_ref().map_or(0, signatures) {
            let key = if r.data["confirmation"].is_string() {
                "chrome:signing.ready"
            } else {
                "chrome:signing.verified"
            };
            a.shell
                .note(&t(key), None, crate::app::ToastTone::Success, a.clock);
        }
        f.review = Some(r.data.clone());
    }
}

fn field(tk: &Tk, key: &str, label: &str, value: &TextEdit, edit: ui::EditFn) -> El {
    let label = t(label);
    ui::group(
        tk,
        vec![
            text(label.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .wrap()
                .w_full(),
            ui::input(tk, key, value, &label, "", edit, false),
        ],
    )
}

fn identifier(tk: &Tk, value: &str) -> El {
    text(value.to_owned())
        .font(tk.txs(400.0).mono())
        .color(tk.fg)
        .wrap_anywhere()
        .w_full()
}

pub(super) fn spendable(inventory: &Value) -> impl Iterator<Item = (&str, u64)> {
    inventory["utxos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            (r["asset"] == "BTC" && r["confirmation_status"] == "confirmed")
                .then_some((r["outpoint"].as_str()?, r["amount_sat"].as_u64()?))
        })
}

/// Inspections and message proofs stay over their source view.
pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    if super::signers::visible(a)
        && let Some(f) = a
            .wallets
            .detail
            .draft
            .as_ref()
            .filter(|f| f.receiving && f.receive.location.is_some())
    {
        receive::mount(a, tk, layer, f);
    }
}
pub(super) fn scene_review(form: Form) -> Option<Value> {
    form.review
}

pub(super) fn scene_address(a: &mut App, step: u8) {
    let d = &mut a.wallets.detail;
    d.policy = super::signers::Policy::Ready {
        required: 1,
        total: 1,
    };
    let account: bitcoin::bip32::Xpub="tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92".parse().unwrap();
    let path: bitcoin::bip32::DerivationPath = "0/12".parse().unwrap();
    let key = account
        .derive_pub(&bitcoin::secp256k1::Secp256k1::verification_only(), &path)
        .unwrap();
    let addr = bitcoin::Address::p2wpkh(
        &bitcoin::CompressedPublicKey(key.public_key),
        bitcoin::Network::Signet,
    )
    .to_string();
    let location = json!({"address":addr,"network":"signet","index":12,"branch":0});
    let review = json!({"address":addr,"network":"signet","index":12,"branch":0,"wallet":d.wallet,"total":1,
        "required":1,"device_display":true,"path":"m/84'/1'/0'/0/12","inspected":true,
        "utxos":[{"asset":"BTC","amount_sat":200000,"confirmation_status":"confirmed","outpoint":format!("{}:1","bf3a87560d2c5871".repeat(4))}]});
    d.draft = Some(if step == 2 {
        Form {
            source: Some(review),
            choosing: true,
            ..Default::default()
        }
    } else {
        let mut f = Form {
            receiving: true,
            receive: receive::State {
                location: Some(location),
                ..Default::default()
            },
            review: Some(review),
            ..Default::default()
        };
        if step == 1 {
            let m = f.message.get_or_insert_with(Default::default);
            m.reviewed = Some("Treasury audit | 2026-12-12 | Ref. 8B42-F107".into());
        }
        f
    });
}

pub(super) fn scene_safety(a: &mut App) {
    if let Some(f) = &mut a.wallets.detail.draft {
        f.privacy = json!({"seen":[0],"links":1,"complete":true,"reuse":1,"unknown":0});
        f.hints_open = true;
    }
}

pub(super) fn scene_zoom(a: &mut App) {
    scene_receive(a, false, false);
    receive::toggle_zoom(a);
}

pub(super) fn scene_receive(a: &mut App, checking: bool, compared: bool) {
    let address = bitcoin::Address::p2wsh(
        &bitcoin::ScriptBuf::from_bytes(vec![0x6a]),
        bitcoin::Network::Signet,
    );
    a.wallets.detail.draft = Some(Form {
        receiving: true,
        receive: receive::State {
            checking,
            comparison: if compared {
                TextEdit::new(address.to_string())
            } else {
                TextEdit::default()
            },
            ..Default::default()
        },
        review: Some(
            json!({"account_id":"c".repeat(64),"policy_id":"a".repeat(64),"network":"signet","wallet":a.wallets.detail.wallet,"branch":0,"index":12,"next_index":13,"address":address.to_string(),"total":3,"required":2,"device_display":true,"path":"m/48'/1'/0'/2'/0/12"}),
        ),
        ..Default::default()
    });
}
pub(super) fn scene_privacy_quote(a: &mut App) {
    // The local pro_demo book. Only prefill, so both fee quotes use the daemon.
    let Some(inv) = a.wallets.detail.utxos.ready() else {
        return;
    };
    let selected = coins::eligible(a, inv)
        .filter(|(_, sat)| matches!(sat, 800_000 | 320_000))
        .map(|(op, value)| (op.to_owned(), value))
        .collect::<std::collections::BTreeMap<_, _>>();
    if selected.len() != 2 {
        return;
    }
    let payment=intent::Payment::restore(&json!({"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","amount_sat":400000,"sat_vb":2})).unwrap();
    a.wallets.detail.draft = Some(Form {
        selected,
        payment,
        ..Default::default()
    });
    quote::scene_preview(a);
}

/// Two inputs and a historical price, at the same amount before and after the
/// first signature. Display data only. No proposal or key material is loaded.
pub(super) fn scene_pair(a: &mut App, signing: bool) {
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else { return };
    let parent = "399d93e837b9b2a32cfdfac4e74b4f0e6d4429693883f0f68eb083212e16c2ca";
    let inputs = [format!("{parent}:0"), format!("{parent}:1")];
    let amounts = [200_000_u64, 50_000];
    if let super::Read::Ready(inv) = &mut d.utxos {
        for i in 0..2 {
            inv["utxos"][i]["outpoint"] = json!(inputs[i]);
            inv["utxos"][i]["amount_sat"] = json!(amounts[i]);
        }
        inv["totals"][0]["amount_sat"] = json!(250_000);
    }
    let names = json!({"4ba43603":"Alice","8dfc9b34":"Bruno"});
    d.policy = super::signers::Policy::Ready {
        required: 2,
        total: 2,
    };
    let v = json!({
        "review_id":"scene","max_vbytes":277,"rbf":true,"lock_time":879001,
        "names":names,"fingerprints":["4ba43603","8dfc9b34"],
        "outpoints":inputs,"input_values_sat":amounts,"network":"signet",
        "backend":"Treasury Electrum","last_sync":"2026-12-11T18:04:00Z",
        "input_sat":250000,"amount_sat":220000,"sat_vb":2,"fee_sat":553,"change_sat":29447,
        "recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf",
        "change":"tb1qxnhntwdlhuz0jym8hqxc9c28ektdz5c776ahrpw92pkgtz770c8s9eczve",
        "required":2,"total":2,"signed_by":if signing { vec!["4ba43603"] } else {vec![]}
    });
    f.payment = intent::Payment::restore(&v).unwrap();
    f.payment.payees[0].conversion = Some(json!({
        "currency":"EUR","minor":17600,"basis_points":0,"adjusted":"80000",
        "timestamp":"2026-12-10T14:30:00Z","amount_sat":220000
    }));
    f.selected = inputs.into_iter().zip(amounts).collect();
    f.graph = crate::txdetail::graph::Proposal::from_review(&v);
    f.signing = signing;
    f.review = Some(v);
    if !signing {
        quote::scene(f, &d.wallet);
    }
}

/// The same synthetic 2-of-2 payment, compared at a 5 sat/vB target.
/// Scene-only data is inert. Production requests always rebuild from BDK.
pub(super) fn scene_fees(a: &mut App, kind: &str) {
    scene_pair(a, true);
    fees::example(a);
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else {
        return;
    };
    let Some(mut r) = f.review.take() else {
        return;
    };
    r["wallet"] = json!(d.wallet);
    r["backend"] = json!("Signet · Demo Electrum");
    r["signed_by"] = json!([]);
    r["wallet_outputs"] = json!([false, true]);
    f.signing = kind == "rbf-sign";
    let id = "d91fdac984c24e0b93cb5a22568ba6ef69415721cc33168720296fa392dd5272";
    f.fee_open = kind == "fees";
    if matches!(kind, "batch" | "batch-review") {
        batch::scene(f, false);
        let rows = f
            .payment
            .payees
            .iter()
            .map(|p| {
                json!({"recipient":p.address.text,
            "amount_sat":intent::amount(&p.amount.text,false).unwrap()})
            })
            .collect::<Vec<_>>();
        let sum = f.payment.subtotal().unwrap();
        let fee = 12_630_u64;
        if kind == "batch" {
            r.as_object_mut().unwrap().remove("review_id");
            r["fee_preview"] = json!(true);
        }
        r["fee_sat"] = json!(fee);
        r["sat_vb"] = json!(3);
        r["max_vbytes"] = json!(4210);
        r["recipient"] = Value::Null;
        r["recipients"] = json!(rows);
        r["amount_sat"] = json!(sum);
        r["change_sat"] = json!(250000 - sum - fee);
        r["wallet_outputs"] = Value::Array((0..=128).map(|i| json!(i == 128)).collect());
        f.payment.rate = TextEdit::new("3");
    } else if kind != "fees" {
        let child = matches!(kind, "cpfp" | "spend");
        let (size, combined) = if child {
            (150_u64, 426_u64)
        } else {
            (277, 277)
        };
        let total = combined * 5;
        let extra = total - 553;
        r["acceleration"] = json!({"parent_fee_sat":553,"parent_vbytes":276,"total_fee_sat":total,
            "total_max_vbytes":combined,"extra_fee_sat":extra,"tracked_vout":1,"parent_wtxid":"e1".repeat(32)});
        r["fee_bump"] = json!({"method":if child {"cpfp"}else{"rbf"},"txid":id,"row":"demo"});
        r["max_vbytes"] = json!(size);
        r["sat_vb"] = json!(5);
        if child {
            let point = format!("{id}:1");
            r["fee_bump"]["vout"] = json!(1);
            r["fee_sat"] = json!(extra);
            r["change_sat"] = json!(0);
            r["change"] = Value::Null;
            r["recipient"] =
                json!("tb1qw7q24wzc80y3t6krct8hre9m7hnrf48d4kghe5dhqm28zpkddysk2ahy49");
            r["amount_sat"] = json!(29447 - extra);
            r["wallet_outputs"] = json!([true]);
            r["send_max"] = json!(true);
            if kind == "spend" {
                r["fee_bump"]["method"] = json!("spend");
                r["recipient"] = json!("tb1qru0378clru0378clru0378clru0378clnfp0rf");
                r["wallet_outputs"] = json!([false]);
            }
            r["input_sat"] = json!(29447);
            r["input_values_sat"] = json!([29447]);
            r["outpoints"] = json!([point]);
            f.selected = [(point, 29447)].into();
        } else {
            r["fee_sat"] = json!(total);
            r["change_sat"] = json!(30000 - total);
            if f.signing {
                r["signed_by"] = json!(["4ba43603"]);
            }
        }
        f.payment = intent::Payment::restore(&r).unwrap();
    }
    f.graph = crate::txdetail::graph::Proposal::from_review(&r);
    f.review = Some(r);
    if !f.signing && kind != "batch-review" {
        quote::scene(f, &d.wallet);
    }
}

pub(super) fn scene_tools(a: &mut App, mode: &str) {
    let d = &mut a.wallets.detail;
    if let Some(f) = &mut d.draft {
        f.payment = Default::default();
        f.selected.clear();
        f.quote = Default::default();
        match mode {
            "empty" => (),
            "recipient" => f.own.open = Some(0),
            "invoice" => {
                f.payment.payees[0].address = TextEdit::new(
                    "bitcoin:tb1qru0378clru0378clru0378clru0378clnfp0rf?amount=0.00125&label=Studio%20Wien",
                )
            }
            _ => f.opening = true,
        }
    }
}
pub(super) fn scene(a: &mut App, step: usize) {
    let point = format!("{}:1", "bf3a87560d2c5871".repeat(4));
    a.wallets.detail.draft = Some(Form {
        selected: [(point.clone(), 200000)].into(),
        signing: step >= 2,

        review: Some(
            json!({"review_id":"scene","max_vbytes":202,"rbf":true,"lock_time":879001,"names":{"c7d82f40":"Alice","ad9b6af1":"Finance","f129ca60":"Backup"},"fingerprints":["c7d82f40","ad9b6af1","f129ca60"],"outpoints":[point],"input_values_sat":[200000],"network":"signet","backend":"Treasury Electrum","last_sync":"2026-12-11 18:04 UTC","input_sat":200000,"amount_sat":125000,"sat_vb":2,"fee_sat":404,"change_sat":74596,"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","change":"tb1qw7q24wzc80y3t6krct8hre9m7hnrf48d4kghe5dhqm28zpkddysk2ahy49","required":2,"total":3,"signed_by":["c7d82f40"]}),
        ),
        ..Default::default()
    });
    if let Some(f) = &mut a.wallets.detail.draft {
        let view = f.review.as_ref().unwrap();
        f.payment = intent::Payment::restore(view).unwrap();
        f.graph = crate::txdetail::graph::Proposal::from_review(view);
        if (9..=11).contains(&step) {
            f.signing = false;
            f.review = None;
            f.graph = None;
            if step == 9 {
                f.automatic = Some("largest");
                fiat::scene(f, &a.wallets.detail.wallet, a.prefs.lang);
            } else {
                batch::scene(f, step == 11);
            }
            return;
        }
        if step == 8 {
            f.leaving = Some(Leave::Close);
        }
        if step == 7 {
            f.target = Some("ad9b6af1".into());
        }
        if step == 6 {
            f.details = true;
            f.signing = false;
            if let Some(r) = &mut f.review {
                r["signed_by"] = json!([])
            }
        }
        if step == 5 {
            // Optical test vector only. Deliberately not a spendable proposal.
            f.exporting = true;
            f.qr = exchange::Frames::new((0..400).map(|i| i as u8).collect());
        }
        if step == 4 {
            f.exporting = true;
        }
        if step == 0 {
            f.automatic = Some("largest");
            quote::scene(f, &a.wallets.detail.wallet);
        } else if step == 1
            && let Some(r) = &mut f.review
        {
            r["signed_by"] = json!([]);
        }
    }
    if step == 3
        && let Some(review) = a
            .wallets
            .detail
            .draft
            .as_mut()
            .and_then(|f| f.review.as_mut())
    {
        review["signed_by"] = json!(["c7d82f40", "ad9b6af1"]);
        review["txid"] = json!("c09baa0404e2694e60b2506f71eecdb6d2fb6aafde0347a562bb0c9d46ebfc58");
        review["confirmation"] = json!("example");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Privacy;
    use crate::app::tests::{answer, inject_ticket, quiet_app};

    fn start(a: &mut App) -> String {
        a.route = crate::app::Route("/connections/w".into());
        a.wallets.detail.wallet = "w".into();
        let (id, ticket) = inject_ticket(a, KIND, TAG);
        a.wallets.detail.generation = a.book_generation;
        a.wallets.detail.draft = Some(Form {
            payment: intent::Payment::restore(
                &json!({"recipient":"demo","amount_sat":100000,"sat_vb":2}),
            )
            .unwrap(),
            pending: Some(ticket),
            selected: [("test:0".into(), 200000)].into(),
            ..Default::default()
        });
        id
    }

    #[test]
    fn reject_reviews_with_missing_or_changed_coins() {
        for review in [
            json!({"review_id":"test"}),
            json!({"review_id":"test","outpoints":["test:0"]}),
            json!({"review_id":"test","outpoints":["test:1"],"input_values_sat":[200000]}),
            json!({"review_id":"test","outpoints":["test:0"],"input_values_sat":[200001]}),
        ] {
            let mut a = quiet_app();
            a.prefs.experimental_pro = true;
            a.prefs.privacy = Privacy::Normal;
            let id = start(&mut a);
            answer(&mut a, &id, KIND, review);
            a.pump();
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(f.review.is_none() && f.error.is_some());
        }
    }

    #[test]
    fn only_a_pending_origin_can_open_a_device_picker() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        let id = start(&mut a);
        answer(
            &mut a,
            &id,
            KIND,
            json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first","fingerprints":["c7d82f40","ad9b6af1"],"signed_by":["c7d82f40"]}),
        );
        a.pump();
        choose_key(&mut a, "ad9b6af1");
        assert!(a.wallets.detail.draft.as_ref().unwrap().target.is_none());
        begin_signing(&mut a);
        for fp in ["c7d82f40", "ffffffff"] {
            choose_key(&mut a, fp);
            assert!(a.wallets.detail.draft.as_ref().unwrap().target.is_none());
        }
        choose_key(&mut a, "ad9b6af1");
        assert_eq!(
            a.wallets.detail.draft.as_ref().unwrap().target.as_deref(),
            Some("ad9b6af1")
        );
        exchange::back(&mut a);
        assert!(a.wallets.detail.draft.as_ref().unwrap().target.is_none());
    }
    #[test]
    fn selecting_coins_never_spends_an_implicit_input() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        a.wallets.detail.generation = a.book_generation;
        start_payment(&mut a);
        request(&mut a, Action::Review);
        let form = a.wallets.detail.draft.as_ref().unwrap();
        assert!(form.choosing && form.selected.is_empty() && form.pending.is_none());
        let inv = json!({"utxos":[
            {"asset":"BTC","confirmation_status":"confirmed","outpoint":"a:0","amount_sat":123},
            {"asset":"BTC","confirmation_status":"pending","outpoint":"b:0","amount_sat":456},
            {"asset":"L-BTC","confirmation_status":"confirmed","outpoint":"c:0","amount_sat":789}
        ]});
        assert_eq!(spendable(&inv).collect::<Vec<_>>(), vec![("a:0", 123)]);
    }

    #[test]
    fn coin_table_passes_exact_inputs_or_refuses_the_whole_selection() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        a.wallets.detail.generation = a.book_generation;
        a.wallets.detail.utxos = super::super::Read::Ready(json!({
            "wallet":{"kind":"descriptor","backend":{"kind":"electrum"},"chain":"bitcoin","network":"regtest"},
            "freshness":{"status":"current"},
            "utxos":[
                {"asset":"BTC","confirmation_status":"confirmed","outpoint":"a:0","amount_sat":123},
                {"asset":"BTC","confirmation_status":"confirmed","outpoint":"b:0","amount_sat":456},
                {"asset":"BTC","confirmation_status":"pending","outpoint":"c:0","amount_sat":789}
            ]
        }));
        a.wallets.detail.selected = [("a:0".into(), 123), ("c:0".into(), 789)].into();
        start_payment(&mut a);
        assert!(a.wallets.detail.draft.is_none());
        a.wallets.detail.selected = [("a:0".into(), 123), ("b:0".into(), 455)].into();
        start_payment(&mut a);
        assert!(a.wallets.detail.draft.is_none());
        a.wallets.detail.selected.insert("b:0".into(), 456);
        let expected = a.wallets.detail.selected.clone();
        start_payment(&mut a);
        assert!(a.wallets.detail.selected.is_empty());
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(!f.choosing && f.review.is_none() && f.pending.is_none());
        assert_eq!(f.selected, expected);
    }

    #[test]
    fn explicit_review_precedes_signing_and_edits_invalidate_approvals() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        let id = start(&mut a);
        answer(
            &mut a,
            &id,
            KIND,
            json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first"}),
        );
        a.pump();
        request(&mut a, Action::Sign(usb::Device::Ledger));
        request(&mut a, Action::Import(vec![]));

        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(
            f.step() == 1 && f.pending.is_none() && f.device.is_none() && f.destination.is_none()
        );
        a.prefs.privacy = Privacy::HideAll;
        begin_signing(&mut a);
        assert_eq!(a.wallets.detail.draft.as_ref().unwrap().step(), 1);
        a.prefs.privacy = Privacy::Normal;
        begin_signing(&mut a);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        assert_eq!(f.step(), 2);
        f.review = Some(
            json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first","signed_by":["c7d82f40"],"confirmation":"signed"}),
        );
        f.slider.advance();
        assert!(f.slider.enter());
        assert_eq!(f.step(), 3);
        let serial = f.serial;
        edit(&mut a);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert_ne!(serial, f.serial);
        assert!(f.step() == 0 && f.slider.idle() && !f.signing);
        assert!(f.selected.contains_key("test:0"));
    }

    #[test]
    fn privacy_read_is_one_shot_private_and_can_never_consume_a_new_review() {
        for case in ["match", "edit", "stale", "hide"] {
            let mut a = quiet_app();
            a.prefs.experimental_pro = true;
            a.prefs.privacy = Privacy::Normal;
            let id = start(&mut a);
            answer(
                &mut a,
                &id,
                KIND,
                json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first"}),
            );
            a.pump();
            assert!(safety::ready(a.wallets.detail.draft.as_ref().unwrap()));
            assert!(safety::start(&mut a));
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(f.pending.is_none() && f.privacy_pending.is_some() && !safety::ready(f));
            let id = a
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == TAG)
                .unwrap()
                .0
                .clone();
            crate::app::tests::drop_answers(&mut a);
            if case == "edit" {
                edit(&mut a);
            }
            if case == "hide" {
                a.prefs.privacy = Privacy::HideAll;
            }
            answer(
                &mut a,
                &id,
                "ui.wallets.signatures",
                json!({"wallet":"w","review_id":if case=="stale"{"other"}else{"first"},"privacy":{"seen":[0],"links":1,"reuse":0,"unknown":0,"complete":true}}),
            );
            a.pump();
            assert!(!a.reads.contains_key("ui.wallets.signatures"));
            if case == "hide" {
                assert!(a.wallets.detail.draft.is_none());
                continue;
            }
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.privacy.is_null(), case != "match");
            assert_eq!(f.privacy_failed, case == "stale");
            assert!(!safety::ready(f));
        }
    }

    #[test]
    fn review_can_export_without_entering_signing() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        let id = start(&mut a);
        answer(
            &mut a,
            &id,
            KIND,
            json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first"}),
        );
        a.pump();
        request(
            &mut a,
            Action::Save(Destination::File(PathBuf::from("unused"), Format::Binary)),
        );
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(
            f.step() == 1
                && f.pending.is_some()
                && f.device.is_none()
                && f.destination.is_some()
                && !f.signing
        );
    }

    #[test]
    fn only_a_current_visible_review_can_save_to_a_new_file() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        let path = std::env::temp_dir().join(format!(
            "kassiber-draft-test-{}-{}.psbt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let id = start(&mut a);
        let review =
            json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first"});
        answer(&mut a, &id, KIND, review.clone());
        a.pump();
        assert_eq!(
            a.wallets.detail.draft.as_ref().unwrap().review.as_ref(),
            Some(&review)
        );
        let bytes = bitcoin::Psbt::from_unsigned_tx(bitcoin::Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: bitcoin::absolute::LockTime::ZERO,
            input: vec![bitcoin::TxIn::default()],
            output: vec![bitcoin::TxOut {
                value: bitcoin::Amount::from_sat(50_000),
                script_pubkey: bitcoin::ScriptBuf::new(),
            }],
        })
        .unwrap()
        .serialize();
        for scenario in [
            "closed",
            "changed",
            "masked",
            "navigated",
            "mismatched",
            "current",
        ] {
            let id = start(&mut a);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            f.review = Some(review.clone());
            f.destination = Some(Destination::File(path.clone(), Format::Binary));
            match scenario {
                "closed" => close(&mut a),
                "changed" => a.book_generation += 1,
                "masked" => a.prefs.privacy = Privacy::HideAll,
                "navigated" => a.route = crate::app::Route("/connections/other".into()),
                _ => {}
            }
            let review_id = if scenario == "mismatched" {
                "different"
            } else {
                "first"
            };
            answer(
                &mut a,
                &id,
                KIND,
                json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":review_id,"psbt":bytes}),
            );
            a.pump();
            assert_eq!(path.exists(), scenario == "current", "{scenario}");
            a.prefs.privacy = Privacy::Normal;
        }
        assert!(write_new(&path, b"overwrite").is_err());
        assert_eq!(read_psbt(&path).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn signatures_never_trigger_send_and_send_requires_a_complete_visible_review() {
        let mut a = quiet_app();
        a.prefs.experimental_pro = true;
        a.prefs.privacy = Privacy::Normal;
        let id = start(&mut a);
        let review = json!({"outpoints":["test:0"],"input_values_sat":[200000],"review_id":"first","signed_by":["c7d82f40"],"psbt":[1],"txid":"signed","confirmation":"commitment"});
        answer(&mut a, &id, KIND, review);
        a.pump();
        begin_signing(&mut a);
        request(&mut a, Action::Broadcast);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        assert!(!f.sending && f.pending.is_none());
        f.slider.advance();
        assert!(f.slider.enter());
        a.prefs.privacy = Privacy::HideAll;
        request(&mut a, Action::Broadcast);
        assert!(a.wallets.detail.draft.as_ref().unwrap().pending.is_none());
        a.prefs.privacy = Privacy::Normal;
        request(&mut a, Action::Broadcast);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(f.sending && f.pending.is_some());
        assert!(f.slider.idle());
    }

    #[test]
    fn only_show_draft_action_for_bitcoin_descriptor_inventory() {
        assert!(crate::kinds::check(KIND, false).is_ok());
        assert!(crate::kinds::is_book_mutation(KIND));
        let mut inv = json!({"wallet":{"kind":"descriptor","network":"signet","chain":"bitcoin","backend":{"kind":"electrum"}},"freshness":{"status":"current"}});
        assert!(available(&inv));
        inv["wallet"]["network"] = json!("main");
        assert!(available(&inv));
        inv["wallet"]["network"] = json!("liquidv1");
        assert!(!available(&inv));
        inv["wallet"]["network"] = json!("regtest");
        inv["freshness"]["status"] = json!("stale");
        assert!(!available(&inv));
    }
}
