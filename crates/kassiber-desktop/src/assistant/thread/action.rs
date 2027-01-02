//! The assistant's most common changes as the app's own cards ("answers are actions, not text"):
//! linking two transactions as one transfer (`ui.transfers.pair`), no longer suggesting a link
//! (`ui.transfers.dismiss`), editing a transaction (`ui.transactions.metadata.update`), and the
//! two review decisions of `super::decision`: resolving a held transaction
//! (`ui.journals.quarantine.resolve`) and a custody-gap review (`ui.custody.review.apply`).
//!
//! A waiting call shows what changes in plain terms: the transactions as the open book has them
//! (`ui.transactions.resolve`, a local read that starts no sync and contacts nothing) and each
//! field it sets, current value first. Apply and Decline answer the daemon's consent
//! (`ai.tool_call.consent`) exactly as the approval row does; none of these tools is plan-bound,
//! so the daemon validates and computes everything when the approved call runs. Arguments that do
//! not parse as the tool's documented shape keep the generic row with the raw arguments.
//!
//! A finished change whose result names an undo (`data.undo`) offers Undo when the hinted tool is
//! a book mutation the desktop may send itself (`ALLOWED_DAEMON_KINDS`): the desktop sends it as
//! the user's own action, with the hint's arguments and the open book's `expected_scope`, then
//! re-reads the screen. A plan-bound inverse (a plan the model must show first) or a kind outside
//! the allowlist gets no button; the hint still says the assistant can take it back.

use std::collections::HashMap;

use rune::{El, col, row, text};
use serde_json::{Value, json};

use crate::app::{App, Reply};
use crate::assistant::chat::{Book, book_now};
use crate::assistant::model::{ToolCall, ToolStatus};
use crate::custody::link_model::LegSide;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant};
use crate::ui::ic;

const PAIR_KINDS: [&str; 9] = [
    "manual",
    "coinjoin",
    "whirlpool",
    "chain-swap",
    "peg-in",
    "peg-out",
    "reverse-submarine-swap",
    "submarine-swap",
    "swap-refund",
];

const POLICIES: [&str; 2] = ["carrying-value", "taxable"];

/// The fields `ui.transactions.metadata.update` sets that the card describes, in the order it
/// lists them, with the key the resolved transaction keeps the current value under.
///
/// Pricing is left out on purpose: any one pricing argument makes the core replace the whole
/// pricing group (`fiat_currency`, `fiat_rate`, `fiat_value`, `pricing_source_kind`,
/// `pricing_quality`, `pricing_external_ref`), clearing the ones omitted, so a field-by-field card
/// would misstate the effect. Such an edit keeps the generic row with its raw arguments.
/// `at_regime` and `at_category` are set together and shown as one tax classification.
const EDIT_FIELDS: [(&str, Option<&str>); 8] = [
    ("note", Some("note")),
    ("tags", Some("tags")),
    ("kind", Some("kindOverride")),
    ("excluded", Some("excluded")),
    ("taxable", Some("taxable")),
    ("review_status", Some("reviewStatus")),
    ("at_regime", Some("atRegime")),
    ("at_category", Some("atCategory")),
];

/// The review statuses the card names (`draft::status_key`).
const REVIEW_STATUSES: [&str; 4] = ["completed", "failed", "pending", "review"];

/// A change the assistant proposes, as its tool's arguments describe it.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Pair {
        out: String,
        inn: String,
        kind: Option<String>,
        policy: Option<String>,
        out_amount: Option<String>,
        notes: Option<String>,
        /// `residual` `network_fee`: the shortfall booked as network fees the owner attests.
        residual: bool,
        /// `expected_network_fee_msat`: the exact fee the assistant says the owner attests;
        /// Kassiber refuses the pair if the shortfall is different when it runs.
        expected_fee: Option<u64>,
    },
    Dismiss {
        out: String,
        inn: String,
        reason: Option<String>,
        days: Option<u64>,
    },
    Edit {
        transaction: String,
        selected: Option<Value>,
        fields: Vec<(&'static str, Value)>,
        reason: Option<String>,
    },
    /// Resolve a held transaction (`super::decision`).
    Resolve(super::decision::Resolve),
    /// Apply a custody-gap review decision (`super::decision`).
    Custody(super::decision::Custody),
}

impl Action {
    /// The transactions the card names, in order.
    pub fn tx_ids(&self) -> Vec<&str> {
        match self {
            Action::Pair { out, inn, .. } | Action::Dismiss { out, inn, .. } => vec![out, inn],
            Action::Edit { transaction, .. } => vec![transaction],
            Action::Resolve(r) => vec![&r.transaction],
            Action::Custody(_) => vec![],
        }
    }

    /// The custody gap the card names.
    pub fn gap_id(&self) -> Option<&str> {
        match self {
            Action::Custody(c) => Some(&c.gap),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        t(match self {
            Action::Pair { .. } => "assistant:action.pair.title",
            Action::Dismiss { .. } => "assistant:action.dismiss.title",
            Action::Edit { .. } => "assistant:action.edit.title",
            Action::Resolve(r) => r.title_key(),
            Action::Custody(c) => c.title_key(),
        })
    }

    pub fn glyph(&self) -> &'static rune::Icon {
        match self {
            Action::Pair { .. } => &I::LINK_2,
            Action::Dismiss { .. } => &I::EYE_OFF,
            Action::Edit { .. } => &I::SQUARE_PEN,
            Action::Resolve(r) if r.price.is_none() => &I::EYE_OFF,
            Action::Resolve(_) => &I::SQUARE_PEN,
            Action::Custody(_) => &I::LINK_2,
        }
    }
}

pub(super) fn id_of(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// An optional string argument: `Some(None)` absent or null, `None` the wrong type.
pub(super) fn opt_str(v: &Value) -> Option<Option<String>> {
    match v {
        Value::Null => Some(None),
        Value::String(s) => Some(Some(s.clone())),
        _ => None,
    }
}

/// A positive decimal BTC string (`out_amount`), kept exactly as written.
pub(super) fn btc_decimal(s: &str) -> bool {
    let mut parts = s.split('.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next();
    parts.next().is_none()
        && whole.chars().all(|c| c.is_ascii_digit())
        && frac
            .is_none_or(|f| !f.is_empty() && f.len() <= 11 && f.chars().all(|c| c.is_ascii_digit()))
        && (!whole.is_empty() || frac.is_some())
        && s.chars().any(|c| matches!(c, '1'..='9'))
}

fn edit_value_ok(field: &str, v: &Value) -> bool {
    match field {
        "tags" => v
            .as_array()
            .is_some_and(|a| a.len() <= 50 && a.iter().all(Value::is_string)),
        "excluded" => v.is_boolean(),
        "taxable" => v.is_boolean() || v.is_null(),
        "review_status" => v.as_str().is_some_and(|s| REVIEW_STATUSES.contains(&s)),
        _ => v.is_string() || v.is_null(),
    }
}

/// The app's tax classification an `at_regime` / `at_category` pair names, if any.
fn tax_choice(regime: &str, category: &str) -> Option<&'static crate::txdetail::draft::TaxOption> {
    crate::txdetail::draft::TAX_OPTIONS
        .iter()
        .find(|o| o.regime == regime && o.category == category)
}

/// The tool call as a native card, or `None` (an unknown tool or arguments outside its schema:
/// the generic row shows them raw).
pub fn parse(name: &str, args: &Value) -> Option<Action> {
    let o = args.as_object()?;
    let only = |keys: &[&str]| o.keys().all(|k| keys.contains(&k.as_str()));
    match name {
        "ui.transfers.pair" => {
            if !only(&[
                "tx_out",
                "tx_in",
                "kind",
                "policy",
                "notes",
                "out_amount",
                "residual",
                "expected_network_fee_msat",
            ]) {
                return None;
            }
            let residual = match &args["residual"] {
                Value::Null => false,
                v if v.as_str() == Some("network_fee") => true,
                _ => return None,
            };
            let expected_fee = match &args["expected_network_fee_msat"] {
                Value::Null => None,
                v => Some(v.as_u64().filter(|n| *n > 0)?),
            };
            let kind = opt_str(&args["kind"])?;
            let policy = opt_str(&args["policy"])?;
            let out_amount = opt_str(&args["out_amount"])?;
            if kind.as_deref().is_some_and(|k| !PAIR_KINDS.contains(&k))
                || policy.as_deref().is_some_and(|p| !POLICIES.contains(&p))
                || out_amount.as_deref().is_some_and(|a| !btc_decimal(a))
            {
                return None;
            }
            Some(Action::Pair {
                out: id_of(&args["tx_out"])?,
                inn: id_of(&args["tx_in"])?,
                kind,
                policy,
                out_amount,
                notes: opt_str(&args["notes"])?.filter(|n| !n.trim().is_empty()),
                residual,
                expected_fee,
            })
        }
        "ui.transfers.dismiss" => {
            if !only(&["tx_out", "tx_in", "reason", "expires_in_days"]) {
                return None;
            }
            let days = match &args["expires_in_days"] {
                Value::Null => None,
                v => Some(v.as_u64()?),
            };
            Some(Action::Dismiss {
                out: id_of(&args["tx_out"])?,
                inn: id_of(&args["tx_in"])?,
                reason: opt_str(&args["reason"])?.filter(|r| !r.trim().is_empty()),
                days,
            })
        }
        "ui.transactions.metadata.update" => {
            let mut keys: Vec<&str> = EDIT_FIELDS.iter().map(|(f, _)| *f).collect();
            keys.extend(["transaction", "reason", "selected"]);
            if !only(&keys) {
                return None;
            }
            let mut fields = vec![];
            for (field, _) in EDIT_FIELDS {
                if let Some(v) = o.get(field) {
                    if !edit_value_ok(field, v) {
                        return None;
                    }
                    if field != "at_regime" {
                        fields.push((field, v.clone()));
                    }
                }
            }
            // One tax classification: both halves, naming one of the app's options.
            match (o.get("at_regime"), o.get("at_category")) {
                (None, None) => {}
                (Some(Value::String(r)), Some(Value::String(c))) if tax_choice(r, c).is_some() => {}
                _ => return None,
            }
            if fields.is_empty() {
                return None;
            }
            let selected = match o.get("selected") {
                Some(row)
                    if row["id"] == args["transaction"]
                        && row["tied"] == false
                        && row["inputVersion"].is_i64()
                        && row["account"].is_string()
                        && matches!(row["query"]["order"].as_str(), Some("asc" | "desc"))
                        && row["query"].as_object()?.iter().all(|(k, v)| {
                            matches!(
                                k.as_str(),
                                "order"
                                    | "asset"
                                    | "wallet"
                                    | "direction"
                                    | "kind"
                                    | "since"
                                    | "until"
                                    | "query"
                                    | "flow"
                            ) && v.is_string()
                                || (k == "txids"
                                    && row["query"].as_object().is_some_and(|q| q.len() == 2)
                                    && v.as_array().is_some_and(|ids| {
                                        ids.as_slice() == std::slice::from_ref(&row["id"])
                                    }))
                                || (k == "query_field"
                                    && matches!(
                                        v.as_str(),
                                        Some("description" | "note" | "counterparty")
                                    )
                                    && row["query"]["query"].is_string())
                        })
                        && valid_observation(row) =>
                {
                    Some(row.clone())
                }
                Some(_) => return None,
                None => None,
            };
            Some(Action::Edit {
                transaction: id_of(&args["transaction"])?,
                selected,
                fields,
                reason: opt_str(&args["reason"])?.filter(|r| !r.trim().is_empty()),
            })
        }
        "ui.journals.quarantine.resolve" => super::decision::parse_resolve(o).map(Action::Resolve),
        "ui.custody.review.apply" => super::decision::parse_custody(o).map(Action::Custody),
        _ => None,
    }
}

// ---- Undo ------------------------------------------------------------------------------------

/// The daemon kind an undo hint names (its wire name, `ui_transfers_unpair`, or the dotted kind),
/// when the desktop may send it itself: allowed, a book mutation, and not a plan to show first.
pub fn undo_kind(tool: &str) -> Option<&'static str> {
    if tool.is_empty() {
        return None;
    }
    let mut found = crate::kinds::ALLOWED_DAEMON_KINDS
        .iter()
        .copied()
        .filter(|k| *k == tool || k.replace('.', "_") == tool);
    let kind = found.next()?;
    // Two kinds behind one wire name: refuse rather than guess.
    if found.next().is_some() {
        return None;
    }
    (crate::kinds::is_book_mutation(kind) && !kind.ends_with(".plan")).then_some(kind)
}

/// The undo a finished call's result names, as the desktop would send it: (kind, arguments).
pub fn desktop_undo(c: &ToolCall) -> Option<(&'static str, Value)> {
    if c.status != ToolStatus::Done {
        return None;
    }
    let hint = &c.result.as_ref()?["data"]["undo"];
    let kind = undo_kind(hint["tool"].as_str()?)?;
    let args = hint["arguments"].as_object()?;
    // The binding is the open book's, never one the hint carries.
    if args.contains_key("expected_scope") {
        return None;
    }
    Some((kind, Value::Object(args.clone())))
}

/// The request Undo sends: the hinted kind and arguments, bound to the open book. `None` while
/// the open book's ids are unknown (an unbound write is never sent), and when the conversation
/// belongs to another book than the open one: a change made in one book is never undone in
/// another, even in the frame before a book switch resets the conversation.
pub fn undo_request(app: &App, c: &ToolCall) -> Option<(&'static str, Value)> {
    let (kind, args) = desktop_undo(c)?;
    let book = book_now(app)?;
    if app
        .assistant
        .book
        .as_ref()
        .is_some_and(|bound| *bound != book)
    {
        return None;
    }
    let scope = crate::assistant::chat::scope_json(&book);
    Some((kind, crate::app::scope_args(kind, args, &scope)))
}

#[derive(Clone, Debug, PartialEq)]
pub enum UndoState {
    Running,
    Done,
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct Leg {
    pub loading: bool,
    pub failed: bool,
    pub tx: Option<Value>,
}

/// The cards' reads and undos.
#[derive(Default)]
pub struct State {
    /// Transactions read for the cards, by the id the tool named.
    pub legs: HashMap<String, Leg>,
    /// The book `legs` were read in.
    pub legs_book: Option<Book>,
    /// Leg reads in flight: request id → transaction id.
    pub leg_ids: Vec<(String, String)>,
    /// Undo by card (`undo_key`: its message and call id; providers may reuse a call id across
    /// turns).
    pub undo: HashMap<String, UndoState>,
    /// Undos in flight: request id → card key.
    pub undo_ids: Vec<(String, String)>,
    /// Custody gaps read for the cards (`ui.custody.gaps.review_context`), by gap id; `tx` holds
    /// the gap.
    pub gaps: HashMap<String, Leg>,
    /// Gap reads in flight: request id → gap id.
    pub gap_ids: Vec<(String, String)>,
    /// What a pair with `residual` would attest (`ui.transfers.pair_options`), by
    /// [`fee_key`]; `tx` holds the read.
    pub fees: HashMap<String, Leg>,
    /// Fee reads in flight: request id → fee key.
    pub fee_ids: Vec<(String, String)>,
}

/// Whether a consent may be approved as far as an attested fee goes. A pair or pair edit
/// with `residual` must state the exact fee (`expected_network_fee_msat`, which Kassiber
/// holds the write to); a pair's card also waits until it has read that fee and approves
/// only when the two agree, so the owner never attests an amount they were not shown. A
/// call the card cannot parse shows its raw arguments, the stated fee among them. Every
/// other call is unaffected.
pub fn attested_fee_ready(app: &App, name: &str, args: &Value) -> bool {
    if !matches!(name, "ui.transfers.pair" | "ui.transfers.update")
        || args["residual"].as_str() != Some("network_fee")
    {
        return true;
    }
    let Some(stated) = args["expected_network_fee_msat"]
        .as_u64()
        .filter(|n| *n > 0)
    else {
        return false;
    };
    match parse(name, args) {
        Some(Action::Pair { out, inn, .. }) => app
            .assistant
            .thread
            .actions
            .fees
            .get(&fee_key(&out, &inn))
            .and_then(|r| r.tx.as_ref())
            .is_some_and(|d| d["attestable_network_fee_msat"].as_u64() == Some(stated)),
        _ => true,
    }
}

/// The key of a pair's attestable-fee read.
fn fee_key(out: &str, inn: &str) -> String {
    format!("{out}\u{1f}{inn}")
}

/// The key of a card's Undo state: the owning message and the call.
pub fn undo_key(msg_id: &str, call_id: &str) -> String {
    format!("{msg_id}\u{1f}{call_id}")
}

/// The call a card shows: `call_id` within message `msg_id`.
fn card_call<'a>(app: &'a App, msg_id: &str, call_id: &str) -> Option<&'a ToolCall> {
    app.assistant
        .messages
        .iter()
        .find(|m| m.id == msg_id)?
        .tool_calls
        .iter()
        .find(|c| c.call_id == call_id)
}

/// Undo pressed on the card of `call_id` in message `msg_id`.
pub fn start_undo(app: &mut App, msg_id: &str, call_id: &str) {
    let key = undo_key(msg_id, call_id);
    if matches!(
        app.assistant.thread.actions.undo.get(&key),
        Some(UndoState::Running | UndoState::Done)
    ) {
        return;
    }
    let Some(call) = card_call(app, msg_id, call_id) else {
        return;
    };
    let Some((kind, args)) = undo_request(app, call) else {
        return;
    };
    // A SYNTHETIC scene has no book behind its calls: it shows the outcome, nothing is sent.
    if app.assistant.synthetic && app.assistant.turn.is_none() {
        app.assistant
            .thread
            .actions
            .undo
            .insert(key, UndoState::Done);
        return;
    }
    app.assistant
        .thread
        .actions
        .undo
        .insert(key.clone(), UndoState::Running);
    if let Some(id) = app.send(kind, args, "assistant.action.undo") {
        app.assistant.thread.actions.undo_ids.push((id, key));
    }
}

/// Drop the cards' transaction reads after the book changed (an applied change, an undo), so a
/// later card shows current values rather than the ones read before. Reads still in flight are
/// forgotten too: their replies describe the book before the change.
pub fn invalidate_legs(app: &mut App) {
    let st = &mut app.assistant.thread.actions;
    st.legs.clear();
    st.leg_ids.clear();
    st.gaps.clear();
    st.gap_ids.clear();
    st.fees.clear();
    st.fee_ids.clear();
}

/// The one of `list` whose request is no longer pending: the reply being handled now.
fn finished(app: &App, list: &mut Vec<(String, String)>) -> Option<String> {
    let i = list
        .iter()
        .position(|(id, _)| !app.pending.contains_key(id))?;
    Some(list.remove(i).1)
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    match tag {
        "assistant.action.undo" => {
            let mut list = std::mem::take(&mut app.assistant.thread.actions.undo_ids);
            let call = finished(app, &mut list);
            app.assistant.thread.actions.undo_ids = list;
            let Some(call) = call else { return };
            let state = match &r.error {
                Some(e) => UndoState::Failed(e.clone()),
                None => UndoState::Done,
            };
            let done = state == UndoState::Done;
            app.assistant.thread.actions.undo.insert(call, state);
            if done {
                // The book changed: the cards' transactions and every screen read again.
                invalidate_legs(app);
                app.refresh_reads();
            }
        }
        "assistant.action.leg" => {
            let mut list = std::mem::take(&mut app.assistant.thread.actions.leg_ids);
            let id = finished(app, &mut list);
            app.assistant.thread.actions.leg_ids = list;
            let Some(id) = id else { return };
            let tx = r.data.get("transaction").filter(|v| v.is_object()).cloned();
            app.assistant.thread.actions.legs.insert(
                id,
                Leg {
                    loading: false,
                    failed: r.error.is_some() || tx.is_none(),
                    tx,
                },
            );
        }
        "assistant.action.fee" => {
            let mut list = std::mem::take(&mut app.assistant.thread.actions.fee_ids);
            let key = finished(app, &mut list);
            app.assistant.thread.actions.fee_ids = list;
            let Some(key) = key else { return };
            let read = r.data.is_object().then(|| r.data.clone());
            app.assistant.thread.actions.fees.insert(
                key,
                Leg {
                    loading: false,
                    failed: r.error.is_some() || read.is_none(),
                    tx: read,
                },
            );
        }
        "assistant.action.gap" => {
            let mut list = std::mem::take(&mut app.assistant.thread.actions.gap_ids);
            let id = finished(app, &mut list);
            app.assistant.thread.actions.gap_ids = list;
            let Some(id) = id else { return };
            // The read names one gap; any other answer is no gap.
            let gap = r.data["gaps"]
                .as_array()
                .and_then(|a| a.first())
                .filter(|g| g["gap_id"].as_str() == Some(id.as_str()))
                .cloned();
            app.assistant.thread.actions.gaps.insert(
                id,
                Leg {
                    loading: false,
                    failed: r.error.is_some() || gap.is_none(),
                    tx: gap,
                },
            );
        }
        _ => {}
    }
}

/// Every frame: reads the transactions the cards name, once per book.
pub fn poll(app: &mut App) -> bool {
    let book = book_now(app);
    let st = &mut app.assistant.thread.actions;
    let mut changed = false;
    // A SYNTHETIC scene seeds its transactions; they belong to no book.
    if st.legs_book != book && !app.assistant.synthetic {
        st.legs.clear();
        st.leg_ids.clear();
        st.gaps.clear();
        st.gap_ids.clear();
        st.fees.clear();
        st.fee_ids.clear();
        st.legs_book = book.clone();
        changed = true;
    }
    if book.is_none() {
        return changed;
    }
    let mut want: Vec<String> = vec![];
    let mut want_gaps: Vec<String> = vec![];
    let mut want_fees: Vec<(String, String)> = vec![];
    let consents = app
        .assistant
        .pending_consents
        .iter()
        .filter_map(|r| parse(&r.name, &r.arguments_preview));
    let applied = app
        .assistant
        .messages
        .iter()
        .flat_map(|m| &m.tool_calls)
        .filter(|c| c.status == ToolStatus::Done)
        .filter_map(|c| parse(&c.name, &c.arguments));
    for a in consents.chain(applied) {
        for id in a.tx_ids() {
            if !app.assistant.thread.actions.legs.contains_key(id) && !want.iter().any(|w| w == id)
            {
                want.push(id.to_owned());
            }
        }
        if let Action::Pair {
            out,
            inn,
            residual: true,
            ..
        } = &a
            && !app
                .assistant
                .thread
                .actions
                .fees
                .contains_key(&fee_key(out, inn))
            && !want_fees.iter().any(|(o, i)| o == out && i == inn)
        {
            want_fees.push((out.clone(), inn.clone()));
        }
        if let Some(id) = a.gap_id()
            && !app.assistant.thread.actions.gaps.contains_key(id)
            && !want_gaps.iter().any(|w| w == id)
        {
            want_gaps.push(id.to_owned());
        }
    }
    let synthetic = app.assistant.synthetic;
    for id in want {
        changed = true;
        // A SYNTHETIC scene's ids are not in the book: the card names them as given.
        let leg = Leg {
            loading: !synthetic,
            ..Leg::default()
        };
        app.assistant.thread.actions.legs.insert(id.clone(), leg);
        if !synthetic
            && let Some(req) = app.send(
                "ui.transactions.resolve",
                json!({"query": id}),
                "assistant.action.leg",
            )
        {
            app.assistant.thread.actions.leg_ids.push((req, id));
        }
    }
    for (out, inn) in want_fees {
        changed = true;
        let key = fee_key(&out, &inn);
        app.assistant.thread.actions.fees.insert(
            key.clone(),
            Leg {
                loading: !synthetic,
                ..Leg::default()
            },
        );
        // A local read of what the pair would book; it writes nothing.
        if !synthetic
            && let Some(req) = app.send(
                "ui.transfers.pair_options",
                json!({"tx_out": out, "tx_in": inn}),
                "assistant.action.fee",
            )
        {
            app.assistant.thread.actions.fee_ids.push((req, key));
        }
    }
    for id in want_gaps {
        changed = true;
        let leg = Leg {
            loading: !synthetic,
            ..Leg::default()
        };
        app.assistant.thread.actions.gaps.insert(id.clone(), leg);
        // A local read of the one gap (the custody page's own), never a sync.
        if !synthetic
            && let Some(req) = app.send(
                "ui.custody.gaps.review_context",
                json!({"gap_id": id}),
                "assistant.action.gap",
            )
        {
            app.assistant.thread.actions.gap_ids.push((req, id));
        }
    }
    changed
}

// ---- Views -----------------------------------------------------------------------------------

/// A label/value row (the proposal's `<dl>` row).
pub(super) fn fact(tk: &Tk, label: impl Into<String>, value: El) -> El {
    row()
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.75))
        .child(
            text(label.into())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .grow(1.0)
                .shrink(),
        )
        .child(value)
}

pub(super) fn value_text(tk: &Tk, s: impl Into<String>) -> El {
    text(s.into())
        .font(tk.tsm(500.0).features("'tnum' 1"))
        .color(tk.fg)
        .wrap_anywhere()
}

pub(super) fn valid_observation(row: &Value) -> bool {
    ["id", "occurredAt", "asset"]
        .iter()
        .all(|key| row[key].as_str().is_some_and(|s| !s.is_empty()))
        && row["principal"]
            .as_str()
            .is_some_and(|s| s == "0" || btc_decimal(s))
        && matches!(row["direction"].as_str(), Some("outbound" | "inbound"))
}

/// Show the exact principal and time the daemon used. A signed desktop
/// amount may include fees or a grouped leg and cannot identify the rank.
pub(super) fn observation(tk: &Tk, row: &Value) -> El {
    observation_group(tk, std::slice::from_ref(row))
}

/// Show shared facts once, keeping the date and ID next to each other.
/// A numerical tie can span different assets or directions.
pub(super) fn observation_group(tk: &Tk, rows: &[Value]) -> El {
    let mut body = col().w_full().min_w(0.0).gap(tk.r(0.375));
    if rows.first().is_some_and(|row| row["tied"] == true) {
        body = body.child(
            text(t("assistant:action.edit.tie"))
                .font(tk.txs(500.0))
                .color(tk.fg)
                .wrap(),
        );
    }
    let mut previous: Option<&Value> = None;
    for row in rows {
        let changed = previous.is_none_or(|last| {
            [
                "rank",
                "principal",
                "asset",
                "direction",
                "kind",
                "query",
                "account",
            ]
            .iter()
            .any(|k| last[*k] != row[*k])
        });
        if changed {
            body = body.child(observation_amount(tk, row));
        }
        body = body.child(observation_identity(tk, row));
        previous = Some(row);
    }
    body
}

pub(super) fn match_label(query: &Value) -> &'static str {
    match query["query_field"].as_str() {
        Some("description") => "matchingDescription",
        Some("counterparty") => "matchingCounterparty",
        Some("note") => "matchingNote",
        _ => "matching",
    }
}

fn observation_amount(tk: &Tk, row: &Value) -> El {
    let largest = row["rank"] == "largest" || row["query"]["order"] == "desc";
    let title = t(
        match (
            row["chosenByDate"] == true
                || row["query"]["txids"].is_array()
                || (row.get("rank").is_none() && row.get("query").is_none()),
            largest,
            row["direction"] == "outbound",
        ) {
            (true, _, true) => "assistant:action.edit.selectedOut",
            (true, _, false) => "assistant:action.edit.selectedIn",
            (_, true, true) => "assistant:action.edit.largestOut",
            (_, true, false) => "assistant:action.edit.largestIn",
            (_, false, true) => "assistant:action.edit.smallestOut",
            (_, false, false) => "assistant:action.edit.smallestIn",
        },
    );
    let mut body =
        col()
            .w_full()
            .min_w(0.0)
            .gap(tk.r(0.25))
            .child(fact(tk, title, principal(tk, row)));
    if let Some(wallet) = row["account"].as_str() {
        body = body.child(fact(
            tk,
            t("assistant:consent.workbook.wallet"),
            value_text(tk, wallet),
        ));
    }
    if let Some(kind) = row["kind"].as_str().filter(|s| !s.is_empty()) {
        body = body.child(fact(
            tk,
            t("assistant:action.edit.field.kind"),
            value_text(tk, crate::txdetail::draft::kind_label(kind)),
        ));
    }
    // A selected wallet, date window or search can change what "largest"
    // means. Show restrictions next to the amount before an edit.
    for (field, label) in [
        ("wallet", "withinWallet"),
        ("since", "fromDate"),
        ("until", "toDate"),
        ("query", match_label(&row["query"])),
        ("flow", "flow"),
    ] {
        if let Some(filter) = row["query"][field].as_str().filter(|v| !v.is_empty()) {
            body = body.child(fact(
                tk,
                t(&format!("assistant:action.edit.{label}")),
                value_text(tk, filter),
            ));
        }
    }
    body
}

pub(super) fn principal(tk: &Tk, row: &Value) -> El {
    let n = crate::format::decimal_input(row["principal"].as_str().unwrap_or("—"));
    let asset = row["asset"].as_str().unwrap_or_default();
    value_text(tk, format!("{n} {asset}"))
}

pub(super) fn observation_date(row: &Value) -> String {
    let at = row["occurredAt"].as_str().unwrap_or_default();
    if row["timeUnknown"] == true || crate::format::is_unknown_time(at) {
        t("journals:review.unknownDate")
    } else {
        let mut display = at.replace('T', " ").replace('Z', " UTC");
        if let Some(day) = crate::format::Day::parse(at) {
            display.replace_range(..10, &day.numeric_ui());
        }
        display
    }
}

fn observation_identity(tk: &Tk, row: &Value) -> El {
    let mut body = col().w_full().min_w(0.0).gap(tk.r(0.125)).child(
        text(observation_date(row))
            .font(tk.txs(500.0).features("'tnum' 1"))
            .color(tk.fg)
            .wrap_anywhere(),
    );
    if let Some(id) = row["id"].as_str() {
        body = body.child(
            text(tr("assistant:action.edit.internalId", &[("id", id)]))
                .font(tk.t2xs(400.0).mono())
                .color(tk.muted_fg)
                .wrap_anywhere(),
        );
    }
    body
}

/// Whether a resolved row is the other leg than the change uses (`side`).
fn reads_as_other_side(tx: &Value, side: Option<LegSide>) -> bool {
    match (crate::custody::link_model::leg_from_tx(tx, None), side) {
        (Some(l), Some(want)) => l.side != want,
        _ => false,
    }
}

/// One transaction a card names. `side`: the direction the change resolves this reference with
/// (a transfer's sending or receiving leg). The desktop's resolve read does not filter by
/// direction, so a txid shared by both legs of a self-transfer can read back as the other leg;
/// then the card says it cannot show the transaction rather than show the wrong one.
pub(super) fn leg_view(
    app: &App,
    tk: &Tk,
    label: String,
    id: &str,
    side: Option<crate::custody::link_model::LegSide>,
) -> El {
    let hide = app.prefs.hide_sensitive();
    let leg = app.assistant.thread.actions.legs.get(id);
    let read = leg
        .and_then(|l| l.tx.as_ref())
        .and_then(|tx| crate::custody::link_model::leg_from_tx(tx, None).map(|l| (tx, l)));
    let other_side = read
        .as_ref()
        .is_some_and(|(tx, _)| reads_as_other_side(tx, side));
    let found = read.filter(|_| !other_side);
    let mut c = col()
        .w_full()
        .gap(2.0)
        .role("group")
        .label(label.clone())
        .child(text(label).font(tk.txs(400.0)).color(tk.muted_fg));
    match found {
        Some((tx, l)) => {
            let sign = match l.side {
                crate::custody::link_model::LegSide::Send => "−",
                _ => "+",
            };
            let amount = super::approval::custody_msat(&json!(l.amount_msat.to_string()), &l.asset);
            let date = tx["date"].as_str().unwrap_or("").to_owned();
            let wallet = if l.wallet.is_empty() {
                t("assistant:action.leg.noWallet")
            } else {
                l.wallet.clone()
            };
            c = c.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(tk.r(0.5))
                    .child(
                        text(
                            [date.as_str(), wallet.as_str()]
                                .iter()
                                .filter(|s| !s.is_empty())
                                .copied()
                                .collect::<Vec<_>>()
                                .join(" · "),
                        )
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                    )
                    .child(crate::ui::sensitive(
                        format!("{sign}{amount}"),
                        tk.tsm(500.0).features("'tnum' 1"),
                        tk.fg,
                        hide,
                    )),
            );
        }
        None => {
            let (key, alert) = match leg {
                _ if other_side => ("assistant:action.leg.otherDirection", true),
                Some(l) if l.loading => ("assistant:action.leg.loading", false),
                Some(l) if l.failed => ("assistant:action.leg.missing", true),
                _ => ("", false),
            };
            if !key.is_empty() {
                let mut note = text(t(key)).font(tk.txs(400.0)).color(tk.fg).wrap();
                if alert {
                    note = note.role("alert");
                }
                c = c.child(note);
            }
        }
    }
    let shown = leg
        .filter(|_| !other_side)
        .and_then(|l| l.tx.as_ref())
        .and_then(|tx| tx["externalId"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    c.child(
        text(shown.to_owned())
            .font(tk.t2xs(400.0).mono())
            .color(tk.muted_fg)
            .wrap_anywhere(),
    )
}

/// A field's value in words.
fn field_text(field: &str, v: &Value, before: bool) -> String {
    match v {
        Value::Null => t(if before {
            "assistant:action.edit.unset"
        } else {
            "assistant:action.edit.cleared"
        }),
        Value::Bool(b) => t(if *b {
            "assistant:action.yes"
        } else {
            "assistant:action.no"
        }),
        Value::Array(a) if a.is_empty() => t("assistant:action.edit.noTags"),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) if s.is_empty() => field_text(field, &Value::Null, before),
        Value::String(s) if field == "kind" => crate::txdetail::draft::kind_label(s),
        Value::String(s) if field == "review_status" && REVIEW_STATUSES.contains(&s.as_str()) => {
            t(crate::txdetail::draft::status_key(s))
        }
        // The app's own classification label; a category it has no option for (an older book)
        // is shown as stored.
        Value::String(s) if field == "at_category" => crate::txdetail::draft::TAX_OPTIONS
            .iter()
            .find(|o| o.category == s)
            .map_or_else(|| s.clone(), crate::txdetail::draft::tax_label),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Object(_) => String::new(),
    }
}

fn edit_row(tk: &Tk, field: &str, after: &Value, current: Option<&Value>) -> El {
    let shown = |s: String| text(s).font(tk.tsm(500.0)).color(tk.fg).wrap();
    let mut v = row().flex_wrap().gap(tk.r(0.5)).center_y();
    if let Some(b) = current {
        v = v.child(shown(field_text(field, b, true))).child(
            ic(&I::ARROW_RIGHT, tk.r(0.875), tk.muted_fg)
                .label(t("assistant:review.effects.becomes")),
        );
    }
    // `at_category` carries the whole classification (its regime is implied).
    let label = if field == "at_category" {
        t("assistant:action.edit.field.tax")
    } else {
        t(&format!("assistant:action.edit.field.{field}"))
    };
    fact(tk, label, v.child(shown(field_text(field, after, false))))
}

/// What the change does, in plain terms. `pending`: before it ran (current values shown).
pub fn body(app: &App, tk: &Tk, a: &Action, pending: bool) -> El {
    let hide = app.prefs.hide_sensitive();
    let mut c = col().w_full().gap(tk.r(0.625));
    let reason = match a {
        Action::Pair {
            out,
            inn,
            kind,
            policy,
            out_amount,
            notes,
            residual,
            expected_fee,
        } => {
            c = c
                .child(leg_view(
                    app,
                    tk,
                    t("assistant:action.leg.from"),
                    out,
                    Some(LegSide::Send),
                ))
                .child(leg_view(
                    app,
                    tk,
                    t("assistant:action.leg.to"),
                    inn,
                    Some(LegSide::Receipt),
                ));
            let kind_key = crate::custody::link_model::kind_key(kind.as_deref());
            c = c.child(fact(
                tk,
                t("assistant:action.pair.kind"),
                value_text(tk, t(&format!("review:transfersPage.kind.{kind_key}"))),
            ));
            let policy = match policy.as_deref() {
                Some("carrying-value") => t("review:transfersPage.policy.carrying"),
                Some(_) => t("review:transfersPage.policy.taxable"),
                None => t("assistant:action.pair.policyDefault"),
            };
            c = c.child(fact(
                tk,
                t("assistant:action.pair.policy"),
                value_text(tk, policy),
            ));
            if let Some(amount) = out_amount {
                c = c.child(fact(
                    tk,
                    t("assistant:action.pair.partial"),
                    crate::ui::sensitive(
                        format!("{amount} BTC"),
                        tk.tsm(500.0).features("'tnum' 1"),
                        tk.fg,
                        hide,
                    ),
                ));
            }
            if *residual {
                // The exact amount Kassiber will book, read before consent.
                let read = app.assistant.thread.actions.fees.get(&fee_key(out, inn));
                let fee = read
                    .and_then(|r| r.tx.as_ref())
                    .filter(|d| !d["attestable_network_fee_msat"].is_null());
                let shown = match (read, fee) {
                    // The assistant must state the fee it read; another amount (or none)
                    // is refused, so it is not shown as the one being attested.
                    (_, Some(d))
                        if pending
                            && d["attestable_network_fee_msat"].as_u64() != *expected_fee =>
                    {
                        value_text(tk, t("assistant:action.pair.residualMismatch"))
                    }
                    (_, Some(d)) => crate::ui::sensitive(
                        super::approval::custody_msat(
                            &d["attestable_network_fee_msat"],
                            d["asset"].as_str().unwrap_or("BTC"),
                        ),
                        tk.tsm(500.0).features("'tnum' 1"),
                        tk.fg,
                        hide,
                    ),
                    (Some(r), None) if r.loading => {
                        value_text(tk, t("assistant:action.pair.residualLoading"))
                    }
                    (Some(r), None) if r.failed || r.tx.is_none() => {
                        value_text(tk, t("assistant:action.pair.residualFailed"))
                    }
                    (None, None) => value_text(tk, t("assistant:action.pair.residualLoading")),
                    _ => value_text(tk, t("assistant:action.pair.residualNone")),
                };
                c = c.child(fact(tk, t("assistant:action.pair.residual"), shown));
            }
            if let Some(n) = notes {
                c = c.child(fact(
                    tk,
                    t("assistant:action.pair.notes"),
                    value_text(tk, n),
                ));
            }
            None
        }
        Action::Dismiss {
            out,
            inn,
            reason,
            days,
        } => {
            c = c
                .child(leg_view(
                    app,
                    tk,
                    t("assistant:action.leg.from"),
                    out,
                    Some(LegSide::Send),
                ))
                .child(leg_view(
                    app,
                    tk,
                    t("assistant:action.leg.to"),
                    inn,
                    Some(LegSide::Receipt),
                ));
            // The daemon's own rule (`value or 90`): absent and zero both hide for 90 days.
            let until = match days {
                None | Some(0) => t("assistant:action.dismiss.defaultDays"),
                Some(n) => tc("assistant:action.dismiss.days", *n as usize, &[]),
            };
            c = c.child(fact(
                tk,
                t("assistant:action.dismiss.until"),
                value_text(tk, until),
            ));
            reason.as_deref()
        }
        Action::Edit {
            transaction,
            selected,
            fields,
            reason,
        } => {
            if selected.is_some() && hide {
                return c.child(value_text(tk, t("assistant:consent.workbook.hidden")));
            }
            c = c.child(if let Some(row) = selected {
                observation(tk, row)
            } else {
                leg_view(
                    app,
                    tk,
                    t("assistant:action.edit.transaction"),
                    transaction,
                    None,
                )
            });
            let tx = app
                .assistant
                .thread
                .actions
                .legs
                .get(transaction.as_str())
                .and_then(|l| l.tx.as_ref());
            for (field, after) in fields {
                let current = EDIT_FIELDS
                    .iter()
                    .find(|(f, _)| f == field)
                    .and_then(|(_, k)| *k)
                    .filter(|_| pending)
                    .and_then(|k| tx.map(|tx| &tx[k]));
                c = c.child(edit_row(tk, field, after, current));
            }
            reason.as_deref()
        }
        Action::Resolve(r) => {
            c = super::decision::resolve_body(app, tk, c, r, pending);
            Some(r.reason.as_str())
        }
        Action::Custody(d) => {
            c = super::decision::custody_body(app, tk, c, d, pending);
            d.reason.as_deref()
        }
    };
    if let Some(r) = reason {
        c = c.child(
            text(tr("assistant:action.reason", &[("reason", r)]))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    c
}

/// The Undo control of an applied change: the button, its progress, or its outcome.
pub fn undo_control(app: &App, tk: &Tk, key: &str, msg_id: &str, c: &ToolCall) -> Option<El> {
    desktop_undo(c)?;
    let state = app
        .assistant
        .thread
        .actions
        .undo
        .get(&undo_key(msg_id, &c.call_id));
    if state == Some(&UndoState::Done) {
        let s = t("assistant:action.undo.done");
        return Some(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .role("status")
                .label(s.clone())
                .child(ic(&I::UNDO_2, tk.r(0.75), tk.muted_fg).a11y_hidden())
                .child(
                    text(s)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink(),
                ),
        );
    }
    let running = state == Some(&UndoState::Running);
    let enabled = !running && book_now(app).is_some();
    let mut b = button::button_busy(
        tk,
        format!("{key}-undo"),
        Variant::Outline,
        Size::Xs,
        running,
        Some(&I::UNDO_2),
        &t(if running {
            "assistant:action.undo.running"
        } else {
            "assistant:action.undo.action"
        }),
        enabled,
    )
    .label(t("assistant:action.undo.label"));
    if enabled {
        let (m, id) = (msg_id.to_owned(), c.call_id.clone());
        b = b.on_press(move |a: &mut App| start_undo(a, &m, &id));
    }
    let mut r = row().flex_wrap().gap(tk.r(0.5)).center_y().child(b);
    if let Some(UndoState::Failed(e)) = state {
        r = r.child(
            text(tr("assistant:action.undo.failed", &[("message", e)]))
                .font(tk.txs(400.0))
                .color(tk.destructive)
                .role("alert")
                .wrap_anywhere()
                .shrink(),
        );
    }
    Some(r)
}

/// "Applied with the assistant", with Undo where the desktop can send it.
pub fn applied_line(app: &App, tk: &Tk, key: &str, msg_id: &str, c: &ToolCall) -> El {
    let mut line = row().w_full().flex_wrap().gap(tk.r(0.5)).center_y();
    // Why it ran without asking (a permission mode or chat-wide allowance), as on any tool card.
    if let Some(b) = super::tool::approval_badge(tk, c) {
        line = line.child(b);
    }
    line = line.child(
        row()
            .gap(tk.r(0.25))
            .center_y()
            .child(ic(&I::SPARKLES, tk.r(0.75), tk.muted_fg).a11y_hidden())
            .child(
                text(t("assistant:action.applied"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
            ),
    );
    if let Some(u) = undo_control(app, tk, key, msg_id, c) {
        line = line.child(u);
    } else if super::tool::undoable(c) {
        // An inverse the assistant plans first (a custody reopen): no button, only the hint.
        line = line.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(ic(&I::UNDO_2, tk.r(0.75), tk.muted_fg).a11y_hidden())
                .child(
                    text(t("assistant:tool.undoHint"))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    line
}

/// Whether a finished call shows as its own card (a native change, or one the desktop can undo)
/// rather than inside the collapsed work log.
pub fn shows_applied(c: &ToolCall) -> bool {
    c.status == ToolStatus::Done
        && (parse(&c.name, &c.arguments).is_some() || desktop_undo(c).is_some())
}

/// A finished native change: what it did, "Applied with the assistant" and Undo.
pub fn applied_card(app: &App, tk: &Tk, msg_id: &str, c: &ToolCall) -> Option<El> {
    if c.status != ToolStatus::Done {
        return None;
    }
    let a = parse(&c.name, &c.arguments)?;
    let key = format!("asst-action-{msg_id}-{}", c.call_id);
    let title = a.title();
    Some(
        col()
            .key(key.clone())
            .w_full()
            .min_w(0.0)
            .mb(tk.r(0.5))
            .gap(tk.r(0.75))
            .padding(tk.r(1.0))
            .radius(tk.r(0.5))
            .fill(tk.card)
            .border(1.0, tk.border.alpha(tk.border.a * 0.7))
            .border_layout()
            .role("region")
            .label(format!("{title}: {}", t("assistant:action.applied")))
            .child(
                row()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(ic(a.glyph(), tk.r(1.0), tk.muted_fg).a11y_hidden())
                    .child(
                        text(title)
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .role("heading")
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    ),
            )
            .child(body(app, tk, &a, false))
            .children(super::decision::outcome(app, tk, &a, c))
            .child(applied_line(app, tk, &key, msg_id, c)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    fn done(name: &str, args: Value, data: Value) -> ToolCall {
        ToolCall {
            call_id: "call-1".into(),
            name: name.into(),
            arguments: args,
            kind_class: "mutating".into(),
            needs_consent: true,
            status: ToolStatus::Done,
            approval: Some("required".into()),
            result: Some(json!({"kind": name, "data": data})),
            reason: None,
            review_preview: None,
            segment_id: None,
        }
    }

    fn with_book(app: &mut App) {
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId": "w", "activeProfileId": "p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    }

    #[test]
    fn an_attested_fee_is_approved_only_at_the_amount_the_owner_is_shown() {
        let mut app = quiet_app();
        let pair = |stated: Value| {
            json!({"tx_out": "close", "tx_in": "sweep", "policy": "carrying-value",
                   "residual": "network_fee", "notes": "Channel close fees",
                   "expected_network_fee_msat": stated})
        };
        // No stated fee: Kassiber would refuse it, and nothing binds the card's amount.
        assert!(!attested_fee_ready(
            &app,
            "ui.transfers.pair",
            &pair(Value::Null)
        ));
        assert!(!attested_fee_ready(
            &app,
            "ui.transfers.update",
            &json!({"pair_id": "p1", "residual": "network_fee", "notes": "fees"})
        ));
        // Stated but not read yet.
        assert!(!attested_fee_ready(
            &app,
            "ui.transfers.pair",
            &pair(json!(359_000))
        ));
        app.assistant.thread.actions.fees.insert(
            fee_key("close", "sweep"),
            Leg {
                tx: Some(json!({"attestable_network_fee_msat": 359_000, "asset": "BTC"})),
                ..Leg::default()
            },
        );
        assert!(attested_fee_ready(
            &app,
            "ui.transfers.pair",
            &pair(json!(359_000))
        ));
        // The read shortfall is not what the assistant stated.
        assert!(!attested_fee_ready(
            &app,
            "ui.transfers.pair",
            &pair(json!(360_000))
        ));
        // A pair edit has no read; its raw card shows the stated fee Kassiber holds it to.
        assert!(attested_fee_ready(
            &app,
            "ui.transfers.update",
            &json!({"pair_id": "p1", "residual": "network_fee", "notes": "fees",
                    "expected_network_fee_msat": 359_000})
        ));
        assert!(attested_fee_ready(
            &app,
            "ui.transfers.pair",
            &json!({"tx_out": "a", "tx_in": "b"})
        ));
    }

    #[test]
    fn a_pair_attesting_its_shortfall_keeps_its_native_card() {
        let a = parse(
            "ui.transfers.pair",
            &json!({"tx_out": "close", "tx_in": "sweep", "policy": "carrying-value", "residual": "network_fee", "notes": "Channel close fees"}),
        )
        .expect("a pair with an attested network fee");
        assert!(matches!(a, Action::Pair { residual: true, .. }));
        assert!(
            parse(
                "ui.transfers.pair",
                &json!({"tx_out": "close", "tx_in": "sweep", "residual": "retained_custody"}),
            )
            .is_none()
        );
        let gap = crate::assistant::thread::decision::parse_custody(
            json!({"action": "classify_residual", "gap_id": "cg_1", "classification": "network_fee", "reason": "fees", "expected_input_version": 3})
                .as_object()
                .unwrap(),
        )
        .expect("a gap residual booked as network fee");
        assert_eq!(gap.classification, Some("network_fee"));
    }

    #[test]
    fn pair_arguments_parse_and_fail_closed() {
        let a = parse(
            "ui.transfers.pair",
            &json!({"tx_out": "t-out", "tx_in": "t-in", "kind": "peg-in", "policy": "carrying-value", "out_amount": "0.05"}),
        )
        .expect("a documented pair");
        assert_eq!(a.tx_ids(), vec!["t-out", "t-in"]);
        assert!(matches!(a, Action::Pair { ref kind, .. } if kind.as_deref() == Some("peg-in")));
        for bad in [
            json!({"tx_out": "t-out"}),
            json!({"tx_out": "t-out", "tx_in": " "}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "policy": "guess"}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "kind": "sell"}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "out_amount": "-0.1"}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "out_amount": "0"}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "out_amount": "0.000000000001"}),
            json!({"tx_out": "t-out", "tx_in": "t-in", "extra": true}),
        ] {
            assert!(parse("ui.transfers.pair", &bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn dismiss_and_edit_arguments_parse() {
        let d = parse(
            "ui.transfers.dismiss",
            &json!({"tx_out": "a", "tx_in": "b", "expires_in_days": 0}),
        );
        assert!(matches!(d, Some(Action::Dismiss { days: Some(0), .. })));
        assert!(
            parse(
                "ui.transfers.dismiss",
                &json!({"tx_out": "a", "tx_in": "b", "expires_in_days": -1})
            )
            .is_none()
        );
        let e = parse(
            "ui.transactions.metadata.update",
            &json!({"transaction": "t", "note": "Cold storage", "kind": "income", "taxable": null, "reason": "Owner said so"}),
        )
        .expect("an edit");
        let Action::Edit { fields, reason, .. } = e else {
            panic!("an edit")
        };
        assert_eq!(
            fields.iter().map(|(f, _)| *f).collect::<Vec<_>>(),
            vec!["note", "kind", "taxable"],
            "fields in the card's order"
        );
        assert_eq!(reason.as_deref(), Some("Owner said so"));
        // Nothing to change, a wrong type, or an unknown field: the generic row.
        for bad in [
            json!({"transaction": "t"}),
            json!({"transaction": "t", "excluded": "yes"}),
            json!({"transaction": "t", "tags": "a"}),
            json!({"transaction": "t", "note": "x", "debug": true}),
        ] {
            assert!(
                parse("ui.transactions.metadata.update", &bad).is_none(),
                "{bad}"
            );
        }
        assert!(parse("ui.transfers.rules.create", &json!({})).is_none());
    }

    /// Edits the card cannot describe field by field keep the generic row: any pricing argument
    /// (the core replaces the whole pricing group), half a tax classification, or a status or
    /// classification the app has no label for.
    #[test]
    fn edits_the_card_cannot_state_accurately_stay_raw() {
        let edit = |args: Value| parse("ui.transactions.metadata.update", &args);
        for pricing in [
            json!({"transaction": "t", "fiat_rate": "58210.40"}),
            json!({"transaction": "t", "note": "n", "pricing_quality": "exact"}),
            json!({"transaction": "t", "fiat_currency": "EUR"}),
        ] {
            assert_eq!(edit(pricing), None);
        }
        assert_eq!(edit(json!({"transaction": "t", "at_regime": "neu"})), None);
        assert_eq!(
            edit(json!({"transaction": "t", "at_regime": "alt", "at_category": "neu_gain"})),
            None
        );
        assert_eq!(
            edit(json!({"transaction": "t", "review_status": "archived"})),
            None
        );
        // A whole classification is one row, carried by its category.
        let Some(Action::Edit { fields, .. }) = edit(json!({"transaction": "t",
            "at_regime": "neu", "at_category": "income_general", "review_status": "completed"}))
        else {
            panic!("a native edit card");
        };
        assert_eq!(
            fields,
            vec![
                ("review_status", json!("completed")),
                ("at_category", json!("income_general"))
            ]
        );
    }

    #[test]
    fn undo_hints_map_to_allowed_book_mutations_only() {
        assert_eq!(
            undo_kind("ui_transfers_unpair"),
            Some("ui.transfers.unpair")
        );
        assert_eq!(
            undo_kind("ui_transactions_history_revert"),
            Some("ui.transactions.history.revert")
        );
        assert_eq!(
            undo_kind("ui_transfers_dismissals_delete"),
            Some("ui.transfers.dismissals.delete")
        );
        assert_eq!(undo_kind("ui.transfers.pair"), Some("ui.transfers.pair"));
        // Plan-bound inverses and reads: the model shows the plan first.
        for plan in [
            "ui_transfers_components_plan",
            "ui_custody_review_plan",
            "ui_imports_rollback_plan",
            "ui_transactions_list",
        ] {
            assert_eq!(undo_kind(plan), None, "{plan}");
        }
        // Every inverse `crates/ai/src/undo.rs` names: the direct ones get Undo.
        for (hint, direct) in [
            ("ui_transfers_unpair", true),
            ("ui_transfers_pair", true),
            ("ui_transfers_dismissals_delete", true),
            ("ui_transfers_dismiss", true),
            ("ui_transfers_rules_delete", true),
            ("ui_transfers_rules_create", true),
            ("ui_transfers_rules_set_enabled", true),
            ("ui_transfers_payouts_delete", true),
            ("ui_saved_views_delete", true),
            ("ui_loans_unmark", true),
            ("ui_transactions_history_revert", true),
            ("ui_chain_analysis_cases_delete", true),
            ("ui_chain_analysis_watches_delete", true),
        ] {
            assert_eq!(undo_kind(hint).is_some(), direct, "{hint}");
        }
        // Not in the desktop's allowlist.
        assert_eq!(undo_kind("ui_shell_exec"), None);
        assert_eq!(undo_kind(""), None);
    }

    #[test]
    fn undo_sends_the_hinted_kind_bound_to_the_open_book() {
        let mut app = quiet_app();
        let call = done(
            "ui.transfers.pair",
            json!({"tx_out": "a", "tx_in": "b"}),
            json!({"id": "pair-9", "undo": {"tool": "ui_transfers_unpair", "arguments": {"pair_id": "pair-9"}}}),
        );
        // No open book known: nothing is sent unbound.
        assert!(undo_request(&app, &call).is_none());
        with_book(&mut app);
        let (kind, args) = undo_request(&app, &call).expect("an undo");
        assert_eq!(kind, "ui.transfers.unpair");
        assert_eq!(
            args,
            json!({"pair_id": "pair-9", "expected_scope": {"workspace_id": "w", "profile_id": "p"}})
        );
        // A conversation from another book never undoes into the open one.
        app.assistant.book = Some(("w".into(), "other".into()));
        assert!(undo_request(&app, &call).is_none());
        app.assistant.book = Some(("w".into(), "p".into()));
        assert!(undo_request(&app, &call).is_some());
        let mut m =
            crate::assistant::model::Msg::new("a1", crate::assistant::model::Role::Assistant, "");
        m.tool_calls = vec![call];
        app.assistant.messages = vec![m];
        start_undo(&mut app, "a1", "call-1");
        assert_eq!(
            app.assistant
                .thread
                .actions
                .undo
                .get(&undo_key("a1", "call-1")),
            Some(&UndoState::Running)
        );
        assert_eq!(
            app.pending
                .values()
                .filter(|(tag, k, _)| k == "ui.transfers.unpair" && *tag == "assistant.action.undo")
                .count(),
            1
        );
        // A second press while it runs sends nothing more.
        start_undo(&mut app, "a1", "call-1");
        assert_eq!(app.assistant.thread.actions.undo_ids.len(), 1);
    }

    #[test]
    fn no_undo_for_a_kind_the_desktop_may_not_send() {
        let plan = done(
            "ui.transfers.components.apply",
            json!({}),
            json!({"undo": {"tool": "ui_transfers_components_plan", "arguments": {"action": "supersede", "component_id": "c1"}}}),
        );
        assert!(desktop_undo(&plan).is_none());
        let foreign = done(
            "ui.transfers.pair",
            json!({"tx_out": "a", "tx_in": "b"}),
            json!({"undo": {"tool": "ui_attachments_add_from_chat", "arguments": {"attachment": "a"}}}),
        );
        assert!(desktop_undo(&foreign).is_none());
        // A hint cannot pick the book it runs in.
        let scoped = done(
            "ui.transfers.pair",
            json!({"tx_out": "a", "tx_in": "b"}),
            json!({"undo": {"tool": "ui_transfers_unpair", "arguments": {"pair_id": "x", "expected_scope": {"workspace_id": "o", "profile_id": "o"}}}}),
        );
        assert!(desktop_undo(&scoped).is_none());
        let mut running = scoped.clone();
        running.status = ToolStatus::Running;
        assert!(!shows_applied(&running));
        // A native change shows as its own card even without an undo.
        assert!(shows_applied(&foreign));
    }

    /// A provider without call ids gets synthesized ones per turn (`call_1_0`), so two turns can
    /// hold the same id: Undo on the later card reverses the later change only.
    #[test]
    fn undo_follows_the_card_when_turns_reuse_a_call_id() {
        let mut app = quiet_app();
        with_book(&mut app);
        let applied = |pair: &str| {
            done(
                "ui.transfers.pair",
                json!({"tx_out": "a", "tx_in": "b"}),
                json!({"id": pair, "undo": {"tool": "ui_transfers_unpair", "arguments": {"pair_id": pair}}}),
            )
        };
        let mut m1 =
            crate::assistant::model::Msg::new("a1", crate::assistant::model::Role::Assistant, "");
        m1.tool_calls = vec![applied("pair-early")];
        let mut m2 =
            crate::assistant::model::Msg::new("a2", crate::assistant::model::Role::Assistant, "");
        m2.tool_calls = vec![applied("pair-late")];
        app.assistant.messages = vec![m1, m2];
        let picked = card_call(&app, "a2", "call-1").expect("the later card's call");
        assert_eq!(
            desktop_undo(picked).map(|(_, args)| args["pair_id"].clone()),
            Some(json!("pair-late"))
        );
        start_undo(&mut app, "a2", "call-1");
        assert_eq!(
            app.assistant.thread.actions.undo_ids.len(),
            1,
            "one undo sent"
        );
        assert_eq!(
            app.assistant.thread.actions.undo_ids[0].1,
            undo_key("a2", "call-1")
        );
        let undo = &app.assistant.thread.actions.undo;
        assert_eq!(
            undo.get(&undo_key("a2", "call-1")),
            Some(&UndoState::Running)
        );
        assert_eq!(
            undo.get(&undo_key("a1", "call-1")),
            None,
            "the earlier card is untouched"
        );
    }

    /// A self-transfer's txid names both legs; the resolve read may return either. A card shows a
    /// leg only when it reads back in the direction the change uses.
    #[test]
    fn transfer_legs_must_read_back_in_the_change_direction() {
        let sent = json!({"id": "out", "amountSat": -100000, "date": "2025-04-02"});
        let received = json!({"id": "in", "amountSat": 99000, "date": "2025-04-02"});
        assert!(!reads_as_other_side(&sent, Some(LegSide::Send)));
        assert!(reads_as_other_side(&received, Some(LegSide::Send)));
        assert!(!reads_as_other_side(&received, Some(LegSide::Receipt)));
        assert!(reads_as_other_side(&sent, Some(LegSide::Receipt)));
        // An edit names one transaction in whatever direction it has.
        assert!(!reads_as_other_side(&received, None));
    }

    /// The actions scene's cards alone, headless: what the thread draws for them.
    fn cards_view(app: &App, _cx: &mut rune::Cx<App>) -> El {
        crate::i18n::set_lang(app.prefs.lang);
        let tk = app.tk();
        let mut layer = vec![];
        let mut c = col().w_full().padding(tk.r(1.0));
        for r in &app.assistant.pending_consents {
            c = c.child(super::super::approval::pending_row(app, &tk, r, &mut layer));
        }
        for m in &app.assistant.messages {
            for call in &m.tool_calls {
                if call.status == ToolStatus::Done {
                    c = c.child(super::super::tool::card(app, &tk, &m.id, call));
                }
            }
        }
        rune_kit::root(c, layer)
    }

    fn cards_app() -> App {
        let mut app = quiet_app();
        with_book(&mut app);
        app.prefs.ai_features = true;
        crate::assistant::synthetic::load_actions(&mut app);
        app
    }

    fn cards(lang: crate::i18n::Lang) -> rune::Runtime<App> {
        let mut rt = rune::App::new(rune::AppSpec::new(
            "cards",
            (900.0, 6000.0),
            cards_app,
            cards_view,
        ))
        .headless_runtime((900.0, 6000.0), rune::Env::new(true, 1.0));
        rt.state.prefs.lang = lang;
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        rt
    }

    fn press(rt: &mut rune::Runtime<App>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("{key} is drawn"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);
    }

    #[test]
    fn the_cards_are_labelled_and_translated() {
        for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
            let rt = cards(lang);
            let found = crate::checks::a11y_findings(&rt, &rt.elements());
            assert!(found.is_empty(), "{lang:?}: {found:?}");
            let missing: Vec<String> = crate::i18n::missing()
                .into_iter()
                .filter(|k| k.contains("assistant:action."))
                .collect();
            assert!(missing.is_empty(), "{lang:?}: {missing:?}");
            // Plain terms, not raw arguments: the legs' wallets and the native titles show.
            let tree = rt.accessibility_json().to_string();
            for words in ["Cold wallet", "Kraken"] {
                assert!(tree.contains(words), "{lang:?}: {words}");
            }
            // The review decisions: what they touch, the decision and its effect, in words.
            for key in [
                "assistant:action.resolve.title.price",
                "assistant:action.resolve.title.exclude",
                "assistant:action.resolve.effect.exclude",
                "assistant:action.resolve.effect.root",
                "assistant:action.resolve.outcome.cleared",
                "assistant:action.resolve.heldBecause",
                "assistant:action.custody.classified",
                "assistant:action.custody.title.create",
                "assistant:action.custody.title.classify_residual",
                "custodyGaps:residual.options.external_gift.label",
                "custodyGaps:residual.custodyState.external_confirmed",
                "custodyGaps:status.resolved",
            ] {
                assert!(tree.contains(&t(key)), "{lang:?}: {key}");
            }
            for words in [
                "Ledger → Cold wallet",
                "Bitpanda",
                // The plan's exact residual, and the price the resolution set.
                "0.015 BTC",
                "1840.00 EUR",
            ] {
                assert!(tree.contains(words), "{lang:?}: {words}");
            }
            assert!(
                !tree.contains("ui.custody.review.apply")
                    && !tree.contains("ui.journals.quarantine.resolve"),
                "{lang:?}: native cards, not tool names"
            );
        }
    }

    #[test]
    fn custody_cards_read_their_gap_once_per_book() {
        let mut app = quiet_app();
        with_book(&mut app);
        app.assistant.pending_consents = vec![crate::assistant::model::Consent {
            call_id: "c1".into(),
            name: "ui.custody.review.apply".into(),
            summary: String::new(),
            arguments_preview: json!({"action": "dismiss", "gap_id": "gap-1", "expected_input_version": 3}),
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: false,
        }];
        assert!(poll(&mut app));
        let reads = |app: &App| {
            app.pending
                .values()
                .filter(|(tag, k, _)| {
                    k == "ui.custody.gaps.review_context" && *tag == "assistant.action.gap"
                })
                .count()
        };
        assert_eq!(reads(&app), 1);
        assert!(!poll(&mut app));
        assert_eq!(reads(&app), 1, "the gap is read once");
        // The reply settles the read; an answer about another gap is no gap.
        app.pending.clear();
        let reply = |gap: &str| Reply {
            kind: "ui.custody.gaps.review_context".into(),
            data: json!({"gaps": [{"gap_id": gap, "asset": "BTC"}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "assistant.action.gap", &reply("gap-1"));
        let read = &app.assistant.thread.actions.gaps["gap-1"];
        assert!(!read.loading && !read.failed && read.tx.is_some());
        app.assistant.thread.actions.gap_ids = vec![("r-gone".into(), "gap-1".into())];
        on_reply(&mut app, "assistant.action.gap", &reply("gap-2"));
        assert!(app.assistant.thread.actions.gaps["gap-1"].failed);
        invalidate_legs(&mut app);
        assert!(app.assistant.thread.actions.gaps.is_empty());
    }

    #[test]
    fn apply_answers_the_consent_for_its_call() {
        let mut rt = cards(crate::i18n::Lang::En);
        // Redraw the buttons with the live request that owns this approval.
        rt.update(|app, _| {
            app.assistant.synthetic = false;
            app.assistant.turn = Some(crate::assistant::chat::Turn {
                previous_page: None,
                request_id: "req-1".into(),
                assistant_id: "a7".into(),
                user_id: "u7".into(),
                stopping: false,
                observed: Default::default(),
                no_persist: false,
                provider: "ollama".into(),
                model: "m".into(),
                started: true,
                prompt: String::new(),
                parked: None,
                new_files: vec![],
                carried: vec![],
                sent_keys: vec![],
                evidence: None,
            });
        });
        rt.frame(1.0 / 60.0);
        press(&mut rt, "asst-approval-x1-approve");
        let st = &rt.state;
        assert_eq!(
            st.assistant
                .in_flight
                .consents
                .iter()
                .map(|(_, call, decision, target)| (
                    call.as_str(),
                    decision.as_str(),
                    target.as_str()
                ))
                .collect::<Vec<_>>(),
            vec![("x1", "allow_once", "req-1")]
        );
        assert!(
            st.pending
                .values()
                .any(|(tag, k, _)| k == "ai.tool_call.consent" && *tag == "assistant.consent")
        );
        assert!(
            st.assistant
                .pending_consents
                .iter()
                .all(|c| c.call_id != "x1")
        );
        // Undo on the applied link sends the hinted kind; the plan-bound one has no button.
        assert!(rt.find("asst-tool-a8-y3-undo").is_none());
        press(&mut rt, "asst-action-a8-y1-undo");
        assert!(
            rt.state
                .pending
                .values()
                .any(|(tag, k, _)| k == "ui.transfers.unpair" && *tag == "assistant.action.undo")
        );
        assert_eq!(
            rt.state
                .assistant
                .thread
                .actions
                .undo
                .get(&undo_key("a8", "y1")),
            Some(&UndoState::Running)
        );
    }

    #[test]
    fn cards_read_their_transactions_once_per_book() {
        let mut app = quiet_app();
        with_book(&mut app);
        app.assistant.pending_consents = vec![crate::assistant::model::Consent {
            call_id: "c1".into(),
            name: "ui.transfers.pair".into(),
            summary: String::new(),
            arguments_preview: json!({"tx_out": "a", "tx_in": "b"}),
            review_preview: None,
            reversible: true,
            egresses: false,
            can_allow_session: true,
        }];
        assert!(poll(&mut app));
        let reads = |app: &App| {
            app.pending
                .values()
                .filter(|(tag, k, _)| {
                    k == "ui.transactions.resolve" && *tag == "assistant.action.leg"
                })
                .count()
        };
        assert_eq!(reads(&app), 2);
        assert!(!poll(&mut app));
        assert_eq!(reads(&app), 2, "each transaction is read once");
    }
}
